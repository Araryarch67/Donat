//! Port of src-scrapers/youtube.js: ytmp3.gg (convert1s), ytmp3.mobi worker, playlist parsing.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};
use std::thread::sleep;
use std::time::Duration;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

pub const WORKER: &str = "https://fancy-sea-5d3d.holy-breeze-fec5.workers.dev";
const SCRAPE_KEY: &str = "ytmp3_6ef65ed9e4361dc8865b690eea2ca4623b7fdaa9759db3b904e8fc6d0b62e31a";
const RESOLVE_KEY: &str = "ytmp3_572dd96834f5c4a575b198d63e1df13e0caf73667c6fdfe39dc6160fb4246b55";

pub fn video_id(url: &str) -> Option<String> {
    cap1(re!(r#"(?i)(?:youtube\.com/(?:[^/]+/.+/|(?:v|e(?:mbed)?|shorts|live)/|.*[?&]v=)|youtu\.be/)([^"&?/\s]{11})"#), url)
}

fn gg_headers(r: http::Req) -> http::Req {
    r.header("Origin", "https://media.ytmp3.gg").header("Referer", "https://media.ytmp3.gg/").ua(CHROME_UA).header("Accept", "application/json, text/plain, */*")
}

fn mobi_headers(r: http::Req) -> http::Req {
    r.header("Origin", "https://ytmp3.gl").header("Referer", "https://ytmp3.gl/").ua(CHROME_UA).header("Accept", "application/json, text/plain, */*")
}

/// convert1s job: returns (download url, quality) after polling. `cancel` stops polling early.
pub fn convert1s(watch_url: &str, format: &str, quality: &str, cancel: &dyn Fn() -> bool) -> Option<(String, String)> {
    let body = json!({
        "url": watch_url, "os": "macos",
        "output": {"type": if format == "mp4" {"video"} else {"audio"}, "format": format, "quality": quality},
        "audio": {"bitrate": "128k"}
    });
    let conv = gg_headers(http::post("https://hub.convert1s.com/api/download")).json_body(&body).name("ytmp3.gg Convert").json().ok()?;
    if truthy(conv.get("error")) {
        return None;
    }
    let status_url = js(&conv, "/statusUrl")?;
    // Poll every 0.8 s for about 45 s: short videos are often ready in a second or two.
    for _ in 0..56 {
        if cancel() {
            return None;
        }
        sleep(Duration::from_millis(800));
        let Ok(p) = gg_headers(http::get(&status_url)).name("ytmp3.gg Status").json() else {
            continue;
        };
        match p.get("status").and_then(|s| s.as_str()) {
            Some("completed") => {
                if let Some(u) = js(&p, "/downloadUrl") {
                    return Some((u, js(&conv, "/selectedQuality").unwrap_or(quality.into())));
                }
            }
            Some("error") | Some("failed") => return None,
            _ => {}
        }
    }
    None
}

fn fix_worker_url(mut u: String) -> String {
    if u.starts_with("//") {
        u = format!("https:{u}");
    }
    if u.starts_with('/') {
        u = format!("{WORKER}{u}");
    }
    u
}

/// ytmp3.mobi worker conversion with progress polling.
pub fn mobi(id: &str, format: &str, resolve_key: bool, cancel: &dyn Fn() -> bool, progress: &dyn Fn(usize)) -> Option<String> {
    let key = if resolve_key { RESOLVE_KEY } else { SCRAPE_KEY };
    let init = mobi_headers(http::get(format!("{WORKER}/?m=i&k={key}&v={id}&f={format}&_={}", now_ms()))).name("ytmp3.mobi Init").json().ok()?;
    if truthy(init.get("error")) {
        return None;
    }
    let mut dl = js(&init, "/downloadURL");
    let prog_url = js(&init, "/progressURL");
    if init.get("status").and_then(|s| s.as_str()) == Some("progress") {
        if let Some(pu) = prog_url {
            for attempt in 0..56 {
                if cancel() {
                    return None;
                }
                sleep(Duration::from_millis(800));
                let Ok(p) = mobi_headers(http::get(format!("{pu}&_={}", now_ms()))).name("ytmp3.mobi Progress").json() else {
                    break;
                };
                if truthy(p.get("error")) {
                    break;
                }
                if p.get("status").and_then(|s| s.as_str()) == Some("download") {
                    if let Some(u) = js(&p, "/downloadURL") {
                        dl = Some(u);
                        break;
                    }
                }
                if let Some(u) = js(&p, "/downloadURL") {
                    dl = Some(u);
                }
                progress(attempt + 1);
                if p.get("progress").and_then(|x| x.as_i64()).unwrap_or(0) >= 3 {
                    break;
                }
            }
        }
    }
    dl.map(fix_worker_url)
}

fn oembed(id: &str) -> (String, String) {
    let mut title = "YouTube Video".to_string();
    let mut thumb = format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg");
    if let Ok(o) = http::get(format!("https://www.youtube.com/oembed?url=https://www.youtube.com/watch?v={id}&format=json")).name("YouTube Oembed").json() {
        if let Some(t) = js(&o, "/title") {
            title = t;
        }
        if let Some(t) = js(&o, "/thumbnail_url") {
            thumb = t;
        }
    }
    (title, thumb)
}

/// Items for the yt-dlp engine: one per quality, fetched by `download::ytdlp_download`.
fn ytdlp_items(watch: &str) -> Vec<MediaItem> {
    let mut v: Vec<MediaItem> = ["best", "1080", "720", "480"]
        .iter()
        .map(|q| MediaItem::new(if *q == "best" { "MP4 Best".to_string() } else { format!("MP4 {q}p") }, format!("ytdlp:{watch}|||{q}")).ext("mp4"))
        .collect();
    v.push(MediaItem::new("M4A Audio", format!("ytdlp:{watch}|||audio")).ext("m4a"));
    v
}

/// source: "gg" | "mobi" | "ytdlp" | "auto".
pub fn scrape(url: &str, source: &str) -> Result<MediaInfo> {
    let vid = video_id(url);
    let pl = cap1(re!(r#"(?i)[?&]list=([^"&?/\s]+)"#), url);
    if vid.is_none() && pl.is_none() {
        bail!("Invalid YouTube URL");
    }
    if let Some(p) = &pl {
        if vid.is_none() || url.contains("/playlist") {
            return playlist(p, url);
        }
    }
    let id = vid.unwrap();
    let watch = format!("https://www.youtube.com/watch?v={id}");
    let (title, thumb) = oembed(&id);
    let never = || false;
    // Conversions run in parallel: each one polls for up to ~45 s, so in a row they took minutes.
    let gg = || -> Option<Vec<MediaItem>> {
        let jobs = [("mp4", "720p"), ("mp4", "360p"), ("mp3", "")];
        let results: Vec<Option<(String, String)>> = std::thread::scope(|sc| {
            let hs: Vec<_> = jobs.iter().map(|(f, q)| sc.spawn(|| convert1s(&watch, f, q, &never))).collect();
            hs.into_iter().map(|h| h.join().ok().flatten()).collect()
        });
        let mut dl: Vec<MediaItem> = vec![];
        for ((f, _), r) in jobs.iter().zip(results) {
            let Some((u, sq)) = r else { continue };
            let label = if *f == "mp4" { format!("MP4 {sq}") } else { "MP3".into() };
            // Short or low-res videos give the same file for 720p and 360p.
            if !dl.iter().any(|d| d.kind == label) {
                dl.push(MediaItem::new(label, u));
            }
        }
        (!dl.is_empty()).then_some(dl)
    };
    let mobi_all = || -> Option<Vec<MediaItem>> {
        let (mp4, mp3) = std::thread::scope(|sc| {
            let a = sc.spawn(|| mobi(&id, "mp4", false, &never, &|_| {}));
            let b = sc.spawn(|| mobi(&id, "mp3", false, &never, &|_| {}));
            (a.join().ok().flatten(), b.join().ok().flatten())
        });
        let mut dl = vec![];
        if let Some(u) = mp4 {
            dl.push(MediaItem::new("MP4", u));
        }
        if let Some(u) = mp3 {
            dl.push(MediaItem::new("MP3", u));
        }
        (!dl.is_empty()).then_some(dl)
    };
    if source == "ytdlp" {
        if crate::deps::ytdlp_asset().is_none() {
            bail!("yt-dlp only runs in the desktop app. Pick another server.");
        }
        if !crate::deps::ytdlp_installed() {
            bail!("yt-dlp is not installed. Install it in Settings › Diagnostics, or pick another server.");
        }
        return Ok(MediaInfo::new(title, ytdlp_items(&watch), &watch).thumb(Some(thumb)));
    }
    let dl = match source {
        "mobi" => mobi_all(),
        "gg" => gg(),
        // Auto: both servers at once; server 1 wins when both work, server 2 is ready if it fails.
        _ => std::thread::scope(|sc| {
            let backup = sc.spawn(mobi_all);
            gg().or_else(|| backup.join().ok().flatten())
        }),
    }
    // Both servers failed: yt-dlp, when installed, is the last resort.
    .or_else(|| crate::deps::ytdlp_installed().then(|| ytdlp_items(&watch)))
    .ok_or_else(|| anyhow!("Failed to get download links. Try again."))?;
    Ok(MediaInfo::new(title, dl, &watch).thumb(Some(thumb)))
}

fn text_of(v: &Value, base: &str) -> Option<String> {
    js(v, &format!("{base}/runs/0/text")).or_else(|| js(v, &format!("{base}/simpleText")))
}

fn extract_items(v: &Value, seen: &mut std::collections::HashSet<String>, out: &mut Vec<(String, String, String, String)>) {
    match v {
        Value::Object(m) => {
            if let Some(p) = m.get("playlistVideoRenderer") {
                let id = js(p, "/videoId").unwrap_or_default();
                let title = text_of(p, "/title").unwrap_or_default();
                let author = js(p, "/shortBylineText/runs/0/text").unwrap_or_default();
                let thumb = jlast(p, "/thumbnail/thumbnails").and_then(|t| js(t, "/url")).unwrap_or(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
                if !id.is_empty() && !title.is_empty() && seen.insert(id.clone()) {
                    out.push((id, title, author, thumb));
                }
                return;
            }
            if let Some(l) = m.get("lockupViewModel") {
                let id = js(l, "/contentId").or_else(|| js(l, "/rendererContext/commandContext/onTap/innertubeCommand/watchEndpoint/videoId")).unwrap_or_default();
                let title = js(l, "/metadata/lockupMetadataViewModel/title/content").unwrap_or_default();
                let author = js(l, "/metadata/lockupMetadataViewModel/metadata/contentMetadataViewModel/metadataRows/0/metadataParts/0/text/content").unwrap_or_default();
                let thumb = jlast(l, "/contentImage/thumbnailViewModel/image/sources").and_then(|t| js(t, "/url")).unwrap_or(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg"));
                if !id.is_empty() && !title.is_empty() && seen.insert(id.clone()) {
                    out.push((id, title, author, thumb));
                }
                return;
            }
            for (k, child) in m {
                if k != "onTap" && k != "serviceTrackingParams" && k != "clickTrackingParams" {
                    extract_items(child, seen, out);
                }
            }
        }
        Value::Array(a) => a.iter().for_each(|c| extract_items(c, seen, out)),
        _ => {}
    }
}

fn playlist(id: &str, source: &str) -> Result<MediaInfo> {
    let html = http::get(format!("https://www.youtube.com/playlist?list={id}"))
        .ua(CHROME_DESKTOP_UA)
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Cookie", "SOCS=CAESEwgDEgk2MTc4OTU0NzQaAmVuIAEaBgiA_LyaBg; CONSENT=PENDING+999")
        .name("YouTube Playlist")
        .text()?;
    let mut data: Option<Value> = None;
    if let Some(i) = html.find("ytInitialData = ") {
        let start = i + "ytInitialData = ".len();
        if let Some(end) = html[start..].find("</script>") {
            let raw = html[start..start + end].trim().trim_end_matches(';');
            data = serde_json::from_str(raw).ok();
        }
    }
    let data = data.ok_or_else(|| anyhow!("Failed to extract YouTube playlist. The playlist might be private or unavailable."))?;
    for a in jarr(&data, "/alerts") {
        if js(a, "/alertRenderer/type").as_deref() == Some("ERROR") {
            if let Some(t) = text_of(a, "/alertRenderer/text") {
                bail!("YouTube: {t}");
            }
        }
    }
    let prim = "/sidebar/playlistSidebarRenderer/items/0/playlistSidebarPrimaryInfoRenderer";
    let sec = "/sidebar/playlistSidebarRenderer/items/1/playlistSidebarSecondaryInfoRenderer";
    let title = js(&data, "/metadata/playlistMetadataRenderer/title")
        .or_else(|| text_of(&data, &format!("{prim}/title")))
        .or_else(|| text_of(&data, "/header/playlistHeaderRenderer/title"))
        .unwrap_or("YouTube Playlist".into());
    let author = text_of(&data, &format!("{sec}/videoOwner/videoOwnerRenderer/title")).or_else(|| text_of(&data, "/header/playlistHeaderRenderer/ownerText")).unwrap_or_default();
    let mut seen = Default::default();
    let mut tracks = vec![];
    extract_items(&data, &mut seen, &mut tracks);
    if tracks.is_empty() {
        bail!("No playable tracks found in YouTube playlist. It may be private or empty.");
    }
    let n = tracks.len();
    let downloads = tracks
        .iter()
        .enumerate()
        .map(|(i, (id, t, a, _))| {
            let (t, a) = (strip_html(t), strip_html(a));
            let label = if a.is_empty() { t } else { format!("{a} - {t}") };
            MediaItem::new(format!("{}{label} [MP3]", num_prefix(i, n)), format!("youtube_resolve:{id}|||mp3|||128")).ext("mp3")
        })
        .collect();
    let full_title = if author.is_empty() { format!("{} (Playlist)", strip_html(&title)) } else { format!("{} - {} (Playlist)", strip_html(&author), strip_html(&title)) };
    Ok(MediaInfo::new(full_title, downloads, source).thumb(Some(tracks[0].3.clone())))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ids() {
        assert_eq!(video_id("https://youtu.be/dQw4w9WgXcQ").as_deref(), Some("dQw4w9WgXcQ"));
        assert_eq!(video_id("https://www.youtube.com/shorts/abcdefghijk?x").as_deref(), Some("abcdefghijk"));
        assert_eq!(video_id("https://m.youtube.com/watch?feature=x&v=abcdefghijk").as_deref(), Some("abcdefghijk"));
    }
    #[test]
    fn playlist_walk() {
        let d = serde_json::json!({"a":[{"playlistVideoRenderer":{"videoId":"v1","title":{"runs":[{"text":"T1"}]}}},
            {"lockupViewModel":{"contentId":"v2","metadata":{"lockupMetadataViewModel":{"title":{"content":"T2"}}}}},
            {"playlistVideoRenderer":{"videoId":"v1","title":{"simpleText":"dup"}}}]});
        let mut seen = Default::default();
        let mut out = vec![];
        extract_items(&d, &mut seen, &mut out);
        assert_eq!(out.len(), 2);
    }
}
