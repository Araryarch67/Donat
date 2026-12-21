//! Home: media-link card, Paste + Analyze, and results.

use eframe::egui::{self, Color32, Margin, Rect, RichText, Ui, Vec2};
use egui_material_icons::icons::*;

use super::{App, Task, thumbs, widgets as w};
use crate::model::MediaInfo;
use crate::platform::{self, ALL};
use crate::util::extract_urls;

pub struct ResultCard {
    pub info: MediaInfo,
    pub selected: Vec<bool>,
    pub as_pdf: bool,
}

impl ResultCard {
    pub fn new(info: MediaInfo) -> Self {
        let picks = crate::mcp::default_pick(&info, false);
        let selected = (0..info.downloads.len()).map(|i| picks.contains(&i)).collect();
        ResultCard { info, selected, as_pdf: false }
    }
}

#[derive(Default)]
pub struct HomeState {
    pub input: String,
    pub batch: bool,
    analyzing: Option<Task<Vec<(String, Result<MediaInfo, String>)>>>,
    pub results: Vec<ResultCard>,
    errors: Vec<(String, String)>,
    clip_offer: Option<String>,
    last_clip: String,
    focus: bool,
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
    let servers: Vec<String> = urls.iter().map(|u| platform::detect(u).map(|p| app.cfg.server_for(p.id())).unwrap_or("auto".into())).collect();
    app.home.errors.clear();
    app.home.analyzing = Some(Task::spawn(ctx, move || {
        // Batch links are analysed in parallel (bounded by thread count = links, max 8 at once).
        let mut out = vec![];
        for chunk in urls.iter().zip(servers.iter()).collect::<Vec<_>>().chunks(8) {
            let r: Vec<_> = std::thread::scope(|s| {
                let hs: Vec<_> = chunk.iter().map(|(u, sv)| s.spawn(move || ((*u).clone(), crate::scrapers::scrape(u, sv).map_err(|e| format!("{e:#}"))))).collect();
                hs.into_iter().map(|h| h.join().unwrap()).collect()
            });
            out.extend(r);
        }
        out
    }));
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    if let Some(t) = &app.home.analyzing {
        if let Some(res) = t.take() {
            app.home.analyzing = None;
            for (u, r) in res {
                match r {
                    Ok(info) => {
                        app.home.results.retain(|c| c.info.source_url != info.source_url);
                        app.home.results.insert(0, ResultCard::new(info));
                    }
                    Err(e) => app.home.errors.push((u, e)),
                }
            }
            if app.home.errors.is_empty() && !app.home.batch {
                app.home.input.clear();
            }
        }
    }

    // Input: a full-width field (clear and batch toggle only). Actions sit below it.
    let hint = if app.home.batch { app.t("placeholder-batch-link", "Paste multiple links (one per line)...") } else { app.t("placeholder-paste-link", "Paste link here...") };
    let busy = app.home.analyzing.is_some();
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
    if busy {
        ui.add_space(6.0);
        ui.add(egui::ProgressBar::new(0.0).animate(true).desired_height(2.0).corner_radius(0).fill(th.primary));
    }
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
                if crate::cookies::count(p) == 0 && super::settings::can_login() && ui.link(format!("Log in to {} and retry", p.name())).clicked() {
                    super::settings::start_login(app, &ctx, p, None);
                }
            }
        });
    }

    // Results
    let mut remove = None;
    let mut open_viewer = None;
    let cfg = app.cfg.clone();
    for (ci, card) in app.home.results.iter_mut().enumerate() {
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
                                    ui.put(Rect::from_center_size(rect.center(), Vec2::splat(20.0)), egui::Spinner::new().color(th.text2));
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
                    let items = card.info.downloads.iter().zip(&card.selected).filter(|(_, s)| **s).map(|(d, _)| d.clone()).collect();
                    enqueue = Some((items, card.as_pdf));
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
                ui.add(egui::Spinner::new().size(14.0).color(th.primary));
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
