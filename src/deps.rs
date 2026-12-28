//! Helpers Donat can fetch after install instead of bundling them: ffmpeg (a static build from
//! github.com/eugeneware/ffmpeg-static, release b6.1.1). Each file is pinned by SHA-256, so a
//! changed or tampered download is refused.

use anyhow::{Result, anyhow, bail};
use sha2::{Digest, Sha256};
use std::io::{Read, Write};
use std::path::PathBuf;

/// Release asset and its SHA-256 for this computer, or None where Donat cannot run one
/// (phones: Android will not execute files an app downloads).
pub fn ffmpeg_asset() -> Option<(&'static str, &'static str)> {
    let a = match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => ("ffmpeg-win32-x64.gz", "8883a3dffbd0a16cf4ef95206ea05283f78908dbfb118f73c83f4951dcc06d77"),
        ("linux", "x86_64") => ("ffmpeg-linux-x64.gz", "bfe8a8fc511530457b528c48d77b5737527b504a3797a9bc4866aeca69c2dffa"),
        ("linux", "aarch64") => ("ffmpeg-linux-arm64.gz", "754a678672298bc68156adff58aa7385a592c2b30b1d0ae8750c45c915c4bac0"),
        ("macos", "aarch64") => ("ffmpeg-darwin-arm64.gz", "8923876afa8db5585022d7860ec7e589af192f441c56793971276d450ed3bbfa"),
        ("macos", "x86_64") => ("ffmpeg-darwin-x64.gz", "929b375c1182d956c51f7ac25e0b2b0411fb01f6f407aa15c9758efeb4242106"),
        _ => return None,
    };
    Some(a)
}

/// Download size in MB, for the button label.
pub const FFMPEG_MB: u32 = 30;

/// Where Donat keeps its own ffmpeg.
pub fn ffmpeg_path() -> PathBuf {
    crate::store::data_dir().join("bin").join(if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" })
}

/// Fetches a whole file into memory, reporting progress 0..0.9 against `expect_mb` when the
/// server sends no length.
pub(crate) fn fetch(what: &str, url: &str, expect_mb: u32, progress: &dyn Fn(f32)) -> Result<Vec<u8>> {
    let mut res = crate::http::download_client()?.get(url).send().map_err(|e| anyhow!("{what} download failed: {e}"))?;
    if !res.status().is_success() {
        bail!("{what} download failed: HTTP {}", res.status());
    }
    let total = res.content_length().unwrap_or(expect_mb as u64 * 1_000_000);
    let (mut data, mut buf) = (Vec::with_capacity(total as usize), vec![0u8; 1 << 16]);
    loop {
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress(data.len() as f32 / total as f32 * 0.9);
    }
    Ok(data)
}

/// Writes an executable atomically: a cut install never leaves a broken program in place.
fn place(path: &std::path::Path, mut src: impl Read) -> Result<()> {
    std::fs::create_dir_all(path.parent().unwrap())?;
    let part = path.with_extension("part");
    let mut out = std::fs::File::create(&part)?;
    std::io::copy(&mut src, &mut out)?;
    out.flush()?;
    drop(out);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&part, std::fs::Permissions::from_mode(0o755))?;
    }
    std::fs::rename(&part, path)?;
    Ok(())
}

/// Downloads, checks and unpacks ffmpeg, reporting progress 0..1.
pub fn install_ffmpeg(progress: &dyn Fn(f32)) -> Result<PathBuf> {
    let (name, sha) = ffmpeg_asset().ok_or_else(|| anyhow!("No ffmpeg build is available for this device."))?;
    let gz = fetch("ffmpeg", &format!("https://github.com/eugeneware/ffmpeg-static/releases/download/b6.1.1/{name}"), FFMPEG_MB, progress)?;
    if hex::encode(Sha256::digest(&gz)) != sha {
        bail!("The ffmpeg download did not match its checksum, so it was not installed.");
    }
    let path = ffmpeg_path();
    place(&path, flate2::read::GzDecoder::new(&gz[..]))?;
    progress(1.0);
    crate::download::ffmpeg_recheck();
    if !crate::download::ffmpeg_available() {
        bail!("ffmpeg was installed but does not run on this computer.");
    }
    Ok(path)
}

/// yt-dlp's single-file build for this computer. Always the latest release: YouTube changes
/// often and old versions stop working.
pub fn ytdlp_asset() -> Option<&'static str> {
    Some(match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "yt-dlp.exe",
        ("linux", "x86_64") => "yt-dlp_linux",
        ("linux", "aarch64") => "yt-dlp_linux_aarch64",
        ("macos", _) => "yt-dlp_macos",
        _ => return None,
    })
}

pub const YTDLP_MB: u32 = 40;

pub fn ytdlp_path() -> PathBuf {
    crate::store::data_dir().join("bin").join(if cfg!(windows) { "yt-dlp.exe" } else { "yt-dlp" })
}

pub fn ytdlp_installed() -> bool {
    ytdlp_path().exists()
}

/// Downloads yt-dlp and checks it against the SHA2-256SUMS file of the same release.
pub fn install_ytdlp(progress: &dyn Fn(f32)) -> Result<PathBuf> {
    let name = ytdlp_asset().ok_or_else(|| anyhow!("No yt-dlp build is available for this device."))?;
    let base = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
    let sums = String::from_utf8(fetch("yt-dlp checksums", &format!("{base}/SHA2-256SUMS"), 1, &|_| {})?)?;
    let want = sums.lines().find_map(|l| l.split_once("  ").filter(|(_, n)| n.trim() == name).map(|(h, _)| h.trim().to_lowercase())).ok_or_else(|| anyhow!("yt-dlp's checksum list has no entry for {name}."))?;
    let bin = fetch("yt-dlp", &format!("{base}/{name}"), YTDLP_MB, progress)?;
    if hex::encode(Sha256::digest(&bin)) != want {
        bail!("The yt-dlp download did not match its checksum, so it was not installed.");
    }
    let path = ytdlp_path();
    place(&path, &bin[..])?;
    progress(1.0);
    Ok(path)
}
