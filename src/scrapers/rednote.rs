//! Port of src-scrapers/rednote.js (Xiaohongshu SSR state / OpenGraph).

use anyhow::{Result, bail};
use serde_json::Value;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

fn landing(title: &str, img: &str) -> bool {
    ["你的生活兴趣社区", "你访问的页面不见了", "页面不见了", "404 Not Found", "Page Not Found"].iter().any(|t| title.contains(t))
        || img.contains("e6214e4fbfae2cf14d634d4296916e8a5eaefdf4")
        || img.contains("fe-platform")
}

fn note_like(v: &Value) -> bool {
    v.is_object() && (truthy(v.get("title")) || truthy(v.get("desc")) || truthy(v.get("imageList")) || truthy(v.get("video")))
}

fn find_note(state: &Value) -> Option<Value> {
    if let Some(nd) = state.pointer("/noteData/data/noteData").filter(|v| note_like(v)) {
        return Some(nd.clone());
    }
    if let Some(map) = state.pointer("/note/noteDetailMap").and_then(|m| m.as_object()) {
        for item in map.values() {
            let nd = item.get("note").unwrap_or(item);
            if note_like(nd) {
                return Some(nd.clone());
            }
        }
    }
    ["/noteData/note", "/noteData", "/note/firstNote", "/feed/note", "/firstNote"].iter().filter_map(|p| state.pointer(p)).find(|c| note_like(c)).cloned()
}

fn img_url(img: &Value, original_first: bool) -> Option<String> {
    let keys = if original_first { ["/urlOriginal", "/urlDefault", "/url"] } else { ["/urlDefault", "/urlOriginal", "/url"] };
    keys.iter().find_map(|k| js(img, k)).map(|u| https(&u))
}

pub fn extract(html_s: &str, src: &str) -> Option<MediaInfo> {
    let state_re = [
        re!(r"(?s)window\.__INITIAL_STATE__\s*=\s*(\{.+?\});?</script>"),
        re!(r"(?s)window\.__INITIAL_DATA__\s*=\s*(\{.+?\});?</script>"),
        re!(r"(?s)__INITIAL_STATE__\s*=\s*(\{.+?\});?</script>"),
        re!(r"(?s)window\.__PRELOADED_STATE__\s*=\s*(\{.+?\});?</script>"),
    ];
    if let Some(raw) = state_re.iter().find_map(|r| cap1(r, html_s)) {
        let raw = re!(r":\s*undefined").replace_all(raw.trim_end_matches(';'), ":null").into_owned();
        if let Some(note) = serde_json::from_str::<Value>(&raw).ok().and_then(|s| find_note(&s)) {
            let title = js(&note, "/title").or_else(|| js(&note, "/desc")).unwrap_or("RedNote Post".into());
            let author = js(&note, "/user/nickname").or_else(|| js(&note, "/user/nickName")).unwrap_or("RedNote Creator".into());
            let imgs = jarr(&note, "/imageList");
            let thumb = imgs.first().and_then(|i| img_url(i, false));
            if !landing(&title, thumb.as_deref().unwrap_or("")) {
                let mut dl = vec![];
                if let Some(media) = note.pointer("/video/media") {
                    let mut v = None;
                    for c in ["h264", "h265", "h266", "av1"] {
                        if let Some(first) = jarr(media, &format!("/stream/{c}")).first() {
                            v = js(first, "/masterUrl").or_else(|| js(first, "/backupUrls/0")).or_else(|| js(first, "/url"));
                            if v.is_some() {
                                break;
                            }
                        }
                    }
                    if let Some(u) = v.or_else(|| js(media, "/video/masterUrl")) {
                        dl.push(MediaItem::new("MP4", https(&u)));
                    }
                }
                for i in imgs {
                    if let Some(u) = img_url(i, true) {
                        dl.push(MediaItem::new("PHOTO", u));
                    }
                }
                if !dl.is_empty() {
                    return Some(MediaInfo::new(title, dl, src).author(author).thumb(thumb));
                }
            }
        }
    }
    let og_title = cap1(re!(r#"(?i)<meta\s+property="og:title"\s+content="([^"]+)""#), html_s)
        .or_else(|| cap1(re!(r#"(?i)<meta\s+name="og:title"\s+content="([^"]+)""#), html_s))
        .or_else(|| cap1(re!(r"(?i)<title>([^<]+)</title>"), html_s))
        .unwrap_or_default();
    let og_img = cap1(re!(r#"(?i)<meta\s+property="og:image"\s+content="([^"]+)""#), html_s).or_else(|| cap1(re!(r#"(?i)<meta\s+name="og:image"\s+content="([^"]+)""#), html_s));
    let og_vid = cap1(re!(r#"(?i)<meta\s+property="og:video"\s+content="([^"]+)""#), html_s).or_else(|| cap1(re!(r#"(?i)<meta\s+property="og:video:url"\s+content="([^"]+)""#), html_s));
    let img = og_img.as_deref().map(https).unwrap_or_default();
    if !landing(&og_title, &img) && (og_img.is_some() || og_vid.is_some()) {
        let title = re!(r"(?i) - (?:小红书|RedNote).*").replace(&og_title, "").into_owned();
        let mut dl = vec![];
        if let Some(v) = og_vid {
            dl.push(MediaItem::new("MP4", https(&v)));
        }
        if !img.is_empty() {
            dl.push(MediaItem::new("PHOTO", img.clone()));
        }
        if !dl.is_empty() {
            return Some(MediaInfo::new(if title.is_empty() { "RedNote Post".into() } else { title }, dl, src).author("RedNote Creator").thumb(Some(img)));
        }
    }
    None
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let mut clean = extract_clean_url(url);
    let uas = [CHROME_DESKTOP_UA, CHROME_MOBILE_UA];
    let mut note_id: Option<String> = None;
    if clean.contains("xhslink.com") || clean.contains("xhslink.cn") {
        for ua in uas {
            let Ok(r) = http::get(&clean).ua(ua).name("RedNote Redirect").send() else {
                continue;
            };
            let body = r.text();
            if let Some(m) = extract(&body, url) {
                return Ok(m);
            }
            if let Some(id) = cap1(re!(r"(?i)/([a-f0-9]{24})"), &format!("{} {body}", r.url)) {
                note_id = Some(id);
            }
            if !r.url.contains("xhslink.com") {
                clean = r.url.clone();
                break;
            }
        }
    }
    if note_id.is_none() {
        note_id = cap1(re!(r"(?i)/(?:explore|discovery/item|red_video)/([a-f0-9]{24})"), &clean).or_else(|| cap1(re!(r"(?i)/([a-f0-9]{24})"), &clean));
    }
    let mut targets = vec![];
    if !clean.contains("xhslink.com") && !clean.contains("xhslink.cn") {
        targets.push(clean.clone());
    }
    if let Some(id) = &note_id {
        targets.push(format!("https://www.xiaohongshu.com/explore/{id}"));
        targets.push(format!("https://www.rednote.com/discovery/item/{id}"));
        targets.push(format!("https://www.rednote.com/explore/{id}"));
        targets.push(format!("https://www.xiaohongshu.com/discovery/item/{id}"));
    }
    for t in &targets {
        for ua in uas {
            if let Ok(h) = http::get(t)
                .ua(ua)
                .header("Cookie", "a1=18a1234567890abcdef1234567890abc; webId=1234567890abcdef")
                .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
                .name("RedNote Direct HTML")
                .text()
            {
                if let Some(m) = extract(&h, url) {
                    return Ok(m);
                }
            }
        }
    }
    bail!("RedNote post not found or link has expired.")
}

#[cfg(test)]
mod tests {
    #[test]
    fn state() {
        let h = r#"<script>window.__INITIAL_STATE__={"note":{"noteDetailMap":{"x":{"note":{"title":"T","imageList":[{"urlDefault":"//a/1.jpg"}],"user":{"nickname":"N"}}}}},"z":undefined};</script>"#;
        let m = super::extract(h, "s").unwrap();
        assert_eq!(m.title, "T");
        assert_eq!(m.downloads[0].url, "https://a/1.jpg");
    }
}
