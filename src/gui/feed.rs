//! Profiles: search a username, scroll their posts in a layout styled after the
//! platform's own profile page, and download single posts or a selection.

use eframe::egui::{self, Color32, Margin, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::collections::BTreeSet;

use super::{App, Task, thumbs, widgets as w};
use crate::model::MediaInfo;
use crate::platform::{ALL, Platform};
use crate::profiles::{self, Access, FeedItem, FeedPage, Profile};

#[derive(Clone, Copy, PartialEq)]
enum Style {
    /// TikTok / Douyin: dark 3-column 9:16 grid with view counts.
    Vertical,
    /// Instagram / Threads / Pixiv / RedNote / Weibo: 3-column squares.
    Square,
    /// Pinterest: 2-column rounded pins.
    Pins,
    /// YouTube / Bilibili / Facebook: 16:9 cards with title.
    Wide,
    /// X / Reddit: timeline posts.
    Timeline,
    /// SoundCloud / Spotify / Apple Music / Bandcamp: track rows.
    Tracks,
}

fn style(p: Platform) -> Style {
    use Platform::*;
    match p {
        TikTok | Douyin => Style::Vertical,
        Instagram | Threads | Pixiv | RedNote | Weibo => Style::Square,
        Pinterest => Style::Pins,
        YouTube | Bilibili | Facebook => Style::Wide,
        Twitter | Reddit => Style::Timeline,
        _ => Style::Tracks,
    }
}

pub struct FeedState {
    pub platform: Platform,
    pub input: String,
    profile: Option<Profile>,
    shown: Platform,
    items: Vec<FeedItem>,
    cursor: Option<String>,
    loading: Option<(bool, Task<Result<FeedPage, String>>)>,
    error: Option<String>,
    pub want_more: bool,
    select: bool,
    selected: BTreeSet<usize>,
    detail: Option<usize>,
    detail_media: Option<Result<MediaInfo, String>>,
    detail_task: Option<Task<Result<MediaInfo, String>>>,
    detail_pick: Vec<bool>,
    player: super::player::Player,
    slide: usize,
    bulk: Option<Task<(Vec<MediaInfo>, Vec<String>)>>,
}

impl FeedState {
    /// Back gesture: closes the post popup, then leaves an open profile.
    pub fn back(&mut self) -> bool {
        if self.detail.take().is_some() {
            self.player.reset();
            self.slide = 0;
            return true;
        }
        false
    }
}

impl Default for FeedState {
    fn default() -> Self {
        FeedState {
            platform: Platform::TikTok,
            input: String::new(),
            profile: None,
            shown: Platform::TikTok,
            items: vec![],
            cursor: None,
            loading: None,
            error: None,
            want_more: false,
            select: false,
            selected: BTreeSet::new(),
            detail: None,
            detail_media: None,
            detail_task: None,
            detail_pick: vec![],
            player: Default::default(),
            slide: 0,
            bulk: None,
        }
    }
}

pub fn search(app: &mut App, ctx: &egui::Context) {
    load(app, ctx, false);
}

fn load(app: &mut App, ctx: &egui::Context, more: bool) {
    let s = &mut app.feed;
    if s.loading.is_some() {
        return;
    }
    let (p, input) = if more { (s.shown, s.profile.as_ref().map(|p| p.username.clone()).unwrap_or_default()) } else { (s.platform, s.input.trim().to_string()) };
    if input.is_empty() {
        return;
    }
    let cursor = if more {
        match s.cursor.clone() {
            Some(c) => Some(c),
            None => return,
        }
    } else {
        None
    };
    s.error = None;
    s.loading = Some((more, Task::spawn(ctx, move || profiles::fetch(p, &input, cursor.as_deref()).map_err(|e| format!("{e:#}")))));
}

fn poll(app: &mut App, ctx: &egui::Context) {
    let s = &mut app.feed;
    if let Some((more, t)) = &s.loading {
        if let Some(r) = t.take() {
            let more = *more;
            s.loading = None;
            match r {
                Ok(page) => {
                    if !more {
                        s.items.clear();
                        s.selected.clear();
                        s.shown = s.platform;
                        s.profile = Some(page.profile);
                    }
                    let known: std::collections::HashSet<String> = s.items.iter().map(|i| i.id.clone()).collect();
                    let before = s.items.len();
                    s.items.extend(page.items.into_iter().filter(|i| !known.contains(&i.id)));
                    // A page with nothing new means the source is looping: stop paging.
                    s.cursor = if more && s.items.len() == before { None } else { page.cursor };
                }
                Err(e) => {
                    if !more {
                        s.profile = None;
                        s.items.clear();
                    } else {
                        s.cursor = None;
                    }
                    s.error = Some(e);
                }
            }
        }
    }
    if let Some(t) = &s.detail_task {
        if let Some(r) = t.take() {
            s.detail_task = None;
            if let Ok(m) = &r {
                let picks = crate::mcp::default_pick(m, false);
                s.detail_pick = (0..m.downloads.len()).map(|i| picks.contains(&i)).collect();
            }
            s.detail_media = Some(r);
        }
    }
    if let Some(t) = &s.bulk {
        if let Some((infos, errs)) = t.take() {
            s.bulk = None;
            let cfg = app.cfg.clone();
            let n = infos.len();
            for info in infos {
                let picks = crate::mcp::default_pick(&info, cfg.audio_only);
                let items = picks.iter().map(|i| info.downloads[*i].clone()).collect();
                app.jobs.enqueue(ctx, &info, items, &cfg, false);
            }
            app.toast(format!("Queued {n} posts{}", if errs.is_empty() { String::new() } else { format!(", {} failed", errs.len()) }), !errs.is_empty());
            app.feed.select = false;
            app.feed.selected.clear();
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    // Screenshot harness: DONAT_OPEN_POST=<n> opens post n once the feed has loaded.
    static OPENED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if let Some(n) = std::env::var("DONAT_OPEN_POST").ok().and_then(|v| v.parse::<usize>().ok()) {
        if n < app.feed.items.len() && !OPENED.swap(true, std::sync::atomic::Ordering::Relaxed) {
            let ctx = ui.ctx().clone();
            on_click(app, &ctx, n);
        }
    }
    let th = app.theme;
    let ctx = ui.ctx().clone();
    poll(app, &ctx);

    // Platform picker: the same hairline grid as Home, compact.
    let platforms: Vec<_> = ALL.into_iter().filter(|p| profiles::access(*p) != Access::Unsupported).collect();
    if let Some(p) = w::platform_grid(ui, &th, &platforms, Some(app.feed.platform), false) {
        app.feed.platform = p;
    }
    ui.add_space(16.0);

    // Search: full-width field with the platform logo, actions below.
    let p = app.feed.platform;
    let mut go = false;
    egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin { left: 14, right: 14, top: 2, bottom: 2 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (lr, _) = ui.allocate_exact_size(Vec2::splat(18.0), Sense::hover());
            w::paint_logo(ui, lr, p, th.text2);
            ui.add_space(4.0);
            let r = ui.add(
                egui::TextEdit::singleline(&mut app.feed.input).id_salt("feed_input")
                    .hint_text(profiles::input_hint(p))
                    .frame(egui::Frame::NONE)
                    .font(egui::FontId::proportional(16.0))
                    .align(egui::Align2::LEFT_CENTER)
                    .min_size(Vec2::new(0.0, 48.0))
                    .desired_width(ui.available_width()),
            );
            if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                go = true;
            }
        });
    });
    ui.add_space(6.0);
    let n = crate::cookies::count(p);
    let (txt, col) = match (profiles::access(p), n > 0) {
        (_, true) => (format!("Logged in · {n} cookies"), th.success),
        (Access::LoginRequired, false) => ("Login required for profiles".into(), th.error),
        (Access::LoginRecommended, false) => ("Works best after login".into(), th.text2),
        _ => ("Public profiles work without login".into(), th.text2),
    };
    ui.label(RichText::new(txt).size(12.5).color(col));
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        if super::settings::can_login() {
            let label = if n > 0 { "Re-login" } else { "Log in" };
            if w::tonal_icon(ui, &th, ICON_LOGIN, label).clicked() {
                super::settings::start_login(app, &ctx, p, None);
            }
        }
        let width = ui.available_width();
        if w::chamfer_button(ui, &th, w::icon_label(ICON_SEARCH, "Search", th.on_primary), th.primary, th.on_primary, egui::Stroke::NONE, width).clicked() {
            go = true;
        }
    });
    if go {
        load(app, &ctx, false);
    }

    if let Some(e) = &app.feed.error {
        ui.add_space(8.0);
        egui::Frame::new().fill(th.error.gamma_multiply(0.12)).corner_radius(super::R_SM).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(e).color(th.error));
        });
    }
    if matches!(app.feed.loading, Some((false, _))) {
        ui.add_space(30.0);
        ui.vertical_centered(|ui| {
            ui.add(egui::Spinner::new().size(32.0).color(th.primary));
            ui.label(RichText::new(format!("Loading {} posts…", app.feed.platform.name())).color(th.text2));
        });
        return;
    }
    let Some(profile) = app.feed.profile.clone() else {
        return;
    };
    let shown = app.feed.shown;
    let st = style(shown);
    let dark_feed = st == Style::Vertical;
    ui.add_space(12.0);
    let bg = if dark_feed { Color32::from_rgb(18, 18, 18) } else { th.surface };
    let fg = if dark_feed { Color32::WHITE } else { th.text };
    let fg2 = if dark_feed { Color32::from_gray(170) } else { th.text2 };
    egui::Frame::new().fill(bg).corner_radius(super::R_MD).inner_margin(Margin::same(14)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        header(app, ui, &profile, shown, fg, fg2);
        ui.add_space(10.0);
        toolbar(app, ui, fg2);
        ui.add_space(6.0);
        match st {
            Style::Vertical => grid(app, ui, 3, 16.0 / 9.0, 2.0, 0, true),
            Style::Square => grid(app, ui, 3, 1.0, 3.0, 2, false),
            Style::Pins => grid(app, ui, 2, 1.35, 10.0, 16, false),
            Style::Wide => wide(app, ui),
            Style::Timeline => timeline(app, ui, shown),
            Style::Tracks => tracks(app, ui),
        }
        ui.add_space(8.0);
        ui.vertical_centered(|ui| {
            if app.feed.loading.is_some() {
                ui.add(egui::Spinner::new().color(th.primary));
            } else if app.feed.cursor.is_some() {
                if ui.link(RichText::new("Load more").color(fg2)).clicked() {
                    app.feed.want_more = true;
                }
            } else if !app.feed.items.is_empty() {
                ui.label(RichText::new(format!("{} posts loaded · end of feed", app.feed.items.len())).size(12.0).color(fg2));
            } else {
                ui.label(RichText::new("No public posts found. The account may be private or empty.").color(fg2));
                if crate::cookies::count(shown) == 0 && super::settings::can_login() && w::tonal_icon(ui, &th, ICON_LOGIN, &format!("Log in to {}", shown.name())).clicked() {
                    super::settings::start_login(app, &ctx, shown, None);
                }
            }
        });
    });
    if app.feed.want_more {
        app.feed.want_more = false;
        load(app, &ctx, true);
    }
}

fn header(app: &mut App, ui: &mut Ui, p: &Profile, shown: Platform, fg: Color32, fg2: Color32) {
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(76.0), Sense::hover());
        match p.avatar.as_deref().and_then(|a| app.thumbs.get(a)) {
            Some(tex) => {
                ui.painter().rect_filled(rect, 0.0, w::brand(shown));
                thumbs::paint_cover(ui, &tex, rect.shrink(3.0), 0);
            }
            None => {
                ui.painter().rect_filled(rect, 0.0, w::brand(shown));
                let l = p.display_name.chars().next().or(p.username.chars().next()).unwrap_or('?').to_uppercase().to_string();
                ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, l, egui::FontId::proportional(30.0), Color32::WHITE);
            }
        }
        ui.add_space(8.0);
        ui.vertical(|ui| {
            let name = if p.display_name.is_empty() { &p.username } else { &p.display_name };
            ui.label(RichText::new(name).size(super::TYPE_HEADING).family(super::medium()).color(fg));
            ui.horizontal(|ui| {
                ui.label(RichText::new(format!("@{}", p.username.trim_start_matches('@'))).color(fg2));
                ui.label(RichText::new(shown.name()).size(12.5).color(fg2));
            });
            ui.horizontal(|ui| {
                if let Some(f) = p.followers {
                    ui.label(RichText::new(profiles::fmt_count(f)).family(super::medium()).color(fg));
                    ui.label(RichText::new("followers").color(fg2));
                }
                if let Some(n) = p.posts {
                    ui.label(RichText::new(profiles::fmt_count(n)).family(super::medium()).color(fg));
                    ui.label(RichText::new("posts").color(fg2));
                }
            });
        });
    });
    if !p.bio.is_empty() {
        ui.label(RichText::new(crate::util::truncate_title(&p.bio, 300)).color(fg));
    }
    if !p.url.is_empty() && ui.link(RichText::new(&p.url).size(12.0).color(fg2)).clicked() {
        let _ = open::that(&p.url);
    }
}

fn toolbar(app: &mut App, ui: &mut Ui, fg2: Color32) {
    let th = app.theme;
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("{} posts", app.feed.items.len())).color(fg2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if app.feed.bulk.is_some() {
                ui.add(egui::Spinner::new().color(th.primary));
                ui.label(RichText::new("Preparing downloads…").color(fg2));
                return;
            }
            if app.feed.select {
                let n = app.feed.selected.len();
                if w::primary_icon(ui, &th, ICON_DOWNLOAD, &format!("Download {n}")).clicked() && n > 0 {
                    bulk(app, ui.ctx());
                }
                if w::outlined(ui, &th, "All").clicked() {
                    app.feed.selected = (0..app.feed.items.len()).collect();
                }
                if w::small_icon_btn(ui, &th, ICON_CLOSE, "Cancel selection", fg2).clicked() {
                    app.feed.select = false;
                    app.feed.selected.clear();
                }
            } else if w::tonal_icon(ui, &th, ICON_CHECKLIST, "Select").clicked() {
                app.feed.select = true;
            }
        });
    });
}

fn bulk(app: &mut App, ctx: &egui::Context) {
    let p = app.feed.shown;
    let server = app.cfg.server_for(p.id());
    let items: Vec<FeedItem> = app.feed.selected.iter().filter_map(|i| app.feed.items.get(*i).cloned()).collect();
    app.feed.bulk = Some(Task::spawn(ctx, move || {
        let res: Vec<_> = std::thread::scope(|s| {
            let hs: Vec<_> = items.chunks(4).map(|c| s.spawn(|| c.iter().map(|it| profiles::item_media(p, it, &server).map_err(|e| format!("{}: {e}", it.url))).collect::<Vec<_>>())).collect();
            hs.into_iter().flat_map(|h| h.join().unwrap()).collect()
        });
        let (mut ok, mut errs) = (vec![], vec![]);
        for r in res {
            match r {
                Ok(m) => ok.push(m),
                Err(e) => errs.push(e),
            }
        }
        (ok, errs)
    }));
}

/// Click handling shared by every layout: select mode toggles, otherwise opens details.
fn on_click(app: &mut App, ctx: &egui::Context, i: usize) {
    if app.feed.select {
        if !app.feed.selected.remove(&i) {
            app.feed.selected.insert(i);
        }
        return;
    }
    app.feed.detail = Some(i);
    app.feed.slide = 0;
    app.feed.detail_media = None;
    let p = app.feed.shown;
    let item = app.feed.items[i].clone();
    let server = app.cfg.server_for(p.id());
    app.feed.detail_task = Some(Task::spawn(ctx, move || profiles::item_media(p, &item, &server).map_err(|e| format!("{e:#}"))));
}

fn post_label(it: &FeedItem, i: usize) -> String {
    if it.title.is_empty() { format!("Post {} ({})", i + 1, it.kind) } else { crate::util::truncate_title(&it.title, 80) }
}

fn paint_thumb(app: &mut App, ui: &Ui, src: Option<&str>, rect: Rect, radius: u8) {
    match src.and_then(|s| app.thumbs.get(s)) {
        Some(tex) => thumbs::paint_cover(ui, &tex, rect, radius),
        None => {
            ui.painter().rect_filled(rect, radius, app.theme.surface_high);
        }
    }
}

fn paint_select(app: &App, ui: &Ui, i: usize, rect: Rect) {
    if !app.feed.select {
        return;
    }
    let on = app.feed.selected.contains(&i);
    let c = rect.right_top() + Vec2::new(-16.0, 16.0);
    if on {
        ui.painter().rect_stroke(rect, 4, egui::Stroke::new(3.0, app.theme.primary), egui::StrokeKind::Inside);
    }
    ui.painter().circle(c, 10.0, if on { app.theme.primary } else { Color32::from_black_alpha(90) }, egui::Stroke::new(2.0, Color32::WHITE));
    if on {
        ui.painter().text(c, egui::Align2::CENTER_CENTER, ICON_CHECK.codepoint, egui::FontId::new(14.0, ICON_CHECK.font_family()), app.theme.on_primary);
    }
}

fn overlay_text(ui: &Ui, pos: egui::Pos2, align: egui::Align2, text: &str) {
    let font = egui::FontId::proportional(12.5);
    let g = ui.painter().layout_no_wrap(text.to_string(), font, Color32::WHITE);
    let r = align.anchor_size(pos, g.size()).expand(3.0);
    ui.painter().rect_filled(r, super::R_SM, Color32::from_black_alpha(140));
    ui.painter().galley(r.min + Vec2::splat(3.0), g, Color32::WHITE);
}

fn grid(app: &mut App, ui: &mut Ui, cols: usize, aspect: f32, gap: f32, radius: u8, views: bool) {
    let ctx = ui.ctx().clone();
    let width = ui.available_width();
    let cell_w = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    let cell = Vec2::new(cell_w, cell_w * aspect);
    let n = app.feed.items.len();
    let mut clicked = None;
    for row in 0..n.div_ceil(cols) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, cell.y), Sense::hover());
        if !ui.is_rect_visible(rect) {
            ui.add_space(gap - ui.spacing().item_spacing.y);
            continue;
        }
        for c in 0..cols {
            let i = row * cols + c;
            if i >= n {
                break;
            }
            let r = Rect::from_min_size(rect.min + Vec2::new(c as f32 * (cell_w + gap), 0.0), cell);
            let resp = ui.interact(r, ui.scope_id().with(("cell", i)), Sense::click());
            let it = app.feed.items[i].clone();
            paint_thumb(app, ui, it.thumbnail.as_deref(), r, radius);
            if resp.hovered() {
                ui.painter().rect_filled(r, radius, Color32::from_white_alpha(18));
            }
            let kind_icon = match it.kind.as_str() {
                "album" => Some(ICON_FILTER_NONE),
                "video" if !views => Some(ICON_PLAY_ARROW),
                _ => None,
            };
            if let Some(k) = kind_icon {
                ui.painter().text(r.right_top() + Vec2::new(-14.0, 14.0), egui::Align2::CENTER_CENTER, k.codepoint, egui::FontId::new(18.0, k.font_family()), Color32::WHITE);
            }
            if views {
                if let Some(s) = &it.stats {
                    overlay_text(ui, r.left_bottom() + Vec2::new(6.0, -6.0), egui::Align2::LEFT_BOTTOM, s);
                }
            }
            if let Some(d) = &it.duration {
                overlay_text(ui, r.right_bottom() + Vec2::new(-6.0, -6.0), egui::Align2::RIGHT_BOTTOM, d);
            }
            if !it.title.is_empty() {
                resp.clone().on_hover_text(crate::util::truncate_title(&it.title, 200));
            }
            paint_select(app, ui, i, r);
            w::a11y(ui, &app.theme, &resp, egui::Role::Button, &post_label(&it, i), app.feed.select.then(|| app.feed.selected.contains(&i)), radius as f32);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(i);
            }
        }
        ui.add_space(gap - ui.spacing().item_spacing.y);
    }
    if let Some(i) = clicked {
        on_click(app, &ctx, i);
    }
}

fn wide(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let th = app.theme;
    let width = ui.available_width();
    let cols = if width > super::BREAKPOINT { 2 } else { 1 };
    let gap = 14.0;
    let cw = (width - gap * (cols as f32 - 1.0)) / cols as f32;
    let thumb_h = cw * 9.0 / 16.0;
    let cell_h = thumb_h + 58.0;
    let n = app.feed.items.len();
    let mut clicked = None;
    for row in 0..n.div_ceil(cols) {
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, cell_h), Sense::hover());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        for c in 0..cols {
            let i = row * cols + c;
            if i >= n {
                break;
            }
            let it = app.feed.items[i].clone();
            let r = Rect::from_min_size(rect.min + Vec2::new(c as f32 * (cw + gap), 0.0), Vec2::new(cw, cell_h));
            let tr = Rect::from_min_size(r.min, Vec2::new(cw, thumb_h));
            let resp = ui.interact(r, ui.scope_id().with(("wide", i)), Sense::click());
            paint_thumb(app, ui, it.thumbnail.as_deref(), tr, 12);
            if let Some(d) = &it.duration {
                overlay_text(ui, tr.right_bottom() + Vec2::new(-8.0, -8.0), egui::Align2::RIGHT_BOTTOM, d);
            }
            let title = ui.painter().layout(crate::util::truncate_title(&it.title, 110), egui::FontId::proportional(14.5), th.text, cw - 4.0);
            let title_h = title.size().y.min(38.0);
            ui.painter().with_clip_rect(Rect::from_min_size(tr.left_bottom() + Vec2::new(2.0, 6.0), Vec2::new(cw, 38.0))).galley(tr.left_bottom() + Vec2::new(2.0, 6.0), title, th.text);
            if let Some(s) = &it.stats {
                ui.painter().text(tr.left_bottom() + Vec2::new(2.0, 10.0 + title_h), egui::Align2::LEFT_TOP, s, egui::FontId::proportional(12.0), th.text2);
            }
            paint_select(app, ui, i, tr);
            w::a11y(ui, &th, &resp, egui::Role::Button, &post_label(&it, i), app.feed.select.then(|| app.feed.selected.contains(&i)), 12.0);
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                clicked = Some(i);
            }
        }
        ui.add_space(6.0);
    }
    if let Some(i) = clicked {
        on_click(app, &ctx, i);
    }
}

fn timeline(app: &mut App, ui: &mut Ui, p: Platform) {
    let ctx = ui.ctx().clone();
    let th = app.theme;
    let mut clicked = None;
    let profile = app.feed.profile.clone().unwrap_or_default();
    for i in 0..app.feed.items.len() {
        let it = app.feed.items[i].clone();
        let resp = egui::Frame::new().inner_margin(Margin::symmetric(4, 10)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                let (ar, _) = ui.allocate_exact_size(Vec2::splat(40.0), Sense::hover());
                match profile.avatar.as_deref().and_then(|a| app.thumbs.get(a)) {
                    Some(t) => thumbs::paint_cover(ui, &t, ar, 0),
                    None => {
                        ui.painter().rect_filled(ar, 0.0, w::brand(p));
                    }
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(if profile.display_name.is_empty() { &profile.username } else { &profile.display_name }).family(super::medium()));
                        ui.label(RichText::new(format!("@{}", profile.username.trim_start_matches('@'))).color(th.text2).size(super::TYPE_BODY));
                        if app.feed.select {
                            let mut on = app.feed.selected.contains(&i);
                            if ui.checkbox(&mut on, "").changed() {
                                clicked = Some(i);
                            }
                        }
                    });
                    if !it.title.is_empty() {
                        ui.label(crate::util::truncate_title(&it.title, 400));
                    }
                    if it.thumbnail.is_some() {
                        let wdt = ui.available_width().min(520.0);
                        let (r, _) = ui.allocate_exact_size(Vec2::new(wdt, wdt * 0.56), Sense::hover());
                        paint_thumb(app, ui, it.thumbnail.as_deref(), r, 14);
                        if it.kind == "video" {
                            ui.painter().rect_filled(egui::Rect::from_center_size(r.center(), Vec2::splat(44.0)), 0.0, Color32::from_black_alpha(160));
                            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, ICON_PLAY_ARROW.codepoint, egui::FontId::new(28.0, ICON_PLAY_ARROW.font_family()), Color32::WHITE);
                        }
                    }
                    ui.horizontal(|ui| {
                        if let Some(s) = &it.stats {
                            ui.label(RichText::new(s).size(12.0).color(th.text2));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if w::small_icon_btn(ui, &th, ICON_DOWNLOAD, "Download", th.primary).clicked() {
                                clicked = Some(i);
                            }
                        });
                    });
                });
            });
        });
        let sep = resp.response.rect;
        ui.painter().hline(sep.x_range(), sep.bottom(), egui::Stroke::new(1.0, th.outline));
        if resp.response.interact(Sense::click()).clicked() {
            clicked = Some(i);
        }
    }
    if let Some(i) = clicked {
        on_click(app, &ctx, i);
    }
}

fn tracks(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let th = app.theme;
    let mut clicked = None;
    for i in 0..app.feed.items.len() {
        let it = app.feed.items[i].clone();
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 60.0), Sense::click());
        if !ui.is_rect_visible(rect) {
            continue;
        }
        let sel = app.feed.selected.contains(&i);
        if resp.hovered() || sel {
            ui.painter().rect_filled(rect, super::R_SM, if sel { th.primary_container } else { th.surface_high });
        }
        ui.painter().text(rect.left_center() + Vec2::new(14.0, 0.0), egui::Align2::CENTER_CENTER, format!("{}", i + 1), egui::FontId::proportional(13.0), th.text2);
        let art = Rect::from_min_size(rect.min + Vec2::new(30.0, 6.0), Vec2::splat(48.0));
        paint_thumb(app, ui, it.thumbnail.as_deref(), art, 6);
        let tx = art.right() + 12.0;
        let title = ui.painter().layout_no_wrap(crate::util::truncate_title(&it.title, 80), egui::FontId::proportional(14.5), th.text);
        ui.painter().with_clip_rect(Rect::from_min_max(egui::pos2(tx, rect.top()), egui::pos2(rect.right() - 70.0, rect.bottom()))).galley(egui::pos2(tx, rect.top() + 12.0), title, th.text);
        if let Some(s) = it.stats.as_ref().or(Some(&it.kind)) {
            ui.painter().text(egui::pos2(tx, rect.top() + 34.0), egui::Align2::LEFT_TOP, s, egui::FontId::proportional(12.0), th.text2);
        }
        w::a11y(ui, &th, &resp, egui::Role::Button, &post_label(&it, i), app.feed.select.then_some(sel), 10.0);
        if let Some(d) = &it.duration {
            ui.painter().text(rect.right_center() + Vec2::new(-14.0, 0.0), egui::Align2::RIGHT_CENTER, d, egui::FontId::proportional(12.5), th.text2);
        }
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
    }
    if let Some(i) = clicked {
        on_click(app, &ctx, i);
    }
}

/// Post detail dialog with the download options.
type Enqueue = Option<(MediaInfo, Vec<crate::model::MediaItem>)>;

/// Image URLs of a photo post (carousel pages), covers excluded.
fn photo_urls(m: &MediaInfo) -> Vec<String> {
    m.downloads.iter().filter(|d| d.is_image() && !d.kind.to_lowercase().contains("cover")).map(|d| d.url.clone()).filter(|u| u.starts_with("http")).collect()
}

/// Post popup: the media stage (video player or photo carousel) with the details beside it on wide windows.
pub fn modal(app: &mut App, ctx: &egui::Context) {
    let Some(i) = app.feed.detail else { return };
    let Some(it) = app.feed.items.get(i).cloned() else {
        app.feed.detail = None;
        return;
    };
    let th = app.theme;
    let mut close = false;
    let mut enqueue: Enqueue = None;
    let screen = ctx.content_rect();
    let wide = screen.width() >= 760.0;
    let modal_w = if wide { (screen.width() - 80.0).min(1040.0) } else { screen.width().min(480.0) - 24.0 };
    let max_h = if wide { (screen.height() - 96.0).clamp(320.0, 780.0) } else { (screen.height() * 0.58).clamp(240.0, 600.0) };
    let r = egui::Modal::new(egui::Id::unique("post_detail")).frame(egui::Frame::new().fill(th.surface).corner_radius(super::R_MD).inner_margin(Margin::same(16))).show(ctx, |ui| {
        ui.set_width(modal_w - 32.0);
        let media = app.feed.detail_media.as_ref().and_then(|m| m.as_ref().ok()).cloned();
        if wide {
            ui.horizontal_top(|ui| {
                let stage_max = Vec2::new((modal_w - 32.0) * 0.6, max_h);
                ui.allocate_ui(stage_max, |ui| stage(app, ui, ctx, &it, media.as_ref(), stage_max));
                ui.add_space(20.0);
                ui.vertical(|ui| details(app, ui, &it, &mut close, &mut enqueue));
            });
        } else {
            post_header(app, ui, &it, &mut close);
            stage(app, ui, ctx, &it, media.as_ref(), Vec2::new(modal_w - 32.0, max_h));
            ui.add_space(8.0);
            details_body(app, ui, &it, &mut enqueue);
        }
    });
    if let Some((m, items)) = enqueue {
        let cfg = app.cfg.clone();
        app.jobs.enqueue(ctx, &m, items, &cfg, false);
        app.toast("Added to downloads", false);
        close = true;
    }
    if close || r.should_close() {
        app.feed.detail = None;
        app.feed.detail_media = None;
        app.feed.detail_task = None;
        app.feed.player.reset();
        app.feed.slide = 0;
    }
}

fn post_header(app: &mut App, ui: &mut Ui, it: &FeedItem, close: &mut bool) {
    let th = app.theme;
    ui.horizontal(|ui| {
        ui.label(RichText::new(app.feed.shown.name()).family(super::medium()).color(th.primary));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if w::small_icon_btn(ui, &th, ICON_CLOSE, "Close", th.text2).clicked() {
                *close = true;
            }
            if w::small_icon_btn(ui, &th, ICON_OPEN_IN_NEW, "Open post", th.text2).clicked() {
                let _ = open::that(&it.url);
            }
            if w::small_icon_btn(ui, &th, ICON_CONTENT_COPY, "Copy link", th.text2).clicked() {
                w::clipboard_set(&it.url);
            }
        });
    });
}

fn details(app: &mut App, ui: &mut Ui, it: &FeedItem, close: &mut bool, enqueue: &mut Enqueue) {
    post_header(app, ui, it, close);
    ui.add_space(8.0);
    details_body(app, ui, it, enqueue);
}

fn details_body(app: &mut App, ui: &mut Ui, it: &FeedItem, enqueue: &mut Enqueue) {
    let th = app.theme;
    if !it.title.is_empty() {
        egui::ScrollArea::vertical().max_height(140.0).id_salt("post_title").show(ui, |ui| ui.label(RichText::new(&it.title).size(15.0)));
    }
    if let Some(s) = &it.stats {
        ui.label(RichText::new(s).size(12.0).color(th.text2));
    }
    ui.add_space(6.0);
    let sep = ui.cursor().min.y;
    ui.painter().hline(ui.max_rect().x_range(), sep, egui::Stroke::new(1.0, th.outline));
    ui.add_space(10.0);
    match &app.feed.detail_media {
        None => {
            ui.horizontal(|ui| {
                ui.add(egui::Spinner::new().color(th.primary));
                ui.label(RichText::new("Finding download links…").color(th.text2));
            });
        }
        Some(Err(e)) => {
            ui.label(RichText::new(e).color(th.error));
        }
        Some(Ok(m)) => {
            egui::ScrollArea::vertical().max_height(260.0).id_salt("dl_items").show(ui, |ui| {
                for (k, d) in m.downloads.iter().enumerate() {
                    ui.horizontal(|ui| {
                        if let Some(v) = app.feed.detail_pick.get_mut(k) {
                            ui.checkbox(v, d.display_title());
                        }
                        if let Some(q) = &d.quality {
                            ui.label(RichText::new(q).size(12.0).color(th.text2));
                        }
                    });
                }
            });
            ui.add_space(6.0);
            let n = app.feed.detail_pick.iter().filter(|b| **b).count();
            if w::primary_icon(ui, &th, ICON_DOWNLOAD, &format!("Download ({n})")).clicked() && n > 0 {
                let items: Vec<_> = m.downloads.iter().zip(&app.feed.detail_pick).filter(|(_, b)| **b).map(|(d, _)| d.clone()).collect();
                *enqueue = Some((m.clone(), items));
            }
        }
    }
}

/// Fits `aspect` (w/h) inside `max`.
fn fit(aspect: f32, max: Vec2) -> Vec2 {
    let w = max.x.min(max.y * aspect);
    Vec2::new(w, w / aspect)
}

fn paint_contained(p: &egui::Painter, tex: &egui::TextureHandle, r: Rect) {
    let [tw, tht] = tex.resolution();
    let s = (r.width() / tw as f32).min(r.height() / tht as f32);
    let fit = Rect::from_center_size(r.center(), Vec2::new(tw as f32 * s, tht as f32 * s));
    p.image(tex.id(), fit, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
}

fn round_btn(ui: &mut Ui, id: &str, center: egui::Pos2, icon: egui_material_icons::MaterialIcon, size: f32, show: bool) -> egui::Response {
    let rect = Rect::from_center_size(center, Vec2::splat(size));
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click());
    if show {
        let p = ui.painter();
        p.circle_filled(center, size / 2.0, Color32::from_black_alpha(if r.hovered() { 190 } else { 120 }));
        p.text(center, egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(size * 0.6, icon.font_family()), Color32::WHITE);
    }
    r.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// The media area: a photo carousel for photo posts, a player for videos, else the cover.
fn stage(app: &mut App, ui: &mut Ui, ctx: &egui::Context, it: &FeedItem, media: Option<&MediaInfo>, max: Vec2) {
    let thumb = it.thumbnail.as_deref().and_then(|s| app.thumbs.get(s));
    let photos = media.map(photo_urls).unwrap_or_default();
    let has_video = media.is_some_and(|m| super::player::video_item(m).is_some());
    if !photos.is_empty() && (!has_video || it.kind == "album" || it.kind == "photo") {
        return carousel(&mut app.thumbs, ui, &photos, thumb, max, &mut app.feed.slide, false);
    }
    let playable = has_video && it.kind != "photo" && it.kind != "album";
    let portrait = thumb.as_ref().map_or(true, |t| t.resolution()[1] > t.resolution()[0]);
    let size = fit(if portrait { 9.0 / 16.0 } else { 16.0 / 9.0 }, max);
    let (r, resp) = ui.allocate_exact_size(size, if playable { Sense::click_and_drag() } else { Sense::hover() });
    let pl = &mut app.feed.player;
    if playable && !pl.autoplayed {
        pl.autoplayed = true;
        pl.toggle(ctx, media.unwrap(), portrait);
    }
    let frame = pl.update(ctx).cloned();
    let p = ui.painter_at(r);
    p.rect_filled(r, super::R_SM, Color32::BLACK);
    if let Some(tex) = frame.as_ref().or(thumb.as_ref()) {
        paint_contained(&p, tex, r);
    }
    if !playable {
        if media.is_none() {
            ui.put(Rect::from_center_size(r.center(), Vec2::splat(40.0)), egui::Spinner::new().size(32.0).color(Color32::WHITE));
        }
        return;
    }
    let hovered = ui.rect_contains_pointer(r);
    if pl.busy() {
        ui.put(Rect::from_center_size(r.center(), Vec2::splat(40.0)), egui::Spinner::new().size(36.0).color(Color32::WHITE));
    } else if !pl.playing {
        p.circle_filled(r.center(), 34.0, Color32::from_black_alpha(130));
        p.text(r.center(), egui::Align2::CENTER_CENTER, ICON_PLAY_ARROW.codepoint, egui::FontId::new(44.0, ICON_PLAY_ARROW.font_family()), Color32::WHITE);
    }
    let (pos, dur) = (pl.position(), pl.duration());
    // Sound toggle top-right, like feed apps; always visible so its state is clear.
    let icon = if pl.muted { ICON_VOLUME_OFF } else { ICON_VOLUME_UP };
    let snd = round_btn(ui, "sound", egui::pos2(r.right() - 28.0, r.top() + 28.0), icon, 38.0, true).on_hover_text(if pl.muted { "Unmute" } else { "Mute" });
    // Bottom: soft shade with time while hovering, and a thin seek bar on the edge.
    let bar = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 16.0), r.right_bottom());
    let bar_r = ui.interact(bar, ui.scope_id().with("seek"), Sense::click_and_drag()).on_hover_cursor(egui::CursorIcon::PointingHand);
    if hovered || !pl.playing {
        for k in 0..12 {
            let t = k as f32 / 12.0;
            let band = Rect::from_min_max(egui::pos2(r.left(), r.bottom() - 64.0 + t * 64.0), egui::pos2(r.right(), r.bottom() - 64.0 + (t + 1.0 / 12.0) * 64.0));
            p.rect_filled(band, 0, Color32::from_black_alpha((t * 150.0) as u8));
        }
        let label = match dur {
            Some(d) => format!("{} / {}", crate::tools::fmt_ts(pos as f64), crate::tools::fmt_ts(d as f64)),
            None => crate::tools::fmt_ts(pos as f64),
        };
        p.text(egui::pos2(r.left() + 14.0, r.bottom() - 26.0), egui::Align2::LEFT_CENTER, label, egui::FontId::monospace(12.0), Color32::WHITE);
    }
    let y = r.bottom() - 3.0;
    let thick = if bar_r.hovered() || bar_r.dragged() { 5.0 } else { 3.0 };
    p.hline(r.x_range(), y, egui::Stroke::new(thick, Color32::from_white_alpha(50)));
    if let Some(d) = dur.filter(|d| *d > 0.0) {
        let x = r.left() + r.width() * (pos / d).clamp(0.0, 1.0);
        p.hline(r.left()..=x, y, egui::Stroke::new(thick, Color32::WHITE));
        if bar_r.hovered() || bar_r.dragged() {
            p.circle_filled(egui::pos2(x, y), 7.0, Color32::WHITE);
        }
        if let Some(pt) = bar_r.interact_pointer_pos().filter(|_| bar_r.drag_stopped() || bar_r.clicked()) {
            pl.seek(ctx, d * ((pt.x - r.left()) / r.width()).clamp(0.0, 1.0));
        }
    }
    let m = media.unwrap();
    if snd.clicked() {
        let muted = !pl.muted;
        pl.set_muted(ctx, muted);
    } else if resp.clicked() && !bar_r.hovered() {
        pl.toggle(ctx, m, portrait);
    }
    if ui.input(|i| i.key_pressed(egui::Key::Space)) {
        pl.toggle(ctx, m, portrait);
    }
    if let Some(e) = &pl.error {
        ui.label(RichText::new(e).size(12.0).color(app.theme.error));
    }
}

/// Photo posts: swipe or arrow through the pages, with dots and a page counter.
/// `fill`: take all of `max` (a viewer) instead of shrinking to the first photo's shape (a popup).
pub fn carousel(thumbs: &mut thumbs::Thumbs, ui: &mut Ui, photos: &[String], thumb: Option<egui::TextureHandle>, max: Vec2, slide: &mut usize, fill: bool) {
    let n = photos.len();
    let mut k = (*slide).min(n - 1);
    let key = |u: &str| format!("full:{u}");
    let cur = thumbs.get(&key(&photos[k]));
    for j in [k + 1, k.wrapping_sub(1)] {
        if let Some(u) = photos.get(j) {
            thumbs.get(&key(u)); // preload neighbours
        }
    }
    let first = thumbs.get(&key(&photos[0])).or(thumb.clone());
    let aspect = first.as_ref().map_or(3.0 / 4.0, |t| t.resolution()[0] as f32 / t.resolution()[1] as f32).clamp(0.5, 1.8);
    let (r, resp) = ui.allocate_exact_size(if fill { max } else { fit(aspect, max) }, Sense::click_and_drag());
    let p = ui.painter_at(r);
    p.rect_filled(r, super::R_SM, Color32::BLACK);
    match cur.as_ref().or(if k == 0 { thumb.as_ref() } else { None }) {
        Some(t) => paint_contained(&p, t, r),
        None => {
            ui.put(Rect::from_center_size(r.center(), Vec2::splat(40.0)), egui::Spinner::new().size(32.0).color(Color32::WHITE));
        }
    }
    if n > 1 {
        let hovered = ui.rect_contains_pointer(r);
        let prev = round_btn(ui, "prev", egui::pos2(r.left() + 30.0, r.center().y), ICON_CHEVRON_LEFT, 40.0, hovered && k > 0);
        let next = round_btn(ui, "next", egui::pos2(r.right() - 30.0, r.center().y), ICON_CHEVRON_RIGHT, 40.0, hovered && k + 1 < n);
        // Swipe: add up the drag, decide when it is released.
        let acc = ui.ctx().data(|d| d.get_temp::<f32>(resp.id)).unwrap_or(0.0) + resp.drag_delta().x;
        let total = if resp.drag_stopped() { acc } else { 0.0 };
        ui.ctx().data_mut(|d| if resp.dragged() && !resp.drag_stopped() { d.insert_temp(resp.id, acc); } else { d.remove::<f32>(resp.id); });
        let (left, right) = ui.input(|i| (i.key_pressed(egui::Key::ArrowLeft), i.key_pressed(egui::Key::ArrowRight)));
        if (prev.clicked() || left || total > 50.0) && k > 0 {
            k -= 1;
        } else if (next.clicked() || right || total < -50.0) && k + 1 < n {
            k += 1;
        }
        // Counter pill top-right, dots along the bottom.
        let label = format!("{} / {n}", k + 1);
        let g = p.layout_no_wrap(label, egui::FontId::proportional(12.0), Color32::WHITE);
        let pill = Rect::from_min_size(egui::pos2(r.right() - g.size().x - 30.0, r.top() + 12.0), g.size() + Vec2::new(18.0, 8.0));
        p.rect_filled(pill, 12, Color32::from_black_alpha(140));
        p.galley(pill.min + Vec2::new(9.0, 4.0), g, Color32::WHITE);
        let dots = n.min(12);
        let x0 = r.center().x - (dots as f32 - 1.0) * 6.0;
        for d in 0..dots {
            let on = d == k.min(dots - 1);
            p.circle_filled(egui::pos2(x0 + d as f32 * 12.0, r.bottom() - 16.0), if on { 4.0 } else { 3.0 }, if on { Color32::WHITE } else { Color32::from_white_alpha(110) });
        }
    }
    *slide = k;
}
