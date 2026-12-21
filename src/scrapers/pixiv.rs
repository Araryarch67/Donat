//! Port of src-scrapers/pixiv.js.

use anyhow::{Result, anyhow};
use serde_json::Value;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

fn ugoira_meta(id: &str) -> Option<Value> {
    let m = http::get(format!("https://www.pixiv.net/ajax/illust/{id}/ugoira_meta?lang=en")).ua(CHROME_UA).header("Referer", "https://www.pixiv.net/").name("Pixiv Ugoira Meta").json().ok()?;
    (!truthy(m.get("error"))).then(|| m["body"].clone()).filter(|b| b.is_object())
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let id = cap1(re!(r"artworks/(\d+)"), url).or_else(|| cap1(re!(r"illust_id=(\d+)"), url)).ok_or_else(|| anyhow!("Invalid Pixiv URL."))?;
    let mut illust: Option<Value> = http::get(format!("https://www.pixiv.net/ajax/illust/{id}?lang=en"))
        .ua(CHROME_UA)
        .header("Referer", "https://www.pixiv.net/")
        .name("Pixiv Ajax API")
        .json()
        .ok()
        .filter(|r| !truthy(r.get("error")))
        .map(|r| r["body"].clone())
        .filter(|b| b.is_object());
    if illust.is_none() {
        if let Ok(h) = http::get(format!("https://www.pixiv.net/en/artworks/{id}")).ua(CHROME_UA).header("Accept-Language", "en-US,en;q=0.9").name("Pixiv Artwork Page").text() {
            let m = cap1(re!(r#"(?i)id="meta-preload-data"\s+content='([^']+)'"#), &h).or_else(|| cap1(re!(r#"(?i)id="meta-preload-data"\s+content="([^"]+)""#), &h));
            if let Some(raw) = m {
                if let Ok(p) = serde_json::from_str::<Value>(&raw.replace("&quot;", "\"").replace("&amp;", "&")) {
                    illust = p.get("illust").and_then(|i| i.get(&id)).cloned();
                }
            }
        }
    }
    let d = illust.unwrap_or(Value::Null);
    let mut ugoira = js(&d, "/illustType").as_deref() == Some("2")
        || js(&d, "/illust_type").as_deref() == Some("2")
        || js(&d, "/type").as_deref() == Some("ugoira")
        || js(&d, "/urls/original").is_some_and(|u| u.contains("ugoira"));
    let meta = ugoira_meta(&id);
    if !ugoira {
        ugoira = meta.as_ref().is_some_and(|b| js(b, "/originalSrc").is_some() || !jarr(b, "/frames").is_empty());
    }
    let title = match js(&d, "/title").or_else(|| js(&d, "/illustTitle")) {
        Some(t) => format!("{t} by {}", js(&d, "/userName").or_else(|| js(&d, "/userAccount")).unwrap_or("Unknown".into())),
        None => "Pixiv Artwork".into(),
    };
    let mut dl = vec![];
    let thumb;
    if ugoira {
        let gif = format!("https://pixiv.re/{id}.gif");
        let zip = meta.as_ref().and_then(|b| js(b, "/originalSrc").or_else(|| js(b, "/src"))).unwrap_or(format!("https://i.pximg.net/img-zip-ugoira/img/{id}_ugoira1920x1080.zip"));
        dl.push(MediaItem::new("UGOIRA (MP4)", format!("https://ugoira.com/api/mp4/{id}")).thumb(Some(gif.clone())).ext("mp4"));
        dl.push(MediaItem::new("UGOIRA (GIF)", gif.clone()).thumb(Some(gif.clone())).ext("gif"));
        dl.push(MediaItem::new("UGOIRA (ZIP)", zip).thumb(Some(gif.clone())).ext("zip"));
        thumb = gif;
    } else {
        let n = d.get("pageCount").and_then(|p| p.as_u64()).unwrap_or(1).max(1);
        for i in 0..n {
            let (kind, u) = if n > 1 { (format!("PAGE {}", i + 1), format!("https://pixiv.re/{id}-{}.jpg", i + 1)) } else { ("IMAGE".to_string(), format!("https://pixiv.re/{id}.jpg")) };
            dl.push(MediaItem::new(kind, u.clone()).thumb(Some(u)).ext("jpg"));
        }
        thumb = if n > 1 { format!("https://pixiv.re/{id}-1.jpg") } else { format!("https://pixiv.re/{id}.jpg") };
    }
    Ok(MediaInfo::new(title, dl, url).thumb(Some(thumb)))
}
