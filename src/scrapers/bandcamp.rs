//! Port of src-scrapers/bandcamp.js (data-tralbum direct + BandcampDownloader fallback).

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8";

pub fn tralbum(h: &str) -> Option<Value> {
    let raw = cap1(re!(r#"(?i)data-tralbum="([^"]+)""#), h).or_else(|| cap1(re!(r"(?i)data-tralbum='([^']+)'"), h))?;
    serde_json::from_str(&decode_html_entities(&raw)).ok()
}

fn direct(url: &str) -> Option<MediaInfo> {
    let h = http::get(url).ua(CHROME_UA).header("Accept", ACCEPT).name("Bandcamp Direct").text().ok()?;
    let t = tralbum(&h)?;
    let playable: Vec<&Value> = jarr(&t, "/trackinfo").iter().filter(|tr| tr.get("file").and_then(|f| f.as_object()).is_some_and(|o| o.values().any(|v| truthy(Some(v))))).collect();
    if playable.is_empty() {
        return None;
    }
    let album = playable.len() > 1 || js(&t, "/item_type").as_deref() == Some("album");
    let dl = playable
        .iter()
        .enumerate()
        .filter_map(|(i, tr)| {
            let f = tr["file"].as_object()?;
            let s = f.get("mp3-128").and_then(|v| v.as_str()).or_else(|| f.values().find_map(|v| v.as_str().filter(|s| !s.is_empty())))?;
            let p = if album { num_prefix(i, playable.len()) } else { String::new() };
            Some(MediaItem::new(format!("{p}{} [MP3]", js(tr, "/title").unwrap_or(format!("Track {}", i + 1))), https(s)).ext("mp3"))
        })
        .collect();
    let thumb = js(&t, "/art_id").map(|a| format!("https://f4.bcbits.com/img/a{a}_10.jpg"));
    let title = js(&t, "/current/title").or_else(|| js(playable[0], "/title")).unwrap_or("Bandcamp Audio".into());
    Some(MediaInfo::new(title, dl, url).author(js(&t, "/artist").unwrap_or_default()).thumb(thumb))
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    if let Some(m) = direct(url) {
        return Ok(m);
    }
    let base = "https://bandcampdownloader.app";
    let r1 = http::get(format!("{base}/")).ua(CHROME_UA).header("Accept", ACCEPT).name("Bandcamp Main").send()?;
    let cookies = r1.cookies();
    let h1 = r1.text();
    let hidden = re!(r#"(?i)<input\s+name="(_[^"]+)"\s+type="hidden"\s+value="([^"]+)""#)
        .captures(&h1)
        .or_else(|| re!(r#"(?i)<input\s+type="hidden"\s+name="(_[^"]+)"\s+value="([^"]+)""#).captures(&h1))
        .or_else(|| re!(r#"(?i)<input\s+name="([^"]+)"\s+type="hidden"\s+value="([a-f0-9]{32})""#).captures(&h1))
        .map(|c| (c[1].to_string(), c[2].to_string()));
    let mut fields = vec![("url".to_string(), url.to_string()), ("lang".into(), "en".into())];
    if let Some((n, v)) = &hidden {
        fields.push((n.clone(), v.clone()));
    }
    let f: Vec<(&str, &str)> = fields.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
    let post = |path: &str, f: &[(&str, &str)]| {
        http::post(format!("{base}{path}"))
            .ua(CHROME_UA)
            .header("Accept", ACCEPT)
            .header("Referer", format!("{base}/"))
            .header("Origin", base)
            .header("Cookie", cookies.clone())
            .multipart(f)
            .name("Bandcamp Action")
            .json()
    };
    let r2 = post("/action", &f)?;
    if truthy(r2.get("error")) {
        bail!("{}", js(&r2, "/message").unwrap_or("Failed to process URL.".into()));
    }
    if !truthy(r2.get("success")) || js(&r2, "/html").is_none() {
        bail!("No tracks found. Please check the URL.");
    }
    let doc = html(&js(&r2, "/html").unwrap());
    let forms = doc.qa(r#"form[name="submitapurl"]"#);
    if forms.is_empty() {
        bail!("No tracks found.");
    }
    let meta = |data: &str| b64_decode(data).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or(Value::Null);
    let first = meta(&attr_or(forms[0].q(r#"input[name="data"]"#), "value"));
    let album = forms.len() > 1;
    let mut dl = vec![];
    for (i, form) in forms.iter().enumerate() {
        let mut ff = form_inputs(*form);
        if let Some((n, v)) = &hidden {
            ff.push((n.clone(), v.clone()));
        }
        let tm = meta(&ff.iter().find(|(k, _)| k == "data").map(|(_, v)| v.clone()).unwrap_or_default());
        ff.push(("type".into(), "320".into()));
        let fr: Vec<(&str, &str)> = ff.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let prefix = if album { num_prefix(i, forms.len()) } else { String::new() };
        let mut added = false;
        if let Ok(r3) = post("/action/track", &fr) {
            if !truthy(r3.get("error")) {
                let d3 = html(&js(&r3, "/data").unwrap_or_default());
                for a in d3.qa("a.abutton, a") {
                    let href = attr(a, "href").unwrap_or_default();
                    let label = text(a);
                    if href.contains("/dl?token=") && !label.to_lowercase().contains("another song") {
                        let u = if href.starts_with("http") { href } else { format!("{base}{href}") };
                        dl.push(MediaItem::new(format!("{prefix}{label}"), u).ext("mp3"));
                        added = true;
                    }
                }
            }
        }
        if !added {
            if let Some(u) = js(&tm, "/url") {
                dl.push(MediaItem::new(format!("{prefix}{} [MP3]", js(&tm, "/name").unwrap_or("Track".into())), u).ext("mp3"));
            }
        }
    }
    if dl.is_empty() {
        return Err(anyhow!("Download links not found."));
    }
    let title = if album { js(&first, "/album").or_else(|| js(&first, "/name")).unwrap_or("Bandcamp Album".into()) } else { js(&first, "/name").unwrap_or("Bandcamp Track".into()) };
    Ok(MediaInfo::new(title, dl, url).thumb(js(&first, "/cover")))
}
