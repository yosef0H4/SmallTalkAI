use crate::config::{replace_file_atomic, validate_model_filename, AppConfig};
use anyhow::{Context, Result};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

const ENGLISH_Q8_SHA256: &str = "614feee3a990cf0e672b0314f4da0c80ae8da9094507f5ccb7c42e43b5fc5a12";
const ARABIC_Q8_SHA256: &str = "b0aa3f0f316551a45bbd76d1ac7674102a3b221d5fd8c4cd6cac1c2bc4ccce86";
pub const DEFAULT_RECOMMENDED_MODEL: &str = "cohere-transcribe-2-nano-q8_0.gguf";
const ENGLISH_PARAKEET_MODEL: &str = "tdt_ctc-110m-q8_0.gguf";
type CohereVariant = (&'static str, &'static str, u32, &'static str);

struct CohereFamily {
    name: &'static str,
    url: &'static str,
    languages: &'static [&'static str],
    variants: &'static [CohereVariant],
}

const COHERE_FAMILIES: &[CohereFamily] = &[
    CohereFamily {
        name: "Cohere Transcribe 2.0 Nano",
        url: "https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF/resolve/e6ea048e799a67d0d41085ccb48d72f34a6aaecb",
        languages: COHERE_LANGUAGES,
        variants: &[
            ("cohere-transcribe-2-nano-f16.gguf", "f16", 918, "c3dca05556a881d37d9af2aeeb0b0fe90b2c11be9fda668369522524887f824c"),
            ("cohere-transcribe-2-nano-q4_k.gguf", "q4_k", 283, "8371a9b6f043166d2775094de78bf070f949959abb5739be247c5300b8deb3b6"),
            ("cohere-transcribe-2-nano-q5_0.gguf", "q5_0", 338, "7e5210d82e3912b26619ab586479a6ba06025fe2bcc65570063792aab4d49b1b"),
            ("cohere-transcribe-2-nano-q5_k.gguf", "q5_k", 338, "3382370e11f8bc6bf69e98873af20fc8fdb04f30bdc57521640f740405f5acbe"),
            ("cohere-transcribe-2-nano-q6_k.gguf", "q6_k", 397, "77919e89a45e898e34c73c91a2cecf1d7376ff7aed42422776596a3b3753a968"),
            ("cohere-transcribe-2-nano-q8_0-dec-q4_k.gguf", "q8_0-dec-q4_k", 462, "e24f2d6a974075edad352e304a7a89bc05e4b0c81dd7f427146272beba9b9aed"),
            (DEFAULT_RECOMMENDED_MODEL, "q8_0", 504, "190d17c4cc5eb57cea55d4b8dae41ec1c033c6f7e8a7bd1efcd526d0cc4e9037"),
        ],
    },
    CohereFamily {
        name: "Cohere Transcribe 2.0",
        url: "https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF/resolve/22225efed010d41d55c7b6e188111088fab07be4",
        languages: COHERE_LANGUAGES,
        variants: &[
            ("cohere-transcribe-2-f16.gguf", "f16", 4304, "2b15a870c4db0a3777143ecb8679b48d27b3aed22b66b4b49a7371444a8f511a"),
            ("cohere-transcribe-2-q4_k-down-q5_k.gguf", "q4_k-down-q5_k", 1314, "0fb90b30b175b2febd6dd1f655fe9dafa7373d34c7e35afa5e64c08440f190bb"),
            ("cohere-transcribe-2-q4_k.gguf", "q4_k", 1251, "1d20179c4e6a1025b88be8b688e0fd3889064d81e78ba035c5dc9d1e1a722960"),
            ("cohere-transcribe-2-q5_0.gguf", "q5_0", 1517, "8d2d99e7e25647aba22f24abed561cf3effb0c8696d878bd81cb24a35c8b3d2d"),
            ("cohere-transcribe-2-q5_k.gguf", "q5_k", 1517, "f13ebce25f139a2cff7055b185a54238bc63f47f849ca41cedc5592a9761bb41"),
            ("cohere-transcribe-2-q6_k.gguf", "q6_k", 1799, "ec82474c15aaa0b071b58fdb94fb989224fd4d44b1916dbcd0038b8d11a35fc9"),
            ("cohere-transcribe-2-q8_0.gguf", "q8_0", 2313, "4f9e7fa9b5af1f4f993d6984f2218ffa38502a8578dc821f99aecefbea561820"),
        ],
    },
    CohereFamily {
        name: "Cohere Transcribe 03-2026",
        url: "https://huggingface.co/cstr/cohere-transcribe-03-2026-GGUF/resolve/4e98a8c31c95a92d651e60e3bfae4fe29fc6e026",
        languages: COHERE_LANGUAGES,
        variants: &[
            ("cohere-transcribe-q4_k.gguf", "q4_k", 1289, "116f4c4f7ff1b03997100d3a097e13fecd84350555b9979867b241cd6803e4f5"),
            ("cohere-transcribe-q5_0.gguf", "q5_0", 1738, "0ee052d15d7f7cbc6831c8816d64880347bd99289600aaaac1e33abf21d9deb6"),
            ("cohere-transcribe-q5_1.gguf", "q5_1", 1852, "8c16a55f62e65c47473b01affc965e7bcc7c9f33bbccced1a391b7d41e129753"),
            ("cohere-transcribe-q6_k.gguf", "q6_k", 1981, "36ba543ce576587aae88817351cfe122d1ad9e9cfcb5e11d1509ce26095e939d"),
            ("cohere-transcribe-q8_0.gguf", "q8_0", 2423, "e725a5ec9b5b9c0b7aba07b071753cae9b39ec3fbaf9f6a622c6810d5a11e3f4"),
            ("cohere-transcribe.gguf", "f16", 4136, "f38225c97dd8185823167cd5107370cda4bf7f77e5042cae7e254f1e6dabced4"),
        ],
    },
    CohereFamily {
        name: "Cohere Transcribe Arabic",
        url: "https://huggingface.co/cstr/cohere-transcribe-arabic-07-2026-GGUF/resolve/dfd6d279cd26c4a8862e5af601976e5c552e709e",
        languages: &["Arabic (ar)", "English (en)"],
        variants: &[
            ("cohere-transcribe-arabic-f16.gguf", "f16", 4136, "34cddbb4f68c87b64e2354ba5a08df1a5bf63ec18a981c15ff457ca9499a7e97"),
            ("cohere-transcribe-arabic-q4_k-imatrix.gguf", "q4_k-imatrix", 1510, "a8b64ca1273072a99645ba154d3ef52a64ec167a0beca316d7e094cd187e6d96"),
            ("cohere-transcribe-arabic-q4_k.gguf", "q4_k", 1510, "909f8167ae7da0d3d0f9debbdf6b36b897965236e00abc2bdf1ebc363850330f"),
            ("cohere-transcribe-arabic-q8_0.gguf", "q8_0", 2423, "06c8d0acc4350b325dc9677760601c7ac16281fc3c31b09960513b3bb99a2552"),
        ],
    },
];

fn cohere_variant(filename: &str) -> Option<(&'static CohereFamily, &'static CohereVariant)> {
    COHERE_FAMILIES.iter().find_map(|family| {
        family
            .variants
            .iter()
            .find(|variant| variant.0 == filename)
            .map(|variant| (family, variant))
    })
}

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

static CRISPASR_MODELS: LazyLock<Vec<CrispAsrModel>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/crispasr-models.json"))
        .expect("validated CrispASR model catalog")
});

fn crispasr_model(filename: &str) -> Option<&'static CrispAsrModel> {
    CRISPASR_MODELS.iter().find(|model| model.file == filename)
}

pub(crate) fn is_model_filename(filename: &str) -> bool {
    filename.ends_with(".gguf") || crispasr_model(filename).is_some()
}

fn tokenizer_path(model_path: &Path) -> PathBuf {
    model_path.with_extension("gguf.tokenizer.bin")
}

pub fn model_engine(filename: &str) -> &'static str {
    if cohere_variant(filename).is_some() || crispasr_model(filename).is_some() {
        "crispasr"
    } else {
        "parakeet"
    }
}

const COHERE_LANGUAGES: &[&str] = &[
    "Arabic (ar)",
    "Chinese (zh)",
    "Dutch (nl)",
    "English (en)",
    "French (fr)",
    "German (de)",
    "Greek (el)",
    "Italian (it)",
    "Japanese (ja)",
    "Korean (ko)",
    "Polish (pl)",
    "Portuguese (pt)",
    "Spanish (es)",
    "Vietnamese (vi)",
];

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
    let supported = if let Some((family, _)) = cohere_variant(filename) {
        family.languages.iter().any(|name| name.ends_with(&tag))
    } else if let Some(model) = crispasr_model(filename) {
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
        _ => cohere_variant(filename)
            .map(|(_, variant)| variant.3)
            .or_else(|| crispasr_model(filename).map(|model| model.sha256.as_str())),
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

const V3_LANGUAGES: &[&str] = &[
    "Bulgarian (bg)",
    "Croatian (hr)",
    "Czech (cs)",
    "Danish (da)",
    "Dutch (nl)",
    "English (en)",
    "Estonian (et)",
    "Finnish (fi)",
    "French (fr)",
    "German (de)",
    "Greek (el)",
    "Hungarian (hu)",
    "Italian (it)",
    "Latvian (lv)",
    "Lithuanian (lt)",
    "Maltese (mt)",
    "Polish (pl)",
    "Portuguese (pt)",
    "Romanian (ro)",
    "Slovak (sk)",
    "Slovenian (sl)",
    "Spanish (es)",
    "Swedish (sv)",
    "Russian (ru)",
    "Ukrainian (uk)",
];

fn languages_for_family(family: &str) -> Vec<String> {
    if family == "tdt-0.6b-v3" {
        V3_LANGUAGES
            .iter()
            .map(|language| (*language).into())
            .collect()
    } else {
        vec!["English (en)".into()]
    }
}
const FAMILIES: &[(&str, &[(&str, u32)])] = &[
    (
        "tdt_ctc-110m",
        &[
            ("f16", 268),
            ("q8_0", 178),
            ("q6_k", 156),
            ("q5_k", 143),
            ("q4_k", 131),
        ],
    ),
    (
        "realtime_eou_120m-v1",
        &[
            ("f16", 267),
            ("q8_0", 176),
            ("q6_k", 154),
            ("q5_k", 141),
            ("q4_k", 129),
        ],
    ),
    (
        "ctc-0.6b",
        &[
            ("f16", 1374),
            ("q8_0", 876),
            ("q6_k", 747),
            ("q5_k", 677),
            ("q4_k", 610),
        ],
    ),
    (
        "rnnt-0.6b",
        &[
            ("f16", 1403),
            ("q8_0", 904),
            ("q6_k", 777),
            ("q5_k", 706),
            ("q4_k", 640),
        ],
    ),
    (
        "tdt-0.6b-v2",
        &[
            ("f16", 1405),
            ("q8_0", 904),
            ("q6_k", 776),
            ("q5_k", 705),
            ("q4_k", 639),
        ],
    ),
    (
        "tdt-0.6b-v3",
        &[
            ("f16", 1441),
            ("q8_0", 941),
            ("q6_k", 813),
            ("q5_k", 742),
            ("q4_k", 676),
        ],
    ),
    (
        "ctc-1.1b",
        &[
            ("f16", 2396),
            ("q8_0", 1527),
            ("q6_k", 1302),
            ("q5_k", 1179),
            ("q4_k", 1063),
        ],
    ),
    (
        "rnnt-1.1b",
        &[
            ("f16", 2426),
            ("q8_0", 1555),
            ("q6_k", 1332),
            ("q5_k", 1208),
            ("q4_k", 1092),
        ],
    ),
    (
        "tdt-1.1b",
        &[
            ("f16", 2426),
            ("q8_0", 1555),
            ("q6_k", 1332),
            ("q5_k", 1208),
            ("q4_k", 1092),
        ],
    ),
    (
        "tdt_ctc-1.1b",
        &[
            ("f16", 2430),
            ("q8_0", 1559),
            ("q6_k", 1336),
            ("q5_k", 1212),
            ("q4_k", 1096),
        ],
    ),
];

pub fn catalog() -> Vec<ModelSpec> {
    FAMILIES
        .iter()
        .flat_map(|(family, quantizations)| {
            quantizations.iter().map(move |(quant, size_mb)| ModelSpec {
                family: (*family).to_owned(),
                quant: (*quant).to_owned(),
                file: format!("{family}-{quant}.gguf"),
                size_mb: *size_mb,
                recommended: false,
                installed: false,
                languages: languages_for_family(family),
                download_url: Some(format!("{BASE_URL}/{family}-{quant}.gguf")),
            })
        })
        .chain(COHERE_FAMILIES.iter().flat_map(|family| {
            family
                .variants
                .iter()
                .map(|&(file, quant, size_mb, _)| ModelSpec {
                    family: family.name.into(),
                    quant: quant.into(),
                    file: file.into(),
                    size_mb,
                    recommended: false,
                    installed: false,
                    languages: family
                        .languages
                        .iter()
                        .map(|language| (*language).into())
                        .collect(),
                    download_url: Some(format!("{}/{file}", family.url)),
                })
        }))
        .chain(CRISPASR_MODELS.iter().map(|model| ModelSpec {
            family: model.family.clone(),
            quant: model.quant.clone(),
            file: model.file.clone(),
            size_mb: model.size_mb,
            recommended: false,
            installed: false,
            languages: model.languages.clone(),
            download_url: Some(model.url.clone()),
        }))
        .chain(std::iter::once(ModelSpec {
            family: "Lemura Arabic ASR Lite".into(),
            quant: "q8_0".into(),
            file: "lemura-arabic-asr-lite-q8_0.gguf".into(),
            size_mb: 159,
            recommended: false,
            installed: false,
            languages: vec!["Arabic (ar)".into()],
            download_url: Some(ARABIC_Q8_URL.into()),
        }))
        .collect()
}
pub fn find_by_file(file: &str) -> Option<ModelSpec> {
    catalog().into_iter().find(|model| model.file == file)
}

#[derive(serde::Deserialize, serde::Serialize)]
pub struct PublishedWer {
    file: String,
    wer: f64,
    test: String,
    source: String,
    // Set only for multi-clip benchmarks of the catalog file.
    dataset: Option<String>,
}

static PUBLISHED_WER: LazyLock<Vec<PublishedWer>> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../assets/catalog/published-wer.json"))
        .expect("validated published WER catalog")
});

pub fn published_wer(file: &str) -> Option<&'static PublishedWer> {
    PUBLISHED_WER.iter().find(|result| result.file == file)
}

/// Benchmark identifier and published word error rate as a percentage.
pub fn benchmark_wer(file: &str) -> Option<(&'static str, f64)> {
    if let Some(result) = published_wer(file) {
        return result
            .dataset
            .as_deref()
            .map(|dataset| (dataset, result.wer));
    }

    // See the "WER all" column in each pinned GGUF model card:
    // https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF/blob/e6ea048e799a67d0d41085ccb48d72f34a6aaecb/README.md#word-error-rate-on-a-5010-clip-benchmark
    // https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF/blob/22225efed010d41d55c7b6e188111088fab07be4/README.md#word-error-rate-on-a-5010-clip-benchmark
    let cohere_score = match file {
        DEFAULT_RECOMMENDED_MODEL | "cohere-transcribe-2-nano-f16.gguf" => Some(5.97),
        "cohere-transcribe-2-nano-q5_0.gguf" => Some(5.99),
        "cohere-transcribe-2-nano-q5_k.gguf" => Some(6.01),
        "cohere-transcribe-2-f16.gguf"
        | "cohere-transcribe-2-q8_0.gguf"
        | "cohere-transcribe-2-q5_k.gguf" => Some(4.98),
        "cohere-transcribe-2-q6_k.gguf" => Some(4.99),
        "cohere-transcribe-2-q5_0.gguf" => Some(5.01),
        "cohere-transcribe-2-q4_k.gguf" | "cohere-transcribe-2-q4_k-down-q5_k.gguf" => Some(5.00),
        "cohere-transcribe-q8_0.gguf" => Some(6.58),
        _ => None,
    };
    if let Some(score) = cohere_score {
        return Some(("cohere_multilingual", score));
    }

    // parakeet.cpp v0.5.0, CPU with eight threads, 100 LibriSpeech test-clean clips.
    let (family, quant) = file.strip_suffix(".gguf")?.rsplit_once('-')?;
    let index = match quant {
        "f16" => 0,
        "q8_0" => 1,
        "q6_k" => 2,
        "q5_k" => 3,
        "q4_k" => 4,
        _ => return None,
    };
    let scores = match family {
        "tdt_ctc-110m" => [3.456, 3.610, 3.567, 3.477, 2.892],
        "realtime_eou_120m-v1" => [10.922, 11.311, 10.925, 11.093, 11.064],
        "ctc-0.6b" => [4.326, 4.326, 4.351, 4.351, 4.009],
        "rnnt-0.6b" => [4.411, 4.411, 4.403, 4.382, 4.254],
        "tdt-0.6b-v2" => [3.712, 3.746, 3.777, 3.721, 3.846],
        "tdt-0.6b-v3" => [3.410, 3.410, 3.278, 3.362, 3.463],
        "ctc-1.1b" => [4.752, 4.752, 4.609, 4.590, 3.461],
        "rnnt-1.1b" => [4.263, 4.220, 4.217, 4.217, 4.217],
        "tdt-1.1b" => [2.505, 2.439, 2.439, 2.439, 2.401],
        "tdt_ctc-1.1b" => [2.554, 2.514, 2.561, 2.561, 2.524],
        _ => return None,
    };
    Some(("librispeech_clean", scores[index]))
}

fn catalog_cache_path() -> PathBuf {
    AppConfig::local_data_dir().join("model-catalog.json")
}
fn cached_catalog_files() -> Vec<String> {
    fs::read_to_string(catalog_cache_path())
        .ok()
        .and_then(|raw| serde_json::from_str::<Vec<String>>(&raw).ok())
        .unwrap_or_default()
}
pub fn refresh_catalog_cache() -> Result<Vec<String>> {
    let raw = reqwest::blocking::get(CATALOG_URL)?
        .error_for_status()?
        .text()?;
    let entries: serde_json::Value = serde_json::from_str(&raw)?;
    let mut files = entries
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("path").and_then(|value| value.as_str()))
        .filter(|path| path.ends_with(".gguf") && !path.contains('/'))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    files.sort();
    files.dedup();
    anyhow::ensure!(
        !files.is_empty(),
        "online model catalog did not contain GGUF files"
    );
    let path = catalog_cache_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    fs::write(&path, serde_json::to_string_pretty(&files)? + "\n")?;
    Ok(files)
}
/// The online repository also hosts voice-activity, diarization and bundle files that are not
/// dictation models. Only new quantizations of families the app already supports are listed;
/// they inherit the family's languages. Anything else would have no language or size to show.
fn add_online_quantizations(models: &mut BTreeMap<String, ModelSpec>, files: Vec<String>) {
    let languages: BTreeMap<String, Vec<String>> = models
        .values()
        .map(|model| (model.family.clone(), model.languages.clone()))
        .collect();
    for file in files {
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
                size_mb: 0,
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
            // Cohere covers Arabic as well, so it is the single recommendation.
            model.recommended = model.file == DEFAULT_RECOMMENDED_MODEL;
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
                && crispasr_model(&file)
                    .and_then(|model| model.tokenizer.as_ref())
                    .is_none_or(|_| tokenizer_path(&entry.path()).is_file())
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
    if target.is_file() {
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

fn download_from_url<F>(
    url: &str,
    target: &Path,
    expected_hash: Option<&str>,
    cancellation: &DownloadCancellation,
    finish: bool,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(u64, Option<u64>),
{
    {
        let mut state = cancellation
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        anyhow::ensure!(!state.cancelled, "download canceled");
        if target.is_file() {
            state.finished = finish;
            return Ok(target.to_path_buf());
        }
    }
    let partial = target.with_extension(format!("gguf.partial.{:016x}", rand::random::<u64>()));
    tracing::info!(%url, target = %target.display(), partial = %partial.display(), "model download begin");
    let result = (|| -> Result<u64> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        runtime.block_on(async {
            async fn cancelled(token: &DownloadCancellation) {
                while !token.is_cancelled() {
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
            }
            let client = reqwest::Client::new();
            let mut response = tokio::select! {
                _ = cancelled(cancellation) => anyhow::bail!("download canceled"),
                result = client.get(url).send() => result?.error_for_status()?,
            };
            let total = response.content_length();
            let mut output = fs::File::create(&partial)?;
            let mut hasher = Sha256::new();
            let mut downloaded = 0_u64;
            loop {
                let chunk = tokio::select! {
                    _ = cancelled(cancellation) => anyhow::bail!("download canceled"),
                    result = response.chunk() => result?,
                };
                let Some(chunk) = chunk else { break };
                output.write_all(&chunk)?;
                hasher.update(&chunk);
                downloaded += chunk.len() as u64;
                on_progress(downloaded, total);
            }
            output.flush()?;
            output.sync_all()?;
            if let Some(expected) = expected_hash {
                anyhow::ensure!(
                    format!("{:x}", hasher.finalize()) == expected,
                    "downloaded model checksum mismatch"
                );
            }
            let mut state = cancellation
                .0
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            anyhow::ensure!(!state.cancelled, "download canceled");
            replace_file_atomic(&partial, target)
                .with_context(|| format!("renaming partial model to {}", target.display()))?;
            state.finished = finish;
            Ok(downloaded)
        })
    })();
    match result {
        Ok(downloaded) => {
            tracing::info!(target = %target.display(), bytes = downloaded, "model download complete");
            Ok(target.to_path_buf())
        }
        Err(error) => {
            let _ = fs::remove_file(&partial);
            Err(error)
        }
    }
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
    if crispasr_model(filename).is_some_and(|model| model.tokenizer.is_some()) {
        let companion = tokenizer_path(&path);
        anyhow::ensure!(!companion.is_dir(), "model tokenizer path is a directory");
        files.push(companion);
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

/// How a file's WER relates to its family's leaderboard score.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WerEstimate {
    pub wer: f64,
    pub factor: f64,
    /// `measured` = the full-precision file the leaderboard scored,
    /// `benchmark` = a ratio measured on the model card for this exact file revision,
    /// `estimate` = a generic quantization heuristic.
    pub basis: &'static str,
}

/// Parameter count of a model family, in millions.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Params {
    pub millions: f64,
    /// `registry` = known for the family, `name` = read from the model name,
    /// `size` = guessed from the file size.
    pub basis: &'static str,
}

/// Families whose names do not state a parameter count.
const FAMILY_PARAMS: &[(&str, f64)] = &[
    ("Whisper Tiny", 39.0),
    ("Whisper Base", 74.0),
    ("Whisper Small", 244.0),
    ("Whisper Medium", 769.0),
    ("Whisper Large v3", 1550.0),
    ("Whisper Large v3 Turbo", 809.0),
    ("Moonshine Tiny", 27.0),
    ("Moonshine Base", 61.0),
    ("Cohere Transcribe 2.0 Nano", 450.0),
    ("Cohere Transcribe 2.0", 2000.0),
    ("Cohere Transcribe 03-2026", 2000.0),
    ("Cohere Transcribe", 2000.0),
    ("Cohere Transcribe Arabic", 2000.0),
    ("FireRedASR2 AED", 1100.0),
];

/// Reads a count such as `0.6B`, `110M` or `E2B` from a model name.
fn params_in_name(name: &str) -> Option<f64> {
    name.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
        .find_map(|token| {
            let token = token.to_ascii_lowercase();
            let token = token.strip_prefix('e').unwrap_or(&token);
            let (number, unit) = token.split_at(token.len().checked_sub(1)?);
            let scale = match unit {
                "b" => 1000.0,
                "m" => 1.0,
                _ => return None,
            };
            number
                .parse::<f64>()
                .ok()
                .filter(|_| number.chars().next().is_some_and(|c| c.is_ascii_digit()))
                .map(|count| count * scale)
        })
}

/// Parameter count for a file: the registry first, then the model name, then its size.
pub fn model_params(family: &str, file: &str, quant: &str, size_mb: u32) -> Params {
    if let Some((_, millions)) = FAMILY_PARAMS.iter().find(|(name, _)| *name == family) {
        return Params {
            millions: *millions,
            basis: "registry",
        };
    }
    if let Some(millions) = params_in_name(family).or_else(|| params_in_name(file)) {
        return Params {
            millions,
            basis: "name",
        };
    }
    let bits = quant_bits(quant).map_or(16.0, |(bits, _)| bits);
    Params {
        millions: (f64::from(size_mb) * 8.0 / bits).round(),
        basis: "size",
    }
}

/// Quantization level of a GGUF file as bits per weight and a quality tier.
fn quant_bits(quant: &str) -> Option<(f64, u8)> {
    let name = quant.to_ascii_lowercase();
    let head = name.split('-').next()?;
    let digits = head.strip_prefix('q')?.chars().next()?.to_digit(10)?;
    let bits = match digits {
        8 => 8.5,
        6 => 6.6,
        5 => 5.6,
        4 => 4.5,
        3 => 3.4,
        _ => 2.6,
    };
    Some((bits, digits as u8))
}

/// Per-file measurements from model cards: file, the repository revision they were
/// measured on, and the WER ratio to that model's own full-precision file. A file that
/// is later replaced under the same name no longer matches and falls back to heuristics.
const CARD_RATIOS: &[(&str, &str, f64)] = &[
    // 5,010-clip tables: https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF
    (
        DEFAULT_RECOMMENDED_MODEL,
        "e6ea048e799a67d0d41085ccb48d72f34a6aaecb",
        1.0,
    ),
    (
        "cohere-transcribe-2-nano-q5_0.gguf",
        "e6ea048e799a67d0d41085ccb48d72f34a6aaecb",
        5.99 / 5.97,
    ),
    (
        "cohere-transcribe-2-nano-q5_k.gguf",
        "e6ea048e799a67d0d41085ccb48d72f34a6aaecb",
        6.01 / 5.97,
    ),
    // https://huggingface.co/cstr/cohere-transcribe-2.0-GGUF
    (
        "cohere-transcribe-2-q8_0.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        1.0,
    ),
    (
        "cohere-transcribe-2-q5_k.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        1.0,
    ),
    (
        "cohere-transcribe-2-q6_k.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        4.99 / 4.98,
    ),
    (
        "cohere-transcribe-2-q5_0.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        5.01 / 4.98,
    ),
    (
        "cohere-transcribe-2-q4_k.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        5.00 / 4.98,
    ),
    (
        "cohere-transcribe-2-q4_k-down-q5_k.gguf",
        "22225efed010d41d55c7b6e188111088fab07be4",
        5.00 / 4.98,
    ),
    // Qwen3-ASR 0.6B card, 41 FLEURS clips in several languages (mixed WER and CER):
    // mean error 0.121 for q4_k and 0.148 for q3_k imatrix against 0.112 for F16.
    (
        "qwen3-asr-0.6b-q4_k.gguf",
        "9583ae4cc0f74c1d1fa0e82f85657dbf876deb30",
        0.121 / 0.112,
    ),
];

fn card_ratio(file: &str, download_url: Option<&str>) -> Option<f64> {
    let url = download_url?;
    CARD_RATIOS
        .iter()
        .find(|(name, revision, _)| *name == file && url.contains(revision))
        .map(|(_, _, ratio)| *ratio)
}

/// Heuristic relative WER increase from weight quantization.
///
/// Informed by Edge-ASR (arXiv 2507.07877) and the CrispASR cards: 8-bit is lossless
/// within noise, 5-bit costs about 1%, and 4-bit costs a few percent on models with
/// hundreds of millions of parameters but more on tiny ones. These are rules of thumb.
fn study_factor(tier: u8, params_millions: f64) -> f64 {
    let small = params_millions < 300.0;
    match (tier, small) {
        (8.., false) => 1.00,
        (8.., true) => 1.01,
        (5..=6, false) => 1.01,
        (5..=6, true) => 1.02,
        (4, false) => 1.03,
        (4, true) => 1.10,
        (3, false) => 1.10,
        (3, true) => 1.30,
        (_, false) => 1.40,
        (_, true) => 1.80,
    }
}

/// WER for one file from its family's leaderboard score.
pub fn estimate_wer(
    file: &str,
    quant: &str,
    params: Params,
    download_url: Option<&str>,
    family_wer: f64,
) -> WerEstimate {
    let (factor, basis) = match quant_bits(quant) {
        None => (1.0, "measured"),
        Some((_, tier)) => match card_ratio(file, download_url) {
            Some(ratio) => (ratio, "benchmark"),
            None => (study_factor(tier, params.millions), "estimate"),
        },
    };
    WerEstimate {
        wer: family_wer * factor,
        factor,
        basis,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quantization_estimates_separate_files_of_one_family() {
        let big = Params {
            millions: 450.0,
            basis: "registry",
        };
        let tiny = Params {
            millions: 40.0,
            basis: "registry",
        };
        let q8 = estimate_wer("x-q8_0.gguf", "q8_0", big, None, 5.77);
        let q4 = estimate_wer("x-q4_k.gguf", "q4_k", big, None, 5.77);
        assert_eq!((q8.factor, q8.basis), (1.0, "estimate"));
        assert!(q4.wer > q8.wer && q4.factor <= 1.10);
        let small = estimate_wer("x-q4_k.gguf", "q4_k", tiny, None, 10.0);
        assert!(small.factor > q4.factor, "small models lose more at 4 bits");
        let full = estimate_wer("x-f16.gguf", "f16", big, None, 5.0);
        assert_eq!((full.factor, full.basis), (1.0, "measured"));
    }

    #[test]
    fn card_ratios_apply_only_to_the_revision_they_were_measured_on() {
        let big = Params {
            millions: 450.0,
            basis: "registry",
        };
        let file = "cohere-transcribe-2-nano-q5_k.gguf";
        let pinned = "https://huggingface.co/cstr/cohere-transcribe-2.0-nano-GGUF/resolve/e6ea048e799a67d0d41085ccb48d72f34a6aaecb/x";
        let measured = estimate_wer(file, "q5_k", big, Some(pinned), 5.77);
        assert_eq!(measured.basis, "benchmark");
        assert!((measured.wer - 5.77 * 6.01 / 5.97).abs() < 1e-9);
        let moved = estimate_wer(
            file,
            "q5_k",
            big,
            Some("https://example.test/newer/x"),
            5.77,
        );
        assert_eq!(moved.basis, "estimate");
    }

    #[test]
    fn parameter_counts_come_from_the_registry_then_the_name_then_the_size() {
        assert_eq!(
            model_params("Cohere Transcribe 2.0 Nano", "x.gguf", "q8_0", 504).basis,
            "registry"
        );
        let qwen = model_params("Qwen3-ASR 0.6B", "qwen3-asr-0.6b-q4_k.gguf", "q4_k", 669);
        assert_eq!((qwen.millions, qwen.basis), (600.0, "name"));
        assert_eq!(
            model_params("Granite Speech 4.1 2B", "x.gguf", "q4_k", 2940).millions,
            2000.0
        );
        assert_eq!(
            model_params("tdt_ctc-110m", "x.gguf", "q8_0", 140).millions,
            110.0
        );
        assert_eq!(
            model_params("Gemma 4 E2B", "x.gguf", "q4_k", 3000).millions,
            2000.0
        );
        let guessed = model_params("Mystery", "mystery-q8_0.gguf", "q8_0", 850);
        assert_eq!((guessed.millions, guessed.basis), (800.0, "size"));
    }

    #[test]
    fn cancel_stalled_download_removes_partial_and_never_publishes() {
        use std::io::Read;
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
            .map(String::from)
            .to_vec(),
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
    fn catalog_wer_uses_published_scores_for_the_exact_variant() {
        assert_eq!(
            benchmark_wer(DEFAULT_RECOMMENDED_MODEL),
            Some(("cohere_multilingual", 5.97))
        );
        assert_eq!(
            benchmark_wer("cohere-transcribe-2-q4_k-down-q5_k.gguf"),
            Some(("cohere_multilingual", 5.00))
        );
        assert_eq!(
            benchmark_wer("cohere-transcribe-2-nano-q4_k.gguf"),
            Some(("bigiron_librispeech_73", 2.87))
        );
        assert_eq!(
            benchmark_wer("ggml-medium-q5_0.bin"),
            Some(("whisper_librispeech_50", 3.50))
        );
        assert!(published_wer("qwen3-asr-0.6b-q4_k.gguf").is_some());
        assert_eq!(benchmark_wer("qwen3-asr-0.6b-q4_k.gguf"), None);
        assert_eq!(benchmark_wer("firered-asr2-aed-q4_k.gguf"), None);
        assert_eq!(benchmark_wer("cohere-transcribe-arabic-q8_0.gguf"), None);
        assert_eq!(
            benchmark_wer(ENGLISH_PARAKEET_MODEL),
            Some(("librispeech_clean", 3.610))
        );
    }

    #[test]
    fn published_wer_entries_match_catalog_files() {
        let ids: std::collections::HashSet<_> = PUBLISHED_WER
            .iter()
            .map(|entry| entry.file.as_str())
            .collect();
        assert_eq!(ids.len(), PUBLISHED_WER.len());
        let models = catalog();
        for entry in PUBLISHED_WER.iter() {
            assert!(
                models.iter().any(|model| model.file == entry.file),
                "{}",
                entry.file
            );
            assert!(entry.wer.is_finite() && entry.wer > 0.0, "{}", entry.file);
            assert!(
                !entry.test.to_ascii_lowercase().contains("smoke"),
                "a smoke test is not a benchmark: {}",
                entry.file
            );
            assert!(entry.source.starts_with("https://"));
            assert!(!entry.test.is_empty());
        }
        // No public benchmark exists for these; an invented score would be worse than none.
        const UNPUBLISHED: &[&str] = &["firered-asr2-aed-q4_k.gguf"];
        for model in CRISPASR_MODELS.iter() {
            assert!(
                ids.contains(model.file.as_str()) || UNPUBLISHED.contains(&model.file.as_str()),
                "{}",
                model.file
            );
        }
    }

    #[test]
    fn recommends_only_cohere_nano_on_all_devices() {
        use crate::config::InferenceDevice;

        let temp = tempfile::tempdir().unwrap();
        let mut config = AppConfig::default();
        config.speech.model_dir = temp.path().display().to_string();
        for device in [
            InferenceDevice::Cpu,
            InferenceDevice::Gpu,
            InferenceDevice::Auto,
        ] {
            config.speech.inference_device = device;
            let models = downloadable_models(&config);
            assert_eq!(
                models
                    .iter()
                    .filter(|model| model.recommended)
                    .map(|model| model.file.as_str())
                    .collect::<Vec<_>>(),
                [DEFAULT_RECOMMENDED_MODEL]
            );
            let cohere_models = models
                .iter()
                .filter(|model| cohere_variant(&model.file).is_some())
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
