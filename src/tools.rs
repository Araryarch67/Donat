//! Tools page (public/js/modules/tools/*.js): ffmpeg video/audio tools, image converter,
//! PDF tools, media sniffer, link resolver, username checker, anime scene search,
//! TikTok account lookup.

use anyhow::{Result, anyhow, bail};
use serde::Serialize;
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::download::{ffmpeg, ffmpeg_available};
use crate::http;
use crate::re;
use crate::util::*;

// ---------------- ffmpeg tools ----------------

fn out_path(input: &Path, suffix: &str, ext: &str) -> PathBuf {
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("output");
    let dir = input.parent().unwrap_or(Path::new("."));
    crate::download::target_path(dir, &format!("{stem}_{suffix}"), ext, "rename").unwrap_or_else(|| dir.join(format!("{stem}_{suffix}.{ext}")))
}

fn run_ffmpeg(args: &[&str]) -> Result<()> {
    if !ffmpeg_available() {
        bail!("ffmpeg was not found. Install ffmpeg and add it to PATH (or set DONAT_FFMPEG).");
    }
    let o = Command::new(ffmpeg()).args(["-y", "-hide_banner", "-loglevel", "error"]).args(args).stdout(Stdio::null()).stderr(Stdio::piped()).output()?;
    if !o.status.success() {
        let e = String::from_utf8_lossy(&o.stderr);
        bail!("ffmpeg: {}", e.lines().last().unwrap_or("failed"));
    }
    Ok(())
}

/// level: 1 (light) .. 3 (strong). Returns the new file.
pub fn compress_video(input: &Path, level: u8, mute: bool) -> Result<PathBuf> {
    let out = out_path(input, "compressed", "mp4");
    let crf = match level {
        1 => "26",
        2 => "30",
        _ => "34",
    };
    let o = out.to_string_lossy().to_string();
    let i = input.to_string_lossy().to_string();
    let mut a = vec!["-i", &i, "-c:v", "libx264", "-preset", "veryfast", "-crf", crf, "-vf", "scale='min(1280,iw)':-2"];
    if mute {
        a.push("-an");
    } else {
        a.extend(["-c:a", "aac", "-b:a", "96k"]);
    }
    a.extend(["-movflags", "+faststart", &o]);
    run_ffmpeg(&a)?;
    Ok(out)
}

pub fn extract_audio(input: &Path, format: &str) -> Result<PathBuf> {
    let (ext, codec): (&str, &[&str]) = match format {
        "m4a" | "aac" => ("m4a", &["-c:a", "aac", "-b:a", "192k"]),
        "wav" => ("wav", &["-c:a", "pcm_s16le"]),
        "flac" => ("flac", &["-c:a", "flac"]),
        _ => ("mp3", &["-c:a", "libmp3lame", "-q:a", "2"]),
    };
    let out = out_path(input, "audio", ext);
    let (i, o) = (input.to_string_lossy().to_string(), out.to_string_lossy().to_string());
    let mut a = vec!["-i", &i, "-vn"];
    a.extend(codec);
    a.push(&o);
    run_ffmpeg(&a)?;
    Ok(out)
}

pub fn change_fps(input: &Path, fps: u32) -> Result<PathBuf> {
    if !(1..=240).contains(&fps) {
        bail!("FPS must be between 1 and 240.");
    }
    let out = out_path(input, &format!("{fps}fps"), "mp4");
    let (i, o, f) = (input.to_string_lossy().to_string(), out.to_string_lossy().to_string(), format!("fps={fps}"));
    run_ffmpeg(&["-i", &i, "-vf", &f, "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-c:a", "copy", &o])?;
    Ok(out)
}

// ---------------- images ----------------

/// format: jpg | png | webp (lossless) | bmp; quality 1-100 (JPEG); scale 0.1-4.0.
pub fn convert_image(input: &Path, format: &str, quality: u8, scale: f32) -> Result<PathBuf> {
    let img = crate::imaging::open_any(input)?;
    let img = if (scale - 1.0).abs() > 0.01 {
        let s = scale.clamp(0.05, 8.0);
        img.resize(((img.width() as f32 * s).round() as u32).max(1), ((img.height() as f32 * s).round() as u32).max(1), image::imageops::FilterType::Lanczos3)
    } else {
        img
    };
    let ext = match format {
        "jpeg" | "jpg" => "jpg",
        "png" => "png",
        "webp" => "webp",
        "bmp" => "bmp",
        f => bail!("Unsupported format: {f}"),
    };
    let out = out_path(input, "converted", ext);
    match ext {
        "jpg" => std::fs::write(&out, crate::pdf::encode_jpeg(&img, quality)?)?,
        // shortcut: the image crate only encodes lossless WebP; quality is ignored for WebP.
        _ => img.save(&out)?,
    }
    Ok(out)
}

// ---------------- PDF ----------------

fn render_pdf(input: &Path, scale: f32) -> Result<Vec<image::RgbImage>> {
    use hayro::hayro_interpret::InterpreterSettings;
    use hayro::{PixmapSettings, RenderCache, RenderSettings};
    let pdf = hayro::hayro_syntax::Pdf::new(std::fs::read(input)?).map_err(|e| anyhow!("Cannot read PDF: {e:?}"))?;
    let cache = RenderCache::new();
    let (is, rs) = (InterpreterSettings::default(), RenderSettings::default());
    let ps = PixmapSettings { x_scale: scale, y_scale: scale, bg_color: hayro::vello_cpu::color::palette::css::WHITE };
    let mut out = vec![];
    for page in pdf.pages().iter() {
        let pm = hayro::render(page, &cache, &is, &rs, &ps);
        let (w, h) = (pm.width() as u32, pm.height() as u32);
        let rgba = pm.data_as_u8_slice();
        // Background is opaque white, so premultiplied == straight here.
        let rgb: Vec<u8> = rgba.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
        out.push(image::RgbImage::from_raw(w, h, rgb).ok_or_else(|| anyhow!("bad page bitmap"))?);
    }
    if out.is_empty() {
        bail!("The PDF has no pages.");
    }
    Ok(out)
}

/// level 1..3: render scale/JPEG quality trade-off. Re-rasterises pages (text becomes images).
pub fn compress_pdf(input: &Path, level: u8) -> Result<PathBuf> {
    let (scale, q) = match level {
        1 => (1.5, 80),
        2 => (1.2, 65),
        _ => (1.0, 45),
    };
    let pages = render_pdf(input, scale)?;
    let jpgs = pages.into_iter().map(|p| {
        let (w, h) = (p.width(), p.height());
        crate::pdf::encode_jpeg(&image::DynamicImage::ImageRgb8(p), q).map(|b| (b, w, h))
    });
    let jpgs = jpgs.collect::<Result<Vec<_>>>()?;
    let out = out_path(input, "compressed", "pdf");
    crate::pdf::write_jpeg_pdf(&jpgs, &out)?;
    Ok(out)
}

/// Renders each page to `<name>_pages/page_001.<fmt>`.
pub fn pdf_to_images(input: &Path, scale: f32, format: &str) -> Result<Vec<PathBuf>> {
    let pages = render_pdf(input, scale.clamp(0.5, 4.0))?;
    let stem = input.file_stem().and_then(|s| s.to_str()).unwrap_or("pdf");
    let dir = input.parent().unwrap_or(Path::new(".")).join(format!("{stem}_pages"));
    std::fs::create_dir_all(&dir)?;
    let ext = if format == "png" { "png" } else { "jpg" };
    pages
        .into_iter()
        .enumerate()
        .map(|(i, p)| {
            let f = dir.join(format!("page_{:03}.{ext}", i + 1));
            if ext == "jpg" {
                std::fs::write(&f, crate::pdf::encode_jpeg(&image::DynamicImage::ImageRgb8(p), 90)?)?;
            } else {
                p.save(&f)?;
            }
            Ok(f)
        })
        .collect()
}

pub fn images_to_pdf(images: &[PathBuf], out: Option<PathBuf>) -> Result<PathBuf> {
    let first = images.first().ok_or_else(|| anyhow!("Pick at least one image."))?;
    let out = out.unwrap_or_else(|| out_path(first, "merged", "pdf"));
    crate::pdf::images_to_pdf(images, &out)?;
    Ok(out)
}

// ---------------- media sniffer ----------------

#[derive(Clone, Debug, Serialize)]
pub struct Sniffed {
    pub url: String,
    pub kind: String,
}

fn classify(u: &str) -> Option<&'static str> {
    let l = u.to_lowercase();
    let path = l.split(['?', '#']).next().unwrap_or("");
    if path.ends_with(".m3u8") || l.contains(".m3u8?") {
        Some("HLS")
    } else if [".mp4", ".webm", ".mov", ".mkv", ".m4v"].iter().any(|e| path.ends_with(e)) {
        Some("Video")
    } else if [".mp3", ".m4a", ".aac", ".ogg", ".opus", ".wav", ".flac"].iter().any(|e| path.ends_with(e)) {
        Some("Audio")
    } else if path.ends_with(".mpd") {
        Some("DASH")
    } else {
        None
    }
}

pub fn sniff_html(page_url: &str, h: &str) -> Vec<Sniffed> {
    let h = h.replace("\\/", "/").replace("\\u002F", "/").replace("&amp;", "&");
    let base = url::Url::parse(page_url).ok();
    let mut seen = std::collections::HashSet::new();
    let mut out = vec![];
    let mut push = |u: String| {
        if let Some(k) = classify(&u) {
            if seen.insert(u.clone()) {
                out.push(Sniffed { url: u, kind: k.into() });
            }
        }
    };
    for m in re!(r#"https?://[^\s"'<>\\]+"#).find_iter(&h) {
        push(m.as_str().trim_end_matches([')', ';', ',']).to_string());
    }
    for c in re!(r#"(?i)<(?:video|audio|source)[^>]+src=["']([^"']+)["']"#).captures_iter(&h) {
        if let Some(u) = base.as_ref().and_then(|b| b.join(&c[1]).ok()) {
            push(u.to_string());
        }
    }
    out
}

/// Fetches the page (HTML scan); with `deep`, also loads it in a headless browser and
/// collects media requests the page made.
pub fn sniff(page_url: &str, deep: bool) -> Result<Vec<Sniffed>> {
    let page_url = extract_clean_url(page_url);
    #[allow(unused_mut)]
    let mut found = match http::get(&page_url).ua(CHROME_DESKTOP_UA).name("Sniffer").send() {
        Ok(r) => {
            if let Some(k) = classify(&r.url) {
                return Ok(vec![Sniffed { url: r.url.clone(), kind: k.into() }]);
            }
            sniff_html(&r.url, &r.text())
        }
        Err(e) if !deep => return Err(e),
        Err(_) => vec![],
    };
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    if deep {
        for s in deep_sniff(&page_url)? {
            if !found.iter().any(|f| f.url == s.url) {
                found.push(s);
            }
        }
    }
    Ok(found)
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn deep_sniff(page_url: &str) -> Result<Vec<Sniffed>> {
    use headless_chrome::{Browser, LaunchOptions};
    let exe = crate::scribd::browser_path().ok_or_else(|| anyhow!("Deep scan needs Chrome, Edge or Chromium installed."))?;
    let opts = LaunchOptions::default_builder().path(Some(exe)).headless(true).window_size(Some((1280, 800))).build().map_err(|e| anyhow!("{e}"))?;
    let browser = Browser::new(opts).map_err(|e| anyhow!("{e}"))?;
    let tab = browser.new_tab().map_err(|e| anyhow!("{e}"))?;
    tab.set_default_timeout(std::time::Duration::from_secs(60));
    tab.navigate_to(page_url).and_then(|t| t.wait_until_navigated()).map_err(|e| anyhow!("{e}"))?;
    std::thread::sleep(std::time::Duration::from_secs(6));
    let js =
        r#"JSON.stringify([...performance.getEntriesByType('resource').map(e => e.name), ...[...document.querySelectorAll('video,audio,source')].map(e => e.currentSrc || e.src)].filter(Boolean))"#;
    let v = tab.evaluate(js, false).map_err(|e| anyhow!("{e}"))?;
    let list: Vec<String> = v.value.and_then(|v| v.as_str().and_then(|s| serde_json::from_str(s).ok())).unwrap_or_default();
    Ok(list.into_iter().filter(|u| u.starts_with("http")).filter_map(|u| classify(&u).map(|k| Sniffed { kind: k.into(), url: u })).collect())
}

// ---------------- link resolver ----------------

#[derive(Clone, Debug, Serialize)]
pub struct Resolved {
    pub url: String,
    pub hops: Vec<String>,
}

/// Base64 query values that decode to a URL (common in shortener gateways).
fn base64_param(u: &str) -> Option<String> {
    let p = url::Url::parse(u).ok()?;
    p.query_pairs().find_map(|(_, v)| {
        let v = v.trim();
        (v.len() >= 12).then(|| b64_decode_str(v)).flatten().filter(|d| d.starts_with("http://") || d.starts_with("https://")).or_else(|| {
            let d = dec(v);
            (d.starts_with("http") && d != u).then_some(d)
        })
    })
}

/// boost.ink keeps the target base64-encoded in a page attribute.
pub fn boost_ink(h: &str) -> Option<String> {
    re!(r#"(?:bufpsvdhmjybvgfncqfa|data-[a-z]+)=["'](aHR0c[A-Za-z0-9+/=]+)["']"#).captures(h).or_else(|| re!(r#"["'](aHR0c[A-Za-z0-9+/=]{10,})["']"#).captures(h)).and_then(|c| b64_decode_str(&c[1]))
}

/// Follows redirects, meta refresh, JS location, base64 params and boost.ink.
pub fn resolve_link(input: &str) -> Result<Resolved> {
    let mut cur = extract_clean_url(input);
    if !cur.starts_with("http") {
        cur = format!("https://{cur}");
    }
    let mut hops = vec![cur.clone()];
    for _ in 0..12 {
        if let Some(b) = base64_param(&cur) {
            cur = b;
            hops.push(cur.clone());
            continue;
        }
        let r = http::get(&cur).ua(CHROME_DESKTOP_UA).no_redirect().name("Link Resolver").send()?;
        if (300..400).contains(&r.status) {
            if let Some(l) = r.location() {
                cur = url::Url::parse(&cur).and_then(|b| b.join(&l)).map(|u| u.to_string()).unwrap_or(l);
                hops.push(cur.clone());
                continue;
            }
        }
        let h = r.text();
        let next = cap1(re!(r#"(?i)<meta[^>]+http-equiv=["']refresh["'][^>]+content=["'][^"']*url=([^"'>]+)"#), &h)
            .or_else(|| cur.contains("boost.ink").then(|| boost_ink(&h)).flatten())
            .or_else(|| (h.len() < 4000).then(|| cap1(re!(r#"(?:window\.)?location(?:\.href)?\s*=\s*["'](https?://[^"']+)["']"#), &h)).flatten());
        match next {
            Some(n) => {
                let n = decode_html_entities(n.trim());
                if n == cur {
                    break;
                }
                cur = url::Url::parse(&cur).and_then(|b| b.join(&n)).map(|u| u.to_string()).unwrap_or(n);
                hops.push(cur.clone());
            }
            None => break,
        }
    }
    Ok(Resolved { url: cur, hops })
}

// ---------------- username checker ----------------

#[derive(Clone, Debug, Serialize)]
pub struct UserCheck {
    pub site: String,
    pub category: String,
    pub url: String,
    /// Some(true) = taken, Some(false) = available, None = could not check
    pub taken: Option<bool>,
}

pub fn domain_label(u: &str) -> String {
    let s = re!(r"[_.]+").replace_all(&u.to_lowercase(), "-").to_string();
    let s: String = s.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    s.trim_matches('-').to_string()
}

fn domain_taken(label: &str, tld: &str) -> Option<bool> {
    let v = http::get(format!("https://cloudflare-dns.com/dns-query?name={}.{tld}&type=NS", enc(label))).header("Accept", "application/dns-json").name("DNS").json().ok()?;
    match v.get("Status").and_then(|s| s.as_i64()) {
        Some(0) => Some(!jarr(&v, "/Answer").is_empty() || !jarr(&v, "/Authority").is_empty()),
        Some(3) => Some(false),
        _ => None,
    }
}

fn status_of(url: &str) -> Option<u16> {
    http::get(url).ua(CHROME_DESKTOP_UA).name("Check").send().ok().map(|r| r.status)
}

pub const USER_SITES: &[(&str, &str, &str)] = &[
    ("TikTok", "Social Video", "https://www.tiktok.com/@{}"),
    ("YouTube", "Video", "https://www.youtube.com/@{}"),
    ("Telegram", "Messaging", "https://t.me/{}"),
    ("Snapchat", "Social", "https://www.snapchat.com/add/{}"),
    ("Spotify", "Music", "https://open.spotify.com/user/{}"),
    ("SoundCloud", "Music", "https://soundcloud.com/{}"),
    ("Twitch", "Streaming", "https://www.twitch.tv/{}"),
    ("Roblox", "Gaming", "https://www.roblox.com/users/profile?username={}"),
    ("Steam", "Gaming", "https://steamcommunity.com/id/{}"),
    ("Duolingo", "Education", "https://www.duolingo.com/profile/{}"),
    ("Wattpad", "Writing", "https://www.wattpad.com/user/{}"),
    ("Chess.com", "Gaming", "https://www.chess.com/member/{}"),
    ("Linktree", "Links", "https://linktr.ee/{}"),
    ("Vimeo", "Video", "https://vimeo.com/{}"),
    ("GitHub", "Developer", "https://github.com/{}"),
    ("GitLab", "Developer", "https://gitlab.com/{}"),
    ("Substack", "Writing", "https://{}.substack.com"),
    ("Dailymotion", "Video", "https://www.dailymotion.com/{}"),
    ("Blogger", "Writing", "https://{}.blogspot.com"),
    ("Behance", "Design", "https://www.behance.net/{}"),
];

pub const TLDS: &[&str] = &["com", "id", "net", "org", "io", "dev", "me", "xyz", "app"];

fn check_site(site: &str, u: &str) -> Option<bool> {
    let e = enc(u);
    match site {
        "TikTok" => {
            let h = http::get(format!("https://www.tiktok.com/embed/@{e}")).ua(CHROME_DESKTOP_UA).name("TikTok").text().ok()?;
            Some(h.contains("\"uniqueId\""))
        }
        "Telegram" => {
            let h = http::get(format!("https://t.me/{e}")).name("Telegram").text().ok()?;
            Some(h.contains("tgme_page_extra") || h.contains("tgme_page_title"))
        }
        "Twitch" => {
            let t = http::get(format!("https://decapi.me/twitch/id/{e}")).name("Twitch").text().ok()?;
            Some(t.trim().chars().all(|c| c.is_ascii_digit()) && !t.trim().is_empty())
        }
        "Roblox" => {
            let v = http::post("https://users.roblox.com/v1/usernames/users").json_body(&serde_json::json!({"usernames": [u], "excludeBannedUsers": false})).name("Roblox").json().ok()?;
            Some(!jarr(&v, "/data").is_empty())
        }
        "Steam" => {
            let t = http::get(format!("https://steamcommunity.com/id/{e}/?xml=1")).name("Steam").text().ok()?;
            Some(t.contains("<steamID64>"))
        }
        "Duolingo" => {
            let v = http::get(format!("https://www.duolingo.com/2017-06-30/users?username={e}")).name("Duolingo").json().ok()?;
            Some(!jarr(&v, "/users").is_empty())
        }
        "Chess.com" => status_of(&format!("https://api.chess.com/pub/player/{}", e.to_lowercase())).map(|s| s == 200),
        "GitHub" => status_of(&format!("https://api.github.com/users/{e}")).map(|s| s == 200),
        "Dailymotion" => status_of(&format!("https://api.dailymotion.com/user/{e}")).map(|s| s == 200),
        _ => {
            let tpl = USER_SITES.iter().find(|s| s.0 == site)?.2;
            status_of(&tpl.replace("{}", &e)).map(|s| s == 200)
        }
    }
}

/// Checks every site and domain in parallel; `on_result` streams results as they arrive.
pub fn check_username(u: &str, on_result: &(dyn Fn(UserCheck) + Sync)) {
    let u = u.trim().trim_start_matches('@');
    let label = domain_label(u);
    std::thread::scope(|s| {
        for (site, cat, tpl) in USER_SITES {
            s.spawn(move || on_result(UserCheck { site: site.to_string(), category: cat.to_string(), url: tpl.replace("{}", u), taken: check_site(site, u) }));
        }
        for tld in TLDS {
            let label = label.clone();
            s.spawn(move || {
                let taken = if label.is_empty() || label.len() > 63 { None } else { domain_taken(&label, tld) };
                on_result(UserCheck { site: format!(".{tld}"), category: "Domain".into(), url: format!("https://{label}.{tld}"), taken });
            });
        }
    });
}

// ---------------- anime scene search ----------------

#[derive(Clone, Debug, Serialize)]
pub struct AnimeHit {
    pub title: String,
    pub native: String,
    pub episode: Option<String>,
    pub at: String,
    pub similarity: f64,
    pub image: String,
    pub video: String,
    pub adult: bool,
}

pub fn fmt_ts(sec: f64) -> String {
    let s = sec.max(0.0) as u64;
    format!("{:02}:{:02}", s / 60, s % 60)
}

/// `input` is an image URL or a local file path.
pub fn anime_search(input: &str) -> Result<Vec<AnimeHit>> {
    let input = input.trim();
    let r = if input.starts_with("http://") || input.starts_with("https://") {
        http::get(format!("https://api.trace.moe/search?anilistInfo&url={}", enc(input))).name("trace.moe").send()?
    } else {
        let p = Path::new(input);
        let bytes = std::fs::read(p).map_err(|_| anyhow!("Image file not found."))?;
        if bytes.len() > 25 * 1024 * 1024 {
            bail!("Image file is too large. Maximum allowed size is 25MB.");
        }
        let ct = match crate::files::ext_of(p).as_str() {
            "png" => "image/png",
            "webp" => "image/webp",
            "gif" => "image/gif",
            _ => "image/jpeg",
        };
        http::post("https://api.trace.moe/search?anilistInfo").body(ct, bytes).name("trace.moe").send()?
    };
    if r.status == 429 {
        bail!("Search limit reached. Please wait a minute and try again.");
    }
    let v: Value = r.json()?;
    if let Some(e) = js(&v, "/error").filter(|e| !e.is_empty()) {
        bail!("{e}");
    }
    let mut hits: Vec<AnimeHit> = jarr(&v, "/result")
        .iter()
        .filter(|x| x.get("similarity").and_then(|s| s.as_f64()).unwrap_or(0.0) >= 0.7)
        .map(|x| {
            let a = &x["anilist"];
            AnimeHit {
                title: js(a, "/title/english").or_else(|| js(a, "/title/romaji")).or_else(|| js(x, "/filename")).unwrap_or_default(),
                native: js(a, "/title/native").unwrap_or_default(),
                episode: js(x, "/episode"),
                at: fmt_ts(x.get("from").and_then(|f| f.as_f64()).unwrap_or(0.0)),
                similarity: x.get("similarity").and_then(|s| s.as_f64()).unwrap_or(0.0),
                image: js(x, "/image").unwrap_or_default(),
                video: js(x, "/video").unwrap_or_default(),
                adult: truthy(a.get("isAdult")),
            }
        })
        .collect();
    hits.sort_by(|a, b| b.similarity.total_cmp(&a.similarity));
    hits.truncate(5);
    Ok(hits)
}

// ---------------- TikTok account lookup ----------------

/// Account details for a TikTok @username or profile link (from the public creator embed).
pub fn tiktok_lookup(input: &str) -> Result<crate::profiles::Profile> {
    let u = crate::profiles::normalize(crate::platform::Platform::TikTok, input);
    if u.contains(' ') {
        bail!("Search by @username or profile link, not a person's full name.");
    }
    Ok(crate::profiles::fetch(crate::platform::Platform::TikTok, &u, None)?.profile)
}

// ---------------- diagnostics ----------------

#[derive(Clone, Debug, Serialize)]
pub struct Health {
    pub name: String,
    pub url: String,
    pub ok: bool,
    pub ms: u128,
    pub status: u16,
}

pub const ENDPOINTS: &[(&str, &str)] = &[
    ("TikTokIO", "https://tiktokio.com/"),
    ("TikDownloader", "https://tikdownloader.io/"),
    ("FastDL", "https://fastdl.app/"),
    ("InDown", "https://indown.io/"),
    ("ytmp3.gg", "https://hub.convert1s.com/"),
    ("TwitterVideoDownloader", "https://twittervideodownloader.com/"),
    ("SaveTWT", "https://savetwt.com/"),
    ("SpotiDown", "https://spotidown.app/"),
    ("SoundLoaders", "https://soundloaders.com/"),
    ("Aplmate", "https://aplmate.com/"),
    ("SnapSave", "https://snapsave.app/"),
    ("Threadster", "https://threadster.app/"),
    ("PinDown", "https://pindown.io/"),
    ("RapidSave", "https://rapidsave.com/"),
    ("Sechno (TeraBox)", "https://sechno.com/"),
    ("BandcampDownloader", "https://bandcampdownloader.app/"),
    ("SoundCloud API", "https://api-v2.soundcloud.com/"),
    ("Bilibili API", "https://api.bilibili.com/"),
    ("Weibo", "https://m.weibo.cn/"),
    ("trace.moe", "https://api.trace.moe/me"),
];

pub fn ping(url: &str) -> Health {
    let t = std::time::Instant::now();
    let r = http::get(url).ua(CHROME_DESKTOP_UA).name("Ping").send();
    let ms = t.elapsed().as_millis();
    let status = r.as_ref().map(|r| r.status).unwrap_or(0);
    Health { name: url.into(), url: url.into(), ok: status > 0 && status < 500, ms, status }
}

pub fn diagnostics(on: &(dyn Fn(Health) + Sync)) {
    std::thread::scope(|s| {
        for (n, u) in ENDPOINTS {
            s.spawn(move || {
                let mut h = ping(u);
                h.name = n.to_string();
                on(h);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn helpers() {
        assert_eq!(domain_label("John_Doe.99"), "john-doe-99");
        assert_eq!(fmt_ts(75.9), "01:15");
        let s = sniff_html("https://a.com/p", r#"<video src="/v/x.mp4"></video> "https:\/\/cdn.b.com\/s.m3u8?t=1" https://a.com/pic.jpg"#);
        assert_eq!(s.len(), 2);
        assert!(s.iter().any(|x| x.url == "https://a.com/v/x.mp4"));
        assert_eq!(boost_ink(r#"<div bufpsvdhmjybvgfncqfa="aHR0cHM6Ly9leGFtcGxlLmNvbS94"></div>"#).as_deref(), Some("https://example.com/x"));
        assert_eq!(base64_param("https://gate.io/go?u=aHR0cHM6Ly9leGFtcGxlLmNvbS94").as_deref(), Some("https://example.com/x"));
        let d = std::env::temp_dir().join(format!("donat-tool-{}", random_alnum(5)));
        std::fs::create_dir_all(&d).unwrap();
        let p = d.join("i.png");
        image::RgbImage::from_pixel(40, 20, image::Rgb([1, 2, 3])).save(&p).unwrap();
        let o = convert_image(&p, "jpg", 80, 0.5).unwrap();
        assert_eq!(image::open(&o).unwrap().width(), 20);
        let pdf = images_to_pdf(&[p.clone()], None).unwrap();
        let imgs = pdf_to_images(&pdf, 1.0, "png").unwrap();
        assert_eq!(imgs.len(), 1);
        assert!(compress_pdf(&pdf, 3).is_ok());
        let _ = std::fs::remove_dir_all(d);
    }
}
