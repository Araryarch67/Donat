//! Port of src-scrapers/bilibili.js (bilibili.com web API + bilibili.tv intl gateway).

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

const BUA: &str = "Bilibili/1.0";

fn tv_item(u: String, kind: String) -> MediaItem {
    MediaItem::new(kind, https(&u)).header("Referer", "https://www.bilibili.tv/")
}

fn bilibili_tv(clean: &str, src: &str) -> Result<MediaInfo> {
    let u = url::Url::parse(clean)?;
    let clean = format!("{}{}", u.origin().ascii_serialization(), u.path());
    let parts: Vec<&str> = u.path().split('/').filter(|s| !s.is_empty()).collect();
    let is_num = |s: &&&str| !s.is_empty() && s.chars().all(|c| c.is_ascii_digit());
    let (mut tipo, mut id, mut season): (&str, Option<String>, Option<String>) = ("", None, None);
    if let Some(i) = parts.iter().position(|p| *p == "video") {
        if let Some(a) = parts.get(i + 1).filter(is_num) {
            tipo = "video";
            id = Some(a.to_string());
        }
    }
    if let Some(i) = parts.iter().position(|p| *p == "play") {
        let nums: Vec<&&str> = parts[i + 1..].iter().filter(is_num).collect();
        if nums.len() > 1 {
            tipo = "anime";
            id = Some(nums[1].to_string());
        } else if nums.len() == 1 {
            tipo = "anime";
            season = Some(nums[0].to_string());
        }
    }
    if tipo.is_empty() {
        bail!("Could not parse Bilibili.tv video or episode ID.");
    }
    let mut title = "Bilibili.tv Video".to_string();
    let mut thumb: Option<String> = None;
    let page = http::get(&clean).name("Bilibili Metadata").text().unwrap_or_default();
    if let Some(t) = cap1(re!(r"(?i)<title>([^<]+)</title>"), &page) {
        title = t.trim().to_string();
    }
    thumb = cap1(re!(r#"(?i)<meta\s+property="og:image"\s+content="([^"]+)""#), &page).or_else(|| cap1(re!(r#"(?i)<meta\s+name="twitter:image"\s+content="([^"]+)""#), &page)).or(thumb);
    if tipo == "anime" && id.is_none() {
        if let Some(s) = &season {
            if let Ok(ep) = http::get(format!("https://api.bilibili.tv/intl/gateway/web/v2/ogv/play/episodes?season_id={s}&platform=web&s_locale=en_US")).name("Bilibili Episodes").json() {
                for sec in jarr(&ep, "/data/sections") {
                    if let Some(first) = jarr(sec, "/episodes").first() {
                        id = js(first, "/episode_id").or_else(|| js(first, "/ep_id")).or_else(|| js(first, "/id"));
                        if title == "Bilibili.tv Video" {
                            if let Some(t) = js(first, "/title_display") {
                                title = t;
                            }
                        }
                        if thumb.is_none() {
                            thumb = js(first, "/cover");
                        }
                        break;
                    }
                }
            }
            if id.is_none() {
                id = cap1(re!(r#""episode_id"\s*:\s*"?(\d+)"#), &page).or_else(|| cap1(re!(r#""ep_id"\s*:\s*(\d+)"#), &page));
            }
        }
    }
    let mut dl = vec![];
    if tipo == "anime" {
        let param = match (&id, &season) {
            (Some(i), _) => format!("ep_id={i}"),
            (None, Some(s)) => format!("season_id={s}"),
            _ => String::new(),
        };
        if let Ok(v2) = http::get(format!("https://api.bilibili.tv/intl/gateway/v2/ogv/playurl?{param}&platform=web&s_locale=en_US")).name("Bilibili OGV v2").json() {
            let vi = &v2["data"]["video_info"];
            for s in jarr(vi, "/stream_list") {
                let play = js(s, "/url").or_else(|| js(s, "/url_list/0/url")).or_else(|| js(s, "/dash_video/base_url")).or_else(|| js(s, "/dash_video/backup_url/0"));
                if let Some(p) = play {
                    let q = js(s, "/stream_info/display_desc")
                        .or_else(|| js(s, "/stream_info/description"))
                        .or_else(|| js(s, "/desc_words"))
                        .or_else(|| js(s, "/quality").map(|q| format!("{q}p")))
                        .unwrap_or("720p".into());
                    dl.push(tv_item(p, q));
                }
            }
            if dl.is_empty() {
                for v in jarr(vi, "/dash/video") {
                    if let Some(u) = js(v, "/base_url").or_else(|| js(v, "/backup_url/0")) {
                        dl.push(tv_item(u, format!("{}p", js(v, "/id").unwrap_or("360".into()))));
                    }
                }
            }
            for a in jarr(vi, "/dash/audio") {
                if let Some(u) = js(a, "/base_url").or_else(|| js(a, "/backup_url/0")) {
                    dl.push(tv_item(u, "MP3".into()));
                }
            }
        }
    }
    if dl.is_empty() {
        if let Some(i) = &id {
            if let Ok(p) = http::get(format!("https://api.bilibili.tv/intl/gateway/web/playurl?aid={i}&platform=web&s_locale=en_US")).name("Bilibili PlayURL").json() {
                let pu = &p["data"]["playurl"];
                let vids = if pu.get("video").is_some() { jarr(pu, "/video") } else { jarr(pu, "/durl") };
                for v in vids {
                    let u = js(v, "/video_resource/url").or_else(|| js(v, "/video_resource/backup_url/0")).or_else(|| js(v, "/url")).or_else(|| js(v, "/base_url"));
                    if let Some(u) = u {
                        let q = js(v, "/stream_info/desc_words").or_else(|| js(v, "/video_resource/quality").map(|q| format!("{q}p"))).unwrap_or("Video".into());
                        dl.push(tv_item(u, q));
                    }
                }
                for a in jarr(pu, "/audio_resource") {
                    if let Some(u) = js(a, "/url").or_else(|| js(a, "/backup_url/0")) {
                        dl.push(tv_item(u, "MP3".into()));
                    }
                }
            }
        }
    }
    if dl.is_empty() {
        bail!("No download links found for this Bilibili.tv video.");
    }
    Ok(MediaInfo::new(title, dl, src).thumb(thumb))
}

pub fn scrape(url: &str) -> Result<MediaInfo> {
    let mut clean = extract_clean_url(url);
    if clean.contains("b23.tv") || clean.contains("bili.im") {
        if let Ok(r) = http::get(&clean).ua(BUA).name("Bilibili Redirect").send() {
            if r.url != clean && !r.url.contains("b23.tv") {
                clean = r.url.clone();
            } else if let Some(h) =
                cap1(re!(r#"(?i)href="([^"]+)""#), &r.text()).or_else(|| re!(r#"(?i)https?://[a-zA-Z0-9.-]*bilibili\.com/video/[^\s"'<>]+"#).find(&r.text()).map(|m| m.as_str().to_string()))
            {
                clean = h.replace("&amp;", "&");
            }
        }
    }
    if clean.contains("bilibili.tv") {
        return bilibili_tv(&clean, url);
    }
    let bvid = cap1(re!(r"(?i)(BV[a-zA-Z0-9]+)"), &clean);
    let aid = cap1(re!(r"(?i)(?:video/av|[?&]aid=)(\d+)"), &clean);
    let view_url = match (&bvid, &aid) {
        (Some(b), _) => format!("https://api.bilibili.com/x/web-interface/view?bvid={b}"),
        (None, Some(a)) => format!("https://api.bilibili.com/x/web-interface/view?aid={a}"),
        _ => bail!("Could not extract Bilibili video ID (BV/AV)."),
    };
    let view = http::get(view_url).ua(BUA).name("Bilibili View Info").json()?;
    if view.get("code").and_then(|c| c.as_i64()) != Some(0) || view.get("data").is_none() {
        bail!("{}", js(&view, "/message").unwrap_or("Failed to fetch Bilibili video info.".into()));
    }
    let v = &view["data"];
    let mut title = js(v, "/title").unwrap_or("Bilibili Video".into());
    let thumb = js(v, "/pic").map(|p| https(&p));
    let author = js(v, "/owner/name").unwrap_or("Bilibili Creator".into());
    let real_bvid = js(v, "/bvid").or(bvid).unwrap_or_default();
    let target: i64 = url::Url::parse(&clean).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "p").and_then(|(_, v)| v.parse().ok())).unwrap_or(1);
    let mut cid = js(v, "/cid");
    let pages = jarr(v, "/pages");
    if let Some(p) = pages.iter().find(|p| p.get("page").and_then(|x| x.as_i64()) == Some(target)).or(pages.first()) {
        cid = js(p, "/cid").or(cid);
        if pages.len() > 1 {
            if let Some(part) = js(p, "/part") {
                title = format!("{title} - P{} {part}", js(p, "/page").unwrap_or_default());
            }
        }
    }
    let cid = cid.ok_or_else(|| anyhow!("Could not determine Bilibili video stream CID."))?;
    let headers = vec![("Referer".to_string(), "https://www.bilibili.com/".to_string()), ("User-Agent".to_string(), BUA.to_string())];
    let play = |qn: u32| -> Option<Value> {
        http::get(format!("https://api.bilibili.com/x/player/playurl?bvid={real_bvid}&cid={cid}&qn={qn}&fnval=1"))
            .ua(BUA)
            .name("Bilibili PlayURL")
            .json()
            .ok()
            .filter(|p| p.get("code").and_then(|c| c.as_i64()) == Some(0) && js(p, "/data/durl/0/url").is_some())
    };
    let mut dl = vec![];
    let mut accept: Vec<i64> = vec![];
    if let Some(p) = play(64) {
        let d = &p["data"];
        let q = d.get("quality").and_then(|x| x.as_i64()).unwrap_or(0);
        accept = jarr(d, "/accept_quality").iter().filter_map(|x| x.as_i64()).collect();
        let label = accept.iter().position(|x| *x == q).and_then(|i| js(d, &format!("/accept_description/{i}"))).unwrap_or(if q == 64 { "720P HD".into() } else { "Video".into() });
        dl.push(MediaItem::new(format!("{label} [MP4]"), js(d, "/durl/0/url").unwrap()).with_headers(&headers));
    }
    if accept.contains(&16) && !dl.iter().any(|d| d.kind.contains("360P")) {
        if let Some(p) = play(16) {
            dl.push(MediaItem::new("360P SD [MP4]", js(&p, "/data/durl/0/url").unwrap()).with_headers(&headers));
        }
    }
    if dl.is_empty() {
        bail!("No playable Bilibili video streams found.");
    }
    Ok(MediaInfo::new(title, dl, url).author(author).thumb(thumb))
}
