pub mod chunks;
pub mod crispasr;
pub mod earlybird;
mod earlybird_network;
pub mod parakeet_native;
pub mod protocol;
pub mod rewritten;
mod sums;
pub(crate) use reader_core::processor;

/// The builds of an engine's library `lib<name>-….so` that suit this phone's cores, best first.
/// Without one, the engine uses the build every phone can run.
#[cfg(target_os = "android")]
pub(crate) fn faster_builds(folder: &std::path::Path, name: &str) -> Vec<std::path::PathBuf> {
    use std::arch::is_aarch64_feature_detected;
    let dotprod = is_aarch64_feature_detected!("dotprod");
    [
        ("i8mm", dotprod && is_aarch64_feature_detected!("i8mm")),
        ("dotprod", dotprod),
    ]
    .into_iter()
    .filter(|(_, runs)| *runs)
    .map(|(feature, _)| folder.join(format!("lib{name}-{feature}.so")))
    .filter(|path| path.is_file())
    .collect()
}
