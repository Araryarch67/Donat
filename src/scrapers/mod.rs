//! Scraper dispatcher (`scrapeMedia` in engine.js) and lazy-URL resolvers.

pub mod applemusic;
pub mod bandcamp;
pub mod bilibili;
pub mod douyin;
pub mod facebook;
pub mod instagram;
pub mod misc;
pub mod pinterest;
pub mod pixiv;
pub mod rednote;
pub mod sharepoint;
pub mod spotify;
pub mod threads;
pub mod tiktok;
pub mod twitter;
pub mod youtube;

use anyhow::{Result, anyhow};

use crate::model::MediaInfo;
use crate::platform::{self, Platform};
use crate::util::decode_html_entities;

/// Maps a GUI/CLI server choice to the scraper's internal source id.
fn source_for(p: Platform, server: &str) -> &'static str {
    use Platform::*;
    match (p, server) {
        (TikTok, "cookies") => "cookies",
        (TikTok, "server1") => "tiktokio",
        (TikTok, "server2") => "tikdownloader",
        (Instagram, "server1") => "indown",
        (Instagram, "server2") => "direct",
        (YouTube, "server1") => "gg",
        (YouTube, "server2") => "mobi",
        (YouTube, "ytdlp") => "ytdlp",
        (Twitter, "server1") => "tvd",
        (Twitter, "server2") => "savetwt",
        (Spotify, "server1") => "spotidown",
        (Spotify, "server2") => "soundloaders",
        _ => "auto",
    }
}

fn server_label(p: Platform, server: &str) -> String {
    p.servers().iter().find(|(id, _)| *id == server).map(|(_, l)| l.to_string()).unwrap_or_else(|| "Default".into())
}

/// Scrapes a supported URL. `server` is "auto" | "server1" | "server2" | "cookies".
pub fn scrape(url: &str, server: &str) -> Result<MediaInfo> {
    let url = url.trim();
    let p = platform::detect(url).ok_or_else(|| anyhow!("Unsupported URL. Run `platforms` to see supported sites."))?;
    let src = source_for(p, server);
    use Platform::*;
    // A logged-in session (WebView login) is tried first where the platform's own API allows it.
    let logged = crate::cookies::logged_in(p);
    let mut info = match p {
        Instagram if logged && server == "auto" => crate::profiles::instagram::scrape_post(url).or_else(|_| instagram::scrape(url, src)),
        TikTok => tiktok::scrape(url, src),
        Instagram => instagram::scrape(url, src),
        YouTube => youtube::scrape(url, src),
        Twitter => twitter::scrape(url, src),
        Spotify => spotify::scrape(url, src),
        AppleMusic => applemusic::scrape(url),
        SoundCloud => misc::soundcloud(url),
        Pinterest => pinterest::scrape(url),
        Facebook => facebook::scrape(url),
        Threads => threads::scrape(url),
        Bandcamp => bandcamp::scrape(url),
        Pixiv => pixiv::scrape(url),
        Bilibili => bilibili::scrape(url),
        Douyin => douyin::scrape(url),
        RedNote => rednote::scrape(url),
        Weibo => misc::weibo(url),
        Reddit => misc::reddit(url),
        TeraBox => misc::terabox(url),
        SharePoint => sharepoint::scrape(url),
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        Scribd => crate::scribd::scrape(url),
        #[cfg(any(target_os = "android", target_os = "ios"))]
        Scribd => Err(anyhow!("Scribd export is available in the desktop app.")),
    }?;
    info.title = decode_html_entities(&info.title).trim().to_string();
    if info.title.is_empty() {
        info.title = format!("{} Media", p.name());
    }
    info.platform = p.name().into();
    if info.server.is_empty() {
        info.server = if p.servers().is_empty() { "Default".into() } else { server_label(p, server) };
    }
    if info.downloads.is_empty() {
        return Err(anyhow!("No downloadable media found."));
    }
    Ok(info)
}

pub fn is_lazy(url: &str) -> bool {
    ["youtube_resolve:", "spotidown_resolve:", "soundloaders_resolve:", "applemusic_resolve:"].iter().any(|p| url.starts_with(p))
}

/// Turns a lazy pseudo-URL into a real download URL (just before downloading).
pub fn resolve(url: &str, cancel: &dyn Fn() -> bool, progress: &dyn Fn(usize)) -> Result<String> {
    if let Some(rest) = url.strip_prefix("youtube_resolve:") {
        let parts: Vec<&str> = rest.split("|||").collect();
        let id = parts[0];
        let format = parts.get(1).copied().unwrap_or("mp3");
        let quality = parts.get(2).copied().unwrap_or("128");
        if let Some(u) = youtube::mobi(id, format, true, cancel, progress) {
            return Ok(u);
        }
        let watch = format!("https://www.youtube.com/watch?v={id}");
        for _ in 0..2 {
            if let Some((u, _)) = youtube::convert1s(&watch, format, quality, cancel) {
                return Ok(u);
            }
            if cancel() {
                break;
            }
        }
        return Err(anyhow!("Could not resolve YouTube track."));
    }
    if url.starts_with("spotidown_resolve:") || url.starts_with("soundloaders_resolve:") {
        return spotify::resolve(url);
    }
    if url.starts_with("applemusic_resolve:") {
        return applemusic::resolve(url);
    }
    Ok(url.to_string())
}
