//! Shared helpers ported from public/js/utils and the CLI polyfills.

use base64::Engine;
use once_cell::sync::Lazy;
use regex::Regex;
use scraper::{ElementRef, Html, Selector};
use serde_json::Value;

pub const CHROME_UA: &str = "Mozilla/5.0 (Linux; Android 13; Pixel 7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/116.0.0.0 Mobile Safari/537.36";
pub const CHROME_DESKTOP_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36";
pub const CHROME_MOBILE_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.0 Mobile/15E148 Safari/604.1";
pub const SAFARI_MOBILE_UA: &str = CHROME_MOBILE_UA;

/// Compiles a static regex once per call site.
#[macro_export]
macro_rules! re {
    ($s:expr) => {{
        static R: once_cell::sync::Lazy<regex::Regex> = once_cell::sync::Lazy::new(|| regex::Regex::new($s).unwrap());
        &*R
    }};
}

/// First capture group of the first matching regex.
pub fn cap1(re: &Regex, s: &str) -> Option<String> {
    re.captures(s).and_then(|c| c.get(1)).map(|m| m.as_str().to_string())
}

/// `encodeURIComponent`.
pub fn enc(s: &str) -> String {
    const SET: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'!').remove(b'~').remove(b'*').remove(b'\'').remove(b'(').remove(b')');
    percent_encoding::utf8_percent_encode(s, SET).to_string()
}

/// `decodeURIComponent` (lossy).
pub fn dec(s: &str) -> String {
    percent_encoding::percent_decode_str(s).decode_utf8_lossy().into_owned()
}

pub fn serialize_data(pairs: &[(&str, &str)]) -> String {
    pairs.iter().map(|(k, v)| format!("{}={}", enc(k), enc(v))).collect::<Vec<_>>().join("&")
}

/// Hand-built multipart body, same shape as the JS `createMultipartBody`.
pub fn multipart(fields: &[(&str, &str)]) -> (String, String) {
    let boundary = format!("----WebKitFormBoundary{}", random_alnum(16));
    let mut body = String::new();
    for (k, v) in fields {
        body.push_str(&format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n"));
    }
    body.push_str(&format!("--{boundary}--\r\n"));
    (format!("multipart/form-data; boundary={boundary}"), body)
}

pub fn random_alnum(n: usize) -> String {
    use rand::RngExt;
    const CH: &[u8] = b"abcdefghijklmnopqrstuvwxyz0123456789";
    let mut r = rand::rng();
    (0..n).map(|_| CH[r.random_range(0..CH.len())] as char).collect()
}

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Lenient base64: standard or url-safe, padded or not.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let mut t: String = s.trim().replace('-', "+").replace('_', "/");
    t.retain(|c| !c.is_whitespace());
    while t.len() % 4 != 0 {
        t.push('=');
    }
    base64::engine::general_purpose::STANDARD.decode(t).ok()
}

pub fn b64_decode_str(s: &str) -> Option<String> {
    b64_decode(s).map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// JSON payload of a JWT-like token (`a.b.c` → decoded `b`).
pub fn jwt_payload(token: &str) -> Option<Value> {
    let part = token.split('.').nth(1)?;
    serde_json::from_slice(&b64_decode(part)?).ok()
}

static ENTITY: Lazy<Regex> = Lazy::new(|| Regex::new(r"&(#x[0-9a-fA-F]+|#\d+|[a-zA-Z]+);").unwrap());

pub fn decode_html_entities(s: &str) -> String {
    ENTITY
        .replace_all(s, |c: &regex::Captures| {
            let e = &c[1];
            let ch = if let Some(h) = e.strip_prefix("#x").or_else(|| e.strip_prefix("#X")) {
                u32::from_str_radix(h, 16).ok().and_then(char::from_u32)
            } else if let Some(d) = e.strip_prefix('#') {
                d.parse::<u32>().ok().and_then(char::from_u32)
            } else {
                match e {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    "nbsp" => Some(' '),
                    _ => None,
                }
            };
            ch.map(|c| c.to_string()).unwrap_or_else(|| c[0].to_string())
        })
        .into_owned()
}

pub fn strip_tags(s: &str) -> String {
    re!(r"<[^>]+>").replace_all(s, "").into_owned()
}

/// `stripHtml` used by youtube/spotify/weibo.
pub fn strip_html(s: &str) -> String {
    let s = re!(r"(?i)<br\s*/?>").replace_all(s, " ");
    let s = strip_tags(&s);
    let s = decode_html_entities(&s);
    collapse_ws(&s)
}

pub fn collapse_ws(s: &str) -> String {
    re!(r"\s+").replace_all(s.trim(), " ").into_owned()
}

/// Cuts to `max` chars, ending in "..." like the JS `substring(0, max-3) + "..."`.
pub fn truncate_title(s: &str, max: usize) -> String {
    if s.chars().count() > max { format!("{}...", s.chars().take(max - 3).collect::<String>()) } else { s.to_string() }
}

/// `cleanUrl`: strips the query; maps shorts / youtu.be to watch URLs.
pub fn clean_url(u: &str) -> String {
    let clean = u.split('?').next().unwrap_or("");
    if let Some(id) = cap1(re!(r"(?i)(?:youtube\.com/shorts/|youtu\.be/)([^&?/\s]{11})"), clean) {
        return format!("https://www.youtube.com/watch?v={id}");
    }
    clean.to_string()
}

/// `extractCleanUrl`: first http(s) URL in free text, zero-width chars removed.
pub fn extract_clean_url(text: &str) -> String {
    let m = re!(r"(?i)https?://[^\s]+").find(text).map(|m| m.as_str().to_string());
    let mut c = m.unwrap_or_else(|| text.trim().to_string());
    c.retain(|ch| !matches!(ch, '\u{200B}'..='\u{200D}' | '\u{FEFF}'));
    let c = c.trim().to_string();
    if c.is_empty() || c.starts_with("http://") || c.starts_with("https://") { c } else { format!("https://{c}") }
}

/// All http(s) URLs in a blob of text (batch input, clipboard).
pub fn extract_urls(text: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for m in re!(r#"(?i)https?://[^\s"'<>]+"#).find_iter(text) {
        let u = m.as_str().trim_end_matches([',', ')', '.', ';']).to_string();
        if !out.contains(&u) {
            out.push(u);
        }
    }
    out
}

pub fn https(u: &str) -> String {
    if let Some(r) = u.strip_prefix("//") {
        format!("https://{r}")
    } else if let Some(r) = u.strip_prefix("http://") {
        format!("https://{r}")
    } else {
        u.to_string()
    }
}

/// Unescapes a JS string literal body (handles \n, \", \\, \xNN, \uNNNN, \/).
pub fn js_unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut it = s.chars().peekable();
    while let Some(c) = it.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match it.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('x') => {
                let h: String = it.by_ref().take(2).collect();
                if let Some(ch) = u32::from_str_radix(&h, 16).ok().and_then(char::from_u32) {
                    out.push(ch)
                }
            }
            Some('u') => {
                let h: String = it.by_ref().take(4).collect();
                if let Some(ch) = u32::from_str_radix(&h, 16).ok().and_then(char::from_u32) {
                    out.push(ch)
                }
            }
            Some(o) => out.push(o),
            None => {}
        }
    }
    out
}

/// `decodeSnapSave`: unpacks the `eval(function(h,u,n,t,e,r){...}("...",N,"...",N,N,N))` packer.
pub fn decode_snapsave(data: &str) -> String {
    let re = re!(r#"(?s)eval\(function\(h,u,n,t,e,r\)\{.*?\}\("(.*?)",(\d+),"(.*?)",(\d+),(\d+),(\d+)\)\)"#);
    let Some(c) = re.captures(data) else {
        return data.to_string();
    };
    let h = &c[1];
    let n: Vec<char> = c[3].chars().collect();
    let t: i64 = c[4].parse().unwrap_or(0);
    let e: usize = c[5].parse().unwrap_or(0);
    if e >= n.len() || e < 2 {
        return data.to_string();
    }
    let delim = n[e];
    let mut bytes: Vec<u8> = vec![];
    for part in h.split(delim) {
        if part.is_empty() {
            continue;
        }
        let mut val: i64 = 0;
        for ch in part.chars() {
            let idx = n.iter().position(|x| *x == ch).map(|p| p as i64).unwrap_or(-1);
            val = val * e as i64 + idx;
        }
        let code = val - t;
        // JS builds a binary string then decodes it as UTF-8 (decodeURIComponent(escape(..)))
        if (0..=255).contains(&code) {
            bytes.push(code as u8);
        }
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `extractFinalUrl` (SnapSave): returns (url, is_render).
pub fn extract_final_url(input: &str) -> Option<(String, bool)> {
    let mut raw = input.trim().trim_matches(|c| c == '"' || c == '\'' || c == '\\').to_string();
    if raw.is_empty() {
        return None;
    }
    let mut is_render = false;
    if raw.contains("get_progressApi") || raw.contains("get_progress") {
        is_render = true;
        if let Some(t) = cap1(re!(r#"token=([^&'"]+)"#), &raw) {
            raw = t;
        }
    }
    if raw.contains('.') && !raw.starts_with("http") {
        if let Some(p) = jwt_payload(&raw) {
            if let Some(v) = p.get("video_url").and_then(|v| v.as_str()) {
                return Some((v.to_string(), true));
            }
            if let Some(v) = p.get("url").and_then(|v| v.as_str()) {
                return Some((v.to_string(), false));
            }
        }
    }
    if let Some(r) = raw.strip_prefix("//") {
        return Some((format!("https://{r}"), is_render));
    }
    if raw.starts_with('/') {
        return Some((format!("https://snapsave.app{raw}"), is_render));
    }
    Some((raw, is_render))
}

/// "01. " style prefixes padded to the width of `total`.
pub fn num_prefix(i: usize, total: usize) -> String {
    let w = total.to_string().len();
    format!("{:0w$}. ", i + 1, w = w)
}

// ---------- HTML query helpers (cheerio / DOMParser replacement) ----------

pub fn sel(css: &str) -> Selector {
    Selector::parse(css).unwrap_or_else(|e| panic!("bad selector {css}: {e:?}"))
}

pub trait Q<'a> {
    fn q(self, css: &str) -> Option<ElementRef<'a>>;
    fn qa(self, css: &str) -> Vec<ElementRef<'a>>;
}

impl<'a> Q<'a> for &'a Html {
    fn q(self, css: &str) -> Option<ElementRef<'a>> {
        self.select(&sel(css)).next()
    }
    fn qa(self, css: &str) -> Vec<ElementRef<'a>> {
        self.select(&sel(css)).collect()
    }
}

impl<'a> Q<'a> for ElementRef<'a> {
    fn q(self, css: &str) -> Option<ElementRef<'a>> {
        self.select(&sel(css)).next()
    }
    fn qa(self, css: &str) -> Vec<ElementRef<'a>> {
        self.select(&sel(css)).collect()
    }
}

pub fn text(e: ElementRef) -> String {
    e.text().collect::<String>().trim().to_string()
}

pub fn attr(e: ElementRef, name: &str) -> Option<String> {
    e.value().attr(name).map(|s| s.to_string())
}

pub fn attr_or(e: Option<ElementRef>, name: &str) -> String {
    e.and_then(|e| attr(e, name)).unwrap_or_default()
}

pub fn has_class(e: ElementRef, class: &str) -> bool {
    e.value().classes().any(|c| c == class)
}

/// `el.closest(css)`.
pub fn closest<'a>(e: ElementRef<'a>, css: &str) -> Option<ElementRef<'a>> {
    let s = sel(css);
    if s.matches(&e) {
        return Some(e);
    }
    e.ancestors().filter_map(ElementRef::wrap).find(|a| s.matches(a))
}

pub fn is_ancestor(anc: ElementRef, e: ElementRef) -> bool {
    e.ancestors().any(|n| n.id() == anc.id())
}

pub fn html(s: &str) -> Html {
    Html::parse_document(s)
}

/// Form inputs of a form element as ordered (name, value) pairs.
pub fn form_inputs(form: ElementRef) -> Vec<(String, String)> {
    form.qa("input").into_iter().filter_map(|i| attr(i, "name").map(|n| (n, attr(i, "value").unwrap_or_default()))).collect()
}

// ---------- JSON helpers ----------

/// Non-empty string at a JSON pointer (numbers are stringified, like JS template use).
pub fn js(v: &Value, ptr: &str) -> Option<String> {
    match v.pointer(ptr)? {
        Value::String(s) if !s.is_empty() => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

/// Last element of an array at a pointer (`.slice(-1)[0]`).
pub fn jlast<'a>(v: &'a Value, ptr: &str) -> Option<&'a Value> {
    v.pointer(ptr)?.as_array()?.last()
}

pub fn jarr<'a>(v: &'a Value, ptr: &str) -> &'a [Value] {
    v.pointer(ptr).and_then(|x| x.as_array()).map(|a| a.as_slice()).unwrap_or(&[])
}

/// Truthiness of a JSON value as in JS.
pub fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().map(|f| f != 0.0).unwrap_or(true),
        Some(Value::String(s)) => !s.is_empty(),
        _ => true,
    }
}

/// Finds the balanced `{...}` object at the start of `s`, respecting strings.
pub fn balanced_object(s: &str) -> Option<&str> {
    let b = s.as_bytes();
    let (mut depth, mut in_str, mut q, mut esc) = (0i32, false, 0u8, false);
    for (i, &c) in b.iter().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if c == b'\\' {
            esc = true;
            continue;
        }
        if in_str {
            if c == q {
                in_str = false;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => {
                in_str = true;
                q = c;
            }
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&s[..=i]);
                }
            }
            _ => {}
        }
    }
    None
}

pub fn human_bytes(b: u64) -> String {
    const U: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut f = b as f64;
    let mut i = 0;
    while f >= 1024.0 && i < U.len() - 1 {
        f /= 1024.0;
        i += 1;
    }
    if i == 0 { format!("{b} B") } else { format!("{f:.1} {}", U[i]) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entities_and_strip() {
        assert_eq!(decode_html_entities("a &amp; b &#39;x&#x27; &lt;"), "a & b 'x' <");
        assert_eq!(strip_html("<b>Hi</b><br/>there&nbsp;you"), "Hi there you");
    }

    #[test]
    fn urls() {
        assert_eq!(clean_url("https://youtu.be/dQw4w9WgXcQ?si=x"), "https://www.youtube.com/watch?v=dQw4w9WgXcQ");
        assert_eq!(extract_clean_url("look \u{200B}https://x.com/a/status/1 wow"), "https://x.com/a/status/1");
        assert_eq!(extract_urls("a https://a.com/x, b https://b.com/y. https://a.com/x").len(), 2);
        assert_eq!(enc("a b&c/é"), "a%20b%26c%2F%C3%A9");
    }

    #[test]
    fn snapsave_unpack() {
        // Packs "<a>" with alphabet "abc", e=3 (delimiter 'd'? n[e] must be delimiter), t=0.
        // n = "abcd": digits a=0 b=1 c=2, delimiter n[3]='d'. '<'=60 = 2*27+0*9+2*3+0 → "cacaa"? build programmatically.
        let n = "abcd";
        let enc_char = |code: u32| {
            let mut s = String::new();
            let mut v = code;
            while v > 0 {
                s.insert(0, n.chars().nth((v % 3) as usize).unwrap());
                v /= 3;
            }
            s
        };
        let h: String = "<a>".chars().map(|c| format!("{}d", enc_char(c as u32))).collect();
        let packed = format!("eval(function(h,u,n,t,e,r){{r=\"\"}}(\"{h}\",1,\"{n}\",0,3,0))");
        assert_eq!(decode_snapsave(&packed), "<a>");
    }

    #[test]
    fn js_strings() {
        assert_eq!(js_unescape(r#"<a href=\"x\">\u0041\/</a>"#), r#"<a href="x">A/</a>"#);
    }

    #[test]
    fn balanced() {
        assert_eq!(balanced_object(r#"{"a":"}{","b":{"c":1}} trailing"#), Some(r#"{"a":"}{","b":{"c":1}}"#));
    }

    #[test]
    fn html_query() {
        let d = html(r#"<div class="c"><form name="f"><input name="a" value="1"><input name="b"></form></div>"#);
        let f = d.q("form[name=\"f\"]").unwrap();
        assert_eq!(form_inputs(f), vec![("a".into(), "1".into()), ("b".into(), "".into())]);
        assert!(closest(f, ".c").is_some());
    }
}

/// System clipboard text (desktop only).
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}
#[cfg(target_os = "android")]
pub fn clipboard_text() -> Option<String> {
    crate::android::clipboard_get()
}
#[cfg(target_os = "ios")]
pub fn clipboard_text() -> Option<String> {
    None
}
