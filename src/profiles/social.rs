//! Social feeds: X/Twitter, Reddit, Pinterest, Pixiv, Weibo, Threads, Facebook, RedNote.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::{FeedItem, FeedPage, Profile, fmt_count, harvest, num};
use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::re;
use crate::util::*;

// ---------------- X / Twitter ----------------

fn tweet_media(t: &Value) -> Vec<MediaItem> {
    let media = if jarr(t, "/extended_entities/media").is_empty() { jarr(t, "/entities/media") } else { jarr(t, "/extended_entities/media") };
    media
        .iter()
        .enumerate()
        .filter_map(|(i, m)| {
            let n = if media.len() > 1 { format!(" {}", i + 1) } else { String::new() };
            let thumb = js(m, "/media_url_https");
            match js(m, "/type").as_deref() {
                Some("photo") => thumb.clone().map(|u| MediaItem::new(format!("Photo{n}"), format!("{u}?name=orig")).ext("jpg").thumb(thumb)),
                _ => {
                    let best = jarr(m, "/video_info/variants")
                        .iter()
                        .filter(|v| js(v, "/content_type").as_deref() == Some("video/mp4"))
                        .max_by_key(|v| num(v, "/bitrate").unwrap_or(0))
                        .and_then(|v| js(v, "/url"))?;
                    Some(MediaItem::new(format!("Video{n}"), best).ext("mp4").thumb(thumb))
                }
            }
        })
        .collect()
}

pub fn twitter(user: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let h = http::get(format!("https://syndication.twitter.com/srv/timeline-profile/screen-name/{}", enc(user))).ua(CHROME_DESKTOP_UA).header("Accept", "text/html").name("X").text()?;
    let raw = cap1(re!(r#"(?s)<script id="__NEXT_DATA__" type="application/json">(.*?)</script>"#), &h).ok_or_else(|| anyhow!("X timeline unavailable (login required or rate limited)."))?;
    let d: Value = serde_json::from_str(&raw)?;
    let entries = jarr(&d, "/props/pageProps/timeline/entries");
    let mut profile = Profile { username: user.into(), url: format!("https://x.com/{user}"), ..Default::default() };
    let mut items = vec![];
    for e in entries {
        let Some(t) = e.pointer("/content/tweet") else {
            continue;
        };
        let author = js(t, "/user/screen_name").unwrap_or_default();
        if author.eq_ignore_ascii_case(user) && profile.display_name.is_empty() {
            profile.display_name = js(t, "/user/name").unwrap_or_default();
            profile.avatar = js(t, "/user/profile_image_url_https").map(|a| a.replace("_normal.", "_400x400."));
            profile.bio = js(t, "/user/description").unwrap_or_default();
            profile.followers = num(t, "/user/followers_count");
            profile.posts = num(t, "/user/statuses_count");
        }
        let dl = tweet_media(t);
        if dl.is_empty() {
            continue;
        }
        let id = js(t, "/id_str").unwrap_or_default();
        let url = format!("https://x.com/{author}/status/{id}");
        let text = re!(r"\s*https://t\.co/\S+$").replace(&js(t, "/full_text").or_else(|| js(t, "/text")).unwrap_or_default(), "").to_string();
        let title = truncate_title(&format!("@{author}: {}", collapse_ws(&text)), 90);
        let thumb = dl[0].thumbnail.clone();
        let kind = if dl.len() > 1 {
            "album"
        } else if dl[0].ext.as_deref() == Some("mp4") {
            "video"
        } else {
            "photo"
        };
        items.push(FeedItem {
            id,
            url: url.clone(),
            title: title.clone(),
            thumbnail: thumb.clone(),
            kind: kind.into(),
            duration: None,
            stats: num(t, "/favorite_count").map(|n| format!("♥ {}", fmt_count(n))),
            media: Some(MediaInfo::new(title, dl, &url).author(author).thumb(thumb)),
        });
    }
    if items.is_empty() && entries.is_empty() {
        bail!("No posts returned for @{user}. X often requires login: use Login with WebView.");
    }
    // shortcut: syndication returns only the latest ~20 tweets; deeper paging needs GraphQL query ids that rotate.
    Ok(FeedPage { profile, items, cursor: None })
}

// ---------------- Reddit ----------------

const REDDIT_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) Donat/0.1";

pub fn reddit(user: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let (listing, about, web) = if let Some(sub) = user.strip_prefix("r/") {
        (format!("https://www.reddit.com/r/{sub}/hot.json"), format!("https://www.reddit.com/r/{sub}/about.json"), format!("https://www.reddit.com/r/{sub}"))
    } else {
        (format!("https://www.reddit.com/user/{user}/submitted.json"), format!("https://www.reddit.com/user/{user}/about.json"), format!("https://www.reddit.com/user/{user}"))
    };
    let mut profile = Profile { username: user.into(), url: web, ..Default::default() };
    if cursor.is_none() {
        if let Ok(a) = http::get(&about).ua(REDDIT_UA).name("Reddit").json() {
            let d = &a["data"];
            profile.display_name = js(d, "/subreddit/title").or_else(|| js(d, "/title")).unwrap_or_default();
            profile.avatar = js(d, "/icon_img").or_else(|| js(d, "/community_icon")).map(|u| decode_html_entities(u.split('?').next().unwrap_or("")));
            profile.bio = js(d, "/subreddit/public_description").or_else(|| js(d, "/public_description")).unwrap_or_default();
            profile.followers = num(d, "/subscribers").or_else(|| num(d, "/total_karma"));
        }
    }
    let mut q = format!("{listing}?limit=25&raw_json=1");
    if let Some(c) = cursor {
        q.push_str(&format!("&after={}", enc(c)));
    }
    let d = http::get(&q).ua(REDDIT_UA).name("Reddit").json().map_err(|_| anyhow!("Reddit is blocking anonymous requests from this network. Log in (Login with WebView) and try again."))?;
    if js(&d, "/error").is_some() || d.get("data").is_none() {
        bail!("Reddit: {}", js(&d, "/message").unwrap_or("not found".into()));
    }
    let items = jarr(&d, "/data/children")
        .iter()
        .filter_map(|c| {
            let p = &c["data"];
            let permalink = format!("https://www.reddit.com{}", js(p, "/permalink")?);
            let title = js(p, "/title").unwrap_or_default();
            let preview = js(p, "/preview/images/0/source/url");
            let thumb = preview.clone().or_else(|| js(p, "/thumbnail").filter(|t| t.starts_with("http")));
            let url = js(p, "/url_overridden_by_dest").or_else(|| js(p, "/url")).unwrap_or_default();
            let stats = num(p, "/score").map(|n| format!("▲ {}", fmt_count(n)));
            let mut item = FeedItem { id: js(p, "/id").unwrap_or_default(), url: permalink.clone(), title: title.clone(), thumbnail: thumb.clone(), kind: "post".into(), stats, ..Default::default() };
            if truthy(p.get("is_video")) {
                item.kind = "video".into();
                item.duration = num(p, "/media/reddit_video/duration").map(super::fmt_duration);
            } else if truthy(p.get("is_gallery")) {
                let meta = p.get("media_metadata");
                let dl: Vec<MediaItem> = jarr(p, "/gallery_data/items")
                    .iter()
                    .enumerate()
                    .filter_map(|(i, g)| {
                        let m = meta?.get(js(g, "/media_id")?)?;
                        let u = js(m, "/s/u").or_else(|| js(m, "/s/gif"))?;
                        Some(MediaItem::new(format!("Photo {}", i + 1), u).ext("jpg"))
                    })
                    .collect();
                item.kind = "album".into();
                if !dl.is_empty() {
                    item.media = Some(MediaInfo::new(title.clone(), dl, &permalink).thumb(thumb.clone()));
                }
            } else if re!(r"(?i)\.(jpe?g|png|gif|webp)$").is_match(&url) {
                item.kind = "photo".into();
                let ext = url.rsplit('.').next().unwrap_or("jpg").to_lowercase();
                item.media = Some(MediaInfo::new(title.clone(), vec![MediaItem::new("Photo", url).ext(&ext)], &permalink).thumb(thumb.clone()));
            } else {
                // Text/link posts have nothing to download.
                return None;
            }
            Some(item)
        })
        .collect();
    Ok(FeedPage { profile, items, cursor: js(&d, "/data/after") })
}

// ---------------- Pinterest ----------------

pub fn pinterest(user: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let x = http::get(format!("https://www.pinterest.com/{}/feed.rss", enc(user))).ua(CHROME_DESKTOP_UA).name("Pinterest").text()?;
    if !x.contains("<rss") {
        bail!("Pinterest user not found: {user}");
    }
    let doc_title = cap1(re!(r"(?s)<channel>.*?<title>(.*?)</title>"), &x).unwrap_or_default();
    let avatar = cap1(re!(r"(?s)<image>.*?<url>(.*?)</url>"), &x);
    let items = re!(r"(?s)<item>(.*?)</item>")
        .captures_iter(&x)
        .filter_map(|c| {
            let it = &c[1];
            let link = cap1(re!(r"<link>(.*?)</link>"), it)?;
            let title = cap1(re!(r"(?s)<title>(.*?)</title>"), it).map(|t| decode_html_entities(&t)).unwrap_or_default();
            let desc = decode_html_entities(&cap1(re!(r"(?s)<description>(.*?)</description>"), it).unwrap_or_default());
            let img = cap1(re!(r#"src="([^"]+)""#), &desc)?;
            let big = re!(r"/\d+x/").replace(&img, "/736x/").to_string();
            let id = cap1(re!(r"/pin/(\d+)"), &link).unwrap_or(link.clone());
            Some(FeedItem {
                id,
                url: link,
                title: if title.trim().is_empty() { "Pin".into() } else { truncate_title(&collapse_ws(&title), 90) },
                thumbnail: Some(big),
                kind: "photo".into(),
                ..Default::default()
            })
        })
        .collect();
    // shortcut: the RSS feed lists the latest ~25 pins; full board paging needs Pinterest's resource API.
    Ok(FeedPage { profile: Profile { username: user.into(), display_name: doc_title, avatar, url: format!("https://www.pinterest.com/{user}/"), ..Default::default() }, items, cursor: None })
}

// ---------------- Pixiv ----------------

pub fn pixiv(uid: &str, cursor: Option<&str>) -> Result<FeedPage> {
    if !uid.chars().all(|c| c.is_ascii_digit()) {
        bail!("Pixiv needs a numeric user ID (pixiv.net/users/<id>).");
    }
    let get = |u: String| http::get(u).ua(CHROME_DESKTOP_UA).header("Referer", "https://www.pixiv.net/").name("Pixiv").json();
    let mut profile = Profile { username: uid.into(), url: format!("https://www.pixiv.net/users/{uid}"), ..Default::default() };
    if cursor.is_none() {
        if let Ok(u) = get(format!("https://www.pixiv.net/ajax/user/{uid}?full=1")) {
            profile.display_name = js(&u, "/body/name").unwrap_or_default();
            profile.avatar = js(&u, "/body/imageBig");
            profile.bio = js(&u, "/body/comment").unwrap_or_default();
        }
    }
    let all = get(format!("https://www.pixiv.net/ajax/user/{uid}/profile/all"))?;
    if truthy(all.get("error")) {
        bail!("Pixiv: {}", js(&all, "/message").unwrap_or("user not found".into()));
    }
    let mut ids: Vec<u64> = ["/body/illusts", "/body/manga"].iter().filter_map(|p| all.pointer(p).and_then(|o| o.as_object())).flat_map(|o| o.keys().filter_map(|k| k.parse().ok())).collect();
    ids.sort_unstable_by(|a, b| b.cmp(a));
    ids.dedup();
    profile.posts = Some(ids.len() as u64);
    let start: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
    let chunk: Vec<u64> = ids.iter().skip(start).take(48).copied().collect();
    if chunk.is_empty() {
        return Ok(FeedPage { profile, items: vec![], cursor: None });
    }
    let q: String = chunk.iter().map(|i| format!("ids[]={i}&")).collect();
    let w = get(format!("https://www.pixiv.net/ajax/user/{uid}/profile/illusts?{q}work_category=illustManga&is_first_page=0"))?;
    let works = w.pointer("/body/works").cloned().unwrap_or(Value::Null);
    let items = chunk
        .iter()
        .filter_map(|id| {
            let v = works.get(id.to_string())?;
            let pages = num(v, "/pageCount").unwrap_or(1);
            Some(FeedItem {
                id: id.to_string(),
                url: format!("https://www.pixiv.net/artworks/{id}"),
                title: js(v, "/title").unwrap_or_default(),
                thumbnail: js(v, "/url"),
                kind: if num(v, "/illustType") == Some(2) {
                    "video"
                } else if pages > 1 {
                    "album"
                } else {
                    "photo"
                }
                .into(),
                stats: (pages > 1).then(|| format!("{pages} pages")),
                ..Default::default()
            })
        })
        .collect();
    let next = start + 48;
    Ok(FeedPage { profile, items, cursor: (next < ids.len()).then(|| next.to_string()) })
}

// ---------------- Weibo ----------------

const WEIBO_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

pub fn weibo(uid: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let get = |u: String| http::get(u).ua(WEIBO_UA).header("Referer", "https://m.weibo.cn/").header("X-Requested-With", "XMLHttpRequest").name("Weibo").json();
    let uid = if uid.chars().all(|c| c.is_ascii_digit()) {
        uid.to_string()
    } else {
        let r = http::get(format!("https://m.weibo.cn/n/{}", enc(uid))).ua(WEIBO_UA).name("Weibo").send()?;
        cap1(re!(r"/u/(\d+)"), &r.url).ok_or_else(|| anyhow!("Weibo user not found; use the numeric UID."))?
    };
    let mut profile = Profile { username: uid.clone(), url: format!("https://weibo.com/u/{uid}"), ..Default::default() };
    if cursor.is_none() {
        if let Ok(i) = get(format!("https://m.weibo.cn/api/container/getIndex?type=uid&value={uid}")) {
            let u = i.pointer("/data/userInfo").cloned().unwrap_or(Value::Null);
            profile.display_name = js(&u, "/screen_name").unwrap_or_default();
            profile.avatar = js(&u, "/avatar_hd").or_else(|| js(&u, "/profile_image_url"));
            profile.bio = js(&u, "/description").unwrap_or_default();
            profile.followers = num(&u, "/followers_count");
            profile.posts = num(&u, "/statuses_count");
        }
    }
    let mut q = format!("https://m.weibo.cn/api/container/getIndex?containerid=107603{uid}");
    if let Some(c) = cursor {
        q.push_str(&format!("&since_id={c}"));
    }
    let d = get(q)?;
    if num(&d, "/ok") != Some(1) {
        bail!("Weibo: {}", js(&d, "/msg").unwrap_or("feed unavailable (login may be required)".into()));
    }
    let items = jarr(&d, "/data/cards")
        .iter()
        .filter_map(|c| {
            let mb = c.get("mblog")?;
            let id = js(mb, "/bid").or_else(|| js(mb, "/id"))?;
            let url = format!("https://m.weibo.cn/detail/{}", js(mb, "/id").unwrap_or(id.clone()));
            let m = crate::scrapers::misc::weibo_from_status(mb, &url).ok()?;
            let kind = if m.downloads.iter().any(|d| d.kind == "MP4") {
                "video"
            } else if m.downloads.len() > 1 {
                "album"
            } else {
                "photo"
            };
            Some(FeedItem {
                id,
                url,
                title: truncate_title(&m.title, 90),
                thumbnail: m.thumbnail.clone(),
                kind: kind.into(),
                stats: num(mb, "/attitudes_count").map(|n| format!("♥ {}", fmt_count(n))),
                media: Some(m),
                ..Default::default()
            })
        })
        .collect();
    let next = num(&d, "/data/cardlistInfo/since_id").map(|s| s.to_string());
    Ok(FeedPage { profile, items, cursor: next })
}

// ---------------- HTML-harvest feeds (need login cookies) ----------------

pub fn threads(user: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let url = format!("https://www.threads.net/@{user}");
    let items = harvest(&url, CHROME_DESKTOP_UA, re!(r#"/@[A-Za-z0-9_.]+/post/([A-Za-z0-9_-]+)"#), "https://www.threads.net", "post")?;
    Ok(FeedPage { profile: Profile { username: user.into(), url, ..Default::default() }, items, cursor: None })
}

pub fn facebook(user: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let url = format!("https://www.facebook.com/{}/videos", enc(user));
    let items = harvest(&url, CHROME_DESKTOP_UA, re!(r"https://www\.facebook\.com/(?:[^/\s]+/videos|reel|watch/\?v=)/?(\d{8,})"), "", "video")
        .or_else(|_| harvest(&url, CHROME_DESKTOP_UA, re!(r#"/(?:reel|videos)/(\d{8,})"#), "https://www.facebook.com", "video"))?;
    let items = items.into_iter().map(|mut i| {
        i.url = format!("https://www.facebook.com/watch/?v={}", i.id);
        i
    });
    Ok(FeedPage { profile: Profile { username: user.into(), url: format!("https://www.facebook.com/{user}"), ..Default::default() }, items: items.collect(), cursor: None })
}

pub fn rednote(input: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let id = cap1(re!(r"user/profile/([0-9a-f]+)"), input).unwrap_or(input.to_string());
    let url = format!("https://www.xiaohongshu.com/user/profile/{id}");
    let h = http::get(&url).ua(CHROME_DESKTOP_UA).name("RedNote").text()?;
    let raw = cap1(re!(r"(?s)window\.__INITIAL_STATE__\s*=\s*(\{.*?\})\s*</script>"), &h).ok_or_else(|| anyhow!("RedNote profile unavailable (login required)."))?;
    let d: Value = serde_json::from_str(&re!(r"\bundefined\b").replace_all(&raw, "null"))?;
    let u = d.pointer("/user/userPageData/basicInfo").cloned().unwrap_or(Value::Null);
    let profile = Profile {
        username: js(&u, "/redId").unwrap_or(id.clone()),
        display_name: js(&u, "/nickname").unwrap_or_default(),
        avatar: js(&u, "/imageb").or_else(|| js(&u, "/images")),
        bio: js(&u, "/desc").unwrap_or_default(),
        url: url.clone(),
        ..Default::default()
    };
    let notes = d.pointer("/user/notes/0").and_then(|n| n.as_array()).cloned().unwrap_or_default();
    let items: Vec<FeedItem> = notes
        .iter()
        .filter_map(|n| {
            let nid = js(n, "/id").or_else(|| js(n, "/noteCard/noteId"))?;
            let card = &n["noteCard"];
            let token = js(n, "/xsecToken").or_else(|| js(card, "/xsecToken")).unwrap_or_default();
            Some(FeedItem {
                url: format!("https://www.xiaohongshu.com/explore/{nid}?xsec_token={}&xsec_source=pc_user", enc(&token)),
                title: js(card, "/displayTitle").filter(|t| !t.is_empty()).unwrap_or(format!("Note {nid}")),
                thumbnail: js(card, "/cover/urlDefault").or_else(|| js(card, "/cover/url")),
                kind: if js(card, "/type").as_deref() == Some("video") { "video" } else { "photo" }.into(),
                stats: js(card, "/interactInfo/likedCount").map(|l| format!("♥ {l}")),
                id: nid,
                ..Default::default()
            })
        })
        .collect();
    if items.is_empty() {
        bail!("No notes visible on this RedNote profile (login may be required).");
    }
    Ok(FeedPage { profile, items, cursor: None })
}
