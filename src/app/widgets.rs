//! Drawing helpers for the main window: icons, side menu rows, dialog fields, list cells and toolbar buttons.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

/// Material Icons (Apache-2.0, Google) as fallback font for UI glyphs, plus
/// the named Segoe UI families the Add-download dialog asks for.
/// Every window (main, confirm, progress, basket, mini) must call this —
/// otherwise icon glyphs render as tofu boxes.
pub fn setup_fonts(cc: &eframe::CreationContext<'_>) {
    // `false`: the manager window keeps its own typography and only the named
    // families ("segoe"/"popup-semibold") are added for the dialog.
    crate::fonts::install(cc, false);
}

pub(crate) fn file_icon(cat: &str) -> &'static str {
    match cat {
        "Image" => MI_IMAGE,
        "Music" => MI_MUSIC,
        "Video" => MI_SLIDESHOW,
        "Apps" => MI_GRID,
        "Document" => MI_DOC,
        "Compressed" => MI_ARCHIVE,
        _ => MI_INSERT_FILE,
    }
}

/// Per-category tint for the list's name-cell marks, taken from the concept
/// (`main_window.html`): blue video, amber archive, green picture, purple
/// music, red document, cyan app. Light enough to read on both themes.
pub(crate) fn cat_color(cat: &str) -> egui::Color32 {
    match cat {
        "Video" => egui::Color32::from_rgb(0x3b, 0x82, 0xf6),
        "Compressed" => egui::Color32::from_rgb(0xf5, 0x9e, 0x0b),
        "Image" => egui::Color32::from_rgb(0x22, 0xc5, 0x5e),
        "Music" => egui::Color32::from_rgb(0xa8, 0x55, 0xf7),
        "Document" => egui::Color32::from_rgb(0xef, 0x44, 0x44),
        "Apps" => egui::Color32::from_rgb(0x06, 0xb6, 0xd4),
        _ => pl().dm_dim,
    }
}

/// The phone's file tile: the same icon and colour as the PC's list.
pub(crate) fn file_tile(p: &egui::Painter, tile: egui::Rect, cat: &str) {
    let c = cat_color(cat);
    p.rect_filled(tile, 12.0, c.gamma_multiply(0.16));
    p.text(tile.center(), egui::Align2::CENTER_CENTER, file_icon(cat), crate::fonts::icon(tile.width() * 0.55), c);
}

/// Where the picture of a file stands in its name's box: wide for a video,
/// else square.
pub(crate) fn name_tile(field: egui::Rect, video: bool) -> egui::Rect {
    let h = (field.height() - 10.0).min(28.0);
    let w = if video { h * 16.0 / 9.0 } else { h };
    egui::Rect::from_min_size(egui::pos2(field.min.x + 5.0, field.center().y - h / 2.0), egui::vec2(w, h))
}

/// The file's kind in that place, in the list's icon and colour.
pub(crate) fn name_icon(p: &egui::Painter, tile: egui::Rect, cat: &str) {
    let c = cat_color(cat);
    p.rect_filled(tile, 5.0, c.gamma_multiply(0.18));
    p.text(tile.center(), egui::Align2::CENTER_CENTER, file_icon(cat), crate::fonts::icon(tile.height() * 0.62), c);
}

/// Standard modal dialog frame (dark card, 1px border, rounded).
pub(crate) fn modal_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(pl().modal_bg)
        .stroke(egui::Stroke::new(1.0_f32, pl().modal_bd))
        .corner_radius(10.0)
        .inner_margin(egui::Margin::same(16))
}

/// Centered-modal width that can never overflow the viewport: clamped to
/// 90% of the screen (and to a sane min/max), so input fields and buttons
/// always fit, even on narrow windows.
pub(crate) fn modal_width(ctx: &egui::Context, max_w: f32) -> f32 {
    (ctx.screen_rect().width() * 0.90).clamp(320.0, max_w)
}

/// Advanced ("settings") panel height. The concept draws it collapsed, so this
/// part is app design rendered in the concept's own tokens (see `crate::dm`).
pub(crate) const DM_PANEL_H: f32 = 224.0 + DM_BOX_H + 8.0;


/// Concept icon button: hover wash plus glyph. Input stays on the manual hit
/// table, so this only paints.
pub(crate) fn dm_icon_btn(
    p: &egui::Painter,
    man: &ManState,
    rect: egui::Rect,
    icon: DmIcon,
    size: f32,
    w: f32,
    color: egui::Color32,
) {
    crate::dm::icon_btn(p, rect, man.hover(&rect), icon, size, w, color);
}

/// Icon button on the field surface (same fill/border as an input box).
pub(crate) fn dm_icon_btn_box(
    p: &egui::Painter,
    man: &ManState,
    rect: egui::Rect,
    icon: DmIcon,
    size: f32,
    w: f32,
    color: egui::Color32,
) {
    crate::dm::icon_btn_box(p, rect, man.hover(&rect), icon, size, w, color);
}

/// Outline button (concept "Add" / "Cancel").
pub(crate) fn dm_btn_flat(p: &egui::Painter, man: &ManState, r: egui::Rect, label: &str) {
    crate::dm::btn_flat(p, r, man.hover(&r), label);
}


/// [`dm_btn_flat`] with an icon before its label.
pub(crate) fn dm_btn_icon(p: &egui::Painter, man: &ManState, r: egui::Rect, icon: &str, label: &str) {
    crate::dm::btn_icon(p, r, man.hover(&r), icon, label);
}

/// Manual slider painted in the concept's tokens. Geometry comes from
/// `slider_track`, so the manual drag handling stays exact.
pub(crate) fn dm_slider(p: &egui::Painter, man: &ManState, rect: egui::Rect, frac: f32) {
    let (tx0, tw) = slider_track(&rect);
    crate::dm::slider(p, rect, man.hover(&rect), frac, tx0, tw);
}


/// Full-width sidebar navigation row, following `main_window.html`:
/// 6px/8px padding, 6px radius, 13px icon, 11px label left, pill count right.
/// Selected rows take a raised fill and the accent colour (no bar); hovered
/// rows take a softer wash. Manual-input version: reserves space, paints,
/// returns the hit rect; the whole row is one click target.
pub(crate) fn side_nav_row(
    ui: &mut egui::Ui,
    man: &ManState,
    selected: bool,
    icon: &str,
    label: &str,
    count: Option<usize>,
    dot: bool,
    key: &str,
) -> egui::Rect {
    const H: f32 = 24.0;
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, H), egui::Sense::hover());
    let p = ui.painter();
    // Highlight inset by a pixel top and bottom: the rows sit flush (no item
    // spacing) so the visual rhythm still reads as the concept's 2px gap.
    let hl = rect.shrink2(egui::vec2(0.0, 1.0));
    if selected {
        p.rect_filled(hl, 6.0, pl().surface_lt);
    } else if man.hover(&rect) {
        p.rect_filled(hl, 6.0, pl().hover_bg);
    }
    let fg = if selected { pl().txt } else { pl().txt.gamma_multiply(0.72) };
    if dot {
        p.circle_filled(
            egui::pos2(rect.min.x + 15.0, rect.center().y),
            3.5,
            pl().success,
        );
    } else {
        let _ = icon;
        line_icon(p, egui::pos2(rect.min.x + 15.0, rect.center().y), 15.0, key, fg);
    }
    p.stext(
        egui::pos2(rect.min.x + 30.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label.to_string(),
        egui::FontId::proportional(11.5),
        fg,
    );
    if let Some(n) = count {
        // A plain number, accent on the open filter (no badge).
        p.stext(
            egui::pos2(rect.max.x - 10.0, rect.center().y),
            egui::Align2::RIGHT_CENTER,
            n.to_string(),
            egui::FontId::proportional(10.5),
            if selected { pl().primary } else { pl().dim },
        );
    }
    rect
}

/// Collapsible sidebar section header (`main_window.html` `.sidebar-section`):
/// a chevron plus 9px upper-case letters, and a clickable row that folds the
/// items below it away.
pub(crate) fn side_section(
    ui: &mut egui::Ui,
    man: &ManState,
    title: &str,
    open: bool,
) -> egui::Rect {
    let w = ui.available_width().max(40.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
    let p = ui.painter();
    let hov = man.hover(&rect);
    let c = if hov { pl().txt } else { pl().dim };
    p.stext(
        egui::pos2(rect.min.x + 13.0, rect.center().y),
        egui::Align2::CENTER_CENTER,
        if open { MI_EXPAND_MORE } else { MI_CHEVRON_RIGHT }.to_string(),
        crate::fonts::icon(13.0),
        c,
    );
    p.stext(
        egui::pos2(rect.min.x + 24.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        crate::i18n::t(title).to_uppercase(),
        egui::FontId::proportional(9.5),
        c,
    );
    rect
}

/// Small square icon button (Material glyph, guaranteed to render).
pub(crate) fn icon_btn(ui: &mut egui::Ui, glyph: &str, tip: &str) -> egui::Response {
    ui.add_sized(
        [30.0, 30.0],
        egui::Button::new(egui::RichText::new(glyph).size(16.0).color(pl().dim))
            .fill(egui::Color32::TRANSPARENT)
            .corner_radius(radius()),
    )
    .on_hover_text(tip)
}

/// A status in two lines that fit the row: the text, and a thin bar under
/// it showing how far the file has come.
/// A download's bar glides to its new value (over a third of a second)
/// instead of jumping each time progress arrives, as IDM's does. Redraws
/// only while it is moving.
pub(crate) fn smooth_frac(ctx: &egui::Context, id: u64, target: f32) -> f32 {
    let target = target.clamp(0.0, 1.0);
    ctx.animate_value_with_time(egui::Id::new(("dc-bar", id)), target, 0.35)
}

pub(crate) fn status_bar_at(p: &egui::Painter, rect: egui::Rect, text: &str, frac: f32, color: egui::Color32) {
    let x0 = rect.min.x + 10.0;
    let x1 = (rect.max.x - 14.0).max(x0 + 20.0);
    let font = egui::FontId::proportional(11.0);
    // "62% Downloading" in a narrow column: the percentage alone reads
    // better than a word cut in half.
    let full = p.layout_no_wrap(text.to_string(), font.clone(), color).size().x;
    let short = text.split_whitespace().next().unwrap_or(text);
    let text = if full > x1 - x0 && short.ends_with('%') { short } else { text };
    let shown = truncate_to_width(p, text, font.clone(), color, x1 - x0);
    // Centred under the header like the dot statuses ("● Finished"), with
    // a bar as wide as its words (at least 56 px), not the whole column.
    let tw = p.layout_no_wrap(shown.clone(), font.clone(), color).size().x;
    let cx = rect.center().x;
    p.stext(egui::pos2(cx, rect.center().y - 5.0), egui::Align2::CENTER_CENTER, shown, font, color);
    let bw = tw.max(56.0).min(x1 - x0);
    let bar = egui::Rect::from_min_max(
        egui::pos2(cx - bw / 2.0, rect.center().y + 7.0),
        egui::pos2(cx + bw / 2.0, rect.center().y + 10.0),
    );
    p.rect_filled(bar, 1.5, pl().surface_lt);
    let fw = (bar.width() * frac.clamp(0.0, 1.0)).max(if frac > 0.0 { 3.0 } else { 0.0 });
    if fw > 0.0 {
        p.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2(fw, bar.height())), 1.5, color);
    }
}

/// A status as a coloured dot and text (the redesign's list style).
pub(crate) fn status_dot_at(p: &egui::Painter, rect: egui::Rect, text: &str, color: egui::Color32) {
    let font = egui::FontId::proportional(11.0);
    let shown = truncate_to_width(p, text, font.clone(), color, (rect.width() - 30.0).max(12.0));
    let tw = p.layout_no_wrap(shown.clone(), font.clone(), color).size().x;
    // Dot (6) + gap (5) + word, the pair centred under the header.
    let x0 = (rect.center().x - (11.0 + tw) / 2.0).max(rect.min.x + 6.0);
    p.circle_filled(egui::pos2(x0 + 3.0, rect.center().y), 3.0, color);
    p.stext(egui::pos2(x0 + 11.0, rect.center().y), egui::Align2::LEFT_CENTER, shown, font, color);
}

/// The Status cell of a failed download: the word and a small "Fix it"
/// button; its place is returned (none when the column is too narrow).
pub(crate) fn failed_cell(p: &egui::Painter, rect: egui::Rect, text: &str, color: egui::Color32, man: &ManState) -> Option<egui::Rect> {
    let font = egui::FontId::proportional(10.5);
    let label = crate::i18n::t("Fix it");
    let w = crate::shaped::width(p, label, &font) + 14.0;
    if rect.width() < w + 8.0 {
        status_dot_at(p, rect, text, color);
        return None;
    }
    let word = egui::FontId::proportional(11.0);
    let tw = 11.0 + crate::shaped::width(p, text, &word);
    // The word goes when only the button fits.
    let both = rect.width() >= tw + 8.0 + w + 8.0;
    let all = if both { tw + 8.0 + w } else { w };
    let x0 = rect.center().x - all / 2.0;
    if both {
        p.circle_filled(egui::pos2(x0 + 3.0, rect.center().y), 3.0, color);
        p.stext(egui::pos2(x0 + 11.0, rect.center().y), egui::Align2::LEFT_CENTER, text, word, color);
    }
    let r = egui::Rect::from_min_size(egui::pos2(x0 + all - w, rect.center().y - 9.0), egui::vec2(w, 18.0));
    let hot = man.hover(&r);
    p.rect(r, 9.0, mix(pl().bg, pl().primary, if hot { 0.34 } else { 0.16 }), egui::Stroke::new(1.0_f32, mix(pl().bg, pl().primary, 0.6)), egui::StrokeKind::Inside);
    p.stext(r.center(), egui::Align2::CENTER_CENTER, label, font, if hot { pl().txt } else { mix(pl().txt, pl().primary, 0.55) });
    Some(r)
}

/// Manual checkbox (paint only; input via manual routing).
pub(crate) fn paint_check(p: &egui::Painter, rect: egui::Rect, checked: bool, hov: bool) {
    p.rect_filled(
        rect,
        3.0,
        if checked {
            pl().primary
        } else {
            egui::Color32::TRANSPARENT
        },
    );
    p.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.2_f32, if hov || checked { pl().txt } else { pl().dim }),
        egui::StrokeKind::Inside,
    );
    if checked {
        let c = rect.center();
        p.line_segment(
            [c + egui::vec2(-4.5, 0.0), c + egui::vec2(-1.5, 3.0)],
            egui::Stroke::new(1.8_f32, egui::Color32::WHITE),
        );
        p.line_segment(
            [c + egui::vec2(-1.5, 3.0), c + egui::vec2(4.5, -3.5)],
            egui::Stroke::new(1.8_f32, egui::Color32::WHITE),
        );
    }
}

/// Button identity for manual routing (every clickable dialog control).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ButtonId {
    AddPaste,
    AddFolder,
    AddRefresh,
    AddAdv,
    AddAdd,
    AddDownload,
    AddCancel,
    QStart,
    QStop,
    QSchedReset,
    QClose,
    SFolder,
    SChrome,
    SEdge,
    SFirefox,
    SBrave,
    SOpera,
    SClose,
    DResume,
    DClose,
    DOpen,
    DCopyAddr,
    DCopyPage,
    DMove,
    DVerify,
    DOpenFolder,
    DMore,
    AbClose,
    ThemeSystem,
    ThemeDark,
    ThemeLight,
    GrabStart,
    GrabQueue,
    GrabClose,
    GrabPreset,
    /// A file-type chip: the n-th preset.
    GrabPresetPick(u8),
    GrabRow(u16),
    GrabAll,
    GrabMore,
    GrabLevelsDown,
    GrabLevelsUp,
    GrabSave,
    RuleAdd,
    RuleDel(usize),
    RuleUp(usize),
    RuleDown(usize),
    RuleReset,
    WinAdd,
    WinDel(usize),
    UpdCheck,
    UpdDownload,
    UpdRestart,
    RfOpen,
    RfApply,
    RfCancel,
    /// "This site needs a login" (`login_dlg.rs`).
    LoginGo,
    LoginCancel,
}

/// Why a failure means the link itself is dead (and a fresh one from the
/// page would continue the download), in plain words; `None` for failures a
/// new link would not fix (disk full, a cut connection, a checksum).
pub(crate) fn dead_link_reason(reason: &str) -> Option<String> {
    let low = reason.to_ascii_lowercase();
    if low.contains("no such host") || low.contains("dns error") || low.contains("name or service not known") || low.contains("failed to lookup address") {
        Some("the server's address no longer exists.".into())
    } else if low.contains("410") || low.contains("404") || low.contains("not found") {
        Some("the file is no longer at this address (404).".into())
    } else if low.contains("403") || low.contains("expired") || low.contains("forbidden") || low.contains("refused this link") {
        Some("the server refused it (403): download links like this one expire.".into())
    } else if low.contains("web page instead of the file") {
        Some("the server now answers with a web page instead of the file.".into())
    } else {
        None
    }
}

/// The "Refresh download address" window's state.
pub(crate) struct RefreshDlg {
    pub(crate) id: u64,
    pub(crate) name: String,
    /// The page the file came from (Open page), when the row knows it.
    pub(crate) page: String,
    /// Why the window opened by itself (a resume on a dead link).
    pub(crate) reason: Option<String>,
    pub(crate) new_url: String,
    pub(crate) error: Option<String>,
    pub(crate) opened: std::time::Instant,
}

/// Checkbox identity for manual routing.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum CheckId {
    LoginKeep,
    SchedWake,
    CatFold,
    Tray,
    Unlimited,
    SchedOn,
    AddOverwrite,
    GrabDepth,
    GrabStay,
    WinOn,
    UpdOn,
}

/// Slider identity for manual routing (values live in self fields/items).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SliderId {
    AddConns,
    LimitKB,
    Timeout,
    Retries,
    DefConns,
    QMax,
}

/// Active manual slider drag.
pub(crate) struct SliderCap {
    pub(crate) id: SliderId,
    pub(crate) min: f64,
    pub(crate) max: f64,
    pub(crate) log: bool,
    pub(crate) x0: f32,
    pub(crate) tw: f32,
}

/// Manual push button: reserves space, paints (+hover), returns hit rect.
/// Primary = filled accent; otherwise dark card. Text centered.
/// A small caps heading over a group of controls in a dialog.
pub(crate) fn msection(ui: &mut egui::Ui, text: &str) {
    ui.label(egui::RichText::new(text).size(10.0).strong().color(pl().dim));
}

/// A text field in a visible box (the bare field was hard to see on the
/// dialog's background).
pub(crate) fn mfield(ui: &mut egui::Ui, id: &str, text: &mut String, hint: &str, width: f32) -> egui::Rect {
    // The whole box is the text field: a press on its padding selects and
    // places the cursor too (the padding used to take the focus away).
    let font = egui::FontId::proportional(12.5);
    let h = ui.fonts(|f| f.row_height(&font)) + 14.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(width.max(60.0), h), egui::Sense::hover());
    ui.painter().rect(rect, 8.0, pl().surface, egui::Stroke::new(1.0_f32, pl().card_bd), egui::StrokeKind::Inside);
    let te = egui::TextEdit::singleline(text)
        .id(egui::Id::new(id))
        .hint_text(hint)
        .font(font)
        .margin(egui::Margin::symmetric(10, 7))
        .min_size(rect.size())
        .desired_width(rect.width() - 20.0)
        .frame(false);
    let resp = ui.put(rect, te);
    text_menu(&resp, egui::Id::new(id), text);
    rect
}

/// A pill that is either picked (accent) or not.
pub(crate) fn mchip(ui: &mut egui::Ui, man: &ManState, label: &str, selected: bool) -> egui::Rect {
    let font = egui::FontId::proportional(12.0);
    let w = ui.painter().layout_no_wrap(label.to_string(), font.clone(), pl().txt).size().x + 24.0;
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::hover());
    let p = ui.painter();
    let hov = man.hover(&rect);
    let (fill, stroke, col) = if selected {
        (pl().primary.gamma_multiply(0.22), pl().primary, pl().txt)
    } else if hov {
        (pl().surface_lt, pl().card_bd, pl().txt)
    } else {
        (pl().surface, pl().card_bd, pl().txt.gamma_multiply(0.8))
    };
    p.rect_filled(rect, 14.0, fill);
    p.rect_stroke(rect, 14.0, egui::Stroke::new(1.0_f32, stroke), egui::StrokeKind::Inside);
    p.stext(rect.center(), egui::Align2::CENTER_CENTER, label, font, col);
    rect
}

pub(crate) fn mbutton(
    ui: &mut egui::Ui,
    man: &ManState,
    label: &str,
    w: f32,
    h: f32,
    primary: bool,
) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let p = ui.painter();
    if primary {
        p.rect_filled(rect, radius(), pl().acc);
    } else {
        p.rect_filled(rect, radius(), pl().surface);
        if man.hover(&rect) {
            p.rect_filled(rect, radius(), pl().surface_lt);
        }
        p.rect_stroke(
            rect,
            radius(),
            egui::Stroke::new(1.0_f32, pl().modal_bd),
            egui::StrokeKind::Inside,
        );
    }
    let g = p.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(13.0),
        if primary { egui::Color32::WHITE } else { pl().txt },
    );
    p.galley(
        egui::pos2(
            rect.center().x - g.size().x / 2.0,
            rect.center().y - g.size().y / 2.0,
        ),
        g,
        if primary { egui::Color32::WHITE } else { pl().txt },
    );
    rect
}

/// `.btn` of the restyled dialogs: 34 px tall, 8 px radius, optional leading
/// Material icon. Painted only — the caller records the hit rect.
pub(crate) fn about_btn(
    p: &egui::Painter,
    man: &ManState,
    x: f32,
    y: f32,
    label: &str,
    glyph: Option<&str>,
    primary: bool,
) -> egui::Rect {
    let pal = pl();
    let gap = 7.0;
    let f_btn = egui::FontId::proportional(12.0);
    let fg0 = if primary { egui::Color32::WHITE } else { pal.dim };
    let iw = glyph.map_or(0.0, |g| {
        p.layout_no_wrap(g.to_owned(), crate::fonts::icon(13.0), fg0)
            .size()
            .x
            + gap
    });
    let tw = p.layout_no_wrap(label.to_owned(), f_btn.clone(), fg0).size().x;
    let rect = egui::Rect::from_min_size(egui::pos2(x, y), egui::vec2(15.0 + iw + tw + 15.0, 34.0));
    let hov = man.hover(&rect);
    let fg = if !primary && hov { pal.txt } else { fg0 };
    if primary {
        let fill = if hov {
            mix(pal.primary, egui::Color32::WHITE, 0.18)
        } else {
            pal.primary
        };
        p.rect_filled(rect, 8.0, fill);
    } else {
        p.rect(
            rect,
            8.0,
            if hov {
                pal.dm_hover
            } else {
                mix(pal.modal_bg, pal.surface_lt, 0.45)
            },
            egui::Stroke::new(1.0_f32, mix(pal.modal_bg, pal.modal_bd, 0.6)),
            egui::StrokeKind::Inside,
        );
    }
    let mut cx = rect.center().x - (iw + tw) / 2.0;
    if let Some(g) = glyph {
        let ig = p.layout_no_wrap(g.to_owned(), crate::fonts::icon(13.0), fg);
        p.galley(
            egui::pos2(cx, rect.center().y - ig.size().y / 2.0),
            ig,
            fg,
        );
        cx += iw;
    }
    let tg = p.layout_no_wrap(label.to_owned(), f_btn, fg);
    p.galley(
        egui::pos2(cx, rect.center().y - tg.size().y / 2.0),
        tg,
        fg,
    );
    rect
}

/// Manual checkbox row: box + label, full width. Paint only.
pub(crate) fn mcheck(ui: &mut egui::Ui, man: &ManState, label: &str, checked: bool) -> egui::Rect {
    let w = ui.available_width().max(80.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::hover());
    if man.hover(&rect) {
        ui.painter().rect_filled(rect, 4.0, pl().hover_bg);
    }
    let p = ui.painter();
    let br = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + 2.0, rect.center().y - 7.0),
        egui::vec2(14.0, 14.0),
    );
    paint_check(&p, br, checked, man.hover(&br.expand(4.0)));
    p.stext(
        egui::pos2(br.max.x + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label.to_string(),
        egui::FontId::proportional(12.0),
        pl().txt,
    );
    rect
}

/// Manual slider: label + track + knob, painted; drag via slider_cap.
pub(crate) fn mslider(
    ui: &mut egui::Ui,
    man: &ManState,
    label: &str,
    minv: f64,
    maxv: f64,
    val: f64,
    log: bool,
) -> egui::Rect {
    let w = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::hover());
    let p = ui.painter();
    let frac = if log {
        ((val.max(minv).ln() - minv.ln()) / (maxv.ln() - minv.ln())).clamp(0.0, 1.0)
    } else {
        ((val - minv) / (maxv - minv)).clamp(0.0, 1.0)
    };
    p.stext(
        egui::pos2(rect.min.x, rect.min.y + 7.0),
        egui::Align2::LEFT_CENTER,
        label.to_string(),
        egui::FontId::proportional(12.0),
        pl().dim,
    );
    let (tx0, tw) = slider_track(&rect);
    let ty = rect.min.y + 22.0;
    p.rect_filled(
        egui::Rect::from_min_size(egui::pos2(tx0, ty - 2.0), egui::vec2(tw, 4.0)),
        2.0,
        pl().surface_lt,
    );
    let kx = tx0 + tw * frac as f32;
    if man.hover(&rect) {
        p.circle_filled(
            egui::pos2(kx, ty),
            9.0,
            wash(pl().primary, 40),
        );
    }
    p.circle_filled(egui::pos2(kx, ty), 7.0, pl().primary);
    rect
}

/// Track geometry for a manual slider (same math in layout and process).
pub(crate) fn slider_track(rect: &egui::Rect) -> (f32, f32) {
    let tx0 = rect.min.x + 4.0;
    let tw = (rect.width() - 8.0).max(40.0);
    (tx0, tw)
}

/// Standard text field with an explicit id (so manual clicks can focus
/// it) — returns its rect for hit recording. Typing flows through normal
/// keyboard events once focused.
pub(crate) fn mtext(
    ui: &mut egui::Ui,
    id: &str,
    text: &mut String,
    hint: &str,
    width: f32,
    password: bool,
) -> egui::Rect {
    let te = egui::TextEdit::singleline(text)
        .id(egui::Id::new(id))
        .hint_text(hint)
        .password(password)
        .desired_width(width);
    ui.add(te).rect
}

/// Frameless single-line field for use *inside* a caller-painted pill.
///
/// The manager's search sits in its own rounded pill, so the field must not
/// draw a second inner box (that read as "a box inside the search box").
pub(crate) fn mtext_bare(
    ui: &mut egui::Ui,
    id: &str,
    text: &mut String,
    hint: &str,
    width: f32,
    font: egui::FontId,
) -> egui::Rect {
    let te = egui::TextEdit::singleline(text)
        .id(egui::Id::new(id))
        .hint_text(hint)
        .desired_width(width)
        .font(font)
        .margin(egui::Margin::ZERO)
        .frame(false);
    let resp = ui.add(te);
    text_menu(&resp, egui::Id::new(id), text);
    resp.rect
}

/// The usual right-click menu of a text box: Cut, Copy, Paste, Delete,
/// Select all (egui has none of its own).
pub(crate) fn text_menu(resp: &egui::Response, id: egui::Id, text: &mut String) {
    use egui::text::{CCursor, CCursorRange};
    let ctx = resp.ctx.clone();
    // The right click itself moves the cursor and drops the selection, so
    // the menu works on the selection from before it (kept each frame while
    // no menu is open and the right button is up).
    let keep = id.with("dc_sel");
    let menu_seen = id.with("dc_menu");
    let pass = ctx.cumulative_pass_nr();
    let menu_open = ctx.data(|d| d.get_temp::<u64>(menu_seen)).is_some_and(|f| f + 2 >= pass);
    let right = ctx.input(|i| i.pointer.secondary_down() || i.pointer.secondary_pressed() || i.pointer.secondary_released());
    if !menu_open && !right {
        let r = egui::TextEdit::load_state(&ctx, id)
            .and_then(|s| s.cursor.char_range())
            .map(|r| (r.primary.index.min(r.secondary.index), r.primary.index.max(r.secondary.index)));
        ctx.data_mut(|d| d.insert_temp(keep, r));
    }
    resp.context_menu(|ui| {
        ctx.data_mut(|d| d.insert_temp(menu_seen, pass));
        let chars = text.chars().count();
        let (a, b) = ctx
            .data(|d| d.get_temp::<Option<(usize, usize)>>(keep))
            .flatten()
            .map(|(x, y)| (x.min(chars), y.min(chars)))
            .unwrap_or((chars, chars));
        let byte = |ci: usize, s: &str| s.char_indices().nth(ci).map_or(s.len(), |(i, _)| i);
        let picked: String = text.chars().skip(a).take(b - a).collect();
        let mut put = |new_text: String, caret: usize, t: &mut String| {
            *t = new_text;
            let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::one(CCursor::new(caret))));
            st.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
        };
        let has_sel = b > a;
        if ui.add_enabled(has_sel, egui::Button::new("Cut")).clicked() {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(picked.clone());
            }
            let s = format!("{}{}", &text[..byte(a, text)], &text[byte(b, text)..]);
            put(s, a, text);
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new("Copy")).clicked() {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(picked.clone());
            }
            ui.close();
        }
        if ui.button("Paste").clicked() {
            if let Some(clip) = arboard::Clipboard::new().ok().and_then(|mut cb| cb.get_text().ok()) {
                let clip = clip.lines().map(str::trim).collect::<Vec<_>>().join(" ").trim().to_string();
                let n = clip.chars().count();
                let s = format!("{}{}{}", &text[..byte(a, text)], clip, &text[byte(b, text)..]);
                put(s, a + n, text);
            }
            ui.close();
        }
        if ui.add_enabled(has_sel, egui::Button::new("Delete")).clicked() {
            let s = format!("{}{}", &text[..byte(a, text)], &text[byte(b, text)..]);
            put(s, a, text);
            ui.close();
        }
        ui.separator();
        if ui.add_enabled(chars > 0, egui::Button::new("Select all")).clicked() {
            let mut st = egui::TextEdit::load_state(&ctx, id).unwrap_or_default();
            st.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(chars))));
            st.store(&ctx, id);
            ctx.memory_mut(|m| m.request_focus(id));
            ui.close();
        }
    });
}

// ---------- compact file-properties dialog (file_properties.html) ----------
//
// One short page, no tabs: title bar (file icon + name + X), right-aligned
// 70 px labels, a slim live progress line, and the concept's bottom bar.
// Every control is painted here and dispatched through the manual hit
// router, so the dialog inherits the app's theme in both light and dark.

/// Concept width (`file_properties.html` `.dialog { width: 480px }`).
pub(crate) const DP_W: f32 = 480.0;
/// Label column of the redesigned `.row`s (mock `grid-template-columns: 76px`).
pub(crate) const DP_ROW_LABEL: f32 = 76.0;
pub(crate) const DP_ROW_H: f32 = 16.0;

/// One clipped value cell (mock `.field-value`). Always occupies exactly
/// `width`, so every row can line up on one right edge.
pub(crate) fn dp_value(ui: &mut egui::Ui, text: &str, color: egui::Color32, size: f32, width: f32) {
    let w = width.max(24.0);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, DP_ROW_H), egui::Sense::hover());
    let p = ui.painter();
    let font = crate::fonts::reg(size);
    let shown = truncate_to_width(p, text, font.clone(), color, w);
    p.stext(
        egui::pos2(rect.min.x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        shown,
        font,
        color,
    );
}

/// 20×20 copy affordance (mock `.copy-btn`).
pub(crate) fn dp_icon(ui: &mut egui::Ui, man: &ManState, glyph: &str) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::hover());
    let hovered = man.hover(&rect);
    let p = ui.painter();
    if hovered {
        p.rect_filled(rect, 4.0, pl().surface_lt);
    }
    p.stext(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        glyph.to_string(),
        crate::fonts::icon(12.0),
        if hovered { pl().primary } else { pl().dim },
    );
    rect
}

/// Small bordered button (mock `.btn-small`): 20 px tall, 10 px label.
pub(crate) fn dp_small(ui: &mut egui::Ui, man: &ManState, label: &str, w: f32) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(w, 20.0), egui::Sense::hover());
    let hovered = man.hover(&rect);
    let p = ui.painter();
    p.rect_filled(rect, 5.0, if hovered { pl().surface_lt } else { pl().surface });
    p.rect_stroke(
        rect,
        5.0,
        egui::Stroke::new(1.0_f32, pl().modal_bd),
        egui::StrokeKind::Inside,
    );
    p.stext(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label.to_string(),
        crate::fonts::reg(10.0),
        if hovered { pl().txt } else { pl().dim },
    );
    rect
}

/// Bottom-bar button (mock `.btn`): 74×28, 6 px radius.
pub(crate) fn dp_button(ui: &mut egui::Ui, man: &ManState, label: &str, primary: bool) -> egui::Rect {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(74.0, 28.0), egui::Sense::hover());
    let hovered = man.hover(&rect);
    let p = ui.painter();
    if primary {
        p.rect_filled(rect, 6.0, pl().primary);
    } else {
        p.rect_filled(rect, 6.0, if hovered { pl().surface_lt } else { pl().surface });
        p.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0_f32, pl().modal_bd),
            egui::StrokeKind::Inside,
        );
    }
    p.stext(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label.to_string(),
        crate::fonts::reg(11.0),
        if primary { egui::Color32::WHITE } else { pl().txt },
    );
    rect
}

/// Compact input (mock `.input`, or the mock's borderless `.auth-input` with
/// an underline). Returns the hit rect for the manual focus router.
pub(crate) fn dp_input(
    ui: &mut egui::Ui,
    id: &str,
    text: &mut String,
    hint: &str,
    width: f32,
    password: bool,
    underline: bool,
) -> egui::Rect {
    // `desired_width` is the inner text width; the frame margin sits outside
    // it, so subtract it to make the *outer* rect exactly `width` wide.
    let inset_x = if underline { 0.0 } else { 16.0 };
    let rect = ui
        .scope(|ui| {
            let v = ui.visuals_mut();
            for w in [
                &mut v.widgets.inactive,
                &mut v.widgets.hovered,
                &mut v.widgets.active,
                &mut v.widgets.open,
            ] {
                w.corner_radius = egui::CornerRadius::same(5);
            }
            v.widgets.inactive.bg_stroke = egui::Stroke::new(
                1.0_f32,
                if underline {
                    egui::Color32::TRANSPARENT
                } else {
                    pl().modal_bd
                },
            );
            v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, pl().primary);
            v.widgets.active.bg_stroke = egui::Stroke::new(1.0_f32, pl().primary);
            ui.spacing_mut().interact_size.y = if underline { 18.0 } else { 22.0 };
            let mut te = egui::TextEdit::singleline(text)
                .id(egui::Id::new(id))
                .hint_text(hint)
                .password(password)
                .font(crate::fonts::reg(11.0))
                .background_color(if underline { pl().modal_bg } else { pl().surface })
                .margin(egui::Margin::symmetric(
                    if underline { 0 } else { 8 },
                    if underline { 2 } else { 3 },
                ))
                .desired_width((width - inset_x).max(24.0));
            if underline {
                te = te.frame(false);
            }
            ui.add(te).rect
        })
        .inner;
    if underline {
        ui.painter().line_segment(
            [
                egui::pos2(rect.min.x, rect.max.y + 1.0),
                egui::pos2(rect.max.x, rect.max.y + 1.0),
            ],
            egui::Stroke::new(1.0_f32, pl().modal_bd),
        );
    }
    rect
}

/// 76 px left-aligned label column of the redesigned rows (mock `.row-label`).
pub(crate) fn dp_lbl(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(DP_ROW_LABEL, DP_ROW_H), egui::Sense::hover());
    ui.painter().stext(
        egui::pos2(rect.min.x, rect.center().y),
        egui::Align2::LEFT_CENTER,
        text,
        crate::fonts::reg(10.5),
        pl().dim,
    );
}

/// Hairline divider in an explicit tone (the redesigned card's `--border-soft`).
pub(crate) fn dp_rule_soft(ui: &mut egui::Ui, color: egui::Color32) {
    let (r, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width(), 1.0),
        egui::Sense::hover(),
    );
    ui.painter().line_segment(
        [r.left_center(), r.right_center()],
        egui::Stroke::new(1.0_f32, color),
    );
}

/// A byte count with thousands separators, like the mock's "76,833,799".
pub(crate) fn thousands(n: u64) -> String {
    let s = n.to_string();
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in b.iter().enumerate() {
        if i > 0 && (b.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(*ch as char);
    }
    out
}

/// "MP4 Video File", "ZIP Archive", ... for the mock's Type row.
pub(crate) fn dp_type_label(filename: &str) -> String {
    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let kind = match crate::model::category_of(filename) {
        "Image" => "Image File",
        "Music" => "Audio File",
        "Video" => "Video File",
        "Document" => "Document",
        "Compressed" => "Archive",
        "Apps" => "Application",
        _ => "File",
    };
    if ext.is_empty() || ext == filename.to_ascii_uppercase() {
        kind.to_string()
    } else {
        format!("{ext} {kind}")
    }
}

/// A captured referer that is an HTML page (not a media/CDN file) fills the
/// concept's "Web page" row; media URLs stay in "Referer".
pub(crate) fn page_url_of(referer: &str) -> String {
    let r = referer.trim();
    if !(r.starts_with("http://") || r.starts_with("https://")) {
        return String::new();
    }
    let path = r.split(['?', '#']).next().unwrap_or(r).to_ascii_lowercase();
    let file = path.rsplit('/').next().unwrap_or("");
    let ext = file.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    const MEDIA: &[&str] = &[
        "mp4", "mkv", "webm", "mov", "avi", "m4v", "mp3", "m4a", "aac", "ogg", "wav", "flac",
        "m3u8", "mpd", "jpg", "jpeg", "png", "gif", "webp", "vtt", "srt",
    ];
    if MEDIA.contains(&ext) {
        String::new()
    } else {
        r.to_string()
    }
}

/// Focus a text field by its explicit id (manual click routing).
pub(crate) fn focus_field(ctx: &egui::Context, id: &str) {
    ctx.memory_mut(|m| m.request_focus(egui::Id::new(id)));
}

/// One-line cell text anchored to the cell's 8px padding edge — left for the
/// Name column, right for Size / Status / Speed / Time / Date, as the concept
/// does. Overflowing text is ellipsised so it never bleeds into the next
/// column.
pub(crate) fn cell_text(
    p: &egui::Painter,
    rect: egui::Rect,
    text: &str,
    size: f32,
    color: egui::Color32,
    right: bool,
) {
    use egui::Align2;
    const PAD: f32 = 8.0;
    let avail = (rect.width() - PAD * 2.0).max(12.0);
    let shown = truncate_to_width(p, text, egui::FontId::proportional(size), color, avail);
    let (pos, align) = if right {
        (egui::pos2(rect.max.x - PAD, rect.center().y), Align2::RIGHT_CENTER)
    } else {
        (egui::pos2(rect.min.x + PAD, rect.center().y), Align2::LEFT_CENTER)
    };
    crate::shaped::draw(p, pos, align, &shown, egui::FontId::proportional(size), color);
}

/// Text centred in a cell (the Size, Speed and Time Left values).
pub(crate) fn cell_text_center(p: &egui::Painter, rect: egui::Rect, text: &str, size: f32, color: egui::Color32) {
    let avail = (rect.width() - 12.0).max(12.0);
    let shown = truncate_to_width(p, text, egui::FontId::proportional(size), color, avail);
    crate::shaped::draw(p, rect.center(), egui::Align2::CENTER_CENTER, &shown, egui::FontId::proportional(size), color);
}

/// A column header as icon + title, the pair centred in the cell; the
/// icon is dropped when the column is too narrow for both.
pub(crate) fn header_icon_text(p: &egui::Painter, rect: egui::Rect, icon: &str, text: &str, color: egui::Color32) {
    const GAP: f32 = 5.0;
    let font = egui::FontId::proportional(9.5);
    let icon_font = crate::fonts::icon(12.5);
    let iw = p.layout_no_wrap(icon.to_string(), icon_font.clone(), color).size().x;
    let avail = (rect.width() - 12.0).max(12.0);
    let tw = p.layout_no_wrap(text.to_string(), font.clone(), color).size().x;
    if iw + GAP + tw > avail {
        let shown = truncate_to_width(p, text, font.clone(), color, avail);
        crate::shaped::draw(p, rect.center(), egui::Align2::CENTER_CENTER, &shown, font, color);
        return;
    }
    let x0 = rect.center().x - (iw + GAP + tw) / 2.0;
    p.stext(egui::pos2(x0, rect.center().y), egui::Align2::LEFT_CENTER, icon, icon_font, color);
    crate::shaped::draw(p, egui::pos2(x0 + iw + GAP, rect.center().y), egui::Align2::LEFT_CENTER, text, font, color);
}

/// Truncate `text` with an ellipsis so it fits `max_w` (painter-measured).
///
/// Widths come from `shaped` so the measurement matches what is drawn for the
/// scripts egui cannot shape itself, and the cut lands on grapheme boundaries:
/// slicing a Bengali consonant away from its matra leaves a dangling mark.
pub(crate) fn truncate_to_width(
    p: &egui::Painter,
    text: &str,
    font: egui::FontId,
    _color: egui::Color32,
    max_w: f32,
) -> String {
    use unicode_segmentation::UnicodeSegmentation;
    if crate::shaped::width(p, text, &font) <= max_w {
        return text.to_owned();
    }
    let parts: Vec<&str> = text.graphemes(true).collect();
    let mut lo = 0usize;
    let mut hi = parts.len();
    while lo < hi {
        let mid = (lo + hi + 1) / 2;
        let w = crate::shaped::width(p, &(parts[..mid].concat() + "…"), &font);
        if w <= max_w {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    parts[..lo].concat() + "…"
}

/// One-colour outline icons for categories and states, drawn as strokes so
/// they follow the theme's text colour in dark and light alike (the icon
/// font only has filled glyphs). `key` is a category or state name.
pub(crate) fn line_icon(p: &egui::Painter, center: egui::Pos2, size: f32, key: &str, color: egui::Color32) {
    let k = size / 16.0;
    let o = center - egui::vec2(8.0 * k, 8.0 * k);
    let pt = |x: f32, y: f32| o + egui::vec2(x * k, y * k);
    let st = egui::Stroke::new(1.35_f32 * k.max(0.9), color);
    let line = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };
    let closed = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::closed_line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };
    let rrect = |x0: f32, y0: f32, x1: f32, y1: f32, rad: f32| {
        p.rect_stroke(egui::Rect::from_min_max(pt(x0, y0), pt(x1, y1)), rad * k, st, egui::StrokeKind::Middle);
    };
    let circle = |x: f32, y: f32, rad: f32| {
        p.circle_stroke(pt(x, y), rad * k, st);
    };
    let page = || {
        closed(&[(4.0, 1.5), (10.0, 1.5), (13.0, 4.5), (13.0, 14.5), (4.0, 14.5)]);
        line(&[(10.0, 1.5), (10.0, 4.5), (13.0, 4.5)]);
    };
    match key {
        "Image" => {
            rrect(1.5, 2.5, 14.5, 13.5, 2.0);
            circle(5.5, 6.0, 1.3);
            line(&[(2.0, 12.0), (6.0, 8.5), (9.0, 11.0), (11.0, 9.0), (14.0, 11.5)]);
        }
        "Music" => {
            line(&[(6.0, 12.0), (6.0, 3.5), (13.5, 2.0), (13.5, 10.5)]);
            line(&[(6.0, 6.0), (13.5, 4.5)]);
            circle(4.2, 12.2, 1.9);
            circle(11.7, 10.7, 1.9);
        }
        "Video" => {
            rrect(1.5, 4.0, 10.5, 12.0, 2.0);
            closed(&[(10.5, 7.0), (14.5, 4.8), (14.5, 11.2), (10.5, 9.0)]);
        }
        "Apps" => {
            rrect(2.0, 2.0, 7.0, 7.0, 1.2);
            rrect(9.0, 2.0, 14.0, 7.0, 1.2);
            rrect(2.0, 9.0, 7.0, 14.0, 1.2);
            rrect(9.0, 9.0, 14.0, 14.0, 1.2);
        }
        "Document" => {
            page();
            line(&[(6.0, 8.0), (11.0, 8.0)]);
            line(&[(6.0, 11.0), (11.0, 11.0)]);
        }
        "Compressed" => {
            page();
            line(&[(8.5, 2.0), (8.5, 3.0)]);
            line(&[(8.5, 4.5), (8.5, 5.5)]);
            line(&[(8.5, 7.0), (8.5, 8.0)]);
            rrect(7.3, 9.3, 9.7, 12.3, 0.6);
        }
        "All" => {
            closed(&[(1.5, 3.5), (6.0, 3.5), (7.5, 5.0), (14.5, 5.0), (14.5, 13.0), (1.5, 13.0)]);
        }
        "Downloading" => {
            line(&[(8.0, 2.0), (8.0, 10.5)]);
            line(&[(4.5, 7.0), (8.0, 10.5), (11.5, 7.0)]);
            line(&[(3.0, 13.5), (13.0, 13.5)]);
        }
        "Queued" => {
            line(&[(3.0, 4.0), (13.0, 4.0)]);
            line(&[(3.0, 8.0), (13.0, 8.0)]);
            line(&[(3.0, 12.0), (9.0, 12.0)]);
        }
        "Paused" => {
            circle(8.0, 8.0, 6.2);
            line(&[(6.5, 5.5), (6.5, 10.5)]);
            line(&[(9.5, 5.5), (9.5, 10.5)]);
        }
        "Completed" => {
            circle(8.0, 8.0, 6.2);
            line(&[(5.2, 8.2), (7.2, 10.2), (10.9, 6.2)]);
        }
        "Failed" => {
            circle(8.0, 8.0, 6.2);
            line(&[(5.8, 5.8), (10.2, 10.2)]);
            line(&[(10.2, 5.8), (5.8, 10.2)]);
        }
        "Unfinished" | "Incomplete" => {
            circle(8.0, 8.0, 6.2);
            line(&[(8.0, 4.8), (8.0, 8.0), (10.4, 9.6)]);
        }
        // ---- Settings rail (same strokes, so the two windows match) ----
        "Appearance" => {
            // A palette: rounded blob with a thumb hole and three paint dots.
            closed(&[(8.0, 1.8), (12.6, 3.4), (14.4, 7.6), (12.8, 11.2), (10.2, 11.2), (9.2, 12.6), (9.6, 14.2), (6.6, 14.3), (2.8, 12.0), (1.6, 7.8), (3.4, 3.6)]);
            circle(5.0, 7.0, 1.0);
            circle(8.0, 4.6, 1.0);
            circle(11.2, 6.4, 1.0);
        }
        "Engine" => {
            closed(&[(9.5, 1.5), (3.5, 9.0), (7.8, 9.0), (6.5, 14.5), (12.5, 6.8), (8.2, 6.8)]);
        }
        "Plugins" => {
            // A puzzle piece: one outline with a knob on top and on the right.
            let mut pts: Vec<(f32, f32)> = vec![(2.0, 5.0), (5.6, 5.0)];
            let knob = |pts: &mut Vec<(f32, f32)>, cx: f32, cy: f32, a0: f32, a1: f32| {
                for i in 0..=10 {
                    let a = (a0 + (a1 - a0) * i as f32 / 10.0).to_radians();
                    pts.push((cx + 1.75 * a.cos(), cy + 1.75 * a.sin()));
                }
            };
            knob(&mut pts, 7.35, 4.2, 150.0, 390.0);
            pts.extend([(9.1, 5.0), (12.2, 5.0), (12.2, 7.4)]);
            knob(&mut pts, 13.0, 9.15, 240.0, 480.0);
            pts.extend([(12.2, 10.9), (12.2, 14.0), (2.0, 14.0)]);
            closed(&pts);
        }
        // ---- Plugins page cards ----
        "ytdlp" => {
            // A video with a download arrow under it.
            rrect(1.5, 1.8, 14.5, 10.2, 2.0);
            closed(&[(6.6, 4.0), (10.2, 6.0), (6.6, 8.0)]);
            line(&[(8.0, 11.4), (8.0, 15.0)]);
            line(&[(6.2, 13.3), (8.0, 15.0), (9.8, 13.3)]);
        }
        "ffmpeg" => {
            // A film strip.
            rrect(1.5, 2.5, 14.5, 13.5, 2.0);
            line(&[(4.8, 2.5), (4.8, 13.5)]);
            line(&[(11.2, 2.5), (11.2, 13.5)]);
            line(&[(1.5, 8.0), (4.8, 8.0)]);
            line(&[(11.2, 8.0), (14.5, 8.0)]);
            line(&[(1.5, 5.2), (4.8, 5.2)]);
            line(&[(11.2, 5.2), (14.5, 5.2)]);
            line(&[(1.5, 10.8), (4.8, 10.8)]);
            line(&[(11.2, 10.8), (14.5, 10.8)]);
        }
        "Chromium" => {
            // Chrome / Edge / Brave / Opera: the ring, the hub and three spokes.
            circle(8.0, 8.0, 6.3);
            circle(8.0, 8.0, 2.5);
            for a in [-90.0f32, 30.0, 150.0] {
                let r = a.to_radians();
                let (sx, sy) = (8.0 + 2.5 * r.cos(), 8.0 + 2.5 * r.sin());
                let d = (a + 90.0).to_radians();
                line(&[(sx, sy), (sx + 5.4 * d.cos(), sy + 5.4 * d.sin())]);
            }
        }
        "Firefox" => {
            // The fox curled round the globe: a ring open at the upper left,
            // where its ear rises out of it, and its tail across the middle.
            // A fox's head: two pointed ears, the face narrowing to the
            // snout, two eyes. The logo's own swirl does not survive 16 px.
            closed(&[(2.0, 2.2), (5.6, 5.0), (10.4, 5.0), (14.0, 2.2), (13.6, 8.4), (8.0, 14.2), (2.4, 8.4)]);
            p.circle_filled(pt(5.9, 8.2), 0.95 * k, color);
            p.circle_filled(pt(10.1, 8.2), 0.95 * k, color);
            line(&[(6.8, 11.0), (8.0, 11.9), (9.2, 11.0)]);
        }
        "Browser" => {
            circle(8.0, 8.0, 6.3);
            line(&[(1.8, 8.0), (14.2, 8.0)]);
            line(&[(8.0, 1.7), (5.6, 5.0), (5.2, 8.0), (5.6, 11.0), (8.0, 14.3)]);
            line(&[(8.0, 1.7), (10.4, 5.0), (10.8, 8.0), (10.4, 11.0), (8.0, 14.3)]);
        }
        "Rules" => {
            line(&[(2.0, 4.0), (14.0, 4.0)]);
            line(&[(2.0, 8.0), (14.0, 8.0)]);
            line(&[(2.0, 12.0), (14.0, 12.0)]);
            p.circle_filled(pt(5.0, 4.0), 1.7 * k, color);
            p.circle_filled(pt(10.5, 8.0), 1.7 * k, color);
            p.circle_filled(pt(7.0, 12.0), 1.7 * k, color);
        }
        "Updates" => {
            line(&[(13.2, 6.0), (12.0, 3.8), (9.6, 2.3), (6.6, 2.2), (3.8, 3.8), (2.3, 6.6), (2.4, 9.6)]);
            line(&[(13.2, 2.4), (13.2, 6.0), (9.8, 6.0)]);
            line(&[(2.8, 10.0), (4.0, 12.2), (6.4, 13.7), (9.4, 13.8), (12.2, 12.2), (13.7, 9.4), (13.6, 6.4)]);
            line(&[(2.8, 13.6), (2.8, 10.0), (6.2, 10.0)]);
        }
        "Proxy" => {
            // Two linked boxes: your machine and the relay.
            rrect(1.5, 2.0, 7.0, 6.5, 1.2);
            rrect(9.0, 9.5, 14.5, 14.0, 1.2);
            line(&[(4.25, 6.5), (4.25, 11.75), (9.0, 11.75)]);
            line(&[(7.0, 4.25), (11.75, 4.25), (11.75, 9.5)]);
        }
        "Sounds" => {
            closed(&[(2.0, 6.0), (5.0, 6.0), (9.0, 2.5), (9.0, 13.5), (5.0, 10.0), (2.0, 10.0)]);
            line(&[(11.2, 5.6), (12.0, 7.0), (12.0, 9.0), (11.2, 10.4)]);
            line(&[(13.0, 3.6), (14.3, 6.0), (14.3, 10.0), (13.0, 12.4)]);
        }
        _ => page(),
    }
}

/// Room the thin scroll bar's strip takes beside the rows: margin, bar,
/// margin (see [`modern_scrollbars`]).
pub(crate) const SB_SPACE: f32 = 8.0;

/// Thin scroll bars: no track, a 4 px soft handle that takes the accent
/// while dragged. They sit in their own strip beside / below the rows
/// (floating over the rows let the last row show through the bar).
/// Applies to the scroll areas this `ui` creates next.
pub(crate) fn modern_scrollbars(ui: &mut egui::Ui) {
    let st = ui.style_mut();
    st.spacing.scroll = egui::style::ScrollStyle {
        floating: false,
        bar_width: 4.0,
        floating_width: 4.0,
        floating_allocated_width: 0.0,
        handle_min_length: 28.0,
        bar_inner_margin: 2.0,
        bar_outer_margin: 2.0,
        foreground_color: false,
        dormant_background_opacity: 0.0,
        active_background_opacity: 0.0,
        interact_background_opacity: 0.0,
        dormant_handle_opacity: 1.0,
        active_handle_opacity: 1.0,
        interact_handle_opacity: 1.0,
    };
    let v = &mut st.visuals;
    // egui lets scroll content paint a few pixels past its viewport; above
    // the list that put rows over the column titles while scrolling.
    v.clip_rect_margin = 0.0;
    v.extreme_bg_color = egui::Color32::TRANSPARENT;
    v.widgets.inactive.bg_fill = pl().dim.gamma_multiply(0.30);
    v.widgets.hovered.bg_fill = pl().dim.gamma_multiply(0.55);
    v.widgets.active.bg_fill = pl().primary;
    for w in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
        w.corner_radius = egui::CornerRadius::same(2);
    }
}

/// Name cell painted with ZERO widgets (icon + filename via the painter
/// only). egui labels always interact — even hover-only ones — which steals
/// row hover/clicks from the text; painted text cannot. A tinted category
/// mark and the file name on one line: the sidebar and the icon already say
/// the category, a second line repeating it was noise.
pub(crate) fn name_cell(p: &egui::Painter, rect: egui::Rect, icon: &str, fname: &str, cat: &str) {
    // One-colour outline mark, as in AB Download Manager: it follows the
    // theme instead of a colour per category.
    let _ = icon;
    line_icon(p, egui::pos2(rect.min.x + 17.0, rect.center().y), 16.0, cat, pl().txt.gamma_multiply(0.7));
    let tx = rect.min.x + 32.0;
    let max_tw = (rect.max.x - 8.0 - tx).max(20.0);
    let name = truncate_to_width(p, fname, egui::FontId::proportional(12.0), pl().txt, max_tw);
    // The file name may be in any script, so it is drawn shaped.
    crate::shaped::draw(
        p,
        egui::pos2(tx, rect.center().y),
        egui::Align2::LEFT_CENTER,
        &name,
        egui::FontId::proportional(12.0),
        pl().txt,
    );
}

/// Default / minimum widths per column.
pub(crate) fn col_default(c: SortCol) -> f32 {
    match c {
        SortCol::Name => 200.0,
        SortCol::Size => SIZE_W,
        SortCol::Status => STATUS_W,
        SortCol::Speed => SPEED_W,
        SortCol::Eta => ETA_W,
        SortCol::Date => DATE_W,
        SortCol::Folder => 180.0,
        SortCol::AvgSpeed => 84.0,
        SortCol::Took => 74.0,
    }
}

pub(crate) fn col_min(c: SortCol) -> f32 {
    match c {
        SortCol::Name => 160.0,
        SortCol::Size => 60.0,
        SortCol::Status => 84.0,
        SortCol::Speed => 56.0,
        SortCol::Eta => 56.0,
        SortCol::Date => 80.0,
        SortCol::Folder => 80.0,
        SortCol::AvgSpeed => 60.0,
        SortCol::Took => 56.0,
    }
}

/// "1:02:03" / "4:05" / "-": how long a finished download took.
pub(crate) fn took_text(secs: u64) -> String {
    match secs {
        0 => "-".into(),
        s if s >= 3600 => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
        s => format!("{}:{:02}", s / 60, s % 60),
    }
}

pub(crate) fn col_w_of(map: &std::collections::HashMap<SortCol, f32>, c: SortCol) -> f32 {
    map.get(&c).copied().unwrap_or(col_default(c))
}

/// The width of `col` while its right-hand divider is dragged by `dx`, as in
/// IDM: only that column changes, every column to its right moves along, and
/// the list scrolls sideways once the columns are wider than the window.
pub(crate) fn dragged_width(col: SortCol, start_w: f32, dx: f32) -> f32 {
    (start_w + dx).clamp(col_min(col), 900.0)
}

/// The title bar's minimize / maximize / close buttons.
pub(crate) const WIN_BTN_W: f32 = 36.0;

/// Uniform toolbar metrics: every action button shares one height.
pub(crate) const TOOL_H: f32 = 32.0;
/// Ledger's toolbar buttons: a large glyph over the label.
pub(crate) const LEDGER_TOOL_H: f32 = 54.0;
/// Petal's: a smaller glyph over a small label.
pub(crate) const PETAL_TOOL_H: f32 = 42.0;
/// Petal's download cards: the narrowest a grid card gets, its height, and
/// the gap between cards (both ways).
pub(crate) const PETAL_CARD_MIN_W: f32 = 260.0;
pub(crate) const PETAL_CARD_H: f32 = 124.0;
pub(crate) const PETAL_CARD_GAP: f32 = 14.0;

/// Petal's file badges: one tint per category (as in its sidebar).
pub(crate) fn petal_category_tint(cat: &str) -> egui::Color32 {
    let rgb = |c: u32| egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    match cat {
        "Compressed" => rgb(0xEA8A0C),
        "Document" => rgb(0x3B82F6),
        "Music" => rgb(0xC026D3),
        "Apps" | "Programs" => rgb(0x16A34A),
        "Video" => rgb(0xE11D48),
        "Image" => rgb(0x0891B2),
        _ => pl().dim,
    }
}

/// Ledger gives every toolbar action a colour of its own.
pub(crate) fn ledger_icon_color(icon: &str) -> egui::Color32 {
    let dark = pl().txt.r() > 128;
    // Classic: every tool in the text's ink, white on dark, black on light.
    if crate::skins::active() == "classic" {
        let _ = (icon, dark);
        return pl().txt;
    }
    let c = match icon {
        MI_ADD | MI_PLAY_CIRCLE => 0x2E9E44,
        MI_PAUSE_CIRCLE => 0xD98200,
        MI_STOP_CIRCLE => 0xC42B1C,
        MI_REORDER => 0x0078D4,
        MI_PUBLIC => 0x8250DF,
        MI_QUEUE_PLAY => 0x0078D4,
        MI_STOP => 0xC42B1C,
        MI_DELETE => 0xC42B1C,
        MI_DELETE_SWEEP => 0xD9480F,
        MI_TUNE => 0x5C6BC0,
        MI_ALARM => 0x0E8A7E,
        MI_MAGNET => 0xB4232F,
        _ => if dark { 0xB0B0B0 } else { 0x5F5F5F },
    };
    let col = egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
    if dark { mix(col, egui::Color32::WHITE, 0.25) } else { col }
}
/// Gap between toolbar buttons (`.toolbar { gap: 4px }`).
pub(crate) const TOOL_GAP: f32 = 4.0;

/// A toolbar glyph centred at `c`, `size` px: the icon font's, except the
/// torrent magnet, which the font does not have and is drawn here.
pub(crate) fn draw_tool_glyph(p: &egui::Painter, c: egui::Pos2, icon: &str, size: f32, color: egui::Color32) {
    if icon == MI_MAGNET {
        draw_magnet(p, c, size, color);
    } else if let Some(line) = classic_outline(icon).filter(|_| crate::skins::active() == "classic") {
        // Classic draws its tools as line art (as Scheduler and Options
        // are): the filled glyphs swapped for their outlined forms.
        if icon == MI_STOP_CIRCLE {
            // Stop All: a ring with an empty square in it.
            let st = egui::Stroke::new((size / 15.0).max(1.3), color);
            p.circle_stroke(c, size * 0.40, st);
            let h = size * 0.14;
            p.rect_stroke(egui::Rect::from_center_size(c, egui::vec2(h * 2.0, h * 2.0)), 1.0, st, egui::StrokeKind::Middle);
        } else if icon == MI_DELETE_SWEEP {
            // Delete Completed: an outlined bin with the sweep lines before it.
            p.stext(egui::pos2(c.x + size * 0.14, c.y), egui::Align2::CENTER_CENTER, line, crate::fonts::icon(size * 0.86), color);
            let st = egui::Stroke::new((size / 16.0).max(1.2), color);
            for (k, len) in [(-0.16_f32, 0.30_f32), (0.02, 0.24), (0.20, 0.18)] {
                let y = c.y + size * k;
                let x1 = c.x - size * 0.22;
                p.line_segment([egui::pos2(x1 - size * len, y), egui::pos2(x1, y)], st);
            }
        } else {
            p.stext(c, egui::Align2::CENTER_CENTER, line, crate::fonts::icon(size), color);
        }
    } else {
        p.stext(c, egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(size), color);
    }
}

/// Classic's outlined form of a filled toolbar glyph (None = already line art).
pub(crate) fn classic_outline(icon: &str) -> Option<&'static str> {
    match icon {
        MI_PAUSE_CIRCLE => Some("\u{e036}"),   // pause_circle_outline
        MI_STOP => Some("\u{e3c6}"),
        MI_STOP_CIRCLE => Some(""),           // crop_square: an empty square
        MI_DELETE | MI_DELETE_FOREVER | MI_DELETE_SWEEP => Some("\u{e92e}"), // delete_outline
        _ => None,
    }
}

/// A horseshoe magnet, poles down, as in the usual torrent / magnet-link
/// sign: a thick U with the pole tips marked off.
pub(crate) fn draw_magnet(p: &egui::Painter, c: egui::Pos2, size: f32, color: egui::Color32) {
    let k = size / 24.0;
    // Limb thickness: lighter in Classic, whose tools are line art.
    let th = if crate::skins::active() == "classic" { 3.2 * k } else { 4.2 * k };
    let r = 7.0 * k; // centre-line radius of the bend
    let top = c.y - 2.5 * k; // centre of the bend
    let foot = c.y + 9.0 * k; // bottom of the poles
    let stroke = egui::Stroke::new(th, color);
    // The bend: a half circle over the top.
    let n = 18;
    let arc: Vec<egui::Pos2> = (0..=n)
        .map(|i| {
            let a = std::f32::consts::PI * (i as f32 / n as f32);
            egui::pos2(c.x - r * a.cos(), top - r * a.sin())
        })
        .collect();
    p.add(egui::Shape::line(arc, stroke));
    // The two limbs, then a small gap, then the pole tips (drawn apart,
    // so the mark reads on any toolbar colour).
    let tip = 3.6 * k;
    let gap = 1.6 * k;
    for x in [c.x - r, c.x + r] {
        p.line_segment([egui::pos2(x, top), egui::pos2(x, foot - tip - gap)], stroke);
        p.rect_filled(
            egui::Rect::from_min_max(egui::pos2(x - th / 2.0, foot - tip), egui::pos2(x + th / 2.0, foot)),
            0.6 * k,
            color,
        );
    }
}

/// Toolbar label sizes: Craft's label beside its glyph, Ledger's and
/// Petal's under it.
pub(crate) const CRAFT_TOOL_FONT: f32 = 11.0;
pub(crate) const STACKED_TOOL_FONT: f32 = 11.0;

/// Craft's toolbar this frame: labels under small glyphs (a window too
/// narrow for its labels beside the glyphs), instead of glyphs alone.
pub(crate) static CRAFT_STACKED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// The layout the toolbar settled on last frame: going back from stacked to
/// labels-beside needs some room to spare, or a width right at the edge
/// flips it every frame (the toolbar blinked).
/// Craft's labels-beside-icons toolbar with tighter padding: tried before
/// the stacked one when the normal padding does not fit (a Bangla toolbar at
/// the default window width).
pub(crate) static CRAFT_TIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) static CRAFT_LAST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Craft's stacked buttons: a small glyph over a small label.
pub(crate) const CRAFT_STACKED_H: f32 = 44.0;

pub(crate) fn craft_stacked() -> bool {
    CRAFT_STACKED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Classic's toolbar labels: one line, or two when wider than a classic
/// button ("Delete Completed" as "Delete" over "Completed"), split at the
/// space nearest the middle.
/// Classic's toolbar is on its tighter fit (narrower buttons, labels cut a
/// little sooner) so every tool fits the default window.
pub(crate) static CLASSIC_TIGHT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub(crate) fn classic_tight() -> bool {
    CLASSIC_TIGHT.load(std::sync::atomic::Ordering::Relaxed)
}

pub(crate) fn classic_label_lines(p: &egui::Painter, label: &str) -> Vec<String> {
    // One row, as a classic toolbar draws them: a label longer than the
    // button ends in "…" ("Delete C…"), never a second line.
    let max: f32 = if classic_tight() { 54.0 } else { 62.0 };
    let font = egui::FontId::proportional(STACKED_TOOL_FONT);
    let w = |s: &str| crate::shaped::measure(p, s, &font, None).x;
    if w(label) <= max {
        return vec![label.to_string()];
    }
    let mut cut: String = label.to_string();
    while !cut.is_empty() {
        cut.pop();
        let t = format!("{}…", cut.trim_end());
        if w(&t) <= max {
            return vec![t];
        }
    }
    vec![label.to_string()]
}

/// The width of a labelled toolbar button in the active look (what
/// [`tool_button`] allocates), so a toolbar can tell whether every button
/// fits with its label before it draws any.
pub(crate) fn tool_w(ui: &egui::Ui, label: &str) -> f32 {
    let look = crate::skins::active();
    let stacked = look == "craft" && craft_stacked();
    let size = if look == "craft" && !stacked { CRAFT_TOOL_FONT } else { STACKED_TOOL_FONT };
    // Through the shaper: egui's own layout gets Bangla widths wrong.
    let lw = crate::shaped::measure(ui.painter(), label, &egui::FontId::proportional(size), None).x;
    match look {
        "petal" => (lw + 14.0).max(46.0),
        "classic" => {
            let p = ui.painter();
            let lines = classic_label_lines(p, label);
            let widest = lines
                .iter()
                .map(|l| crate::shaped::measure(p, l, &egui::FontId::proportional(size), None).x)
                .fold(0.0_f32, f32::max);
            if classic_tight() { (widest + 6.0).max(36.0) } else { (widest + 10.0).max(40.0) }
        }
        "ledger" => (lw + 12.0).max(48.0),
        _ if stacked => (lw + 12.0).max(44.0),
        // Glyph centred at 13, label from 24, 8 px after it: compact
        // enough that every label fits beside its glyph at the default
        // window width.
        _ if CRAFT_TIGHT.load(std::sync::atomic::Ordering::Relaxed) => 19.0 + lw + 5.0,
        _ => 24.0 + lw + 8.0,
    }
}

/// Toolbar button: icon above label, content-sized width, uniform height.
/// Manual-input version: reserves space, paints (hover from caller),
/// returns the hit rect for the caller to record. Never reads responses.
///
/// The width follows the concept's `.tool-btn` (`padding: 6px 8px;
/// min-width: 55px`): the label decides it, so the buttons stay packed
/// together at the left of the bar instead of stretching across the card.
///
/// The only fill a button ever carries is the hover wash — no action is
/// pre-highlighted, so nothing reads as permanently selected.
pub(crate) fn tool_button(
    ui: &mut egui::Ui,
    man: &ManState,
    icon: &str,
    label: &str,
    enabled: bool,
    tip: &str,
) -> egui::Rect {
    // Icon beside the label, 32 px tall; an empty label makes an icon-only
    // square (Settings at the far end).
    let font = egui::FontId::proportional(CRAFT_TOOL_FONT);
    let look = crate::skins::active();
    let craft_stack = look == "craft" && craft_stacked();
    let ledger = look == "ledger" || look == "classic" || look == "petal" || craft_stack;
    let w = if !label.is_empty() {
        tool_w(ui, label)
    } else if craft_stack {
        CRAFT_STACKED_H
    } else if look == "petal" {
        PETAL_TOOL_H
    } else if ledger {
        LEDGER_TOOL_H
    } else {
        TOOL_H
    };
    let h = if look == "petal" {
        PETAL_TOOL_H
    } else if craft_stack {
        CRAFT_STACKED_H
    } else if ledger {
        LEDGER_TOOL_H
    } else {
        TOOL_H
    };
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    // Screen readers (Narrator, NVDA): the button's name, though it is painted.
    let spoken = if label.is_empty() { tip.to_string() } else { label.to_string() };
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, enabled, &spoken));
    let hov = enabled && man.hover(&rect);
    let p = ui.painter();
    if ledger {
        // A flat button: a pale wash and a hairline under the pointer, a
        // coloured glyph over its label.
        if hov {
            if look == "petal" || craft_stack {
                p.rect_filled(rect, if craft_stack { 8.0 } else { 10.0 }, pl().surface_lt);
            } else {
                p.rect(rect, 2.0, pl().surface_lt, egui::Stroke::new(1.0_f32, pl().sel_bd.gamma_multiply(0.6)), egui::StrokeKind::Inside);
            }
        }
        let ic = if !enabled {
            pl().dim.gamma_multiply(0.5)
        } else if look == "petal" {
            // Petal: every glyph in the text's ink, as Craft draws them
            // (black on light, white on dark); only Add download is blue.
            pl().txt
        } else if look == "classic" {
            // Classic: every action in the text's ink.
            ledger_icon_color(icon)
        } else {
            // Ledger: the text's ink (black on light, white on dark).
            pl().txt
        };
        let tc = if enabled { pl().txt } else { pl().dim.gamma_multiply(0.6) };
        if label.is_empty() {
            draw_tool_glyph(p, rect.center(), icon, if craft_stack { 18.0 } else { 24.0 }, ic);
        } else {
            if look == "classic" {
                // A coloured glyph over one or two short lines.
                let lines = classic_label_lines(p, label);
                // 20 px: the glyphs' lines read lighter than at 22.
                draw_tool_glyph(p, egui::pos2(rect.center().x, rect.min.y + 17.0), icon, 20.0, ic);
                let ys: &[f32] = if lines.len() > 1 { &[37.0, 48.0] } else { &[42.0] };
                for (line, y) in lines.iter().zip(ys) {
                    p.stext(egui::pos2(rect.center().x, rect.min.y + y), egui::Align2::CENTER_CENTER, line, egui::FontId::proportional(STACKED_TOOL_FONT), tc);
                }
                if enabled && !tip.is_empty() && hov {
                    hover_tip(ui, label, tip);
                }
                return rect;
            }
            let (isz, lsz, iy, ly) = if look == "petal" {
                (17.0, STACKED_TOOL_FONT, 14.0, 8.0)
            } else if craft_stack {
                (16.0, STACKED_TOOL_FONT - 0.5, 14.0, 9.0)
            } else {
                (22.0, STACKED_TOOL_FONT, 20.0, 10.0)
            };
            draw_tool_glyph(p, egui::pos2(rect.center().x, rect.min.y + iy), icon, isz, ic);
            p.stext(egui::pos2(rect.center().x, rect.max.y - ly), egui::Align2::CENTER_CENTER, label.to_string(), egui::FontId::proportional(lsz), tc);
        }
        if enabled && !tip.is_empty() && hov {
            hover_tip(ui, label, tip);
        }
        return rect;
    }
    if hov {
        p.rect_filled(rect, 8.0, pl().surface_lt);
    }
    let c = if !enabled {
        pl().dim.gamma_multiply(0.6)
    } else if hov {
        pl().txt
    } else {
        pl().txt.gamma_multiply(0.75)
    };
    if label.is_empty() {
        p.stext(rect.center(), egui::Align2::CENTER_CENTER, icon.to_string(), crate::fonts::icon(17.0), c);
    } else {
        let tight = CRAFT_TIGHT.load(std::sync::atomic::Ordering::Relaxed);
        draw_tool_glyph(p, egui::pos2(rect.min.x + if tight { 10.0 } else { 13.0 }, rect.center().y), icon, 14.0, c);
        p.stext(
            egui::pos2(rect.min.x + if tight { 19.0 } else { 24.0 }, rect.center().y),
            egui::Align2::LEFT_CENTER,
            label.to_string(),
            font,
            c,
        );
    }
    if enabled && !tip.is_empty() && hov {
        hover_tip(ui, label, tip);
    }
    rect
}

/// The toolbar's tooltip at the pointer (for a control under it now).
pub(crate) fn hover_tip(ui: &egui::Ui, key: &str, tip: &str) {
    egui::Tooltip::always_open(
        ui.ctx().clone(),
        ui.layer_id(),
        ui.id().with(("toolbar_tip", key)),
        egui::PopupAnchor::Pointer,
    )
    .gap(12.0)
    .show(|ui| {
        // Near the window's edge the tooltip has little room, and a plain
        // label broke into one word a line (issue #10, at ~500 px wide).
        // Short tips stay on one line, long ones wrap at a readable width.
        ui.set_min_width(tip.chars().count().min(42) as f32 * 6.4);
        if crate::shaped::needs_shaping(tip) {
            // Bangla and the like: egui's label cannot shape them.
            ui.set_max_width(280.0);
            let color = ui.visuals().text_color();
            crate::shaped::label(ui, tip, egui::FontId::proportional(12.5), color, true);
        } else {
            ui.add(egui::Label::new(tip).wrap_mode(egui::TextWrapMode::Wrap));
        }
    });
}

/// Add-URL button: the same metrics and the same hover-only wash as the other
/// toolbar buttons. When a download link is sitting on the clipboard it lights
/// up in the accent colour (a soft breathing tint) so the user knows where to
/// click, instead of a banner pushing the list down.
pub(crate) fn add_url_button(ui: &mut egui::Ui, man: &ManState, hot: bool) -> egui::Rect {
    match crate::skins::active() {
        "ledger" | "classic" => return tool_button(ui, man, MI_ADD, crate::i18n::t("Add URL"), true, if hot { "A download link is on the clipboard: click to add it" } else { "Add a download by URL" }),
        "craft" if craft_stacked() => {
            let r = tool_button(ui, man, MI_ADD, crate::i18n::t("Add URL"), true, if hot { "A download link is on the clipboard: click to add it" } else { "Add a download by URL" });
            if hot {
                ui.painter().rect_stroke(r.shrink(1.0), 8.0, egui::Stroke::new(1.5_f32, pl().acc), egui::StrokeKind::Inside);
            }
            return r;
        }
        "petal" => {
            // A filled pill in the accent: the one loud control. It takes the
            // link on the clipboard, like Add URL everywhere else.
            let label = crate::i18n::t("Add URL").to_string();
            let font = egui::FontId::proportional(13.0);
            let lw = ui.painter().layout_no_wrap(label.clone(), font.clone(), egui::Color32::WHITE).size().x;
            let (rect, _) = ui.allocate_exact_size(egui::vec2(16.0 + 18.0 + 8.0 + lw + 18.0, TOOL_H + 4.0), egui::Sense::hover());
            let hov = man.hover(&rect);
            let p = ui.painter();
            let fill = if hov { pl().acc2 } else { pl().acc };
            p.rect_filled(rect, rect.height() / 2.0, fill);
            if hot {
                p.rect_stroke(rect.expand(2.5), rect.height() / 2.0 + 2.5, egui::Stroke::new(2.0_f32, pl().acc.gamma_multiply(0.45)), egui::StrokeKind::Outside);
            }
            p.stext(egui::pos2(rect.min.x + 25.0, rect.center().y), egui::Align2::CENTER_CENTER, MI_ADD, crate::fonts::icon(18.0), egui::Color32::WHITE);
            p.stext(egui::pos2(rect.min.x + 42.0, rect.center().y), egui::Align2::LEFT_CENTER, label, font, egui::Color32::WHITE);
            if hov {
                hover_tip(ui, "petal_add_url", if hot { "A download link is on the clipboard: click to add it" } else { "Add a download by URL (a link on the clipboard is filled in)" });
            }
            return rect;
        }
        _ => {}
    }
    let label = crate::i18n::t("Add URL").to_string();
    let font = egui::FontId::proportional(CRAFT_TOOL_FONT);
    let (rect, _) = ui.allocate_exact_size(egui::vec2(tool_w(ui, &label), TOOL_H), egui::Sense::hover());
    let hov = man.hover(&rect);
    let p = ui.painter();
    // A link waiting on the clipboard: the button's background glows
    // gently (one slow breath every 2.4 s) for the first seconds, then
    // stays softly highlighted.
    if hot {
        let now = ui.input(|i| i.time);
        let since_id = egui::Id::new("add_url_hot_since");
        let since = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(since_id, || now));
        let animate = now - since < 9.6;
        let pulse = if animate { breath(now - since) } else { 0.35 };
        if animate {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
        p.rect_filled(rect, 8.0, pl().primary.gamma_multiply(0.08 + 0.22 * pulse));
    } else {
        ui.ctx().data_mut(|d| d.remove::<f64>(egui::Id::new("add_url_hot_since")));
    }
    // Like the other toolbar buttons: no fill of its own, a wash on hover.
    if hov {
        p.rect_filled(rect, 8.0, pl().surface_lt);
    }
    let c = if hov { pl().txt } else { pl().txt.gamma_multiply(0.75) };
    let tight = CRAFT_TIGHT.load(std::sync::atomic::Ordering::Relaxed);
    p.stext(
        egui::pos2(rect.min.x + if tight { 10.0 } else { 13.0 }, rect.center().y),
        egui::Align2::CENTER_CENTER,
        MI_ADD.to_string(),
        crate::fonts::icon(15.0),
        c,
    );
    p.stext(
        egui::pos2(rect.min.x + if tight { 19.0 } else { 24.0 }, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        font,
        c,
    );
    if hov {
        egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), ui.id().with("toolbar_tip_add_url"), egui::PopupAnchor::Pointer)
            .gap(12.0)
            .show(|ui| {
                ui.label(if hot { "A download link is on the clipboard: click to add it" } else { "Add a download by URL" });
            });
    }
    rect
}
