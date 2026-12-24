//! The demo's window, built from the same controls as Settings.
use crate::host::{self, Host, Setup, Step};
use crate::memory::{self, Memory};
use rune::{AppSpec, CpuFirst, Cx, El, Family, TextStyle, Titlebar, Tx, Waker};
use smalltalkai::assets;
use smalltalkai::config::AppConfig;
use smalltalkai::models::{self, DownloadCancellation};
use smalltalkai_settings::kit::*;
use smalltalkai_settings::still::{col, el, row, text};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Graphics drivers give memory back a moment later.
pub const SETTLE: Duration = Duration::from_millis(700);

/// The processes that count: the app's part, and its worker while there is one.
pub fn pids(host: u32, worker: u32) -> Vec<u32> {
    [host, worker].into_iter().filter(|pid| *pid != 0).collect()
}

type Done = Box<dyn FnOnce(&mut Demo, &mut Tx) + Send>;
#[derive(Clone)]
struct Post {
    send: Sender<Done>,
    waker: Arc<Mutex<Option<Waker>>>,
}
impl Post {
    fn send(&self, done: impl FnOnce(&mut Demo, &mut Tx) + Send + 'static) -> bool {
        let sent = self.send.send(Box::new(done)).is_ok();
        if let Some(waker) = &*self.waker.lock().expect("waker") {
            waker();
        }
        sent
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Closed,
    Started,
    Loaded,
    Unloaded,
}
type Rows = Vec<(&'static str, Memory)>;

pub struct Demo {
    post: Post,
    receive: Receiver<Done>,
    down: Option<String>,
    setup: Setup,
    stage: Stage,
    busy: bool,
    /// Steps for the running host. Dropping it ends the host.
    steps: Option<Sender<Step>>,
    live: Option<Memory>,
    /// The latest results, by device and then by kind.
    results: [[Rows; 2]; 2],
    said: String,
    problem: String,
    model_ready: bool,
    runtime_ready: bool,
    download: Option<(Arc<DownloadCancellation>, f32)>,
}

impl Press for Demo {
    fn down(&mut self) -> &mut Option<String> {
        &mut self.down
    }
    fn held(&self) -> Option<&str> {
        self.down.as_deref()
    }
}

impl Demo {
    fn new() -> Self {
        let (send, receive) = channel();
        let mut demo = Self {
            post: Post {
                send,
                waker: Arc::default(),
            },
            receive,
            down: None,
            setup: Setup {
                gpu: false,
                baseline: false,
            },
            stage: Stage::Closed,
            busy: false,
            steps: None,
            live: None,
            results: Default::default(),
            said: String::new(),
            problem: String::new(),
            model_ready: false,
            runtime_ready: false,
            download: None,
        };
        demo.look();
        demo
    }
    fn rows(&mut self) -> &mut Rows {
        &mut self.results[usize::from(self.setup.gpu)][usize::from(self.setup.baseline)]
    }
    /// The app may have downloaded or deleted the model in the meantime.
    fn look(&mut self) {
        if let Ok(worker) = host::worker(self.setup.gpu) {
            self.model_ready = worker.model_path.is_file();
            self.runtime_ready = smalltalkai::modules::runtime_ready(Some(&worker.runtime_dir));
        }
    }
    fn ready(&self) -> bool {
        self.model_ready && self.runtime_ready
    }

    fn begin(&mut self) {
        let (steps, next) = channel::<Step>();
        self.steps = Some(steps);
        self.busy = true;
        self.problem.clear();
        self.said.clear();
        self.rows().clear();
        let (setup, post) = (self.setup, self.post.clone());
        std::thread::spawn(move || {
            if let Err(error) = session(setup, &next, &post) {
                post.send(move |s, _| {
                    s.problem = format!("{error:#}");
                    s.end();
                });
            }
        });
    }
    fn step(&mut self, step: Step) {
        if let Some(steps) = &self.steps {
            self.busy = steps.send(step).is_ok();
        }
    }
    fn end(&mut self) {
        self.steps = None;
        self.stage = Stage::Closed;
        self.busy = false;
        self.live = None;
    }

    /// Downloads what is missing with the app's own code, into the app's own folder.
    fn fetch(&mut self) {
        let cancel = Arc::new(DownloadCancellation::default());
        self.download = Some((cancel.clone(), 0.0));
        self.problem.clear();
        let (gpu, post) = (self.setup.gpu, self.post.clone());
        std::thread::spawn(move || {
            let result = fetch(gpu, &cancel, &post);
            post.send(move |s, _| {
                s.download = None;
                if let Err(error) = result {
                    if !cancel.is_cancelled() {
                        s.problem = format!("{error:#}");
                    }
                }
                s.look();
            });
        });
    }
    fn delete(&mut self) {
        self.problem = models::remove_model(crate::MODEL)
            .err()
            .map(|error| format!("{error:#}"))
            .unwrap_or_default();
        self.look();
    }
}

fn fetch(gpu: bool, cancel: &Arc<DownloadCancellation>, post: &Post) -> anyhow::Result<()> {
    let show = |share: f32| {
        post.send(move |s, _| {
            if let Some(download) = &mut s.download {
                download.1 = share;
            }
        })
    };
    let worker = host::worker(gpu)?;
    if !smalltalkai::modules::runtime_ready(Some(&worker.runtime_dir)) {
        let id = host::runtime(gpu)?.asset.unwrap_or_default();
        let manager = assets::Manager::default();
        manager.start(&id)?;
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if cancel.is_cancelled() {
                manager.cancel(&id);
            }
            let now = manager.status();
            match now.phase.as_str() {
                "ready" => break,
                "failed" => anyhow::bail!(now.error),
                "cancelled" => return Ok(()),
                _ => {}
            }
        }
    }
    let mut last = -1.0;
    models::download_model_cancellable(
        &AppConfig::load()?,
        crate::MODEL,
        cancel,
        |done, total| {
            let share = total.map_or(0.0, |total| done as f32 / total.max(1) as f32);
            if share - last >= 0.005 {
                last = share;
                show(share);
            }
        },
    )?;
    Ok(())
}

fn session(setup: Setup, steps: &Receiver<Step>, post: &Post) -> anyhow::Result<()> {
    let worker = Arc::new(AtomicU32::new(0));
    let mut host = Host::start(setup, worker.clone())?;
    let pid = host.pid();
    let read = move || memory::read(&pids(pid, worker.load(Ordering::SeqCst)), setup.gpu);
    // The live numbers keep moving while a step runs.
    let (running, stopped) = channel::<()>();
    let (now, live) = (read.clone(), post.clone());
    std::thread::spawn(move || {
        while stopped.recv_timeout(Duration::from_millis(500))
            == Err(std::sync::mpsc::RecvTimeoutError::Timeout)
        {
            let value = now();
            live.send(move |s, _| {
                if s.steps.is_some() {
                    s.live = Some(value);
                }
            });
        }
    });
    let report = |name: &'static str, stage: Stage, said: Option<String>| {
        std::thread::sleep(SETTLE);
        let value = read();
        post.send(move |s, _| {
            if s.steps.is_none() || s.setup != setup {
                return;
            }
            s.rows().push((name, value));
            s.live = Some(value);
            s.stage = stage;
            s.busy = false;
            if let Some(said) = said {
                s.said = said;
            }
        });
    };
    report("Started", Stage::Started, None);
    while let Ok(step) = steps.recv() {
        let text = host.step(step)?;
        match step {
            Step::Load => report("Model loaded", Stage::Loaded, None),
            Step::Run => report("After dictation", Stage::Loaded, Some(text)),
            Step::Unload => report("Unloaded", Stage::Unloaded, None),
        }
    }
    drop(running);
    Ok(())
}

pub fn start() {
    let fonts = smalltalkai_settings::interface_fonts();
    let family = if fonts.is_empty() { "" } else { "Tahoma" };
    let spec = AppSpec {
        min_size: Some((740.0, 450.0)),
        fonts: Vec::leak(fonts),
        families: (family, family),
        scenes: &[
            ("missing", |s: &mut Demo| s.model_ready = false),
            ("downloading", |s: &mut Demo| {
                s.download = Some((Arc::default(), 0.4))
            }),
            ("results", sample),
        ],
        setup: Some(|s: &mut Demo, waker| *s.post.waker.lock().expect("waker") = Some(waker)),
        poll: Some(|s: &mut Demo, _, tx| {
            let mut changed = false;
            while let Ok(done) = s.receive.try_recv() {
                done(s, tx);
                changed = true;
            }
            changed
        }),
        ..AppSpec::without_init("SmallTalkAI memory demo", (760.0, 470.0), view)
    };
    rune::App::new_with(spec, Demo::new)
        .cpu_first(CpuFirst::Only)
        .titlebar(Titlebar::new(TITLE).controls(false).own_frame(true))
        .app_id("ai.smalltalk.memory-demo")
        .on_focus(|s, focused, _| {
            if focused && !rune::is_headless() {
                s.look();
            }
        })
        .run();
}

/// A run on a computer with a GeForce card, for the screenshot in the documentation.
fn sample(s: &mut Demo) {
    let rows = |all: [(u64, u64); 4]| {
        ["Started", "Model loaded", "After dictation", "Unloaded"]
            .into_iter()
            .zip(all)
            .map(|(name, (ram, video))| {
                (
                    name,
                    Memory {
                        ram: ram << 20,
                        video: Some(video << 20),
                    },
                )
            })
            .collect()
    };
    s.model_ready = true;
    s.runtime_ready = true;
    s.setup = Setup {
        gpu: true,
        baseline: true,
    };
    s.stage = Stage::Unloaded;
    s.results[1] = [
        rows([(2, 0), (107, 515), (109, 642), (2, 0)]),
        rows([(2, 0), (220, 515), (270, 642), (229, 27)]),
    ];
    s.live = Some(Memory {
        ram: 229 << 20,
        video: Some(27 << 20),
    });
    s.said = "Well, I don't wish to see it any more, observed Phoebe, turning away her eyes. It is certainly very like the old portrait.".into();
}

fn mib(bytes: u64) -> String {
    format!("{}", (bytes + (1 << 19)) >> 20)
}
fn video(memory: Memory) -> String {
    memory.video.map_or_else(|| "?".into(), mib)
}

fn view(s: &Demo, cx: &mut Cx<Demo>) -> El {
    set_theme(if cx.system_dark() { DARK } else { LIGHT });
    let (w, h) = cx.window_size();
    let body = col()
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .padding(10.0)
        .gap(10.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_stretch()
                .child(setup(s).grow(1.0))
                .child(now(s)),
        )
        .child(steps(s))
        .child(
            row()
                .w_full()
                .gap(10.0)
                .items_stretch()
                .child(results(s, false))
                .child(results(s, true)),
        )
        .child(outcome(s));
    col()
        .size(w, h)
        .child(bevel(Edge::Raised, theme().face))
        .child(title_bar(
            s,
            "SmallTalkAI memory demo",
            None,
            true,
            |s, _| s.end(),
        ))
        .child(body)
        .instant_changes()
}

fn setup(s: &Demo) -> El {
    let free = s.stage == Stage::Closed && !s.busy && s.download.is_none();
    let pick = |id: &str, name: &str, on: bool, next: Setup| {
        radio(s, id, name, on, move |s: &mut Demo, _| {
            if free {
                s.setup = next;
                s.look();
            }
        })
    };
    let Setup { gpu, baseline } = s.setup;
    let model = match &s.download {
        Some((_, share)) => bar([
            progress(*share),
            button(s, "cancel", "Cancel", "", true, |s: &mut Demo, _| {
                if let Some((cancel, _)) = &s.download {
                    cancel.cancel();
                }
            }),
        ]),
        None if s.ready() => bar([
            line("Cohere Transcribe", theme().ink).grow(1.0),
            button(s, "delete", "Delete", "", free, |s: &mut Demo, _| {
                s.delete()
            }),
        ]),
        None => bar([
            line("Cohere Transcribe is not downloaded", theme().ink).grow(1.0),
            button(
                s,
                "download",
                "Download",
                "down16",
                free,
                |s: &mut Demo, _| s.fetch(),
            ),
        ]),
    };
    let cpu = smalltalkai::modules::cpu_name().map_or("CPU".into(), |name| format!("{name} · CPU"));
    let labeled =
        |name: &str, control: El| labeled(name, true, row().grow(1.0).min_w(0.0).child(control));
    group(
        "Setup",
        "",
        [
            labeled("Model", model),
            labeled(
                "Runs on",
                bar([
                    pick(
                        "cpu",
                        &cpu,
                        !gpu,
                        Setup {
                            gpu: false,
                            baseline,
                        },
                    ),
                    pick(
                        "gpu",
                        "GPU",
                        gpu,
                        Setup {
                            gpu: true,
                            baseline,
                        },
                    )
                    .ml(14.0),
                ]),
            ),
            labeled(
                "Kept in",
                bar([
                    pick(
                        "smalltalk",
                        "Its own process, like SmallTalkAI",
                        !baseline,
                        Setup {
                            gpu,
                            baseline: false,
                        },
                    ),
                    pick(
                        "baseline",
                        "The app itself",
                        baseline,
                        Setup {
                            gpu,
                            baseline: true,
                        },
                    )
                    .ml(14.0),
                ]),
            ),
        ],
    )
}

fn now(s: &Demo) -> El {
    let big = |name: &str, value: String| {
        row()
            .w_full()
            .items_center()
            .gap(10.0)
            .child(line(name.to_owned(), theme().ink).grow(1.0))
            .child(
                text(value)
                    .font(TextStyle::new(20.0, 700.0).family(Family::Sans))
                    .color(theme().ink)
                    .shrink_by(0.0),
            )
    };
    let show = |f: fn(Memory) -> String| s.live.map_or_else(|| "-".into(), f);
    group(
        "Now, in MB",
        "",
        [
            big("RAM", show(|m| mib(m.ram))),
            big("Graphics memory", show(video)),
            big("Together", show(|m| mib(m.total()))),
        ],
    )
    .w(220.0)
}

fn steps(s: &Demo) -> El {
    let on = |stage: bool| stage && !s.busy;
    let state = match (s.busy, s.stage) {
        (true, _) => "Working…",
        (_, Stage::Closed) if !s.ready() => "Download the model first",
        (_, Stage::Closed) => "Press Start",
        (_, Stage::Started) => "Running, no model yet",
        (_, Stage::Loaded) => "Model in memory",
        (_, Stage::Unloaded) => "Model unloaded",
    };
    let open = s.stage != Stage::Closed;
    bar([
        button(
            s,
            "start",
            "Start",
            "play16",
            on(!open && s.ready() && s.download.is_none()),
            |s: &mut Demo, _| s.begin(),
        ),
        button(
            s,
            "load",
            "Load model",
            "",
            on(matches!(s.stage, Stage::Started | Stage::Unloaded)),
            |s: &mut Demo, _| s.step(Step::Load),
        ),
        button(
            s,
            "run",
            "Dictate",
            "mic16",
            on(s.stage == Stage::Loaded),
            |s: &mut Demo, _| s.step(Step::Run),
        ),
        button(
            s,
            "unload",
            "Unload",
            "",
            on(s.stage == Stage::Loaded),
            |s: &mut Demo, _| s.step(Step::Unload),
        ),
        button(s, "end", "End", "stop16", on(open), |s: &mut Demo, _| {
            s.end()
        }),
        line(state, theme().off).grow(1.0).ml(6.0),
        button(
            s,
            "clear",
            "Clear results",
            "",
            !open && !s.busy,
            |s: &mut Demo, _| {
                s.results = Default::default();
                s.said.clear();
            },
        ),
    ])
}

fn results(s: &Demo, baseline: bool) -> El {
    let th = theme();
    let cells =
        |cells: [String; 4], strong: bool| {
            let style = if strong { bold } else { line };
            row().w_full().h(22.0).px(8.0).items_center().children(
                cells.into_iter().enumerate().map(move |(i, cell)| {
                    let cell = style(cell, th.ink);
                    if i == 0 {
                        cell.grow(1.0)
                    } else {
                        row().w(62.0).shrink_by(0.0).justify_end().child(cell)
                    }
                }),
            )
        };
    let rows = &s.results[usize::from(s.setup.gpu)][usize::from(baseline)];
    let head = cells(
        [
            "Step".into(),
            "RAM".into(),
            "Graphics".into(),
            "Together".into(),
        ],
        false,
    );
    let list = col()
        .w_full()
        .min_h(134.0)
        .padding(2.0)
        .child(bevel(Edge::Sunken, th.field))
        .child(
            col()
                .w_full()
                .child(bevel(Edge::Raised, th.face))
                .child(head),
        )
        .children(rows.iter().map(|(name, memory)| {
            cells(
                [
                    (*name).into(),
                    mib(memory.ram),
                    video(*memory),
                    mib(memory.total()),
                ],
                *name == "Unloaded",
            )
        }));
    group(
        if baseline {
            "In the app itself"
        } else {
            "SmallTalkAI"
        },
        "",
        [list],
    )
    .grow(1.0)
    .flex_basis(0.0)
    .min_w(0.0)
}

fn outcome(s: &Demo) -> El {
    let left = |baseline: usize| {
        let rows = &s.results[usize::from(s.setup.gpu)][baseline];
        rows.iter()
            .rev()
            .find(|row| row.0 == "Unloaded")
            .map(|row| row.1.total())
    };
    let mut body = col().w_full().gap(6.0);
    if !s.problem.is_empty() {
        body = body.child(note(s.problem.clone()));
    }
    if let (Some(own), Some(inside)) = (left(0), left(1)) {
        let words = format!(
            "After unloading, {} MB stays in SmallTalkAI and {} MB in the other app.",
            mib(own),
            mib(inside)
        );
        body = body.child(bold(words, theme().ink));
    } else {
        body = body.child(faint("Do all steps once for each kind to compare them."));
    }
    if !s.said.is_empty() {
        body = body.child(note(format!("Heard: {}", s.said)));
    }
    body.child(el().h(1.0))
}
