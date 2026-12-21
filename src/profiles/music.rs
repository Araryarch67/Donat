//! Music feeds: SoundCloud, Bandcamp, Spotify (artist/playlist/album embeds), Apple Music.

use anyhow::{Result, anyhow, bail};
use serde_json::Value;

use super::{FeedItem, FeedPage, Profile, fmt_count, fmt_duration, num};
use crate::http;
use crate::re;
use crate::scrapers::misc::soundcloud_client_id;
use crate::util::*;

pub fn soundcloud(user: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let cid = soundcloud_client_id();
    let get = |u: &str| http::get(u).ua(CHROME_DESKTOP_UA).name("SoundCloud").json();
    let (profile, page) = if let Some(next) = cursor {
        (Profile { username: user.into(), url: format!("https://soundcloud.com/{user}"), ..Default::default() }, get(&format!("{next}&client_id={cid}"))?)
    } else {
        let u =
            get(&format!("https://api-v2.soundcloud.com/resolve?url={}&client_id={cid}", enc(&format!("https://soundcloud.com/{user}")))).map_err(|_| anyhow!("SoundCloud user not found: {user}"))?;
        let id = num(&u, "/id").ok_or_else(|| anyhow!("SoundCloud user not found: {user}"))?;
        let profile = Profile {
            username: js(&u, "/permalink").unwrap_or(user.into()),
            display_name: js(&u, "/username").unwrap_or_default(),
            avatar: js(&u, "/avatar_url").map(|a| a.replace("-large.", "-t500x500.")),
            bio: js(&u, "/description").unwrap_or_default(),
            followers: num(&u, "/followers_count"),
            posts: num(&u, "/track_count"),
            url: js(&u, "/permalink_url").unwrap_or_default(),
            ..Default::default()
        };
        (profile, get(&format!("https://api-v2.soundcloud.com/users/{id}/tracks?client_id={cid}&limit=20&linked_partitioning=1"))?)
    };
    let items = jarr(&page, "/collection")
        .iter()
        .filter_map(|t| {
            Some(FeedItem {
                id: num(t, "/id")?.to_string(),
                url: js(t, "/permalink_url")?,
                title: js(t, "/title").unwrap_or_default(),
                thumbnail: js(t, "/artwork_url").or_else(|| js(t, "/user/avatar_url")).map(|a| a.replace("-large.", "-t500x500.")),
                kind: "audio".into(),
                duration: num(t, "/duration").map(|ms| fmt_duration(ms / 1000)),
                stats: num(t, "/playback_count").map(|n| format!("▶ {}", fmt_count(n))),
                media: None,
            })
        })
        .collect();
    // next_href already carries its own query; strip any client_id so a fresh one is used.
    let next = js(&page, "/next_href").map(|n| re!(r"&?client_id=[^&]*").replace(&n, "").to_string());
    Ok(FeedPage { profile, items, cursor: next })
}

pub fn bandcamp(artist: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let base = format!("https://{artist}.bandcamp.com");
    let h = http::get(format!("{base}/music")).ua(CHROME_DESKTOP_UA).name("Bandcamp").text().map_err(|_| anyhow!("Bandcamp artist not found: {artist}"))?;
    let doc = html(&h);
    let mut items: Vec<FeedItem> = doc
        .qa("#music-grid li, ol.music-grid li")
        .into_iter()
        .filter_map(|li| {
            let a = li.q("a")?;
            let href = attr(a, "href")?;
            let url = if href.starts_with("http") { href.clone() } else { format!("{base}{href}") };
            let img = li.q("img").and_then(|i| attr(i, "data-original").or_else(|| attr(i, "src"))).filter(|s| !s.contains("/img/0.gif"));
            Some(FeedItem {
                id: href.clone(),
                url,
                title: li.q(".title").map(|t| collapse_ws(&text(t))).unwrap_or_default(),
                thumbnail: img,
                kind: if href.contains("/track/") { "audio" } else { "album" }.into(),
                ..Default::default()
            })
        })
        .collect();
    // Large discographies put the rest in a JSON attribute.
    if let Some(extra) = doc.q("#music-grid, ol.music-grid").and_then(|g| attr(g, "data-client-items")) {
        if let Ok(arr) = serde_json::from_str::<Vec<Value>>(&decode_html_entities(&extra)) {
            for v in arr {
                let Some(page) = js(&v, "/page_url") else {
                    continue;
                };
                if items.iter().any(|i| i.id == page) {
                    continue;
                }
                items.push(FeedItem {
                    url: format!("{base}{page}"),
                    title: js(&v, "/title").unwrap_or_default(),
                    thumbnail: js(&v, "/art_id").map(|a| format!("https://f4.bcbits.com/img/a{a}_10.jpg")),
                    kind: if page.contains("/track/") { "audio" } else { "album" }.into(),
                    id: page,
                    ..Default::default()
                });
            }
        }
    }
    if items.is_empty() {
        // Single-release artists redirect /music to the release itself.
        if let Some(t) = crate::scrapers::bandcamp::tralbum(&h) {
            items.push(FeedItem { id: base.clone(), url: format!("{base}/music"), title: js(&t, "/current/title").unwrap_or("Release".into()), kind: "album".into(), ..Default::default() });
        } else {
            bail!("No releases found for {artist}.bandcamp.com");
        }
    }
    let profile = Profile {
        username: artist.into(),
        display_name: doc.q("#band-name-location .title").map(text).unwrap_or_default(),
        avatar: doc.q(".band-photo, .bio-pic img").and_then(|i| attr(i, "src")),
        bio: doc.q("#bio-text").map(|b| collapse_ws(&text(b))).unwrap_or_default(),
        posts: Some(items.len() as u64),
        url: base,
        ..Default::default()
    };
    Ok(FeedPage { profile, items, cursor: None })
}

/// Spotify artists, playlists and albums through the public embed page.
pub fn spotify(input: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    let (kind, id) = re!(r"(artist|playlist|album|show)[/:]([A-Za-z0-9]{22})")
        .captures(input)
        .map(|c| (c[1].to_string(), c[2].to_string()))
        .or_else(|| re!(r"^[A-Za-z0-9]{22}$").is_match(input).then(|| ("artist".into(), input.to_string())))
        .ok_or_else(|| anyhow!("Paste a Spotify artist, playlist or album link."))?;
    let h = http::get(format!("https://open.spotify.com/embed/{kind}/{id}")).ua(CHROME_DESKTOP_UA).name("Spotify").text()?;
    let raw = cap1(re!(r#"(?s)<script id="__NEXT_DATA__" type="application/json">(.*?)</script>"#), &h).ok_or_else(|| anyhow!("Spotify page not found."))?;
    let d: Value = serde_json::from_str(&raw)?;
    let e = d.pointer("/props/pageProps/state/data/entity").cloned().unwrap_or(Value::Null);
    let cover = jarr(&e, "/visualIdentity/image")
        .iter()
        .max_by_key(|i| num(i, "/maxWidth").unwrap_or(0))
        .and_then(|i| js(i, "/url"))
        .or_else(|| jarr(&e, "/coverArt/sources").last().and_then(|s| js(s, "/url")));
    let items: Vec<FeedItem> = jarr(&e, "/trackList")
        .iter()
        .filter_map(|t| {
            let uri = js(t, "/uri")?;
            let tid = uri.rsplit(':').next()?.to_string();
            Some(FeedItem {
                url: format!("https://open.spotify.com/track/{tid}"),
                title: format!("{} — {}", js(t, "/subtitle").unwrap_or_default(), js(t, "/title").unwrap_or_default()),
                thumbnail: cover.clone(),
                kind: "audio".into(),
                duration: num(t, "/duration").map(|ms| fmt_duration(ms / 1000)),
                id: tid,
                ..Default::default()
            })
        })
        .collect();
    if items.is_empty() {
        bail!("No tracks found.");
    }
    let profile = Profile {
        username: id.clone(),
        display_name: js(&e, "/name").or_else(|| js(&e, "/title")).unwrap_or_default(),
        avatar: cover,
        bio: js(&e, "/subtitle").unwrap_or_default(),
        posts: Some(items.len() as u64),
        url: format!("https://open.spotify.com/{kind}/{id}"),
        ..Default::default()
    };
    Ok(FeedPage { profile, items, cursor: None })
}

/// Apple Music artist page → its albums/singles.
pub fn applemusic(input: &str, _cursor: Option<&str>) -> Result<FeedPage> {
    if !input.contains("music.apple.com") {
        bail!("Paste an Apple Music artist link (music.apple.com/…/artist/…).");
    }
    let h = http::get(input).ua(CHROME_DESKTOP_UA).name("Apple Music").text()?;
    let mut seen = std::collections::HashSet::new();
    let items: Vec<FeedItem> = re!(r#"https://music\.apple\.com/[a-z]{2}/album/([^/"?]+)/(\d+)"#)
        .captures_iter(&h)
        .filter(|c| seen.insert(c[2].to_string()))
        .map(|c| FeedItem { id: c[2].to_string(), url: c[0].to_string(), title: dec(&c[1]).replace('-', " "), kind: "album".into(), ..Default::default() })
        .collect();
    if items.is_empty() {
        bail!("No albums found on this Apple Music page.");
    }
    let name = cap1(re!(r#"<meta property="og:title" content="([^"]+)""#), &h).map(|t| decode_html_entities(&t).replace(" on Apple Music", "")).unwrap_or_default();
    let avatar = cap1(re!(r#"<meta property="og:image" content="([^"]+)""#), &h);
    Ok(FeedPage { profile: Profile { username: name.clone(), display_name: name, avatar, url: input.into(), ..Default::default() }, items, cursor: None })
}
