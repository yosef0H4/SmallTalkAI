//! A connection to the Linux sound server over the PulseAudio protocol, which PipeWire speaks
//! too, and the microphone that the typing box speaks into.
use anyhow::{ensure, Context, Result};
use pulseaudio::protocol::{
    self, AuthParams, AuthReply, Command, LoadModuleParams, LookupReply, ModuleInfoList, Prop,
    Props, SetClientNameReply,
};
use std::ffi::CString;
use std::io::{BufReader, Write};
use std::os::unix::net::UnixStream;
use std::time::Duration;

const REPLY_TIMEOUT: Duration = Duration::from_secs(3);

pub struct Connection {
    pub socket: UnixStream,
    pub reader: BufReader<UnixStream>,
    pub version: u16,
}

impl Connection {
    pub fn open() -> Result<Self> {
        let path = pulseaudio::socket_path_from_env().context("no sound server socket")?;
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        Self::handshake(UnixStream::connect(path)?, cookie)
    }

    pub fn handshake(socket: UnixStream, cookie: Vec<u8>) -> Result<Self> {
        socket.set_read_timeout(Some(REPLY_TIMEOUT))?;
        socket.set_write_timeout(Some(REPLY_TIMEOUT))?;
        let mut connection = Self {
            reader: BufReader::with_capacity(32 * 1024, socket.try_clone()?),
            socket,
            version: protocol::MAX_VERSION,
        };
        let auth: AuthReply = connection.ask(
            0,
            &Command::Auth(AuthParams {
                version: protocol::MAX_VERSION,
                supports_shm: false,
                supports_memfd: false,
                cookie,
            }),
        )?;
        connection.version = protocol::MAX_VERSION.min(auth.version);
        let mut props = Props::new();
        props.set(Prop::ApplicationName, c"SmallTalkAI");
        props.set(
            Prop::ApplicationProcessId,
            CString::new(std::process::id().to_string())?,
        );
        let _: SetClientNameReply = connection.ask(1, &Command::SetClientName(props))?;
        Ok(connection)
    }

    pub fn send(&mut self, sequence: u32, command: &Command) -> Result<()> {
        let mut message = Vec::new();
        protocol::write_command_message(&mut message, sequence, command, self.version)?;
        Ok(self.socket.write_all(&message)?)
    }

    pub fn ask<T: protocol::CommandReply>(
        &mut self,
        sequence: u32,
        command: &Command,
    ) -> Result<T> {
        self.send(sequence, command)?;
        let (actual, reply) = protocol::read_reply_message(&mut self.reader, self.version)?;
        ensure!(actual == sequence, "unexpected sound server reply");
        Ok(reply)
    }

    /// From here on the connection waits as long as it takes. Closing it ends the wait.
    pub fn wait_without_limit(&self) -> Result<UnixStream> {
        self.socket.set_read_timeout(None)?;
        Ok(self.socket.try_clone()?)
    }
}

/// Another program sees `smalltalkai_mic` as a microphone. What is played into the output
/// `smalltalkai_voice` comes out of it.
const PARTS: [(&str, &str, &str); 2] = [
    (
        "module-null-sink",
        "sink_name=smalltalkai_voice",
        "sink_properties=\"device.description='SmallTalkAI voice'\" channel_map=mono",
    ),
    (
        "module-remap-source",
        "source_name=smalltalkai_mic",
        "master=smalltalkai_voice.monitor \
         source_properties=\"device.description='SmallTalkAI microphone'\" channel_map=mono",
    ),
];

/// Makes the microphone, or takes it away. It is also gone after the sound server restarts, so
/// this is asked again before speaking; it does nothing when all is as wanted.
pub fn own_microphone(wanted: bool) -> Result<()> {
    set_own_microphone(&mut Connection::open()?, wanted)
}

fn set_own_microphone(server: &mut Connection, wanted: bool) -> Result<()> {
    let modules: ModuleInfoList = server.ask(2, &Command::GetModuleInfoList)?;
    let loaded = |name: &str| {
        modules.iter().find(|module| {
            module.argument.as_ref().is_some_and(|argument| {
                argument
                    .to_string_lossy()
                    .split_whitespace()
                    .any(|part| part == name)
            })
        })
    };
    let mut sequence = 3;
    if wanted {
        for (module, name, rest) in PARTS {
            if loaded(name).is_none() {
                let _: LookupReply = server
                    .ask(
                        sequence,
                        &Command::LoadModule(LoadModuleParams {
                            name: CString::new(module)?,
                            arguments: Some(CString::new(format!("{name} {rest}"))?),
                        }),
                    )
                    .context("making the microphone")?;
                sequence += 1;
            }
        }
    } else {
        // The one that listens goes before what it listens to.
        for (_, name, _) in PARTS.iter().rev() {
            if let Some(module) = loaded(name) {
                server.send(sequence, &Command::UnloadModule(module.index))?;
                protocol::read_ack_message(&mut server.reader)?;
                sequence += 1;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a sound server of its own: this makes a microphone on the one it finds.
    #[test]
    #[ignore = "changes the running sound server"]
    fn the_microphone_is_made_once_and_taken_away_whole() {
        let mut server = Connection::open().unwrap();
        let mut ours = || {
            let modules: ModuleInfoList = server.ask(9, &Command::GetModuleInfoList).unwrap();
            let arguments = modules.iter().filter_map(|one| one.argument.clone());
            arguments
                .filter(|one| one.to_string_lossy().contains("smalltalkai_"))
                .count()
        };
        own_microphone(true).unwrap();
        own_microphone(true).unwrap();
        assert_eq!(ours(), PARTS.len());
        own_microphone(false).unwrap();
        own_microphone(false).unwrap();
        assert_eq!(ours(), 0);
        own_microphone(true).unwrap();
        assert_eq!(ours(), PARTS.len());
    }
}
