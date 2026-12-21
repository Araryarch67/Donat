//! Port of src-scrapers/spotify.js (SpotiDown + SoundLoaders/Spotimate) and the
//! `spotidown_resolve:` / `soundloaders_resolve:` lazy resolvers (downloader/resolver.js).

use anyhow::{Result, anyhow, bail};
use once_cell::sync::Lazy;
use serde_json::Value;
use std::sync::Mutex;

use crate::http::{self, join_cookies};
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

const SL: &str = "https://spotimate.app";
const SD: &str = "https://spotidown.app";

static SD_SESSION: Lazy<Mutex<Option<(String, Vec<(String, String)>, i64)>>> = Lazy::new(|| Mutex::new(None));
static SL_SESSION: Lazy<Mutex<Option<(String, i64)>>> = Lazy::new(|| Mutex::new(None));

fn resolve_short(url: &str) -> String {
    if !re!(r"(?i)spotify\.com/s/").is_match(url) {
        return url.to_string();
    }
    let Ok(r) = http::get(url).ua("WhatsApp/2.21.19.21 A").name("Spotify Link Resolver").send() else {
        return url.to_string();
    };
    if !re!(r"(?i)spotify\.com/s/").is_match(&r.url) {
        return clean_url(&r.url);
    }
    let body = r.text();
    if let Some(og) = cap1(re!(r#"(?i)<meta property="og:url" content="([^"]+)""#), &body) {
        return clean_url(&og);
    }
    if let Some(b64) = cap1(re!(r#"<script id="urlSchemeConfig" type="text/plain">([^<]+)</script>"#), &body) {
        if let Some(v) = b64_decode(&b64).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) {
            if let Some(u) = js(&v, "/redirectUrl") {
                return clean_url(&u);
            }
        }
    }
    url.to_string()
}

/// (title "Artist - Name") from a base64 JSON `data` input.
fn meta_title(data_b64: &str) -> String {
    let Some(v) = b64_decode(data_b64).and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else {
        return String::new();
    };
    let name = js(&v, "/name").or_else(|| js(&v, "/title")).unwrap_or_default();
    let artist = js(&v, "/artist").or_else(|| js(&v, "/singer")).unwrap_or_default();
    match (artist.is_empty(), name.is_empty()) {
        (false, false) => format!("{artist} - {name}"),
        (_, false) => name,
        _ => String::new(),
    }
}

fn data_html(v: &Value, keys: &[&str]) -> String {
    match v {
        Value::Object(_) => keys.iter().find_map(|k| js(v, &format!("/{k}"))).unwrap_or_default(),
        Value::String(s) => s.clone(),
        _ => String::new(),
    }
}

/// First usable link in a SpotiDown / Spotimate track response.
fn first_track_link(html_s: &str, spotimate: bool) -> Option<String> {
    let doc = html(html_s);
    for a in doc.qa("a") {
        let href = attr(a, "href").unwrap_or_default().trim().to_string();
        let t = text(a);
        if !href.starts_with("http") || t == "Download Another Song" || href.contains("premium") || href.contains("ko-fi.com") {
            continue;
        }
        if spotimate && (href.contains("tunecable.com") || t.to_lowercase().contains("cover") || href.contains("scdn.co")) {
            continue;
        }
        return Some(href);
    }
    if spotimate {
        return cap1(re!(r#"href=["'](https://(?:dl\.spotimate\.app|dl\.soundloaders\.app)[^"']+)["']"#), html_s)
            .or_else(|| cap1(re!(r#"href=["'](https://[^"']*(?:cdnv1|/v1\?token=)[^"']+)["']"#), html_s));
    }
    None
}

fn sd_headers(r: http::Req, cookies: &str) -> http::Req {
    r.ua(CHROME_UA).header("Origin", SD).header("Referer", "https://spotidown.app/").header("X-Requested-With", "XMLHttpRequest").header_opt("Cookie", cookies)
}

fn sl_headers(r: http::Req, cookies: &str) -> http::Req {
    r.ua(CHROME_UA).header("Referer", format!("{SL}/en1")).header("Origin", SL).header_opt("Cookie", cookies)
}

fn spotidown(url: &str) -> Result<MediaInfo> {
    let now = now_ms();
    let cached = SD_SESSION.lock().unwrap().clone().filter(|(_, _, t)| now - t < 300_000);
    let (mut cookies, base) = match cached {
        Some((c, b, _)) => (c, b),
        None => {
            let r1 = http::get(format!("{SD}/")).ua(CHROME_UA).name("SpotiDown Main").send()?;
            let base: Vec<(String, String)> = {
                let d = html(&r1.text());
                d.q(r#"form[name="spotifyurl"]"#).map(form_inputs).unwrap_or_default().into_iter().filter(|(n, _)| n != "url").collect()
            };
            let c = r1.cookies();
            *SD_SESSION.lock().unwrap() = Some((c.clone(), base.clone(), now));
            (c, base)
        }
    };
    let mut pairs: Vec<(&str, &str)> = base.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    pairs.push(("url", url));
    pairs.push(("g-recaptcha-response", "dummy_token"));
    let r2 = sd_headers(http::post(format!("{SD}/action")), &cookies).form(&pairs).name("SpotiDown Action").send()?;
    let rc = r2.cookies();
    if !rc.is_empty() {
        cookies = join_cookies(&cookies, &rc);
        if let Some(s) = SD_SESSION.lock().unwrap().as_mut() {
            s.0 = cookies.clone();
        }
    }
    let d2 = r2.json_or_text();
    if truthy(d2.get("error")) {
        *SD_SESSION.lock().unwrap() = None;
        bail!("{}", js(&d2, "/message").unwrap_or("Spotify error".into()));
    }
    let final_html = data_html(&d2, &["data"]);
    let doc2 = html(&final_html);
    let forms = doc2.qa(r#"form[name="submitspurl"]"#);
    let multi = forms.len() > 1;
    let mut dl: Vec<MediaItem> = vec![];
    for (i, f) in forms.iter().enumerate() {
        let inputs = form_inputs(*f);
        let get = |k: &str| inputs.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone()).unwrap_or_default();
        let (data, token, base_v) = (get("data"), get("token"), get("base"));
        let mut item_title = meta_title(&data);
        if item_title.is_empty() {
            if let Some(h) = closest(*f, ".col-md-4, .col-sm-6, .card, .row, div").and_then(|c| c.q("h3, h4, h5, .title, p")) {
                item_title = text(h);
            }
        }
        if i == 0 && !multi {
            let r3 = sd_headers(http::post(format!("{SD}/action/track")), &cookies)
                .multipart(&[("data", &data), ("base", if base_v.is_empty() { url } else { &base_v }), ("token", &token)])
                .name("SpotiDown Track")
                .send();
            if let Ok(r3) = r3 {
                let th = data_html(&r3.json_or_text(), &["data"]);
                let d3 = html(&th);
                for a in d3.qa("a") {
                    let link = attr(a, "href").unwrap_or_default();
                    let t = text(a);
                    if link.starts_with("http") && !link.contains("premium.html") && t != "Download Another Song" {
                        let cover = t.to_lowercase().contains("cover") || link.contains("cover");
                        dl.push(MediaItem::new(if cover { "Cover" } else { "MP3" }, link).ext(if cover { "jpg" } else { "mp3" }));
                    }
                }
            }
        }
        if dl.is_empty() || multi {
            let label = if multi { format!("{}{} [MP3]", num_prefix(i, forms.len()), if item_title.is_empty() { format!("Track {}", i + 1) } else { item_title }) } else { "MP3".into() };
            let b = if base_v.is_empty() { url.to_string() } else { base_v.clone() };
            dl.push(MediaItem::new(label, format!("spotidown_resolve:{data}|||{token}|||{}|||{}", enc(&b), enc(&cookies))).ext("mp3"));
        }
    }
    if dl.is_empty() {
        bail!("No download links found from SpotiDown.");
    }
    dl.sort_by_key(|d| d.kind.contains("[Cover]") || d.kind.eq_ignore_ascii_case("cover"));
    let title = doc2.q("h3").map(text).filter(|s| !s.is_empty()).unwrap_or("Spotify Track".into());
    let artist = doc2.q("p").map(text).unwrap_or_default();
    let thumb = doc2.q("img").and_then(|i| attr(i, "src"));
    let full = if artist.is_empty() { title } else { format!("{artist} - {title}") };
    Ok(MediaInfo::new(full, dl, url).thumb(thumb))
}

fn sl_session_cookies() -> Result<String> {
    let now = now_ms();
    if let Some((c, t)) = SL_SESSION.lock().unwrap().clone() {
        if now - t < 300_000 {
            return Ok(c);
        }
    }
    let r = http::get(format!("{SL}/en1")).ua(CHROME_UA).header("Accept", "*/*").name("SoundLoaders Home").send()?;
    let c = r.cookies();
    *SL_SESSION.lock().unwrap() = Some((c.clone(), now));
    Ok(c)
}

fn soundloaders(url: &str) -> Result<MediaInfo> {
    let mut cookies = sl_session_cookies()?;
    let mut token = String::new();
    if let Ok(v) = sl_headers(http::post(format!("{SL}/api/userverify")), &cookies)
        .header("X-Requested-With", "XMLHttpRequest")
        .body("application/x-www-form-urlencoded; charset=UTF-8", format!("url={}", enc(url)))
        .name("SoundLoaders Verify")
        .send()
    {
        cookies = join_cookies(&cookies, &v.cookies());
        let d = v.json_or_text();
        if truthy(d.get("success")) {
            token = js(&d, "/token").unwrap_or_default();
        }
    }
    let a = sl_headers(http::post(format!("{SL}/action")), &cookies).multipart(&[("url", url), ("cftoken", &token)]).name("SoundLoaders Action").send()?;
    cookies = join_cookies(&cookies, &a.cookies());
    *SL_SESSION.lock().unwrap() = Some((cookies.clone(), now_ms()));
    let ad = a.json_or_text();
    if !ad.is_object() || ad.get("success") == Some(&Value::Bool(false)) {
        bail!("{}", js(&ad, "/message").unwrap_or("SoundLoaders returned failure.".into()));
    }
    let action_html = js(&ad, "/html").unwrap_or_default();
    let doc = html(&action_html);
    let thumb0 = doc.q(".spotimate img, .spotifymate img, .dltracks img").and_then(|i| attr(i, "src"));
    let mut title = doc.q("[itemprop='name'], h2, h3").map(|e| collapse_ws(&text(e))).unwrap_or_default();
    let mut artist = doc.q(".spotimate-middle p, .spotifymate-middle p, .grid-text").map(|e| collapse_ws(&text(e))).unwrap_or_default();
    struct Track {
        data: String,
        token: String,
        base: String,
        title: String,
        artist: String,
        cover: String,
    }
    let mut tracks: Vec<Track> = vec![];
    for f in doc.qa("form") {
        let d = f.q("input[name='data']");
        let t = f.q("input[name='token'], input[name='track_token']");
        if d.is_none() && t.is_none() {
            continue;
        }
        let data = attr_or(d, "value");
        let v = b64_decode(&data).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
        tracks.push(Track {
            token: attr_or(t, "value"),
            base: attr_or(f.q("input[name='base']"), "value"),
            title: js(&v, "/name").or_else(|| js(&v, "/title")).unwrap_or_default(),
            artist: js(&v, "/artist").or_else(|| js(&v, "/singer")).unwrap_or_default(),
            cover: js(&v, "/cover").unwrap_or_default(),
            data,
        });
    }
    if tracks.is_empty() {
        bail!("No tracks found from SoundLoaders.");
    }
    let thumb = thumb0.or_else(|| tracks.iter().find(|t| !t.cover.is_empty()).map(|t| t.cover.clone()));
    let multi = tracks.len() > 1;
    // A single track's form data has clean name/artist; page headings mix both.
    if title.is_empty() || (!multi && !tracks[0].title.is_empty()) {
        title = tracks[0].title.clone();
    }
    if artist.is_empty() || (!multi && !tracks[0].artist.is_empty()) {
        artist = tracks[0].artist.clone();
    }
    let kind = match (multi, url.contains("/album/")) {
        (false, _) => "",
        (true, true) => " (Album)",
        (true, false) => " (Playlist)",
    };
    let mut dl = vec![];
    for (i, t) in tracks.iter().enumerate() {
        let label = if t.artist.is_empty() { t.title.clone() } else { format!("{} - {}", t.artist, t.title) };
        let base = if t.base.is_empty() { url } else { &t.base };
        if !multi {
            if let Ok(r) = sl_headers(http::post(format!("{SL}/action/track")), &cookies).multipart(&[("data", &t.data), ("base", base), ("token", &t.token)]).name("SoundLoaders Download").send() {
                let dh = data_html(&r.json_or_text(), &["data", "html"]);
                let d3 = html(&dh);
                for a in d3.qa("a") {
                    let link = attr(a, "href").unwrap_or_default().trim().to_string();
                    let tx = text(a);
                    if link.starts_with("http") && tx != "Download Another Song" && !link.contains("tunecable.com") && !link.contains("premium") {
                        let cover = tx.to_lowercase().contains("cover") || link.contains("cover") || link.contains("scdn.co") || re!(r"(?i)\.(jpg|jpeg|png|webp)(\?.*)?$").is_match(&link);
                        dl.push(MediaItem::new(if cover { "Cover [HD]" } else { "MP3" }, link).ext(if cover { "jpg" } else { "mp3" }));
                    }
                }
            }
        }
        if dl.is_empty() || multi {
            let kind_label = if multi { format!("{}{label} [MP3]", num_prefix(i, tracks.len())) } else { "MP3".into() };
            dl.push(MediaItem::new(kind_label, format!("soundloaders_resolve:{}|||{}|||{}|||{}", t.data, t.token, enc(base), enc(&cookies))).ext("mp3"));
        }
    }
    let full = if artist.is_empty() { format!("{title}{kind}") } else { format!("{artist} - {title}{kind}") };
    Ok(MediaInfo::new(full, dl, url).thumb(thumb))
}

/// source: "spotidown" | "soundloaders" | "auto".
pub fn scrape(url: &str, source: &str) -> Result<MediaInfo> {
    let url = resolve_short(url);
    match source {
        "soundloaders" => soundloaders(&url).or_else(|_| spotidown(&url)),
        "spotidown" => spotidown(&url),
        _ => spotidown(&url).or_else(|e1| soundloaders(&url).map_err(|_| e1)),
    }
}

/// Resolves `spotidown_resolve:` / `soundloaders_resolve:` pseudo URLs into a direct MP3 link.
pub fn resolve(pseudo: &str) -> Result<String> {
    let is_sl = pseudo.starts_with("soundloaders_resolve:");
    let rest = pseudo.trim_start_matches("spotidown_resolve:").trim_start_matches("soundloaders_resolve:");
    let parts: Vec<&str> = rest.split("|||").collect();
    let mut data = parts.first().copied().unwrap_or("").to_string();
    let mut token = parts.get(1).copied().unwrap_or("").to_string();
    let mut base = parts.get(2).map(|s| dec(s)).unwrap_or_default();
    let mut cookies = parts.get(3).map(|s| dec(s)).unwrap_or_default();
    if data.contains('=') && !token.starts_with("http") && data.contains("data=") {
        let q: Vec<(String, String)> = url::form_urlencoded::parse(data.as_bytes()).into_owned().collect();
        let g = |k: &str| q.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
        if let Some(v) = g("data") {
            data = v;
        }
        if let Some(v) = g("token") {
            token = v;
        }
        if let Some(v) = g("base") {
            base = v;
        }
        if let Some(p) = parts.get(1) {
            cookies = dec(p);
        }
    }
    let mut found: Option<String> = None;
    if is_sl && !token.starts_with("bccpF:") {
        if cookies.is_empty() {
            if let Ok(c) = sl_session_cookies() {
                cookies = c;
            }
            if let Ok(v) = sl_headers(http::post(format!("{SL}/api/userverify")), &cookies)
                .body("application/x-www-form-urlencoded; charset=UTF-8", format!("url={}", enc(if base.is_empty() { "https://open.spotify.com" } else { &base })))
                .send()
            {
                cookies = join_cookies(&cookies, &v.cookies());
            }
        }
        let mut fields = vec![("data", data.as_str()), ("token", token.as_str()), ("track_token", token.as_str())];
        if !base.is_empty() {
            fields.push(("base", base.as_str()));
        }
        if let Ok(r) = sl_headers(http::post(format!("{SL}/action/track")), &cookies).multipart(&fields).name("Spotimate Track").send() {
            found = first_track_link(&data_html(&r.json_or_text(), &["html", "data"]), true);
        }
    }
    if found.is_none() && !base.is_empty() {
        let (mut sp_data, mut sp_token, mut sp_base, mut sp_cookies) = (data.clone(), token.clone(), base.clone(), cookies.clone());
        if is_sl || sp_data.is_empty() || sp_token.is_empty() || sp_token.starts_with("bccpF:") {
            if let Ok(r) = sd_headers(http::post(format!("{SD}/action")), "").form(&[("url", &base), ("g-recaptcha-response", "dummy_token")]).name("SpotiDown Session").send() {
                let c = r.cookies();
                if !c.is_empty() {
                    sp_cookies = c;
                }
                let h = data_html(&r.json_or_text(), &["data", "html"]);
                let d = html(&h);
                if let Some(f) = d.q(r#"form[name="submitspurl"]"#) {
                    sp_data = attr_or(f.q(r#"input[name="data"]"#), "value");
                    sp_token = attr_or(f.q(r#"input[name="token"]"#), "value");
                    let b = attr_or(f.q(r#"input[name="base"]"#), "value");
                    if !b.is_empty() {
                        sp_base = b;
                    }
                }
            }
        }
        if !sp_data.is_empty() && !sp_token.is_empty() {
            let r = sd_headers(http::post(format!("{SD}/action/track")), &sp_cookies).multipart(&[("data", &sp_data), ("base", &sp_base), ("token", &sp_token)]).name("SpotiDown Track").send()?;
            found = first_track_link(&data_html(&r.json_or_text(), &["data", "html"]), false);
        }
    }
    found.ok_or_else(|| anyhow!("Could not resolve Spotify download link."))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn meta() {
        let b = base64::Engine::encode(&base64::engine::general_purpose::STANDARD, r#"{"name":"Song","artist":"Art"}"#);
        assert_eq!(meta_title(&b), "Art - Song");
        assert_eq!(first_track_link(r#"<a href="https://x/premium.html">p</a><a href="https://dl.x/a.mp3">Download Mp3</a>"#, false).as_deref(), Some("https://dl.x/a.mp3"));
    }
}
