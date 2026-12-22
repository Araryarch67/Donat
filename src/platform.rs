//! Platform detection (`detectPlatform` in cli/engine.js, limited to the 18 bundled engines).

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Platform {
    TikTok,
    Instagram,
    YouTube,
    Twitter,
    Spotify,
    SoundCloud,
    Pinterest,
    AppleMusic,
    Facebook,
    RedNote,
    Douyin,
    Bilibili,
    Threads,
    Bandcamp,
    Pixiv,
    Reddit,
    TeraBox,
    Weibo,
    SharePoint,
    Scribd,
}

pub const ALL: [Platform; 20] = [
    Platform::TikTok,
    Platform::Instagram,
    Platform::YouTube,
    Platform::Twitter,
    Platform::Spotify,
    Platform::AppleMusic,
    Platform::SoundCloud,
    Platform::Pinterest,
    Platform::Facebook,
    Platform::Threads,
    Platform::Bandcamp,
    Platform::Pixiv,
    Platform::Bilibili,
    Platform::Douyin,
    Platform::RedNote,
    Platform::Weibo,
    Platform::Reddit,
    Platform::TeraBox,
    Platform::SharePoint,
    Platform::Scribd,
];

impl Platform {
    pub fn id(self) -> &'static str {
        match self {
            Platform::TikTok => "tiktok",
            Platform::Instagram => "instagram",
            Platform::YouTube => "youtube",
            Platform::Twitter => "twitter",
            Platform::Spotify => "spotify",
            Platform::SoundCloud => "soundcloud",
            Platform::Pinterest => "pinterest",
            Platform::AppleMusic => "applemusic",
            Platform::Facebook => "facebook",
            Platform::RedNote => "rednote",
            Platform::Douyin => "douyin",
            Platform::Bilibili => "bilibili",
            Platform::Threads => "threads",
            Platform::Bandcamp => "bandcamp",
            Platform::Pixiv => "pixiv",
            Platform::Reddit => "reddit",
            Platform::TeraBox => "terabox",
            Platform::Weibo => "weibo",
            Platform::SharePoint => "sharepoint",
            Platform::Scribd => "scribd",
        }
    }

    /// Display / folder name (`detectPlatform` in downloader/filename.js).
    pub fn name(self) -> &'static str {
        match self {
            Platform::TikTok => "TikTok",
            Platform::Instagram => "Instagram",
            Platform::YouTube => "YouTube",
            Platform::Twitter => "Twitter",
            Platform::Spotify => "Spotify",
            Platform::SoundCloud => "SoundCloud",
            Platform::Pinterest => "Pinterest",
            Platform::AppleMusic => "AppleMusic",
            Platform::Facebook => "Facebook",
            Platform::RedNote => "RedNote",
            Platform::Douyin => "Douyin",
            Platform::Bilibili => "Bilibili",
            Platform::Threads => "Threads",
            Platform::Bandcamp => "Bandcamp",
            Platform::Pixiv => "Pixiv",
            Platform::Reddit => "Reddit",
            Platform::TeraBox => "TeraBox",
            Platform::Weibo => "Weibo",
            Platform::SharePoint => "SharePoint",
            Platform::Scribd => "Scribd",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        ALL.into_iter().find(|p| p.id().eq_ignore_ascii_case(id) || p.name().eq_ignore_ascii_case(id))
    }

    pub fn domains(self) -> &'static str {
        match self {
            Platform::TikTok => "tiktok.com, vt.tiktok.com",
            Platform::Instagram => "instagram.com (/p/, /reel/, /stories/)",
            Platform::YouTube => "youtube.com, youtu.be, music.youtube.com",
            Platform::Twitter => "twitter.com, x.com",
            Platform::Spotify => "open.spotify.com (track, album, playlist, /s/)",
            Platform::SoundCloud => "soundcloud.com, on.soundcloud.com",
            Platform::Pinterest => "pinterest.com, pin.it",
            Platform::AppleMusic => "music.apple.com",
            Platform::Facebook => "facebook.com, fb.watch",
            Platform::RedNote => "xiaohongshu.com, xhslink.com, rednote.com",
            Platform::Douyin => "douyin.com, v.douyin.com",
            Platform::Bilibili => "bilibili.com, b23.tv, bili.im, bilibili.tv",
            Platform::Threads => "threads.net, threads.com",
            Platform::Bandcamp => "*.bandcamp.com",
            Platform::Pixiv => "pixiv.net (artworks)",
            Platform::Reddit => "reddit.com, redd.it",
            Platform::TeraBox => "terabox.com, 1024tera.com, teraboxapp.com",
            Platform::Weibo => "weibo.com, weibo.cn, m.weibo.cn",
            Platform::SharePoint => "*.sharepoint.com, onedrive.live.com, 1drv.ms (login)",
            Platform::Scribd => "scribd.com/document (exported to PDF)",
        }
    }

    /// Selectable servers (id, label); `None` when the platform has a single engine.
    pub fn servers(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Platform::TikTok => {
                &[("auto", "Auto (Cookies if set → Server 1 → Server 2)"), ("cookies", "Cookies (Direct HD / Subs-only)"), ("server1", "Server 1 (TikTokIO)"), ("server2", "Server 2 (TikDownloader)")]
            }
            Platform::Instagram => &[("auto", "Auto (Server 1 → Server 2 fallback)"), ("server1", "Server 1 (InDown)"), ("server2", "Server 2 (Direct Embed / FastDL)")],
            Platform::YouTube => &[("auto", "Auto (Server 1 → Server 2 fallback)"), ("server1", "Server 1 (ytmp3.gg)"), ("server2", "Server 2 (ytmp3.mobi)"), ("ytdlp", "yt-dlp (on this computer, up to 4K)")],
            Platform::Twitter => &[("auto", "Auto (Server 1 → Server 2 → FxTwitter)"), ("server1", "Server 1 (TwitterVideoDownloader)"), ("server2", "Server 2 (SaveTWT)")],
            Platform::Spotify => &[("auto", "Auto (Server 1 → Server 2 fallback)"), ("server1", "Server 1 (SpotiDown)"), ("server2", "Server 2 (SoundLoaders)")],
            _ => &[],
        }
    }
}

pub fn detect(raw: &str) -> Option<Platform> {
    let u = raw.to_lowercase();
    let has = |s: &str| u.contains(s);
    use Platform::*;
    if has("tiktok.com") || has("tt.site") {
        return Some(TikTok);
    }
    if has("instagram.com") || has("instagr.am") || has("ddinstagram.com") {
        return Some(Instagram);
    }
    if has("youtube.com") || has("youtu.be") {
        return Some(YouTube);
    }
    if has("twitter.com") || crate::re!(r"(?:^|[/.])x\.com(?:[/?#:]|$)").is_match(&u) || has("fxtwitter.com") || has("vxtwitter.com") || has("fixupx.com") {
        return Some(Twitter);
    }
    if has("spotify.com") {
        return Some(Spotify);
    }
    if has("soundcloud.com") {
        return Some(SoundCloud);
    }
    if has("pinterest.com") || has("pin.it") {
        return Some(Pinterest);
    }
    if has("music.apple.com") {
        return Some(AppleMusic);
    }
    if has("facebook.com") || has("fb.watch") {
        return Some(Facebook);
    }
    if has("xiaohongshu.com") || has("rednote.com") || has("xhslink.com") || has("xhslink.cn") {
        return Some(RedNote);
    }
    if has("douyin.com") {
        return Some(Douyin);
    }
    if has("bilibili.com") || has("b23.tv") || has("bili.im") || has("bilibili.tv") {
        return Some(Bilibili);
    }
    if has("threads.net") || has("threads.com") {
        return Some(Threads);
    }
    if has("bandcamp.com") {
        return Some(Bandcamp);
    }
    if has("pixiv.net") {
        return Some(Pixiv);
    }
    if has("reddit.com") || has("redd.it") {
        return Some(Reddit);
    }
    if ["terabox", "1024tera", "nephobox", "4funbox", "mirrobox", "momerybox", "tibibox"].iter().any(|d| has(d)) {
        return Some(TeraBox);
    }
    if has("weibo.com") || has("weibo.cn") {
        return Some(Weibo);
    }
    if has("sharepoint.com") || has("onedrive.live.com") || has("1drv.ms") {
        return Some(SharePoint);
    }
    if has("scribd.com") {
        return Some(Scribd);
    }
    None
}

/// Folder/filename platform label for any URL (falls back to "Media").
pub fn label_for(source_url: &str, url: &str) -> &'static str {
    let src = if source_url.is_empty() { url } else { source_url };
    detect(src).map(|p| p.name()).unwrap_or("Media")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detects() {
        assert_eq!(detect("https://vt.tiktok.com/ZS123/"), Some(Platform::TikTok));
        assert_eq!(detect("https://x.com/a/status/1"), Some(Platform::Twitter));
        assert_eq!(detect("https://box.com/x"), None);
        assert_eq!(detect("https://www.1024tera.com/s/abc"), Some(Platform::TeraBox));
        assert_eq!(detect("https://b23.tv/xyz"), Some(Platform::Bilibili));
        assert_eq!(detect("https://xhslink.com/a/b"), Some(Platform::RedNote));
        assert_eq!(detect("https://contoso.sharepoint.com/:b:/s/x/Eab?e=1"), Some(Platform::SharePoint));
        assert_eq!(label_for("", "https://open.spotify.com/track/1"), "Spotify");
    }
}
