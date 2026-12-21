//! Image tools: Remove background (AI), Remove colour (chroma key) and Twibbon.
//! Each starts automatically; brushes (Erase / Restore) fix what the automatic pass got wrong.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use image::{GrayImage, RgbaImage};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::{App, Task, Theme, widgets as w};
use crate::imaging::{self as im, MODELS, Model};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    RemoveBg,
    RemoveColor,
    Twibbon,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Move,
    Pick,
    Erase,
    Restore,
}

/// An image with an automatic alpha mask and a brush layer on top (0 auto, 1 erased, 2 restored).
#[derive(Default)]
struct Layer {
    img: Option<RgbaImage>,
    base: Option<GrayImage>,
    ov: Vec<u8>,
    undo: Vec<Vec<u8>>,
    tex: Option<egui::TextureHandle>,
    dirty: bool,
    last: Option<(f32, f32)>,
}

impl Layer {
    fn set(&mut self, img: RgbaImage) {
        *self = Layer { ov: vec![0; (img.width() * img.height()) as usize], img: Some(img), dirty: true, ..Default::default() };
    }
    fn set_base(&mut self, base: GrayImage) {
        self.base = Some(base);
        self.dirty = true;
    }
    fn size(&self) -> Option<(u32, u32)> {
        self.img.as_ref().map(|i| i.dimensions())
    }
    fn mask(&self) -> Option<GrayImage> {
        let img = self.img.as_ref()?;
        let base = self.base.clone().unwrap_or_else(|| GrayImage::from_fn(img.width(), img.height(), |x, y| image::Luma([img.get_pixel(x, y).0[3]])));
        Some(im::apply_overrides(&base, &self.ov, img))
    }
    fn result(&self) -> Option<RgbaImage> {
        Some(im::with_mask(self.img.as_ref()?, &self.mask()?))
    }
    fn texture(&mut self, ctx: &egui::Context, name: &str) -> Option<egui::TextureId> {
        if self.dirty {
            self.dirty = false;
            if let Some(r) = self.result() {
                let ci = egui::ColorImage::from_rgba_unmultiplied([r.width() as usize, r.height() as usize], r.as_raw());
                match &mut self.tex {
                    Some(t) => t.set(ci, egui::TextureOptions::LINEAR),
                    None => self.tex = Some(ctx.load_texture(name, ci, egui::TextureOptions::LINEAR)),
                }
            }
        }
        self.tex.as_ref().map(|t| t.id())
    }
    /// Brush stroke at image position `p`; the first point of a drag saves an undo step.
    fn stroke(&mut self, p: (f32, f32), radius: f32, value: u8, start: bool) {
        let Some((w, h)) = self.size() else { return };
        if start {
            self.undo.push(self.ov.clone());
            if self.undo.len() > 30 {
                self.undo.remove(0);
            }
            self.last = None;
        }
        let a = self.last.unwrap_or(p);
        im::brush(&mut self.ov, w, h, a, p, radius, value);
        self.last = Some(p);
        self.dirty = true;
    }
    fn undo(&mut self) {
        if let Some(prev) = self.undo.pop() {
            self.ov = prev;
            self.dirty = true;
        }
    }
}

type BgJob = Task<Result<GrayImage, String>>;

pub struct ImageState {
    kind: Option<Kind>,
    src: Option<PathBuf>,
    layer: Layer,
    mode: Mode,
    brush: f32,
    color: [u8; 3],
    tol: f32,
    soft: f32,
    model: Model,
    job: Option<BgJob>,
    progress: Arc<Mutex<(f32, String)>>,
    error: Option<String>,
    // Twibbon photo, placed in template pixels.
    photo: Option<RgbaImage>,
    photo_tex: Option<egui::TextureHandle>,
    offset: (f32, f32),
    scale: f32,
}

impl Default for ImageState {
    fn default() -> Self {
        ImageState {
            kind: None,
            src: None,
            layer: Layer::default(),
            mode: Mode::Erase,
            brush: 24.0,
            color: [0, 255, 0],
            tol: 12.0,
            soft: 6.0,
            model: Model::IsNet,
            job: None,
            progress: Default::default(),
            error: None,
            photo: None,
            photo_tex: None,
            offset: (0.0, 0.0),
            scale: 1.0,
        }
    }
}

const IMAGES: &[&str] = crate::imaging::IMAGE_EXTS;

fn pick_image(ui: &Ui) -> Option<PathBuf> {
    let dropped = ui.ctx().input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| IMAGES.contains(&crate::files::ext_of(p).as_str())));
    dropped
}

pub fn show(app: &mut App, ui: &mut Ui, kind: Kind) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    if app.image.kind != Some(kind) {
        app.image = ImageState { kind: Some(kind), model: app.image.model, brush: app.image.brush, ..Default::default() };
        app.image.mode = if kind == Kind::Twibbon { Mode::Move } else { Mode::Erase };
    }
    // Finished AI job: its mask becomes the automatic layer.
    if let Some(r) = app.image.job.as_ref().and_then(|j| j.take()) {
        app.image.job = None;
        match r {
            Ok(mask) => {
                app.image.layer.set_base(mask);
                app.image.error = None;
            }
            Err(e) => app.image.error = Some(e),
        }
    }

    // Source picker (button or drop onto the window).
    let label = match kind {
        Kind::Twibbon => "Choose template",
        _ => "Choose image",
    };
    let mut chosen = pick_image(ui);
    ui.horizontal(|ui| {
        if w::tonal_icon(ui, &th, ICON_FOLDER_OPEN, label).clicked() {
            app.picker.request("image_source", super::picker::Mode::File, IMAGES);
        }
        if let Some(src) = &app.image.src {
            ui.label(RichText::new(src.file_name().and_then(|n| n.to_str()).unwrap_or("")).size(12.5).color(th.text2));
        } else if !cfg!(any(target_os = "android", target_os = "ios")) {
            ui.label(RichText::new("or drop it here").size(12.5).color(th.text2));
        }
    });
    if let Some(p) = app.picker.take("image_source").and_then(|v| v.into_iter().next()) {
        chosen = Some(p);
    }
    if let Some(p) = chosen {
        if kind == Kind::Twibbon && app.image.layer.img.is_some() && app.image.photo.is_none() {
            // Second drop on a twibbon is the photo.
            load_photo(app, &p);
        } else {
            load_source(app, &ctx, &p, kind);
        }
    }
    if let Some(e) = &app.image.error {
        ui.add_space(6.0);
        ui.label(RichText::new(e).color(th.error));
    }
    if app.image.layer.img.is_none() {
        let (t, d) = match kind {
            Kind::RemoveBg => ("Cut out the subject.", "Runs on this computer. The model downloads once, the first time you use it."),
            Kind::RemoveColor => ("Key out a colour.", "Green screens, white backdrops, flat backgrounds. The colour is picked for you."),
            Kind::Twibbon => ("Put a photo in a frame.", "Choose a twibbon template. Its photo area is found automatically; then add your photo."),
        };
        w::empty_state(ui, &th, t, d);
        return;
    }
    ui.add_space(10.0);
    match kind {
        Kind::RemoveBg => bg_controls(app, ui, &ctx),
        Kind::RemoveColor => key_controls(app, ui),
        Kind::Twibbon => twibbon_controls(app, ui),
    }
    ui.add_space(10.0);
    canvas(app, ui, &ctx, kind);
    ui.add_space(12.0);
    let busy = app.image.job.is_some();
    ui.horizontal(|ui| {
        ui.add_enabled_ui(!busy, |ui| {
            if w::primary_icon(ui, &th, ICON_DOWNLOAD, "Save PNG").clicked() {
                save(app);
            }
        });
        if w::small_icon_btn(ui, &th, ICON_UNDO, "Undo brush (Ctrl+Z)", th.text2).clicked() {
            app.image.layer.undo();
        }
        if w::small_icon_btn(ui, &th, ICON_RESTART_ALT, "Clear brush edits", th.text2).clicked() {
            let n = app.image.layer.ov.len();
            app.image.layer.undo.push(std::mem::replace(&mut app.image.layer.ov, vec![0; n]));
            app.image.layer.dirty = true;
        }
    });
    if ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Z)) {
        app.image.layer.undo();
    }
}

fn load_source(app: &mut App, ctx: &egui::Context, p: &std::path::Path, kind: Kind) {
    let img = match im::load(p) {
        Ok(i) => i,
        Err(e) => {
            app.image.error = Some(e.to_string());
            return;
        }
    };
    app.image.src = Some(p.to_path_buf());
    app.image.error = None;
    app.image.photo = None;
    app.image.photo_tex = None;
    match kind {
        Kind::RemoveColor => {
            app.image.color = im::auto_border_color(&img);
            let base = im::key_mask(&img, app.image.color, app.image.tol, app.image.soft);
            app.image.layer.set(img);
            app.image.layer.set_base(base);
        }
        Kind::Twibbon => {
            // Templates that already have a transparent window keep it; otherwise key the hole colour.
            if !im::has_transparency(&img) {
                app.image.color = im::auto_hole_color(&img);
                let base = im::key_mask(&img, app.image.color, app.image.tol, app.image.soft);
                app.image.layer.set(img);
                app.image.layer.set_base(base);
            } else {
                app.image.layer.set(img);
            }
        }
        Kind::RemoveBg => {
            app.image.layer.set(img);
            run_model(app, ctx);
        }
    }
}

fn load_photo(app: &mut App, p: &std::path::Path) {
    match im::load(p) {
        Ok(photo) => {
            let (tw, th) = app.image.layer.size().unwrap_or((1, 1));
            let hole = app.image.layer.mask().and_then(|m| im::hole_box(&m)).unwrap_or((0, 0, tw, th));
            (app.image.offset, app.image.scale) = im::fit_cover(photo.dimensions(), hole);
            app.image.photo = Some(photo);
            app.image.photo_tex = None;
            app.image.mode = Mode::Move;
        }
        Err(e) => app.image.error = Some(e.to_string()),
    }
}

fn rekey(app: &mut App) {
    if let Some(img) = &app.image.layer.img {
        let base = im::key_mask(img, app.image.color, app.image.tol, app.image.soft);
        app.image.layer.set_base(base);
    }
}

fn run_model(app: &mut App, ctx: &egui::Context) {
    let Some(img) = app.image.layer.img.clone() else { return };
    let m = app.image.model;
    let prog = app.image.progress.clone();
    *prog.lock().unwrap() = (0.0, if m.installed() { format!("Running {}…", m.name()) } else { format!("Downloading {} ({} MB, once)…", m.name(), m.size_mb()) });
    let c = ctx.clone();
    app.image.job = Some(Task::spawn(ctx, move || {
        let p2 = prog.clone();
        im::download_model(m, &|f| {
            p2.lock().unwrap().0 = f;
            c.request_repaint();
        })
        .map_err(|e| e.to_string())?;
        *prog.lock().unwrap() = (1.0, format!("Running {}…", m.name()));
        c.request_repaint();
        im::segment(m, &img).map_err(|e| format!("{}: {e}", m.name()))
    }));
}

fn mode_bar(app: &mut App, ui: &mut Ui, modes: &[(Mode, &str)]) {
    let th = app.theme;
    ui.horizontal(|ui| {
        let labels: Vec<String> = modes.iter().map(|m| m.1.to_string()).collect();
        let cur = modes.iter().position(|m| m.0 == app.image.mode).unwrap_or(0);
        if let Some(i) = w::segmented(ui, &th, &labels, cur, false) {
            app.image.mode = modes[i].0;
        }
        if matches!(app.image.mode, Mode::Erase | Mode::Restore) {
            ui.add_space(12.0);
            ui.label(RichText::new("Size").size(12.5).color(th.text2));
            ui.add(egui::Slider::new(&mut app.image.brush, 4.0..=160.0).show_value(false));
        }
    });
}

fn bg_controls(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    let th = app.theme;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for m in MODELS {
            let label = if m.installed() { m.name().to_string() } else { format!("{}  ·  {} MB", m.name(), m.size_mb()) };
            if w::chip(ui, &th, &label, app.image.model == m).on_hover_text(m.about()).clicked() && app.image.job.is_none() && app.image.model != m {
                app.image.model = m;
                run_model(app, ctx);
            }
        }
    });
    ui.label(RichText::new(app.image.model.about()).size(12.5).color(th.text2));
    if app.image.job.is_some() {
        let (f, msg) = app.image.progress.lock().unwrap().clone();
        ui.add_space(6.0);
        ui.label(RichText::new(msg).size(12.5).color(th.text2));
        let bar = egui::ProgressBar::new(f).desired_height(2.0).fill(th.text);
        ui.add(if f >= 1.0 { bar.animate(true) } else { bar });
    }
    ui.add_space(8.0);
    mode_bar(app, ui, &[(Mode::Erase, "Erase"), (Mode::Restore, "Restore")]);
}

fn key_controls(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let mut changed = false;
    ui.horizontal(|ui| {
        let [r, g, b] = app.image.color;
        ui.label(RichText::new("Colour").size(12.5).color(th.text2));
        let mut c = Color32::from_rgb(r, g, b);
        if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque).changed() {
            app.image.color = [c.r(), c.g(), c.b()];
            changed = true;
        }
        if w::small_icon_btn(ui, &th, ICON_AUTO_FIX_HIGH, "Detect colour again", th.text2).clicked() {
            if let Some(img) = &app.image.layer.img {
                app.image.color = if app.image.kind == Some(Kind::Twibbon) { im::auto_hole_color(img) } else { im::auto_border_color(img) };
                changed = true;
            }
        }
    });
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new("Tolerance").size(12.5).color(th.text2));
        changed |= ui.add(egui::Slider::new(&mut app.image.tol, 0.0..=60.0).show_value(false)).changed();
        ui.add_space(12.0);
        ui.label(RichText::new("Softness").size(12.5).color(th.text2));
        changed |= ui.add(egui::Slider::new(&mut app.image.soft, 0.0..=30.0).show_value(false)).changed();
    });
    if changed {
        rekey(app);
    }
    ui.add_space(8.0);
    mode_bar(app, ui, &[(Mode::Pick, "Pick colour"), (Mode::Erase, "Erase"), (Mode::Restore, "Restore")]);
}

fn twibbon_controls(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    ui.horizontal(|ui| {
        let label = if app.image.photo.is_some() { "Change photo" } else { "Add photo" };
        if w::primary_icon(ui, &th, ICON_ADD_PHOTO_ALTERNATE, label).clicked() {
            app.picker.request("twibbon_photo", super::picker::Mode::File, IMAGES);
        }
        if let Some(p) = app.picker.take("twibbon_photo").and_then(|v| v.into_iter().next()) {
            load_photo(app, &p);
        }
        if app.image.photo.is_some() {
            ui.add_space(12.0);
            ui.label(RichText::new("Zoom").size(12.5).color(th.text2));
            ui.add(egui::Slider::new(&mut app.image.scale, 0.05..=8.0).logarithmic(true).show_value(false));
            if w::small_icon_btn(ui, &th, ICON_FIT_SCREEN, "Fit photo to the frame", th.text2).clicked() {
                if let (Some(photo), Some((tw, tht))) = (&app.image.photo, app.image.layer.size()) {
                    let hole = app.image.layer.mask().and_then(|m| im::hole_box(&m)).unwrap_or((0, 0, tw, tht));
                    (app.image.offset, app.image.scale) = im::fit_cover(photo.dimensions(), hole);
                }
            }
        }
    });
    ui.add_space(8.0);
    egui::CollapsingHeader::new(RichText::new("Frame colour and brushes").size(13.0).color(th.text2)).id_salt("twb_adv").show(ui, |ui| key_controls(app, ui));
    if !matches!(app.image.mode, Mode::Move) {
        ui.add_space(4.0);
        if ui.link("Back to moving the photo").clicked() {
            app.image.mode = Mode::Move;
        }
    }
}

/// Checkerboard under transparent pixels, theme-toned.
fn checker(ui: &Ui, th: &Theme, r: Rect) {
    let p = ui.painter().with_clip_rect(r);
    p.rect_filled(r, 0.0, th.surface);
    let s = 12.0;
    let (nx, ny) = ((r.width() / s).ceil() as i32, (r.height() / s).ceil() as i32);
    for y in 0..ny {
        for x in 0..nx {
            if (x + y) % 2 == 0 {
                p.rect_filled(Rect::from_min_size(r.min + Vec2::new(x as f32 * s, y as f32 * s), Vec2::splat(s)), 0.0, th.surface_high);
            }
        }
    }
}

fn canvas(app: &mut App, ui: &mut Ui, ctx: &egui::Context, kind: Kind) {
    let th = app.theme;
    let Some((iw, ih)) = app.image.layer.size() else { return };
    let max_h = (ctx.content_rect().height() * 0.62).max(280.0);
    let disp = (ui.available_width() / iw as f32).min(max_h / ih as f32);
    let size = Vec2::new(iw as f32 * disp, ih as f32 * disp);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click_and_drag());
    let to_img = |p: Pos2| ((p.x - rect.left()) / disp, (p.y - rect.top()) / disp);
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));

    if kind == Kind::Twibbon {
        ui.painter().rect_filled(rect, 0.0, Color32::WHITE);
        if let Some(photo) = &app.image.photo {
            let tex = app.image.photo_tex.get_or_insert_with(|| ctx.load_texture("twb_photo", egui::ColorImage::from_rgba_unmultiplied([photo.width() as usize, photo.height() as usize], photo.as_raw()), egui::TextureOptions::LINEAR));
            let pr = Rect::from_min_size(rect.min + Vec2::new(app.image.offset.0, app.image.offset.1) * disp, Vec2::new(photo.width() as f32, photo.height() as f32) * app.image.scale * disp);
            ui.painter().with_clip_rect(rect).image(tex.id(), pr, uv, Color32::WHITE);
        }
    } else {
        checker(ui, &th, rect);
    }
    if let Some(id) = app.image.layer.texture(ctx, "edit_layer") {
        ui.painter().image(id, rect, uv, Color32::WHITE);
    }
    ui.painter().rect_stroke(rect, 0.0, egui::Stroke::new(1.0, th.outline), egui::StrokeKind::Outside);

    // Interaction by mode.
    let mode = app.image.mode;
    match mode {
        Mode::Move if kind == Kind::Twibbon && app.image.photo.is_some() => {
            let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
            if resp.dragged() {
                let d = resp.drag_delta() / disp;
                app.image.offset.0 += d.x;
                app.image.offset.1 += d.y;
            }
            // Wheel zooms around the pointer, keeping that spot of the photo under it.
            if let Some(pp) = resp.hover_pos() {
                let wheel = ui.input(|i| i.smooth_scroll_delta.y);
                if wheel != 0.0 {
                    let f = (wheel * 0.002).exp();
                    let (px, py) = to_img(pp);
                    app.image.offset = (px - (px - app.image.offset.0) * f, py - (py - app.image.offset.1) * f);
                    app.image.scale *= f;
                }
            }
        }
        Mode::Pick => {
            let resp = resp.on_hover_cursor(egui::CursorIcon::Crosshair);
            if let (true, Some(pp)) = (resp.clicked(), resp.interact_pointer_pos()) {
                let (x, y) = to_img(pp);
                if let Some(img) = &app.image.layer.img {
                    let p = img.get_pixel((x as u32).min(iw - 1), (y as u32).min(ih - 1)).0;
                    app.image.color = [p[0], p[1], p[2]];
                    rekey(app);
                }
            }
        }
        Mode::Erase | Mode::Restore => {
            let value = if mode == Mode::Erase { 1 } else { 2 };
            let radius = app.image.brush / 2.0 / disp;
            if let Some(hp) = resp.hover_pos() {
                ui.painter().circle_stroke(hp, app.image.brush / 2.0, egui::Stroke::new(1.5, if mode == Mode::Erase { th.error } else { th.success }));
            }
            let resp = resp.on_hover_cursor(egui::CursorIcon::None);
            if let Some(pp) = resp.interact_pointer_pos() {
                if resp.drag_started() || resp.clicked() {
                    app.image.layer.stroke(to_img(pp), radius, value, true);
                } else if resp.dragged() {
                    app.image.layer.stroke(to_img(pp), radius, value, false);
                }
            }
        }
        Mode::Move => {}
    }
}

fn save(app: &mut App) {
    let out_dir = app.cfg.download_dir.join("Edited");
    let stem = app.image.src.as_ref().and_then(|p| p.file_stem()).and_then(|s| s.to_str()).unwrap_or("image").to_string();
    let (img, suffix) = match app.image.kind {
        Some(Kind::Twibbon) => {
            let (Some(t), Some(photo)) = (app.image.layer.result(), app.image.photo.as_ref()) else {
                app.toast("Add a photo first", true);
                return;
            };
            (im::compose(&t, photo, app.image.offset, app.image.scale), "twibbon")
        }
        Some(Kind::RemoveColor) => (app.image.layer.result().unwrap_or_default(), "keyed"),
        _ => (app.image.layer.result().unwrap_or_default(), "nobg"),
    };
    let path = out_dir.join(format!("{stem}_{suffix}.png"));
    let r = std::fs::create_dir_all(&out_dir).map_err(|e| e.to_string()).and_then(|_| img.save(&path).map_err(|e| e.to_string()));
    match r {
        Ok(()) => {
            app.toast(format!("Saved {}", path.display()), false);
            let _ = w::reveal(&path);
        }
        Err(e) => app.toast(format!("Could not save: {e}"), true),
    }
}

/// Debug screenshots: `input` is "<source>[|<photo>]" for the tool opened by the harness.
pub fn debug_load(app: &mut App, ctx: &egui::Context, input: &str) {
    let kind = match app.tools_open_key() {
        Some("removebg") => Kind::RemoveBg,
        Some("twibbon") => Kind::Twibbon,
        _ => Kind::RemoveColor,
    };
    app.image = ImageState { kind: Some(kind), mode: if kind == Kind::Twibbon { Mode::Move } else { Mode::Erase }, ..Default::default() };
    let mut parts = input.split('|');
    if let Some(src) = parts.next() {
        load_source(app, ctx, std::path::Path::new(src), kind);
    }
    if let Some(photo) = parts.next() {
        load_photo(app, std::path::Path::new(photo));
    }
}
