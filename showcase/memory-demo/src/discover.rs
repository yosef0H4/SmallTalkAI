use memory_demo::model;
use serde::Serialize;
use std::path::{Path, PathBuf};

#[derive(Serialize)]
pub struct Defaults {
    vulkan: Option<PathBuf>,
    cuda: Option<PathBuf>,
    model: Option<PathBuf>,
    audio: Option<PathBuf>,
}

pub fn find() -> Defaults {
    let mut stores = Vec::new();
    if let Some(path) = std::env::var_os("MEMDEMO_ASSETS") {
        stores.push(PathBuf::from(path));
    }
    if let Some(path) = std::env::var_os("SMALLTALKAI_DATA_DIR") {
        stores.push(PathBuf::from(path).join("assets"));
    }
    let repo = checkout();
    if let Some(repo) = &repo {
        #[cfg(windows)]
        for name in [
            "artifacts/smalltalkai-portable/runtime/bundled-runtimes",
            "artifacts/bundled-runtimes-windows",
        ] {
            stores.push(repo.join(name));
        }
        #[cfg(target_os = "linux")]
        for name in ["artifacts/bundled-runtimes-linux", "dist/bundled-runtimes"] {
            stores.push(repo.join(name));
        }
    }

    let data = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .map(|path| path.join("smalltalkai"))
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share"))
            })
            .map(|path| path.join("smalltalkai"))
    };
    if let Some(data) = data {
        stores.push(data.join("assets"));
        if let Ok(instances) = std::fs::read_dir(data.join("instances")) {
            let mut paths: Vec<_> = instances.flatten().map(|entry| entry.path()).collect();
            paths.sort_by_cached_key(|path| {
                std::cmp::Reverse(path.metadata().and_then(|m| m.modified()).ok())
            });
            stores.extend(paths.into_iter().map(|path| path.join("assets")));
        }
    }
    if let Some(repo) = &repo {
        stores.push(repo.join("external/parakeet-runtime"));
    }
    #[cfg(target_os = "linux")]
    stores.push(PathBuf::from("/usr/lib/smalltalkai/bundled-runtimes"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            stores.push(dir.join("assets"));
        }
    }

    let vulkan = if cfg!(windows) {
        [
            "parakeet-vulkan-windows",
            "parakeet-windows-vulkan",
            "vulkan",
        ]
    } else {
        ["parakeet-vulkan", "parakeet-linux-vulkan", "vulkan"]
    };
    let cuda = if cfg!(windows) {
        ["parakeet-cuda-windows", "parakeet-windows-cuda", "cuda"]
    } else {
        ["parakeet-cuda", "parakeet-linux-cuda", "cuda"]
    };
    let candidate = |names: [&str; 3]| {
        stores
            .iter()
            .flat_map(|dir| names.map(|name| dir.join(name)))
            .find(|dir| model::library_path(dir).is_ok())
    };
    let preferred = "tdt_ctc-110m-q8_0.gguf";
    let model = repo
        .as_ref()
        .map(|repo| {
            repo.join("external/parakeet-runtime/models")
                .join(preferred)
        })
        .filter(|path| path.is_file())
        .or_else(|| {
            stores
                .iter()
                .flat_map(|store| {
                    [
                        store.join(preferred),
                        store.join("models").join(preferred),
                        store.join("model.gguf"),
                    ]
                })
                .find(|path| path.is_file())
        })
        .or_else(|| {
            stores
                .iter()
                .flat_map(|store| [store.join("models"), store.clone()])
                .filter_map(|path| std::fs::read_dir(path).ok())
                .flatten()
                .flatten()
                .map(|entry| entry.path())
                .find(|path| path.extension().is_some_and(|ext| ext == "gguf"))
        });
    let audio = repo
        .as_ref()
        .map(|repo| repo.join("fixtures/parakeet-smoke.wav"))
        .filter(|path| path.is_file())
        .or_else(|| {
            stores
                .iter()
                .map(|dir| dir.join("audio.wav"))
                .find(|path| path.is_file())
        });
    Defaults {
        vulkan: candidate(vulkan),
        cuda: candidate(cuda),
        model,
        audio,
    }
}

fn checkout() -> Option<PathBuf> {
    if let Some(root) = std::env::var_os("MEMDEMO_CHECKOUT") {
        return Some(PathBuf::from(root));
    }
    [std::env::current_dir().ok(), std::env::current_exe().ok()]
        .into_iter()
        .flatten()
        .find_map(|start| {
            start
                .ancestors()
                .find(|path| has_assets(path))
                .map(Path::to_owned)
        })
}

fn has_assets(root: &Path) -> bool {
    root.join("fixtures/parakeet-smoke.wav").is_file()
        && root.join("src/infer/parakeet_native.rs").is_file()
}
