//! One authenticated connection to the running capture service.
use crate::capture::state::ServiceState;
use crate::common::shell_protocol::{
    ClientMessage, ServerMessage, ShellCommand, ShellResponse, SHELL_PROTOCOL_VERSION,
};
use anyhow::{Context, Result};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::time::Duration;

const MAX_RESPONSE: u64 = 1024 * 1024;

/// An error the user has already read about, so nobody tells it again.
#[derive(Debug)]
pub struct Told(pub String);
impl std::fmt::Display for Told {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Told {}
impl Told {
    pub fn is(error: &anyhow::Error) -> bool {
        error.chain().any(|cause| cause.is::<Self>())
    }
}

pub struct ServiceClient {
    stream: TcpStream,
    reader: BufReader<TcpStream>,
    next_id: u64,
}

impl ServiceClient {
    /// `timeout` bounds each reply. Without a `token`, the one saved by the service is used.
    pub fn connect(state_file: &Path, token: Option<String>, timeout: Duration) -> Result<Self> {
        let state = ServiceState::load(state_file)?;
        let token = match token {
            Some(token) => token,
            None => state.authentication_token()?.trim().to_owned(),
        };
        anyhow::ensure!(
            state.protocol == SHELL_PROTOCOL_VERSION,
            "capture state uses protocol {}, helper expects {}",
            state.protocol,
            SHELL_PROTOCOL_VERSION
        );
        let stream = TcpStream::connect(state.loopback_address()?)
            .with_context(|| format!("connecting to capture service at {}", state.address))?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout.min(Duration::from_secs(5))))?;
        let mut client = Self {
            reader: BufReader::new(stream.try_clone()?),
            stream,
            next_id: 1,
        };
        client.write(&ClientMessage::Hello {
            protocol: SHELL_PROTOCOL_VERSION,
            token,
        })?;
        match client.read()? {
            ServerMessage::HelloAck { protocol, .. } if protocol == SHELL_PROTOCOL_VERSION => {
                Ok(client)
            }
            ServerMessage::Error { code, message } => anyhow::bail!("{code}: {message}"),
            other => anyhow::bail!("unexpected handshake response: {other:?}"),
        }
    }

    pub fn request(&mut self, command: ShellCommand) -> Result<ShellResponse> {
        let request_id = self.next_id;
        self.next_id += 1;
        self.write(&ClientMessage::Command {
            request_id,
            command,
        })?;
        match self.read()? {
            ServerMessage::Response {
                request_id: actual,
                response,
            } if actual == request_id => Ok(response),
            ServerMessage::Error { code, message } => anyhow::bail!("{code}: {message}"),
            // A transcript may be inside, so the content stays out of the message.
            _ => anyhow::bail!("unexpected command response"),
        }
    }

    fn write(&mut self, message: &ClientMessage) -> Result<()> {
        // One write, so the line leaves in one packet instead of waiting for acknowledgements.
        let mut line = serde_json::to_vec(message)?;
        line.push(b'\n');
        Ok(self.stream.write_all(&line)?)
    }

    fn read(&mut self) -> Result<ServerMessage> {
        let mut line = Vec::new();
        let count = (&mut self.reader)
            .take(MAX_RESPONSE + 1)
            .read_until(b'\n', &mut line)?;
        anyhow::ensure!(count > 0, "capture service closed the connection");
        anyhow::ensure!(
            count as u64 <= MAX_RESPONSE,
            "capture response exceeded 1 MiB"
        );
        Ok(serde_json::from_slice(&line)?)
    }
}

/// Connects, sends one command, and returns the reply.
pub fn request(
    state_file: &Path,
    command: ShellCommand,
    timeout: Duration,
) -> Result<ShellResponse> {
    ServiceClient::connect(state_file, None, timeout)?.request(command)
}
