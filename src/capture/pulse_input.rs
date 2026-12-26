//! Microphone input and device changes over the PulseAudio protocol, which PipeWire speaks too.
//!
//! The microphone stays open all day, so its idle cost matters more than anything else here.
//! CPAL's stream wakes three threads for every packet and clears megabytes of memory each time.
//! This reader is one blocked thread, and it asks for larger packets while nothing records.
use anyhow::{bail, ensure, Context, Result};
use pulseaudio::protocol::{
    self, stream::BufferAttr, stream::StreamFlags, AuthParams, AuthReply, ChannelMap, Command,
    CreateRecordStreamReply, Prop, Props, RecordStreamParams, SampleFormat, SampleSpec,
    SetClientNameReply, SetRecordStreamBufferAttrParams, SubscriptionEventFacility,
    SubscriptionEventType, SubscriptionMask,
};
use std::ffi::CString;
use std::io::{BufReader, Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread::JoinHandle;
use std::time::Duration;

/// Follows the voice closely while recording.
const RECORDING_PACKET_MS: u32 = 20;
/// Sound from before the shortcut still arrives with the next packet, so nothing is lost.
const IDLE_PACKET_MS: u32 = 100;
const REPLY_TIMEOUT: Duration = Duration::from_secs(3);
// Replies are only awaited while connecting. Later ones need no answer.
const LATER: u32 = 100;

struct Connection {
    socket: UnixStream,
    reader: BufReader<UnixStream>,
    version: u16,
}

impl Connection {
    fn open() -> Result<Self> {
        let path = pulseaudio::socket_path_from_env().context("no sound server socket")?;
        let cookie = pulseaudio::cookie_path_from_env()
            .and_then(|path| std::fs::read(path).ok())
            .unwrap_or_default();
        Self::handshake(UnixStream::connect(path)?, cookie)
    }

    fn handshake(socket: UnixStream, cookie: Vec<u8>) -> Result<Self> {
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

    fn send(&mut self, sequence: u32, command: &Command) -> Result<()> {
        let mut message = Vec::new();
        protocol::write_command_message(&mut message, sequence, command, self.version)?;
        Ok(self.socket.write_all(&message)?)
    }

    fn ask<T: protocol::CommandReply>(&mut self, sequence: u32, command: &Command) -> Result<T> {
        self.send(sequence, command)?;
        let (actual, reply) = protocol::read_reply_message(&mut self.reader, self.version)?;
        ensure!(actual == sequence, "unexpected sound server reply");
        Ok(reply)
    }

    /// From here on the connection waits as long as it takes. Closing it ends the wait.
    fn wait_without_limit(&self) -> Result<UnixStream> {
        self.socket.set_read_timeout(None)?;
        Ok(self.socket.try_clone()?)
    }
}

/// Closing the connection wakes the blocked thread, which then ends.
struct Worker {
    socket: UnixStream,
    closing: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::Release);
        let _ = self.socket.shutdown(Shutdown::Both);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub struct RecordStream(#[allow(dead_code)] Worker);

/// `input` receives interleaved samples and answers whether they are being recorded.
/// `failed` is called once if the sound server or the microphone goes away.
pub fn record(
    source: &str,
    sample_rate: u32,
    channels: u16,
    input: impl FnMut(&[f32]) -> bool + Send + 'static,
    failed: impl FnOnce(String) + Send + 'static,
) -> Result<RecordStream> {
    start(
        Connection::open()?,
        source,
        None,
        sample_rate,
        channels,
        input,
        failed,
    )
}

/// Records what the computer plays, or only what one app plays.
pub fn record_playing(
    app: Option<&str>,
    sample_rate: u32,
    channels: u16,
    input: impl FnMut(&[f32]) -> bool + Send + 'static,
    failed: impl FnOnce(String) + Send + 'static,
) -> Result<RecordStream> {
    let playing = match app {
        Some(app) => Some(
            playing_apps()?
                .into_iter()
                .find(|(_, name)| name.eq_ignore_ascii_case(app.trim()))
                .with_context(|| format!("{app} is not playing anything"))?
                .0,
        ),
        None => None,
    };
    start(
        Connection::open()?,
        "@DEFAULT_MONITOR@",
        playing,
        sample_rate,
        channels,
        input,
        failed,
    )
}

/// The number and program name of every sound being played.
pub fn playing_apps() -> Result<Vec<(u32, String)>> {
    let mut connection = Connection::open()?;
    let inputs: protocol::SinkInputInfoList = connection.ask(2, &Command::GetSinkInputInfoList)?;
    let name = |props: &Props| {
        let name = props
            .get(Prop::ApplicationProcessBinary)
            .or_else(|| props.get(Prop::ApplicationName))?;
        Some(
            String::from_utf8_lossy(name)
                .trim_end_matches('\0')
                .to_owned(),
        )
    };
    Ok(inputs
        .iter()
        .filter_map(|input| Some((input.index, name(&input.props)?)))
        .filter(|(_, name)| !name.to_lowercase().starts_with("smalltalkai"))
        .collect())
}

fn packet(milliseconds: u32, sample_rate: u32, channels: u16) -> BufferAttr {
    BufferAttr {
        fragment_size: sample_rate * milliseconds / 1000
            * u32::from(channels)
            * size_of::<f32>() as u32,
        ..Default::default()
    }
}

fn start(
    mut connection: Connection,
    source: &str,
    playing: Option<u32>,
    sample_rate: u32,
    channels: u16,
    mut input: impl FnMut(&[f32]) -> bool + Send + 'static,
    failed: impl FnOnce(String) + Send + 'static,
) -> Result<RecordStream> {
    let channel_map = match channels {
        1 => ChannelMap::mono(),
        2 => ChannelMap::stereo(),
        _ => bail!("{channels} microphone channels"),
    };
    let flags = StreamFlags {
        adjust_latency: true,
        ..Default::default()
    };
    let stream: CreateRecordStreamReply = connection.ask(
        2,
        &Command::CreateRecordStream(RecordStreamParams {
            sample_spec: SampleSpec {
                format: SampleFormat::Float32Le,
                sample_rate,
                channels: channels as u8,
            },
            channel_map,
            source_name: Some(CString::new(source)?),
            direct_on_input_index: playing,
            buffer_attr: packet(IDLE_PACKET_MS, sample_rate, channels),
            flags,
            ..Default::default()
        }),
    )?;
    let socket = connection.wait_without_limit()?;
    let closing = Arc::new(AtomicBool::new(false));
    let closed = Arc::clone(&closing);
    let thread = std::thread::Builder::new()
        .name("microphone".into())
        .spawn(move || {
            let mut bytes = Vec::new();
            let mut samples = Vec::new();
            let mut was_recording = false;
            let mut run = || -> Result<()> {
                loop {
                    let packet_info = protocol::read_descriptor(&mut connection.reader)?;
                    let length = packet_info.length as usize;
                    ensure!(
                        length <= protocol::MAX_MEMBLOCKQ_LENGTH,
                        "oversized sound packet"
                    );
                    bytes.resize(length, 0);
                    connection.reader.read_exact(&mut bytes)?;
                    if packet_info.channel == u32::MAX {
                        let command =
                            Command::read_tag_prefixed(&mut bytes.as_slice(), connection.version);
                        if matches!(command, Ok((_, Command::RecordStreamKilled(_)))) {
                            bail!("the microphone was removed");
                        }
                        continue;
                    }
                    if packet_info.channel != stream.channel {
                        continue;
                    }
                    samples.clear();
                    samples.extend(
                        bytes
                            .as_chunks::<4>()
                            .0
                            .iter()
                            .map(|sample| f32::from_le_bytes(*sample)),
                    );
                    let recording = input(&samples);
                    if recording != was_recording {
                        was_recording = recording;
                        let milliseconds = if recording {
                            RECORDING_PACKET_MS
                        } else {
                            IDLE_PACKET_MS
                        };
                        connection.send(
                            LATER,
                            &Command::SetRecordStreamBufferAttr(SetRecordStreamBufferAttrParams {
                                index: stream.channel,
                                buffer_attr: packet(milliseconds, sample_rate, channels),
                                adjust_latency: true,
                                early_requests: false,
                            }),
                        )?;
                    }
                }
            };
            let result = run();
            if let (Err(error), false) = (result, closed.load(Ordering::Acquire)) {
                failed(format!("{error:#}"));
            }
        })?;
    Ok(RecordStream(Worker {
        socket,
        closing,
        thread: Some(thread),
    }))
}

/// Waits for microphones to come and go and for the default one to change.
/// Returns when the connection ends, which `opened` can make happen by closing its socket.
pub fn wait_for_source_changes(
    opened: impl FnOnce(UnixStream),
    mut changed: impl FnMut(),
) -> Result<()> {
    let mut connection = Connection::open()?;
    connection.send(
        2,
        &Command::Subscribe(SubscriptionMask::SOURCE | SubscriptionMask::SERVER),
    )?;
    opened(connection.wait_without_limit()?);
    // Something may have changed before the subscription.
    changed();
    loop {
        let (_, command) =
            protocol::read_command_message(&mut connection.reader, connection.version)?;
        match command {
            // A changed source is a volume or a stream that started; the list stays the same.
            Command::SubscribeEvent(event)
                if event.event_facility == SubscriptionEventFacility::Server
                    || event.event_type != SubscriptionEventType::Changed =>
            {
                changed();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;

    #[test]
    fn microphone_packets_follow_recording_and_removal_is_reported() {
        let (client, server) = UnixStream::pair().unwrap();
        let (requests, seen) = channel();
        let fake = std::thread::spawn(move || {
            let mut reader = BufReader::new(server.try_clone().unwrap());
            let mut server = server;
            let version = protocol::MAX_VERSION;
            let mut next = || protocol::read_command_message(&mut reader, version).unwrap();
            let (sequence, _) = next();
            let auth = AuthReply {
                version,
                ..Default::default()
            };
            protocol::write_reply_message(&mut server, sequence, &auth, version).unwrap();
            let (sequence, _) = next();
            let reply = SetClientNameReply { client_id: 1 };
            protocol::write_reply_message(&mut server, sequence, &reply, version).unwrap();
            let (sequence, command) = next();
            let Command::CreateRecordStream(params) = command else {
                panic!("{command:?}")
            };
            requests.send(params.buffer_attr.fragment_size).unwrap();
            let reply = CreateRecordStreamReply {
                channel: 7,
                ..Default::default()
            };
            protocol::write_reply_message(&mut server, sequence, &reply, version).unwrap();
            for value in [0.25_f32, 0.5] {
                protocol::write_memblock(&mut server, 7, &value.to_le_bytes(), 0).unwrap();
                let (_, command) = next();
                let Command::SetRecordStreamBufferAttr(params) = command else {
                    panic!("{command:?}")
                };
                assert_eq!(params.index, 7);
                requests.send(params.buffer_attr.fragment_size).unwrap();
            }
            protocol::write_command_message(
                &mut server,
                0,
                &Command::RecordStreamKilled(7),
                version,
            )
            .unwrap();
        });
        let (heard, samples) = channel();
        let (failed, failure) = channel();
        let connection = Connection::handshake(client, Vec::new()).unwrap();
        let stream = start(
            connection,
            "microphone",
            None,
            48_000,
            1,
            move |input| {
                heard.send(input.to_vec()).unwrap();
                input[0] < 0.4
            },
            move |error| failed.send(error).unwrap(),
        )
        .unwrap();
        assert!(failure.recv().unwrap().contains("removed"));
        fake.join().unwrap();
        drop(stream);
        assert_eq!(samples.iter().collect::<Vec<_>>(), [vec![0.25], vec![0.5]]);
        // 100 ms while idle, 20 ms while recording, and back.
        assert_eq!(seen.iter().collect::<Vec<_>>(), [19_200, 3_840, 19_200]);
    }
}
