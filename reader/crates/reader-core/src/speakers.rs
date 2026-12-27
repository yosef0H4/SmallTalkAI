//! The speakers of the English voices in our list, shared with Settings. The first is the default.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::sync::OnceLock;

#[derive(Debug, Deserialize, Serialize)]
pub struct Speaker {
    /// Its name, and the name of its file.
    pub id: String,
    /// `us` or `uk`.
    pub accent: String,
    pub female: bool,
}

/// `None` for a model that is not in this list.
pub fn of(model: &str) -> Option<&'static [Speaker]> {
    static ALL: OnceLock<BTreeMap<String, Vec<Speaker>>> = OnceLock::new();
    let all = ALL.get_or_init(|| {
        serde_json::from_str(include_str!("../../../../assets/catalog/speakers.json"))
            .expect("the bundled speaker list is valid")
    });
    all.get(model).map(Vec::as_slice)
}

pub fn find(model: &str, id: &str) -> Option<&'static Speaker> {
    of(model)?.iter().find(|speaker| speaker.id == id)
}
