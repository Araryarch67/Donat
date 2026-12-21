//! Home: media-link card, Paste + Analyze, results, and the downloads list.

use eframe::egui::{self, Color32, Margin, Rect, RichText, Ui, Vec2};
use egui_material_icons::icons::*;

use super::jobs::Status;
use super::{App, Task, thumbs, widgets as w};
use crate::model::MediaInfo;
use crate::platform::{self, ALL};
use crate::util::{extract_urls, human_bytes};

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
}

impl HomeState {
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
                        egui::TextEdit::singleline(&mut app.home.input)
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
            let r = ui.add(egui::TextEdit::multiline(&mut app.home.input).hint_text(hint).desired_rows(5).frame(egui::Frame::NONE).desired_width(ui.available_width() - 12.0));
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
                    egui::ComboBox::from_id_salt("home_server").selected_text(servers.iter().find(|s| s.0 == cur).map(|s| s.1).unwrap_or("Auto")).show_ui(ui, |ui| {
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
            let photos: Vec<usize> = (0..card.info.downloads.len()).filter(|i| card.info.downloads[*i].is_image() && card.info.downloads[*i].url.starts_with("http") && !card.info.downloads[*i].kind.to_lowercase().contains("cover")).collect();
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
                            let badge = Rect::from_min_size(rect.min + Vec2::new(6.0, 6.0), Vec2::splat(22.0));
                            ui.painter().rect_filled(badge, 4, if on { th.primary } else { Color32::from_black_alpha(160) });
                            ui.painter().text(badge.center(), egui::Align2::CENTER_CENTER, (n + 1).to_string(), egui::FontId::proportional(12.0), if on { th.on_primary } else { Color32::WHITE });
                            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                                card.selected[i] = !on;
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
    }

    downloads(app, ui);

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

fn downloads(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let list = app.jobs.list.clone();
    let l = list.lock().unwrap();
    if l.is_empty() {
        return;
    }
    ui.add_space(16.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(app.tr.t("nav-downloads", "Downloads").to_uppercase()).size(11.5).family(super::medium()).extra_letter_spacing(1.0).color(th.text2));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.link(app.tr.t("btn-clear", "Clear")).clicked() {
                let jobs = &app.jobs;
                drop(ui.ctx().clone());
                std::thread::spawn({
                    let list = jobs.list.clone();
                    move || list.lock().unwrap().retain(|j| matches!(j.status, Status::Running | Status::Queued))
                });
            }
        });
    });
    let mut retry = None;
    for j in l.iter().rev() {
        w::card(ui, &th, |ui| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::hover());
                match j.thumb.as_deref().and_then(|t| app.thumbs.get(t)) {
                    Some(tex) => thumbs::paint_cover(ui, &tex, rect, 0),
                    None => {
                        ui.painter().rect_filled(rect, 0.0, th.surface_high);
                    }
                }
                ui.vertical(|ui| {
                    ui.label(RichText::new(crate::util::truncate_title(&j.title, 70)).size(super::TYPE_BODY).family(super::medium()));
                    let (txt, col) = match &j.status {
                        Status::Queued => ("Waiting…".to_string(), th.text2),
                        Status::Running => {
                            let p = &j.progress;
                            let size = match p.total {
                                Some(t) => {
                                    format!("{} / {}", human_bytes(p.downloaded), human_bytes(t))
                                }
                                None if p.downloaded > 0 => human_bytes(p.downloaded),
                                None => "Preparing…".into(),
                            };
                            let spd = if p.speed > 0.0 { format!(" · {}/s", human_bytes(p.speed as u64)) } else { String::new() };
                            (format!("{} · {size}{spd}", j.label), th.text2)
                        }
                        Status::Done(p) => (format!("✓ {}", p.file_name().and_then(|f| f.to_str()).unwrap_or("")), th.success),
                        Status::Skipped => ("Skipped (file exists)".into(), th.text2),
                        Status::Failed(e) => (e.clone(), th.error),
                        Status::Cancelled => ("Cancelled".into(), th.text2),
                    };
                    ui.label(RichText::new(txt).size(12.0).color(col));
                    if matches!(j.status, Status::Running | Status::Queued) {
                        let f = j.progress.fraction();
                        let bar = egui::ProgressBar::new(f.unwrap_or(0.0)).desired_height(3.0).corner_radius(0).fill(th.primary);
                        ui.add(if f.is_none() { bar.animate(true) } else { bar });
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &j.status {
                    Status::Running | Status::Queued => {
                        if w::small_icon_btn(ui, &th, ICON_CLOSE, &app.tr.t("btn-cancel", "Cancel"), th.text2).clicked() {
                            j.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    Status::Done(p) => {
                        if w::small_icon_btn(ui, &th, ICON_FOLDER_OPEN, "Show in folder", th.text2).clicked() {
                            let _ = w::reveal(p);
                        }
                        if w::small_icon_btn(ui, &th, ICON_PLAY_ARROW, "Open", th.text).clicked() {
                            let _ = w::open_path(p);
                        }
                    }
                    Status::Failed(_) | Status::Cancelled => {
                        if w::small_icon_btn(ui, &th, ICON_REFRESH, "Retry", th.text).clicked() {
                            retry = Some(j.id);
                        }
                    }
                    Status::Skipped => {}
                });
            });
        });
        ui.add_space(6.0);
    }
    drop(l);
    if let Some(id) = retry {
        let cfg = app.cfg.clone();
        app.jobs.retry(&ctx, id, &cfg);
    }
}
