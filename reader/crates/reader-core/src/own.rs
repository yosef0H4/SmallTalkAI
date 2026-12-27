//! Voices and image models that somebody added themselves: one folder each in `models/voices`
//! and `models/images`. What a folder holds is read from its files, so copying it there is enough.
use crate::paddle::{DetectionPreset, PaddleProfile};
use crate::routing::{Feature, Model};
use std::collections::BTreeMap;
use std::fmt;
use std::fs::{self, File};
use std::io::{BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

/// Why a folder cannot be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Problem {
    /// Nothing in it is a model of this kind.
    NotThis,
    /// It is one, without this file.
    Missing(&'static str),
    /// A kind of voice this app cannot speak with.
    Unsupported(String),
}
impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotThis => write!(f, "No model of this kind was found there"),
            Self::Missing(file) => write!(f, "The model needs {file} beside it"),
            Self::Unsupported(kind) => write!(f, "Voices of the kind {kind} are not supported"),
        }
    }
}
impl std::error::Error for Problem {}

fn group(feature: Feature) -> Option<&'static str> {
    match feature {
        Feature::Tts => Some("voices"),
        Feature::Ocr => Some("images"),
        Feature::Stt => None,
    }
}
/// Where the folders for `feature` are.
pub fn folder(feature: Feature) -> Option<PathBuf> {
    // A reader that works for one command has a data folder of its own, but no models there.
    let home = match std::env::var_os("SMALLTALKAI_HOME") {
        Some(home) => home.into(),
        None => crate::config::data_dir().parent()?.to_owned(),
    };
    Some(home.join("models").join(group(feature)?))
}
/// What the settings call the model in the folder `name`.
pub fn id(feature: Feature, name: &str) -> Option<String> {
    Some(format!("{}/{name}", group(feature)?))
}
/// Also true for a folder that is gone, so that settings which name it can still be read.
pub fn is_id(feature: Feature, id: &str) -> bool {
    directory(feature, id).is_some()
}
pub fn directory(feature: Feature, id: &str) -> Option<PathBuf> {
    let name = id.strip_prefix(group(feature)?)?.strip_prefix('/')?;
    let plain = !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':']);
    plain.then(|| folder(feature).map(|folder| folder.join(name)))?
}

/// Every complete model in the folders.
pub fn models() -> Vec<Model> {
    [Feature::Tts, Feature::Ocr]
        .into_iter()
        .flat_map(|feature| {
            let entries = folder(feature).and_then(|folder| fs::read_dir(folder).ok());
            let mut paths: Vec<_> = entries
                .into_iter()
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| path.is_dir())
                .collect();
            paths.sort();
            paths
                .into_iter()
                .filter_map(move |path| model(feature, &path))
        })
        .collect()
}
fn model(feature: Feature, path: &Path) -> Option<Model> {
    let name = path.file_name()?.to_str()?;
    let id = id(feature, name).filter(|id| is_id(feature, id))?;
    let mut model = Model {
        id,
        feature,
        engine: "sherpa".into(),
        label: name.to_owned(),
        languages: Vec::new(),
        // A full path stays itself when it is joined to the folder of the downloads.
        asset: path.to_str()?.to_owned(),
        paddle: None,
        voices: Vec::new(),
        own: true,
        private_only: false,
    };
    if feature == Feature::Tts {
        let voice = Voice::find(path, None).ok()?;
        if voice.kind == Kind::Phonon {
            model.engine = "phonon".into();
        }
        (model.languages, model.voices) = (voice.languages, voice.speakers);
        model.private_only = private_only(path);
    } else {
        model.engine = "paddleocr".into();
        model.paddle = Some(images(path).ok()?);
    }
    Some(model)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Kokoro,
    /// Piper, MMS, MeloTTS and Coqui voices.
    Vits,
    /// Gradium's Phonon, which has an engine of its own. See [`crate::phonon`].
    Phonon,
}
/// A voice as sherpa-onnx or Gradium publish them. All names are files in its folder.
#[derive(Debug, Clone, PartialEq)]
pub struct Voice {
    pub kind: Kind,
    pub model: String,
    /// Pronunciation rules of eSpeak.
    pub data: bool,
    /// Word lists, for voices that do not use eSpeak.
    pub lexicons: Vec<String>,
    /// How to read numbers and dates.
    pub rules: Vec<String>,
    /// Empty when the voice does not say, or knows many.
    pub languages: Vec<String>,
    /// One name for each speaker, empty when it has none.
    pub speakers: Vec<String>,
    /// How much louder to play it, so that it is as loud as others.
    pub gain_db: f32,
}
const TOKENS: &str = "tokens.txt";
const VOICES: &str = "voices.bin";
const DATA: &str = "espeak-ng-data";

impl Voice {
    /// `chosen` is the file somebody picked, for a folder that holds more than one.
    pub fn find(directory: &Path, chosen: Option<&str>) -> Result<Self, Problem> {
        if let Some(phonon) = crate::phonon::find(directory) {
            return phonon;
        }
        let names = names(directory);
        let mut candidates: Vec<&String> = names
            .iter()
            .filter(|name| name.ends_with(".onnx") && chosen.is_none_or(|chosen| chosen == *name))
            .collect();
        candidates.sort_by_key(|name| (name.contains("int8"), name.len()));
        let mut other = None;
        for name in candidates {
            let facts = metadata(&directory.join(name));
            let fact = |key: &str| facts.get(key).map(String::as_str).unwrap_or_default();
            let kind = match fact("model_type") {
                "kokoro" => Kind::Kokoro,
                kind if kind.contains("vits") => Kind::Vits,
                kind if kind.contains("tts") => {
                    other.get_or_insert(Problem::Unsupported(kind.to_owned()));
                    continue;
                }
                // Piper's own files do not say what they are, and lack the token list.
                "" if directory.join(format!("{name}.json")).is_file() => {
                    other.get_or_insert(Problem::Missing(TOKENS));
                    continue;
                }
                _ => continue,
            };
            let has = |file: &str| directory.join(file).exists();
            let needs_data = kind != Kind::Vits || fact("has_espeak") == "1";
            for (needed, file) in [
                (true, TOKENS),
                (kind != Kind::Vits, VOICES),
                (needs_data, DATA),
            ] {
                if needed && !has(file) {
                    return Err(Problem::Missing(file));
                }
            }
            let ending = |start: &str, end: &str| {
                names
                    .iter()
                    .filter(|name| name.starts_with(start) && name.ends_with(end))
                    .cloned()
                    .collect::<Vec<_>>()
            };
            let lexicons = match kind {
                // eSpeak reads the other languages, as with the Kokoro of the catalog.
                Kind::Kokoro => ending("lexicon-zh", ".txt"),
                _ => ending("lexicon", ".txt"),
            };
            let many = fact("language").contains("multi");
            let language = match crate::routing::primary(fact("voice")).as_str() {
                "cmn" => "zh".to_owned(),
                code => code.to_owned(),
            };
            let count = fact("n_speakers").parse().unwrap_or(1).clamp(1, 4096);
            let mut speakers: Vec<String> = fact("speaker_names")
                .split(',')
                .map(|name| name.trim().to_owned())
                .collect();
            if speakers.len() != count {
                speakers = vec![String::new(); count];
            }
            return Ok(Self {
                kind,
                model: name.clone(),
                data: needs_data,
                lexicons,
                rules: ending("", ".fst"),
                languages: (!many && !language.is_empty())
                    .then_some(language)
                    .into_iter()
                    .collect(),
                speakers,
                gain_db: fact("gain_db").parse().unwrap_or_default(),
            });
        }
        Err(other.unwrap_or(Problem::NotThis))
    }
    /// Everything of it that is worth copying.
    pub fn files(&self, directory: &Path) -> Vec<String> {
        if self.kind == Kind::Phonon {
            let mut files = crate::phonon::files(directory);
            files.push(self.model.clone());
            return files;
        }
        let mut files = vec![self.model.clone(), TOKENS.into()];
        if self.kind != Kind::Vits {
            files.push(VOICES.into());
        }
        if self.data {
            files.push(DATA.into());
        }
        files.extend(self.lexicons.iter().chain(&self.rules).cloned());
        files
    }
}

/// The two networks and the list of letters, told apart by their names.
pub fn images(directory: &Path) -> Result<PaddleProfile, Problem> {
    let names = names(directory);
    let network = |part: &str, other: &str| {
        names.iter().find(|name| {
            let name = name.to_lowercase();
            name.ends_with(".onnx") && name.contains(part) && !name.contains(other)
        })
    };
    let (detector, recognizer) = (network("det", "rec"), network("rec", "det"));
    let lists: Vec<_> = names.iter().filter(|name| name.ends_with(".txt")).collect();
    let dictionary = lists
        .iter()
        .find(|name| name.contains("dict") || name.contains("keys"))
        .or(lists.first().filter(|_| lists.len() == 1));
    let (detector, recognizer) = match (detector, recognizer) {
        (None, None) => return Err(Problem::NotThis),
        (None, _) => return Err(Problem::Missing("det.onnx")),
        (_, None) => return Err(Problem::Missing("rec.onnx")),
        (Some(detector), Some(recognizer)) => (detector, recognizer),
    };
    let dictionary = dictionary.ok_or(Problem::Missing("dict.txt"))?;
    let lower = detector.to_lowercase();
    Ok(PaddleProfile {
        detection_preset: match lower.contains("v6") {
            true if lower.contains("tiny") => DetectionPreset::V6Tiny,
            true => DetectionPreset::V6,
            false => DetectionPreset::Default,
        },
        reverse_arabic: letters_run_backwards(&directory.join(dictionary)),
        detector: detector.clone(),
        recognizer: recognizer.clone(),
        dictionary: (*dictionary).clone(),
    })
}

/// PaddleOCR's own Arabic models write right to left. Their list holds little else, unlike those
/// of the large models that read every script and need no help.
fn letters_run_backwards(dictionary: &Path) -> bool {
    let list = fs::read_to_string(dictionary).unwrap_or_default();
    list.lines().count() < 1000 && list.lines().any(|line| line == "ا")
}

/// Whether its makers forbid earning money with it, as the page that came with it says.
fn private_only(directory: &Path) -> bool {
    let page = fs::read_to_string(directory.join("README.md")).unwrap_or_default();
    let mut head = page.strip_prefix("---").unwrap_or_default().lines().skip(1);
    head.by_ref()
        .take_while(|line| *line != "---")
        .filter_map(|line| line.strip_prefix("license:"))
        .any(|license| license.split('-').any(|part| part.trim() == "nc"))
}

pub(crate) fn names(directory: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

/// What an ONNX file says about itself. The network in it is skipped, so this is quick.
fn metadata(path: &Path) -> BTreeMap<String, String> {
    let mut facts = BTreeMap::new();
    if let Ok(file) = File::open(path) {
        let length = file.metadata().map_or(0, |data| data.len());
        // A file that ends early or is something else has said all it can.
        let _ = read_metadata(&mut BufReader::new(file), length, &mut facts);
    }
    facts
}
fn read_metadata(
    file: &mut (impl Read + Seek),
    length: u64,
    facts: &mut BTreeMap<String, String>,
) -> std::io::Result<()> {
    const PROPERTIES: u64 = 14;
    let bad = || std::io::Error::from(std::io::ErrorKind::InvalidData);
    let mut at = file.stream_position()?;
    while at < length {
        let tag = varint(file)?;
        match tag & 7 {
            0 => {
                varint(file)?;
            }
            2 => {
                let size = varint(file)?;
                if tag >> 3 == PROPERTIES && size < 1 << 20 {
                    let mut bytes = vec![0; size as usize];
                    file.read_exact(&mut bytes)?;
                    if let Some((key, value)) = property(&bytes) {
                        facts.insert(key, value);
                    }
                } else {
                    let size = i64::try_from(size).map_err(|_| bad())?;
                    file.seek(SeekFrom::Current(size))?;
                }
            }
            _ => return Err(bad()),
        }
        at = file.stream_position()?;
    }
    Ok(())
}
fn property(mut bytes: &[u8]) -> Option<(String, String)> {
    let mut parts = [String::new(), String::new()];
    while !bytes.is_empty() {
        let tag = varint(&mut bytes).ok()?;
        let size = usize::try_from(varint(&mut bytes).ok()?).ok()?;
        let part = bytes.get(..size)?;
        *parts.get_mut((tag >> 3) as usize - 1)? = String::from_utf8_lossy(part).into_owned();
        bytes = &bytes[size..];
    }
    let [key, value] = parts;
    Some((key, value))
}
fn varint(file: &mut impl Read) -> std::io::Result<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let mut byte = [0];
        file.read_exact(&mut byte)?;
        value |= u64::from(byte[0] & 127) << shift;
        if byte[0] < 128 {
            return Ok(value);
        }
    }
    Err(std::io::ErrorKind::InvalidData.into())
}

/// A tiny ONNX file that says these things, for tests.
#[doc(hidden)]
pub fn fixture(facts: &[(&str, &str)]) -> Vec<u8> {
    // A version number, then 300 bytes in place of the network.
    let mut bytes = vec![8, 8, 7 << 3 | 2, 0xac, 2];
    bytes.extend([0; 300]);
    for (key, value) in facts {
        let mut entry = vec![1 << 3 | 2, key.len() as u8];
        entry.extend(key.bytes());
        entry.extend([2 << 3 | 2, value.len() as u8]);
        entry.extend(value.bytes());
        bytes.extend([14 << 3 | 2, entry.len() as u8]);
        bytes.extend(entry);
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_voice_is_known_by_what_its_file_says() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        let piper = [
            ("model_type", "vits"),
            ("voice", "ar"),
            ("has_espeak", "1"),
            ("n_speakers", "2"),
        ];
        fs::write(path.join("ar.onnx"), fixture(&piper)).unwrap();
        assert_eq!(Voice::find(path, None), Err(Problem::Missing(TOKENS)));
        fs::write(path.join(TOKENS), "_ 0").unwrap();
        assert_eq!(Voice::find(path, None), Err(Problem::Missing(DATA)));
        fs::create_dir(path.join(DATA)).unwrap();
        let voice = Voice::find(path, None).unwrap();
        assert_eq!((voice.kind, voice.speakers.len()), (Kind::Vits, 2));
        assert_eq!(voice.languages, ["ar"]);
        assert_eq!(voice.files(path), ["ar.onnx", TOKENS, DATA]);

        // The file that was picked, not the other one beside it.
        let kokoro = [
            ("model_type", "kokoro"),
            ("voice", "en-us"),
            ("n_speakers", "2"),
            ("speaker_names", "Ann,Bob"),
        ];
        fs::write(path.join("model.onnx"), fixture(&kokoro)).unwrap();
        fs::write(path.join(VOICES), "").unwrap();
        let voice = Voice::find(path, Some("model.onnx")).unwrap();
        assert_eq!(voice.kind, Kind::Kokoro);
        assert_eq!(voice.speakers, ["Ann", "Bob"]);
        assert_eq!(voice.languages, ["en"]);
    }

    #[test]
    fn a_phonon_folder_is_a_voice_with_its_speakers_and_terms() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("french");
        fs::create_dir_all(path.join("voices")).unwrap();
        let config = r#"{"flow_lm":{},"mimi":{},"languages":["fr"]}"#;
        fs::write(path.join("config.json"), config).unwrap();
        let missing = |file| Err(Problem::Missing(file));
        assert_eq!(Voice::find(&path, None), missing("model.q8.gguf"));
        fs::write(path.join("model.safetensors"), "").unwrap();
        assert_eq!(Voice::find(&path, None), missing("tokenizer.json"));
        for file in ["tokenizer.json", "default-voice.safetensors"] {
            fs::write(path.join(file), "").unwrap();
        }
        fs::write(path.join("voices/Jules.safetensors"), "").unwrap();
        fs::write(
            path.join("README.md"),
            "---\nlicense: mit\n---\ncc-by-nc-4.0",
        )
        .unwrap();
        let french = model(Feature::Tts, &path).unwrap();
        assert_eq!((&*french.engine, french.private_only), ("phonon", false));
        assert_eq!(french.languages, ["fr"]);
        assert_eq!(french.voices, ["default", "Jules"]);
        fs::write(
            path.join("README.md"),
            "---\nlanguage: fr\nlicense: cc-by-nc-4.0\n---\n",
        )
        .unwrap();
        assert!(model(Feature::Tts, &path).unwrap().private_only);
        let files = Voice::find(&path, None).unwrap().files(&path);
        for file in ["config.json", "voices", "README.md", "model.safetensors"] {
            assert!(files.iter().any(|kept| kept == file), "{file}");
        }
        // Another program's settings, which are no voice.
        fs::write(path.join("config.json"), r#"{"model_type":"bert"}"#).unwrap();
        assert_eq!(Voice::find(&path, None), Err(Problem::NotThis));
    }

    #[test]
    fn other_files_are_no_voice() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        assert_eq!(Voice::find(path, None), Err(Problem::NotThis));
        // A speech recognizer has the same file names, and a broken download has no end.
        let recognizer = fixture(&[("model_type", "sense_voice_ctc")]);
        fs::write(path.join("model.onnx"), recognizer).unwrap();
        fs::write(path.join("broken.onnx"), [8, 8, 58, 255, 255, 255, 1, 0]).unwrap();
        fs::write(path.join(TOKENS), "").unwrap();
        assert_eq!(Voice::find(path, None), Err(Problem::NotThis));
        let matcha = fixture(&[("model_type", "matcha-tts")]);
        fs::write(path.join("matcha.onnx"), matcha).unwrap();
        assert_eq!(
            Voice::find(path, None),
            Err(Problem::Unsupported("matcha-tts".into()))
        );
    }

    #[test]
    fn an_image_model_is_known_by_its_file_names() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path();
        assert_eq!(images(path), Err(Problem::NotThis));
        fs::write(path.join("arabic_PP-OCRv5_rec_mobile.onnx"), "").unwrap();
        assert_eq!(images(path), Err(Problem::Missing("det.onnx")));
        fs::write(path.join("ch_PP-OCRv6_tiny_det.onnx"), "").unwrap();
        assert_eq!(images(path), Err(Problem::Missing("dict.txt")));
        fs::write(path.join("LICENSE.txt"), "").unwrap();
        fs::write(path.join("ppocrv5_arabic_dict.txt"), "a\nا\nب\n").unwrap();
        let profile = images(path).unwrap();
        assert_eq!(profile.dictionary, "ppocrv5_arabic_dict.txt");
        assert_eq!(profile.detection_preset, DetectionPreset::V6Tiny);
        assert!(profile.reverse_arabic);
        // The worker is only given the folder, and must come to the same answer.
        assert_eq!(PaddleProfile::for_directory(path).unwrap(), profile);
    }

    #[test]
    fn an_id_never_leaves_the_folder() {
        assert!(is_id(Feature::Tts, "voices/my voice"));
        for bad in [
            "voices/",
            "voices/../x",
            "voices/..",
            "images/x",
            "kokoro",
            "voices/a:b",
        ] {
            assert!(!is_id(Feature::Tts, bad), "{bad}");
        }
    }
}
