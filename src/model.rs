use serde::{Deserialize, Serialize};

/// One downloadable stream/file of a scraped post (`downloads[]` entry in the JS app).
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct MediaItem {
    /// Label such as "1080p", "MP3", "PHOTO", "03. Artist - Song [MP3]".
    pub kind: String,
    /// Direct URL or a lazy `*_resolve:` pseudo URL.
    pub url: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_mirror: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headers: Vec<(String, String)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ext: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filename: Option<String>,
}

impl MediaItem {
    pub fn new(kind: impl Into<String>, url: impl Into<String>) -> Self {
        Self { kind: kind.into(), url: url.into(), ..Default::default() }
    }
    pub fn mirror(mut self, m: bool) -> Self {
        self.is_mirror = m;
        self
    }
    pub fn thumb(mut self, t: Option<String>) -> Self {
        self.thumbnail = t.filter(|s| !s.is_empty());
        self
    }
    pub fn quality(mut self, q: impl Into<String>) -> Self {
        self.quality = Some(q.into());
        self
    }
    pub fn ext(mut self, e: &str) -> Self {
        self.ext = Some(e.into());
        self
    }
    pub fn header(mut self, k: &str, v: &str) -> Self {
        self.headers.push((k.into(), v.into()));
        self
    }
    pub fn with_headers(mut self, h: &[(String, String)]) -> Self {
        self.headers.extend_from_slice(h);
        self
    }

    pub fn is_audio(&self) -> bool {
        crate::re!(r"(?i)mp3|audio|128k|48k|m4a|wav|flac").is_match(&self.kind) || self.ext.as_deref().is_some_and(|e| matches!(e, "mp3" | "m4a"))
    }
    pub fn is_image(&self) -> bool {
        crate::re!(r"(?i)image|photo|jpg|jpeg|png|webp|page \d|cover").is_match(&self.kind) || self.ext.as_deref().is_some_and(|e| matches!(e, "jpg" | "png" | "webp"))
    }
    /// Playlist / album rows look like "07. Title [MP3]".
    pub fn is_track(&self) -> bool {
        crate::re!(r"^\d+\.\s+").is_match(&self.kind)
    }
    /// Label without "07. " prefix and "[MP3]" suffix.
    pub fn display_title(&self) -> String {
        let s = crate::re!(r"\s*\[(MP3|MP4|JPG|PNG|WEBP)\]$").replace(&self.kind, "");
        crate::re!(r"^\d+\.\s+").replace(&s, "").trim().to_string()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct MediaInfo {
    pub platform: String,
    pub server: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub author: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thumbnail: Option<String>,
    pub downloads: Vec<MediaItem>,
    pub source_url: String,
}

impl MediaInfo {
    pub fn new(title: impl Into<String>, downloads: Vec<MediaItem>, source_url: &str) -> Self {
        Self { title: title.into(), downloads, source_url: source_url.into(), ..Default::default() }
    }
    pub fn author(mut self, a: impl Into<String>) -> Self {
        let a = a.into();
        if !a.is_empty() {
            self.author = Some(a);
        }
        self
    }
    pub fn thumb(mut self, t: Option<String>) -> Self {
        self.thumbnail = t.filter(|s| !s.is_empty());
        self
    }
    pub fn is_playlist(&self) -> bool {
        self.downloads.iter().filter(|d| d.is_track()).count() > 1
    }
    pub fn photos(&self) -> Vec<&MediaItem> {
        self.downloads.iter().filter(|d| d.is_image() && !d.kind.to_lowercase().contains("cover")).collect()
    }
}
