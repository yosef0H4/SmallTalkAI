//! The Android app around this code: where its files are, and what only Android can do.
use anyhow::{Context, Result};
use serde_json::Value;
use std::path::PathBuf;
use std::sync::OnceLock;

pub struct Phone {
    /// The app's private folder.
    pub home: PathBuf,
    /// Where Android put the libraries and workers of the installed app.
    pub native: PathBuf,
    pub call: Call,
}
type Call = Box<dyn Fn(&str, &Value) -> Result<Value> + Send + Sync>;

static PHONE: OnceLock<Phone> = OnceLock::new();

/// Called once, before anything else. The speech and text recognition workers are programs of
/// their own and do without it.
pub fn attach(phone: Phone) {
    let _ = PHONE.set(phone);
}
pub fn home() -> Option<PathBuf> {
    PHONE.get().map(|phone| phone.home.clone())
}
pub fn native() -> Option<PathBuf> {
    match PHONE.get() {
        Some(phone) => Some(phone.native.clone()),
        None => std::env::current_exe().ok()?.parent().map(Into::into),
    }
}
/// Asks the app for something only Android can do.
pub fn call(operation: &str, body: &Value) -> Result<Value> {
    let phone = PHONE.get().context("The app is not running")?;
    (phone.call)(operation, body)
}
