//! Shows what the app does with memory: the same model, once in its own process as in
//! SmallTalkAI, and once inside the app itself.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host;
mod memory;
mod window;

/// The model the app recommends.
pub const MODEL: &str = smalltalkai::models::DEFAULT_RECOMMENDED_MODEL;

fn main() -> anyhow::Result<()> {
    let has = |name: &str| std::env::args().any(|arg| arg == name);
    let setup = host::Setup {
        gpu: has("--gpu"),
        baseline: has("--baseline"),
    };
    if has("--host") {
        return host::run(setup);
    }
    if has("--print") {
        return print(setup);
    }
    window::start();
    Ok(())
}

/// All steps without a window, for scripts and checks.
fn print(setup: host::Setup) -> anyhow::Result<()> {
    use host::Step;
    use std::sync::atomic::Ordering;
    let files = host::worker(setup.gpu)?;
    anyhow::ensure!(
        files.model_path.is_file() && smalltalkai::modules::runtime_ready(Some(&files.runtime_dir)),
        "The model or its engine is missing. Open the demo and press Download first."
    );
    let worker = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    let mut host = host::Host::start(setup, worker.clone())?;
    let show = |name: &str, text: String, pid: u32| {
        std::thread::sleep(window::SETTLE);
        let now = memory::read(&window::pids(pid, worker.load(Ordering::SeqCst)), setup.gpu);
        println!(
            "{}",
            serde_json::json!({ "step": name, "ram": now.ram, "video": now.video, "text": text })
        );
    };
    show("Start", String::new(), host.pid());
    for step in [Step::Load, Step::Run, Step::Unload] {
        let text = host.step(step)?;
        show(&format!("{step:?}"), text, host.pid());
    }
    Ok(())
}
