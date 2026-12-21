//! SharePoint / OneDrive share links (idea from jackthesolo's cloud mode).
//!
//! Uses the user's own session (WebView login cookies are attached automatically to
//! *.sharepoint.com) and the official shares API: `/_api/v2.0/shares/u!<id>/driveItem`
//! returns the file name and a short-lived `@content.downloadUrl`. Files whose owner
//! blocked downloads are refused by that API, and Donat respects that.

use anyhow::{Result, anyhow, bail};
use base64::Engine;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::util::*;

/// `u!` + unpadded base64url of the sharing URL (Microsoft Graph "encoded sharing URL").
pub fn share_token(url: &str) -> String {
    format!("u!{}", base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(url.trim()))
}

fn api_base(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    let host = u.host_str()?;
    if host.ends_with("sharepoint.com") {
        return Some(format!("https://{host}/_api/v2.0"));
    }
    if host.ends_with("1drv.ms") || host.ends_with("onedrive.live.com") {
        return Some("https://api.onedrive.com/v1.0".into());
    }
    None
}

fn item(name: String, url: String, size: Option<u64>) -> MediaInfo {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_lowercase()).unwrap_or_default();
    let kind = match ext.as_str() {
        "mp4" | "mov" | "mkv" | "webm" => "video",
        "mp3" | "m4a" | "wav" | "flac" => "audio",
        "jpg" | "jpeg" | "png" | "webp" | "gif" => "image",
        _ => "file",
    };
    let mut it = MediaItem::new(kind, url).quality(size.map(human_bytes).map(|s| format!("Original ({s})")).unwrap_or("Original".into()));
    if !ext.is_empty() {
        it = it.ext(&ext);
    }
    it.filename = Some(name.clone());
    MediaInfo::new(name, vec![it], "")
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let clean = extract_clean_url(url);
    let base = api_base(&clean).ok_or_else(|| anyhow!("Not a SharePoint / OneDrive link."))?;
    let api = format!("{base}/shares/{}/driveItem", share_token(&clean));
    let r = http::get(&api).header("Accept", "application/json").name("SharePoint").send()?;
    if r.status == 200 {
        let v = r.json()?;
        let name = js(&v, "/name").unwrap_or("SharePoint file".into());
        if v.get("folder").is_some() {
            bail!("This link is a folder. Open a single file's share link.");
        }
        let dl = js(&v, "/@content.downloadUrl").or_else(|| js(&v, "/@microsoft.graph.downloadUrl"));
        let size = v.get("size").and_then(|s| s.as_u64());
        let mut m = match dl {
            Some(d) => item(name, d, size),
            None => bail!("The owner disabled downloads for this file (view-only)."),
        };
        m.source_url = url.into();
        return Ok(m.thumb(None));
    }
    // Older tenants: the share link itself serves the file with `download=1`.
    let direct = format!("{clean}{}download=1", if clean.contains('?') { "&" } else { "?" });
    let h = http::head(&direct).name("SharePoint").send();
    if let Ok(h) = h {
        let ct = h.header("content-type").unwrap_or("").to_lowercase();
        if h.status < 400 && !ct.contains("text/html") {
            let name = h.header("content-disposition").and_then(|cd| cap1(crate::re!(r#"(?i)filename\*?=(?:UTF-8'')?"?([^";]+)"#), cd)).map(|n| dec(&n)).unwrap_or("SharePoint file".into());
            let mut m = item(name, direct, h.header("content-length").and_then(|s| s.parse().ok()));
            m.source_url = url.into();
            return Ok(m);
        }
    }
    if r.status == 401 || r.status == 403 {
        bail!("Access denied. Log in to SharePoint first (Login with WebView, open the share link, then close the window).");
    }
    bail!("Could not resolve this share link (HTTP {}).", r.status)
}

#[cfg(test)]
mod tests {
    #[test]
    fn token() {
        // Example from the Microsoft Graph docs.
        assert_eq!(
            super::share_token("https://onedrive.live.com/redir?resid=1231244193912!12&authKey=1201919!12921!1"),
            "u!aHR0cHM6Ly9vbmVkcml2ZS5saXZlLmNvbS9yZWRpcj9yZXNpZD0xMjMxMjQ0MTkzOTEyITEyJmF1dGhLZXk9MTIwMTkxOSExMjkyMSEx"
        );
    }
}
