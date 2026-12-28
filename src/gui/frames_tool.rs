//! Video to Photos: the frames of a video as a grid, the picked ones made HD with Real-ESRGAN
//! and saved to the Gallery.

use eframe::egui::{self, Color32, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::{App, Page, Task, widgets as w};
use crate::frames::{self, Frame, VideoInfo};

/// Seconds between frames (0 = every frame) and the label's translation key.
const RATES: [(f64, &str, &str); 5] = [(5.0, "frames-rate-5s", "1 every 5 s"), (1.0, "frames-rate-1", "1 per second"), (0.5, "frames-rate-2", "2 per second"), (0.2, "frames-rate-5", "5 per second"), (0.0, "frames-rate-all", "Every frame")];

/// How far saving is: photo number (0 while the model downloads), and 0..1 within that step.
type Progress = Arc<Mutex<(usize, f32)>>;

struct Saving {
    task: Task<(Vec<PathBuf>, Option<String>)>,
    progress: Progress,
    cancel: Arc<AtomicBool>,
    total: usize,
}

pub struct FramesState {
    video: Option<(PathBuf, VideoInfo)>,
    probing: Option<(PathBuf, Task<Result<VideoInfo, String>>)>,
    rate: usize,
    from: f64,
    to: f64,
    reading: Option<(Task<Result<(), String>>, Arc<AtomicBool>)>,
    found: Arc<Mutex<Vec<Frame>>>,
    picked: BTreeSet<usize>,
    /// Last frame tapped: Shift picks everything from it.
    last: usize,
    scale: u32,
    png: bool,
    saving: Option<Saving>,
    saved: Vec<PathBuf>,
    error: Option<String>,
    /// Frame shown large, and its full-size picture once read.
    view: Option<usize>,
    large: Option<(usize, Task<Option<egui::ColorImage>>, Option<egui::TextureHandle>)>,
}

impl Default for FramesState {
    fn default() -> Self {
        FramesState {
            video: None,
            probing: None,
            rate: 1,
            from: 0.0,
            to: 0.0,
            reading: None,
            found: Default::default(),
            picked: BTreeSet::new(),
            last: 0,
            scale: 2,
            png: false,
            saving: None,
            saved: vec![],
            error: None,
            view: None,
            large: None,
        }
    }
}

fn previews() -> PathBuf {
    crate::store::data_dir().join("cache").join("frames")
}

impl FramesState {
    /// Closes the large view.
    pub fn back(&mut self) -> bool {
        self.large = None;
        self.view.take().is_some()
    }

    fn stop_reading(&mut self) {
        if let Some((_, cancel)) = self.reading.take() {
            cancel.store(true, Ordering::Relaxed);
        }
    }

    /// Forgets the frames on screen, with their previews. The saved photos stay.
    fn clear(&mut self) {
        self.stop_reading();
        self.found = Default::default();
        self.picked.clear();
        self.last = 0;
        self.view = None;
        self.large = None;
    }

    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        self.clear();
        (self.video, self.error) = (None, None);
        self.saved.clear();
        let p = path.clone();
        self.probing = Some((path, Task::spawn(ctx, move || frames::probe(&p).map_err(|e| format!("{e:#}")))));
    }

    fn opened(&mut self, path: PathBuf, info: VideoInfo) {
        (self.from, self.to) = (0.0, info.secs);
        self.rate = if info.secs > 180.0 { 0 } else if info.secs < 12.0 { 3 } else { 1 };
        self.video = Some((path, info));
    }

    /// Roughly how many frames the current choice gives.
    fn expected(&self, info: &VideoInfo) -> usize {
        let every = RATES[self.rate].0;
        let secs = (self.to - self.from).max(0.0);
        (if every > 0.0 { secs / every } else { secs * info.fps }).ceil().max(1.0) as usize
    }

    fn read(&mut self, ctx: &egui::Context) {
        let Some((video, _)) = self.video.clone() else { return };
        self.clear();
        self.error = None;
        let (every, from, to) = (RATES[self.rate].0, self.from, self.to);
        let (found, cancel) = (self.found.clone(), Arc::new(AtomicBool::new(false)));
        let (stop, c) = (cancel.clone(), ctx.clone());
        let task = Task::spawn(ctx, move || {
            // Previews of earlier videos are no longer needed. The folder holds nothing else.
            let _ = std::fs::remove_dir_all(previews());
            let dir = previews().join(crate::util::random_alnum(8));
            frames::list(&video, every, from, to, &dir, &stop, &|f| {
                found.lock().unwrap().push(f);
                c.request_repaint();
            })
            .map_err(|e| format!("{e:#}"))
        });
        self.reading = Some((task, cancel));
    }

    fn toggle(&mut self, i: usize, range: bool) {
        if range {
            self.picked.extend(self.last.min(i)..=self.last.max(i));
        } else if !self.picked.remove(&i) {
            self.picked.insert(i);
        }
        self.last = i;
    }
}

/// Makes the frames at `times` HD one after another and saves them in `dir`. What was finished
/// before an error or a cancel is kept and returned.
fn save_all(video: &Path, times: &[f64], scale: u32, png: bool, dir: &Path, cancel: &AtomicBool, progress: &(dyn Fn(usize, f32) + Sync)) -> (Vec<PathBuf>, Option<String>) {
    let mut out = vec![];
    let one = |i: usize, at: f64| -> anyhow::Result<PathBuf> {
        progress(i + 1, 0.0);
        let img = frames::full(video, at)?;
        let s = crate::upscale::scale_for(img.width(), img.height(), scale);
        let big = image::DynamicImage::ImageRgb8(crate::upscale::upscale(&img, s, cancel, &|f| progress(i + 1, f))?);
        let ext = if png { "png" } else { "jpg" };
        let path = crate::download::target_path(dir, &frames::file_stem(video, at), ext, "rename").ok_or_else(|| anyhow::anyhow!("No free file name in {}.", dir.display()))?;
        let part = path.with_extension("part");
        if png { big.save_with_format(&part, image::ImageFormat::Png)? } else { std::fs::write(&part, crate::pdf::encode_jpeg(&big, 95)?)? }
        std::fs::rename(&part, &path)?;
        Ok(path)
    };
    let ready = crate::upscale::install(&|f| progress(0, f)).and_then(|_| Ok(std::fs::create_dir_all(dir)?));
    if let Err(e) = ready {
        return (out, Some(format!("{e:#}")));
    }
    for (i, at) in times.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match one(i, *at) {
            Ok(p) => out.push(p),
            Err(_) if cancel.load(Ordering::Relaxed) => break,
            Err(e) => return (out, Some(format!("{e:#}"))),
        }
    }
    (out, None)
}

fn save(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.stills;
    let Some((video, _)) = s.video.clone() else { return };
    let times: Vec<f64> = {
        let f = s.found.lock().unwrap();
        s.picked.iter().filter_map(|i| f.get(*i)).map(|f| f.at).collect()
    };
    if times.is_empty() || s.saving.is_some() {
        return;
    }
    s.saved.clear();
    let (scale, png, dir, total) = (s.scale, s.png, app.cfg.download_dir.join("Frames"), times.len());
    let (progress, cancel) = (Progress::default(), Arc::new(AtomicBool::new(false)));
    let (p, stop, c) = (progress.clone(), cancel.clone(), ctx.clone());
    let task = Task::spawn(ctx, move || {
        save_all(&video, &times, scale, png, &dir, &stop, &|i, f| {
            *p.lock().unwrap() = (i, f);
            c.request_repaint();
        })
    });
    s.saving = Some(Saving { task, progress, cancel, total });
}

/// Collects finished work, on every page: saving goes on while you look elsewhere.
pub fn poll(app: &mut App) {
    if let Some(r) = app.stills.probing.as_ref().and_then(|p| p.1.take()) {
        let (path, _) = app.stills.probing.take().unwrap();
        match r {
            Ok(info) => app.stills.opened(path, info),
            Err(e) => app.stills.error = Some(e),
        }
    }
    if let Some(r) = app.stills.reading.as_ref().and_then(|r| r.0.take()) {
        app.stills.reading = None;
        app.stills.error = r.err();
    }
    if let Some((files, error)) = app.stills.saving.as_ref().and_then(|s| s.task.take()) {
        let stopped = app.stills.saving.take().is_some_and(|s| s.cancel.load(Ordering::Relaxed));
        let n = files.len().to_string();
        if !files.is_empty() {
            #[cfg(target_os = "android")]
            crate::android::media_changed(&files.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>());
            app.gallery.refresh();
            app.stills.saved = files;
        }
        match error {
            Some(e) => app.toast(e, true),
            None if stopped => {
                let t = app.t("frames-stopped", "Stopped. ${n} HD photos were saved.").replace("${n}", &n);
                app.toast(t, false);
            }
            None => {
                app.stills.picked.clear();
                let t = app.t("frames-saved", "${n} HD photos saved to the Gallery").replace("${n}", &n);
                app.toast(t, false);
            }
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let exts = crate::files::VIDEO;
    let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| exts.contains(&crate::files::ext_of(p).as_str())));
    let chosen = app.picker.take("frames_video").and_then(|v| v.into_iter().next()).or(dropped);
    // While photos are being saved the video stays, so the picks on screen match the work.
    if let Some(p) = chosen.filter(|_| app.stills.saving.is_none()) {
        app.stills.open(&ctx, p);
    }
    if let Some(e) = &app.stills.error {
        ui.label(RichText::new(e).color(th.error));
        ui.add_space(8.0);
    }
    if app.stills.probing.is_some() {
        w::loader(ui, 20.0, th.text2);
        return;
    }
    let Some((video, info)) = app.stills.video.clone() else {
        w::empty_state(ui, &th, &app.t("frames-choose", "Choose a video"), &app.t("frames-choose-desc", "Its frames show up as photos. Pick the ones you like and save them in HD."));
        if w::primary_icon(ui, &th, ICON_FOLDER_OPEN, &app.t("frames-choose", "Choose a video")).clicked() {
            app.picker.request("frames_video", super::picker::Mode::File, exts);
        }
        return;
    };
    let busy = app.stills.saving.is_some();
    w::card(ui, &th, |ui| {
        ui.set_width(ui.available_width());
        ui.add_enabled_ui(!busy, |ui| options(app, ui, &video, &info));
    });
    ui.add_space(12.0);
    if !app.stills.saved.is_empty() {
        let label = format!("{} ({})", app.t("frames-open", "View HD photos"), app.stills.saved.len());
        if w::tonal_icon(ui, &th, ICON_PHOTO_LIBRARY, &label).clicked() {
            app.lightbox.open(app.stills.saved.iter().cloned().map(super::gallery::entry).collect(), 0, None);
        }
        ui.add_space(12.0);
    }
    grid(app, ui);
}

fn options(app: &mut App, ui: &mut Ui, video: &Path, info: &VideoInfo) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    ui.add(egui::Label::new(RichText::new(video.file_name().and_then(|n| n.to_str()).unwrap_or("")).family(super::medium())).truncate());
    ui.label(RichText::new(format!("{} · {:.0} fps", frames::stamp(info.secs), info.fps)).size(13.0).color(th.text2));
    ui.add_space(6.0);
    ui.label(RichText::new(app.t("frames-rate", "Frames to take")).size(13.0).color(th.text2));
    ui.horizontal_wrapped(|ui| {
        for (i, (_, key, default)) in RATES.iter().enumerate() {
            if w::chip(ui, &th, &app.t(key, default), app.stills.rate == i).clicked() {
                app.stills.rate = i;
            }
        }
    });
    ui.horizontal(|ui| {
        let time = |v: f64, _: std::ops::RangeInclusive<usize>| frames::stamp(v);
        let parse = |s: &str| s.split(':').try_fold(0.0f64, |acc, p| p.trim().parse::<f64>().map(|v| acc * 60.0 + v)).ok();
        let (from, to) = (app.t("frames-from", "From"), app.t("frames-to", "to"));
        let s = &mut app.stills;
        ui.label(from);
        ui.add(egui::DragValue::new(&mut s.from).speed(0.1).range(0.0..=(s.to - 0.1).max(0.0)).custom_formatter(time).custom_parser(parse));
        ui.label(to);
        ui.add(egui::DragValue::new(&mut s.to).speed(0.1).range((s.from + 0.1).min(info.secs)..=info.secs).custom_formatter(time).custom_parser(parse));
    });
    let n = app.stills.expected(info);
    let note = if n > frames::MAX_FRAMES { app.t("frames-limit", "Only the first ${n} frames are taken. Choose a shorter part or fewer frames.").replace("${n}", &frames::MAX_FRAMES.to_string()) } else { app.t("frames-about", "about ${n} frames").replace("${n}", &n.to_string()) };
    ui.label(RichText::new(note).size(13.0).color(th.text2));
    ui.add_space(4.0);
    ui.horizontal_wrapped(|ui| {
        if app.stills.reading.is_some() {
            if w::tonal_icon(ui, &th, ICON_STOP, &app.t("frames-stop", "Stop")).clicked() {
                app.stills.stop_reading();
            }
            let got = app.stills.found.lock().unwrap().len();
            ui.label(RichText::new(format!("{} · {got}", app.t("frames-reading", "Reading frames"))).color(th.text2));
            w::loader(ui, 14.0, th.text2);
        } else {
            if w::primary_icon(ui, &th, ICON_BURST_MODE, &app.t("frames-get", "Get frames")).clicked() {
                app.stills.read(&ctx);
            }
            if w::tonal_icon(ui, &th, ICON_FOLDER_OPEN, &app.t("frames-other", "Other video")).clicked() {
                app.picker.request("frames_video", super::picker::Mode::File, crate::files::VIDEO);
            }
        }
    });
}

/// Every frame as a tile; only the rows on screen are drawn.
fn grid(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let n = app.stills.found.lock().unwrap().len();
    if n == 0 {
        return;
    }
    let busy = app.stills.saving.is_some();
    ui.horizontal(|ui| {
        ui.label(RichText::new(app.t("frames-found", "${n} frames · tap to pick").replace("${n}", &n.to_string())).color(th.text2));
        let all = app.stills.picked.len() == n;
        let label = if all { app.t("frames-none", "Clear selection") } else { app.t("frames-all", "Select all") };
        if !busy && ui.link(label).clicked() {
            app.stills.picked = if all { BTreeSet::new() } else { (0..n).collect() };
        }
    });
    ui.add_space(6.0);
    // Shape of the tiles: the first preview's, kept between tall and wide limits.
    let key = |i: usize| app.stills.found.lock().unwrap().get(i).map(|f| (f.at, format!("full:{}", f.preview.display())));
    let shape = key(0).and_then(|(_, k)| app.thumbs.get(&k)).map_or(1.0, |t| t.resolution()[1] as f32 / t.resolution()[0].max(1) as f32).clamp(0.5, 1.4);
    let gap = 4.0;
    let width = ui.available_width();
    let cols = ((width / if shape > 1.0 { 130.0 } else { 190.0 }) as usize).clamp(2, 7);
    let cell = Vec2::new((width - gap * (cols as f32 - 1.0)) / cols as f32, 0.0);
    let cell = Vec2::new(cell.x, (cell.x * shape).round());
    let step = cell.y + gap;
    let (area, _) = ui.allocate_exact_size(Vec2::new(width, n.div_ceil(cols) as f32 * step), Sense::hover());
    let clip = ui.clip_rect();
    let first = ((clip.top() - area.top()) / step).floor().max(0.0) as usize * cols;
    let end = ((clip.bottom() - area.top()) / step).ceil().max(0.0) as usize * cols;
    for i in first.min(n)..end.min(n) {
        let r = Rect::from_min_size(area.min + Vec2::new((i % cols) as f32 * (cell.x + gap), (i / cols) as f32 * step), cell);
        let Some((at, key)) = app.stills.found.lock().unwrap().get(i).map(|f| (f.at, format!("full:{}", f.preview.display()))) else { continue };
        let on = app.stills.picked.contains(&i);
        let resp = ui.interact(r, ui.scope_id().with(("still", i)), if busy { Sense::hover() } else { Sense::click() });
        ui.painter().rect_filled(r, 0.0, th.surface_high);
        if let Some(t) = app.thumbs.get(&key) {
            super::thumbs::paint_cover(ui, &t, if on { r.shrink(7.0) } else { r }, 0);
        }
        let p = ui.painter();
        if on {
            p.rect_stroke(r, 0.0, egui::Stroke::new(2.0, th.primary), egui::StrokeKind::Inside);
        }
        super::gallery::check(p, &th, r.left_top() + Vec2::splat(18.0), on);
        let g = p.layout_no_wrap(frames::stamp(at), egui::FontId::proportional(12.0), Color32::WHITE);
        let tab = Rect::from_min_max(r.left_bottom() - Vec2::new(0.0, 22.0), r.left_bottom() + Vec2::new(g.size().x + 12.0, 0.0));
        p.rect_filled(tab, 0.0, Color32::from_black_alpha(150));
        p.galley(tab.center() - g.size() / 2.0, g, Color32::WHITE);
        w::a11y(ui, &th, &resp, egui::Role::CheckBox, &frames::stamp(at), Some(on), 0.0);
        // Added after the tile, so it gets the taps in its corner.
        let look = super::feed::round_btn(ui, &format!("look{i}"), r.right_bottom() - Vec2::splat(20.0), ICON_ZOOM_IN, 32.0, true);
        if look.clicked() {
            app.stills.view = Some(i);
        } else if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            app.stills.toggle(i, ui.input(|i| i.modifiers.shift));
        }
    }
}

/// The save bar replaces the phone dock while frames are picked or being saved.
pub fn has_bar(app: &App) -> bool {
    app.page == Page::Tools && app.tools_open_key() == Some("frames") && (app.stills.saving.is_some() || !app.stills.picked.is_empty())
}

pub fn bar(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    if let Some(s) = &app.stills.saving {
        let (i, f) = *s.progress.lock().unwrap();
        let text = if i == 0 { app.t("frames-model", "Downloading Real-ESRGAN (5 MB)") } else { app.t("frames-saving", "Making photo ${i} of ${n} HD").replace("${i}", &i.to_string()).replace("${n}", &s.total.to_string()) };
        let (cancel, whole) = (s.cancel.clone(), if i == 0 { f } else { (i as f32 - 1.0 + f) / s.total as f32 });
        ui.horizontal(|ui| {
            ui.label(RichText::new(text).family(super::medium()));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::tonal(ui, &th, &app.t("frames-stop", "Stop")).clicked() {
                    cancel.store(true, Ordering::Relaxed);
                }
            });
        });
        ui.add(egui::ProgressBar::new(whole).desired_height(4.0).fill(th.primary));
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if w::icon_btn(ui, &th, ICON_CLOSE, &app.t("frames-none", "Clear selection")).clicked() {
            app.stills.picked.clear();
        }
        ui.label(RichText::new(app.t("frames-picked", "${n} picked").replace("${n}", &app.stills.picked.len().to_string())).family(super::medium()));
        for s in [2, 4] {
            if w::chip(ui, &th, &format!("{s}×"), app.stills.scale == s).clicked() {
                app.stills.scale = s;
            }
        }
        for (png, label) in [(false, "JPG"), (true, "PNG")] {
            if w::chip(ui, &th, label, app.stills.png == png).clicked() {
                app.stills.png = png;
            }
        }
        if w::primary_icon(ui, &th, ICON_DOWNLOAD, &app.t("frames-save", "Save in HD")).clicked() {
            let ctx = ui.ctx().clone();
            save(app, &ctx);
        }
    });
}

/// One frame large, to check its sharpness before picking it.
pub fn viewer(app: &mut App, ctx: &egui::Context) {
    let Some(mut i) = app.stills.view else { return };
    let th = app.theme;
    let n = app.stills.found.lock().unwrap().len();
    let Some(frame) = app.stills.found.lock().unwrap().get(i).cloned() else {
        app.stills.view = None;
        return;
    };
    if app.stills.large.as_ref().is_none_or(|l| l.0 != i) {
        if let Some((video, _)) = app.stills.video.clone() {
            let task = Task::spawn(ctx, move || {
                let img = image::DynamicImage::ImageRgb8(frames::full(&video, frame.at).ok()?);
                let img = if img.width().max(img.height()) > 2048 { img.thumbnail(2048, 2048) } else { img }.to_rgba8();
                Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
            });
            app.stills.large = Some((i, task, None));
        }
    }
    if let Some((_, task, tex)) = &mut app.stills.large {
        if let Some(img) = task.take().flatten() {
            *tex = Some(ctx.load_texture("still_large", img, egui::TextureOptions::LINEAR));
        }
    }
    let large = app.stills.large.as_ref().and_then(|l| l.2.clone()).or_else(|| app.thumbs.get(&format!("full:{}", frame.preview.display())));
    let screen = ctx.content_rect().size();
    let mut close = false;
    let r = egui::Modal::new(egui::Id::unique("still_view")).frame(egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(egui::Margin::same(12))).show(ctx, |ui| {
        ui.set_width((screen.x - 48.0).min(1000.0));
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), (screen.y - 190.0).max(160.0)), Sense::hover());
        if let Some(t) = &large {
            super::feed::paint_contained(ui.painter(), t, rect);
        }
        let g = ui.painter().layout_no_wrap(frames::stamp(frame.at), egui::FontId::proportional(13.0), Color32::WHITE);
        let tab = Rect::from_min_size(rect.min, g.size() + Vec2::new(16.0, 10.0));
        ui.painter().rect_filled(tab, 0.0, Color32::from_black_alpha(150));
        ui.painter().galley(tab.center() - g.size() / 2.0, g, Color32::WHITE);
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let key = |k| ui.input(|i| i.key_pressed(k));
            let (left, right) = (key(egui::Key::ArrowLeft), key(egui::Key::ArrowRight));
            if (w::icon_btn(ui, &th, ICON_ARROW_BACK, "Previous").clicked() || left) && i > 0 {
                i -= 1;
            }
            if (w::icon_btn(ui, &th, ICON_ARROW_FORWARD, "Next").clicked() || right) && i + 1 < n {
                i += 1;
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::icon_btn(ui, &th, ICON_CLOSE, "Close").clicked() {
                    close = true;
                }
                if app.stills.saving.is_none() {
                    let on = app.stills.picked.contains(&i);
                    let label = if on { app.t("frames-unpick", "Picked") } else { app.t("frames-pick", "Pick") };
                    if (if on { w::primary_icon(ui, &th, ICON_CHECK, &label) } else { w::tonal(ui, &th, &label) }).clicked() {
                        app.stills.toggle(i, false);
                    }
                }
            });
        });
    });
    app.stills.view = Some(i);
    if close || r.should_close() {
        app.stills.back();
    }
}

/// Screenshot harness: `<video>[|pick|view|save]` reads the frames at once, then picks three,
/// shows one large, or saves the three.
pub fn debug_load(app: &mut App, ctx: &egui::Context, input: &str) {
    let (path, what) = input.split_once('|').unwrap_or((input, ""));
    let path = PathBuf::from(path);
    match frames::probe(&path) {
        Ok(info) => app.stills.opened(path, info),
        Err(e) => return app.stills.error = Some(format!("{e:#}")),
    }
    app.stills.read(ctx);
    if !what.is_empty() {
        app.stills.picked = BTreeSet::from([1, 3, 4]);
    }
    if what == "view" || what == "save" {
        while app.stills.found.lock().unwrap().len() < 5 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
    match what {
        "view" => app.stills.view = Some(3),
        "save" => save(app, ctx),
        _ => {}
    }
}
