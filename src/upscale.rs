//! Sharper, larger photos with Real-ESRGAN (github.com/xinntao/Real-ESRGAN, BSD-3-Clause), run on
//! the processor. The model is realesr-general-x4v3: small enough for phones and made for real
//! footage. The photo is worked on in overlapping tiles, several at a time.

use anyhow::{Result, anyhow, bail};
use image::RgbImage;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use tract_onnx::prelude::*;

/// ONNX copy of the official weights, pinned to one revision and its checksum.
const URL: &str = "https://huggingface.co/thisismert/real-esrgan-onnx/resolve/238b42ef61dcf2cd2c8b3632208ae29b847f194d/onnx/realesr-general-x4v3.onnx";
const SHA256: &str = "5518a106453e751655edc12f208973207ab8355d0cafc1816b8a9041b01810dd";
pub const MODEL_MB: u32 = 5;

/// Tile side fed to the model, and the border of it that only gives context.
const TILE: usize = 192;
const PAD: usize = 12;
const CORE: usize = TILE - 2 * PAD;
/// Largest result, in pixels: about 200 MB while it is being made.
const MAX_PIXELS: u64 = 64_000_000;

pub fn model_path() -> PathBuf {
    crate::store::data_dir().join("models").join("realesr-general-x4v3.onnx")
}

pub fn installed() -> bool {
    model_path().exists()
}

/// Downloads the model once and checks it, reporting progress 0..1.
pub fn install(progress: &dyn Fn(f32)) -> Result<()> {
    if installed() {
        return Ok(());
    }
    let data = crate::deps::fetch("Real-ESRGAN", URL, MODEL_MB, progress)?;
    if hex::encode(Sha256::digest(&data)) != SHA256 {
        bail!("The Real-ESRGAN download did not match its checksum, so it was not installed.");
    }
    let path = model_path();
    std::fs::create_dir_all(path.parent().unwrap())?;
    let part = path.with_extension("part");
    std::fs::write(&part, data)?;
    std::fs::rename(part, path)?;
    Ok(())
}

type Plan = Arc<TypedRunnableModel>;
static PLAN: Mutex<Option<Plan>> = Mutex::new(None);

fn plan() -> Result<Plan> {
    let mut slot = PLAN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(p) = slot.as_ref() {
        return Ok(p.clone());
    }
    let p = tract_onnx::onnx().model_for_path(model_path())?.with_input_fact(0, f32::fact([1, 3, TILE, TILE]).into())?.into_optimized()?.into_runnable()?;
    *slot = Some(p.clone());
    Ok(p)
}

/// The enlargement used for a photo of this size: `want` (2 or 4), or 2 when 4 would be too large.
pub fn scale_for(w: u32, h: u32, want: u32) -> u32 {
    if want >= 4 && w as u64 * h as u64 * 16 <= MAX_PIXELS { 4 } else { 2 }
}

/// Enlarges `img` 2 or 4 times. `progress` gets 0..1; setting `cancel` stops with an error.
pub fn upscale(img: &RgbImage, scale: u32, cancel: &AtomicBool, progress: &(dyn Fn(f32) + Sync)) -> Result<RgbImage> {
    let plan = plan()?;
    let (w, h, s) = (img.width() as usize, img.height() as usize, scale as usize);
    if !matches!(s, 2 | 4) || w == 0 || h == 0 {
        bail!("Cannot enlarge this image.");
    }
    let (cols, rows) = (w.div_ceil(CORE), h.div_ceil(CORE));
    let out = Mutex::new(RgbImage::new((w * s) as u32, (h * s) as u32));
    let (next, done) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let error: Mutex<Option<anyhow::Error>> = Mutex::new(None);
    let work = || -> Result<()> {
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= cols * rows || cancel.load(Ordering::Relaxed) || error.lock().unwrap().is_some() {
                return Ok(());
            }
            let (x0, y0) = (i % cols * CORE, i / cols * CORE);
            // Past the edge the outermost pixels repeat.
            let input: Tensor = tract_ndarray::Array4::from_shape_fn((1, 3, TILE, TILE), |(_, c, y, x)| {
                let px = (x0 + x).saturating_sub(PAD).min(w - 1);
                let py = (y0 + y).saturating_sub(PAD).min(h - 1);
                img.get_pixel(px as u32, py as u32).0[c] as f32 / 255.0
            })
            .into();
            let res = plan.run(tvec!(input.into()))?;
            let big = res[0].to_plain_array_view::<f32>()?;
            let (tw, th) = (CORE.min(w - x0) * s, CORE.min(h - y0) * s);
            // The model always enlarges 4 times; for 2 each pixel is the mean of a 2x2 block.
            let k = 4 / s;
            let mut tile = Vec::with_capacity(tw * th * 3);
            for y in 0..th {
                for x in 0..tw {
                    for c in 0..3 {
                        let mut sum = 0.0;
                        for dy in 0..k {
                            for dx in 0..k {
                                sum += big[[0, c, PAD * 4 + y * k + dy, PAD * 4 + x * k + dx]];
                            }
                        }
                        tile.push((sum / (k * k) as f32 * 255.0).round().clamp(0.0, 255.0) as u8);
                    }
                }
            }
            let mut o = out.lock().unwrap();
            for (y, row) in tile.chunks_exact(tw * 3).enumerate() {
                let at = ((y0 * s + y) * w * s + x0 * s) * 3;
                o.as_mut()[at..at + tw * 3].copy_from_slice(row);
            }
            drop(o);
            progress((done.fetch_add(1, Ordering::Relaxed) + 1) as f32 / (cols * rows) as f32);
        }
    };
    // Leaves some processor time for the app itself.
    let threads = (std::thread::available_parallelism().map_or(4, |n| n.get()) * 3 / 4).clamp(1, 24).min(cols * rows);
    std::thread::scope(|sc| {
        for _ in 0..threads {
            sc.spawn(|| {
                if let Err(e) = work() {
                    error.lock().unwrap().get_or_insert(e);
                }
            });
        }
    });
    if let Some(e) = error.into_inner().unwrap() {
        return Err(e);
    }
    if cancel.load(Ordering::Relaxed) {
        bail!("Cancelled");
    }
    out.into_inner().map_err(|_| anyhow!("Enlarging failed."))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_times_only_when_it_fits() {
        assert_eq!((scale_for(1080, 1920, 4), scale_for(1080, 1920, 2), scale_for(3840, 2160, 4)), (4, 2, 2));
    }

    /// Downloads the model, enlarges DONAT_TEST_IMAGE and writes the results next to it. Run in release:
    /// cargo test --release upscales_photo -- --ignored --nocapture
    #[test]
    #[ignore]
    fn upscales_photo() {
        let path = PathBuf::from(std::env::var("DONAT_TEST_IMAGE").unwrap());
        let img = image::open(&path).unwrap().to_rgb8();
        install(&|_| {}).unwrap();
        for s in [2, 4] {
            let t = std::time::Instant::now();
            let big = upscale(&img, s, &AtomicBool::new(false), &|_| {}).unwrap();
            println!("{}x: {:?} -> {:?} in {:.1?}", s, img.dimensions(), big.dimensions(), t.elapsed());
            assert_eq!(big.dimensions(), (img.width() * s, img.height() * s));
            // Shrunk back it must still be the same picture: catches swapped colours or misplaced tiles.
            let back = image::imageops::resize(&big, img.width(), img.height(), image::imageops::FilterType::Triangle);
            let diff = back.iter().zip(img.iter()).map(|(a, b)| a.abs_diff(*b) as f64).sum::<f64>() / img.len() as f64;
            println!("mean difference {diff:.2}");
            assert!(diff < 8.0);
            big.save(path.with_file_name(format!("up{s}.png"))).unwrap();
        }
        assert!(upscale(&img, 2, &AtomicBool::new(true), &|_| {}).is_err());
    }
}
