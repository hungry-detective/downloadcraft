//! Colours and themes: the palettes, the accent colour, and applying a theme to a window.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

// ---------- theme ----------
/// Unified geometry: every card, modal, field, and button across ALL
/// windows (main, Add-download dialog, progress) uses this radius.
/// Corner radius of panels and controls: the active look's.
pub fn radius() -> f32 {
    pl().radius
}

/// Unified title bar height (`main_window_titlebar.html` `.title-bar`).
pub const TB_H: f32 = 46.0;

/// Every hand-painted surface reads its colours from the ACTIVE palette
/// (`pl()`) instead of a hard-coded constant, so a theme switch repaints the
/// whole app — not just the stock egui widgets.
///
/// `DARK_PAL` holds the exact values the concept designs specify, so the dark
/// theme (and "system" while Windows is dark) still matches the concept HTML;
/// `LIGHT_PAL` is the same layout in a light key: same accents and geometry,
/// inverted surfaces/text.
#[derive(Clone, Copy)]
pub struct Palette {
    /// Panel background behind the workspace.
    pub bg: egui::Color32,
    /// Cards, menus, fields, buttons.
    pub surface: egui::Color32,
    /// Raised/hovered surface.
    pub surface_lt: egui::Color32,
    /// Menu bar / window header strip.
    pub header_bg: egui::Color32,
    /// List body background.
    pub central_bg: egui::Color32,
    /// 1px card border.
    pub card_bd: egui::Color32,
    pub primary: egui::Color32,
    pub secondary: egui::Color32,
    /// Body text.
    pub txt: egui::Color32,
    /// Secondary text.
    pub dim: egui::Color32,
    pub success: egui::Color32,
    pub warning: egui::Color32,
    pub error: egui::Color32,
    /// Selected row / selection wash + its border.
    pub sel_bg: egui::Color32,
    pub sel_bd: egui::Color32,
    /// Translucent wash on hovered rows, check rows, buttons.
    pub hover_bg: egui::Color32,
    /// Modal (dialog) card fill + border.
    pub modal_bg: egui::Color32,
    pub modal_bd: egui::Color32,
    /// Backdrop behind an open dialog: heavy over a dark app, light enough
    /// that a light app doesn't turn grey.
    pub scrim: egui::Color32,
    /// Status-bar progress track: hairline + empty fill + pending segment.
    pub bar_bd: egui::Color32,
    pub track: egui::Color32,
    /// Warm "notice" text (grabber diagnostics).
    pub notice: egui::Color32,
    // ---- concept tokens (see `crate::dm`) used by the restyled dialogs.
    // The dark values are the concepts' own hex values (in brackets).
    /// Card fill (`#0f0f22`).
    pub dm_card: egui::Color32,
    /// Card border *and* field fill (`#1e293b`).
    pub dm_line: egui::Color32,
    /// Field box border (`#334155`).
    pub dm_box_bd: egui::Color32,
    /// Primary text (`#e2e8f0`).
    pub dm_txt: egui::Color32,
    /// Secondary text (`#94a3b8`).
    pub dm_dim: egui::Color32,
    /// Row hover (`#1c2436`).
    pub dm_hover: egui::Color32,
    /// Raised wash: icon-button hover, header buttons (`#27334a`).
    pub dm_hover2: egui::Color32,
    /// Page/segmented trough, progress rules (`#0a0a14`).
    pub dm_trough: egui::Color32,
    /// Muted label grey — info rows, part indices (`#64748b`).
    pub dm_lbl: egui::Color32,
    /// Table column headers (`#475569`).
    pub dm_head: egui::Color32,
    /// Warning / failed text (`#ff9678`).
    pub dm_warn: egui::Color32,
    // ---- grayscale tokens of the "Download complete" concept ----
    pub cg_bg: egui::Color32,
    pub cg_bd: egui::Color32,
    pub cg_txt: egui::Color32,
    pub cg_dim: egui::Color32,
    pub cg_ctl: egui::Color32,
    pub cg_box_bg: egui::Color32,
    pub cg_box_bd: egui::Color32,
    pub cg_btn_bd: egui::Color32,
    pub cg_box_txt: egui::Color32,
    pub cg_hover: egui::Color32,
    /// The accent the dialogs' buttons and progress fills use, and the
    /// second colour of their gradient (the same colour: a flat accent).
    pub acc: egui::Color32,
    pub acc2: egui::Color32,
    /// Corner radius of panels and controls.
    pub radius: f32,
    /// The list's Finished and Failed status dots.
    pub done: egui::Color32,
    pub fail: egui::Color32,
}

// The dm_* colours (Download File Info, progress and complete windows) are
// the main window's own, so every window of a theme reads as one.
pub const DARK_PAL: Palette = Palette {
    bg: egui::Color32::from_rgb(18, 19, 26),
    surface: egui::Color32::from_rgb(26, 27, 36),
    surface_lt: egui::Color32::from_rgb(36, 37, 50),
    header_bg: egui::Color32::from_rgb(13, 14, 20),
    // A step brighter than `bg`, as light mode's white cards are on its
    // grey: the sidebar and the list read as panels on the window.
    central_bg: egui::Color32::from_rgb(25, 26, 35),
    card_bd: egui::Color32::from_rgb(46, 48, 64),
    primary: egui::Color32::from_rgb(0x3B, 0x82, 0xF6),
    secondary: egui::Color32::from_rgb(0x60, 0xA5, 0xFA),
    txt: egui::Color32::from_rgb(238, 238, 246),
    // Secondary text at 7:1 on the panels (was 140,142,160 — about 5:1).
    dim: egui::Color32::from_rgb(168, 171, 190),
    success: egui::Color32::from_rgb(76, 217, 100),
    warning: egui::Color32::from_rgb(255, 159, 10),
    error: egui::Color32::from_rgb(255, 69, 58),
    sel_bg: egui::Color32::from_rgba_premultiplied(9, 19, 37, 38),
    sel_bd: egui::Color32::from_rgb(0x3B, 0x82, 0xF6),
    hover_bg: egui::Color32::from_rgba_premultiplied(15, 16, 19, 26),
    modal_bg: egui::Color32::from_rgb(20, 21, 29),
    modal_bd: egui::Color32::from_rgb(45, 47, 65),
    scrim: egui::Color32::from_rgba_premultiplied(0, 0, 0, 160),
    bar_bd: egui::Color32::from_rgba_premultiplied(20, 20, 21, 25),
    track: egui::Color32::from_rgb(0x3A, 0x3B, 0x44),
    notice: egui::Color32::from_rgb(255, 150, 120),
    dm_card: egui::Color32::from_rgb(25, 26, 35),
    dm_line: egui::Color32::from_rgb(35, 36, 48),
    dm_box_bd: egui::Color32::from_rgb(52, 54, 70),
    dm_txt: egui::Color32::from_rgb(238, 238, 246),
    dm_dim: egui::Color32::from_rgb(168, 171, 190),
    dm_hover: egui::Color32::from_rgb(36, 37, 50),
    dm_hover2: egui::Color32::from_rgb(46, 48, 64),
    dm_trough: egui::Color32::from_rgb(18, 19, 26),
    dm_lbl: egui::Color32::from_rgb(130, 134, 155),
    dm_head: egui::Color32::from_rgb(100, 104, 125),
    dm_warn: egui::Color32::from_rgb(0xff, 0x96, 0x78),
    // The "Download complete" dialog in the app's own blue-tinted dark
    // (it used neutral greys that did not match the windows around it).
    cg_bg: egui::Color32::from_rgb(18, 19, 26),
    cg_bd: egui::Color32::from_rgb(35, 36, 48),
    cg_txt: egui::Color32::from_rgb(0xe0, 0xe0, 0xf0),
    cg_dim: egui::Color32::from_rgb(0x99, 0x99, 0x99),
    cg_ctl: egui::Color32::from_rgb(0x88, 0x88, 0x88),
    cg_box_bg: egui::Color32::from_rgb(25, 26, 35),
    cg_box_bd: egui::Color32::from_rgb(46, 48, 64),
    cg_btn_bd: egui::Color32::from_rgb(58, 60, 78),
    cg_box_txt: egui::Color32::from_rgb(0xcc, 0xcc, 0xcc),
    cg_hover: egui::Color32::from_rgb(36, 37, 50),
    acc: egui::Color32::from_rgb(0x3b, 0x82, 0xf6),
    acc2: egui::Color32::from_rgb(0x25, 0x63, 0xEB),
    radius: 10.0,
    done: egui::Color32::from_rgb(0x34, 0xd3, 0x99),
    fail: egui::Color32::from_rgb(0xf8, 0x71, 0x71),
};

pub const LIGHT_PAL: Palette = Palette {
    bg: egui::Color32::from_rgb(0xEE, 0xF0, 0xF6),
    surface: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
    surface_lt: egui::Color32::from_rgb(0xE6, 0xE9, 0xF2),
    header_bg: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
    central_bg: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
    card_bd: egui::Color32::from_rgb(0xC8, 0xCD, 0xDC),
    primary: egui::Color32::from_rgb(0x25, 0x63, 0xEB),
    secondary: egui::Color32::from_rgb(0x1D, 0x4E, 0xD8),
    txt: egui::Color32::from_rgb(0x20, 0x24, 0x33),
    // Secondary text at 7:1 on white (was 5F6778, about 5.6:1).
    dim: egui::Color32::from_rgb(0x4A, 0x51, 0x60),
    success: egui::Color32::from_rgb(0x1A, 0xA9, 0x4B),
    warning: egui::Color32::from_rgb(0xB4, 0x6A, 0x05),
    error: egui::Color32::from_rgb(0xD9, 0x2B, 0x1E),
    sel_bg: egui::Color32::from_rgba_premultiplied(5, 14, 33, 36),
    sel_bd: egui::Color32::from_rgb(0x25, 0x63, 0xEB),
    hover_bg: egui::Color32::from_rgba_premultiplied(1, 2, 3, 18),
    modal_bg: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
    modal_bd: egui::Color32::from_rgb(0xD5, 0xD9, 0xE6),
    scrim: egui::Color32::from_rgba_premultiplied(0, 0, 0, 90),
    bar_bd: egui::Color32::from_rgba_premultiplied(2, 3, 5, 30),
    track: egui::Color32::from_rgb(0xDD, 0xE1, 0xEC),
    notice: egui::Color32::from_rgb(0xB0, 0x4A, 0x08),
    dm_card: egui::Color32::from_rgb(255, 255, 255),
    dm_line: egui::Color32::from_rgb(233, 236, 243),
    dm_box_bd: egui::Color32::from_rgb(200, 205, 220),
    dm_txt: egui::Color32::from_rgb(32, 36, 51),
    dm_dim: egui::Color32::from_rgb(74, 81, 96),
    dm_hover: egui::Color32::from_rgb(238, 240, 246),
    dm_hover2: egui::Color32::from_rgb(230, 233, 242),
    dm_trough: egui::Color32::from_rgb(238, 240, 246),
    dm_lbl: egui::Color32::from_rgb(90, 97, 112),
    dm_head: egui::Color32::from_rgb(122, 128, 144),
    dm_warn: egui::Color32::from_rgb(0xC0, 0x39, 0x0B),
    cg_bg: egui::Color32::from_rgb(0xFF, 0xFF, 0xFF),
    cg_bd: egui::Color32::from_rgb(0xD2, 0xD6, 0xDF),
    cg_txt: egui::Color32::from_rgb(0x20, 0x24, 0x33),
    cg_dim: egui::Color32::from_rgb(0x6B, 0x72, 0x80),
    cg_ctl: egui::Color32::from_rgb(0x8A, 0x90, 0x9E),
    cg_box_bg: egui::Color32::from_rgb(0xF5, 0xF6, 0xFA),
    cg_box_bd: egui::Color32::from_rgb(0xCF, 0xD4, 0xDE),
    cg_btn_bd: egui::Color32::from_rgb(0xC3, 0xC8, 0xD4),
    cg_box_txt: egui::Color32::from_rgb(0x2E, 0x33, 0x40),
    cg_hover: egui::Color32::from_rgb(0xE9, 0xEC, 0xF3),
    acc: egui::Color32::from_rgb(0x25, 0x63, 0xEB),
    acc2: egui::Color32::from_rgb(0x3B, 0x82, 0xF6),
    radius: 10.0,
    done: egui::Color32::from_rgb(0x34, 0xd3, 0x99),
    fail: egui::Color32::from_rgb(0xf8, 0x71, 0x71),
};

thread_local! {
    /// Palette of the thread doing the painting. Defaults to `DARK_PAL`, so a
    /// window that never calls `apply_theme` keeps the concept colours.
    static PAL: std::cell::Cell<Palette> = const { std::cell::Cell::new(DARK_PAL) };
}

pub fn set_palette(p: Palette) {
    PAL.with(|c| c.set(p));
}

/// Active palette. Cheap: `Color32` is a plain POD and the cell read is
/// thread-local, so calling this per painted primitive costs nothing.
#[inline]
pub fn pl() -> Palette {
    PAL.with(|c| c.get())
}

/// Linear blend between two colours (`t` = 0 keeps `a`, 1 gives `b`). The
/// restyled dialogs use it for the card's softer hairlines and raised fills.
pub(crate) fn mix(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    egui::Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Translucent wash of `c` (tinted fills, hovers, chips).
pub(crate) fn wash(c: egui::Color32, a: u8) -> egui::Color32 {
    egui::Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

pub(crate) fn visuals_dark(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::dark();
    v.window_fill = p.surface;
    v.panel_fill = p.bg;
    // Table cells paint faint_bg: keep the list on app background.
    v.faint_bg_color = p.bg;
    v.extreme_bg_color = p.bg;
    v.override_text_color = Some(p.txt);
    v.weak_text_color = Some(p.dim);
    // Hide idle table resize lines + plain separators for a minimal look
    // (hover/drag lines still show while resizing).
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.bg);
    // Selected text must read clearly as selected.
    v.selection.bg_fill = p.primary.gamma_multiply(0.45);
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.sel_bd);
    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.hovered.bg_fill = p.surface_lt;
    v.widgets.active.bg_fill = p.track;
    v.widgets.noninteractive.bg_fill = p.surface;
    v
}

pub(crate) fn visuals_light(p: &Palette) -> egui::Visuals {
    let mut v = egui::Visuals::light();
    v.window_fill = p.surface;
    v.panel_fill = p.bg;
    v.faint_bg_color = p.bg;
    v.extreme_bg_color = p.surface;
    v.override_text_color = Some(p.txt);
    v.weak_text_color = Some(p.dim);
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, p.bg);
    v.window_stroke = egui::Stroke::new(1.0_f32, p.card_bd);
    // Selected text must read clearly as selected.
    v.selection.bg_fill = p.primary.gamma_multiply(0.45);
    v.selection.stroke = egui::Stroke::new(1.0_f32, p.sel_bd);
    // On a white panel an unfilled button needs its edge drawn.
    v.widgets.inactive.bg_fill = p.surface;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, p.card_bd);
    v.widgets.hovered.bg_fill = p.surface_lt;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, p.card_bd);
    v.widgets.active.bg_fill = p.track;
    v.widgets.noninteractive.bg_fill = p.surface;
    v
}

/// Does `theme` ("system" | "dark" | "light" | "black") resolve to a dark
/// palette right now? "system" follows the OS and falls back to dark when the
/// platform reports no theme.
pub fn theme_is_dark(ctx: &egui::Context, theme: &str) -> bool {
    // A Base16 scheme is dark or light by itself.
    let (look, _) = crate::skins::split(theme);
    if look.starts_with("user.") {
        if let Some(d) = crate::theme_files::load(look).and_then(|t| t.fixed_dark()) {
            return d;
        }
    }
    match crate::skins::split(theme).1 {
        "light" => false,
        "dark" | "black" => true,
        _ => !matches!(
            ctx.input(|i| i.raw.system_theme),
            Some(egui::Theme::Light)
        ),
    }
}

/// Apply a theme to one context: swap the palette every hand-painted surface
/// reads from, then the stock egui visuals and the shared widget geometry.
/// Every window (main, settings, basket, confirm, progress, complete) calls
/// this once at start-up, so they all agree on the theme.
pub fn apply_theme(ctx: &egui::Context, theme: &str) {
    let dark = theme_is_dark(ctx, theme);
    let (look, mode) = crate::skins::split(theme);
    let mut pal = crate::skins::palette(look, dark);
    // AMOLED: the look's dark side in true black.
    if mode == "black" && !look.starts_with("user.") {
        pal = crate::skins::amoled(pal);
    }
    // Settings → Appearance → Accent colour: the user's own colour in place
    // of the theme's (buttons, bars, selection, highlights).
    if let Some(c) = parse_accent(&accent_pref()) {
        pal = with_accent(pal, c);
    }
    set_palette(pal);
    // Pin egui's own preference: with the default (`System`) an OS theme flip
    // would swap in egui's stock visuals for the other theme, while every
    // hand-painted surface kept OUR palette. Pinned, `set_visuals` below
    // targets the theme we are actually using, and our own check (which
    // carries the OS answer for "system") is the only thing that re-applies.
    ctx.set_theme(if dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    ctx.set_visuals(if mode == "black" && !look.starts_with("user.") {
        let mut v = visuals_dark(&pal);
        v.panel_fill = egui::Color32::BLACK;
        v.window_fill = pal.modal_bg;
        v.extreme_bg_color = egui::Color32::BLACK;
        v.faint_bg_color = egui::Color32::BLACK;
        v
    } else if dark {
        visuals_dark(&pal)
    } else {
        visuals_light(&pal)
    });
    apply_widget_theme(ctx);
}

/// "#RRGGBB" as a colour (None for "" = the theme's own accent).
pub fn parse_accent(s: &str) -> Option<egui::Color32> {
    let h = s.trim().strip_prefix('#')?;
    if h.len() != 6 {
        return None;
    }
    let n = u32::from_str_radix(h, 16).ok()?;
    Some(egui::Color32::from_rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

/// The accent colour saved in ui.json ("" = the theme's), read at most once
/// a second: every window's theme check asks for it.
pub fn accent_pref() -> String {
    thread_local! {
        static SEEN: std::cell::RefCell<Option<(std::time::Instant, String)>> = const { std::cell::RefCell::new(None) };
    }
    if let Some(v) = SEEN.with(|s| s.borrow().as_ref().filter(|(t, _)| t.elapsed().as_secs_f32() < 1.0).map(|x| x.1.clone())) {
        return v;
    }
    let v = crate::model::ui_pref_str("accent", "");
    SEEN.with(|s| *s.borrow_mut() = Some((std::time::Instant::now(), v.clone())));
    v
}

/// A palette with `c` as its accent.
pub(crate) fn with_accent(mut p: Palette, c: egui::Color32) -> Palette {
    p.primary = c;
    p.acc = c;
    p.acc2 = mix(c, egui::Color32::WHITE, 0.18);
    p.sel_bd = c;
    p.sel_bg = wash(c, p.sel_bg.a().max(40));
    p
}

/// Theme key as saved in `ui.json`. For the windows that live in their own
/// process (settings, basket, confirm, progress, complete) — the main app
/// warns them through the shared config file.
/// When this window opened (Unix seconds, fixed on first use, which is the
/// first poll right after start-up). Browser captures and start requests
/// older than this were made while the app was closed.
pub(crate) fn app_opened_at() -> i64 {
    static AT: std::sync::OnceLock<i64> = std::sync::OnceLock::new();
    *AT.get_or_init(|| chrono::Local::now().timestamp())
}

pub fn stored_theme() -> String {
    config_dir()
        .map(|d| d.join("ui.json"))
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .and_then(|v| {
            v.get("theme")
                .and_then(|t| t.as_str())
                .map(|s| s.to_string())
        })
        .unwrap_or_else(|| "dark".to_string())
}

/// Widget-level theme shared by EVERY window: rounded controls, roomy
/// buttons, consistent spacing. Call after each `set_visuals` (theme
/// switches) so visuals + geometry never drift apart again.
pub fn apply_widget_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    for w in [
        &mut style.visuals.widgets.inactive,
        &mut style.visuals.widgets.hovered,
        &mut style.visuals.widgets.active,
        &mut style.visuals.widgets.open,
    ] {
        w.corner_radius = egui::CornerRadius::same(radius() as u8);
    }
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::new(12.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::new(16.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        egui::FontId::new(10.0, egui::FontFamily::Proportional),
    );
    style.text_styles.insert(
        egui::TextStyle::Monospace,
        egui::FontId::new(11.0, egui::FontFamily::Monospace),
    );
    style.spacing.button_padding = egui::Vec2::new(14.0, 10.0);
    style.spacing.item_spacing = egui::Vec2::new(8.0, 10.0);
    style.spacing.icon_width = 14.0;
    ctx.set_style(style);
}
