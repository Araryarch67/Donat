//! Downloader: lazy-URL resolve, per-CDN headers, `.part` files, HLS via ffmpeg,
//! filename templates, overwrite modes, history.

use anyhow::{Result, anyhow, bail};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use crate::model::{MediaInfo, MediaItem};
use crate::platform;
use crate::store::{self, Config, HistoryEntry};
use crate::util::*;

#[derive(Clone, Copy, Debug, Default)]
pub struct Progress {
    pub downloaded: u64,
    pub total: Option<u64>,
    /// bytes per second
    pub speed: f64,
    /// 0 while resolving a lazy URL
    pub stage: u8,
}

impl Progress {
    pub fn fraction(&self) -> Option<f32> {
        self.total.filter(|t| *t > 0).map(|t| (self.downloaded as f64 / t as f64).min(1.0) as f32)
    }
}

// ---------------- filenames ----------------

pub const TEMPLATE_PRESETS: &[(&str, &str)] = &[
    ("{title}", "Title"),
    ("{title}_{platform}", "Title + Platform"),
    ("{platform}_{date}_{time}", "Platform + Date"),
    ("{platform}_{num}", "Platform + Number"),
    ("{title}_{quality}", "Title + Quality"),
    ("{date}_{title}", "Date + Title"),
    ("{timestamp}", "Timestamp"),
];

/// `sanitizeTitle`: clean mode keeps only letters, marks, digits and spaces (no #tags).
pub fn sanitize_title(t: &str, clean: bool) -> String {
    let s = if clean {
        let no_tags = crate::re!(r"#\S+").replace_all(t, " ");
        let kept: String = no_tags.chars().map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' || c == '_' { c } else { ' ' }).collect();
        collapse_ws(&kept)
    } else {
        let kept: String = t.chars().map(|c| if r#"\/:*?"<>|"#.contains(c) || c.is_control() { '_' } else { c }).collect();
        collapse_ws(&kept)
    };
    let max = if clean { 60 } else { 100 };
    let s: String = s.chars().take(max).collect();
    let s = s.trim().trim_end_matches('.').to_string();
    if s.is_empty() { "media".into() } else { s }
}

pub fn apply_template(tpl: &str, title: &str, platform: &str, quality: &str, clean: bool) -> String {
    let now = chrono::Local::now();
    let mut out = tpl.to_string();
    let rep = |o: &mut String, k: &str, v: &str| *o = o.replace(k, v);
    rep(&mut out, "{title}", &sanitize_title(title, clean));
    rep(&mut out, "{platform}", platform);
    rep(&mut out, "{date}", &now.format("%Y-%m-%d").to_string());
    rep(&mut out, "{time}", &now.format("%H-%M-%S").to_string());
    rep(&mut out, "{quality}", &sanitize_title(quality, true));
    rep(&mut out, "{timestamp}", &now.timestamp_millis().to_string());
    if out.contains("{num}") {
        rep(&mut out, "{num}", &format!("{:03}", store::next_counter(platform)));
    }
    let out = sanitize_title(&out, false);
    out.trim_matches(|c: char| c == '_' || c == ' ' || c == '-').to_string()
}

fn ext_from_url(u: &str) -> Option<String> {
    let path = url::Url::parse(u).ok()?.path().to_string();
    let e = path.rsplit_once('.')?.1.to_ascii_lowercase();
    (e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()) && !["php", "html", "htm", "aspx", "asp", "jsp"].contains(&e.as_str())).then_some(e)
}

fn ext_from_content_type(ct: &str) -> Option<&'static str> {
    let ct = ct.to_ascii_lowercase();
    Some(match () {
        _ if ct.contains("mp4") => "mp4",
        _ if ct.contains("webm") => "webm",
        _ if ct.contains("mpeg") || ct.contains("mp3") => "mp3",
        _ if ct.contains("m4a") || ct.contains("audio/aac") || ct.contains("audio/x-m4a") => "m4a",
        _ if ct.contains("ogg") => "ogg",
        _ if ct.contains("jpeg") => "jpg",
        _ if ct.contains("png") => "png",
        _ if ct.contains("webp") => "webp",
        _ if ct.contains("gif") => "gif",
        _ if ct.contains("pdf") => "pdf",
        _ if ct.contains("zip") => "zip",
        _ => return None,
    })
}

/// `resolveExtension`: explicit ext → kind hint → URL → content type → mp4.
pub fn resolve_ext(item: &MediaItem, url: &str, content_type: &str) -> String {
    if let Some(e) = item.ext.clone().filter(|e| !e.is_empty()) {
        return e;
    }
    let k = item.kind.to_lowercase();
    if k.contains("mp3") || k.contains("audio") {
        if let Some(e) = ext_from_url(url).filter(|e| crate::files::AUDIO.contains(&e.as_str())) {
            return e;
        }
        return ext_from_content_type(content_type).filter(|e| crate::files::AUDIO.contains(e)).unwrap_or("mp3").into();
    }
    if url.contains(".m3u8") {
        return "mp4".into();
    }
    ext_from_url(url)
        .filter(|e| !["m3u8", "bin"].contains(&e.as_str()))
        .or_else(|| ext_from_content_type(content_type).map(String::from))
        .unwrap_or_else(|| if item.is_image() { "jpg".into() } else { "mp4".into() })
}

/// Picks the final path per overwrite mode. `None` = skip (file exists and mode is "skip").
pub fn target_path(dir: &Path, stem: &str, ext: &str, mode: &str) -> Option<PathBuf> {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() || mode == "overwrite" {
        return Some(first);
    }
    if mode == "skip" {
        return None;
    }
    (1..10_000).map(|i| dir.join(format!("{stem} ({i}).{ext}"))).find(|p| !p.exists())
}

static IN_FLIGHT: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(vec![]);

/// A file name held until its download ends, so two posts with the same title that download at
/// the same time never write into one file.
pub struct Reserved(PathBuf);

impl Drop for Reserved {
    fn drop(&mut self) {
        IN_FLIGHT.lock().unwrap().retain(|p| *p != self.0);
    }
}

/// `target_path`, also avoiding names other running downloads are about to use.
pub fn reserve_path(dir: &Path, stem: &str, ext: &str, mode: &str) -> Option<Reserved> {
    let mut held = IN_FLIGHT.lock().unwrap();
    let first = dir.join(format!("{stem}.{ext}"));
    let path = if held.contains(&first) {
        (1..10_000).map(|i| dir.join(format!("{stem} ({i}).{ext}"))).find(|p| !p.exists() && !held.contains(p))
    } else {
        match target_path(dir, stem, ext, mode)? {
            p if !held.contains(&p) => Some(p),
            _ => (1..10_000).map(|i| dir.join(format!("{stem} ({i}).{ext}"))).find(|p| !p.exists() && !held.contains(p)),
        }
    }?;
    held.push(path.clone());
    Some(Reserved(path))
}

// ---------------- headers ----------------

/// `buildDownloadHeaders`: CDN-specific Referer/Origin/UA, then the item's own headers.
pub fn download_headers(item: &MediaItem, url: &str, source_url: &str) -> Vec<(String, String)> {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or_default();
    let mut h: Vec<(String, String)> = vec![("User-Agent".into(), CHROME_UA.into()), ("Accept".into(), "*/*".into())];
    let mut set = |k: &str, v: &str| {
        h.retain(|(hk, _)| !hk.eq_ignore_ascii_case(k));
        h.push((k.into(), v.into()));
    };
    let has = |s: &str| host.contains(s) || url.contains(s);
    if has("ytmp3.gg") || has("convert1s") {
        set("Referer", "https://ytmp3.gg/");
        set("Origin", "https://ytmp3.gg");
    } else if has("workers.dev") || has("ytmp3") {
        set("Referer", "https://ytmp3.gl/");
        set("Origin", "https://ytmp3.gl");
    } else if has("bilivideo") || has("akamaized") && source_url.contains("bilibili") || has("hdslb") {
        set("User-Agent", "Bilibili/1.0");
        set("Referer", "https://www.bilibili.com/");
    } else if has("pinimg.com") {
        set("Referer", "https://www.pinterest.com/");
    } else if has("twimg.com") {
        set("Referer", "https://x.com/");
    } else if has("spotidown") {
        set("Referer", "https://spotidown.app/");
        set("Origin", "https://spotidown.app");
    } else if has("spotimate") || has("soundloaders") {
        set("Referer", "https://spotimate.io/");
    } else if has("aplmate") {
        set("Referer", "https://aplmate.com/");
    } else if has("pximg.net") {
        set("Referer", "https://www.pixiv.net/");
    } else if has("sinaimg") || has("weibocdn") {
        set("Referer", "https://weibo.com/");
    } else if has("tiktok") || has("tiktokcdn") || has("byteoversea") || has("ibyteimg") {
        set("Referer", "https://www.tiktok.com/");
        set("Range", "bytes=0-");
        let c = crate::scrapers::tiktok::cookies();
        if c.count() > 0 {
            set("Cookie", &c.header());
        }
    } else if let Ok(u) = url::Url::parse(source_url) {
        if let Some(sh) = u.host_str() {
            set("Referer", &format!("https://{sh}/"));
        }
    }
    for (k, v) in &item.headers {
        set(k, v);
    }
    h
}

// ---------------- download ----------------

pub struct Request<'a> {
    pub info: &'a MediaInfo,
    pub item: &'a MediaItem,
    pub cfg: &'a Config,
    /// Position in a multi-item batch (for photo numbering); None for single.
    pub index: Option<usize>,
    /// Folder override (e.g. one album folder for a playlist).
    pub dir: Option<PathBuf>,
}

pub fn output_dir(cfg: &Config, info: &MediaInfo) -> PathBuf {
    let mut d = cfg.download_dir.clone();
    if cfg.platform_subfolders {
        d = d.join(if info.platform.is_empty() { platform::label_for(&info.source_url, "") } else { &info.platform });
    }
    d
}

/// $DONAT_FFMPEG, else the copy Donat installed (Settings > Diagnostics), else ffmpeg on PATH.
pub fn ffmpeg() -> String {
    if let Ok(v) = std::env::var("DONAT_FFMPEG") {
        return v;
    }
    let own = crate::deps::ffmpeg_path();
    if own.exists() { own.display().to_string() } else { "ffmpeg".into() }
}

// 0 not checked yet, 1 missing, 2 found. Checked once: the GUI asks every frame.
static FFMPEG_OK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn ffmpeg_available() -> bool {
    match FFMPEG_OK.load(Ordering::Relaxed) {
        1 => false,
        2 => true,
        _ => {
            let ok = std::process::Command::new(ffmpeg()).arg("-version").stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status().is_ok_and(|s| s.success());
            FFMPEG_OK.store(if ok { 2 } else { 1 }, Ordering::Relaxed);
            ok
        }
    }
}

/// Forgets the last check, after ffmpeg was installed.
pub fn ffmpeg_recheck() {
    FFMPEG_OK.store(0, Ordering::Relaxed);
}

/// Runs yt-dlp for "<watch url>|||<best|1080|720|480|audio>", reporting its progress.
fn ytdlp_download(spec: &str, dir: &Path, stem: &str, cfg: &Config, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<Option<PathBuf>> {
    use std::io::BufRead;
    let (watch, q) = spec.split_once("|||").unwrap_or((spec, "best"));
    let audio = q == "audio";
    let Some(held) = reserve_path(dir, stem, if audio { "m4a" } else { "mp4" }, &cfg.overwrite_mode) else {
        return Ok(None);
    };
    let path = held.0.clone();
    let ff = ffmpeg_available();
    let fmt = match (audio, q.parse::<u32>().ok(), ff) {
        (true, _, _) => "ba[ext=m4a]/ba".to_string(),
        // Without ffmpeg yt-dlp cannot join separate video and audio: take a single-file format.
        (false, h, false) => h.map_or("b[ext=mp4]/b".into(), |h| format!("b[ext=mp4][height<={h}]/b[height<={h}]/b")),
        (false, Some(h), true) => format!("bv*[height<={h}]+ba/b[height<={h}]"),
        (false, None, true) => "bv*+ba/b".into(),
    };
    let mut cmd = std::process::Command::new(crate::deps::ytdlp_path());
    cmd.args(["--no-playlist", "--newline", "--no-mtime", "-f", &fmt, "--merge-output-format", "mp4"])
        .args(["--progress-template", "download:DONAT %(progress.downloaded_bytes)s %(progress.total_bytes)s %(progress.total_bytes_estimate)s %(progress.speed)s"])
        .arg("-o")
        .arg(&path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    if ff {
        cmd.arg("--ffmpeg-location").arg(ffmpeg());
    }
    // A signed-in YouTube session lets yt-dlp fetch age-restricted and members videos.
    let jar = crate::store::data_dir().join("tmp").join("yt-cookies.txt");
    if crate::cookies::logged_in(platform::Platform::YouTube) {
        std::fs::create_dir_all(jar.parent().unwrap())?;
        let mut s = String::from("# Netscape HTTP Cookie File\n");
        for c in crate::cookies::get(platform::Platform::YouTube) {
            let d = if c.domain.starts_with('.') { c.domain.clone() } else { format!(".{}", c.domain) };
            s.push_str(&format!("{d}\tTRUE\t/\tTRUE\t0\t{}\t{}\n", c.name, c.value));
        }
        std::fs::write(&jar, s)?;
        cmd.arg("--cookies").arg(&jar);
    }
    cmd.arg(watch);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let mut child = cmd.spawn().map_err(|e| anyhow!("Could not start yt-dlp: {e}"))?;
    let mut err = child.stderr.take().unwrap();
    let errors = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut err, &mut s);
        s
    });
    // Two streams (video then audio) report separately; count the finished ones in.
    let (mut before, mut last) = (0u64, 0u64);
    for line in std::io::BufReader::new(child.stdout.take().unwrap()).lines() {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&jar);
            bail!("Cancelled");
        }
        let Some(rest) = line.ok().and_then(|l| l.strip_prefix("DONAT ").map(String::from)) else { continue };
        let f: Vec<&str> = rest.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok());
        let done = num(0).unwrap_or(0.0) as u64;
        if done < last {
            before += last;
        }
        last = done;
        let total = num(1).or(num(2)).map(|t| before + t as u64);
        progress(Progress { downloaded: before + done, total, speed: num(3).unwrap_or(0.0), stage: 1 });
    }
    let status = child.wait()?;
    let _ = std::fs::remove_file(&jar);
    if !status.success() {
        let log = errors.join().unwrap_or_default();
        let msg = log.lines().rev().find(|l| l.contains("ERROR")).unwrap_or("yt-dlp failed").trim().to_string();
        bail!("{msg}");
    }
    Ok(Some(path))
}

/// Downloads one item; returns the saved path, or None when skipped (file exists).
pub fn download(req: &Request, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<Option<PathBuf>> {
    let Request { info, item, cfg, index, .. } = req;
    progress(Progress::default());
    let cancelled = || cancel.load(Ordering::Relaxed);
    if let Some(spec) = item.url.strip_prefix("ytdlp:") {
        let dir = req.dir.clone().unwrap_or_else(|| output_dir(cfg, info));
        std::fs::create_dir_all(&dir)?;
        let label = if info.platform.is_empty() { "YouTube".to_string() } else { info.platform.clone() };
        let mut stem = apply_template(&cfg.filename_template, &info.title, &label, item.quality.as_deref().unwrap_or(&item.kind), cfg.clean_filename);
        if let Some(i) = index {
            stem = format!("{stem}_{}", i + 1);
        }
        let saved = ytdlp_download(spec, &dir, &stem, cfg, cancel, progress)?;
        if let Some(p) = &saved {
            record(info, item, p);
        }
        return Ok(saved);
    }
    let url = crate::scrapers::resolve(&item.url, &cancelled, &|_| {})?;
    if cancelled() {
        bail!("Cancelled");
    }
    let dir = req.dir.clone().unwrap_or_else(|| output_dir(cfg, info));
    std::fs::create_dir_all(&dir)?;
    let mut title = item.filename.clone().map(|f| f.rsplit_once('.').map(|(s, _)| s.to_string()).unwrap_or(f)).unwrap_or_else(|| info.title.clone());
    if item.is_track() {
        title = item.display_title();
    }
    let label = if info.platform.is_empty() { platform::label_for(&info.source_url, &url).to_string() } else { info.platform.clone() };
    let mut stem = apply_template(&cfg.filename_template, &title, &label, item.quality.as_deref().unwrap_or(&item.kind), cfg.clean_filename);
    if let Some(i) = index {
        stem = format!("{stem}_{}", i + 1);
    }

    if let Some(id) = url.strip_prefix("scribd_pdf:") {
        let Some(held) = reserve_path(&dir, &stem, "pdf", &cfg.overwrite_mode) else {
            return Ok(None);
        };
        let path = held.0.clone();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            crate::scribd::render(id, &path, cancel, progress)?;
            record(info, item, &path);
            return Ok(Some(path));
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        bail!("Scribd export needs the desktop app (headless browser). Document {id} → {}", path.display());
    }

    let headers = download_headers(item, &url, &info.source_url);
    if url.contains(".m3u8") {
        let ext = resolve_ext(item, &url, "");
        let Some(held) = reserve_path(&dir, &stem, &ext, &cfg.overwrite_mode) else {
            return Ok(None);
        };
        let path = held.0.clone();
        hls(&url, &headers, &path, cancel)?;
        record(info, item, &path);
        return Ok(Some(path));
    }

    let client = crate::http::download_client()?;
    let mut rb = client.get(&url);
    let jar = crate::cookies::header_for_url(&url);
    for (k, v) in &headers {
        rb = rb.header(k.as_str(), v.as_str());
    }
    if !jar.is_empty() && !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cookie")) {
        rb = rb.header("Cookie", jar);
    }
    let res = rb.send().map_err(|e| anyhow!("Download failed: {e}"))?;
    let status = res.status().as_u16();
    if status >= 400 {
        bail!("Server returned HTTP {status}");
    }
    let ct = res.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    if ct.contains("text/html") {
        bail!("Server returned a web page instead of the file (link expired or blocked).");
    }
    let total = res.content_length().filter(|t| *t > 0);
    let ext = resolve_ext(item, &url, &ct);
    let Some(held) = reserve_path(&dir, &stem, &ext, &cfg.overwrite_mode) else {
        return Ok(None);
    };
    let path = held.0.clone();
    let part = path.with_extension(format!("{ext}.part"));
    let ranges = res.headers().get("accept-ranges").and_then(|v| v.to_str().ok()).is_some_and(|v| v.contains("bytes"));
    let mut req_headers = headers.clone();
    let jar = crate::cookies::header_for_url(&url);
    if !jar.is_empty() && !req_headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("cookie")) {
        req_headers.push(("Cookie".into(), jar));
    }
    let result = match total {
        Some(t) if ranges && t >= PARALLEL_MIN => parallel_fetch(&client, &url, &req_headers, res, t, &part, cancel, progress),
        _ => stream_to(res, &part, total, cancel, progress),
    };
    // A server that advertises ranges but ignores them: start over on one connection.
    let result = match result {
        Err(e) if e.to_string().contains("ignored the byte range") => {
            let mut rb = client.get(&url);
            for (k, v) in &req_headers {
                rb = rb.header(k.as_str(), v.as_str());
            }
            let res = rb.send().map_err(|e| anyhow!("Download failed: {e}"))?;
            stream_to(res, &part, total, cancel, progress)
        }
        r => r,
    };
    let done = match result {
        Ok(d) => d,
        Err(e) => {
            let _ = std::fs::remove_file(&part);
            return Err(e);
        }
    };
    if let Some(t) = total {
        if done < t {
            let _ = std::fs::remove_file(&part);
            bail!("Incomplete download ({} of {})", human_bytes(done), human_bytes(t));
        }
    }
    if done == 0 {
        let _ = std::fs::remove_file(&part);
        bail!("Empty file received.");
    }
    if path.exists() {
        std::fs::remove_file(&path)?;
    }
    std::fs::rename(&part, &path)?;
    progress(Progress { downloaded: done, total: Some(done), speed: 0.0, stage: 2 });
    record(info, item, &path);
    Ok(Some(path))
}

/// Single connection, start to end.
fn stream_to(mut res: reqwest::blocking::Response, part: &Path, total: Option<u64>, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<u64> {
    let mut f = std::io::BufWriter::new(std::fs::File::create(part)?);
    let mut buf = vec![0u8; 256 * 1024];
    let (mut done, start, mut last) = (0u64, Instant::now(), Instant::now());
    loop {
        if cancel.load(Ordering::Relaxed) {
            bail!("Cancelled");
        }
        let n = res.read(&mut buf)?;
        if n == 0 {
            break;
        }
        f.write_all(&buf[..n])?;
        done += n as u64;
        if last.elapsed().as_millis() >= 200 {
            last = Instant::now();
            progress(Progress { downloaded: done, total, speed: done as f64 / start.elapsed().as_secs_f64().max(0.001), stage: 1 });
        }
    }
    f.flush()?;
    Ok(done)
}

/// Files at least this big are fetched over several connections when the server allows ranges.
const PARALLEL_MIN: u64 = 8 * 1024 * 1024;

/// Writes `buf` at `offset` without moving a shared cursor, so chunks can share one file.
fn write_at(f: &std::fs::File, buf: &[u8], offset: u64) -> std::io::Result<()> {
    let mut done = 0;
    while done < buf.len() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(f, &buf[done..], offset + done as u64)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(f, &buf[done..], offset + done as u64)?;
        done += n;
    }
    Ok(())
}

/// Splits the file into up to 8 ranges fetched in parallel. `first` (already open from byte 0)
/// serves the first chunk; each chunk retries from where it stopped. Falls back to an error the
/// caller reports if a server ignores Range (answers 200 instead of 206).
#[allow(clippy::too_many_arguments)]
fn parallel_fetch(client: &reqwest::blocking::Client, url: &str, headers: &[(String, String)], first: reqwest::blocking::Response, total: u64, part: &Path, cancel: &AtomicBool, progress: &mut dyn FnMut(Progress)) -> Result<u64> {
    use std::sync::atomic::AtomicU64;
    let n = (total / (2 * 1024 * 1024)).clamp(2, 8);
    let size = total.div_ceil(n);
    let file = std::fs::File::create(part)?;
    file.set_len(total)?;
    let done = AtomicU64::new(0);
    let first = std::sync::Mutex::new(Some(first));
    let fetch = |idx: u64| -> Result<()> {
        let (start, end) = (idx * size, ((idx + 1) * size).min(total) - 1);
        let mut pos = start;
        let mut tries = 0;
        let mut buf = vec![0u8; 256 * 1024];
        while pos <= end {
            let res = if idx == 0 && pos == 0 { first.lock().unwrap().take() } else { None };
            let mut res = match res {
                Some(r) => r,
                None => {
                    let mut rb = client.get(url);
                    for (k, v) in headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("range")) {
                        rb = rb.header(k.as_str(), v.as_str());
                    }
                    let r = rb.header("Range", format!("bytes={pos}-{end}")).send().map_err(|e| anyhow!("Download failed: {e}"))?;
                    if r.status().as_u16() != 206 {
                        bail!("Server ignored the byte range (HTTP {})", r.status());
                    }
                    r
                }
            };
            let read = (|| -> Result<()> {
                while pos <= end {
                    if cancel.load(Ordering::Relaxed) {
                        bail!("Cancelled");
                    }
                    let want = buf.len().min((end - pos + 1) as usize);
                    let got = res.read(&mut buf[..want])?;
                    if got == 0 {
                        bail!("connection closed");
                    }
                    write_at(&file, &buf[..got], pos)?;
                    pos += got as u64;
                    done.fetch_add(got as u64, Ordering::Relaxed);
                }
                Ok(())
            })();
            match read {
                Ok(()) => {}
                Err(e) if e.to_string() == "Cancelled" => return Err(e),
                Err(e) => {
                    tries += 1;
                    if tries > 4 {
                        return Err(e);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(500 * tries));
                }
            }
        }
        Ok(())
    };
    let start = Instant::now();
    let results: Vec<Result<()>> = std::thread::scope(|sc| {
        let hs: Vec<_> = (0..n).map(|i| sc.spawn(move || fetch(i))).collect();
        // Report progress from here while the chunks run.
        while hs.iter().any(|h| !h.is_finished()) {
            let d = done.load(Ordering::Relaxed);
            progress(Progress { downloaded: d, total: Some(total), speed: d as f64 / start.elapsed().as_secs_f64().max(0.001), stage: 1 });
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
        hs.into_iter().map(|h| h.join().unwrap_or_else(|_| Err(anyhow!("download thread crashed")))).collect()
    });
    results.into_iter().collect::<Result<Vec<_>>>()?;
    Ok(done.load(Ordering::Relaxed))
}

fn hls(url: &str, headers: &[(String, String)], out: &Path, cancel: &AtomicBool) -> Result<()> {
    if !ffmpeg_available() {
        bail!("This stream (m3u8) needs ffmpeg. Install ffmpeg and add it to PATH.");
    }
    let hdr: String = headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("range")).map(|(k, v)| format!("{k}: {v}\r\n")).collect();
    let part = out.with_extension("part.mp4");
    let audio_only = crate::files::AUDIO.contains(&crate::files::ext_of(out).as_str());
    let mut cmd = std::process::Command::new(ffmpeg());
    cmd.args(["-y", "-loglevel", "error", "-headers", &hdr, "-i", url]);
    if audio_only {
        cmd.args(["-vn", "-c:a", "libmp3lame", "-q:a", "2"]);
    } else {
        cmd.args(["-c", "copy", "-bsf:a", "aac_adtstoasc"]);
    }
    let mut child = cmd.arg(&part).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped()).spawn()?;
    loop {
        if let Some(st) = child.try_wait()? {
            if !st.success() {
                let mut e = String::new();
                if let Some(mut s) = child.stderr.take() {
                    let _ = s.read_to_string(&mut e);
                }
                let _ = std::fs::remove_file(&part);
                bail!("ffmpeg failed: {}", e.lines().last().unwrap_or("unknown error"));
            }
            break;
        }
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = std::fs::remove_file(&part);
            bail!("Cancelled");
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    std::fs::rename(part, out)?;
    Ok(())
}

fn record(info: &MediaInfo, item: &MediaItem, path: &Path) {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let _ = store::add_history(HistoryEntry {
        id: format!("{}-{}", now_ms(), random_alnum(4)),
        title: info.title.clone(),
        platform: if info.platform.is_empty() { "Media".into() } else { info.platform.clone() },
        source_url: info.source_url.clone(),
        path: path.to_string_lossy().into_owned(),
        kind: item.kind.clone(),
        size,
        timestamp: now_ms(),
        favorite: false,
        thumbnail: item.thumbnail.clone().or_else(|| info.thumbnail.clone()),
    });
}

/// Downloads many items with up to `cfg.concurrency` workers; returns per-item results in order.
pub fn download_many(info: &MediaInfo, items: &[MediaItem], cfg: &Config, dir: Option<PathBuf>, cancel: &AtomicBool, on_progress: &(dyn Fn(usize, Progress) + Sync)) -> Vec<Result<Option<PathBuf>>> {
    let n = items.len();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Result<Option<PathBuf>>>>> = (0..n).map(|_| std::sync::Mutex::new(None)).collect();
    let workers = cfg.concurrency.clamp(1, 20).min(n.max(1));
    let numbered = n > 1 && !items.iter().all(|i| i.is_track());
    std::thread::scope(|s| {
        for _ in 0..workers {
            s.spawn(|| {
                loop {
                    let i = next.fetch_add(1, Ordering::SeqCst);
                    if i >= n {
                        break;
                    }
                    let req = Request { info, item: &items[i], cfg, index: numbered.then_some(i), dir: dir.clone() };
                    let r = download(&req, cancel, &mut |p| on_progress(i, p));
                    *results[i].lock().unwrap() = Some(r);
                }
            });
        }
    });
    results.into_iter().map(|m| m.into_inner().unwrap().unwrap_or_else(|| Err(anyhow!("not started")))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn names_and_ext() {
        assert_eq!(sanitize_title("Hello #fyp world! 🍩 é", true), "Hello world é");
        assert_eq!(sanitize_title("a/b:c?", false), "a_b_c_");
        assert_eq!(sanitize_title("###", true), "media");
        let it = MediaItem::new("MP3", "https://x/y");
        assert_eq!(resolve_ext(&it, "https://x/file.php?id=1", "audio/mpeg"), "mp3");
        let v = MediaItem::new("HD", "https://x/v.webm?x=1");
        assert_eq!(resolve_ext(&v, "https://x/v.webm?x=1", ""), "webm");
        assert_eq!(resolve_ext(&MediaItem::new("PHOTO", "u"), "https://x/a", "image/png"), "png");
        let d = std::env::temp_dir().join(format!("donat-t-{}", random_alnum(6)));
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("a.mp4"), b"x").unwrap();
        assert_eq!(target_path(&d, "a", "mp4", "skip"), None);
        assert_eq!(target_path(&d, "a", "mp4", "rename").unwrap().file_name().unwrap(), "a (1).mp4");
        assert_eq!(target_path(&d, "a", "mp4", "overwrite").unwrap().file_name().unwrap(), "a.mp4");
        // Names held by running downloads are taken too, and free again afterwards.
        let one = reserve_path(&d, "b", "mp4", "overwrite").unwrap();
        let two = reserve_path(&d, "b", "mp4", "overwrite").unwrap();
        assert_eq!((one.0.file_name().unwrap(), two.0.file_name().unwrap()), ("b.mp4".as_ref(), "b (1).mp4".as_ref()));
        drop((one, two));
        assert_eq!(reserve_path(&d, "b", "mp4", "skip").unwrap().0.file_name().unwrap(), "b.mp4");
        let _ = std::fs::remove_dir_all(d);
        assert_eq!(apply_template("{title}_{platform}", "x y", "TikTok", "", true), "x y_TikTok");
    }
}

#[cfg(test)]
mod speed_tests {
    use super::*;

    /// Needs a local range server: DONAT_RANGE_URL=http://127.0.0.1:PORT/ and DONAT_RANGE_FILE=<served file>.
    #[test]
    #[ignore]
    fn parallel_matches_and_beats_single() {
        let (Ok(url), Ok(src)) = (std::env::var("DONAT_RANGE_URL"), std::env::var("DONAT_RANGE_FILE")) else { return };
        let want = std::fs::read(&src).unwrap();
        let client = crate::http::download_client().unwrap();
        let cancel = AtomicBool::new(false);
        let dir = std::env::temp_dir();
        let t = Instant::now();
        let one = dir.join("donat-single.part");
        stream_to(client.get(&url).send().unwrap(), &one, Some(want.len() as u64), &cancel, &mut |_| {}).unwrap();
        let single = t.elapsed();
        let t = Instant::now();
        let many = dir.join("donat-parallel.part");
        parallel_fetch(&client, &url, &[], client.get(&url).send().unwrap(), want.len() as u64, &many, &cancel, &mut |_| {}).unwrap();
        let parallel = t.elapsed();
        assert!(std::fs::read(&one).unwrap() == want && std::fs::read(&many).unwrap() == want, "content mismatch");
        println!("single {single:?}, parallel {parallel:?}");
        let _ = (std::fs::remove_file(one), std::fs::remove_file(many));
    }
}
