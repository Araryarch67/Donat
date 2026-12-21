//! Port of src-scrapers/douyin.js.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

const MOBILE: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 16_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/16.5 Mobile/15E148 Safari/604.1";
const DESKTOP: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36";

pub fn item_id(t: &str) -> Option<String> {
    cap1(re!(r"(?i)(?:video|note|share/(?:video|slides))\b[/?](\d{15,22})"), t)
        .or_else(|| cap1(re!(r"(?i)modal_id=(\d{15,22})"), t))
        .or_else(|| cap1(re!(r"(?i)group_id=(\d{15,22})"), t))
        .or_else(|| cap1(re!(r"(?i)aweme_id=(\d{15,22})"), t))
        .or_else(|| cap1(re!(r"/(\d{18,20})\b"), t))
}

fn api(id: &str) -> Option<Value> {
    let r = http::get(format!("https://www.iesdouyin.com/web/api/v2/aweme/iteminfo/?item_ids={id}")).ua(MOBILE).header("Accept", "application/json").name("Douyin API").json().ok()?;
    jarr(&r, "/item_list").first().cloned()
}

fn ssr_data(h: &str) -> Option<Value> {
    for marker in ["window._ROUTER_DATA =", "window._SSR_DATA =", "window._RENDER_DATA =", "window.__INIT_PROPS__ =", "window.SSR_HYDRATED_DATA ="] {
        let Some(i) = h.find(marker) else { continue };
        let mut slice = h[i + marker.len()..].trim().to_string();
        if slice.starts_with('"') && slice.contains("%7B") {
            if let Some(m) = cap1(re!(r#"^"([^"]+)""#), &slice) {
                slice = dec(&m);
            }
        } else if slice.starts_with("%7B") {
            slice = dec(&slice);
        }
        if let Some(v) = balanced_object(&slice).and_then(|o| serde_json::from_str(o).ok()) {
            return Some(v);
        }
    }
    None
}

fn item_from(data: &Value) -> Option<Value> {
    if let Some(ld) = data.get("loaderData").and_then(|l| l.as_object()) {
        for v in ld.values() {
            if let Some(first) = v.pointer("/videoInfoRes/item_list/0") {
                return Some(first.clone());
            }
        }
    }
    data.pointer("/aweme/detail").or_else(|| data.pointer("/item_list/0")).or_else(|| data.get("aweme_detail")).cloned()
}

fn build(item: &Value, src: &str) -> Result<MediaInfo> {
    let title = js(item, "/desc").or_else(|| js(item, "/share_info/share_desc")).unwrap_or("Douyin Content".into());
    let author = js(item, "/author/nickname").unwrap_or("Douyin User".into());
    let mut dl = vec![];
    let images = jarr(item, "/images");
    if !images.is_empty() {
        for im in images {
            if let Some(u) = js(im, "/url_list/0").or_else(|| js(im, "/download_url_list/0")) {
                dl.push(MediaItem::new("PHOTO", https(&u)));
            }
        }
    } else {
        let wm = js(item, "/video/play_addr/url_list/0").or_else(|| js(item, "/video/download_addr/url_list/0")).ok_or_else(|| anyhow!("No video URL found."))?;
        let wm = https(&wm).replace("playwm", "play");
        let nwm = cap1(re!(r"video_id=([^&]+)"), &wm).map(|v| format!("https://aweme.snssdk.com/aweme/v1/play/?video_id={v}")).unwrap_or(wm.clone());
        dl.push(MediaItem::new("MP4", nwm));
        dl.push(MediaItem::new("MP4 (Watermark)", wm).mirror(true));
        if let Some(a) = js(item, "/music/play_url/url_list/0").or_else(|| js(item, "/music/play_url/uri")).filter(|a| a.starts_with("http")) {
            dl.push(MediaItem::new("MP3", https(&a)));
        }
    }
    if dl.is_empty() {
        bail!("No downloadable media found.");
    }
    let thumb = js(item, "/video/cover/url_list/0").or_else(|| js(item, "/images/0/url_list/0"));
    Ok(MediaInfo::new(title, dl, src).author(author).thumb(thumb))
}

fn page(u: &str, ua: &str) -> Option<http::Resp> {
    http::get(u).ua(ua).header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8").header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8").name("Douyin").send().ok()
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let mut clean = extract_clean_url(url);
    let mut id = item_id(&clean);
    if let Some(i) = &id {
        if let Some(it) = api(i) {
            return build(&it, url);
        }
        if clean.contains("/share/slides/") {
            clean = format!("https://www.iesdouyin.com/share/video/{i}/");
        }
    }
    let mut html_s = String::new();
    if let Some(r) = page(&clean, MOBILE) {
        html_s = r.text();
        if id.is_none() {
            id = item_id(&r.url);
            if let Some(it) = id.as_deref().and_then(api) {
                return build(&it, url);
            }
        }
        if let Some(i) = &id {
            if clean.contains("/share/slides/") || r.url.contains("/share/slides/") {
                if let Some(v) = page(&format!("https://www.iesdouyin.com/share/video/{i}/"), MOBILE) {
                    let t = v.text();
                    if !t.is_empty() {
                        html_s = t;
                    }
                }
            }
        }
    }
    if id.is_none() && !html_s.is_empty() {
        id = item_id(&html_s);
        if let Some(it) = id.as_deref().and_then(api) {
            return build(&it, url);
        }
    }
    let mut item = ssr_data(&html_s).and_then(|d| item_from(&d));
    if item.is_none() {
        let fb = page(&clean, DESKTOP).ok_or_else(|| anyhow!("Douyin request failed."))?;
        let fh = fb.text();
        if id.is_none() {
            id = item_id(&fh);
        }
        if let Some(i) = &id {
            if let Some(it) = api(i) {
                return build(&it, url);
            }
            if fh.contains("/share/slides/") || fb.url.contains("/share/slides/") {
                if let Some(v) = page(&format!("https://www.iesdouyin.com/share/video/{i}/"), DESKTOP) {
                    item = ssr_data(&v.text()).and_then(|d| item_from(&d));
                }
            }
        }
        if item.is_none() {
            item = ssr_data(&fh).and_then(|d| item_from(&d));
        }
    }
    build(&item.ok_or_else(|| anyhow!("Could not find video data in Douyin page."))?, url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids_and_build() {
        assert_eq!(item_id("https://www.douyin.com/video/7312345678901234567").as_deref(), Some("7312345678901234567"));
        let it = serde_json::json!({"desc":"d","video":{"play_addr":{"url_list":["http://x/playwm/?video_id=abc&r=1"]}}});
        let m = build(&it, "s").unwrap();
        assert_eq!(m.downloads[0].url, "https://aweme.snssdk.com/aweme/v1/play/?video_id=abc");
        assert!(m.downloads[1].is_mirror);
        let h = r#"window._ROUTER_DATA = {"loaderData":{"p":{"videoInfoRes":{"item_list":[{"desc":"x"}]}}}}</script>"#;
        assert_eq!(js(&item_from(&ssr_data(h).unwrap()).unwrap(), "/desc").as_deref(), Some("x"));
    }
}
