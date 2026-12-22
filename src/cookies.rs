//! Per-platform login cookie jar (~/.donat/cookies/<platform>.json).
//!
//! Cookies come from the WebView login window (`webview_login`) or from an import
//! (JSON export, Netscape cookies.txt, or a raw `Cookie:` header). They are attached
//! automatically by `http::Req::send`, but only to requests whose host belongs to the
//! cookie's own domain, so third-party scraper services never see them.

use anyhow::Result;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::RwLock;

use crate::platform::{ALL, Platform};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    /// Domain as the browser reports it, e.g. ".instagram.com".
    pub domain: String,
}

static JAR: Lazy<RwLock<Option<HashMap<Platform, Vec<Cookie>>>>> = Lazy::new(|| RwLock::new(None));

/// Registrable domains whose cookies belong to the platform.
pub fn domains(p: Platform) -> &'static [&'static str] {
    use Platform::*;
    match p {
        TikTok => &["tiktok.com", "tiktokv.com"],
        Instagram => &["instagram.com"],
        YouTube => &["youtube.com"],
        Twitter => &["x.com", "twitter.com"],
        Spotify => &["spotify.com"],
        SoundCloud => &["soundcloud.com"],
        Pinterest => &["pinterest.com"],
        AppleMusic => &["apple.com"],
        Facebook => &["facebook.com"],
        RedNote => &["xiaohongshu.com", "rednote.com"],
        Douyin => &["douyin.com", "iesdouyin.com"],
        Bilibili => &["bilibili.com", "bilibili.tv"],
        Threads => &["threads.net", "threads.com"],
        Bandcamp => &["bandcamp.com"],
        Pixiv => &["pixiv.net"],
        Reddit => &["reddit.com"],
        TeraBox => &["terabox.com", "1024tera.com", "teraboxapp.com"],
        Weibo => &["weibo.com", "weibo.cn"],
        SharePoint => &["sharepoint.com", "onedrive.live.com", "live.com", "1drv.ms"],
        Scribd => &["scribd.com"],
    }
}

/// Page opened in the WebView login window.
pub fn login_url(p: Platform) -> &'static str {
    use Platform::*;
    match p {
        TikTok => "https://www.tiktok.com/login",
        Instagram => "https://www.instagram.com/accounts/login/",
        YouTube => "https://accounts.google.com/ServiceLogin?service=youtube&continue=https%3A%2F%2Fwww.youtube.com%2F",
        Twitter => "https://x.com/i/flow/login",
        Spotify => "https://accounts.spotify.com/login",
        SoundCloud => "https://soundcloud.com/signin",
        Pinterest => "https://www.pinterest.com/login/",
        AppleMusic => "https://music.apple.com/",
        Facebook => "https://www.facebook.com/login",
        RedNote => "https://www.xiaohongshu.com/explore",
        Douyin => "https://www.douyin.com/",
        Bilibili => "https://passport.bilibili.com/login",
        Threads => "https://www.threads.net/login",
        Bandcamp => "https://bandcamp.com/login",
        Pixiv => "https://accounts.pixiv.net/login",
        Reddit => "https://www.reddit.com/login",
        TeraBox => "https://www.terabox.com/",
        Weibo => "https://passport.weibo.com/sso/signin",
        SharePoint => "https://www.office.com/login",
        Scribd => "https://www.scribd.com/login",
    }
}

fn domain_matches(cookie_domain: &str, host: &str) -> bool {
    let d = cookie_domain.trim_start_matches('.').to_ascii_lowercase();
    let h = host.to_ascii_lowercase();
    !d.is_empty() && (h == d || h.ends_with(&format!(".{d}")))
}

pub fn platform_for_host(host: &str) -> Option<Platform> {
    ALL.into_iter().find(|p| domains(*p).iter().any(|d| domain_matches(d, host)))
}

pub fn dir() -> PathBuf {
    crate::store::data_dir().join("cookies")
}

fn file(p: Platform) -> PathBuf {
    dir().join(format!("{}.json", p.id()))
}

fn load_all() -> HashMap<Platform, Vec<Cookie>> {
    ALL.into_iter()
        .filter_map(|p| {
            let s = std::fs::read_to_string(file(p)).ok()?;
            let v: Vec<Cookie> = serde_json::from_str(&s).ok()?;
            (!v.is_empty()).then_some((p, v))
        })
        .collect()
}

fn with_jar<R>(f: impl FnOnce(&HashMap<Platform, Vec<Cookie>>) -> R) -> R {
    if JAR.read().unwrap().is_none() {
        let loaded = load_all();
        JAR.write().unwrap().get_or_insert(loaded);
    }
    f(JAR.read().unwrap().as_ref().unwrap())
}

/// Re-reads the jar from disk (after a login window in another process saved it).
pub fn reload() {
    *JAR.write().unwrap() = Some(load_all());
}

pub fn get(p: Platform) -> Vec<Cookie> {
    with_jar(|j| j.get(&p).cloned().unwrap_or_default())
}

pub fn count(p: Platform) -> usize {
    with_jar(|j| j.get(&p).map_or(0, |v| v.len()))
}

/// Whether a cookie only exists once someone has signed in: guest visits also leave cookies, so
/// any-cookie is not a login. None for platforms without a known session cookie.
pub fn is_session(p: Platform, name: &str, value: &str) -> Option<bool> {
    use Platform::*;
    let v = value.trim_matches('"');
    if v.is_empty() || v == "deleted" {
        return Some(false);
    }
    Some(match p {
        TikTok | Douyin => matches!(name, "sessionid" | "sessionid_ss" | "sid_tt"),
        Instagram | Threads => name == "sessionid",
        YouTube => matches!(name, "SAPISID" | "__Secure-3PAPISID" | "LOGIN_INFO"),
        Twitter => name == "auth_token",
        Spotify => name == "sp_dc",
        SoundCloud => name == "oauth_token",
        Pinterest => name == "_auth" && v == "1", // guests get _auth=0
        AppleMusic => name == "media-user-token",
        Facebook => name == "c_user",
        Bilibili => name == "SESSDATA",
        Bandcamp => name == "identity",
        Pixiv => name == "PHPSESSID" && v.contains('_'), // signed in: "<user id>_<token>"
        Reddit => name == "reddit_session",
        TeraBox => name == "ndus",
        Weibo => matches!(name, "ALF" | "SSOLoginState"),
        SharePoint => matches!(name, "FedAuth" | "rtFa"),
        // shortcut: no session cookie known that guests never get; any cookie counts until one is confirmed.
        RedNote | Scribd => return None,
    })
}

fn has_session(p: Platform, cookies: &[Cookie]) -> bool {
    cookies.iter().any(|c| is_session(p, &c.name, &c.value).unwrap_or(true))
}

/// Signed in: the saved cookies include the platform's session cookie.
pub fn logged_in(p: Platform) -> bool {
    with_jar(|j| j.get(&p).is_some_and(|v| has_session(p, v)))
}

/// Saves cookies for a platform, keeping only those that belong to its domains.
pub fn save(p: Platform, cookies: Vec<Cookie>) -> Result<usize> {
    let mut kept: Vec<Cookie> = cookies.into_iter().filter(|c| domains(p).iter().any(|d| domain_matches(d, c.domain.trim_start_matches('.')))).collect();
    kept.dedup_by(|a, b| a.name == b.name && a.domain == b.domain);
    if !has_session(p, &kept) {
        return Err(anyhow::anyhow!("Not signed in to {}: no session cookie found. Finish signing in first; guest cookies are not saved.", p.name()));
    }
    std::fs::create_dir_all(dir())?;
    std::fs::write(file(p), serde_json::to_string_pretty(&kept)?)?;
    let n = kept.len();
    reload();
    Ok(n)
}

pub fn clear(p: Platform) -> Result<()> {
    let f = file(p);
    if f.exists() {
        std::fs::remove_file(f)?;
    }
    reload();
    Ok(())
}

/// `Cookie` header value for a request host, or empty when nothing is stored for it.
pub fn header_for_host(host: &str) -> String {
    let Some(p) = platform_for_host(host) else {
        return String::new();
    };
    with_jar(|j| j.get(&p).map(|v| v.iter().filter(|c| domain_matches(&c.domain, host)).map(|c| format!("{}={}", c.name, c.value)).collect::<Vec<_>>().join("; ")).unwrap_or_default())
}

pub fn header_for_url(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(header_for_host)).unwrap_or_default()
}

pub fn value(p: Platform, name: &str) -> Option<String> {
    get(p).into_iter().find(|c| c.name == name).map(|c| c.value)
}

/// Parses a JSON export, Netscape cookies.txt, or a raw header for a platform.
pub fn parse_import(p: Platform, raw: &str) -> Vec<Cookie> {
    let t = raw.trim();
    let default_domain = format!(".{}", domains(p)[0]);
    if t.starts_with('[') {
        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(t) {
            return arr
                .iter()
                .filter_map(|c| {
                    let name = c.get("name")?.as_str()?.trim().to_string();
                    let value = match c.get("value")? {
                        Value::String(s) => s.trim().to_string(),
                        o => o.to_string(),
                    };
                    let domain = c.get("domain").and_then(|d| d.as_str()).map(String::from).unwrap_or(default_domain.clone());
                    (!name.is_empty()).then_some(Cookie { name, value, domain })
                })
                .collect();
        }
    }
    let netscape: Vec<Cookie> = t
        .lines()
        .filter_map(|l| {
            let l = l.trim();
            let l = l.strip_prefix("#HttpOnly_").unwrap_or(l);
            if l.starts_with('#') {
                return None;
            }
            let parts: Vec<&str> = l.split('\t').collect();
            (parts.len() >= 7 && !parts[5].trim().is_empty()).then(|| Cookie { name: parts[5].trim().into(), value: parts[6].trim().into(), domain: parts[0].trim().into() })
        })
        .collect();
    if !netscape.is_empty() {
        return netscape;
    }
    let cleaned = crate::re!(r"(?i)^cookie\s*:\s*").replace(t, "").replace(['\r', '\n'], ";");
    cleaned
        .split(';')
        .filter_map(|part| {
            let (n, v) = part.split_once('=')?;
            let n = n.trim();
            (!n.is_empty() && !n.contains(char::is_whitespace)).then(|| Cookie { name: n.into(), value: v.trim().into(), domain: default_domain.clone() })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn matching_and_import() {
        assert!(domain_matches(".instagram.com", "www.instagram.com"));
        assert!(domain_matches("instagram.com", "instagram.com"));
        assert!(!domain_matches(".instagram.com", "fakeinstagram.com"));
        assert!(!domain_matches("x.com", "fastdl.app"));
        assert_eq!(platform_for_host("api.x.com"), Some(Platform::Twitter));
        assert_eq!(platform_for_host("snapsave.app"), None);
        let c = parse_import(Platform::Instagram, "Cookie: sessionid=abc; csrftoken=x");
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].domain, ".instagram.com");
        let n = parse_import(Platform::Reddit, ".reddit.com\tTRUE\t/\tTRUE\t0\treddit_session\tzz");
        assert_eq!(n[0].name, "reddit_session");
        let j = parse_import(Platform::Pixiv, r#"[{"name":"PHPSESSID","value":"1_a","domain":".pixiv.net"}]"#);
        assert_eq!(j[0].value, "1_a");
    }
}

/// Opens the WebView login for `p` in a child process and saves its cookies.
pub fn login(p: Platform, start: Option<&str>) -> Result<usize> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        crate::webview_login::spawn_and_wait(p, start)
    }
    #[cfg(target_os = "android")]
    {
        use crate::android;
        if !android::login_open(start.unwrap_or(login_url(p)), &format!("{} · tap Done once signed in", p.name())) {
            return Err(anyhow::anyhow!("Could not open the {} sign-in page.", p.name()));
        }
        while android::login_state() == 1 {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        // Android only hands out cookies per address, so ask for the bare and www hosts of each domain.
        let mut all: Vec<Cookie> = vec![];
        for d in domains(p) {
            for host in [d.to_string(), format!("www.{d}")] {
                for kv in android::login_cookies(&format!("https://{host}/")).unwrap_or_default().split("; ") {
                    let Some((name, value)) = kv.split_once('=') else { continue };
                    let domain = format!(".{d}");
                    if !all.iter().any(|c| c.name == name && c.domain == domain) {
                        all.push(Cookie { name: name.into(), value: value.into(), domain });
                    }
                }
            }
        }
        if all.is_empty() {
            return Err(anyhow::anyhow!("No {} cookies found. Did the login finish?", p.name()));
        }
        save(p, all)
    }
    #[cfg(target_os = "ios")]
    {
        let _ = start;
        Err(anyhow::anyhow!("WebView login is not available on this device. Import {} cookies instead.", p.name()))
    }
}

/// Runs the WebView login window in this process (`donat login`).
pub fn login_here(p: Platform, start: Option<&str>) -> Result<usize> {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        crate::webview_login::run(p, start)
    }
    #[cfg(any(target_os = "android", target_os = "ios"))]
    {
        login(p, start)
    }
}
