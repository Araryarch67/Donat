//! Choosing files and folders. Desktops use the system dialog. Phones have none Donat can call
//! (Android's picker answers through onActivityResult, which a native app never receives), so
//! they get an in-app browser over shared storage. Either way the caller asks with `request` and
//! collects the answer with `take`, which on phones arrives a few frames later.

use super::{App, widgets as w};
use eframe::egui::{self, RichText, Sense, Vec2};
use egui_material_icons::icons::*;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq)]
pub enum Mode {
    File,
    Files,
    Folder,
}

#[derive(Default)]
pub struct PickerState {
    #[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
    open: Option<Open>,
    done: Option<(&'static str, Vec<PathBuf>)>,
}

#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
struct Open {
    key: &'static str,
    mode: Mode,
    exts: Vec<String>,
    dir: PathBuf,
    chosen: Vec<PathBuf>,
    /// Listing of `dir`, read once per folder: a camera folder holds thousands of files.
    listed: Option<(PathBuf, Vec<PathBuf>, Vec<PathBuf>)>,
}

impl PickerState {
    /// Asks for a file, files or a folder. `key` names the asker; `take` with the same key gets it.
    pub fn request(&mut self, key: &'static str, mode: Mode, exts: &[&str]) {
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            let mut d = rfd::FileDialog::new();
            if !exts.is_empty() {
                d = d.add_filter("Files", exts);
            }
            let got = match mode {
                Mode::File => d.pick_file().into_iter().collect(),
                Mode::Files => d.pick_files().unwrap_or_default(),
                Mode::Folder => d.pick_folder().into_iter().collect(),
            };
            self.done = Some((key, got));
        }
        #[cfg(any(target_os = "android", target_os = "ios"))]
        {
            let start = if mode == Mode::Folder { storage_root().join("Download") } else { start_dir() };
            let dir = self.open.take().map(|o| o.dir).filter(|d| d.is_dir() && mode != Mode::Folder).unwrap_or(start);
            self.open = Some(Open { key, mode, exts: exts.iter().map(|e| e.to_lowercase()).collect(), dir, chosen: vec![], listed: None });
        }
    }

    /// The paths chosen for `key`, once. Empty when the person cancelled.
    pub fn take(&mut self, key: &str) -> Option<Vec<PathBuf>> {
        if self.done.as_ref().is_some_and(|d| d.0 == key) {
            return self.done.take().map(|d| d.1).filter(|v| !v.is_empty());
        }
        None
    }

    /// Back button: closes the picker without choosing.
    pub fn back(&mut self) -> bool {
        self.open.take().is_some()
    }
}

fn storage_root() -> PathBuf {
    PathBuf::from(if cfg!(target_os = "android") { "/storage/emulated/0" } else { "." })
}

#[cfg_attr(not(any(target_os = "android", target_os = "ios")), allow(dead_code))]
fn start_dir() -> PathBuf {
    let camera = storage_root().join("DCIM/Camera");
    if camera.is_dir() { camera } else { storage_root() }
}

/// Shortcuts shown above the listing, when they exist on this phone.
fn places() -> Vec<(&'static str, PathBuf)> {
    let r = storage_root();
    let wa = r.join("Android/media/com.whatsapp/WhatsApp/Media");
    [
        ("Camera", r.join("DCIM/Camera")),
        ("Pictures", r.join("Pictures")),
        ("Download", r.join("Download")),
        ("Screenshots", r.join("Pictures/Screenshots")),
        ("WhatsApp", wa.join("WhatsApp Images")),
        ("Phone", r.clone()),
    ]
    .into_iter()
    .filter(|(_, p)| p.is_dir())
    .collect()
}

/// Folders (A–Z), then matching files (newest first). Hidden entries are left out.
fn list(dir: &Path, exts: &[String], files: bool) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let (mut dirs, mut found) = (vec![], vec![]);
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.file_name().and_then(|n| n.to_str()).is_none_or(|n| n.starts_with('.')) {
            continue;
        }
        if p.is_dir() {
            dirs.push(p);
        } else if files {
            let ext = p.extension().and_then(|x| x.to_str()).unwrap_or("").to_lowercase();
            if exts.is_empty() || exts.contains(&ext) {
                let t = e.metadata().and_then(|m| m.modified()).ok();
                found.push((t, p));
            }
        }
    }
    dirs.sort_by_key(|p| p.file_name().map(|n| n.to_string_lossy().to_lowercase()));
    found.sort_by(|a, b| b.0.cmp(&a.0));
    (dirs, found.into_iter().map(|f| f.1).collect())
}

/// Draws the phone picker while one is open. Call once per frame.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let Some(open) = app.picker.open.as_mut() else { return };
    let th = app.theme;
    let (mode, key) = (open.mode, open.key);
    let mut finish: Option<Vec<PathBuf>> = None;
    let mut go: Option<PathBuf> = None;
    let images = open.exts.iter().any(|e| matches!(e.as_str(), "jpg" | "jpeg" | "png" | "webp"));
    let screen = ctx.content_rect();
    egui::Modal::new(egui::Id::unique("donat_picker"))
        .frame(egui::Frame::new().fill(th.bg).inner_margin(egui::Margin::same(16)))
        .show(ctx, |ui| {
            ui.set_width(screen.width() - 32.0);
            ui.set_height(screen.height() - 32.0);
            ui.horizontal(|ui| {
                if w::icon_btn(ui, &th, ICON_CLOSE, "Cancel").clicked() {
                    finish = Some(vec![]);
                }
                let title = match mode {
                    Mode::Folder => "Choose a folder",
                    Mode::Files => "Choose files",
                    Mode::File => "Choose a file",
                };
                ui.label(RichText::new(title).size(super::TYPE_BODY + 2.0).family(super::medium()).color(th.text));
            });
            ui.add_space(8.0);
            #[cfg(target_os = "android")]
            if !crate::android::has_storage_access() {
                w::empty_state(ui, &th, "Allow access to your files", "Turn on \"Allow access to manage all files\" for Donat, then come back to pick photos and files.");
                if w::primary_icon(ui, &th, ICON_FOLDER_OPEN, "Allow access").clicked() {
                    crate::android::request_storage_access();
                }
                ctx.request_repaint_after(std::time::Duration::from_secs(1));
                return;
            }
            // Shortcuts, then where we are with a way up.
            ui.horizontal_wrapped(|ui| {
                for (name, p) in places() {
                    if ui.selectable_label(open.dir == p, name).clicked() {
                        go = Some(p);
                    }
                }
            });
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                let up = open.dir.parent().filter(|_| open.dir != storage_root()).map(Path::to_path_buf);
                if ui.add_enabled(up.is_some(), egui::Button::new(ICON_ARROW_UPWARD.outlined().rich_text())).on_hover_text("Up").clicked() {
                    go = up;
                }
                let shown = open.dir.strip_prefix(storage_root()).map(|p| format!("/{}", p.display())).unwrap_or_else(|_| open.dir.display().to_string());
                ui.add(egui::Label::new(RichText::new(shown).monospace().size(12.5).color(th.text2)).truncate());
            });
            ui.separator();
            if open.listed.as_ref().is_none_or(|l| l.0 != open.dir) {
                let (d, f) = list(&open.dir, &open.exts, mode != Mode::Folder);
                open.listed = Some((open.dir.clone(), d, f));
            }
            let (_, dirs, files) = open.listed.clone().unwrap_or_default();
            let footer = if mode == Mode::File { 0.0 } else { 56.0 };
            egui::ScrollArea::vertical().max_height(ui.available_height() - footer).auto_shrink([false, false]).show(ui, |ui| {
                for d in &dirs {
                    let name = d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let r = ui.add(egui::Button::new(format!("{}  {name}", ICON_FOLDER.codepoint)).frame(false).min_size(Vec2::new(ui.available_width(), 40.0)));
                    if r.clicked() {
                        go = Some(d.clone());
                    }
                }
                if dirs.is_empty() && files.is_empty() {
                    ui.add_space(24.0);
                    ui.label(RichText::new(if mode == Mode::Folder { "No folders inside." } else { "Nothing here." }).color(th.text2));
                }
                if files.is_empty() {
                    return;
                }
                ui.add_space(8.0);
                if images {
                    // Photo grid, 3 to 5 across.
                    let cols = ((ui.available_width() / 110.0).floor() as usize).clamp(3, 5);
                    let gap = 4.0;
                    let cell = (ui.available_width() - gap * (cols as f32 - 1.0)) / cols as f32;
                    for row in files.chunks(cols) {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = gap;
                            for f in row {
                                let (r, resp) = ui.allocate_exact_size(Vec2::splat(cell), Sense::click());
                                if ui.is_rect_visible(r) {
                                    match app.thumbs.get(&f.to_string_lossy()) {
                                        Some(t) => super::thumbs::paint_cover(ui, &t, r, 0),
                                        None => {
                                            // No preview (e.g. AVIF on a phone without ffmpeg): show the name.
                                            ui.painter().rect_filled(r, 0.0, th.surface_high);
                                            let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                                            let g = ui.painter().layout(name, egui::FontId::proportional(11.0), th.text2, r.width() - 12.0);
                                            ui.painter().galley(r.center() - g.size() / 2.0, g, th.text2);
                                        }
                                    }
                                }
                                let picked = open.chosen.contains(f);
                                if picked {
                                    ui.painter().rect_stroke(r.shrink(1.5), 0.0, egui::Stroke::new(3.0, th.primary), egui::StrokeKind::Inside);
                                    ui.painter().text(r.right_top() + Vec2::new(-14.0, 14.0), egui::Align2::CENTER_CENTER, ICON_CHECK_CIRCLE.codepoint, egui::FontId::new(20.0, ICON_CHECK_CIRCLE.font_family()), th.primary);
                                }
                                if resp.clicked() {
                                    toggle(open, f, &mut finish);
                                }
                            }
                        });
                        ui.add_space(gap);
                    }
                } else {
                    for f in &files {
                        let name = f.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                        let picked = open.chosen.contains(f);
                        let icon = if picked { ICON_CHECK_CIRCLE } else { ICON_DESCRIPTION };
                        if ui.add(egui::Button::new(format!("{}  {name}", icon.codepoint)).frame(false).min_size(Vec2::new(ui.available_width(), 40.0))).clicked() {
                            toggle(open, f, &mut finish);
                        }
                    }
                }
            });
            match mode {
                Mode::Folder => {
                    ui.add_space(8.0);
                    if w::primary_icon(ui, &th, ICON_CHECK, "Use this folder").clicked() {
                        finish = Some(vec![open.dir.clone()]);
                    }
                }
                Mode::Files => {
                    ui.add_space(8.0);
                    let n = open.chosen.len();
                    if ui.add_enabled(n > 0, egui::Button::new(format!("Add {n}"))).clicked() {
                        finish = Some(std::mem::take(&mut open.chosen));
                    }
                }
                Mode::File => {}
            }
        });
    if let Some(d) = go {
        open.dir = d;
    }
    if let Some(v) = finish {
        app.picker.open = None;
        app.picker.done = Some((key, v));
    }
}

/// One file: done at once. Several: tap toggles.
fn toggle(open: &mut Open, f: &Path, finish: &mut Option<Vec<PathBuf>>) {
    if open.mode == Mode::File {
        *finish = Some(vec![f.to_path_buf()]);
    } else if let Some(i) = open.chosen.iter().position(|c| c == f) {
        open.chosen.remove(i);
    } else {
        open.chosen.push(f.to_path_buf());
    }
}
