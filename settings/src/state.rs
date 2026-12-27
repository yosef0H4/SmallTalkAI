//! What the window knows, and how it talks to the rest of the app.
//!
//! Changes show at once and are saved in order by one thread. Everything that can take longer
//! runs on its own thread and hands back a closure, so the window never waits.
use crate::words;
use rune::{SecretInput, TextEdit, Tx, Waker};
use serde_json::{json, Map, Value};
use smalltalkai::config::AppConfig;
use smalltalkai::settings::{Backend, ServiceError};
use smalltalkai::transcript::{Format, Transcript};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::LazyLock;
use std::sync::{Arc, Mutex};
use std::time::Duration;

type Done = Box<dyn FnOnce(&mut App, &mut Tx) + Send>;
enum Save {
    Set(Vec<(String, Value)>),
    Reset(Vec<String>),
}

/// Sends work back to the window from any thread.
#[derive(Clone)]
pub struct Post {
    send: Sender<Done>,
    waker: Arc<Mutex<Option<Waker>>>,
}
impl Post {
    pub fn send(&self, done: impl FnOnce(&mut App, &mut Tx) + Send + 'static) -> bool {
        let sent = self.send.send(Box::new(done)).is_ok();
        if let Some(waker) = &*self.waker.lock().expect("waker") {
            waker();
        }
        sent
    }
}

/// A transcript with times, as the first page shows it.
pub struct Shown {
    pub said: Transcript,
    pub format: Format,
    /// The text of the formats that are not shown, with the user's changes.
    pub edited: HashMap<Format, String>,
}

/// A recording that is being turned into text.
#[derive(Clone, Default)]
pub struct Opening {
    /// In percent.
    pub done: Arc<AtomicU32>,
    pub stop: Arc<AtomicBool>,
}

#[derive(Clone, PartialEq)]
pub enum Dialog {
    Welcome,
    /// Choose the model for one feature, for all languages or one.
    Assign {
        feature: &'static str,
        language: Option<String>,
    },
    AddLanguage {
        feature: &'static str,
    },
    AddApp,
    AddOverride,
    /// A sentence for one press: a new one, or the one at this place.
    Sentence {
        at: Option<usize>,
    },
    Shortcut {
        path: String,
        waiting: bool,
        problem: String,
    },
    PageKeys {
        events: Vec<Value>,
    },
    Cycle,
    Confirm {
        title: String,
        body: String,
        yes: String,
        act: Act,
    },
}
impl Dialog {
    pub fn width(&self) -> f32 {
        match self {
            Self::Welcome => 500.0,
            Self::Assign { .. } => 520.0,
            Self::AddLanguage { .. } => 360.0,
            Self::AddApp | Self::AddOverride | Self::Sentence { .. } => 440.0,
            Self::Shortcut { .. } | Self::PageKeys { .. } => 400.0,
            Self::Cycle => 380.0,
            Self::Confirm { .. } => 430.0,
        }
    }
}
#[derive(Clone, PartialEq)]
pub enum Act {
    Exit,
    FactoryReset,
    GetCuda,
    RemoveCuda,
    RemoveModel { feature: &'static str, id: String },
}

/// The microphone is open: for text, or only to look at the level.
pub struct Recording {
    pub id: u64,
    pub for_text: bool,
    pub wave: String,
    pub warning: String,
    stop: Arc<AtomicBool>,
}

pub struct Download {
    pub done: u64,
    pub total: u64,
    pub phase: String,
}

pub struct App {
    pub backend: Arc<Backend>,
    pub post: Post,
    receive: Receiver<Done>,
    saves: Sender<Save>,
    unsaved: usize,

    pub config: Value,
    /// Why the settings file cannot be read.
    pub broken: Option<String>,
    pub state: Value,
    pub modules: Value,
    pub assets: Value,
    pub reader: Value,
    pub outputs: Value,
    /// The sentences for one press, which have a sound, and how far making them is.
    pub sentences: Value,
    /// Whether subtitles are on, and the apps they can listen to.
    pub subtitles: Value,
    pub downloads: BTreeMap<String, Download>,
    events: (u64, Value),
    listening: bool,
    checking_assets: bool,

    pub page: usize,
    pub tabs: [usize; 6],
    pub edits: RefCell<HashMap<String, TextEdit>>,
    pub secrets: RefCell<HashMap<String, SecretInput>>,
    pub typing: Option<String>,
    pub open: Option<String>,
    pub popup_width: Cell<f32>,
    pub popup_size: Cell<(f32, f32)>,
    /// Where the field of the open list is in its window.
    pub popup_at: Cell<Option<[f32; 4]>>,
    /// The window of a list that is open in a dialog.
    pub list: Option<crate::window::List>,
    /// The list that closed last, and when.
    pub list_closed: Option<(String, std::time::Instant)>,
    /// How much larger everything is drawn. It grows with the window.
    pub zoom: Cell<f32>,
    pub lit: Option<usize>,
    pub drag: Option<(String, f64)>,
    pub down: Option<String>,
    /// How far each list is scrolled, how far it can be, and the height that shows.
    pub scroll: HashMap<String, [f32; 3]>,
    /// Where each scroll bar's thumb is drawn.
    pub thumbs: RefCell<HashMap<String, rune::Live<[f32; 4]>>>,
    picked: HashMap<&'static str, String>,
    pub dialog: Option<Dialog>,
    /// The window showing `dialog`, and how many there have been.
    pub window: Option<crate::window::Open>,
    pub windows: usize,
    pub status: (String, bool),
    pub busy: BTreeSet<&'static str>,
    pub only_installed: bool,
    /// Lists fetched from online services, by feature.
    pub fetched: HashMap<String, Value>,

    pub text: String,
    pub text_name: String,
    /// The recording whose text is on the first page, when it has times.
    pub transcript: Option<Shown>,
    /// How much of the file that is being read is done, and how to stop it.
    pub opening: Option<Opening>,
    pub recording: Option<Recording>,
    pub sample: String,
    pub cleaned: String,
    /// How fast each tested model was on this computer.
    pub speed: HashMap<String, String>,
    pub testing: Option<String>,
    pub token: Option<String>,
    /// Which version of a model family the list shows.
    pub versions: HashMap<String, String>,
    pub adapters: Option<Value>,
    /// A snapshot shows made-up lists instead of this computer's.
    pub sampled: bool,
    /// The model choice being edited, saved by OK.
    pub draft: Value,
    #[cfg(not(target_os = "android"))]
    pub typed_box: crate::say::Typed,
}

static DEFAULTS: LazyLock<Value> =
    LazyLock::new(|| serde_json::to_value(AppConfig::default()).unwrap_or_default());
/// Marks a setting that every reading voice has its own copy of.
const VOICE: &str = "voice.";
fn voice_default(key: &str) -> Value {
    if key == "speed_percent" {
        Value::Null
    } else {
        json!(true)
    }
}
/// Whether two settings mean the same: 1 is 1.0, and nothing is an empty list.
fn same(one: &Value, other: &Value) -> bool {
    let empty = |value: &Value| match value {
        Value::Null => true,
        Value::Array(list) => list.is_empty(),
        Value::Object(map) => map.is_empty(),
        Value::String(text) => text.is_empty(),
        _ => false,
    };
    match (one, other) {
        (Value::Number(a), Value::Number(b)) => a.as_f64() == b.as_f64(),
        (Value::Array(a), Value::Array(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same(a, b))
        }
        (Value::Object(a), Value::Object(b)) => a
            .keys()
            .chain(b.keys())
            .all(|key| same(&one[key.as_str()], &other[key.as_str()])),
        (one, other) => one == other || (empty(one) && empty(other)),
    }
}

pub fn at<'a>(root: &'a Value, path: &str) -> &'a Value {
    path.split('.').fold(root, |value, part| match value {
        Value::Array(list) => part
            .parse::<usize>()
            .ok()
            .and_then(|i| list.get(i))
            .unwrap_or(&Value::Null),
        value => &value[part],
    })
}
fn put(root: &mut Value, path: &str, value: Value) {
    let mut now = root;
    for part in path.split('.') {
        if let (Value::Array(list), Ok(i)) = (&*now, part.parse::<usize>()) {
            if i < list.len() {
                now = &mut now[i];
                continue;
            }
            return;
        }
        if !now.is_object() {
            *now = json!({});
        }
        now = &mut now[part];
    }
    *now = value;
}

/// Takes a value out, so it is its default again.
fn forget(root: &mut Value, path: &str) {
    let (parent, name) = path.rsplit_once('.').unwrap_or(("", path));
    let parent = parent.split('.').filter(|part| !part.is_empty());
    let mut now = Some(root);
    for part in parent {
        now = now.and_then(|value| value.get_mut(part));
    }
    if let Some(map) = now.and_then(Value::as_object_mut) {
        map.shift_remove(name);
    }
}

impl App {
    pub fn new(state_file: Option<PathBuf>, token: Option<String>) -> Self {
        let backend = Backend::new(state_file, token);
        let (send, receive) = channel();
        let post = Post {
            send,
            waker: Arc::default(),
        };
        let (saves, queue) = channel();
        if !crate::platform::headless() {
            let (backend, post) = (backend.clone(), post.clone());
            std::thread::Builder::new()
                .name("settings-save".into())
                .spawn(move || save_changes(&backend, &queue, &post))
                .expect("settings save thread");
        }
        let mut app = Self {
            backend,
            post,
            receive,
            saves,
            unsaved: 0,
            config: Value::Null,
            broken: None,
            state: Value::Null,
            modules: Value::Null,
            assets: Value::Null,
            reader: Value::Null,
            outputs: Value::Null,
            sentences: Value::Null,
            subtitles: json!({}),
            downloads: BTreeMap::new(),
            events: (0, Value::Null),
            listening: false,
            checking_assets: false,
            page: 0,
            tabs: [0; 6],
            edits: RefCell::default(),
            secrets: RefCell::default(),
            typing: None,
            open: None,
            popup_width: Cell::new(200.0),
            popup_size: Cell::new((0.0, 0.0)),
            popup_at: Cell::new(None),
            list: None,
            list_closed: None,
            zoom: Cell::new(1.0),
            lit: None,
            drag: None,
            down: None,
            scroll: HashMap::new(),
            thumbs: RefCell::default(),
            picked: HashMap::new(),
            dialog: None,
            window: None,
            windows: 0,
            status: (String::new(), false),
            busy: BTreeSet::new(),
            only_installed: false,
            fetched: HashMap::new(),
            text: String::new(),
            text_name: String::new(),
            transcript: None,
            opening: None,
            recording: None,
            sample: "uh hello jason no sorry Jayson comma this is a test".into(),
            cleaned: String::new(),
            speed: HashMap::new(),
            testing: None,
            token: None,
            versions: HashMap::new(),
            adapters: None,
            sampled: false,
            draft: Value::Null,
            #[cfg(not(target_os = "android"))]
            typed_box: Default::default(),
        };
        app.load();
        if app.broken.is_none() && !app.flag("general.setup_done") {
            app.dialog = Some(Dialog::Welcome);
        }
        app
    }

    pub fn wake_with(&mut self, waker: Waker) {
        *self.post.waker.lock().expect("waker") = Some(waker);
    }
    /// Runs once the window exists: the slower facts, and a watch on the settings file.
    pub fn start(&mut self, waker: Waker) {
        self.wake_with(waker);
        self.refresh();
        if crate::platform::headless() {
            return;
        }
        #[cfg(all(windows, feature = "look"))]
        if let Ok(what) = std::env::var("SMALLTALKAI_CHECK_WINDOWS") {
            crate::window_check::start(self.post.clone(), &what);
        }
        crate::arrivals::open(self.post.clone());
        let post = self.post.clone();
        smalltalkai::common::settings_watch::spawn(AppConfig::config_path(), move || {
            post.send(|s, _| {
                if s.unsaved == 0 {
                    s.load();
                }
            })
        });
    }
    pub fn refresh(&mut self) {
        self.run("state", Value::Null, |s, answer, _| {
            s.keep(answer, |s, value| s.state = value)
        });
        self.refresh_models();
        self.run("reader", Value::Null, |s, answer, _| {
            s.keep(answer, |s, value| s.reader = value)
        });
        self.run("reader-output-devices", Value::Null, |s, answer, _| {
            if let Ok(value) = answer {
                s.outputs = value["devices"].clone();
            }
        });
    }
    pub fn refresh_models(&mut self) {
        self.run("modules", Value::Null, |s, answer, _| {
            s.keep(answer, |s, value| s.modules = value);
            if s.sampled {
                crate::models::sample(s);
            }
        });
        self.run("assets", Value::Null, |s, answer, _| {
            s.keep(answer, |s, value| s.assets = value)
        });
    }
    pub fn keep(&mut self, answer: Result<Value, String>, store: impl FnOnce(&mut Self, Value)) {
        match answer {
            Ok(value) => store(self, value),
            Err(error) => self.fail(error),
        }
    }

    /// Reads the settings file.
    pub fn load(&mut self) {
        // Tests run side by side, and one could read the file while another writes it.
        let config = match cfg!(test) {
            true => Ok(AppConfig::default()),
            false => AppConfig::load(),
        };
        match config {
            Ok(config) => {
                self.config = serde_json::to_value(&config).unwrap_or_default();
                self.broken = None;
                self.follow_language();
            }
            Err(error) => {
                self.broken = Some(format!("{error:#}"));
                self.config = serde_json::to_value(AppConfig::default()).unwrap_or_default();
            }
        }
    }

    pub fn get(&self, path: &str) -> &Value {
        at(&self.config, path)
    }
    pub fn flag(&self, path: &str) -> bool {
        self.get(path).as_bool().unwrap_or(false)
    }
    pub fn str(&self, path: &str) -> &str {
        self.get(path).as_str().unwrap_or_default()
    }
    pub fn num(&self, path: &str) -> f64 {
        self.get(path).as_f64().unwrap_or_default()
    }
    pub fn is(&self, key: &'static str) -> bool {
        self.busy.contains(key)
    }

    pub fn set(&mut self, path: &str, value: Value) {
        self.set_all(vec![(path.to_owned(), value)]);
    }
    /// Changes that are only right together are saved together.
    pub fn set_all(&mut self, mut changes: Vec<(String, Value)>) {
        changes.retain(|(path, value)| self.get(path) != value);
        if self.broken.is_some() || changes.is_empty() {
            return;
        }
        for (path, value) in &changes {
            put(&mut self.config, path, value.clone());
        }
        self.follow_language();
        self.unsaved += 1;
        let _ = self.saves.send(Save::Set(changes));
    }
    fn follow_language(&self) {
        let language =
            serde_json::from_value(self.get("general.ui_language").clone()).unwrap_or_default();
        words::set_arabic(smalltalkai::localization::state(language)["locale"] == "ar");
    }
    /// Where `key` is kept for reading aloud: in the general voice and in each language's own.
    pub fn voice_paths(&self, key: &str) -> Vec<String> {
        const BASE: &str = "reading.speech.selection";
        let languages = self.get(BASE)["languages"].as_object();
        let languages = languages.into_iter().flat_map(|all| all.keys());
        std::iter::once(format!("{BASE}.single.{key}"))
            .chain(languages.map(|language| format!("{BASE}.languages.{language}.{key}")))
            .collect()
    }
    /// Whether any of `keys` is not what a new installation has.
    pub fn changed(&self, keys: &[&str]) -> bool {
        keys.iter().any(|key| match key.strip_prefix(VOICE) {
            Some(voice) => self
                .voice_paths(voice)
                .iter()
                .any(|path| !same(self.get(path), &voice_default(voice))),
            // No sentences is a choice of its own.
            None if *key == "reading.say.phrases" => !self.get(key).is_null(),
            None => !same(self.get(key), at(&DEFAULTS, key)),
        })
    }
    pub fn reset(&mut self, keys: &[&str]) {
        let (voice, keys): (Vec<&str>, Vec<&str>) =
            keys.iter().partition(|key| key.starts_with(VOICE));
        for key in voice {
            let key = key.trim_start_matches(VOICE);
            let changes = self.voice_paths(key).into_iter();
            self.set_all(changes.map(|path| (path, voice_default(key))).collect());
        }
        if keys.is_empty() {
            return;
        }
        for key in &keys {
            match at(&DEFAULTS, key) {
                // Lists that start empty are not in the defaults at all.
                Value::Null => forget(&mut self.config, key),
                value => put(&mut self.config, key, value.clone()),
            }
        }
        self.follow_language();
        self.unsaved += 1;
        let _ = self.saves.send(Save::Reset(
            keys.iter().map(|key| (*key).to_owned()).collect(),
        ));
    }
    fn saved(&mut self, count: usize, answer: Result<(), String>) {
        self.unsaved = self.unsaved.saturating_sub(count);
        match answer {
            Ok(()) if self.unsaved == 0 => {
                self.say(words::t("win.saved"));
                if self.on_tab("win.say") {
                    self.refresh_sentences();
                }
            }
            Ok(()) => {}
            Err(error) => {
                self.fail(error);
                if self.unsaved == 0 {
                    self.load();
                }
            }
        }
    }

    /// Runs a backend operation away from the window, then `then` in it.
    pub fn run(
        &mut self,
        operation: &'static str,
        body: Value,
        then: impl FnOnce(&mut App, Result<Value, String>, &mut Tx) + Send + 'static,
    ) {
        let (backend, post) = (self.backend.clone(), self.post.clone());
        let work = move || {
            let answer = call(&backend, operation, body).map_err(|error| explain(&error));
            post.send(move |s, tx| then(s, answer, tx));
        };
        if crate::platform::headless() {
            work();
        } else {
            std::thread::spawn(work);
        }
    }
    /// Like [`Self::run`] for a button: marks `key` busy and reports the outcome below.
    pub fn act(
        &mut self,
        key: &'static str,
        operation: &'static str,
        body: Value,
        then: impl FnOnce(&mut App, Value, &mut Tx) + Send + 'static,
    ) {
        if !self.busy.insert(key) {
            return;
        }
        self.run(operation, body, move |s, answer, tx| {
            s.busy.remove(key);
            match answer {
                Ok(value) => {
                    let text =
                        words::response(value["message_id"].as_str(), &value["message_args"]);
                    s.say(text.unwrap_or_default());
                    if value["config"].is_object() && s.unsaved == 0 {
                        s.config = value["config"].clone();
                    }
                    then(s, value, tx);
                }
                Err(error) => s.fail(error),
            }
        });
    }
    pub fn say(&mut self, text: impl Into<String>) {
        self.status = (text.into(), false);
    }
    pub fn fail(&mut self, text: impl Into<String>) {
        self.status = (text.into(), true);
    }

    pub fn edit(&mut self, id: &str) -> &mut TextEdit {
        self.edits.get_mut().entry(id.to_owned()).or_default()
    }
    pub fn typed(&self, id: &str) -> String {
        self.edits
            .borrow()
            .get(id)
            .map(|edit| edit.text.clone())
            .unwrap_or_default()
    }
    /// A key typed into a field but not saved yet.
    pub fn typed_secret(&self, id: &str) -> Option<String> {
        let secrets = self.secrets.borrow();
        secrets
            .get(id)
            .map(|secret| secret.expose_secret(str::to_owned))
            .filter(|key| !key.trim().is_empty())
    }
    /// Takes a typed key out of its field.
    pub fn take_secret(&mut self, id: &str) -> String {
        self.secrets
            .get_mut()
            .remove(id)
            .map(|secret| secret.expose_secret(str::to_owned))
            .unwrap_or_default()
    }
    pub fn selected(&self, list: &str) -> &str {
        self.picked.get(list).map_or("", String::as_str)
    }
    pub fn select(&mut self, list: &'static str, id: impl Into<String>) {
        self.picked.insert(list, id.into());
    }
    pub fn show(&mut self, dialog: Dialog, tx: &mut Tx) {
        self.open = None;
        self.dialog = Some(dialog);
        tx.focus_when_shown("dialog", false);
    }
    pub fn close_dialog(&mut self, _: &mut Tx) {
        if self.dialog == Some(Dialog::Welcome) {
            self.set("general.setup_done", json!(true));
            // Also after Esc or the X: this picks the graphics card or the processor.
            self.run("first-run", Value::Null, |s, answer, _| {
                s.load();
                if let Err(error) = answer {
                    s.fail(error);
                }
            });
        }
        self.dialog = None;
        self.open = None;
    }

    pub fn install(&mut self, id: String) {
        self.act(
            "install",
            "asset-action",
            json!({"action":"install","id":id}),
            |s, _, _| s.check_assets(),
        );
    }
    /// Dictation models come through the dictation service, which owns their folder.
    pub fn download_speech(&mut self, file: String) {
        self.downloads.insert(
            file.clone(),
            Download {
                done: 0,
                total: 0,
                phase: "queued".into(),
            },
        );
        self.run(
            "action",
            json!({"action":"download_model","filename":file}),
            move |s, answer, _| match answer {
                Ok(_) => s.listen(),
                Err(error) => {
                    s.downloads.remove(&file);
                    s.fail(error);
                }
            },
        );
    }
    /// Runs a model on a short recording and keeps how fast it was.
    pub fn test_speech(&mut self, file: String) {
        self.testing = Some(file.clone());
        self.speed.remove(&file);
        self.say(words::t("win.testing"));
        self.run(
            "action",
            json!({"action":"test_model","filename":file}),
            |s, answer, _| match answer {
                Ok(_) => s.listen(),
                Err(error) => {
                    s.testing = None;
                    s.fail(error);
                }
            },
        );
    }
    fn listen(&mut self) {
        if self.listening || (self.downloads.is_empty() && self.testing.is_none()) {
            return;
        }
        self.listening = true;
        let body = json!({"after": self.events.0, "pid": self.events.1});
        self.run("events", body, |s, answer, _| {
            s.listening = false;
            let Ok(answer) = answer else {
                s.downloads.clear();
                s.testing = None;
                s.fail(words::t("ui.capture_service_is_offline.8eadca"));
                return;
            };
            if s.events.1 != answer["pid"] {
                s.events.0 = 0;
            }
            s.events.1 = answer["pid"].clone();
            for event in answer["events"].as_array().into_iter().flatten() {
                s.events.0 = event["seq"].as_u64().unwrap_or(s.events.0);
                s.event(event);
            }
            s.listen();
        });
    }
    fn event(&mut self, event: &Value) {
        let kind = event["kind"].as_str().unwrap_or_default();
        if self.testing.is_some() {
            let failed = event["values"]["message_id"] == "notice.testFailed";
            if kind == "model_test_complete" || failed {
                let file = self.testing.take().unwrap_or_default();
                let number = |name: &str| {
                    event["values"][name]
                        .as_str()
                        .and_then(|n| n.parse::<f64>().ok())
                };
                match (number("audio_seconds"), number("seconds")) {
                    (Some(audio), Some(took)) if !failed && took > 0.0 => {
                        let times = audio / took;
                        let times = if times < 10.0 {
                            format!("{times:.1}")
                        } else {
                            format!("{times:.0}")
                        };
                        let result = words::with("win.speed", &[("times", &times)]);
                        self.speed.insert(file, result.clone());
                        self.say(result);
                    }
                    _ => self.fail(words::t("notice.testFailed")),
                }
            }
        }
        let Some(step) = kind.strip_prefix("model_download_") else {
            return;
        };
        let file = event["values"]["filename"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let count = |name: &str| {
            event["values"][name]
                .as_str()
                .and_then(|n| n.parse().ok())
                .unwrap_or(0)
        };
        match step {
            "queued" => {}
            "progress" => {
                if let Some(job) = self.downloads.get_mut(&file) {
                    (job.done, job.total) = (count("downloaded"), count("total"));
                    job.phase = "downloading".into();
                }
            }
            _ => {
                if self.downloads.remove(&file).is_none() {
                    return;
                }
                match step {
                    "complete" => self.say(words::t("assets.ready")),
                    "failed" => {
                        self.fail(event["text"].as_str().unwrap_or(&words::t("assets.failed")))
                    }
                    _ => self.say(words::t("assets.cancelled")),
                }
                self.load();
                self.refresh_models();
            }
        }
    }
    /// Follows runtime and voice downloads until none is left.
    pub fn check_assets(&mut self) {
        if self.checking_assets {
            return;
        }
        self.checking_assets = true;
        self.run("assets", Value::Null, |s, answer, tx| {
            s.checking_assets = false;
            let Ok(value) = answer else { return };
            let changed = s.assets["selection_revision"] != value["selection_revision"];
            let was = s.working();
            s.assets = value;
            let failed = s
                .jobs()
                .find(|job| job["phase"] == "failed")
                .map(|job| job["error"].clone());
            if let Some(error) = failed.filter(|_| was) {
                let error = error.as_str().filter(|text| !text.is_empty());
                s.fail(plain(error.unwrap_or("assets.failed")));
            }
            if s.working() {
                tx.wake_after(Duration::from_millis(400));
            } else if was || changed {
                s.load();
                s.refresh_models();
            }
        });
    }
    pub fn jobs(&self) -> impl Iterator<Item = &Value> {
        self.assets["jobs"].as_array().into_iter().flatten()
    }
    fn working(&self) -> bool {
        self.jobs().any(|job| {
            !matches!(
                job["phase"].as_str(),
                Some("" | "ready" | "cancelled" | "failed") | None
            )
        })
    }

    /// The language dictation would use right now, as the dictation service names it.
    fn spoken(&self) -> String {
        if self.str("speech.selection_mode") == "single_model" {
            return "single".into();
        }
        let languages = self.state["keyboard_languages"]["languages"].as_array();
        let ready = |id: &&str| {
            self.get(&format!("speech.language_models.{id}"))
                .is_string()
        };
        let mut ids = languages
            .into_iter()
            .flatten()
            .filter_map(|language| language["id"].as_str());
        let fallback = self
            .get("speech.fallback_language")
            .as_str()
            .unwrap_or("en");
        if ready(&fallback) {
            fallback
        } else {
            ids.find(ready).unwrap_or(fallback)
        }
        .to_owned()
    }
    /// Opens the microphone, or closes it when it is open already.
    pub fn record(&mut self, for_text: bool) {
        if let Some(recording) = self.recording.take() {
            recording.stop.store(true, Ordering::Relaxed);
            let action = if recording.for_text { "stop" } else { "cancel" };
            let body = json!({"action":action,"session_id":recording.id});
            self.act("record", "dictation-preview", body, |s, answer, _| {
                if let Some(text) = answer["text"].as_str() {
                    let before = s.text.trim_end().to_owned();
                    let text = if before.is_empty() {
                        text.to_owned()
                    } else {
                        format!("{before}\n{text}")
                    };
                    s.write(text);
                }
            });
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap_or_default();
        // Numbers from 2^52 up are never used by dictation itself.
        let id = (1 << 52) + (now.as_nanos() as u64 & 0xFFFF_FFFF);
        let body = json!({"action":"start","session_id":id,"language":self.spoken()});
        self.act("record", "dictation-preview", body, move |s, _, _| {
            let stop = Arc::new(AtomicBool::new(false));
            s.recording = Some(Recording {
                id,
                for_text,
                wave: String::new(),
                warning: String::new(),
                stop: stop.clone(),
            });
            let (backend, post) = (s.backend.clone(), s.post.clone());
            std::thread::spawn(move || {
                while !stop.load(Ordering::Relaxed) {
                    let answer = call(
                        &backend,
                        "dictation-preview",
                        json!({"action":"waveform","session_id":id}),
                    );
                    let Ok(answer) = answer else { break };
                    let text = |name: &str| answer[name].as_str().unwrap_or_default().to_owned();
                    let (wave, warning) = (text("waveform"), text("level_warning"));
                    let shown = post.send(move |s, _| {
                        if let Some(recording) =
                            s.recording.as_mut().filter(|recording| recording.id == id)
                        {
                            (recording.wave, recording.warning) = (wave, warning);
                        }
                    });
                    if !shown {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(60));
                }
            });
        });
    }
    /// Lets go of the microphone before the window closes.
    pub fn leave(&mut self) {
        self.dialog = None;
        crate::window::close(self);
        self.leave_microphone();
    }
    pub fn leave_microphone(&mut self) {
        if let Some(recording) = self.recording.take() {
            recording.stop.store(true, Ordering::Relaxed);
            let _ = call(
                &self.backend,
                "dictation-preview",
                json!({"action":"cancel","session_id":recording.id}),
            );
        }
    }
    /// Forgets everything that was going on, for the next test.
    #[cfg(test)]
    pub fn calm(&mut self, [config, state, modules, assets]: [Value; 4]) {
        while self.receive.try_recv().is_ok() {}
        if let Some(recording) = self.recording.take() {
            recording.stop.store(true, Ordering::Relaxed);
        }
        self.downloads.clear();
        self.listening = false;
        self.checking_assets = false;
        self.testing = None;
        self.busy.clear();
        self.status = Default::default();
        self.text.clear();
        self.edits.get_mut().clear();
        (self.config, self.state, self.modules, self.assets) = (config, state, modules, assets);
        (self.page, self.tabs) = (0, [0; 6]);
        self.sampled = false;
        self.broken = None;
        self.unsaved = 0;
        self.only_installed = false;
        self.picked.clear();
        self.versions.clear();
        self.speed.clear();
        self.fetched.clear();
        self.draft = Value::Null;
    }
    /// Replaces the text on the first page.
    pub fn write(&mut self, text: String) {
        self.edit("text").replace_text(&text);
        self.text = text;
        self.transcript = None;
    }

    pub fn show_transcript(&mut self, said: Transcript) {
        let timed = said.timed();
        self.write(said.text.clone());
        if timed {
            self.transcript = Some(Shown {
                said,
                format: Format::Text,
                edited: HashMap::new(),
            });
            let format = serde_json::from_value(self.get("general.transcript_format").clone());
            self.show_as(format.unwrap_or_default());
        }
    }

    /// Shows the transcript in another format. What the user changed in each of them stays.
    pub fn show_as(&mut self, format: Format) {
        let Some(mut shown) = self.transcript.take() else {
            return;
        };
        shown
            .edited
            .insert(shown.format, std::mem::take(&mut self.text));
        shown.format = format;
        let text = shown.edited.remove(&format);
        let text = text
            .or_else(|| shown.said.write(format))
            .unwrap_or_default();
        self.write(text);
        self.transcript = Some(shown);
    }

    /// The words without times, for reading aloud.
    pub fn plain_text(&self) -> String {
        match &self.transcript {
            Some(shown) if shown.format != Format::Text => {
                let edited = shown.edited.get(&Format::Text);
                edited.unwrap_or(&shown.said.text).clone()
            }
            _ => self.text.clone(),
        }
    }

    pub fn poll(&mut self, tx: &mut Tx) -> bool {
        let mut changed = false;
        // In a test an answer comes at once, also to a question that is asked again and again.
        let most = if cfg!(test) { 20 } else { usize::MAX };
        for _ in 0..most {
            let Ok(done) = self.receive.try_recv() else {
                break;
            };
            done(self, tx);
            changed = true;
        }
        if self.working() && !crate::platform::headless() {
            self.check_assets();
        }
        crate::window::sync(self, tx);
        changed
    }
}

fn explain(error: &anyhow::Error) -> String {
    error
        .downcast_ref::<ServiceError>()
        .and_then(|error| words::response(error.message_id.as_deref(), &error.message_args))
        .unwrap_or_else(|| plain(&format!("{error:#}")))
}
/// What the settings say about a failure: its own text, or what the error says after words that
/// make clear that something did not work.
fn plain(error: &str) -> String {
    match error {
        "capture service is offline" => words::t("ui.capture_service_is_offline.8eadca"),
        id if words::has(id) => words::t(id),
        detail => words::with("win.did_not_work", &[("detail", detail)]),
    }
}

/// Saves in the order the changes were made. Changes that pile up are written together.
/// Every operation goes through here. A test answers it itself: it may press anything, and must
/// not change this computer.
pub fn call(backend: &Backend, operation: &str, body: Value) -> anyhow::Result<Value> {
    #[cfg(test)]
    if let Some(answer) = crate::sweep::answer(operation, &body) {
        return answer;
    }
    backend.call(operation, body)
}
fn save_changes(backend: &Backend, queue: &Receiver<Save>, post: &Post) {
    while let Ok(first) = queue.recv() {
        let mut waiting = vec![first];
        waiting.extend(queue.try_iter());
        let count = waiting.len();
        let mut changes = Map::new();
        let mut answer = Ok(());
        let flush = |changes: &mut Map<String, Value>, answer: &mut Result<(), String>| {
            if changes.is_empty() {
                return;
            }
            let body = json!({ "changes": std::mem::take(changes) });
            if let Err(error) = call(backend, "set", body) {
                *answer = Err(explain(&error));
            }
        };
        for save in waiting {
            match save {
                Save::Set(set) => {
                    for (path, value) in set {
                        // Order matters when one change is inside another.
                        changes.shift_remove(&path);
                        changes.insert(path, value);
                    }
                }
                Save::Reset(keys) => {
                    flush(&mut changes, &mut answer);
                    if let Err(error) = call(backend, "reset", json!({ "keys": keys })) {
                        answer = Err(explain(&error));
                    }
                }
            }
        }
        flush(&mut changes, &mut answer);
        if !post.send(move |s, _| s.saved(count, answer)) {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paths_reach_objects_lists_and_new_keys() {
        let mut root = json!({"a":{"b":[1,{"c":2}]}});
        assert_eq!(at(&root, "a.b.1.c"), 2);
        put(&mut root, "a.b.1.c", json!(5));
        put(&mut root, "x.y", json!("new"));
        assert_eq!(root, json!({"a":{"b":[1,{"c":5}]},"x":{"y":"new"}}));
        forget(&mut root, "x.y");
        forget(&mut root, "not.there");
        assert_eq!(root, json!({"a":{"b":[1,{"c":5}]},"x":{}}));
    }
}
