//! Home: media-link card, Paste + Analyze, and results.

use eframe::egui::{self, Color32, Margin, Rect, RichText, Ui, Vec2};
use egui_material_icons::icons::*;

use std::time::Duration;

use super::{App, fetch::Fetch, thumbs, widgets as w};
use crate::model::MediaInfo;
use crate::platform::{self, ALL};
use crate::util::extract_urls;

pub struct ResultCard {
    pub info: MediaInfo,
    pub selected: Vec<bool>,
    pub as_pdf: bool,
    /// Shown as one row instead of the full card.
    minimized: bool,
    /// Already sent to Downloads, so "Download all" leaves it out.
    sent: bool,
}

impl ResultCard {
    /// Ticked files. Starts as the best resolution of everything in the post.
    fn picked(&self) -> Vec<crate::model::MediaItem> {
        self.info.downloads.iter().zip(&self.selected).filter(|(_, s)| **s).map(|(d, _)| d.clone()).collect()
    }

    pub fn new(info: MediaInfo) -> Self {
        let picks = crate::mcp::best_pick(&info);
        let selected = (0..info.downloads.len()).map(|i| picks.contains(&i)).collect();
        ResultCard { info, selected, as_pdf: false, minimized: false, sent: false }
    }
}

#[derive(Default)]
pub struct HomeState {
    pub input: String,
    pub batch: bool,
    fetch: Option<Fetch>,
    /// The last Minimize all / Expand all choice; None = batches arrive minimized, single links open.
    minimize: Option<bool>,
    pub results: Vec<ResultCard>,
    errors: Vec<(String, String)>,
    clip_offer: Option<String>,
    last_clip: String,
    focus: bool,
    debug_all: bool,
    /// Photo viewer: (result card, photo position).
    viewer: Option<(usize, usize)>,
}

impl HomeState {
    pub fn back(&mut self) -> bool {
        self.viewer.take().is_some()
    }

    pub fn offer_clipboard(&mut self, text: &str) {
        if text == self.last_clip {
            return;
        }
        self.last_clip = text.to_string();
        if let Some(u) = extract_urls(text).into_iter().find(|u| platform::detect(u).is_some()) {
            if !self.input.contains(&u) {
                self.clip_offer = Some(u);
            }
        }
    }
}

pub fn analyze(app: &mut App, ctx: &egui::Context) {
    let urls: Vec<String> = extract_urls(&app.home.input);
    if urls.is_empty() {
        app.toast("Paste a link first.", true);
        return;
    }
    app.home.batch |= urls.len() > 1;
    app.home.errors.retain(|(u, _)| app.home.fetch.is_some() && !urls.contains(u));
    let links: Vec<(String, String)> = urls.into_iter().map(|u| (u.clone(), platform::detect(&u).map(|p| app.cfg.server_for(p.id())).unwrap_or("auto".into()))).collect();
    if app.home.fetch.as_ref().is_some_and(|f| f.append(links.clone())) {
        return;
    }
    let c = ctx.clone();
    let (parallel, delay) = limits(&app.cfg);
    app.home.fetch = Some(Fetch::start(links, parallel, delay, |u, sv| crate::scrapers::scrape(u, sv).map_err(|e| format!("{e:#}")), move || c.request_repaint()));
}

fn limits(cfg: &crate::store::Config) -> (usize, Duration) {
    (cfg.batch_parallel.clamp(1, MAX_PARALLEL), Duration::from_secs(cfg.batch_delay_secs.min(MAX_DELAY)))
}

const MAX_PARALLEL: usize = 8;
const MAX_DELAY: u64 = 60;

/// Moves finished links into the results. Runs every frame, whatever page is open.
pub fn poll(app: &mut App, ctx: &egui::Context) {
    let Some(f) = &app.home.fetch else { return };
    let batch = app.home.batch || f.snapshot().total > 1;
    for (u, r) in f.take_ready() {
        match r {
            Ok(info) => {
                let mut card = ResultCard::new(info);
                card.minimized = app.home.minimize.unwrap_or(batch);
                let old = app.home.results.iter().position(|c| c.info.source_url == card.info.source_url);
                match old {
                    // Batches keep the order of the links, and rows never move while more load.
                    Some(i) if batch => app.home.results[i] = card,
                    None if batch => app.home.results.push(card),
                    _ => {
                        if let Some(i) = old {
                            app.home.results.remove(i);
                        }
                        app.home.results.insert(0, card);
                        app.home.viewer = None;
                    }
                }
            }
            Err(e) => app.home.errors.push((u, e)),
        }
    }
    if f.finished() {
        // The box keeps what still needs work: failed links, links left by Stop, and new text.
        let (ok, rest) = f.split();
        if batch {
            let mut left = rest;
            left.extend(extract_urls(&app.home.input).into_iter().filter(|u| !ok.contains(u)));
            let mut seen = std::collections::HashSet::new();
            left.retain(|u| seen.insert(u.clone()));
            app.home.batch |= left.len() > 1;
            app.home.input = left.join("\n");
        } else if rest.is_empty() {
            app.home.input.clear();
        }
        app.home.fetch = None;
        if std::mem::take(&mut app.home.debug_all) {
            download_all(app, ctx);
        }
    }
}

/// Batch pace: how many links load together and how long to wait between them.
fn pace(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let (l1, d1) = (app.t("batch-parallel", "Links at the same time"), app.t("batch-parallel-desc", "Lower is safer against blocks"));
    let (l2, d2) = (app.t("batch-delay", "Wait between links"), app.t("batch-delay-desc", "Seconds before the next link starts"));
    let mut save = false;
    let mut changed = |r: egui::Response| save |= r.drag_stopped() || (r.changed() && !r.dragged());
    ui.add_space(8.0);
    w::row(ui, &th, &l1, &d1, |ui| changed(ui.add(egui::Slider::new(&mut app.cfg.batch_parallel, 1..=MAX_PARALLEL))));
    w::row(ui, &th, &l2, &d2, |ui| changed(ui.add(egui::Slider::new(&mut app.cfg.batch_delay_secs, 0..=MAX_DELAY).suffix(" s"))));
    if save {
        let _ = app.cfg.save();
    }
    if let Some(f) = &app.home.fetch {
        let (p, d) = limits(&app.cfg);
        f.set_limits(p, d);
    }
}

/// Queue progress with Pause and Stop.
fn progress(app: &App, ui: &mut Ui) {
    let th = app.theme;
    let Some(f) = &app.home.fetch else { return };
    let s = f.snapshot();
    ui.add_space(6.0);
    if s.total < 2 {
        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(2.0).corner_radius(0).fill(th.primary));
        return;
    }
    ui.add(egui::ProgressBar::new(s.done as f32 / s.total as f32).desired_height(3.0).corner_radius(0).fill(th.primary));
    ui.add_space(4.0);
    let mut parts = vec![format!("{} / {}", s.done, s.total)];
    if s.fetching > 0 {
        parts.push(format!("{} {}", s.fetching, app.t("batch-loading", "loading")));
    }
    if s.stopped {
        parts.push(app.t("batch-stopping", "stopping"));
    } else if s.paused {
        parts.push(app.t("batch-paused", "paused"));
    } else if s.waiting > 0 && !s.next_in.is_zero() {
        parts.push(format!("{} {} s", app.t("batch-next-in", "next in"), s.next_in.as_secs_f32().ceil()));
        ui.ctx().request_repaint_after(Duration::from_millis(250));
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new(parts.join(" · ")).size(13.0).color(th.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if s.stopped {
                return;
            }
            if w::small_icon_btn(ui, &th, ICON_STOP, &app.t("btn-stop", "Stop"), th.text).clicked() {
                f.stop();
            }
            let (icon, tip) = if s.paused { (ICON_PLAY_ARROW, app.t("batch-resume", "Resume")) } else { (ICON_PAUSE, app.t("batch-pause", "Pause")) };
            if w::small_icon_btn(ui, &th, icon, &tip, th.text).clicked() {
                f.set_paused(!s.paused);
            }
        });
    });
}

/// Queues every result not sent yet. `Jobs` limits how many files download at once.
fn download_all(app: &mut App, ctx: &egui::Context) {
    let cfg = app.cfg.clone();
    for c in app.home.results.iter_mut().filter(|c| !c.sent && c.selected.contains(&true)) {
        c.sent = true;
        app.jobs.enqueue(ctx, &c.info, c.picked(), &cfg, c.as_pdf);
    }
    app.toast("Added to downloads", false);
}

/// Screenshot harness: `all:<links>` analyses the links, then presses Download all.
pub fn debug_download_all(app: &mut App, ctx: &egui::Context, links: &str) {
    app.home.input = links.to_string();
    app.home.debug_all = true;
    analyze(app, ctx);
}

/// Actions for all results: Download all, minimize or expand, clear.
fn toolbar(app: &mut App, ui: &mut Ui, ctx: &egui::Context) {
    let th = app.theme;
    let left = app.home.results.iter().filter(|c| !c.sent && c.selected.contains(&true)).count();
    let all_min = app.home.results.iter().all(|c| c.minimized);
    ui.add_space(16.0);
    ui.horizontal_wrapped(|ui| {
        let label = format!("{} ({left})", app.t("btn-download-all-title", "Download All"));
        let tip = app.t("batch-best-tip", "Saves every video and photo in its best resolution");
        ui.add_enabled_ui(left > 0, |ui| {
            if w::primary_icon(ui, &th, ICON_DOWNLOAD, &label).on_hover_text(tip).clicked() {
                download_all(app, ctx);
            }
        });
        let label = if all_min { app.t("batch-expand-all", "Expand all") } else { app.t("batch-minimize-all", "Minimize all") };
        if w::outlined(ui, &th, &label).clicked() {
            app.home.minimize = Some(!all_min);
            app.home.results.iter_mut().for_each(|c| c.minimized = !all_min);
        }
        if w::outlined(ui, &th, &app.t("btn-clear", "Clear")).clicked() {
            app.home.results.clear();
            app.home.viewer = None;
        }
    });
}

enum RowAction {
    Expand,
    Download,
    Remove,
}

/// A minimized result: thumbnail, title, best quality and actions on one line.
fn compact_row(ui: &mut Ui, th: &super::Theme, thumbs: &mut thumbs::Thumbs, tr: &super::i18n::I18n, card: &ResultCard) -> Option<RowAction> {
    let mut act = None;
    egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(Margin::symmetric(10, 8)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::hover());
            match card.info.thumbnail.as_deref().and_then(|t| thumbs.get(t)) {
                Some(tex) => thumbs::paint_cover(ui, &tex, rect, super::R_SM),
                None => {
                    ui.painter().rect_filled(rect, super::R_SM, th.surface_high);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ICON_IMAGE.codepoint, egui::FontId::new(20.0, ICON_IMAGE.font_family()), th.text2);
                }
            }
            // Three icon buttons with their spacing.
            let actions_w = 3.0 * (44.0 + ui.spacing().item_spacing.x) + 4.0;
            let r = ui.allocate_ui(Vec2::new((ui.available_width() - actions_w).max(80.0), 44.0), |ui| {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(&card.info.title).family(super::medium()).size(super::TYPE_BODY)).selectable(false).truncate());
                    let what = match card.picked().as_slice() {
                        [d] => d.quality.clone().unwrap_or_else(|| d.display_title()),
                        v => format!("{} {}", v.len(), tr.t("gallery-count-items", "items")),
                    };
                    let mut meta = vec![card.info.platform.clone()];
                    meta.extend(card.info.author.clone());
                    meta.push(what);
                    ui.add(egui::Label::new(RichText::new(meta.join(" · ")).size(12.0).color(th.text2)).selectable(false).truncate());
                });
            });
            let title = ui.interact(r.response.rect, ui.scope_id().with("expand"), egui::Sense::click());
            if title.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                act = Some(RowAction::Expand);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::small_icon_btn(ui, th, ICON_CLOSE, "Remove", th.text2).clicked() {
                    act = Some(RowAction::Remove);
                }
                if w::small_icon_btn(ui, th, ICON_EXPAND_MORE, &tr.t("batch-expand", "Expand"), th.text2).clicked() {
                    act = Some(RowAction::Expand);
                }
                let (icon, color) = if card.sent { (ICON_CHECK, th.success) } else { (ICON_DOWNLOAD, th.text) };
                if w::small_icon_btn(ui, th, icon, &tr.t("label-download", "Download"), color).clicked() {
                    act = Some(RowAction::Download);
                }
            });
        });
    });
    act
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();

    // Input: a full-width field (clear and batch toggle only). Actions sit below it.
    let hint = if app.home.batch { app.t("placeholder-batch-link", "Paste multiple links (one per line)...") } else { app.t("placeholder-paste-link", "Paste link here...") };
    let busy = app.home.fetch.is_some();
    let focus_t = ctx.animate_bool_with_time(ui.scope_id().with("hero_focus"), app.home.focus, 0.15);
    let mut go = false;
    let mut focus = false;
    egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline.lerp_to_gamma(th.text, focus_t))).inner_margin(Margin { left: 16, right: 4, top: 4, bottom: 4 }).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal(|ui| {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tip = if app.home.batch { "Single link" } else { "Several links at once" };
                if w::small_icon_btn(ui, &th, if app.home.batch { ICON_CHECKLIST } else { ICON_FORMAT_LIST_BULLETED }, tip, if app.home.batch { th.text } else { th.text2 }).clicked() {
                    app.home.batch = !app.home.batch;
                }
                if !app.home.input.is_empty() && !app.home.batch && w::small_icon_btn(ui, &th, ICON_CLOSE, "Clear", th.text2).clicked() {
                    app.home.input.clear();
                }
                if app.home.batch {
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label(RichText::new("One link per line").color(th.text2)));
                } else {
                    let resp = ui.add(
                        egui::TextEdit::singleline(&mut app.home.input).id_salt("home_input")
                            .hint_text(RichText::new(&hint).color(th.text2))
                            .frame(egui::Frame::NONE)
                            .font(egui::FontId::proportional(16.0))
                            .align(egui::Align2::LEFT_CENTER)
                            .min_size(Vec2::new(0.0, 48.0))
                            .desired_width(ui.available_width()),
                    );
                    focus = resp.has_focus();
                    if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                        go = true;
                    }
                }
            });
        });
        if app.home.batch {
            let r = ui.add(egui::TextEdit::multiline(&mut app.home.input).id_salt("home_input_multi").hint_text(hint).desired_rows(5).frame(egui::Frame::NONE).desired_width(ui.available_width() - 12.0));
            focus = r.has_focus();
        }
    });
    app.home.focus = focus;

    // Detected platform and server, quietly, under the field.
    if let Some(p) = extract_urls(&app.home.input).first().and_then(|u| platform::detect(u)) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            w::platform_dot(ui, p, 18.0);
            ui.label(RichText::new(p.name()).size(13.0).color(th.text2));
            let servers = p.servers();
            if !servers.is_empty() {
                let cur = app.cfg.server_for(p.id());
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Short name in the box ("Auto", "Server 1"); the list keeps the full explanation.
                    let short = servers.iter().find(|s| s.0 == cur).map(|s| s.1).unwrap_or("Auto").split(" (").next().unwrap_or("Auto");
                    egui::ComboBox::from_id_salt("home_server").selected_text(short).show_ui(ui, |ui| {
                        for (id, label) in servers {
                            if ui.selectable_label(cur == *id, *label).clicked() {
                                app.cfg.servers.insert(p.id().into(), id.to_string());
                                let _ = app.cfg.save();
                            }
                        }
                    });
                });
            }
        });
    }

    if app.home.batch || app.home.fetch.as_ref().is_some_and(|f| f.snapshot().total > 1) {
        pace(app, ui);
    }

    // Actions: Paste (secondary) and Analyze (primary, fills the rest).
    ui.add_space(10.0);
    let mut paste = false;
    ui.horizontal(|ui| {
        paste = w::tonal_icon(ui, &th, ICON_CONTENT_PASTE, &app.t("aria-paste", "Paste")).clicked();
        let label = if busy {
            app.t("btn-processing", "Processing...")
        } else if app.home.batch {
            app.t("btn-analyze-batch", "Analyze All")
        } else {
            app.t("btn-analyze", "Analyze")
        };
        let width = ui.available_width();
        ui.add_enabled_ui(!busy, |ui| {
            if w::chamfer_button(ui, &th, RichText::new(label).family(super::medium()).color(th.on_primary), th.primary, th.on_primary, egui::Stroke::NONE, width).clicked() {
                go = true;
            }
        });
    });
    progress(app, ui);
    if paste {
        match w::clipboard_get() {
            Some(t) if app.home.batch => {
                if !app.home.input.ends_with('\n') && !app.home.input.is_empty() {
                    app.home.input.push('\n');
                }
                app.home.input.push_str(t.trim());
            }
            Some(t) => {
                app.home.input = extract_urls(&t).into_iter().next().unwrap_or(t);
                go = true;
            }
            None => app.toast("Clipboard is empty.", true),
        }
    }
    if go && !busy {
        analyze(app, &ctx);
    }

    if let Some(u) = app.home.clip_offer.clone() {
        ui.add_space(8.0);
        egui::Frame::new().fill(th.primary_container).corner_radius(super::R_SM).inner_margin(Margin::symmetric(12, 8)).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(ICON_CONTENT_PASTE_GO.outlined().rich_text().color(th.on_primary_container));
                ui.label(RichText::new(format!("Link in clipboard: {}", crate::util::truncate_title(&u, 48))).color(th.on_primary_container));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if w::small_icon_btn(ui, &th, ICON_CLOSE, "Dismiss", th.on_primary_container).clicked() {
                        app.home.clip_offer = None;
                    }
                    if ui.button(RichText::new(app.t("btn-analyze", "Analyze")).color(th.on_primary_container)).clicked() {
                        app.home.input = u.clone();
                        app.home.clip_offer = None;
                        analyze(app, &ctx);
                    }
                });
            });
        });
    }

    for (u, e) in app.home.errors.clone() {
        ui.add_space(8.0);
        egui::Frame::new().fill(th.error.gamma_multiply(0.12)).corner_radius(super::R_SM).inner_margin(Margin::same(12)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(crate::util::truncate_title(&u, 70)).size(12.0).color(th.text2));
            ui.label(RichText::new(e).color(th.error));
            if let Some(p) = platform::detect(&u) {
                if !crate::cookies::logged_in(p) && super::settings::can_login() && ui.link(format!("Log in to {} and retry", p.name())).clicked() {
                    super::settings::start_login(app, &ctx, p, None);
                }
            }
        });
    }

    // Results
    if app.home.results.len() > 1 {
        toolbar(app, ui, &ctx);
    }
    let mut remove = None;
    let mut open_viewer = None;
    let cfg = app.cfg.clone();
    for (ci, card) in app.home.results.iter_mut().enumerate() {
        if card.minimized {
            ui.add_space(6.0);
            let act = ui.push_id(("row", &card.info.source_url), |ui| compact_row(ui, &th, &mut app.thumbs, &app.tr, card)).inner;
            match act {
                Some(RowAction::Expand) => card.minimized = false,
                Some(RowAction::Remove) => remove = Some(ci),
                Some(RowAction::Download) => {
                    let items = card.picked();
                    card.sent |= !items.is_empty();
                    app.jobs.enqueue(&ctx, &card.info, items, &cfg, card.as_pdf);
                }
                None => {}
            }
            continue;
        }
        ui.add_space(12.0);
        let mut enqueue = None;
        w::card(ui, &th, |ui| {
            ui.horizontal(|ui| {
                let size = Vec2::new(96.0, 96.0);
                let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
                match card.info.thumbnail.as_deref().and_then(|t| app.thumbs.get(t)) {
                    Some(tex) => thumbs::paint_cover(ui, &tex, rect, super::R_SM),
                    None => {
                        ui.painter().rect_filled(rect, super::R_SM, th.surface_high);
                        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ICON_IMAGE.codepoint, egui::FontId::new(32.0, ICON_IMAGE.font_family()), th.text2);
                    }
                }
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        if let Some(p) = platform::Platform::from_id(&card.info.platform) {
                            w::platform_dot(ui, p, 16.0);
                            ui.label(RichText::new(p.name()).size(12.5).color(th.text2));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                            if w::small_icon_btn(ui, &th, ICON_CLOSE, "Remove", th.text2).clicked() {
                                remove = Some(ci);
                            }
                            if w::small_icon_btn(ui, &th, ICON_EXPAND_LESS, &app.tr.t("batch-minimize", "Minimize"), th.text2).clicked() {
                                card.minimized = true;
                            }
                        });
                    });
                    ui.label(RichText::new(crate::util::truncate_title(&card.info.title, 140)).family(super::medium()).size(super::TYPE_BODY));
                    if let Some(a) = &card.info.author {
                        ui.label(RichText::new(a).color(th.text2).size(super::TYPE_BODY));
                    }
                });
            });
            // Carousel posts: preview every photo; clicking a tile ticks or unticks it.
            let photos = card_photos(&card.info);
            if photos.len() > 1 {
                ui.add_space(10.0);
                egui::ScrollArea::horizontal().id_salt(("photos", ci)).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        for (n, &i) in photos.iter().enumerate() {
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(132.0, 132.0), egui::Sense::click());
                            match app.thumbs.get(&card.info.downloads[i].url) {
                                Some(tex) => thumbs::paint_cover(ui, &tex, rect, super::R_SM),
                                None => {
                                    ui.painter().rect_filled(rect, super::R_SM, th.surface_high);
                                    w::spinner(ui, Rect::from_center_size(rect.center(), Vec2::splat(20.0)), th.text2);
                                }
                            }
                            let on = card.selected[i];
                            if !on {
                                ui.painter().rect_filled(rect, super::R_SM, Color32::from_black_alpha(140));
                            }
                            // The number badge ticks the photo; the rest of the tile opens the viewer.
                            let badge = Rect::from_min_size(rect.min + Vec2::new(6.0, 6.0), Vec2::splat(24.0));
                            let pick = ui.interact(badge.expand(4.0), ui.scope_id().with(("pick", ci, i)), egui::Sense::click()).on_hover_text(if on { "Unselect" } else { "Select" });
                            ui.painter().rect_filled(badge, 4, if on { th.primary } else { Color32::from_black_alpha(160) });
                            let mark = if on { ICON_CHECK.codepoint.to_string() } else { (n + 1).to_string() };
                            let font = if on { egui::FontId::new(16.0, ICON_CHECK.font_family()) } else { egui::FontId::proportional(12.0) };
                            ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, mark, font, if on { th.on_primary } else { Color32::WHITE });
                            if resp.hovered() && !pick.hovered() {
                                let c = rect.right_bottom() - Vec2::new(20.0, 20.0);
                                ui.painter().circle_filled(c, 14.0, Color32::from_black_alpha(160));
                                ui.painter().text(c, egui::Align2::CENTER_CENTER, ICON_OPEN_IN_FULL.codepoint, egui::FontId::new(16.0, ICON_OPEN_IN_FULL.font_family()), Color32::WHITE);
                            }
                            if pick.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                card.selected[i] = !on;
                            } else if resp.on_hover_cursor(egui::CursorIcon::ZoomIn).clicked() {
                                open_viewer = Some((ci, n));
                            }
                        }
                    });
                });
            }
            ui.add_space(6.0);
            ui.label(RichText::new(app.tr.t("label-available-downloads", "Available Downloads")).size(12.0).color(th.text2));
            for (i, d) in card.info.downloads.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut card.selected[i], "");
                    let icon = if d.is_audio() {
                        ICON_MUSIC_NOTE
                    } else if d.is_image() {
                        ICON_IMAGE
                    } else if d.url.starts_with("scribd_pdf:") || d.ext.as_deref() == Some("pdf") {
                        ICON_PICTURE_AS_PDF
                    } else {
                        ICON_MOVIE
                    };
                    ui.label(icon.outlined().rich_text().color(th.text2));
                    ui.label(RichText::new(d.display_title()).size(super::TYPE_BODY));
                    if let Some(q) = &d.quality {
                        ui.label(RichText::new(q).size(12.0).color(th.text2));
                    }
                    if d.is_mirror {
                        ui.label(RichText::new("mirror").size(12.0).color(th.text2));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if w::small_icon_btn(ui, &th, ICON_DOWNLOAD, &app.tr.t("label-download", "Download"), th.text).clicked() {
                            enqueue = Some((vec![d.clone()], false));
                        }
                    });
                });
            }
            ui.add_space(4.0);
            let photos = card.info.photos().len();
            ui.horizontal_wrapped(|ui| {
                let n = card.selected.iter().filter(|s| **s).count();
                if w::primary_icon(ui, &th, ICON_DOWNLOAD, &format!("Download ({n})")).clicked() && n > 0 {
                    enqueue = Some((card.picked(), card.as_pdf));
                    card.sent = true;
                }
                if card.info.downloads.len() > 1 && w::outlined(ui, &th, if card.selected.iter().all(|s| *s) { "Select none" } else { "Select all" }).clicked() {
                    let all = !card.selected.iter().all(|s| *s);
                    card.selected.iter_mut().for_each(|s| *s = all);
                }
                if photos > 1 {
                    ui.label(RichText::new("Photos → PDF").size(super::TYPE_BODY));
                    w::switch(ui, &th, &mut card.as_pdf, "Photos to PDF");
                }
            });
        });
        if let Some((items, pdf)) = enqueue {
            app.jobs.enqueue(&ctx, &card.info, items, &cfg, pdf);
        }
    }
    if let Some(i) = remove {
        app.home.results.remove(i);
        app.home.viewer = None;
    }
    if open_viewer.is_some() {
        app.home.viewer = open_viewer;
    }
    viewer(app, &ctx);

    // Downloads live on their own page; Home only points there while something is running.
    let (active, total) = (app.jobs.active(), app.jobs.list.lock().unwrap().len());
    if total > 0 {
        ui.add_space(16.0);
        let label = if active > 0 { format!("{active} downloading · view progress") } else { format!("{total} downloads finished · view") };
        let r = ui.horizontal(|ui| {
            if active > 0 {
                w::loader(ui, 14.0, th.primary);
            }
            ui.add(egui::Label::new(RichText::new(label).color(th.text2).underline()).sense(egui::Sense::click()))
        });
        if r.inner.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            app.page = super::Page::Downloads;
        }
    }

    if app.home.results.is_empty() && app.jobs.list.lock().unwrap().is_empty() {
        ui.add_space(40.0);
        supported(ui, &th);
    }
}

fn supported(ui: &mut Ui, th: &super::Theme) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Supported").size(13.0).color(th.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.label(RichText::new(format!("{} platforms", ALL.len())).size(13.0).color(th.text2));
        });
    });
    ui.add_space(6.0);
    w::platform_grid(ui, th, &ALL, None, true);
}


/// Photo indexes of a card's carousel, in download order.
fn card_photos(info: &MediaInfo) -> Vec<usize> {
    (0..info.downloads.len()).filter(|i| info.downloads[*i].is_image() && info.downloads[*i].url.starts_with("http") && !info.downloads[*i].kind.to_lowercase().contains("cover")).collect()
}

/// Full-window photo viewer for a result card: swipe or arrow through, pick or save single photos.
fn viewer(app: &mut App, ctx: &egui::Context) {
    let Some((ci, mut k)) = app.home.viewer else { return };
    let Some(card) = app.home.results.get(ci) else {
        app.home.viewer = None;
        return;
    };
    let photos = card_photos(&card.info);
    if photos.is_empty() {
        app.home.viewer = None;
        return;
    }
    let urls: Vec<String> = photos.iter().map(|i| card.info.downloads[*i].url.clone()).collect();
    let title = crate::util::truncate_title(&card.info.title, 60);
    let th = app.theme;
    let screen = ctx.content_rect();
    let size = Vec2::new((screen.width() - 48.0).min(1280.0), (screen.height() - 48.0).min(940.0));
    let mut close = false;
    let mut save_one = None;
    let r = egui::Modal::new(egui::Id::unique("photo_viewer")).frame(egui::Frame::new().fill(th.surface).corner_radius(super::R_MD).inner_margin(Margin::same(16))).show(ctx, |ui| {
        ui.set_width(size.x - 32.0);
        let n = urls.len();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Photo {} of {n}", k.min(n - 1) + 1)).family(super::medium()).size(super::TYPE_BODY));
            ui.label(RichText::new(&title).color(th.text2));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if w::small_icon_btn(ui, &th, ICON_CLOSE, "Close", th.text2).clicked() {
                    close = true;
                }
                if w::small_icon_btn(ui, &th, ICON_DOWNLOAD, "Download this photo", th.text).clicked() {
                    save_one = Some(photos[k.min(n - 1)]);
                }
                let idx = photos[k.min(n - 1)];
                let mut on = app.home.results[ci].selected[idx];
                if ui.checkbox(&mut on, "Selected").changed() {
                    app.home.results[ci].selected[idx] = on;
                }
            });
        });
        ui.add_space(10.0);
        let strip = if n > 1 { 76.0 } else { 0.0 };
        let stage = Vec2::new(ui.available_width(), size.y - 32.0 - 40.0 - strip);
        super::feed::carousel(&mut app.thumbs, ui, &urls, None, stage, &mut k, true);
        if n > 1 {
            ui.add_space(10.0);
            egui::ScrollArea::horizontal().id_salt("viewer_strip").show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (j, u) in urls.iter().enumerate() {
                        let (rect, resp) = ui.allocate_exact_size(Vec2::splat(60.0), egui::Sense::click());
                        match app.thumbs.get(u) {
                            Some(tex) => thumbs::paint_cover(ui, &tex, rect, 4),
                            None => {
                                ui.painter().rect_filled(rect, 4, th.surface_high);
                            }
                        }
                        if j == k {
                            ui.painter().rect_stroke(rect, 4, egui::Stroke::new(2.0, th.primary), egui::StrokeKind::Inside);
                        } else {
                            ui.painter().rect_filled(rect, 4, Color32::from_black_alpha(90));
                        }
                        if !app.home.results[ci].selected[photos[j]] {
                            ui.painter().text(rect.right_top() + Vec2::new(-10.0, 10.0), egui::Align2::CENTER_CENTER, ICON_REMOVE_DONE.codepoint, egui::FontId::new(12.0, ICON_REMOVE_DONE.font_family()), Color32::WHITE);
                        }
                        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            k = j;
                        }
                    }
                });
            });
        }
    });
    if let Some(i) = save_one {
        let card = &app.home.results[ci];
        let (info, item, cfg) = (card.info.clone(), card.info.downloads[i].clone(), app.cfg.clone());
        app.jobs.enqueue(ctx, &info, vec![item], &cfg, false);
        app.toast("Added to downloads", false);
    }
    app.home.viewer = if close || r.should_close() { None } else { Some((ci, k)) };
}

/// Screenshot harness: a result card made of these photo URLs; DONAT_OPEN_VIEWER=<n> opens photo n.
pub fn debug_photos(app: &mut App, urls: Vec<String>) {
    let items = urls.iter().map(|u| crate::model::MediaItem::new("PHOTO", u.as_str()).ext("jpg")).collect();
    let info = MediaInfo::new("Demo carousel".to_string(), items, "https://example.com/p/demo").thumb(urls.first().cloned());
    app.home.results.insert(0, ResultCard::new(info));
    app.home.viewer = std::env::var("DONAT_OPEN_VIEWER").ok().and_then(|v| v.parse().ok()).map(|n| (0, n));
}
