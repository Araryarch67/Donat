//! File-type helpers shared by the downloader, gallery and stats.

use std::path::{Path, PathBuf};

pub const VIDEO: &[&str] = &["mp4", "mkv", "webm", "mov", "m4v", "avi", "flv", "ts", "3gp"];
pub const AUDIO: &[&str] = &["mp3", "m4a", "aac", "ogg", "opus", "wav", "flac", "weba"];
pub const IMAGE: &[&str] = &["jpg", "jpeg", "jfif", "png", "webp", "gif", "bmp", "avif", "heic", "heif", "jxl", "tif", "tiff"];

pub fn ext_of(p: &Path) -> String {
    p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase()
}

/// "video" | "audio" | "image" | "pdf" | "file"
pub fn media_kind(p: &Path) -> &'static str {
    let e = ext_of(p);
    if VIDEO.contains(&e.as_str()) {
        "video"
    } else if AUDIO.contains(&e.as_str()) {
        "audio"
    } else if IMAGE.contains(&e.as_str()) {
        "image"
    } else if e == "pdf" {
        "pdf"
    } else {
        "file"
    }
}

/// Moves `p` into `lib/Edited` unless it is already inside `lib`, so tool output shows in the Gallery.
/// Returns where the file ends up; on any error the file stays put.
pub fn into_library(p: PathBuf, lib: &Path) -> PathBuf {
    let canon = |x: &Path| std::fs::canonicalize(x).unwrap_or_else(|_| x.to_path_buf());
    if canon(&p).starts_with(canon(lib)) {
        return p;
    }
    let dir = lib.join("Edited");
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let Some(to) = crate::download::target_path(&dir, stem, &ext_of(&p), "rename") else { return p };
    let moved = std::fs::create_dir_all(&dir).is_ok() && (std::fs::rename(&p, &to).is_ok() || (std::fs::copy(&p, &to).is_ok() && std::fs::remove_file(&p).is_ok()));
    if !moved {
        return p;
    }
    // Drops the now-empty folder pdf_to_images made; a folder that still has files is left alone.
    if let Some(parent) = p.parent() {
        let _ = std::fs::remove_dir(parent);
    }
    to
}

#[cfg(test)]
mod library_tests {
    use super::*;

    #[test]
    fn outside_files_move_into_edited() {
        let root = std::env::temp_dir().join(format!("donat-lib-{}", crate::util::random_alnum(6)));
        let (lib, out) = (root.join("lib"), root.join("elsewhere"));
        std::fs::create_dir_all(&lib).unwrap();
        std::fs::create_dir_all(&out).unwrap();
        let inside = lib.join("a.png");
        std::fs::write(&inside, b"1").unwrap();
        assert_eq!(into_library(inside.clone(), &lib), inside);
        let outside = out.join("b.png");
        std::fs::write(&outside, b"2").unwrap();
        std::fs::write(out.join("keep.txt"), b"x").unwrap();
        let moved = into_library(outside.clone(), &lib);
        assert_eq!(moved, lib.join("Edited").join("b.png"));
        assert!(!outside.exists() && moved.exists() && out.exists());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
