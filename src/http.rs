//! Port of `scraperFetch` (src-scrapers/httpHelper.js): one blocking HTTP client with the
//! same header spoofing, timeout, SSL-bypass and IPv4-only switches as the original.

use anyhow::{Result, anyhow, bail};
use once_cell::sync::Lazy;
use reqwest::blocking::Client;
use serde_json::Value;
use std::sync::{Mutex, RwLock};
use std::time::Duration;

use crate::util::CHROME_UA;

#[derive(Clone, Debug, PartialEq)]
pub struct NetSettings {
    pub timeout_secs: u64,
    pub header_spoofing: bool,
    pub bypass_ssl: bool,
    pub force_ipv4: bool,
}

impl Default for NetSettings {
    fn default() -> Self {
        Self { timeout_secs: 30, header_spoofing: true, bypass_ssl: false, force_ipv4: false }
    }
}

static SETTINGS: Lazy<RwLock<NetSettings>> = Lazy::new(|| RwLock::new(NetSettings::default()));
static CLIENTS: Lazy<Mutex<Option<(NetSettings, Client, Client)>>> = Lazy::new(|| Mutex::new(None));

pub fn set_settings(mut s: NetSettings) {
    s.timeout_secs = s.timeout_secs.clamp(5, 180);
    *SETTINGS.write().unwrap() = s;
}

pub fn settings() -> NetSettings {
    SETTINGS.read().unwrap().clone()
}

fn build(s: &NetSettings, follow: bool) -> Result<Client> {
    let mut b = Client::builder().connect_timeout(Duration::from_secs(s.timeout_secs)).timeout(Duration::from_secs(s.timeout_secs)).redirect(if follow {
        reqwest::redirect::Policy::limited(10)
    } else {
        reqwest::redirect::Policy::none()
    });
    if s.bypass_ssl {
        b = b.danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true);
    }
    if s.force_ipv4 {
        b = b.local_address(Some(std::net::Ipv4Addr::UNSPECIFIED.into()));
    }
    #[cfg(target_os = "android")]
    {
        b = b.tls_certs_only(android_roots().iter().cloned());
    }
    Ok(b.build()?)
}

/// The phone's trusted CA certificates. reqwest's default verifier on Android needs a Java-side
/// setup a NativeActivity app never runs, and without it every HTTPS request hangs.
#[cfg(target_os = "android")]
pub fn android_roots() -> &'static [reqwest::Certificate] {
    static ROOTS: std::sync::OnceLock<Vec<reqwest::Certificate>> = std::sync::OnceLock::new();
    ROOTS.get_or_init(|| {
        // Android 14+ updates its CA list through this module; older versions keep it in /system.
        let dir = ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"].into_iter().find(|d| std::path::Path::new(d).is_dir()).unwrap_or("/system/etc/security/cacerts");
        let roots: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|e| std::fs::read(e.path()).ok()).filter_map(|pem| reqwest::Certificate::from_pem(&pem).ok()).collect();
        crate::android::log(&format!("{} CA certificates from {dir}", roots.len()));
        roots
    })
}

/// Returns (following client, non-following client), rebuilt when settings change.
fn clients() -> Result<(Client, Client)> {
    let s = settings();
    let mut guard = CLIENTS.lock().unwrap();
    if let Some((cs, a, b)) = guard.as_ref() {
        if *cs == s {
            return Ok((a.clone(), b.clone()));
        }
    }
    let a = build(&s, true)?;
    let b = build(&s, false)?;
    *guard = Some((s, a.clone(), b.clone()));
    Ok((a, b))
}

/// Separate client for long media downloads: no total timeout, only connect/read stall timeout.
pub fn download_client() -> Result<Client> {
    let s = settings();
    let mut b = Client::builder()
        .connect_timeout(Duration::from_secs(s.timeout_secs))
        // shortcut: blocking reqwest has no per-read timeout; a 6h cap stops truly stalled downloads.
        .timeout(Duration::from_secs(6 * 3600))
        .redirect(reqwest::redirect::Policy::limited(10));
    if s.bypass_ssl {
        b = b.danger_accept_invalid_certs(true).danger_accept_invalid_hostnames(true);
    }
    if s.force_ipv4 {
        b = b.local_address(Some(std::net::Ipv4Addr::UNSPECIFIED.into()));
    }
    #[cfg(target_os = "android")]
    {
        b = b.tls_certs_only(android_roots().iter().cloned());
    }
    Ok(b.build()?)
}

pub struct Req {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub follow: bool,
    pub name: String,
}

pub fn get(url: impl Into<String>) -> Req {
    Req::new("GET", url)
}
pub fn post(url: impl Into<String>) -> Req {
    Req::new("POST", url)
}
pub fn head(url: impl Into<String>) -> Req {
    Req::new("HEAD", url)
}

impl Req {
    pub fn new(method: &str, url: impl Into<String>) -> Self {
        Self { method: method.into(), url: url.into(), headers: vec![], body: None, follow: true, name: "Server".into() }
    }
    pub fn name(mut self, n: &str) -> Self {
        self.name = n.into();
        self
    }
    pub fn header(mut self, k: &str, v: impl Into<String>) -> Self {
        let v = v.into();
        self.headers.retain(|(hk, _)| !hk.eq_ignore_ascii_case(k));
        self.headers.push((k.into(), v));
        self
    }
    pub fn headers(mut self, hs: &[(&str, &str)]) -> Self {
        for (k, v) in hs {
            self = self.header(k, *v);
        }
        self
    }
    /// Adds the header only when the value is non-empty (JS `...(cookies ? {Cookie} : {})`).
    pub fn header_opt(self, k: &str, v: &str) -> Self {
        if v.is_empty() { self } else { self.header(k, v) }
    }
    pub fn ua(self, ua: &str) -> Self {
        self.header("User-Agent", ua)
    }
    pub fn body(mut self, content_type: &str, body: impl Into<Vec<u8>>) -> Self {
        self.body = Some(body.into());
        if !content_type.is_empty() {
            self = self.header("Content-Type", content_type);
        }
        self
    }
    pub fn form(self, pairs: &[(&str, &str)]) -> Self {
        let s = crate::util::serialize_data(pairs);
        self.body("application/x-www-form-urlencoded; charset=UTF-8", s)
    }
    pub fn json_body(self, v: &Value) -> Self {
        self.body("application/json", v.to_string())
    }
    pub fn multipart(self, fields: &[(&str, &str)]) -> Self {
        let (ct, body) = crate::util::multipart(fields);
        self.body(&ct, body)
    }
    pub fn no_redirect(mut self) -> Self {
        self.follow = false;
        self
    }

    fn has(&self, k: &str) -> bool {
        self.headers.iter().any(|(hk, _)| hk.eq_ignore_ascii_case(k))
    }

    pub fn send(mut self) -> Result<Resp> {
        let s = settings();
        if !self.has("User-Agent") {
            self.headers.push(("User-Agent".into(), CHROME_UA.into()));
        }
        if !self.has("Cookie") {
            let jar = crate::cookies::header_for_url(&self.url);
            if !jar.is_empty() {
                self.headers.push(("Cookie".into(), jar));
            }
        }
        if s.header_spoofing {
            if !self.has("Referer") {
                if let Ok(u) = url::Url::parse(&self.url) {
                    if let Some(h) = u.host_str() {
                        self.headers.push(("Referer".into(), format!("{}://{}/", u.scheme(), h)));
                    }
                }
            }
            let defaults = [
                ("Accept", "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8"),
                ("Accept-Language", "en-US,en;q=0.9,id;q=0.8"),
                ("Sec-Fetch-Dest", "empty"),
                ("Sec-Fetch-Mode", "cors"),
            ];
            for (k, v) in defaults {
                if !self.has(k) {
                    self.headers.push((k.into(), v.into()));
                }
            }
        }
        let (follow, nofollow) = clients()?;
        let client = if self.follow { follow } else { nofollow };
        let method = reqwest::Method::from_bytes(self.method.as_bytes())?;
        let mut rb = client.request(method, &self.url);
        for (k, v) in &self.headers {
            rb = rb.header(k.as_str(), v.as_str());
        }
        if let Some(b) = self.body {
            rb = rb.body(b);
        }
        let res = rb.send().map_err(|e| if e.is_timeout() { anyhow!("{} request timed out after {}s", self.name, s.timeout_secs) } else { anyhow!("{} request failed: {}", self.name, e) })?;
        let status = res.status().as_u16();
        let url = res.url().to_string();
        let headers: Vec<(String, String)> = res.headers().iter().map(|(k, v)| (k.as_str().to_ascii_lowercase(), String::from_utf8_lossy(v.as_bytes()).into_owned())).collect();
        let body = res.bytes().map_err(|e| anyhow!("{} read failed: {}", self.name, e))?.to_vec();
        Ok(Resp { status, url, headers, body, name: self.name })
    }

    /// Sends and parses the body as JSON (scraperFetch default with parseJson).
    pub fn json(self) -> Result<Value> {
        self.send()?.json()
    }
    pub fn text(self) -> Result<String> {
        Ok(self.send()?.text())
    }
}

pub struct Resp {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub name: String,
}

impl Resp {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
    pub fn header(&self, k: &str) -> Option<&str> {
        let k = k.to_ascii_lowercase();
        self.headers.iter().find(|(hk, _)| *hk == k).map(|(_, v)| v.as_str())
    }
    pub fn location(&self) -> Option<String> {
        self.header("location").map(|l| match url::Url::parse(&self.url).and_then(|b| b.join(l)) {
            Ok(u) => u.to_string(),
            Err(_) => l.to_string(),
        })
    }
    /// `getCookiesFromHeaders`: "a=1; b=2" from every Set-Cookie line.
    pub fn cookies(&self) -> String {
        self.headers.iter().filter(|(k, _)| k == "set-cookie").filter_map(|(_, v)| v.split(';').next().map(|s| s.trim().to_string())).filter(|c| c.contains('=')).collect::<Vec<_>>().join("; ")
    }
    pub fn json(&self) -> Result<Value> {
        parse_json(&self.text(), &self.name)
    }
    /// JSON if it parses, else the raw text as a JSON string (JS "try JSON.parse").
    pub fn json_or_text(&self) -> Value {
        let t = self.text();
        serde_json::from_str(t.trim()).unwrap_or(Value::String(t))
    }
}

/// `parseJsonResponse`: detects HTML error pages (Cloudflare / rate-limit blocks).
pub fn parse_json(data: &str, server: &str) -> Result<Value> {
    let t = data.trim();
    if t.is_empty() {
        bail!("{server} returned an empty response.");
    }
    if t.starts_with('<') {
        bail!("{server} returned an HTML error page (blocked or rate-limited). Please try another server or check your network connection.");
    }
    serde_json::from_str(t).map_err(|_| anyhow!("{server} returned an invalid response format."))
}

pub fn join_cookies(a: &str, b: &str) -> String {
    match (a.is_empty(), b.is_empty()) {
        (true, _) => b.to_string(),
        (_, true) => a.to_string(),
        _ => format!("{a}; {b}"),
    }
}
