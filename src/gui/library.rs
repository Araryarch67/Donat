//! History (download log) and the optional PIN lock it shares with the Gallery.

use eframe::egui::{self, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::BTreeSet;
use std::path::Path;

use super::{App, Page, thumbs, widgets as w};
use crate::store::{self, HistoryEntry};
use crate::util::human_bytes;

#[derive(Default)]
pub struct LibraryState {
    history: Option<Vec<HistoryEntry>>,
    h_search: String,
    h_fav: bool,
    h_selected: BTreeSet<String>,
    h_select: bool,
    pin: String,
    pin_error: bool,
}

impl LibraryState {
    /// Back gesture: leaves selection mode. False when nothing was open.
    pub fn back(&mut self) -> bool {
        self.h_selected.clear();
        std::mem::take(&mut self.h_select)
    }
}

/// The PIN lock hides `page` right now.
pub fn locked(app: &App, page: Page) -> bool {
    app.cfg.pin.as_ref().is_some_and(|l| match l.scope.as_str() {
        "gallery" => page == Page::Gallery,
        "history" => page == Page::History,
        _ => true,
    }) && !app.unlocked
}

/// PIN gate; returns true when the page may be shown.
pub fn unlocked(app: &mut App, ui: &mut Ui, page: Page) -> bool {
    let Some(lock) = app.cfg.pin.clone().filter(|_| locked(app, page)) else {
        return true;
    };
    let th = app.theme;
    ui.add_space(40.0);
    ui.vertical_centered(|ui| {
        ui.label(ICON_LOCK.outlined().rich_text().size(48.0).color(th.primary));
        ui.label(RichText::new(app.t("label-privacy-lock", "Privacy Lock")).size(super::TYPE_HEADING).family(super::medium()));
        ui.add_space(8.0);
        ui.allocate_ui(Vec2::new(220.0, 48.0), |ui| {
            let r = w::input(ui, &th, &mut app.library.pin, "PIN");
            let r = r.on_hover_text("Enter PIN");
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                try_unlock(app, &lock);
            }
        });
        if app.library.pin_error {
            ui.label(RichText::new("Wrong PIN").color(th.error));
        }
        if w::primary(ui, &th, "Unlock").clicked() {
            try_unlock(app, &lock);
        }
    });
    false
}

fn try_unlock(app: &mut App, lock: &store::PinLock) {
    app.unlocked = store::check_pin(lock, app.library.pin.trim());
    app.library.pin_error = !app.unlocked;
    app.library.pin.clear();
}

pub fn history(app: &mut App, ui: &mut Ui) {
    if !unlocked(app, ui, Page::History) {
        return;
    }
    let th = app.theme;
    if app.library.history.is_none() || app.jobs.active() > 0 {
        app.library.history = Some(store::load_history());
    }
    let hist = app.library.history.clone().unwrap_or_default();
    if hist.is_empty() {
        w::empty_state(ui, &th, &app.tr.t("history-empty", "No history yet."), "Every finished download is listed here, newest first.");
        if w::primary(ui, &th, "Download something").clicked() {
            app.page = Page::Home;
        }
        return;
    }

    // Summary: three figures in a hairline strip.
    let st = store::stats(&hist);
    let favs = hist.iter().filter(|e| e.favorite).count();
    w::stat_strip(ui, &th, &[(st.total.to_string(), "downloads"), (human_bytes(st.total_bytes), "on disk"), (favs.to_string(), "favorites")]);
    ui.add_space(16.0);

    // Toolbar: search, then All/Favorites and Select.
    w::input(ui, &th, &mut app.library.h_search, "Search titles or platforms");
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let tabs = [format!("All  {}", hist.len()), format!("Favorites  {favs}")];
        if let Some(i) = w::segmented(ui, &th, &tabs, app.library.h_fav as usize, false) {
            app.library.h_fav = i == 1;
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.library.h_select {
                if w::outlined(ui, &th, "Done").clicked() {
                    app.library.h_select = false;
                    app.library.h_selected.clear();
                }
                let n = app.library.h_selected.len();
                if n > 0
                    && w::chamfer_button(ui, &th, RichText::new(format!("Remove {n}")).family(super::medium()).color(th.error), th.error.gamma_multiply(0.12), th.error, egui::Stroke::NONE, 0.0)
                        .clicked()
                {
                    let sel = std::mem::take(&mut app.library.h_selected);
                    let _ = store::update_history(|h| h.retain(|e| !sel.contains(&e.id)));
                    app.library.history = None;
                    app.library.h_select = false;
                }
            } else if w::outlined(ui, &th, "Select").clicked() {
                app.library.h_select = true;
            }
        });
    });

    let q = app.library.h_search.to_lowercase();
    let list: Vec<&HistoryEntry> =
        hist.iter().filter(|e| !app.library.h_fav || e.favorite).filter(|e| q.is_empty() || e.title.to_lowercase().contains(&q) || e.platform.to_lowercase().contains(&q)).collect();
    if list.is_empty() {
        let (title, desc) =
            if app.library.h_fav && q.is_empty() { ("No favorites yet.", "Tap the heart on a download to keep it here.") } else { ("Nothing matches.", "Try another word, or clear the search.") };
        w::empty_state(ui, &th, title, desc);
        if !q.is_empty() && w::tonal(ui, &th, "Clear search").clicked() {
            app.library.h_search.clear();
        }
        return;
    }

    // Day-grouped list with hairline rules, no cards.
    let today = chrono::Local::now().date_naive();
    let mut last_day = None;
    let mut changed = false;
    for e in list.into_iter().take(500) {
        let when = chrono::DateTime::from_timestamp_millis(e.timestamp).map(|d| d.with_timezone(&chrono::Local));
        let day = when.map(|d| d.date_naive());
        if day != last_day {
            last_day = day;
            let label = match day {
                Some(d) if d == today => "Today".to_string(),
                Some(d) if today.pred_opt() == Some(d) => "Yesterday".to_string(),
                Some(d) => d.format("%d %B %Y").to_string(),
                None => "Earlier".to_string(),
            };
            ui.add_space(18.0);
            ui.label(RichText::new(label).size(13.0).color(th.text2));
            ui.add_space(2.0);
            let r = ui.available_rect_before_wrap();
            ui.painter().hline(r.x_range(), r.top(), egui::Stroke::new(1.0, th.outline));
        }
        let exists = Path::new(&e.path).exists();
        let platform = crate::platform::Platform::from_id(&e.platform).or_else(|| crate::platform::ALL.into_iter().find(|p| p.name().eq_ignore_ascii_case(&e.platform)));
        let bg = ui.painter().add(egui::Shape::Noop);
        ui.add_space(10.0);
        let row = ui.horizontal(|ui| {
            if app.library.h_select {
                let mut sel = app.library.h_selected.contains(&e.id);
                if ui.checkbox(&mut sel, "").changed() {
                    if sel {
                        app.library.h_selected.insert(e.id.clone());
                    } else {
                        app.library.h_selected.remove(&e.id);
                    }
                }
            }
            let (r, _) = ui.allocate_exact_size(Vec2::splat(48.0), Sense::hover());
            let src = e.thumbnail.clone().filter(|t| !t.is_empty()).or_else(|| (exists && crate::files::media_kind(Path::new(&e.path)) == "image").then(|| e.path.clone()));
            match src.as_deref().and_then(|s| app.thumbs.get(s)) {
                Some(t) => thumbs::paint_cover(ui, &t, r, 0),
                None => {
                    ui.painter().rect_filled(r, 0.0, th.surface_high);
                    let icon = match e.kind.as_str() {
                        "audio" => ICON_MUSIC_NOTE,
                        "image" => ICON_IMAGE,
                        _ => ICON_MOVIE,
                    }
                    .outlined();
                    ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(20.0, icon.font_family()), th.text2);
                }
            }
            ui.add_space(4.0);
            ui.vertical(|ui| {
                ui.set_max_width(ui.available_width() - 100.0);
                ui.spacing_mut().item_spacing.y = 3.0;
                ui.add(egui::Label::new(RichText::new(&e.title).family(super::medium()).size(super::TYPE_BODY).color(th.text)).truncate());
                // Set before the row exists: the row takes its height from interact_size.
                ui.spacing_mut().interact_size.y = 16.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if let Some(p) = platform {
                        let (lr, _) = ui.allocate_exact_size(Vec2::splat(13.0), Sense::hover());
                        w::paint_logo(ui, lr, p, th.text2);
                    }
                    // One truncated line, so narrow screens cut it instead of running under the menu.
                    let name = platform.map(|p| p.name().to_string()).unwrap_or_else(|| e.platform.clone());
                    let time = when.map(|d| d.format("%H:%M").to_string()).unwrap_or_default();
                    let font = egui::FontId::proportional(12.5);
                    let mut job = egui::text::LayoutJob::default();
                    job.append(&format!("{name}  ·  {}  ·  {time}", human_bytes(e.size)), 0.0, egui::TextFormat::simple(font.clone(), th.text2));
                    if !exists {
                        job.append("  ·  file missing", 0.0, egui::TextFormat::simple(font, th.error));
                    }
                    ui.add(egui::Label::new(job).truncate());
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Frameless menu trigger, like the other icon buttons.
                ui.visuals_mut().widgets.inactive.weak_bg_fill = egui::Color32::TRANSPARENT;
                ui.menu_button(ICON_MORE_VERT.outlined().rich_text().size(19.0).color(th.text2), |ui| {
                    if exists && ui.button("Open").clicked() {
                        let _ = w::open_path(Path::new(&e.path));
                    }
                    if exists && ui.button("Show in folder").clicked() {
                        let _ = w::reveal(Path::new(&e.path));
                    }
                    if !e.source_url.is_empty() && ui.button("Copy source link").clicked() {
                        w::clipboard_set(&e.source_url);
                    }
                    if !e.source_url.is_empty() && ui.button("Download again").clicked() {
                        app.home.input = e.source_url.clone();
                        app.page = Page::Home;
                    }
                    if ui.button("Remove from history").clicked() {
                        let id = e.id.clone();
                        let _ = store::update_history(|h| h.retain(|x| x.id != id));
                        changed = true;
                    }
                });
                if exists && w::small_icon_btn(ui, &th, ICON_OPEN_IN_NEW, "Open", th.text2).clicked() {
                    let _ = w::open_path(Path::new(&e.path));
                }
                let fav = if e.favorite { ICON_FAVORITE.filled() } else { ICON_FAVORITE.outlined() };
                if w::small_icon_btn(ui, &th, fav, if e.favorite { "Unfavorite" } else { "Favorite" }, if e.favorite { th.text } else { th.text2 }).clicked() {
                    let id = e.id.clone();
                    let _ = store::update_history(|h| h.iter_mut().filter(|x| x.id == id).for_each(|x| x.favorite = !x.favorite));
                    changed = true;
                }
            });
        });
        // Hover tint goes under the row (placeholder shape); hairline under each row.
        let r = row.response.rect;
        if ui.rect_contains_pointer(r) {
            ui.painter().set(bg, egui::epaint::RectShape::filled(r.expand2(Vec2::new(6.0, 10.0)), 0.0, th.surface_high.gamma_multiply(0.6)));
        }
        ui.painter().hline(r.x_range(), r.bottom() + 10.0, egui::Stroke::new(1.0, th.outline));
        ui.add_space(10.0);
    }
    if changed {
        app.library.history = None;
    }
}
