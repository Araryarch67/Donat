//! Optional downloads: ffmpeg and the background-removal model. Offered once in a setup sheet
//! on first launch, and any time from Settings > Diagnostics.

use super::{App, Task, widgets as w};
use crate::imaging::Model;
use eframe::egui::{self, RichText};
use std::sync::{Arc, Mutex};

#[derive(Clone, Copy, PartialEq)]
pub enum Dep {
    Ffmpeg,
    Ytdlp,
    Model,
}

/// The model the image tools use first.
const MODEL: Model = Model::IsNet;

#[derive(Default)]
pub struct SetupState {
    job: Option<(Dep, Task<Result<(), String>>)>,
    progress: Arc<Mutex<f32>>,
}

pub fn installed(d: Dep) -> bool {
    match d {
        Dep::Ffmpeg => crate::download::ffmpeg_available(),
        Dep::Ytdlp => crate::deps::ytdlp_installed(),
        Dep::Model => MODEL.installed(),
    }
}

/// False where Donat cannot run it (ffmpeg on phones).
pub fn available(d: Dep) -> bool {
    match d {
        // Phones: bundled in the APK, or not at all.
        Dep::Ffmpeg => crate::deps::ffmpeg_asset().is_some() || installed(d),
        Dep::Ytdlp => crate::deps::ytdlp_asset().is_some(),
        Dep::Model => true,
    }
}

fn start(app: &mut App, ctx: &egui::Context, d: Dep) {
    let prog = app.setup.progress.clone();
    *prog.lock().unwrap() = 0.0;
    let c = ctx.clone();
    let report = move |f: f32| {
        *prog.lock().unwrap() = f;
        c.request_repaint();
    };
    app.setup.job = Some((
        d,
        Task::spawn(ctx, move || match d {
            Dep::Ffmpeg => crate::deps::install_ffmpeg(&report).map(|_| ()),
            Dep::Ytdlp => crate::deps::install_ytdlp(&report).map(|_| ()),
            Dep::Model => crate::imaging::download_model(MODEL, &report).map(|_| ()),
        }
        .map_err(|e| format!("{e:#}"))),
    ));
}

/// Called every frame: reports a finished install.
pub fn poll(app: &mut App) {
    let Some((d, t)) = &app.setup.job else { return };
    let d = *d;
    if let Some(r) = t.take() {
        app.setup.job = None;
        let name = match d {
            Dep::Ffmpeg => "ffmpeg",
            Dep::Ytdlp => "yt-dlp",
            Dep::Model => MODEL.name(),
        };
        match r {
            Ok(()) => app.toast(format!("{name} installed"), false),
            Err(e) => app.toast(e, true),
        }
    }
}

/// Install button, progress bar while it downloads, or a check mark once installed.
pub fn control(app: &mut App, ui: &mut egui::Ui, d: Dep) {
    let th = app.theme;
    if installed(d) {
        ui.label(RichText::new(format!("{} Installed", egui_material_icons::icons::ICON_CHECK.codepoint)).color(th.success));
        return;
    }
    if !available(d) {
        ui.label(RichText::new("Desktop only").size(12.0).color(th.text2));
        return;
    }
    match &app.setup.job {
        Some((j, _)) if *j == d => {
            let f = *app.setup.progress.lock().unwrap();
            ui.add(egui::ProgressBar::new(f).desired_width(120.0).text(format!("{:.0}%", f * 100.0)));
        }
        busy => {
            let busy = busy.is_some();
            let size = match d {
                Dep::Ffmpeg => crate::deps::FFMPEG_MB,
                Dep::Ytdlp => crate::deps::YTDLP_MB,
                Dep::Model => MODEL.size_mb(),
            };
            if ui.add_enabled_ui(!busy, |ui| w::tonal(ui, &th, &format!("Install · {size} MB"))).inner.clicked() {
                start(app, ui.ctx(), d);
            }
        }
    }
}

fn describe(d: Dep) -> (String, &'static str) {
    match d {
        Dep::Ffmpeg => ("ffmpeg".into(), "YouTube HD, HLS streams, the video player and video tools"),
        Dep::Ytdlp => ("yt-dlp".into(), "Alternative YouTube engine, up to 4K: pick \"yt-dlp\" as the YouTube server"),
        Dep::Model => (format!("{} background removal", MODEL.name()), "Remove background and Twibbon; other models download when picked"),
    }
}

/// One row per dependency, for the setup sheet and Diagnostics.
pub fn rows(app: &mut App, ui: &mut egui::Ui) {
    for (i, d) in [Dep::Ffmpeg, Dep::Ytdlp, Dep::Model].into_iter().enumerate() {
        if i > 0 {
            ui.separator();
        }
        let (title, mut desc) = (describe(d).0, describe(d).1.to_string());
        if !available(d) {
            // Android refuses to run programs an app downloads, so these only exist on desktop.
            desc = "Phones do not let apps run downloaded programs. Downloads still work; videos open in your phone's player.".into();
        }
        w::row(ui, &app.theme.clone(), &title, &desc, |ui| control(app, ui, d));
    }
}

/// First-launch sheet. Closing it (Done or Back) never shows it again.
pub fn show(app: &mut App, ctx: &egui::Context) {
    if app.cfg.setup_done {
        return;
    }
    let th = app.theme;
    let width = (ctx.content_rect().width() - 32.0).min(520.0);
    let mut done = false;
    let r = egui::Modal::new(egui::Id::unique("donat_setup"))
        .frame(egui::Frame::new().fill(th.surface).stroke(egui::Stroke::new(1.0, th.outline)).inner_margin(egui::Margin::same(20)))
        .show(ctx, |ui| {
            ui.set_width(width - 40.0);
            ui.label(RichText::new("Set up Donat").size(22.0).family(super::medium()).color(th.text));
            ui.add_space(4.0);
            ui.label(RichText::new("These are optional and download only if you choose. You can install them later in Settings › Diagnostics.").color(th.text2));
            ui.add_space(12.0);
            rows(app, ui);
            ui.add_space(16.0);
            let label = if app.setup.job.is_some() { "Continue in background" } else { "Done" };
            if w::primary(ui, &th, label).clicked() {
                done = true;
            }
        });
    if done || r.should_close() {
        app.cfg.setup_done = true;
        app.save_cfg();
    }
}
