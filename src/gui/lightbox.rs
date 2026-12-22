//! Full-screen viewer for files on this device: the gallery and WhatsApp statuses. Photos fit
//! the screen, videos play in place, swipe or arrow keys move between items, a tap hides the
//! bars. Opening never saves anything; WhatsApp statuses get an explicit Save button.

use super::feed::{paint_contained, round_btn};
use super::library::FileEntry;
use super::player::Player;
use super::{App, widgets as w};
use crate::model::{MediaInfo, MediaItem};
use eframe::egui::{self, Color32, Rect, RichText, Sense, Vec2};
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
}

impl Lightbox {
    pub fn open(&mut self, items: Vec<FileEntry>, k: usize, save_to: Option<PathBuf>) {
        self.player.reset();
        *self = Self { k: k.min(items.len().saturating_sub(1)), items, save_to, ..Default::default() };
    }

    pub fn is_open(&self) -> bool {
        !self.items.is_empty()
    }

    /// Back button: closes the viewer.
    pub fn back(&mut self) -> bool {
        let was = self.is_open();
        self.player.reset();
        self.items.clear();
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

/// Kind for a WhatsApp status file.
pub fn entry(p: PathBuf) -> FileEntry {
    let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
    let kind = if crate::files::VIDEO.contains(&ext.as_str()) { "video" } else { "image" };
    let md = std::fs::metadata(&p).ok();
    let modified = md.as_ref().and_then(|m| m.modified().ok()).and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    FileEntry { path: p, kind, size: md.map_or(0, |m| m.len()), modified }
}

pub fn show(app: &mut App, ctx: &egui::Context) {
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
    egui::Area::new(egui::Id::unique("donat_lightbox")).order(egui::Order::Foreground).fixed_pos(egui::Pos2::ZERO).show(ctx, |ui| {
        // Black under the system bars too, so the photo sits on one calm surface.
        ui.painter().rect_filled(ctx.viewport_rect(), 0.0, Color32::BLACK);
        let (stage, resp) = ui.allocate_exact_size(screen.size(), Sense::click_and_drag());
        let stage = Rect::from_min_size(screen.min, stage.size());
        let p = ui.painter_at(stage);
        let lb = &mut app.lightbox;

        // Media
        if f.kind == "video" {
            let frame = lb.player.update(ctx).cloned();
            let thumb = app.thumbs.get(&f.path.to_string_lossy());
            match frame.as_ref().filter(|_| lb.player.playing || lb.player.position() > 0.0).or(thumb.as_ref()) {
                Some(t) => paint_contained(&p, t, stage),
                None => {
                    p.text(stage.center(), egui::Align2::CENTER_CENTER, ICON_MOVIE.codepoint, egui::FontId::new(64.0, ICON_MOVIE.font_family()), Color32::from_white_alpha(90));
                }
            }
            if lb.player.busy() {
                w::spinner(ui, Rect::from_center_size(stage.center(), Vec2::splat(48.0)), Color32::WHITE);
            } else if !lb.player.playing {
                p.circle_filled(stage.center(), 36.0, Color32::from_black_alpha(150));
                p.text(stage.center(), egui::Align2::CENTER_CENTER, ICON_PLAY_ARROW.codepoint, egui::FontId::new(40.0, ICON_PLAY_ARROW.font_family()), Color32::WHITE);
            }
            if let Some(e) = &lb.player.error {
                p.text(stage.center() + Vec2::new(0.0, 64.0), egui::Align2::CENTER_CENTER, e, egui::FontId::proportional(13.0), Color32::from_white_alpha(200));
            }
            if resp.clicked() {
                let portrait = thumb.as_ref().is_some_and(|t| t.resolution()[1] > t.resolution()[0]);
                let path = f.path.to_string_lossy().to_string();
                let m = MediaInfo::new(name.clone(), vec![MediaItem::new("MP4", path.clone())], &path);
                lb.player.toggle(ctx, &m, portrait);
            }
        } else {
            match app.thumbs.get(&format!("full:{}", f.path.display())) {
                Some(t) => paint_contained(&p, &t, stage),
                None => w::spinner(ui, Rect::from_center_size(stage.center(), Vec2::splat(48.0)), Color32::WHITE),
            }
            for j in [k + 1, k.wrapping_sub(1)] {
                if let Some(o) = lb.items.get(j).filter(|o| o.kind == "image") {
                    app.thumbs.get(&format!("full:{}", o.path.display())); // ready before the swipe lands
                }
            }
            if resp.clicked() {
                lb.bare = !lb.bare;
            }
        }

        // Move: swipe, arrow keys, or the side buttons.
        let acc = ctx.data(|d| d.get_temp::<f32>(resp.id)).unwrap_or(0.0) + resp.drag_delta().x;
        let swipe = if resp.drag_stopped() { acc } else { 0.0 };
        ctx.data_mut(|d| if resp.dragged() && !resp.drag_stopped() { d.insert_temp(resp.id, acc); } else { d.remove::<f32>(resp.id); });
        let (left, right, esc) = ctx.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight), i.key_pressed(egui::Key::Escape)));
        let bars = !lb.bare;
        let hover = ui.rect_contains_pointer(stage) && bars && n > 1;
        let prev = round_btn(ui, "lb_prev", egui::pos2(stage.left() + 36.0, stage.center().y), ICON_CHEVRON_LEFT, 44.0, hover && k > 0);
        let next = round_btn(ui, "lb_next", egui::pos2(stage.right() - 36.0, stage.center().y), ICON_CHEVRON_RIGHT, 44.0, hover && k + 1 < n);
        if (left || swipe > 60.0 || (prev.clicked() && hover)) && k > 0 {
            k -= 1;
        } else if (right || swipe < -60.0 || (next.clicked() && hover)) && k + 1 < n {
            k += 1;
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
                if !cfg!(any(target_os = "android", target_os = "ios")) && icon(ui, ICON_OPEN_IN_NEW, "Open with another app") {
                    let _ = w::open_path(&f.path);
                }
            });

            // Bottom: Save for statuses, a time line for a playing video.
            let bottom = Rect::from_min_max(egui::pos2(stage.left(), stage.bottom() - 76.0), stage.max);
            if lb.save_to.is_some() || f.kind == "video" {
                p.rect_filled(bottom, 0.0, Color32::from_black_alpha(150));
            }
            let mut b = ui.new_child(egui::UiBuilder::new().max_rect(bottom.shrink2(Vec2::new(16.0, 16.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
            if f.kind == "video" {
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
        app.lightbox.player.reset();
        app.lightbox.k = k;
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
}
