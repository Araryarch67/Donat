//! Port of src-scrapers/pinterest.js (direct pinimg parsing + PinDown fallback).

use anyhow::{Result, anyhow, bail};

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

pub fn extract_direct(h: &str, src: &str) -> Option<MediaInfo> {
    let mut title = cap1(re!(r#"(?is)data-test-id=["']pin-title["'][^>]*>(.*?)</h1>"#), h)
        .or_else(|| cap1(re!(r"(?is)<h1[^>]*>(.*?)</h1>"), h))
        .map(|t| strip_tags(&t).trim().to_string())
        .filter(|t| !t.is_empty() && !t.eq_ignore_ascii_case("pinterest"))
        .unwrap_or_default();
    if title.is_empty() {
        title = cap1(re!(r#"(?i)<meta[^>]+property="og:title"[^>]+content="([^"]+)""#), h)
            .or_else(|| cap1(re!(r#"(?i)<meta[^>]+content="([^"]+)"[^>]+property="og:title""#), h))
            .or_else(|| cap1(re!(r"(?i)<title>([^<]+)</title>"), h))
            .map(|t| re!(r"(?i)\s*\|\s*Pinterest$").replace(&t, "").trim().to_string())
            .unwrap_or_default();
    }
    if title.is_empty() {
        title = "Pinterest Pin".into();
    }
    let mut videos: Vec<String> = re!(r#"(?i)https://(?:v1\.pinimg\.com|7\.pinimg\.com|v\.pinimg\.com)/[^"'\s]+\.mp4"#).find_iter(h).map(|m| m.as_str().to_string()).collect();
    if videos.is_empty() {
        videos = re!(r#"(?i)https://[^"'\s]+\.mp4[^\s"']*"#).find_iter(h).map(|m| m.as_str().to_string()).collect();
    }
    let mut imgs: Vec<String> = re!(r"(?i)https://i\.pinimg\.com/originals/[a-zA-Z0-9/._-]+\.(?:jpg|jpeg|png|webp)").find_iter(h).map(|m| m.as_str().to_string()).collect();
    if imgs.is_empty() {
        imgs = re!(r"(?i)https://i\.pinimg\.com/736x/[a-zA-Z0-9/._-]+\.(?:jpg|jpeg|png|webp)").find_iter(h).map(|m| m.as_str().to_string()).collect();
    }
    let asset = |u: &String| ["d53b014d86a6b6761bf649a0ed813c2b", "/avatars/", "/profile/", "sprite", "placeholder"].iter().any(|w| u.contains(w));
    imgs.retain(|u| !asset(u));
    dedup(&mut videos);
    dedup(&mut imgs);
    let mut dl: Vec<MediaItem> = videos.iter().map(|v| MediaItem::new("MP4", v.clone())).collect();
    dl.extend(imgs.iter().map(|i| MediaItem::new("PHOTO", i.clone())));
    if dl.is_empty() {
        return None;
    }
    let thumb = imgs.first().or(videos.first()).cloned();
    Some(MediaInfo::new(title, dl, src).thumb(thumb))
}

pub fn dedup(v: &mut Vec<String>) {
    let mut seen = std::collections::HashSet::new();
    v.retain(|x| seen.insert(x.clone()));
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let mut target = extract_clean_url(url);
    if target.contains("pin.it") {
        if let Ok(r) = http::get(&target).ua(CHROME_UA).name("Pinterest Expand Short URL").send() {
            if let Some(c) = cap1(re!(r#"(?i)<link[^>]+rel="canonical"[^>]+href="([^"]+)""#), &r.text()) {
                target = c;
            } else if !r.url.contains("pin.it") {
                target = r.url.clone();
            }
        }
    }
    if let Ok(h) = http::get(&target)
        .ua(CHROME_UA)
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/webp,*/*;q=0.8")
        .header("Accept-Language", "en-US,en;q=0.5")
        .name("Pinterest Direct HTML")
        .text()
    {
        if let Some(m) = extract_direct(&h, url) {
            return Ok(m);
        }
    }
    let r1 = http::get("https://pindown.io/").ua(CHROME_UA).name("Pindown Main").send()?;
    let (name, value) = {
        let d = html(&r1.text());
        let t = d.q(r#"input[type="hidden"]:not([name="lang"])"#);
        (attr_or(t, "name"), attr_or(t, "value"))
    };
    if name.is_empty() || value.is_empty() {
        bail!("Pinterest token not found.");
    }
    let r2 = http::post("https://pindown.io/action")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Cookie", r1.cookies())
        .ua(CHROME_UA)
        .form(&[("url", &target), (&name, &value), ("lang", "en")])
        .name("Pindown Action")
        .json()?;
    let d2 = html(&js(&r2, "/html").unwrap_or_default());
    let mut dl = vec![];
    for el in d2.qa(".columns .column") {
        let t = el.q(".is-size-6").map(text).unwrap_or_default().to_lowercase();
        let Some(mut u) = el.q(".button").and_then(|b| attr(b, "href")) else {
            continue;
        };
        if u.contains("file=") && u.contains("http") {
            if let Some(m) = cap1(re!(r"(?i)file=(https?%3A%2F%2F[^&]+|https?://[^&]+)"), &u) {
                u = dec(&m);
            }
        }
        let l = u.to_lowercase();
        let kind = if l.contains(".mp4") || l.contains("/videos/") || t.contains("video") { "MP4" } else { "PHOTO" };
        dl.push(MediaItem::new(kind, u));
    }
    if dl.is_empty() {
        return Err(anyhow!("No media found for this Pinterest link."));
    }
    let title = d2.q("h3").map(text).unwrap_or("Pinterest".into());
    Ok(MediaInfo::new(title, dl, url).thumb(d2.q(".image img").and_then(|i| attr(i, "src"))))
}
