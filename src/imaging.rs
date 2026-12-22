//! Image editing core: colour keying, masks, twibbon compositing and on-device AI models
//! (background removal). Models are downloaded on first use into `~/.donat/models`.

use anyhow::{Result, anyhow, bail};
use image::{GrayImage, Luma, RgbaImage};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::Mutex;

/// Work size cap: big photos are scaled down so brushes and previews stay fast.
// shortcut: edits happen at most 2048 px on the long side; keep full size if users need print quality.
pub const MAX_SIDE: u32 = 2048;

/// Still-image types the editors accept. `image` decodes most of them; AVIF, HEIC/HEIF and
/// JPEG XL go through ffmpeg.
pub const IMAGE_EXTS: &[&str] = &[
    "jpg", "jpeg", "jfif", "png", "webp", "avif", "heic", "heif", "jxl", "gif", "bmp", "tif", "tiff", "ico", "tga", "qoi", "pnm", "ppm", "pgm", "pbm", "dds", "exr", "hdr",
];

/// Opens any supported image, trusting the file's contents over its extension.
pub fn open_any(path: &std::path::Path) -> Result<image::DynamicImage> {
    let direct = image::ImageReader::open(path).and_then(|r| r.with_guessed_format()).map_err(anyhow::Error::from).and_then(upright);
    direct.or_else(|e| via_ffmpeg(path).map_err(|f| anyhow!("Could not open {}: {e}. {f}", path.display())))
}

/// Decodes and turns the picture the way its EXIF data says: phone cameras store it sideways.
fn upright<R: std::io::BufRead + std::io::Seek>(r: image::ImageReader<R>) -> Result<image::DynamicImage> {
    use image::ImageDecoder;
    let mut d = r.into_decoder()?;
    let turn = d.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(d)?;
    img.apply_orientation(turn);
    Ok(img)
}

/// Decodes one frame to a temporary PNG with ffmpeg (AVIF, HEIC, JPEG XL and other types `image` lacks).
fn via_ffmpeg(path: &std::path::Path) -> Result<image::DynamicImage> {
    let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let tmp = std::env::temp_dir().join(format!("donat-decode-{}-{nanos}.png", std::process::id()));
    let out = std::process::Command::new(crate::download::ffmpeg())
        .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
        .arg(path)
        .args(["-frames:v", "1"])
        .arg(&tmp)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|_| anyhow!("Install ffmpeg to open this image type."))?;
    let img = image::open(&tmp);
    let _ = std::fs::remove_file(&tmp);
    match img {
        Ok(i) if out.status.success() => Ok(i),
        _ => bail!("ffmpeg could not read it either: {}", String::from_utf8_lossy(&out.stderr).trim()),
    }
}

pub fn load(path: &std::path::Path) -> Result<RgbaImage> {
    let img = open_any(path)?;
    let img = if img.width().max(img.height()) > MAX_SIDE { img.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Lanczos3) } else { img };
    Ok(img.to_rgba8())
}

// ---------------- colour key ----------------

fn dist(a: [u8; 3], b: [u8; 3]) -> f32 {
    // Weighted RGB distance ("redmean"), closer to how eyes judge colour than plain RGB.
    let rm = (a[0] as f32 + b[0] as f32) / 2.0;
    let (dr, dg, db) = (a[0] as f32 - b[0] as f32, a[1] as f32 - b[1] as f32, a[2] as f32 - b[2] as f32);
    (((512.0 + rm) * dr * dr) / 256.0 + 4.0 * dg * dg + ((767.0 - rm) * db * db) / 256.0).sqrt() / 7.65 // 0..100
}

/// Alpha mask that removes pixels near `color`. `tolerance` and `softness` are 0..100.
pub fn key_mask(img: &RgbaImage, color: [u8; 3], tolerance: f32, softness: f32) -> GrayImage {
    let soft = softness.max(0.5);
    let mut out = GrayImage::new(img.width(), img.height());
    // Split over the CPU cores: this runs on every slider move.
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    let chunk = (out.len() / n + 1).max(4096);
    std::thread::scope(|s| {
        for (dst, src) in out.chunks_mut(chunk).zip(img.as_raw().chunks(chunk * 4)) {
            s.spawn(move || {
                for (d, p) in dst.iter_mut().zip(src.chunks_exact(4)) {
                    let t = ((dist([p[0], p[1], p[2]], color) - tolerance) / soft).clamp(0.0, 1.0);
                    *d = (t * t * (3.0 - 2.0 * t) * p[3] as f32) as u8;
                }
            });
        }
    });
    out
}

/// Colours among the given pixels (quantised, averaged back to full precision), most common first.
fn bins(pixels: impl Iterator<Item = [u8; 4]>) -> Vec<[u8; 3]> {
    let mut bins: std::collections::HashMap<(u8, u8, u8), (u32, [u64; 3])> = Default::default();
    for p in pixels.filter(|p| p[3] > 200) {
        let e = bins.entry((p[0] >> 4, p[1] >> 4, p[2] >> 4)).or_default();
        e.0 += 1;
        for i in 0..3 {
            e.1[i] += p[i] as u64;
        }
    }
    let mut v: Vec<_> = bins.into_iter().collect();
    v.sort_by_key(|(k, (n, _))| (std::cmp::Reverse(*n), *k));
    v.into_iter().map(|(_, (n, s))| s.map(|c| (c / n as u64) as u8)).collect()
}

fn dominant(pixels: impl Iterator<Item = [u8; 4]>) -> Option<[u8; 3]> {
    bins(pixels).into_iter().next()
}

/// Background colour guess for keying: the dominant colour along the border.
pub fn auto_border_color(img: &RgbaImage) -> [u8; 3] {
    let (w, h) = img.dimensions();
    let border = (0..w).flat_map(|x| [(x, 0), (x, h - 1)]).chain((0..h).flat_map(|y| [(0, y), (w - 1, y)]));
    dominant(border.map(|(x, y)| img.get_pixel(x, y).0)).unwrap_or([0, 255, 0])
}

/// Twibbon hole guess: the dominant colour in the middle half of the template, where the photo goes.
pub fn auto_hole_color(img: &RgbaImage) -> [u8; 3] {
    let (w, h) = img.dimensions();
    let pts = (h / 4..h * 3 / 4).step_by(2).flat_map(|y| (w / 4..w * 3 / 4).step_by(2).map(move |x| (x, y)));
    dominant(pts.map(|(x, y)| img.get_pixel(x, y).0)).unwrap_or([255, 255, 255])
}

/// Colours that eyes read as the same one.
pub fn similar(a: [u8; 3], b: [u8; 3]) -> bool {
    dist(a, b) < 9.0
}

/// Up to `n` main colours of the image, most common first, without near duplicates.
pub fn palette(img: &RgbaImage, n: usize) -> Vec<[u8; 3]> {
    let step = (img.width().max(img.height()) / 256).max(1) as usize;
    let pts = (0..img.height()).step_by(step).flat_map(|y| (0..img.width()).step_by(step).map(move |x| (x, y)));
    let mut out: Vec<[u8; 3]> = Vec::new();
    for c in bins(pts.map(|(x, y)| img.get_pixel(x, y).0)) {
        if out.len() == n {
            break;
        }
        if !out.iter().any(|o| similar(*o, c)) {
            out.push(c);
        }
    }
    out
}

pub fn has_transparency(img: &RgbaImage) -> bool {
    img.pixels().filter(|p| p.0[3] < 128).count() > (img.width() * img.height() / 100) as usize
}

// ---------------- masks and brushes ----------------

/// Manual brush layer on top of an automatic mask: 0 = keep auto, 1 = erased, 2 = restored.
pub fn apply_overrides(base: &GrayImage, overrides: &[u8], original: &RgbaImage) -> GrayImage {
    GrayImage::from_fn(base.width(), base.height(), |x, y| {
        let i = (y * base.width() + x) as usize;
        Luma([match overrides.get(i) {
            Some(1) => 0,
            Some(2) => original.get_pixel(x, y).0[3],
            _ => base.get_pixel(x, y).0[0],
        }])
    })
}

/// Paints a round brush stroke from `a` to `b` (image pixels) into the override layer.
pub fn brush(overrides: &mut [u8], w: u32, h: u32, a: (f32, f32), b: (f32, f32), radius: f32, value: u8) {
    let steps = (((b.0 - a.0).hypot(b.1 - a.1)) / (radius * 0.3).max(1.0)).ceil().max(1.0) as usize;
    for s in 0..=steps {
        let t = s as f32 / steps as f32;
        let (cx, cy) = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
        let (x0, x1) = ((cx - radius).floor().max(0.0) as u32, (cx + radius).ceil().min(w as f32 - 1.0) as u32);
        let (y0, y1) = ((cy - radius).floor().max(0.0) as u32, (cy + radius).ceil().min(h as f32 - 1.0) as u32);
        for y in y0..=y1 {
            for x in x0..=x1 {
                if (x as f32 - cx).hypot(y as f32 - cy) <= radius {
                    overrides[(y * w + x) as usize] = value;
                }
            }
        }
    }
}

pub fn with_mask(img: &RgbaImage, mask: &GrayImage) -> RgbaImage {
    RgbaImage::from_fn(img.width(), img.height(), |x, y| {
        let mut p = *img.get_pixel(x, y);
        p.0[3] = mask.get_pixel(x, y).0[0];
        p
    })
}

/// Bounding box of the transparent area (the twibbon hole), as (x, y, w, h).
pub fn hole_box(mask: &GrayImage) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in mask.enumerate_pixels() {
        if p.0[0] < 128 {
            (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
        }
    }
    (x0 <= x1).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// Twibbon: photo placed at `offset` (template pixels) scaled by `scale`, template drawn on top.
pub fn compose(template: &RgbaImage, photo: &RgbaImage, offset: (f32, f32), scale: f32) -> RgbaImage {
    let (pw, ph) = (((photo.width() as f32 * scale).round() as u32).max(1), ((photo.height() as f32 * scale).round() as u32).max(1));
    let scaled = image::imageops::resize(photo, pw, ph, image::imageops::FilterType::CatmullRom);
    let mut out = RgbaImage::from_pixel(template.width(), template.height(), image::Rgba([255, 255, 255, 255]));
    image::imageops::overlay(&mut out, &scaled, offset.0.round() as i64, offset.1.round() as i64);
    image::imageops::overlay(&mut out, template, 0, 0);
    out
}

/// Scale and offset so the photo covers the hole, centred.
pub fn fit_cover(photo: (u32, u32), hole: (u32, u32, u32, u32)) -> ((f32, f32), f32) {
    let scale = (hole.2 as f32 / photo.0 as f32).max(hole.3 as f32 / photo.1 as f32);
    let off = (hole.0 as f32 + (hole.2 as f32 - photo.0 as f32 * scale) / 2.0, hole.1 as f32 + (hole.3 as f32 - photo.1 as f32 * scale) / 2.0);
    (off, scale)
}

// ---------------- AI models ----------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Model {
    IsNet,
    Modnet,
    U2Net,
    U2Netp,
    Silueta,
    HumanSeg,
}

pub const MODELS: [Model; 6] = [Model::IsNet, Model::Modnet, Model::U2Netp, Model::U2Net, Model::Silueta, Model::HumanSeg];

impl Model {
    pub fn name(self) -> &'static str {
        match self {
            Model::IsNet => "ISNet",
            Model::Modnet => "MODNet",
            Model::U2Net => "U²-Net",
            Model::U2Netp => "U²-Net Lite",
            Model::Silueta => "Silueta",
            Model::HumanSeg => "U²-Net Human",
        }
    }
    pub fn about(self) -> &'static str {
        match self {
            Model::IsNet => "Best for most photos and products",
            Model::Modnet => "Portraits, keeps hair detail",
            Model::U2Net => "General purpose, classic",
            Model::U2Netp => "Fast and tiny, rougher edges",
            Model::Silueta => "Smaller U²-Net, good balance",
            Model::HumanSeg => "People, full body",
        }
    }
    fn file(self) -> &'static str {
        match self {
            Model::IsNet => "isnet-general-use.onnx",
            Model::Modnet => "modnet.onnx",
            Model::U2Net => "u2net.onnx",
            Model::U2Netp => "u2netp.onnx",
            Model::Silueta => "silueta.onnx",
            Model::HumanSeg => "u2net_human_seg.onnx",
        }
    }
    fn url(self) -> String {
        match self {
            Model::Modnet => "https://huggingface.co/Xenova/modnet/resolve/main/onnx/model.onnx".into(),
            m => format!("https://github.com/danielgatis/rembg/releases/download/v0.0.0/{}", m.file()),
        }
    }
    /// Download size in MB, shown before the first download.
    pub fn size_mb(self) -> u32 {
        match self {
            Model::IsNet => 179,
            Model::Modnet => 26,
            Model::U2Net | Model::HumanSeg => 176,
            Model::U2Netp => 5,
            Model::Silueta => 44,
        }
    }
    pub fn path(self) -> PathBuf {
        crate::store::data_dir().join("models").join(self.file())
    }
    pub fn installed(self) -> bool {
        self.path().exists()
    }
}

/// Fetches a model file once, reporting progress 0..1. Writes to `.part` first so a cut
/// download never looks installed.
pub fn download_model(m: Model, progress: &dyn Fn(f32)) -> Result<PathBuf> {
    let path = m.path();
    if path.exists() {
        return Ok(path);
    }
    std::fs::create_dir_all(path.parent().unwrap())?;
    let mut res = crate::http::download_client()?.get(m.url()).send().map_err(|e| anyhow!("Model download failed: {e}"))?;
    if !res.status().is_success() {
        bail!("Model download failed: HTTP {}", res.status());
    }
    let total = res.content_length().unwrap_or(m.size_mb() as u64 * 1_000_000);
    let part = path.with_extension("part");
    let mut f = std::fs::File::create(&part)?;
    let (mut buf, mut done) = (vec![0u8; 1 << 16], 0u64);
    loop {
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        done += n as u64;
        progress(done as f32 / total as f32);
    }
    drop(f);
    std::fs::rename(&part, &path)?;
    Ok(path)
}

type Plan = std::sync::Arc<tract_onnx::prelude::TypedRunnableModel>;
// The last model and input size used, kept so a second image does not reload it.
static CACHE: Mutex<Option<(Model, u32, u32, Plan)>> = Mutex::new(None);

fn plan(m: Model, w: u32, h: u32) -> Result<Plan> {
    use tract_onnx::prelude::*;
    let mut cache = CACHE.lock().unwrap();
    if let Some((cm, cw, ch, p)) = cache.as_ref() {
        if (*cm, *cw, *ch) == (m, w, h) {
            return Ok(p.clone());
        }
    }
    let p = tract_onnx::onnx()
        .model_for_path(m.path())?
        .with_input_fact(0, f32::fact([1, 3, h as usize, w as usize]).into())?
        .into_optimized()?
        .into_runnable()?;
    *cache = Some((m, w, h, p.clone()));
    Ok(p)
}

/// Runs a background-removal model and returns an alpha mask at the image's size.
pub fn segment(m: Model, img: &RgbaImage) -> Result<GrayImage> {
    use tract_onnx::prelude::*;
    let (w, h) = match m {
        Model::IsNet => (1024, 1024),
        Model::Modnet => {
            // MODNet takes any size that is a multiple of 32; about 512 on the long side.
            let s = 512.0 / img.width().max(img.height()) as f32;
            let r = |v: u32| (((v as f32 * s) / 32.0).round() as u32).max(1) * 32;
            (r(img.width()), r(img.height()))
        }
        _ => (320, 320),
    };
    let small = image::imageops::resize(img, w, h, image::imageops::FilterType::Triangle);
    // rembg models: scale by the image max, then ImageNet mean/std (ISNet: mean .5, std 1).
    // MODNet: (x/255 - .5) / .5.
    let maxv = small.pixels().flat_map(|p| p.0[..3].to_vec()).max().unwrap_or(255).max(1) as f32;
    let (mean, std, div) = match m {
        Model::Modnet => ([0.5; 3], [0.5; 3], 255.0),
        Model::IsNet => ([0.5; 3], [1.0; 3], maxv),
        _ => ([0.485, 0.456, 0.406], [0.229, 0.224, 0.225], maxv),
    };
    let input: Tensor = tract_ndarray::Array4::from_shape_fn((1, 3, h as usize, w as usize), |(_, c, y, x)| (small.get_pixel(x as u32, y as u32).0[c] as f32 / div - mean[c]) / std[c]).into();
    let out = plan(m, w, h)?.run(tvec!(input.into()))?;
    let pred = out[0].to_plain_array_view::<f32>()?;
    let vals: Vec<f32> = pred.iter().copied().collect();
    if vals.len() < (w * h) as usize {
        bail!("Unexpected model output");
    }
    let vals = &vals[..(w * h) as usize];
    // rembg normalises the prediction to 0..1; MODNet already outputs alpha.
    let (lo, hi) = if m == Model::Modnet { (0.0, 1.0) } else { vals.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v))) };
    let span = (hi - lo).max(1e-6);
    let small_mask = GrayImage::from_fn(w, h, |x, y| Luma([(((vals[(y * w + x) as usize] - lo) / span).clamp(0.0, 1.0) * 255.0) as u8]));
    Ok(image::imageops::resize(&small_mask, img.width(), img.height(), image::imageops::FilterType::Triangle))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opens_by_content_not_extension() {
        let d = std::env::temp_dir().join(format!("donat-open-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("photo.png"); // really a WebP
        image::RgbaImage::from_pixel(8, 6, image::Rgba([10, 200, 30, 255])).save_with_format(&p, image::ImageFormat::WebP).unwrap();
        assert_eq!(open_any(&p).unwrap().width(), 8);
        let _ = std::fs::remove_dir_all(d);
    }

    /// Needs ffmpeg with AVIF (libdav1d/libaom) support on PATH.
    #[test]
    #[ignore]
    fn opens_avif_through_ffmpeg() {
        let d = std::env::temp_dir().join(format!("donat-avif-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let src = d.join("in.png");
        image::RgbaImage::from_pixel(16, 12, image::Rgba([200, 30, 30, 255])).save(&src).unwrap();
        let avif = d.join("in.avif");
        let ok = std::process::Command::new(crate::download::ffmpeg()).args(["-loglevel", "error", "-y", "-i"]).arg(&src).arg(&avif).status().unwrap().success();
        assert!(ok, "ffmpeg could not write AVIF");
        assert_eq!(open_any(&avif).unwrap().width(), 16);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn keying_and_hole() {
        // Green frame with a white centre: the centre is the hole.
        let mut img = RgbaImage::from_pixel(40, 40, image::Rgba([0, 200, 0, 255]));
        for y in 10..30 {
            for x in 10..30 {
                img.put_pixel(x, y, image::Rgba([255, 255, 255, 255]));
            }
        }
        assert_eq!(auto_border_color(&img), [0, 200, 0]);
        img.put_pixel(0, 0, image::Rgba([0, 208, 0, 255])); // near duplicate of the green
        assert_eq!(palette(&img, 6), [[0, 200, 0], [255, 255, 255]]);
        let hole = auto_hole_color(&img);
        assert_eq!(hole, [255, 255, 255]);
        let mask = key_mask(&img, hole, 10.0, 5.0);
        assert_eq!((mask.get_pixel(20, 20).0[0], mask.get_pixel(2, 2).0[0]), (0, 255));
        assert_eq!(hole_box(&mask), Some((10, 10, 20, 20)));
        let (off, s) = fit_cover((100, 50), (10, 10, 20, 20));
        assert!((s - 0.4).abs() < 1e-6 && off.0.abs() < 1e-4 && (off.1 - 10.0).abs() < 1e-4);
    }

    #[test]
    fn brushes_override_auto_mask() {
        let img = RgbaImage::from_pixel(10, 10, image::Rgba([9, 9, 9, 255]));
        let base = GrayImage::from_pixel(10, 10, Luma([0]));
        let mut ov = vec![0u8; 100];
        brush(&mut ov, 10, 10, (2.0, 2.0), (2.0, 2.0), 1.0, 2);
        brush(&mut ov, 10, 10, (8.0, 8.0), (8.0, 8.0), 1.0, 1);
        let m = apply_overrides(&base, &ov, &img);
        assert_eq!((m.get_pixel(2, 2).0[0], m.get_pixel(8, 8).0[0], m.get_pixel(5, 5).0[0]), (255, 0, 0));
    }
}
