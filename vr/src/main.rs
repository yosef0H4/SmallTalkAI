//! Subtitles and a keyboard with voice typing inside SteamVR.
//!
//! The background service starts this when VR is on in the settings, and SteamVR starts it with
//! itself. It ends when either of them ends or turns it off, so it costs nothing otherwise.
#![cfg_attr(windows, windows_subsystem = "windows")]
mod app;
mod board;
mod buttons;
mod captions;
mod click;
mod controls;
mod draw;
mod emoji;
mod glide;
mod icons;
mod key_icons;
mod keyboard;
mod lasers;
mod openvr;
mod panel;
mod pose;
mod setup;
mod speech;
mod text;
mod texture;
mod touch;
mod wrist;
mod writer;

use anyhow::{Context, Result};
use openvr::{OpenVr, Part};
use smalltalkai::config::AppConfig;
use smalltalkai::localization::tr;

fn main() {
    let config = AppConfig::load().unwrap_or_default();
    let log = AppConfig::logs_dir().join("vr.log");
    let _ = smalltalkai::logging::init_component("vr", &log, &config.diagnostics.log_level);
    let language = config.general.ui_language;
    if let Err(error) = run(config) {
        tracing::error!("{error:#}");
        // Nothing can be shown in the headset any more, but the tooltip on the desktop still can.
        smalltalkai::localization::set_language(language);
        speech::tell_desktop(tr("vr.stopped"));
        std::process::exit(1);
    }
}

fn run(config: AppConfig) -> Result<()> {
    let library = smalltalkai::vr::steamvr_library().context("SteamVR is not installed")?;
    let on = config.vr.enabled;
    if let Err(error) = setup::register(&library, on) {
        tracing::warn!(%error, "SteamVR will not start this program by itself");
    }
    // Looking first, as showing something would start SteamVR.
    if !on || OpenVr::start(&library, Part::Background).is_err() {
        return Ok(());
    }
    let vr = OpenVr::start(&library, Part::Overlay)?;
    // Both the service and SteamVR start this program. The first one stays.
    if vr.exists("smalltalkai.keyboard") {
        return Ok(());
    }
    app::App::new(vr, config)?.run()
}
