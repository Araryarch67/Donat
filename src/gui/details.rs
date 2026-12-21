//! File details for the Gallery: location, size, type, dates, and media info (resolution,
//! duration, codecs, pages) read in the background.

use super::library::FileEntry;
use super::{App, Task, widgets as w};
use eframe::egui::{self, Color32, Margin, RichText, Vec2};
use egui_material_icons::icons::*;
use std::path::{Path, PathBuf};

pub type Rows = Vec<(&'static str, String)>;

#[derive(Default)]
pub struct DetailsState {
    pub open: Option<FileEntry>,
    info: Option<(PathBuf, Task<Rows>)>,
    rows: Rows,
}

impl DetailsState {
    pub fn show(&mut self, f: FileEntry, ctx: &egui::Context) {
        let p = f.path.clone();
        let kind = f.kind;
        self.rows.clear();
        self.info = Some((p.clone(), Task::spawn(ctx, move || media_info(&p, kind))));
        self.open = Some(f);
    }
}

fn fmt_time(t: std::io::Result<std::time::SystemTime>) -> Option<String> {
    let t: chrono::DateTime<chrono::Local> = t.ok()?.into();
    Some(t.format("%d %b %Y, %H:%M").to_string())
}

fn with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

fn resolution(w: u32, h: u32) -> String {
    let g = gcd(w, h).max(1);
    format!("{w} × {h} px ({}:{})", w / g, h / g)
}

/// Facts that need the file opened: image size, PDF pages, or what ffmpeg reports.
fn media_info(p: &Path, kind: &str) -> Rows {
    match kind {
        "image" => image::image_dimensions(p)
            .ok()
            .or_else(|| crate::imaging::open_any(p).ok().map(|i| (i.width(), i.height()))) // AVIF, HEIC, JPEG XL
            .map(|(w, h)| vec![("Resolution", resolution(w, h)), ("Megapixels", format!("{:.1} MP", (w as f64 * h as f64) / 1e6))])
            .unwrap_or_default(),
        "pdf" => std::fs::read(p).ok().and_then(|b| hayro::hayro_syntax::Pdf::new(b).ok()).map(|pdf| vec![("Pages", pdf.pages().len().to_string())]).unwrap_or_default(),
        "video" | "audio" => {
            let out = std::process::Command::new(crate::download::ffmpeg()).args(["-hide_banner", "-i"]).arg(p).stdin(std::process::Stdio::null()).output();
            match out {
                Ok(o) => parse_probe(&String::from_utf8_lossy(&o.stderr)),
                Err(_) => vec![("Media info", "Install ffmpeg to see duration and codecs".into())],
            }
        }
        _ => vec![],
    }
}

/// Reads `ffmpeg -i` output: duration, bitrate, and the first video and audio streams.
pub fn parse_probe(s: &str) -> Rows {
    let mut rows = Rows::new();
    if let Some(line) = s.lines().find(|l| l.trim_start().starts_with("Duration:")) {
        if let Some(d) = line.split("Duration: ").nth(1).and_then(|t| t.split(',').next()) {
            let d = d.trim();
            let secs = d.split(':').try_fold(0.0f64, |acc, p| p.trim().parse::<f64>().map(|v| acc * 60.0 + v)).ok();
            if let Some(t) = secs.map(|t| t.round() as u64) {
                let (h, m, sec) = (t / 3600, t / 60 % 60, t % 60);
                rows.push(("Duration", if h > 0 { format!("{h}:{m:02}:{sec:02}") } else { format!("{m}:{sec:02}") }));
            }
        }
        if let Some(b) = line.split("bitrate: ").nth(1) {
            rows.push(("Bitrate", b.trim().to_string()));
        }
    }
    if let Some(v) = s.lines().find(|l| l.contains("Stream #") && l.contains(": Video: ")) {
        let spec = v.split(": Video: ").nth(1).unwrap_or("");
        let codec = spec.split([',', ' ']).next().unwrap_or("").to_string();
        rows.push(("Video codec", codec.to_uppercase()));
        let dims = spec.split([',', ' ', '[']).find_map(|t| {
            let (w, h) = t.split_once('x')?;
            Some((w.parse::<u32>().ok()?, h.parse::<u32>().ok()?))
        });
        if let Some((w, h)) = dims {
            rows.push(("Resolution", resolution(w, h)));
        }
        if let Some(fps) = spec.split(',').map(str::trim).find(|t| t.ends_with(" fps")) {
            rows.push(("Frame rate", fps.to_string()));
        }
    }
    if let Some(a) = s.lines().find(|l| l.contains("Stream #") && l.contains(": Audio: ")) {
        let parts: Vec<&str> = a.split(": Audio: ").nth(1).unwrap_or("").split(',').map(str::trim).collect();
        if let Some(c) = parts.first() {
            rows.push(("Audio codec", c.split(' ').next().unwrap_or(c).to_uppercase()));
        }
        if let Some(hz) = parts.iter().find(|t| t.ends_with(" Hz")) {
            rows.push(("Sample rate", hz.to_string()));
        }
        if let Some(ch) = parts.get(2) {
            rows.push(("Channels", ch.to_string()));
        }
    }
    rows
}

/// Rows known without opening the file.
fn basic_rows(f: &FileEntry) -> Rows {
    let ext = f.path.extension().and_then(|e| e.to_str()).unwrap_or("").to_uppercase();
    let kind = match f.kind {
        "video" => "Video",
        "audio" => "Audio",
        "image" => "Photo",
        "pdf" => "PDF document",
        _ => "File",
    };
    let md = std::fs::metadata(&f.path).ok();
    let mut rows: Rows = vec![
        ("Type", if ext.is_empty() { kind.into() } else { format!("{kind} · {ext}") }),
        ("Size", format!("{} ({} bytes)", crate::util::human_bytes(f.size), with_commas(f.size))),
    ];
    if let Some(t) = md.as_ref().and_then(|m| fmt_time(m.modified())) {
        rows.push(("Modified", t));
    }
    if let Some(t) = md.as_ref().and_then(|m| fmt_time(m.created())) {
        rows.push(("Created", t));
    }
    rows
}

/// Details modal. Returns a file to add to an album, when that was chosen.
pub fn modal(app: &mut App, ctx: &egui::Context, albums_of: &[String]) -> Option<PathBuf> {
    let f = app.details.open.clone()?;
    if let Some((p, t)) = &app.details.info {
        if *p == f.path {
            if let Some(rows) = t.take() {
                app.details.rows = rows;
                app.details.info = None;
            }
        }
    }
    let th = app.theme;
    let name = f.path.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    let native = |p: &Path| if cfg!(windows) { p.display().to_string().replace('/', "\\") } else { p.display().to_string() };
    let folder = f.path.parent().map(native).unwrap_or_default();
    let full = native(&f.path);
    let mut rows = basic_rows(&f);
    rows.extend(app.details.rows.iter().cloned());
    let loading = app.details.info.is_some();
    let screen = ctx.content_rect();
    let wide = screen.width() >= 820.0;
    let width = (screen.width() - 48.0).min(if wide { 980.0 } else { 520.0 });
    let mut close = false;
    let mut add = None;

    let r = egui::Modal::new(egui::Id::unique("file_details")).frame(egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin::same(20))).show(ctx, |ui| {
        ui.set_width(width - 40.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(crate::util::truncate_title(&name, 60)).size(super::TYPE_HEADING).family(super::medium()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::small_icon_btn(ui, &th, ICON_CLOSE, "Close", th.text2).clicked() {
                    close = true;
                }
            });
        });
        ui.add_space(12.0);
        let preview = |ui: &mut egui::Ui, app: &mut App, size: Vec2| {
            let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
            ui.painter().rect_filled(rect, 0, Color32::BLACK);
            let src = if f.kind == "image" { format!("full:{}", f.path.display()) } else { f.path.display().to_string() };
            match matches!(f.kind, "image" | "video").then(|| app.thumbs.get(&src)).flatten() {
                Some(tex) => {
                    let [tw, th_] = tex.resolution();
                    let s = (rect.width() / tw as f32).min(rect.height() / th_ as f32);
                    let r = egui::Rect::from_center_size(rect.center(), Vec2::new(tw as f32, th_ as f32) * s);
                    ui.painter().image(tex.id(), r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    let icon = match f.kind {
                        "audio" => ICON_MUSIC_NOTE,
                        "pdf" => ICON_PICTURE_AS_PDF,
                        "video" => ICON_MOVIE,
                        _ => ICON_IMAGE,
                    };
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(56.0, icon.font_family()), th.text2);
                }
            }
            if matches!(f.kind, "video" | "audio") {
                ui.painter().circle_filled(rect.center(), 28.0, Color32::from_black_alpha(150));
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ICON_PLAY_ARROW.codepoint, egui::FontId::new(32.0, ICON_PLAY_ARROW.font_family()), Color32::WHITE);
            }
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text("Open").clicked() {
                let _ = w::open_path(&f.path);
            }
        };
        let mut info = |ui: &mut egui::Ui| {
            let albums = if albums_of.is_empty() { "None".to_string() } else { albums_of.join(", ") };
            for (k, v) in rows.iter().map(|(k, v)| (*k, v.as_str())).chain([("Albums", albums.as_str())]) {
                ui.horizontal_top(|ui| {
                    ui.allocate_ui_with_layout(Vec2::new(110.0, 18.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                        ui.set_min_width(110.0);
                        ui.label(RichText::new(k).color(th.text2).size(super::TYPE_BODY));
                    });
                    ui.add(egui::Label::new(RichText::new(v).size(super::TYPE_BODY)).wrap());
                });
                ui.add_space(2.0);
            }
            if loading {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(14.0).color(th.text2));
                    ui.label(RichText::new("Reading media info…").color(th.text2).size(super::TYPE_BODY));
                });
            }
            ui.add_space(8.0);
            ui.label(RichText::new("Location").color(th.text2).size(super::TYPE_BODY));
            egui::Frame::new().fill(th.surface_high).inner_margin(Margin::same(10)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.add(egui::Label::new(RichText::new(&full).monospace().size(12.5)).wrap().selectable(true));
            });
            ui.label(RichText::new(format!("Folder: {folder}")).color(th.text2).size(12.0));
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if w::primary_icon(ui, &th, ICON_OPEN_IN_NEW, "Open").clicked() {
                    let _ = w::open_path(&f.path);
                }
                if w::tonal_icon(ui, &th, ICON_FOLDER_OPEN, "Show in folder").clicked() {
                    let _ = w::reveal(&f.path);
                }
                if w::tonal_icon(ui, &th, ICON_CONTENT_COPY, "Copy path").clicked() {
                    w::clipboard_set(&full);
                }
                if w::tonal_icon(ui, &th, ICON_PHOTO_LIBRARY, "Add to album").clicked() {
                    add = Some(f.path.clone());
                }
            });
        };
        // Everything stays inside the window: the info column scrolls when it is taller.
        let body_h = (screen.height() - 150.0).max(240.0);
        if wide {
            ui.horizontal_top(|ui| {
                let pw = (width - 40.0) * 0.55;
                preview(ui, app, Vec2::new(pw, body_h.min(560.0)));
                ui.add_space(20.0);
                // Fixed width: letting it follow the content made wrapped text re-flow every frame (jitter).
                let iw = (width - 40.0 - pw - 20.0).floor();
                ui.allocate_ui_with_layout(Vec2::new(iw, body_h), egui::Layout::top_down(egui::Align::Min), |ui| {
                    ui.set_width(iw);
                    egui::ScrollArea::vertical().id_salt("details_info").max_height(body_h).max_width(iw).auto_shrink([false, true]).show(ui, |ui| {
                        ui.set_width(iw - 12.0);
                        info(ui)
                    });
                });
            });
        } else {
            egui::ScrollArea::vertical().id_salt("details_info").max_height(body_h).auto_shrink([false, true]).show(ui, |ui| {
                ui.set_width(width - 52.0);
                preview(ui, app, Vec2::new(width - 52.0, (body_h * 0.4).clamp(160.0, 300.0)));
                ui.add_space(14.0);
                info(ui);
            });
        }
    });
    if close || r.should_close() || add.is_some() {
        app.details.open = None;
        app.details.info = None;
    }
    add
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_ffmpeg_probe() {
        let s = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':\n  Duration: 00:01:05.43, start: 0.000000, bitrate: 1234 kb/s\n  Stream #0:0[0x1](und): Video: h264 (High) (avc1 / 0x31637661), yuv420p(tv, bt709, progressive), 1920x1080 [SAR 1:1 DAR 16:9], 1100 kb/s, 30 fps, 30 tbr, 15360 tbn (default)\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, stereo, fltp, 128 kb/s (default)\n";
        let r = parse_probe(s);
        let get = |k| r.iter().find(|(n, _)| *n == k).map(|(_, v)| v.as_str());
        assert_eq!(get("Duration"), Some("1:05"));
        assert_eq!(get("Bitrate"), Some("1234 kb/s"));
        assert_eq!(get("Video codec"), Some("H264"));
        assert_eq!(get("Resolution"), Some("1920 × 1080 px (16:9)"));
        assert_eq!(get("Frame rate"), Some("30 fps"));
        assert_eq!(get("Audio codec"), Some("AAC"));
        assert_eq!(get("Sample rate"), Some("44100 Hz"));
        assert_eq!(get("Channels"), Some("stereo"));
        assert_eq!(with_commas(12345678), "12,345,678");
    }
}
