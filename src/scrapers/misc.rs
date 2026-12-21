//! Ports of reddit.js (RapidSave), terabox.js (Sechno), soundcloud.js (api-v2), weibo.js.

use anyhow::{Result, anyhow, bail};
use once_cell::sync::Lazy;
use serde_json::{Value, json};
use std::sync::Mutex;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

// ---------------- Reddit ----------------

pub fn reddit(url: &str) -> Result<MediaInfo> {
    let clean = extract_clean_url(url);
    let h = http::get(format!("https://rapidsave.com/info?url={}", enc(&clean))).ua(CHROME_DESKTOP_UA).header("Referer", "https://rapidsave.com/").name("RapidSave").text()?;
    let dl = cap1(re!(r#"(?i)class="downloadbutton"[^>]*href="([^"]+)""#), &h)
        .or_else(|| cap1(re!(r#"(?i)href="([^"]*sd\.rapidsave\.com/download\.php[^"]*)""#), &h))
        .or_else(|| cap1(re!(r#"(?i)href="([^"]*download\.php\?[^"]*)""#), &h))
        .filter(|d| !d.starts_with('/') && !d.contains("reddit-downloader-bot"));
    let Some(media) = dl.map(|d| d.replace("&amp;", "&")) else {
        if h.contains("alert-info") && h.contains("Reddit is limiting") {
            bail!("Reddit is currently limiting access on RapidSave. Please try again later.");
        }
        bail!("Could not extract media download link from RapidSave.");
    };
    if let Ok(p) = url::Url::parse(&media) {
        if p.host_str().is_some_and(|h| h.ends_with("reddit.com")) {
            bail!("This post contains an image gallery or text (RapidSave only supports Reddit video downloads).");
        }
    }
    let title = cap1(re!(r#"(?i)class="text-center">([^<]+)</p>"#), &h)
        .or_else(|| cap1(re!(r"(?is)<h2>(.*?)</h2>"), &h))
        .or_else(|| cap1(re!(r"(?is)<strong>(.*?)</strong>"), &h))
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .or_else(|| cap1(re!(r"comments/[^/]+/([^/?#]+)"), &clean).map(|s| dec(&s.replace('_', " "))))
        .unwrap_or("Reddit Media".into());
    let mut thumb = [
        re!(r#"(?i)<video[^>]+poster="([^">]+)""#),
        re!(r#"(?i)<img[^>]+class="[^"]*thumbnail[^"]*"[^>]+src="([^">]+)""#),
        re!(r#"(?i)<img[^>]+src="([^">]*(?:preview\.redd\.it|external-preview\.redd\.it|i\.redd\.it|thumbs\.redditmedia\.com)[^">]*)""#),
        re!(r#"(?i)<meta[^>]+property="og:image"[^>]+content="([^">]+)""#),
    ]
    .iter()
    .find_map(|r| cap1(r, &h))
    .map(|t| {
        let t = t.replace("&amp;", "&");
        if t.starts_with('/') { format!("https://rapidsave.com{t}") } else { t }
    })
    .filter(|t| !t.contains("logo") && !t.contains("icon") && !t.contains("placeholder"));
    if thumb.is_none() {
        thumb = http::get(format!("https://www.reddit.com/oembed?url={}", enc(&clean))).ua(CHROME_DESKTOP_UA).json().ok().and_then(|o| js(&o, "/thumbnail_url"));
    }
    let audio = url::Url::parse(&media).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "audio_url").map(|(_, v)| v.into_owned())).filter(|a| a.starts_with("http"));
    let img = re!(r"(?i)\.(jpe?g|png|webp|gif)").is_match(&media);
    let mut dls = vec![MediaItem::new(if img { "image" } else { "video" }, media).quality(if img { "HD Image" } else { "HD Video (with Audio)" }).thumb(thumb.clone())];
    if let Some(a) = audio {
        dls.push(MediaItem::new("audio", a).quality("Audio Track").ext("mp4"));
    }
    Ok(MediaInfo::new(title, dls, url).thumb(thumb))
}

// ---------------- TeraBox ----------------

pub fn terabox(url: &str) -> Result<MediaInfo> {
    let clean = extract_clean_url(url);
    let d = http::post("https://sechno.com/api/terabox")
        .ua(CHROME_DESKTOP_UA)
        .header("Referer", "https://sechno.com/tools/terabox-downloader")
        .json_body(&json!({ "url": clean }))
        .name("TeraBox (Sechno)")
        .json()?;
    if !truthy(d.get("success")) {
        let e = js(&d, "/error").unwrap_or_default();
        if e.contains("105") {
            bail!("The TeraBox link is invalid, expired, or deleted (errno 105).");
        }
        bail!("{}", if e.is_empty() { "Failed to resolve TeraBox link via Sechno.".into() } else { e });
    }
    let files: Vec<&Value> = jarr(&d, "/files").iter().filter(|f| !truthy(f.get("isDir")) && (js(f, "/downloadUrl").is_some() || js(f, "/streamUrl").is_some())).collect();
    if files.is_empty() {
        bail!("No downloadable files found in TeraBox share.");
    }
    let fthumb = |f: &Value| {
        js(f, "/thumbUrl")
            .or_else(|| js(f, "/thumbnail"))
            .or_else(|| js(f, "/thumbs/url3"))
            .or_else(|| js(f, "/thumbs/url2"))
            .or_else(|| js(f, "/thumbs/url1"))
            .or_else(|| re!(r"(?i)\.(jpe?g|png|webp|gif)").is_match(&js(f, "/filename").unwrap_or_default()).then(|| js(f, "/downloadUrl")).flatten())
    };
    let size = |f: &Value| js(f, "/sizeFormatted").or_else(|| js(f, "/size").map(|s| format!("{s} B"))).unwrap_or_default();
    let mut dl = vec![];
    let mut title = js(&d, "/title").unwrap_or("TeraBox Shared Files".into());
    if files.len() == 1 {
        let f = files[0];
        let name = js(f, "/filename");
        if let Some(n) = &name {
            title = n.clone();
        }
        if let Some(u) = js(f, "/downloadUrl") {
            let s = size(f);
            let mut it = MediaItem::new("file", u).quality(if s.is_empty() { "Direct Download".into() } else { format!("Direct Download ({s})") }).thumb(fthumb(f));
            it.filename = name.clone();
            dl.push(it);
        }
        if let Some(u) = js(f, "/streamUrl") {
            let mut it = MediaItem::new("video", u).quality("Fast Stream (m3u8)").thumb(fthumb(f));
            it.filename = name;
            dl.push(it);
        }
    } else {
        for (i, f) in files.iter().enumerate() {
            let name = js(f, "/filename").unwrap_or(format!("File_{}", i + 1));
            let label = format!("{:02}. {name}", i + 1);
            let (u, q) = match js(f, "/downloadUrl") {
                Some(u) => (u, size(f)),
                None => (js(f, "/streamUrl").unwrap(), "Stream".into()),
            };
            let mut it = MediaItem::new(label, u).quality(q).thumb(fthumb(f));
            it.filename = Some(name);
            dl.push(it);
        }
    }
    let thumb = files.iter().find_map(|f| fthumb(f));
    Ok(MediaInfo::new(title, dl, url).thumb(thumb))
}

// ---------------- SoundCloud ----------------

const SC_DEFAULT_CLIENT: &str = "Hpp4j7peQTPimFlKMjTX3y3mK2946b7y";
static SC_CLIENT: Lazy<Mutex<Option<(String, i64)>>> = Lazy::new(|| Mutex::new(None));

pub fn soundcloud_client_id() -> String {
    if let Some((c, t)) = SC_CLIENT.lock().unwrap().clone() {
        if now_ms() - t < 3_600_000 {
            return c;
        }
    }
    let mut found = None;
    if let Ok(h) = http::get("https://soundcloud.com").ua(CHROME_DESKTOP_UA).name("SoundCloud").text() {
        let srcs: Vec<String> = re!(r#"(?i)<script[^>]+src=["']([^"']*sndcdn\.com[^"']+)["']"#).captures_iter(&h).map(|c| c[1].to_string()).collect();
        for s in srcs.iter().rev().take(5) {
            if let Ok(j) = http::get(s).ua(CHROME_DESKTOP_UA).name("SoundCloud Asset").text() {
                if let Some(id) = cap1(re!(r#"client_id[:=]["']([a-zA-Z0-9]{32})["']"#), &j) {
                    found = Some(id);
                    break;
                }
            }
        }
    }
    let id = found.unwrap_or(SC_DEFAULT_CLIENT.into());
    *SC_CLIENT.lock().unwrap() = Some((id.clone(), now_ms()));
    id
}

/// Direct stream URL for one api-v2 track object.
pub fn soundcloud_stream(track: &Value, client: &str) -> Option<String> {
    let tr = jarr(track, "/media/transcodings");
    let prog: Vec<&Value> = tr.iter().filter(|t| js(t, "/format/protocol").as_deref() == Some("progressive")).collect();
    let ordered: Vec<&Value> = if prog.is_empty() { tr.iter().collect() } else { prog };
    for t in ordered {
        let Some(u) = js(t, "/url") else { continue };
        if let Ok(s) = http::get(format!("{u}?client_id={client}")).ua(CHROME_DESKTOP_UA).name("SoundCloud Stream").json() {
            if let Some(su) = js(&s, "/url") {
                return Some(su);
            }
        }
    }
    None
}

pub fn soundcloud(url: &str) -> Result<MediaInfo> {
    let mut clean = url.trim().split('?').next().unwrap_or("").to_string();
    if re!(r"(?i)^https?://on\.soundcloud\.com/").is_match(&clean) {
        if let Ok(r) = http::get(&clean).ua(CHROME_DESKTOP_UA).send() {
            if !r.url.contains("on.soundcloud.com") {
                clean = r.url.split('?').next().unwrap_or("").to_string();
            }
        }
    }
    let client = soundcloud_client_id();
    let d = http::get(format!("https://api-v2.soundcloud.com/resolve?url={}&client_id={client}", enc(&clean))).ua(CHROME_DESKTOP_UA).name("SoundCloud").json()?;
    if js(&d, "/title").is_none() && d.get("media").is_none() {
        bail!("Could not resolve SoundCloud track metadata.");
    }
    let thumb = js(&d, "/artwork_url").or_else(|| js(&d, "/user/avatar_url")).map(|t| t.replace("-large.", "-t500x500."));
    let author = js(&d, "/user/username").or_else(|| js(&d, "/user/name")).unwrap_or("SoundCloud Artist".into());
    let s = soundcloud_stream(&d, &client).ok_or_else(|| anyhow!("No downloadable audio stream found for this track."))?;
    let m3u8 = s.contains(".m3u8");
    let item = MediaItem::new("MP3", s).thumb(thumb.clone()).ext(if m3u8 { "mp3" } else { "mp3" });
    Ok(MediaInfo::new(js(&d, "/title").unwrap_or("SoundCloud Track".into()), vec![item], url).author(author).thumb(thumb))
}

// ---------------- Weibo ----------------

const WEIBO_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

fn weibo_item(kind: &str, u: &str, thumb: &str) -> MediaItem {
    MediaItem::new(kind, https(u)).thumb(Some(thumb.to_string())).header("Referer", "https://weibo.com/")
}

pub fn weibo_post_id(raw: &str) -> Option<String> {
    let u = url::Url::parse(raw.trim()).ok()?;
    let parts: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    if (parts.first() == Some(&"detail") || parts.first() == Some(&"status")) && parts.len() > 1 {
        return Some(parts[1].into());
    }
    if parts.len() >= 2 && parts[0].chars().all(|c| c.is_ascii_digit()) {
        return Some(parts[1].into());
    }
    parts.last().map(|s| s.to_string())
}

/// Builds a MediaInfo from an m.weibo.cn status object (also used by the profile feed).
pub fn weibo_from_status(status: &Value, src: &str) -> Result<MediaInfo> {
    let has_own = status.get("page_info").is_some() || !jarr(status, "/pics").is_empty();
    let ms = if has_own { status } else { status.get("retweeted_status").unwrap_or(status) };
    let mut dl: Vec<MediaItem> = vec![];
    let mut thumb = String::new();
    let mut seen = std::collections::HashSet::new();
    let pi = ms.get("page_info");
    if let Some(pi) = pi.filter(|p| p.get("media_info").is_some() || p.get("urls").is_some()) {
        thumb = js(pi, "/page_pic/url").or_else(|| js(pi, "/page_pic")).unwrap_or_default();
        let c = [
            (js(pi, "/urls/mp4_720p_mp4").or_else(|| js(pi, "/media_info/mp4_720p_mp4")), "720p"),
            (js(pi, "/media_info/mp4_hd_url").or_else(|| js(pi, "/urls/mp4_hd_mp4")), "HD"),
            (js(pi, "/media_info/stream_url_hd"), "HD Stream"),
            (js(pi, "/media_info/mp4_sd_url").or_else(|| js(pi, "/urls/mp4_ld_mp4")), "SD"),
            (js(pi, "/media_info/stream_url"), "Stream"),
        ];
        for (u, q) in c {
            if let Some(u) = u.filter(|u| seen.insert(u.clone())) {
                dl.push(weibo_item("MP4", &u, &thumb).quality(q));
            }
        }
    }
    for p in jarr(ms, "/pics") {
        let Some(raw) = js(p, "/large/url").or_else(|| js(p, "/url")) else {
            continue;
        };
        let pu = https(&raw);
        let tu = https(&js(p, "/url").unwrap_or(pu.clone()));
        if seen.insert(pu.clone()) {
            if thumb.is_empty() {
                thumb = tu.clone();
            }
            dl.push(weibo_item("PHOTO", &pu, &tu));
        }
    }
    if dl.is_empty() {
        bail!("No video or photo found in this Weibo post.");
    }
    let title =
        Some(strip_html(&js(status, "/text").unwrap_or_default())).filter(|t| !t.is_empty()).or_else(|| pi.and_then(|p| js(p, "/content2").or_else(|| js(p, "/title")))).unwrap_or("Weibo Post".into());
    Ok(MediaInfo::new(title, dl, src).author(js(status, "/user/screen_name").unwrap_or("Weibo".into())).thumb(Some(thumb)))
}

pub fn weibo(url: &str) -> Result<MediaInfo> {
    if let Some(oid) = url::Url::parse(url.trim()).ok().and_then(|u| cap1(re!(r"/(?:tv/show|show)/(\d+:\d+)"), u.path())) {
        let data = format!("data={}", enc(&json!({"Component_Play_Playinfo": {"oid": oid}}).to_string()));
        let tv = http::post(format!("https://h5.video.weibo.com/api/component?page={}", enc(&format!("/show/{oid}"))))
            .ua(WEIBO_UA)
            .header("Accept", "application/json, text/plain, */*")
            .header("Referer", format!("https://h5.video.weibo.com/show/{oid}"))
            .header("Origin", "https://h5.video.weibo.com")
            .body("application/x-www-form-urlencoded", data)
            .name("Weibo TV")
            .json()?;
        let pi = tv.pointer("/data/Component_Play_Playinfo").ok_or_else(|| anyhow!("Weibo TV video requires login or is unavailable."))?;
        let thumb = https(&js(pi, "/cover_image").unwrap_or_default());
        let mut dl = vec![];
        if let Some(urls) = pi.get("urls").and_then(|u| u.as_object()) {
            for (label, u) in urls {
                if let Some(u) = u.as_str().filter(|s| !s.is_empty()) {
                    let u = https(u);
                    if !dl.iter().any(|d: &MediaItem| d.url == u) {
                        dl.push(weibo_item("MP4", &u, &thumb).quality(label.clone()));
                    }
                }
            }
        }
        if dl.is_empty() {
            bail!("No video stream found for this Weibo TV link.");
        }
        let title = Some(strip_html(&js(pi, "/title").unwrap_or_default())).filter(|t| !t.is_empty()).unwrap_or("Weibo TV Video".into());
        return Ok(MediaInfo::new(title, dl, url).author(js(pi, "/author").or_else(|| js(pi, "/nickname")).unwrap_or("Weibo".into())).thumb(Some(thumb)));
    }
    let id = weibo_post_id(url).ok_or_else(|| anyhow!("Could not extract Weibo post ID from URL."))?;
    let api =
        http::get(format!("https://m.weibo.cn/statuses/show?id={}", enc(&id))).ua(WEIBO_UA).header("Referer", "https://m.weibo.cn/").header("X-Requested-With", "XMLHttpRequest").name("Weibo").json();
    let status = match api {
        Ok(j) if j.get("ok").and_then(|o| o.as_i64()) == Some(1) => j["data"].clone(),
        other => {
            let h = http::get(format!("https://m.weibo.cn/detail/{}", enc(&id))).ua(WEIBO_UA).header("Referer", "https://m.weibo.cn/").name("Weibo").text()?;
            let parsed = cap1(re!(r"(?s)var\s+\$render_data\s*=\s*(\[.*?\])\[0\]"), &h).and_then(|m| serde_json::from_str::<Value>(&m).ok()).and_then(|v| v.pointer("/0/status").cloned());
            match (parsed, other) {
                (Some(s), _) => s,
                (None, Ok(j)) => bail!("{}", js(&j, "/msg").unwrap_or("Could not fetch Weibo post data.".into())),
                (None, Err(e)) => return Err(e),
            }
        }
    };
    weibo_from_status(&status, url)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn weibo_ids() {
        assert_eq!(weibo_post_id("https://m.weibo.cn/detail/4950000000000000").as_deref(), Some("4950000000000000"));
        assert_eq!(weibo_post_id("https://weibo.com/123456/AbCdEf").as_deref(), Some("AbCdEf"));
        let st = serde_json::json!({"text":"<a>hi</a>","pics":[{"url":"http://p/s.jpg","large":{"url":"http://p/l.jpg"}}]});
        let m = weibo_from_status(&st, "s").unwrap();
        assert_eq!(m.downloads[0].url, "https://p/l.jpg");
        assert_eq!(m.title, "hi");
    }
}
