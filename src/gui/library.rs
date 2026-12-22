//! Gallery (files in the download folder) and History (download log), both behind the
//! optional PIN lock.

use eframe::egui::{self, Color32, Margin, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use super::{App, Page, Task, thumbs, widgets as w};
use crate::store::{self, HistoryEntry};
use crate::util::human_bytes;

#[derive(Clone)]
pub struct FileEntry {
    pub path: PathBuf,
    pub kind: &'static str,
    pub size: u64,
    pub modified: i64,
}

#[derive(Default)]
pub struct LibraryState {
    files: Option<Vec<FileEntry>>,
    scanning: Option<Task<Vec<FileEntry>>>,
    filter: usize,
    sort: usize,
    search: String,
    select: bool,
    selected: BTreeSet<PathBuf>,
    confirm_delete: bool,
    history: Option<Vec<HistoryEntry>>,
    h_search: String,
    h_fav: bool,
    h_selected: BTreeSet<String>,
    h_select: bool,
    pin: String,
    pin_error: bool,
    stale: bool,
    drawn_frame: u64,
    albums: Option<Vec<store::Album>>,
    /// Album being viewed; None = all files.
    album: Option<usize>,
    /// Name dialog: (text, album being renamed; None = new album).
    album_name: Option<(String, Option<usize>)>,
    /// Files waiting for the album picker or for a new album to be created.
    pending: Vec<PathBuf>,
    pick_album: bool,
}

impl LibraryState {
    /// Back gesture: closes the top dialog or leaves selection mode. False when nothing was open.
    pub fn back(&mut self) -> bool {
        if self.pick_album || self.album_name.is_some() || self.confirm_delete {
            (self.pick_album, self.album_name, self.confirm_delete) = (false, None, false);
            self.pending.clear();
        } else if self.select || self.h_select {
            (self.select, self.h_select) = (false, false);
            self.selected.clear();
            self.h_selected.clear();
        } else if self.album.is_some() {
            self.album = None;
        } else {
            return false;
        }
        true
    }

    pub fn reset(&mut self) {
        self.files = None;
    }

    /// Rescan on the next Gallery frame, keeping the current list on screen meanwhile.
    pub fn refresh(&mut self) {
        self.stale = true;
    }
}

const FILTERS: [(&str, &str, &str); 5] = [
    ("gallery-filter-all", "All", ""),
    ("gallery-filter-video", "Video", "video"),
    ("gallery-filter-audio", "Audio", "audio"),
    ("gallery-filter-image", "Image", "image"),
    ("gallery-filter-pdf", "PDF", "pdf"),
];
const SORTS: [(&str, &str); 5] =
    [("gallery-sort-newest", "Newest"), ("gallery-sort-oldest", "Oldest"), ("gallery-sort-largest", "Largest"), ("gallery-sort-smallest", "Smallest"), ("gallery-sort-name", "Name")];

pub fn scan(dir: &Path) -> Vec<FileEntry> {
    let mut out = vec![];
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&d) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            let Ok(md) = e.metadata() else { continue };
            if md.is_dir() {
                if depth < 4 {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            let kind = crate::files::media_kind(&p);
            if kind == "file" || p.extension().is_some_and(|e| e == "part") {
                continue;
            }
            let modified = md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as i64).unwrap_or(0);
            out.push(FileEntry { path: p, kind, size: md.len(), modified });
        }
    }
    out
}

/// PIN gate; returns true when the page may be shown.
fn unlocked(app: &mut App, ui: &mut Ui, page: Page) -> bool {
    let Some(lock) = app.cfg.pin.clone() else {
        return true;
    };
    let covered = match lock.scope.as_str() {
        "gallery" => page == Page::Gallery,
        "history" => page == Page::History,
        _ => true,
    };
    if !covered || app.unlocked {
        return true;
    }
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

pub fn gallery(app: &mut App, ui: &mut Ui) {
    if !unlocked(app, ui, Page::Gallery) {
        return;
    }
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let s = &mut app.library;
    if let Some(t) = &s.scanning {
        if let Some(f) = t.take() {
            s.files = Some(f);
            s.scanning = None;
        }
    }
    // Rescan whenever the Gallery is opened again, so files saved from anywhere show up.
    let frame = ctx.cumulative_frame_nr();
    let reopened = frame > s.drawn_frame + 1;
    s.drawn_frame = frame;
    if (s.files.is_none() || s.stale || reopened) && s.scanning.is_none() {
        s.stale = false;
        let dir = app.cfg.download_dir.clone();
        s.scanning = Some(Task::spawn(&ctx, move || scan(&dir)));
    }

    // Toolbar: search, type filter as a segmented control, sort + folder actions.
    let hint = app.tr.t("gallery-search-placeholder", "Search files...");
    w::input(ui, &th, &mut app.library.search, &hint);
    ui.add_space(8.0);
    album_bar(app, ui);
    ui.add_space(8.0);
    let labels: Vec<String> = FILTERS.iter().map(|(k, d, _)| app.tr.t(k, d)).collect();
    if let Some(i) = w::segmented(ui, &th, &labels, app.library.filter, true) {
        app.library.filter = i;
    }
    ui.add_space(4.0);

    let Some(files) = app.library.files.clone() else {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            w::loader(ui, 20.0, th.text2);
            ui.label(RichText::new(format!("Scanning {}…", app.cfg.download_dir.display())).size(12.5).color(th.text2));
        });
        return;
    };
    let q = app.library.search.to_lowercase();
    let kind = FILTERS[app.library.filter].2;
    // shortcut: albums store full paths, so changing the download folder empties them; re-link if users ask.
    let in_album: Option<Vec<PathBuf>> = app.library.album.and_then(|i| albums(app).get(i)).map(|a| a.files.clone());
    let mut list: Vec<FileEntry> = files
        .into_iter()
        .filter(|f| in_album.as_ref().is_none_or(|a| a.contains(&f.path)))
        .filter(|f| kind.is_empty() || f.kind == kind)
        .filter(|f| q.is_empty() || f.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().contains(&q)))
        .collect();
    match app.library.sort {
        1 => list.sort_by_key(|f| f.modified),
        2 => list.sort_by_key(|f| std::cmp::Reverse(f.size)),
        3 => list.sort_by_key(|f| f.size),
        4 => list.sort_by_key(|f| f.path.file_name().map(|n| n.to_ascii_lowercase())),
        _ => list.sort_by_key(|f| std::cmp::Reverse(f.modified)),
    }

    ui.horizontal(|ui| {
        let total: u64 = list.iter().map(|f| f.size).sum();
        ui.label(RichText::new(format!("{} files · {}", list.len(), human_bytes(total))).size(13.0).color(th.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.library.select {
                if w::outlined(ui, &th, "Done").clicked() {
                    app.library.select = false;
                    app.library.selected.clear();
                }
                if w::small_icon_btn(ui, &th, ICON_SELECT_ALL, "Select all", th.text2).clicked() {
                    app.library.selected = list.iter().map(|f| f.path.clone()).collect();
                }
                let n = app.library.selected.len();
                if n > 0 {
                    if let Some(i) = app.library.album {
                        if w::outlined(ui, &th, &format!("Remove {n} from album")).clicked() {
                            let sel = std::mem::take(&mut app.library.selected);
                            albums(app)[i].files.retain(|p| !sel.contains(p));
                            save_albums(app);
                            app.library.select = false;
                        }
                    }
                    if w::outlined(ui, &th, "Add to album").clicked() {
                        app.library.pending = app.library.selected.iter().cloned().collect();
                        app.library.pick_album = true;
                    }
                }
                if n > 0
                    && w::chamfer_button(ui, &th, RichText::new(format!("Delete {n}")).family(super::medium()).color(th.error), th.error.gamma_multiply(0.12), th.error, egui::Stroke::NONE, 0.0)
                        .clicked()
                {
                    app.library.confirm_delete = true;
                }
            } else {
                if w::small_icon_btn(ui, &th, ICON_FOLDER_OPEN, "Open folder", th.text2).clicked() {
                    let _ = std::fs::create_dir_all(&app.cfg.download_dir);
                    let _ = w::open_path(&app.cfg.download_dir);
                }
                if w::small_icon_btn(ui, &th, ICON_REFRESH, "Rescan", th.text2).clicked() {
                    app.library.files = None;
                }
                if !list.is_empty() && w::small_icon_btn(ui, &th, ICON_CHECKLIST, "Select", th.text2).clicked() {
                    app.library.select = true;
                }
                let sort_label = app.tr.t(SORTS[app.library.sort].0, SORTS[app.library.sort].1);
                egui::ComboBox::from_id_salt("gal_sort").selected_text(sort_label).show_ui(ui, |ui| {
                    for (i, (k, d)) in SORTS.iter().enumerate() {
                        ui.selectable_value(&mut app.library.sort, i, app.tr.t(k, d));
                    }
                });
            }
        });
    });
    ui.add_space(6.0);

    if list.is_empty() {
        let filtered = app.library.filter != 0 || !app.library.search.is_empty();
        if app.library.album.is_some() && !filtered {
            w::empty_state(ui, &th, "This album is empty.", "Select files in All files, then choose Add to album.");
            if w::tonal(ui, &th, "Show all files").clicked() {
                app.library.album = None;
            }
        } else if filtered {
            w::empty_state(ui, &th, "Nothing matches.", "No files fit this filter or search.");
            if w::tonal(ui, &th, "Clear filters").clicked() {
                app.library.filter = 0;
                app.library.search.clear();
            }
        } else {
            w::empty_state(ui, &th, &app.tr.t("gallery-empty", "No media found in your Donat folders yet."), &format!("Files saved to {} show up here.", app.cfg.download_dir.display()));
            ui.horizontal(|ui| {
                if w::primary(ui, &th, "Download something").clicked() {
                    app.page = Page::Home;
                }
                if w::outlined(ui, &th, "Change folder").clicked() {
                    app.page = Page::Settings;
                }
            });
        }
    }

    let album_names: Vec<String> = albums(app).iter().map(|a| a.name.clone()).collect();
    let mut menu_add: Option<(Option<usize>, PathBuf)> = None;
    let width = ui.available_width();
    let cols = ((width / 170.0).floor() as usize).clamp(2, 5);
    let gap = 8.0;
    let cw = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    let ch = cw + 40.0;
    for row in list.chunks(cols) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, ch), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        for (c, f) in row.iter().enumerate() {
            let r = Rect::from_min_size(rect.min + Vec2::new(c as f32 * (cw + gap), 0.0), Vec2::new(cw, ch));
            let tr = Rect::from_min_size(r.min, Vec2::splat(cw));
            let resp = ui.interact(r, ui.scope_id().with(("g", &f.path)), Sense::click());
            let src = f.path.to_string_lossy().to_string();
            let tex = matches!(f.kind, "image" | "video").then(|| app.thumbs.get(&src)).flatten();
            match tex {
                Some(t) => thumbs::paint_cover(ui, &t, tr, super::R_SM),
                None => {
                    ui.painter().rect_filled(tr, super::R_SM, th.surface_high);
                    let icon = match f.kind {
                        "audio" => ICON_MUSIC_NOTE,
                        "pdf" => ICON_PICTURE_AS_PDF,
                        "video" => ICON_MOVIE,
                        _ => ICON_IMAGE,
                    };
                    ui.painter().text(tr.center(), egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(36.0, icon.font_family()), th.text2);
                }
            }
            if f.kind == "video" {
                ui.painter().text(
                    tr.right_top() + Vec2::new(-14.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    ICON_PLAY_CIRCLE.codepoint,
                    egui::FontId::new(20.0, ICON_PLAY_CIRCLE.font_family()),
                    Color32::WHITE,
                );
            }
            let name = f.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            let g = ui.painter().layout_no_wrap(crate::util::truncate_title(name, 40), egui::FontId::proportional(12.5), th.text);
            ui.painter().with_clip_rect(Rect::from_min_size(tr.left_bottom(), Vec2::new(cw, 40.0))).galley(tr.left_bottom() + Vec2::new(2.0, 4.0), g, th.text);
            ui.painter().text(tr.left_bottom() + Vec2::new(2.0, 22.0), egui::Align2::LEFT_TOP, human_bytes(f.size), egui::FontId::proportional(11.5), th.text2);
            let sel = app.library.selected.contains(&f.path);
            if app.library.select {
                let cc = tr.right_top() + Vec2::new(-16.0, 16.0);
                ui.painter().rect(
                    Rect::from_center_size(cc, Vec2::splat(18.0)),
                    0.0,
                    if sel { th.primary } else { Color32::from_black_alpha(90) },
                    egui::Stroke::new(1.5, Color32::WHITE),
                    egui::StrokeKind::Inside,
                );
                if sel {
                    ui.painter().rect_stroke(tr, 0.0, egui::Stroke::new(2.0, th.primary), egui::StrokeKind::Inside);
                }
            }
            w::a11y(ui, &th, &resp, egui::Role::Button, name, app.library.select.then_some(sel), 12.0);
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.double_clicked() && !app.library.select {
                app.details.open = None;
                if let Err(e) = w::open_path(&f.path) {
                    app.toast(e, true);
                }
            } else if resp.clicked() {
                if app.library.select {
                    if !app.library.selected.remove(&f.path) {
                        app.library.selected.insert(f.path.clone());
                    }
                } else {
                    // Photos and videos open full screen; other files show their details.
                    let media: Vec<FileEntry> = list.iter().filter(|e| matches!(e.kind, "image" | "video")).map(|e| (*e).clone()).collect();
                    match media.iter().position(|e| e.path == f.path) {
                        Some(i) => app.lightbox.open(media, i, None),
                        None => app.details.show(f.clone(), &ctx),
                    }
                }
            }
            let mut details = false;
            resp.context_menu(|ui| {
                if ui.button("Details").clicked() {
                    details = true;
                }
                if ui.button("Open").clicked() {
                    let _ = w::open_path(&f.path);
                }
                if ui.button("Show in folder").clicked() {
                    let _ = w::reveal(&f.path);
                }
                if ui.button("Copy path").clicked() {
                    w::clipboard_set(&src);
                }
                ui.menu_button("Add to album", |ui| {
                    for (i, name) in album_names.iter().enumerate() {
                        if ui.button(name).clicked() {
                            menu_add = Some((Some(i), f.path.clone()));
                        }
                    }
                    if ui.button("New album…").clicked() {
                        menu_add = Some((None, f.path.clone()));
                    }
                });
            });
            if details {
                app.details.show(f.clone(), &ctx);
            }
        }
        ui.add_space(gap);
    }

    if let Some(f) = std::env::var("DONAT_OPEN_DETAILS").ok().and_then(|n| n.parse::<usize>().ok()).and_then(|n| list.get(n)) {
        if app.details.open.is_none() && app.library.album_name.is_none() {
            app.details.show(f.clone(), &ctx); // screenshot harness
        }
    }
    if let Some(open) = app.details.open.as_ref().map(|f| f.path.clone()) {
        let of: Vec<String> = albums(app).iter().filter(|a| a.files.contains(&open)).map(|a| a.name.clone()).collect();
        if let Some(p) = super::details::modal(app, &ctx, &of) {
            app.library.pending = vec![p];
            app.library.pick_album = true;
        }
    }
    match menu_add {
        Some((Some(i), p)) => add_to_album(app, i, vec![p]),
        Some((None, p)) => {
            app.library.pending = vec![p];
            app.library.album_name = Some((String::new(), None));
        }
        None => {}
    }
    album_dialogs(app, &ctx);

    if app.library.confirm_delete {
        let n = app.library.selected.len();
        let mut done = None;
        egui::Modal::new(egui::Id::unique("gal_del")).frame(egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin::same(24))).show(&ctx, |ui| {
            ui.label(RichText::new(format!("Delete {n} files?")).size(24.0).family(super::display()));
            ui.label(RichText::new("They are removed from disk permanently.").color(th.text2));
            ui.horizontal(|ui| {
                if w::outlined(ui, &th, "Cancel").clicked() {
                    done = Some(false);
                }
                if w::chamfer_button(ui, &th, RichText::new("Delete").family(super::medium()).color(Color32::WHITE), th.error, Color32::WHITE, egui::Stroke::NONE, 80.0).clicked() {
                    done = Some(true);
                }
            });
        });
        if let Some(yes) = done {
            app.library.confirm_delete = false;
            if yes {
                let mut fails = 0;
                for p in std::mem::take(&mut app.library.selected) {
                    if std::fs::remove_file(&p).is_err() {
                        fails += 1;
                    }
                }
                app.library.select = false;
                app.library.files = None;
                app.toast(if fails == 0 { format!("Deleted {n} files") } else { format!("{fails} files could not be deleted") }, fails > 0);
            }
        }
    }
}

fn albums(app: &mut App) -> &mut Vec<store::Album> {
    app.library.albums.get_or_insert_with(store::load_albums)
}

fn save_albums(app: &mut App) {
    if let Err(e) = store::save_albums(albums(app)) {
        app.toast(format!("Couldn't save albums: {e}"), true);
    }
}

fn add_to_album(app: &mut App, i: usize, paths: Vec<PathBuf>) {
    let n = albums(app)[i].add(paths);
    let name = albums(app)[i].name.clone();
    save_albums(app);
    app.library.select = false;
    app.library.selected.clear();
    app.toast(if n == 0 { format!("Already in {name}") } else { format!("Added {n} to {name}") }, false);
}

/// "All files", one chip per album (right-click to rename or delete), and "New album".
fn album_bar(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let chips: Vec<(String, usize)> = albums(app).iter().map(|a| (a.name.clone(), a.files.len())).collect();
    if app.library.album.is_some_and(|i| i >= chips.len()) {
        app.library.album = None;
    }
    let mut delete = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        if w::chip(ui, &th, "All files", app.library.album.is_none()).clicked() {
            app.library.album = None;
        }
        for (i, (name, n)) in chips.iter().enumerate() {
            let r = w::chip(ui, &th, &format!("{name}  {n}"), app.library.album == Some(i)).on_hover_text("Right-click to rename or delete");
            if r.clicked() {
                app.library.album = Some(i);
            }
            r.context_menu(|ui| {
                if ui.button("Rename").clicked() {
                    app.library.album_name = Some((name.clone(), Some(i)));
                }
                if ui.button("Delete album (keeps files)").clicked() {
                    delete = Some(i);
                }
            });
        }
        let job = w::icon_label(ICON_ADD, "New album", th.text2);
        if ui.add(egui::Button::new(job).frame(false).min_size(Vec2::new(0.0, 38.0))).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            app.library.pending.clear();
            app.library.album_name = Some((String::new(), None));
        }
    });
    if let Some(i) = delete {
        let a = albums(app).remove(i);
        save_albums(app);
        app.library.album = None;
        app.toast(format!("Deleted album {}. Its files are still in the Gallery.", a.name), false);
    }
}

/// Album name dialog (new or rename) and the "Add to album" picker.
fn album_dialogs(app: &mut App, ctx: &egui::Context) {
    let th = app.theme;
    let frame = egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin::same(24));
    if let Some((mut text, rename)) = app.library.album_name.take() {
        let mut done = None;
        let r = egui::Modal::new(egui::Id::unique("album_name")).frame(frame).show(ctx, |ui| {
            ui.set_width(ctx.content_rect().width().min(420.0) - 48.0);
            ui.label(RichText::new(if rename.is_some() { "Rename album" } else { "New album" }).size(24.0).family(super::display()));
            ui.add_space(8.0);
            let resp = w::input(ui, &th, &mut text, "Album name");
            resp.request_focus();
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if w::outlined(ui, &th, "Cancel").clicked() {
                    done = Some(false);
                }
                if (w::primary(ui, &th, if rename.is_some() { "Rename" } else { "Create" }).clicked() || enter) && !text.trim().is_empty() {
                    done = Some(true);
                }
            });
        });
        match done {
            Some(true) => {
                let name = text.trim().to_string();
                match rename {
                    Some(i) => {
                        albums(app)[i].name = name;
                        save_albums(app);
                    }
                    None => {
                        albums(app).push(store::Album { name, files: vec![] });
                        let i = albums(app).len() - 1;
                        let pending = std::mem::take(&mut app.library.pending);
                        if pending.is_empty() {
                            save_albums(app);
                            app.library.album = Some(i);
                        } else {
                            add_to_album(app, i, pending);
                        }
                    }
                }
            }
            Some(false) => app.library.pending.clear(),
            None if r.should_close() => app.library.pending.clear(),
            None => app.library.album_name = Some((text, rename)),
        }
    }
    if app.library.pick_album {
        let names: Vec<(String, usize)> = albums(app).iter().map(|a| (a.name.clone(), a.files.len())).collect();
        let n = app.library.pending.len();
        let mut pick = None;
        let mut close = false;
        let r = egui::Modal::new(egui::Id::unique("album_pick")).frame(frame).show(ctx, |ui| {
            ui.set_width(ctx.content_rect().width().min(420.0) - 48.0);
            ui.label(RichText::new(format!("Add {n} to album")).size(24.0).family(super::display()));
            ui.add_space(8.0);
            egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                for (i, (name, count)) in names.iter().enumerate() {
                    let job = w::icon_label(ICON_PHOTO_LIBRARY, &format!("{name}  ·  {count}"), th.text);
                    if ui.add(egui::Button::new(job).frame(false).min_size(Vec2::new(ui.available_width(), 40.0))).clicked() {
                        pick = Some(Some(i));
                    }
                }
                let job = w::icon_label(ICON_ADD, "New album…", th.text2);
                if ui.add(egui::Button::new(job).frame(false).min_size(Vec2::new(ui.available_width(), 40.0))).clicked() {
                    pick = Some(None);
                }
            });
            ui.add_space(8.0);
            if w::outlined(ui, &th, "Cancel").clicked() {
                close = true;
            }
        });
        match pick {
            Some(Some(i)) => {
                app.library.pick_album = false;
                let pending = std::mem::take(&mut app.library.pending);
                add_to_album(app, i, pending);
            }
            Some(None) => {
                app.library.pick_album = false;
                app.library.album_name = Some((String::new(), None));
            }
            None if close || r.should_close() => {
                app.library.pick_album = false;
                app.library.pending.clear();
            }
            None => {}
        }
    }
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
