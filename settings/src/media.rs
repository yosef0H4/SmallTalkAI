//! Turns a file into text: images are read, recordings are transcribed, the rest is text already.
use anyhow::{Context, Result};
use serde_json::{json, Value};
use smalltalkai::cli::transcribe_file;
pub use smalltalkai::media::{AUDIO, VIDEO};
use smalltalkai::reader::ConfiguredBackend;
use smalltalkai::settings::Backend;
use smalltalkai::transcript::Transcript;
use std::path::Path;

const MAX_TEXT: u64 = 1024 * 1024;
pub const IMAGES: &[&str] = &["png", "jpg", "jpeg", "webp", "bmp", "gif"];
pub const TEXT: &[&str] = &["txt", "md", "srt", "vtt", "csv", "json", "log"];

/// `on_part` hears how much of a recording is done, and ends the work when it says no.
pub fn read(
    backend: &Backend,
    path: &Path,
    mut on_part: impl FnMut(f64) -> bool,
) -> Result<Transcript> {
    let kind = path
        .extension()
        .and_then(|end| end.to_str())
        .unwrap_or_default()
        .to_lowercase();
    if IMAGES.contains(&&*kind) {
        let smaller = Scratch(
            std::env::temp_dir().join(format!("smalltalkai-open-{}.png", std::process::id())),
        );
        let small = shrink(path, &smaller.0)?;
        let path = if small { path } else { &smaller.0 };
        let answer: Value = backend.call("reader-ocr", json!({ "path": path }))?;
        return Ok(answer["text"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
            .into());
    }
    if AUDIO.contains(&&*kind) || VIDEO.contains(&&*kind) {
        let mut engine = ConfiguredBackend::default();
        return transcribe_file(&mut engine, path, None, None, |_, _, done| {
            anyhow::ensure!(on_part(done), Stopped);
            Ok(())
        });
    }
    anyhow::ensure!(path.metadata()?.len() <= MAX_TEXT, "The file is too large");
    String::from_utf8(std::fs::read(path)?)
        .map(Into::into)
        .context("This file is not text, an image or a recording")
}

/// The user did not want the rest.
#[derive(Debug)]
pub struct Stopped;
impl std::error::Error for Stopped {}
impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("stopped")
    }
}

/// Reading text takes pictures up to this size: a sharp page of text needs less.
const MAX_PIXELS: u64 = 20_000_000;
const MAX_BYTES: u64 = 12 * 1024 * 1024;
/// Says whether the picture can be read as it is, or puts a smaller copy in `to`.
fn shrink(from: &Path, to: &Path) -> Result<bool> {
    let open = || -> Result<_> { Ok(image::ImageReader::open(from)?.with_guessed_format()?) };
    let wrong = "This picture cannot be read";
    let reader = open()?;
    // The kinds the reader of text knows.
    use image::ImageFormat::{Jpeg, Png, WebP};
    let known = matches!(reader.format(), Some(Png | Jpeg | WebP));
    let (w, h) = reader.into_dimensions().context(wrong)?;
    if known && u64::from(w) * u64::from(h) <= MAX_PIXELS && from.metadata()?.len() <= MAX_BYTES {
        return Ok(true);
    }
    // Enough for the largest photos phones take, 200 megapixels.
    let mut reader = open()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(900 * 1024 * 1024);
    reader.limits(limits);
    let picture = reader.decode().context(wrong)?;
    // The copy is without colours, so it also takes few bytes.
    let picture = if w.max(h) > 3600 {
        picture.thumbnail(3600, 3600)
    } else {
        picture
    }
    .into_luma8();
    picture.save_with_format(to, image::ImageFormat::Png)?;
    Ok(false)
}

/// Removes the smaller picture even when reading it fails.
struct Scratch(std::path::PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn huge_and_damaged_pictures_do_not_crash() {
        let folder = std::env::temp_dir().join(format!("smalltalkai-big-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (from, to) = (folder.join("in.png"), folder.join("out.png"));
        let huge = image::GrayImage::from_fn(7200, 3000, |x, y| image::Luma([(x ^ y) as u8]));
        huge.save(&from).unwrap();
        assert!(!shrink(&from, &to).unwrap());
        assert_eq!(image::image_dimensions(&to).unwrap(), (3600, 1500));
        assert!(to.metadata().unwrap().len() <= MAX_BYTES);
        // Another kind of picture is copied as it is.
        let other = from.with_extension("bmp");
        image::GrayImage::new(40, 30).save(&other).unwrap();
        assert!(!shrink(&other, &to).unwrap());
        assert_eq!(image::image_dimensions(&to).unwrap(), (40, 30));
        image::GrayImage::new(40, 30).save(&from).unwrap();
        assert!(shrink(&from, &to).unwrap());
        let good = std::fs::read(&from).unwrap();
        for end in 0..good.len() {
            std::fs::write(&from, &good[..end]).unwrap();
            let _ = shrink(&from, &to);
            let mut bytes = good.clone();
            bytes[end] ^= 0xFF;
            std::fs::write(&from, bytes).unwrap();
            let _ = shrink(&from, &to);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
