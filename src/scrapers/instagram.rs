//! Port of src-scrapers/instagram.js: InDown, direct embed JSON, FastDL (SnapSave-style packer).

use anyhow::{Result, bail};
use once_cell::sync::Lazy;
use scraper::{ElementRef, Html};
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Mutex;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

#[derive(Clone, Default)]
struct Token {
    exp: String,
    token: String,
    at: i64,
}

static FASTDL: Lazy<Mutex<Token>> = Lazy::new(Default::default);
static INDOWN: Lazy<Mutex<Token>> = Lazy::new(Default::default);

fn get_token(cache: &Mutex<Token>, page: &str, check_exp: bool) -> Option<Token> {
    let now = now_ms();
    {
        let c = cache.lock().unwrap();
        let exp: i64 = c.exp.parse().unwrap_or(0);
        if !c.token.is_empty() && now - c.at < 600_000 && (!check_exp || exp == 0 || now / 1000 < exp - 30) {
            return Some(c.clone());
        }
    }
    let html = http::get(page).name("Instagram Token").text().ok()?;
    let exp = cap1(re!(r#"k_exp\s*=\s*["']([^"']+)["']"#), &html)?;
    let token = cap1(re!(r#"k_token\s*=\s*["']([^"']+)["']"#), &html)?;
    let t = Token { exp, token, at: now };
    *cache.lock().unwrap() = t.clone();
    Some(t)
}

fn title_from(doc: Option<&Html>, clean: &str) -> String {
    let mut title = String::new();
    if let Some(doc) = doc {
        if let Some(el) = doc.q(".download-items__title, .card-title, .caption, .desc, .post-title, h3, h4, h5, p.card-text, .text-center > p") {
            let t = collapse_ws(&text(el));
            let l = t.to_lowercase();
            if t.chars().count() > 3 && !["download", "snapsave", "indown", "private"].iter().any(|w| l.contains(w)) {
                title = t;
            }
        }
        if title.is_empty() {
            for img in doc.qa(".download-items__thumb img, .card img, img") {
                let alt = collapse_ws(&attr(img, "alt").unwrap_or_default());
                let l = alt.to_lowercase();
                if alt.chars().count() > 3 && !["thumbnail", "instagram", "image", "video"].contains(&l.as_str()) && !l.contains("download") {
                    title = alt;
                    break;
                }
            }
        }
    }
    if title.is_empty() {
        let user = cap1(re!(r"(?i)instagram\.com/([A-Za-z0-9_.-]+)/(?:p|reel|reels|tv)/"), clean)
            .filter(|u| !["p", "reel", "reels", "tv", "stories", "share"].contains(&u.to_lowercase().as_str()))
            .map(|u| format!("@{u}"))
            .unwrap_or_default();
        let sc = cap1(re!(r"(?i)(?:p|reel|reels|tv)/([A-Za-z0-9_-]+)"), clean).unwrap_or_default();
        let kind = if clean.contains("/reel") {
            "Reel"
        } else if clean.contains("/tv/") {
            "Video"
        } else {
            "Post"
        };
        title = match (user.is_empty(), sc.is_empty()) {
            (false, false) => format!("{user} - Instagram {kind} ({sc})"),
            (false, true) => format!("{user} - Instagram {kind}"),
            (true, false) => format!("Instagram {kind} ({sc})"),
            _ => format!("Instagram {kind}"),
        };
    }
    truncate_title(&title, 90)
}

fn embed_direct(clean: &str) -> Option<MediaInfo> {
    let sc = cap1(re!(r"(?:p|reel|reels|tv)/([A-Za-z0-9_-]+)"), clean)?;
    let html = http::get(format!("https://www.instagram.com/p/{sc}/embed/captioned/"))
        .ua(SAFARI_MOBILE_UA)
        .header("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
        .name("Instagram Direct Embed")
        .text()
        .ok()?;
    let un = html.replace("\\\"", "\"").replace("\\\\", "\\");
    let idx = un.find("\"shortcode_media\":")? + "\"shortcode_media\":".len();
    let raw = balanced_object(un[idx..].trim_start())?;
    let media: Value = serde_json::from_str(raw).ok()?;
    let caption = js(&media, "/edge_media_to_caption/edges/0/node/text").unwrap_or("Instagram Media".into());
    let mut dl = vec![];
    let push = |n: &Value, dl: &mut Vec<MediaItem>| {
        if let Some(u) = js(n, "/video_url").or_else(|| js(n, "/display_url")) {
            let is_video = n.get("is_video").and_then(|v| v.as_bool()).unwrap_or(false);
            dl.push(MediaItem::new(if is_video { "MP4" } else { "PHOTO" }, u.clone()).thumb(js(n, "/display_url").or(Some(u))));
        }
    };
    let edges = jarr(&media, "/edge_sidecar_to_children/edges");
    if !edges.is_empty() {
        for e in edges {
            push(&e["node"], &mut dl);
        }
    } else {
        push(&media, &mut dl);
    }
    if dl.is_empty() {
        return None;
    }
    let thumb = dl[0].thumbnail.clone().or(Some(dl[0].url.clone()));
    Some(MediaInfo::new(caption.chars().take(80).collect::<String>(), dl, clean).thumb(thumb))
}

/// Classifies a link as image using URL/text and the JWT payload in `token=`.
fn is_image_link(href: &str, txt: &str) -> bool {
    let c = format!("{href} {txt}").to_uppercase();
    if ["PHOTO", "GAMBAR", "IMAGE", "ICON-DLIMAGE"].iter().any(|w| c.contains(w)) {
        return true;
    }
    if c.contains("VIDEO") || c.contains("ICON-DLVIDEO") {
        return false;
    }
    if let Some(tok) = cap1(re!(r"token=([A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)"), href) {
        if let Some(d) = tok.split('.').nth(1).and_then(b64_decode_str) {
            if re!(r#"(?i)\.(jpe?g|png|webp)(\?|"|$)"#).is_match(&d) {
                return true;
            }
            if re!(r#"(?i)\.(mp4|mkv|mov|webm)(\?|"|$)"#).is_match(&d) {
                return false;
            }
        }
    }
    re!(r"(?i)\.(jpe?g|png|webp)(\?|$)").is_match(href)
}

fn is_video_link(href: &str, txt: &str) -> bool {
    let u = txt.to_uppercase();
    if u.contains("VIDEO") || u.contains("MP4") || u.contains("REEL") {
        return true;
    }
    if ["PHOTO", "IMAGE", "GAMBAR", "FOTO"].iter().any(|w| u.contains(w)) {
        return false;
    }
    if let Some(tok) = cap1(re!(r"token=([A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+)"), href) {
        if let Some(d) = tok.split('.').nth(1).and_then(b64_decode_str) {
            if re!(r#"(?i)\.(mp4|mov|webm|mkv)(\?|"|$)"#).is_match(&d) {
                return true;
            }
            if re!(r#"(?i)\.(jpe?g|png|webp)(\?|"|$)"#).is_match(&d) {
                return false;
            }
        }
    }
    re!(r"(?i)\.(mp4|mov|webm)(\?|$)").is_match(href)
}

/// Pulls the HTML assigned to `innerHTML = "..."` out of an unpacked script.
fn extract_from_script(s: &str) -> String {
    for q in ['"', '\''] {
        let marker = format!("innerHTML = {q}");
        if let Some(i) = s.find(&marker) {
            let start = i + marker.len();
            if let Some(last) = s.rfind(q) {
                if last > start {
                    return js_unescape(&s[start..last]);
                }
            }
        }
    }
    if let (Some(a), Some(b)) = (s.find("<ul class="), s.rfind("</ul>")) {
        if b > a {
            return s[a..b + 5].to_string();
        }
    }
    String::new()
}

fn fastdl(clean: &str) -> Option<MediaInfo> {
    let tok = get_token(&FASTDL, "https://fastdl.to/en", false);
    let mut pairs = vec![("q", clean.to_string()), ("vt", "reel".into()), ("t", "media".into()), ("lang", "en".into()), ("v", "v2".into())];
    if let Some(t) = &tok {
        pairs.push(("k_exp", t.exp.clone()));
        pairs.push(("k_token", t.token.clone()));
    }
    let p: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let res = http::post("https://fastdl.to/api/ajaxSearch")
        .ua(CHROME_UA)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Origin", "https://fastdl.to")
        .header("Referer", "https://fastdl.to/en")
        .form(&p)
        .name("FastDL")
        .send()
        .ok()?;
    let raw = res.json_or_text();
    let mut content = match &raw {
        Value::Object(_) => js(&raw, "/data").unwrap_or_default(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    };
    if !content.trim_start().starts_with('<') && !content.is_empty() {
        let decoded = decode_snapsave(&content);
        let ex = extract_from_script(&decoded);
        content = if !ex.is_empty() {
            ex
        } else if decoded != content {
            decoded
        } else {
            extract_from_script(&content)
        };
    }
    if content.is_empty() {
        return None;
    }
    let doc = html(&content);
    let mut seen = HashSet::new();
    let mut dl: Vec<MediaItem> = vec![];
    let mut add = |href: &str, txt: &str, thumb: Option<String>, quality: Option<String>, dl: &mut Vec<MediaItem>| {
        let bad = ["snapsave.app", "fastdl.to", "indown.net", "play.google.com", "facebook.com"];
        if !href.starts_with("http") || bad.iter().any(|b| href.contains(b)) || !seen.insert(href.to_string()) {
            return;
        }
        let img = is_image_link(href, txt);
        let thumb = thumb.or_else(|| href.contains("rapidcdn.app").then(|| href.replace("/v2?", "/thumb?").replace("/download?", "/thumb?")));
        let mut it = MediaItem::new(if img { "PHOTO" } else { "MP4" }, href).thumb(thumb);
        it.quality = quality;
        dl.push(it);
    };
    let items = doc.qa(".download-box > li, .download-items, li");
    let scopes: Vec<Option<ElementRef>> = if items.is_empty() { vec![None] } else { items.into_iter().map(Some).collect() };
    for item in scopes {
        let q = |css: &str| match item {
            Some(e) => e.qa(css),
            None => doc.qa(css),
        };
        let thumb = q(".download-items__thumb img, img").first().and_then(|i| attr(*i, "data-src").or_else(|| attr(*i, "src")));
        for a in q("a.abutton, .download-items__btn a, a[href]") {
            let href = attr(a, "href").unwrap_or_default();
            let txt = format!("{} {}", attr(a, "title").unwrap_or_default(), text(a));
            add(&href, &txt, thumb.clone(), None, &mut dl);
        }
        for o in q("select option") {
            let val = attr(o, "value").unwrap_or_default();
            let label = text(o);
            let label = if label.is_empty() { "HD".to_string() } else { label };
            let quality = (!label.to_lowercase().contains("hd")).then(|| label.clone());
            add(&val, &label, thumb.clone(), quality, &mut dl);
        }
    }
    if dl.is_empty() {
        for c in re!(r#"(?i)href=\\?["'](http[^"'\\]+)\\?["']"#).captures_iter(&content) {
            add(&c[1], "Download", None, None, &mut dl);
        }
    }
    if dl.is_empty() {
        return None;
    }
    let thumb = dl[0].thumbnail.clone().or(Some(dl[0].url.clone()));
    Some(MediaInfo::new(title_from(Some(&doc), clean), dl, clean).thumb(thumb))
}

fn indown(clean: &str) -> Option<MediaInfo> {
    let tok = get_token(&INDOWN, "https://indown.net/en", true);
    let mut pairs = vec![("q", clean.to_string()), ("vt", "reel".into()), ("t", "media".into()), ("lang", "en".into()), ("v", "v2".into())];
    if let Some(t) = &tok {
        pairs.push(("k_exp", t.exp.clone()));
        pairs.push(("k_token", t.token.clone()));
    }
    let p: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let json = http::post("https://indown.net/api/ajaxSearch")
        .ua(CHROME_UA)
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Origin", "https://indown.net")
        .header("Referer", "https://indown.net/en")
        .form(&p)
        .name("Indown Net")
        .json()
        .ok()?;
    let content = js(&json, "/data")?;
    let doc = html(&content);
    let bad = |h: &str| h.contains("indown.net/api") || h.contains("facebook.com") || h.contains("ads") || h.trim_end_matches('/') == "https://indown.net";
    let all_cards = doc.qa(".download-items, .col-md-4, .col-sm-6, .card, .thumbnail");
    let cards: Vec<ElementRef> = all_cards.iter().copied().filter(|c| !all_cards.iter().any(|o| o.id() != c.id() && is_ancestor(*c, *o))).collect();
    let mut seen = HashSet::new();
    let mut dl: Vec<MediaItem> = vec![];
    let link_css = "a[href*='download'], a.abutton, a.btn, a[href*='snapcdn'], a[href*='rapidcdn'], a[href*='cdninstagram'], a[href*='fbcdn'], a[href^='http']";
    let scopes: Vec<Option<ElementRef>> = if cards.is_empty() { vec![None] } else { cards.into_iter().map(Some).collect() };
    for card in scopes {
        let q = |css: &str| match card {
            Some(e) => e.qa(css),
            None => doc.qa(css),
        };
        let thumb = q("img").first().and_then(|i| attr(*i, "data-src").or_else(|| attr(*i, "src"))).unwrap_or_default();
        let links: Vec<ElementRef> = q(link_css)
            .into_iter()
            .filter(|a| {
                let h = attr(*a, "href").unwrap_or_default();
                h.starts_with("http") && !bad(&h)
            })
            .collect();
        let Some(chosen) = links.iter().find(|a| is_video_link(&attr(**a, "href").unwrap_or_default(), &format!("{} {}", text(**a), attr(**a, "title").unwrap_or_default()))).or(links.first()) else {
            continue;
        };
        let href = attr(*chosen, "href").unwrap_or_default().replace("&amp;", "&");
        if !seen.insert(href.clone()) {
            continue;
        }
        let video = is_video_link(&href, &format!("{} {}", text(*chosen), attr(*chosen, "title").unwrap_or_default()));
        let thumb = if thumb.starts_with("http") { thumb } else { href.clone() };
        dl.push(MediaItem::new(if video { "MP4" } else { "PHOTO" }, href).thumb(Some(thumb)));
    }
    if dl.is_empty() {
        for a in doc.qa("a.abutton, a.btn, a[href*='snapcdn'], a[href*='rapidcdn'], a[href*='cdninstagram'], a[href*='fbcdn'], a[href*='download']") {
            let href = attr(a, "href").unwrap_or_default().replace("&amp;", "&");
            if !href.starts_with("http") || bad(&href) || !seen.insert(href.clone()) {
                continue;
            }
            let video = is_video_link(&href, &format!("{} {}", text(a), attr(a, "title").unwrap_or_default()));
            dl.push(MediaItem::new(if video { "MP4" } else { "PHOTO" }, href.clone()).thumb(Some(href)));
        }
    }
    if dl.is_empty() {
        return None;
    }
    let thumb = dl[0].thumbnail.clone();
    Some(MediaInfo::new(title_from(Some(&doc), clean), dl, clean).thumb(thumb))
}

/// source: "indown" | "direct" | "auto".
pub fn scrape(url: &str, source: &str) -> Result<MediaInfo> {
    let clean = extract_clean_url(url).split('?').next().unwrap_or("").to_string();
    let order: [fn(&str) -> Option<MediaInfo>; 3] = if source == "direct" { [embed_direct, fastdl, indown] } else { [indown, embed_direct, fastdl] };
    for f in order {
        if let Some(r) = f(&clean) {
            return Ok(r);
        }
    }
    bail!("Media links not found. Post might be private or invalid.")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn titles() {
        assert_eq!(title_from(None, "https://www.instagram.com/user1/reel/ABC123/"), "@user1 - Instagram Reel (ABC123)");
        assert_eq!(title_from(None, "https://www.instagram.com/p/XYZ/"), "Instagram Post (XYZ)");
    }
    #[test]
    fn script_extract() {
        assert_eq!(extract_from_script(r#"x.innerHTML = "<ul class=\"a\"><li>1</li></ul>"; y"#), r#"<ul class="a"><li>1</li></ul>"#);
    }
}
