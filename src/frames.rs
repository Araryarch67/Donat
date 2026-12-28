//! Video to photos: lists a video's frames as small previews, then reads chosen frames again at
//! full resolution. Both go through ffmpeg.

use anyhow::{Result, anyhow, bail};
use std::io::{BufRead, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::download::{ffmpeg, ffmpeg_available};

/// Most previews made in one go (about 150 MB on disk).
pub const MAX_FRAMES: usize = 3000;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoInfo {
    pub secs: f64,
    pub fps: f64,
}

#[derive(Clone, Debug)]
pub struct Frame {
    /// Position in the video, in seconds.
    pub at: f64,
    pub preview: PathBuf,
}

fn command() -> Result<Command> {
    if !ffmpeg_available() {
        bail!(if cfg!(target_os = "ios") { "Reading video frames needs ffmpeg, which is not available on iOS." } else { "Reading video frames needs ffmpeg. Install it from Settings › Diagnostics." });
    }
    let mut c = Command::new(ffmpeg());
    c.args(["-hide_banner", "-nostdin", "-nostats"]).stdin(Stdio::null());
    Ok(c)
}

fn parse_info(s: &str) -> Option<VideoInfo> {
    let video = s.lines().find(|l| l.contains("Stream #") && l.contains(": Video: ") && !l.contains("(attached pic)"))?;
    let fps = video.split(',').find_map(|t| t.trim().strip_suffix(" fps")?.parse().ok()).unwrap_or(30.0);
    let d = s.lines().find_map(|l| l.trim_start().strip_prefix("Duration: "))?.split(',').next()?;
    let secs = d.split(':').try_fold(0.0f64, |acc, p| p.trim().parse::<f64>().map(|v| acc * 60.0 + v)).ok()?;
    Some(VideoInfo { secs, fps })
}

pub fn probe(video: &Path) -> Result<VideoInfo> {
    let o = command()?.arg("-i").arg(video).output()?;
    parse_info(&String::from_utf8_lossy(&o.stderr)).ok_or_else(|| anyhow!("This file has no video that ffmpeg can read."))
}

/// Saves previews of the frames between `from` and `to` seconds into `dir`: the first frame of
/// every `every` seconds, or all of them when `every` is 0. `found` gets each one as it is ready.
pub fn list(video: &Path, every: f64, from: f64, to: f64, dir: &Path, cancel: &AtomicBool, found: &dyn Fn(Frame)) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let pick = if every > 0.0 { format!("select='isnan(prev_selected_t)+gt(floor((t+0.0005)/{every})\\,floor((prev_selected_t+0.0005)/{every}))',") } else { String::new() };
    // showinfo prints each frame's time. setpts then renumbers them at a constant rate, so no
    // ffmpeg version repeats or drops any when writing the files.
    let filter = format!("{pick}scale=w='min(640,iw)':h='min(640,ih)':force_original_aspect_ratio=decrease,showinfo,setpts=N/(25*TB),format=yuvj420p");
    let mut child = command()?
        .args(["-loglevel", "info", "-ss", &format!("{from:.3}"), "-t", &format!("{:.3}", (to - from).max(0.001)), "-i"])
        .arg(video)
        .args(["-an", "-sn", "-dn", "-vf", &filter, "-r", "25", "-frames:v", &MAX_FRAMES.to_string(), "-q:v", "3", "-f", "image2", "-atomic_writing", "1"])
        .arg(dir.join("%06d.jpg"))
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()?;
    let (mut times, mut sent, mut last) = (vec![], 0, String::new());
    let send = |times: &[f64], sent: &mut usize| {
        // Files are renamed into place once complete, so an existing one is safe to show.
        while let Some(&t) = times.get(*sent) {
            let preview = dir.join(format!("{:06}.jpg", *sent + 1));
            if !preview.exists() {
                break;
            }
            found(Frame { at: from + t, preview });
            *sent += 1;
        }
    };
    let mut lines = std::io::BufReader::new(child.stderr.take().unwrap());
    let mut raw = vec![];
    while lines.read_until(b'\n', &mut raw)? > 0 {
        let line = String::from_utf8_lossy(&raw).trim().to_string();
        raw.clear();
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return Ok(());
        }
        if let Some(t) = line.split("pts_time:").nth(1).and_then(|t| t.split_whitespace().next()?.parse().ok()) {
            times.push(t);
            send(&times, &mut sent);
        } else if !line.is_empty() && !line.contains("showinfo") {
            last = line;
        }
    }
    let ok = child.wait()?.success();
    send(&times, &mut sent);
    if sent == 0 {
        bail!(if ok { "No frames in that part of the video.".to_string() } else { format!("ffmpeg: {last}") });
    }
    Ok(())
}

/// The frame shown at `at` seconds, at the video's own resolution.
pub fn full(video: &Path, at: f64) -> Result<image::RgbImage> {
    // ffmpeg may land on the keyframe after the time it is given, so start well before it and
    // choose the frame by its own time, allowing for rounding.
    let start = (at - 2.0).max(0.0);
    let pick = format!("select='gte(t,{:.4})'", at - start - 0.0015);
    let mut child = command()?
        .args(["-loglevel", "error", "-ss", &format!("{start:.4}"), "-i"])
        .arg(video)
        .args(["-an", "-sn", "-dn", "-vf", &pick, "-frames:v", "1", "-pix_fmt", "rgb24", "-c:v", "png", "-f", "image2pipe", "-"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut png = vec![];
    child.stdout.take().unwrap().read_to_end(&mut png)?;
    child.wait()?;
    if png.is_empty() {
        bail!("Could not read the frame at {}.", stamp(at));
    }
    Ok(image::load_from_memory(&png)?.to_rgb8())
}

/// 83.25 -> "1:23.25"
pub fn stamp(at: f64) -> String {
    let c = (at * 100.0).round() as u64;
    let (s, c) = (c / 100, c % 100);
    if s >= 3600 { format!("{}:{:02}:{:02}.{c:02}", s / 3600, s / 60 % 60, s % 60) } else { format!("{}:{:02}.{c:02}", s / 60, s % 60) }
}

/// File name for the photo of one frame: "clip 0-01-23.250".
pub fn file_stem(video: &Path, at: f64) -> String {
    let ms = (at * 1000.0).round() as u64;
    let s = ms / 1000;
    format!("{} {}-{:02}-{:02}.{:03}", video.file_stem().and_then(|s| s.to_str()).unwrap_or("video"), s / 3600, s / 60 % 60, s % 60, ms % 1000)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[test]
    fn reads_probe_and_names_frames() {
        let s = "  Duration: 00:01:02.50, start: 0.0, bitrate: 10 kb/s\n  Stream #0:0: Video: h264 (High), yuv420p, 1080x1920, 5 kb/s, 29.97 fps, 30 tbr\n";
        assert_eq!(parse_info(s), Some(VideoInfo { secs: 62.5, fps: 29.97 }));
        assert_eq!(parse_info("  Duration: 00:01:02.50\n  Stream #0:0: Audio: mp3"), None);
        assert_eq!((stamp(83.25), stamp(3725.5)), ("1:23.25".to_string(), "1:02:05.50".to_string()));
        assert_eq!(file_stem(Path::new("/x/clip.mp4"), 83.25), "clip 0-01-23.250");
    }

    /// The full-size frame must be the very frame whose preview was picked, also after a seek
    /// and between keyframes.
    #[test]
    fn full_frame_matches_its_preview() {
        if !ffmpeg_available() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("donat-frames-{}", crate::util::random_alnum(6)));
        std::fs::create_dir_all(&dir).unwrap();
        // Neighbouring frames differ a lot in brightness, so mixing them up shows.
        let video = dir.join("v.mp4");
        let ok = Command::new(ffmpeg())
            .args(["-loglevel", "error", "-f", "lavfi", "-i", "color=black:s=320x180:r=30000/1001:d=3,geq=lum='16+mod(37*N,200)':cb=128:cr=128", "-c:v", "mpeg4", "-q:v", "2", "-g", "40", "-bf", "2"])
            .arg(&video)
            .status()
            .unwrap();
        assert!(ok.success());
        let light = |i: image::RgbImage| i.pixels().map(|p| p.0[0] as f64).sum::<f64>() / (i.width() * i.height()) as f64;
        for (every, from, to, want) in [(0.0, 0.0, 3.0, 90), (0.5, 0.0, 3.0, 6), (0.0, 1.5, 2.0, 15)] {
            let got = RefCell::new(vec![]);
            let out = dir.join(format!("p{every}{from}"));
            list(&video, every, from, to, &out, &AtomicBool::new(false), &|f| got.borrow_mut().push(f)).unwrap();
            let got = got.into_inner();
            assert!(got.len().abs_diff(want) <= 1, "{} frames, wanted {want}", got.len());
            for f in got.iter().step_by(got.len().div_ceil(12)) {
                let (a, b) = (light(image::open(&f.preview).unwrap().to_rgb8()), light(full(&video, f.at).unwrap()));
                assert!((a - b).abs() < 8.0, "at {}: preview {a}, full {b}", f.at);
            }
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
