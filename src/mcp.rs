//! MCP server over stdio (`donat mcp`): newline-delimited JSON-RPC 2.0 so AI agents
//! can inspect links, browse profiles and download media. Logs go to stderr only.

use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use crate::download;
use crate::model::MediaInfo;
use crate::platform::{self, ALL, Platform};
use crate::profiles;
use crate::store::{self, Config};

const PROTOCOL: &str = "2025-06-18";

fn tools() -> Value {
    let plats: Vec<&str> = ALL.iter().map(|p| p.id()).collect();
    json!([
        {"name": "list_platforms", "description": "List supported platforms, their URL patterns, server choices, profile-feed support and whether a login session is saved.",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "inspect_media", "description": "Scrape a media URL (post, video, track, album, document) and return its title and the numbered list of downloadable items. Does not download.",
         "inputSchema": {"type": "object", "properties": {
            "url": {"type": "string", "description": "Link to the post/video/track."},
            "server": {"type": "string", "enum": ["auto", "server1", "server2", "cookies"], "default": "auto"}}, "required": ["url"]}},
        {"name": "download_media", "description": "Download items from a media URL to the user's download folder. Without `items` it picks the best default (first video, all photos, or every track). Returns saved file paths.",
         "inputSchema": {"type": "object", "properties": {
            "url": {"type": "string"},
            "items": {"type": "array", "items": {"type": "integer"}, "description": "1-based item numbers from inspect_media."},
            "audio_only": {"type": "boolean", "description": "Prefer the audio/MP3 item."},
            "photos_as_pdf": {"type": "boolean", "description": "Merge downloaded photos into one PDF."},
            "server": {"type": "string", "enum": ["auto", "server1", "server2", "cookies"], "default": "auto"},
            "output_dir": {"type": "string", "description": "Override folder (absolute path)."}}, "required": ["url"]}},
        {"name": "list_profile", "description": "Look up a user/channel/artist on a platform and list its posts (newest first) with URLs and thumbnails. Pass `cursor` from a previous result for the next page.",
         "inputSchema": {"type": "object", "properties": {
            "platform": {"type": "string", "enum": plats},
            "username": {"type": "string", "description": "Username, @handle, ID or profile URL."},
            "cursor": {"type": "string"}}, "required": ["platform", "username"]}},
        {"name": "download_profile", "description": "Download the latest posts of a user (up to `max`, default 10, hard limit 200).",
         "inputSchema": {"type": "object", "properties": {
            "platform": {"type": "string", "enum": plats},
            "username": {"type": "string"},
            "max": {"type": "integer", "minimum": 1, "maximum": 200, "default": 10},
            "kinds": {"type": "array", "items": {"type": "string", "enum": ["video", "photo", "album", "audio", "post"]}, "description": "Only these post kinds."},
            "audio_only": {"type": "boolean"}}, "required": ["platform", "username"]}},
        {"name": "login", "description": "Open a browser window on the user's screen so THEY can log in to a platform; cookies are saved when they close it. Only call when the user asks or a result says login is required.",
         "inputSchema": {"type": "object", "properties": {"platform": {"type": "string", "enum": plats}, "start_url": {"type": "string", "description": "Optional page to open instead (e.g. a SharePoint share link)."}}, "required": ["platform"]}},
        {"name": "history", "description": "Recent downloads (newest first).",
         "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer", "default": 20}, "platform": {"type": "string"}}}}
    ])
}

fn summarize(info: &MediaInfo) -> Value {
    json!({
        "platform": info.platform, "server": info.server, "title": info.title, "author": info.author,
        "thumbnail": info.thumbnail, "source_url": info.source_url,
        "items": info.downloads.iter().enumerate().map(|(i, d)| json!({
            "n": i + 1, "label": d.display_title(), "kind": d.kind, "quality": d.quality, "ext": d.ext, "mirror": d.is_mirror
        })).collect::<Vec<_>>()
    })
}

fn platform_arg(a: &Value) -> Result<Platform> {
    let id = a["platform"].as_str().ok_or_else(|| anyhow!("missing platform"))?;
    Platform::from_id(id).ok_or_else(|| anyhow!("unknown platform '{id}'"))
}

/// Default pick (same as CLI `-y`): audio item if asked, else every photo/track, else the first non-mirror item.
pub fn default_pick(info: &MediaInfo, audio_only: bool) -> Vec<usize> {
    let d = &info.downloads;
    if audio_only {
        if let Some(i) = d.iter().position(|x| x.is_audio()) {
            return vec![i];
        }
    }
    let tracks: Vec<usize> = (0..d.len()).filter(|i| d[*i].is_track()).collect();
    if tracks.len() > 1 {
        return tracks;
    }
    let photos: Vec<usize> = (0..d.len()).filter(|i| d[*i].is_image() && !d[*i].kind.to_lowercase().contains("cover")).collect();
    let videos: Vec<usize> = (0..d.len()).filter(|i| !d[*i].is_image() && !d[*i].is_audio()).collect();
    if !photos.is_empty() && videos.is_empty() {
        return photos;
    }
    // Carousel with videos and photos: everything that is not a mirror/audio duplicate.
    let labelled: Vec<usize> = (0..d.len()).filter(|i| crate::re!(r"(?i)^(video|photo) \d+$").is_match(&d[*i].kind)).collect();
    if labelled.len() > 1 {
        return labelled;
    }
    d.iter().position(|x| !x.is_mirror && !x.is_audio()).or(Some(0)).filter(|_| !d.is_empty()).into_iter().collect()
}

/// Resolution written in an item's labels, as the short side in pixels ("1080p", "1280x720", "HD").
/// 0 = not stated; negative = a copy worth less than an unlabelled one.
fn resolution(d: &crate::model::MediaItem) -> i64 {
    let t = format!("{} {}", d.kind, d.quality.as_deref().unwrap_or("")).to_lowercase();
    if t.contains("watermark") && !t.contains("without watermark") || t.contains("stream") {
        return -1;
    }
    if crate::re!(r"\bbest\b").is_match(&t) {
        return i64::MAX;
    }
    if let Some(c) = crate::re!(r"(\d{3,5})\s*[x×]\s*(\d{3,5})").captures(&t) {
        return c[1].parse::<i64>().unwrap_or(0).min(c[2].parse().unwrap_or(0));
    }
    if let Some(c) = crate::re!(r"(\d{3,4})\s*p\b").captures(&t) {
        return c[1].parse().unwrap_or(0);
    }
    [(r"\b(8k)\b", 4320), (r"\b(4k|uhd)\b", 2160), (r"\b(2k|qhd)\b", 1440), (r"\b(fhd|full hd)\b", 1080), (r"\bhd\b", 720), (r"\bsd\b", 480)]
        .iter()
        .find(|(re, _)| regex::Regex::new(re).unwrap().is_match(&t))
        .map_or(0, |(_, v)| *v)
}

/// Every photo, video or track of a post once, each in its best resolution ("Download all").
pub fn best_pick(info: &MediaInfo) -> Vec<usize> {
    let d = &info.downloads;
    let base = default_pick(info, false);
    if d.iter().filter(|x| x.is_track()).count() > 1 {
        return base;
    }
    let visible = |i: &usize| !d[*i].is_audio() && !d[*i].kind.to_lowercase().contains("cover");
    let videos: Vec<usize> = (0..d.len()).filter(|i| visible(i) && !d[*i].is_image()).collect();
    let photos: Vec<usize> = (0..d.len()).filter(|i| visible(i) && d[*i].is_image()).collect();
    if videos.is_empty() && photos.is_empty() {
        // Songs: the audio, not its cover art.
        return d.iter().position(|x| x.is_audio()).map_or(base, |i| vec![i]);
    }
    // Copies of one video or photo share a thumbnail (or have none) and differ in resolution.
    // Without any resolution to compare, equal labels ("MP4", "MP4") are separate files of a carousel.
    let best_of = |items: &[usize]| -> Vec<usize> {
        let mut groups: Vec<(Option<&str>, Vec<usize>)> = vec![];
        for &i in items {
            let key = d[i].thumbnail.as_deref();
            match groups.iter_mut().find(|g| g.0 == key) {
                Some(g) => g.1.push(i),
                None => groups.push((key, vec![i])),
            }
        }
        let mut out = vec![];
        for (_, g) in groups {
            let plain = g.iter().all(|i| resolution(&d[*i]) == 0);
            if plain && g.iter().all(|i| d[*i].is_image() || matches!(d[*i].kind.as_str(), "MP4" | "VIDEO") || crate::re!(r"(?i)^video \d+$").is_match(&d[*i].kind)) {
                out.extend(g.into_iter().filter(|i| d[*i].is_image() || !d[*i].is_mirror));
            } else {
                // First wins a tie; a mirror only wins with a higher resolution.
                out.extend(g.into_iter().rev().max_by_key(|i| (resolution(&d[*i]), !d[*i].is_mirror)));
            }
        }
        out
    };
    let mut out = best_of(&videos);
    // Next to a video, photos count only where a post can mix both; elsewhere they are its cover.
    let numbered = photos.iter().any(|i| crate::re!(r"(?i)^photo \d+$").is_match(&d[*i].kind));
    if videos.is_empty() || numbered || matches!(info.platform.as_str(), "Instagram" | "Threads") || (info.platform == "TikTok" && videos.iter().all(|i| resolution(&d[*i]) == 0)) {
        out.extend(best_of(&photos));
    }
    out.sort_unstable();
    if out.is_empty() { base } else { out }
}

pub fn download_selected(info: &MediaInfo, picks: &[usize], cfg: &Config, as_pdf: bool) -> (Vec<PathBuf>, Vec<String>) {
    let items: Vec<_> = picks.iter().filter_map(|i| info.downloads.get(*i).cloned()).collect();
    let cancel = AtomicBool::new(false);
    let res = download::download_many(info, &items, cfg, None, &cancel, &|_, _| {});
    let (mut ok, mut errs) = (vec![], vec![]);
    for (it, r) in items.iter().zip(res) {
        match r {
            Ok(Some(p)) => ok.push(p),
            Ok(None) => errs.push(format!("{}: skipped (file exists)", it.display_title())),
            Err(e) => errs.push(format!("{}: {e}", it.display_title())),
        }
    }
    if as_pdf {
        let imgs: Vec<PathBuf> = ok.iter().filter(|p| crate::files::media_kind(p) == "image").cloned().collect();
        if imgs.len() > 0 {
            let out = imgs[0].with_file_name(format!("{}.pdf", download::sanitize_title(&info.title, cfg.clean_filename)));
            match crate::pdf::images_to_pdf(&imgs, &out) {
                Ok(()) => ok.push(out),
                Err(e) => errs.push(format!("PDF: {e}")),
            }
        }
    }
    (ok, errs)
}

fn call(name: &str, a: &Value) -> Result<Value> {
    let mut cfg = Config::load();
    cfg.apply_net();
    match name {
        "list_platforms" => Ok(json!(
            ALL.iter()
                .map(|p| json!({
                    "id": p.id(), "name": p.name(), "urls": p.domains(),
                    "servers": p.servers().iter().map(|(id, l)| json!({"id": id, "label": l})).collect::<Vec<_>>(),
                    "profile_feed": format!("{:?}", profiles::access(*p)), "profile_input": profiles::input_hint(*p),
                    "logged_in": crate::cookies::logged_in(*p)
                }))
                .collect::<Vec<_>>()
        )),
        "inspect_media" => {
            let url = a["url"].as_str().ok_or_else(|| anyhow!("missing url"))?;
            let p = platform::detect(url);
            let server = a["server"].as_str().map(String::from).unwrap_or_else(|| p.map(|p| cfg.server_for(p.id())).unwrap_or("auto".into()));
            Ok(summarize(&crate::scrapers::scrape(url, &server)?))
        }
        "download_media" => {
            let url = a["url"].as_str().ok_or_else(|| anyhow!("missing url"))?;
            if let Some(d) = a["output_dir"].as_str() {
                cfg.download_dir = d.into();
            }
            let info = crate::scrapers::scrape(url, a["server"].as_str().unwrap_or("auto"))?;
            let picks: Vec<usize> = match a["items"].as_array() {
                Some(v) => v.iter().filter_map(|x| x.as_u64()).map(|x| x as usize - 1).filter(|i| *i < info.downloads.len()).collect(),
                None => default_pick(&info, a["audio_only"].as_bool().unwrap_or(false)),
            };
            if picks.is_empty() {
                return Err(anyhow!("No valid items selected (the link has {} items).", info.downloads.len()));
            }
            let (ok, errs) = download_selected(&info, &picks, &cfg, a["photos_as_pdf"].as_bool().unwrap_or(false));
            Ok(json!({"title": info.title, "saved": ok, "errors": errs}))
        }
        "list_profile" => {
            let p = platform_arg(a)?;
            let page = profiles::fetch(p, a["username"].as_str().unwrap_or(""), a["cursor"].as_str())?;
            Ok(json!({
                "profile": page.profile, "next_cursor": page.cursor,
                "posts": page.items.iter().map(|i| json!({"id": i.id, "url": i.url, "title": i.title, "kind": i.kind, "thumbnail": i.thumbnail, "duration": i.duration, "stats": i.stats, "direct_links": i.media.as_ref().map_or(0, |m| m.downloads.len())})).collect::<Vec<_>>()
            }))
        }
        "download_profile" => {
            let p = platform_arg(a)?;
            let user = a["username"].as_str().unwrap_or("");
            let max = a["max"].as_u64().unwrap_or(10).clamp(1, 200) as usize;
            let kinds: Vec<String> = a["kinds"].as_array().map(|k| k.iter().filter_map(|x| x.as_str().map(String::from)).collect()).unwrap_or_default();
            let audio = a["audio_only"].as_bool().unwrap_or(false);
            let (mut saved, mut errors, mut cursor, mut seen) = (vec![], vec![], None::<String>, 0usize);
            'outer: loop {
                let page = profiles::fetch(p, user, cursor.as_deref())?;
                for it in &page.items {
                    if seen >= max {
                        break 'outer;
                    }
                    if !kinds.is_empty() && !kinds.contains(&it.kind) {
                        continue;
                    }
                    seen += 1;
                    match profiles::item_media(p, it, &cfg.server_for(p.id())) {
                        Ok(info) => {
                            let (ok, errs) = download_selected(&info, &default_pick(&info, audio), &cfg, false);
                            saved.extend(ok);
                            errors.extend(errs.into_iter().map(|e| format!("{}: {e}", it.url)));
                        }
                        Err(e) => errors.push(format!("{}: {e}", it.url)),
                    }
                }
                match page.cursor {
                    Some(c) if !page.items.is_empty() => cursor = Some(c),
                    _ => break,
                }
            }
            Ok(json!({"posts_processed": seen, "saved": saved, "errors": errors}))
        }
        "login" => {
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            {
                let p = platform_arg(a)?;
                let n = crate::cookies::login(p, a["start_url"].as_str())?;
                Ok(json!({"platform": p.name(), "cookies_saved": n}))
            }
            #[cfg(any(target_os = "android", target_os = "ios"))]
            Err(anyhow!("Login windows are opened from the Donat app on mobile."))
        }
        "history" => {
            let lim = a["limit"].as_u64().unwrap_or(20) as usize;
            let plat = a["platform"].as_str().map(|s| s.to_lowercase());
            let h: Vec<_> = store::load_history().into_iter().filter(|e| plat.as_ref().is_none_or(|p| e.platform.to_lowercase() == *p)).take(lim).collect();
            Ok(json!(h))
        }
        _ => Err(anyhow!("unknown tool '{name}'")),
    }
}

fn handle(msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned();
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg.pointer("/params/protocolVersion").and_then(|v| v.as_str()).filter(|v| ["2024-11-05", "2025-03-26", PROTOCOL].contains(v)).unwrap_or(PROTOCOL),
            "capabilities": {"tools": {"listChanged": false}},
            "serverInfo": {"name": "donat", "title": "Donat media downloader", "version": crate::VERSION},
            "instructions": "Donat downloads media from social platforms. Use inspect_media before download_media to show the user what will be saved. Use list_profile to browse a user's posts. Files are saved to the user's configured Donat download folder."
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg.pointer("/params/name").and_then(|v| v.as_str()).unwrap_or("");
            let args = msg.pointer("/params/arguments").cloned().unwrap_or(json!({}));
            eprintln!("[donat-mcp] {name} {args}");
            // Tool failures are results with isError, not protocol errors.
            Ok(match call(name, &args) {
                Ok(v) => {
                    json!({"content": [{"type": "text", "text": serde_json::to_string_pretty(&v).unwrap()}], "structuredContent": if v.is_object() { v.clone() } else { json!({"result": v}) }, "isError": false})
                }
                Err(e) => {
                    json!({"content": [{"type": "text", "text": format!("Error: {e:#}")}], "isError": true})
                }
            })
        }
        m if m.starts_with("notifications/") => return None,
        _ => Err(json!({"code": -32601, "message": format!("Method not found: {method}")})),
    };
    let id = id?;
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

pub fn serve() -> Result<()> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout().lock();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(Value::Array(batch)) => {
                let r: Vec<Value> = batch.iter().filter_map(handle).collect();
                (!r.is_empty()).then(|| Value::Array(r))
            }
            Ok(m) => handle(&m),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": format!("Parse error: {e}")}})),
        };
        if let Some(r) = reply {
            writeln!(out, "{}", serde_json::to_string(&r)?)?;
            out.flush()?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol() {
        let r = handle(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18"}})).unwrap();
        assert_eq!(r["result"]["serverInfo"]["name"], "donat");
        assert!(handle(&json!({"jsonrpc":"2.0","method":"notifications/initialized"})).is_none());
        let t = handle(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
        assert!(t["result"]["tools"].as_array().unwrap().len() >= 7);
        let e = handle(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"inspect_media","arguments":{"url":"https://example.com/x"}}})).unwrap();
        assert_eq!(e["result"]["isError"], true);
        let m = handle(&json!({"jsonrpc":"2.0","id":4,"method":"nope"})).unwrap();
        assert_eq!(m["error"]["code"], -32601);
    }
    #[test]
    fn picks() {
        use crate::model::MediaItem;
        let i = MediaInfo::new("t", vec![MediaItem::new("MP4 HD", "a"), MediaItem::new("MP4", "b"), MediaItem::new("MP3", "c").ext("mp3")], "s");
        assert_eq!(default_pick(&i, false), vec![0]);
        assert_eq!(default_pick(&i, true), vec![2]);
        let p = MediaInfo::new("t", vec![MediaItem::new("PHOTO", "a"), MediaItem::new("PHOTO", "b")], "s");
        assert_eq!(default_pick(&p, false), vec![0, 1]);
    }
}

#[cfg(test)]
mod best_pick_tests {
    use super::*;
    use crate::model::MediaItem;

    fn pick(platform: &str, items: Vec<MediaItem>) -> Vec<usize> {
        let mut i = MediaInfo::new("t", items, "https://x");
        i.platform = platform.into();
        best_pick(&i)
    }
    fn m(k: &str) -> MediaItem {
        MediaItem::new(k, format!("https://x/{k}"))
    }

    #[test]
    fn picks_highest_resolution_once() {
        assert_eq!(pick("Facebook", vec![m("360p (SD)"), m("1080p (HD)"), m("720p (HD)")]), [1]);
        assert_eq!(pick("YouTube", vec![m("MP4 1080p"), m("MP4 Best"), m("M4A Audio")]), [1]);
        assert_eq!(pick("TikTok", vec![m("720p"), m("1080p").mirror(true), m("MP3")]), [1]);
        assert_eq!(pick("TikTok", vec![m("1080p"), m("1080p").mirror(true)]), [0]);
        assert_eq!(pick("Douyin", vec![m("MP4 (Watermark)"), m("MP4"), m("MP3")]), [1]);
        assert_eq!(pick("Weibo", vec![m("MP4").quality("SD"), m("MP4").quality("HD")]), [1]);
        assert_eq!(pick("Pixiv", vec![m("UGOIRA (MP4)"), m("UGOIRA (GIF)"), m("UGOIRA (ZIP)")]), [0]);
    }

    #[test]
    fn keeps_every_item_of_a_carousel() {
        let t = |k: &str, th: &str| m(k).thumb(Some(th.into()));
        assert_eq!(pick("Instagram", vec![m("MP4"), m("PHOTO"), m("PHOTO")]), [0, 1, 2]);
        assert_eq!(pick("Instagram", vec![m("Video 1"), m("Photo 2")]), [0, 1]);
        assert_eq!(pick("Instagram", vec![t("PHOTO", "a").quality("640x800"), t("PHOTO", "a").quality("1080x1350"), t("PHOTO", "b")]), [1, 2]);
        assert_eq!(pick("X (Twitter)", vec![t("640x360", "a"), t("1280x720", "a"), t("1920x1080", "b")]), [1, 2]);
        assert_eq!(pick("RedNote", vec![m("MP4"), m("PHOTO")]), [0]);
        assert_eq!(pick("TikTok", vec![m("PHOTO"), m("PHOTO"), m("MP3")]), [0, 1]);
        assert_eq!(pick("Spotify", vec![m("MP3"), m("Cover [HD]")]), [0]);
    }
}
