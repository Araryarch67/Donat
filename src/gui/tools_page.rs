//! Tools: the utilities as a card grid, each opening its own panel.

use eframe::egui::{self, RichText, Ui, Vec2};
use egui_material_icons::{MaterialIcon, icons::*};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::{App, Task, widgets as w};
use crate::tools::{self, AnimeHit, Resolved, Sniffed, UserCheck};

#[derive(Clone, Copy, PartialEq)]
enum Tool {
    Compressor,
    Extractor,
    Fps,
    Converter,
    Pdf,
    Img2Pdf,
    Pdf2Img,
    Sniffer,
    Resolver,
    Username,
    Anime,
    TikTok,
    WhatsApp,
    RemoveBg,
    RemoveColor,
    Twibbon,
    Frames,
}

const TOOLS: [(Tool, &str, MaterialIcon); 17] = [
    (Tool::RemoveBg, "removebg", ICON_CONTENT_CUT),
    (Tool::RemoveColor, "removecolor", ICON_COLORIZE),
    (Tool::Twibbon, "twibbon", ICON_FILTER_FRAMES),
    (Tool::Sniffer, "sniffer", ICON_TRAVEL_EXPLORE),
    (Tool::Resolver, "sflgl", ICON_LINK),
    (Tool::Username, "username", ICON_ALTERNATE_EMAIL),
    (Tool::TikTok, "tiktok", ICON_PERSON_SEARCH),
    (Tool::WhatsApp, "whatsapp", ICON_CHAT),
    (Tool::Anime, "anime", ICON_IMAGE_SEARCH),
    (Tool::Frames, "frames", ICON_THEATERS),
    (Tool::Compressor, "compressor", ICON_COMPRESS),
    (Tool::Extractor, "extractor", ICON_AUDIO_FILE),
    (Tool::Fps, "fps", ICON_SLOW_MOTION_VIDEO),
    (Tool::Converter, "converter", ICON_TRANSFORM),
    (Tool::Pdf, "pdf", ICON_PICTURE_AS_PDF),
    (Tool::Img2Pdf, "img2pdf", ICON_COLLECTIONS),
    (Tool::Pdf2Img, "pdf2img", ICON_BURST_MODE),
];

enum Out {
    Files(Vec<PathBuf>),
    Sniff(Vec<Sniffed>),
    Link(Resolved),
    Anime(Vec<AnimeHit>),
    Profile(crate::profiles::Profile),
    Done,
}

pub struct ToolsState {
    open: Option<Tool>,
    files: Vec<PathBuf>,
    text: String,
    level: u8,
    mute: bool,
    audio_fmt: String,
    fps: u32,
    img_fmt: String,
    quality: u8,
    scale: f32,
    deep: bool,
    task: Option<Task<Result<Out, String>>>,
    out: Option<Result<Out, String>>,
    users: Arc<Mutex<Vec<UserCheck>>>,
    wa: crate::whatsapp::WhatsApp,
    wa_query: String,
    wa_pick: std::collections::BTreeSet<String>,
}

impl ToolsState {
    /// Back gesture: from a tool back to the tool grid.
    pub fn back(&mut self) -> bool {
        self.open.take().is_some()
    }
}

impl Default for ToolsState {
    fn default() -> Self {
        ToolsState {
            open: None,
            files: vec![],
            text: String::new(),
            level: 2,
            mute: false,
            audio_fmt: "mp3".into(),
            fps: 30,
            img_fmt: "jpg".into(),
            quality: 85,
            scale: 1.0,
            deep: false,
            task: None,
            out: None,
            users: Default::default(),
            wa: Default::default(),
            wa_query: String::new(),
            wa_pick: Default::default(),
        }
    }
}

const VIDEO: &[&str] = crate::files::VIDEO;
const IMAGES: &[&str] = crate::imaging::IMAGE_EXTS;

fn image_kind(tool: Tool) -> Option<super::image_tools::Kind> {
    match tool {
        Tool::RemoveBg => Some(super::image_tools::Kind::RemoveBg),
        Tool::RemoveColor => Some(super::image_tools::Kind::RemoveColor),
        Tool::Twibbon => Some(super::image_tools::Kind::Twibbon),
        _ => None,
    }
}

/// The image editor to show instead of the page, once it has an image.
pub fn editing(app: &App) -> Option<super::image_tools::Kind> {
    app.tools.open.and_then(image_kind).filter(|k| app.image.editing(*k))
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    if let Some(t) = &app.tools.task {
        if let Some(r) = t.take() {
            app.tools.task = None;
            app.tools.out = Some(r);
        }
    }
    let Some(tool) = app.tools.open else {
        // One hairline table: cells share their rules, hover fills the cell.
        let width = ui.available_width();
        let cols = if width > super::BREAKPOINT { 3 } else { 2 };
        let (cw, ch) = (width / cols as f32, 136.0);
        let rows = TOOLS.len().div_ceil(cols);
        let (grid, _) = ui.allocate_exact_size(Vec2::new(width, ch * rows as f32), egui::Sense::hover());
        let line = egui::Stroke::new(1.0, th.outline);
        for (i, (tool, key, icon)) in TOOLS.iter().enumerate() {
            let title = app.tr.t(&format!("tool-{key}-title"), key);
            let desc = app.tr.t(&format!("tool-{key}-desc"), "");
            let cell = egui::Rect::from_min_size(grid.min + Vec2::new((i % cols) as f32 * cw, (i / cols) as f32 * ch), Vec2::new(cw, ch));
            let resp = ui.interact(cell, ui.scope_id().with(("tool", i)), egui::Sense::click());
            let ht = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
            let p = ui.painter();
            if ht > 0.0 {
                p.rect_filled(cell, 0.0, th.surface_high.gamma_multiply(ht));
            }
            let ic = icon.outlined();
            p.text(cell.min + Vec2::new(18.0, 18.0), egui::Align2::LEFT_TOP, ic.codepoint, egui::FontId::new(24.0, ic.font_family()), th.text2.lerp_to_gamma(th.text, 0.5 + 0.5 * ht));
            p.text(
                egui::pos2(cell.right() - 16.0 + ht * 2.0, cell.top() + 20.0 - ht * 2.0),
                egui::Align2::RIGHT_TOP,
                ICON_ARROW_OUTWARD.codepoint,
                egui::FontId::new(18.0, ICON_ARROW_OUTWARD.font_family()),
                th.text.gamma_multiply(ht),
            );
            let wrap = cw - 36.0;
            let tg = p.layout(title.clone(), egui::FontId::new(15.0, super::medium()), th.text, wrap);
            // At most two lines of description, so the title never climbs into the icon.
            let mut job = egui::text::LayoutJob::simple(desc.clone(), egui::FontId::proportional(12.5), th.text2, wrap);
            job.wrap.max_rows = 2;
            let dg = ui.fonts_mut(|f| f.layout_job(job));
            let dy = cell.bottom() - 16.0 - dg.size().y;
            p.with_clip_rect(cell.shrink(1.0)).galley(egui::pos2(cell.left() + 18.0, dy), dg, th.text2);
            p.galley(egui::pos2(cell.left() + 18.0, dy - 4.0 - tg.size().y), tg, th.text);
            w::a11y(ui, &th, &resp, egui::Role::Button, &title, None, 0.0);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                app.tools.open = Some(*tool);
                app.tools.files.clear();
                app.tools.text.clear();
                app.tools.out = None;
            }
        }
        ui.painter().rect_stroke(grid, 0.0, line, egui::StrokeKind::Inside);
        for c in 1..cols {
            ui.painter().vline(grid.left() + c as f32 * cw, grid.y_range(), line);
        }
        for r in 1..rows {
            ui.painter().hline(grid.x_range(), grid.top() + r as f32 * ch, line);
        }
        return;
    };
    let key = TOOLS.iter().find(|t| t.0 == tool).map(|t| t.1).unwrap_or("");
    // Below desktop width the page header already carries Back and the tool's name.
    if super::form(ui.ctx()) == super::Form::Desktop {
        ui.horizontal(|ui| {
            if w::icon_btn(ui, &th, ICON_ARROW_BACK, "Back").clicked() && app.tools.task.is_none() {
                app.tools.open = None;
            }
            ui.label(RichText::new(app.tr.t(&format!("tool-{key}-title"), key)).size(super::TYPE_HEADING).family(super::medium()));
        });
    }
    // The image editors explain themselves; on phones the image needs that room.
    let editor = image_kind(tool).is_some();
    if !(editor && super::form(ui.ctx()) == super::Form::Phone) {
        ui.label(RichText::new(app.tr.t(&format!("tool-{key}-desc"), "")).color(th.text2));
        ui.add_space(8.0);
    }
    let ctx = ui.ctx().clone();
    if tool == Tool::WhatsApp {
        whatsapp(app, ui, &ctx);
        return;
    }
    if tool == Tool::Frames {
        super::frames_tool::show(app, ui);
        return;
    }
    let image_kind = image_kind(tool);
    if let Some(k) = image_kind {
        super::image_tools::show(app, ui, k);
        return;
    }
    let busy = app.tools.task.is_some();
    w::card(ui, &th, |ui| {
        ui.add_enabled_ui(!busy, |ui| panel(app, ui, tool, &ctx));
    });
    if busy {
        ui.add_space(8.0);
        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(4.0).fill(th.primary));
        if tool == Tool::Username {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
    ui.add_space(10.0);
    results(app, ui, tool);
}

fn file_picker(app: &mut App, ui: &mut Ui, exts: &[&str], multi: bool) {
    let th = app.theme;
    ui.horizontal(|ui| {
        let label = if multi { "Choose files" } else { "Choose file" };
        if w::tonal_icon(ui, &th, ICON_FOLDER_OPEN, label).clicked() {
            let mode = if multi { super::picker::Mode::Files } else { super::picker::Mode::File };
            app.picker.request("tool_files", mode, exts);
        }
        if let Some(got) = app.picker.take("tool_files") {
            if multi {
                app.tools.files.extend(got);
            } else {
                app.tools.files = got;
            }
            app.tools.out = None;
        }
        if !app.tools.files.is_empty() && ui.link("Clear").clicked() {
            app.tools.files.clear();
        }
    });
    // Drag & drop onto the window.
    let dropped: Vec<PathBuf> = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).filter(|p| !p.as_os_str().is_empty()).collect());
    let dropped: Vec<PathBuf> = dropped.into_iter().filter(|p| exts.contains(&crate::files::ext_of(p).as_str())).collect();
    if !dropped.is_empty() {
        if multi {
            app.tools.files.extend(dropped);
        } else {
            app.tools.files = vec![dropped[0].clone()];
        }
    }
    for f in &app.tools.files {
        ui.label(RichText::new(f.file_name().and_then(|n| n.to_str()).unwrap_or("")).size(super::TYPE_BODY).color(th.text2));
    }
    if app.tools.files.is_empty() {
        ui.label(RichText::new("…or drop a file onto the window").size(12.0).color(th.text2));
    }
}

fn level_chips(app: &mut App, ui: &mut Ui, labels: [&str; 3]) {
    let th = app.theme;
    ui.horizontal(|ui| {
        for (i, l) in labels.iter().enumerate() {
            if w::chip(ui, &th, l, app.tools.level == i as u8 + 1).clicked() {
                app.tools.level = i as u8 + 1;
            }
        }
    });
}

fn run(app: &mut App, ctx: &egui::Context, f: impl FnOnce() -> anyhow::Result<Out> + Send + 'static) {
    app.tools.out = None;
    let lib = app.cfg.download_dir.clone();
    app.tools.task = Some(Task::spawn(ctx, move || {
        f().map(|o| match o {
            Out::Files(v) => Out::Files(v.into_iter().map(|p| crate::files::into_library(p, &lib)).collect()),
            o => o,
        })
        .map_err(|e| format!("{e:#}"))
    }));
}

fn panel(app: &mut App, ui: &mut Ui, tool: Tool, ctx: &egui::Context) {
    let th = app.theme;
    let first = app.tools.files.first().cloned();
    let s = &app.tools;
    let has_file = first.is_some();
    match tool {
        Tool::WhatsApp | Tool::RemoveBg | Tool::RemoveColor | Tool::Twibbon | Tool::Frames => {} // own pages
        Tool::Compressor => {
            file_picker(app, ui, VIDEO, false);
            level_chips(app, ui, ["Light", "Balanced", "Strong"]);
            ui.horizontal(|ui| {
                ui.label("Remove audio");
                w::switch(ui, &th, &mut app.tools.mute, "Remove audio");
            });
            let (lv, mute) = (app.tools.level, app.tools.mute);
            if has_file && w::primary(ui, &th, "Compress").clicked() {
                run(app, ctx, move || tools::compress_video(&first.unwrap(), lv, mute).map(|p| Out::Files(vec![p])));
            }
        }
        Tool::Extractor => {
            file_picker(app, ui, VIDEO, false);
            ui.horizontal(|ui| {
                for f in ["mp3", "m4a", "wav", "flac"] {
                    if w::chip(ui, &th, f, app.tools.audio_fmt == f).clicked() {
                        app.tools.audio_fmt = f.into();
                    }
                }
            });
            let fmt = app.tools.audio_fmt.clone();
            if has_file && w::primary(ui, &th, "Extract").clicked() {
                run(app, ctx, move || tools::extract_audio(&first.unwrap(), &fmt).map(|p| Out::Files(vec![p])));
            }
        }
        Tool::Fps => {
            file_picker(app, ui, VIDEO, false);
            ui.horizontal(|ui| {
                for f in [15, 24, 30, 60] {
                    if w::chip(ui, &th, &f.to_string(), app.tools.fps == f).clicked() {
                        app.tools.fps = f;
                    }
                }
                ui.add(egui::DragValue::new(&mut app.tools.fps).range(1..=240).suffix(" fps"));
            });
            let fps = app.tools.fps;
            if has_file && w::primary(ui, &th, "Convert").clicked() {
                run(app, ctx, move || tools::change_fps(&first.unwrap(), fps).map(|p| Out::Files(vec![p])));
            }
        }
        Tool::Converter => {
            file_picker(app, ui, IMAGES, true);
            ui.horizontal(|ui| {
                for f in ["jpg", "png", "webp", "bmp"] {
                    if w::chip(ui, &th, f, app.tools.img_fmt == f).clicked() {
                        app.tools.img_fmt = f.into();
                    }
                }
            });
            if app.tools.img_fmt == "jpg" {
                ui.add(egui::Slider::new(&mut app.tools.quality, 10..=100).text("Quality"));
            } else if app.tools.img_fmt == "webp" {
                ui.label(RichText::new("WebP is saved lossless.").size(12.0).color(th.text2));
            }
            ui.add(egui::Slider::new(&mut app.tools.scale, 0.1..=3.0).text("Scale"));
            let (files, fmt, q, sc) = (app.tools.files.clone(), app.tools.img_fmt.clone(), app.tools.quality, app.tools.scale);
            if has_file && w::primary(ui, &th, "Convert").clicked() {
                run(app, ctx, move || files.iter().map(|f| tools::convert_image(f, &fmt, q, sc)).collect::<anyhow::Result<Vec<_>>>().map(Out::Files));
            }
        }
        Tool::Pdf => {
            file_picker(app, ui, &["pdf"], false);
            level_chips(app, ui, ["Light", "Balanced", "Strong"]);
            ui.label(RichText::new("Pages are re-rendered as images (text stops being selectable).").size(12.0).color(th.text2));
            let lv = app.tools.level;
            if has_file && w::primary(ui, &th, "Compress").clicked() {
                run(app, ctx, move || tools::compress_pdf(&first.unwrap(), lv).map(|p| Out::Files(vec![p])));
            }
        }
        Tool::Img2Pdf => {
            file_picker(app, ui, IMAGES, true);
            let files = app.tools.files.clone();
            if has_file && w::primary(ui, &th, &format!("Create PDF ({} pages)", files.len())).clicked() {
                run(app, ctx, move || tools::images_to_pdf(&files, None).map(|p| Out::Files(vec![p])));
            }
        }
        Tool::Pdf2Img => {
            file_picker(app, ui, &["pdf"], false);
            ui.horizontal(|ui| {
                for f in ["jpg", "png"] {
                    if w::chip(ui, &th, f, app.tools.img_fmt == f).clicked() {
                        app.tools.img_fmt = f.into();
                    }
                }
            });
            ui.add(egui::Slider::new(&mut app.tools.scale, 0.5..=4.0).text("Scale"));
            let (fmt, sc) = (app.tools.img_fmt.clone(), app.tools.scale);
            if has_file && w::primary(ui, &th, "Convert").clicked() {
                run(app, ctx, move || tools::pdf_to_images(&first.unwrap(), sc, &fmt).map(Out::Files));
            }
        }
        Tool::Sniffer | Tool::Resolver | Tool::Username | Tool::Anime | Tool::TikTok => {
            let _ = s;
            let hint = match tool {
                Tool::Sniffer => "https://example.com/page-with-video",
                Tool::Resolver => "Short or gateway link",
                Tool::Username => "username",
                Tool::Anime => "Image URL (or choose a file)",
                _ => "@username or profile link",
            };
            let r = w::input(ui, &th, &mut app.tools.text, hint);
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if tool == Tool::Anime {
                file_picker(app, ui, IMAGES, false);
            }
            if tool == Tool::Sniffer && cfg!(not(any(target_os = "android", target_os = "ios"))) {
                ui.horizontal(|ui| {
                    ui.label("Deep scan (loads the page in a headless browser)");
                    w::switch(ui, &th, &mut app.tools.deep, "Deep scan");
                });
            }
            let text = app.tools.text.trim().to_string();
            let file = app.tools.files.first().cloned();
            let go = (w::primary(ui, &th, "Go").clicked() || enter) && (!text.is_empty() || (tool == Tool::Anime && file.is_some()));
            if go {
                let deep = app.tools.deep;
                match tool {
                    Tool::Sniffer => run(app, ctx, move || tools::sniff(&text, deep).map(Out::Sniff)),
                    Tool::Resolver => run(app, ctx, move || tools::resolve_link(&text).map(Out::Link)),
                    Tool::Anime => run(app, ctx, move || {
                        let input = file.map(|f| f.to_string_lossy().to_string()).unwrap_or(text);
                        tools::anime_search(&input).map(Out::Anime)
                    }),
                    Tool::TikTok => run(app, ctx, move || tools::tiktok_lookup(&text).map(Out::Profile)),
                    _ => {
                        let users = app.tools.users.clone();
                        users.lock().unwrap().clear();
                        run(app, ctx, move || {
                            tools::check_username(&text, &|r| users.lock().unwrap().push(r));
                            Ok(Out::Done)
                        });
                    }
                }
            }
        }
    }
}

fn results(app: &mut App, ui: &mut Ui, tool: Tool) {
    let th = app.theme;
    if tool == Tool::Username {
        let mut list = app.tools.users.lock().unwrap().clone();
        list.sort_by_key(|u| (u.category == "Domain", u.taken != Some(false), u.site.clone()));
        if !list.is_empty() {
            let free = list.iter().filter(|u| u.taken == Some(false)).count();
            ui.label(RichText::new(format!("{free} available · {} taken · {} checked", list.iter().filter(|u| u.taken == Some(true)).count(), list.len())).color(th.text2));
        }
        for u in list {
            ui.horizontal(|ui| {
                let (icon, col, txt) = match u.taken {
                    Some(false) => (ICON_CHECK_CIRCLE, th.success, "Available"),
                    Some(true) => (ICON_CANCEL, th.error, "Taken"),
                    None => (ICON_HELP, th.text2, "Unknown"),
                };
                ui.label(icon.rich_text().color(col));
                ui.label(RichText::new(&u.site).family(super::medium()));
                ui.label(RichText::new(&u.category).size(12.0).color(th.text2));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.link(RichText::new(txt).color(col)).on_hover_text(&u.url).clicked() {
                        let _ = open::that(&u.url);
                    }
                });
            });
        }
        return;
    }
    let Some(out) = &app.tools.out else { return };
    let mut to_home = None;
    match out {
        Err(e) => {
            ui.label(RichText::new(e).color(th.error));
        }
        Ok(Out::Done) => {}
        Ok(Out::Files(files)) => {
            w::card(ui, &th, |ui| {
                ui.label(RichText::new(format!("Done · {} file(s)", files.len())).family(super::medium()).color(th.success));
                for f in files.iter().take(50) {
                    ui.horizontal(|ui| {
                        let size = std::fs::metadata(f).map(|m| m.len()).unwrap_or(0);
                        ui.label(format!("{} · {}", f.file_name().and_then(|n| n.to_str()).unwrap_or(""), crate::util::human_bytes(size)));
                        if w::small_icon_btn(ui, &th, ICON_FOLDER_OPEN, "Show in folder", th.text2).clicked() {
                            let _ = w::reveal(f);
                        }
                        if w::small_icon_btn(ui, &th, ICON_OPEN_IN_NEW, "Open", th.primary).clicked() {
                            let _ = w::open_path(f);
                        }
                    });
                }
                if let (Some(src), Some(out)) = (app.tools.files.first(), files.first()) {
                    let (a, b) = (std::fs::metadata(src).map(|m| m.len()).unwrap_or(0), std::fs::metadata(out).map(|m| m.len()).unwrap_or(0));
                    if a > 0 && b > 0 && files.len() == 1 {
                        ui.label(RichText::new(format!("{} → {} ({:+.0}%)", crate::util::human_bytes(a), crate::util::human_bytes(b), (b as f64 / a as f64 - 1.0) * 100.0)).color(th.text2));
                    }
                }
            });
        }
        Ok(Out::Sniff(list)) => {
            if list.is_empty() {
                ui.label(RichText::new("No media found. Try Deep scan.").color(th.text2));
            }
            for s in list {
                ui.horizontal(|ui| {
                    w::badge(ui, &s.kind, th.primary_container, th.on_primary_container);
                    ui.label(RichText::new(crate::util::truncate_title(&s.url, 70)).size(12.0)).on_hover_text(&s.url);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::small_icon_btn(ui, &th, ICON_CONTENT_COPY, "Copy", th.text2).clicked() {
                            w::clipboard_set(&s.url);
                        }
                        if w::small_icon_btn(ui, &th, ICON_DOWNLOAD, "Download", th.primary).clicked() {
                            to_home = Some(s.url.clone());
                        }
                    });
                });
            }
        }
        Ok(Out::Link(r)) => {
            w::card(ui, &th, |ui| {
                ui.label(RichText::new("Destination").size(12.0).color(th.text2));
                ui.label(RichText::new(&r.url).family(super::medium()));
                ui.horizontal(|ui| {
                    if w::tonal(ui, &th, "Copy").clicked() {
                        w::clipboard_set(&r.url);
                    }
                    if w::tonal(ui, &th, "Open").clicked() {
                        let _ = open::that(&r.url);
                    }
                    if crate::platform::detect(&r.url).is_some() && w::primary(ui, &th, "Download").clicked() {
                        to_home = Some(r.url.clone());
                    }
                });
                if r.hops.len() > 1 {
                    ui.label(RichText::new(format!("{} hops", r.hops.len() - 1)).size(12.0).color(th.text2));
                    for h in &r.hops {
                        ui.label(RichText::new(crate::util::truncate_title(h, 90)).size(12.0).color(th.text2));
                    }
                }
            });
        }
        Ok(Out::Anime(hits)) => {
            if hits.is_empty() {
                ui.label(RichText::new("No confident match (≥70% similarity). Try a full, uncropped frame without subtitles or borders.").color(th.text2));
            }
            for h in hits {
                w::card(ui, &th, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(120.0, 68.0), egui::Sense::hover());
                        match app.thumbs.get(&h.image) {
                            Some(t) => super::thumbs::paint_cover(ui, &t, r, 0),
                            None => {
                                ui.painter().rect_filled(r, 0.0, th.surface_high);
                            }
                        }
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&h.title).family(super::medium()));
                            if !h.native.is_empty() {
                                ui.label(RichText::new(&h.native).size(12.0).color(th.text2));
                            }
                            let ep = h.episode.as_deref().map(|e| format!("Episode {e} · ")).unwrap_or_default();
                            ui.label(RichText::new(format!("{ep}{} · {:.1}% match{}", h.at, h.similarity * 100.0, if h.adult { " · 18+" } else { "" })).size(12.0).color(th.text2));
                            if !h.video.is_empty() && ui.link("Play scene").clicked() {
                                let _ = open::that(&h.video);
                            }
                        });
                    });
                });
                ui.add_space(6.0);
            }
        }
        Ok(Out::Profile(p)) => {
            w::card(ui, &th, |ui| {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(64.0), egui::Sense::hover());
                    if let Some(t) = p.avatar.as_deref().and_then(|a| app.thumbs.get(a)) {
                        super::thumbs::paint_cover(ui, &t, r, 0);
                    }
                    ui.vertical(|ui| {
                        ui.label(RichText::new(&p.display_name).family(super::medium()).size(super::TYPE_HEADING));
                        ui.label(RichText::new(format!("@{}", p.username.trim_start_matches('@'))).color(th.text2));
                        if let Some(f) = p.followers {
                            ui.label(format!("{} followers", crate::profiles::fmt_count(f)));
                        }
                    });
                });
                if !p.bio.is_empty() {
                    ui.label(&p.bio);
                }
                ui.horizontal(|ui| {
                    if let Some(a) = &p.avatar {
                        if w::tonal(ui, &th, "Open HD avatar").clicked() {
                            let _ = open::that(a);
                        }
                    }
                    if w::primary(ui, &th, "Browse posts").clicked() {
                        app.feed.platform = crate::platform::Platform::TikTok;
                        app.feed.input = p.username.clone();
                        app.page = super::Page::Profiles;
                    }
                });
            });
        }
    }
    if let Some(u) = to_home {
        app.home.input = u;
        app.page = super::Page::Home;
    }
}

/// WhatsApp: connect with a QR code, then save profile photos and statuses.
fn whatsapp(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    use crate::whatsapp::Phase;
    let th = app.theme;
    let st = app.tools.wa.state.lock().unwrap().clone();
    let out = app.cfg.download_dir.join("WhatsApp");
    // Android: statuses you viewed are already on the phone, no login needed.
    // shortcut: rescans the folder every frame; cache it if the status folder gets large.
    let phone = cfg!(any(target_os = "android", target_os = "ios"));
    #[cfg(target_os = "android")]
    if !crate::android::has_storage_access() {
        w::section(ui, &th, "Status on this phone");
        w::empty_state(ui, &th, "Allow access to WhatsApp's folder", "Android keeps statuses in WhatsApp's media folder. Turn on \"Allow access to manage all files\" for Donat, then come back.");
        if w::primary_icon(ui, &th, ICON_FOLDER_OPEN, "Allow access").clicked() {
            crate::android::request_storage_access();
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1)); // notice the grant on return
        return;
    }
    let local = crate::whatsapp::status_files();
    let folders = crate::whatsapp::status_folders();
    if phone && folders.is_empty() {
        w::section(ui, &th, "Status on this phone");
        w::empty_state(ui, &th, "No WhatsApp status folder", "Install WhatsApp or WhatsApp Business and view a few statuses; they show up here.");
        return;
    }
    if !folders.is_empty() {
        w::section(ui, &th, "Status on this phone");
        if local.is_empty() {
            ui.label(RichText::new("Open a few statuses in WhatsApp first; they appear here.").color(th.text2));
        } else {
            ui.label(RichText::new(format!("{} statuses you have viewed", local.len())).color(th.text2));
            ui.add_space(8.0);
            let mut open_at = None;
            ui.horizontal_wrapped(|ui| {
                for (i, f) in local.iter().take(60).enumerate() {
                    let (r, resp) = ui.allocate_exact_size(Vec2::splat(88.0), egui::Sense::click());
                    match app.thumbs.get(&f.to_string_lossy()) {
                        Some(t) => super::thumbs::paint_cover(ui, &t, r, 0),
                        None => {
                            ui.painter().rect_filled(r, 0.0, th.surface_high);
                        }
                    }
                    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        open_at = Some(i);
                    }
                }
            });
            if let Some(i) = open_at {
                let items = local.iter().take(60).cloned().map(super::gallery::entry).collect();
                app.lightbox.open(items, i, Some(out.join("Status")));
            }
            ui.add_space(10.0);
            if w::primary_icon(ui, &th, ICON_DOWNLOAD, "Save all").clicked() {
                match crate::whatsapp::save_status_files(&local, &out.join("Status")) {
                    Ok(n) => app.toast(format!("{n} new statuses saved"), false),
                    Err(e) => app.toast(e.to_string(), true),
                }
            }
        }
        if phone {
            return;
        }
    }
    let start = |app: &mut App| {
        let c = ctx.clone();
        app.tools.wa.start(out.clone(), Arc::new(move || c.request_repaint()));
    };
    match st.phase {
        Phase::Off | Phase::Failed => {
            w::empty_state(ui, &th, "Connect your WhatsApp", "Donat opens WhatsApp Web in the background. Scan the code with your phone once; the login stays on this computer.");
            if let Some(e) = &st.error {
                ui.label(RichText::new(e).color(th.error));
                ui.add_space(10.0);
            }
            if w::primary(ui, &th, "Connect").clicked() {
                start(app);
            }
            return;
        }
        Phase::Installing | Phase::Starting => {
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                w::loader(ui, 16.0, th.text2);
                ui.label(RichText::new(&st.status).color(th.text2));
            });
            return;
        }
        Phase::Qr => {
            ui.add_space(8.0);
            ui.label(RichText::new("Scan to link Donat").size(24.0).family(super::display()));
            ui.label(RichText::new("On your phone: WhatsApp → Settings → Linked devices → Link a device.").color(th.text2));
            ui.add_space(16.0);
            // Dark modules on white with a quiet zone, whatever the theme, so phones can read it.
            let n = st.qr.len().max(1) as f32;
            let side = 264.0_f32.min(ui.available_width());
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(side), egui::Sense::hover());
            ui.painter().rect_filled(rect, 0.0, egui::Color32::WHITE);
            let cell = (side - 32.0) / n;
            for (y, row) in st.qr.iter().enumerate() {
                for (x, on) in row.iter().enumerate() {
                    if *on {
                        let min = rect.min + Vec2::new(16.0 + x as f32 * cell, 16.0 + y as f32 * cell);
                        ui.painter().rect_filled(egui::Rect::from_min_size(min, Vec2::splat(cell + 0.5)), 0.0, egui::Color32::BLACK);
                    }
                }
            }
            return;
        }
        Phase::Ready => {}
    }

    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Connected as {}", if st.me.is_empty() { "you" } else { &st.me })).color(th.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::small_icon_btn(ui, &th, ICON_LOGOUT, "Log out of WhatsApp on this computer", th.text2).clicked() {
                app.tools.wa.send(serde_json::json!({"c": "logout"}));
            }
            if w::small_icon_btn(ui, &th, ICON_FOLDER_OPEN, "Open WhatsApp folder", th.text2).clicked() {
                let _ = std::fs::create_dir_all(&out);
                let _ = w::open_path(&out);
            }
        });
    });

    w::section(ui, &th, "Profile photo");
    w::input(ui, &th, &mut app.tools.wa_query, "Phone numbers or contact names, comma separated");
    ui.add_space(8.0);
    let q = app.tools.wa_query.trim().to_string();
    if ui.add_enabled_ui(!st.busy && !q.is_empty(), |ui| w::primary_icon(ui, &th, ICON_DOWNLOAD, "Save photos")).inner.clicked() {
        app.tools.wa.send(serde_json::json!({"c": "pfp", "q": q}));
    }

    w::section(ui, &th, "Status");
    match &st.stories {
        None => {
            if ui.add_enabled_ui(!st.busy, |ui| w::tonal_icon(ui, &th, ICON_REFRESH, "Load statuses")).inner.clicked() {
                app.tools.wa.send(serde_json::json!({"c": "stories"}));
            }
        }
        Some(list) if list.is_empty() => {
            ui.label(RichText::new("No statuses from your contacts right now.").color(th.text2));
        }
        Some(list) => {
            for s in list {
                ui.horizontal(|ui| {
                    let mut on = app.tools.wa_pick.contains(&s.id);
                    if ui.checkbox(&mut on, "").changed() {
                        if on {
                            app.tools.wa_pick.insert(s.id.clone());
                        } else {
                            app.tools.wa_pick.remove(&s.id);
                        }
                    }
                    ui.label(RichText::new(&s.name).family(super::medium()));
                    let when = chrono::DateTime::from_timestamp(s.last, 0).map(|d| d.with_timezone(&chrono::Local).format("%H:%M").to_string()).unwrap_or_default();
                    ui.label(RichText::new(format!("{} media · {when}", s.media)).size(12.5).color(th.text2));
                });
            }
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.add_enabled_ui(!st.busy, |ui| {
                    let n = app.tools.wa_pick.len();
                    if n > 0 && w::primary_icon(ui, &th, ICON_DOWNLOAD, &format!("Save {n} selected")).clicked() {
                        app.tools.wa.send(serde_json::json!({"c": "story_dl", "ids": app.tools.wa_pick.iter().collect::<Vec<_>>()}));
                    }
                    if w::tonal(ui, &th, "Save all").clicked() {
                        app.tools.wa.send(serde_json::json!({"c": "story_dl", "ids": []}));
                    }
                    if w::small_icon_btn(ui, &th, ICON_REFRESH, "Reload", th.text2).clicked() {
                        app.tools.wa.send(serde_json::json!({"c": "stories"}));
                    }
                });
            });
        }
    }

    if st.busy {
        ui.add_space(10.0);
        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(2.0).fill(th.text));
    }
    if let Some(d) = &st.done {
        ui.add_space(10.0);
        ui.label(RichText::new(d).color(th.text));
    }
    if let Some(e) = &st.error {
        ui.label(RichText::new(e).color(th.error));
    }
    for n in st.notes.iter().rev().take(5) {
        ui.label(RichText::new(n).size(12.5).color(th.text2));
    }
    // Latest saved files as a strip of thumbnails; click opens.
    if !st.saved.is_empty() {
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            for (path, label) in st.saved.iter().rev().take(12) {
                let (r, resp) = ui.allocate_exact_size(Vec2::splat(72.0), egui::Sense::click());
                match app.thumbs.get(&path.to_string_lossy()) {
                    Some(t) => super::thumbs::paint_cover(ui, &t, r, 0),
                    None => {
                        ui.painter().rect_filled(r, 0.0, th.surface_high);
                    }
                }
                if resp.on_hover_text(label).clicked() {
                    let _ = w::open_path(path);
                }
            }
        });
    }
}

/// Opens a tool by its key (debug screenshots).
pub fn open_by_key(app: &mut App, key: &str) {
    app.tools.open = TOOLS.iter().find(|t| t.1 == key).map(|t| t.0);
}

impl App {
    pub fn tools_open_key(&self) -> Option<&'static str> {
        TOOLS.iter().find(|t| Some(t.0) == self.tools.open).map(|t| t.1)
    }
}
