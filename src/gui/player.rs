//! Inline video player for the Profiles post popup: ffmpeg decodes frames to raw RGBA,
//! ffplay (no window) plays the sound. Pause and seek restart both at the new position.
// shortcut: audio and picture run as two processes, so they can drift by a few hundred ms; mix audio in-app (cpal) if that bothers anyone.

use super::Task;
use crate::model::{MediaInfo, MediaItem};
use eframe::egui::{self, ColorImage, TextureHandle};
use std::io::{BufRead, Read};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

const FPS: f32 = 30.0;

#[derive(Clone)]
struct Source {
    url: String,
    headers: String,
}

#[derive(Default)]
struct Shared {
    frame: Mutex<Option<Vec<u8>>>,
    frames: AtomicU64,
    ended: AtomicBool,
    duration: Mutex<Option<f32>>,
}

#[derive(Default)]
pub struct Player {
    src: Option<Source>,
    resolving: Option<Task<Result<Source, String>>>,
    procs: Vec<Child>,
    shared: Arc<Shared>,
    size: [usize; 2],
    start: f32,
    pub playing: bool,
    pub muted: bool,
    /// Started once for this post; a pause by the user is not undone by autoplay.
    pub autoplayed: bool,
    tex: Option<TextureHandle>,
    seen: u64,
    pub error: Option<String>,
}

fn ffmpeg_ok() -> bool {
    static OK: OnceLock<bool> = OnceLock::new();
    *OK.get_or_init(crate::download::ffmpeg_available)
}

fn ffplay() -> String {
    let f = crate::download::ffmpeg();
    match f.rfind("ffmpeg") {
        Some(i) => format!("{}ffplay{}", &f[..i], &f[i + 6..]),
        None => "ffplay".into(),
    }
}

fn hidden(cmd: &mut Command) -> &mut Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// The first video download of a post (skips audio and photo items).
pub fn video_item(m: &MediaInfo) -> Option<&MediaItem> {
    m.downloads.iter().find(|d| {
        let k = d.kind.to_ascii_lowercase();
        let ext = d.ext.as_deref().unwrap_or("").to_ascii_lowercase();
        let other = crate::files::AUDIO.contains(&ext.as_str()) || crate::files::IMAGE.contains(&ext.as_str());
        !other && !["mp3", "m4a", "audio", "photo", "image", "jpg", "png"].iter().any(|w| k.contains(w))
    })
}

/// "Duration: 00:01:02.50," from ffmpeg's banner.
fn parse_duration(line: &str) -> Option<f32> {
    let t = line.split("Duration: ").nth(1)?.split(',').next()?;
    let mut s = 0.0;
    for p in t.split(':') {
        s = s * 60.0 + p.trim().parse::<f32>().ok()?;
    }
    Some(s)
}

impl Player {
    pub fn stop(&mut self) {
        for mut c in self.procs.drain(..) {
            let _ = c.kill();
            let _ = c.wait();
        }
        self.playing = false;
    }

    /// Forget the current post.
    pub fn reset(&mut self) {
        self.stop();
        *self = Self::default();
    }

    pub fn position(&self) -> f32 {
        self.start + self.shared.frames.load(Ordering::Relaxed) as f32 / FPS
    }

    pub fn duration(&self) -> Option<f32> {
        *self.shared.duration.lock().unwrap()
    }

    pub fn busy(&self) -> bool {
        self.resolving.is_some() || (self.playing && self.shared.frames.load(Ordering::Relaxed) == 0)
    }

    /// Play or pause. `portrait` picks the frame box from the thumbnail's shape.
    pub fn toggle(&mut self, ctx: &egui::Context, info: &MediaInfo, portrait: bool) {
        if self.playing {
            self.start = self.position();
            self.stop();
            return;
        }
        let Some(item) = video_item(info).cloned() else {
            self.error = Some("No playable video in this post".into());
            return;
        };
        self.size = if portrait { [540, 960] } else { [960, 540] };
        if self.src.is_some() {
            self.launch(ctx);
            return;
        }
        let source_url = info.source_url.clone();
        let external = !ffmpeg_ok();
        self.error = None;
        self.resolving = Some(Task::spawn(ctx, move || {
            let url = crate::scrapers::resolve(&item.url, &|| false, &|_| {}).map_err(|e| format!("{e:#}"))?;
            if external {
                // No ffmpeg (e.g. phones): hand the video to the system player or browser.
                open::that(&url).map_err(|e| e.to_string())?;
                return Err(String::new());
            }
            let mut h = crate::download::download_headers(&item, &url, &source_url);
            let jar = crate::cookies::header_for_url(&url);
            if !jar.is_empty() && !h.iter().any(|(k, _)| k.eq_ignore_ascii_case("cookie")) {
                h.push(("Cookie".into(), jar));
            }
            let headers = h.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("range")).map(|(k, v)| format!("{k}: {v}\r\n")).collect();
            Ok(Source { url, headers })
        }));
    }

    pub fn seek(&mut self, ctx: &egui::Context, t: f32) {
        let was = self.playing;
        self.stop();
        self.start = t.max(0.0);
        if was && self.src.is_some() {
            self.launch(ctx);
        }
    }

    pub fn set_muted(&mut self, ctx: &egui::Context, muted: bool) {
        self.muted = muted;
        if self.playing {
            let t = self.position();
            self.seek(ctx, t);
        }
    }

    fn launch(&mut self, ctx: &egui::Context) {
        let Some(src) = self.src.clone() else { return };
        let [w, h] = self.size;
        let ss = format!("{:.2}", self.start);
        let vf = format!("scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2,fps={FPS}");
        let mut cmd = Command::new(crate::download::ffmpeg());
        cmd.args(["-hide_banner", "-nostats", "-loglevel", "info", "-re", "-ss", &ss, "-headers", &src.headers, "-i", &src.url, "-an", "-vf", &vf, "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
        let mut video = match hidden(&mut cmd).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn() {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(format!("ffmpeg: {e}"));
                return;
            }
        };
        let shared = Arc::new(Shared::default());
        *shared.duration.lock().unwrap() = self.duration();
        let (mut out, err) = (video.stdout.take().unwrap(), video.stderr.take().unwrap());
        let (s, c) = (shared.clone(), ctx.clone());
        std::thread::spawn(move || {
            let mut buf = vec![0u8; w * h * 4];
            while out.read_exact(&mut buf).is_ok() {
                *s.frame.lock().unwrap() = Some(buf.clone());
                s.frames.fetch_add(1, Ordering::Relaxed);
                c.request_repaint();
            }
            s.ended.store(true, Ordering::Relaxed);
            c.request_repaint();
        });
        let s = shared.clone();
        std::thread::spawn(move || {
            for line in std::io::BufReader::new(err).lines().map_while(Result::ok) {
                if let Some(d) = parse_duration(&line) {
                    s.duration.lock().unwrap().get_or_insert(d);
                }
            }
        });
        self.procs.push(video);
        if !self.muted {
            let mut a = Command::new(ffplay());
            a.args(["-nodisp", "-autoexit", "-loglevel", "quiet", "-ss", &ss, "-headers", &src.headers, "-i", &src.url]);
            if let Ok(c) = hidden(&mut a).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                self.procs.push(c);
            }
        }
        self.shared = shared;
        self.seen = 0;
        self.playing = true;
    }

    /// Call every frame: finishes link lookups and uploads the newest frame.
    pub fn update(&mut self, ctx: &egui::Context) -> Option<&TextureHandle> {
        if let Some(t) = &self.resolving {
            if let Some(r) = t.take() {
                self.resolving = None;
                match r {
                    Ok(s) => {
                        self.src = Some(s);
                        self.launch(ctx);
                    }
                    Err(e) if e.is_empty() => {}
                    Err(e) => self.error = Some(e),
                }
            }
        }
        let n = self.shared.frames.load(Ordering::Relaxed);
        if n != self.seen {
            self.seen = n;
            if let Some(buf) = self.shared.frame.lock().unwrap().take() {
                let img = ColorImage::from_rgba_unmultiplied(self.size, &buf);
                match &mut self.tex {
                    Some(t) if t.resolution().map(|v| v as usize) == self.size => t.set(img, Default::default()),
                    _ => self.tex = Some(ctx.load_texture("post_player", img, Default::default())),
                }
            }
        }
        if self.playing && self.shared.ended.load(Ordering::Relaxed) {
            let got = self.shared.frames.load(Ordering::Relaxed);
            self.stop();
            self.start = 0.0;
            if got == 0 {
                self.error = Some("Could not play this video".into());
            } else {
                self.launch(ctx); // loop, like a feed
            }
        }
        self.tex.as_ref()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duration_and_video_pick() {
        assert_eq!(parse_duration("  Duration: 00:01:02.50, start: 0.0"), Some(62.5));
        assert_eq!(parse_duration("Stream #0:0"), None);
        let m = MediaInfo { downloads: vec![MediaItem::new("MP3", "a"), MediaItem::new("720p", "v")], ..Default::default() };
        assert_eq!(video_item(&m).map(|d| d.url.as_str()), Some("v"));
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// cargo test --lib live_tiktok_plays -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_tiktok_plays() {
        let info = crate::scrapers::scrape("https://www.tiktok.com/@tiktok/video/7106594312292453675", "").unwrap();
        for d in &info.downloads {
            eprintln!("item {} {:?} {}", d.kind, d.ext, &d.url[..d.url.len().min(60)]);
        }
        let ctx = egui::Context::default();
        let mut p = Player::default();
        p.muted = true;
        p.toggle(&ctx, &info, true);
        let t = std::time::Instant::now();
        while t.elapsed().as_secs() < 15 && p.shared.frames.load(Ordering::Relaxed) < 30 {
            p.update(&ctx);
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        eprintln!("frames {} err {:?} dur {:?} playing {}", p.shared.frames.load(Ordering::Relaxed), p.error, p.duration(), p.playing);
        assert!(p.shared.frames.load(Ordering::Relaxed) >= 30);
    }
}
