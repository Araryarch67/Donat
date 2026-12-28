//! Gallery: every photo and video on the device (mode All) or only what Donat saved (mode Donat)
//! as a grid grouped by day, with folders and the user's own albums. Long-press or Select picks several files.

use super::{App, Form, Page, Task, thumbs, widgets as w};
use crate::store;
use crate::util::human_bytes;
use eframe::egui::{self, Color32, Margin, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

#[derive(Clone, PartialEq, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub kind: &'static str,
    pub size: u64,
    /// When it was taken or last changed, in Unix milliseconds.
    pub modified: i64,
    /// Video length, 0 when unknown.
    pub secs: u32,
}

/// What the grid shows.
#[derive(Clone, PartialEq, Default)]
enum Place {
    #[default]
    All,
    Folders,
    Folder(PathBuf),
    Album(usize),
    Kind(&'static str),
}

/// One run of tiles under a heading.
#[derive(Debug, PartialEq)]
struct Group {
    label: String,
    from: usize,
    to: usize,
}

struct View {
    key: (u64, Place, usize, usize, String),
    list: Arc<Vec<FileEntry>>,
    groups: Vec<Group>,
    bytes: u64,
}

struct Folder {
    path: PathBuf,
    name: String,
    count: usize,
    cover: FileEntry,
}

#[derive(Default)]
pub struct GalleryState {
    files: Option<Arc<Vec<FileEntry>>>,
    folders: Vec<Folder>,
    /// Grows whenever files or albums change, so the cached view is rebuilt.
    rev: u64,
    /// The running scan and the mode it is for.
    scanning: Option<(bool, Task<Vec<FileEntry>>)>,
    stale: bool,
    drawn_frame: u64,
    focused: bool,
    /// Android has not let Donat see the phone's photos yet.
    #[cfg(target_os = "android")]
    denied: bool,
    place: Place,
    /// 0 all, 1 photos, 2 videos.
    filter: usize,
    sort: usize,
    /// Search text while the search field is open.
    search: Option<String>,
    view: Option<View>,
    /// Columns added (or removed) by pinching the grid.
    zoom: i32,
    pinch: f32,
    scrolled: Option<(f32, f64)>,
    pub select: bool,
    selected: BTreeSet<PathBuf>,
    /// Files waiting for the user to confirm deleting them.
    deleting: Vec<PathBuf>,
    albums: Option<Vec<store::Album>>,
    /// Name dialog: (text, album being renamed; None = new album).
    album_name: Option<(String, Option<usize>)>,
    /// Files waiting for the album picker or for a new album to be created.
    pending: Vec<PathBuf>,
    pick_album: bool,
}

impl GalleryState {
    /// Closes the top dialog. These sit above the viewer.
    pub fn back_dialog(&mut self) -> bool {
        let open = self.pick_album || self.album_name.is_some() || !self.deleting.is_empty();
        if open {
            (self.pick_album, self.album_name) = (false, None);
            self.deleting.clear();
            self.pending.clear();
        }
        open
    }

    /// Leaves selection, then search, then the open folder. False when nothing was open.
    pub fn back(&mut self) -> bool {
        if self.select {
            self.end_select();
        } else if self.search.is_some() {
            self.search = None;
        } else if self.place != Place::All {
            self.place = if self.place == Place::Folders { Place::All } else { Place::Folders };
        } else {
            return false;
        }
        true
    }

    /// Rescan on the next Gallery frame, keeping the current list on screen meanwhile.
    pub fn refresh(&mut self) {
        self.stale = true;
    }

    fn end_select(&mut self) {
        self.select = false;
        self.selected.clear();
    }

    fn set_files(&mut self, files: Vec<FileEntry>) {
        if self.files.as_ref().is_some_and(|f| **f == files) {
            return;
        }
        self.folders = folders(&files);
        self.files = Some(Arc::new(files));
        self.rev += 1;
    }

    /// Screenshot harness: folders | select | search.
    pub fn debug(&mut self, what: &str) {
        match what {
            "folders" => self.place = Place::Folders,
            "select" => self.select = true,
            "search" => self.search = Some(String::new()),
            _ => {}
        }
    }
}

const SORTS: [(&str, &str); 5] =
    [("gallery-sort-newest", "Newest"), ("gallery-sort-oldest", "Oldest"), ("gallery-sort-largest", "Largest"), ("gallery-sort-smallest", "Smallest"), ("gallery-sort-name", "Name")];

fn millis(md: &std::fs::Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as i64)
}

/// The entry for one file on disk.
pub fn entry(path: PathBuf) -> FileEntry {
    let md = std::fs::metadata(&path).ok();
    FileEntry { kind: crate::files::media_kind(&path), size: md.as_ref().map_or(0, |m| m.len()), modified: md.as_ref().map_or(0, millis), secs: 0, path }
}

/// The photos and videos next to `p`, newest first, and where `p` is among them.
pub fn siblings(p: &Path) -> (Vec<FileEntry>, usize) {
    let mut v: Vec<FileEntry> = std::fs::read_dir(p.parent().unwrap_or(p)).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| matches!(crate::files::media_kind(p), "image" | "video")).map(entry).collect();
    v.sort_by_key(|f| std::cmp::Reverse(f.modified));
    match v.iter().position(|f| f.path == p) {
        Some(i) => (v, i),
        None => (vec![entry(p.to_path_buf())], 0),
    }
}

fn scan(dir: &Path) -> Vec<FileEntry> {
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
            if kind == "file" {
                continue;
            }
            out.push(FileEntry { path: p, kind, size: md.len(), modified: millis(&md), secs: 0 });
        }
    }
    out
}

/// Lines from Android's media index: path, i or v, bytes, date (ms), length (ms).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn parse_index(s: &str) -> Vec<FileEntry> {
    s.lines()
        .filter_map(|l| {
            let mut c = l.split('\t');
            let path = PathBuf::from(c.next()?);
            let kind = if c.next()? == "v" { "video" } else { "image" };
            let mut n = || c.next()?.parse::<i64>().ok();
            Some(FileEntry { path, kind, size: n()?.max(0) as u64, modified: n()?, secs: (n()?.max(0) as u32).div_ceil(1000) })
        })
        .collect()
}

/// Where computers keep photos and videos. Folders inside another one of these are left out.
#[cfg(not(target_os = "android"))]
fn media_dirs() -> Vec<PathBuf> {
    outermost([dirs::picture_dir(), dirs::video_dir(), dirs::download_dir(), dirs::desktop_dir()].into_iter().flatten().collect(), dirs::home_dir().as_deref())
}

/// Drops repeats, folders inside another in the list, and `home` itself: a system without, say,
/// a Pictures folder may answer with the whole home folder.
#[cfg_attr(target_os = "android", allow(dead_code))]
fn outermost(mut dirs: Vec<PathBuf>, home: Option<&Path>) -> Vec<PathBuf> {
    dirs.retain(|d| Some(d.as_path()) != home);
    dirs.sort();
    let mut out: Vec<PathBuf> = vec![];
    for d in dirs {
        if !out.iter().any(|o| d.starts_with(o)) {
            out.push(d);
        }
    }
    out
}

/// What Donat saved, newest first: its folder, and downloads that went to another folder before.
fn collect_donat(dir: &Path) -> Vec<FileEntry> {
    let mut out = scan(dir);
    let seen: HashSet<PathBuf> = out.iter().map(|f| f.path.clone()).collect();
    let earlier: HashSet<PathBuf> = store::load_history().into_iter().map(|h| PathBuf::from(h.path)).filter(|p| !seen.contains(p) && p.is_file()).collect();
    out.extend(earlier.into_iter().map(entry).filter(|f| f.kind != "file"));
    newest_first(&mut out);
    out
}

fn newest_first(v: &mut [FileEntry]) {
    v.sort_by(|a, b| b.modified.cmp(&a.modified).then_with(|| a.path.cmp(&b.path)));
}

/// Everything the Gallery can show, newest first.
fn collect(dir: &Path) -> Vec<FileEntry> {
    #[cfg(target_os = "android")]
    let mut out = parse_index(&crate::android::media_list());
    #[cfg(not(target_os = "android"))]
    let mut out: Vec<FileEntry> = media_dirs().iter().flat_map(|d| scan(d)).filter(|f| matches!(f.kind, "image" | "video")).collect();
    // Donat's own folder too: it also holds music and PDFs, and files the index has not seen yet.
    let seen: HashSet<PathBuf> = out.iter().map(|f| f.path.clone()).collect();
    out.extend(scan(dir).into_iter().filter(|f| !seen.contains(&f.path)));
    newest_first(&mut out);
    out
}

/// Folders holding photos or videos: the camera first, then by newest file. `files` is newest first.
fn folders(files: &[FileEntry]) -> Vec<Folder> {
    let mut at: HashMap<&Path, usize> = HashMap::new();
    let mut out: Vec<Folder> = vec![];
    for f in files.iter().filter(|f| matches!(f.kind, "image" | "video")) {
        let Some(dir) = f.path.parent() else { continue };
        match at.get(dir) {
            Some(&i) => out[i].count += 1,
            None => {
                at.insert(dir, out.len());
                let name = dir.file_name().and_then(|n| n.to_str()).unwrap_or("Storage").to_string();
                out.push(Folder { path: dir.to_path_buf(), name, count: 1, cover: f.clone() });
            }
        }
    }
    out.sort_by_key(|f| !f.path.ends_with("DCIM/Camera"));
    out
}

/// Splits a date-sorted list into days, or into months when most days hold less than one row.
fn group(list: &[FileEntry], cols: usize, today: chrono::NaiveDate) -> Vec<Group> {
    use chrono::Datelike;
    let day = |f: &FileEntry| chrono::DateTime::from_timestamp_millis(f.modified).map(|d| d.with_timezone(&chrono::Local).date_naive()).unwrap_or_default();
    let days: Vec<chrono::NaiveDate> = list.iter().map(day).collect();
    let distinct = 1 + days.windows(2).filter(|d| d[0] != d[1]).count();
    let monthly = list.len() < distinct * cols;
    let mut out: Vec<Group> = vec![];
    for (i, d) in days.iter().enumerate() {
        let same = i > 0 && if monthly { (d.year(), d.month()) == (days[i - 1].year(), days[i - 1].month()) } else { *d == days[i - 1] };
        if same {
            out.last_mut().unwrap().to = i + 1;
            continue;
        }
        let label = match (today - *d).num_days() {
            _ if monthly => d.format("%B %Y").to_string(),
            0 => "Today".into(),
            1 => "Yesterday".into(),
            2..=6 => d.format("%A").to_string(),
            _ if d.year() == today.year() => d.format("%a, %-d %B").to_string(),
            _ => d.format("%-d %B %Y").to_string(),
        };
        out.push(Group { label, from: i, to: i + 1 });
    }
    out
}

fn build_view(app: &mut App, cols: usize) {
    let g = &app.gallery;
    let key = (g.rev, g.place.clone(), g.filter + 10 * g.sort, cols, g.search.clone().unwrap_or_default().to_lowercase());
    if g.view.as_ref().is_some_and(|v| v.key == key) {
        return;
    }
    let files = g.files.clone().unwrap_or_default();
    // shortcut: albums store full paths, so changing the download folder empties them; re-link if users ask.
    let album: Option<HashSet<PathBuf>> = if let Place::Album(i) = g.place { Some(albums(app)[i].files.iter().cloned().collect()) } else { None };
    let g = &mut app.gallery;
    let kind = if g.place == Place::All { ["", "image", "video"][g.filter] } else { "" };
    let mut list: Vec<FileEntry> = files
        .iter()
        .filter(|f| match &g.place {
            Place::Folder(d) => f.path.parent() == Some(d),
            Place::Album(_) => album.as_ref().is_some_and(|a| a.contains(&f.path)),
            Place::Kind(k) => f.kind == *k,
            _ => true,
        })
        .filter(|f| kind.is_empty() || f.kind == kind)
        .filter(|f| key.4.is_empty() || f.path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.to_lowercase().contains(&key.4)))
        .cloned()
        .collect();
    match g.sort {
        1 => list.reverse(),
        2 => list.sort_by_key(|f| std::cmp::Reverse(f.size)),
        3 => list.sort_by_key(|f| f.size),
        4 => list.sort_by_cached_key(|f| f.path.file_name().map(|n| n.to_ascii_lowercase())),
        _ => {}
    }
    let groups = if g.sort < 2 { group(&list, cols, chrono::Local::now().date_naive()) } else { vec![Group { label: String::new(), from: 0, to: list.len() }] };
    g.view = Some(View { key, bytes: list.iter().map(|f| f.size).sum(), list: Arc::new(list), groups });
}

fn length(secs: u32) -> String {
    match secs / 3600 {
        0 => format!("{}:{:02}", secs / 60, secs % 60),
        h => format!("{h}:{:02}:{:02}", secs / 60 % 60, secs % 60),
    }
}

fn kind_icon(kind: &str) -> egui_material_icons::MaterialIcon {
    match kind {
        "audio" => ICON_MUSIC_NOTE,
        "pdf" => ICON_PICTURE_AS_PDF,
        "video" => ICON_MOVIE,
        _ => ICON_IMAGE,
    }
}

fn paint_icon(p: &egui::Painter, at: egui::Pos2, icon: egui_material_icons::MaterialIcon, size: f32, color: Color32) {
    p.text(at, egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(size, icon.font_family()), color);
}

/// The picture of a photo or video, or a labelled icon for other files.
fn paint_tile(app: &mut App, ui: &Ui, f: &FileEntry, r: Rect) {
    let th = app.theme;
    if let Some(t) = matches!(f.kind, "image" | "video").then(|| app.thumbs.get(&f.path.to_string_lossy())).flatten() {
        thumbs::paint_cover(ui, &t, r, 0);
        return;
    }
    let p = ui.painter_at(r);
    p.rect_filled(r, 0.0, th.surface_high);
    if matches!(f.kind, "image" | "video") {
        if app.thumbs.failed(&f.path.to_string_lossy()) {
            paint_icon(&p, r.center(), kind_icon(f.kind).outlined(), 30.0, th.text2);
        }
        return;
    }
    paint_icon(&p, r.center() - Vec2::new(0.0, 12.0), kind_icon(f.kind).outlined(), 30.0, th.text2);
    let name = f.path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
    let mut job = egui::text::LayoutJob::simple(name.into(), egui::FontId::proportional(12.0), th.text, r.width() - 16.0);
    job.wrap.max_rows = 2;
    job.wrap.break_anywhere = true;
    p.galley(egui::pos2(r.left() + 8.0, r.center().y + 12.0), p.layout_job(job), th.text);
}

pub(super) fn check(p: &egui::Painter, th: &super::Theme, at: egui::Pos2, on: bool) {
    let r = Rect::from_center_size(at, Vec2::splat(20.0));
    p.rect(r, 0.0, if on { th.primary } else { Color32::from_black_alpha(90) }, egui::Stroke::new(1.5, if on { th.primary } else { Color32::WHITE }), egui::StrokeKind::Inside);
    if on {
        paint_icon(p, at, ICON_CHECK, 16.0, th.on_primary);
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    if !super::library::unlocked(app, ui, Page::Gallery) {
        return;
    }
    let th = app.theme;
    let ctx = ui.ctx().clone();
    poll(app, &ctx);
    title_row(app, ui);

    #[cfg(target_os = "android")]
    if app.gallery.denied && !app.cfg.gallery_donat_only {
        w::card(ui, &th, |ui| {
            ui.label(RichText::new("See every photo on this phone").size(super::TYPE_HEADING).family(super::medium()));
            ui.label(RichText::new("Only files saved by Donat show up now. Allow access to all files to see your camera, screenshots and other folders here.").color(th.text2));
            ui.add_space(8.0);
            if w::primary_icon(ui, &th, ICON_PHOTO_LIBRARY, "Allow access").clicked() {
                crate::android::request_storage_access();
            }
        });
        ui.add_space(12.0);
    }

    if matches!(app.gallery.place, Place::All | Place::Folders) && app.gallery.search.is_none() {
        // Whose files: everything on the device, or only what Donat saved.
        let modes = [app.t("gallery-mode-all", "All"), app.t("gallery-mode-donat", "Donat")];
        if let Some(i) = w::segmented(ui, &th, &modes, app.cfg.gallery_donat_only as usize, true) {
            if app.cfg.gallery_donat_only != (i == 1) {
                app.cfg.gallery_donat_only = i == 1;
                app.save_cfg();
                app.gallery.end_select();
                app.gallery.files = None; // shows the loader until the new list is ready
            }
        }
        ui.add_space(8.0);
        let labels = [app.t("gallery-filter-media", "Everything"), app.t("gallery-filter-photos", "Photos"), app.t("gallery-filter-videos", "Videos"), app.t("gallery-filter-folders", "Folders")];
        let now = if app.gallery.place == Place::Folders { 3 } else { app.gallery.filter };
        if let Some(i) = w::segmented(ui, &th, &labels, now, true) {
            app.gallery.end_select();
            app.gallery.place = if i == 3 { Place::Folders } else { Place::All };
            app.gallery.filter = if i == 3 { 0 } else { i };
        }
        ui.add_space(8.0);
    }
    if app.gallery.files.is_none() {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| w::loader(ui, 20.0, th.text2));
        return;
    }
    if app.gallery.place == Place::Folders {
        return folder_page(app, ui);
    }

    // Phones: pictures run to the screen edges.
    let bleed = if super::form(&ctx) == Form::Phone { 16.0 } else { 0.0 };
    let gap = 3.0;
    let width = ui.available_width() + bleed * 2.0;
    if let Some(m) = ctx.multi_touch() {
        app.gallery.pinch = if m.start_time == ctx.input(|i| i.time) { 1.0 } else { app.gallery.pinch.max(0.01) * m.zoom_delta };
        let step = if app.gallery.pinch > 1.3 { -1 } else if app.gallery.pinch < 0.75 { 1 } else { 0 };
        if step != 0 {
            app.gallery.pinch = 1.0;
            app.gallery.zoom = (app.gallery.zoom + step).clamp(-4, 4);
        }
    } else {
        app.gallery.pinch = 1.0;
    }
    let cols = (((width / 150.0) as i32).clamp(3, 7) + app.gallery.zoom).clamp(2, 9) as usize;
    build_view(app, cols);
    let v = app.gallery.view.as_ref().unwrap();
    let list = v.list.clone();
    if list.is_empty() {
        return empty(app, ui);
    }

    // Place every group first, then draw only the rows on screen: thousands of photos stay smooth.
    let cell = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    let head = |g: &Group| if g.label.is_empty() { 0.0 } else { 44.0 };
    let mut y = 0.0;
    let blocks: Vec<(f32, String, usize, usize)> = v
        .groups
        .iter()
        .map(|g| {
            let at = y;
            y += head(g) + (g.to - g.from).div_ceil(cols) as f32 * (cell + gap);
            (at, g.label.clone(), g.from, g.to)
        })
        .collect();
    let (area, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), y), Sense::hover());
    let area = area.expand2(Vec2::new(bleed, 0.0));
    let clip = ui.clip_rect();
    let mut open = None;
    let mut top_label = String::new();
    for (at, label, from, to) in &blocks {
        let top = area.top() + at;
        let h = if label.is_empty() { 0.0 } else { 44.0 };
        let bottom = top + h + (to - from).div_ceil(cols) as f32 * (cell + gap);
        if bottom < clip.top() || top > clip.bottom() {
            continue;
        }
        if top_label.is_empty() {
            top_label = label.clone();
        }
        if h > 0.0 {
            ui.painter().text(egui::pos2(area.left() + bleed, top + 26.0), egui::Align2::LEFT_CENTER, label, egui::FontId::new(15.0, super::medium()), th.text);
            if app.gallery.select {
                let paths = || list[*from..*to].iter().map(|f| f.path.clone());
                let all = paths().all(|p| app.gallery.selected.contains(&p));
                let c = egui::pos2(area.right() - bleed - 12.0, top + 24.0);
                let r = ui.interact(Rect::from_center_size(c, Vec2::splat(44.0)), ui.scope_id().with(("day", from)), Sense::click());
                w::a11y(ui, &th, &r, egui::Role::Button, &format!("Select {label}"), Some(all), 0.0);
                check(ui.painter(), &th, c, all);
                if r.clicked() {
                    for p in paths() {
                        if all { app.gallery.selected.remove(&p); } else { app.gallery.selected.insert(p); }
                    }
                }
            }
        }
        let row = |y: f32| ((y - top - h) / (cell + gap)).floor().max(0.0) as usize * cols;
        for i in (from + row(clip.top())).min(*to)..(from + row(clip.bottom()) + cols).min(*to) {
            let (c, r) = ((i - from) % cols, (i - from) / cols);
            let rect = Rect::from_min_size(egui::pos2(area.left() + c as f32 * (cell + gap), top + h + r as f32 * (cell + gap)), Vec2::splat(cell));
            tile(app, ui, &list, i, rect, &mut open);
        }
    }
    fast_scroll(app, ui, area, &top_label);

    if let Some(i) = open {
        // Photos and videos open full screen; other files show their details.
        let f = &list[i];
        if matches!(f.kind, "image" | "video") {
            let media: Vec<FileEntry> = list.iter().filter(|e| matches!(e.kind, "image" | "video")).cloned().collect();
            let k = media.iter().position(|e| e.path == f.path).unwrap_or(0);
            app.lightbox.open(media, k, None);
        } else {
            app.details.show(f.clone(), &ctx);
        }
    }
    if let Some(f) = std::env::var("DONAT_OPEN_DETAILS").ok().and_then(|n| n.parse::<usize>().ok()).and_then(|n| list.get(n)) {
        if app.details.open.is_none() && app.gallery.album_name.is_none() {
            app.details.show(f.clone(), &ctx); // screenshot harness
        }
    }
    if app.gallery.select {
        ui.add_space(56.0);
    }
}

/// Starts and collects scans: on opening the page, on returning to the app, and after changes.
fn poll(app: &mut App, ctx: &egui::Context) {
    let g = &mut app.gallery;
    let donat = app.cfg.gallery_donat_only;
    if let Some(f) = g.scanning.as_ref().and_then(|t| t.1.take()) {
        // A scan for the mode that was just left is dropped.
        if g.scanning.take().is_some_and(|s| s.0 == donat) {
            g.set_files(f);
        }
    }
    let frame = ctx.cumulative_frame_nr();
    let focused = ctx.input(|i| i.focused);
    let returned = frame > g.drawn_frame + 1 || (focused && !g.focused);
    (g.drawn_frame, g.focused) = (frame, focused);
    if (g.files.is_none() || g.stale || returned) && g.scanning.as_ref().is_none_or(|s| s.0 != donat) {
        g.stale = false;
        #[cfg(target_os = "android")]
        {
            g.denied = !crate::android::has_storage_access();
        }
        let dir = app.cfg.download_dir.clone();
        g.scanning = Some((donat, Task::spawn(ctx, move || if donat { collect_donat(&dir) } else { collect(&dir) })));
    }
}

/// Where you are, how much is there, and Search, Sort, Select.
fn title_row(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let albums_n = albums(app).len();
    if matches!(app.gallery.place, Place::Album(i) if i >= albums_n) {
        app.gallery.place = Place::Folders;
    }
    let inside = !matches!(app.gallery.place, Place::All | Place::Folders);
    let title = match app.gallery.place.clone() {
        Place::Folder(p) => p.file_name().and_then(|n| n.to_str()).unwrap_or("Storage").to_string(),
        Place::Album(i) => albums(app)[i].name.clone(),
        Place::Kind("audio") => "Music".into(),
        Place::Kind(_) => "PDF".into(),
        _ => app.t("nav-gallery", "Gallery"),
    };
    let phone = super::form(ui.ctx()) == Form::Phone;
    ui.horizontal(|ui| {
        if inside && w::icon_btn(ui, &th, ICON_ARROW_BACK, "Back to folders").clicked() {
            app.gallery.back();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            ui.visuals_mut().widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
            if app.gallery.place != Place::Folders {
                ui.menu_button(ICON_MORE_VERT.outlined().rich_text().size(22.0).color(th.text), |ui| menu(app, ui)).response.on_hover_text("Sort and more");
                if w::icon_btn(ui, &th, ICON_CHECKLIST, "Select").clicked() {
                    app.gallery.select = !app.gallery.select;
                    app.gallery.selected.clear();
                }
                if w::icon_btn(ui, &th, ICON_SEARCH, "Search").clicked() {
                    app.gallery.search = if app.gallery.search.is_some() { None } else { Some(String::new()) };
                }
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                let size = if inside { 24.0 } else if phone { 36.0 } else { 48.0 };
                ui.add(egui::Label::new(RichText::new(title).size(size).family(super::display()).color(th.text)).truncate());
            });
        });
    });
    if let Some(mut q) = app.gallery.search.take() {
        let fresh = q.is_empty() && !ui.memory(|m| m.focused().is_some());
        ui.add_space(6.0);
        let r = w::input(ui, &th, &mut q, &app.t("gallery-search-placeholder", "Search files..."));
        if fresh {
            r.request_focus();
        }
        app.gallery.search = Some(q);
    }
    if app.gallery.place == Place::Folders {
        let (a, f) = (albums(app).len(), app.gallery.folders.len());
        ui.label(RichText::new(format!("{a} {}, {f} {}", if a == 1 { "album" } else { "albums" }, if f == 1 { "folder" } else { "folders" })).size(13.0).color(th.text2));
    } else if let Some(v) = &app.gallery.view {
        let n = |k: &str| v.list.iter().filter(|f| f.kind == k).count();
        let (photos, videos) = (n("image"), n("video"));
        let mut parts = vec![];
        for (n, one, many) in [(photos, "photo", "photos"), (videos, "video", "videos"), (v.list.len() - photos - videos, "other file", "other files")] {
            if n > 0 {
                parts.push(format!("{n} {}", if n == 1 { one } else { many }));
            }
        }
        if !parts.is_empty() {
            ui.label(RichText::new(format!("{} · {}", parts.join(", "), human_bytes(v.bytes))).size(13.0).color(th.text2));
        }
    }
    ui.add_space(12.0);
}

fn menu(app: &mut App, ui: &mut Ui) {
    for (i, (k, d)) in SORTS.iter().enumerate() {
        ui.selectable_value(&mut app.gallery.sort, i, app.tr.t(k, d));
    }
    ui.separator();
    if let Place::Album(i) = app.gallery.place {
        if ui.button("Rename album").clicked() {
            app.gallery.album_name = Some((albums(app)[i].name.clone(), Some(i)));
        }
        if ui.button("Delete album (keeps files)").clicked() {
            let a = albums(app).remove(i);
            save_albums(app);
            app.gallery.place = Place::Folders;
            app.toast(format!("Deleted album {}. Its files are still in the Gallery.", a.name), false);
        }
    }
    if ui.button("Refresh").clicked() {
        app.gallery.refresh();
    }
    if !cfg!(any(target_os = "android", target_os = "ios")) && ui.button("Open folder").clicked() {
        let dir = if let Place::Folder(d) = &app.gallery.place { d.clone() } else { app.cfg.download_dir.clone() };
        let _ = std::fs::create_dir_all(&dir);
        let _ = w::open_path(&dir);
    }
}

fn empty(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    if app.gallery.search.as_ref().is_some_and(|q| !q.is_empty()) {
        w::empty_state(ui, &th, "Nothing matches.", "No file here has that name.");
    } else if matches!(app.gallery.place, Place::Album(_)) {
        w::empty_state(ui, &th, "This album is empty.", "Select files in the Gallery, then choose Add to album.");
        if w::tonal(ui, &th, "Show all files").clicked() {
            app.gallery.place = Place::All;
        }
    } else if app.gallery.filter != 0 {
        w::empty_state(ui, &th, if app.gallery.filter == 1 { "No photos yet." } else { "No videos yet." }, "Choose Everything to see all files.");
    } else {
        let title = if app.cfg.gallery_donat_only { app.t("gallery-donat-empty", "Nothing downloaded with Donat yet.") } else { app.t("gallery-empty-all", "No photos or videos found.") };
        w::empty_state(ui, &th, &title, &format!("Files saved to {} show up here.", app.cfg.download_dir.display()));
        if w::primary(ui, &th, "Download something").clicked() {
            app.page = Page::Home;
        }
    }
}

fn tile(app: &mut App, ui: &mut Ui, list: &[FileEntry], i: usize, r: Rect, open: &mut Option<usize>) {
    let th = app.theme;
    let f = &list[i];
    let resp = ui.interact(r, ui.scope_id().with(("g", &f.path)), Sense::click());
    let on = app.gallery.selected.contains(&f.path);
    paint_tile(app, ui, f, if on { r.shrink(8.0) } else { r });
    let p = ui.painter();
    if f.kind == "video" {
        // Length on a dark tab, readable over any picture.
        let text = if f.secs > 0 { length(f.secs) } else { String::new() };
        let g = p.layout_no_wrap(text, egui::FontId::proportional(12.0), Color32::WHITE);
        let tab = Rect::from_min_max(r.max - Vec2::new(g.size().x + if f.secs > 0 { 28.0 } else { 22.0 }, 22.0), r.max);
        p.rect_filled(tab, 0.0, Color32::from_black_alpha(150));
        paint_icon(p, egui::pos2(tab.left() + 11.0, tab.center().y), ICON_PLAY_ARROW, 16.0, Color32::WHITE);
        p.galley(egui::pos2(tab.left() + 21.0, tab.center().y - g.size().y / 2.0), g, Color32::WHITE);
    }
    if app.gallery.select {
        check(p, &th, r.left_top() + Vec2::splat(18.0), on);
    } else if resp.hovered() && !ui.input(|i| i.any_touches()) {
        p.rect_filled(r, 0.0, Color32::from_white_alpha(18));
    }
    let name = f.path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    w::a11y(ui, &th, &resp, egui::Role::Button, name, app.gallery.select.then_some(on), 0.0);
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let toggle = |app: &mut App| {
        if !app.gallery.selected.remove(&f.path) {
            app.gallery.selected.insert(f.path.clone());
        }
    };
    if resp.long_touched() {
        app.gallery.select = true;
        toggle(app);
    } else if resp.clicked() {
        let picking = app.gallery.select || ui.input(|i| i.modifiers.command);
        if picking {
            app.gallery.select = true;
            toggle(app);
        } else {
            *open = Some(i);
        }
    }
    // A long touch also counts as a right click; on touch screens it selects instead.
    if ui.input(|i| i.has_touch_screen()) {
        return;
    }
    resp.context_menu(|ui| {
        if ui.button("Details").clicked() {
            app.details.show(f.clone(), ui.ctx());
        }
        if ui.button("Open with another app").clicked() {
            let _ = w::open_path(&f.path);
        }
        if ui.button("Show in folder").clicked() {
            let _ = w::reveal(&f.path);
        }
        if ui.button("Copy path").clicked() {
            w::clipboard_set(&f.path.to_string_lossy());
        }
        if ui.button("Add to album").clicked() {
            app.gallery.add_to_album(vec![f.path.clone()]);
        }
        if ui.button("Delete").clicked() {
            app.gallery.ask_delete(vec![f.path.clone()]);
        }
    });
}

/// A handle at the right edge while scrolling a long grid: drag it to jump, with the date beside it.
fn fast_scroll(app: &mut App, ui: &mut Ui, area: Rect, label: &str) {
    let clip = ui.clip_rect();
    let travel = area.height() - clip.height();
    if travel < clip.height() * 3.0 {
        return;
    }
    let th = app.theme;
    let (now, offset) = (ui.input(|i| i.time), clip.top() - area.top());
    if app.gallery.scrolled.is_none_or(|(o, _)| (o - offset).abs() > 1.0) {
        let first = app.gallery.scrolled.is_none();
        app.gallery.scrolled = Some((offset, if first { -9.0 } else { now }));
    }
    let id = ui.scope_id().with("fast");
    let held = ui.ctx().is_being_dragged(id);
    let idle = now - app.gallery.scrolled.unwrap().1;
    if idle > 1.5 && !held {
        return;
    }
    const H: f32 = 52.0;
    let room = clip.height() - H - 16.0;
    let y = clip.top() + 8.0 + (offset / travel).clamp(0.0, 1.0) * room;
    let r = Rect::from_min_size(egui::pos2(area.right() - 28.0, y), Vec2::new(28.0, H));
    let resp = ui.interact(r.expand2(Vec2::new(10.0, 4.0)), id, Sense::drag());
    ui.painter().rect(r, 0.0, if held { th.primary } else { th.surface }, egui::Stroke::new(1.0, th.outline), egui::StrokeKind::Inside);
    paint_icon(ui.painter(), r.center(), ICON_UNFOLD_MORE, 20.0, if held { th.on_primary } else { th.text });
    if held {
        ui.scroll_with_delta_animation(Vec2::new(0.0, -resp.drag_delta().y * travel / room), egui::style::ScrollAnimation::none());
        if !label.is_empty() {
            let g = ui.painter().layout_no_wrap(label.into(), egui::FontId::new(15.0, super::medium()), th.text);
            let b = Rect::from_center_size(egui::pos2(r.left() - g.size().x / 2.0 - 26.0, r.center().y), g.size() + Vec2::new(24.0, 16.0));
            ui.painter().rect(b, 0.0, th.surface, egui::Stroke::new(1.0, th.outline), egui::StrokeKind::Inside);
            ui.painter().galley(b.center() - g.size() / 2.0, g, th.text);
        }
    } else {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(300)); // hides once idle
    }
}

/// Albums, folders, and the music and PDFs Donat saved, as cover cards.
fn folder_page(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let files = app.gallery.files.clone().unwrap_or_default();
    let by_path: HashMap<&Path, &FileEntry> = files.iter().map(|f| (f.path.as_path(), f)).collect();
    // (name, count, cover, place)
    let mine: Vec<_> = albums(app)
        .iter()
        .enumerate()
        .map(|(i, a)| {
            let live: Vec<&&FileEntry> = a.files.iter().filter_map(|p| by_path.get(p.as_path())).collect();
            (a.name.clone(), live.len(), live.last().map(|f| (**f).clone()), Place::Album(i))
        })
        .collect();
    let mut rest: Vec<_> = app.gallery.folders.iter().map(|f| (f.name.clone(), f.count, Some(f.cover.clone()), Place::Folder(f.path.clone()))).collect();
    for (kind, name) in [("audio", "Music"), ("pdf", "PDF")] {
        let of = || files.iter().filter(|f| f.kind == kind);
        if let Some(first) = of().next() {
            rest.push((name.to_string(), of().count(), Some(first.clone()), Place::Kind(kind)));
        }
    }
    let mut go = None;
    ui.horizontal(|ui| {
        ui.label(RichText::new("My albums").size(15.0).family(super::medium()));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::tonal_icon(ui, &th, ICON_ADD, "New album").clicked() {
                app.gallery.pending.clear();
                app.gallery.album_name = Some((String::new(), None));
            }
        });
    });
    ui.add_space(8.0);
    if mine.is_empty() {
        ui.label(RichText::new("Group photos and videos your way. Files stay where they are.").size(13.0).color(th.text2));
    } else {
        cards(app, ui, &mine, &mut go);
    }
    ui.add_space(24.0);
    ui.label(RichText::new(if cfg!(target_os = "android") { "On this phone" } else { "Folders" }).size(15.0).family(super::medium()));
    ui.add_space(8.0);
    if rest.is_empty() {
        ui.label(RichText::new("Folders with photos or videos show up here.").size(13.0).color(th.text2));
    }
    cards(app, ui, &rest, &mut go);
    if let Some(p) = go {
        app.gallery.place = p;
    }
}

fn cards(app: &mut App, ui: &mut Ui, items: &[(String, usize, Option<FileEntry>, Place)], go: &mut Option<Place>) {
    let th = app.theme;
    let gap = 12.0;
    let width = ui.available_width();
    let cols = ((width / 190.0) as usize).clamp(2, 5);
    let cw = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    for row in items.chunks(cols) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, cw + 48.0), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        for (c, (name, n, cover, place)) in row.iter().enumerate() {
            let r = Rect::from_min_size(rect.min + Vec2::new(c as f32 * (cw + gap), 0.0), Vec2::new(cw, cw + 48.0));
            let pic = Rect::from_min_size(r.min, Vec2::splat(cw));
            let id = match place {
                Place::Folder(p) => ui.scope_id().with(p),
                Place::Album(i) => ui.scope_id().with(("album", i)),
                _ => ui.scope_id().with(name),
            };
            let resp = ui.interact(r, id, Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
            match cover {
                Some(f) => paint_tile(app, ui, f, pic),
                None => {
                    ui.painter().rect_filled(pic, 0.0, th.surface_high);
                    paint_icon(ui.painter(), pic.center(), ICON_PHOTO_LIBRARY.outlined(), 30.0, th.text2);
                }
            }
            w::a11y(ui, &th, &resp, egui::Role::Button, &format!("{name}, {n}"), None, 0.0);
            let mut job = egui::text::LayoutJob::simple_singleline(name.clone(), egui::FontId::new(14.0, super::medium()), th.text);
            job.wrap = egui::text::TextWrapping::truncate_at_width(cw);
            let g = ui.painter().layout_job(job);
            ui.painter().galley(pic.left_bottom() + Vec2::new(0.0, 6.0), g, th.text);
            ui.painter().text(pic.left_bottom() + Vec2::new(0.0, 25.0), egui::Align2::LEFT_TOP, n, egui::FontId::proportional(12.5), th.text2);
            if resp.clicked() {
                *go = Some(place.clone());
            }
        }
    }
}

/// Replaces the dock while files are being picked.
pub fn select_bar(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let n = app.gallery.selected.len();
    let paths = |app: &App| app.gallery.selected.iter().cloned().collect::<Vec<_>>();
    ui.horizontal(|ui| {
        if w::icon_btn(ui, &th, ICON_CLOSE, "Stop selecting").clicked() {
            app.gallery.end_select();
        }
        ui.label(RichText::new(if n == 0 { "Tap to select".to_string() } else { n.to_string() }).size(16.0).family(super::medium()).color(th.text));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if n > 0 {
                if w::icon_btn(ui, &th, ICON_DELETE, "Delete").clicked() {
                    app.gallery.ask_delete(paths(app));
                }
                if let Place::Album(i) = app.gallery.place {
                    if w::icon_btn(ui, &th, ICON_REMOVE_CIRCLE.outlined(), "Remove from album").clicked() {
                        let sel = std::mem::take(&mut app.gallery.selected);
                        albums(app)[i].files.retain(|p| !sel.contains(p));
                        save_albums(app);
                        app.gallery.end_select();
                    }
                }
                if w::icon_btn(ui, &th, ICON_ADD_PHOTO_ALTERNATE, "Add to album").clicked() {
                    app.gallery.add_to_album(paths(app));
                }
                #[cfg(target_os = "android")]
                if w::icon_btn(ui, &th, ICON_SHARE, "Share").clicked() {
                    crate::android::send(&paths(app).iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>(), false);
                }
            }
            if w::icon_btn(ui, &th, ICON_SELECT_ALL, "Select all").clicked() {
                if let Some(v) = &app.gallery.view {
                    app.gallery.selected = if n == v.list.len() { BTreeSet::new() } else { v.list.iter().map(|f| f.path.clone()).collect() };
                }
            }
        });
    });
}

impl GalleryState {
    pub fn add_to_album(&mut self, paths: Vec<PathBuf>) {
        self.pending = paths;
        self.pick_album = true;
    }

    pub fn ask_delete(&mut self, paths: Vec<PathBuf>) {
        self.deleting = paths;
    }
}

fn albums(app: &mut App) -> &mut Vec<store::Album> {
    app.gallery.albums.get_or_insert_with(store::load_albums)
}

fn save_albums(app: &mut App) {
    app.gallery.rev += 1;
    if let Err(e) = store::save_albums(albums(app)) {
        app.toast(format!("Couldn't save albums: {e}"), true);
    }
}

fn put_in_album(app: &mut App, i: usize, paths: Vec<PathBuf>) {
    let n = albums(app)[i].add(paths);
    let name = albums(app)[i].name.clone();
    save_albums(app);
    app.gallery.end_select();
    app.toast(if n == 0 { format!("Already in {name}") } else { format!("Added {n} to {name}") }, false);
}

fn delete(app: &mut App, paths: Vec<PathBuf>) {
    let (gone, kept): (Vec<PathBuf>, Vec<PathBuf>) = paths.into_iter().partition(|p| std::fs::remove_file(p).is_ok() || !p.exists());
    let set: HashSet<&PathBuf> = gone.iter().collect();
    if let Some(files) = app.gallery.files.clone() {
        app.gallery.set_files(files.iter().filter(|f| !set.contains(&f.path)).cloned().collect());
    }
    app.lightbox.remove(&set);
    #[cfg(target_os = "android")]
    crate::android::media_changed(&gone.iter().map(|p| p.to_string_lossy().into_owned()).collect::<Vec<_>>());
    app.gallery.end_select();
    let files = |n: usize| if n == 1 { "1 file".to_string() } else { format!("{n} files") };
    app.toast(if kept.is_empty() { format!("Deleted {}", files(gone.len())) } else { format!("{} could not be deleted", files(kept.len())) }, !kept.is_empty());
}

/// File details, album name and picker, and the delete question. Drawn after the viewer, so they
/// also work on top of it.
pub fn dialogs(app: &mut App, ctx: &egui::Context) {
    let th = app.theme;
    if let Some(open) = app.details.open.as_ref().map(|f| f.path.clone()) {
        let of: Vec<String> = albums(app).iter().filter(|a| a.files.contains(&open)).map(|a| a.name.clone()).collect();
        if let Some(p) = super::details::modal(app, ctx, &of) {
            app.gallery.add_to_album(vec![p]);
        }
    }
    let frame = egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin::same(24));
    if let Some((mut text, rename)) = app.gallery.album_name.take() {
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
                        let pending = std::mem::take(&mut app.gallery.pending);
                        if pending.is_empty() {
                            save_albums(app);
                            app.gallery.place = Place::Album(i);
                        } else {
                            put_in_album(app, i, pending);
                        }
                    }
                }
            }
            Some(false) => app.gallery.pending.clear(),
            None if r.should_close() => app.gallery.pending.clear(),
            None => app.gallery.album_name = Some((text, rename)),
        }
    }
    if app.gallery.pick_album {
        let names: Vec<(String, usize)> = albums(app).iter().map(|a| (a.name.clone(), a.files.len())).collect();
        let n = app.gallery.pending.len();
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
                app.gallery.pick_album = false;
                let pending = std::mem::take(&mut app.gallery.pending);
                put_in_album(app, i, pending);
            }
            Some(None) => {
                app.gallery.pick_album = false;
                app.gallery.album_name = Some((String::new(), None));
            }
            None if close || r.should_close() => {
                app.gallery.pick_album = false;
                app.gallery.pending.clear();
            }
            None => {}
        }
    }

    if !app.gallery.deleting.is_empty() {
        let n = app.gallery.deleting.len();
        let mut done = None;
        let r = egui::Modal::new(egui::Id::unique("gal_del")).frame(frame).show(ctx, |ui| {
            ui.set_width(ctx.content_rect().width().min(420.0) - 48.0);
            ui.label(RichText::new(if n == 1 { "Delete this file?".to_string() } else { format!("Delete {n} files?") }).size(24.0).family(super::display()));
            ui.label(RichText::new(if n == 1 { "It is removed from this device for good." } else { "They are removed from this device for good." }).color(th.text2));
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                if w::outlined(ui, &th, "Cancel").clicked() {
                    done = Some(false);
                }
                if w::chamfer_button(ui, &th, RichText::new("Delete").family(super::medium()).color(th.bg), th.error, th.bg, egui::Stroke::NONE, 80.0).clicked() {
                    done = Some(true);
                }
            });
        });
        if done.is_some() || r.should_close() {
            let paths = std::mem::take(&mut app.gallery.deleting);
            if done == Some(true) {
                delete(app, paths);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(path: &str, y: i32, m: u32, d: u32) -> FileEntry {
        use chrono::TimeZone;
        let t = chrono::Local.with_ymd_and_hms(y, m, d, 12, 0, 0).unwrap().timestamp_millis();
        FileEntry { path: path.into(), kind: "image", size: 1, modified: t, secs: 0 }
    }

    #[test]
    fn index_lines() {
        let v = parse_index("/s/a b.jpg\ti\t10\t5000\t0\n/s/c.mp4\tv\t20\t6000\t61500\nbroken\n");
        assert_eq!(v.len(), 2);
        assert_eq!((v[0].kind, v[0].size, v[0].modified), ("image", 10, 5000));
        assert_eq!((v[1].kind, length(v[1].secs)), ("video", "1:02".to_string()));
        assert_eq!(length(3725), "1:02:05");
    }

    #[test]
    fn groups_by_day_or_month() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 23).unwrap();
        let busy = [at("a", 2026, 12, 23), at("b", 2026, 12, 23), at("c", 2026, 12, 22), at("d", 2026, 12, 22), at("e", 2025, 1, 2), at("f", 2025, 1, 2)];
        let g = group(&busy, 2, today);
        assert_eq!(g.iter().map(|g| (g.label.as_str(), g.from, g.to)).collect::<Vec<_>>(), [("Today", 0, 2), ("Yesterday", 2, 4), ("2 January 2025", 4, 6)]);
        // One photo a day would leave a nearly empty row per day.
        let g = group(&[at("a", 2026, 11, 9), at("b", 2026, 11, 4), at("c", 2026, 10, 1)], 3, today);
        assert_eq!(g.iter().map(|g| (g.label.as_str(), g.from, g.to)).collect::<Vec<_>>(), [("November 2026", 0, 2), ("October 2026", 2, 3)]);
        assert!(group(&[], 3, today).is_empty());
    }

    #[test]
    fn donat_mode_and_media_folders() {
        let v = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(outermost(v(&["/h/Pictures", "/h", "/h/Downloads", "/h/Pictures/Videos", "/h/Pictures"]), Some(Path::new("/h"))), v(&["/h/Downloads", "/h/Pictures"]));
        let root = std::env::temp_dir().join(format!("donat-gal-{}", crate::util::random_alnum(6)));
        std::fs::create_dir_all(root.join("Donat/TikTok")).unwrap();
        for f in ["Donat/TikTok/a.jpg", "Donat/b.mp4", "Donat/c.txt", "camera.jpg"] {
            std::fs::write(root.join(f), b"x").unwrap();
        }
        let got: Vec<PathBuf> = collect_donat(&root.join("Donat")).into_iter().map(|f| f.path).filter(|p| p.starts_with(&root)).collect();
        assert_eq!(got.len(), 2);
        assert!(!got.contains(&root.join("camera.jpg")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn camera_folder_comes_first() {
        let v = [at("/s/Pictures/x.jpg", 2026, 12, 3), at("/s/DCIM/Camera/y.jpg", 2026, 12, 2), at("/s/Pictures/z.jpg", 2026, 12, 1)];
        let f = folders(&v);
        assert_eq!(f.iter().map(|f| (f.name.as_str(), f.count)).collect::<Vec<_>>(), [("Camera", 1), ("Pictures", 2)]);
        assert_eq!(f[1].cover, v[0]);
    }
}
