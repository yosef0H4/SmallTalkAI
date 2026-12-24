use crate::config::{replace_file_atomic, validate_model_filename, AppConfig};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const ENGLISH_Q8_SHA256: &str = "614feee3a990cf0e672b0314f4da0c80ae8da9094507f5ccb7c42e43b5fc5a12";
const ARABIC_Q8_SHA256: &str = "b0aa3f0f316551a45bbd76d1ac7674102a3b221d5fd8c4cd6cac1c2bc4ccce86";
/// The models recommended on every platform: a small one and a better one for each task.
/// The phone's Settings page reads the same file.
static RECOMMENDED: std::sync::LazyLock<Vec<Recommendation>> = std::sync::LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/recommended.json"))
        .expect("valid recommendations")
});

#[derive(serde::Deserialize)]
struct Recommendation {
    id: String,
    reason: String,
}

/// Why a model is recommended, if it is.
pub fn recommendation(id: &str) -> Option<&'static str> {
    RECOMMENDED
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.reason.as_str())
}

pub const DEFAULT_RECOMMENDED_MODEL: &str = "cohere-transcribe-2-nano-q8_0.gguf";
const ENGLISH_PARAKEET_MODEL: &str = "tdt_ctc-110m-q8_0.gguf";
#[derive(serde::Deserialize)]
struct CrispAsrModel {
    file: String,
    family: String,
    quant: String,
    size_mb: u32,
    languages: Vec<String>,
    url: String,
    sha256: String,
    tokenizer: Option<ModelCompanion>,
}

#[derive(serde::Deserialize)]
struct ModelCompanion {
    url: String,
    sha256: String,
}

static COHERE_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/cohere-models.json"))
        .expect("validated Cohere model catalog")
});

static CRISPASR_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/crispasr-models.json"))
        .expect("validated CrispASR model catalog")
});

/// Models of several files, which come in one archive.
static SHERPA_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/sherpa-models.json"))
        .expect("validated Sherpa model catalog")
});
/// What the encoder's file is called in the archive.
const ENCODER: &str = "encoder.int8.onnx";
/// The other files in the archive, and what their names end with beside the encoder.
const PARTS: [(&str, &str); 3] = [
    ("decoder.onnx", "decoder.onnx"),
    ("joiner.int8.onnx", "joiner.onnx"),
    ("tokens.txt", "tokens.txt"),
];

fn sherpa_model(filename: &str) -> Option<&'static CrispAsrModel> {
    SHERPA_MODELS.iter().find(|model| model.file == filename)
}

/// The files that a model needs beside its own.
pub fn parts(model: &Path) -> Vec<PathBuf> {
    let filename = model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    if sherpa_model(filename).is_some() {
        PARTS.map(|(_, end)| model.with_extension(end)).into()
    } else if crispasr_model(filename).is_some_and(|model| model.tokenizer.is_some()) {
        vec![tokenizer_path(model)]
    } else {
        Vec::new()
    }
}

fn crispasr_model(filename: &str) -> Option<&'static CrispAsrModel> {
    COHERE_MODELS
        .iter()
        .chain(CRISPASR_MODELS.iter())
        .find(|model| model.file == filename)
}

pub(crate) fn is_model_filename(filename: &str) -> bool {
    filename.ends_with(".gguf")
        || crispasr_model(filename).is_some()
        || sherpa_model(filename).is_some()
}

fn tokenizer_path(model_path: &Path) -> PathBuf {
    model_path.with_extension("gguf.tokenizer.bin")
}

/// Whether the model writes each word as it is spoken, so that it hears sound only once.
pub fn streams(filename: &str) -> bool {
    sherpa_model(filename).is_some()
        || ["realtime_eou", "nemotron-3.5-asr-streaming"]
            .iter()
            .any(|family| filename.starts_with(family))
}

pub fn model_engine(filename: &str) -> &'static str {
    if crispasr_model(filename).is_some() {
        "crispasr"
    } else if sherpa_model(filename).is_some() {
        "sherpa"
    } else {
        "parakeet"
    }
}

/// Language passed to the model: the saved choice for one model, otherwise the
/// active keyboard language. Parakeet has no language input, and a language
/// the model does not know falls back to detection.
pub fn transcription_language(
    speech: &crate::config::SpeechConfig,
    route: &str,
    model: &Path,
) -> String {
    let filename = model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let language = match route {
        "single" | "idle" => speech.transcription_language.clone(),
        _ => reader_core::routing::primary(route),
    };
    let tag = format!("({language})");
    let supported = if let Some(model) = crispasr_model(filename) {
        model.languages.iter().any(|name| name.ends_with(&tag))
    } else {
        false
    };
    if supported {
        language
    } else {
        "auto".into()
    }
}
const LEMURA_ARABIC_MODEL: &str = "lemura-arabic-asr-lite-q8_0.gguf";
pub const ARABIC_Q8_URL: &str = "https://huggingface.co/yosef0H4/lemura-arabic-asr-lite-GGUF/resolve/main/lemura-arabic-asr-lite-q8_0.gguf";

pub fn pinned_model_sha256(filename: &str) -> Option<&'static str> {
    match filename {
        ENGLISH_PARAKEET_MODEL => Some(ENGLISH_Q8_SHA256),
        LEMURA_ARABIC_MODEL => Some(ARABIC_Q8_SHA256),
        _ => crispasr_model(filename)
            .or_else(|| sherpa_model(filename))
            .or_else(|| PARAKEET_MODELS.iter().find(|model| model.file == filename))
            .map(|model| model.sha256.as_str()),
    }
}

pub const BASE_URL: &str = "https://huggingface.co/mudler/parakeet-cpp-gguf/resolve/main";
pub const CATALOG_URL: &str = "https://huggingface.co/api/models/mudler/parakeet-cpp-gguf/tree/main?recursive=false&expand=false";

#[derive(Debug, Clone)]
pub struct ModelSpec {
    pub family: String,
    pub quant: String,
    pub file: String,
    pub size_mb: u32,
    pub recommended: bool,
    pub installed: bool,
    pub languages: Vec<String>,
    pub download_url: Option<String>,
}

static PARAKEET_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/parakeet-models.json"))
        .expect("validated Parakeet model catalog")
});

pub fn catalog() -> Vec<ModelSpec> {
    let (lemura, parakeet) = PARAKEET_MODELS
        .split_last()
        .expect("nonempty Parakeet model catalog");
    parakeet
        .iter()
        .chain(COHERE_MODELS.iter())
        .chain(CRISPASR_MODELS.iter())
        .chain(SHERPA_MODELS.iter())
        .chain(std::iter::once(lemura))
        .map(|model| ModelSpec {
            family: model.family.clone(),
            quant: model.quant.clone(),
            file: model.file.clone(),
            size_mb: model.size_mb,
            recommended: false,
            installed: false,
            languages: model.languages.clone(),
            download_url: Some(model.url.clone()),
        })
        .collect()
}

pub fn find_by_file(file: &str) -> Option<ModelSpec> {
    catalog().into_iter().find(|model| model.file == file)
}

fn catalog_cache_path() -> PathBuf {
    AppConfig::local_data_dir().join("model-catalog.json")
}
/// Files in the online repository and their sizes in bytes.
fn cached_catalog_files() -> BTreeMap<String, u64> {
    fs::read_to_string(catalog_cache_path())
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}
pub fn refresh_catalog_cache() -> Result<Vec<String>> {
    let raw = reqwest::blocking::get(CATALOG_URL)?
        .error_for_status()?
        .text()?;
    let entries: serde_json::Value = serde_json::from_str(&raw)?;
    let files = entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| Some((entry["path"].as_str()?, entry["size"].as_u64()?)))
        .filter(|(path, _)| path.ends_with(".gguf") && !path.contains('/'))
        .map(|(path, size)| (path.to_owned(), size))
        .collect::<BTreeMap<_, _>>();
    anyhow::ensure!(
        !files.is_empty(),
        "online model catalog did not contain GGUF files"
    );
    let path = catalog_cache_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_json::to_string_pretty(&files)? + "\n")?;
    Ok(files.into_keys().collect())
}
/// The online repository also hosts voice-activity, diarization and bundle files that are not
/// dictation models. Only new quantizations of families the app already supports are listed;
/// they inherit the family's languages. Anything else would have no language or size to show.
fn add_online_quantizations(
    models: &mut BTreeMap<String, ModelSpec>,
    files: BTreeMap<String, u64>,
) {
    let languages: BTreeMap<String, Vec<String>> = models
        .values()
        .map(|model| (model.family.clone(), model.languages.clone()))
        .collect();
    for (file, bytes) in files {
        if models.contains_key(&file) {
            continue;
        }
        let Some((family, quant)) = file
            .strip_suffix(".gguf")
            .and_then(|name| name.rsplit_once('-'))
        else {
            continue;
        };
        let Some(languages) = languages.get(family) else {
            continue;
        };
        models.insert(
            file.clone(),
            ModelSpec {
                family: family.into(),
                quant: quant.into(),
                size_mb: bytes.div_ceil(1_000_000) as u32,
                recommended: false,
                installed: false,
                languages: languages.clone(),
                download_url: Some(format!("{BASE_URL}/{file}")),
                file,
            },
        );
    }
}
pub fn catalog_for_config(config: &AppConfig) -> Vec<ModelSpec> {
    let mut models = BTreeMap::<String, ModelSpec>::new();
    for model in catalog() {
        models.insert(model.file.clone(), model);
    }
    add_online_quantizations(&mut models, cached_catalog_files());
    for file in installed_model_files(config) {
        models
            .entry(file.clone())
            .and_modify(|model| model.installed = true)
            .or_insert_with(|| ModelSpec {
                family: if file.starts_with("lemura-arabic-asr-lite-") {
                    "Lemura Arabic ASR Lite"
                } else {
                    "local"
                }
                .into(),
                quant: if file.ends_with("-q8_0.gguf") {
                    "q8_0"
                } else {
                    "unknown"
                }
                .into(),
                file: file.clone(),
                size_mb: fs::metadata(config.model_dir_path().join(&file))
                    .map(|metadata| (metadata.len() / 1_000_000) as u32)
                    .unwrap_or(0),
                recommended: false,
                installed: true,
                languages: if file.starts_with("lemura-arabic-asr-lite-") {
                    vec!["Arabic (ar)".into()]
                } else {
                    Vec::new()
                },
                download_url: None,
            });
    }
    models
        .into_values()
        .map(|mut model| {
            model.recommended = recommendation(&model.file).is_some();
            model
        })
        .collect()
}

pub fn installed_model_files(config: &AppConfig) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(config.model_dir_path()) {
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            if is_model_filename(&file)
                && entry.path().is_file()
                && parts(&entry.path()).iter().all(|part| part.is_file())
            {
                files.push(file);
            }
        }
    }
    files.sort();
    files.dedup();
    files
}

pub fn installed_models(config: &AppConfig) -> Vec<ModelSpec> {
    let mut installed = catalog_for_config(config)
        .into_iter()
        .filter(|model| model.installed)
        .collect::<Vec<_>>();
    installed.sort_by(|a, b| a.file.cmp(&b.file));
    installed
}

pub fn downloadable_models(config: &AppConfig) -> Vec<ModelSpec> {
    let mut models = catalog_for_config(config)
        .into_iter()
        .filter(|model| !model.installed)
        .collect::<Vec<_>>();
    models.sort_by(|a, b| {
        (
            !a.recommended,
            a.file != DEFAULT_RECOMMENDED_MODEL,
            a.size_mb,
            &a.file,
        )
            .cmp(&(
                !b.recommended,
                b.file != DEFAULT_RECOMMENDED_MODEL,
                b.size_mb,
                &b.file,
            ))
    });
    models
}

/// Synchronizes cancellation with the final atomic publish.
#[derive(Default)]
pub struct DownloadCancellation(std::sync::Mutex<DownloadState>);
#[derive(Default)]
struct DownloadState {
    cancelled: bool,
    finished: bool,
}
impl DownloadCancellation {
    pub fn cancel(&self) -> bool {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.finished {
            return false;
        }
        state.cancelled = true;
        true
    }
    pub fn is_cancelled(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .cancelled
    }
    pub fn finish(&self) -> bool {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.finished = true;
        state.cancelled
    }
}

pub fn download_model<F>(config: &AppConfig, filename: &str, on_progress: F) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    download_model_cancellable(
        config,
        filename,
        &DownloadCancellation::default(),
        on_progress,
    )
}

pub fn download_model_cancellable<F>(
    config: &AppConfig,
    filename: &str,
    cancellation: &DownloadCancellation,
    on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    validate_model_filename(filename)?;
    let spec = catalog_for_config(config)
        .into_iter()
        .find(|model| model.file == filename)
        .with_context(|| format!("unknown cached or local model: {filename}"))?;
    let dir = config.model_dir_path();
    fs::create_dir_all(&dir).with_context(|| format!("creating {}", dir.display()))?;
    let target = dir.join(&spec.file);
    if let Some(tokenizer) = crispasr_model(filename).and_then(|model| model.tokenizer.as_ref()) {
        download_from_url(
            &tokenizer.url,
            &tokenizer_path(&target),
            Some(&tokenizer.sha256),
            cancellation,
            false,
            |_, _| {},
        )?;
    }
    if target.is_file() && parts(&target).iter().all(|part| part.is_file()) {
        let mut state = cancellation
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(!state.cancelled, "download canceled");
        state.finished = true;
        return Ok(target);
    }
    let url = spec
        .download_url
        .as_deref()
        .context("this locally installed model has no published download source")?;
    if sherpa_model(filename).is_some() {
        let archive = target.with_extension("tar.bz2");
        download_from_url(
            url,
            &archive,
            pinned_model_sha256(filename),
            cancellation,
            false,
            on_progress,
        )?;
        let unpacked = unpack(&archive, &target, cancellation);
        let _ = fs::remove_file(&archive);
        return unpacked.map(|()| target);
    }
    download_from_url(
        url,
        &target,
        pinned_model_sha256(&spec.file),
        cancellation,
        true,
        on_progress,
    )
}

/// Takes the model's files out of its archive. The model counts as installed once all are there.
fn unpack(archive: &Path, target: &Path, cancellation: &DownloadCancellation) -> Result<()> {
    let folder = target.parent().context("the model has no folder")?;
    let staged = tempfile::tempdir_in(folder)?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(fs::File::open(archive)?));
    let names = || PARTS.iter().map(|(name, _)| *name).chain([ENCODER]);
    for entry in tar.entries()? {
        anyhow::ensure!(!cancellation.is_cancelled(), "download canceled");
        let mut entry = entry?;
        let path = entry.path()?.into_owned();
        let name = names().find(|name| path.file_name().is_some_and(|file| file == *name));
        if let Some(name) = name {
            entry.unpack(staged.path().join(name))?;
        }
    }
    for name in names() {
        anyhow::ensure!(
            staged.path().join(name).is_file(),
            "{name} is missing from the model"
        );
    }
    anyhow::ensure!(!cancellation.finish(), "download canceled");
    for (name, end) in PARTS {
        replace_file_atomic(&staged.path().join(name), &target.with_extension(end))?;
    }
    replace_file_atomic(&staged.path().join(ENCODER), target)
}

fn download_from_url(
    url: &str,
    target: &Path,
    expected_hash: Option<&str>,
    cancellation: &DownloadCancellation,
    finish: bool,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<PathBuf> {
    let part = target.with_extension("gguf.part");
    if !target.is_file() {
        let cancelled = || cancellation.is_cancelled();
        let hash = match crate::download::fetch(url, &part, &cancelled, &mut on_progress) {
            Ok(hash) => hash,
            Err(error) => {
                if cancelled() {
                    let _ = fs::remove_file(&part);
                }
                return Err(error);
            }
        };
        if expected_hash.is_some_and(|expected| expected != hash) {
            let _ = fs::remove_file(&part);
            anyhow::bail!("downloaded model checksum mismatch");
        }
    }
    let mut state = cancellation
        .0
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if state.cancelled {
        let _ = fs::remove_file(&part);
        anyhow::bail!("download canceled");
    }
    if !target.is_file() {
        replace_file_atomic(&part, target)
            .with_context(|| format!("renaming partial model to {}", target.display()))?;
    }
    state.finished = finish;
    Ok(target.to_path_buf())
}

pub fn remove_model(filename: &str) -> Result<AppConfig> {
    let _lock = crate::config::lock_config()?;
    let mut config = AppConfig::load()?;
    let path = AppConfig::config_path();
    remove_model_from(&mut config, filename, |next| next.save_to(&path))?;
    Ok(config)
}

fn remove_model_from(
    config: &mut AppConfig,
    filename: &str,
    save: impl FnOnce(&AppConfig) -> Result<()>,
) -> Result<()> {
    validate_model_filename(filename)?;
    anyhow::ensure!(
        catalog_for_config(config)
            .iter()
            .any(|model| model.file == filename),
        "model is not in the approved catalog"
    );
    let path = config.model_dir_path().join(filename);
    let mut next = config.clone();
    let speech = &mut next.speech;
    for assigned in std::iter::once(&mut speech.single_model_filename)
        .chain(speech.language_models.values_mut())
    {
        if assigned.as_deref() == Some(filename) {
            *assigned = None;
        }
    }
    anyhow::ensure!(!path.is_dir(), "model path is a directory");
    let mut files = vec![path.clone()];
    for part in parts(&path) {
        anyhow::ensure!(!part.is_dir(), "a part of the model is a directory");
        files.push(part);
    }
    crate::assets::remove_downloads(
        files,
        |path| fs::remove_file(path),
        || {
            if next.speech != config.speech {
                save(&next)?;
            }
            Ok(())
        },
    )?;
    *config = next;
    Ok(())
}

pub fn smoke_audio_path() -> PathBuf {
    crate::config::runtime_root()
        .join("fixtures")
        .join("parakeet-smoke.wav")
}
pub fn smoke_audio_path_for(language: crate::config::SpeechLanguage) -> PathBuf {
    match language {
        crate::config::SpeechLanguage::English => smoke_audio_path(),
        crate::config::SpeechLanguage::Arabic => crate::config::runtime_root()
            .join("fixtures")
            .join("asr")
            .join("arabic-sa.wav"),
    }
}
pub fn ensure_smoke_audio(path: &Path) -> Result<()> {
    anyhow::ensure!(
        path.exists(),
        "smoke-test WAV is missing: {}",
        path.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_stalled_download_removes_partial_and_never_publishes() {
        use std::io::{Read, Write};
        use std::net::TcpListener;
        use std::sync::{mpsc, Arc};
        use std::time::Duration;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let (release_tx, release_rx) = mpsc::channel();
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut request = [0; 4096];
            let _ = stream.read(&mut request).unwrap();
            stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1000\r\n\r\nx")
                .unwrap();
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("test.gguf");
        let cancellation = Arc::new(DownloadCancellation::default());
        let token = Arc::clone(&cancellation);
        let path = target.clone();
        let (progress_tx, progress_rx) = mpsc::channel();
        let (done_tx, done_rx) = mpsc::channel();
        let download = std::thread::spawn(move || {
            let result = download_from_url(
                &format!("http://{address}/model"),
                &path,
                None,
                &token,
                true,
                |_, _| {
                    let _ = progress_tx.send(());
                },
            );
            let _ = done_tx.send(result);
        });
        progress_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(cancellation.cancel());
        assert!(done_rx
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .is_err());
        assert!(!target.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
        release_tx.send(()).unwrap();
        server.join().unwrap();
        download.join().unwrap();
    }

    #[test]
    fn catalog_contains_default() {
        assert!(find_by_file("tdt_ctc-110m-f16.gguf").is_some());
    }
    #[test]
    fn arabic_model_is_downloadable_without_a_local_file() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let model = downloadable_models(&config)
            .into_iter()
            .find(|model| model.file == "lemura-arabic-asr-lite-q8_0.gguf")
            .unwrap();
        assert_eq!(model.languages, ["Arabic (ar)"]);
        assert!(!model.recommended);
        assert_eq!(model.download_url.as_deref(), Some(ARABIC_Q8_URL));
        assert_eq!(pinned_model_sha256(&model.file).unwrap().len(), 64);
        fs::write(temp.path().join(&model.file), b"fixture").unwrap();
        let installed = installed_models(&config)
            .into_iter()
            .find(|m| m.file == model.file)
            .unwrap();
        assert_eq!(installed.download_url, model.download_url);
        assert!(!installed.recommended);
    }
    #[test]
    fn online_files_only_add_quantizations_of_supported_families() {
        let mut models = catalog()
            .into_iter()
            .map(|model| (model.file.clone(), model))
            .collect::<BTreeMap<_, _>>();
        let before = models.len();
        let sibling = models["tdt-0.6b-v2-q8_0.gguf"].languages.clone();
        add_online_quantizations(
            &mut models,
            [
                "silero-vad-f16.gguf",
                "nemotron-3-diarization-q8_0.gguf",
                "parakeet-bundle-small.gguf",
                "phonon-2.5-q4_k.gguf",
                "not-a-model.bin",
                "tdt-0.6b-v2-q8_0.gguf",
                "tdt-0.6b-v2-q3_k.gguf",
            ]
            .map(|file| (file.to_owned(), 402_000_001))
            .into(),
        );
        assert_eq!(
            models.len(),
            before + 1,
            "only the new quantization is added"
        );
        let added = &models["tdt-0.6b-v2-q3_k.gguf"];
        assert_eq!(
            (added.family.as_str(), added.quant.as_str()),
            ("tdt-0.6b-v2", "q3_k")
        );
        assert_eq!(added.languages, sibling);
        assert_eq!(added.size_mb, 403);
        assert!(added
            .download_url
            .as_deref()
            .is_some_and(|url| url.ends_with("/tdt-0.6b-v2-q3_k.gguf")));
        assert!(models.values().all(|model| model.family != "online"));
    }
    #[test]
    fn catalog_preserves_legacy_families() {
        for file in [
            "tdt-0.6b-v2-f16.gguf",
            "tdt-1.1b-f16.gguf",
            "tdt_ctc-1.1b-f16.gguf",
        ] {
            assert!(find_by_file(file).is_some(), "missing {file}");
        }
    }
    #[test]
    fn transcription_language_uses_the_choice_or_keyboard_and_falls_back_to_auto() {
        let mut speech = crate::config::AppConfig::default().speech;
        let cohere = Path::new(DEFAULT_RECOMMENDED_MODEL);
        assert_eq!(transcription_language(&speech, "single", cohere), "auto");
        speech.transcription_language = "ar".into();
        assert_eq!(transcription_language(&speech, "single", cohere), "ar");
        assert_eq!(transcription_language(&speech, "en", cohere), "en");
        assert_eq!(transcription_language(&speech, "uk", cohere), "auto");
        speech.transcription_language = "uk".into();
        assert_eq!(transcription_language(&speech, "single", cohere), "auto");
        let parakeet = Path::new(ENGLISH_PARAKEET_MODEL);
        assert_eq!(transcription_language(&speech, "en", parakeet), "auto");
    }

    #[test]
    fn catalog_exposes_authoritative_language_metadata() {
        let english = find_by_file("tdt-0.6b-v2-f16.gguf").unwrap();
        assert_eq!(english.languages, ["English (en)"]);
        let multilingual = find_by_file("tdt-0.6b-v3-f16.gguf").unwrap();
        assert_eq!(multilingual.languages.len(), 25);
        assert!(multilingual
            .languages
            .iter()
            .any(|value| value == "Spanish (es)"));
        assert!(multilingual
            .languages
            .iter()
            .any(|value| value == "Ukrainian (uk)"));
    }
    #[test]
    fn recommends_a_small_and_a_better_model_on_all_devices() {
        use crate::config::InferenceDevice;

        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        for device in [InferenceDevice::Cpu, InferenceDevice::Gpu] {
            config.speech.inference_device = device;
            let models = downloadable_models(&config);
            assert_eq!(
                models
                    .iter()
                    .filter(|model| model.recommended)
                    .map(|model| model.file.as_str())
                    .collect::<Vec<_>>(),
                [
                    DEFAULT_RECOMMENDED_MODEL,
                    "cohere-transcribe-2-nano-q4_k.gguf"
                ]
            );
            let cohere_models = models
                .iter()
                .filter(|model| model.family.starts_with("Cohere Transcribe"))
                .collect::<Vec<_>>();
            assert_eq!(cohere_models.len(), 24);
            for model in cohere_models {
                assert!(model
                    .download_url
                    .as_deref()
                    .unwrap()
                    .starts_with("https://huggingface.co/cstr/cohere-transcribe-"));
                assert_eq!(pinned_model_sha256(&model.file).unwrap().len(), 64);
            }
            assert!(models
                .iter()
                .any(|model| model.file == "tdt_ctc-110m-q4_k.gguf"));
            assert!(models
                .iter()
                .any(|model| model.file == "tdt_ctc-110m-q5_k.gguf"));
        }
    }
    #[test]
    fn only_approved_names_are_downloadable() {
        assert!(find_by_file("..\\evil.gguf").is_none());
    }

    #[test]
    fn discovers_pinned_whisper_weights_and_requires_the_moonshine_tokenizer() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let whisper = "ggml-tiny-q5_1.bin";
        let moonshine = "moonshine-tiny-q4_k.gguf";
        let moonshine_path = temp.path().join(moonshine);
        fs::write(temp.path().join(whisper), []).unwrap();
        fs::write(temp.path().join("unrelated.bin"), []).unwrap();
        fs::write(&moonshine_path, []).unwrap();
        assert_eq!(model_engine(whisper), "crispasr");
        assert_eq!(installed_model_files(&config), [whisper]);

        let companion = tokenizer_path(&moonshine_path);
        fs::write(&companion, []).unwrap();
        assert_eq!(installed_model_files(&config), [whisper, moonshine]);
        remove_model_from(&mut config, moonshine, |_| Ok(())).unwrap();
        assert_eq!(installed_model_files(&config), [whisper]);
        assert!(!companion.exists());
    }
    #[test]
    fn a_model_of_several_files_is_unpacked_and_removed_as_one() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let file = SHERPA_MODELS[0].file.as_str();
        let target = temp.path().join(file);
        let archive = temp.path().join("model.tar.bz2");
        let write = |names: &[&str]| {
            let level = bzip2::Compression::fast();
            let file = fs::File::create(&archive).unwrap();
            let mut tar = tar::Builder::new(bzip2::write::BzEncoder::new(file, level));
            for name in names {
                let mut header = tar::Header::new_gnu();
                header.set_size(1);
                header.set_mode(0o644);
                tar.append_data(&mut header, format!("model/{name}"), &b"x"[..])
                    .unwrap();
            }
            tar.into_inner().unwrap().finish().unwrap();
        };
        write(&[ENCODER, "decoder.onnx"]);
        assert!(unpack(&archive, &target, &DownloadCancellation::default()).is_err());
        assert!(installed_model_files(&config).is_empty());

        write(&[
            ENCODER,
            "decoder.onnx",
            "joiner.int8.onnx",
            "tokens.txt",
            "README.md",
        ]);
        unpack(&archive, &target, &DownloadCancellation::default()).unwrap();
        fs::remove_file(&archive).unwrap();
        assert_eq!(installed_model_files(&config), [file]);
        assert_eq!(model_engine(file), "sherpa");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 4);
        remove_model_from(&mut config, file, |_| Ok(())).unwrap();
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 0);
    }
    #[test]
    fn installed_non_selected_model_can_be_removed() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        config.speech.single_model_filename = Some("tdt_ctc-110m-f16.gguf".into());
        let removable = "tdt_ctc-110m-q4_k.gguf";
        let path = temp.path().join(removable);
        fs::write(&path, b"fixture").unwrap();
        remove_model_from(&mut config, removable, |_| panic!("no assignments changed")).unwrap();
        assert!(!path.exists());
    }
    #[test]
    fn removal_clears_single_and_keyboard_assignments_and_rolls_back_on_save_error() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let selected = "tdt_ctc-110m-q8_0.gguf".to_owned();
        config.speech.single_model_filename = Some(selected.clone());
        config
            .speech
            .language_models
            .insert("fr".into(), Some(selected.clone()));
        config
            .speech
            .language_models
            .insert("en".into(), Some("tdt_ctc-110m-f16.gguf".into()));
        let path = temp.path().join(&selected);
        fs::write(&path, b"fixture").unwrap();
        assert!(remove_model_from(&mut config, &selected, |_| {
            anyhow::bail!("failed to save")
        })
        .is_err());
        assert!(path.exists());
        assert_eq!(
            config.speech.single_model_filename.as_ref(),
            Some(&selected)
        );

        let saved = temp.path().join("config.json");
        remove_model_from(&mut config, &selected, |next| next.save_to(&saved)).unwrap();
        assert!(!path.exists());
        let reloaded = AppConfig::load_from(&saved).unwrap();
        assert_eq!(reloaded.speech.single_model_filename, None);
        assert_eq!(reloaded.speech.language_models["fr"], None);
        assert_eq!(
            reloaded.speech.language_models["en"].as_deref(),
            Some("tdt_ctc-110m-f16.gguf")
        );
    }
}
