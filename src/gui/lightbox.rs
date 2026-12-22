//! Full-screen viewer for files on this device: the gallery and WhatsApp statuses. Photos fit
//! the screen and zoom with a pinch, wheel or double tap; swipe or arrow keys move between items,
//! a tap hides the bars, a pull down closes. Videos play in place, or on Android in the system
//! player (sound, hardware decoding). Opening never saves anything; WhatsApp statuses get a Save.

use super::feed::{paint_contained, round_btn};
use super::gallery::FileEntry;
use super::player::Player;
use super::{App, Task, widgets as w};
#[cfg(not(target_os = "android"))]
use crate::model::{MediaInfo, MediaItem};
use eframe::egui::{self, Color32, Pos2, Rect, RichText, Sense, Vec2};
use egui_material_icons::icons::*;
use std::path::PathBuf;

#[derive(Default)]
pub struct Lightbox {
    items: Vec<FileEntry>,
    k: usize,
    /// WhatsApp: where Save copies the status to. None in the gallery (already saved).
    save_to: Option<PathBuf>,
    player: Player,
    /// Bars hidden after a tap on the photo.
    bare: bool,
    /// The details panel is showing.
    info: bool,
    /// Magnification (1 = fits the screen) and how far the zoomed picture is moved.
    zoom: f32,
    pan: Vec2,
    /// Finger offset of a swipe or pull; eases back to zero once released.
    slide: Vec2,
    /// Shown for another app: closing goes back to it.
    external: bool,
    opening: Option<Task<Option<(Vec<FileEntry>, usize)>>>,
}

/// Keeps a picture of `size` (already zoomed) covering the stage, or centred when it is smaller.
fn clamp_pan(pan: Vec2, size: Vec2, stage: Vec2) -> Vec2 {
    let m = ((size - stage) / 2.0).max(Vec2::ZERO);
    pan.clamp(-m, m)
}

/// Large copy when it is ready, the grid thumbnail until then.
fn picture(thumbs: &mut super::thumbs::Thumbs, f: &FileEntry) -> Option<egui::TextureHandle> {
    let path = f.path.to_string_lossy();
    let full = if f.kind == "image" { thumbs.get(&format!("full:{path}")) } else { None };
    full.or_else(|| thumbs.get(&path))
}

impl Lightbox {
    pub fn open(&mut self, items: Vec<FileEntry>, k: usize, save_to: Option<PathBuf>) {
        self.player.reset();
        *self = Self { k: k.min(items.len().saturating_sub(1)), items, save_to, zoom: 1.0, ..Default::default() };
    }

    /// Shows a photo or video another Android app sent. `alone` leaves out the rest of its folder.
    #[cfg(target_os = "android")]
    pub fn open_link(&mut self, ctx: &egui::Context, link: String, alone: bool) {
        self.back();
        self.external = true;
        self.opening = Some(Task::spawn(ctx, move || {
            let dir = std::env::temp_dir().join("shared");
            let _ = std::fs::remove_dir_all(&dir); // copies from earlier links
            std::fs::create_dir_all(&dir).ok()?;
            let p = PathBuf::from(crate::android::file_of(&link, &dir.to_string_lossy())?);
            if alone || p.starts_with(&dir) {
                let mut f = super::gallery::entry(p);
                if f.kind != "video" {
                    f.kind = "image"; // names without a known ending still decode by content
                }
                return Some((vec![f], 0));
            }
            Some(super::gallery::siblings(&p))
        }));
    }

    /// Drops deleted files; closes when none are left.
    pub fn remove(&mut self, gone: &std::collections::HashSet<&PathBuf>) {
        if !self.is_open() {
            return;
        }
        let before = self.items[..self.k].iter().filter(|f| gone.contains(&f.path)).count();
        self.items.retain(|f| !gone.contains(&f.path));
        self.go((self.k - before).min(self.items.len().saturating_sub(1)));
    }

    fn go(&mut self, k: usize) {
        self.player.reset();
        (self.k, self.zoom, self.pan) = (k, 1.0, Vec2::ZERO);
    }

    pub fn is_open(&self) -> bool {
        !self.items.is_empty()
    }

    /// Back button: closes the viewer.
    pub fn back(&mut self) -> bool {
        let was = self.is_open();
        self.player.reset();
        self.items.clear();
        #[cfg(target_os = "android")]
        if was && std::mem::take(&mut self.external) {
            crate::android::move_to_back();
        }
        was
    }
}

/// Name, type, size, dates and location in a panel under the top bar. True when Copy was tapped.
fn details_panel(ui: &mut egui::Ui, f: &FileEntry, stage: Rect) -> bool {
    let rows = super::details::basic_rows(f);
    let rect = Rect::from_min_size(stage.min + Vec2::new(0.0, 64.0), Vec2::new(stage.width().min(460.0), 120.0 + rows.len() as f32 * 28.0));
    ui.painter().rect_filled(rect, 0.0, Color32::from_black_alpha(220));
    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(rect.shrink(16.0)).layout(egui::Layout::top_down(egui::Align::Min)));
    c.visuals_mut().override_text_color = Some(Color32::WHITE);
    c.spacing_mut().item_spacing.y = 6.0;
    for (k, v) in &rows {
        c.horizontal(|ui| {
            ui.add_sized([84.0, 18.0], egui::Label::new(RichText::new(*k).size(13.0).color(Color32::from_white_alpha(150))));
            ui.label(RichText::new(v).size(13.0));
        });
    }
    c.label(RichText::new("Location").size(13.0).color(Color32::from_white_alpha(150)));
    c.add(egui::Label::new(RichText::new(f.path.display().to_string()).size(12.0).monospace()).truncate());
    c.add(egui::Button::new(RichText::new(format!("{}  Copy path", ICON_CONTENT_COPY.codepoint)).size(13.0)).frame(false)).clicked()
}

pub fn show(app: &mut App, ctx: &egui::Context) {
    if let Some(t) = &app.lightbox.opening {
        match t.take() {
            None => {
                egui::Area::new(egui::Id::unique("donat_opening")).order(egui::Order::Foreground).fixed_pos(Pos2::ZERO).show(ctx, |ui| {
                    ui.painter().rect_filled(ctx.viewport_rect(), 0.0, Color32::BLACK);
                    w::spinner(ui, Rect::from_center_size(ctx.content_rect().center(), Vec2::splat(48.0)), Color32::WHITE);
                });
                return;
            }
            Some(Some((items, k))) => {
                app.lightbox.open(items, k, None);
                app.lightbox.external = true;
            }
            Some(None) => {
                app.lightbox.opening = None;
                app.lightbox.external = false;
                app.toast("Donat could not read that file", true);
            }
        }
    }
    if !app.lightbox.is_open() {
        return;
    }
    let n = app.lightbox.items.len();
    let mut k = app.lightbox.k.min(n - 1);
    let f = app.lightbox.items[k].clone();
    let name = f.path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string();
    let screen = ctx.content_rect();
    let mut close = false;
    let mut info = false;
    let mut save = false;
    let mut copied = false;
    let (mut add, mut delete) = (false, false);
    let mobile = cfg!(any(target_os = "android", target_os = "ios"));
    egui::Area::new(egui::Id::unique("donat_lightbox")).order(egui::Order::Foreground).fixed_pos(egui::Pos2::ZERO).show(ctx, |ui| {
        // Black under the system bars too, so the photo sits on one calm surface.
        ui.painter().rect_filled(ctx.viewport_rect(), 0.0, Color32::BLACK);
        let (stage, resp) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let stage = Rect::from_min_size(screen.min, stage.size());
        let p = ui.painter_at(stage);
        let lb = &mut app.lightbox;

        // Fingers and mouse: pinch, wheel and double tap zoom; a drag moves a zoomed picture,
        // else it swipes sideways or pulls down to close.
        let image = f.kind == "image";
        let tex = picture(&mut app.thumbs, &f);
        let base = tex.as_ref().map_or(stage.size(), |t| {
            let t = t.resolution_vec2();
            t * (stage.width() / t.x).min(stage.height() / t.y)
        });
        let (left, right, esc) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::Escape)));
        let touch = ctx.multi_touch();
        if image {
            let wheel = if resp.hovered() { ctx.input(|i| (i.smooth_scroll_delta().y / 200.0).exp() * i.zoom_delta()) } else { 1.0 };
            let (by, center) = match &touch {
                Some(m) => (m.zoom_delta, m.center_pos),
                None if resp.double_clicked() => (if lb.zoom > 1.0 { 1.0 / lb.zoom } else { 2.5 }, resp.interact_pointer_pos().unwrap_or(stage.center())),
                None => (wheel, ctx.pointer_hover_pos().unwrap_or(stage.center())),
            };
            let zoom = (lb.zoom * by).clamp(1.0, 8.0);
            // The point under the fingers stays under them.
            let from = center - stage.center();
            lb.pan = from - (from - lb.pan) * (zoom / lb.zoom);
            lb.zoom = zoom;
            if let Some(m) = &touch {
                lb.pan += m.translation_delta;
            } else if zoom > 1.0 {
                lb.pan += resp.drag_delta();
            }
            lb.pan = clamp_pan(lb.pan, base * zoom, stage.size());
        }
        let (mut step, mut from_drag) = (0i32, 0.0);
        if touch.is_none() && lb.zoom <= 1.0 && resp.dragged() {
            lb.slide += resp.drag_delta();
        } else if resp.drag_stopped() {
            let s = lb.slide;
            if s.y > 110.0 && s.y > s.x.abs() {
                close = true;
            } else if s.x.abs() > 60.0 && s.x.abs() > s.y.abs() {
                (step, from_drag) = (-s.x.signum() as i32, s.x);
            }
        } else if lb.slide != Vec2::ZERO {
            lb.slide *= (-ctx.input(|i| i.stable_dt).min(0.05) / 0.06).exp();
            if lb.slide.length() < 0.5 {
                lb.slide = Vec2::ZERO;
            }
            ctx.request_repaint();
        }
        // One axis at a time: a swipe does not wobble, a pull does not drift.
        let slide = if lb.slide.x.abs() >= lb.slide.y.abs() { Vec2::new(lb.slide.x, 0.0) } else { Vec2::new(0.0, lb.slide.y.max(0.0)) };

        // Media
        let spot = stage.translate(slide);
        if f.kind == "video" {
            let frame = lb.player.update(ctx).cloned();
            match frame.as_ref().filter(|_| lb.player.playing || lb.player.position() > 0.0).or(tex.as_ref()) {
                Some(t) => paint_contained(&p, t, spot),
                None => {
                    p.text(spot.center(), egui::Align2::CENTER_CENTER, ICON_MOVIE.codepoint, egui::FontId::new(64.0, ICON_MOVIE.font_family()), Color32::from_white_alpha(90));
                }
            }
            if lb.player.busy() {
                w::spinner(ui, Rect::from_center_size(spot.center(), Vec2::splat(48.0)), Color32::WHITE);
            } else if !lb.player.playing {
                p.circle_filled(spot.center(), 36.0, Color32::from_black_alpha(150));
                p.text(spot.center(), egui::Align2::CENTER_CENTER, ICON_PLAY_ARROW.codepoint, egui::FontId::new(40.0, ICON_PLAY_ARROW.font_family()), Color32::WHITE);
            }
            if let Some(e) = &lb.player.error {
                p.text(spot.center() + Vec2::new(0.0, 64.0), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(13.0), Color32::from_white_alpha(200));
            }
            if resp.clicked() {
                let path = f.path.to_string_lossy().to_string();
                #[cfg(target_os = "android")]
                crate::android::play_video(&path);
                #[cfg(not(target_os = "android"))]
                {
                    let portrait = tex.as_ref().is_some_and(|t| t.resolution()[1] > t.resolution()[0]);
                    let m = MediaInfo::new(name.clone(), vec![MediaItem::new("MP4", path.clone())], &path);
                    lb.player.toggle(ctx, &m, portrait);
                }
            }
        } else {
            match &tex {
                Some(t) => paint_contained(&p, t, Rect::from_center_size(spot.center() + lb.pan, stage.size() * lb.zoom)),
                None if app.thumbs.failed(&f.path.to_string_lossy()) => {
                    p.text(spot.center(), egui::Align2::CENTER_CENTER, "This picture could not be opened", egui::FontId::proportional(14.0), Color32::from_white_alpha(200));
                }
                None => w::spinner(ui, Rect::from_center_size(spot.center(), Vec2::splat(48.0)), Color32::WHITE),
            }
            if resp.clicked() {
                lb.bare = !lb.bare;
            }
        }
        // Neighbours load early and follow the finger in from the side.
        for (j, side) in [(k + 1, 1.0), (k.wrapping_sub(1), -1.0)] {
            if let Some(o) = lb.items.get(j) {
                if let Some(t) = picture(&mut app.thumbs, o) {
                    if slide.x * side < 0.0 {
                        paint_contained(&p, &t, spot.translate(Vec2::new(side * (stage.width() + 16.0), 0.0)));
                    }
                }
            }
        }

        // Move: swipe, arrow keys, or the side buttons.
        let bars = !lb.bare;
        let hover = ui.rect_contains_pointer(stage) && bars && n > 1 && !mobile;
        let prev = round_btn(ui, "lb_prev", egui::pos2(stage.left() + 36.0, stage.center().y), ICON_CHEVRON_LEFT, 44.0, hover && k > 0);
        let next = round_btn(ui, "lb_next", egui::pos2(stage.right() - 36.0, stage.center().y), ICON_CHEVRON_RIGHT, 44.0, hover && k + 1 < n);
        if left || (prev.clicked() && hover) {
            step = -1;
        } else if right || (next.clicked() && hover) {
            step = 1;
        }
        if let Some(to) = k.checked_add_signed(step as isize).filter(|&to| to < n && step != 0) {
            k = to;
            // The next picture carries on from where the finger left it.
            lb.slide = if from_drag != 0.0 { Vec2::new(from_drag + step as f32 * (stage.width() + 16.0), 0.0) } else { Vec2::ZERO };
        }
        close |= esc;

        // Top bar: close, position and name; actions on the right.
        if bars {
            let top = Rect::from_min_size(stage.min, Vec2::new(stage.width(), 64.0));
            p.rect_filled(top, 0.0, Color32::from_black_alpha(150));
            let mut bar = ui.new_child(egui::UiBuilder::new().max_rect(top.shrink2(Vec2::new(12.0, 10.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            bar.visuals_mut().override_text_color = Some(Color32::WHITE);
            if bar.add(egui::Button::new(ICON_CLOSE.rich_text().size(22.0)).frame(false)).on_hover_text("Close").clicked() {
                close = true;
            }
            bar.add_space(6.0);
            bar.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(format!("{} / {n}", k + 1)).size(12.0).color(Color32::from_white_alpha(170)));
                ui.add(egui::Label::new(RichText::new(&name).size(14.0).color(Color32::WHITE)).truncate());
            });
            bar.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let icon = |ui: &mut egui::Ui, i: egui_material_icons::MaterialIcon, tip: &str| ui.add(egui::Button::new(i.rich_text().size(22.0)).frame(false)).on_hover_text(tip).clicked();
                info |= icon(ui, ICON_INFO, "Details");
                if icon(ui, ICON_OPEN_IN_NEW, "Open with another app") {
                    let _ = w::open_path(&f.path);
                }
                if !mobile && lb.save_to.is_none() {
                    delete |= icon(ui, ICON_DELETE, "Delete");
                    add |= icon(ui, ICON_ADD_PHOTO_ALTERNATE, "Add to album");
                }
            });

            // Bottom: Save for statuses, a time line for a playing video.
            let bottom = Rect::from_min_max(egui::pos2(stage.left(), stage.bottom() - 76.0), stage.max);
            let actions = mobile && lb.save_to.is_none();
            let timed = f.kind == "video" && !mobile;
            if lb.save_to.is_some() || timed || actions {
                p.rect_filled(bottom, 0.0, Color32::from_black_alpha(150));
            }
            if actions {
                // Phones: labelled buttons within reach of the thumb.
                let mut buttons = vec![(ICON_ADD_PHOTO_ALTERNATE, "Album"), (ICON_DELETE, "Delete")];
                if cfg!(target_os = "android") {
                    buttons.insert(0, (ICON_SHARE, "Share"));
                }
                let bw = bottom.width() / buttons.len() as f32;
                for (i, (icon, label)) in buttons.into_iter().enumerate() {
                    let r = Rect::from_min_size(bottom.min + Vec2::new(i as f32 * bw, 0.0), Vec2::new(bw, bottom.height()));
                    let b = ui.interact(r, ui.scope_id().with(label), Sense::click());
                    w::a11y(ui, &app.theme, &b, egui::Role::Button, label, None, 0.0);
                    let icon = icon.outlined();
                    p.text(r.center() - Vec2::new(0.0, 10.0), egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(24.0, icon.font_family()), Color32::WHITE);
                    p.text(r.center() + Vec2::new(0.0, 14.0), egui::Align2::CENTER_CENTER, label, egui::FontId::proportional(12.0), Color32::from_white_alpha(200));
                    if b.clicked() {
                        match label {
                            #[cfg(target_os = "android")]
                            "Share" => crate::android::send(&[f.path.to_string_lossy().into_owned()], false),
                            "Album" => add = true,
                            "Delete" => delete = true,
                            _ => {}
                        }
                    }
                }
            }
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(bottom.shrink2(Vec2::new(16.0, 16.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            if timed {
                let t = |s: f32| format!("{}:{:02}", (s / 60.0) as u32, (s % 60.0) as u32);
                let pos = lb.player.position();
                let txt = match lb.player.duration() {
                    Some(d) => format!("{} / {}", t(pos), t(d)),
                    None => t(pos),
                };
                b.label(RichText::new(txt).size(13.0).color(Color32::WHITE).monospace());
            }
            if lb.save_to.is_some() {
                b.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    save = w::primary_icon(ui, &app.theme, ICON_DOWNLOAD, "Save").clicked();
                });
            }
        }
        if lb.info && bars {
            copied = details_panel(ui, &f, stage);
        }
        if lb.player.playing {
            ctx.request_repaint();
        }
    });

    if k != app.lightbox.k {
        app.lightbox.go(k);
    }
    if save {
        if let Some(dir) = app.lightbox.save_to.clone() {
            match crate::whatsapp::save_status_files(std::slice::from_ref(&f.path), &dir) {
                Ok(0) => app.toast("Already saved", false),
                Ok(_) => app.toast("Saved to WhatsApp/Status", false),
                Err(e) => app.toast(e.to_string(), true),
            }
        }
    }
    if info {
        app.lightbox.info = !app.lightbox.info;
    }
    if copied {
        w::clipboard_set(&f.path.display().to_string());
        app.toast("Path copied", false);
    }
    if close {
        app.lightbox.back();
    }
    if add {
        app.gallery.add_to_album(vec![f.path.clone()]);
    }
    if delete {
        app.gallery.ask_delete(vec![f.path.clone()]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zoomed_picture_keeps_covering_the_screen() {
        let stage = Vec2::new(400.0, 800.0);
        assert_eq!(clamp_pan(Vec2::new(50.0, 50.0), Vec2::new(400.0, 300.0), stage), Vec2::ZERO);
        assert_eq!(clamp_pan(Vec2::new(900.0, -900.0), Vec2::new(800.0, 1000.0), stage), Vec2::new(200.0, -100.0));
    }

    #[test]
    fn deleting_keeps_the_place() {
        let f = |p: &str| FileEntry { path: p.into(), kind: "image", size: 0, modified: 0, secs: 0 };
        let mut lb = Lightbox::default();
        lb.open(vec![f("a"), f("b"), f("c")], 1, None);
        let (a, b) = (PathBuf::from("a"), PathBuf::from("b"));
        lb.remove(&[&a].into());
        assert_eq!(lb.items[lb.k].path, PathBuf::from("b"));
        lb.remove(&[&b].into());
        assert_eq!(lb.items[lb.k].path, PathBuf::from("c"));
    }
}
