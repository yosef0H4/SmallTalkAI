//! Where a model can run on this computer, for Settings and for the command line.
use serde_json::Value;

const NVIDIA: u64 = 0x10de;

/// One graphics card with one way to use it, or the processor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    /// "cpu", "cuda", "webgpu:0" or a Vulkan card's id.
    pub id: String,
    pub name: String,
    pub runtime: String,
    pub webgpu: Option<u64>,
    /// "cpu", "cuda", "vulkan" or "webgpu".
    pub backend: String,
    /// Graphics that are part of the processor.
    pub built_in: bool,
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value[key].as_str().unwrap_or_default()
}
fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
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
pub(crate) fn is_nvidia(card: &Value) -> bool {
    card["vendor_id"] == NVIDIA
}
/// Its name when there is exactly one, so nobody reads the wrong one.
pub fn nvidia(modules: &Value) -> Option<String> {
    let mut cards = list(&modules["vulkan_adapters"]).filter(|card| is_nvidia(card));
    let card = cards.next()?;
    cards
        .next()
        .is_none()
        .then(|| text(card, "name").to_owned())
}
/// Graphics built into the processor go by the processor's name.
fn card_name(modules: &Value, card: &Value) -> String {
    let own = modules["cpu_name"].as_str().filter(|_| card["kind"] == 2);
    own.unwrap_or_else(|| card["name"].as_str().unwrap_or("GPU"))
        .to_owned()
}
/// The cards for a kind of model: "stt", "tts" or "ocr". `dawn` is what
/// [`crate::modules::scan_webgpu_adapters`] found.
pub fn cards<'a>(modules: &'a Value, dawn: &'a Value, kind: &str) -> Vec<&'a Value> {
    if kind == "stt" {
        list(&modules["vulkan_adapters"]).collect()
    } else {
        list(dawn)
            .filter(|card| card["available"] == true)
            .collect()
    }
}
pub fn card_id(card: &Value) -> String {
    card["index"].as_u64().map_or_else(
        || text(card, "id").to_owned(),
        |index| format!("webgpu:{index}"),
    )
}

/// Where `engine` can run with the engines that are installed. `modules` is the inventory.
/// Phones run these models faster on the processor, so with `phone` that is the first one.
pub fn places(modules: &Value, dawn: &Value, kind: &str, engine: &str, phone: bool) -> Vec<Place> {
    let find = |backends: &[&str]| {
        backends.iter().find_map(|backend| {
            list(&modules["runtimes"]).find(|one| {
                one["feature"] == kind
                    && one["installed"] == true
                    && one["engine"] == engine
                    && one["backend"] == *backend
            })
        })
    };
    let place = |id: String, name: String, runtime: &Value, backend: &str| Place {
        id,
        name: format!("{name} · {}", way(backend)),
        runtime: text(runtime, "id").to_owned(),
        webgpu: None,
        backend: backend.to_owned(),
        built_in: false,
    };
    let mut all = Vec::new();
    if let Some(runtime) = find(&["cuda"]) {
        let name = nvidia(modules).unwrap_or_else(|| "NVIDIA".into());
        all.push(place("cuda".into(), name, runtime, "cuda"));
    }
    if let Some(runtime) = find(&["vulkan", "webgpu"]) {
        for card in cards(modules, dawn, kind) {
            let name = card_name(modules, card);
            all.push(Place {
                webgpu: card["index"].as_u64(),
                built_in: card["kind"] == 2,
                ..place(card_id(card), name, runtime, text(runtime, "backend"))
            });
        }
    }
    // The Vulkan and CUDA dictation engines can also run on the processor.
    let processor =
        find(&["cpu"]).or_else(|| (kind == "stt").then(|| find(&["vulkan", "cuda"])).flatten());
    if let Some(runtime) = processor {
        let mut cpu = place("cpu".into(), String::new(), runtime, "cpu");
        cpu.name = modules["cpu_name"]
            .as_str()
            .map_or_else(|| "CPU".into(), |name| format!("{name} · CPU"));
        all.insert(if phone { 0 } else { all.len() }, cpu);
    }
    all
}

/// The place that saved settings mean, or the closest one that is there.
pub fn current<'a>(
    places: &'a [Place],
    on_cpu: bool,
    runtime: Option<&str>,
    card: Option<&str>,
) -> Option<&'a Place> {
    places
        .iter()
        .filter(|one| (one.id == "cpu") == on_cpu)
        .min_by_key(|one| (runtime != Some(&one.runtime), card != Some(&one.id)))
        .or(places.first())
}

/// What to type for a place: "vulkan" or "dawn" when only one card works that way, else its id.
pub fn word(places: &[Place], place: &Place) -> String {
    let same = places.iter().filter(|one| one.backend == place.backend);
    let alone = same.count() == 1;
    match place.backend.as_str() {
        "webgpu" if alone => "dawn".into(),
        "vulkan" if alone => "vulkan".into(),
        _ => place.id.clone(),
    }
}

/// What somebody means who types `wish`: an id, or "gpu", "cuda", "vulkan", "dawn" or "cpu".
/// A real graphics card comes before the graphics in the processor.
pub fn wished<'a>(places: &'a [Place], wish: &str) -> Option<&'a Place> {
    let wish = wish.trim().to_lowercase();
    places
        .iter()
        .find(|one| one.id.to_lowercase() == wish)
        .or_else(|| {
            places
                .iter()
                .filter(|one| match wish.as_str() {
                    "gpu" => one.backend != "cpu",
                    "dawn" => one.backend == "webgpu",
                    other => one.backend == other,
                })
                .min_by_key(|one| one.built_in)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn computer() -> (Value, Value) {
        let engine = |feature: &str, engine: &str, backend: &str| {
            json!({"id": format!("{engine}-{backend}"), "feature": feature, "engine": engine,
                "backend": backend, "installed": true})
        };
        let modules = json!({
            "cpu_name": "Intel Core i7",
            "vulkan_adapters": [
                {"id": "b", "name": "Intel(R) UHD Graphics", "kind": 2, "vendor_id": 0x8086},
                {"id": "a", "name": "RTX 3050", "kind": 1, "vendor_id": NVIDIA}],
            "runtimes": [
                engine("stt", "parakeet", "vulkan"), engine("stt", "parakeet", "cuda"),
                engine("tts", "sherpa", "webgpu"), engine("tts", "sherpa", "cpu"),
                engine("tts", "phonon", "cpu")],
        });
        let dawn = json!([
            {"index": 0, "name": "Intel(R) UHD Graphics", "kind": 2, "available": true},
            {"index": 1, "name": "RTX 3050", "kind": 1, "available": true}]);
        (modules, dawn)
    }

    #[test]
    fn a_wish_finds_the_real_card_and_nothing_where_the_model_cannot_run() {
        let (modules, dawn) = computer();
        let hears = places(&modules, &dawn, "stt", "parakeet", false);
        let id = |places: &[Place], wish| wished(places, wish).map(|one| one.id.clone());
        assert_eq!(id(&hears, "cuda").as_deref(), Some("cuda"));
        assert_eq!(id(&hears, "Vulkan").as_deref(), Some("a"));
        assert_eq!(id(&hears, "b").as_deref(), Some("b"));
        assert_eq!(id(&hears, "cpu").as_deref(), Some("cpu"));
        let speaks = places(&modules, &dawn, "tts", "sherpa", false);
        assert_eq!(id(&speaks, "gpu").as_deref(), Some("webgpu:1"));
        assert_eq!(id(&speaks, "dawn").as_deref(), Some("webgpu:1"));
        assert_eq!(id(&speaks, "cuda"), None);
        // Every word that is shown leads back to its place.
        for all in [&hears, &speaks] {
            for one in all {
                assert_eq!(wished(all, &word(all, one)), Some(one));
            }
        }
        assert_eq!(word(&hears[..2], &hears[1]), "vulkan");
        let phonon = places(&modules, &dawn, "tts", "phonon", false);
        assert_eq!(phonon.len(), 1);
        assert_eq!(id(&phonon, "gpu"), None);
        assert_eq!(id(&phonon, "cpu").as_deref(), Some("cpu"));
    }

    #[test]
    fn saved_settings_find_their_place() {
        let (modules, dawn) = computer();
        let speaks = places(&modules, &dawn, "tts", "sherpa", false);
        let at = |cpu, runtime, card| current(&speaks, cpu, Some(runtime), card).unwrap();
        assert_eq!(at(false, "sherpa-webgpu", Some("webgpu:1")).id, "webgpu:1");
        assert_eq!(at(true, "sherpa-webgpu", None).id, "cpu");
    }
}
