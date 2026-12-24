fn main() {
    #[cfg(windows)]
    {
        println!("cargo:rerun-if-changed=../../resources/windows.rc");
        println!("cargo:rerun-if-changed=../../resources/smalltalkai.exe.manifest");
        embed_resource::compile("../../resources/windows.rc", embed_resource::NONE)
            .manifest_required()
            .expect("compile Windows resources");
    }
}
