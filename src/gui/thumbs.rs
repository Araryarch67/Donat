//! Thumbnail loader: remote URLs (with CDN-appropriate Referer/cookies) and local files,
//! decoded on worker threads, downscaled, cached on disk and uploaded as textures.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

enum Slot {
    Loading,
    Ready(TextureHandle),
    Failed,
}

type Queue = Arc<(Mutex<VecDeque<String>>, Condvar)>;

pub struct Thumbs {
    map: HashMap<String, Slot>,
    queue: Queue,
    rx: Receiver<(String, Option<ColorImage>)>,
}

const MAX_SIDE: u32 = 480;

fn cache_dir() -> std::path::PathBuf {
    crate::store::data_dir().join("cache").join("thumbs")
}

fn cache_file(key: &str) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    cache_dir().join(format!("{}.jpg", hex::encode(&Sha256::digest(key.as_bytes())[..12])))
}

fn fetch_bytes(src: &str) -> Option<Vec<u8>> {
    if !src.starts_with("http") {
        let p = std::path::Path::new(src);
        if crate::files::media_kind(p) == "video" {
            return video_frame(p);
        }
        return std::fs::read(p).ok();
    }
    let item = crate::model::MediaItem::new("thumb", src);
    let headers = crate::download::download_headers(&item, src, "");
    let mut r = crate::http::get(src).name("Thumbnail");
    for (k, v) in &headers {
        if !k.eq_ignore_ascii_case("range") {
            r = r.header(k, v.clone());
        }
    }
    let resp = r.send().ok()?;
    (resp.status < 400).then_some(resp.body)
}

/// First frame of a local video via ffmpeg (Gallery), if ffmpeg exists.
fn video_frame(p: &std::path::Path) -> Option<Vec<u8>> {
    let o = std::process::Command::new(crate::download::ffmpeg())
        .args(["-hide_banner", "-loglevel", "error", "-ss", "1", "-i"])
        .arg(p)
        .args(["-frames:v", "1", "-vf", "scale=360:-2", "-f", "image2pipe", "-vcodec", "mjpeg", "-"])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    (o.status.success() && !o.stdout.is_empty()).then_some(o.stdout)
}

fn load(src: &str) -> Option<ColorImage> {
    let cached = cache_file(src);
    let bytes = match std::fs::read(&cached) {
        Ok(b) => b,
        Err(_) => {
            // "full:<url>" asks for a large copy (photo carousel) instead of a grid thumbnail.
            let (url, max) = src.strip_prefix("full:").map_or((src, MAX_SIDE), |u| (u, 1440));
            let raw = fetch_bytes(url)?;
            let img = match image::load_from_memory(&raw) {
                Ok(i) => i,
                // Local AVIF/HEIC/JPEG XL files: decode through the editors' fallback.
                Err(_) if !url.starts_with("http") => crate::imaging::open_any(std::path::Path::new(url)).ok()?,
                Err(_) => return None,
            };
            let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
            let jpg = crate::pdf::encode_jpeg(&img, 85).ok()?;
            let _ = std::fs::create_dir_all(cache_dir());
            let _ = std::fs::write(&cached, &jpg);
            jpg
        }
    };
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

impl Thumbs {
    pub fn new(ctx: &egui::Context) -> Self {
        let queue: Queue = Arc::new((Mutex::new(VecDeque::new()), Condvar::new()));
        let (tx, rx): (Sender<(String, Option<ColorImage>)>, _) = channel();
        for _ in 0..6 {
            let (q, tx, ctx) = (queue.clone(), tx.clone(), ctx.clone());
            std::thread::spawn(move || {
                loop {
                    let src = {
                        let (m, cv) = &*q;
                        let mut g = m.lock().unwrap();
                        while g.is_empty() {
                            g = cv.wait(g).unwrap();
                        }
                        // Newest requests first: what is on screen now matters most.
                        g.pop_back().unwrap()
                    };
                    let img = load(&src);
                    if tx.send((src, img)).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            });
        }
        Thumbs { map: HashMap::new(), queue, rx }
    }

    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((src, img)) = self.rx.try_recv() {
            let slot = match img {
                Some(i) => Slot::Ready(ctx.load_texture(&src, i, TextureOptions::LINEAR)),
                None => Slot::Failed,
            };
            self.map.insert(src, slot);
        }
    }

    /// Texture when ready; queues the load on first request.
    pub fn get(&mut self, src: &str) -> Option<TextureHandle> {
        if src.is_empty() {
            return None;
        }
        match self.map.get(src) {
            Some(Slot::Ready(t)) => Some(t.clone()),
            Some(_) => None,
            None => {
                self.map.insert(src.to_string(), Slot::Loading);
                let (m, cv) = &*self.queue;
                let mut q = m.lock().unwrap();
                q.push_back(src.to_string());
                // Bound the backlog when scrolling fast through long feeds.
                if q.len() > 200 {
                    if let Some(old) = q.pop_front() {
                        drop(q);
                        self.map.remove(&old);
                    }
                }
                cv.notify_one();
                None
            }
        }
    }

    pub fn failed(&self, src: &str) -> bool {
        matches!(self.map.get(src), Some(Slot::Failed))
    }
}

/// Draws `tex` cropped to fill `rect` (object-fit: cover).
pub fn paint_cover(ui: &egui::Ui, tex: &TextureHandle, rect: egui::Rect, radius: u8) {
    let [tw, th] = tex.resolution();
    let (ta, ra) = (tw as f32 / th.max(1) as f32, rect.width() / rect.height().max(1.0));
    let uv = if ta > ra {
        let w = ra / ta;
        egui::Rect::from_min_max(egui::pos2((1.0 - w) / 2.0, 0.0), egui::pos2((1.0 + w) / 2.0, 1.0))
    } else {
        let h = ta / ra;
        egui::Rect::from_min_max(egui::pos2(0.0, (1.0 - h) / 2.0), egui::pos2(1.0, (1.0 + h) / 2.0))
    };
    egui::Image::new(egui::load::SizedTexture::new(tex.id(), rect.size())).uv(uv).corner_radius(radius).paint_at(ui, rect);
}
