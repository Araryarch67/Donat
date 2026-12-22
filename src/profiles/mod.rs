//! Profile feeds: look up a username on a platform and page through what it posted.
//!
//! Each platform returns `FeedPage`s; an item either carries ready download links
//! (`media`) or just its post URL, which is then scraped like a pasted link.

pub mod instagram;
pub mod music;
pub mod social;
pub mod video;

use anyhow::{Result, anyhow};
use serde::{Deserialize, Serialize};

use crate::model::MediaInfo;
use crate::platform::Platform;
use crate::re;
use crate::util::*;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Profile {
    pub platform: String,
    pub username: String,
    pub display_name: String,
    pub avatar: Option<String>,
    pub bio: String,
    pub followers: Option<u64>,
    pub posts: Option<u64>,
    pub url: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FeedItem {
    pub id: String,
    pub url: String,
    pub title: String,
    pub thumbnail: Option<String>,
    /// "video" | "photo" | "album" | "audio" | "post"
    pub kind: String,
    pub duration: Option<String>,
    /// Short stat line, e.g. "1.2M views".
    pub stats: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaInfo>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct FeedPage {
    pub profile: Profile,
    pub items: Vec<FeedItem>,
    /// Pass back to `fetch` for the next page; `None` when the end is reached.
    pub cursor: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    /// Works without logging in.
    Public,
    /// Works better (or at all) after the WebView login.
    LoginRecommended,
    LoginRequired,
    Unsupported,
}

pub fn access(p: Platform) -> Access {
    use Platform::*;
    match p {
        TikTok | YouTube | SoundCloud | Reddit | Pinterest | Pixiv | Bandcamp | Bilibili | Spotify | AppleMusic => Access::Public,
        Instagram | Threads | Weibo => Access::LoginRecommended,
        Twitter | Facebook | Douyin | RedNote => Access::LoginRequired,
        TeraBox | SharePoint | Scribd => Access::Unsupported,
    }
}

/// What the search box expects for this platform.
pub fn input_hint(p: Platform) -> &'static str {
    use Platform::*;
    match p {
        Pixiv => "user ID or pixiv.net/users/<id> URL",
        Bilibili => "UID (space.bilibili.com/<uid>)",
        Weibo => "UID or weibo.com/u/<uid> URL",
        Douyin => "profile URL (douyin.com/user/<sec_uid>)",
        RedNote => "profile URL (xiaohongshu.com/user/profile/<id>)",
        Spotify => "artist / playlist / album URL or artist ID",
        AppleMusic => "artist URL (music.apple.com/…/artist/…)",
        Bandcamp => "artist subdomain (e.g. 'artist' for artist.bandcamp.com)",
        Reddit => "username, or r/<subreddit>",
        Facebook => "page / profile username or URL",
        TeraBox => "not available (TeraBox has no public profiles)",
        SharePoint => "not available (paste a SharePoint / OneDrive share link on Home)",
        Scribd => "not available (paste a Scribd document link on Home)",
        _ => "username, @handle, or profile URL",
    }
}

/// Strips URLs/@ down to the handle (or keeps the URL when a platform needs one).
pub fn normalize(p: Platform, input: &str) -> String {
    let s = input.trim().trim_end_matches('/');
    use Platform::*;
    let from_url = |pat: &regex::Regex| cap1(pat, s);
    let v = match p {
        TikTok => from_url(re!(r"tiktok\.com/@([^/?#]+)")),
        Instagram => from_url(re!(r"instagram\.com/([^/?#]+)")),
        YouTube => from_url(re!(r"youtube\.com/(@[^/?#]+|channel/[^/?#]+|c/[^/?#]+|user/[^/?#]+)")),
        Twitter => from_url(re!(r"(?:x|twitter)\.com/([^/?#]+)")),
        SoundCloud => from_url(re!(r"soundcloud\.com/([^/?#]+)")),
        Pinterest => from_url(re!(r"pinterest\.[a-z.]+/([^/?#]+)")),
        Threads => from_url(re!(r"threads\.(?:net|com)/@([^/?#]+)")),
        Reddit => from_url(re!(r"reddit\.com/(?:u|user)/([^/?#]+)")).or_else(|| from_url(re!(r"reddit\.com/(r/[^/?#]+)"))),
        Pixiv => from_url(re!(r"pixiv\.net/(?:[a-z]{2}/)?users/(\d+)")),
        Bilibili => from_url(re!(r"space\.bilibili\.com/(\d+)")),
        Weibo => from_url(re!(r"weibo\.(?:com|cn)/(?:u/|profile/)?(\d+)")),
        Bandcamp => from_url(re!(r"https?://([^./]+)\.bandcamp\.com")),
        Facebook => from_url(re!(r"facebook\.com/([^/?#]+)")),
        _ => None,
    };
    let v = v.unwrap_or_else(|| s.to_string());
    if p == YouTube && !v.contains('/') && !v.starts_with('@') && !v.starts_with("UC") {
        return format!("@{v}");
    }
    if p == YouTube {
        return v;
    }
    v.trim_start_matches('@').to_string()
}

pub fn fetch(p: Platform, input: &str, cursor: Option<&str>) -> Result<FeedPage> {
    let user = normalize(p, input);
    if user.is_empty() {
        return Err(anyhow!("Enter a {}.", input_hint(p)));
    }
    use Platform::*;
    let mut page = match p {
        TikTok => video::tiktok(&user, cursor),
        YouTube => video::youtube(&user, cursor),
        Bilibili => video::bilibili(&user, cursor),
        Douyin => video::douyin(&user, cursor),
        Instagram => instagram::feed(&user, cursor),
        Twitter => social::twitter(&user, cursor),
        Reddit => social::reddit(&user, cursor),
        Pinterest => social::pinterest(&user, cursor),
        Pixiv => social::pixiv(&user, cursor),
        Weibo => social::weibo(&user, cursor),
        Threads => social::threads(&user, cursor),
        Facebook => social::facebook(&user, cursor),
        RedNote => social::rednote(&user, cursor),
        SoundCloud => music::soundcloud(&user, cursor),
        Bandcamp => music::bandcamp(&user, cursor),
        Spotify => music::spotify(&user, cursor),
        AppleMusic => music::applemusic(&user, cursor),
        TeraBox | SharePoint | Scribd => Err(anyhow!("{} has no public profiles. Paste a share link on the Home page instead.", p.name())),
    }
    .map_err(|e| if access(p) == Access::LoginRequired && !crate::cookies::logged_in(p) { anyhow!("{e}\n{} profiles need a login: use 'Login with WebView' first.", p.name()) } else { e })?;
    page.profile.platform = p.name().into();
    if page.profile.username.is_empty() {
        page.profile.username = user;
    }
    Ok(page)
}

/// Download links for one feed item (scrapes the post URL when the feed had none).
pub fn item_media(p: Platform, item: &FeedItem, server: &str) -> Result<MediaInfo> {
    if let Some(m) = &item.media {
        let mut m = m.clone();
        m.platform = p.name().into();
        if m.server.is_empty() {
            m.server = "Profile Feed".into();
        }
        return Ok(m);
    }
    crate::scrapers::scrape(&item.url, server)
}

pub fn fmt_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        1_000_000..=999_999_999 => format!("{:.1}M", n as f64 / 1e6),
        _ => format!("{:.1}B", n as f64 / 1e9),
    }
    .replace(".0", "")
}

pub fn fmt_duration(secs: u64) -> String {
    if secs >= 3600 { format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60) } else { format!("{}:{:02}", secs / 60, secs % 60) }
}

pub(crate) fn num(v: &serde_json::Value, ptr: &str) -> Option<u64> {
    let x = v.pointer(ptr)?;
    x.as_u64().or_else(|| x.as_f64().map(|f| f as u64)).or_else(|| x.as_str().and_then(|s| s.replace(',', "").parse().ok()))
}

/// Last-resort feed: post links found in the profile HTML (fetched with login cookies when present).
pub(crate) fn harvest(page_url: &str, ua: &str, pattern: &regex::Regex, base: &str, kind: &str) -> Result<Vec<FeedItem>> {
    let h = crate::http::get(page_url).ua(ua).header("Accept", "text/html").name("Profile Page").text()?;
    let h = h.replace("\\/", "/");
    let mut seen = std::collections::HashSet::new();
    let items: Vec<FeedItem> = pattern
        .captures_iter(&h)
        .filter_map(|c| {
            let path = c.get(0)?.as_str().to_string();
            let id = c.get(1).map(|m| m.as_str().to_string()).unwrap_or(path.clone());
            seen.insert(id.clone()).then(|| FeedItem {
                url: if path.starts_with("http") { path } else { format!("{base}{path}") },
                title: format!("Post {id}"),
                id,
                kind: kind.into(),
                ..Default::default()
            })
        })
        .collect();
    if items.is_empty() {
        return Err(anyhow!("No posts found on this profile (private, empty, or blocked without login)."));
    }
    Ok(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn normalize_inputs() {
        assert_eq!(normalize(Platform::TikTok, "https://www.tiktok.com/@khaby.lame?lang=en"), "khaby.lame");
        assert_eq!(normalize(Platform::TikTok, "@khaby.lame"), "khaby.lame");
        assert_eq!(normalize(Platform::YouTube, "mkbhd"), "@mkbhd");
        assert_eq!(normalize(Platform::YouTube, "https://www.youtube.com/@mkbhd/videos"), "@mkbhd");
        assert_eq!(normalize(Platform::Reddit, "https://www.reddit.com/r/pics/"), "r/pics");
        assert_eq!(normalize(Platform::Pixiv, "https://www.pixiv.net/en/users/11"), "11");
        assert_eq!(normalize(Platform::Bandcamp, "https://artist.bandcamp.com/music"), "artist");
        assert_eq!(fmt_count(1_250_000), "1.2M");
        assert_eq!(fmt_count(3_000), "3K");
        assert_eq!(fmt_duration(75), "1:15");
    }
}
