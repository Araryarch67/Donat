//! Photo editor behind three tools: Remove background (AI), Remove colour (chroma key) and Twibbon.
//! Each starts automatically; brushes (Erase / Restore) fix what the automatic pass got wrong.
//! With an image open it takes the whole window: top bar, canvas, settings of the active tool,
//! and a tool bar. Wide windows put the tools on the left and the settings on the right.

use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Ui, UiBuilder, Vec2};
use egui_material_icons::{MaterialIcon, icons::*};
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
    /// Place the photo in the frame (Twibbon).
    Photo,
    /// Choose the AI model (Remove background).
    Model,
    /// Choose the colour to remove, by swatch or by touching the image.
    Pick,
    Erase,
    Restore,
}

/// An image with an automatic alpha mask and a brush layer on top (0 auto, 1 erased, 2 restored).
#[derive(Default)]
struct Layer {
    img: Option<RgbaImage>,
    base: Option<GrayImage>,
    ov: Arc<Vec<u8>>,
    tex: Option<egui::TextureHandle>,
    /// The untouched image, shown while a colour is being picked or compared.
    orig: Option<egui::TextureHandle>,
    dirty: bool,
    /// Area painted since the last frame (x0, y0, x1, y1): only that part is uploaded again.
    painted: Option<[u32; 4]>,
    last: Option<(f32, f32)>,
}

impl Layer {
    fn set(&mut self, img: RgbaImage) {
        *self = Layer { ov: Arc::new(vec![0; (img.width() * img.height()) as usize]), img: Some(img), dirty: true, ..Default::default() };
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
    /// Edited pixels of one area, ready to upload.
    fn pixels(&self, [x0, y0, x1, y1]: [u32; 4]) -> Option<egui::ColorImage> {
        let img = self.img.as_ref()?;
        let mut out = Vec::with_capacity(((x1 - x0) * (y1 - y0) * 4) as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                let mut p = img.get_pixel(x, y).0;
                match self.ov[(y * img.width() + x) as usize] {
                    1 => p[3] = 0,
                    2 => {}
                    _ => p[3] = self.base.as_ref().map_or(p[3], |b| b.get_pixel(x, y).0[0]),
                }
                out.extend_from_slice(&p);
            }
        }
        Some(egui::ColorImage::from_rgba_unmultiplied([(x1 - x0) as usize, (y1 - y0) as usize], &out))
    }
    fn texture(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        let (iw, ih) = self.size()?;
        let part = self.painted.take();
        let opt = egui::TextureOptions::LINEAR;
        if std::mem::take(&mut self.dirty) || self.tex.is_none() {
            let ci = self.pixels([0, 0, iw, ih])?;
            match &mut self.tex {
                Some(t) => t.set(ci, opt),
                None => self.tex = Some(ctx.load_texture("edit_layer", ci, opt)),
            }
        } else if let Some(r) = part {
            let ci = self.pixels(r)?;
            if let Some(t) = &mut self.tex {
                t.set_partial([r[0] as usize, r[1] as usize], ci, opt);
            }
        }
        self.tex.as_ref().map(|t| t.id())
    }
    fn original(&mut self, ctx: &egui::Context) -> Option<egui::TextureId> {
        if self.orig.is_none() {
            self.orig = Some(upload(ctx, "edit_original", self.img.as_ref()?));
        }
        self.orig.as_ref().map(|t| t.id())
    }
    /// Brush stroke to image position `p`; `start` begins a new line.
    fn stroke(&mut self, p: (f32, f32), radius: f32, value: u8, start: bool) {
        let Some((w, h)) = self.size() else { return };
        let a = if start { p } else { self.last.unwrap_or(p) };
        im::brush(Arc::make_mut(&mut self.ov).as_mut_slice(), w, h, a, p, radius, value);
        self.last = Some(p);
        let lo = |v: f32, max: u32| (v - radius - 1.0).clamp(0.0, max as f32 - 1.0) as u32;
        let hi = |v: f32, max: u32| (v + radius + 2.0).clamp(1.0, max as f32) as u32;
        let r = [lo(a.0.min(p.0), w), lo(a.1.min(p.1), h), hi(a.0.max(p.0), w), hi(a.1.max(p.1), h)];
        let o = self.painted.unwrap_or(r);
        self.painted = Some([r[0].min(o[0]), r[1].min(o[1]), r[2].max(o[2]), r[3].max(o[3])]);
    }
}

fn upload(ctx: &egui::Context, name: &str, i: &RgbaImage) -> egui::TextureHandle {
    ctx.load_texture(name, egui::ColorImage::from_rgba_unmultiplied([i.width() as usize, i.height() as usize], i.as_raw()), egui::TextureOptions::LINEAR)
}

/// Everything undo brings back. Images are shared, so a step costs memory only when they change.
#[derive(Clone)]
struct Snap {
    ov: Arc<Vec<u8>>,
    photo: Option<Arc<RgbaImage>>,
    color: Option<[u8; 3]>,
    tol: f32,
    soft: f32,
    offset: (f32, f32),
    scale: f32,
}

impl Snap {
    fn same_photo(&self, o: &Snap) -> bool {
        match (&self.photo, &o.photo) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (a, b) => a.is_none() && b.is_none(),
        }
    }
    fn same_key(&self, o: &Snap) -> bool {
        (self.color, self.tol, self.soft) == (o.color, o.tol, o.soft)
    }
    fn same(&self, o: &Snap) -> bool {
        Arc::ptr_eq(&self.ov, &o.ov) && self.same_photo(o) && self.same_key(o) && (self.offset, self.scale) == (o.offset, o.scale)
    }
}

type BgJob = Task<Result<GrayImage, String>>;

pub struct ImageState {
    kind: Option<Kind>,
    src: Option<PathBuf>,
    layer: Layer,
    mode: Mode,
    brush: f32,
    /// Colour being removed; None keeps the image as it is.
    color: Option<[u8; 3]>,
    /// Main colours of the image, offered as swatches.
    palette: Vec<[u8; 3]>,
    tol: f32,
    soft: f32,
    model: Model,
    job: Option<BgJob>,
    progress: Arc<Mutex<(f32, String)>>,
    error: Option<String>,
    // Twibbon photo, placed in template pixels.
    photo: Option<Arc<RgbaImage>>,
    photo_tex: Option<egui::TextureHandle>,
    offset: (f32, f32),
    scale: f32,
    /// Window of the template (x, y, w, h) that the photo fills; None until needed again.
    hole: Option<(u32, u32, u32, u32)>,
    // Canvas zoom (1 = whole image) and pan.
    zoom: f32,
    pan: Vec2,
    /// The size slider is being dragged: preview the brush on the canvas.
    sizing: bool,
    /// State after the last finished gesture, and the steps around it.
    settled: Option<Snap>,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
}

impl Default for ImageState {
    fn default() -> Self {
        ImageState {
            kind: None,
            src: None,
            layer: Layer::default(),
            mode: Mode::Photo,
            brush: 36.0,
            color: None,
            palette: Vec::new(),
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
            hole: None,
            zoom: 1.0,
            pan: Vec2::ZERO,
            sizing: false,
            settled: None,
            undo: Vec::new(),
            redo: Vec::new(),
        }
    }
}

impl ImageState {
    /// An image is open for this tool, so the editor takes the window.
    pub fn editing(&self, kind: Kind) -> bool {
        self.kind == Some(kind) && self.layer.img.is_some()
    }
    fn snap(&self) -> Snap {
        Snap { ov: self.layer.ov.clone(), photo: self.photo.clone(), color: self.color, tol: self.tol, soft: self.soft, offset: self.offset, scale: self.scale }
    }
    /// Called once a gesture is over: whatever it changed becomes one undo step.
    fn settle(&mut self) {
        let now = self.snap();
        match &self.settled {
            Some(before) if before.same(&now) => return,
            Some(before) => {
                self.undo.push(before.clone());
                self.redo.clear();
                if self.undo.len() > 30 {
                    self.undo.remove(0);
                }
            }
            None => {}
        }
        self.settled = Some(now);
    }
    fn step(&mut self, back: bool) {
        let Some(to) = (if back { self.undo.pop() } else { self.redo.pop() }) else { return };
        let from = self.snap();
        self.layer.ov = to.ov.clone();
        self.layer.dirty = true;
        if !from.same_photo(&to) {
            self.photo = to.photo.clone();
            self.photo_tex = None;
        }
        (self.offset, self.scale) = (to.offset, to.scale);
        if !from.same_key(&to) {
            (self.color, self.tol, self.soft) = (to.color, to.tol, to.soft);
            self.rekey();
        }
        if back { self.redo.push(from) } else { self.undo.push(from) }
        self.settled = Some(to);
    }
    /// Applies the chosen colour, strength and softness.
    fn rekey(&mut self) {
        // Remove background keeps its AI mask; it has no colour key.
        if self.kind == Some(Kind::RemoveBg) {
            return;
        }
        self.layer.base = match (&self.layer.img, self.color) {
            (Some(img), Some(c)) => Some(im::key_mask(img, c, self.tol, self.soft)),
            _ => None,
        };
        self.layer.dirty = true;
        self.hole = None;
    }
    /// Selects `c` and makes sure it is among the swatches.
    fn offer_color(&mut self, c: [u8; 3]) {
        self.color = Some(c);
        self.palette.retain(|p| !im::similar(*p, c));
        self.palette.insert(0, c);
        self.palette.truncate(6);
    }
    fn hole(&mut self) -> (u32, u32, u32, u32) {
        let (w, h) = self.layer.size().unwrap_or((1, 1));
        let layer = &self.layer;
        *self.hole.get_or_insert_with(|| layer.mask().and_then(|m| im::hole_box(&m)).unwrap_or((0, 0, w, h)))
    }
    fn hole_center(&mut self) -> (f32, f32) {
        let (x, y, w, h) = self.hole();
        (x as f32 + w as f32 / 2.0, y as f32 + h as f32 / 2.0)
    }
    /// Centres the photo so it covers the template's window.
    fn fit_photo(&mut self) {
        let hole = self.hole();
        if let Some(photo) = &self.photo {
            (self.offset, self.scale) = im::fit_cover(photo.dimensions(), hole);
        }
    }
    fn set_photo(&mut self, photo: RgbaImage) {
        self.photo = Some(Arc::new(photo));
        self.photo_tex = None;
    }
    /// Zooms the photo by `f`, keeping template position `at` still.
    fn zoom_photo(&mut self, f: f32, at: (f32, f32)) {
        let next = (self.scale * f).clamp(0.05, 8.0);
        let f = next / self.scale;
        self.offset = (at.0 - (at.0 - self.offset.0) * f, at.1 - (at.1 - self.offset.1) * f);
        self.scale = next;
    }
    /// The photo's centre stays inside the frame's window, so it cannot be dragged out of sight.
    fn keep_in_frame(&mut self) {
        let (x, y, w, h) = self.hole();
        let Some(photo) = &self.photo else { return };
        let half = (photo.width() as f32 * self.scale / 2.0, photo.height() as f32 * self.scale / 2.0);
        self.offset.0 = self.offset.0.clamp(x as f32 - half.0, (x + w) as f32 - half.0);
        self.offset.1 = self.offset.1.clamp(y as f32 - half.1, (y + h) as f32 - half.1);
    }
    fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
        if mode == Mode::Photo {
            // Pinching moves the photo here, so the canvas itself goes back to showing everything.
            (self.zoom, self.pan) = (1.0, Vec2::ZERO);
        }
    }
}

const IMAGES: &[&str] = crate::imaging::IMAGE_EXTS;
const TOUCH: bool = cfg!(any(target_os = "android", target_os = "ios"));

fn first_mode(kind: Kind) -> Mode {
    match kind {
        Kind::Twibbon => Mode::Photo,
        Kind::RemoveColor => Mode::Pick,
        Kind::RemoveBg => Mode::Model,
    }
}

fn pick(app: &mut App, key: &'static str) {
    app.picker.request(key, super::picker::Mode::File, IMAGES);
}

/// Tool page before an image is open.
pub fn show(app: &mut App, ui: &mut Ui, kind: Kind) {
    let th = app.theme;
    receive(app, ui, kind);
    if app.image.editing(kind) {
        ui.ctx().request_repaint(); // the editor takes over on the next frame
        return;
    }
    if let Some(e) = &app.image.error {
        ui.label(RichText::new(e).color(th.error));
        ui.add_space(6.0);
    }
    start_panel(app, ui, kind);
}

/// Collects what arrived since the last frame: picked or dropped files and the finished AI mask.
fn receive(app: &mut App, ui: &Ui, kind: Kind) {
    let ctx = ui.ctx().clone();
    if app.image.kind != Some(kind) {
        app.image = ImageState { kind: Some(kind), model: app.image.model, brush: app.image.brush, mode: first_mode(kind), ..Default::default() };
    }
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
    let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| IMAGES.contains(&crate::files::ext_of(p).as_str())));
    if let Some(p) = dropped {
        // On a twibbon that still needs its photo, a dropped image is the photo.
        if kind == Kind::Twibbon && app.image.editing(kind) && app.image.photo.is_none() {
            load_photo(app, &p);
        } else {
            load_source(app, &ctx, &p, kind);
        }
    }
    if let Some(p) = app.picker.take("image_source").and_then(|v| v.into_iter().next()) {
        load_source(app, &ctx, &p, kind);
    }
    if let Some(p) = app.picker.take("twibbon_photo").and_then(|v| v.into_iter().next()) {
        load_photo(app, &p);
    }
    if app.image.editing(kind) {
        if let Some(e) = app.image.error.take() {
            app.toast(e, true);
        }
    }
}

/// Before an image is loaded: one large target that opens the picker.
fn start_panel(app: &mut App, ui: &mut Ui, kind: Kind) {
    let th = app.theme;
    let (icon, title, desc) = match kind {
        Kind::RemoveBg => (ICON_ADD_PHOTO_ALTERNATE, "Choose an image", "The AI model runs on this device. It downloads once, the first time you use it."),
        Kind::RemoveColor => (ICON_ADD_PHOTO_ALTERNATE, "Choose an image", "Its background colour is found for you. Touch the image to pick another."),
        Kind::Twibbon => (ICON_FILTER_FRAMES, "Choose a twibbon template", "Its photo area is found for you. Your photo comes next."),
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().min(560.0), 300.0), Sense::click());
    let p = ui.painter();
    p.rect_filled(rect, 0.0, if resp.hovered() { th.surface_high } else { th.surface });
    p.rect_stroke(rect, 0.0, egui::Stroke::new(1.0, if resp.has_focus() { th.text } else { th.outline }), egui::StrokeKind::Inside);
    let ic = icon.outlined();
    p.text(rect.center() - Vec2::new(0.0, 56.0), egui::Align2::CENTER_CENTER, ic.codepoint, egui::FontId::new(44.0, ic.font_family()), th.text);
    let tg = p.layout(title.into(), egui::FontId::new(19.0, super::medium()), th.text, rect.width() - 40.0);
    p.galley(egui::pos2(rect.center().x - tg.size().x / 2.0, rect.center().y - 6.0), tg, th.text);
    let desc = if TOUCH { desc.to_string() } else { format!("{desc} You can also drop a file here.") };
    let mut job = egui::text::LayoutJob::simple(desc, egui::FontId::proportional(14.0), th.text2, (rect.width() - 48.0).min(360.0));
    job.halign = egui::Align::Center;
    let dg = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(egui::pos2(rect.center().x, rect.center().y + 28.0), dg, th.text2);
    w::a11y(ui, &th, &resp, egui::Role::Button, title, None, 0.0);
    if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
        pick(app, "image_source");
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
    let st = &mut app.image;
    st.src = Some(p.to_path_buf());
    st.error = None;
    st.color = None;
    st.palette = im::palette(&img, 6);
    st.set_mode(first_mode(kind));
    (st.zoom, st.pan) = (1.0, Vec2::ZERO);
    (st.settled, st.undo, st.redo) = (None, Vec::new(), Vec::new());
    match kind {
        Kind::RemoveColor => st.offer_color(im::auto_border_color(&img)),
        // Templates that already have a transparent window keep it; otherwise key the hole colour.
        Kind::Twibbon if !im::has_transparency(&img) => st.offer_color(im::auto_hole_color(&img)),
        _ => {}
    }
    st.layer.set(img);
    st.rekey();
    match kind {
        Kind::RemoveBg => run_model(app, ctx),
        // A photo already in place moves into the new template.
        Kind::Twibbon => st.fit_photo(),
        Kind::RemoveColor => {}
    }
}

fn load_photo(app: &mut App, p: &std::path::Path) {
    match im::load(p) {
        Ok(photo) => {
            app.image.set_photo(photo);
            app.image.set_mode(Mode::Photo);
            app.image.fit_photo();
        }
        Err(e) => app.image.error = Some(e.to_string()),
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

const BAR: f32 = 56.0;
const TOOLS_H: f32 = 68.0;
const OPTIONS_H: f32 = 152.0;

/// The full-window editor.
pub fn editor(app: &mut App, ui: &mut Ui, kind: Kind) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    receive(app, ui, kind);
    let full = ui.max_rect();
    let wide = full.width() > 860.0;
    let (bar, rest) = full.split_top_bottom_at_y(full.top() + BAR);
    let (stage, tools, options) = if wide {
        let (left, rest) = rest.split_left_right_at_x(rest.left() + 84.0);
        let (stage, right) = rest.split_left_right_at_x(rest.right() - 320.0);
        (stage, left, right)
    } else {
        let (rest, tools) = rest.split_top_bottom_at_y(rest.bottom() - TOOLS_H);
        let (stage, options) = rest.split_top_bottom_at_y(rest.bottom() - OPTIONS_H);
        (stage, tools, options)
    };
    let line = egui::Stroke::new(1.0, th.outline);
    ui.painter().rect_filled(full, 0.0, th.bg);

    let compare = top_bar(app, &mut ui.new_child(UiBuilder::new().max_rect(bar.shrink2(Vec2::new(8.0, 6.0))).layout(egui::Layout::left_to_right(egui::Align::Center))), kind);
    canvas(app, &mut ui.new_child(UiBuilder::new().max_rect(stage)), kind, compare);
    app.image.sizing = false;
    let mut opt_ui = ui.new_child(UiBuilder::new().max_rect(options.shrink2(Vec2::new(16.0, if wide { 16.0 } else { 8.0 }))));
    opt_ui.spacing_mut().item_spacing.y = 4.0;
    match app.image.mode {
        Mode::Pick => colour_options(app, &mut opt_ui),
        Mode::Erase | Mode::Restore => brush_options(app, &mut opt_ui),
        Mode::Photo => photo_options(app, &mut opt_ui),
        Mode::Model => model_options(app, &mut opt_ui, &ctx),
    }
    tool_bar(app, &mut ui.new_child(UiBuilder::new().max_rect(tools)), kind, wide);
    let p = ui.painter();
    p.hline(full.x_range(), bar.bottom(), line);
    if wide {
        p.vline(tools.right(), rest.y_range(), line);
        p.vline(options.left(), rest.y_range(), line);
    } else {
        p.hline(full.x_range(), options.top(), line);
        p.hline(full.x_range(), tools.top(), line);
    }

    let (cmd, shift, z, y) = ui.input(|i| (i.modifiers.command, i.modifiers.shift, i.key_pressed(egui::Key::Z), i.key_pressed(egui::Key::Y)));
    if cmd && (y || z && shift) {
        app.image.step(false);
    } else if cmd && z {
        app.image.step(true);
    }
    // One gesture (stroke, drag, slider, pinch, wheel) is one undo step.
    if ui.input(|i| !i.pointer.any_down() && i.multi_touch().is_none() && i.smooth_scroll_delta == Vec2::ZERO) {
        app.image.settle();
    }
}

/// Close, undo, redo, hold-to-compare and Save. True while Compare is held.
fn top_bar(app: &mut App, ui: &mut Ui, kind: Kind) -> bool {
    let th = app.theme;
    let mut compare = false;
    if w::icon_btn(ui, &th, ICON_CLOSE, "Close (your edit stays open)").clicked() {
        app.tools.back();
    }
    ui.add_space(4.0);
    ui.add_enabled_ui(!app.image.undo.is_empty(), |ui| {
        if w::icon_btn(ui, &th, ICON_UNDO, "Undo").clicked() {
            app.image.step(true);
        }
    });
    ui.add_enabled_ui(!app.image.redo.is_empty(), |ui| {
        if w::icon_btn(ui, &th, ICON_REDO, "Redo").clicked() {
            app.image.step(false);
        }
    });
    if kind != Kind::Twibbon {
        compare = w::icon_btn(ui, &th, ICON_COMPARE, "Hold to see the original").is_pointer_button_down_on();
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let ready = app.image.job.is_none() && (kind != Kind::Twibbon || app.image.photo.is_some());
        ui.add_enabled_ui(ready, |ui| {
            if w::primary_icon(ui, &th, ICON_DOWNLOAD, "Save").clicked() {
                save(app);
            }
        });
    });
    compare
}

/// Icon over a small label: the one button shape of the editor's bars.
fn cell(ui: &mut Ui, th: &Theme, size: Vec2, icon: MaterialIcon, label: &str, selected: Option<bool>) -> egui::Response {
    let (r, resp) = ui.allocate_exact_size(size, Sense::click());
    let on = selected == Some(true);
    if on || resp.hovered() || resp.has_focus() {
        ui.painter().rect_filled(r.shrink(4.0), 0.0, if on { th.primary } else { th.surface_high });
    }
    let fg = if on { th.on_primary } else if selected.is_some() { th.text2 } else { th.text };
    let ic = icon.outlined();
    ui.painter().text(r.center() - Vec2::new(0.0, 9.0), egui::Align2::CENTER_CENTER, ic.codepoint, egui::FontId::new(23.0, ic.font_family()), fg);
    ui.painter().text(r.center() + Vec2::new(0.0, 14.0), egui::Align2::CENTER_CENTER, label, egui::FontId::new(12.0, super::medium()), fg);
    w::a11y(ui, th, &resp, if selected.is_some() { egui::Role::RadioButton } else { egui::Role::Button }, label, selected, 0.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// A row of equal actions under a tool's settings. Returns the one pressed.
fn actions(ui: &mut Ui, th: &Theme, items: &[(MaterialIcon, &str)]) -> Option<usize> {
    let cw = (ui.available_width() / items.len() as f32).min(96.0);
    let mut hit = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (icon, label)) in items.iter().enumerate() {
            if cell(ui, th, Vec2::new(cw, 60.0), *icon, label, None).clicked() {
                hit = Some(i);
            }
        }
    });
    hit
}

fn tool_bar(app: &mut App, ui: &mut Ui, kind: Kind, wide: bool) {
    let th = app.theme;
    let erase = (ICON_INK_ERASER, "Erase", Mode::Erase);
    let restore = (ICON_BRUSH, "Restore", Mode::Restore);
    let colour = (ICON_COLORIZE, "Colour", Mode::Pick);
    let (open, modes) = match kind {
        Kind::Twibbon => ((ICON_FILTER_FRAMES, "Frame"), vec![(ICON_IMAGE, "Photo", Mode::Photo), colour, erase, restore]),
        Kind::RemoveColor => ((ICON_FOLDER_OPEN, "Open"), vec![colour, erase, restore]),
        Kind::RemoveBg => ((ICON_FOLDER_OPEN, "Open"), vec![(ICON_AUTO_AWESOME, "Model", Mode::Model), erase, restore]),
    };
    let n = modes.len() as f32 + 1.0;
    let area = ui.max_rect();
    let size = if wide { Vec2::new(area.width(), 72.0) } else { Vec2::new((area.width() / n).min(100.0), area.height()) };
    let row = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        if cell(ui, &th, size, open.0, open.1, None).on_hover_text("Choose another file").clicked() {
            pick(app, "image_source");
        }
        for (icon, label, mode) in modes {
            if cell(ui, &th, size, icon, label, Some(app.image.mode == mode)).clicked() {
                app.image.set_mode(mode);
            }
        }
    };
    if wide {
        ui.vertical(row);
    } else {
        ui.horizontal(|ui| {
            ui.add_space((area.width() - size.x * n) / 2.0);
            row(ui);
        });
    }
}

/// Label on the left, slider filling the rest: a target wide enough for a thumb.
fn slider(ui: &mut Ui, th: &Theme, label: &str, add: impl FnOnce(&mut Ui) -> egui::Response) -> egui::Response {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::new(72.0, 38.0), Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, label, egui::FontId::proportional(13.5), th.text2);
        ui.spacing_mut().slider_width = ui.available_width() - 4.0;
        ui.spacing_mut().interact_size.y = 32.0;
        add(ui)
    })
    .inner
}

fn model_options(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    let th = app.theme;
    let mut row = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
        for m in MODELS {
            let label = if m.installed() { m.name().to_string() } else { format!("{}  ·  {} MB", m.name(), m.size_mb()) };
            if w::chip(ui, &th, &label, app.image.model == m).clicked() && app.image.job.is_none() && app.image.model != m {
                app.image.model = m;
                run_model(app, ctx);
            }
        }
    };
    if ui.available_height() > OPTIONS_H {
        ui.horizontal_wrapped(row);
    } else {
        // Phones: one strip to swipe through.
        egui::ScrollArea::horizontal().id_salt("models").show(ui, |ui| ui.horizontal(|ui| row(ui)));
    }
    ui.add_space(6.0);
    ui.label(RichText::new(app.image.model.about()).size(13.0).color(th.text2));
}

fn photo_options(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let Some(photo) = app.image.photo.clone() else {
        ui.add_space(24.0);
        let width = ui.available_width();
        if w::chamfer_button(ui, &th, w::icon_label(ICON_ADD_PHOTO_ALTERNATE, "Add your photo", th.on_primary), th.primary, th.on_primary, egui::Stroke::NONE, width).clicked() {
            pick(app, "twibbon_photo");
        }
        return;
    };
    let mut scale = app.image.scale;
    if slider(ui, &th, "Zoom", |ui| ui.add(egui::Slider::new(&mut scale, 0.05..=8.0).logarithmic(true).show_value(false))).changed() {
        let at = app.image.hole_center();
        app.image.zoom_photo(scale / app.image.scale, at);
    }
    match actions(ui, &th, &[(ICON_ADD_PHOTO_ALTERNATE, "Replace"), (ICON_FIT_SCREEN, "Fit"), (ICON_ROTATE_90_DEGREES_CW, "Rotate"), (ICON_FLIP, "Flip")]) {
        Some(0) => pick(app, "twibbon_photo"),
        Some(1) => app.image.fit_photo(),
        Some(2) => {
            app.image.set_photo(image::imageops::rotate90(&*photo));
            app.image.fit_photo();
        }
        Some(_) => app.image.set_photo(image::imageops::flip_horizontal(&*photo)),
        None => {}
    }
}

/// The colour to remove: swatches of the image's main colours, or a touch on the image itself.
fn colour_options(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let mut changed = false;
    ui.horizontal(|ui| {
        let options: Vec<Option<[u8; 3]>> = std::iter::once(None).chain(app.image.palette.iter().copied().map(Some)).collect();
        // All swatches fit one row, whatever the screen.
        let side = ((ui.available_width() + 6.0) / options.len().max(6) as f32 - 6.0).min(44.0);
        ui.spacing_mut().item_spacing.x = 6.0;
        for c in options {
            let (r, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
            let sel = app.image.color == c;
            let inner = r.shrink(if sel { 5.0 } else { 1.0 });
            match c {
                Some([r, g, b]) => ui.painter().rect_filled(inner, 0.0, Color32::from_rgb(r, g, b)),
                None => ui.painter().line_segment([inner.left_bottom(), inner.right_top()], egui::Stroke::new(1.5, th.text2)),
            };
            ui.painter().rect_stroke(inner, 0.0, egui::Stroke::new(1.0, th.outline), egui::StrokeKind::Inside);
            if sel || resp.has_focus() {
                ui.painter().rect_stroke(r, 0.0, egui::Stroke::new(2.0, th.text), egui::StrokeKind::Inside);
            }
            let name = c.map_or("Remove no colour".to_string(), |[r, g, b]| format!("Remove colour #{r:02X}{g:02X}{b:02X}"));
            w::a11y(ui, &th, &resp, egui::Role::RadioButton, &name, Some(sel), 0.0);
            if resp.on_hover_text(name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() && !sel {
                app.image.color = c;
                changed = true;
            }
        }
    });
    ui.add_enabled_ui(app.image.color.is_some(), |ui| {
        changed |= slider(ui, &th, "Strength", |ui| ui.add(egui::Slider::new(&mut app.image.tol, 0.0..=60.0).show_value(false))).changed();
        changed |= slider(ui, &th, "Soft edge", |ui| ui.add(egui::Slider::new(&mut app.image.soft, 0.0..=30.0).show_value(false))).changed();
    });
    if changed {
        app.image.rekey();
    }
}

fn brush_options(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    app.image.sizing = slider(ui, &th, "Size", |ui| ui.add(egui::Slider::new(&mut app.image.brush, 4.0..=160.0).show_value(false))).is_pointer_button_down_on();
    if actions(ui, &th, &[(ICON_RESTART_ALT, "Clear brush")]).is_some() {
        app.image.layer.ov = Arc::new(vec![0; app.image.layer.ov.len()]);
        app.image.layer.dirty = true;
    }
}

/// Magnified pixels above the finger, with the colour under it in the middle.
fn loupe(ui: &Ui, th: &Theme, img: &RgbaImage, at: (f32, f32), finger: Pos2, step: f32) {
    const N: i32 = 9;
    const CELL: f32 = 13.0;
    let side = N as f32 * CELL;
    let screen = ui.ctx().content_rect();
    // Above the finger, or below it when there is no room.
    let cy = if finger.y - side - 40.0 > screen.top() { finger.y - side / 2.0 - 40.0 } else { finger.y + side / 2.0 + 60.0 };
    let cx = finger.x.clamp(screen.left() + side / 2.0 + 4.0, screen.right() - side / 2.0 - 4.0);
    let r = Rect::from_center_size(egui::pos2(cx, cy), Vec2::splat(side));
    let p = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("colour_loupe")));
    for y in 0..N {
        for x in 0..N {
            let ix = at.0 + (x - N / 2) as f32 * step;
            let iy = at.1 + (y - N / 2) as f32 * step;
            let inside = ix >= 0.0 && iy >= 0.0 && ix < img.width() as f32 && iy < img.height() as f32;
            let c = if inside { let q = img.get_pixel(ix as u32, iy as u32).0; Color32::from_rgb(q[0], q[1], q[2]) } else { th.surface };
            p.rect_filled(Rect::from_min_size(r.min + Vec2::new(x as f32, y as f32) * CELL, Vec2::splat(CELL)), 0.0, c);
        }
    }
    let mid = Rect::from_center_size(r.center(), Vec2::splat(CELL));
    p.rect_stroke(mid, 0.0, egui::Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
    p.rect_stroke(mid.expand(1.0), 0.0, egui::Stroke::new(1.5, Color32::WHITE), egui::StrokeKind::Outside);
    p.rect_stroke(r, 0.0, egui::Stroke::new(2.0, Color32::WHITE), egui::StrokeKind::Outside);
    p.rect_stroke(r.expand(2.0), 0.0, egui::Stroke::new(1.0, Color32::BLACK), egui::StrokeKind::Outside);
}

/// Checkerboard under transparent pixels, theme-toned.
fn checker(p: &egui::Painter, th: &Theme, r: Rect) {
    p.rect_filled(r, 0.0, th.surface);
    let s = 12.0;
    let (nx, ny) = ((r.width() / s).ceil() as i32, (r.height() / s).ceil() as i32);
    for y in 0..ny {
        for x in 0..nx {
            if (x + y) % 2 == 0 {
                p.rect_filled(Rect::from_min_size(r.min + Vec2::new(x as f32 * s, y as f32 * s), Vec2::splat(s)).intersect(r), 0.0, th.surface_high);
            }
        }
    }
}

fn canvas(app: &mut App, ui: &mut Ui, kind: Kind, compare: bool) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let sizing = app.image.sizing;
    let Some((iw, ih)) = app.image.layer.size() else { return };
    let whole = ui.max_rect();
    let resp = ui.interact(whole, ui.scope_id().with("edit_canvas"), Sense::click_and_drag());
    // The last line of the stage holds the hint or the AI progress.
    let (stage, note) = whole.split_top_bottom_at_y(whole.bottom() - 30.0);
    let p = ui.painter_at(whole);
    p.rect_filled(whole, 0.0, th.surface);
    let fit = stage.shrink(12.0);
    let base = (fit.width() / iw as f32).min(fit.height() / ih as f32);

    let st = &mut app.image;
    let mode = st.mode;
    let has_photo = st.photo.is_some();
    // Two fingers never paint or pick: they pinch the photo, or the canvas in the other tools.
    let pinch = ui.input(|i| i.multi_touch()).filter(|t| whole.contains(t.center_pos));
    if mode != Mode::Photo {
        let mut zoom_at = |f: f32, at: Pos2, slide: Vec2| {
            let next = (st.zoom * f).clamp(1.0, 12.0);
            let f = next / st.zoom;
            let from = at - stage.center();
            st.zoom = next;
            st.pan = from + (st.pan - from) * f + slide;
        };
        if let Some(t) = &pinch {
            zoom_at(t.zoom_delta, t.center_pos, t.translation_delta);
        } else if resp.dragged_by(egui::PointerButton::Middle) || resp.dragged_by(egui::PointerButton::Secondary) {
            zoom_at(1.0, stage.center(), resp.drag_delta());
        } else if let Some(at) = resp.hover_pos() {
            let wheel = ui.input(|i| i.smooth_scroll_delta.y);
            if wheel != 0.0 {
                zoom_at((wheel * 0.003).exp(), at, Vec2::ZERO);
            }
        }
        // The image can be pushed to its edge, not out of sight.
        let room = ((Vec2::new(iw as f32, ih as f32) * base * st.zoom - fit.size()) / 2.0).max(Vec2::ZERO);
        st.pan = st.pan.clamp(-room, room);
    }
    let disp = base * st.zoom;
    let rect = Rect::from_center_size(stage.center() + st.pan, Vec2::new(iw as f32, ih as f32) * disp);
    let to_img = |p: Pos2| ((p.x - rect.left()) / disp, (p.y - rect.top()) / disp);
    let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
    let picking = mode == Mode::Pick && pinch.is_none() && resp.is_pointer_button_down_on();

    if kind == Kind::Twibbon {
        p.rect_filled(rect.shrink(1.0), 0.0, Color32::WHITE);
        if let Some(photo) = &st.photo {
            let tex = st.photo_tex.get_or_insert_with(|| upload(&ctx, "twb_photo", photo));
            let pr = Rect::from_min_size(rect.min + Vec2::new(st.offset.0, st.offset.1) * disp, Vec2::new(photo.width() as f32, photo.height() as f32) * st.scale * disp);
            p.with_clip_rect(rect.intersect(whole)).image(tex.id(), pr, uv, Color32::WHITE);
        }
    } else {
        checker(&p, &th, rect.intersect(whole));
    }
    // While picking, the original shows, so an already removed colour can be found again.
    if let Some(id) = if picking || compare { st.layer.original(&ctx) } else { st.layer.texture(&ctx) } {
        p.image(id, rect, uv, Color32::WHITE);
    }

    let mut add_photo = false;
    match mode {
        Mode::Photo if !has_photo => {
            let (x, y) = st.hole_center();
            let g = p.layout_job(w::icon_label(ICON_ADD_PHOTO_ALTERNATE, "Add photo", Color32::WHITE));
            let pill = Rect::from_center_size(rect.min + Vec2::new(x, y) * disp, g.size() + Vec2::new(28.0, 18.0));
            p.rect_filled(pill, 0.0, Color32::from_black_alpha(210));
            p.galley(pill.center() - g.size() / 2.0, g, Color32::WHITE);
            add_photo = resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked();
        }
        Mode::Photo => {
            let resp = resp.on_hover_cursor(egui::CursorIcon::Grab);
            if let Some(t) = &pinch {
                st.offset.0 += t.translation_delta.x / disp;
                st.offset.1 += t.translation_delta.y / disp;
                st.zoom_photo(t.zoom_delta, to_img(t.center_pos));
            } else if resp.dragged() {
                let d = resp.drag_delta() / disp;
                st.offset.0 += d.x;
                st.offset.1 += d.y;
            } else if let Some(at) = resp.hover_pos() {
                let wheel = ui.input(|i| i.smooth_scroll_delta.y);
                if wheel != 0.0 {
                    st.zoom_photo((wheel * 0.002).exp(), to_img(at));
                }
            }
            st.keep_in_frame();
        }
        Mode::Pick => {
            let resp = resp.on_hover_cursor(egui::CursorIcon::Crosshair);
            if let (None, Some(pp), Some(img)) = (&pinch, resp.interact_pointer_pos(), &st.layer.img) {
                let (x, y) = to_img(pp.clamp(rect.min, rect.max));
                let (x, y) = (x.min(iw as f32 - 1.0), y.min(ih as f32 - 1.0));
                if picking {
                    loupe(ui, &th, img, (x, y), pp, (1.0 / disp).max(1.0));
                }
                if resp.clicked() || resp.drag_stopped_by(egui::PointerButton::Primary) {
                    let c = img.get_pixel(x as u32, y as u32).0;
                    st.offer_color([c[0], c[1], c[2]]);
                    st.rekey();
                }
            }
        }
        Mode::Erase | Mode::Restore => {
            let (value, ring) = if mode == Mode::Erase { (1, th.error) } else { (2, th.success) };
            if let Some(at) = if sizing { Some(stage.center()) } else { resp.hover_pos() } {
                p.circle_stroke(at, st.brush / 2.0, egui::Stroke::new(3.0, Color32::from_black_alpha(120)));
                p.circle_stroke(at, st.brush / 2.0, egui::Stroke::new(1.5, ring));
            }
            let resp = resp.on_hover_cursor(egui::CursorIcon::None);
            if let (None, Some(at)) = (&pinch, resp.interact_pointer_pos()) {
                let start = resp.drag_started_by(egui::PointerButton::Primary) || resp.clicked();
                if start || resp.dragged_by(egui::PointerButton::Primary) {
                    st.layer.stroke(to_img(at), st.brush / 2.0 / disp, value, start);
                }
            }
        }
        Mode::Model => {}
    }

    let text = if st.job.is_some() {
        let (f, msg) = st.progress.lock().unwrap().clone();
        let track = Rect::from_min_size(egui::pos2(whole.left(), whole.bottom() - 3.0), Vec2::new(whole.width(), 3.0));
        // The model reports no progress while it runs: a block slides along instead.
        let t = (ui.input(|i| i.time) * 0.8).fract() as f32;
        let (a, b) = if f < 1.0 { (0.0, f) } else { (t * 1.3 - 0.3, t * 1.3) };
        let at = |v: f32| track.left() + track.width() * v.clamp(0.0, 1.0);
        p.rect_filled(Rect::from_x_y_ranges(at(a)..=at(b), track.y_range()), 0.0, th.primary);
        ctx.request_repaint_after(std::time::Duration::from_millis(33));
        msg
    } else {
        match (mode, TOUCH) {
            (Mode::Photo, _) if !has_photo => "The frame's photo area was found for you",
            (Mode::Photo, true) => "Drag to move, pinch to zoom",
            (Mode::Photo, false) => "Drag to move, scroll to zoom",
            (Mode::Pick, _) => "Touch the colour to remove, or choose a swatch",
            (Mode::Erase, true) => "Brush away. Two fingers zoom",
            (Mode::Erase, false) => "Brush away. Scroll zooms",
            (Mode::Restore, true) => "Brush back. Two fingers zoom",
            (Mode::Restore, false) => "Brush back. Scroll zooms",
            (Mode::Model, _) => "Choose the model that cuts best",
        }
        .to_string()
    };
    p.text(note.center(), egui::Align2::CENTER_CENTER, text, egui::FontId::proportional(13.0), th.text2);
    if add_photo {
        pick(app, "twibbon_photo");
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
            (im::compose(&t, photo.as_ref(), app.image.offset, app.image.scale), "twibbon")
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

/// Debug screenshots: `input` is "<source>[|<photo>[|colour|touch]]" for the tool opened by the harness.
pub fn debug_load(app: &mut App, ctx: &egui::Context, input: &str) {
    let kind = match app.tools_open_key() {
        Some("removebg") => Kind::RemoveBg,
        Some("twibbon") => Kind::Twibbon,
        _ => Kind::RemoveColor,
    };
    app.image = ImageState { kind: Some(kind), mode: first_mode(kind), ..Default::default() };
    let mut parts = input.split('|');
    if let Some(src) = parts.next() {
        load_source(app, ctx, std::path::Path::new(src), kind);
    }
    if let Some(photo) = parts.next() {
        if !photo.is_empty() {
            load_photo(app, std::path::Path::new(photo));
        }
    }
    match parts.next() {
        Some("colour") => app.image.mode = Mode::Pick,
        Some("touch") => app.image.mode = Mode::Erase,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_covers_brush_colour_and_photo() {
        let mut st = ImageState { kind: Some(Kind::Twibbon), ..Default::default() };
        st.layer.set(RgbaImage::from_pixel(20, 20, image::Rgba([255, 255, 255, 255])));
        st.settle();
        st.layer.stroke((5.0, 5.0), 2.0, 1, true);
        st.layer.stroke((9.0, 5.0), 2.0, 1, false);
        st.settle();
        st.settle(); // nothing changed: no extra step
        st.offer_color([255, 255, 255]);
        st.rekey();
        st.settle();
        st.set_photo(RgbaImage::new(4, 4));
        st.fit_photo();
        st.settle();
        let fitted = st.offset;
        st.offset = (900.0, -900.0);
        st.keep_in_frame();
        assert!((st.offset.0 - fitted.0).abs() <= 10.0 && (st.offset.1 - fitted.1).abs() <= 10.0);
        st.offset = fitted;
        assert_eq!(st.undo.len(), 3);
        st.step(true);
        assert!(st.photo.is_none() && st.layer.base.is_some());
        st.step(true);
        assert!(st.color.is_none() && st.layer.base.is_none() && st.layer.ov[5 * 20 + 7] == 1);
        st.step(true);
        assert!(st.layer.ov.iter().all(|v| *v == 0));
        st.settle(); // undoing is not itself an edit
        for _ in 0..3 {
            st.step(false);
        }
        assert!(st.photo.is_some() && st.color.is_some() && st.layer.ov[5 * 20 + 7] == 1 && st.redo.is_empty());
    }

    #[test]
    fn painted_area_stays_inside_the_image() {
        let mut l = Layer::default();
        l.set(RgbaImage::new(10, 10));
        l.stroke((-50.0, 200.0), 3.0, 1, true);
        let [x0, y0, x1, y1] = l.painted.unwrap();
        assert!(x0 < x1 && y0 < y1 && x1 <= 10 && y1 <= 10);
    }
}
