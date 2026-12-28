//! Donat desktop/mobile GUI (egui): big title header with
//! settings/history buttons, media-link card with Paste + Analyze, bottom navigation.
//! Styled with Material 3 tokens (shapes, tonal surfaces, switches) on the app palettes.

mod details;
pub(crate) mod picker;
mod setup;
mod lightbox;
mod downloads;
mod fetch;
mod update;
pub(crate) mod feed;
mod frames_tool;
mod gallery;
mod home;
mod i18n;
mod image_tools;
mod jobs;
mod library;
mod player;
pub mod palette;
mod settings;
mod thumbs;
mod tools_page;
mod widgets;

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke, Vec2};
use egui_material_icons::icons::*;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::store::Config;
pub use i18n::I18n;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Home,
    Profiles,
    Gallery,
    Tools,
    Downloads,
    History,
    Settings,
    Updates,
}

/// Phones: the keyboard's height in points (0 when hidden or on desktop). System bars, cutouts and
/// the keyboard reach egui as safe-area insets, so every panel, modal and popup stays clear of them.
#[derive(Default)]
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub struct SafeArea {
    pub keyboard: f32,
    insets: [f32; 4],
    kb_target: f32,
    checked: Option<Instant>,
    raw: Option<([f32; 4], f32)>,
    /// Frames left to keep the focused field scrolled into view after the keyboard moved.
    follow: u8,
}

impl SafeArea {
    /// Reads the insets (throttled: fast while typing, slow otherwise) and hands them to egui.
    #[cfg_attr(not(target_os = "android"), allow(unused_variables))]
    fn apply(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        #[cfg(target_os = "android")]
        {
            let typing = ctx.egui_wants_keyboard_input() || self.kb_target > 0.0;
            let every = Duration::from_millis(if typing { 80 } else { 500 });
            if self.checked.is_none_or(|t| t.elapsed() >= every) {
                self.checked = Some(Instant::now());
                let got = crate::android::insets();
                if got != self.raw {
                    crate::android::log(&format!("insets {got:?} ppp {}", ctx.pixels_per_point()));
                    self.raw = got;
                }
                if let Some((bars, kb)) = got {
                    let ppp = ctx.pixels_per_point();
                    let kb = (kb / ppp).round();
                    if kb > self.kb_target + 1.0 {
                        // Opened or grew: bring the field being typed in back into view.
                        self.follow = 20;
                    } else if kb < 1.0 && self.kb_target >= 1.0 {
                        // Closed (Back, swipe down): typing is over. Drop the text focus so egui
                        // neither reopens the keyboard nor keeps pulling the page to the field.
                        self.follow = 0;
                        ctx.memory_mut(|m| m.stop_text_input());
                    }
                    self.insets = bars.map(|v| (v / ppp).round());
                    self.kb_target = kb;
                }
            }
            ctx.request_repaint_after(every);
            // Ease toward the keyboard's height so the layout slides instead of jumping in steps.
            self.keyboard = ctx.animate_value_with_time(egui::Id::unique("donat_keyboard"), self.kb_target, 0.12).round();
            let [l, t, r, b] = self.insets;
            // The keyboard is left out on purpose: a text field it covers would count as off screen,
            // and egui withdraws the keyboard for fields that are not visible. Pages instead get
            // room below their content and scroll the field above the keyboard (see `draw`).
            raw.safe_area_insets = Some(egui::SafeAreaInsets(egui::epaint::MarginF32 { left: l, right: r, top: t, bottom: b }));
        }
    }
}

/// Result slot filled by a background thread.
pub struct Task<T>(Arc<Mutex<Option<T>>>);

impl<T: Send + 'static> Task<T> {
    pub fn spawn(ctx: &egui::Context, f: impl FnOnce() -> T + Send + 'static) -> Self {
        let slot = Arc::new(Mutex::new(None));
        let (s, c) = (slot.clone(), ctx.clone());
        std::thread::spawn(move || {
            let v = f();
            *s.lock().unwrap() = Some(v);
            c.request_repaint();
        });
        Task(slot)
    }
    pub fn take(&self) -> Option<T> {
        self.0.lock().unwrap().take()
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Color32,
    pub surface: Color32,
    pub surface_high: Color32,
    pub primary: Color32,
    pub primary_container: Color32,
    pub on_primary_container: Color32,
    pub on_primary: Color32,
    pub text: Color32,
    pub text2: Color32,
    pub outline: Color32,
    pub error: Color32,
    pub success: Color32,
    pub link: Color32,
    pub dark: bool,
}

// Design-system tokens.
pub const TYPE_DISPLAY: f32 = 30.0;
pub const TYPE_HEADING: f32 = 18.0;
pub const TYPE_BODY: f32 = 14.5;
// Square everywhere; chamfers come from `widgets::chamfer`.
pub const R_SM: u8 = 0;
pub const R_MD: u8 = 0;
/// Below this width the layout is single-column.
pub const BREAKPOINT: f32 = 569.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Form {
    Phone,
    Tablet,
    Desktop,
}

/// Window class by width: desktop gets a sidebar, tablet a roomier column, phone the dock.
pub fn form(ctx: &egui::Context) -> Form {
    match ctx.content_rect().width() {
        w if w >= 960.0 => Form::Desktop,
        w if w >= 600.0 => Form::Tablet,
        _ => Form::Phone,
    }
}

fn c(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

impl Theme {
    pub fn from_cfg(cfg: &Config) -> Self {
        let (_, light, dark) = palette::PALETTES.iter().find(|p| p.0 == cfg.palette).unwrap_or(&palette::PALETTES[0]);
        let p = if cfg.dark { dark } else { light };
        let text = c(p.text);
        Theme {
            bg: c(p.bg),
            surface: c(p.surface),
            surface_high: c(p.surface_high),
            primary: c(p.primary),
            primary_container: c(p.primary_container),
            on_primary_container: c(p.on_primary_container),
            on_primary: c(p.on_primary),
            text,
            text2: c(p.text2),
            // Hairline: borders whisper, content speaks.
            outline: text.gamma_multiply(if cfg.dark { 0.16 } else { 0.18 }),
            // The design system has no semantic colours; these are M3's error/success tones.
            error: if cfg.dark { c(0xf2b8b5) } else { c(0xb3261e) },
            success: if cfg.dark { c(0x6dd58c) } else { c(0x146c2e) },
            link: c(p.link),
            dark: cfg.dark,
        }
    }

    /// The one elevation level, only for things that float (dock, popups, toasts).
    /// Cards stay flat with a hairline.
    pub fn shadow(&self) -> egui::epaint::Shadow {
        egui::epaint::Shadow { offset: [0, 8], blur: 24, spread: 0, color: Color32::from_black_alpha(if self.dark { 120 } else { 30 }) }
    }

    pub fn apply(&self, ctx: &egui::Context) {
        let mut v = if self.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
        v.panel_fill = self.bg;
        v.window_fill = self.surface;
        v.extreme_bg_color = self.surface_high;
        v.faint_bg_color = self.surface;
        v.override_text_color = Some(self.text);
        // Hint text uses the contrast-checked secondary colour, not egui's faded default.
        v.weak_text_color = Some(self.text2);
        // The accent is reserved for links.
        v.hyperlink_color = self.link;
        v.selection.bg_fill = self.primary.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, self.primary);
        v.window_corner_radius = CornerRadius::same(R_MD);
        v.menu_corner_radius = CornerRadius::same(R_SM);
        v.window_stroke = Stroke::new(1.0, self.outline);
        v.window_shadow = self.shadow();
        v.popup_shadow = v.window_shadow;
        v.handle_shape = egui::style::HandleShape::Rect { aspect_ratio: 0.5 };
        for (w, fill) in [
            (&mut v.widgets.noninteractive, self.surface),
            (&mut v.widgets.inactive, self.surface_high),
            (&mut v.widgets.hovered, self.primary_container),
            (&mut v.widgets.active, self.primary_container),
            (&mut v.widgets.open, self.surface_high),
        ] {
            w.bg_fill = fill;
            w.weak_bg_fill = fill;
            w.corner_radius = CornerRadius::same(R_SM);
            w.bg_stroke = Stroke::NONE;
            w.fg_stroke = Stroke::new(1.5, self.text);
            w.expansion = 0.0;
        }
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, self.outline);
        v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, self.text);
        v.widgets.hovered.fg_stroke = Stroke::new(1.5, self.on_primary_container);
        v.widgets.active.fg_stroke = Stroke::new(1.5, self.on_primary_container);
        ctx.set_visuals(v);
        ctx.global_style_mut(|s| {
            // 4px grid: 8 between items, 44px touch rows.
            s.spacing.item_spacing = Vec2::new(8.0, 8.0);
            s.spacing.button_padding = Vec2::new(16.0, 10.0);
            s.spacing.interact_size = Vec2::new(44.0, 44.0);
            s.spacing.scroll = egui::style::ScrollStyle::floating();
            s.spacing.scroll.bar_width = 6.0;
            s.animation_time = 0.22;
            use egui::{FontId, TextStyle};
            s.text_styles.insert(TextStyle::Heading, FontId::new(TYPE_HEADING, medium()));
            s.text_styles.insert(TextStyle::Body, FontId::proportional(TYPE_BODY));
            s.text_styles.insert(TextStyle::Button, FontId::proportional(TYPE_BODY));
            s.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        });
    }
}

/// Semibold (600) for headings, labels and buttons.
pub fn medium() -> FontFamily {
    FontFamily::Name("medium".into())
}

/// Bold for display titles.
pub fn display() -> FontFamily {
    FontFamily::Name("display".into())
}

fn first_existing(paths: &[String]) -> Option<Vec<u8>> {
    paths.iter().find_map(|p| std::fs::read(p).ok())
}

/// Type stack: Inter wherever it is installed, else the platform's own UI face
/// (Segoe UI on Windows, Roboto on Android/Linux), then Arial; CJK, Korean,
/// Devanagari and Arabic system fonts as fallbacks.
fn install_fonts(ctx: &egui::Context) {
    let mut defs = FontDefinitions::default();
    let home = dirs::home_dir().unwrap_or_default().display().to_string();
    let local = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let font_dirs: Vec<String> = if cfg!(windows) {
        vec![format!("{local}\\Microsoft\\Windows\\Fonts"), "C:\\Windows\\Fonts".into()]
    } else if cfg!(target_os = "macos") {
        vec!["/Library/Fonts".into(), format!("{home}/Library/Fonts")]
    } else if cfg!(target_os = "android") {
        vec!["/system/fonts".into()]
    } else {
        vec![
            format!("{home}/.local/share/fonts"),
            "/usr/share/fonts/opentype/inter".into(),
            "/usr/share/fonts/truetype/inter".into(),
            "/usr/share/fonts/inter".into(),
            "/usr/share/fonts/truetype/roboto/unhinted/RobotoTTF".into(),
            "/usr/share/fonts/truetype/roboto".into(),
            "/usr/share/fonts/roboto".into(),
        ]
    };
    let with =
        |files: &[&str], fallbacks: &[&str]| -> Vec<String> { files.iter().flat_map(|f| font_dirs.iter().map(move |d| format!("{d}/{f}"))).chain(fallbacks.iter().map(|s| s.to_string())).collect() };
    // Space Grotesk (SIL OFL) is bundled so every platform gets the same type.
    let regular = Some(include_bytes!("../../assets/fonts/SpaceGrotesk-Regular.ttf").to_vec());
    let medium_font = Some(include_bytes!("../../assets/fonts/SpaceGrotesk-Medium.ttf").to_vec());
    let bold_font = Some(include_bytes!("../../assets/fonts/SpaceGrotesk-Bold.ttf").to_vec());
    let mono_font = first_existing(&with(
        &["CascadiaMono.ttf", "JetBrainsMono-Regular.ttf", "consola.ttf", "DejaVuSansMono.ttf", "RobotoMono-Regular.ttf"],
        &["/System/Library/Fonts/SFNSMono.ttf", "/System/Library/Fonts/Menlo.ttc", "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf", "/system/fonts/DroidSansMono.ttf"],
    ));
    let fallbacks: &[&str] = if cfg!(windows) {
        &[
            "C:\\Windows\\Fonts\\msyh.ttc",
            "C:\\Windows\\Fonts\\YuGothM.ttc",
            "C:\\Windows\\Fonts\\malgun.ttf",
            "C:\\Windows\\Fonts\\Nirmala.ttc",
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\seguisym.ttf",
        ]
    } else if cfg!(target_os = "macos") {
        &[
            "/System/Library/Fonts/PingFang.ttc",
            "/System/Library/Fonts/AppleSDGothicNeo.ttc",
            "/System/Library/Fonts/Supplemental/Devanagari Sangam MN.ttc",
            "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
        ]
    } else if cfg!(target_os = "android") {
        &["/system/fonts/NotoSansCJK-Regular.ttc", "/system/fonts/NotoSansDevanagari-Regular.otf", "/system/fonts/NotoNaskhArabic-Regular.ttf"]
    } else {
        &[
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        ]
    };
    let mut fb = vec![];
    for (i, path) in fallbacks.iter().enumerate() {
        if let Ok(bytes) = std::fs::read(path) {
            let name = format!("fb{i}");
            defs.font_data.insert(name.clone(), Arc::new(FontData::from_owned(bytes)));
            fb.push(name);
        }
    }
    let base = defs.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut prop = vec![];
    if let Some(b) = regular {
        defs.font_data.insert("ui".into(), Arc::new(FontData::from_owned(b)));
        prop.push("ui".to_string());
    }
    prop.extend(base);
    prop.extend(fb.iter().cloned());
    let mut med = vec![];
    if let Some(b) = medium_font {
        defs.font_data.insert("ui-medium".into(), Arc::new(FontData::from_owned(b)));
        med.push("ui-medium".to_string());
    }
    med.extend(prop.iter().cloned());
    defs.families.insert(FontFamily::Proportional, prop);
    let mut bold = vec![];
    if let Some(b) = bold_font {
        defs.font_data.insert("ui-bold".into(), Arc::new(FontData::from_owned(b)));
        bold.push("ui-bold".to_string());
    }
    bold.extend(med.iter().cloned());
    defs.families.insert(medium(), med);
    defs.families.insert(display(), bold);
    let mono = defs.families.entry(FontFamily::Monospace).or_default();
    if let Some(b) = mono_font {
        mono.insert(0, "ui-mono".to_string());
        defs.font_data.insert("ui-mono".into(), Arc::new(FontData::from_owned(b)));
    }
    defs.families.entry(FontFamily::Monospace).or_default().extend(fb);
    ctx.set_fonts(defs);
    egui_material_icons::initialize(ctx);
    egui_extras::install_image_loaders(ctx);
}

pub struct Toast {
    pub text: String,
    pub error: bool,
    pub at: Instant,
}

pub struct App {
    pub page: Page,
    /// The Donat mascot, drawn as a round avatar next to the wordmark.
    pub logo: egui::TextureHandle,
    pub cfg: Config,
    pub theme: Theme,
    pub tr: std::rc::Rc<I18n>,
    pub thumbs: thumbs::Thumbs,
    pub jobs: jobs::Jobs,
    pub toasts: Vec<Toast>,
    pub home: home::HomeState,
    pub feed: feed::FeedState,
    pub library: library::LibraryState,
    pub gallery: gallery::GalleryState,
    pub tools: tools_page::ToolsState,
    pub image: image_tools::ImageState,
    pub stills: frames_tool::FramesState,
    pub downloads: downloads::DownloadsState,
    pub update: update::UpdateState,
    pub details: details::DetailsState,
    pub safe: SafeArea,
    pub picker: picker::PickerState,
    pub setup: setup::SetupState,
    wheel: WheelGlide,
    pub lightbox: lightbox::Lightbox,
    pub settings: settings::SettingsState,
    /// PIN accepted this session.
    pub unlocked: bool,
    last_clip_check: Instant,
    frames: u64,
    shot_at: Option<Instant>,
    /// Page shown and when it was entered, for the enter transition.
    entered: (Page, Instant),
    /// Launch splash: when it started, and the large icon it shows (dropped once it ends).
    splash: Option<(Instant, egui::TextureHandle)>,
    applied: (bool, String),
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        let cfg = Config::load();
        cfg.apply_net();
        install_fonts(&cc.egui_ctx);
        let theme = Theme::from_cfg(&cfg);
        theme.apply(&cc.egui_ctx);
        let tr = std::rc::Rc::new(I18n::new(&cfg.language));
        let mut app = App {
            page: Page::Home,
            logo: load_logo(&cc.egui_ctx),
            thumbs: thumbs::Thumbs::new(&cc.egui_ctx),
            jobs: jobs::Jobs::default(),
            toasts: vec![],
            home: Default::default(),
            feed: Default::default(),
            library: Default::default(),
            gallery: Default::default(),
            tools: Default::default(),
            image: Default::default(),
            stills: Default::default(),
            downloads: Default::default(),
            update: Default::default(),
            details: Default::default(),
            safe: Default::default(),
            picker: Default::default(),
            setup: Default::default(),
            wheel: Default::default(),
            lightbox: Default::default(),
            settings: Default::default(),
            unlocked: false,
            last_clip_check: Instant::now() - Duration::from_secs(10),
            frames: 0,
            shot_at: None,
            entered: (Page::Home, Instant::now()),
            // The screenshot harness skips the splash unless it asks for it with DONAT_SPLASH_AT.
            splash: (std::env::var("DONAT_SCREENSHOT").is_err() || std::env::var("DONAT_SPLASH_AT").is_ok()).then(|| (Instant::now(), load_png(&cc.egui_ctx, "donat-splash", SPLASH_JPG))),
            applied: (cfg.dark, cfg.palette.clone()),
            theme,
            tr,
            cfg,
        };
        // One quiet check per launch; the screenshot harness stays offline unless it opens Updates.
        if std::env::var("DONAT_SCREENSHOT").map_or(true, |v| v.contains(",updates")) {
            app.update.start_check(&cc.egui_ctx);
        }
        app
    }

    pub fn toast(&mut self, text: impl Into<String>, error: bool) {
        let text = text.into();
        // The same message again (e.g. a repeated error) refreshes the toast instead of stacking.
        self.toasts.retain(|t| t.text != text);
        self.toasts.push(Toast { text, error, at: Instant::now() });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
    }

    pub fn save_cfg(&mut self) {
        if let Err(e) = self.cfg.save() {
            self.toast(format!("Could not save settings: {e}"), true);
        }
        self.cfg.apply_net();
    }

    pub fn t(&self, key: &str, default: &str) -> String {
        self.tr.t(key, default)
    }

    fn header(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        let form = form(ui.ctx());
        let open_tool = (self.page == Page::Tools).then(|| self.tools_open_key()).flatten();
        // Top bar (wordmark, status, settings) lives in the sidebar on desktop.
        if form != Form::Desktop {
        ui.horizontal(|ui| {
            // Visible way back on phones, next to the system Back button and gesture.
            if self.page != Page::Home && widgets::icon_btn(ui, &th, ICON_ARROW_BACK, "Back").clicked() {
                self.back();
            }
            if let Some(key) = open_tool {
                // An open tool gets the whole screen: its name takes the wordmark's place.
                ui.label(egui::RichText::new(self.t(&format!("tool-{key}-title"), key)).size(20.0).family(medium()));
            } else {
                let resp = self.brand(ui, 30.0, 22.0);
                widgets::a11y(ui, &th, &resp, egui::Role::Link, "Donat home", None, 0.0);
                if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.page = Page::Home;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if widgets::icon_btn(ui, &th, ICON_SETTINGS, &self.t("nav-settings", "Settings")).clicked() {
                    self.page = Page::Settings;
                }
                let active = self.jobs.active();
                if active > 0 {
                    let tip = format!("{active} download(s) running. Open Home to see them.");
                    let r = ui.add(egui::Label::new(egui::RichText::new(format!("{active} downloading")).size(13.0).color(th.text2)).sense(egui::Sense::click()));
                    widgets::loader(ui, 12.0, th.text2);
                    if r.on_hover_text(&tip).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.page = Page::Home;
                    }
                }
            });
        });
        }
        if open_tool.is_some() {
            ui.add_space(if form == Form::Desktop { 24.0 } else { 8.0 });
            return;
        }
        if self.page == Page::Gallery {
            // Pictures first: the Gallery puts its title and buttons on one compact row.
            ui.add_space(if form == Form::Desktop { 24.0 } else { 12.0 });
            return;
        }
        ui.add_space(if form == Form::Desktop { 40.0 } else { 28.0 });
        let (title, sub) = match self.page {
            Page::Home => (self.t("home-subtitle", "Save anything, from anywhere."), format!("Paste a link from any of {} platforms.", crate::platform::ALL.len())),
            Page::Profiles => ("Profiles".into(), "Browse a profile, download what they posted.".into()),
            Page::Gallery => unreachable!("draws its own title row"),
            Page::Tools => (self.t("nav-tools", "Tools"), self.t("tools-desc", "Handy media utilities")),
            Page::Downloads => (self.t("nav-downloads", "Downloads"), "Live progress of everything you are saving.".into()),
            Page::History => (self.t("nav-history", "History"), self.t("history-desc", "Your recent downloads")),
            Page::Settings => (self.t("nav-settings", "Settings"), self.t("settings-desc", "Configure your experience")),
            Page::Updates => ("Updates".into(), "Get the newest Donat from GitHub.".into()),
        };
        let size = match (form, self.page == Page::Home) {
            (Form::Desktop, true) => 72.0,
            (Form::Desktop, false) => 56.0,
            (Form::Tablet, true) => 60.0,
            (Form::Tablet, false) => 48.0,
            (Form::Phone, true) => 48.0,
            (Form::Phone, false) => 40.0,
        };
        let title_font = |t: &str| egui::RichText::new(t).size(size).family(display()).extra_letter_spacing(-size * 0.02).line_height(Some(size * 1.1)).color(th.text);
        // Break display titles after the first comma, the way a poster would.
        match title.split_once(',') {
            Some((a, b)) if !b.trim().is_empty() => {
                ui.label(title_font(&format!("{a},")));
                ui.label(title_font(b.trim()));
            }
            _ => {
                ui.label(title_font(&title));
            }
        }
        ui.add_space(12.0);
        ui.label(egui::RichText::new(sub).color(th.text2).size(if form == Form::Phone { 16.0 } else { 18.0 }));
        ui.add_space(if form == Form::Phone { 28.0 } else { 40.0 });
    }

    /// Custom title bar: drag to move, double-click to maximize, and boxy window buttons on the right.
    fn titlebar(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        let ctx = ui.ctx().clone();
        let rect = ui.max_rect();
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        let drag = ui.interact(rect, ui.scope_id().with("titlebar_drag"), egui::Sense::click_and_drag());
        if drag.double_clicked() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        } else if drag.drag_started_by(egui::PointerButton::Primary) {
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
        }
        // No label here: the sidebar (desktop) or the page header (narrower) already shows the wordmark.
        let btn = |ui: &mut egui::Ui, x: f32, icon: egui_material_icons::MaterialIcon, tip: &str, danger: bool| -> bool {
            let r = egui::Rect::from_min_max(egui::pos2(x - 46.0, rect.top()), egui::pos2(x, rect.bottom()));
            let resp = ui.interact(r, ui.scope_id().with(("titlebar_btn", tip)), egui::Sense::click()).on_hover_text(tip);
            let (bg, fg) = match (resp.hovered(), danger) {
                (true, true) => (Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::WHITE),
                (true, false) => (th.surface_high, th.text),
                _ => (Color32::TRANSPARENT, th.text2),
            };
            ui.painter().rect_filled(r, 0, bg);
            let icon = icon.outlined();
            ui.painter().text(r.center(), egui::Align2::CENTER_CENTER, icon.codepoint, egui::FontId::new(17.0, icon.font_family()), fg);
            resp.clicked()
        };
        let right = rect.right();
        if btn(ui, right, ICON_CLOSE, "Close", true) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if btn(ui, right - 46.0, if maximized { ICON_FILTER_NONE } else { ICON_CROP_SQUARE }, if maximized { "Restore" } else { "Maximize" }, false) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
        }
        if btn(ui, right - 92.0, ICON_REMOVE, "Minimize", false) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
    }

    /// Without the OS frame the window edges resize it: cursor feedback, then hand the drag to the OS.
    fn resize_edges(&self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let r = ctx.content_rect();
        // Thin outline so the borderless window still reads as a window.
        ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::unique("window_edge"))).rect_stroke(r, 0, Stroke::new(1.0, self.theme.outline), egui::StrokeKind::Inside);
        let Some(p) = ctx.pointer_hover_pos() else { return };
        let m = 5.0;
        let (l, rt, t, b) = (p.x - r.left() < m, r.right() - p.x < m, p.y - r.top() < m, r.bottom() - p.y < m);
        use egui::viewport::ResizeDirection as D;
        use egui::CursorIcon as C;
        let (dir, cursor) = match (l, rt, t, b) {
            (true, _, true, _) => (D::NorthWest, C::ResizeNorthWest),
            (_, true, true, _) => (D::NorthEast, C::ResizeNorthEast),
            (true, _, _, true) => (D::SouthWest, C::ResizeSouthWest),
            (_, true, _, true) => (D::SouthEast, C::ResizeSouthEast),
            (true, ..) => (D::West, C::ResizeWest),
            (_, true, ..) => (D::East, C::ResizeEast),
            (_, _, true, _) => (D::North, C::ResizeNorth),
            (_, _, _, true) => (D::South, C::ResizeSouth),
            _ => return,
        };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }

    /// Floating dock: outlined icons; the active tab grows into a filled pill with its label.
    fn bottom_nav(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        let items = [
            (Page::Home, ICON_HOME, self.t("nav-home", "Home")),
            (Page::Profiles, ICON_PERSON_SEARCH, "Profiles".to_string()),
            (Page::Gallery, ICON_GRID_VIEW, self.t("nav-gallery", "Gallery")),
            (Page::Tools, ICON_WIDGETS, self.t("nav-tools", "Tools")),
            (Page::Downloads, ICON_DOWNLOAD, self.t("nav-downloads", "Downloads")),
            (Page::History, ICON_SCHEDULE, self.t("nav-history", "History")),
        ];
        let avail = ui.available_width();
        let n = items.len() as f32;
        // With no tab of the dock active (e.g. Settings), all slots share the width evenly.
        let any = items.iter().any(|i| i.0 == self.page);
        let wide = if any { (avail * 0.34).clamp(48.0, avail - (n - 1.0) * 44.0) } else { avail / n };
        let narrow = (avail - wide) / (n - 1.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            for (page, icon, label) in items {
                let sel = self.page == page;
                // Both tabs in a switch animate with the same curve, so widths always sum to `avail`.
                let t = ui.ctx().animate_bool_with_time(ui.scope_id().with(("dock", page as u8)), sel, 0.25);
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(egui::lerp(narrow..=wide, t), 48.0), egui::Sense::click());
                let p = ui.painter().with_clip_rect(rect);
                let pill = rect.shrink2(Vec2::new(3.0, 3.0));
                if t > 0.0 {
                    p.add(egui::Shape::convex_polygon(widgets::chamfer(pill, 7.0), th.primary.gamma_multiply(t), Stroke::NONE));
                } else if resp.hovered() {
                    p.add(egui::Shape::convex_polygon(widgets::chamfer(pill, 7.0), th.surface_high, Stroke::NONE));
                }
                let fg = if sel {
                    th.on_primary
                } else if resp.hovered() {
                    th.text
                } else {
                    th.text2
                };
                let galley = p.layout_no_wrap(label.clone(), egui::FontId::new(13.5, medium()), th.on_primary.gamma_multiply(t));
                let content = 22.0 + 8.0 + galley.size().x;
                let icon_x = egui::lerp(rect.center().x..=(rect.center().x - content / 2.0 + 11.0), t);
                let ic = if sel { icon.filled() } else { icon.outlined() };
                p.text(egui::pos2(icon_x, rect.center().y), egui::Align2::CENTER_CENTER, ic.codepoint, egui::FontId::new(22.0, ic.font_family()), fg);
                if t > 0.05 {
                    p.galley(egui::pos2(icon_x + 19.0, rect.center().y - galley.size().y / 2.0), galley, th.on_primary);
                }
                widgets::a11y(ui, &th, &resp, egui::Role::Tab, &label, Some(sel), 21.0);
                if resp.on_hover_text(&label).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    self.page = page;
                }
            }
        });
    }

    /// Back button or gesture (Android) and the mouse back button: close the top-most overlay,
    /// then return to Home; from Home, Android sends the app to the background.
    fn back(&mut self) {
        let closed = self.picker.back()
            || self.gallery.back_dialog()
            || self.details.open.take().is_some()
            || self.lightbox.back()
            || self.stills.back()
            || (self.page == Page::Gallery && self.gallery.back())
            || self.library.back()
            || self.home.back()
            || self.feed.back()
            || self.settings.back()
            || (self.page == Page::Tools && self.tools.back());
        if closed {
            return;
        }
        if self.page != Page::Home {
            self.page = Page::Home;
            return;
        }
        #[cfg(target_os = "android")]
        crate::android::move_to_back();
    }

    /// Launch splash, editorial style: the mascot fills the window, darkened toward the bottom,
    /// with the wordmark set large at the bottom-left and a hairline progress bar on the edge.
    /// It eases in, then fades into the app. Clicks are swallowed while it shows.
    fn splash(&mut self, ctx: &egui::Context) {
        const TOTAL: f32 = 1.8;
        let Some((start, tex)) = &self.splash else { return };
        let t = std::env::var("DONAT_SPLASH_AT").ok().and_then(|v| v.parse().ok()).unwrap_or_else(|| start.elapsed().as_secs_f32());
        if t >= TOTAL {
            self.splash = None;
            return;
        }
        let th = self.theme;
        let fade = 1.0 - ease(t, 1.4, TOTAL);
        let rect = ctx.content_rect();
        let phone = rect.width() < 600.0;
        egui::Area::new(egui::Id::unique("donat_splash")).order(egui::Order::Foreground).fixed_pos(rect.min).show(ctx, |ui| {
            ui.allocate_rect(rect, egui::Sense::click_and_drag());
            let p = ui.painter_at(rect);
            p.rect_filled(rect, 0, th.bg.gamma_multiply(fade));
            // Cover-fit with a slow settle from 106% to 100%.
            let [w, h] = tex.resolution().map(|v| v as f32);
            let s = (rect.width() / w).max(rect.height() / h) * (1.06 - 0.06 * ease(t, 0.0, 1.4));
            // Desktop: the mascot sits right of centre so the wordmark has the left side.
            let shift = if phone { 0.0 } else { rect.width() * 0.16 };
            let s = if phone { s } else { s.max(rect.width() * 0.9 / w) };
            let img = egui::Rect::from_center_size(rect.center() + Vec2::new(shift, -rect.height() * 0.04), Vec2::new(w, h) * s);
            p.image(tex.id(), img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(ease(t, 0.0, 0.5) * fade));
            // Shade: clear at the top, the app background at the bottom.
            let top = rect.top() + rect.height() * if phone { 0.35 } else { 0.25 };
            let mut mesh = egui::Mesh::default();
            let clear = Color32::from_rgba_unmultiplied(th.bg.r(), th.bg.g(), th.bg.b(), 0);
            let solid = th.bg.gamma_multiply(fade);
            for (pos, col) in [(egui::pos2(rect.left(), top), clear), (egui::pos2(rect.right(), top), clear), (rect.right_bottom(), solid), (rect.left_bottom(), solid)] {
                mesh.colored_vertex(pos, col);
            }
            mesh.add_triangle(0, 1, 2);
            mesh.add_triangle(0, 2, 3);
            p.add(mesh);
            if !phone {
                // Left side: solid ground for the wordmark, melting into the mascot's edge.
                let solid_to = (img.left() + 24.0).max(rect.left());
                let clear_at = solid_to + rect.width() * 0.3;
                let bg = th.bg.gamma_multiply(fade);
                p.rect_filled(egui::Rect::from_min_max(rect.left_top(), egui::pos2(solid_to, rect.bottom())), 0, bg);
                let mut side = egui::Mesh::default();
                for (pos, col) in [(egui::pos2(solid_to, rect.top()), bg), (egui::pos2(clear_at, rect.top()), clear), (egui::pos2(clear_at, rect.bottom()), clear), (egui::pos2(solid_to, rect.bottom()), bg)] {
                    side.colored_vertex(pos, col);
                }
                side.add_triangle(0, 1, 2);
                side.add_triangle(0, 2, 3);
                p.add(side);
            }
            let m = if phone { 24.0 } else { 56.0 };
            let rise = 18.0 * (1.0 - ease(t, 0.2, 0.8));
            let big = if phone { 64.0 } else { 120.0 };
            let base = rect.left_bottom() + Vec2::new(m, -m - 28.0 + rise);
            p.text(base - Vec2::new(0.0, 34.0), egui::Align2::LEFT_BOTTOM, "Donat", egui::FontId::new(big, display()), th.text.gamma_multiply(ease(t, 0.2, 0.7) * fade));
            p.text(base, egui::Align2::LEFT_BOTTOM, "Save anything, from anywhere.", egui::FontId::proportional(if phone { 15.0 } else { 18.0 }), th.text2.gamma_multiply(ease(t, 0.35, 0.85) * fade));
            p.text(
                rect.right_bottom() + Vec2::new(-m, -m - 28.0 + rise),
                egui::Align2::RIGHT_BOTTOM,
                format!("v{}", crate::VERSION),
                egui::FontId::monospace(13.0),
                th.text2.gamma_multiply(ease(t, 0.45, 0.9) * fade),
            );
            // Hairline progress along the bottom edge.
            let bar = egui::Rect::from_min_size(rect.left_bottom() - Vec2::new(0.0, 3.0), Vec2::new(rect.width() * ease(t, 0.1, 1.35), 3.0));
            p.rect_filled(bar, 0, th.text.gamma_multiply(fade));
        });
        ctx.request_repaint();
    }

    /// Mascot avatar plus the wordmark, clickable as one piece.
    fn brand(&self, ui: &mut egui::Ui, avatar: f32, text: f32) -> egui::Response {
        let th = self.theme;
        let r = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                ui.add(egui::Image::new((self.logo.id(), Vec2::splat(avatar))).corner_radius(avatar / 2.0));
                ui.label(egui::RichText::new("Donat").size(text).family(display()).color(th.text));
            })
            .response;
        ui.interact(r.rect, ui.scope_id().with("brand"), egui::Sense::click())
    }

    /// Desktop sidebar: wordmark, the dock's pages as rows, settings and status at the foot.
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let th = self.theme;
        ui.add_space(28.0);
        let resp = self.brand(ui, 36.0, 26.0);
        widgets::a11y(ui, &th, &resp, egui::Role::Link, "Donat home", None, 0.0);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.page = Page::Home;
        }
        ui.add_space(36.0);
        let items = [
            (Page::Home, ICON_HOME, self.t("nav-home", "Home")),
            (Page::Profiles, ICON_PERSON_SEARCH, "Profiles".to_string()),
            (Page::Gallery, ICON_GRID_VIEW, self.t("nav-gallery", "Gallery")),
            (Page::Tools, ICON_WIDGETS, self.t("nav-tools", "Tools")),
            (Page::Downloads, ICON_DOWNLOAD, self.t("nav-downloads", "Downloads")),
            (Page::History, ICON_SCHEDULE, self.t("nav-history", "History")),
        ];
        for (page, icon, label) in items {
            self.side_item(ui, page, icon, &label);
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(20.0);
            let label = self.t("nav-settings", "Settings");
            self.side_item(ui, Page::Settings, ICON_SETTINGS, &label);
            let label = if self.update.available() { "Update available" } else { "Updates" };
            self.side_item(ui, Page::Updates, ICON_SYSTEM_UPDATE_ALT, label);
            let active = self.jobs.active();
            if active > 0 {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    widgets::loader(ui, 12.0, th.text2);
                    let r = ui.add(egui::Label::new(egui::RichText::new(format!("{active} downloading")).size(13.0).color(th.text2)).sense(egui::Sense::click()));
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.page = Page::Downloads;
                    }
                });
            }
        });
    }

    fn side_item(&mut self, ui: &mut egui::Ui, page: Page, icon: egui_material_icons::MaterialIcon, label: &str) {
        let th = self.theme;
        let sel = self.page == page;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), egui::Sense::click());
        let t = ui.ctx().animate_bool_with_time(ui.scope_id().with(("side", page as u8)), sel, 0.2);
        let p = ui.painter();
        if t > 0.0 {
            p.add(egui::Shape::convex_polygon(widgets::chamfer(rect, 7.0), th.primary.gamma_multiply(t), Stroke::NONE));
        } else if resp.hovered() {
            p.add(egui::Shape::convex_polygon(widgets::chamfer(rect, 7.0), th.surface_high, Stroke::NONE));
        }
        let fg = if sel { th.on_primary } else if resp.hovered() { th.text } else { th.text2 };
        let ic = if sel { icon.filled() } else { icon.outlined() };
        p.text(egui::pos2(rect.left() + 24.0, rect.center().y), egui::Align2::CENTER_CENTER, ic.codepoint, egui::FontId::new(20.0, ic.font_family()), fg);
        p.text(egui::pos2(rect.left() + 46.0, rect.center().y), egui::Align2::LEFT_CENTER, label, egui::FontId::new(14.5, medium()), fg);
        widgets::a11y(ui, &th, &resp, egui::Role::Tab, label, Some(sel), 0.0);
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            self.page = page;
        }
        ui.add_space(2.0);
    }

    /// Toasts stack in one column above the dock and the system bars, as wide as the screen allows
    /// (up to 440 pt) with wrapped text. They fade in and out; tap one to dismiss it. Errors stay longer.
    fn toasts(&mut self, ctx: &egui::Context) {
        let life = |error: bool| if error { 7.0 } else { 3.5 };
        self.toasts.retain(|t| t.at.elapsed().as_secs_f32() < life(t.error));
        if self.toasts.is_empty() {
            return;
        }
        let th = self.theme;
        let screen = ctx.content_rect();
        // content_rect leaves out the system bars; above the keyboard while it is up.
        let dock = if form(ctx) == Form::Desktop && !(self.page == Page::Tools && tools_page::editing(self).is_some()) { 0.0 } else if self.safe.keyboard >= 1.0 { self.safe.keyboard } else { 84.0 };
        let lift = 16.0 + dock;
        let width = (screen.width() - 32.0).min(440.0);
        let mut dismiss = None;
        egui::Area::new(egui::Id::unique("toasts")).anchor(egui::Align2::CENTER_BOTTOM, Vec2::new(0.0, -lift)).order(egui::Order::Tooltip).show(ctx, |ui| {
            ui.set_width(width);
            ui.spacing_mut().item_spacing.y = 8.0;
            // Newest at the bottom, nearest the thumb.
            for (i, t) in self.toasts.iter().enumerate() {
                let age = t.at.elapsed().as_secs_f32();
                let alpha = ease(age, 0.0, 0.18) * (1.0 - ease(age, life(t.error) - 0.35, life(t.error)));
                let accent = if t.error { th.error } else { th.success };
                let icon = if t.error { ICON_ERROR } else { ICON_CHECK_CIRCLE };
                let r = egui::Frame::new()
                    .fill(th.surface_high.gamma_multiply(alpha))
                    .stroke(egui::Stroke::new(1.0, th.outline.gamma_multiply(alpha)))
                    .shadow(if alpha > 0.9 { th.shadow() } else { egui::epaint::Shadow::NONE })
                    .inner_margin(Margin { left: 16, right: 14, top: 12, bottom: 12 })
                    .show(ui, |ui| {
                        ui.set_width(width - 30.0);
                        ui.horizontal_top(|ui| {
                            ui.label(icon.filled().rich_text().size(18.0).color(accent.gamma_multiply(alpha)));
                            ui.add(egui::Label::new(egui::RichText::new(&t.text).size(TYPE_BODY).color(th.text.gamma_multiply(alpha))).wrap());
                        });
                    });
                // Accent edge on the left, the app's boxy language.
                let edge = egui::Rect::from_min_size(r.response.rect.min, Vec2::new(3.0, r.response.rect.height()));
                ui.painter().rect_filled(edge, 0, accent.gamma_multiply(alpha));
                if ui.interact(r.response.rect, ui.scope_id().with(("toast", i)), egui::Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                    dismiss = Some(i);
                }
            }
        });
        if let Some(i) = dismiss {
            self.toasts.remove(i);
        }
        ctx.request_repaint_after(Duration::from_millis(33));
    }

    fn clipboard_watch(&mut self, ctx: &egui::Context) {
        // Android 12+ shows a "pasted from your clipboard" notice on every read, so phones only
        // read the clipboard when Paste is tapped.
        if cfg!(any(target_os = "android", target_os = "ios")) || !self.cfg.clipboard_detect || self.page != Page::Home || self.last_clip_check.elapsed() < Duration::from_secs(2) {
            return;
        }
        self.last_clip_check = Instant::now();
        if !ctx.input(|i| i.focused) {
            return;
        }
        if let Some(t) = widgets::clipboard_get() {
            self.home.offer_clipboard(&t);
        }
    }
}

impl App {
    /// `DONAT_SCREENSHOT=out.png[,page[,input]]`: open `page`, optionally search/analyze
    /// `input`, save a screenshot once things settle, then exit (used for UI checks).
    fn debug_screenshot(&mut self, ctx: &egui::Context) {
        let Ok(spec) = std::env::var("DONAT_SCREENSHOT") else {
            return;
        };
        let mut parts = spec.splitn(3, ',');
        let out = parts.next().unwrap_or("donat.png").to_string();
        let page = parts.next().unwrap_or("home");
        let input = parts.next().map(str::to_string);
        self.frames += 1;
        if self.frames == 1 {
            self.page = match page {
                "profiles" => Page::Profiles,
                "gallery" => Page::Gallery,
                p if p.starts_with("tools") => Page::Tools,
                "history" => Page::History,
                "downloads" => Page::Downloads,
                "settings" => Page::Settings,
                "updates" => Page::Updates,
                _ => Page::Home,
            };
            if let Some(key) = page.strip_prefix("tools:") {
                tools_page::open_by_key(self, key);
            }
            if let Some(i) = input {
                match self.page {
                    Page::Tools if page == "tools:frames" => frames_tool::debug_load(self, ctx, &i),
                    Page::Tools => image_tools::debug_load(self, ctx, &i),
                    Page::Gallery => match i.strip_prefix("view:") {
                        Some(p) => {
                            let (v, k) = gallery::siblings(std::path::Path::new(p));
                            self.lightbox.open(v, k, None);
                        }
                        None => self.gallery.debug(&i),
                    },
                    Page::Downloads => {
                        // Queue the link's default picks so the page has live jobs to show.
                        let (cfg, c) = (self.cfg.clone(), ctx.clone());
                        let info = crate::scrapers::scrape(&i, "auto");
                        match info {
                            Ok(info) => {
                                let items: Vec<_> = crate::mcp::default_pick(&info, false).into_iter().filter_map(|k| info.downloads.get(k).cloned()).collect();
                                self.jobs.enqueue(&c, &info, items, &cfg, false);
                            }
                            Err(e) => self.toast(format!("{e:#}"), true),
                        }
                    }
                    Page::Profiles => {
                        let (p, u) = i.split_once(':').unwrap_or(("tiktok", &i));
                        self.feed.platform = crate::platform::Platform::from_id(p).unwrap_or(crate::platform::Platform::TikTok);
                        self.feed.input = u.to_string();
                        self.feed.want_more = false;
                        feed::search(self, ctx);
                    }
                    _ => match i.strip_prefix("demo:") {
                        // demo:<url>,<url>… shows a photo post made of those images (viewer tests).
                        Some(list) => home::debug_photos(self, list.split(',').map(str::to_string).collect()),
                        None if i.starts_with("all:") => home::debug_download_all(self, ctx, &i[4..]),
                        None => {
                            self.home.input = i;
                            home::analyze(self, ctx);
                        }
                    },
                }
            }
        }
        if self.frames == 1 {
            if let Some((w, h)) = std::env::var("DONAT_SCREENSHOT_SIZE").ok().and_then(|v| v.split_once('x').and_then(|(a, b)| Some((a.parse::<f32>().ok()?, b.parse::<f32>().ok()?)))) {
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(w, h)));
            }
            self.shot_at = Some(Instant::now());
        }
        let wait: f32 = std::env::var("DONAT_SCREENSHOT_SECS").ok().and_then(|v| v.parse().ok()).unwrap_or(2.0);
        if self.shot_at.is_some_and(|t| t.elapsed().as_secs_f32() >= wait) {
            self.shot_at = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::ScreenshotCallback::new(move |img| {
                let [w, h] = img.resolution();
                let buf: Vec<u8> = img.pixels().iter().flat_map(|c| c.to_srgba_unmultiplied()).collect();
                if let Some(im) = image::RgbaImage::from_raw(w as u32, h as u32, buf) {
                    let _ = im.save(&out);
                }
                std::process::exit(0);
            })));
        }
        ctx.request_repaint_after(Duration::from_millis(100));
    }
}

impl eframe::App for App {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.safe.apply(ctx, raw);
        self.wheel.smooth(ctx, raw);
        // Screenshot harness: the real mouse may sit over the test window; keep its clicks and
        // scrolls out so every capture shows only what the app draws by itself.
        if std::env::var_os("DONAT_SCREENSHOT").is_some() {
            raw.events.retain(|e| !matches!(e, egui::Event::PointerMoved(_) | egui::Event::PointerButton { .. } | egui::Event::MouseWheel { .. } | egui::Event::Touch { .. } | egui::Event::PointerGone));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        // egui's root Ui spans the whole window; content_rect() leaves out the status bar, cutout,
        // navigation bar and keyboard (phones), so the app lives inside it. The strip behind the
        // system bars shows the clear colour, which is the theme background.
        let safe = ui.ctx().content_rect();
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(safe).layout(*ui.layout()));
        self.draw(&mut ui);
    }
}

/// Spreads each mouse-wheel notch over about a quarter second. A notch is a 40-point jump,
/// which reads as a stutter; trackpads and touch already send fine steps and pass untouched.
#[derive(Default)]
struct WheelGlide {
    pending: egui::Vec2,
    template: Option<egui::Event>,
    last: Option<f64>,
}

impl WheelGlide {
    fn smooth(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let now = raw.time.unwrap_or(0.0);
        let dt = self.last.map_or(1.0 / 60.0, |t| (now - t) as f32).clamp(0.0, 0.1);
        self.last = Some(now);
        raw.events.retain(|e| match e {
            egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta, .. } => {
                self.pending += *delta * 40.0; // egui's line_scroll_speed on desktop
                self.template = Some(e.clone());
                false
            }
            _ => true,
        });
        if self.pending.length() < 0.5 {
            self.pending = egui::Vec2::ZERO;
            return;
        }
        let step = self.pending * (1.0 - (-dt / 0.07).exp());
        self.pending -= step;
        if let Some(egui::Event::MouseWheel { modifiers, source, .. }) = self.template.clone() {
            raw.events.push(egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: step, phase: egui::TouchPhase::Move, modifiers, source });
        }
        ctx.request_repaint();
    }
}

impl App {
    fn draw(&mut self, ui: &mut egui::Ui) {
        let ctx = ui.ctx().clone();
        if self.applied != (self.cfg.dark, self.cfg.palette.clone()) {
            self.applied = (self.cfg.dark, self.cfg.palette.clone());
            self.theme = Theme::from_cfg(&self.cfg);
            self.theme.apply(&ctx);
        }
        self.thumbs.pump(&ctx);
        if self.jobs.pump(&mut self.toasts) {
            self.gallery.refresh();
        }
        home::poll(self, &ctx);
        settings::poll(self);
        if self.update.poll() && self.page != Page::Updates {
            self.toast("A new Donat version is available: open Updates.", false);
        }
        self.clipboard_watch(&ctx);
        let th = self.theme;

        let form = form(&ctx);
        if ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::BrowserBack)) {
            self.back();
        }
        // While the keyboard is up, keep the field being typed in just above it (applied inside
        // the page's ScrollArea: egui ignores scroll requests made before it).
        let mut follow_to = None;
        if self.safe.follow > 0 && self.safe.kb_target >= 1.0 {
            self.safe.follow -= 1;
            if let Some(r) = ctx.memory(|m| m.focused()).and_then(|id| ctx.read_response(id)) {
                let room = ctx.content_rect().bottom() - self.safe.kb_target - 12.0;
                if r.rect.bottom() > room || r.rect.top() < ctx.content_rect().top() {
                    follow_to = Some(r.rect.with_max_y(r.rect.bottom() + self.safe.kb_target + 12.0));
                }
            }
        }
        if CUSTOM_TITLEBAR {
            egui::Panel::top("titlebar").exact_size(TITLEBAR_H).resizable(false).show_separator_line(false).frame(egui::Frame::new().fill(th.bg)).show(ui, |ui| self.titlebar(ui));
        }
        // An image open in an editor tool takes the whole window: no sidebar, dock or page header.
        let editing = (self.page == Page::Tools).then(|| tools_page::editing(self)).flatten();
        let picking = self.page == Page::Gallery && self.gallery.select;
        if form == Form::Desktop && editing.is_none() {
            egui::Panel::left("side").exact_size(232.0).resizable(false).frame(egui::Frame::new().fill(th.bg).inner_margin(Margin::symmetric(16, 0))).show(ui, |ui| self.sidebar(ui));
        }
        if picking {
            egui::Panel::bottom("picking").frame(egui::Frame::new().fill(th.surface).stroke(Stroke::new(1.0, th.outline)).inner_margin(Margin::symmetric(16, 10))).show_separator_line(false).show(ui, |ui| gallery::select_bar(self, ui));
        } else if frames_tool::has_bar(self) {
            egui::Panel::bottom("stills").frame(egui::Frame::new().fill(th.surface).stroke(Stroke::new(1.0, th.outline)).inner_margin(Margin::symmetric(16, 10))).show_separator_line(false).show(ui, |ui| frames_tool::bar(self, ui));
        } else if form != Form::Desktop && editing.is_none() && self.safe.keyboard < 1.0 {
        // The dock hides while the keyboard is up, like other phone apps.
        egui::Panel::bottom("nav").frame(egui::Frame::new().fill(th.bg).inner_margin(Margin { left: 16, right: 16, top: 6, bottom: 14 })).show_separator_line(false).show(ui, |ui| {
            let w = ui.available_width().min(520.0);
            ui.horizontal(|ui| {
                ui.add_space(((ui.available_width() - w) / 2.0).max(0.0));
                egui::Frame::new().fill(th.surface).stroke(Stroke::new(1.0, th.outline)).shadow(th.shadow()).inner_margin(Margin::same(4)).show(ui, |ui| {
                    ui.set_width(w - 10.0);
                    self.bottom_nav(ui);
                });
            });
        });
        }

        egui::CentralPanel::default().frame(egui::Frame::new().fill(th.bg)).show(ui, |ui| {
            if let Some(kind) = editing {
                image_tools::editor(self, ui, kind);
                return;
            }
            if form == Form::Desktop {
                // Single hairline between sidebar and content.
                let r = ui.max_rect();
                ui.painter().vline(r.left() + 0.5, r.y_range(), Stroke::new(1.0, th.outline));
            }
            let page = self.page;
            if self.entered.0 != page {
                self.entered = (page, Instant::now());
            }
            let enter = (self.entered.1.elapsed().as_secs_f32() / 0.45).min(1.0);
            let enter = 1.0 - (1.0 - enter).powi(3);
            if enter < 1.0 {
                ctx.request_repaint();
            }
            let scroll = egui::ScrollArea::vertical().id_salt(("page", page as u8)).auto_shrink([false, false]).show(ui, |ui| {
                if let Some(r) = follow_to {
                    ui.scroll_to_rect_animation(r, None, egui::style::ScrollAnimation::none());
                }
                let w = ui.available_width();
                let wide_page = matches!(page, Page::Profiles | Page::Gallery | Page::Tools);
                let col = w.min(match form {
                    Form::Desktop if wide_page => 1120.0,
                    Form::Desktop => 880.0,
                    Form::Tablet => 760.0,
                    Form::Phone => 640.0,
                });
                let pad = match form {
                    Form::Desktop => 48,
                    Form::Tablet => 32,
                    Form::Phone => 16,
                };
                ui.horizontal(|ui| {
                    ui.add_space(((w - col) / 2.0).max(0.0));
                    ui.vertical(|ui| {
                        ui.set_width(col);
                        ui.add_space(12.0);
                        egui::Frame::new().inner_margin(Margin::symmetric(pad, 0)).show(ui, |ui| {
                            ui.multiply_opacity(enter);
                            ui.add_space((1.0 - enter) * 18.0);
                            self.header(ui);
                            match page {
                                Page::Home => home::show(self, ui),
                                Page::Profiles => feed::show(self, ui),
                                Page::Gallery => gallery::show(self, ui),
                                Page::History => library::history(self, ui),
                                Page::Downloads => downloads::show(self, ui),
                                Page::Tools => tools_page::show(self, ui),
                                Page::Settings => settings::show(self, ui),
                                Page::Updates => update::show(self, ui),
                            }
                            ui.add_space(24.0);
                            // Room to scroll a low field above the keyboard.
                            ui.add_space(self.safe.keyboard);
                        });
                    });
                });
            });
            if page == Page::Profiles {
                let near_end = scroll.state.clamped_offset().y + scroll.inner_rect.height() >= scroll.content_size.y - 600.0;
                if near_end {
                    self.feed.want_more = true;
                }
            }
        });
        feed::modal(self, &ctx);
        if CUSTOM_TITLEBAR {
            self.resize_edges(&ctx);
        }
        setup::poll(self);
        #[cfg(target_os = "android")]
        if let Some(link) = crate::android::take_view() {
            self.splash = None;
            let locked = library::locked(self, Page::Gallery);
            self.lightbox.open_link(&ctx, link, locked);
        }
        lightbox::show(self, &ctx);
        gallery::dialogs(self, &ctx);
        frames_tool::poll(self);
        frames_tool::viewer(self, &ctx);
        setup::show(self, &ctx);
        picker::show(self, &ctx);
        self.splash(&ctx);
        // Android: what egui copies (text selections, Copy buttons) goes to the system clipboard.
        #[cfg(target_os = "android")]
        for c in ctx.output(|o| o.commands.clone()) {
            if let egui::OutputCommand::CopyText(t) = c {
                crate::android::clipboard_set(&t);
            }
        }
        self.debug_screenshot(&ctx);
        self.toasts(&ctx);
    }
}

const LOGO_PNG: &[u8] = include_bytes!("../../assets/brand/avatar-128.png");
const ICON_PNG: &[u8] = include_bytes!("../../assets/brand/icon-256.png");
const SPLASH_JPG: &[u8] = include_bytes!("../../assets/brand/logo.jpg");

fn load_png(ctx: &egui::Context, name: &str, png: &[u8]) -> egui::TextureHandle {
    let img = image::load_from_memory(png).expect("bundled image").to_rgba8();
    let c = egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw());
    ctx.load_texture(name, c, egui::TextureOptions::LINEAR)
}

fn load_logo(ctx: &egui::Context) -> egui::TextureHandle {
    load_png(ctx, "donat-logo", LOGO_PNG)
}

/// 0 → 1 as `t` goes from `a` to `b`, eased out.
fn ease(t: f32, a: f32, b: f32) -> f32 {
    let x = ((t - a) / (b - a)).clamp(0.0, 1.0);
    1.0 - (1.0 - x).powi(3)
}

/// Windows and Linux draw Donat's own title bar; macOS keeps its native traffic lights.
const TITLEBAR_H: f32 = 36.0;
const CUSTOM_TITLEBAR: bool = cfg!(any(target_os = "windows", target_os = "linux"));

pub fn native_options() -> eframe::NativeOptions {
    eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Donat")
            .with_app_id("donat")
            .with_inner_size([1120.0, 720.0]) // fits a 1366×768 laptop with its taskbar
            .with_min_inner_size([360.0, 560.0])
            .with_decorations(!CUSTOM_TITLEBAR)
            .with_icon(std::sync::Arc::new(eframe::icon_data::from_png_bytes(ICON_PNG).expect("bundled icon"))),
        // Every launch opens at the same size in the middle of the screen, ignoring last session's window.
        centered: true,
        persist_window: false,
        ..Default::default()
    }
}

/// One Donat window at a time: the first copy listens on this local port; a second launch asks it to
/// come to the front and exits. If something else owns the port, Donat just runs normally.
const INSTANCE_PORT: u16 = 47_391;

/// Ok(None): another Donat is open and was brought forward. Ok(Some): this is the only copy.
fn single_instance() -> Option<Option<std::net::TcpListener>> {
    use std::io::{Read, Write};
    if std::env::var("DONAT_SCREENSHOT").is_ok() {
        return Some(None); // the screenshot harness may run next to a real window
    }
    // After an update the old copy is still quitting: give it a few seconds to free the port.
    let tries = if std::env::var("DONAT_RESTART").is_ok() { 50 } else { 1 };
    let mut bound = std::net::TcpListener::bind(("127.0.0.1", INSTANCE_PORT));
    for _ in 1..tries {
        if bound.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
        bound = std::net::TcpListener::bind(("127.0.0.1", INSTANCE_PORT));
    }
    match bound {
        Ok(l) => Some(Some(l)),
        Err(_) => {
            let addr = std::net::SocketAddr::from(([127, 0, 0, 1], INSTANCE_PORT));
            let mut reply = [0u8; 5];
            let answered = std::net::TcpStream::connect_timeout(&addr, Duration::from_millis(500)).is_ok_and(|mut s| {
                let _ = s.set_read_timeout(Some(Duration::from_millis(800)));
                s.write_all(b"donat:show").is_ok() && s.read_exact(&mut reply).is_ok() && &reply == b"donat"
            });
            if answered { None } else { Some(None) }
        }
    }
}

pub fn run() -> eframe::Result {
    let Some(listener) = single_instance() else {
        return Ok(());
    };
    update::cleanup_old();
    eframe::run_native(
        "Donat",
        native_options(),
        Box::new(move |cc| {
            if let Some(l) = listener {
                let ctx = cc.egui_ctx.clone();
                std::thread::spawn(move || {
                    use std::io::{Read, Write};
                    for mut s in l.incoming().flatten() {
                        let mut buf = [0u8; 10];
                        let _ = s.set_read_timeout(Some(Duration::from_millis(500)));
                        if s.read_exact(&mut buf).is_ok() && &buf == b"donat:show" {
                            let _ = s.write_all(b"donat");
                            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                            ctx.request_repaint();
                        }
                    }
                });
            }
            Ok(Box::new(App::new(cc)))
        }),
    )
}

#[cfg(all(target_os = "android", feature = "android"))]
#[unsafe(no_mangle)]
fn android_main(app: winit::platform::android::activity::AndroidApp) {
    // Android has no usable $HOME or /tmp for apps: point Donat's data, temp files and fallback
    // download folder at the app's own storage before anything reads them.
    crate::android::init(&app);
    let internal = app.internal_data_path();
    let external = app.external_data_path();
    // SAFETY: runs first, before Donat starts any thread that reads the environment.
    unsafe {
        if let Some(d) = &internal {
            if std::env::var_os("DONAT_HOME").is_none() {
                std::env::set_var("DONAT_HOME", d.join("donat"));
            }
            let tmp = d.join("tmp");
            let _ = std::fs::create_dir_all(&tmp);
            std::env::set_var("TMPDIR", tmp);
        }
        if let Some(e) = external.or(internal) {
            std::env::set_var("DONAT_ANDROID_FILES", e);
        }
        // The APK carries ffmpeg as libffmpeg.so (see android/build-ffmpeg.sh).
        if let Some(f) = crate::android::native_lib_dir().map(|d| std::path::Path::new(&d).join("libffmpeg.so")).filter(|f| f.exists()) {
            if std::env::var_os("DONAT_FFMPEG").is_none() {
                std::env::set_var("DONAT_FFMPEG", f);
            }
        }
    }
    let mut opts = native_options();
    opts.android_app = Some(app);
    let _ = eframe::run_native("Donat", opts, Box::new(|cc| Ok(Box::new(App::new(cc)))));
}
