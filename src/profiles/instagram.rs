//! Instagram web API (www.instagram.com/api/v1). Works best with WebView login cookies,
//! which `http` attaches automatically for instagram.com.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::{FeedItem, FeedPage, Profile, fmt_count, num};
use crate::http;
use crate::model::{MediaInfo, MediaItem};
use crate::platform::Platform;
use crate::re;
use crate::util::*;

const APP_ID: &str = "936619743392459";

fn api(path: &str, referer: &str) -> Result<Value> {
    let mut r = http::get(format!("https://www.instagram.com/api/v1/{path}"))
        .ua(CHROME_DESKTOP_UA)
        .header("X-IG-App-ID", APP_ID)
        .header("X-ASBD-ID", "129477")
        .header("X-Requested-With", "XMLHttpRequest")
        .header("Accept", "*/*")
        .header("Referer", referer);
    if let Some(csrf) = crate::cookies::value(Platform::Instagram, "csrftoken") {
        r = r.header("X-CSRFToken", csrf);
    }
    let resp = r.name("Instagram").send()?;
    if resp.status == 401 || resp.status == 403 || resp.url.contains("/accounts/login") {
        bail!("Instagram requires login for this (use Login with WebView).");
    }
    // A real "not found" from the API is JSON; an HTML page instead means Instagram refused the request.
    let blocked = resp.status == 429 || (resp.status == 404 && resp.body.trim_ascii_start().starts_with(b"<"));
    if resp.status == 404 && !blocked {
        bail!("Instagram user or post not found.");
    }
    if blocked {
        if crate::cookies::logged_in(Platform::Instagram) {
            bail!("Instagram is limiting requests from this network right now, even with your login. Wait a while (often an hour or more) before trying again; repeated tries make it last longer.");
        }
        bail!("Instagram is blocking anonymous requests from this network. Log in (Login with WebView) and try again.");
    }
    resp.json()
}

/// Shortcode → numeric media id (base64 alphabet decode).
pub fn shortcode_to_id(code: &str) -> Option<u128> {
    const A: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    code.chars().try_fold(0u128, |acc, c| A.find(c).map(|i| acc.checked_mul(64).map(|x| x + i as u128)).flatten())
}

fn best(v: &Value, ptr: &str) -> Option<String> {
    jarr(v, ptr).first().and_then(|c| js(c, "/url"))
}

/// Builds a MediaInfo from a v1 media item (feed/user or media/info).
pub fn media_from_item(it: &Value) -> MediaInfo {
    let code = js(it, "/code").unwrap_or_default();
    let url = format!("https://www.instagram.com/p/{code}/");
    let user = js(it, "/user/username").unwrap_or_default();
    let caption = js(it, "/caption/text").unwrap_or_default();
    let title = if caption.is_empty() { format!("@{user} - Instagram Post") } else { format!("@{user}: {}", collapse_ws(&caption)) };
    let nodes: Vec<&Value> = if jarr(it, "/carousel_media").is_empty() { vec![it] } else { jarr(it, "/carousel_media").iter().collect() };
    let mut dl = vec![];
    for (i, n) in nodes.iter().enumerate() {
        let label = if nodes.len() > 1 { format!(" {}", i + 1) } else { String::new() };
        let thumb = best(n, "/image_versions2/candidates");
        if let Some(v) = best(n, "/video_versions") {
            dl.push(MediaItem::new(format!("Video{label}"), v).ext("mp4").thumb(thumb));
        } else if let Some(p) = thumb {
            dl.push(MediaItem::new(format!("Photo{label}"), p.clone()).ext("jpg").thumb(Some(p)));
        }
    }
    MediaInfo::new(truncate_title(&title, 90), dl, &url).author(user).thumb(best(it, "/image_versions2/candidates").or_else(|| nodes.first().and_then(|n| best(n, "/image_versions2/candidates"))))
}

fn item_from(it: &Value) -> FeedItem {
    let media = media_from_item(it);
    let kind = match num(it, "/media_type") {
        Some(2) => "video",
        Some(8) => "album",
        _ => "photo",
    };
    let likes = num(it, "/like_count").map(|n| format!("♥ {}", fmt_count(n)));
    let views = num(it, "/play_count").or_else(|| num(it, "/view_count")).map(|n| format!("▶ {}", fmt_count(n)));
    FeedItem {
        id: js(it, "/code").unwrap_or_default(),
        url: media.source_url.clone(),
        title: media.title.clone(),
        thumbnail: media.thumbnail.clone(),
        kind: kind.into(),
        duration: it.get("video_duration").and_then(|d| d.as_f64()).map(|d| super::fmt_duration(d as u64)),
        stats: views.or(likes),
        media: Some(media),
    }
}

/// Logged-out profile JSON exposes the first 12 posts as GraphQL edges.
fn item_from_edge(n: &Value, user: &str) -> FeedItem {
    let code = js(n, "/shortcode").unwrap_or_default();
    let url = format!("https://www.instagram.com/p/{code}/");
    let caption = js(n, "/edge_media_to_caption/edges/0/node/text").unwrap_or_default();
    let thumb = js(n, "/display_url");
    let kids = jarr(n, "/edge_sidecar_to_children/edges");
    let nodes: Vec<&Value> = if kids.is_empty() { vec![n] } else { kids.iter().map(|k| &k["node"]).collect() };
    let dl = nodes
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let label = if nodes.len() > 1 { format!(" {}", i + 1) } else { String::new() };
            if truthy(c.get("is_video")) {
                js(c, "/video_url").map(|v| MediaItem::new(format!("Video{label}"), v).ext("mp4"))
            } else {
                js(c, "/display_url").map(|p| MediaItem::new(format!("Photo{label}"), p).ext("jpg"))
            }
        })
        .collect::<Vec<_>>();
    // Logged-out edges sometimes omit video_url; then the post URL gets scraped instead.
    let complete = dl.len() == nodes.len();
    let title = if caption.is_empty() { format!("@{user} - Instagram Post") } else { format!("@{user}: {}", collapse_ws(&caption)) };
    FeedItem {
        id: code,
        url: url.clone(),
        title: truncate_title(&title, 90),
        thumbnail: thumb.clone(),
        kind: if nodes.len() > 1 {
            "album"
        } else if truthy(n.get("is_video")) {
            "video"
        } else {
            "photo"
        }
        .into(),
        stats: num(n, "/video_view_count").map(|v| format!("▶ {}", fmt_count(v))).or_else(|| num(n, "/edge_liked_by/count").map(|v| format!("♥ {}", fmt_count(v)))),
        duration: None,
        media: complete.then(|| MediaInfo::new(truncate_title(&title, 90), dl, &url).author(user).thumb(thumb)),
    }
}

pub fn feed(user: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let referer = format!("https://www.instagram.com/{user}/");
    let logged = crate::cookies::logged_in(Platform::Instagram);
    // cursor = "<user_id>|<max_id>"
    if let Some(c) = cursor {
        let (uid, max_id) = c.split_once('|').ok_or_else(|| anyhow!("bad cursor"))?;
        let d = api(&format!("feed/user/{uid}/?count=12&max_id={}", enc(max_id)), &referer)?;
        let items = jarr(&d, "/items").iter().map(item_from).collect();
        let next = truthy(d.get("more_available")).then(|| js(&d, "/next_max_id")).flatten().map(|m| format!("{uid}|{m}"));
        return Ok(FeedPage { profile: Profile { username: user.into(), url: referer, ..Default::default() }, items, cursor: next });
    }
    // Instagram answers anonymous profile lookups with 404/429 on most networks now; say so instead of "not found".
    let d = api(&format!("users/web_profile_info/?username={}", enc(user)), &referer)
        .map_err(|e| if logged { e } else { anyhow!("Instagram only opens profiles for logged-in users right now. Tap Log in, sign in to Instagram, then search again.") })?;
    let u = d.pointer("/data/user").filter(|u| !u.is_null()).ok_or_else(|| anyhow!("Instagram user not found: {user}"))?;
    let uid = js(u, "/id").unwrap_or_default();
    let profile = Profile {
        username: user.into(),
        display_name: js(u, "/full_name").unwrap_or_default(),
        avatar: js(u, "/profile_pic_url_hd").or_else(|| js(u, "/profile_pic_url")),
        bio: js(u, "/biography").unwrap_or_default(),
        followers: num(u, "/edge_followed_by/count"),
        posts: num(u, "/edge_owner_to_timeline_media/count"),
        url: referer.clone(),
        ..Default::default()
    };
    if truthy(u.get("is_private")) && !truthy(u.get("followed_by_viewer")) {
        bail!("@{user} is a private account.");
    }
    if logged {
        if let Ok(f) = api(&format!("feed/user/{uid}/?count=12"), &referer) {
            let items = jarr(&f, "/items").iter().map(item_from).collect();
            let next = truthy(f.get("more_available")).then(|| js(&f, "/next_max_id")).flatten().map(|m| format!("{uid}|{m}"));
            return Ok(FeedPage { profile, items, cursor: next });
        }
    }
    let tl = &u["edge_owner_to_timeline_media"];
    let items = jarr(tl, "/edges").iter().map(|e| item_from_edge(&e["node"], user)).collect();
    // Further pages need a session; without one the feed stops after the first 12.
    Ok(FeedPage { profile, items, cursor: None })
}

/// Single post via the logged-in API (also handles private posts the user can see).
pub fn scrape_post(url: &str) -> Result<MediaInfo> {
    let code = cap1(re!(r"instagram\.com/(?:[^/]+/)?(?:p|reel|reels|tv)/([A-Za-z0-9_-]+)"), url).ok_or_else(|| anyhow!("No post code in URL"))?;
    let id = shortcode_to_id(&code).ok_or_else(|| anyhow!("Bad post code"))?;
    let d = api(&format!("media/{id}/info/"), url)?;
    let it = jarr(&d, "/items").first().cloned().ok_or_else(|| anyhow!("Post not found"))?;
    let mut m = media_from_item(&it);
    m.source_url = url.into();
    m.server = "Logged-in session".into();
    if m.downloads.is_empty() {
        bail!("No media in this post.");
    }
    Ok(m)
}

#[cfg(test)]
mod tests {
    #[test]
    fn shortcode() {
        // Known pair: shortcode "B" = 1, "BA" = 64.
        assert_eq!(super::shortcode_to_id("B"), Some(1));
        assert_eq!(super::shortcode_to_id("BA"), Some(64));
        assert_eq!(super::shortcode_to_id("C!"), None);
    }
}
