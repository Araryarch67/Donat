//! Port of src-scrapers/twitter.js: TwitterVideoDownloader, SaveTWT, plus a direct FxTwitter fallback.

use anyhow::{Result, anyhow, bail};
use scraper::Html;
use serde_json::Value;

use crate::http::{self, join_cookies};
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

struct Meta {
    text: String,
    author: String,
    handle: String,
    thumb: Option<String>,
    raw: Value,
}

fn tweet_id(u: &str) -> Option<String> {
    cap1(re!(r"(?i)status(?:es)?/(\d+)"), u)
}

fn fx_meta(clean: &str) -> Option<Meta> {
    let id = tweet_id(clean)?;
    let d = http::get(format!("https://api.fxtwitter.com/status/{id}")).name("FxTwitter Meta").json().ok()?;
    let t = d.get("tweet")?.clone();
    Some(Meta {
        text: js(&t, "/text").unwrap_or_default(),
        author: js(&t, "/author/name").unwrap_or_default(),
        handle: js(&t, "/author/screen_name").map(|s| format!("@{s}")).unwrap_or_default(),
        thumb: js(&t, "/media/videos/0/thumbnail_url").or_else(|| js(&t, "/media/photos/0/url")).or_else(|| js(&t, "/media/mosaic/formats/jpeg")).or_else(|| js(&t, "/thumbnail_url")),
        raw: t,
    })
}

fn title(meta: Option<&Meta>, doc: Option<&Html>, clean: &str) -> String {
    let mut t = String::new();
    if let Some(m) = meta {
        let txt = collapse_ws(&re!(r"https://t\.co/\S+").replace_all(&m.text, ""));
        if !txt.is_empty() {
            t = if m.author.is_empty() { txt } else { format!("{} - {txt}", m.author) };
        }
    }
    if t.is_empty() {
        if let Some(el) = doc.and_then(|d| d.q(".download__item__info__text, .download__item__text, .tweet-text, .card-text, .desc")) {
            let txt = collapse_ws(&text(el));
            let l = txt.to_lowercase();
            if txt.chars().count() > 3 && !l.contains("download") && !l.contains("video quality") {
                t = txt;
            }
        }
    }
    if t.is_empty() {
        if let Some(m) = meta {
            t = match (m.author.is_empty(), m.handle.is_empty()) {
                (false, false) => format!("{} ({})", m.author, m.handle),
                (false, true) => m.author.clone(),
                _ => String::new(),
            };
        }
    }
    if t.is_empty() {
        t = match re!(r"(?i)(?:twitter|x)\.com/([A-Za-z0-9_]+)/status/(\d+)").captures(clean) {
            Some(c) if &c[1] != "i" => format!("@{} - Tweet ({})", &c[1], &c[2]),
            Some(c) => format!("Tweet ({})", &c[2]),
            None => "Twitter Post".into(),
        };
    }
    truncate_title(&t, 90)
}

fn res_label(raw: &str, quality: &str, url: &str) -> String {
    if let Some(m) = cap1(re!(r"(?i)/vid/(\d+x\d+)/"), url) {
        return m.to_lowercase();
    }
    let t = format!("{raw} {quality}");
    if let Some(m) = cap1(re!(r"(?i)(\d+\s*[xX×]\s*\d+|\d+\s*p)"), &t) {
        return m.split_whitespace().collect::<String>().replace('×', "x").to_lowercase();
    }
    let c = re!(r"(?i)download|video|mp4|get|premium|for|\$|\d+\.\d+|:").replace_all(&t, "").trim().to_string();
    if c.is_empty() { "MP4".into() } else { c }
}

fn area(s: &str) -> f64 {
    if let Some(c) = re!(r"(\d+)\s*[xX]\s*(\d+)").captures(s) {
        return c[1].parse::<f64>().unwrap_or(0.0) * c[2].parse::<f64>().unwrap_or(0.0);
    }
    if let Some(p) = cap1(re!(r"(?i)(\d+)\s*p"), s) {
        let p: f64 = p.parse().unwrap_or(0.0);
        return p * p * 1.77;
    }
    0.0
}

fn paywall(href: &str, label: &str) -> bool {
    let h = href.to_lowercase();
    let l = label.to_lowercase();
    !href.starts_with("http")
        || ["gumroad.com", "aculix.link", "circleboom.com", "checkout", "stripe", "buy", "premium"].iter().any(|w| h.contains(w))
        || ["$", "premium", "paywall"].iter().any(|w| l.contains(w))
}

fn finish(mut videos: Vec<MediaItem>, images: Vec<MediaItem>, doc: &Html, clean: &str, src: &str, thumb_css: &str) -> Result<MediaInfo> {
    videos.sort_by(|a, b| area(&b.kind).partial_cmp(&area(&a.kind)).unwrap());
    let list = if videos.is_empty() { images } else { videos };
    if list.is_empty() {
        bail!("No video links found.");
    }
    let meta = fx_meta(clean);
    let t = title(meta.as_ref(), Some(doc), clean);
    let thumb = meta.as_ref().and_then(|m| m.thumb.clone()).or_else(|| doc.q(thumb_css).and_then(|i| attr(i, "src"))).or_else(|| doc.q("video").and_then(|v| attr(v, "poster")));
    let dl = list.into_iter().enumerate().map(|(i, d)| d.thumb(thumb.clone()).mirror(i > 0)).collect();
    Ok(MediaInfo::new(t, dl, src).thumb(thumb))
}

fn tvd(clean: &str, src: &str) -> Result<MediaInfo> {
    let tw = re!(r"https://(x|fixupx|fxtwitter|vxtwitter|nitter)\.com").replace_all(clean, "https://twitter.com").into_owned();
    let r1 = http::get("https://twittervideodownloader.com/").ua(CHROME_UA).name("TVD Main").send()?;
    let (csrf, gql) = {
        let d1 = html(&r1.text());
        (d1.q(r#"input[name="csrfmiddlewaretoken"]"#).and_then(|i| attr(i, "value")), attr_or(d1.q(r#"input[name="gql"]"#), "value"))
    };
    let csrf = csrf.ok_or_else(|| anyhow!("Could not find CSRF token from TwitterVideoDownloader."))?;
    let r2 = http::post("https://twittervideodownloader.com/download")
        .header("Cookie", r1.cookies())
        .ua(CHROME_UA)
        .header("Referer", "https://twittervideodownloader.com/")
        .body("application/x-www-form-urlencoded", serialize_data(&[("tweet", &tw), ("csrfmiddlewaretoken", &csrf), ("gql", &gql)]))
        .name("TVD Download")
        .send()?;
    let doc = html(&r2.text());
    let (mut videos, mut images): (Vec<MediaItem>, Vec<MediaItem>) = (vec![], vec![]);
    for btn in doc.qa(".card-body a, a.btn-download, a.btn, a.tw-btn, a[href*='video.twimg.com'], a[href*='twimg.com']") {
        let href = attr(btn, "href").unwrap_or_default();
        if href.is_empty() || href == "/" || href.starts_with('#') {
            continue;
        }
        let bt = text(btn);
        let qt = closest(btn, ".card-body").and_then(|c| c.q(".card-text")).map(text).unwrap_or_default();
        if paywall(&href, &format!("{bt} {qt}")) {
            continue;
        }
        let is_video = href.contains("video.twimg.com") || re!(r"(?i)\.(mp4|m3u8)(\?|$)").is_match(&href) || re!(r"(?i)mp4|video|720|1080|480|360|270").is_match(&bt);
        let is_image = href.contains("pbs.twimg.com") || re!(r"(?i)\.(jpe?g|png|webp)(\?|$)").is_match(&href);
        if is_video && !is_image {
            if !videos.iter().any(|d| d.url == href) {
                videos.push(MediaItem::new(res_label(&bt, &qt, &href), href));
            }
        } else if is_image && !images.iter().any(|d| d.url == href) {
            images.push(MediaItem::new("PHOTO", href));
        }
    }
    finish(videos, images, &doc, clean, src, "img[src*='twimg.com'], .col-4 img, img.img-fluid, .card img").map_err(|_| anyhow!("No free video links found on TVD."))
}

fn savetwt(clean: &str, src: &str) -> Result<MediaInfo> {
    let tw = re!(r"https://(fixupx|fxtwitter|vxtwitter|nitter)\.com").replace_all(clean, "https://x.com").into_owned();
    let r1 = http::get("https://savetwt.com/").ua(CHROME_UA).header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8").name("SaveTWT Init").send()?;
    let body1 = r1.text();
    let csrf = {
        let d1 = html(&body1);
        d1.q(r#"input[name="_token"]"#).and_then(|i| attr(i, "value")).or_else(|| d1.q(r#"meta[name="csrf-token"]"#).and_then(|m| attr(m, "content")))
    }
    .or_else(|| cap1(re!(r#"(?i)name=["']_token["']\s+value=["']([^"']+)["']"#), &body1))
    .ok_or_else(|| anyhow!("Could not find CSRF token from SaveTWT."))?;
    let c1 = r1.cookies();
    let r2 = http::post("https://savetwt.com/download")
        .header("Cookie", c1.clone())
        .header("Accept", "application/json")
        .header("X-Requested-With", "XMLHttpRequest")
        .ua(CHROME_UA)
        .header("Referer", "https://savetwt.com/")
        .header("Origin", "https://savetwt.com")
        .body("application/x-www-form-urlencoded", serialize_data(&[("_token", &csrf), ("return_locale", "en"), ("url", &tw)]))
        .name("SaveTWT Post")
        .send()?;
    let pj = r2.json_or_text();
    let mut redirect = js(&pj, "/redirect").ok_or_else(|| anyhow!("SaveTWT did not return a valid download redirect."))?;
    if redirect.starts_with('/') {
        redirect = format!("https://savetwt.com{redirect}");
    }
    let cookies = join_cookies(&c1, &r2.cookies());
    let r3 = http::get(&redirect)
        .header("Cookie", cookies)
        .ua(CHROME_UA)
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .header("Referer", "https://savetwt.com/")
        .name("SaveTWT Result")
        .send()?;
    let doc = html(&r3.text());
    let mut videos: Vec<MediaItem> = vec![];
    for tr in doc.qa(".result__quality__table tr, table tr") {
        let Some(link) = tr.q("a.result__download__button, a[href*='dl.savetwt.com'], a[href*='savetwt.com/d/'], a.btn") else { continue };
        let u = attr(link, "href").unwrap_or_default();
        if !u.starts_with("http") {
            continue;
        }
        let rq = tr.q(".result__quality").map(text).unwrap_or_else(|| attr(link, "aria-label").unwrap_or_default());
        if !videos.iter().any(|d| d.url == u) {
            videos.push(MediaItem::new(res_label(&rq, "", &u), u));
        }
    }
    if videos.is_empty() {
        for a in doc.qa("a[href*='dl.savetwt.com'], a[href*='/d/v1.']") {
            let u = attr(a, "href").unwrap_or_default();
            if u.starts_with("http") && !videos.iter().any(|d| d.url == u) {
                let l = attr(a, "aria-label").unwrap_or_else(|| text(a));
                videos.push(MediaItem::new(res_label(&l, "", &u), u));
            }
        }
    }
    finish(videos, vec![], &doc, clean, src, "img[src*='twimg.com'], .result__media img").map_err(|_| anyhow!("No video links found on SaveTWT."))
}

/// Direct FxTwitter API (videos + photos), used as the last fallback.
fn fxtwitter(clean: &str, src: &str) -> Result<MediaInfo> {
    let m = fx_meta(clean).ok_or_else(|| anyhow!("FxTwitter could not load this tweet."))?;
    let mut dl = vec![];
    for v in jarr(&m.raw, "/media/videos") {
        if let Some(u) = js(v, "/url") {
            let q = match (js(v, "/width"), js(v, "/height")) {
                (Some(w), Some(h)) => format!("{w}x{h}"),
                _ => "MP4".into(),
            };
            dl.push(MediaItem::new(q, u).thumb(js(v, "/thumbnail_url")));
        }
    }
    if dl.is_empty() {
        for p in jarr(&m.raw, "/media/photos") {
            if let Some(u) = js(p, "/url") {
                dl.push(MediaItem::new("PHOTO", u.clone()).thumb(Some(u)));
            }
        }
    }
    if dl.is_empty() {
        bail!("This tweet has no video or photo.");
    }
    let t = title(Some(&m), None, clean);
    Ok(MediaInfo::new(t, dl, src).thumb(m.thumb.clone()))
}

/// source: "tvd" | "savetwt" | "auto".
pub fn scrape(url: &str, source: &str) -> Result<MediaInfo> {
    let clean = extract_clean_url(url).split('?').next().unwrap_or("").to_string();
    match source {
        "tvd" => tvd(&clean, url),
        "savetwt" => savetwt(&clean, url),
        _ => tvd(&clean, url).or_else(|e1| savetwt(&clean, url).or_else(|_| fxtwitter(&clean, url)).map_err(|_| e1)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn labels() {
        assert_eq!(res_label("", "", "https://video.twimg.com/ext_tw_video/1/pu/vid/1280x720/a.mp4"), "1280x720");
        assert_eq!(res_label("Download 720 p", "", ""), "720p");
        assert!(area("1280x720") > area("480p"));
        assert!(paywall("https://gumroad.com/x", ""));
        assert_eq!(title(None, None, "https://x.com/jack/status/20"), "@jack - Tweet (20)");
    }
}
