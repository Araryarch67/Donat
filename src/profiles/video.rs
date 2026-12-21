//! Video-first feeds: TikTok (TikWM), YouTube (ytInitialData + innertube), Bilibili, Douyin.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

use super::{FeedItem, FeedPage, Profile, fmt_count, fmt_duration, num};
use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

// ---------------- TikTok ----------------

fn tikwm(path: &str) -> Result<Value> {
    // TikWM allows ~1 request/second; retry once after a pause when throttled.
    for attempt in 0..3 {
        let v = http::get(format!("https://www.tikwm.com/api/{path}")).ua(CHROME_DESKTOP_UA).name("TikWM").json()?;
        if v.get("code").and_then(|c| c.as_i64()) == Some(0) {
            return Ok(v["data"].clone());
        }
        let msg = js(&v, "/msg").unwrap_or_default();
        if attempt < 2 && msg.to_lowercase().contains("limit") {
            std::thread::sleep(std::time::Duration::from_millis(1200));
            continue;
        }
        bail!("TikTok: {}", if msg.is_empty() { "user not found".into() } else { msg });
    }
    Err(anyhow!("TikTok: rate limited, try again"))
}

fn tikwm_url(u: &str) -> String {
    if u.starts_with('/') { format!("https://www.tikwm.com{u}") } else { u.to_string() }
}

/// Feed item (with ready download links) from a TikWM post object.
fn tiktok_feed_item(v: &Value, user: &str) -> FeedItem {
    let id = js(v, "/video_id").or_else(|| js(v, "/aweme_id")).unwrap_or_default();
    let title = js(v, "/title").filter(|t| !t.is_empty()).unwrap_or(format!("TikTok {id}"));
    let cover = js(v, "/cover").or_else(|| js(v, "/origin_cover")).map(|c| tikwm_url(&c));
    let url = format!("https://www.tiktok.com/@{user}/video/{id}");
    let images = jarr(v, "/images");
    let mut dl = vec![];
    if !images.is_empty() {
        for (i, im) in images.iter().enumerate() {
            if let Some(u) = im.as_str() {
                dl.push(MediaItem::new(format!("Photo {}", i + 1), u).ext("jpg"));
            }
        }
    } else {
        if let Some(p) = js(v, "/hdplay").filter(|s| !s.is_empty()) {
            dl.push(MediaItem::new("MP4 HD", tikwm_url(&p)).ext("mp4"));
        }
        if let Some(p) = js(v, "/play") {
            dl.push(MediaItem::new("MP4", tikwm_url(&p)).ext("mp4"));
        }
        if let Some(p) = js(v, "/wmplay") {
            dl.push(MediaItem::new("MP4 (Watermark)", tikwm_url(&p)).ext("mp4").mirror(true));
        }
    }
    if let Some(m) = js(v, "/music").or_else(|| js(v, "/music_info/play")) {
        dl.push(MediaItem::new("MP3", tikwm_url(&m)).ext("mp3"));
    }
    let media = MediaInfo::new(title.clone(), dl, &url).author(user).thumb(cover.clone());
    FeedItem {
        id,
        url,
        title,
        thumbnail: cover,
        kind: if images.is_empty() { "video".into() } else { "album".into() },
        duration: num(v, "/duration").filter(|d| *d > 0).map(fmt_duration),
        stats: num(v, "/play_count").map(|n| format!("▶ {}", fmt_count(n))),
        media: Some(media),
    }
}

/// Creator embed page: profile + latest ~10 videos, no signing needed.
fn tiktok_embed(user: &str) -> Result<FeedPage> {
    let h = http::get(format!("https://www.tiktok.com/embed/@{}", enc(user))).ua(CHROME_DESKTOP_UA).name("TikTok").text()?;
    let raw = cap1(re!(r#"(?s)<script id="__FRONTITY_CONNECT_STATE__" type="application/json">(.*?)</script>"#), &h).ok_or_else(|| anyhow!("TikTok user not found: @{user}"))?;
    let d: Value = serde_json::from_str(&raw)?;
    let data = d.pointer("/source/data").and_then(|v| v.as_object()).and_then(|o| o.values().find(|v| v.get("videoList").is_some())).ok_or_else(|| anyhow!("TikTok user not found: @{user}"))?;
    let u = &data["userInfo"];
    let profile = Profile {
        username: js(u, "/uniqueId").unwrap_or(user.into()),
        display_name: js(u, "/nickname").unwrap_or_default(),
        avatar: js(u, "/avatarThumbUrl"),
        bio: js(u, "/signature").unwrap_or_default(),
        followers: num(u, "/followerCount"),
        posts: num(u, "/videoCount"),
        url: format!("https://www.tiktok.com/@{user}"),
        ..Default::default()
    };
    if truthy(u.get("privateAccount")) {
        bail!("@{user} is a private account.");
    }
    let items = jarr(data, "/videoList")
        .iter()
        .filter_map(|v| {
            let id = js(v, "/id")?;
            Some(FeedItem {
                url: format!("https://www.tiktok.com/@{user}/video/{id}"),
                title: js(v, "/desc").map(|d| collapse_ws(&d)).filter(|d| !d.is_empty()).unwrap_or(format!("TikTok {id}")),
                thumbnail: js(v, "/coverUrl").or_else(|| js(v, "/originCoverUrl")),
                kind: "video".into(),
                duration: num(v, "/duration").filter(|d| *d > 0).map(fmt_duration),
                stats: num(v, "/playCount").map(|n| format!("▶ {}", fmt_count(n))),
                id,
                media: None,
            })
        })
        .collect();
    Ok(FeedPage { profile, items, cursor: Some("tikwm:0".into()) })
}

pub fn tiktok(user: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let Some(c) = cursor else {
        return tiktok_embed(user);
    };
    // Older posts: TikWM's paging API (may be unavailable when it sits behind a challenge page).
    let c = c.trim_start_matches("tikwm:");
    let d = tikwm(&format!("user/posts?unique_id={}&count=20&cursor={c}", enc(user)))
        .map_err(|_| anyhow!("Older TikTok posts are unavailable right now (paging service blocked). The latest posts are shown."))?;
    let mut items: Vec<FeedItem> = jarr(&d, "/videos").iter().map(|v| tiktok_feed_item(v, user)).collect();
    if c == "0" {
        // The embed already showed the newest ~10.
        items.drain(..items.len().min(10));
    }
    let more = truthy(d.get("hasMore"));
    let profile = Profile { username: user.into(), url: format!("https://www.tiktok.com/@{user}"), ..Default::default() };
    Ok(FeedPage { profile, items, cursor: if more { js(&d, "/cursor").map(|x| format!("tikwm:{x}")) } else { None } })
}

// ---------------- YouTube ----------------

fn yt_text(v: &Value) -> String {
    js(v, "/simpleText").or_else(|| js(v, "/content")).unwrap_or_else(|| jarr(v, "/runs").iter().filter_map(|r| js(r, "/text")).collect::<String>())
}

fn yt_items(list: &[Value], out: &mut Vec<FeedItem>, cont: &mut Option<String>) {
    for it in list {
        if let Some(t) = js(it, "/continuationItemRenderer/continuationEndpoint/continuationCommand/token") {
            *cont = Some(t);
            continue;
        }
        let c = it.pointer("/richItemRenderer/content").unwrap_or(it);
        if let Some(v) = c.get("videoRenderer").or_else(|| c.get("gridVideoRenderer")) {
            let Some(id) = js(v, "/videoId") else {
                continue;
            };
            out.push(FeedItem {
                url: format!("https://www.youtube.com/watch?v={id}"),
                title: yt_text(&v["title"]),
                thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
                kind: "video".into(),
                duration: Some(yt_text(&v["lengthText"])).filter(|s| !s.is_empty()),
                stats: Some(yt_text(&v["viewCountText"])).filter(|s| !s.is_empty()),
                id,
                media: None,
            });
        } else if let Some(v) = c.get("lockupViewModel") {
            let Some(id) = js(v, "/contentId") else {
                continue;
            };
            let meta = v.pointer("/metadata/lockupMetadataViewModel");
            let title = meta.and_then(|m| js(m, "/title/content")).unwrap_or_default();
            let dur = v.to_string();
            let duration = cap1(re!(r#""text":"(\d+:\d{2}(?::\d{2})?)""#), &dur);
            let stats = cap1(re!(r#""content":"([^"]*(?:views|ditonton|x ditonton)[^"]*)""#), &dur);
            out.push(FeedItem {
                url: format!("https://www.youtube.com/watch?v={id}"),
                title,
                thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
                kind: "video".into(),
                duration,
                stats,
                id,
                media: None,
            });
        } else if let Some(v) = c.get("shortsLockupViewModel") {
            let Some(id) = js(v, "/onTap/innertubeCommand/reelWatchEndpoint/videoId") else {
                continue;
            };
            out.push(FeedItem {
                url: format!("https://www.youtube.com/shorts/{id}"),
                title: js(v, "/overlayMetadata/primaryText/content").unwrap_or_default(),
                thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
                kind: "video".into(),
                stats: js(v, "/overlayMetadata/secondaryText/content"),
                id,
                ..Default::default()
            });
        }
    }
}

fn find_key<'a>(v: &'a Value, key: &str) -> Option<&'a Value> {
    match v {
        Value::Object(m) => m.get(key).or_else(|| m.values().find_map(|x| find_key(x, key))),
        Value::Array(a) => a.iter().find_map(|x| find_key(x, key)),
        _ => None,
    }
}

pub fn youtube(handle: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let base = format!("https://www.youtube.com/{handle}");
    let mut profile = Profile { username: handle.into(), url: base.clone(), ..Default::default() };
    let mut items = vec![];
    let mut cont = None;
    if let Some(c) = cursor {
        let (token, ver) = c.split_once('|').unwrap_or((c, "2.20250101.00.00"));
        let body = json!({"context": {"client": {"clientName": "WEB", "clientVersion": ver, "hl": "en"}}, "continuation": token});
        let d = http::post("https://www.youtube.com/youtubei/v1/browse?prettyPrint=false").ua(CHROME_DESKTOP_UA).json_body(&body).name("YouTube").json()?;
        let list = jarr(&d, "/onResponseReceivedActions/0/appendContinuationItemsAction/continuationItems");
        yt_items(list, &mut items, &mut cont);
        return Ok(FeedPage { profile, items, cursor: cont.map(|t| format!("{t}|{ver}")) });
    }
    let h = http::get(format!("{base}/videos")).ua(CHROME_DESKTOP_UA).header("Accept-Language", "en-US,en;q=0.9").header("Cookie", "CONSENT=YES+1; SOCS=CAI").name("YouTube").text()?;
    let ver = cap1(re!(r#""INNERTUBE_CONTEXT_CLIENT_VERSION":"([^"]+)""#), &h).unwrap_or("2.20250101.00.00".into());
    let raw = cap1(re!(r"(?s)var ytInitialData = (\{.*?\});</script>"), &h).ok_or_else(|| anyhow!("YouTube channel not found: {handle}"))?;
    let d: Value = serde_json::from_str(&raw)?;
    if let Some(m) = d.pointer("/metadata/channelMetadataRenderer") {
        profile.display_name = js(m, "/title").unwrap_or_default();
        profile.bio = js(m, "/description").unwrap_or_default();
        profile.avatar = jarr(m, "/avatar/thumbnails").last().and_then(|t| js(t, "/url"));
        if let Some(v) = js(m, "/vanityChannelUrl") {
            profile.url = v.replace("http://", "https://");
        }
    }
    let header = d.pointer("/header").map(|h| h.to_string()).unwrap_or_default();
    profile.followers = cap1(re!(r#""content":"([\d.,]+[KMB]?) subscribers""#), &header).and_then(|s| parse_short(&s));
    profile.posts = cap1(re!(r#""content":"([\d.,]+[KMB]?) videos""#), &header).and_then(|s| parse_short(&s));
    let tabs = jarr(&d, "/contents/twoColumnBrowseResultsRenderer/tabs");
    let grid = tabs
        .iter()
        .find(|t| t.pointer("/tabRenderer/selected").and_then(|s| s.as_bool()) == Some(true))
        .and_then(|t| find_key(t, "richGridRenderer"))
        .ok_or_else(|| anyhow!("This channel has no public videos."))?;
    yt_items(jarr(grid, "/contents"), &mut items, &mut cont);
    Ok(FeedPage { profile, items, cursor: cont.map(|t| format!("{t}|{ver}")) })
}

fn parse_short(s: &str) -> Option<u64> {
    let s = s.replace(',', "");
    let (n, m) = match s.chars().last()? {
        'K' => (&s[..s.len() - 1], 1e3),
        'M' => (&s[..s.len() - 1], 1e6),
        'B' => (&s[..s.len() - 1], 1e9),
        _ => (&s[..], 1.0),
    };
    n.parse::<f64>().ok().map(|x| (x * m) as u64)
}

// ---------------- Bilibili ----------------

static BUVID: once_cell::sync::Lazy<std::sync::Mutex<String>> = once_cell::sync::Lazy::new(Default::default);

/// Anonymous device id; without it the API answers risk-control error pages.
pub fn bili_buvid() -> String {
    let mut g = BUVID.lock().unwrap();
    if g.is_empty() {
        if let Ok(v) = http::get("https://api.bilibili.com/x/frontend/finger/spi").ua(CHROME_DESKTOP_UA).name("Bilibili").json() {
            *g = js(&v, "/data/b_3").unwrap_or_default();
        }
    }
    g.clone()
}

pub fn bilibili(uid: &str, cursor: Option<&str>) -> Result<FeedPage> {
    if !uid.chars().all(|c| c.is_ascii_digit()) {
        bail!("Bilibili needs a numeric UID (from space.bilibili.com/<uid>).");
    }
    let pn: u64 = cursor.and_then(|c| c.parse().ok()).unwrap_or(1);
    let buvid = bili_buvid();
    let hdr = |r: http::Req| r.ua(CHROME_DESKTOP_UA).header("Referer", format!("https://space.bilibili.com/{uid}/")).header("Cookie", format!("buvid3={buvid}"));
    let mut profile = Profile { username: uid.into(), url: format!("https://space.bilibili.com/{uid}"), ..Default::default() };
    if pn == 1 {
        if let Ok(c) = hdr(http::get(format!("https://api.bilibili.com/x/web-interface/card?mid={uid}"))).name("Bilibili").json() {
            profile.display_name = js(&c, "/data/card/name").unwrap_or_default();
            profile.avatar = js(&c, "/data/card/face").map(|f| https(&f));
            profile.bio = js(&c, "/data/card/sign").unwrap_or_default();
            profile.followers = num(&c, "/data/follower").or_else(|| num(&c, "/data/card/fans"));
            profile.posts = num(&c, "/data/archive_count");
        }
    }
    let d = hdr(http::get(format!("https://api.bilibili.com/x/series/recArchivesByKeywords?mid={uid}&keywords=&ps=30&pn={pn}"))).name("Bilibili").json()?;
    if num(&d, "/code").unwrap_or(0) != 0 {
        bail!("Bilibili: {}", js(&d, "/message").unwrap_or("request rejected".into()));
    }
    let items: Vec<FeedItem> = jarr(&d, "/data/archives")
        .iter()
        .filter_map(|a| {
            let bvid = js(a, "/bvid")?;
            Some(FeedItem {
                url: format!("https://www.bilibili.com/video/{bvid}"),
                title: js(a, "/title").unwrap_or_default(),
                thumbnail: js(a, "/pic").map(|p| https(&p)),
                kind: "video".into(),
                duration: num(a, "/duration").map(fmt_duration),
                stats: num(a, "/stat/view").map(|n| format!("▶ {}", fmt_count(n))),
                id: bvid,
                media: None,
            })
        })
        .collect();
    let total = num(&d, "/data/page/total").unwrap_or(0);
    let more = pn * 30 < total;
    Ok(FeedPage { profile, items, cursor: more.then(|| (pn + 1).to_string()) })
}

// ---------------- Douyin ----------------

pub fn douyin(input: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let sec = cap1(re!(r"douyin\.com/user/([A-Za-z0-9_-]+)"), input).unwrap_or(input.to_string());
    let url = format!("https://www.douyin.com/user/{sec}");
    // shortcut: first page only from the SSR HTML; Douyin's paging API needs request signing.
    let items = super::harvest(&url, CHROME_DESKTOP_UA, re!(r"/video/(\d{15,})"), "https://www.douyin.com", "video")?;
    let items = items.into_iter().map(|mut i| {
        i.url = format!("https://www.douyin.com/video/{}", i.id);
        i
    });
    Ok(FeedPage { profile: Profile { username: sec, url, ..Default::default() }, items: items.collect(), cursor: None })
}
