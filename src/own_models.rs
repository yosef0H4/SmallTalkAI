//! Models that people bring themselves: what a file is, and putting it in the models folder.
//!
//! Each speech file fits exactly one engine and says so in its first bytes, so nobody has to
//! know which engine that is. Voices and image models are folders; see [`reader_core::own`].
use crate::config::AppConfig;
use crate::localization::{current, translate};
use anyhow::{Context, Result};
use reader_core::own::{self, Problem, Voice};
use reader_core::routing::Feature;
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

pub const ENGINES: [&str; 2] = ["parakeet", "crispasr"];

/// What the CrispASR of this app writes down, by the kind in the file. It also knows voices and
/// translators, which are no use here.
const CRISPASR: &[&str] = &[
    "ark-asr",
    "ark_asr",
    "arkasr",
    "canary",
    "canary-ctc",
    "canary-qwen",
    "canary_qwen",
    "cohere",
    "cohere-transcribe",
    "cohere-transcribe-v2",
    "data2vec",
    "data2vec-audio",
    "data2vec_audio",
    "dolphin",
    "fastconformer-ctc",
    "firered",
    "firered-asr",
    "firered_asr",
    "fun-asr",
    "fun_asr",
    "funasr",
    "gemma4_e2b",
    "gemma4e2b",
    "gigaam",
    "glm-asr",
    "glm_asr",
    "glmasr",
    "granite-nle",
    "granite-speech",
    "granite_nle",
    "granite_speech",
    "granitenle",
    "granitespeech",
    "haas",
    "haas-asr",
    "haas-ja",
    "haas_asr",
    "haas_ja",
    "higgs-audio-v3-stt",
    "higgs-stt",
    "higgs_stt",
    "hojo-asr",
    "hojo_asr",
    "hubert",
    "hubert-ctc",
    "jais-asr",
    "jais_asr",
    "kyutai-stt",
    "kyutai_stt",
    "kyutaistt",
    "mimo-asr",
    "mimo_asr",
    "moonshine",
    "moonshine-base",
    "moonshine-tiny",
    "moonshine_streaming",
    "moss-transcribe",
    "moss_transcribe",
    "nemotron",
    "nemotron-asr",
    "nemotron-streaming",
    "omniasr",
    "omniasr-300m",
    "omniasr-ctc",
    "omniasr-llm",
    "omniasr_ctc",
    "omniasr_llm",
    "paraformer",
    "parakeet",
    "parakeet-ja",
    "parakeet-tdt",
    "parakeet_ja",
    "qwen3-asr",
    "qwen3_asr",
    "qwen3asr",
    "sense-voice",
    "sense_voice",
    "sensevoice",
    "sensevoicesmall",
    "stt-fastconformer-ctc",
    "stt_fastconformer_ctc",
    "vibevoice",
    "vibevoice-asr",
    "vibevoice-asr-bitnet",
    "vibevoice-bitnet",
    "vibevoice_asr",
    "vibevoice_bitnet",
    "voxtral",
    "voxtral-4b",
    "voxtral4b",
    "voxtral_4b",
    "wav2vec2",
    "wav2vec2-ctc",
    "whisper",
];

/// What a speech file says about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Speech {
    pub engine: &'static str,
    /// Writes each word as it is spoken.
    pub streams: bool,
    /// Needs its list of words in a second file.
    pub tokenizer: bool,
    /// For Whisper: whether it knows more than English.
    pub multilingual: Option<bool>,
}
type Seen = BTreeMap<PathBuf, (Option<SystemTime>, u64, Option<Speech>)>;
/// Reads the start of a speech file, once for each version of it. None is anything else.
pub fn speech(path: &Path) -> Option<Speech> {
    static SEEN: LazyLock<Mutex<Seen>> = LazyLock::new(Default::default);
    let data = path.metadata().ok()?;
    let (saved, size) = (data.modified().ok(), data.len());
    let mut seen = SEEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some((before, length, answer)) = seen.get(path) {
        if (*before, *length) == (saved, size) {
            return *answer;
        }
    }
    let answer = File::open(path)
        .and_then(|file| read_speech(&mut BufReader::new(file)))
        .unwrap_or(None);
    seen.insert(path.to_owned(), (saved, size, answer));
    answer
}
fn read_speech(file: &mut (impl Read + Seek)) -> std::io::Result<Option<Speech>> {
    let crispasr = Speech {
        engine: "crispasr",
        streams: false,
        tokenizer: false,
        multilingual: None,
    };
    match &bytes::<4>(file)? {
        // Whisper's own format, which starts with the number of its tokens.
        b"lmgg" => {
            let tokens = u32::from_le_bytes(bytes(file)?);
            return Ok((51_864..53_000).contains(&tokens).then_some(Speech {
                multilingual: Some(tokens > 51_864),
                ..crispasr
            }));
        }
        b"GGUF" => {}
        _ => return Ok(None),
    }
    file.seek(SeekFrom::Current(4 + 8))?;
    let count = u64::from_le_bytes(bytes(file)?);
    let (mut kind, mut cpp, mut streams) = (String::new(), false, false);
    for _ in 0..count.min(4096) {
        let Ok(key) = string(file) else { break };
        let value = u32::from_le_bytes(bytes(file)?);
        match key.as_str() {
            "general.architecture" if value == STRING => {
                kind = string(file)?;
                // The rest only matters for telling the two kinds of Parakeet files apart.
                if kind != "parakeet" {
                    break;
                }
                continue;
            }
            "parakeet.arch" => cpp = true,
            "parakeet.streaming.chunk_size" => streams = true,
            _ => {}
        }
        if skip(file, value).is_err() {
            break;
        }
    }
    if cpp {
        return Ok(Some(Speech {
            engine: "parakeet",
            streams,
            ..crispasr
        }));
    }
    Ok(CRISPASR.contains(&kind.as_str()).then_some(Speech {
        tokenizer: matches!(
            kind.as_str(),
            "moonshine" | "moonshine-tiny" | "moonshine-base"
        ),
        ..crispasr
    }))
}
const STRING: u32 = 8;
const LIST: u32 = 9;
fn bytes<const N: usize>(file: &mut impl Read) -> std::io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}
fn string(file: &mut impl Read) -> std::io::Result<String> {
    let size = u64::from_le_bytes(bytes(file)?);
    if size > 1 << 20 {
        return Err(std::io::ErrorKind::InvalidData.into());
    }
    let mut text = vec![0; size as usize];
    file.read_exact(&mut text)?;
    Ok(String::from_utf8_lossy(&text).into_owned())
}
fn skip(file: &mut (impl Read + Seek), kind: u32) -> std::io::Result<()> {
    let width = |kind| match kind {
        0 | 1 | 7 => Some(1),
        2 | 3 => Some(2),
        4..=6 => Some(4),
        10..=12 => Some(8),
        _ => None,
    };
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let (kind, count) = match kind {
        LIST => (
            u32::from_le_bytes(bytes(file)?),
            u64::from_le_bytes(bytes(file)?),
        ),
        kind => (kind, 1),
    };
    if kind == STRING {
        for _ in 0..count {
            string(file)?;
        }
        return Ok(());
    }
    let size = width(kind).and_then(|width| count.checked_mul(width));
    let size = size.and_then(|size| i64::try_from(size).ok());
    file.seek_relative(size.ok_or_else(bad)?)
}

fn say(id: &str, args: &[(&str, &str)]) -> String {
    translate(current(), id, args)
}
fn refuse(problem: &Problem, feature: Feature) -> anyhow::Error {
    anyhow::anyhow!(match problem {
        Problem::NotThis if feature == Feature::Tts => say("own.not_voice", &[]),
        Problem::NotThis => say("own.not_images", &[]),
        Problem::Missing(file) => say("own.missing", &[("file", file)]),
        Problem::Unsupported(kind) => say("own.unsupported", &[("kind", kind)]),
    })
}

/// The folder people put models for `feature` in. It exists afterwards.
pub fn folder(feature: Feature) -> Result<PathBuf> {
    let path = match own::folder(feature) {
        Some(path) => path,
        None => AppConfig::load()?.model_dir_path(),
    };
    fs::create_dir_all(&path).with_context(|| format!("creating {}", path.display()))?;
    Ok(path)
}

/// Puts a downloaded model where the app looks for it, and returns its ID. The original stays.
///
/// `path` is a speech file, or for the others the model's folder, a file in it, or the archive
/// it was published as. `engine` is only for a speech file the app cannot place by itself.
pub fn add(feature: Feature, path: &Path, engine: Option<&str>) -> Result<String> {
    let path = path
        .canonicalize()
        .with_context(|| format!("opening {}", path.display()))?;
    match feature {
        Feature::Stt => add_speech(&path, engine),
        _ => {
            anyhow::ensure!(
                engine.is_none(),
                "Only speech files have an engine to choose"
            );
            add_folder(feature, &path)
        }
    }
}

fn add_speech(path: &Path, engine: Option<&str>) -> Result<String> {
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("the file has no readable name")?;
    let found = speech(path);
    let fits = path.is_file() && crate::models::is_model_filename(name);
    anyhow::ensure!(
        fits && (found.is_some() || engine.is_some()),
        say("own.not_speech", &[])
    );
    crate::config::validate_model_filename(name)?;
    let target = folder(Feature::Stt)?.join(name);
    let mut files = vec![(path.to_owned(), target.clone())];
    if found.is_some_and(|speech| speech.tokenizer) {
        let words = crate::models::tokenizer_path(path);
        let label = words.file_name().unwrap_or_default().to_string_lossy();
        anyhow::ensure!(words.is_file(), say("own.missing", &[("file", &label)]));
        files.insert(0, (words, crate::models::tokenizer_path(&target)));
    }
    let inside = target.canonicalize().is_ok_and(|target| target == path);
    if !inside {
        anyhow::ensure!(!target.exists(), say("own.exists", &[("name", name)]));
        for (from, to) in &files {
            place(from, to)?;
        }
    }
    AppConfig::update(|config| {
        match engine {
            Some(engine) => config
                .speech
                .model_engines
                .insert(name.to_owned(), engine.to_owned()),
            None => config.speech.model_engines.remove(name),
        };
        config.validate()
    })?;
    Ok(name.to_owned())
}

/// Takes no time and no space on the same drive. A file only gets its name when it is complete.
fn place(from: &Path, to: &Path) -> Result<()> {
    if to.exists() || fs::hard_link(from, to).is_ok() {
        return Ok(());
    }
    let part = crate::config::unique_atomic_temp_path(to);
    let copied = fs::copy(from, &part).and_then(|_| fs::rename(&part, to));
    copied.map_err(|error| {
        let _ = fs::remove_file(&part);
        anyhow::Error::new(error).context(format!("copying to {}", to.display()))
    })
}

fn add_folder(feature: Feature, path: &Path) -> Result<String> {
    let root = folder(feature)?;
    // Hidden, so nothing looks at it before it is complete.
    let staging = root.join(format!(".adding-{}", rand::random::<u64>()));
    let result = (|| {
        let format = path.is_file().then(|| archive(path)).flatten();
        let unpacked = staging.join("archive");
        let (directory, chosen) = if let Some(format) = format {
            fs::create_dir_all(&unpacked)?;
            crate::assets::unpack_file(format, path, &unpacked)?;
            // Published archives hold one folder.
            let inner = fs::read_dir(&unpacked)?
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir());
            let usable = |path: &PathBuf| files(feature, path, None).is_ok();
            let inner: Vec<_> = inner.collect();
            let directory = match &inner[..] {
                _ if usable(&unpacked) => unpacked.clone(),
                [only] => only.clone(),
                _ => inner
                    .iter()
                    .find(|path| usable(path))
                    .unwrap_or(&unpacked)
                    .clone(),
            };
            (directory, None)
        } else if path.is_dir() {
            (path.to_owned(), None)
        } else {
            let parent = path.parent().context("the file has no folder")?;
            let name = path.file_name().and_then(|name| name.to_str());
            (parent.to_owned(), name)
        };
        let files = files(
            feature,
            &directory,
            chosen.filter(|name| name.ends_with(".onnx")),
        )
        .map_err(|problem| refuse(&problem, feature))?;
        if directory.parent().map(Path::to_owned) == root.canonicalize().ok() {
            // Already where it belongs.
            return id_of(feature, &directory);
        }
        let named = match (format, chosen) {
            (Some(_), _) if directory == unpacked => stem(path),
            // A file in a folder with other things, like Downloads, gives its own name.
            (None, Some(_)) if feature == Feature::Tts => {
                let stem = stem(path);
                if ["model", "tokens", "voices"]
                    .iter()
                    .any(|plain| stem.starts_with(plain))
                {
                    stem_of(&directory)
                } else {
                    stem
                }
            }
            _ => stem_of(&directory),
        };
        let target = root.join(named.trim_start_matches('.'));
        let id = id_of(feature, &target)?;
        anyhow::ensure!(!target.exists(), say("own.exists", &[("name", &named)]));
        let ready = staging.join("ready");
        fs::create_dir_all(&ready)?;
        for file in files {
            copy(&directory.join(&file), &ready.join(&file))?;
        }
        fs::rename(&ready, &target).with_context(|| format!("creating {}", target.display()))?;
        Ok(id)
    })();
    let _ = fs::remove_dir_all(&staging);
    result
}
fn files(feature: Feature, path: &Path, chosen: Option<&str>) -> Result<Vec<String>, Problem> {
    if feature == Feature::Tts {
        Voice::find(path, chosen).map(|voice| voice.files())
    } else {
        own::images(path).map(|profile| profile.files().map(str::to_owned).to_vec())
    }
}
fn id_of(feature: Feature, path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|name| own::id(feature, name.to_str()?))
        .filter(|id| own::is_id(feature, id))
        .context("the folder has no usable name")
}
fn stem_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}
fn stem(path: &Path) -> String {
    let name = stem_of(path);
    let ends = [".tar.bz2", ".tar.gz", ".tgz", ".zip", ".onnx"];
    let short = ends.iter().find_map(|end| name.strip_suffix(end));
    short.unwrap_or(&name).to_owned()
}
fn archive(path: &Path) -> Option<&'static str> {
    let name = stem_of(path).to_lowercase();
    [
        (".tar.bz2", "tar_bz2"),
        (".tar.gz", "tar_gz"),
        (".tgz", "tar_gz"),
        (".zip", "zip"),
    ]
    .iter()
    .find(|(end, _)| name.ends_with(end))
    .map(|(_, format)| *format)
}
fn copy(from: &Path, to: &Path) -> Result<()> {
    if !from.is_dir() {
        return place(from, to);
    }
    fs::create_dir_all(to)?;
    for entry in fs::read_dir(from)? {
        let entry = entry?;
        copy(&entry.path(), &to.join(entry.file_name()))?;
    }
    Ok(())
}

/// The size of the files in a folder, without those in folders inside it.
pub fn size_mb(directory: &Path) -> u64 {
    let entries = fs::read_dir(directory).into_iter().flatten().flatten();
    let files = entries.filter_map(|entry| entry.metadata().ok());
    let bytes: u64 = files
        .filter(|data| data.is_file())
        .map(|data| data.len())
        .sum();
    bytes.div_ceil(1_000_000)
}

/// Whether `id` names a voice or an image model in the folder.
pub fn is_folder(id: &str) -> bool {
    [Feature::Tts, Feature::Ocr]
        .iter()
        .any(|feature| own::is_id(*feature, id))
}
/// Deletes an added voice or image model, and stops using it.
pub fn remove(id: &str) -> Result<()> {
    let directory = [Feature::Tts, Feature::Ocr]
        .iter()
        .find_map(|feature| own::directory(*feature, id))
        .context("Unknown model")?;
    anyhow::ensure!(directory.is_dir(), "Unknown model");
    let _lock = crate::config::lock_config()?;
    let config = AppConfig::load()?;
    let mut next = config.clone();
    for selection in [
        &mut next.reading.speech.selection,
        &mut next.reading.ocr.selection,
    ] {
        for binding in
            std::iter::once(&mut selection.single).chain(selection.languages.values_mut())
        {
            if binding.model.as_deref() == Some(id) {
                (binding.model, binding.voice) = (None, None);
            }
        }
    }
    crate::assets::remove_downloads(
        [directory],
        |path| fs::remove_dir_all(path),
        || {
            if next != config {
                next.save()?;
            }
            Ok(())
        },
    )
}

/// The start of a GGUF file that says these things, for tests.
#[cfg(test)]
pub(crate) fn gguf(facts: &[(&str, &str)]) -> Vec<u8> {
    let text = |text: &str| [&(text.len() as u64).to_le_bytes()[..], text.as_bytes()].concat();
    let mut file = b"GGUF\x03\0\0\0".to_vec();
    file.extend(0u64.to_le_bytes());
    file.extend((facts.len() as u64 + 2).to_le_bytes());
    // A list of words and a list of numbers come first, to be skipped.
    file.extend(text("words"));
    file.extend([LIST.to_le_bytes(), STRING.to_le_bytes()].concat());
    file.extend(2u64.to_le_bytes());
    file.extend([text("one"), text("two")].concat());
    file.extend(text("numbers"));
    file.extend([LIST.to_le_bytes(), 5u32.to_le_bytes()].concat());
    file.extend(3u64.to_le_bytes());
    file.extend([7; 12]);
    for (key, value) in facts {
        file.extend([text(key), STRING.to_le_bytes().to_vec(), text(value)].concat());
    }
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_speech_file_names_its_engine() {
        let engine = |bytes: Vec<u8>| {
            let read = read_speech(&mut std::io::Cursor::new(bytes)).unwrap_or(None);
            read.map(|speech| (speech.engine, speech.streams))
        };
        let arch = |name| ("general.architecture", name);
        assert_eq!(engine(gguf(&[arch("qwen3asr")])), Some(("crispasr", false)));
        // Both engines have Parakeet files, and neither can open those of the other.
        assert_eq!(
            engine(gguf(&[arch("parakeet"), ("parakeet.n_mels", "80")])),
            Some(("crispasr", false))
        );
        assert_eq!(
            engine(gguf(&[arch("parakeet"), ("parakeet.arch", "ctc")])),
            Some(("parakeet", false))
        );
        let live = [
            arch("parakeet"),
            ("parakeet.arch", "rnnt"),
            ("parakeet.streaming.chunk_size", "8"),
        ];
        assert_eq!(engine(gguf(&live)), Some(("parakeet", true)));
        // A chat model, a voice, an empty file and a web page saved by mistake.
        for other in [gguf(&[arch("llama")]), gguf(&[arch("kokoro")])] {
            assert_eq!(engine(other), None);
        }
        assert_eq!(engine(Vec::new()), None);
        assert_eq!(engine(b"<!doctype html>".to_vec()), None);
    }

    #[test]
    fn whisper_says_whether_it_knows_other_languages() {
        let whisper = |tokens: u32| {
            let file = [&b"lmgg"[..], &tokens.to_le_bytes()].concat();
            read_speech(&mut std::io::Cursor::new(file)).unwrap()
        };
        assert_eq!(whisper(51_864).unwrap().multilingual, Some(false));
        assert_eq!(whisper(51_866).unwrap().multilingual, Some(true));
        // The same first bytes as another old model format.
        assert!(whisper(32_000).is_none());
    }
}
