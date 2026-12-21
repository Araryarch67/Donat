//! Port of src-scrapers/applemusic.js (Aplmate) and the `applemusic_resolve:` resolver.

use anyhow::{Result, anyhow, bail};

use crate::http::{self, join_cookies};
use crate::model::{MediaInfo, MediaItem};
use crate::util::*;

const BASE: &str = "https://aplmate.com";

fn hdr(r: http::Req, cookies: &str) -> http::Req {
    r.ua(CHROME_UA).header("Accept", "application/json, text/javascript, */*; q=0.01").header("X-Requested-With", "XMLHttpRequest").header_opt("Cookie", cookies)
}

fn track_links(track_html: &str) -> Vec<MediaItem> {
    let doc = html(track_html);
    let mut dl: Vec<MediaItem> = vec![];
    for a in doc.qa("a") {
        let Some(href) = attr(a, "href") else {
            continue;
        };
        let t = text(a);
        if !(href.contains("/dl?token=") || href.contains("/mp3?token=") || has_class(a, "abutton")) {
            continue;
        }
        if href.contains("ko-fi.com") || href.contains("premium.html") || t.to_lowercase().contains("another song") {
            continue;
        }
        let full = if href.starts_with("http") { href.clone() } else { format!("{BASE}{href}") };
        if dl.iter().any(|d| d.url == full) {
            continue;
        }
        let tok = url::Url::parse(&full).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "token").map(|(_, v)| v.into_owned()));
        let cover = t.to_lowercase().contains("cover") || href.contains("cover=") || tok.as_deref().and_then(jwt_payload).is_some_and(|p| truthy(p.get("cover")));
        dl.push(MediaItem::new(if cover { "Cover [HD]" } else { "MP3" }, full).ext(if cover { "jpg" } else { "mp3" }));
    }
    dl.sort_by_key(|d| d.kind.contains("Cover"));
    dl
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let r1 = hdr(http::get(format!("{BASE}/")), "").header("Accept", "text/html").name("Aplmate Main").send()?;
    // The session cookie is set by the XHR endpoints, so collect cookies from every step.
    let mut cookies = r1.cookies();
    let rv = hdr(http::post(format!("{BASE}/action/userverify")), &cookies).form(&[("url", url), ("lang", "en")]).name("Aplmate Verify").send()?;
    cookies = join_cookies(&cookies, &rv.cookies());
    let v = rv.json()?;
    let token = if truthy(v.get("success")) { js(&v, "/token") } else { None }.ok_or_else(|| anyhow!("{}", js(&v, "/message").unwrap_or("Verification failed.".into())))?;
    let ra = hdr(http::post(format!("{BASE}/action")), &cookies)
        .body("application/x-www-form-urlencoded", serialize_data(&[("url", url), ("lang", "en"), ("cf-turnstile-response", &token)]))
        .name("Aplmate Action")
        .send()?;
    cookies = join_cookies(&cookies, &ra.cookies());
    let r3 = ra.json()?;
    if truthy(r3.get("error")) {
        bail!("{}", js(&r3, "/message").unwrap_or("Action failed.".into()));
    }
    let doc = html(&js(&r3, "/html").unwrap_or_default());
    let forms = doc.qa(r#"form[name="submitapurl"]"#);
    let multi = forms.len() > 1;
    let mut dl: Vec<MediaItem> = vec![];
    for (i, f) in forms.iter().enumerate() {
        let inputs = form_inputs(*f);
        let pairs: Vec<(&str, &str)> = inputs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        let payload = serialize_data(&pairs);
        let data = inputs.iter().find(|(k, _)| k == "data").map(|(_, v)| v.clone()).unwrap_or_default();
        let item_title = b64_decode(&data)
            .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
            .map(|d| {
                let n = js(&d, "/name").or_else(|| js(&d, "/title")).unwrap_or_default();
                let a = js(&d, "/artist").or_else(|| js(&d, "/singer")).unwrap_or_default();
                if !a.is_empty() && !n.is_empty() { format!("{a} - {n}") } else { n }
            })
            .unwrap_or_default();
        if i == 0 && !multi {
            if let Ok(r4) = hdr(http::post(format!("{BASE}/action/track")), &cookies).body("application/x-www-form-urlencoded", payload.clone()).name("Aplmate Track").send() {
                let v = r4.json_or_text();
                let h = js(&v, "/data").unwrap_or_else(|| v.as_str().unwrap_or("").to_string());
                dl.extend(track_links(&h));
            }
        }
        if dl.is_empty() || multi {
            let label = if multi { format!("{:02}. {} [MP3]", i + 1, if item_title.is_empty() { format!("Track {}", i + 1) } else { item_title }) } else { "MP3".into() };
            // The track endpoint needs the same Aplmate session, so its cookie rides along.
            dl.push(MediaItem::new(label, format!("applemusic_resolve:{payload}{SESSION_SEP}{}", b64(&cookies))).ext("mp3"));
        }
    }
    if dl.is_empty() {
        bail!("Download links not found.");
    }
    let first_name = forms
        .first()
        .and_then(|f| f.q(r#"input[name="data"]"#))
        .and_then(|i| attr(i, "value"))
        .and_then(|b| b64_decode(&b))
        .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok().and_then(|v| js(&v, "/name")));
    let title = doc.q(".hover-underline").map(text).filter(|s| !s.is_empty()).or_else(|| doc.q("h3").map(text)).or(first_name).unwrap_or("Apple Music Content".into());
    let artist = doc.q("p").map(text).unwrap_or_default();
    let suffix = if multi { if url.contains("/playlist/") { " (Playlist)" } else { " (Album)" } } else { "" };
    let full = if artist.is_empty() { format!("{title}{suffix}") } else { format!("{artist} - {title}{suffix}") };
    Ok(MediaInfo::new(full, dl, url).thumb(doc.q("img").and_then(|i| attr(i, "src"))))
}

const SESSION_SEP: &str = "&__session=";

fn b64(s: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(s)
}

pub fn resolve(pseudo: &str) -> Result<String> {
    let rest = pseudo.trim_start_matches("applemusic_resolve:");
    let (payload, cookies) = match rest.split_once(SESSION_SEP) {
        Some((p, c)) => (p, b64_decode_str(c).unwrap_or_default()),
        None => (rest, String::new()),
    };
    let mut last = anyhow!("Could not resolve Apple Music download link.");
    for attempt in 0..3 {
        if attempt > 0 {
            std::thread::sleep(std::time::Duration::from_millis(1500 * attempt));
        }
        let r = match hdr(http::post(format!("{BASE}/action/track")), &cookies)
            .header("Referer", format!("{BASE}/"))
            .header("Origin", BASE)
            .body("application/x-www-form-urlencoded", payload.to_string())
            .name("Aplmate Track")
            .send()
        {
            Ok(r) => r,
            Err(e) => {
                last = e;
                continue;
            }
        };
        let v = r.json_or_text();
        if truthy(v.get("error")) {
            last = anyhow!("Aplmate: {}", js(&v, "/message").unwrap_or_default());
            continue;
        }
        let h = js(&v, "/data").unwrap_or_else(|| v.as_str().unwrap_or("").to_string());
        if let Some(u) = track_links(&h).into_iter().find(|d| !d.kind.contains("Cover")).map(|d| d.url) {
            return Ok(u);
        }
    }
    Err(last)
}
