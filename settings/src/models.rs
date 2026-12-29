//! The Models page: which model each feature uses, and the list of models to choose from.
use crate::kit::*;
use crate::pages::{area_box, fill, named, options, rule, section};
use crate::platform::{phone, shown};
use crate::state::{at, Act, App, Dialog};
use crate::still::{col, row};
use crate::words::{self, fold, language, matches, own_name, t, with};
use rune::{El, Tx};
use serde_json::{json, Map, Value};
use smalltalkai::subtitles::{LARGER, RECOMMENDED};
use std::sync::LazyLock;

const NVIDIA: u64 = 0x10DE;

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}
/// The models a feature chooses from. Subtitles and live talking hear with those of voice typing;
/// the typing window and live talking speak with those that read aloud. Each remembers its own.
fn kind(feature: &str) -> &str {
    match feature {
        "subs" | "hear" => "stt",
        "say" | "voice" => "tts",
        other => other,
    }
}
/// Where a feature that listens all the time keeps its model.
fn listener(feature: &str) -> Option<&'static str> {
    match feature {
        "subs" => Some("subtitles"),
        "hear" => Some("live_talk.subtitles"),
        _ => None,
    }
}
fn speech(feature: &str) -> bool {
    kind(feature) == "stt"
}
fn models<'a>(s: &'a App, feature: &'a str) -> impl Iterator<Item = &'a Value> {
    list(&s.modules["models"]).filter(move |model| model["feature"] == kind(feature))
}
fn runtimes<'a>(s: &'a App, feature: &'a str) -> impl Iterator<Item = &'a Value> {
    list(&s.modules["runtimes"]).filter(move |runtime| runtime["feature"] == kind(feature))
}
fn model<'a>(s: &'a App, id: &str) -> Option<&'a Value> {
    list(&s.modules["models"]).find(|model| model["id"] == id)
}
fn speaks(model: &Value, language: &str) -> bool {
    let languages = &model["languages"];
    list(languages).next().is_none() || list(languages).any(|one| one == language)
}
fn size(megabytes: f64) -> String {
    let words = if megabytes >= 1000.0 {
        format!("{:.1} GB", megabytes / 1000.0)
    } else {
        format!("{megabytes:.0} MB")
    };
    // Kept in this order inside Arabic.
    if words::arabic() {
        format!("\u{2066}{words}\u{2069}")
    } else {
        words
    }
}

/// "tdt-0.6b-v3 · q8_0" is "Parakeet TDT 0.6B v3" in the "q8_0" version.
fn split_name(model: &Value) -> (String, String) {
    let label = text(model, "label");
    if model["own"] == true {
        return (label.to_owned(), String::new());
    }
    if model["feature"] != "stt" {
        return (label.to_owned(), String::new());
    }
    let (family, version) = label.rsplit_once(" · ").unwrap_or((label, ""));
    if family.contains(' ') || !family.starts_with(|c: char| c.is_ascii_lowercase()) {
        return (family.to_owned(), version.to_owned());
    }
    let words = family
        .replace("tdt_ctc", "tdt-ctc")
        .replace("realtime_eou_", "realtime-eou-");
    let words = words.split('-').filter(|word| *word != "asr");
    let words = words.map(|word| match word {
        "realtime" => "Realtime".to_owned(),
        "nemotron" => "Nemotron".to_owned(),
        "streaming" => "Streaming".to_owned(),
        word if word.starts_with('v') => word.to_owned(),
        word => word.to_uppercase(),
    });
    let name = words.collect::<Vec<_>>().join(" ");
    let name = if name.starts_with("Nemotron") {
        name
    } else {
        format!("Parakeet {name}")
    };
    (name, version.to_owned())
}
fn full_name(model: &Value) -> String {
    let (name, version) = split_name(model);
    if version.is_empty() {
        name
    } else {
        format!("{name} ({version})")
    }
}

/// Every version of one model.
struct Family<'a> {
    name: String,
    models: Vec<&'a Value>,
    subtitles: bool,
}
impl<'a> Family<'a> {
    fn recommended(&self) -> bool {
        self.models.iter().any(|model| {
            if self.subtitles {
                model["id"] == RECOMMENDED || model["id"] == LARGER
            } else {
                model["recommended"] == true
            }
        })
    }
    fn installed(&self) -> bool {
        self.models.iter().any(|model| model["installed"] == true)
    }
    /// The version the list shows: the one picked, one on this computer, or the best to start with.
    fn shown(&self, s: &App) -> &'a Value {
        let find =
            |test: &dyn Fn(&Value) -> bool| self.models.iter().find(|model| test(model)).copied();
        s.versions
            .get(&self.name)
            .and_then(|id| find(&|model| model["id"] == **id))
            .or_else(|| find(&|model| model["installed"] == true))
            .or_else(|| find(&|model| self.subtitles && model["id"] == RECOMMENDED))
            .or_else(|| find(&|model| model["recommendation"] == "small"))
            .or_else(|| find(&|model| model["recommended"] == true))
            .or_else(|| find(&|model| text(model, "label").ends_with("q4_k")))
            .unwrap_or(self.models[0])
    }
}
fn families<'a>(s: &'a App, feature: &'a str) -> Vec<Family<'a>> {
    let mut all: Vec<Family> = Vec::new();
    for model in models(s, feature) {
        let mut name = split_name(model).0;
        // Two engines can run the same model from different files.
        if all
            .iter()
            .any(|family| family.name == name && family.models[0]["engine"] != model["engine"])
        {
            name = format!("{name} · {}", engine_name(text(model, "engine")));
        }
        match all.iter_mut().find(|family| family.name == name) {
            Some(family) => family.models.push(model),
            None => all.push(Family {
                name,
                models: vec![model],
                subtitles: listener(feature).is_some(),
            }),
        }
    }
    // Image models carry their generation in the name, and the newest reads best.
    let generation = |family: &Family| {
        if feature == "ocr" {
            family
                .name
                .split(" v")
                .nth(1)
                .and_then(|v| v.chars().next())
                .unwrap_or('0')
        } else {
            '0'
        }
    };
    let listens = listener(feature).is_some();
    let first = |model: &&Value| match listens {
        true => model["id"] == RECOMMENDED,
        false => feature == "tts" && model["recommendation"] == "best",
    };
    all.sort_by_key(|family| {
        (
            !family.models.iter().any(first),
            !family.recommended(),
            !family.installed(),
            std::cmp::Reverse(generation(family)),
            family.name.to_lowercase(),
        )
    });
    all
}
fn engine_name(engine: &str) -> &'static str {
    match engine {
        "crispasr" => "CrispASR",
        "parakeet" => "Parakeet",
        "paddleocr" => "PaddleOCR",
        "phonon" => "Phonon",
        _ => "Sherpa ONNX",
    }
}
/// How a card or the processor works with an engine, after its name.
fn way(backend: &str) -> &'static str {
    match backend {
        "vulkan" => "Vulkan",
        // The engine that runs it. No browser is involved.
        "webgpu" => "Dawn",
        "cuda" => "CUDA",
        _ => "CPU",
    }
}
fn nvidia(s: &App) -> Option<String> {
    let cards: Vec<_> = list(&s.modules["vulkan_adapters"])
        .filter(|card| card["vendor_id"] == NVIDIA)
        .collect();
    if let [card] = cards[..] {
        Some(text(card, "name").to_owned())
    } else {
        None
    }
}
fn languages_of(model: &Value) -> String {
    let codes: Vec<&str> = list(&model["languages"])
        .filter_map(Value::as_str)
        .collect();
    match codes.len() {
        0 => "—".into(),
        1..=3 => codes
            .iter()
            .map(|code| language(code))
            .collect::<Vec<_>>()
            .join(if words::arabic() { "، " } else { ", " }),
        count => with("win.languages_count", &[("count", &count.to_string())]),
    }
}

// Devices

struct Device {
    /// "cpu", "cuda", "webgpu:0" or a Vulkan card's id.
    id: String,
    name: String,
    runtime: String,
    webgpu: Option<u64>,
}
/// Graphics built into the processor go by the processor's name.
fn card_name(s: &App, card: &Value) -> String {
    let own = s.modules["cpu_name"].as_str().filter(|_| card["kind"] == 2);
    own.unwrap_or_else(|| card["name"].as_str().unwrap_or("GPU"))
        .to_owned()
}
fn cards<'a>(s: &'a App, feature: &str) -> Vec<&'a Value> {
    if speech(feature) {
        list(&s.modules["vulkan_adapters"]).collect()
    } else {
        s.adapters
            .as_ref()
            .map(|all| {
                list(&all["adapters"])
                    .filter(|card| card["available"] == true)
                    .collect()
            })
            .unwrap_or_default()
    }
}
/// Where `engine` can run with the speech engines on this computer.
fn devices(s: &App, feature: &str, engine: &str) -> Vec<Device> {
    let find = |backends: &[&str]| {
        backends.iter().find_map(|backend| {
            runtimes(s, feature).find(|one| {
                one["installed"] == true && one["engine"] == engine && one["backend"] == *backend
            })
        })
    };
    let device = |id: String, name: String, runtime: &Value, webgpu| Device {
        id,
        name: format!("{name} · {}", way(text(runtime, "backend"))),
        runtime: text(runtime, "id").to_owned(),
        webgpu,
    };
    let mut all = Vec::new();
    if let Some(runtime) = find(&["cuda"]) {
        all.push(device(
            "cuda".into(),
            nvidia(s).unwrap_or_else(|| "NVIDIA".into()),
            runtime,
            None,
        ));
    }
    if let Some(runtime) = find(&["vulkan", "webgpu"]) {
        for card in cards(s, feature) {
            let index = card["index"].as_u64();
            let id = index.map_or_else(
                || text(card, "id").to_owned(),
                |index| format!("webgpu:{index}"),
            );
            all.push(device(id, card_name(s, card), runtime, index));
        }
    }
    // The Vulkan and CUDA dictation engines can also run on the processor.
    if let Some(runtime) = find(&["cpu"]).or_else(|| {
        if speech(feature) {
            find(&["vulkan", "cuda"])
        } else {
            None
        }
    }) {
        let mut cpu = device(
            "cpu".into(),
            s.modules["cpu_name"].as_str().unwrap_or("CPU").to_owned(),
            runtime,
            None,
        );
        cpu.name = s.modules["cpu_name"]
            .as_str()
            .map_or_else(|| "CPU".into(), |name| format!("{name} · CPU"));
        // Phones run these models faster on the processor.
        all.insert(if phone() { 0 } else { all.len() }, cpu);
    }
    all
}
fn device_of(s: &App, feature: &str, binding: &Value) -> String {
    if listener(feature).is_some() {
        return listener_place(s, feature, text(binding, "model"));
    }
    let Some(runtime) = runtimes(s, feature).find(|one| one["id"] == binding["runtime"]) else {
        return String::new();
    };
    let first = || {
        cards(s, feature)
            .first()
            .map(|card| {
                card["index"].as_u64().map_or_else(
                    || text(card, "id").to_owned(),
                    |index| format!("webgpu:{index}"),
                )
            })
            .unwrap_or_default()
    };
    match text(runtime, "backend") {
        _ if binding["device"] == "cpu" => "cpu".into(),
        "cpu" => "cpu".into(),
        "cuda" => "cuda".into(),
        // One that is not in the list was another entry for the same card.
        "webgpu" => binding["webgpu_adapter"]
            .as_u64()
            .filter(|index| {
                let cards = cards(s, feature);
                cards.is_empty() || cards.iter().any(|card| card["index"] == *index)
            })
            .map_or_else(first, |index| format!("webgpu:{index}")),
        _ => s
            .get("speech.vulkan_adapter")
            .as_str()
            .map_or_else(first, str::to_owned),
    }
}

// What is chosen

fn section_of(feature: &str) -> &'static str {
    match feature {
        "ocr" => "reading.ocr.selection",
        "say" => OWN_VOICE,
        "voice" => LIVE_VOICE,
        _ => "reading.speech.selection",
    }
}
const OWN_VOICE: &str = "reading.say.selection";
const LIVE_VOICE: &str = "reading.live_talk.selection";
/// Whether a feature simply uses the voices that read aloud.
fn shares(s: &App, feature: &str) -> bool {
    can_share(feature) && s.get(section_of(feature)).is_null()
}
fn can_share(feature: &str) -> bool {
    matches!(feature, "say" | "voice")
}
/// Where the choice that counts now is saved.
fn source_of(s: &App, feature: &str) -> &'static str {
    section_of(if shares(s, feature) { "tts" } else { feature })
}
/// Saves a part of a choice. The first own voice starts from those that read aloud.
fn store(s: &mut App, feature: &str, part: &str, value: Value) {
    let mut changes = Vec::new();
    if shares(s, feature) {
        let usual = s.get("reading.speech.selection").clone();
        changes.push((section_of(feature).to_owned(), usual));
    }
    changes.push((format!("{}.{part}", section_of(feature)), value));
    s.set_all(changes);
}
fn mode<'a>(s: &'a App, feature: &str) -> &'a str {
    if listener(feature).is_some() {
        "single_model"
    } else if feature == "stt" {
        s.str("speech.selection_mode")
    } else {
        s.str(&format!("{}.mode", source_of(s, feature)))
    }
}
fn same_folder(a: &str, b: &str) -> bool {
    let clean = |path: &str| path.replace('\\', "/").trim_end_matches('/').to_lowercase();
    clean(a) == clean(b)
}
/// The saved choice for one language, or for all of them.
fn binding(s: &App, feature: &str, language: Option<&str>) -> Value {
    if let Some(base) = listener(feature) {
        let own = s.get(base);
        return json!({
            "model": own["model"].as_str().unwrap_or(RECOMMENDED),
            "language": own["language"],
        });
    }
    if feature != "stt" {
        let base = source_of(s, feature);
        let saved = s.get(&language.map_or_else(
            || format!("{base}.single"),
            |language| format!("{base}.languages.{language}"),
        ));
        return if saved.is_object() {
            saved.clone()
        } else {
            json!({"device":"cpu","lowercase":false,"currency_words":true,"clean_text":true})
        };
    }
    let speech = s.get("speech");
    let folder = text(speech, "runtime_dir");
    let common = runtimes(s, "stt")
        .find(|one| {
            !folder.is_empty()
                && one["directory"]
                    .as_str()
                    .is_some_and(|own| same_folder(own, folder))
        })
        .map_or(Value::Null, |one| one["id"].clone());
    let or = |value: &Value, other: Value| {
        if value.is_null() {
            other
        } else {
            value.clone()
        }
    };
    match language {
        Some(language) => json!({
            "model": speech["language_models"][language],
            "runtime": or(&speech["language_runtimes"][language], common),
            "device": or(&speech["language_devices"][language], speech["inference_device"].clone()),
            "remote": speech["remote_languages"][language],
        }),
        None => json!({
            "model": speech["single_model_filename"],
            "runtime": common,
            "device": speech["inference_device"],
            "language": speech["transcription_language"],
            "remote": {
                "enabled": speech["provider"] == "remote_openai_compatible",
                "primary": speech["remote_openai_compatible"],
                "fallback_to_local": speech["remote_openai_compatible"]["fallback_to_local"],
            },
        }),
    }
}
/// The languages with a choice of their own. None is the one choice for everything.
fn rows(s: &App, feature: &str) -> Vec<Option<String>> {
    if mode(s, feature) == "single_model" || (feature == "ocr" && online_images(s)) {
        return vec![None];
    }
    if mode(s, feature) == "auto_detect" {
        return s
            .get(&format!("{}.languages", source_of(s, feature)))
            .as_object()
            .into_iter()
            .flatten()
            .map(|one| Some(one.0.clone()))
            .collect();
    }
    list(&s.state["keyboard_languages"]["languages"])
        .filter_map(|one| one["id"].as_str())
        .map(|id| Some(id.to_owned()))
        .collect()
}
fn online_images(s: &App) -> bool {
    s.get("reading.ocr.provider")["kind"] == "open_ai_compatible"
}
fn in_use(s: &App, feature: &str, id: &str) -> bool {
    rows(s, feature).iter().any(|language| {
        let one = binding(s, feature, language.as_deref());
        one["model"] == id && one["remote"]["enabled"] != true
    })
}

// The page

/// The tabs, with the features that choose from the same models.
const TABS: [&[(&str, &str)]; 3] = [
    &[
        ("stt", "win.dictation"),
        ("subs", "win.subtitles"),
        ("hear", "win.live_talk"),
    ],
    &[
        ("tts", "win.read_aloud"),
        ("say", "win.say"),
        ("voice", "win.live_talk"),
    ],
    &[("ocr", "win.image_text")],
];
/// Opens the choice of models for one feature.
pub fn show(s: &mut App, feature: &'static str) {
    let tab = TABS
        .iter()
        .position(|tab| tab.iter().any(|one| one.0 == feature))
        .expect("known feature");
    s.select(["use:0", "use:1", "use:2"][tab], feature);
    s.go(4, Some(tab));
}
pub fn voice_to_text(s: &App) -> El {
    page(s, 0)
}
pub fn text_to_voice(s: &App) -> El {
    page(s, 1)
}
pub fn screen_to_text(s: &App) -> El {
    page(s, 2)
}
fn page(s: &App, tab: usize) -> El {
    let uses = TABS[tab].iter().filter(|one| shown(one.1));
    let picked = s.selected(["use:0", "use:1", "use:2"][tab]);
    let feature = uses
        .clone()
        .find(|one| one.0 == picked)
        .map_or(TABS[tab][0].0, |one| one.0);
    let several = uses.clone().count() > 1;
    let which = bar([line(t("win.models_for"), theme().ink).shrink_by(0.0)]).children(uses.map(
        |&(id, name)| {
            radio(
                s,
                &format!("use:{id}"),
                &t(name),
                id == feature,
                move |s, _| show(s, id),
            )
            .ml(8.0)
        },
    ));
    let extra = if several { tall(28.0) } else { 0.0 };
    fill(
        s,
        extra + if narrow() { 660.0 } else { 440.0 },
        several.then_some(which).into_iter().chain([
            chosen(s, feature),
            strip(s, feature),
            library(s, feature),
            actions(s, feature),
        ]),
    )
}
pub const STT_KEYS: &[&str] = &[
    "speech.selection_mode",
    "speech.fallback_language",
    "speech.single_model_filename",
    "speech.language_models",
    "speech.remote_languages",
    "speech.provider",
];
pub const TTS_KEYS: &[&str] = &["reading.speech.selection", "reading.speech.provider"];
pub const SAY_KEYS: &[&str] = &[OWN_VOICE];
pub const LIVE_KEYS: &[&str] = &[LIVE_VOICE];
/// What "Reset this page" puts back.
pub const VOICE_TO_TEXT: &[&str] = &[
    "speech.selection_mode",
    "speech.fallback_language",
    "speech.single_model_filename",
    "speech.language_models",
    "speech.remote_languages",
    "speech.provider",
    "subtitles.model",
    "subtitles.language",
    "subtitles.device",
    "subtitles.runtime",
    "subtitles.graphics_card",
    "live_talk.subtitles.model",
    "live_talk.subtitles.language",
    "live_talk.subtitles.device",
    "live_talk.subtitles.runtime",
    "live_talk.subtitles.graphics_card",
];
pub const TEXT_TO_VOICE: &[&str] = &[
    "reading.speech.selection",
    "reading.speech.provider",
    OWN_VOICE,
    LIVE_VOICE,
];
pub const SUBS_KEYS: &[&str] = &[
    "subtitles.model",
    "subtitles.language",
    "subtitles.device",
    "subtitles.runtime",
    "subtitles.graphics_card",
];
pub const HEAR_KEYS: &[&str] = &[
    "live_talk.subtitles.model",
    "live_talk.subtitles.language",
    "live_talk.subtitles.device",
    "live_talk.subtitles.runtime",
    "live_talk.subtitles.graphics_card",
];
pub const OCR_KEYS: &[&str] = &["reading.ocr.selection", "reading.ocr.provider"];
/// The upper part: one model for everything, or one for each language.
fn chosen(s: &App, feature: &'static str) -> El {
    let shares = shares(s, feature);
    let now = if shares { "same" } else { mode(s, feature) }.to_owned();
    let mut ways = vec![("single_model", "win.one_model")];
    if can_share(feature) {
        ways.insert(0, ("same", "win.same_voice"));
    }
    if kind(feature) == "tts" {
        ways.push(("auto_detect", "win.by_text"));
    }
    ways.push(("follow_keyboard", "win.by_keyboard"));
    let title = t(title(feature));
    let mut body = if listener(feature).is_some() {
        vec![note(t("win.subs_model_help"))]
    } else {
        vec![labeled(
            &t("win.use"),
            true,
            combo(
                s,
                &format!("mode:{feature}"),
                &title,
                &json!(now),
                options(&ways),
                true,
                move |s, value, _| match feature {
                    "stt" => s.set("speech.selection_mode", value),
                    _ if value == "same" => s.set(section_of(feature), Value::Null),
                    _ => store(s, feature, "mode", value),
                },
            ),
        )]
    };
    let languages = rows(s, feature);
    if feature == "stt" && now == "follow_keyboard" {
        let saved = s.get("speech.fallback_language").clone();
        let mut codes: Vec<String> = languages.iter().flatten().cloned().collect();
        for code in ["en", saved.as_str().unwrap_or("en")] {
            if !codes.iter().any(|one| one == code) {
                codes.push(code.to_owned());
            }
        }
        let choices = codes
            .iter()
            .map(|code| choice(code.as_str(), language(code)))
            .collect();
        body.push(named(
            "win.fallback_language",
            true,
            combo(
                s,
                "speech.fallback_language",
                &t("win.fallback_language"),
                &saved,
                choices,
                true,
                |s, value, _| s.set("speech.fallback_language", value),
            ),
        ));
    }
    let table_id = match feature {
        "stt" => "for:stt",
        "tts" => "for:tts",
        "subs" => "for:subs",
        "say" => "for:say",
        "hear" => "for:hear",
        "voice" => "for:voice",
        _ => "for:ocr",
    };
    let lines = languages.iter().map(|one| {
        let (what, place) = summary(s, feature, one.as_deref());
        entry(
            one.as_deref().unwrap_or("*"),
            vec![
                one.as_deref()
                    .map_or_else(|| t("win.all_languages"), language),
                what,
                place,
            ],
        )
    });
    let lines: Vec<_> = lines.collect();
    // Two rows at least, or the arrows of the scroll bar and the words for "none" do not fit.
    let height = 26.0 + tall(22.0) * lines.len().clamp(2, 4) as f32;
    let empty = t(if now == "auto_detect" {
        "win.no_voices"
    } else {
        "win.no_keyboards"
    });
    let columns = vec![
        column(t("win.language"), if narrow() { 104.0 } else { 120.0 }),
        column(t("win.model"), 0.0),
        column(t("win.runs_on"), if narrow() { 100.0 } else { 224.0 }),
    ];
    body.push(
        table(s, table_id, columns, lines, &empty, move |s, tx| {
            change(s, tx, feature, table_id)
        })
        .grow(0.0)
        .flex_basis(height),
    );
    let only = languages.len() == 1;
    let picked = only
        || languages
            .iter()
            .any(|one| one.as_deref().unwrap_or("*") == s.selected(table_id));
    let mut buttons = vec![button(
        s,
        "assign",
        &t("win.change"),
        "",
        picked,
        move |s, tx| change(s, tx, feature, table_id),
    )];
    if now == "auto_detect" {
        buttons.push(button(
            s,
            "voice-add",
            &t("win.add_language"),
            "",
            true,
            move |s, tx| {
                s.draft = Value::Null;
                s.show(Dialog::AddLanguage { feature }, tx)
            },
        ));
        buttons.push(button(
            s,
            "voice-remove",
            &t("win.remove"),
            "",
            picked,
            move |s, _| {
                let base = format!("{}.languages", source_of(s, feature));
                let mut all = s.get(&base).as_object().cloned().unwrap_or_default();
                let id = if only {
                    all.keys().next().cloned().unwrap_or_default()
                } else {
                    s.selected(table_id).to_owned()
                };
                all.shift_remove(&id);
                store(s, feature, "languages", Value::Object(all));
            },
        ));
    }
    body.push(bar(buttons));
    let keys = match feature {
        "stt" => STT_KEYS,
        "tts" => TTS_KEYS,
        "subs" => SUBS_KEYS,
        "say" => SAY_KEYS,
        "hear" => HEAR_KEYS,
        "voice" => LIVE_KEYS,
        _ => OCR_KEYS,
    };
    area_box(s, table_id, &title, "", keys.to_vec(), body)
}
fn change(s: &mut App, tx: &mut Tx, feature: &'static str, table: &str) {
    let all = rows(s, feature);
    let language = if let [only] = &all[..] {
        only.clone()
    } else {
        match all
            .into_iter()
            .find(|one| one.as_deref().unwrap_or("*") == s.selected(table))
        {
            Some(language) => language,
            None => return,
        }
    };
    assign(s, feature, language);
    tx.focus_when_shown("dialog", false);
}
fn summary(s: &App, feature: &str, language: Option<&str>) -> (String, String) {
    if feature == "ocr" && online_images(s) {
        return (
            text(s.get("reading.ocr.provider"), "model").to_owned(),
            t("win.online"),
        );
    }
    let one = binding(s, feature, language);
    if one["remote"]["enabled"] == true {
        return (
            text(&one["remote"]["primary"], "model").to_owned(),
            t("win.online"),
        );
    }
    let Some(model) = one["model"].as_str().and_then(|id| model(s, id)) else {
        return (t("win.not_chosen"), String::new());
    };
    let mut name = full_name(model);
    if let Some(voice) = one["voice"].as_str() {
        name = format!("{name} · {}", voice_name(model, voice));
    }
    let device = device_of(s, feature, &one);
    let place = devices(s, feature, text(model, "engine"))
        .into_iter()
        .find(|one| one.id == device)
        .map(|one| one.name);
    (name, place.unwrap_or_default())
}
fn strip(s: &App, feature: &'static str) -> El {
    let mut parts = vec![
        row().grow(1.0).min_w(150.0).child(live_field(
            s,
            "models:find",
            &t("win.find_model"),
            |_, _, _| {},
        )),
        check(
            "models:installed",
            &t("win.only_installed"),
            s.only_installed,
            true,
            |s, value, _| s.only_installed = value,
        ),
    ];
    parts.extend(cuda_button(s));
    parts.extend(own_buttons(s, feature));
    bar(parts)
}
/// Models from elsewhere: the button that brings one in, and the folder they are all in.
fn own_buttons(s: &App, feature: &'static str) -> Vec<El> {
    if phone() {
        return Vec::new();
    }
    let open = match kind(feature) {
        "tts" => "open_voices",
        "ocr" => "open_image_models",
        _ => "open_speech_models",
    };
    vec![
        button(
            s,
            "model-add",
            &t("win.add_model"),
            "",
            !s.is("model-add"),
            move |s, tx| add(s, tx, feature),
        ),
        button(
            s,
            "model-folder",
            &t("win.open_folder"),
            "folder16",
            true,
            move |s, _| {
                s.act(
                    "model-folder",
                    "platform-action",
                    json!({ "action": open }),
                    |_, _, _| {},
                )
            },
        ),
    ]
}
fn add(_: &mut App, tx: &mut Tx, feature: &'static str) {
    let ends = if speech(feature) {
        &["gguf", "bin"][..]
    } else {
        &["onnx", "zip", "bz2", "gz", "tgz"][..]
    };
    let options = rune::FileDialogOptions {
        title: t("win.add_model"),
        filters: vec![(
            t("win.models"),
            ends.iter().map(|end| (*end).to_owned()).collect(),
        )],
        add_to_recent: false,
        ..Default::default()
    };
    tx.open_file(options, move |s: &mut App, answer, _: &mut Tx| {
        if let Ok(Some(path)) = answer {
            bring(s, feature, &path);
        }
    });
}
fn bring(s: &mut App, feature: &'static str, path: &std::path::Path) {
    let body = json!({"feature":kind(feature),"path":path.to_string_lossy()});
    s.act("model-add", "add-model", body, move |s, answer, _| {
        let id = text(&answer, "id").to_owned();
        s.run("modules", Value::Null, move |s, answer, _| {
            let Ok(modules) = answer else { return };
            s.modules = modules;
            let Some(new) = model(s, &id) else { return };
            // Marked in the list, so the button to use it is there.
            let name = split_name(new).0;
            s.select(list_of(feature), &name);
            s.say(with("win.model_added", &[("name", &name)]));
        });
    });
    // `act` clears the line below when it starts.
    s.say(t("win.adding_model"));
}
fn found<'a>(s: &'a App, feature: &'a str) -> Vec<Family<'a>> {
    let query = fold(&s.typed("models:find"));
    let mut all = families(s, feature);
    all.retain(|family| {
        let tongues = list(&family.models[0]["languages"])
            .filter_map(Value::as_str)
            .map(|code| {
                format!(
                    "{} {} {}",
                    language(code),
                    own_name(code),
                    words::english_language(code)
                )
            });
        (!s.only_installed || family.installed())
            && matches(
                &query,
                &format!("{} {}", family.name, tongues.collect::<Vec<_>>().join(" ")),
            )
    });
    all
}
const LISTS: [(&str, &str); 7] = [
    ("hear", "models:hear"),
    ("voice", "models:voice"),
    ("say", "models:say"),
    ("subs", "models:subs"),
    ("stt", "models:stt"),
    ("tts", "models:tts"),
    ("ocr", "models:ocr"),
];
fn list_of(feature: &str) -> &'static str {
    LISTS
        .iter()
        .find(|list| list.0 == feature)
        .expect("known feature")
        .1
}
fn library(s: &App, feature: &'static str) -> El {
    let rows = found(s, feature).into_iter().map(|family| {
        let model = family.shown(s);
        let id = text(model, "id");
        let status = match downloading(s, model) {
            Some((share, _)) => format!("{:.0}%", share * 100.0),
            None if in_use(s, feature, id) => t("win.in_use"),
            None if family.installed() => t("win.installed"),
            None if family.recommended() && !narrow() => t("win.recommended"),
            None => String::new(),
        };
        let cells = vec![
            family.name.clone(),
            languages_of(model),
            size(model["size_mb"].as_f64().unwrap_or_default()),
            status,
        ];
        Row {
            art: if family.recommended() { "star16" } else { "" },
            ..entry(family.name, cells)
        }
    });
    let mut columns = vec![
        column(t("win.name"), 0.0),
        column(t("win.languages"), if narrow() { -1.0 } else { 226.0 }),
        column(t("win.size"), 74.0),
        column(t("win.status"), if narrow() { 112.0 } else { 122.0 }),
    ];
    columns[2].end = true;
    let empty = t(if s.modules.is_null() {
        "win.getting_models"
    } else {
        "module.no_results"
    });
    table(
        s,
        list_of(feature),
        columns,
        rows.collect(),
        &empty,
        move |s, _| {
            if let Some(model) = picked(s, feature).cloned() {
                if model["installed"] == true {
                    choose(s, feature, &model)
                } else {
                    download(s, feature, &model)
                }
            }
        },
    )
}
/// The version of the family that is marked in the list.
fn picked<'a>(s: &'a App, feature: &'a str) -> Option<&'a Value> {
    families(s, feature)
        .iter()
        .find(|family| family.name == s.selected(list_of(feature)))
        .map(|family| family.shown(s))
}
/// What can be done with the marked model.
fn actions(s: &App, feature: &'static str) -> El {
    let all = families(s, feature);
    let Some(family) = all
        .iter()
        .find(|family| family.name == s.selected(list_of(feature)))
    else {
        return bar([faint(t("win.pick_model")).h(tall(26.0))]);
    };
    let model = family.shown(s).clone();
    let id = text(&model, "id").to_owned();
    let mut parts = Vec::new();
    if family.models.len() > 1 {
        let name = family.name.clone();
        let versions = family.models.iter().map(|model| {
            let mut words = format!(
                "{} · {}",
                split_name(model).1,
                size(model["size_mb"].as_f64().unwrap_or_default())
            );
            if model["installed"] == true {
                words = format!("{words} · {}", t("win.installed"));
            } else if model["recommended"] == true {
                words = format!("{words} ★");
            }
            choice(text(model, "id"), words)
        });
        parts.push(line(t("win.version"), theme().ink).shrink_by(0.0));
        parts.push(
            row()
                .w(if narrow() { 236.0 } else { 210.0 })
                .shrink_by(0.0)
                .child(combo(
                    s,
                    "version",
                    &t("win.version"),
                    &json!(id),
                    versions.collect(),
                    true,
                    move |s, value, _| {
                        s.versions
                            .insert(name.clone(), value.as_str().unwrap_or_default().to_owned());
                    },
                )),
        );
    }
    if model["private_only"] == true {
        parts.push(note(t("win.private_only")).grow(1.0).w(0.0));
    }
    if speech(feature) && model["own"] == true {
        parts.push(line(t("win.engine"), theme().ink).shrink_by(0.0));
        parts.push(
            row()
                .w(210.0)
                .shrink_by(0.0)
                .child(engine_choice(s, &model)),
        );
    }
    if let Some((share, phase)) = downloading(s, &model) {
        parts.push(progress(share));
        parts.push(line(phase, theme().ink).shrink_by(0.0));
        parts.push(button(
            s,
            "model-cancel",
            &t("win.cancel"),
            "",
            true,
            move |s, _| cancel(s, feature, &id),
        ));
        return bar(parts);
    }
    if let Some(speed) = s.speed.get(&id) {
        parts.push(line(speed.clone(), theme().ink));
    }
    parts.push(rune::el().grow(1.0));
    if model["installed"] == true {
        let (chosen, test, gone) = (model.clone(), id.clone(), model.clone());
        // Subtitles always have a model, and a shared voice is chosen where it is read aloud.
        let stops = listener(feature).is_none() && !shares(s, feature) && in_use(s, feature, &id);
        parts.push(button(
            s,
            "model-use",
            &t(if stops {
                "win.stop_using"
            } else {
                "win.use_model"
            }),
            "",
            !s.is(using(feature)),
            move |s, _| {
                if stops {
                    stop_using(s, feature, &chosen)
                } else {
                    choose(s, feature, &chosen)
                }
            },
        ));
        if speech(feature) {
            parts.push(button(
                s,
                "model-test",
                &t("win.test_speed"),
                "",
                s.testing.is_none(),
                move |s, _| s.test_speech(test.clone()),
            ));
        }
        parts.push(button(
            s,
            "model-remove",
            &t("win.remove"),
            "",
            !s.is("model-remove"),
            move |s, tx| ask_remove(s, tx, feature, &gone),
        ));
    } else {
        parts.push(button(
            s,
            "model-get",
            &t("win.download"),
            "down16",
            true,
            move |s, _| download(s, feature, &model),
        ));
    }
    bar(parts)
}

/// The app finds the engine from the file. This is for the day it is wrong about a new kind.
fn engine_choice(s: &App, model: &Value) -> El {
    let file = text(model, "id").to_owned();
    let chosen = &s.get("speech.model_engines")[&file];
    let automatic = if chosen.is_null() {
        let name = engine_name(text(model, "engine"));
        with("win.engine_automatic", &[("name", name)])
    } else {
        t("win.automatic")
    };
    let mut choices = vec![choice("", automatic)];
    for engine in smalltalkai::own_models::ENGINES {
        choices.push(choice(engine, engine_name(engine)));
    }
    let now = json!(chosen.as_str().unwrap_or_default());
    combo(
        s,
        "model-engine",
        &t("win.engine"),
        &now,
        choices,
        !s.is("model-engine"),
        move |s, value, _| {
            let mut all = s
                .get("speech.model_engines")
                .as_object()
                .cloned()
                .unwrap_or_default();
            match value.as_str() {
                Some("") | None => all.shift_remove(&file),
                Some(_) => all.insert(file.clone(), value),
            };
            s.act(
                "model-engine",
                "set",
                json!({"changes":{"speech.model_engines":all}}),
                |s, _, _| {
                    s.load();
                    s.refresh_models();
                },
            );
        },
    )
}

// Downloads

/// How far a download is, and what it is doing.
fn downloading(s: &App, model: &Value) -> Option<(f32, String)> {
    if let Some(job) = s.downloads.get(text(model, "id")) {
        return Some((job.done as f32 / job.total.max(1) as f32, phase(&job.phase)));
    }
    job(s, model["asset"].as_str()?)
}
fn job(s: &App, asset: &str) -> Option<(f32, String)> {
    let job = s.jobs().find(|job| {
        // While a part of it is downloaded, "id" is that part.
        (job["id"] == asset || job["job_id"] == asset)
            && !matches!(text(job, "phase"), "" | "ready" | "failed" | "cancelled")
    })?;
    let part = |key: &str| job[key].as_f64().unwrap_or_default();
    Some((
        (part("downloaded") / part("total").max(1.0)) as f32,
        phase(text(job, "phase")),
    ))
}
fn phase(name: &str) -> String {
    t(match name {
        "queued" => "win.waiting",
        "verifying" => "assets.verifying",
        "extracting" | "installing" => "assets.extracting",
        _ => "assets.downloading",
    })
}
fn asset<'a>(s: &'a App, id: &str) -> Option<&'a Value> {
    list(&s.assets["assets"]).find(|asset| asset["id"] == id)
}
/// The speech engine to download with a model when none that runs it is here yet. The large
/// one for NVIDIA cards is never picked: it has a button of its own.
fn engine_for<'a>(s: &'a App, feature: &'a str, model: &Value) -> Option<&'a Value> {
    let fits: Vec<_> = runtimes(s, feature)
        .filter(|one| one["engine"] == model["engine"])
        .collect();
    if fits.iter().any(|one| one["installed"] == true) {
        return None;
    }
    let graphics = !phone() && list(&s.modules["vulkan_adapters"]).any(|card| card["kind"] == 1);
    let order = if graphics {
        ["vulkan", "webgpu", "cpu"]
    } else {
        ["cpu", "vulkan", "webgpu"]
    };
    order.iter().find_map(|backend| {
        fits.iter().copied().find(|one| {
            one["backend"] == *backend
                && one["action_asset"]
                    .as_str()
                    .and_then(|id| asset(s, id))
                    .is_some_and(|asset| asset["available"] == true)
        })
    })
}
fn download(s: &mut App, feature: &'static str, model: &Value) {
    let engine = engine_for(s, feature, model)
        .and_then(|one| one["action_asset"].as_str())
        .map(str::to_owned);
    if speech(feature) {
        s.download_speech(text(model, "id").to_owned());
    } else if let Some(asset) = model["asset"].as_str() {
        s.install(asset.to_owned());
    }
    if let Some(engine) = engine {
        s.install(engine);
    }
}
fn cancel(s: &mut App, feature: &str, id: &str) {
    if speech(feature) {
        s.act(
            "model-cancel",
            "action",
            json!({"action":"cancel_model_download","filename":id}),
            |_, _, _| {},
        );
    } else if let Some(asset) = model(s, id)
        .and_then(|model| model["asset"].as_str())
        .map(str::to_owned)
    {
        s.act(
            "model-cancel",
            "asset-action",
            json!({"action":"cancel","id":asset}),
            |s, _, _| s.check_assets(),
        );
    }
}
/// Deletes a model. One that is in use asks first, because then none is chosen.
fn ask_remove(s: &mut App, tx: &mut Tx, feature: &'static str, model: &Value) {
    let id = text(model, "id").to_owned();
    let used = LISTS
        .iter()
        .any(|(other, _)| kind(other) == kind(feature) && in_use(s, other, &id));
    if !used {
        return remove(s, feature, &id);
    }
    let dialog = Dialog::Confirm {
        title: t("win.remove_model"),
        body: with("win.remove_model_help", &[("name", &full_name(model))]),
        yes: t("win.remove"),
        act: Act::RemoveModel { feature, id },
    };
    s.show(dialog, tx)
}
/// Leaves nothing chosen wherever this model was. It stays on the computer.
fn stop_using(s: &mut App, feature: &str, model: &Value) {
    let id = text(model, "id");
    let mut changes = Vec::new();
    for language in rows(s, feature) {
        if binding(s, feature, language.as_deref())["model"] != id {
            continue;
        }
        if feature == "stt" {
            let path = language.map_or_else(
                || "speech.single_model_filename".into(),
                |code| format!("speech.language_models.{code}"),
            );
            changes.push((path, Value::Null));
            continue;
        }
        let base = section_of(feature);
        let base = language.map_or_else(
            || format!("{base}.single"),
            |code| format!("{base}.languages.{code}"),
        );
        // A voice belongs to its model.
        for part in ["model", "voice", "steps"] {
            changes.push((format!("{base}.{part}"), Value::Null));
        }
    }
    s.set_all(changes);
    s.say(t("win.stopped_using"));
}
pub fn remove(s: &mut App, feature: &str, id: &str) {
    if speech(feature) {
        s.act(
            "model-remove",
            "action",
            json!({"action":"remove_model","filename":id}),
            |s, _, _| {
                s.load();
                s.refresh_models();
            },
        );
    } else if let Some(asset) = model(s, id)
        .and_then(|model| model["asset"].as_str())
        .map(str::to_owned)
    {
        s.act(
            "model-remove",
            "asset-action",
            json!({"action":"remove","id":asset}),
            |s, _, _| {
                s.load();
                s.refresh_models();
            },
        );
    }
}
/// Uses a model for everything it can do.
fn using(feature: &str) -> &'static str {
    match feature {
        "tts" => "use-tts",
        "ocr" => "use-ocr",
        _ => "model-use",
    }
}
fn choose(s: &mut App, feature: &'static str, model: &Value) {
    let (id, name) = (text(model, "id").to_owned(), full_name(model));
    // A model from the folder came without the engine it needs.
    if let Some(engine) = engine_for(s, feature, model)
        .and_then(|one| one["action_asset"].as_str())
        .map(str::to_owned)
    {
        s.install(engine);
    }
    if let Some(base) = listener(feature) {
        // The recommended model is the default, so a better one later is used by itself.
        let own = (id != RECOMMENDED).then_some(id);
        s.set_all(vec![
            (format!("{base}.model"), json!(own)),
            (format!("{base}.runtime"), Value::Null),
            (format!("{base}.language"), json!("auto")),
        ]);
        return s.say(with("win.now_using", &[("name", &name)]));
    }
    s.act(
        // One key for each, as the welcome chooses several at once.
        using(feature),
        "choose-model",
        json!({"feature":feature,"model":id}),
        move |s, _, _| {
            s.load();
            s.say(with("win.now_using", &[("name", &name)]));
        },
    );
}

// Models that listen all the time: any dictation model will do.

pub fn is_installed(s: &App, file: &str) -> bool {
    model(s, file).is_some_and(|model| model["installed"] == true)
}
/// The box other pages have for a model they use: its name, where it runs, and the way to the
/// Models page, which is the only place to choose one.
pub fn link(s: &App, feature: &'static str) -> El {
    let art = match kind(feature) {
        "tts" => "speaker",
        "ocr" => "screen",
        _ => "chip",
    };
    let rows = rows(s, feature);
    let mut parts = Vec::new();
    if shares(s, feature) {
        parts.push(note(t(if feature == "say" {
            "win.same_voice_help"
        } else {
            "win.live_same_voice"
        })));
    }
    for one in &rows {
        let (name, place) = summary(s, feature, one.as_deref());
        parts.push(note(match one {
            Some(code) => format!("{}: {name}", language(code)),
            None => name,
        }));
        // With a model for each language, the names are enough here.
        if one.is_none() && missing(s, feature) {
            parts.push(faint(t("win.not_downloaded")));
        } else if one.is_none() && !place.is_empty() {
            parts.push(faint(place));
        }
    }
    if rows.is_empty() {
        parts.push(note(t("win.not_chosen")));
    }
    parts.push(bar([button(
        s,
        &format!("models:{feature}"),
        &t("win.to_models"),
        "",
        true,
        move |s, _| show(s, feature),
    )]));
    section(s, title(feature), art, parts)
}
fn title(feature: &str) -> &'static str {
    match feature {
        "stt" => "win.dictation_model",
        "tts" => "win.voices",
        "say" => "win.say_voice",
        "hear" => "win.live_model",
        "voice" => "win.live_voice",
        "subs" => "win.subs_model",
        _ => "win.image_model",
    }
}
/// Which of the places it can run at the model of a feature that listens uses.
fn listener_place(s: &App, feature: &str, file: &str) -> String {
    let engine = model(s, file)
        .map(|model| text(model, "engine"))
        .unwrap_or_default();
    let places = devices(s, feature, engine);
    let own = s.get(listener(feature).expect("it listens"));
    let on_cpu = own["device"] == "cpu";
    let (runtime, card) = (&own["runtime"], &own["graphics_card"]);
    places
        .iter()
        .filter(|one| (one.id == "cpu") == on_cpu)
        .min_by_key(|one| (*runtime != *one.runtime, *card != *one.id))
        .or(places.first())
        .map(|one| one.id.clone())
        .unwrap_or_default()
}
/// The one model that is chosen still has to be downloaded.
fn missing(s: &App, feature: &str) -> bool {
    let one = binding(s, feature, None);
    let online = one["remote"]["enabled"] == true || (feature == "ocr" && online_images(s));
    let chosen = one["model"].as_str().and_then(|id| model(s, id));
    !online && chosen.is_some_and(|model| model["installed"] != true)
}

// Choosing a model for one language

/// Opens the choice for one language, or for all of them.
pub fn assign(s: &mut App, feature: &'static str, language: Option<String>) {
    if !speech(feature) && s.adapters.is_none() {
        s.adapters = Some(Value::Null);
        s.run("webgpu-adapters", Value::Null, |s, answer, _| {
            s.adapters = answer.ok()
        });
    }
    let one = binding(s, feature, language.as_deref());
    let mut draft = json!({
        "online": one["remote"]["enabled"] == true,
        "model": one["model"],
        "device": device_of(s, feature, &one),
        "voice": one["voice"],
        "language": one["language"],
        "steps": one["steps"],
        "lowercase": one["lowercase"] == true,
        "connection": one["remote"]["primary"],
        "fallback": one["remote"]["fallback_to_local"] != false,
        "key_saved": false,
    });
    if feature == "ocr" {
        let provider = s.get("reading.ocr.provider").clone();
        draft["online"] = json!(provider["kind"] == "open_ai_compatible");
        draft["connection"] = if provider["base_url"].is_string() {
            provider
        } else {
            s.get("reading.ocr.saved_remote").clone()
        };
        draft["fallback"] = s.get("reading.ocr.fallback_to_local").clone();
        draft["key_saved"] = s.reader["ocr_key_saved"].clone();
    } else if listener(feature).is_none() {
        let slot = slot_now(s, feature, language.as_deref());
        s.run(
            "connection-secret",
            json!({ "slot": slot }),
            |s, answer, _| {
                if let (Ok(answer), true) = (answer, s.draft.is_object()) {
                    s.draft["key_saved"] = answer["saved"].clone();
                }
            },
        );
    }
    if !draft["connection"].is_object() {
        draft["connection"] = json!({});
    }
    s.draft = draft;
    s.take_secret("assign:key");
    s.fetched.remove(feature);
    s.open = None;
    s.dialog = Some(Dialog::Assign { feature, language });
}
/// Where the key for one connection is kept.
fn slot(feature: &str, language: Option<&str>) -> String {
    format!("{feature}.{}.primary", language.unwrap_or("single"))
}
/// The slot of the key that is saved now, which can be the one for reading aloud.
fn slot_now(s: &App, feature: &str, language: Option<&str>) -> String {
    binding(s, feature, language)["remote"]["primary"]["key_slot"]
        .as_str()
        .map_or_else(|| slot(feature, language), str::to_owned)
}
pub fn assign_dialog(s: &App, feature: &'static str, language: Option<&str>) -> El {
    let online = s.draft["online"] == true;
    let place = |id: &str, name: &str, value: bool| {
        radio(s, id, &t(name), online == value, move |s, _| {
            s.draft["online"] = json!(value)
        })
    };
    // What listens all the time always runs on this device.
    let mut body = vec![
        bar([
            place(
                "assign:local",
                if phone() {
                    "win.this_phone"
                } else {
                    "win.this_computer"
                },
                false,
            ),
            place("assign:online", "win.online_service", true).ml(18.0),
        ]),
        rule(),
    ];
    if listener(feature).is_some() {
        body.clear();
    }
    body.extend(if online {
        online_fields(s, feature)
    } else {
        local_fields(s, feature, language)
    });
    let connection = &s.draft["connection"];
    let ready = if online {
        !text(connection, "base_url").trim().is_empty()
            && !text(connection, "model").trim().is_empty()
    } else {
        s.draft["model"].is_string()
    };
    let own = language.map(str::to_owned);
    let title = language.map_or_else(
        || t("win.choose_model"),
        |code| {
            with(
                "win.choose_model_for",
                &[("language", &words::language(code))],
            )
        },
    );
    let mut buttons = Vec::new();
    if kind(feature) == "tts" && !online {
        let tongue = own.clone();
        buttons.push(button(
            s,
            "voice-test",
            &t("win.test_voice"),
            "sound16",
            ready && !s.is("voice-test"),
            move |s, _| test_voice(s, feature, tongue.as_deref()),
        ));
    }
    buttons.push(button(
        s,
        "dialog:ok",
        &t("win.ok"),
        "",
        ready,
        move |s, tx| {
            keep(s, feature, own.as_deref());
            s.close_dialog(tx);
        },
    ));
    buttons.push(button(
        s,
        "dialog:cancel",
        &t("win.cancel"),
        "",
        true,
        |s, tx| s.close_dialog(tx),
    ));
    dialog(s, &title, body, buttons)
}
fn local_fields(s: &App, feature: &'static str, only: Option<&str>) -> Vec<El> {
    let draft = &s.draft;
    let here: Vec<_> = models(s, feature)
        .filter(|model| model["installed"] == true || model["id"] == draft["model"])
        .filter(|model| only.is_none_or(|language| speaks(model, language)))
        .collect();
    if here.is_empty() {
        return vec![note(t("win.download_first"))];
    }
    let choices = here
        .iter()
        .map(|model| choice(text(model, "id"), full_name(model)))
        .collect();
    let mut body = vec![named(
        "win.model",
        true,
        combo(
            s,
            "assign:model",
            &t("win.model"),
            &draft["model"],
            choices,
            true,
            move |s, value, _| {
                s.draft["model"] = value;
                s.draft["voice"] = Value::Null;
                s.draft["lowercase"] = json!(false);
                s.draft["steps"] = Value::Null;
                s.draft["device"] = json!(device_now(s, feature));
            },
        ),
    )];
    let Some(chosen) = draft["model"].as_str().and_then(|id| model(s, id)) else {
        return body;
    };
    let places = devices(s, feature, text(chosen, "engine"));
    if places.is_empty() {
        body.push(bar([
            note(t("win.engine_missing")).grow(1.0).w(0.0),
            button(
                s,
                "assign:engine",
                &t("win.download"),
                "down16",
                true,
                move |s, _| {
                    let engine = s.draft["model"]
                        .as_str()
                        .and_then(|id| model(s, id))
                        .and_then(|model| engine_for(s, feature, model));
                    if let Some(id) = engine
                        .and_then(|one| one["action_asset"].as_str())
                        .map(str::to_owned)
                    {
                        s.install(id);
                    }
                },
            ),
        ]));
    } else {
        let now = json!(device_now(s, feature));
        let choices = places
            .into_iter()
            .map(|one| choice(one.id, one.name))
            .collect();
        body.push(named(
            "win.runs_on",
            true,
            combo(
                s,
                "assign:device",
                &t("win.runs_on"),
                &now,
                choices,
                true,
                |s, value, _| s.draft["device"] = value,
            ),
        ));
    }
    if feature == "ocr" {
        return body;
    }
    if only.is_none() {
        let mut choices = vec![choice("auto", t("win.detect_language"))];
        choices.extend(tongues(chosen));
        let now = draft["language"].as_str().unwrap_or("auto");
        body.push(named(
            "win.language",
            true,
            combo(
                s,
                "assign:language",
                &t("win.language"),
                &json!(now),
                choices,
                true,
                |s, value, _| {
                    s.draft["language"] = value;
                    s.draft["voice"] = Value::Null;
                },
            ),
        ));
    }
    if kind(feature) == "tts" {
        let id = text(chosen, "id");
        let tongue = only
            .or(draft["language"].as_str())
            .filter(|code| *code != "auto")
            .unwrap_or_default();
        let choices = voices_for(chosen, tongue);
        let now = json!(draft["voice"].as_str().map_or_else(
            || choices
                .first()
                .and_then(|one| one.value.as_str())
                .unwrap_or_default()
                .to_owned(),
            str::to_owned
        ));
        body.push(named(
            "win.voice",
            true,
            combo(
                s,
                "assign:voice",
                &t("win.voice"),
                &now,
                choices,
                true,
                |s, value, _| s.draft["voice"] = value,
            ),
        ));
        if id == "supertonic3" {
            let steps = draft["steps"].as_f64();
            let steps = steps.unwrap_or(f64::from(reader_core::routing::SUPERTONIC_STEPS));
            body.push(named(
                "win.steps",
                true,
                slider(
                    s,
                    "assign:steps",
                    &t("win.steps"),
                    steps,
                    range(5.0, 12.0, 1.0),
                    "",
                    true,
                    |s, value, _| s.draft["steps"] = number(value),
                ),
            ));
        } else if id == "kokoro" {
            body.push(check(
                "assign:lowercase",
                &t("win.voice_lowercase"),
                draft["lowercase"] == true,
                true,
                |s, value, _| s.draft["lowercase"] = json!(value),
            ));
        }
    }
    body
}
/// The device in the draft, or the first one when the engine cannot use that.
fn device_now(s: &App, feature: &str) -> String {
    let engine = s.draft["model"]
        .as_str()
        .and_then(|id| model(s, id))
        .map(|model| text(model, "engine").to_owned())
        .unwrap_or_default();
    let places = devices(s, feature, &engine);
    let same = places
        .iter()
        .find(|one| s.draft["device"] == *one.id)
        .or(places.first());
    same.map(|one| one.id.clone()).unwrap_or_default()
}
fn tongues(model: &Value) -> Vec<Choice> {
    let mut all: Vec<_> = list(&model["languages"])
        .filter_map(Value::as_str)
        .map(|code| Choice {
            also: own_name(code).to_owned(),
            ..choice(code, language(code))
        })
        .collect();
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

/// Kokoro's voices speak one language each. Supertonic's ten speak all of them.
static KOKORO: LazyLock<Vec<[String; 2]>> = LazyLock::new(|| {
    let all: Vec<Value> =
        serde_json::from_str(include_str!("../../assets/catalog/kokoro-voices.json"))
            .expect("valid voices");
    all.iter()
        .map(|voice| {
            [
                text(voice, "id").to_owned(),
                text(voice, "language").to_owned(),
            ]
        })
        .collect()
});
fn voice_name(model: &Value, id: &str) -> String {
    let Some(number) = id
        .strip_prefix("sid:")
        .and_then(|n| n.parse::<usize>().ok())
    else {
        let speaker = list(&model["speakers"]).find(|speaker| speaker["id"] == id);
        return speaker.map_or_else(
            || id.to_owned(),
            |speaker| {
                let who = if speaker["female"] == true {
                    "woman"
                } else {
                    "man"
                };
                let kind = format!("voice.{}_{who}", text(speaker, "accent"));
                format!("{id} · {}", t(&kind))
            },
        );
    };
    if model["own"] == true {
        let name = model["voices"][number].as_str().unwrap_or_default();
        return if name.is_empty() {
            with("voice.numbered", &[("number", &(number + 1).to_string())])
        } else {
            name.to_owned()
        };
    }
    let (kind, letter) = if number < 5 {
        ("voice.female", 'f')
    } else {
        ("voice.male", 'm')
    };
    let count = number % 5 + 1;
    format!(
        "{} · {}",
        with(kind, &[("number", &count.to_string())]),
        t(&format!("voice.{letter}{count}"))
    )
}
fn voices_for(model: &Value, tongue: &str) -> Vec<Choice> {
    let named: Vec<_> = list(&model["speakers"])
        .map(|speaker| text(speaker, "id"))
        .map(|id| choice(id, voice_name(model, id)))
        .collect();
    if !named.is_empty() {
        return named;
    }
    let numbered = if model["own"] == true {
        list(&model["voices"]).count()
    } else if model["id"] == "supertonic3" {
        10
    } else {
        0
    };
    if numbered > 0 {
        return (0..numbered)
            .map(|n| format!("sid:{n}"))
            .map(|id| choice(id.as_str(), voice_name(model, &id)))
            .collect();
    }
    let speaks = KOKORO
        .iter()
        .filter(|voice| tongue.is_empty() || voice[1] == tongue);
    speaks
        .map(|[id, tongue]| choice(id.as_str(), format!("{id} · {}", language(tongue))))
        .collect()
}
fn test_voice(s: &mut App, feature: &str, only: Option<&str>) {
    let tongue = only
        .or(s.draft["language"].as_str())
        .filter(|code| *code != "auto");
    let voice = s.draft["voice"]
        .as_str()
        .and_then(|id| KOKORO.iter().find(|voice| voice[0] == id))
        .map(|voice| voice[1].clone());
    let tongue = tongue
        .map(str::to_owned)
        .or(voice)
        .unwrap_or_else(|| if words::arabic() { "ar" } else { "en" }.into());
    // A voice says this in its own language, whatever language this window is in.
    let sample = match tongue.as_str() {
        "ar" => "هكذا يبدو هذا الصوت.",
        "es" => "Así suena esta voz.",
        "fr" => "Voici comment cette voix sonne.",
        "it" => "Ecco come suona questa voce.",
        "pt" => "É assim que esta voz soa.",
        "hi" => "यह आवाज़ ऐसी सुनाई देती है।",
        "zh" => "这就是这个声音的效果。",
        _ => "This is how this voice sounds.",
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let body = json!({"binding":local_binding(s, feature, only),"language":tongue,"text":sample,"session_id":now});
    s.act("voice-test", "preview-voice", body, |_, _, _| {});
}

fn online_fields(s: &App, feature: &'static str) -> Vec<El> {
    let connection = &s.draft["connection"];
    let saved = s.draft["key_saved"] == true;
    let mut body = vec![
        named(
            "win.address",
            true,
            field(
                s,
                "assign:url",
                &t("win.address"),
                text(connection, "base_url"),
                true,
                |s, value, _| s.draft["connection"]["base_url"] = json!(value.trim()),
            ),
        ),
        named(
            "win.api_key",
            true,
            secret(s, "assign:key", &t("win.api_key"), saved),
        ),
        named(
            "win.model",
            true,
            online_model(
                s,
                feature,
                "assign:remote",
                text(connection, "model"),
                |s, value, _| s.draft["connection"]["model"] = json!(value.trim()),
            ),
        ),
    ];
    if kind(feature) == "tts" {
        body.push(named(
            "win.voice",
            true,
            remote_list(
                s,
                feature,
                "voices",
                "assign:remote-voice",
                "win.voice",
                text(connection, "voice"),
                |s, value, _| s.draft["connection"]["voice"] = json!(value.trim()),
            ),
        ));
    }
    let hint: Value = serde_json::from_str(include_str!("../../assets/provider-prompts.json"))
        .expect("valid prompts");
    body.push(note(t("win.instructions")));
    let prompt = connection["prompt"]
        .as_str()
        .filter(|text| !text.is_empty())
        .unwrap_or(if feature == "stt" {
            ""
        } else {
            text(&hint, kind(feature))
        })
        .to_owned();
    body.push(
        area(
            s,
            "assign:prompt",
            &t("win.instructions"),
            &prompt,
            false,
            |s, value, _| s.draft["connection"]["prompt"] = json!(value),
        )
        .h(64.0),
    );
    if feature == "ocr" {
        let kinds = options(&[
            ("chat_completions", "win.api_chat"),
            ("responses", "win.api_responses"),
        ]);
        let now = json!(connection["api"].as_str().unwrap_or("chat_completions"));
        body.push(named(
            "win.api_kind",
            true,
            combo(
                s,
                "assign:api",
                &t("win.api_kind"),
                &now,
                kinds,
                true,
                |s, value, _| s.draft["connection"]["api"] = value,
            ),
        ));
        body.push(faint(t("win.online_images")));
    }
    body.push(check(
        "assign:fallback",
        &t(if phone() {
            "win.fallback_phone"
        } else {
            "win.fallback"
        }),
        s.draft["fallback"] == true,
        true,
        |s, value, _| s.draft["fallback"] = json!(value),
    ));
    body
}
/// A model name to type, or to pick once the service has sent its list.
pub fn online_model(
    s: &App,
    feature: &'static str,
    id: &'static str,
    value: &str,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    row().grow(1.0).min_w(0.0).gap(6.0).child(remote_list(s, feature, "models", id, "win.model", value, f)).child(button(s, "fetch", &t("win.fetch"), "", !s.is("fetch"), move |s, _| {
        let connection = &s.draft["connection"];
        let mut body = if feature == "cleanup" {
            json!({"base_url":s.str("cleanup.base_url"),"api_key":s.typed_secret("cleanup-key")})
        } else {
            json!({"base_url":connection["base_url"],"api_key":s.typed_secret("assign:key"),"model":connection["model"]})
        };
        if let (Some(Dialog::Assign { language, .. }), true) = (&s.dialog, matches!(kind(feature), "stt" | "tts")) {
            body["key_slot"] = json!(slot_now(s, feature, language.as_deref()));
        }
        body["feature"] = json!(kind(feature));
        s.act("fetch", "provider-discovery", body, move |s, answer, _| {
            s.say(with("win.fetched", &[("count", &list(&answer["models"]).count().to_string())]));
            s.fetched.insert(feature.into(), answer);
        });
    }))
}
fn remote_list(
    s: &App,
    feature: &str,
    kind: &str,
    id: &'static str,
    name: &str,
    value: &str,
    f: impl Fn(&mut App, String, &mut Tx) + 'static,
) -> El {
    let mut choices: Vec<_> = s
        .fetched
        .get(feature)
        .into_iter()
        .flat_map(|all| list(&all[kind]))
        .map(|one| {
            choice(
                text(one, "id"),
                one["label"].as_str().unwrap_or(text(one, "id")),
            )
        })
        .collect();
    if choices.is_empty() {
        return field(s, id, &t(name), value, true, f);
    }
    if !value.is_empty() && !choices.iter().any(|one| one.value == value) {
        choices.insert(0, choice(value, value));
    }
    combo(
        s,
        id,
        &t(name),
        &json!(value),
        choices,
        true,
        move |s, value, tx| f(s, value.as_str().unwrap_or_default().to_owned(), tx),
    )
}

/// The draft as a choice of model on this device, on top of what was saved before.
fn local_binding(s: &App, feature: &str, only: Option<&str>) -> Value {
    let mut one = binding(s, feature, only);
    let draft = &s.draft;
    let device = device_now(s, feature);
    let engine = draft["model"]
        .as_str()
        .and_then(|id| model(s, id))
        .map(|model| text(model, "engine"))
        .unwrap_or_default();
    let place = devices(s, feature, engine)
        .into_iter()
        .find(|one| one.id == device);
    one["model"] = draft["model"].clone();
    one["runtime"] = place
        .as_ref()
        .map_or(Value::Null, |place| json!(place.runtime));
    one["device"] = json!(if place.is_none() || device == "cpu" {
        "cpu"
    } else {
        "gpu"
    });
    if !speech(feature) {
        let fields = one.as_object_mut().expect("binding");
        fields.shift_remove("remote");
        fields.shift_remove("webgpu_adapter");
        fields.insert("voice".into(), draft["voice"].clone());
        fields.insert("steps".into(), draft["steps"].clone());
        fields.insert("lowercase".into(), draft["lowercase"].clone());
        if only.is_none() && draft["language"].is_string() {
            fields.insert("language".into(), draft["language"].clone());
        }
        if let Some(index) = place.and_then(|place| place.webgpu) {
            fields.insert("webgpu_adapter".into(), json!(index));
        }
    }
    one
}
fn keep(s: &mut App, feature: &'static str, only: Option<&str>) {
    if let Some(base) = listener(feature) {
        let one = local_binding(s, feature, only);
        let device = device_now(s, feature);
        let card = (!matches!(&*device, "" | "cpu" | "cuda")).then_some(device);
        let own = one["model"].as_str().filter(|file| *file != RECOMMENDED);
        let language = s.draft["language"].as_str().unwrap_or("auto");
        return s.set_all(vec![
            (format!("{base}.model"), json!(own)),
            (format!("{base}.language"), json!(language)),
            (format!("{base}.device"), one["device"].clone()),
            (format!("{base}.runtime"), one["runtime"].clone()),
            (format!("{base}.graphics_card"), json!(card)),
        ]);
    }
    let online = s.draft["online"] == true;
    let key = s.take_secret("assign:key");
    // A key typed here is for this choice alone. Without one, the saved key stays in use.
    let slot = if key.trim().is_empty() {
        slot_now(s, feature, only)
    } else {
        slot(feature, only)
    };
    if !key.trim().is_empty() {
        let body = if feature == "ocr" {
            json!({"ocr":key})
        } else {
            json!({"slot":slot,"value":key})
        };
        s.act(
            "key",
            if feature == "ocr" {
                "reader-secrets"
            } else {
                "connection-secret"
            },
            body,
            |s, _, _| {
                s.run("reader", Value::Null, |s, answer, _| {
                    if let Ok(value) = answer {
                        s.reader = value;
                    }
                });
            },
        );
    }
    let draft = &s.draft;
    let connection = &draft["connection"];
    let part = |key: &str| text(connection, key).to_owned();
    if online && feature == "ocr" {
        let provider = json!({"kind":"open_ai_compatible","base_url":part("base_url"),"model":part("model"),"api":connection["api"].as_str().unwrap_or("chat_completions"),"prompt":part("prompt")});
        let changes = vec![
            ("reading.ocr.provider".to_owned(), provider),
            (
                "reading.ocr.fallback_to_local".to_owned(),
                draft["fallback"].clone(),
            ),
        ];
        return s.set_all(changes);
    }
    // What is left empty is left out, so the settings file stays short.
    let mut primary = Map::new();
    for name in ["prompt", "base_url", "model", "voice"] {
        if !part(name).is_empty() && (name != "voice" || kind(feature) == "tts") {
            primary.insert(name.into(), json!(part(name)));
        }
    }
    primary.insert("key_slot".into(), json!(slot));
    let remote = json!({"enabled":online,"primary":primary,"fallback_to_local":draft["fallback"]});
    let known = !part("base_url").is_empty();
    let mut changes: Vec<(String, Value)> = Vec::new();
    if feature != "stt" {
        let mut one = if online {
            binding(s, feature, only)
        } else {
            local_binding(s, feature, only)
        };
        if kind(feature) == "tts" && known {
            one["remote"] = remote;
        }
        if feature == "ocr" {
            changes.push((
                "reading.ocr.provider".into(),
                json!({"kind":"local_paddle"}),
            ));
            let before = s.get("reading.ocr.provider");
            if before["kind"] == "open_ai_compatible" {
                changes.push(("reading.ocr.saved_remote".into(), before.clone()));
            }
        }
        s.set_all(changes);
        let part = only.map_or_else(
            || "single".to_owned(),
            |language| format!("languages.{language}"),
        );
        return store(s, feature, &part, one);
    }
    if known {
        match only {
            Some(language) => {
                let mut all = s
                    .get("speech.remote_languages")
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                all.insert(language.into(), remote);
                changes.push(("speech.remote_languages".into(), Value::Object(all)));
            }
            None => {
                primary.shift_remove("voice");
                primary.insert("fallback_to_local".into(), draft["fallback"].clone());
                changes.push((
                    "speech.remote_openai_compatible".into(),
                    Value::Object(primary),
                ));
            }
        }
    }
    if only.is_none() {
        changes.push((
            "speech.provider".into(),
            json!(if online {
                "remote_openai_compatible"
            } else {
                "local"
            }),
        ));
    }
    if !online {
        let one = local_binding(s, feature, only);
        let device = device_now(s, feature);
        if !matches!(&*device, "" | "cpu" | "cuda") {
            changes.push(("speech.vulkan_adapter".into(), json!(device)));
        }
        match only {
            Some(language) => {
                for (map, key) in [
                    ("language_models", "model"),
                    ("language_runtimes", "runtime"),
                    ("language_devices", "device"),
                ] {
                    let mut all = s
                        .get(&format!("speech.{map}"))
                        .as_object()
                        .cloned()
                        .unwrap_or_default();
                    all.insert(language.into(), one[key].clone());
                    changes.push((format!("speech.{map}"), Value::Object(all)));
                }
            }
            None => {
                let folder = runtimes(s, "stt")
                    .find(|runtime| runtime["id"] == one["runtime"])
                    .and_then(|runtime| runtime["directory"].as_str())
                    .unwrap_or_default();
                changes.push(("speech.single_model_filename".into(), one["model"].clone()));
                changes.push(("speech.runtime_dir".into(), json!(folder)));
                changes.push(("speech.inference_device".into(), one["device"].clone()));
                changes.push((
                    "speech.transcription_language".into(),
                    json!(draft["language"].as_str().unwrap_or("auto")),
                ));
            }
        }
    }
    s.set_all(changes);
}

/// The languages that the phone's keyboard switches between. Without a choice, they are those of the phone.
pub fn keyboard_languages(s: &App) -> El {
    const ID: &str = "android.languages";
    let all: Vec<String> = rows_of_keyboard(s);
    let picked = all.iter().any(|code| code == s.selected(ID)) && all.len() > 1;
    let lines: Vec<_> = all
        .iter()
        .map(|code| entry(code, vec![language(code)]))
        .collect();
    let height = 26.0 + tall(22.0) * lines.len().clamp(1, 5) as f32;
    let kept = all.clone();
    col()
        .w_full()
        .gap(6.0)
        .child(note(t("win.keyboard_languages_help")))
        .child(
            table(
                s,
                ID,
                vec![column(t("win.language"), 0.0)],
                lines,
                &t("win.no_keyboards"),
                |_, _| {},
            )
            .grow(0.0)
            .flex_basis(height),
        )
        .child(bar([
            button(
                s,
                "keyboard-add",
                &t("win.add_language"),
                "",
                true,
                |s, tx| {
                    s.draft = Value::Null;
                    s.show(
                        Dialog::AddLanguage {
                            feature: "keyboard",
                        },
                        tx,
                    )
                },
            ),
            button(
                s,
                "keyboard-remove",
                &t("win.remove"),
                "",
                picked,
                move |s, _| {
                    let left: Vec<_> = kept.iter().filter(|code| *code != s.selected(ID)).collect();
                    s.set(ID, json!(left));
                },
            ),
        ]))
}
fn rows_of_keyboard(s: &App) -> Vec<String> {
    let chosen: Vec<String> = list(s.get("android.languages"))
        .filter_map(|code| Some(code.as_str()?.to_owned()))
        .collect();
    if chosen.is_empty() {
        list(&s.state["keyboard_languages"]["languages"])
            .filter_map(|one| Some(one["id"].as_str()?.to_owned()))
            .collect()
    } else {
        chosen
    }
}

pub fn add_language(s: &App, feature: &'static str) -> El {
    let keyboard = feature == "keyboard";
    let spoken = rows_of_keyboard(s);
    let base = format!("{}.languages", source_of(s, feature));
    let have = at(&s.config, &base);
    let mut choices: Vec<Choice> = Vec::new();
    for one in models(s, if keyboard { "stt" } else { feature }).flat_map(tongues) {
        let code = one.value.as_str().unwrap_or_default();
        let new = if keyboard {
            !spoken.iter().any(|have| have == code)
        } else {
            have[code].is_null()
        };
        if new && !choices.iter().any(|other| other.value == one.value) {
            choices.push(one);
        }
    }
    choices.sort_by(|a, b| a.name.cmp(&b.name));
    let ready = s.draft.is_string();
    dialog(
        s,
        &t("win.add_language"),
        [
            note(t(if keyboard {
                "win.keyboard_languages_help"
            } else {
                "win.add_language_help"
            })),
            named(
                "win.language",
                true,
                combo(
                    s,
                    "add:language",
                    &t("win.language"),
                    &s.draft,
                    choices,
                    true,
                    |s, value, _| s.draft = value,
                ),
            ),
        ],
        [
            button(s, "dialog:ok", &t("win.ok"), "", ready, move |s, tx| {
                let code = s.draft.as_str().unwrap_or_default().to_owned();
                if keyboard {
                    let mut all = rows_of_keyboard(s);
                    all.push(code);
                    s.set("android.languages", json!(all));
                    s.close_dialog(tx);
                    return;
                }
                let mut one = binding(s, feature, None);
                for part in ["model", "voice", "steps", "language", "remote"] {
                    one.as_object_mut().expect("binding").shift_remove(part);
                }
                one["lowercase"] = json!(false);
                store(s, feature, &format!("languages.{code}"), one);
                assign(s, feature, Some(code));
                tx.focus_when_shown("dialog", false);
            }),
            button(s, "dialog:cancel", &t("win.cancel"), "", true, |s, tx| {
                s.close_dialog(tx)
            }),
        ],
    )
}

// CUDA

const CUDA: &str = "nvidia-runtime";
/// The one download for NVIDIA cards, which all models share. Everything else that runs a model
/// comes with the app or with the model.
fn cuda_button(s: &App) -> Option<El> {
    let bundle = asset(s, CUDA).filter(|bundle| bundle["available"] == true)?;
    let here = bundle["installed"] == true;
    let card = list(&s.modules["vulkan_adapters"]).any(|card| card["vendor_id"] == NVIDIA);
    if !shown("win.cuda_get") || !(card || here) {
        return None;
    }
    if let Some((share, _)) = job(s, CUDA) {
        let share = format!("{:.0}%", share * 100.0);
        let name = with("win.cuda_stop", &[("share", &share)]);
        return Some(button(s, "cuda", &name, "", true, |s, _| cuda(s, "cancel")));
    }
    let bytes = bundle["bytes"].as_f64().unwrap_or_default();
    let (name, body, yes, act, art) = if here {
        (
            "win.cuda_remove",
            t("win.cuda_remove_help"),
            t("win.remove"),
            Act::RemoveCuda,
            "",
        )
    } else {
        (
            "win.cuda_get",
            with("win.cuda_help", &[("size", &size(bytes / 1e6))]),
            t("win.download"),
            Act::GetCuda,
            "down16",
        )
    };
    let on = !s.is("cuda");
    Some(button(s, "cuda", &t(name), art, on, move |s, tx| {
        let dialog = Dialog::Confirm {
            title: "CUDA".into(),
            body: body.clone(),
            yes: yes.clone(),
            act: act.clone(),
        };
        s.show(dialog, tx)
    }))
}
/// Installs, cancels or removes it.
pub fn cuda(s: &mut App, action: &'static str) {
    s.act(
        "cuda",
        "asset-action",
        json!({"action":action,"id":CUDA}),
        |s, _, _| {
            s.load();
            s.refresh_models();
            s.check_assets();
        },
    )
}

// The first start

const FEATURES: [(&str, &str, &str); 4] = [
    ("stt", "win.dictation", "win.welcome_dictation"),
    ("tts", "win.text_to_voice", "win.welcome_reading"),
    ("ocr", "win.screen_to_text", "win.welcome_images"),
    ("subs", "win.subtitles", "win.subtitles_hint"),
];
/// The recommended model to start with: a small one, and for reading aloud one that speaks the user's languages.
fn starter<'a>(s: &'a App, feature: &'a str) -> Option<&'a Value> {
    let english = !words::arabic()
        && list(&s.state["keyboard_languages"]["languages"]).all(|one| one["id"] == "en");
    let reason = match feature {
        "tts" if english => "best",
        "tts" => "multilingual",
        _ => "small",
    };
    models(s, feature).find(|model| {
        if feature == "subs" {
            model["id"] == RECOMMENDED
        } else {
            model["recommendation"] == reason
        }
    })
}
/// Most people come for voice typing. The rest is downloaded only by those who tick it.
fn wanted(s: &App, feature: &str) -> bool {
    s.draft[feature].as_bool().unwrap_or(feature == "stt")
}
pub fn welcome(s: &App) -> El {
    let ticked = |feature: &str| wanted(s, feature);
    let mut total = 0.0;
    let mut engines = std::collections::BTreeMap::new();
    let mut parts = vec![row()
        .w_full()
        .gap(14.0)
        .items_center()
        .child(icon("small", 32.0))
        .child(note(t("win.welcome")).grow(1.0).w(0.0))];
    let mut boxes = Vec::new();
    for (feature, name, help) in FEATURES {
        let Some(model) = starter(s, feature) else {
            continue;
        };
        let engine =
            engine_for(s, feature, model).and_then(|one| asset(s, text(one, "action_asset")));
        let own = if model["installed"] == true {
            0.0
        } else {
            model["size_mb"].as_f64().unwrap_or_default()
        };
        if ticked(feature) {
            total += own;
            if let Some(engine) = engine {
                engines.insert(
                    text(engine, "id"),
                    engine["bytes"].as_f64().unwrap_or_default() / 1e6,
                );
            }
        }
        boxes.push(
            col()
                .w_full()
                .gap(2.0)
                .child(check(
                    &format!("welcome:{feature}"),
                    &t(name),
                    ticked(feature),
                    true,
                    move |s, value, _| {
                        if !s.draft.is_object() {
                            s.draft = json!({});
                        }
                        s.draft[feature] = json!(value);
                    },
                ))
                .child(row().w_full().pl(22.0).child(faint(format!(
                    "{} {} · {}",
                    t(help),
                    full_name(model),
                    if own > 0.0 {
                        size(own)
                    } else {
                        t("win.installed")
                    }
                )))),
        );
    }
    total += engines.values().sum::<f64>();
    let waiting = boxes.is_empty();
    parts.push(if waiting {
        note(t("win.getting_models"))
    } else {
        group(&t("win.what_you_want"), "info", boxes)
    });
    let themes = options(&[
        ("auto", "win.same_as_system"),
        ("light", "win.light"),
        ("dark", "win.dark"),
        ("oled", "win.oled"),
    ]);
    let languages = vec![
        choice("auto", t("win.same_as_system")),
        choice("en", "English"),
        choice("ar", "العربية"),
    ];
    parts.push(named(
        "win.language",
        true,
        combo(
            s,
            "welcome:language",
            &t("win.language"),
            s.get("general.ui_language"),
            languages,
            true,
            |s, value, _| s.set("general.ui_language", value),
        ),
    ));
    parts.push(named(
        "win.theme",
        true,
        combo(
            s,
            "welcome:theme",
            &t("win.theme"),
            s.get("general.ui_theme"),
            themes,
            true,
            |s, value, _| s.set("general.ui_theme", value),
        ),
    ));
    if shown("win.caps_tap") {
        // Only a tip: nothing changes until it is ticked.
        parts.push(group(
            &t("win.tip"),
            "bulb",
            [
                check(
                    "welcome:caps",
                    &t("win.caps_welcome"),
                    s.str("general.capslock_behavior") == "always_off",
                    true,
                    |s, on, _| {
                        let keep = if on { "always_off" } else { "preserve_tap" };
                        s.set("general.capslock_behavior", json!(keep));
                    },
                ),
                row().w_full().pl(22.0).child(faint(t("win.caps_hint"))),
            ],
        ));
    }
    let name = if total > 0.0 {
        with("win.welcome_go", &[("size", &size(total))])
    } else {
        t("win.welcome_done")
    };
    dialog(
        s,
        &t("win.welcome_title"),
        parts,
        [
            button(
                s,
                "dialog:ok",
                &name,
                if total > 0.0 { "down16" } else { "" },
                !waiting,
                |s, tx| {
                    for (feature, model) in first_models(s) {
                        match model["installed"] == true {
                            true => choose(s, feature, &model),
                            false => download(s, feature, &model),
                        }
                    }
                    start(s, tx);
                },
            ),
            button(s, "dialog:cancel", &t("win.skip"), "", true, start),
        ],
    )
}
/// What was ticked. A model that is here already, as after a reset, is only put to use.
fn first_models(s: &App) -> Vec<(&'static str, Value)> {
    let ticked = FEATURES.iter().filter(|one| wanted(s, one.0));
    ticked
        .filter_map(|one| Some((one.0, starter(s, one.0)?.clone())))
        .collect()
}
/// Leaves the welcome for the first page someone needs.
fn start(s: &mut App, tx: &mut Tx) {
    s.close_dialog(tx);
    // Android has to allow the keyboard and the microphone first.
    s.go(0, phone().then_some(2));
}

/// Snapshots only: the lists as they look with something installed, whatever this computer has.
pub fn sample(s: &mut App) {
    if !crate::platform::headless() {
        return;
    }
    s.sampled = true;
    let mark = |list: &mut Value, ids: &[&str]| {
        for one in list.as_array_mut().into_iter().flatten() {
            one["installed"] = json!(ids.contains(&text(one, "id")));
        }
    };
    let speech = "cohere-transcribe-2-nano-q4_k.gguf";
    mark(
        &mut s.modules["models"],
        &[speech, "supertonic3", "paddle-pp-ocrv6-tiny-rec"],
    );
    mark(
        &mut s.modules["runtimes"],
        &["crispasr-vulkan", "sherpa-cpu", "paddle-cpu"],
    );
    // One that somebody added, with a choice of engine.
    if let Some(models) = s.modules["models"].as_array_mut() {
        models.retain(|model| model["own"] != true);
        models.push(json!({"id":"my-model.gguf","feature":"stt","engine":"crispasr","label":"my-model","own":true,"installed":true,"languages":[],"size_mb":310}));
        models.push(json!({"id":"voices/my-voice","feature":"tts","engine":"sherpa","label":"my-voice","own":true,"installed":true,"languages":["ar"],"voices":[""],"asset":"voices/my-voice","size_mb":61}));
    }
    s.state["keyboard_languages"]["languages"] = json!([{"id":"en"},{"id":"ar"}]);
    s.config["speech"]["language_models"] = json!({"en":speech,"ar":speech});
    s.config["speech"]["language_runtimes"] =
        json!({"en":"crispasr-vulkan","ar":"crispasr-vulkan"});
    s.config["speech"]["language_devices"] = json!({"en":"gpu","ar":"cpu"});
    s.config["reading"]["speech"]["selection"]["single"]["model"] = json!("supertonic3");
    s.downloads.insert(
        "ggml-tiny-q5_1.bin".into(),
        crate::state::Download {
            done: 21,
            total: 32,
            phase: "downloading".into(),
        },
    );
    // This runs again when the models are read, and a scene may have marked another one.
    if s.selected("models:stt").is_empty() {
        s.select("models:stt", "Cohere Transcribe 2.0 Nano");
    }
    s.speed
        .insert(speech.into(), with("win.speed", &[("times", "48")]));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A newcomer downloads voice typing alone, but can tick everything else.
    #[test]
    fn the_first_start_asks_only_for_voice_typing() {
        let mut s = App::new(None, None);
        let ticked = |s: &App| -> Vec<&str> {
            let all = FEATURES.iter().map(|one| one.0);
            all.filter(|feature| wanted(s, feature)).collect()
        };
        s.draft = Value::Null;
        assert_eq!(ticked(&s), ["stt"]);
        s.draft = json!({"ocr":true,"stt":false});
        assert_eq!(ticked(&s), ["ocr"]);

        // After a reset the models are still here, and have to be chosen again.
        let model = |id: &str, feature: &str, here: bool| json!({"id":id,"feature":feature,"installed":here,"recommendation":"small"});
        s.modules = json!({"models":[model("a", "stt", true), model("b", "tts", true), model("c", "ocr", false)]});
        s.draft = json!({"ocr":true});
        let first = first_models(&s);
        let first: Vec<_> = first
            .iter()
            .map(|one| (one.0, text(&one.1, "id")))
            .collect();
        assert_eq!(first, [("stt", "a"), ("ocr", "c")]);
    }
    /// The best voice speaks English only, so others start with the one that speaks their language.
    #[test]
    fn the_first_voice_speaks_the_languages_of_the_user() {
        let mut s = App::new(None, None);
        let voice = |id: &str, reason: Option<&str>| json!({"id":id,"feature":"tts","label":id,"installed":id=="supertonic3","recommended":reason.is_some(),"recommendation":reason});
        s.modules = json!({"models":[voice("kokoro", None), voice("supertonic3", Some("multilingual")), voice("phonon", Some("best"))]});
        for (languages, expected) in [
            (json!([]), "phonon"),
            (json!([{"id":"en"}]), "phonon"),
            (json!([{"id":"en"},{"id":"ar"}]), "supertonic3"),
            (json!([{"id":"de"}]), "supertonic3"),
        ] {
            s.state = json!({"keyboard_languages":{"languages":languages}});
            assert_eq!(starter(&s, "tts").unwrap()["id"], expected);
        }
        let names: Vec<_> = families(&s, "tts")
            .iter()
            .map(|one| one.name.clone())
            .collect();
        assert_eq!(names, ["phonon", "supertonic3", "kokoro"]);
    }
    #[test]
    fn the_typing_window_shares_the_reading_voice_until_it_gets_its_own() {
        let mut s = App::new(None, None);
        const READING: &str = "reading.speech.selection";
        let voice = |s: &App, path: &str| s.get(&format!("{path}.single.voice")).clone();
        store(
            &mut s,
            "tts",
            "single",
            json!({"model":"kokoro","voice":"af_heart"}),
        );
        assert!(shares(&s, "say"));
        assert_eq!(binding(&s, "say", None)["voice"], "af_heart");

        store(&mut s, "say", "mode", json!("single_model"));
        assert!(!shares(&s, "say"));
        assert_eq!(
            binding(&s, "say", None)["voice"],
            "af_heart",
            "starts the same"
        );
        store(&mut s, "say", "single.voice", json!("af_bella"));
        assert_eq!(voice(&s, OWN_VOICE), "af_bella");
        assert_eq!(voice(&s, READING), "af_heart");
        // How text is read out is a setting of its own for each.
        assert_eq!(
            s.voice_paths("clean_text"),
            [format!("{READING}.single.clean_text")]
        );

        s.reset(SAY_KEYS);
        assert!(shares(&s, "say"));
    }
    /// The processor's name beside "Vulkan" tells that its built-in graphics are used, and not
    /// the graphics card or the processor itself.
    #[test]
    fn built_in_graphics_go_by_the_name_of_the_processor() {
        let mut s = App::new(None, None);
        let engine = |feature: &str, engine: &str, backend: &str| json!({"id":backend,"feature":feature,"engine":engine,"backend":backend,"installed":true});
        s.modules = json!({
            "cpu_name": "Intel Core i7",
            "vulkan_adapters": [
                {"id":"a","name":"NVIDIA GeForce RTX 3050 Ti","kind":1,"vendor_id":NVIDIA},
                {"id":"b","name":"Intel(R) UHD Graphics","kind":2,"vendor_id":0x8086}],
            "runtimes": [
                engine("stt", "parakeet", "vulkan"), engine("stt", "parakeet", "cuda"),
                engine("tts", "sherpa", "webgpu"), engine("tts", "sherpa", "cpu")],
        });
        s.adapters = Some(json!({"adapters":[
            {"index":0,"name":"NVIDIA GeForce RTX 3050 Ti","kind":1,"available":true},
            {"index":1,"name":"Intel(R) UHD Graphics","kind":2,"available":true}]}));
        let names = |feature, engine| -> Vec<String> {
            let all = devices(&s, feature, engine).into_iter();
            all.map(|one| one.name).collect()
        };
        assert_eq!(
            names("stt", "parakeet"),
            [
                "NVIDIA GeForce RTX 3050 Ti · CUDA",
                "NVIDIA GeForce RTX 3050 Ti · Vulkan",
                "Intel Core i7 · Vulkan",
                "Intel Core i7 · CPU"
            ]
        );
        assert_eq!(
            names("tts", "sherpa"),
            [
                "NVIDIA GeForce RTX 3050 Ti · Dawn",
                "Intel Core i7 · Dawn",
                "Intel Core i7 · CPU"
            ]
        );
    }
    #[test]
    fn a_model_can_be_left_without_deleting_it() {
        let mut s = App::new(None, None);
        s.config["speech"]["selection_mode"] = json!("follow_keyboard");
        s.config["speech"]["language_models"] = json!({"en":"a.gguf","ar":"b.gguf"});
        s.state["keyboard_languages"] = json!({"languages":[{"id":"en"},{"id":"ar"}]});
        stop_using(&mut s, "stt", &json!({"id":"a.gguf","label":"a"}));
        let speech = s.get("speech.language_models");
        assert_eq!(*speech, json!({"en":null,"ar":"b.gguf"}));

        let voice = |s: &App| s.get("reading.speech.selection.single").clone();
        store(&mut s, "tts", "mode", json!("single_model"));
        store(
            &mut s,
            "tts",
            "single",
            json!({"model":"kokoro","voice":"af_heart","device":"gpu"}),
        );
        assert!(in_use(&s, "tts", "kokoro"));
        stop_using(&mut s, "tts", &json!({"id":"kokoro","label":"Kokoro"}));
        assert!(!in_use(&s, "tts", "kokoro"));
        assert_eq!(voice(&s)["voice"], Value::Null);
        assert_eq!(voice(&s)["device"], "gpu", "the next model runs there too");
    }
    #[test]
    fn file_names_become_names() {
        let name = |label: &str| full_name(&json!({"feature":"stt","label":label}));
        assert_eq!(name("tdt-0.6b-v3 · q8_0"), "Parakeet TDT 0.6B v3 (q8_0)");
        assert_eq!(name("tdt_ctc-110m · f16"), "Parakeet TDT CTC 110M (f16)");
        assert_eq!(
            name("realtime_eou_120m-v1 · q4_k"),
            "Parakeet Realtime EOU 120M v1 (q4_k)"
        );
        assert_eq!(
            name("nemotron-3.5-asr-streaming-0.6b · q4_k"),
            "Nemotron 3.5 Streaming 0.6B (q4_k)"
        );
        assert_eq!(name("Whisper Tiny · q5_1"), "Whisper Tiny (q5_1)");
    }
    #[test]
    fn a_voice_is_offered_only_for_its_language() {
        let of = |id: &str| json!({ "id": id });
        assert!(voices_for(&of("kokoro"), "es")
            .iter()
            .all(|voice| voice.name.contains("Spanish")));
        let supertonic = of("supertonic3");
        assert_eq!(voices_for(&supertonic, "ar").len(), 10);
        assert_eq!(
            voice_name(&supertonic, "sid:7"),
            "Man 3 · Confident, polished"
        );
        let own = json!({"id":"voices/mine","own":true,"label":"mine · x","voices":["Ann",""]});
        let voices = voices_for(&own, "en");
        assert_eq!(voices[0].name, "Ann");
        assert_eq!(voices[1].name, "Voice 2");
        assert_eq!(full_name(&own), "mine · x");
    }
}
