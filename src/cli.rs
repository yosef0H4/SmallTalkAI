//! Non-interactive media commands. Service access is supplied by the host so
//! this module never loads speech models or sends text through a shell.
mod one_shot;
pub use one_shot::run_media;

use crate::admin::Feature;
use crate::infer::chunks::{next_chunk_end, pcm_energy, SAMPLE_RATE};
use crate::once::{Once, Wish};
use crate::transcript::{Format, Transcript};
use anyhow::{bail, Context, Result};
use clap::Subcommand;
use reader_core::one_time::ReadOptions;
use reader_core::processing::ProcessingMode;
use serde::Serialize;
use std::fs::File;
use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};

const MAX_TEXT_BYTES: usize = 1024 * 1024;

/// The narrow host boundary for media operations. Implementations should use
/// the existing capture and reader services rather than loading engines here.
pub trait Backend {
    fn saved_transcription_mode(&self) -> Result<ProcessingMode> {
        Ok(ProcessingMode::Chunked)
    }
    fn transcribe_wav(&mut self, wav: &Path, language: Option<&str>) -> Result<Transcript>;
    /// `output == None` requests playback through the installed reader service.
    fn speak_text(
        &mut self,
        text: &str,
        output: Option<&Path>,
        options: &ReadOptions,
    ) -> Result<()>;
    fn ocr_image(&mut self, image: &Path) -> Result<String>;
    /// The model that heard the last recording.
    fn heard(&self) -> Option<&crate::capture_cli::Heard> {
        None
    }
}

#[derive(Debug, Subcommand)]
pub enum MediaCommand {
    /// Transcribe audio or video files, and save the text and the time of every word next to them.
    Transcribe {
        /// One or more recordings or videos. The model is loaded once for all of them.
        #[arg(required = true, value_name = "FILE")]
        inputs: Vec<PathBuf>,
        /// The files to save. Captions (srt, vtt) and times need a model that gives them.
        #[arg(long, value_enum, value_delimiter = ',', default_value = "text,json")]
        save: Vec<Format>,
        /// Save the files in this folder instead of next to the recording. It is made if needed.
        #[arg(long, value_name = "FOLDER")]
        output_dir: Option<PathBuf>,
        /// Print the transcript without saving files.
        #[arg(long, conflicts_with_all = ["save", "output_dir"])]
        no_files: bool,
        /// Replace files from an earlier run instead of saving "name (2)".
        #[arg(long, conflicts_with = "no_files")]
        overwrite: bool,
        #[command(flatten)]
        wish: Wish,
        /// Override the saved mode (chunked or one-shot).
        #[arg(long)]
        processing_mode: Option<ProcessingMode>,
        /// Print a JSON object with the text, the times, the model and the saved files. With
        /// several recordings, each has its own line.
        #[arg(long)]
        json: bool,
    },
    /// Speak text, or save synthesized audio as a WAV file. The voice is the one of the settings.
    Speak {
        /// Text to speak (omit when using --file or --stdin).
        text: Option<String>,
        /// Read text from a UTF-8 file.
        #[arg(long, value_name = "PATH", conflicts_with_all = ["stdin", "text"])]
        file: Option<PathBuf>,
        /// Read text from standard input.
        #[arg(long, conflicts_with = "text")]
        stdin: bool,
        /// Save audio to a WAV file instead of reader playback.
        #[arg(long, value_name = "PATH")]
        output: Option<PathBuf>,
        /// Play in the background and return after handing off the text.
        #[arg(long, conflicts_with = "output")]
        background: bool,
        #[command(flatten)]
        voice: Wish,
        /// Override the saved mode (chunked or one-shot).
        #[arg(long)]
        processing_mode: Option<ProcessingMode>,
    },
    /// Extract text from an image file.
    Ocr {
        /// The picture to read.
        image: PathBuf,
        #[command(flatten)]
        wish: Wish,
        /// Emit a JSON object containing the recognized text.
        #[arg(long)]
        json: bool,
    },
}

impl MediaCommand {
    /// The settings for this command, when it asks for others than the saved ones.
    fn settings(&self) -> Result<Option<Once>> {
        match self {
            Self::Transcribe { wish, .. } => wish.settings(Feature::Stt),
            Self::Ocr { wish, .. } => wish.settings(Feature::Ocr),
            // The model is chosen with the voice, which the running app can be asked for too.
            Self::Speak { voice, .. } => voice.preset(),
        }
    }
}

pub fn dispatch_media<B: Backend>(command: MediaCommand, backend: &mut B) -> Result<()> {
    match command {
        MediaCommand::Transcribe {
            inputs,
            save,
            output_dir,
            no_files,
            overwrite,
            wish,
            processing_mode,
            json,
        } => {
            let language = wish.language()?.map(|(code, _)| code);
            let wanted = if no_files { Vec::new() } else { save };
            transcribe_all(
                backend,
                &inputs,
                &Job {
                    wanted,
                    folder: output_dir,
                    overwrite,
                    language,
                    processing_mode,
                    json,
                },
            )
        }
        MediaCommand::Speak {
            text,
            file,
            stdin,
            output,
            voice,
            processing_mode,
            ..
        } => {
            let options = read_options(&voice, processing_mode)?;
            let text = speech_input(text, file, stdin)?;
            backend.speak_text(&text, output.as_deref(), &options)
        }
        MediaCommand::Ocr { image, json, .. } => {
            anyhow::ensure!(
                image.is_file(),
                "image file does not exist: {}",
                image.display()
            );
            let text = backend.ocr_image(&image)?;
            print_text(&text, json)
        }
    }
}

struct Job {
    wanted: Vec<Format>,
    /// Next to each recording without one.
    folder: Option<PathBuf>,
    overwrite: bool,
    language: Option<String>,
    processing_mode: Option<ProcessingMode>,
    json: bool,
}

/// One recording that fails does not stop the others.
fn transcribe_all<B: Backend>(backend: &mut B, inputs: &[PathBuf], job: &Job) -> Result<()> {
    // Found now and not after an hour of work.
    for input in inputs {
        anyhow::ensure!(
            input.is_file(),
            "input file does not exist: {}",
            input.display()
        );
    }
    if let Some(folder) = job.folder.as_ref().filter(|_| !job.wanted.is_empty()) {
        std::fs::create_dir_all(folder)
            .with_context(|| format!("creating the folder {}", folder.display()))?;
    }
    let alone = inputs.len() == 1;
    let mut saved = Vec::new();
    let mut failed = 0;
    for input in inputs {
        match transcribe_one(backend, input, job, alone, &mut saved) {
            Ok(()) => {}
            Err(error) if alone => return Err(error),
            Err(error) => {
                failed += 1;
                eprintln!("error: {}: {error:#}", input.display());
            }
        }
    }
    anyhow::ensure!(failed == 0, "{failed} of {} files failed", inputs.len());
    Ok(())
}

impl Job {
    fn folder<'a>(&'a self, input: &'a Path) -> &'a Path {
        let folder = self.folder.as_deref().or(input.parent());
        folder.unwrap_or(Path::new("."))
    }
}

fn transcribe_one<B: Backend>(
    backend: &mut B,
    input: &Path,
    job: &Job,
    alone: bool,
    before: &mut Vec<PathBuf>,
) -> Result<()> {
    let language = job.language.as_deref();
    let said = transcribe_file(backend, input, language, job.processing_mode, |_, _, _| {
        Ok(())
    })?;
    let files = job
        .wanted
        .iter()
        .filter_map(|&format| Some((format.extension(), said.write(format)?)))
        .collect::<Vec<_>>();
    let name = input.file_stem().unwrap_or_default().to_string_lossy();
    // Recordings that share a name do not replace each other.
    let replace = |path: &Path| job.overwrite && !before.iter().any(|one| one == path);
    let saved = crate::settings::save_files(job.folder(input), &name, &files, replace)?;
    before.extend(saved.iter().cloned());
    let heard = backend.heard();
    if job.json {
        let mut answer = said.json();
        answer["input"] = serde_json::json!(input);
        answer["files"] = serde_json::json!(saved);
        if let Some(heard) = heard {
            answer["model"] = serde_json::json!(heard.model);
            answer["runs_on"] = serde_json::json!(heard.runs_on);
        }
        println!("{answer}");
    } else if alone {
        println!("{}", said.text);
    } else if job.wanted.is_empty() {
        println!("== {} ==\n{}\n", input.display(), said.text);
    }
    if !job.json {
        for path in &saved {
            eprintln!("Saved {}", path.display());
        }
        if let Some(heard) = heard {
            eprintln!("Model: {} on {}", heard.model, heard.runs_on);
        }
    }
    if !said.timed() && !job.wanted.is_empty() {
        eprintln!("This speech model gives no times, so the files have none.");
    }
    anyhow::ensure!(
        files.len() == job.wanted.len(),
        "captions need a speech model that gives times"
    );
    Ok(())
}

/// Warnings are printed here.
fn read_options(wish: &Wish, processing_mode: Option<ProcessingMode>) -> Result<ReadOptions> {
    let voice = wish.voice()?.map(|voice| {
        for warning in &voice.warnings {
            eprintln!("warning: {warning}");
        }
        Box::new(voice.binding)
    });
    Ok(ReadOptions {
        processing_mode,
        voice,
    })
}

fn speech_input(text: Option<String>, file: Option<PathBuf>, stdin: bool) -> Result<String> {
    let text = match (text, file, stdin) {
        (Some(text), None, false) => text,
        (None, Some(path), false) => {
            let file = File::open(&path)
                .with_context(|| format!("opening text file {}", path.display()))?;
            read_limited(file, "text file")?
        }
        (None, None, true) => read_limited(io::stdin(), "stdin")?,
        (None, None, false) if !io::stdin().is_terminal() => read_limited(io::stdin(), "stdin")?,
        (None, None, false) => bail!("provide text, --file, or pipe text to stdin"),
        _ => bail!("provide exactly one of positional text, --file, or --stdin"),
    };
    anyhow::ensure!(text.len() <= MAX_TEXT_BYTES, "text exceeds 1 MiB");
    anyhow::ensure!(!text.trim().is_empty(), "text is empty");
    Ok(text)
}

/// Transcribes an audio or video file. `on_part` gets each new text, everything so far, and how
/// much of the recording is done, from 0 to 1. An error from it ends the work.
pub fn transcribe_file<B: Backend>(
    backend: &mut B,
    input: &Path,
    language: Option<&str>,
    mode: Option<ProcessingMode>,
    mut on_part: impl FnMut(&str, &Transcript, f64) -> Result<()>,
) -> Result<Transcript> {
    anyhow::ensure!(
        input.is_file(),
        "input file does not exist: {}",
        input.display()
    );
    let root =
        std::env::var_os(one_shot::WORKSPACE_ENV).map_or_else(std::env::temp_dir, Into::into);
    let folder = tempfile::Builder::new()
        .prefix("smalltalkai-media-")
        .tempdir_in(root)?;
    let wav = folder.path().join("audio.wav");
    // Android opens files with its own decoders, in Opener.kt.
    #[cfg(target_os = "android")]
    bail!("open the file in the app");
    #[cfg(not(target_os = "android"))]
    crate::media::to_wav(input, &wav)?;
    let mode = match mode {
        Some(mode) => mode,
        None => backend.saved_transcription_mode()?,
    };
    match mode {
        ProcessingMode::OneShot => {
            let said = backend.transcribe_wav(&wav, language)?;
            on_part(&said.text, &said, 1.0)?;
            Ok(said)
        }
        ProcessingMode::Chunked => {
            transcribe_chunks(backend, &wav, language, folder.path(), on_part)
        }
    }
}

fn read_limited(mut reader: impl Read, source: &str) -> Result<String> {
    let mut bytes = Vec::with_capacity(4096);
    reader
        .by_ref()
        .take((MAX_TEXT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .with_context(|| format!("reading {source}"))?;
    anyhow::ensure!(bytes.len() <= MAX_TEXT_BYTES, "text exceeds 1 MiB");
    String::from_utf8(bytes).context("text input is not valid UTF-8")
}

fn print_text(text: &str, json: bool) -> Result<()> {
    if json {
        #[derive(Serialize)]
        struct TextResult<'a> {
            text: &'a str,
        }
        println!("{}", serde_json::to_string(&TextResult { text })?);
    } else {
        println!("{text}");
    }
    Ok(())
}

/// Feed bounded, non-overlapping PCM ranges to the existing worker. Candidate
/// boundaries are the quietest 100 ms windows near each 25 second target.
/// Every source sample belongs to exactly one range; there is no overlap to
/// silently remove repeated words from adjacent recognition results.
fn transcribe_chunks<B: Backend>(
    backend: &mut B,
    source: &Path,
    language: Option<&str>,
    temp_dir: &Path,
    mut on_part: impl FnMut(&str, &Transcript, f64) -> Result<()>,
) -> Result<Transcript> {
    let mut wav = hound::WavReader::open(source).context("opening decoded WAV")?;
    let spec = wav.spec();
    let samples = u64::from(wav.duration());
    let mut take = |start: u64, count: u64| -> Result<Vec<i16>> {
        wav.seek(start as u32)?;
        let some = wav.samples::<i16>().take(count as usize);
        Ok(some.collect::<Result<_, _>>()?)
    };
    let seconds = |sample: u64| sample as f64 / f64::from(SAMPLE_RATE);
    let mut whole = Transcript::default();
    let path = temp_dir.join("part.wav");
    let mut start = 0;
    while start < samples {
        let end = next_chunk_end(start, samples, |offset, count| {
            Ok(pcm_energy(take(offset, count)?.into_iter()))
        })?;
        let mut part = hound::WavWriter::create(&path, spec)?;
        for sample in take(start, end - start)? {
            part.write_sample(sample)?;
        }
        part.finalize()?;
        let said = backend.transcribe_wav(&path, language)?;
        let text = said.text.trim().to_owned();
        whole.append(said, seconds(start), seconds(end));
        on_part(&text, &whole, end as f64 / samples as f64)?;
        start = end;
    }
    Ok(whole)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[derive(Default)]
    struct RecordingBackend {
        chunks: Vec<Vec<i16>>,
    }

    impl Backend for RecordingBackend {
        fn transcribe_wav(&mut self, wav: &Path, _language: Option<&str>) -> Result<Transcript> {
            let mut wav = hound::WavReader::open(wav)?;
            let samples = wav.samples::<i16>().collect::<Result<_, _>>()?;
            self.chunks.push(samples);
            Ok(Transcript::new(vec![crate::transcript::Segment {
                start: 1.0,
                end: 2.0,
                text: "chunk".into(),
                words: Vec::new(),
            }]))
        }

        fn speak_text(
            &mut self,
            _text: &str,
            _output: Option<&Path>,
            _options: &ReadOptions,
        ) -> Result<()> {
            Ok(())
        }

        fn ocr_image(&mut self, _image: &Path) -> Result<String> {
            Ok(String::new())
        }
    }

    fn write_test_wav(path: &Path, samples: &[i16]) {
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: SAMPLE_RATE,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut wav = hound::WavWriter::create(path, spec).unwrap();
        for &sample in samples {
            wav.write_sample(sample).unwrap();
        }
        wav.finalize().unwrap();
    }

    #[test]
    fn long_audio_is_partitioned_at_nearby_silence_without_losing_samples() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.wav");
        let silence_start = SAMPLE_RATE as usize * 25 - SAMPLE_RATE as usize / 10;
        let silence_end = silence_start + SAMPLE_RATE as usize / 5;
        let samples: Vec<i16> = (0..SAMPLE_RATE as usize * 61)
            .map(|index| {
                if (silence_start..silence_end).contains(&index) {
                    0
                } else {
                    900 + (index % 97) as i16
                }
            })
            .collect();
        write_test_wav(&source, &samples);

        let mut backend = RecordingBackend::default();
        let transcript =
            transcribe_chunks(&mut backend, &source, None, temp.path(), |_, _, _| Ok(())).unwrap();

        assert_eq!(backend.chunks.len(), 3);
        assert!(backend.chunks.iter().all(|chunk| chunk.len()
            <= SAMPLE_RATE as usize * crate::infer::chunks::MAX_CHUNK_SECONDS as usize));
        let first_end = backend.chunks[0].len();
        assert!((silence_start..=silence_end).contains(&first_end));
        let reconstructed: Vec<i16> = backend.chunks.into_iter().flatten().collect();
        assert_eq!(reconstructed, samples);
        assert_eq!(transcript.text, "chunk chunk chunk");
        // The times are those of the whole recording.
        assert_eq!(
            transcript.segments[1].start,
            first_end as f64 / 16_000.0 + 1.0
        );
    }

    #[test]
    fn short_audio_is_sent_as_one_unchanged_chunk() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("source.wav");
        let samples: Vec<i16> = (0..SAMPLE_RATE as usize * 3)
            .map(|sample| sample as i16)
            .collect();
        write_test_wav(&source, &samples);
        let mut backend = RecordingBackend::default();

        transcribe_chunks(&mut backend, &source, None, temp.path(), |_, _, _| Ok(())).unwrap();

        assert_eq!(backend.chunks, vec![samples]);
    }

    #[test]
    fn recordings_are_saved_in_a_new_folder_and_replace_only_earlier_runs() {
        let temp = tempfile::tempdir().unwrap();
        let (one, two) = (temp.path().join("a"), temp.path().join("b"));
        for folder in [&one, &two] {
            std::fs::create_dir(folder).unwrap();
            write_test_wav(&folder.join("talk.wav"), &[900; 1600]);
        }
        let output = temp.path().join("texts/new");
        let run = |inputs: &[PathBuf]| {
            let job = Job {
                wanted: vec![Format::Text],
                folder: Some(output.clone()),
                overwrite: true,
                language: None,
                processing_mode: None,
                json: false,
            };
            transcribe_all(&mut RecordingBackend::default(), inputs, &job)
        };
        let both = [one.join("talk.wav"), two.join("talk.wav")];
        for _ in 0..2 {
            run(&both).unwrap();
            // The second recording has the same name and does not replace the first.
            assert_eq!(std::fs::read_dir(&output).unwrap().count(), 2);
        }
        // One that is missing is found before any work is done.
        let error = run(&[both[0].clone(), temp.path().join("gone.wav")]);
        assert!(error.unwrap_err().to_string().contains("gone.wav"));
    }

    #[test]
    fn text_reader_enforces_limit_before_accepting_input() {
        let under_limit = vec![b'a'; MAX_TEXT_BYTES];
        assert_eq!(
            read_limited(Cursor::new(under_limit), "test input")
                .unwrap()
                .len(),
            MAX_TEXT_BYTES
        );
        let over_limit = vec![b'a'; MAX_TEXT_BYTES + 1];
        assert!(read_limited(Cursor::new(over_limit), "test input").is_err());
    }
}
