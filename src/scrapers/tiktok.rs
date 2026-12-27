//! Port of src-scrapers/tiktok.js: cookies (direct HD), TikWM photo posts, TikTokIO, TikDownloader.

use anyhow::{Result, anyhow, bail};
use once_cell::sync::Lazy;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::RwLock;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

const TIKTOK_DESKTOP_UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";
const COOKIE_DOMAINS: [&str; 3] = ["tiktok", "byteoversea", "ibytedtos"];
const SCOPE_KEYS: [&str; 3] = ["webapp.video-detail", "webapp.photo-detail", "webapp.detail"];

static RAW_COOKIES: Lazy<RwLock<String>> = Lazy::new(|| RwLock::new(String::new()));

#[derive(Clone, Debug, Default)]
pub struct Cookies {
    pub map: BTreeMap<String, String>,
}

impl Cookies {
    pub fn count(&self) -> usize {
        self.map.len()
    }
    pub fn header(&self) -> String {
        self.map.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    }
    pub fn chain_token(&self) -> String {
        self.map.get("tt_chain_token").cloned().unwrap_or_default()
    }
    fn merge_set_cookie(&mut self, set: &str) {
        self.map.extend(parse_header_cookies(set));
    }
}

fn is_tiktok_domain(d: &str) -> bool {
    let d = d.to_lowercase();
    COOKIE_DOMAINS.iter().any(|x| d.contains(x))
}

fn pick(entries: Vec<(String, String, bool)>) -> BTreeMap<String, String> {
    let scoped: Vec<_> = entries.iter().filter(|e| e.2).cloned().collect();
    let chosen = if scoped.is_empty() { entries } else { scoped };
    chosen.into_iter().map(|(n, v, _)| (n, v)).collect()
}

fn parse_json_cookies(t: &str) -> Option<BTreeMap<String, String>> {
    if !t.starts_with('[') {
        return None;
    }
    let arr: Vec<Value> = serde_json::from_str(t).ok()?;
    let mut entries = vec![];
    for it in arr {
        let Some(name) = it.get("name").and_then(|n| n.as_str()).map(|s| s.trim().to_string()) else {
            continue;
        };
        let Some(val) = it.get("value") else { continue };
        if name.is_empty() {
            continue;
        }
        let v = match val {
            Value::String(s) => s.trim().to_string(),
            o => o.to_string(),
        };
        let matched = it.get("domain").and_then(|d| d.as_str()).map(is_tiktok_domain).unwrap_or(true);
        entries.push((name, v, matched));
    }
    if entries.is_empty() { None } else { Some(pick(entries)) }
}

fn parse_netscape_cookies(t: &str) -> Option<BTreeMap<String, String>> {
    let mut entries = vec![];
    for raw in t.lines() {
        let mut line = raw.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(r) = line.strip_prefix("#HttpOnly_") {
            line = r;
        } else if line.starts_with('#') {
            continue;
        }
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 7 {
            continue;
        }
        let name = parts[5].trim();
        if name.is_empty() {
            continue;
        }
        entries.push((name.to_string(), parts[6].trim().to_string(), is_tiktok_domain(parts[0])));
    }
    if entries.is_empty() { None } else { Some(pick(entries)) }
}

fn parse_header_cookies(t: &str) -> BTreeMap<String, String> {
    let cleaned = re!(r"(?i)^cookie\s*:\s*").replace(t, "").replace("\r\n", "; ").replace('\n', "; ");
    let mut map = BTreeMap::new();
    for part in cleaned.split(';') {
        if let Some(idx) = part.find('=') {
            if idx == 0 {
                continue;
            }
            let name = part[..idx].trim();
            if !name.is_empty() && !name.contains(char::is_whitespace) {
                map.insert(name.to_string(), part[idx + 1..].trim().to_string());
            }
        }
    }
    map
}

/// Accepts JSON export, Netscape cookies.txt, or a raw `Cookie:` header.
pub fn parse_cookies(raw: &str) -> Cookies {
    let t = raw.trim();
    if t.is_empty() {
        return Cookies::default();
    }
    let map = parse_json_cookies(t).or_else(|| parse_netscape_cookies(t)).unwrap_or_else(|| parse_header_cookies(t));
    Cookies { map }
}

/// Stores cookies for this process; returns the parsed cookie count.
pub fn set_cookies(raw: &str) -> usize {
    *RAW_COOKIES.write().unwrap() = raw.trim().to_string();
    parse_cookies(raw).count()
}

/// Imported cookies for this process, else the WebView login jar.
pub fn cookies() -> Cookies {
    let raw = RAW_COOKIES.read().unwrap().clone();
    if !raw.is_empty() {
        return parse_cookies(&raw);
    }
    Cookies { map: crate::cookies::get(crate::platform::Platform::TikTok).into_iter().map(|c| (c.name, c.value)).collect() }
}

fn strip_stray_quotes(u: &str) -> String {
    let mut s = u.trim().to_string();
    while s.len() >= 2 && ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\''))) {
        s = s[1..s.len() - 1].trim().to_string();
    }
    s.trim_matches(|c: char| c == '\'' || c == '"' || c.is_whitespace()).to_string()
}

fn infer_quality(height: i64, gear: &str, idx: usize) -> String {
    let g = gear.to_lowercase();
    let q = if g.contains("1080") || height >= 1080 {
        "1080p"
    } else if g.contains("720") || height >= 720 {
        "720p"
    } else if g.contains("540") || height >= 540 {
        "540p"
    } else if g.contains("480") || height >= 480 {
        "480p"
    } else if idx == 0 {
        "1080p"
    } else {
        "720p"
    };
    q.into()
}

pub fn extract_item_struct(data: &Value) -> Result<Value> {
    let scope = data.get("__DEFAULT_SCOPE__").filter(|s| s.is_object()).ok_or_else(|| anyhow!("itemStruct not found in universal data."))?;
    for k in SCOPE_KEYS {
        if let Some(item) = scope.get(k).and_then(|x| x.pointer("/itemInfo/itemStruct")).filter(|i| i.is_object()) {
            return Ok(item.clone());
        }
    }
    bail!("itemStruct not found in standard paths.")
}

pub fn collect_video_urls(item: &Value, tt_token: &str) -> Vec<(String, String)> {
    let video = item.get("video").cloned().unwrap_or(Value::Null);
    let vh = video.get("height").and_then(|h| h.as_i64()).unwrap_or(0);
    let mut cands: Vec<(String, String)> = vec![];
    for (i, b) in jarr(&video, "/bitrateInfo").iter().enumerate() {
        let list = b.pointer("/PlayAddr/UrlList").or_else(|| b.pointer("/PlayAddr/urlList"));
        let h = b.pointer("/PlayAddr/Height").and_then(|h| h.as_i64()).unwrap_or(vh);
        let q = infer_quality(h, b.get("GearName").and_then(|g| g.as_str()).unwrap_or(""), i);
        for u in list.and_then(|l| l.as_array()).into_iter().flatten() {
            if let Some(s) = u.as_str().filter(|s| s.starts_with("http")) {
                cands.push((s.into(), q.clone()));
            }
        }
    }
    for (idx, key) in ["playAddr", "downloadAddr"].iter().enumerate() {
        if let Some(s) = video.get(*key).and_then(|v| v.as_str()).filter(|s| s.starts_with("http")) {
            cands.push((s.into(), infer_quality(vh, "", idx)));
        }
    }
    let token = enc(tt_token);
    let mut resolved: Vec<(String, String)> = cands.into_iter().map(|(u, q)| (if token.is_empty() { u } else { u.replace("tt_chain_token", &token) }, q)).collect();
    resolved.sort_by_key(|(u, _)| if u.contains("/aweme/v1/play/") { 0 } else { 1 });
    let mut seen = std::collections::HashSet::new();
    resolved.retain(|(u, _)| seen.insert(u.clone()));
    resolved
}

pub fn collect_image_urls(item: &Value) -> Vec<String> {
    let mut urls = vec![];
    for im in jarr(item, "/imagePost/images") {
        for key in ["imageURL", "displayImage", "thumbnail"] {
            let list = im.get(key).and_then(|x| x.get("urlList").or_else(|| x.get("UrlList")));
            if let Some(s) = list.and_then(|l| l.get(0)).and_then(|s| s.as_str()) {
                if !urls.contains(&s.to_string()) {
                    urls.push(s.to_string());
                }
                break;
            }
        }
    }
    urls
}

fn resolve_path(clean: &str, cookie: &str) -> String {
    if re!(r"/(video|photo)/").is_match(clean) {
        return clean.to_string();
    }
    let req = if cookie.is_empty() { http::head(clean) } else { http::get(clean).header("Cookie", cookie) };
    match req.ua(TIKTOK_DESKTOP_UA).name("TikTokResolve").send() {
        Ok(r) => r.url,
        Err(_) => clean.to_string(),
    }
}

/// TikTok leaves the post data out of /photo/<id> pages; /video/<id> has it for photo posts too.
fn data_page(page: &str) -> String {
    page.replacen("/photo/", "/video/", 1)
}

fn scrape_with_cookies(clean: &str, source: &str) -> Result<MediaInfo> {
    let mut session = cookies();
    if session.count() == 0 {
        bail!("TikTok cookies not configured. Import cookies.txt in Settings or pass --cookies cookies.txt.");
    }
    let page = resolve_path(clean, &session.header()).split('?').next().unwrap_or("").to_string();
    let id = cap1(re!(r"/(?:video|photo)/(\d+)"), &page).ok_or_else(|| anyhow!("No /video/<id> or /photo/<id> found in URL: {page}"))?;
    let page = data_page(&page);
    let mut data = None;
    let mut last_len = 0;
    for attempt in 1..=3 {
        let res = http::get(&page)
            .ua(TIKTOK_DESKTOP_UA)
            .header("Cookie", session.header())
            .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8")
            .header("Accept-Language", "en-US,en;q=0.9")
            .name("TikTokCookies")
            .send()?;
        let sc = res.cookies();
        if !sc.is_empty() {
            session.merge_set_cookie(&sc);
        }
        let html = res.text();
        last_len = html.len();
        if let Some(j) = cap1(re!(r#"(?is)<script\s+id="__UNIVERSAL_DATA_FOR_REHYDRATION__"\s+type="application/json">(.*?)</script>"#), &html) {
            if let Ok(v) = serde_json::from_str::<Value>(&j) {
                data = Some(v);
                break;
            }
        }
        if attempt < 3 {
            std::thread::sleep(std::time::Duration::from_millis(1500 * attempt));
        }
    }
    let data = data.ok_or_else(|| anyhow!("__UNIVERSAL_DATA_FOR_REHYDRATION__ missing after 3x (last html {last_len}b). Retry later or re-export cookies from a logged-in browser."))?;
    let item = extract_item_struct(&data).map_err(|e| if !data.to_string().contains(&id) { anyhow!("itemStruct not found in universal data.") } else { e })?;
    let headers = vec![
        ("Cookie".to_string(), session.header()),
        ("Referer".to_string(), page.clone()),
        ("Origin".to_string(), "https://www.tiktok.com".to_string()),
        ("User-Agent".to_string(), TIKTOK_DESKTOP_UA.to_string()),
    ];
    let images = collect_image_urls(&item);
    // A photo post's "video" is only its slideshow sound, never something to save as MP4.
    let videos = if images.is_empty() { collect_video_urls(&item, &session.chain_token()) } else { vec![] };
    let mut downloads: Vec<MediaItem> = videos.iter().take(4).enumerate().map(|(i, (u, q))| MediaItem::new(q.clone(), u.clone()).mirror(i > 0).with_headers(&headers)).collect();
    downloads.extend(images.iter().map(|u| MediaItem::new("PHOTO", u.clone()).with_headers(&headers)));
    if let Some(m) = js(&item, "/music/playUrl").filter(|m| m.starts_with("http")) {
        downloads.push(MediaItem::new("MP3", m).with_headers(&headers));
    }
    if downloads.is_empty() {
        bail!("No downloadable video or photo URL found via cookies.");
    }
    let title = js(&item, "/desc").map(|d| d.trim().to_string()).filter(|d| !d.is_empty()).unwrap_or("TikTok Content".into());
    let thumb = js(&item, "/video/originCover").or_else(|| js(&item, "/video/cover")).or_else(|| js(&item, "/video/dynamicCover")).or_else(|| images.first().cloned());
    Ok(MediaInfo::new(title, downloads, source).author(js(&item, "/author/uniqueId").or_else(|| js(&item, "/author/nickname")).unwrap_or("TikTok User".into())).thumb(thumb))
}

/// Photo / live-photo posts via TikWM. `Ok(None)` means "not a photo post, use normal servers".
fn tikwm_photo(clean: &str, source: &str) -> Result<Option<MediaInfo>> {
    let resolved = resolve_path(clean, "");
    if resolved.contains("/video/") {
        return Ok(None);
    }
    let Ok(json) = http::post("https://www.tikwm.com/api/").ua(CHROME_UA).form(&[("url", clean), ("hd", "1")]).name("TikWM").json() else {
        return Ok(None);
    };
    if json.get("code").and_then(|c| c.as_i64()) != Some(0) {
        return Ok(None);
    }
    let d = &json["data"];
    let lives = jarr(d, "/live_images");
    let images = jarr(d, "/images");
    if !lives.iter().any(|v| truthy(Some(v))) && images.is_empty() {
        return Ok(None);
    }
    let mut downloads = vec![];
    for i in 0..lives.len().max(images.len()) {
        if let Some(l) = lives.get(i).and_then(|v| v.as_str()).filter(|s| !s.is_empty()) {
            downloads.push(MediaItem::new("MP4", l));
        } else if let Some(im) = images.get(i).and_then(|v| v.as_str()) {
            downloads.push(MediaItem::new("PHOTO", im));
        }
    }
    if let Some(m) = js(d, "/music_info/play").or_else(|| js(d, "/music")) {
        downloads.push(MediaItem::new("MP3", m));
    }
    let thumb = images.first().and_then(|v| v.as_str()).map(String::from).or_else(|| js(d, "/cover"));
    Ok(Some(MediaInfo::new(js(d, "/title").unwrap_or("TikTok Photo".into()), downloads, source).author(js(d, "/author/unique_id").unwrap_or("TikTok User".into())).thumb(thumb)))
}

fn tikdownloader(clean: &str, source: &str) -> Result<MediaInfo> {
    let res = http::post("https://tikdownloader.io/api/ajaxSearch")
        .ua(CHROME_UA)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Origin", "https://tikdownloader.io")
        .header("Referer", "https://tikdownloader.io/id")
        .form(&[("q", clean), ("vt", "id")])
        .name("TikDownloader")
        .send()?;
    let t = res.text();
    if t.trim().starts_with('<') {
        bail!("TikDownloader returned an HTML error page (blocked or rate-limited).");
    }
    let json: Value = serde_json::from_str(t.trim()).map_err(|_| anyhow!("TikDownloader returned an invalid response format."))?;
    if json.get("status").and_then(|s| s.as_str()) != Some("ok") || json.get("data").is_none() {
        bail!("{}", js(&json, "/msg").unwrap_or("TikDownloader extraction failed.".into()));
    }
    let html = json["data"].as_str().unwrap_or("").to_string();
    let title = cap1(re!(r#"(?is)<div[^>]*class=["']clearfix["'][^>]*>.*?<h3[^>]*>(.*?)</h3>"#), &html)
        .or_else(|| cap1(re!(r"(?is)<h3[^>]*>(.*?)</h3>"), &html))
        .map(|t| decode_html_entities(strip_tags(&t).trim()))
        .unwrap_or("TikTok Content".into());
    let thumb = cap1(re!(r#"(?is)<div[^>]*class=["']image-tik[^"']*["'][^>]*>.*?<img[^>]+src=["']([^"']+)["']"#), &html)
        .or_else(|| cap1(re!(r#"(?i)<img[^>]+src=["']([^"']+)["']"#), &html))
        .map(|t| decode_html_entities(&t));
    let author = cap1(re!(r"@([^/]+)"), clean).unwrap_or("TikTok User".into());
    let mut dl: Vec<MediaItem> = vec![];
    for c in re!(r#"(?is)<a[^>]+href=["']([^"']+)["'][^>]*class=["'][^"']*tik-button-dl[^"']*["'][^>]*>(.*?)</a>"#).captures_iter(&html) {
        let href = decode_html_entities(&c[1]);
        let bt = strip_tags(&c[2]).trim().to_lowercase();
        if bt.contains("mp4 hd") || bt.contains("hd") {
            dl.push(MediaItem::new("1080p", href));
        } else if bt.contains("mp4 [1]") || bt.contains("without watermark") || (bt.contains("mp4") && !dl.iter().any(|d| d.kind == "720p")) {
            dl.push(MediaItem::new("720p", href));
        } else if bt.contains("mp4 [2]") {
            dl.push(MediaItem::new("720p", href).mirror(true));
        } else if bt.contains("mp3") || bt.contains("audio") {
            dl.push(MediaItem::new("MP3", href));
        } else if bt.contains("photo") || bt.contains("foto") || bt.contains("image") {
            dl.push(MediaItem::new("PHOTO", href));
        }
    }
    for m in re!(r#"(?is)<div[^>]*class=["'][^"']*(?:image-item|photo-item)[^"']*["'][^>]*>.*?</div>"#).find_iter(&html) {
        let it = m.as_str();
        let a = cap1(re!(r#"(?i)href=["']([^"']+)["']"#), it).filter(|h| h != "#");
        let p = a.or_else(|| cap1(re!(r#"(?i)src=["']([^"']+)["']"#), it));
        if let Some(p) = p.map(|p| decode_html_entities(&p)) {
            if !dl.iter().any(|d| d.url == p) {
                dl.push(MediaItem::new("PHOTO", p));
            }
        }
    }
    if dl.is_empty() {
        bail!("No download links found from TikDownloader.");
    }
    let pri = |k: &str| match k {
        "1080p" => 1,
        "720p" => 2,
        "PHOTO" => 3,
        "MP3" => 4,
        _ => 99,
    };
    dl.sort_by_key(|d| pri(&d.kind));
    Ok(MediaInfo::new(title, dl, source).author(author).thumb(thumb))
}

fn tiktokio(clean: &str, source: &str) -> Result<MediaInfo> {
    let res = http::post("https://tiktokio.com/api-tik/html")
        .ua(CHROME_UA)
        .header("Origin", "https://tiktokio.com")
        .header("Referer", "https://tiktokio.com/")
        .json_body(&serde_json::json!({"vid": clean, "prefix": "tiktokio.com"}))
        .name("TikTokIO")
        .send()?;
    let html = res.text();
    if html.is_empty() || html.contains("Please paste a valid link") || html.contains("Error") {
        bail!("Invalid link or failed to fetch data from tiktokio.");
    }
    let fix = |s: &str| s.replace("&#38;", "&").replace("&amp;", "&");
    let title = cap1(re!(r"(?is)<h3[^>]*>(.*?)</h3>"), &html).map(|t| decode_html_entities(strip_tags(&t).trim())).unwrap_or("TikTok Content".into());
    let thumb = cap1(re!(r#"(?i)<img[^>]+src=["']([^"']+)["'][^>]*>"#), &html).map(|t| fix(&t));
    let slideshow = html.contains("class=\"images-grid\"") || html.contains("class=\"image-item\"");
    let author = cap1(re!(r"@([^/]+)"), clean).unwrap_or("Unknown".into());
    let mut dl: Vec<MediaItem> = vec![];
    if slideshow {
        for m in re!(r#"(?is)<div[^>]*class=["'][^"']*image-item[^"']*["'][^>]*>.*?</div>"#).find_iter(&html) {
            let s = m.as_str();
            let p = cap1(re!(r#"(?i)href=["']([^"']+)"#), s).filter(|h| h != "#").or_else(|| cap1(re!(r#"(?i)src=["']([^"']+)"#), s));
            if let Some(p) = p.map(|p| fix(&p)) {
                if !dl.iter().any(|d| d.url == p) {
                    dl.push(MediaItem::new("PHOTO", p));
                }
            }
        }
        for m in re!(r"(?is)<a.*?</a>").find_iter(&html) {
            let tag = m.as_str();
            let low = tag.to_lowercase();
            if tag.contains("download-btn-purple") || low.contains("mp3") || low.contains("music") {
                if let Some(h) = cap1(re!(r#"(?i)href=["']([^"']+)"#), tag).filter(|h| h != "#").map(|h| fix(&h)) {
                    if !dl.iter().any(|d| d.url == h) {
                        dl.push(MediaItem::new("MP3", h));
                    }
                }
            }
        }
    } else {
        let mut vc = 0;
        for m in re!(r"(?is)<a.*?</a>").find_iter(&html) {
            let tag = m.as_str();
            if !tag.contains("download-btn") {
                continue;
            }
            let Some(href) = cap1(re!(r#"(?i)href=["']([^"']+)"#), tag).filter(|h| h != "#").map(|h| fix(&h)) else {
                continue;
            };
            let inner = strip_tags(tag).trim().to_lowercase();
            if inner.contains("download watermark") && !inner.contains("without") {
                continue;
            }
            let is_mp3 = inner.contains("mp3") || inner.contains("music") || tag.contains("download-btn-purple");
            let is_video = !is_mp3 && (inner.contains("without watermark") || tag.contains("download-btn-blue") || tag.contains("download-btn-green"));
            if is_video {
                vc += 1;
                let is_hd = tag.contains("download-btn-green") || inner.contains("(hd)") || inner.contains("1080");
                let has = |k: &str| dl.iter().any(|d| d.kind == k);
                let label = if is_hd {
                    if has("1080p") { format!("VIDEO {vc}") } else { "1080p".into() }
                } else if vc == 1 {
                    "720p".into()
                } else if !has("1080p") {
                    "1080p".into()
                } else if !has("720p") {
                    "720p".into()
                } else {
                    format!("VIDEO {vc}")
                };
                if !dl.iter().any(|d| d.url == href) {
                    dl.push(MediaItem::new(label, href).mirror(vc > 1));
                }
            } else if is_mp3 && !dl.iter().any(|d| d.url == href) {
                dl.push(MediaItem::new("MP3", href));
            }
        }
    }
    if dl.is_empty() {
        bail!("No download links found.");
    }
    Ok(MediaInfo::new(title, dl, source).author(author).thumb(thumb))
}

/// Validates/normalizes the URL; source = "auto" | "cookies" | "tiktokio" | "tikdownloader".
pub fn scrape(url: &str, source: &str) -> Result<MediaInfo> {
    let mut clean = extract_clean_url(&strip_stray_quotes(url)).split('?').next().unwrap_or("").to_string();
    if clean.contains("tt.site") {
        if let Ok(r) = http::get(&clean).name("TikTokUnshortener").send() {
            if ["ec/mall", "cart_item", "tts_mercurius"].iter().any(|s| r.url.contains(s)) {
                bail!("This link points to a TikTok Shop / Mall cart page, not a video or photo post.");
            }
            if r.url != clean {
                clean = r.url.split('?').next().unwrap_or("").to_string();
            }
        }
    }
    let bare = clean.trim_end_matches('/');
    if ["https://www.tiktok.com", "http://www.tiktok.com", "https://tiktok.com"].contains(&bare) {
        bail!("This link does not point to a TikTok video or photo post (non-media page).");
    }
    if !re!(r"https://(?:m|www|vm|vt|lite)?\.?tiktok\.com/((?:.*\b(?:(?:usr|v|embed|user|video|photo)/|\?shareId=|&item_id=)(\d+))|\w+)").is_match(&clean) {
        bail!("Must be a valid tiktok url.");
    }
    match source {
        "cookies" | "direct" => return scrape_with_cookies(&clean, url),
        "auto" if cookies().count() > 0 => {
            if let Ok(r) = scrape_with_cookies(&clean, url) {
                return Ok(r);
            }
        }
        _ => {}
    }
    if let Ok(Some(p)) = tikwm_photo(&clean, url) {
        return Ok(p);
    }
    match source {
        "tikdownloader" => tikdownloader(&clean, url),
        "tiktokio" => tiktokio(&clean, url),
        _ => tiktokio(&clean, url).or_else(|e1| tikdownloader(&clean, url).map_err(|e2| anyhow!("{e1} / {e2}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn photo_posts_load_from_the_video_page() {
        assert_eq!(data_page("https://www.tiktok.com/@a/photo/72"), "https://www.tiktok.com/@a/video/72");
        assert_eq!(data_page("https://www.tiktok.com/@a/video/72"), "https://www.tiktok.com/@a/video/72");
    }
    #[test]
    fn cookie_formats() {
        let net = "# Netscape\n.tiktok.com\tTRUE\t/\tTRUE\t0\tsessionid\tabc\n.google.com\tTRUE\t/\tTRUE\t0\tg\tx\n#HttpOnly_.tiktok.com\tTRUE\t/\tTRUE\t0\ttt_chain_token\ttok";
        let c = parse_cookies(net);
        assert_eq!(c.count(), 2);
        assert_eq!(c.chain_token(), "tok");
        let j = r#"[{"name":"a","value":"1","domain":".tiktok.com"},{"name":"b","value":2}]"#;
        assert_eq!(parse_cookies(j).header(), "a=1; b=2");
        assert_eq!(parse_cookies("Cookie: x=1; y=2").count(), 2);
    }
    #[test]
    fn item_struct() {
        let d = serde_json::json!({"__DEFAULT_SCOPE__":{"webapp.video-detail":{"itemInfo":{"itemStruct":{
            "desc":"hi","video":{"height":0,"playAddr":"https://v/aweme/v1/play/?a=tt_chain_token","bitrateInfo":[{"GearName":"normal_720","PlayAddr":{"UrlList":["https://b/1"]}}]},
            "imagePost":{"images":[{"imageURL":{"urlList":["https://i/1"]}}]}}}}}});
        let it = extract_item_struct(&d).unwrap();
        let v = collect_video_urls(&it, "T K");
        assert_eq!(v[0].0, "https://v/aweme/v1/play/?a=T%20K");
        assert_eq!(v[1].1, "720p");
        assert_eq!(collect_image_urls(&it), vec!["https://i/1"]);
    }
}
