//! Port of src-scrapers/facebook.js (SnapSave).

use anyhow::{Result, bail};

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let h = |r: http::Req| r.ua(CHROME_UA).header("Origin", "https://snapsave.app").header("Referer", "https://snapsave.app/id");
    let r1 = h(http::get("https://snapsave.app/id")).header("Accept", "text/html").name("SnapSave Main").send()?;
    let r2 = h(http::post("https://snapsave.app/action.php?lang=id"))
        .header("Cookie", r1.cookies())
        .body("application/x-www-form-urlencoded", serialize_data(&[("url", url)]))
        .name("SnapSave Action")
        .send()?;
    let decoded = decode_snapsave(&r2.text());
    let decoded = if decoded.contains("innerHTML") {
        // unpacked script assigns the result HTML via innerHTML = "..."
        let start = decoded.find("innerHTML = \"").map(|i| i + 13);
        match (start, decoded.rfind('"')) {
            (Some(s), Some(e)) if e > s => js_unescape(&decoded[s..e]),
            _ => decoded,
        }
    } else {
        decoded
    };
    let doc = html(&decoded);
    let mut dl = vec![];
    for tr in doc.qa("table tbody tr") {
        let quality = tr.q("td.video-quality").or_else(|| tr.q("td")).map(text).unwrap_or_default();
        let btn = tr.q("a.btn-download").or_else(|| tr.q("button")).or_else(|| tr.q("a"));
        let link = btn.and_then(|b| attr(b, "href").or_else(|| attr(b, "onclick"))).unwrap_or_default();
        if let Some((u, render)) = extract_final_url(&link) {
            if u.starts_with("http") && !render {
                dl.push(MediaItem::new(if quality.is_empty() { "VIDEO".into() } else { quality }, u));
            }
        }
    }
    if dl.is_empty() {
        bail!("Could not extract download links.");
    }
    let thumb_el = doc.q(".video-preview img").or_else(|| doc.q(".video-preview")).or_else(|| doc.q("img:not([src*='logo'])"));
    let mut thumb = thumb_el.and_then(|e| attr(e, "src").or_else(|| attr(e, "style").and_then(|s| cap1(re!(r#"url\(['"]?(.*?)['"]?\)"#), &s))));
    if let Some(t) = &thumb {
        if t.starts_with('/') {
            thumb = Some(format!("https://snapsave.app{t}"));
        }
    }
    let mut title = "Facebook Media".to_string();
    if let Some(el) = doc.q(".clearfix > h3, .clearfix > p, .clearfix, h3, h4, p.card-text") {
        let t = collapse_ws(&text(el));
        let l = t.to_lowercase();
        if t.chars().count() > 3 && !l.contains("download") && !l.contains("snapsave") {
            title = t;
        }
    }
    Ok(MediaInfo::new(truncate_title(&title, 90), dl, url).thumb(thumb))
}
