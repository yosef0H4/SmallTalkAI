use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

/// The AutoHotkey adapter carries a copy of the desktop strings and tray menu.
fn verify_ahk_locales(root: &Path) -> Result<(), String> {
    let mut digest = Sha256::new();
    for name in [
        "assets/locales/desktop.en.json",
        "assets/locales/desktop.ar.json",
        "assets/tray-menu.json",
    ] {
        println!("cargo:rerun-if-changed={name}");
        // A Windows checkout has other line endings, and the text is still the same.
        let mut text = fs::read(root.join(name)).map_err(|error| format!("{name}: {error}"))?;
        text.retain(|byte| *byte != b'\r');
        digest.update(text);
    }
    println!("cargo:rerun-if-changed=ahk/lib/Locale.ahk");
    let expected = format!(
        "; catalog-sha256: {}",
        digest
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>()
    );
    let generated =
        fs::read_to_string(root.join("ahk/lib/Locale.ahk")).map_err(|error| error.to_string())?;
    if generated.contains(&expected) {
        Ok(())
    } else {
        Err("AHK translations or tray menu are stale; run python scripts/locales.py".into())
    }
}

fn main() {
    let root = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("Cargo sets manifest dir"));
    if let Err(error) = verify_ahk_locales(&root) {
        panic!("{error}");
    }

    #[cfg(target_os = "windows")]
    {
        println!("cargo:rerun-if-changed=resources/windows.rc");
        println!("cargo:rerun-if-changed=resources/launcher.rc");
        println!("cargo:rerun-if-changed=resources/smalltalkai.exe.manifest");
        println!("cargo:rerun-if-changed=ahk/icons/smalltalkai.ico");
        embed_resource::compile("resources/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile Windows resources");
        let version = concat!(
            "LAUNCHER_VERSION=",
            env!("CARGO_PKG_VERSION_MAJOR"),
            ",",
            env!("CARGO_PKG_VERSION_MINOR"),
            ",",
            env!("CARGO_PKG_VERSION_PATCH"),
            ",0"
        );
        let version_string = concat!(
            "LAUNCHER_VERSION_STRING=\"",
            env!("CARGO_PKG_VERSION"),
            "\""
        );
        embed_resource::compile_for(
            "resources/launcher.rc",
            ["smalltalkai-launcher"],
            [version, version_string],
        )
        .manifest_required()
        .expect("compile launcher version information");
    }
}
