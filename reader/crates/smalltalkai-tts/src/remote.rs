//! Speech from an online service, tried again when the connection breaks.
use crate::local::{EngineState, Request};
use crate::{emit, request_budgets, Args, Job};
use anyhow::{bail, Context, Result};
use reader_core::wire::WorkerEvent;
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug)]
struct TransientRemoteError(String);

impl std::fmt::Display for TransientRemoteError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for TransientRemoteError {}

fn transient_remote_error(message: String) -> anyhow::Error {
    TransientRemoteError(message).into()
}

fn is_transient_remote_error(error: &anyhow::Error) -> bool {
    error.downcast_ref::<TransientRemoteError>().is_some()
}

fn run_local_fallback<T>(
    remote_error: anyhow::Error,
    enabled: bool,
    local: impl FnOnce() -> Result<T>,
) -> Result<T> {
    if enabled && is_transient_remote_error(&remote_error) {
        local().map_err(|local_error| {
            anyhow::anyhow!("remote speech failed ({remote_error}); local fallback unavailable or failed: {local_error}. Install the configured local speech runtime and model, or disable local fallback.")
        })
    } else {
        Err(remote_error)
    }
}

fn remote_stream(
    args: &Args,
    transport: (&reqwest::blocking::Client, std::time::Duration),
    text: &str,
    voice: &str,
    speed: f32,
    cancelled: &AtomicBool,
    mut emit: impl FnMut(&[i16], u32, u64, bool) -> Result<()>,
) -> Result<(u32, u64)> {
    let (client, request_timeout) = transport;
    anyhow::ensure!(
        args.format == "wav" || args.format == "pcm",
        "remote speech response format must be WAV or PCM"
    );
    let base = args
        .base_url
        .as_deref()
        .context("remote speech needs --base-url")?;
    let model = args
        .model
        .as_deref()
        .context("remote speech needs --model")?;
    let key = std::env::var("SMALLTALKAI_SPEECH_API_KEY").unwrap_or_default();
    let instructions = std::env::var(reader_core::provider_prompts::SPEECH_ENV).unwrap_or_default();
    reader_core::provider_prompts::validate(&instructions)?;
    let mut body = serde_json::json!({
        "model": model,
        "input": text,
        "voice": args.remote_voice.as_deref().unwrap_or(voice),
        "response_format": args.format,
        "speed": speed
    });
    if let Some(instructions) = reader_core::provider_prompts::speech(model, &instructions) {
        body["instructions"] = instructions.into();
    }
    let mut request = client
        .post(reader_core::provider_url::operation(base, "audio/speech")?)
        .json(&body);
    if !key.is_empty() {
        request = request.bearer_auth(&key)
    }
    let response = request.timeout(request_timeout).send().map_err(|error| {
        if error.is_timeout() || error.is_connect() {
            transient_remote_error(format!("connecting to remote speech provider: {error}"))
        } else {
            anyhow::Error::from(error).context("connecting to remote speech provider")
        }
    })?;
    let status = response.status();
    if !status.is_success() {
        let mut error_body = Vec::new();
        use std::io::Read;
        response
            .take(65_536)
            .read_to_end(&mut error_body)
            .context("reading speech provider rejection")?;
        let message = reader_core::provider_error::http_error(
            "speech provider",
            &status.to_string(),
            &error_body,
            &key,
        );
        if status.as_u16() == 429 || status.is_server_error() {
            return Err(transient_remote_error(message));
        }
        bail!(message)
    }
    let mut reader = response.take(64 * 1024 * 1024);
    let (rate, data_size) = if args.format == "pcm" {
        (24_000u32, None)
    } else {
        let mut riff = [0u8; 12];
        reader
            .read_exact(&mut riff)
            .map_err(|error| transient_io_error("speech response has no WAV header", error))?;
        anyhow::ensure!(
            &riff[0..4] == b"RIFF" && &riff[8..12] == b"WAVE",
            "speech provider response is not a RIFF WAV stream"
        );
        let mut rate = 0;
        let mut format = 0;
        let mut channels = 0;
        let mut bits = 0;
        let data_len = loop {
            let mut chunk = [0u8; 8];
            reader
                .read_exact(&mut chunk)
                .context("truncated WAV header")?;
            let len = u32::from_le_bytes(chunk[4..8].try_into().unwrap());
            if &chunk[0..4] == b"fmt " {
                anyhow::ensure!((16..=4096).contains(&len), "unsupported WAV format block");
                let mut fmt = vec![0u8; len as usize];
                reader.read_exact(&mut fmt)?;
                format = u16::from_le_bytes([fmt[0], fmt[1]]);
                channels = u16::from_le_bytes([fmt[2], fmt[3]]);
                rate = u32::from_le_bytes([fmt[4], fmt[5], fmt[6], fmt[7]]);
                bits = u16::from_le_bytes([fmt[14], fmt[15]]);
            } else if &chunk[0..4] == b"data" {
                break len;
            } else {
                let mut skip = reader.by_ref().take(len as u64);
                std::io::copy(&mut skip, &mut std::io::sink())?;
                if len % 2 == 1 {
                    let mut pad = [0];
                    reader.read_exact(&mut pad)?;
                }
            }
        };
        anyhow::ensure!(
            format == 1 && channels == 1 && bits == 16 && (8_000..=192_000).contains(&rate),
            "speech WAV must be mono 16-bit PCM with a supported sample rate"
        );
        (rate, Some(data_len))
    };
    let mut pending = Vec::<i16>::with_capacity(8192);
    let mut offset = 0u64;
    let mut total = 0u64;
    let mut raw = [0u8; 8192];
    let mut pending_byte = None;
    let mut remaining = data_size;
    loop {
        anyhow::ensure!(
            !cancelled.load(Ordering::Acquire),
            "remote speech synthesis canceled"
        );
        let max = remaining
            .map(|n| n.min(raw.len() as u32) as usize)
            .unwrap_or(raw.len());
        if max == 0 {
            break;
        }
        let n = reader
            .read(&mut raw[..max])
            .map_err(|error| transient_io_error("reading streamed speech audio", error))?;
        if n == 0 {
            break;
        }
        if let Some(value) = remaining.as_mut() {
            *value -= n as u32
        }
        let mut i = 0;
        if let Some(low) = pending_byte.take() {
            if n > 0 {
                pending.push(i16::from_le_bytes([low, raw[0]]));
                i = 1
            } else {
                pending_byte = Some(low)
            }
        }
        while i + 1 < n {
            pending.push(i16::from_le_bytes([raw[i], raw[i + 1]]));
            i += 2
        }
        if i < n {
            pending_byte = Some(raw[i]);
        }
        while pending.len() > 4096 {
            let packet: Vec<i16> = pending.drain(..4096).collect();
            total += packet.len() as u64;
            anyhow::ensure!(
                total <= rate as u64 * 30,
                "speech provider audio exceeds the 30-second unit limit"
            );
            emit(&packet, rate, offset, false)?;
            offset = total;
        }
        if remaining == Some(0) {
            break;
        }
    }
    anyhow::ensure!(
        pending_byte.is_none(),
        "speech provider returned odd-length PCM data"
    );
    if !pending.is_empty() {
        total += pending.len() as u64;
        anyhow::ensure!(
            total <= rate as u64 * 30,
            "speech provider audio exceeds the 30-second unit limit"
        );
        emit(&pending, rate, offset, true)?
    }
    anyhow::ensure!(total > 0, "speech provider returned no audio");
    Ok((rate, total))
}

fn transient_io_error(context: &str, error: std::io::Error) -> anyhow::Error {
    use std::io::ErrorKind;
    if matches!(
        error.kind(),
        ErrorKind::TimedOut
            | ErrorKind::Interrupted
            | ErrorKind::UnexpectedEof
            | ErrorKind::ConnectionReset
            | ErrorKind::ConnectionAborted
            | ErrorKind::BrokenPipe
    ) {
        transient_remote_error(format!("{context}: {error}"))
    } else {
        anyhow::Error::from(error).context(context.to_owned())
    }
}

fn remote_stream_with_retry(
    args: &Args,
    client: &reqwest::blocking::Client,
    text: &str,
    voice: &str,
    speed: f32,
    cancelled: &AtomicBool,
    mut emit: impl FnMut(&[i16], u32, u64, bool) -> Result<()>,
) -> Result<(u32, u64)> {
    use reader_core::request_budget::{RequestBudget, RequestStage};
    let budgets = request_budgets(args);
    let started = std::time::Instant::now();
    let mut budget = RequestBudget::new(started, true, budgets);
    budget.set_stage(RequestStage::LoadingModel, started);
    for attempt in 0..2 {
        anyhow::ensure!(
            !cancelled.load(Ordering::Acquire),
            "remote speech synthesis canceled"
        );
        let remaining = budget
            .deadline()
            .unwrap_or(started)
            .saturating_duration_since(std::time::Instant::now());
        if remaining.is_zero() {
            return Err(transient_remote_error(
                "speech request exceeded its configured timeout budget".into(),
            ));
        }
        let mut buffered = Vec::<(Vec<i16>, u32, u64, bool)>::new();
        let result = remote_stream(
            args,
            (client, remaining),
            text,
            voice,
            speed,
            cancelled,
            |samples, rate, offset, final_chunk| {
                buffered.push((samples.to_vec(), rate, offset, final_chunk));
                Ok(())
            },
        );
        match result {
            Ok(total) => {
                for (samples, rate, offset, final_chunk) in buffered {
                    emit(&samples, rate, offset, final_chunk)?;
                }
                return Ok(total);
            }
            Err(error) if attempt == 0 && is_transient_remote_error(&error) => {
                tracing::warn!(%error, "transient speech-provider failure; retrying once");
                std::thread::sleep(std::time::Duration::from_millis(200));
            }
            Err(error) => return Err(error),
        }
    }
    Err(transient_remote_error(
        "speech provider remained unavailable after bounded retry".into(),
    ))
}

/// Speaks online, or with the voice on this computer when that is wanted and the service is gone.
/// An error comes with its code.
pub fn speak_or_fall_back(
    args: &Args,
    client: &reqwest::blocking::Client,
    state: &mut EngineState,
    request: &Request<'_>,
    job: &Job<'_>,
) -> Result<(), (&'static str, anyhow::Error)> {
    let online = (|| {
        emit(&WorkerEvent::Ready {
            incarnation: job.id.into(),
            engine: "OpenAI-compatible speech".into(),
            device: "Remote provider".into(),
        })?;
        let send = |chunk: &[i16], rate, offset, last| job.send(chunk, rate, offset, last);
        remote_stream_with_retry(
            args,
            client,
            request.text,
            request.voice,
            request.speed,
            job.cancelled,
            send,
        )
        .map(|_| ())
    })();
    let Err(error) = online else { return Ok(()) };
    if job.cancelled.load(Ordering::Acquire) {
        return Ok(());
    }
    if !args.fallback_to_local || !is_transient_remote_error(&error) {
        return Err(("remote_speech_failed", error));
    }
    run_local_fallback(error, true, || {
        let args = Args {
            provider: args.fallback_provider.clone(),
            ..args.clone()
        };
        anyhow::ensure!(
            crate::local::speaks(&args.provider),
            "local speech fallback provider must be local_kokoro or local_supertonic"
        );
        let why = "Remote speech failed; using installed local model";
        state.speak(&args, request, job, Some(why))
    })
    .map_err(|error| ("speech_fallback_failed", error))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::path::PathBuf;
    use std::sync::mpsc;
    use std::thread;

    fn provider_503() -> (String, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                let mut byte = [0];
                while !request.ends_with(b"\r\n\r\n") {
                    stream.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let head = String::from_utf8_lossy(&request);
                let length = head
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                let mut body = vec![0; length];
                stream.read_exact(&mut body).unwrap();
                stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    .unwrap();
            }
        });
        (format!("http://{address}/v1"), server)
    }

    fn remote_args(base_url: String, fallback_to_local: bool) -> Args {
        Args {
            model_dir: PathBuf::new(),
            own_voice: false,
            runtime_dir: PathBuf::new(),
            device: "cpu".into(),
            threads: 2,
            library: None,
            webgpu: false,
            provider: "openai_compatible".into(),
            base_url: Some(base_url),
            model: Some("fixture-model".into()),
            remote_voice: Some("alloy".into()),
            format: "pcm".into(),
            fallback_to_local,
            fallback_provider: "local_kokoro".into(),
            request_connect_timeout_secs: 3,
            request_queue_timeout_secs: 30,
            request_cold_model_load_timeout_secs: 180,
            request_warm_model_load_timeout_secs: 30,
            request_warm_inference_timeout_secs: 60,
            request_stream_inactivity_timeout_secs: 60,
            request_total_timeout_secs: 300,
        }
    }

    fn remote_failure(args: &Args) -> anyhow::Result<()> {
        let client = reqwest::blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(request_budgets(args).connect)
            .build()?;
        remote_stream_with_retry(
            args,
            &client,
            "fixture text",
            "alloy",
            1.0,
            &AtomicBool::new(false),
            |_, _, _, _| Ok(()),
        )
        .map(|_| ())
    }

    #[test]
    fn pcm_response_streams_before_provider_finishes() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (sent_tx, sent_rx) = mpsc::channel();
        let (server_tx, server_rx) = mpsc::channel();
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            let mut byte = [0];
            while !head.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            let headers = String::from_utf8(head).unwrap();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap_or(0);
            let mut request_body = vec![0; content_length];
            stream.read_exact(&mut request_body).unwrap();
            assert!(serde_json::from_slice::<serde_json::Value>(&request_body).is_ok());
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n",
                )
                .unwrap();
            let first = vec![0x11; 8194];
            write!(stream, "{:x}\r\n", first.len()).unwrap();
            stream.write_all(&first).unwrap();
            stream.write_all(b"\r\n").unwrap();
            stream.flush().unwrap();
            server_tx.send(()).unwrap();
            sent_rx
                .recv_timeout(std::time::Duration::from_secs(3))
                .expect("worker should yield first PCM before response end");
            let last = [0x22; 2];
            write!(stream, "{:x}\r\n", last.len()).unwrap();
            stream.write_all(&last).unwrap();
            stream.write_all(b"\r\n0\r\n\r\n").unwrap();
        });
        let args = Args {
            model_dir: PathBuf::new(),
            own_voice: false,
            runtime_dir: PathBuf::new(),
            device: "cpu".into(),
            threads: 2,
            library: None,
            webgpu: false,
            provider: "openai_compatible".into(),
            base_url: Some(format!("http://{address}/v1")),
            model: Some("mock".into()),
            remote_voice: Some("alloy".into()),
            format: "pcm".into(),
            fallback_to_local: false,
            fallback_provider: "local_kokoro".into(),
            request_connect_timeout_secs: 3,
            request_queue_timeout_secs: 30,
            request_cold_model_load_timeout_secs: 180,
            request_warm_model_load_timeout_secs: 30,
            request_warm_inference_timeout_secs: 60,
            request_stream_inactivity_timeout_secs: 60,
            request_total_timeout_secs: 300,
        };
        let client = reqwest::blocking::Client::new();
        let cancelled = AtomicBool::new(false);
        let mut first = false;
        let mut final_packet = false;
        let (_, total) = remote_stream(
            &args,
            (&client, std::time::Duration::from_secs(3)),
            "hello",
            "alloy",
            1.0,
            &cancelled,
            |samples, rate, offset, last| {
                assert_eq!(rate, 24_000);
                if !first {
                    assert_eq!(samples.len(), 4096);
                    assert_eq!(offset, 0);
                    first = true;
                    server_rx
                        .recv_timeout(std::time::Duration::from_secs(3))
                        .unwrap();
                    sent_tx.send(()).unwrap();
                } else {
                    final_packet = last;
                    assert_eq!(offset, 4096);
                }
                Ok(())
            },
        )
        .unwrap();
        server.join().unwrap();
        assert!(first);
        assert!(final_packet);
        assert_eq!(total, 4098);
    }

    #[test]
    fn repeated_503_uses_local_speech_only_when_opted_in() {
        let (base_url, server) = provider_503();
        let args = remote_args(base_url, true);
        let remote_error = remote_failure(&args).unwrap_err();
        assert!(is_transient_remote_error(&remote_error));
        let output = run_local_fallback(remote_error, args.fallback_to_local, || {
            Ok("local speech fixture")
        })
        .unwrap();
        server.join().unwrap();
        assert_eq!(output, "local speech fixture");
    }

    #[test]
    fn repeated_503_does_not_use_local_speech_when_fallback_is_disabled() {
        let (base_url, server) = provider_503();
        let args = remote_args(base_url, false);
        let remote_error = remote_failure(&args).unwrap_err();
        let local_called = std::cell::Cell::new(false);
        assert!(
            run_local_fallback(remote_error, args.fallback_to_local, || {
                local_called.set(true);
                Ok("must not run")
            })
            .is_err()
        );
        server.join().unwrap();
        assert!(!local_called.get());
    }
}
