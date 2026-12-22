//! Donat's component set: square cards with hairlines and corner ticks, chamfered
//! buttons, mono tags, outlined icons, real platform logos; plus OS helpers.

use eframe::egui::{self, Color32, Margin, Pos2, Rect, Response, RichText, Sense, Stroke, Ui, Vec2};
use egui_material_icons::MaterialIcon;

use super::Theme;
use crate::platform::Platform;

/// Screen-reader name and keyboard focus ring for hand-painted controls.
pub fn a11y(ui: &Ui, th: &Theme, resp: &Response, role: egui::Role, label: &str, selected: Option<bool>, _radius: f32) {
    let enabled = ui.is_enabled();
    resp.widget_info(|| match selected {
        Some(s) => egui::WidgetInfo::selected(role, enabled, s, label),
        None => egui::WidgetInfo::labeled(role, enabled, label),
    });
    if resp.has_focus() {
        ui.painter().rect_stroke(resp.rect.expand(2.0), 0.0, Stroke::new(1.5, th.text), egui::StrokeKind::Outside);
    }
}

/// Octagon: `rect` with its four corners cut by `c`.
pub fn chamfer(rect: Rect, c: f32) -> Vec<Pos2> {
    let (l, r, t, b) = (rect.left(), rect.right(), rect.top(), rect.bottom());
    vec![Pos2::new(l + c, t), Pos2::new(r - c, t), Pos2::new(r, t + c), Pos2::new(r, b - c), Pos2::new(r - c, b), Pos2::new(l + c, b), Pos2::new(l, b - c), Pos2::new(l, t + c)]
}

fn icon_button(ui: &mut Ui, th: &Theme, icon: MaterialIcon, tip: &str, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::click());
    let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
    if t > 0.0 {
        ui.painter().rect_filled(Rect::from_center_size(rect.center(), Vec2::splat(36.0)), 0.0, th.surface_high.gamma_multiply(t));
    }
    let ic = icon.outlined();
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ic.codepoint, egui::FontId::new(size, ic.font_family()), color);
    a11y(ui, th, &resp, egui::Role::Button, tip, None, 0.0);
    resp.on_hover_text(tip).on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn icon_btn(ui: &mut Ui, th: &Theme, icon: MaterialIcon, tip: &str) -> Response {
    icon_button(ui, th, icon, tip, 22.0, th.text)
}

pub fn small_icon_btn(ui: &mut Ui, th: &Theme, icon: MaterialIcon, tip: &str, color: Color32) -> Response {
    icon_button(ui, th, icon, tip, 19.0, color)
}

/// Square card: surface, hairline, corner ticks.
pub fn card<R>(ui: &mut Ui, th: &Theme, add: impl FnOnce(&mut Ui) -> R) -> R {
    let r = egui::Frame::new().fill(th.surface).stroke(Stroke::new(1.0, th.outline)).inner_margin(Margin::same(18)).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui)
    });
    r.inner
}

/// Section label: plain small text above a group.
pub fn section(ui: &mut Ui, th: &Theme, title: &str) {
    ui.add_space(18.0);
    ui.label(RichText::new(title).size(13.0).color(th.text2));
    ui.add_space(4.0);
}

/// Icon + label as one line of text, for buttons.
pub fn icon_label(icon: MaterialIcon, label: &str, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    let ic = icon.outlined();
    job.append(ic.codepoint, 0.0, egui::TextFormat { font_id: egui::FontId::new(19.0, ic.font_family()), color, valign: egui::Align::Center, ..Default::default() });
    if !label.is_empty() {
        job.append(&format!("  {label}"), 0.0, egui::TextFormat { font_id: egui::FontId::new(super::TYPE_BODY, super::medium()), color, valign: egui::Align::Center, ..Default::default() });
    }
    job
}

/// Chamfered button: the one button shape in Donat.
pub fn chamfer_button(ui: &mut Ui, th: &Theme, text: impl Into<egui::WidgetText>, fill: Color32, fg: Color32, stroke: Stroke, min_w: f32) -> Response {
    // Full-width buttons read well on a phone; on wide windows they cap at a sensible size.
    let min_w = if super::form(ui.ctx()) == super::Form::Phone { min_w } else { min_w.min(280.0) };
    let galley = text.into().into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button);
    let size = Vec2::new((galley.size().x + 36.0).max(min_w), 44.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let text = galley.text().to_string();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ui.is_enabled(), &text));
    if resp.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 0.0, Stroke::new(1.5, th.text), egui::StrokeKind::Outside);
    }
    if ui.is_rect_visible(rect) {
        let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() && ui.is_enabled(), 0.12);
        let fill = if fill == Color32::TRANSPARENT { th.surface_high.gamma_multiply(t) } else { fill.lerp_to_gamma(th.text2, t * 0.18) };
        let alpha = if ui.is_enabled() { 1.0 } else { 0.45 };
        ui.painter().add(egui::Shape::convex_polygon(chamfer(rect, 7.0), fill.gamma_multiply(alpha), Stroke::NONE));
        if stroke.width > 0.0 {
            let mut pts = chamfer(rect.shrink(0.5), 7.0);
            pts.push(pts[0]);
            ui.painter().add(egui::Shape::line(pts, stroke));
        }
        ui.painter().galley(rect.center() - galley.size() / 2.0, galley, fg.gamma_multiply(alpha));
    }
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

pub fn primary(ui: &mut Ui, th: &Theme, label: &str) -> Response {
    chamfer_button(ui, th, RichText::new(label).color(th.on_primary).family(super::medium()), th.primary, th.on_primary, Stroke::NONE, 96.0)
}

pub fn primary_icon(ui: &mut Ui, th: &Theme, icon: MaterialIcon, label: &str) -> Response {
    chamfer_button(ui, th, icon_label(icon, label, th.on_primary), th.primary, th.on_primary, Stroke::NONE, 44.0)
}

pub fn tonal(ui: &mut Ui, th: &Theme, label: &str) -> Response {
    chamfer_button(ui, th, RichText::new(label).color(th.text).family(super::medium()), th.surface_high, th.text, Stroke::NONE, 64.0)
}

pub fn tonal_icon(ui: &mut Ui, th: &Theme, icon: MaterialIcon, label: &str) -> Response {
    chamfer_button(ui, th, icon_label(icon, label, th.text), th.surface_high, th.text, Stroke::NONE, 44.0)
}

pub fn outlined(ui: &mut Ui, th: &Theme, label: &str) -> Response {
    chamfer_button(ui, th, RichText::new(label).color(th.text).family(super::medium()), Color32::TRANSPARENT, th.text, Stroke::new(1.0, th.text2), 64.0)
}

/// Filter chip: a square toggle, solid when selected.
pub fn chip(ui: &mut Ui, th: &Theme, label: &str, selected: bool) -> Response {
    ui.add(
        egui::Button::new(RichText::new(label).size(13.5).family(super::medium()).color(if selected { th.on_primary } else { th.text }))
            .fill(if selected { th.primary } else { Color32::TRANSPARENT })
            .stroke(if selected { Stroke::NONE } else { Stroke::new(1.0, th.outline) })
            .corner_radius(0)
            .min_size(Vec2::new(0.0, 38.0)),
    )
    .on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Square switch: a block that slides inside a hairline track.
pub fn switch(ui: &mut Ui, th: &Theme, on: &mut bool, label: &str) -> Response {
    let (hit, mut resp) = ui.allocate_exact_size(Vec2::new(48.0, 44.0), Sense::click());
    let rect = Rect::from_center_size(hit.center(), Vec2::new(42.0, 22.0));
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let t = ui.ctx().animate_bool_with_time(resp.id, *on, 0.16);
    ui.painter().rect(rect, 0.0, th.primary.gamma_multiply(t), Stroke::new(1.0, th.text2.lerp_to_gamma(th.primary, t)), egui::StrokeKind::Inside);
    let x = egui::lerp((rect.left() + 10.0)..=(rect.right() - 10.0), t);
    ui.painter().rect_filled(Rect::from_center_size(egui::pos2(x, rect.center().y), Vec2::splat(14.0)), 0.0, th.text2.lerp_to_gamma(th.on_primary, t));
    a11y(ui, th, &resp, egui::Role::Switch, label, Some(*on), 0.0);
    resp.on_hover_cursor(egui::CursorIcon::PointingHand)
}

/// Settings row: title + description left, control right.
pub fn row<R>(ui: &mut Ui, th: &Theme, title: &str, desc: &str, control: impl FnOnce(&mut Ui) -> R) -> R {
    // The control keeps its natural width and the text takes the rest; when that leaves the text
    // under 140 pt (phones, wide segmented controls) the control moves below the text.
    // Keyed by title, not by position, so one row changing shape never disturbs the rows after it,
    // and with a 24 pt band between the two shapes so a row can't flip back and forth each frame.
    let id = ui.scope_id().with(("row_ctrl", title));
    let (w, was_stacked): (f32, bool) = ui.ctx().data(|d| d.get_temp(id)).unwrap_or((0.0, false));
    let need = w + 140.0 + ui.spacing().item_spacing.x;
    let stacked = if was_stacked { need + 24.0 > ui.available_width() } else { need > ui.available_width() };
    let text = |ui: &mut Ui, w: f32| {
        ui.allocate_ui_with_layout(Vec2::new(w, 44.0), egui::Layout::top_down(egui::Align::Min).with_main_align(egui::Align::Center).with_main_justify(true), |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.add(egui::Label::new(RichText::new(title).size(super::TYPE_BODY).color(th.text)).wrap());
            if !desc.is_empty() {
                ui.add(egui::Label::new(RichText::new(desc).size(12.5).color(th.text2)).wrap());
            }
        });
    };
    if stacked {
        return ui
            .vertical(|ui| {
                text(ui, ui.available_width());
                let r = ui.horizontal(|ui| control(ui));
                ui.ctx().data_mut(|d| d.insert_temp(id, (r.response.rect.width(), true)));
                r.inner
            })
            .inner;
    }
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let start = ui.cursor().max.x;
            let r = control(ui);
            // The cursor sits one item gap left of the control: measure the control alone,
            // the same quantity the stacked branch records.
            let w = start - ui.cursor().max.x - ui.spacing().item_spacing.x;
            ui.ctx().data_mut(|d| d.insert_temp(id, (w.max(0.0), false)));
            text(ui, ui.available_width());
            r
        })
        .inner
    })
    .inner
}

pub fn switch_row(ui: &mut Ui, th: &Theme, title: &str, desc: &str, v: &mut bool) -> bool {
    row(ui, th, title, desc, |ui| switch(ui, th, v, title).changed())
}

pub fn input(ui: &mut Ui, th: &Theme, value: &mut String, hint: &str) -> Response {
    egui::Frame::new()
        .fill(th.surface)
        .stroke(Stroke::new(1.0, th.outline))
        .inner_margin(Margin::symmetric(14, 0))
        .show(ui, |ui| ui.add(egui::TextEdit::singleline(value).id_salt(("field", hint)).hint_text(hint).frame(egui::Frame::NONE).align(egui::Align2::LEFT_CENTER).min_size(Vec2::new(0.0, 44.0)).desired_width(f32::INFINITY)))
        .inner
}

pub fn badge(ui: &mut Ui, text: &str, fill: Color32, fg: Color32) {
    egui::Frame::new().fill(fill).inner_margin(Margin::symmetric(6, 2)).show(ui, |ui| {
        ui.spacing_mut().interact_size.y = 0.0;
        ui.label(RichText::new(text).size(11.5).color(fg).family(egui::FontFamily::Monospace));
    });
}

pub fn brand(p: Platform) -> Color32 {
    use Platform::*;
    let hex = match p {
        TikTok => 0xfe2c55,
        Instagram => 0xe1306c,
        YouTube => 0xff0033,
        Twitter => 0x1d9bf0,
        Spotify => 0x1db954,
        SoundCloud => 0xff5500,
        Pinterest => 0xe60023,
        AppleMusic => 0xfa243c,
        Facebook => 0x1877f2,
        RedNote => 0xff2442,
        Douyin => 0x25f4ee,
        Bilibili => 0xfb7299,
        Threads => 0x8a8a8a,
        Bandcamp => 0x629aa9,
        Pixiv => 0x0096fa,
        Reddit => 0xff4500,
        TeraBox => 0x2b6bff,
        Weibo => 0xe6162d,
        SharePoint => 0x038387,
        Scribd => 0x1e7b85,
    };
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Official mark from Simple Icons (CC0), white-filled so it can be tinted. None if missing.
fn logo_svg(p: Platform) -> Option<(&'static str, &'static [u8])> {
    use Platform::*;
    macro_rules! svg {
        ($f:literal) => {
            Some((concat!("bytes://logo/", $f, ".svg"), include_bytes!(concat!("../../assets/icons/", $f, ".svg")).as_slice()))
        };
    }
    match p {
        TikTok => svg!("tiktok"),
        Instagram => svg!("instagram"),
        YouTube => svg!("youtube"),
        Twitter => svg!("twitter"),
        Spotify => svg!("spotify"),
        SoundCloud => svg!("soundcloud"),
        Pinterest => svg!("pinterest"),
        AppleMusic => svg!("applemusic"),
        Facebook => svg!("facebook"),
        RedNote => svg!("rednote"),
        Douyin => svg!("douyin"),
        Bilibili => svg!("bilibili"),
        Threads => svg!("threads"),
        Bandcamp => svg!("bandcamp"),
        Pixiv => svg!("pixiv"),
        Reddit => svg!("reddit"),
        Weibo => svg!("weibo"),
        SharePoint => svg!("sharepoint"),
        Scribd => svg!("scribd"),
        TeraBox => None,
    }
}

/// Paints the platform's logo in `color` inside `rect` (a mono letter when there is no logo).
pub fn paint_logo(ui: &Ui, rect: Rect, p: Platform, color: Color32) {
    match logo_svg(p) {
        Some((uri, bytes)) => egui::Image::from_bytes(uri, bytes).tint(color).paint_at(ui, rect),
        None => {
            ui.painter().rect_stroke(rect.shrink(1.0), 0.0, Stroke::new(1.5, color), egui::StrokeKind::Inside);
            ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, &p.name()[..1], egui::FontId::new(rect.height() * 0.6, egui::FontFamily::Monospace), color);
        }
    }
}

/// Platform logo in the current text colour; hover shows the name.
pub fn platform_dot(ui: &mut Ui, p: Platform, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    paint_logo(ui, rect.shrink(size * 0.08), p, ui.visuals().text_color());
    resp.on_hover_text(p.name())
}

/// Segmented control: equal hairline cells, the selected one solid. Returns the clicked index.
pub fn segmented(ui: &mut Ui, th: &Theme, labels: &[String], selected: usize, full_width: bool) -> Option<usize> {
    let font = egui::FontId::new(13.5, super::medium());
    // PLACEHOLDER text colour lets each cell pick its own colour when painting.
    let galleys: Vec<_> = labels.iter().map(|l| ui.painter().layout_no_wrap(l.clone(), font.clone(), Color32::PLACEHOLDER)).collect();
    let natural = galleys.iter().map(|g| g.size().x + 32.0).fold(0.0, f32::max);
    let n = labels.len() as f32;
    let room = ui.available_width();
    // Never wider than the space it has: on narrow screens cells shrink and labels wrap.
    let cw = if full_width || natural * n > room { room / n } else { natural };
    let galleys: Vec<_> = if natural > cw {
        labels.iter().map(|l| ui.painter().layout(l.clone(), font.clone(), Color32::PLACEHOLDER, cw - 12.0)).collect()
    } else {
        galleys
    };
    let h = galleys.iter().map(|g| g.size().y + 18.0).fold(38.0, f32::max);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(cw * n, h), Sense::hover());
    let mut clicked = None;
    for (i, g) in galleys.into_iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + Vec2::new(i as f32 * cw, 0.0), Vec2::new(cw, h));
        let resp = ui.interact(cell, ui.scope_id().with(("seg", i)), Sense::click());
        let sel = i == selected;
        if sel {
            ui.painter().rect_filled(cell, 0.0, th.primary);
        } else if resp.hovered() {
            ui.painter().rect_filled(cell, 0.0, th.surface_high);
        }
        if i > 0 {
            ui.painter().vline(cell.left(), cell.y_range(), Stroke::new(1.0, th.outline));
        }
        let fg = if sel { th.on_primary } else { th.text2 };
        ui.painter().galley(cell.center() - g.size() / 2.0, g, fg);
        a11y(ui, th, &resp, egui::Role::RadioButton, &labels[i], Some(sel), 0.0);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            clicked = Some(i);
        }
    }
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, th.outline), egui::StrokeKind::Inside);
    clicked
}

/// Empty state: a serif line and a quiet explanation, left aligned. Buttons go after it.
pub fn empty_state(ui: &mut Ui, th: &Theme, title: &str, desc: &str) {
    ui.add_space(28.0);
    ui.label(RichText::new(title).size(24.0).family(super::display()).color(th.text));
    ui.add_space(2.0);
    ui.label(RichText::new(desc).size(14.5).color(th.text2));
    ui.add_space(14.0);
}

/// Row of figures in hairline cells: big serif number over a small label.
pub fn stat_strip(ui: &mut Ui, th: &Theme, stats: &[(String, &str)]) {
    let width = ui.available_width();
    let cw = width / stats.len() as f32;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 78.0), Sense::hover());
    for (i, (value, label)) in stats.iter().enumerate() {
        let cell = Rect::from_min_size(rect.min + Vec2::new(i as f32 * cw, 0.0), Vec2::new(cw, rect.height()));
        if i > 0 {
            ui.painter().vline(cell.left(), cell.y_range(), Stroke::new(1.0, th.outline));
        }
        ui.painter().text(cell.left_top() + Vec2::new(14.0, 14.0), egui::Align2::LEFT_TOP, value, egui::FontId::new(24.0, super::display()), th.text);
        ui.painter().text(cell.left_bottom() + Vec2::new(14.0, -12.0), egui::Align2::LEFT_BOTTOM, *label, egui::FontId::proportional(12.5), th.text2);
    }
    ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, th.outline), egui::StrokeKind::Inside);
}

/// Platforms as a table of square cells sharing hairlines. `domains` gives tall cells
/// (logo, name, domain); otherwise compact rows (logo + name). Returns the clicked one.
pub fn platform_grid(ui: &mut Ui, th: &Theme, items: &[Platform], selected: Option<Platform>, domains: bool) -> Option<Platform> {
    let width = ui.available_width();
    // Compact cells put the name beside the logo, so they need more width each.
    let cols = match (domains, width) {
        (true, w) if w >= 560.0 => 5,
        (true, w) if w >= 380.0 => 4,
        (true, _) => 3,
        // Compact: as many columns as fit the longest name (logo + gaps + text), 2 to 5.
        (false, w) => {
            let font = egui::FontId::new(13.5, super::medium());
            let longest = items.iter().map(|p| ui.painter().layout_no_wrap(p.name().into(), font.clone(), Color32::WHITE).size().x).fold(0.0, f32::max);
            ((w / (longest + 60.0)).floor() as usize).clamp(2, 5)
        }
    };
    let (cw, ch) = (width / cols as f32, if domains { 88.0 } else { 46.0 });
    let rows = items.len().div_ceil(cols);
    let (grid, _) = ui.allocate_exact_size(Vec2::new(width, ch * rows as f32), Sense::hover());
    let line = Stroke::new(1.0, th.outline);
    let mut clicked = None;
    for (i, &p) in items.iter().enumerate() {
        let cell = Rect::from_min_size(grid.min + Vec2::new((i % cols) as f32 * cw, (i / cols) as f32 * ch), Vec2::new(cw, ch));
        let sense = if domains { Sense::hover() } else { Sense::click() };
        let resp = ui.interact(cell, ui.scope_id().with(("pgrid", i)), sense);
        let sel = selected == Some(p);
        let t = ui.ctx().animate_bool_with_time(resp.id, resp.hovered(), 0.12);
        if sel {
            ui.painter().rect_filled(cell, 0.0, th.primary);
        } else if t > 0.0 {
            ui.painter().rect_filled(cell, 0.0, th.surface_high.gamma_multiply(t));
        }
        let fg = if sel { th.on_primary } else { th.text };
        let font = egui::FontId::new(13.5, super::medium());
        if domains {
            let logo = Rect::from_min_size(cell.min + Vec2::new(14.0, 14.0), Vec2::splat(22.0));
            paint_logo(ui, logo, p, th.text2.lerp_to_gamma(th.text, 0.55 + 0.45 * t));
            let name = ui.painter().layout(p.name().to_string(), font, fg, cw - 28.0);
            ui.painter().galley(egui::pos2(cell.left() + 14.0, cell.bottom() - 30.0 - name.size().y), name, fg);
            // Root domain only (open.spotify.com -> spotify.com) so it fits the cell.
            let first = p.domains().split([',', ' ', '/']).find(|d| !d.is_empty()).unwrap_or("");
            let labels: Vec<&str> = first.split('.').collect();
            let domain = labels[labels.len().saturating_sub(2)..].join(".");
            let mono = |size: f32| egui::FontId::new(size, egui::FontFamily::Monospace);
            let mut dg = ui.painter().layout_no_wrap(domain.clone(), mono(11.5), th.text2);
            if dg.size().x > cw - 28.0 {
                dg = ui.painter().layout_no_wrap(domain, mono(11.5 * (cw - 28.0) / dg.size().x), th.text2);
            }
            ui.painter().galley(egui::pos2(cell.left() + 14.0, cell.bottom() - 14.0 - dg.size().y), dg, th.text2);
        } else {
            let logo = Rect::from_center_size(egui::pos2(cell.left() + 23.0, cell.center().y), Vec2::splat(17.0));
            paint_logo(ui, logo, p, if sel { fg } else { th.text2.lerp_to_gamma(th.text, 0.6 + 0.4 * t) });
            let name = ui.painter().layout_no_wrap(p.name().to_string(), font, fg);
            ui.painter().with_clip_rect(cell.shrink(1.0)).galley(egui::pos2(logo.right() + 10.0, cell.center().y - name.size().y / 2.0), name, fg);
        }
        a11y(ui, th, &resp, egui::Role::RadioButton, p.name(), (!domains).then_some(sel), 0.0);
        let resp = if domains { resp.on_hover_text(p.domains()) } else { resp.on_hover_cursor(egui::CursorIcon::PointingHand) };
        if resp.clicked() {
            clicked = Some(p);
        }
    }
    ui.painter().rect_stroke(grid, 0.0, line, egui::StrokeKind::Inside);
    for c in 1..cols {
        ui.painter().vline(grid.left() + c as f32 * cw, grid.y_range(), line);
    }
    for r in 1..rows {
        ui.painter().hline(grid.x_range(), grid.top() + r as f32 * ch, line);
    }
    clicked
}

// ---------------- OS helpers ----------------

pub fn clipboard_get() -> Option<String> {
    crate::util::clipboard_text()
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn clipboard_set(s: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(s.to_string());
    }
}
#[cfg(target_os = "android")]
pub fn clipboard_set(s: &str) {
    crate::android::clipboard_set(s);
}
#[cfg(target_os = "ios")]
pub fn clipboard_set(_s: &str) {}


pub fn open_path(p: &std::path::Path) -> Result<(), String> {
    #[cfg(target_os = "android")]
    if p.is_file() {
        crate::android::send(&[p.to_string_lossy().into_owned()], true);
        return Ok(());
    }
    open::that(p).map_err(|e| e.to_string())
}

/// Opens the folder containing `p` (selects the file where the OS supports it).
pub fn reveal(p: &std::path::Path) -> Result<(), String> {
    #[cfg(windows)]
    {
        if p.is_file() {
            return std::process::Command::new("explorer").arg(format!("/select,{}", p.display())).spawn().map(|_| ()).map_err(|e| e.to_string());
        }
    }
    open_path(if p.is_file() { p.parent().unwrap_or(p) } else { p })
}

/// Loading mark: three small squares that light up in turn, in the app's boxy style.
pub fn spinner(ui: &Ui, rect: Rect, color: Color32) {
    let s = (rect.height() * 0.22).clamp(3.0, 8.0);
    let gap = s * 0.8;
    let t = ui.input(|i| i.time) as f32;
    let x0 = rect.center().x - (3.0 * s + 2.0 * gap) / 2.0;
    for i in 0..3 {
        let a = 0.25 + 0.75 * (t * 5.0 - i as f32 * 0.9).sin().max(0.0);
        let r = Rect::from_min_size(Pos2::new(x0 + i as f32 * (s + gap), rect.center().y - s / 2.0), Vec2::splat(s));
        ui.painter().rect_filled(r, 0.0, color.gamma_multiply(a));
    }
    ui.ctx().request_repaint();
}

/// `spinner` in its own slot of `size` points tall, for rows and buttons.
pub fn loader(ui: &mut Ui, size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(size * 1.6, size), Sense::hover());
    spinner(ui, rect, color);
    resp
}
