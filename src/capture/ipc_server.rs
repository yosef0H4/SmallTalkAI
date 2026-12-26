use crate::common::shell_protocol::{
    ClientMessage, ServerMessage, ShellCommand, ShellResponse, SHELL_PROTOCOL_VERSION,
};
use crate::subtitles::board::CAPTIONS;
use anyhow::{Context, Result};
use crossbeam_channel::{bounded, Receiver, Sender};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub struct ControlRequest {
    pub command: ShellCommand,
    pub reply: Sender<ShellResponse>,
    /// Signals that the IPC thread finished attempting to flush the response.
    /// The capture loop waits for this only during shutdown so the process does
    /// not exit before the final acknowledgement reaches the client.
    pub response_written: Receiver<()>,
}

pub struct IpcServer {
    pub address: String,
    _join: thread::JoinHandle<()>,
}

struct ConnectionPermit(Receiver<()>);

impl Drop for ConnectionPermit {
    fn drop(&mut self) {
        let _ = self.0.try_recv();
    }
}

pub fn spawn(token: String, control_tx: Sender<ControlRequest>) -> Result<IpcServer> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .context("binding local capture-service control listener")?;
    let address = listener.local_addr()?.to_string();
    let listen_address = address.clone();
    let join = thread::spawn(move || {
        let (occupied, released) = bounded(32);
        tracing::info!(address = %listen_address, "shell IPC server listening on loopback only");
        for incoming in listener.incoming() {
            match incoming {
                Ok(stream) => {
                    if occupied.try_send(()).is_err() {
                        continue;
                    }
                    let permit = ConnectionPermit(released.clone());
                    let token = token.clone();
                    let control_tx = control_tx.clone();
                    thread::spawn(move || {
                        let _permit = permit;
                        if let Err(error) = handle_client(stream, &token, &control_tx) {
                            tracing::warn!(%error, "shell IPC client failed");
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "shell IPC accept failed"),
            }
        }
    });
    Ok(IpcServer {
        address,
        _join: join,
    })
}

fn handle_client(
    mut stream: TcpStream,
    expected_token: &str,
    control_tx: &Sender<ControlRequest>,
) -> Result<()> {
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    stream.set_write_timeout(Some(Duration::from_secs(5)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let hello: ClientMessage = read_json_line(&mut reader).context("reading handshake")?;
    match hello {
        ClientMessage::Hello { protocol, token }
            if protocol == SHELL_PROTOCOL_VERSION && token == expected_token =>
        {
            write_json_line(
                &mut stream,
                &ServerMessage::HelloAck {
                    protocol: SHELL_PROTOCOL_VERSION,
                    service_pid: std::process::id(),
                },
            )?;
            tracing::debug!("shell IPC handshake accepted");
        }
        ClientMessage::Hello { protocol, .. } if protocol != SHELL_PROTOCOL_VERSION => {
            drop(reader);
            write_json_line(
                &mut stream,
                &ServerMessage::Error {
                    code: "protocol_mismatch".into(),
                    message: format!("expected protocol {SHELL_PROTOCOL_VERSION}, got {protocol}"),
                },
            )?;
            stream.shutdown(Shutdown::Both)?;
            return Ok(());
        }
        _ => {
            drop(reader);
            write_json_line(
                &mut stream,
                &ServerMessage::Error {
                    code: "unauthorized".into(),
                    message: "invalid handshake token".into(),
                },
            )?;
            stream.shutdown(Shutdown::Both)?;
            return Ok(());
        }
    }
    loop {
        let command: ClientMessage = match read_json_line(&mut reader) {
            Ok(command) => command,
            Err(error) if error.to_string().contains("unexpected EOF") => return Ok(()),
            Err(error) => return Err(error).context("reading command"),
        };
        let (request_id, command) = match command {
            ClientMessage::Command {
                request_id,
                command,
            } => (request_id, command),
            _ => anyhow::bail!("expected a command after handshake"),
        };
        // Answered here, so a caption never waits for the recording and the other way around.
        if let ShellCommand::Captions { after, wait_ms } = command {
            let response = CAPTIONS.wait(after, Duration::from_millis(wait_ms));
            write_json_line(
                &mut stream,
                &ServerMessage::Response {
                    request_id,
                    response,
                },
            )?;
            continue;
        }
        let (reply_tx, reply_rx) = bounded(1);
        let (response_written_tx, response_written_rx) = bounded(1);
        control_tx
            .send(ControlRequest {
                command,
                reply: reply_tx,
                response_written: response_written_rx,
            })
            .context("forwarding command to capture loop")?;
        let response = reply_rx
            .recv_timeout(Duration::from_secs(30))
            .context("waiting for capture-loop response")?;
        let write_result = write_json_line(
            &mut stream,
            &ServerMessage::Response {
                request_id,
                response,
            },
        );
        let _ = response_written_tx.send(());
        write_result?;
    }
}

fn read_json_line<T: serde::de::DeserializeOwned>(reader: &mut impl BufRead) -> Result<T> {
    const MAX_LINE: u64 = 1024 * 1024;
    let mut line = Vec::new();
    let count = reader.take(MAX_LINE + 1).read_until(b'\n', &mut line)?;
    anyhow::ensure!(count > 0, "unexpected EOF");
    anyhow::ensure!(count as u64 <= MAX_LINE, "IPC line exceeded 1 MiB");
    serde_json::from_slice(&line).context("parsing IPC JSON")
}
fn write_json_line<T: serde::Serialize>(writer: &mut impl Write, message: &T) -> Result<()> {
    // One write, so the line leaves in one packet instead of waiting for acknowledgements.
    let mut line = serde_json::to_vec(message)?;
    line.push(b'\n');
    writer.write_all(&line)?;
    writer.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::unbounded;

    fn send_hello(address: &str, message: &ClientMessage) -> ServerMessage {
        let mut stream = TcpStream::connect(address).unwrap();
        write_json_line(&mut stream, message).unwrap();
        read_json_line(&mut BufReader::new(stream)).unwrap()
    }

    #[test]
    fn malformed_line_is_rejected() {
        assert!(
            read_json_line::<ClientMessage>(&mut BufReader::new("not-json\n".as_bytes())).is_err()
        );
    }

    #[test]
    fn protocol_mismatch_is_rejected() {
        let (tx, _rx) = unbounded();
        let server = spawn("token".into(), tx).unwrap();
        let response = send_hello(
            &server.address,
            &ClientMessage::Hello {
                protocol: SHELL_PROTOCOL_VERSION + 1,
                token: "token".into(),
            },
        );
        assert!(
            matches!(response, ServerMessage::Error { ref code, .. } if code == "protocol_mismatch")
        );
    }

    #[test]
    fn incorrect_token_is_rejected() {
        let (tx, _rx) = unbounded();
        let server = spawn("expected".into(), tx).unwrap();
        let response = send_hello(
            &server.address,
            &ClientMessage::Hello {
                protocol: SHELL_PROTOCOL_VERSION,
                token: "wrong".into(),
            },
        );
        assert!(
            matches!(response, ServerMessage::Error { ref code, .. } if code == "unauthorized")
        );
    }
}
