//! Settings: appearance, downloads, connection rules, per-platform servers and logins,
//! privacy lock, diagnostics, storage cleanup, about.

use eframe::egui::{self, Color32, Margin, RichText, Ui, Vec2};
use egui_material_icons::icons::*;

use super::{App, Task, i18n::LANGS, palette::PALETTES, widgets as w};
use crate::platform::{ALL, Platform};
use crate::tools::Health;

#[derive(Default)]
pub struct SettingsState {
    login: Option<(Platform, Task<Result<usize, String>>)>,
    import_for: Option<Platform>,
    import_text: String,
    new_pin: String,
    pin_scope: String,
    health: std::sync::Arc<std::sync::Mutex<Vec<Health>>>,
    health_running: Option<Task<()>>,
    confirm_reset: bool,
}

impl SettingsState {
    pub fn back(&mut self) -> bool {
        let open = self.import_for.is_some() || self.confirm_reset;
        (self.import_for, self.confirm_reset) = (None, false);
        open
    }
}

pub fn can_login() -> bool {
    cfg!(not(target_os = "ios"))
}

pub fn start_login(app: &mut App, ctx: &egui::Context, p: Platform, start: Option<String>) {
    if app.settings.login.is_some() {
        app.toast("A login window is already open.", true);
        return;
    }
    app.settings.login = Some((p, Task::spawn(ctx, move || crate::cookies::login(p, start.as_deref()).map_err(|e| format!("{e:#}")))));
    if can_login() {
        let how = if cfg!(target_os = "android") { "then tap Done" } else { "then close the window" };
        app.toast(format!("Log in to {}, {how}.", p.name()), false);
    }
}

/// Called every frame: finishes a pending WebView login.
pub fn poll(app: &mut App) {
    if let Some((p, t)) = &app.settings.login {
        if let Some(r) = t.take() {
            let p = *p;
            app.settings.login = None;
            crate::cookies::reload();
            match r {
                Ok(n) => app.toast(format!("{}: saved {n} cookies", p.name()), false),
                Err(e) => app.toast(e, true),
            }
        }
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let tr = app.tr.clone();
    let t = |k: &str, d: &str| tr.t(k, d);
    let mut save = false;

    // Appearance
    w::section(ui, &th, &t("section-appearance", "Appearance"));
    w::card(ui, &th, |ui| {
        save |= w::switch_row(ui, &th, &t("label-darkmode", "Dark Mode"), "", &mut app.cfg.dark);
        ui.separator();
        ui.label(RichText::new(t("section-color-palette", "Color palette")).size(super::TYPE_BODY));
        ui.horizontal_wrapped(|ui| {
            for (name, light, dark) in PALETTES {
                let pal = if app.cfg.dark { dark } else { light };
                let col = Color32::from_rgb((pal.primary_container >> 16) as u8, (pal.primary_container >> 8) as u8, pal.primary_container as u8);
                let acc = Color32::from_rgb((pal.primary >> 16) as u8, (pal.primary >> 8) as u8, pal.primary as u8);
                // Square swatch: background tone with the ink as a block in the corner.
                let (r, resp) = ui.allocate_exact_size(Vec2::splat(44.0), egui::Sense::click());
                let sw = egui::Rect::from_center_size(r.center(), Vec2::splat(36.0));
                ui.painter().rect_filled(sw, 0.0, col);
                ui.painter().rect_filled(egui::Rect::from_min_size(sw.center(), Vec2::splat(18.0)), 0.0, acc);
                if app.cfg.palette == *name {
                    ui.painter().rect_stroke(sw.expand(3.0), 0.0, egui::Stroke::new(1.5, th.text), egui::StrokeKind::Outside);
                }
                w::a11y(ui, &th, &resp, egui::Role::RadioButton, &format!("{name} palette"), Some(app.cfg.palette == *name), 22.0);
                if resp.on_hover_text(*name).clicked() {
                    app.cfg.palette = name.to_string();
                    save = true;
                }
            }
        });
        ui.separator();
        w::row(ui, &th, &t("label-language", "Language"), "", |ui| {
            let cur = LANGS.iter().find(|l| l.0 == app.cfg.language).map(|l| l.1).unwrap_or("English");
            egui::ComboBox::from_id_salt("lang").selected_text(cur).show_ui(ui, |ui| {
                for (code, name) in LANGS {
                    if ui.selectable_label(app.cfg.language == *code, *name).clicked() {
                        app.cfg.language = code.to_string();
                        app.tr = std::rc::Rc::new(super::I18n::new(code));
                        save = true;
                    }
                }
            });
        });
    });

    // Downloads
    w::section(ui, &th, &t("section-downloads", "Downloads"));
    w::card(ui, &th, |ui| {
        w::row(ui, &th, &t("label-custom-directory", "Target Directory"), &app.cfg.download_dir.display().to_string(), |ui| {
            if w::tonal(ui, &th, "Change").clicked() {
                app.picker.request("download_dir", super::picker::Mode::Folder, &[]);
            }
            if let Some(d) = app.picker.take("download_dir").and_then(|v| v.into_iter().next()) {
                app.cfg.download_dir = d;
                app.gallery.refresh();
                save = true;
            }
        });
        ui.separator();
        // Stacked: title, full-width field, live preview, then tokens and presets.
        ui.add_space(6.0);
        ui.label(RichText::new(t("label-filename-template", "Filename template")).size(super::TYPE_BODY).color(th.text));
        ui.add_space(6.0);
        save |= w::input(ui, &th, &mut app.cfg.filename_template, "{title}").lost_focus();
        // {num} would bump the real counter, so the preview fills it in by hand.
        let tpl = app.cfg.filename_template.replace("{num}", "001");
        let example = crate::download::apply_template(&tpl, "Sunset over Jakarta", "TikTok", "1080p", app.cfg.clean_filename);
        ui.add_space(4.0);
        ui.label(RichText::new(format!("{example}.mp4")).family(egui::FontFamily::Monospace).size(12.5).color(th.text2));
        ui.add_space(8.0);
        // Row height comes from interact_size when the row is created, so set it first.
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
            ui.spacing_mut().interact_size.y = 24.0;
            ui.spacing_mut().button_padding = Vec2::new(7.0, 2.0);
            ui.horizontal_wrapped(|ui| {
                for v in ["title", "platform", "date", "time", "quality", "num", "timestamp"] {
                    let tok = format!("{{{v}}}");
                    let b = egui::Button::new(RichText::new(&tok).family(egui::FontFamily::Monospace).size(12.0).color(th.text2)).fill(th.surface_high).corner_radius(0.0);
                    if ui.add(b).on_hover_text("Add to template").clicked() {
                        if !app.cfg.filename_template.is_empty() {
                            app.cfg.filename_template.push('_');
                        }
                        app.cfg.filename_template.push_str(&tok);
                        save = true;
                    }
                }
            });
        });
        ui.add_space(8.0);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 20.0;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(14.0, 6.0);
                ui.label(RichText::new("Presets").size(12.5).color(th.text2));
                for (tpl, label) in crate::download::TEMPLATE_PRESETS {
                    let on = app.cfg.filename_template == *tpl;
                    let txt = RichText::new(*label).size(12.5).color(if on { th.text } else { th.text2 });
                    if ui.add(egui::Label::new(if on { txt.underline() } else { txt }).extend().sense(egui::Sense::click())).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        app.cfg.filename_template = tpl.to_string();
                        save = true;
                    }
                }
            });
        });
        ui.add_space(6.0);
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-clean-filename", "Clean filenames"), "Strip emoji and symbols from names", &mut app.cfg.clean_filename);
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-autofolder", "Platform subfolders"), "Save into Donat/<Platform>/", &mut app.cfg.platform_subfolders);
        ui.separator();
        w::row(ui, &th, &t("label-overwrite-files", "Duplicate Files"), "", |ui| {
            let modes = [("overwrite", "Overwrite"), ("skip", "Skip"), ("rename", "Rename")];
            let labels: Vec<String> = modes.iter().map(|m| m.1.to_string()).collect();
            let cur = modes.iter().position(|m| m.0 == app.cfg.overwrite_mode).unwrap_or(2);
            if let Some(i) = w::segmented(ui, &th, &labels, cur, false) {
                app.cfg.overwrite_mode = modes[i].0.into();
                save = true;
            }
        });
        ui.separator();
        w::row(ui, &th, &t("label-concurrent-downloads", "Concurrent Downloads"), "", |ui| {
            save |= ui.add(egui::Slider::new(&mut app.cfg.concurrency, 1..=20)).drag_stopped();
        });
        ui.separator();
        save |= w::switch_row(ui, &th, "Audio only", "Prefer audio when downloading profiles in bulk", &mut app.cfg.audio_only);
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-autopaste", "Clipboard detection"), "Offer links copied to the clipboard", &mut app.cfg.clipboard_detect);
    });

    // Connection
    w::section(ui, &th, &t("section-connection", "Connection rules"));
    w::card(ui, &th, |ui| {
        w::row(ui, &th, &t("label-request-timeout", "Request timeout"), "seconds", |ui| {
            save |= ui.add(egui::Slider::new(&mut app.cfg.timeout_secs, 5..=120)).drag_stopped();
        });
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-header-spoofing", "Browser headers"), "Send a normal browser User-Agent", &mut app.cfg.header_spoofing);
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-force-ipv4", "Force IPv4"), "", &mut app.cfg.force_ipv4);
        ui.separator();
        save |= w::switch_row(ui, &th, &t("label-bypass-ssl", "Skip TLS verification"), "Unsafe: only for broken networks/proxies", &mut app.cfg.bypass_ssl);
    });

    // Platforms: server + login
    w::section(ui, &th, "Platforms & logins");
    w::card(ui, &th, |ui| {
        ui.label(RichText::new("Cookies are stored only on this device and sent only to that platform's own domains.").size(12.0).color(th.text2));
        for p in ALL {
            ui.separator();
            ui.horizontal(|ui| {
                w::platform_dot(ui, p, 24.0);
                ui.vertical(|ui| {
                    ui.label(RichText::new(p.name()).size(super::TYPE_BODY));
                    let (n, ok) = (crate::cookies::count(p), crate::cookies::logged_in(p));
                    let status = if ok { format!("Logged in · {n} cookies") } else if n > 0 { "Not logged in · guest cookies only".into() } else { "Not logged in".into() };
                    ui.label(RichText::new(status).size(12.0).color(if ok { th.success } else { th.text2 }));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.menu_button(ICON_MORE_VERT.outlined().rich_text(), |ui| {
                        if can_login() && ui.button("Login with WebView").clicked() {
                            start_login(app, &ctx, p, None);
                        }
                        if ui.button("Import cookies…").clicked() {
                            app.settings.import_for = Some(p);
                            app.settings.import_text.clear();
                        }
                        if crate::cookies::count(p) > 0 && ui.button("Log out").clicked() {
                            let _ = crate::cookies::clear(p);
                            app.toast(format!("{}: cookies removed", p.name()), false);
                        }
                    });
                    let servers = p.servers();
                    if !servers.is_empty() {
                        let cur = app.cfg.server_for(p.id());
                        // Short name in the box ("Auto", "Server 1"); the full explanation stays in the list,
                        // so the row never grows past a phone's width.
                        let short = servers.iter().find(|s| s.0 == cur).map(|s| s.1).unwrap_or("Auto").split(" (").next().unwrap_or("Auto");
                        egui::ComboBox::from_id_salt(("srv", p.id())).width(96.0).truncate().selected_text(short).show_ui(ui, |ui| {
                            for (id, label) in servers {
                                if ui.selectable_label(cur == *id, *label).clicked() {
                                    app.cfg.servers.insert(p.id().into(), id.to_string());
                                    save = true;
                                }
                            }
                        });
                    }
                });
            });
        }
    });

    // Privacy lock
    w::section(ui, &th, &t("label-privacy-lock", "Privacy Lock"));
    w::card(ui, &th, |ui| {
        if app.cfg.pin.is_some() {
            w::row(ui, &th, "PIN enabled", &format!("Scope: {}", app.cfg.pin.as_ref().map(|p| p.scope.clone()).unwrap_or_default()), |ui| {
                if w::outlined(ui, &th, "Remove PIN").clicked() && app.unlocked {
                    app.cfg.pin = None;
                    save = true;
                }
                if !app.unlocked {
                    ui.label(RichText::new("Unlock first").size(12.0).color(th.text2));
                }
            });
        } else {
            if app.settings.pin_scope.is_empty() {
                app.settings.pin_scope = "both".into();
            }
            // Title and hint above, then a full-width control: three choices do not fit beside a title on a phone.
            ui.label(RichText::new(t("label-lock-scope", "Lock Scope")).size(super::TYPE_BODY));
            ui.label(RichText::new("What the PIN hides").size(12.0).color(th.text2));
            ui.add_space(8.0);
            let scopes = [("both", "Both"), ("gallery", "Gallery"), ("history", "History")];
            let labels: Vec<String> = scopes.iter().map(|s| s.1.to_string()).collect();
            let cur = scopes.iter().position(|s| s.0 == app.settings.pin_scope).unwrap_or(0);
            if let Some(i) = w::segmented(ui, &th, &labels, cur, true) {
                app.settings.pin_scope = scopes[i].0.into();
            }
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(4.0);
            ui.label(RichText::new("PIN").size(super::TYPE_BODY));
            ui.label(RichText::new("4 to 8 digits, asked before the locked pages open").size(12.0).color(th.text2));
            ui.add_space(8.0);
            let pin = app.settings.new_pin.trim().to_string();
            let valid = (4..=8).contains(&pin.len()) && pin.chars().all(|c| c.is_ascii_digit());
            // Button placed first from the right, so the field takes exactly what is left.
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let set = ui.add_enabled_ui(valid, |ui| w::primary(ui, &th, "Set PIN")).inner;
                let field_w = ui.available_width();
                egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(egui::Margin::symmetric(14, 0)).show(ui, |ui| {
                    ui.add(egui::TextEdit::singleline(&mut app.settings.new_pin).id_salt("new_pin").hint_text("• • • •").password(true).frame(egui::Frame::NONE).char_limit(8).align(egui::Align2::LEFT_CENTER).min_size(egui::Vec2::new(0.0, 44.0)).desired_width(field_w - 28.0));
                });
                if set.clicked() {
                    app.cfg.pin = Some(crate::store::make_pin(&pin, &app.settings.pin_scope));
                    app.settings.new_pin.clear();
                    app.unlocked = true;
                    save = true;
                }
            });
        }
    });

    // Diagnostics
    w::section(ui, &th, &t("section-diagnostics", "Diagnostics"));
    w::card(ui, &th, |ui| {
        // Wrapping labels: a long unbroken line would widen the card past a phone's screen.
        super::setup::rows(app, ui);
        ui.separator();
        #[cfg(not(any(target_os = "android", target_os = "ios")))]
        {
            // Looked up once: probing a dozen install paths every frame slows scrolling.
            static BROWSER: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
            let b = BROWSER.get_or_init(crate::scribd::browser_path);
            ui.add(egui::Label::new(
                RichText::new(match &b {
                    Some(p) => format!("Browser for Scribd/deep sniff: {}", p.display()),
                    None => "No Chrome/Edge found (needed for Scribd and deep sniff)".into(),
                })
                .size(super::TYPE_BODY)
                .color(if b.is_some() { th.success } else { th.text2 }),
            ).wrap());
        }
        let running = app.settings.health_running.as_ref().is_some_and(|t| t.take().is_none());
        if !running {
            app.settings.health_running = None;
        }
        ui.horizontal(|ui| {
            if ui.add_enabled(!running, egui::Button::new(t("label-diag-health", "Run health check"))).clicked() {
                let h = app.settings.health.clone();
                h.lock().unwrap().clear();
                app.settings.health_running = Some(Task::spawn(&ctx, move || {
                    crate::tools::diagnostics(&|r| h.lock().unwrap().push(r));
                }));
            }
            if running {
                w::loader(ui, 16.0, th.primary);
            }
        });
        for h in app.settings.health.lock().unwrap().iter() {
            ui.horizontal_wrapped(|ui| {
                ui.label(if h.ok { ICON_CHECK_CIRCLE.outlined().rich_text().color(th.success) } else { ICON_ERROR.outlined().rich_text().color(th.error) });
                ui.label(&h.name);
                ui.label(RichText::new(if h.status == 0 { "unreachable".to_string() } else { format!("HTTP {} · {} ms", h.status, h.ms) }).size(12.0).color(th.text2));
            });
        }
        if running {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    });

    // Storage
    w::section(ui, &th, &t("section-storage", "Storage cleanup"));
    w::card(ui, &th, |ui| {
        w::row(ui, &th, "Thumbnail cache", "", |ui| {
            if w::outlined(ui, &th, "Clear").clicked() {
                let _ = std::fs::remove_dir_all(crate::store::data_dir().join("cache"));
                app.toast("Cache cleared", false);
            }
        });
        ui.separator();
        w::row(ui, &th, "Filename counters", "Reset {num}", |ui| {
            if w::outlined(ui, &th, "Reset").clicked() {
                let _ = crate::store::reset_counters();
                app.toast("Counters reset", false);
            }
        });
        ui.separator();
        w::row(ui, &th, &t("btn-reset-settings", "Reset settings"), "", |ui| {
            if ui.add(egui::Button::new(RichText::new("Reset").color(th.error)).corner_radius(super::R_MD)).clicked() {
                app.settings.confirm_reset = true;
            }
        });
        if app.settings.confirm_reset {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Reset all settings (logins and history are kept)?").color(th.error));
                if ui.button("Yes").clicked() {
                    let pin = app.cfg.pin.clone();
                    app.cfg = crate::store::Config { pin, ..Default::default() };
                    app.tr = std::rc::Rc::new(super::I18n::new(&app.cfg.language));
                    app.settings.confirm_reset = false;
                    save = true;
                }
                if ui.button("No").clicked() {
                    app.settings.confirm_reset = false;
                }
            });
        }
    });

    // About
    w::section(ui, &th, &t("label-about", "About"));
    w::card(ui, &th, |ui| {
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((app.logo.id(), egui::Vec2::splat(48.0))).corner_radius(24.0));
            ui.label(RichText::new(format!("Donat {}", crate::VERSION)).family(super::medium()).size(super::TYPE_HEADING));
        });
        ui.label(RichText::new("GPL-3.0").color(th.text2));
        let label = if app.update.available() { "Update available" } else { "Check for updates" };
        if w::tonal(ui, &th, label).clicked() {
            app.page = super::Page::Updates;
        }
        ui.label(RichText::new("Supports 20 platforms with profile browsing, a CLI and an MCP server for AI agents (`donat mcp`).").size(super::TYPE_BODY));
    });

    if save {
        app.save_cfg();
    }
    import_dialog(app, &ctx);
}

fn import_dialog(app: &mut App, ctx: &egui::Context) {
    let Some(p) = app.settings.import_for else {
        return;
    };
    let th = app.theme;
    let mut close = false;
    let r = egui::Modal::new(egui::Id::unique("import_ck")).frame(egui::Frame::new().fill(th.surface).corner_radius(super::R_MD).inner_margin(Margin::same(20))).show(ctx, |ui| {
        ui.set_width(ctx.content_rect().width().min(480.0) - 40.0);
        ui.label(RichText::new(format!("Import {} cookies", p.name())).size(super::TYPE_HEADING).family(super::medium()));
        ui.label(RichText::new("Paste a cookies.txt (Netscape), a JSON export, or a raw Cookie header.").color(th.text2).size(super::TYPE_BODY));
        egui::ScrollArea::vertical().max_height(220.0).show(ui, |ui| {
            ui.add(egui::TextEdit::multiline(&mut app.settings.import_text).id_salt("import_text").desired_rows(8).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace));
        });
        ui.horizontal(|ui| {
            if w::outlined(ui, &th, "Cancel").clicked() {
                close = true;
            }
            if w::tonal(ui, &th, "From file…").clicked() {
                app.picker.request("cookie_file", super::picker::Mode::File, &["txt", "json"]);
            }
            if let Some(f) = app.picker.take("cookie_file").and_then(|v| v.into_iter().next()) {
                app.settings.import_text = std::fs::read_to_string(f).unwrap_or_default();
            }
            if w::primary(ui, &th, "Import").clicked() {
                let cks = crate::cookies::parse_import(p, &app.settings.import_text);
                match crate::cookies::save(p, cks) {
                    Ok(n) if n > 0 => {
                        app.toast(format!("{}: imported {n} cookies", p.name()), false);
                        close = true;
                    }
                    Ok(_) => app.toast(format!("No {} cookies found in that text.", p.name()), true),
                    Err(e) => app.toast(e.to_string(), true),
                }
            }
        });
    });
    if close || r.should_close() {
        app.settings.import_for = None;
        app.settings.import_text.clear();
    }
}
