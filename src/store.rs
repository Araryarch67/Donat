//! Persistent state in ~/.donat: config.json, history.json, counters.json.

use anyhow::Result;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

pub fn data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("DONAT_HOME") {
        return PathBuf::from(d);
    }
    dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".donat")
}

#[cfg(not(target_os = "android"))]
pub fn default_download_dir() -> PathBuf {
    dirs::download_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_default().join("Downloads")).join("Donat")
}

/// Android: the shared Download/Donat folder when the system lets Donat write there (Android 11+
/// does for its own files), else the app's own external folder, which always works.
#[cfg(target_os = "android")]
pub fn default_download_dir() -> PathBuf {
    let shared = PathBuf::from("/storage/emulated/0/Download/Donat");
    let probe = shared.join(".donat-write-test");
    if std::fs::create_dir_all(&shared).is_ok() && std::fs::write(&probe, b"").is_ok() {
        let _ = std::fs::remove_file(probe);
        return shared;
    }
    std::env::var("DONAT_ANDROID_FILES").map(PathBuf::from).unwrap_or_else(|_| data_dir()).join("Donat")
}



fn read_json<T: DeserializeOwned + Default>(p: &Path) -> T {
    std::fs::read_to_string(p).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

fn write_json<T: Serialize>(p: &Path, v: &T) -> Result<()> {
    std::fs::create_dir_all(p.parent().unwrap())?;
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(v)?)?;
    std::fs::rename(tmp, p)?;
    Ok(())
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct PinLock {
    pub hash: String,
    pub salt: String,
    /// "all" (gallery + history) | "gallery" | "history"
    pub scope: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Config {
    pub download_dir: PathBuf,
    pub filename_template: String,
    pub clean_filename: bool,
    /// "rename" | "skip" | "overwrite"
    pub overwrite_mode: String,
    pub concurrency: usize,
    /// Batch analysis: links fetched together, and seconds between two starts.
    pub batch_parallel: usize,
    pub batch_delay_secs: u64,
    pub timeout_secs: u64,
    pub header_spoofing: bool,
    pub bypass_ssl: bool,
    pub force_ipv4: bool,
    pub platform_subfolders: bool,
    pub clipboard_detect: bool,
    pub dark: bool,
    /// The first-launch setup sheet was closed.
    pub setup_done: bool,
    pub palette: String,
    pub language: String,
    /// platform id -> server id
    pub servers: HashMap<String, String>,
    pub pin: Option<PinLock>,
    pub audio_only: bool,
    pub save_as_pdf: bool,
    /// Gallery mode: only what Donat saved, or every photo and video on the device.
    pub gallery_donat_only: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            download_dir: default_download_dir(),
            setup_done: false,
            filename_template: "{title}".into(),
            clean_filename: true,
            overwrite_mode: "rename".into(),
            concurrency: 3,
            batch_parallel: 1,
            batch_delay_secs: 2,
            timeout_secs: 30,
            header_spoofing: true,
            bypass_ssl: false,
            force_ipv4: false,
            platform_subfolders: true,
            clipboard_detect: true,
            // Dark bone by default; light is one switch in Settings.
            dark: true,
            palette: "bone".into(),
            language: "en".into(),
            servers: HashMap::new(),
            pin: None,
            audio_only: false,
            save_as_pdf: false,
            gallery_donat_only: !cfg!(target_os = "android"),
        }
    }
}

impl Config {
    pub fn path() -> PathBuf {
        data_dir().join("config.json")
    }
    pub fn load() -> Self {
        let mut c: Self = read_json(&Self::path());
        // A relative folder (old mobile builds saved "./Donat") never works. Android also resets a
        // folder it can't create; desktops keep theirs, which may be an unplugged drive.
        let usable_dir = |p: &Path| p.is_absolute() && (!cfg!(target_os = "android") || std::fs::create_dir_all(p).is_ok());
        if !usable_dir(&c.download_dir) {
            c.download_dir = default_download_dir();
        }
        c
    }
    pub fn save(&self) -> Result<()> {
        write_json(&Self::path(), self)
    }
    pub fn server_for(&self, platform: &str) -> String {
        self.servers.get(platform).cloned().unwrap_or_else(|| "auto".into())
    }
    pub fn apply_net(&self) {
        crate::http::set_settings(crate::http::NetSettings {
            timeout_secs: self.timeout_secs.clamp(5, 180),
            header_spoofing: self.header_spoofing,
            bypass_ssl: self.bypass_ssl,
            force_ipv4: self.force_ipv4,
        });
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct HistoryEntry {
    pub id: String,
    pub title: String,
    pub platform: String,
    pub source_url: String,
    pub path: String,
    pub kind: String,
    pub size: u64,
    pub timestamp: i64,
    pub favorite: bool,
    pub thumbnail: Option<String>,
}

pub fn history_path() -> PathBuf {
    data_dir().join("history.json")
}

pub fn load_history() -> Vec<HistoryEntry> {
    read_json(&history_path())
}

pub fn save_history(h: &[HistoryEntry]) -> Result<()> {
    write_json(&history_path(), &h)
}

/// A user-made group of Gallery files. It only lists paths: files stay where they are.
#[derive(Serialize, Deserialize, Clone, Default, Debug, PartialEq)]
pub struct Album {
    pub name: String,
    pub files: Vec<PathBuf>,
}

impl Album {
    /// Adds paths not already in the album, keeping the order they were added; returns how many.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> usize {
        let before = self.files.len();
        for p in paths {
            if !self.files.contains(&p) {
                self.files.push(p);
            }
        }
        self.files.len() - before
    }
}

pub fn load_albums() -> Vec<Album> {
    read_json(&data_dir().join("albums.json"))
}

pub fn save_albums(a: &[Album]) -> Result<()> {
    write_json(&data_dir().join("albums.json"), &a)
}

static HISTORY_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn add_history(e: HistoryEntry) -> Result<()> {
    let _g = HISTORY_LOCK.lock().unwrap();
    let mut h = load_history();
    h.insert(0, e);
    h.truncate(5000);
    save_history(&h)
}

pub fn update_history(f: impl FnOnce(&mut Vec<HistoryEntry>)) -> Result<()> {
    let _g = HISTORY_LOCK.lock().unwrap();
    let mut h = load_history();
    f(&mut h);
    save_history(&h)
}

#[derive(Debug, Default, Serialize)]
pub struct Stats {
    pub total: usize,
    pub total_bytes: u64,
    pub by_platform: Vec<(String, usize)>,
    pub videos: usize,
    pub audios: usize,
    pub images: usize,
}

pub fn stats(h: &[HistoryEntry]) -> Stats {
    let mut by: HashMap<String, usize> = HashMap::new();
    let mut s = Stats { total: h.len(), ..Default::default() };
    for e in h {
        *by.entry(e.platform.clone()).or_default() += 1;
        s.total_bytes += e.size;
        match crate::files::media_kind(Path::new(&e.path)) {
            "video" => s.videos += 1,
            "audio" => s.audios += 1,
            "image" => s.images += 1,
            _ => {}
        }
    }
    s.by_platform = by.into_iter().collect();
    s.by_platform.sort_by(|a, b| b.1.cmp(&a.1));
    s
}

static COUNTER_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Next value of the per-platform `{num}` counter.
pub fn next_counter(platform: &str) -> u64 {
    let _g = COUNTER_LOCK.lock().unwrap();
    let p = data_dir().join("counters.json");
    let mut m: HashMap<String, u64> = read_json(&p);
    let n = m.entry(platform.to_string()).or_insert(0);
    *n += 1;
    let v = *n;
    let _ = write_json(&p, &m);
    v
}

pub fn reset_counters() -> Result<()> {
    let p = data_dir().join("counters.json");
    if p.exists() {
        std::fs::remove_file(p)?;
    }
    Ok(())
}

// ---------- PIN lock (sha256 + salt) ----------

pub fn hash_pin(pin: &str, salt: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(Sha256::digest(format!("{salt}:{pin}").as_bytes()))
}

pub fn make_pin(pin: &str, scope: &str) -> PinLock {
    let salt = crate::util::random_alnum(16);
    PinLock { hash: hash_pin(pin, &salt), salt, scope: scope.into() }
}

pub fn check_pin(lock: &PinLock, pin: &str) -> bool {
    hash_pin(pin, &lock.salt) == lock.hash
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn album_add_skips_duplicates() {
        let mut a = Album { name: "Trip".into(), files: vec!["a.jpg".into()] };
        assert_eq!(a.add(["b.jpg".into(), "a.jpg".into(), "b.jpg".into()]), 1);
        assert_eq!(a.files, vec![PathBuf::from("a.jpg"), PathBuf::from("b.jpg")]);
    }

    #[test]
    fn pin_roundtrip() {
        let l = make_pin("1234", "all");
        assert!(check_pin(&l, "1234"));
        assert!(!check_pin(&l, "1235"));
        let c: Config = serde_json::from_str(r#"{"concurrency":7}"#).unwrap();
        assert_eq!(c.concurrency, 7);
        assert_eq!(c.overwrite_mode, "rename");
    }
}
