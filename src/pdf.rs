//! Minimal PDF 1.4 writer: one JPEG image per page (DCTDecode).

use anyhow::{Result, bail};
use std::io::Write;
use std::path::Path;

/// Re-encodes anything that is not already a baseline JPEG.
pub fn jpeg_bytes(path: &Path, quality: u8) -> Result<(Vec<u8>, u32, u32)> {
    let raw = std::fs::read(path)?;
    let img = image::load_from_memory(&raw)?;
    let (w, h) = (img.width(), img.height());
    let is_jpeg = raw.starts_with(&[0xFF, 0xD8]);
    if is_jpeg && quality >= 90 {
        return Ok((raw, w, h));
    }
    Ok((encode_jpeg(&img, quality)?, w, h))
}

pub fn encode_jpeg(img: &image::DynamicImage, quality: u8) -> Result<Vec<u8>> {
    let mut out = vec![];
    let rgb = img.to_rgb8();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, quality.clamp(1, 100)).encode_image(&rgb)?;
    Ok(out)
}

/// Writes JPEG pages (bytes, width, height) to a PDF; page size = image pixels at 72 dpi.
pub fn write_jpeg_pdf(pages: &[(Vec<u8>, u32, u32)], out: &Path) -> Result<()> {
    if pages.is_empty() {
        bail!("No images to put in the PDF.");
    }
    let mut buf: Vec<u8> = b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n".to_vec();
    let mut offsets: Vec<usize> = vec![];
    let n = pages.len();
    // objects: 1 catalog, 2 pages, then per page: page, image, content
    let obj = |buf: &mut Vec<u8>, offsets: &mut Vec<usize>, body: &[u8]| {
        offsets.push(buf.len());
        let id = offsets.len();
        write!(buf, "{id} 0 obj\n").unwrap();
        buf.extend_from_slice(body);
        buf.extend_from_slice(b"\nendobj\n");
    };
    obj(&mut buf, &mut offsets, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: String = (0..n).map(|i| format!("{} 0 R ", 3 + i * 3)).collect();
    obj(&mut buf, &mut offsets, format!("<< /Type /Pages /Kids [{kids}] /Count {n} >>").as_bytes());
    for (i, (jpg, w, h)) in pages.iter().enumerate() {
        let (pid, iid, cid) = (3 + i * 3, 4 + i * 3, 5 + i * 3);
        obj(&mut buf, &mut offsets, format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {w} {h}] /Resources << /XObject << /Im{i} {iid} 0 R >> >> /Contents {cid} 0 R >>").as_bytes());
        let _ = pid;
        let mut img = format!("<< /Type /XObject /Subtype /Image /Width {w} /Height {h} /ColorSpace /DeviceRGB /BitsPerComponent 8 /Filter /DCTDecode /Length {} >>\nstream\n", jpg.len()).into_bytes();
        img.extend_from_slice(jpg);
        img.extend_from_slice(b"\nendstream");
        obj(&mut buf, &mut offsets, &img);
        let content = format!("q {w} 0 0 {h} 0 0 cm /Im{i} Do Q");
        obj(&mut buf, &mut offsets, format!("<< /Length {} >>\nstream\n{content}\nendstream", content.len()).as_bytes());
    }
    let xref = buf.len();
    write!(buf, "xref\n0 {}\n0000000000 65535 f \n", offsets.len() + 1)?;
    for o in &offsets {
        write!(buf, "{o:010} 00000 n \n")?;
    }
    write!(buf, "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", offsets.len() + 1)?;
    let part = out.with_extension("pdf.part");
    std::fs::write(&part, buf)?;
    std::fs::rename(part, out)?;
    Ok(())
}

pub fn images_to_pdf(images: &[impl AsRef<Path>], out: &Path) -> Result<()> {
    let pages = images.iter().map(|p| jpeg_bytes(p.as_ref(), 92)).collect::<Result<Vec<_>>>()?;
    write_jpeg_pdf(&pages, out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn builds_pdf() {
        let d = std::env::temp_dir().join(format!("donat-pdf-{}", crate::util::random_alnum(6)));
        std::fs::create_dir_all(&d).unwrap();
        let png = d.join("a.png");
        image::RgbImage::from_pixel(20, 10, image::Rgb([200, 10, 10])).save(&png).unwrap();
        let out = d.join("o.pdf");
        super::images_to_pdf(&[&png, &png], &out).unwrap();
        let b = std::fs::read(&out).unwrap();
        assert!(b.starts_with(b"%PDF-1.4"));
        assert!(String::from_utf8_lossy(&b).contains("/Count 2"));
        // hayro must be able to read what we wrote.
        let pdf = hayro::hayro_syntax::Pdf::new(b).ok();
        assert!(pdf.is_some_and(|p| p.pages().len() == 2));
        let _ = std::fs::remove_dir_all(d);
    }
}
