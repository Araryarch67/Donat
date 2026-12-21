//! Downloads: every queued, running and finished job with live progress, speed and time left.

use eframe::egui::{self, Rect, RichText, Sense, Ui, Vec2};
use egui_material_icons::icons::*;
use std::sync::atomic::Ordering;

use super::jobs::{Job, Status};
use super::{App, Page, thumbs, widgets as w};
use crate::util::human_bytes;

#[derive(Default)]
pub struct DownloadsState {
    filter: usize,
}

fn active(j: &Job) -> bool {
    matches!(j.status, Status::Running | Status::Queued)
}

fn failed(j: &Job) -> bool {
    matches!(j.status, Status::Failed(_) | Status::Cancelled)
}

/// "1:05" / "12s" for the time left at the current speed.
fn eta(left: u64, speed: f64) -> Option<String> {
    if speed < 1.0 {
        return None;
    }
    let s = (left as f64 / speed).round() as u64;
    Some(if s >= 3600 { format!("{}h {}m", s / 3600, s / 60 % 60) } else if s >= 60 { format!("{}:{:02}", s / 60, s % 60) } else { format!("{s}s") })
}

/// One line under the title: what the job is doing right now.
fn status_line(j: &Job) -> String {
    let p = &j.progress;
    match &j.status {
        Status::Queued => "Waiting for a free slot".into(),
        Status::Running if p.stage == 0 && p.downloaded == 0 => "Finding the file…".into(),
        Status::Running => {
            let mut parts = vec![];
            if let Some(f) = p.fraction() {
                parts.push(format!("{:.0}%", f * 100.0));
            }
            parts.push(match p.total {
                Some(t) => format!("{} of {}", human_bytes(p.downloaded), human_bytes(t)),
                None => human_bytes(p.downloaded),
            });
            if p.speed > 0.0 {
                parts.push(format!("{}/s", human_bytes(p.speed as u64)));
            }
            if let Some(e) = p.total.and_then(|t| eta(t.saturating_sub(p.downloaded), p.speed)) {
                parts.push(format!("{e} left"));
            }
            parts.join(" · ")
        }
        Status::Done(path) => format!("Saved · {}", path.file_name().and_then(|f| f.to_str()).unwrap_or("")),
        Status::Skipped => "Skipped, the file already exists".into(),
        Status::Failed(e) => e.clone(),
        Status::Cancelled => "Cancelled".into(),
    }
}

pub fn show(app: &mut App, ui: &mut Ui) {
    let th = app.theme;
    let ctx = ui.ctx().clone();
    let list = app.jobs.list.clone();
    let l = list.lock().unwrap();
    if l.is_empty() {
        drop(l);
        w::empty_state(ui, &th, "Nothing downloading", "Paste a link on Home and pick what to save. Each file shows up here with its progress.");
        ui.add_space(16.0);
        if w::primary(ui, &th, "Go to Home").clicked() {
            app.page = Page::Home;
        }
        return;
    }
    let (n_active, n_done, n_failed) = (l.iter().filter(|j| active(j)).count(), l.iter().filter(|j| matches!(j.status, Status::Done(_))).count(), l.iter().filter(|j| failed(j)).count());
    w::stat_strip(ui, &th, &[(n_active.to_string(), "active"), (n_done.to_string(), "saved"), (n_failed.to_string(), "failed")]);
    ui.add_space(16.0);
    let labels = [format!("All {}", l.len()), format!("Active {n_active}"), format!("Saved {n_done}"), format!("Failed {n_failed}")];
    if let Some(i) = w::segmented(ui, &th, &labels, app.downloads.filter, true) {
        app.downloads.filter = i;
    }
    ui.add_space(8.0);
    let mut clear = false;
    ui.horizontal(|ui| {
        // Total speed of everything running.
        let speed: f64 = l.iter().filter(|j| matches!(j.status, Status::Running)).map(|j| j.progress.speed).sum();
        if speed > 0.0 {
            ui.label(RichText::new(format!("{}/s total", human_bytes(speed as u64))).size(13.0).color(th.text2));
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if n_done + n_failed + l.iter().filter(|j| matches!(j.status, Status::Skipped)).count() > 0 && ui.link("Clear finished").clicked() {
                clear = true;
            }
            if n_active > 0 && ui.link("Cancel all").clicked() {
                for j in l.iter().filter(|j| active(j)) {
                    j.cancel.store(true, Ordering::Relaxed);
                }
            }
        });
    });
    ui.add_space(8.0);

    // Running first, then waiting, then finished with the newest on top.
    let rank = |j: &Job| match j.status {
        Status::Running => 0,
        Status::Queued => 1,
        _ => 2,
    };
    let mut rows: Vec<&Job> = l
        .iter()
        .filter(|j| match app.downloads.filter {
            1 => active(j),
            2 => matches!(j.status, Status::Done(_)),
            3 => failed(j),
            _ => true,
        })
        .collect();
    rows.sort_by(|a, b| rank(a).cmp(&rank(b)).then(b.id.cmp(&a.id)));
    if rows.is_empty() {
        ui.add_space(24.0);
        ui.label(RichText::new("Nothing here.").color(th.text2));
    }
    let mut retry = None;
    for j in rows {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(Vec2::splat(56.0), Sense::hover());
            match j.thumb.as_deref().and_then(|t| app.thumbs.get(t)) {
                Some(tex) => thumbs::paint_cover(ui, &tex, rect, super::R_SM),
                None => {
                    ui.painter().rect_filled(rect, super::R_SM, th.surface_high);
                    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ICON_DOWNLOAD.codepoint, egui::FontId::new(22.0, ICON_DOWNLOAD.font_family()), th.text2);
                }
            }
            ui.add_space(4.0);
            let actions_w = 76.0;
            ui.allocate_ui(Vec2::new((ui.available_width() - actions_w).max(80.0), 56.0), |ui| {
                ui.vertical(|ui| {
                    ui.add(egui::Label::new(RichText::new(&j.title).size(super::TYPE_BODY).family(super::medium())).truncate());
                    let mut meta = j.label.clone();
                    if let Some(p) = crate::platform::Platform::from_id(&j.platform) {
                        meta = format!("{} · {meta}", p.name());
                    }
                    ui.add(egui::Label::new(RichText::new(meta).size(12.0).color(th.text2)).truncate());
                    let col = match j.status {
                        Status::Failed(_) => th.error,
                        Status::Done(_) => th.success,
                        _ => th.text2,
                    };
                    ui.add(egui::Label::new(RichText::new(status_line(j)).size(12.5).color(col)).truncate());
                });
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match &j.status {
                Status::Running | Status::Queued => {
                    if w::small_icon_btn(ui, &th, ICON_CLOSE, "Cancel", th.text2).clicked() {
                        j.cancel.store(true, Ordering::Relaxed);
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
        // Progress along the row's bottom edge; indeterminate while the size is unknown.
        let y = ui.cursor().min.y + 10.0;
        let x = ui.max_rect().x_range();
        ui.painter().hline(x, y, egui::Stroke::new(1.0, th.outline));
        if active(j) {
            let bar = Rect::from_min_max(egui::pos2(x.min, y - 1.0), egui::pos2(x.max, y + 1.0));
            match j.progress.fraction() {
                Some(f) => {
                    ui.painter().rect_filled(Rect::from_min_max(bar.min, egui::pos2(bar.left() + bar.width() * f, bar.bottom())), 0, th.primary);
                }
                None if matches!(j.status, Status::Running) => {
                    let t = (ui.input(|i| i.time) as f32 * 0.6).fract();
                    let w = bar.width() * 0.25;
                    let l = bar.left() + (bar.width() + w) * t - w;
                    ui.painter().rect_filled(Rect::from_min_max(egui::pos2(l.max(bar.left()), bar.top()), egui::pos2((l + w).min(bar.right()), bar.bottom())), 0, th.primary);
                }
                None => {}
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        ui.add_space(10.0);
    }
    drop(l);
    if clear {
        app.jobs.clear_finished();
    }
    if let Some(id) = retry {
        let cfg = app.cfg.clone();
        app.jobs.retry(&ctx, id, &cfg);
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn eta_formats() {
        assert_eq!(super::eta(10_000, 1000.0).as_deref(), Some("10s"));
        assert_eq!(super::eta(65_000, 1000.0).as_deref(), Some("1:05"));
        assert_eq!(super::eta(1, 0.0), None);
    }
}
