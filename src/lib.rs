// The phone uses its own parts for recording, overlays and typing.
#![cfg_attr(target_os = "android", allow(dead_code, unused))]

pub mod admin;
pub mod agent_skills;
pub mod assets;
pub mod capture;
pub mod choose;
pub mod cleanup;
pub mod common;
pub mod config;
pub mod cuda;
pub mod download;
pub mod infer;
pub mod localization;
pub mod logging;
pub(crate) mod mesm;
pub mod models;
pub mod names;
pub mod once;
pub mod own_models;
#[cfg(target_os = "android")]
pub mod phone;
pub mod places;
pub mod provider_discovery;
pub mod remote_stt;
pub mod settings;
pub mod shortcuts;
pub mod subtitles;
pub mod transcript;
pub mod voice_wish;
#[cfg(any(windows, target_os = "linux"))]
pub mod vr;
pub mod words;

pub mod reader;

pub mod modules;

pub mod capture_cli;
pub mod cli;
#[cfg(not(target_os = "android"))]
pub mod media;
