//! What models are really called where they are published, and finding one by such a name.
use anyhow::Result;
use serde_json::Value;

/// The name of a model where it was published, and that place.
#[derive(Debug, PartialEq, Eq)]
pub struct Published {
    pub name: String,
    /// Such as `huggingface.co/gradium/phonon-31m-en`. Models added by hand have none.
    pub from: Option<String>,
}

/// The site, owner and name of the repository that a download comes from.
fn repository(url: &str) -> Option<String> {
    let path = url.strip_prefix("https://")?;
    let parts: Vec<&str> = path.split('/').take(3).collect();
    (parts.len() == 3).then(|| parts.join("/"))
}

fn of_download<'a>(urls: impl Iterator<Item = &'a str> + Clone) -> Option<Published> {
    // A repository on Hugging Face is one model. Those on GitHub hold many.
    let hub = urls
        .clone()
        .find(|url| url.starts_with("https://huggingface.co/"));
    if let Some(from) = hub.and_then(repository) {
        let name = from.rsplit('/').next()?.to_owned();
        return Some(Published {
            name,
            from: Some(from),
        });
    }
    let url = urls.clone().next()?;
    let file = url.rsplit('/').next()?;
    let endings = [".tar.bz2", ".tar.gz", ".zip", ".onnx"];
    let name = endings.iter().find_map(|end| file.strip_suffix(end));
    Some(Published {
        name: name.unwrap_or(file).to_owned(),
        from: repository(url),
    })
}

/// `model` is one of the inventory.
pub fn published(model: &Value) -> Published {
    let id = model["id"].as_str().unwrap_or_default();
    let itself = |from| Published {
        name: id.rsplit('/').next().unwrap_or(id).to_owned(),
        from,
    };
    if model["own"] == true {
        return itself(None);
    }
    if model["feature"] == "stt" {
        let url = crate::models::download_url(id);
        return itself(url.as_deref().and_then(repository));
    }
    let asset = crate::assets::catalog()
        .into_iter()
        .find(|one| one.id == id);
    let found = asset.and_then(|asset| {
        let more = asset.files.iter().map(|file| file.url.as_str());
        of_download(std::iter::once(asset.url.as_str()).chain(more))
    });
    found.unwrap_or_else(|| itself(None))
}

/// The ID, and the published name where that says more.
pub fn shown(model: &Value) -> String {
    let id = model["id"].as_str().unwrap_or_default();
    let name = published(model).name;
    if id == name || id.ends_with(&format!("/{name}")) {
        id.to_owned()
    } else {
        format!("{id} ({name})")
    }
}

/// Whether the ID, name or origin of a model has all of these words, such as "cohere q8".
pub fn has_words(model: &Value, words: &str) -> bool {
    let from = published(model).from.unwrap_or_default();
    let all = format!("{} {from}", shown(model)).to_lowercase();
    let words = words.to_lowercase();
    words.split_whitespace().all(|word| all.contains(word))
}

/// The model with this ID or published name. It never guesses between models that are alike.
pub fn find<'a>(models: &[&'a Value], wanted: &str) -> Result<&'a Value> {
    let wanted = wanted.trim();
    if let Some(model) = models.iter().find(|model| model["id"] == wanted) {
        return Ok(model);
    }
    let same = |model: &Value| {
        let published = published(model);
        let id = model["id"].as_str().unwrap_or_default();
        id.eq_ignore_ascii_case(wanted)
            || published.name.eq_ignore_ascii_case(wanted)
            || published.from.is_some_and(|from| {
                let (_, repository) = from.split_once('/').unwrap_or_default();
                model["feature"] != "stt"
                    && from.starts_with("huggingface.co/")
                    && repository.eq_ignore_ascii_case(wanted)
            })
    };
    let found: Vec<&Value> = models.iter().copied().filter(|model| same(model)).collect();
    if let [one] = found[..] {
        return Ok(one);
    }
    let list = |models: &[&Value]| {
        let names = models.iter().take(8).map(|model| {
            let here = ["", " [downloaded]"][usize::from(model["installed"] == true)];
            format!("{}{here}", shown(model))
        });
        names.collect::<Vec<_>>().join(", ")
    };
    anyhow::ensure!(
        found.is_empty(),
        "several models are called \"{wanted}\": {}. Use the ID",
        list(&found)
    );
    let mut alike: Vec<&Value> = models
        .iter()
        .copied()
        .filter(|model| !wanted.is_empty() && has_words(model, wanted))
        .collect();
    alike.sort_by_key(|model| model["installed"] != true);
    if alike.is_empty() {
        anyhow::ensure!(
            !std::path::Path::new(wanted).is_file(),
            "the app does not know {wanted} yet; \"assets add PATH --for ...\" adds it and prints its ID"
        );
        anyhow::bail!("there is no model called \"{wanted}\"; \"assets list --for ...\" names them")
    }
    anyhow::bail!(
        "there is no model called exactly \"{wanted}\". Similar: {}",
        list(&alike)
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tts(id: &str, own: bool) -> Value {
        json!({"id": id, "feature": "tts", "own": own, "installed": true})
    }

    #[test]
    fn a_model_has_the_name_of_where_it_was_published() {
        let phonon = published(&tts("phonon", false));
        assert_eq!(phonon.name, "phonon-31m-en");
        assert_eq!(
            phonon.from.as_deref(),
            Some("huggingface.co/gradium/phonon-31m-en")
        );
        // Its archive is only the data for pronouncing words.
        assert_eq!(published(&tts("mesm-tts", false)).name, "mesm-tts");
        let kokoro = published(&tts("kokoro", false));
        assert_eq!(kokoro.name, "kokoro-multi-lang-v1_0");
        assert_eq!(
            kokoro.from.as_deref(),
            Some("github.com/k2-fsa/sherpa-onnx")
        );
        assert_eq!(published(&tts("voices/phonon-100m", true)).from, None);
    }

    #[test]
    fn similar_models_are_named_and_never_guessed() {
        let all = [
            tts("phonon", false),
            tts("voices/phonon-100m", true),
            tts("kokoro", false),
        ];
        let all: Vec<&Value> = all.iter().collect();
        let id = |wanted| find(&all, wanted).map(|model| model["id"].as_str().unwrap());
        for name in ["phonon", "Phonon-31m-en", "gradium/phonon-31m-en"] {
            assert_eq!(id(name).unwrap(), "phonon");
        }
        assert_eq!(id("phonon-100m").unwrap(), "voices/phonon-100m");
        let error = id("phon").unwrap_err().to_string();
        assert!(error.contains("phonon (phonon-31m-en)"), "{error}");
        assert!(error.contains("voices/phonon-100m"), "{error}");
        assert!(!error.contains("kokoro"), "{error}");
        // Words in any place, as somebody says them.
        let error = id("Phonon 100m").unwrap_err().to_string();
        assert!(error.contains("voices/phonon-100m [downloaded]"), "{error}");
        assert!(!error.contains("31m"), "{error}");
        assert!(id("piper").is_err() && id("").is_err());
        // A folder named like a published model.
        let twins = [tts("phonon", false), tts("voices/phonon-31m-en", true)];
        let twins: Vec<&Value> = twins.iter().collect();
        assert!(find(&twins, "phonon-31m-en").is_err());
    }
}
