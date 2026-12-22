//! Thumbnail loader: remote URLs (with CDN-appropriate Referer/cookies) and local files,
//! decoded on worker threads, downscaled, cached on disk and uploaded as textures.

use eframe::egui::{self, ColorImage, TextureHandle, TextureOptions};
use std::collections::{HashMap, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

enum Slot {
    Loading,
    /// Texture and the frame it was last drawn in.
    Ready(TextureHandle, u64),
    Failed,
}

type Queue = Arc<(Mutex<VecDeque<String>>, Condvar)>;

pub struct Thumbs {
    map: HashMap<String, Slot>,
    queue: Queue,
    rx: Receiver<(String, Option<ColorImage>)>,
    frame: u64,
}

const MAX_SIDE: u32 = 480;
/// Texture memory kept before the ones unseen for longest are dropped (they reload from disk).
const BUDGET: usize = 256 << 20;

fn cache_dir() -> std::path::PathBuf {
    crate::store::data_dir().join("cache").join("thumbs")
}

fn cache_file(key: &str) -> std::path::PathBuf {
    use sha2::{Digest, Sha256};
    cache_dir().join(format!("{}.jpg", hex::encode(&Sha256::digest(key.as_bytes())[..12])))
}

fn fetch_bytes(src: &str) -> Option<Vec<u8>> {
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

fn open_local(p: &std::path::Path, max: u32) -> Option<image::DynamicImage> {
    let video = crate::files::media_kind(p) == "video";
    #[cfg(target_os = "android")]
    if let Some(i) = crate::android::decode(&p.to_string_lossy(), video, max) {
        return Some(i.into());
    }
    let img = if video { image::load_from_memory(&video_frame(p)?).ok()? } else { crate::imaging::open_any(p).ok()? };
    Some(fit(img, max))
}

fn fit(img: image::DynamicImage, max: u32) -> image::DynamicImage {
    if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img }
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

/// "full:<source>" asks for a large copy (viewer) instead of a grid thumbnail.
fn load(src: &str) -> Option<ColorImage> {
    let (url, full) = src.strip_prefix("full:").map_or((src, false), |u| (u, true));
    let path = (!url.starts_with("http")).then(|| std::path::Path::new(url));
    let img = match path {
        // Large copies of local files are not cached: that would keep a second copy of every photo.
        Some(p) if full => open_local(p, 2048)?,
        _ => {
            // A local file can change under the same name, so its date is part of the key.
            let stamp = path.and_then(|p| p.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok());
            let cached = cache_file(&stamp.map_or(src.to_string(), |t| format!("{src}|{}", t.as_millis())));
            match std::fs::read(&cached).ok().and_then(|b| image::load_from_memory(&b).ok()) {
                Some(i) => i,
                None => {
                    let i = match path {
                        Some(p) => open_local(p, MAX_SIDE)?,
                        None => fit(image::load_from_memory(&fetch_bytes(url)?).ok()?, if full { 1440 } else { MAX_SIDE }),
                    };
                    let _ = std::fs::create_dir_all(cache_dir());
                    let _ = std::fs::write(&cached, crate::pdf::encode_jpeg(&i, 85).ok()?);
                    i
                }
            }
        }
    };
    let img = img.to_rgba8();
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
        Thumbs { map: HashMap::new(), queue, rx, frame: 0 }
    }

    pub fn pump(&mut self, ctx: &egui::Context) {
        while let Ok((src, img)) = self.rx.try_recv() {
            let slot = match img {
                Some(i) => Slot::Ready(ctx.load_texture(&src, i, TextureOptions::LINEAR), self.frame),
                None => Slot::Failed,
            };
            self.map.insert(src, slot);
        }
        self.frame += 1;
        self.trim();
    }

    /// Drops the textures unseen for longest once they take more than BUDGET; never one on screen.
    fn trim(&mut self) {
        let bytes = |t: &TextureHandle| t.resolution().iter().map(|&v| v as usize).product::<usize>() * 4;
        let mut seen: Vec<(u64, usize, &String)> = self.map.iter().filter_map(|(k, s)| if let Slot::Ready(t, at) = s { Some((*at, bytes(t), k)) } else { None }).collect();
        let mut total: usize = seen.iter().map(|s| s.1).sum();
        if total <= BUDGET {
            return;
        }
        seen.sort();
        let mut drop = vec![];
        for (at, size, k) in seen {
            if total <= BUDGET * 3 / 4 || at + 2 >= self.frame {
                break;
            }
            total -= size;
            drop.push(k.clone());
        }
        for k in drop {
            self.map.remove(&k);
        }
    }

    /// Texture when ready; queues the load on first request.
    pub fn get(&mut self, src: &str) -> Option<TextureHandle> {
        if src.is_empty() {
            return None;
        }
        match self.map.get_mut(src) {
            Some(Slot::Ready(t, at)) => {
                *at = self.frame;
                Some(t.clone())
            }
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
