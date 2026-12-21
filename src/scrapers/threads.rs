//! Port of src-scrapers/threads.js (Threadster).

use anyhow::{Result, bail};

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let mut clean = extract_clean_url(url).split('?').next().unwrap_or("").trim().to_string();
    if clean.contains("/t/") {
        if let Ok(r) = http::get(&clean).ua(CHROME_UA).name("Threads Redirect").send() {
            if r.url != clean && (r.url.contains("/post/") || r.url.contains("/@")) {
                clean = r.url.split('?').next().unwrap_or("").to_string();
            }
        }
    }
    let clean = clean.replace("https://www.threads.com", "https://www.threads.net").replace("https://threads.com", "https://www.threads.net").replace("https://threads.net", "https://www.threads.net");
    let main = http::get("https://threadster.app/").ua(CHROME_UA).name("Threadster Main").send()?;
    let body = http::post("https://threadster.app/download")
        .ua(CHROME_UA)
        .header("Origin", "https://threadster.app")
        .header("Referer", "https://threadster.app/")
        .header_opt("Cookie", &main.cookies())
        .body("application/x-www-form-urlencoded", format!("url={}", enc(&clean)))
        .name("Threadster Download")
        .text()?;
    let doc = html(&body);
    let mut dl: Vec<MediaItem> = vec![];
    let mut thumb = String::new();
    for a in doc.qa("a, .download__item__download_btn") {
        let Some(href) = attr(a, "href") else {
            continue;
        };
        if !(href.contains("token=") || href.contains("acxcdn.com") || href.contains("cdninstagram.com") || href.contains("fbcdn.net")) {
            continue;
        }
        let fin = if href.starts_with("http") { href.clone() } else { format!("https://threadster.app{href}") };
        let mut kind = if href.contains("/image") { "PHOTO" } else { "MP4" };
        let tok = url::Url::parse(&fin).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "token").map(|(_, v)| v.into_owned()));
        if let Some(p) = tok.as_deref().and_then(jwt_payload) {
            if let Some(pu) = js(&p, "/url") {
                let l = pu.to_lowercase();
                if [".jpg", ".jpeg", ".png", ".webp"].iter().any(|e| l.contains(e)) || href.contains("/image") {
                    kind = "PHOTO";
                } else if l.contains(".mp4") || l.contains(".m3u8") || href.contains("/video") {
                    kind = "MP4";
                }
                if thumb.is_empty() && (kind == "PHOTO" || l.contains(".jpg") || l.contains(".webp")) {
                    thumb = pu;
                }
            }
        }
        if !dl.iter().any(|d| d.url == fin) {
            dl.push(MediaItem::new(kind, fin));
        }
    }
    if dl.is_empty() {
        for v in doc.qa("video source, video") {
            if let Some(s) = attr(v, "src").filter(|s| s.starts_with("http")) {
                if !dl.iter().any(|d| d.url == s) {
                    dl.push(MediaItem::new("MP4", s));
                }
            }
        }
        for i in doc.qa(".download__item__thumb img, .download__item__img img, .download_item img") {
            if let Some(s) = attr(i, "src").filter(|s| s.starts_with("http")) {
                if !dl.iter().any(|d| d.url == s) {
                    if thumb.is_empty() {
                        thumb = s.clone();
                    }
                    dl.push(MediaItem::new("PHOTO", s));
                }
            }
        }
    }
    if dl.is_empty() {
        let msg = doc
            .q(".download_result_section .error__msg, .alert-danger, .alert-warning")
            .map(text)
            .filter(|s| !s.is_empty())
            .unwrap_or("No download links found. The post may be private, text-only, or removed.".into());
        bail!("{msg}");
    }
    let mut caption = doc.q(".download__item__caption__text, .download__item__caption, .card-text, .post-text").map(|e| collapse_ws(&text(e))).unwrap_or_default();
    if re!(r"(?i)please enter a valid threads link").is_match(&caption) || caption.to_lowercase().contains("download") {
        caption.clear();
    }
    let author_text = doc.q(".download__item__user_info span, .download__item__user_info").map(text).unwrap_or_default();
    let user =
        cap1(re!(r"@([A-Za-z0-9_.-]+)"), &author_text).map(|u| u.trim_end_matches('·').to_string()).or_else(|| cap1(re!(r"(?i)threads\.(?:net|com)/@([A-Za-z0-9_.-]+)"), url)).unwrap_or_default();
    let title = match (user.is_empty(), caption.is_empty()) {
        (false, false) => format!("@{user}: {caption}"),
        (true, false) => caption,
        (false, true) => format!("@{user} - Threads Post"),
        _ => "Threads Media".into(),
    };
    if thumb.is_empty() {
        thumb = dl.iter().find(|d| d.kind == "PHOTO").map(|d| d.url.clone()).unwrap_or_default();
    }
    Ok(MediaInfo::new(truncate_title(&title, 90), dl, url).thumb(Some(thumb)))
}
