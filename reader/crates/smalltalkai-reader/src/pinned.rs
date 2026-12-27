//! A sound output on Linux that stays on its device. When a device goes away, the sound server
//! moves its streams to another one, where the words may be heard by somebody else. This one asks
//! to be ended instead.
use anyhow::{Context, Result};
use futures::executor::block_on;
use futures::FutureExt;
use pulseaudio::protocol::{
    stream::{BufferAttr, StreamFlags},
    ChannelMap, PlaybackStreamParams, SampleFormat, SampleSpec,
};
use pulseaudio::{AsPlaybackSource, Client, PlaybackStream};
use std::ffi::CString;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::time::Duration;

pub(crate) const CHANNELS: usize = 2;
/// The server holds this much, as for other outputs of the app.
const AHEAD: Duration = Duration::from_millis(100);
/// Until a sample is heard, with what the device itself holds back.
pub(crate) const HEARD_AFTER: Duration = Duration::from_millis(200);

/// How soon it is known that the device is gone.
const LOOK_AGAIN: Duration = Duration::from_millis(400);

/// Plays until it is dropped.
pub(crate) struct Pinned {
    stream: PlaybackStream,
    /// Ends the thread that looks after it.
    _open: Sender<()>,
}

impl Pinned {
    /// `fill` writes the next samples, `ended` hears why the device is gone.
    pub(crate) fn open(
        sink: &str,
        rate: u32,
        mut fill: impl FnMut(&mut [f32]) + Send + 'static,
        ended: impl FnOnce(String) + Send + 'static,
    ) -> Result<Self> {
        const FRAME: usize = CHANNELS * size_of::<f32>();
        let client = Client::from_env(c"SmallTalkAI").context("connecting to the sound server")?;
        let ahead = (rate as f32 * AHEAD.as_secs_f32()) as usize * FRAME;
        let params = PlaybackStreamParams {
            sample_spec: SampleSpec {
                format: SampleFormat::Float32Le,
                channels: CHANNELS as u8,
                sample_rate: rate,
            },
            channel_map: ChannelMap::stereo(),
            sink_name: Some(CString::new(sink)?),
            buffer_attr: BufferAttr {
                max_length: ahead as u32,
                target_length: ahead as u32,
                minimum_request_length: ahead as u32 / 2,
                ..Default::default()
            },
            flags: StreamFlags {
                no_move: true,
                adjust_latency: true,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut samples = Vec::new();
        let source = move |bytes: &mut [u8]| {
            let whole = bytes.len() / FRAME * FRAME;
            samples.clear();
            samples.resize(whole / size_of::<f32>(), 0.0);
            fill(&mut samples);
            for (bytes, sample) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(&samples) {
                *bytes = sample.to_le_bytes();
            }
            whole
        };
        let stream = block_on(client.create_playback_stream(params, source.as_playback_source()))
            .context("opening the chosen sound output")?;
        let (open, closed) = channel::<()>();
        let playing = stream.clone();
        std::thread::Builder::new()
            .name("sound-output".into())
            .spawn(move || {
                // The library does not tell when the server ended a stream. Asking does.
                while closed.recv_timeout(LOOK_AGAIN) == Err(RecvTimeoutError::Timeout) {
                    if let Err(error) = block_on(playing.timing_info()) {
                        return ended(error.to_string());
                    }
                }
            })?;
        Ok(Self {
            stream,
            _open: open,
        })
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        let _ = self.stream.clone().delete().now_or_never();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    fn pactl(args: &[&str]) -> String {
        let output = Command::new("pactl").args(args).output().unwrap();
        assert!(output.status.success(), "pactl {args:?}");
        String::from_utf8(output.stdout).unwrap()
    }

    /// Run it with a sound server: `cargo test -p smalltalkai-reader pinned -- --ignored`.
    #[test]
    #[ignore = "needs a PulseAudio or PipeWire server and pactl"]
    fn a_device_that_leaves_ends_the_sound_instead_of_moving_it() {
        let sink = "smalltalkai_test_leaves";
        let module = pactl(&[
            "load-module",
            "module-null-sink",
            &format!("sink_name={sink}"),
        ]);
        let (played, first) = channel();
        let (told, ended) = channel();
        let output = Pinned::open(
            sink,
            48_000,
            move |samples| {
                samples.fill(0.0);
                let _ = played.send(());
            },
            move |error| told.send(error).unwrap(),
        );
        let heard = first.recv_timeout(Duration::from_secs(3));
        let streams = || pactl(&["list", "short", "sink-inputs"]).lines().count();
        let playing = streams();
        pactl(&["unload-module", module.trim()]);
        assert!(output.is_ok() && heard.is_ok());
        assert!(!ended
            .recv_timeout(Duration::from_secs(3))
            .unwrap()
            .is_empty());
        assert_eq!(streams(), playing - 1, "it plays on another device now");
    }
}
