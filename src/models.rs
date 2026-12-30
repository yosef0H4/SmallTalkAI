use crate::config::{replace_file_atomic, validate_model_filename, AppConfig};
use anyhow::{Context, Result};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const ENGLISH_Q8_SHA256: &str = "614feee3a990cf0e672b0314f4da0c80ae8da9094507f5ccb7c42e43b5fc5a12";
/// The models recommended on every platform: a small one and a better one for each task. For voices, the best one,
/// which speaks English only, and the best one for all other languages.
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

static EARLYBIRD_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/earlybird-models.json"))
        .expect("validated Earlybird model catalog")
});
const EARLYBIRD: &str = ".safetensors";

/// Whether the engine of this app itself runs the model.
pub fn is_earlybird(model: &Path) -> bool {
    name_of(model).ends_with(EARLYBIRD)
}

/// The files that a model needs beside its own.
pub fn parts(model: &Path) -> Vec<PathBuf> {
    let filename = model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default();
    let needed = match with_languages(filename) {
        Some(model) => model.tokenizer.is_some(),
        None => crate::own_models::speech(model).is_some_and(|speech| speech.tokenizer),
    };
    if needed {
        vec![tokenizer_path(model)]
    } else {
        Vec::new()
    }
}

/// A model of an engine other than Parakeet.
fn with_languages(filename: &str) -> Option<&'static CrispAsrModel> {
    let own = EARLYBIRD_MODELS.iter().find(|model| model.file == filename);
    own.or_else(|| crispasr_model(filename))
}

fn crispasr_model(filename: &str) -> Option<&'static CrispAsrModel> {
    COHERE_MODELS
        .iter()
        .chain(CRISPASR_MODELS.iter())
        .find(|model| model.file == filename)
}

pub(crate) fn is_model_filename(filename: &str) -> bool {
    filename.ends_with(".gguf")
        || filename.ends_with(EARLYBIRD)
        || (filename.ends_with(".bin") && !filename.ends_with(".tokenizer.bin"))
}

pub(crate) fn tokenizer_path(model_path: &Path) -> PathBuf {
    model_path.with_extension("gguf.tokenizer.bin")
}

/// Whether the model writes each word as it is spoken, so that it hears sound only once.
pub fn streams(model: &Path) -> bool {
    let filename = name_of(model);
    ["realtime_eou", "nemotron-3.5-asr-streaming"]
        .iter()
        .any(|family| filename.starts_with(family))
        || is_earlybird(model)
        || (!catalogued(filename)
            && crate::own_models::speech(model).is_some_and(|speech| speech.streams))
}

fn name_of(model: &Path) -> &str {
    model
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or_default()
}
fn catalogued(filename: &str) -> bool {
    with_languages(filename).is_some() || PARAKEET_MODELS.iter().any(|model| model.file == filename)
}

/// The engine that runs a model: the one in the settings, the catalog's, or what the file says.
pub fn model_engine(speech: &crate::config::SpeechConfig, model: &Path) -> &'static str {
    let filename = name_of(model);
    if is_earlybird(model) {
        return "earlybird";
    }
    let chosen = speech.model_engines.get(filename);
    if let Some(engine) = crate::own_models::ENGINES
        .into_iter()
        .find(|engine| chosen.is_some_and(|chosen| chosen == engine))
    {
        return engine;
    }
    if crispasr_model(filename).is_some() {
        "crispasr"
    } else if catalogued(filename) {
        "parakeet"
    } else {
        crate::own_models::speech(model).map_or("parakeet", |speech| speech.engine)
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
    let filename = name_of(model);
    let language = match route {
        "single" | "idle" => speech.transcription_language.clone(),
        _ => reader_core::routing::primary(route),
    };
    let tag = format!("({language})");
    let supported = if let Some(model) = crispasr_model(filename) {
        model.languages.iter().any(|name| name.ends_with(&tag))
    } else {
        // Nothing says which languages an added file knows, so the choice is trusted.
        model_engine(speech, model) == "crispasr"
            && crate::own_models::speech(model).is_none_or(|own| own.multilingual != Some(false))
    };
    if supported && language != "auto" {
        language
    } else if filename.starts_with("canary-1b") {
        // It cannot detect the language and answers nothing without one.
        let usual = speech.fallback_language.clone().filter(|usual| {
            let tag = format!("({usual})");
            crispasr_model(filename)
                .is_some_and(|model| model.languages.iter().any(|name| name.ends_with(&tag)))
        });
        usual.unwrap_or_else(|| "en".into())
    } else {
        "auto".into()
    }
}

pub fn pinned_model_sha256(filename: &str) -> Option<&'static str> {
    match filename {
        ENGLISH_PARAKEET_MODEL => Some(ENGLISH_Q8_SHA256),
        _ => with_languages(filename)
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
    /// Added by hand; the catalog does not know it.
    pub own: bool,
}

static PARAKEET_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/parakeet-models.json"))
        .expect("validated Parakeet model catalog")
});

/// Where a speech model of the catalog comes from.
pub fn download_url(file: &str) -> Option<String> {
    let mut models = catalog().into_iter();
    models.find(|model| model.file == file)?.download_url
}

pub fn catalog() -> Vec<ModelSpec> {
    PARAKEET_MODELS
        .iter()
        .chain(COHERE_MODELS.iter())
        .chain(CRISPASR_MODELS.iter())
        .chain(EARLYBIRD_MODELS.iter())
        .map(|model| ModelSpec {
            family: model.family.clone(),
            quant: model.quant.clone(),
            file: model.file.clone(),
            size_mb: model.size_mb,
            recommended: false,
            installed: false,
            languages: model.languages.clone(),
            download_url: Some(model.url.clone()),
            own: false,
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
                own: false,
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
                family: file
                    .trim_end_matches(".gguf")
                    .trim_end_matches(".bin")
                    .to_owned(),
                quant: String::new(),
                file: file.clone(),
                size_mb: fs::metadata(config.model_dir_path().join(&file))
                    .map(|metadata| (metadata.len() / 1_000_000) as u32)
                    .unwrap_or(0),
                recommended: false,
                installed: true,
                languages: whisper_languages(&config.model_dir_path().join(&file)),
                download_url: None,
                own: true,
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

/// Whisper files say whether they know many languages. Others keep that to themselves.
fn whisper_languages(model: &Path) -> Vec<String> {
    let known = |file: &str| {
        crispasr_model(file)
            .map(|model| model.languages.clone())
            .unwrap_or_default()
    };
    match crate::own_models::speech(model).and_then(|speech| speech.multilingual) {
        Some(true) => known("ggml-tiny-q5_1.bin"),
        Some(false) => vec!["English (en)".into()],
        None => Vec::new(),
    }
}

/// Every speech file in the models folder. A file the catalog does not know is only listed when
/// an engine can open it.
pub fn installed_model_files(config: &AppConfig) -> Vec<String> {
    let mut files = Vec::new();
    if let Ok(entries) = fs::read_dir(config.model_dir_path()) {
        for entry in entries.flatten() {
            let file = entry.file_name().to_string_lossy().into_owned();
            let path = entry.path();
            if is_model_filename(&file)
                && path.is_file()
                && (catalogued(&file)
                    || config.speech.model_engines.contains_key(&file)
                    || crate::own_models::speech(&path).is_some())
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
    if let Some(tokenizer) = with_languages(filename).and_then(|model| model.tokenizer.as_ref()) {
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
    download_from_url(
        url,
        &target,
        pinned_model_sha256(&spec.file),
        cancellation,
        true,
        on_progress,
    )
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
            anyhow::bail!(crate::download::Changed);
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
    speech.model_engines.remove(filename);
    for assigned in std::iter::once(&mut speech.single_model_filename)
        .chain(speech.language_models.values_mut())
    {
        if assigned.as_deref() == Some(filename) {
            *assigned = None;
        }
    }
    for listener in next.listeners_mut() {
        if listener.model.as_deref() == Some(filename) {
            listener.model = None;
            listener.runtime = None;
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
            if next.speech != config.speech || next.listeners() != config.listeners() {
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
            .find(|model| model.file == "nemotron-3.5-asr-streaming-0.6b-q4_k.gguf")
            .unwrap();
        assert!(model.languages.iter().any(|name| name == "Arabic (ar)"));
        assert!(model.download_url.is_some());
        assert_eq!(pinned_model_sha256(&model.file).unwrap().len(), 64);
        fs::write(temp.path().join(&model.file), b"fixture").unwrap();
        let installed = installed_models(&config)
            .into_iter()
            .find(|m| m.file == model.file)
            .unwrap();
        assert_eq!(installed.download_url, model.download_url);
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

        let canary = Path::new("canary-1b-v2-q4_k.gguf");
        assert_eq!(transcription_language(&speech, "single", canary), "uk");
        speech.transcription_language = "auto".into();
        assert_eq!(transcription_language(&speech, "single", canary), "en");
        speech.fallback_language = Some("de".into());
        assert_eq!(transcription_language(&speech, "ar", canary), "de");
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
    fn earlybird_runs_on_its_own_engine_and_needs_its_words() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let file = crate::subtitles::GUESSES;
        let model = temp.path().join(file);
        fs::write(&model, b"fixture").unwrap();
        assert!(installed_model_files(&config).is_empty());
        fs::write(tokenizer_path(&model), b"fixture").unwrap();
        assert_eq!(installed_model_files(&config), [file]);
        assert!(streams(&model));
        // Whatever the settings say about it.
        let engines = &mut config.speech.model_engines;
        engines.insert(file.into(), "crispasr".into());
        let engine = model_engine(&config.speech, &model);
        let runtimes = reader_core::routing::registry().runtimes;
        let mut own = runtimes.iter().filter(|runtime| runtime.engine == engine);
        assert_eq!(own.next().unwrap().backend, "cpu");
        assert!(own.next().is_none());
        assert_eq!(pinned_model_sha256(file).unwrap().len(), 64);
        assert_eq!(transcription_language(&config.speech, "ar", &model), "auto");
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
        assert_eq!(model_engine(&config.speech, Path::new(whisper)), "crispasr");
        assert_eq!(installed_model_files(&config), [whisper]);

        let companion = tokenizer_path(&moonshine_path);
        fs::write(&companion, []).unwrap();
        assert_eq!(installed_model_files(&config), [whisper, moonshine]);
        remove_model_from(&mut config, moonshine, |_| Ok(())).unwrap();
        assert_eq!(installed_model_files(&config), [whisper]);
        assert!(!companion.exists());
    }
    #[test]
    fn an_added_file_gets_the_engine_it_needs() {
        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        let write = |file: &str, facts: &[(&str, &str)]| {
            fs::write(temp.path().join(file), crate::own_models::gguf(facts)).unwrap();
        };
        let kind = |kind| ("general.architecture", kind);
        write("mine.gguf", &[kind("canary")]);
        write("live.gguf", &[kind("parakeet"), ("parakeet.arch", "ctc")]);
        write("chat.gguf", &[kind("llama")]);
        write("words.gguf", &[kind("moonshine")]);
        assert_eq!(installed_model_files(&config), ["live.gguf", "mine.gguf"]);
        let engine = |config: &AppConfig, file: &str| {
            model_engine(&config.speech, &config.model_dir_path().join(file))
        };
        assert_eq!(engine(&config, "mine.gguf"), "crispasr");
        assert_eq!(engine(&config, "live.gguf"), "parakeet");
        // The settings have the last word, also about a file nobody recognizes.
        for file in ["live.gguf", "chat.gguf"] {
            let engines = &mut config.speech.model_engines;
            engines.insert(file.into(), "crispasr".into());
            assert_eq!(engine(&config, file), "crispasr");
        }
        assert!(installed_model_files(&config).contains(&"chat.gguf".into()));
        remove_model_from(&mut config, "chat.gguf", |_| Ok(())).unwrap();
        assert!(!config.speech.model_engines.contains_key("chat.gguf"));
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
        config.subtitles.model = Some(selected.clone());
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
        assert_eq!(reloaded.subtitles.model, None);
        assert_eq!(reloaded.speech.language_models["fr"], None);
        assert_eq!(
            reloaded.speech.language_models["en"].as_deref(),
            Some("tdt_ctc-110m-f16.gguf")
        );
    }
}
