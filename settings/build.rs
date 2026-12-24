fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../resources/windows.rc");
        println!("cargo:rerun-if-changed=../resources/smalltalkai.exe.manifest");
        embed_resource::compile("../resources/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile Windows resources");
        // Windows gives 1 MB. A list that opens from a dialog, itself a window, needs more.
        if std::env::var("CARGO_CFG_TARGET_ENV").as_deref() == Ok("msvc") {
            println!("cargo:rustc-link-arg-bins=/STACK:8388608");
        }
    }
}
