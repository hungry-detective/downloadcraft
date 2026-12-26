//! The Pelican layout: the main window laid out like the Pelican Down
//! download manager (github.com/myominnoo/pelican-down), so its users feel at
//! home. Written here from scratch: Pelican Down carries no licence, so only
//! its look (sizes, colours, the order of things) is followed, never its code.
//!
//! - Title bar (the side colour; sizes, menus and window buttons as in every
//!   other layout): the mark and name, **File**, **Tasks**, **Tools**,
//!   **Theme**, **Help**, then from the right: the window buttons, an
//!   update, All / Not done / Done and Search (an icon that opens into a
//!   box).
//! - Side list (190 px, 46 when narrow): the list's title and count, the
//!   actions, **Downloads** (All and the types), **Queues**, and Settings at
//!   the foot.
//! - The list column: a row of outlined tools (Limit and Settings before
//!   More; words drop to icons when the row is short), the list (a table) in
//!   a rounded card, and the address box under it.
//! - The details pane (276 px, in a window 980 px or wider): the selected
//!   download, or a summary.
//!
//! Every click goes through the manual hit list (`HitKind::Pel`,
//! `pelican_act`) like the rest of the window. Text is Figtree (bundled,
//! SIL Open Font License), as Pelican Down's is.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

/// Title bar height: the same as every other layout's, so changing layout
/// does not move it.
pub(crate) const PEL_TB_H: f32 = TB_H;
/// Side list widths: full, and icons only.
const SIDE_W: f32 = 190.0;
const SIDE_NARROW_W: f32 = 46.0;
/// Details pane width, and the narrowest window that shows it.
const DETAILS_W: f32 = 276.0;
const DETAILS_FROM: f32 = 980.0;
/// Body text size (Pelican's "Normal").
const BODY: f32 = 13.0;

// Pel action codes (`HitKind::Pel`).
const PART_ALL: u16 = 10;
const SIDE_TOGGLE: u16 = 40;
const LIMIT_SWITCH: u16 = 50;
const LIMIT_OPEN: u16 = 51;
const ENTRY_ADD: u16 = 60;
const SEARCH_CLEAR: u16 = 61;
const SEARCH_OPEN: u16 = 62;
const DET_MAIN: u16 = 70;
const DET_FOLDER: u16 = 71;
const DET_PROPS: u16 = 72;
const UPDATE: u16 = 90;
const UPDATE_RESTART: u16 = 91;

/// Search's box: 0 shut (an icon), 1 just opened, 2 has had the keyboard.
const SEARCH_STATE: &str = "pel_search_state";
/// Limit's control in the tool row: full and with the word left out.
const LIMIT_PAD: f32 = 10.0 + 16.0 + 6.0 + 8.0 + 30.0 + 8.0;
const LIMIT_SMALL_W: f32 = 70.0;

// ---- colours: Pelican's names for the palette's roles ----
fn ink() -> egui::Color32 {
    pl().txt
}
fn quiet() -> egui::Color32 {
    pl().dim
}
fn line() -> egui::Color32 {
    pl().card_bd
}
fn card() -> egui::Color32 {
    pl().surface
}
fn side() -> egui::Color32 {
    pl().header_bg
}
fn page() -> egui::Color32 {
    pl().bg
}
fn sel() -> egui::Color32 {
    pl().track
}
fn hover() -> egui::Color32 {
    pl().surface_lt
}
fn bubble() -> egui::Color32 {
    pl().sel_bg
}
fn is_dark() -> bool {
    let b = pl().bg;
    (b.r() as u32 + b.g() as u32 + b.b() as u32) < 384
}
/// The blue as ink: lighter on dark (unless the user picked an accent).
fn accent() -> egui::Color32 {
    let p = pl();
    if !is_dark() {
        p.primary
    } else if p.primary == crate::skins::PELICAN_DARK.primary {
        p.secondary
    } else {
        mix(p.primary, egui::Color32::WHITE, 0.35)
    }
}
/// The blue a main button is filled with (white text on it).
fn brand() -> egui::Color32 {
    pl().primary
}

fn f(size: f32) -> egui::FontId {
    crate::fonts::fig(size)
}
fn fm(size: f32) -> egui::FontId {
    crate::fonts::fig_med(size)
}
fn fs(size: f32) -> egui::FontId {
    crate::fonts::fig_semi(size)
}

fn text_w(p: &egui::Painter, t: &str, font: &egui::FontId) -> f32 {
    crate::shaped::width(p, t, font)
}

/// `t` left-aligned at `x`, centred on `cy`, cut with "…" to `max_w`.
fn put(p: &egui::Painter, x: f32, cy: f32, t: &str, font: egui::FontId, color: egui::Color32, max_w: f32) {
    let shown = truncate_to_width(p, t, font.clone(), color, max_w.max(8.0));
    crate::shaped::draw(p, egui::pos2(x, cy), egui::Align2::LEFT_CENTER, &shown, font, color);
}

/// The filter split into Pelican's part (0 all, 1 not done, 2 done) and the
/// side list's choice ("All", a type, or "q:<queue>").
pub(crate) fn pel_split(filter: &str) -> (u8, String) {
    match filter {
        "All" | "" => (0, "All".into()),
        "Incomplete" | "Unfinished" => (1, "All".into()),
        "Completed" | "Finished" => (2, "All".into()),
        f if f.starts_with("q:") => (0, f.into()),
        f => match f.split_once('/') {
            Some(("Incomplete" | "Unfinished", c)) => (1, c.into()),
            Some(("Completed" | "Finished", c)) => (2, c.into()),
            _ => (0, f.into()),
        },
    }
}

/// The filter for a part and a side-list choice (`pel_split` reversed).
pub(crate) fn pel_join(part: u8, pick: &str) -> String {
    let all = pick == "All" || pick.is_empty();
    match (part, all) {
        (1, true) => "Incomplete".into(),
        (2, true) => "Completed".into(),
        (1, false) => format!("Incomplete/{pick}"),
        (2, false) => format!("Completed/{pick}"),
        (_, true) => "All".into(),
        (_, false) => pick.into(),
    }
}

/// The types in the side list: (filter key, label, glyph).
const TYPES: [(&str, &str, &str); 6] = [
    ("Compressed", "Compressed", "box"),
    ("Document", "Documents", "doc"),
    ("Music", "Music", "music"),
    ("Image", "Pictures", "picture"),
    ("Apps", "Programs", "window"),
    ("Video", "Video", "video"),
];

/// A file type's glyph.
fn type_glyph(cat: &str) -> &'static str {
    TYPES.iter().find(|t| t.0 == cat).map(|t| t.2).unwrap_or("file")
}

/// Simple line icons, 16 px, one weight, one colour, drawn here.
pub(crate) fn pel_glyph(p: &egui::Painter, c: egui::Pos2, name: &str, ink: egui::Color32) {
    use std::f32::consts::{PI, TAU};
    let st = egui::Stroke::new(1.3_f32, ink);
    let at = |x: f32, y: f32| c + egui::vec2(x, y);
    let pen = |v: &[(f32, f32)]| {
        p.add(egui::Shape::line(v.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    let shut = |v: &[(f32, f32)]| {
        p.add(egui::Shape::closed_line(v.iter().map(|q| at(q.0, q.1)).collect(), st));
    };
    let frame = |x: f32, y: f32, x2: f32, y2: f32, r: f32| {
        p.rect_stroke(egui::Rect::from_min_max(at(x, y), at(x2, y2)), r, st, egui::StrokeKind::Middle);
    };
    let arc = |cx: f32, cy: f32, r: f32, a0: f32, a1: f32| {
        let n = 18;
        let pts: Vec<egui::Pos2> = (0..=n).map(|k| a0 + (a1 - a0) * k as f32 / n as f32).map(|t| at(cx + t.cos() * r, cy + t.sin() * r)).collect();
        p.add(egui::Shape::line(pts, st));
    };
    match name {
        "add" => {
            pen(&[(-6.0, 0.0), (6.0, 0.0)]);
            pen(&[(0.0, -6.0), (0.0, 6.0)]);
        }
        "batch" => {
            frame(-6.0, -6.0, 2.5, 2.5, 1.5);
            pen(&[(5.0, -2.5), (6.0, -2.5), (6.0, 6.0), (-2.5, 6.0), (-2.5, 5.0)]);
        }
        "magnet" => {
            arc(0.0, 0.5, 5.0, 0.0, PI);
            arc(0.0, 0.5, 1.8, 0.0, PI);
            pen(&[(-5.0, 0.5), (-5.0, -6.0), (-1.8, -6.0), (-1.8, 0.5)]);
            pen(&[(5.0, 0.5), (5.0, -6.0), (1.8, -6.0), (1.8, 0.5)]);
            pen(&[(-5.0, -3.5), (-1.8, -3.5)]);
            pen(&[(5.0, -3.5), (1.8, -3.5)]);
        }
        "globe" => {
            p.circle_stroke(c, 6.5, st);
            p.add(egui::Shape::ellipse_stroke(c, egui::vec2(2.8, 6.5), st));
            pen(&[(-6.5, 0.0), (6.5, 0.0)]);
        }
        "calendar" => {
            frame(-6.0, -5.0, 6.0, 6.0, 2.0);
            pen(&[(-6.0, -1.5), (6.0, -1.5)]);
            pen(&[(-3.0, -7.0), (-3.0, -3.5)]);
            pen(&[(3.0, -7.0), (3.0, -3.5)]);
        }
        "all" => {
            pen(&[(0.0, -6.5), (0.0, 2.0)]);
            pen(&[(-3.2, -1.2), (0.0, 2.0), (3.2, -1.2)]);
            pen(&[(-6.5, 1.5), (-6.5, 6.0), (6.5, 6.0), (6.5, 1.5)]);
        }
        "box" => {
            frame(-5.5, -2.0, 5.5, 6.0, 1.5);
            frame(-6.5, -6.0, 6.5, -2.0, 1.5);
            pen(&[(-2.0, 1.5), (2.0, 1.5)]);
        }
        "doc" => {
            frame(-4.5, -6.0, 4.5, 6.0, 1.5);
            for y in [-2.5, 0.2, 2.9] {
                pen(&[(-2.2, y), (2.2, y)]);
            }
        }
        "music" => {
            for (x, h) in [(-5.0, 2.5), (-1.7, 6.0), (1.7, 3.5), (5.0, 5.0)] {
                pen(&[(x, -h), (x, h)]);
            }
        }
        "picture" => {
            frame(-6.5, -5.0, 6.5, 5.0, 1.5);
            pen(&[(-6.0, 4.0), (-2.0, -0.5), (1.0, 2.5), (3.0, 0.5), (6.0, 3.5)]);
            p.circle_stroke(at(2.5, -2.2), 1.1, st);
        }
        "window" => {
            frame(-6.5, -5.5, 6.5, 5.5, 1.5);
            pen(&[(-6.5, -2.0), (6.5, -2.0)]);
        }
        "video" => {
            frame(-6.5, -5.0, 6.5, 5.0, 2.0);
            p.add(egui::Shape::convex_polygon(vec![at(-1.8, -2.6), at(2.8, 0.0), at(-1.8, 2.6)], ink, egui::Stroke::NONE));
        }
        "queue" => {
            for y in [-4.0, 0.0, 4.0] {
                pen(&[(-5.5, y), (5.5, y)]);
            }
        }
        "wait" => {
            p.circle_stroke(c, 6.0, st);
            pen(&[(0.0, -3.5), (0.0, 0.0), (2.8, 1.5)]);
        }
        // Settings: the same icon as in every other layout.
        "gear" => {
            p.stext(c, egui::Align2::CENTER_CENTER, MI_TUNE, crate::fonts::icon(16.0), ink);
        }
        "left" => pen(&[(2.0, -4.5), (-2.5, 0.0), (2.0, 4.5)]),
        "right" => pen(&[(-2.0, -4.5), (2.5, 0.0), (-2.0, 4.5)]),
        "start" => shut(&[(-3.5, -5.5), (5.5, 0.0), (-3.5, 5.5)]),
        "stop" => frame(-4.5, -4.5, 4.5, 4.5, 1.5),
        "stopall" => {
            frame(-3.0, -3.0, 5.5, 5.5, 1.5);
            pen(&[(-5.5, 3.0), (-5.5, -5.5), (3.0, -5.5)]);
        }
        "trash" => {
            pen(&[(-6.0, -4.0), (6.0, -4.0)]);
            pen(&[(-2.0, -4.0), (-2.0, -6.0), (2.0, -6.0), (2.0, -4.0)]);
            pen(&[(-4.5, -4.0), (-3.8, 6.0), (3.8, 6.0), (4.5, -4.0)]);
        }
        "clean" => {
            pen(&[(-6.5, 0.5), (-4.0, 3.0), (0.5, -3.0)]);
            pen(&[(2.5, 0.0), (6.5, 4.0)]);
            pen(&[(6.5, 0.0), (2.5, 4.0)]);
        }
        "more" => {
            for x in [-4.5, 0.0, 4.5] {
                p.circle_filled(at(x, 0.0), 1.3, ink);
            }
        }
        "search" => {
            p.circle_stroke(at(-1.0, -1.0), 4.8, st);
            pen(&[(2.5, 2.5), (6.0, 6.0)]);
        }
        "close" => {
            pen(&[(-4.0, -4.0), (4.0, 4.0)]);
            pen(&[(4.0, -4.0), (-4.0, 4.0)]);
        }
        "down" => {
            pen(&[(0.0, -5.5), (0.0, 5.5)]);
            pen(&[(-4.0, 1.5), (0.0, 5.5), (4.0, 1.5)]);
        }
        "speed" => {
            arc(0.0, 1.5, 6.2, PI * 0.85, PI * 2.15);
            pen(&[(0.0, 1.5), (3.0, -2.0)]);
        }
        "info" => {
            p.circle_stroke(c, 6.0, st);
            pen(&[(0.0, -0.5), (0.0, 3.0)]);
            p.circle_filled(at(0.0, -3.0), 0.9, ink);
        }
        "update" => {
            arc(0.0, 0.0, 5.5, 0.4, TAU - 0.9);
            pen(&[(5.5, -5.0), (4.8, -1.6), (1.6, -2.6)]);
        }
        // a sheet with a folded corner
        _ => shut(&[(-4.5, -6.0), (1.5, -6.0), (4.5, -3.0), (4.5, 6.0), (-4.5, 6.0)]),
    }
}

impl CraftApp {
    /// Who handles a Pelican control (`HitKind::Pel`).
    pub(crate) fn pelican_act(&mut self, ctx: &egui::Context, c: u16) {
        match c {
            10..=12 => {
                let (_, pick) = pel_split(&self.filter);
                self.filter = pel_join((c - PART_ALL) as u8, &pick);
                self.save_ui_state();
            }
            SIDE_TOGGLE => {
                self.pel_narrow = !self.pel_narrow;
                crate::model::ui_pref_set_bool("pelican_narrow", self.pel_narrow);
            }
            LIMIT_SWITCH => {
                self.speed_limit_kbps = if self.speed_limit_kbps == 0 { 1024 } else { 0 };
                self.refresh_speed_limit();
                self.save_ui_state();
            }
            LIMIT_OPEN => Self::open_settings_window(),
            ENTRY_ADD => self.pel_submit(),
            SEARCH_CLEAR => self.search.clear(),
            SEARCH_OPEN => {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new(SEARCH_STATE), 1u8));
                ctx.memory_mut(|m| m.request_focus(egui::Id::new("search")));
            }
            DET_MAIN | DET_FOLDER | DET_PROPS => {
                let ids = self.selected_ids();
                let Some(&id) = ids.first().filter(|_| ids.len() == 1) else { return };
                let st = self.downloads.iter().find(|d| d.id == id).map(|d| d.status.clone());
                let act = match (c, st) {
                    (DET_FOLDER, _) => RowAct::OpenFolder,
                    (DET_PROPS, _) => RowAct::Details,
                    (_, Some(Status::Completed)) => RowAct::OpenFile,
                    (_, Some(Status::Downloading)) => RowAct::ShowProgress,
                    (_, Some(Status::Failed(_))) => RowAct::FixIt,
                    _ => RowAct::Resume,
                };
                self.do_row_act(act, id);
            }
            UPDATE => crate::about::spawn(),
            UPDATE_RESTART => ctx.data_mut(|d| d.insert_temp(egui::Id::new("update_restart_now"), true)),
            _ => {}
        }
    }

    /// The address box's Enter: the first link in it opens Add download.
    fn pel_submit(&mut self) {
        let text = std::mem::take(&mut self.pel_entry);
        let Some(url) = text.split_whitespace().map(|t| t.trim().to_string()).find(|t| is_download_url(t)) else {
            self.pel_entry = text;
            return;
        };
        self.add_url.clear();
        self.add_file.clear();
        self.add_checksum.clear();
        self.add_part_from.clear();
        self.add_part_to.clear();
        self.add_quality.clear();
        self.clear_add_credentials();
        self.add_file = filename_from_url(&url);
        self.add_url = url;
        self.add_focus_req = true;
        self.show_add = true;
    }

    /// What the list is called: the side list's choice.
    fn pel_title(&self) -> String {
        let (_, pick) = pel_split(&self.filter);
        if pick == "All" {
            return crate::i18n::t("All downloads").to_string();
        }
        if let Some(q) = pick.strip_prefix("q:") {
            return if q == "Main" { crate::i18n::t("Main queue").to_string() } else { q.to_string() };
        }
        match TYPES.iter().find(|t| t.0 == pick) {
            Some(t) => crate::i18n::t(t.1).to_string(),
            None => crate::i18n::t(&pick).to_string(),
        }
    }

    /// An outlined control in a bar: a rounded box, hover wash, its rect
    /// recorded as `hit`.
    fn pel_pill(&mut self, p: &egui::Painter, r: egui::Rect, label: &str, hit: HitKind) {
        let hov = self.man.hover(&r);
        p.rect(r, 8.0, if hov { hover() } else { card() }, egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
        p.text(r.center(), egui::Align2::CENTER_CENTER, label, f(BODY), ink());
        self.hits.push((hit, r));
    }

    /// Choices side by side, the chosen one raised. Built leftwards from
    /// `right`; returns the whole group's rect.
    fn pel_seg(&mut self, p: &egui::Painter, right: f32, cy: f32, tall: f32, pad: f32, items: &[(&str, bool, u16)]) -> egui::Rect {
        let ws: Vec<f32> = items.iter().map(|(t, on, _)| text_w(p, t, &if *on { fm(BODY) } else { f(BODY) }) + pad).collect();
        let w: f32 = ws.iter().sum::<f32>() + 2.0;
        let outer = egui::Rect::from_min_size(egui::pos2(right - w, cy - tall / 2.0 - 1.0), egui::vec2(w, tall + 2.0));
        p.rect(outer, 8.0, side(), egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
        let mut x = outer.left() + 1.0;
        for ((t, on, code), iw) in items.iter().zip(ws) {
            let r = egui::Rect::from_min_size(egui::pos2(x, cy - tall / 2.0), egui::vec2(iw, tall));
            if *on {
                p.rect(r, 7.0, card(), egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
            } else if self.man.hover(&r) {
                p.rect_filled(r, 7.0, hover());
            }
            p.text(r.center(), egui::Align2::CENTER_CENTER, *t, if *on { fm(BODY) } else { f(BODY) }, if *on { ink() } else { quiet() });
            if !*on {
                self.hits.push((HitKind::Pel(*code), r));
            }
            x += iw;
        }
        outer
    }

    // ================= title bar =================
    pub(crate) fn pelican_titlebar(&mut self, ctx: &egui::Context, maximized: bool) {
        egui::TopBottomPanel::top("titlebar")
            .exact_height(PEL_TB_H)
            .frame(egui::Frame::new().fill(side()).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                let (bar, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), PEL_TB_H), egui::Sense::hover());
                let p = ui.painter().clone();
                p.hline(bar.x_range(), bar.bottom() - 0.5, egui::Stroke::new(1.0_f32, line()));
                let cy = bar.center().y;
                let wide = bar.width();
                let mut live: Vec<egui::Rect> = Vec::new();

                // ---- window buttons: as in the other layouts ----
                let ctrl_l = if self.os_caption { bar.right() } else { bar.right() - 8.0 - (WIN_BTN_W * 3.0 + 4.0) };
                if !self.os_caption {
                    let icons = [
                        (DmIcon::Minimize, 0u8),
                        (if maximized { DmIcon::Restore } else { DmIcon::Maximize }, 1),
                        (DmIcon::Close, 2),
                    ];
                    for (i, (icon, kind)) in icons.into_iter().enumerate() {
                        let r = egui::Rect::from_min_size(egui::pos2(ctrl_l + i as f32 * (WIN_BTN_W + 1.0), cy - 15.0), egui::vec2(WIN_BTN_W, 30.0));
                        let hov = self.man.hover(&r);
                        let close = kind == 2;
                        if hov {
                            p.rect_filled(r, 4.0, if close { pl().error } else { hover() });
                        }
                        let col = if hov { if close { egui::Color32::WHITE } else { ink() } } else { quiet() };
                        dm_icon(&p, egui::Rect::from_center_size(r.center(), egui::Vec2::splat(16.0)), icon, col, 1.6);
                        if self.man.clicked(&r) {
                            match kind {
                                0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                                1 => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized)),
                                _ => {
                                    if self.close_to_tray && self.tray.is_some() {
                                        self.park_to_tray();
                                    } else {
                                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                    }
                                }
                            }
                        }
                        live.push(r);
                    }
                }

                // ---- left: the mark and name, a hairline, the menus (as in
                // the other layouts) ----
                let room = ctrl_l - 4.0;
                let mark = egui::Rect::from_center_size(egui::pos2(bar.left() + 21.0, cy), egui::Vec2::splat(18.0));
                crate::dm::dm_mark(&p, mark);
                let name = p.layout_no_wrap(crate::model::APP_NAME.to_owned(), crate::fonts::semi(13.0), ink());
                let mut x = mark.right() + 6.0 + name.size().x + 11.0;
                if x <= room {
                    p.galley(egui::pos2(mark.right() + 6.0, cy - name.size().y / 2.0), name, ink());
                    p.vline(x, (cy - 9.0)..=(cy + 9.0), egui::Stroke::new(1.0_f32, line()));
                } else {
                    x = mark.right() + 6.0;
                }
                x += 9.0;
                for (m, label) in ["File", "Tasks", "Tools", "Theme", "Help"].iter().enumerate() {
                    let label = crate::i18n::t(label);
                    let gsz = crate::shaped::measure(&p, label, &crate::fonts::reg(11.0), None);
                    let r = egui::Rect::from_min_size(egui::pos2(x, cy - 12.0), egui::vec2(gsz.x + 12.0, 24.0));
                    if r.right() > room {
                        break;
                    }
                    let hov = self.man.hover(&r);
                    // With a menu open, pointing at another opens it.
                    if hov && self.drop_menu.is_some_and(|d| d < 5 && d != m as u8) {
                        self.drop_menu = Some(m as u8);
                        ctx.request_repaint();
                    }
                    let open = self.drop_menu == Some(m as u8);
                    if hov || open {
                        p.rect_filled(r, 5.0, hover());
                    }
                    crate::shaped::paint(&p, egui::pos2(r.center().x - gsz.x / 2.0, cy - gsz.y / 2.0), label, &crate::fonts::reg(11.0), if hov || open { ink() } else { quiet() }, None);
                    self.hits.push((HitKind::MenuBtn(m as u8), r));
                    live.push(r);
                    x = r.right() + 1.0;
                }

                // ---- right, built inwards: update, All / Not done / Done, Search ----
                let mut right = if self.os_caption { bar.right() - 12.0 } else { ctrl_l - 8.0 };
                // An update: a blue pill (it says what it is doing).
                let installing = self.selfupd_rx.is_some();
                let stage = if self.update_restart_ready {
                    Some(("Restart to update".to_string(), Some(UPDATE_RESTART)))
                } else if installing {
                    Some(("Updating…".to_string(), None))
                } else if self.update_found && !self.update_busy {
                    Some((crate::i18n::t("Update").to_string(), Some(UPDATE)))
                } else {
                    None
                };
                if let Some((word, code)) = stage {
                    let w = text_w(&p, &word, &fm(BODY)) + 24.0;
                    let r = egui::Rect::from_min_size(egui::pos2(right - w, cy - 13.0), egui::vec2(w, 26.0));
                    let hov = self.man.hover(&r);
                    p.rect_filled(r, 8.0, if hov { mix(brand(), egui::Color32::WHITE, 0.12) } else { brand() });
                    p.text(r.center(), egui::Align2::CENTER_CENTER, &word, fm(BODY), egui::Color32::WHITE);
                    if let Some(c) = code {
                        self.hits.push((HitKind::Pel(c), r));
                    }
                    live.push(r);
                    right = r.left() - 8.0;
                }

                // All / Not done / Done (was under the title bar).
                let (part, _) = pel_split(&self.filter);
                let items = [
                    (crate::i18n::t("All"), part == 0, PART_ALL),
                    (crate::i18n::t("Not done"), part == 1, PART_ALL + 1),
                    (crate::i18n::t("Done"), part == 2, PART_ALL + 2),
                ];
                let seg_w: f32 = items.iter().map(|(t, on, _)| text_w(&p, t, &if *on { fm(BODY) } else { f(BODY) }) + 20.0).sum::<f32>() + 2.0;
                if right - seg_w > x + 8.0 {
                    let r = self.pel_seg(&p, right, cy, 24.0, 20.0, &items);
                    live.push(r);
                    right = r.left() - 8.0;
                    // Search: an icon that opens into a box.
                    if let Some(r) = self.pel_search(ui, &p, x + 8.0, right, cy) {
                        live.push(r);
                    }
                }

                // ---- the empty strip moves the window; a double press maximises ----
                let over_live = self.man.pos().is_some_and(|q| live.iter().any(|r| r.contains(q)));
                if !over_live && !self.os_caption {
                    if let Some(q) = self.man.pos() {
                        if self.man.press_started_in(&bar) {
                            let now = std::time::Instant::now();
                            let again = matches!(self.tb_press, Some((t, p0)) if now.duration_since(t).as_millis() <= 420 && p0.distance(q) <= 24.0);
                            if again {
                                self.tb_press = None;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                            } else {
                                self.tb_press = Some((now, q));
                                crate::platform::start_drag(ctx);
                            }
                        }
                    }
                }
            });
    }

    // ================= side list =================
    /// One entry of the side list (28 px). Records `hit` and returns its rect.
    fn pel_nav(&mut self, ui: &mut egui::Ui, glyph: &str, label: &str, on: bool, dot: bool, hit: HitKind) {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::hover());
        let view = ui.clip_rect();
        let p = ui.painter();
        let hov = self.man.hover(&r) && view.contains(self.man.pos().unwrap_or_default());
        if on || hov {
            p.rect_filled(r, 7.0, if on { sel() } else { hover() });
        }
        let col = if on { ink() } else { quiet() };
        let narrow = w < 60.0;
        let mid = if narrow { r.center() } else { egui::pos2(r.left() + 17.0, r.center().y) };
        pel_glyph(p, mid, glyph, col);
        if !narrow {
            if dot {
                p.circle_filled(egui::pos2(r.right() - 12.0, r.center().y), 3.0, accent());
            }
            put(p, r.left() + 34.0, r.center().y, label, if on { fm(BODY) } else { f(BODY) }, col, r.width() - 54.0);
        } else if hov {
            hover_tip(ui, label, label);
        }
        self.hits.push((hit, r.intersect(view)));
    }

    fn pel_head(&self, ui: &mut egui::Ui, label: &str, wide: bool) {
        ui.add_space(8.0);
        if wide {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 22.0), egui::Sense::hover());
            put(ui.painter(), r.left() + 9.0, r.center().y, label, fs(BODY), quiet(), r.width() - 12.0);
        } else {
            let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 9.0), egui::Sense::hover());
            ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0_f32, line()));
        }
    }

    pub(crate) fn pelican_sidebar(&mut self, ctx: &egui::Context, _cat_n: &std::collections::HashMap<&str, usize>) {
        let wide = !self.pel_narrow && ctx.screen_rect().width() >= 640.0;
        egui::SidePanel::left("pel_side")
            .resizable(false)
            .exact_width(if wide { SIDE_W } else { SIDE_NARROW_W })
            .frame(egui::Frame::new().fill(side()).inner_margin(egui::Margin::symmetric(8, 6)))
            .show(ctx, |ui| {
                // the side list's right edge
                let full = ui.max_rect();
                ui.painter().vline(full.right() + 7.5, (full.top() - 6.0)..=(full.bottom() + 6.0), egui::Stroke::new(1.0_f32, line()));
                ui.spacing_mut().item_spacing.y = 2.0;
                // Make narrow / wide, at the right.
                {
                    let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
                    let r = egui::Rect::from_min_size(egui::pos2(row.right() - 28.0, row.top()), egui::vec2(28.0, 28.0));
                    if self.man.hover(&r) {
                        ui.painter().rect_filled(r, 7.0, hover());
                        hover_tip(ui, "pel_side", crate::i18n::t(if wide { "Make narrow" } else { "Make wide" }));
                    }
                    pel_glyph(ui.painter(), r.center(), if wide { "left" } else { "right" }, ink());
                    self.hits.push((HitKind::Pel(SIDE_TOGGLE), r));
                    // The list's title and count (shown once, here).
                    if wide {
                        let p = ui.painter();
                        let cy = row.center().y;
                        let n = self.visible_ids().len().to_string();
                        let nw = text_w(p, &n, &f(BODY));
                        let room = r.left() - 6.0 - (row.left() + 9.0) - nw - 8.0;
                        let title = self.pel_title();
                        let tw = text_w(p, &title, &fm(BODY + 1.0)).min(room);
                        put(p, row.left() + 9.0, cy, &title, fm(BODY + 1.0), ink(), tw + 1.0);
                        p.text(egui::pos2(row.left() + 9.0 + tw + 8.0, cy + 1.0), egui::Align2::LEFT_CENTER, n, f(BODY), quiet());
                    }
                }
                let (part, pick) = pel_split(&self.filter);
                let low = (ui.available_height() - 40.0).max(60.0);
                // Narrow, a scrollbar would lie over the icons: the wheel
                // still scrolls.
                let bar_vis = if wide {
                    egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded
                } else {
                    egui::scroll_area::ScrollBarVisibility::AlwaysHidden
                };
                egui::ScrollArea::vertical()
                    .id_salt("pel_side_list")
                    .max_height(low)
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(bar_vis)
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.add_space(8.0);
                        for (glyph, label, tool) in [
                            ("add", "Add download", ToolId::AddUrl),
                            ("batch", "Add batch", ToolId::Batch),
                            ("magnet", "Add torrent", ToolId::AddTorrent),
                            ("globe", "Get site files", ToolId::Grabber),
                            ("calendar", "Schedule", ToolId::Queues),
                        ] {
                            self.pel_nav(ui, glyph, crate::i18n::t(label), false, false, HitKind::Tool(tool));
                        }
                        self.pel_head(ui, crate::i18n::t("Downloads"), wide);
                        self.pel_nav(ui, "all", crate::i18n::t("All"), pick == "All", false, HitKind::SideRow(pel_join(part, "All")));
                        for (key, label, glyph) in TYPES {
                            self.pel_nav(ui, glyph, crate::i18n::t(label), pick == key, false, HitKind::SideRow(pel_join(part, key)));
                        }
                        self.pel_head(ui, crate::i18n::t("Queues"), wide);
                        self.pel_nav(ui, "queue", crate::i18n::t("All queues"), false, false, HitKind::SideRow("Queues".into()));
                        let mut qs: Vec<(String, String, bool)> = vec![("Main".into(), crate::i18n::t("Main queue").to_string(), self.queue_running)];
                        qs.extend(self.queues.iter().map(|q| (q.name.clone(), q.name.clone(), q.running)));
                        for (key, label, run) in qs {
                            let k = format!("q:{key}");
                            self.pel_nav(ui, "wait", &label, pick == k, run, HitKind::SideRow(pel_join(part, &k)));
                        }
                    });
                // Settings, under a rule at the foot.
                ui.add_space(4.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 7.0), egui::Sense::hover());
                ui.painter().hline(r.x_range(), r.center().y, egui::Stroke::new(1.0_f32, line()));
                self.pel_nav(ui, "gear", crate::i18n::t("Settings"), false, false, HitKind::Tool(ToolId::Settings));
            });
    }

    // ================= details pane =================
    pub(crate) fn pelican_details(&mut self, ctx: &egui::Context) {
        if ctx.screen_rect().width() < DETAILS_FROM || !crate::model::ui_pref_bool("pelican_details", true) {
            return;
        }
        egui::SidePanel::right("pel_details")
            .resizable(false)
            .exact_width(DETAILS_W)
            .frame(egui::Frame::new().fill(page()).inner_margin(egui::Margin { left: 0, right: 14, top: 14, bottom: 14 }))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical().id_salt("pel_details").auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded).show(ui, |ui| self.pel_details_body(ui));
            });
    }

    fn pel_card<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
        egui::Frame::new()
            .fill(card())
            .stroke(egui::Stroke::new(1.0_f32, line()))
            .corner_radius(12)
            .inner_margin(egui::Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.spacing_mut().item_spacing.y = 4.0;
                add(ui)
            })
            .inner
    }

    /// A label and its value on one line, the value at the right.
    fn pel_fact(ui: &mut egui::Ui, label: &str, value: &str) {
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 21.0), egui::Sense::hover());
        let p = ui.painter();
        let lw = text_w(p, label, &f(BODY));
        p.text(r.left_center(), egui::Align2::LEFT_CENTER, label, f(BODY), quiet());
        let shown = truncate_to_width(p, value, f(BODY), ink(), (r.width() - lw - 10.0).max(10.0));
        crate::shaped::draw(p, r.right_center(), egui::Align2::RIGHT_CENTER, &shown, f(BODY), ink());
    }

    fn pel_caption(ui: &mut egui::Ui, t: &str) {
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 20.0), egui::Sense::hover());
        ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, t, fs(BODY), quiet());
    }

    /// A button in the details pane; `main` is the blue one.
    fn pel_button(&mut self, ui: &mut egui::Ui, label: &str, main: bool, code: u16) {
        let w = text_w(ui.painter(), label, &fm(BODY)).max(40.0) + 26.0;
        let (r, _) = ui.allocate_exact_size(egui::vec2(w.max(if main { 84.0 } else { 0.0 }), 28.0), egui::Sense::hover());
        let hov = self.man.hover(&r);
        let p = ui.painter();
        if main {
            p.rect_filled(r, 6.0, if hov { mix(brand(), egui::Color32::WHITE, 0.12) } else { brand() });
            p.text(r.center(), egui::Align2::CENTER_CENTER, label, fs(BODY), egui::Color32::WHITE);
        } else {
            p.rect(r, 6.0, if hov { hover() } else { card() }, egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
            p.text(r.center(), egui::Align2::CENTER_CENTER, label, f(BODY), ink());
        }
        self.hits.push((HitKind::Pel(code), r.intersect(ui.clip_rect())));
    }

    fn pel_details_body(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.y = 8.0;
        let ids = self.selected_ids();
        let one = if ids.len() == 1 { self.downloads.iter().find(|d| d.id == ids[0]).cloned() } else { None };
        let Some(d) = one else {
            let all: Vec<&DownloadItem> = self.downloads.iter().filter(|d| !d.prefetch).collect();
            let n = all.len();
            let done = all.iter().filter(|d| matches!(d.status, Status::Completed)).count();
            let run = all.iter().filter(|d| matches!(d.status, Status::Downloading)).count();
            let picked = ids.len();
            Self::pel_card(ui, |ui| {
                Self::pel_caption(ui, crate::i18n::t("Summary"));
                Self::pel_fact(ui, crate::i18n::t("Downloads"), &n.to_string());
                Self::pel_fact(ui, crate::i18n::t("Active"), &run.to_string());
                Self::pel_fact(ui, crate::i18n::t("Not done"), &(n - done).to_string());
                Self::pel_fact(ui, crate::i18n::t("Done"), &done.to_string());
                if picked > 1 {
                    Self::pel_fact(ui, crate::i18n::t("Selected"), &picked.to_string());
                } else {
                    ui.add(egui::Label::new(egui::RichText::new(crate::i18n::t("Select a download to see its details.")).font(f(BODY)).color(quiet())).wrap());
                }
            });
            return;
        };
        let cat = d.category();
        let (word, word_c) = self.pel_state(&d);
        let prog = d.progress();
        let done = matches!(d.status, Status::Completed);
        let running = matches!(d.status, Status::Downloading);
        // A video or song: its picture and Play (while it downloads too).
        if crate::preview::can_preview(&d.filename) && !crate::torrent::is_torrent(&d.url) {
            let mut go = false;
            Self::pel_card(ui, |ui| {
                let w = ui.available_width();
                super::preview_pane::picture_box(ui, &d, w, side(), quiet());
                let label = if done { crate::i18n::t("Play") } else { crate::i18n::t("Play while downloading") };
                go = ui.add(egui::Button::new(format!("\u{25B6}  {label}")).min_size(egui::vec2(w, 28.0))).clicked();
            });
            if go {
                self.save_queue();
                if let Some(msg) = super::preview_pane::play(&d) {
                    self.push_log(msg);
                }
            }
        }
        Self::pel_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;
                let (t, _) = ui.allocate_exact_size(egui::vec2(42.0, 42.0), egui::Sense::hover());
                ui.painter().rect_filled(t, 8.4, bubble());
                pel_glyph(ui.painter(), t.center(), type_glyph(cat), accent());
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(egui::vec2(w, 42.0), egui::Sense::hover());
                let p = ui.painter();
                put(p, r.left(), r.top() + 11.0, &d.filename, fs(BODY + 1.0), ink(), r.width());
                let g = p.layout_no_wrap(word.clone(), fs(BODY - 3.0), word_c);
                let chip = egui::Rect::from_min_size(egui::pos2(r.left(), r.top() + 22.0), g.size() + egui::vec2(14.0, 5.0));
                p.rect_filled(chip, 5.0, side());
                p.galley(chip.center() - g.size() / 2.0, g, word_c);
            });
            let host = url::Url::parse(&d.url).ok().and_then(|u| u.host_str().map(|h| h.to_string())).unwrap_or_default();
            let queue = if d.queue.is_empty() { crate::i18n::t("Main queue").to_string() } else { d.queue.clone() };
            let type_name = TYPES.iter().find(|t| t.0 == cat).map(|t| crate::i18n::t(t.1).to_string()).unwrap_or_else(|| cat.to_string());
            for (t, v) in [
                ("From", host),
                ("Folder", d.save_dir.clone()),
                ("Type", type_name),
                ("Queue", queue),
                ("Note", d.description.clone()),
            ] {
                if v.trim().is_empty() {
                    continue;
                }
                ui.add_space(2.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 16.0), egui::Sense::hover());
                ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, crate::i18n::t(t), f(BODY), quiet());
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 18.0), egui::Sense::hover());
                put(ui.painter(), r.left(), r.center().y, &v, f(BODY), ink(), r.width());
            }
        });
        Self::pel_card(ui, |ui| {
            Self::pel_caption(ui, crate::i18n::t("Progress"));
            let (now, k) = match &d.status {
                Status::Completed => ("Done", 2),
                Status::Downloading => ("Now", 1),
                Status::Failed(_) => ("Failed", 0),
                Status::Paused => ("Stopped", 0),
                Status::Queued => ("Waiting", 0),
            };
            let mut last: Option<egui::Pos2> = None;
            for (t, v, k) in [("Add", "Done", 2), ("Download", now, k), ("Ready", if done { "Done" } else { "" }, if done { 2 } else { 0 })] {
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 30.0), egui::Sense::hover());
                let p = ui.painter();
                let c = egui::pos2(r.left() + 11.0, r.center().y);
                if let Some(l) = last {
                    p.line_segment([l + egui::vec2(0.0, 10.0), c - egui::vec2(0.0, 10.0)], egui::Stroke::new(1.0_f32, ink()));
                }
                last = Some(c);
                match k {
                    2 => {
                        p.circle_filled(c, 10.0, ink());
                        p.add(egui::Shape::line(vec![c + egui::vec2(-4.0, 0.3), c + egui::vec2(-1.2, 3.0), c + egui::vec2(4.2, -3.0)], egui::Stroke::new(1.4_f32, card())));
                    }
                    1 => {
                        p.circle_stroke(c, 9.0, egui::Stroke::new(1.6_f32, accent()));
                        p.circle_filled(c, 4.0, accent());
                    }
                    _ => {
                        p.circle_stroke(c, 9.0, egui::Stroke::new(1.2_f32, line()));
                    }
                }
                p.text(r.left_center() + egui::vec2(30.0, 0.0), egui::Align2::LEFT_CENTER, crate::i18n::t(t), fs(BODY), ink());
                p.text(r.right_center(), egui::Align2::RIGHT_CENTER, crate::i18n::t(v), f(BODY), quiet());
            }
            if !done {
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 6.0), egui::Sense::hover());
                ui.painter().rect_filled(r, 3.0, sel());
                if prog > 0.0 {
                    let x = smooth_frac(ui.ctx(), d.id, prog);
                    ui.painter().rect_filled(r.with_max_x(r.left() + r.width() * x.clamp(0.0, 1.0)), 3.0, if running { accent() } else { quiet() });
                }
            }
            if prog > 0.0 && !done {
                Self::pel_fact(ui, crate::i18n::t("Progress"), &format!("{:.1}%", prog * 100.0));
            }
            Self::pel_fact(ui, crate::i18n::t("Size"), &d.total_bytes.or(d.est_total).map(format_bytes).unwrap_or_else(|| crate::i18n::t("Unknown").to_string()));
            if !done {
                Self::pel_fact(ui, crate::i18n::t("Received"), &format_bytes(d.downloaded_bytes));
            }
            if running {
                Self::pel_fact(ui, crate::i18n::t("Speed"), &format_speed(d.speed_bps));
                let eta = format_eta(&d);
                if eta != "-" {
                    Self::pel_fact(ui, crate::i18n::t("Time left"), &eta);
                }
            }
            Self::pel_fact(ui, crate::i18n::t("Added"), &d.created_at.format("%b %d %H:%M").to_string());
            if let Status::Failed(e) = &d.status {
                ui.add(egui::Label::new(egui::RichText::new(e).font(f(BODY)).color(pl().error)).wrap());
                if let Some(t) = repair::again_in(&d) {
                    ui.add(egui::Label::new(egui::RichText::new(t).font(f(BODY)).color(quiet())).wrap());
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            let main = if done {
                crate::i18n::t("Open")
            } else if running {
                crate::i18n::t("Progress")
            } else if self.can_fix(&d) {
                crate::i18n::t("Fix it")
            } else {
                crate::i18n::t("Start")
            };
            self.pel_button(ui, main, true, DET_MAIN);
            self.pel_button(ui, crate::i18n::t("Folder"), false, DET_FOLDER);
            self.pel_button(ui, crate::i18n::t("Properties"), false, DET_PROPS);
        });
    }

    /// A download's state as Pelican words it, in its colour.
    fn pel_state(&self, d: &DownloadItem) -> (String, egui::Color32) {
        match &d.status {
            Status::Completed if self.missing.contains(&d.id) => (crate::i18n::t("Missing").to_string(), pl().warning),
            Status::Completed => (crate::i18n::t("Done").to_string(), pl().success),
            Status::Downloading => (crate::i18n::t("Active").to_string(), accent()),
            Status::Failed(_) => (crate::i18n::t("Failed").to_string(), pl().error),
            Status::Paused => (crate::i18n::t("Stopped").to_string(), pl().warning),
            Status::Queued => (crate::i18n::t("Waiting").to_string(), quiet()),
        }
    }

    // ================= the list column =================
    pub(crate) fn pelican_main(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(page()).inner_margin(egui::Margin::symmetric(14, 10)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                let ids = self.visible_ids();
                self.pel_tools(ui);
                let h = (ui.available_height() - 50.0).max(60.0);
                let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
                ui.painter().rect(r, 12.0, card(), egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
                let inner = r.shrink2(egui::vec2(2.0, 4.0));
                let mut c = ui.new_child(egui::UiBuilder::new().id_salt("pel_list").max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
                c.set_clip_rect(inner.intersect(ui.clip_rect()));
                if ids.is_empty() {
                    Self::pel_empty(&mut c, self.search.trim().is_empty());
                } else {
                    self.pel_table(&mut c, &ids);
                }
                self.pel_composer(ui);
            });
    }

    fn pel_empty(ui: &mut egui::Ui, plain: bool) {
        let r = ui.max_rect();
        let p = ui.painter();
        let t = egui::Rect::from_center_size(r.center() - egui::vec2(0.0, 18.0), egui::Vec2::splat(42.0));
        p.rect_filled(t, 8.4, bubble());
        pel_glyph(p, t.center(), "all", accent());
        let msg = if plain { crate::i18n::t("No downloads here. Paste an address below.") } else { crate::i18n::t("Nothing found.") };
        p.text(egui::pos2(r.center().x, t.bottom() + 16.0), egui::Align2::CENTER_CENTER, msg, f(BODY), quiet());
    }

    /// Search in the title bar: a small icon left of `right`; a press opens
    /// it into a box (up to 200 wide, never left of `left`), which shuts
    /// again when it loses the keyboard empty. Returns what it drew.
    fn pel_search(&mut self, ui: &mut egui::Ui, p: &egui::Painter, left: f32, right: f32, cy: f32) -> Option<egui::Rect> {
        let ctx = ui.ctx().clone();
        let id = egui::Id::new(SEARCH_STATE);
        let focused = ctx.memory(|m| m.has_focus(egui::Id::new("search")));
        let mut state = ctx.data(|d| d.get_temp::<u8>(id)).unwrap_or(0);
        if state == 1 && focused {
            state = 2;
        }
        if state == 2 && !focused && self.search.is_empty() {
            state = 0;
        }
        ctx.data_mut(|d| d.insert_temp(id, state));
        let open = state > 0 || !self.search.is_empty();
        if !open {
            let r = egui::Rect::from_min_size(egui::pos2(right - 28.0, cy - 13.0), egui::vec2(28.0, 26.0));
            if r.left() < left {
                return None;
            }
            let hov = self.man.hover(&r);
            p.rect(r, 8.0, if hov { hover() } else { card() }, egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
            pel_glyph(p, r.center(), "search", ink());
            if hov {
                hover_tip(ui, "pel_search", crate::i18n::t("Search"));
            }
            self.hits.push((HitKind::Pel(SEARCH_OPEN), r));
            return Some(r);
        }
        let w = (right - left).min(200.0);
        if w < 80.0 {
            return None;
        }
        let sr = egui::Rect::from_min_size(egui::pos2(right - w, cy - 13.0), egui::vec2(w, 26.0));
        p.rect(sr, 8.0, card(), egui::Stroke::new(if focused { 1.5_f32 } else { 1.0 }, if focused { accent() } else { line() }), egui::StrokeKind::Inside);
        pel_glyph(p, egui::pos2(sr.left() + 15.0, cy), "search", quiet());
        let clear = !self.search.is_empty();
        let field = egui::Rect::from_min_max(egui::pos2(sr.left() + 30.0, sr.top() + 3.0), egui::pos2(sr.right() - if clear { 28.0 } else { 8.0 }, sr.bottom() - 3.0));
        let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)));
        fui.set_clip_rect(field);
        fui.visuals_mut().override_text_color = Some(ink());
        mtext_bare(&mut fui, "search", &mut self.search, crate::i18n::t("Search"), field.width(), f(BODY));
        self.hits.push((HitKind::Field("search"), sr));
        if clear {
            let x = egui::Rect::from_center_size(egui::pos2(sr.right() - 15.0, cy), egui::Vec2::splat(20.0));
            if self.man.hover(&x) {
                p.rect_filled(x, 6.0, hover());
            }
            pel_glyph(p, x.center(), "close", quiet());
            self.hits.push((HitKind::Pel(SEARCH_CLEAR), x));
        }
        Some(sr)
    }

    /// Limit in the tool row: the gauge, the word (or the limit; left out
    /// when `small`) and a switch. The word opens Settings.
    fn pel_limit(&mut self, ui: &mut egui::Ui, p: &egui::Painter, r: egui::Rect, small: bool) {
        let cy = r.center().y;
        let on = self.speed_limit_kbps > 0;
        let word = if on { format!("{} KB/s", self.speed_limit_kbps) } else { crate::i18n::t("Limit").to_string() };
        p.rect(r, 8.0, card(), egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
        let label = egui::Rect::from_min_max(egui::pos2(r.left() + 2.0, r.top() + 2.0), egui::pos2(r.right() - 42.0, r.bottom() - 2.0));
        if self.man.hover(&label) {
            p.rect_filled(label, 6.0, hover());
            let tip = if small { format!("{word}: {}", crate::i18n::t("Set the speed limit in Settings")) } else { crate::i18n::t("Set the speed limit in Settings").to_string() };
            hover_tip(ui, "pel_limit", &tip);
        }
        pel_glyph(p, egui::pos2(r.left() + 15.0, cy), "speed", if on { accent() } else { ink() });
        if !small {
            p.text(egui::pos2(r.left() + 29.0, cy), egui::Align2::LEFT_CENTER, &word, f(BODY), ink());
        }
        self.hits.push((HitKind::Pel(LIMIT_OPEN), label));
        let sw = egui::Rect::from_center_size(egui::pos2(r.right() - 22.0, cy), egui::vec2(28.0, 16.0));
        let t = ui.ctx().animate_bool_with_time(egui::Id::new("pel_limit_sw"), on, 0.12);
        let off = mix(line(), ink(), 0.25);
        p.rect_filled(sw, 8.0, mix(off, brand(), t));
        p.circle_filled(egui::pos2(egui::lerp((sw.left() + 8.0)..=(sw.right() - 8.0), t), cy), 6.0, card());
        self.hits.push((HitKind::Pel(LIMIT_SWITCH), sw.expand(3.0)));
    }

    /// The row of outlined tools.
    fn pel_tools(&mut self, ui: &mut egui::Ui) {
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 28.0), egui::Sense::hover());
        let p = ui.painter().clone();
        let sel = self.selected_ids();
        let (mut can_go, mut can_stop) = (false, false);
        for d in self.downloads.iter().filter(|d| !d.prefetch) {
            let picked = sel.is_empty() || sel.contains(&d.id);
            if !picked {
                continue;
            }
            match d.status {
                Status::Downloading => can_stop = true,
                Status::Completed => {}
                _ => can_go = true,
            }
        }
        let any_run = !self.tasks.is_empty();
        let has_done = self.downloads.iter().any(|d| matches!(d.status, Status::Completed) && !d.prefetch);
        // None = Limit (its own control).
        let tools: [(Option<HitKind>, &str, &str, bool); 9] = [
            (Some(HitKind::Tool(ToolId::ResumeSel)), "start", crate::i18n::t("Start"), can_go),
            (Some(HitKind::Tool(ToolId::StopSel)), "stop", crate::i18n::t("Stop"), can_stop),
            (Some(HitKind::Tool(ToolId::Delete)), "trash", crate::i18n::t("Delete"), !sel.is_empty()),
            (Some(HitKind::Tool(ToolId::StopAll)), "stopall", crate::i18n::t("Stop all"), any_run),
            (Some(HitKind::Tool(ToolId::ClearDone)), "clean", crate::i18n::t("Delete done"), has_done),
            (Some(HitKind::Tool(ToolId::Queues)), "queue", crate::i18n::t("Queues"), true),
            (None, "speed", "", true),
            (Some(HitKind::Tool(ToolId::Settings)), "gear", "", true),
            (Some(HitKind::MenuBtn(6)), "more", crate::i18n::t("More"), true),
        ];
        let gap = 6.0;
        let limit_word = if self.speed_limit_kbps > 0 { format!("{} KB/s", self.speed_limit_kbps) } else { crate::i18n::t("Limit").to_string() };
        // Each tool's width with its word and as an icon (Settings is
        // always an icon).
        let widths: Vec<(f32, f32)> = tools
            .iter()
            .map(|(hit, _, label, _)| match hit {
                None => (text_w(&p, &limit_word, &f(BODY)) + LIMIT_PAD, LIMIT_SMALL_W),
                Some(HitKind::Tool(ToolId::Settings)) => (30.0, 30.0),
                _ => (text_w(&p, label, &f(BODY)) + 40.0, 30.0),
            })
            .collect();
        // Words go, least needed first, until the row fits.
        let mut small = [false; 9];
        let total = |small: &[bool; 9]| widths.iter().zip(small).map(|((w, s), sm)| if *sm { *s } else { *w }).sum::<f32>() + gap * 8.0;
        for i in [4, 3, 2, 1, 0, 6, 5, 8] {
            if total(&small) <= row.width() {
                break;
            }
            small[i] = true;
        }
        let mut x = row.left();
        for (i, (hit, glyph, label, on)) in tools.into_iter().enumerate() {
            let w = if small[i] { widths[i].1 } else { widths[i].0 };
            let r = egui::Rect::from_min_size(egui::pos2(x, row.top()), egui::vec2(w, 28.0));
            x += w + gap;
            if r.left() >= row.right() {
                break;
            }
            let r = r.intersect(ui.clip_rect());
            let Some(hit) = hit else {
                self.pel_limit(ui, &p, r, small[i]);
                continue;
            };
            let hov = on && self.man.hover(&r);
            let open = matches!(hit, HitKind::MenuBtn(6)) && self.drop_menu == Some(6);
            let col = if on { ink() } else { mix(quiet(), page(), 0.4) };
            p.rect(r, 8.0, if hov || open { hover() } else { card() }, egui::Stroke::new(1.0_f32, line()), egui::StrokeKind::Inside);
            let icon_only = small[i] || label.is_empty();
            let gx = if icon_only { r.center().x } else { r.left() + 15.0 };
            pel_glyph(&p, egui::pos2(gx, r.center().y), glyph, col);
            if icon_only {
                if hov {
                    let tip = if label.is_empty() { crate::i18n::t("Settings") } else { label };
                    hover_tip(ui, tip, tip);
                }
            } else {
                p.text(egui::pos2(r.left() + 29.0, r.center().y), egui::Align2::LEFT_CENTER, label, f(BODY), col);
            }
            if on {
                self.hits.push((hit, r));
            }
        }
    }

    /// Advanced: the table (Name, Q, Size, Status, Time left, Speed, Last try).
    fn pel_table(&mut self, ui: &mut egui::Ui, ids: &[u64]) {
        const HDR_H: f32 = 28.0;
        const ROW_H: f32 = 26.0;
        // (title, sort column, width); Name takes what is left.
        let cols: [(&str, Option<SortCol>, f32); 7] = [
            ("Name", Some(SortCol::Name), 0.0),
            ("Q", None, 26.0),
            ("Size", Some(SortCol::Size), 80.0),
            ("Status", Some(SortCol::Status), 86.0),
            ("Time left", Some(SortCol::Eta), 72.0),
            ("Speed", Some(SortCol::Speed), 88.0),
            ("Last try", Some(SortCol::Date), 110.0),
        ];
        let area = ui.max_rect();
        let w = area.width();
        let rest: f32 = cols.iter().skip(1).map(|c| c.2).sum();
        let name_w = (w - rest).clamp(150.0, 520.0);
        let mut ws: Vec<f32> = cols.iter().map(|c| c.2).collect();
        ws[0] = name_w;
        // the last column reaches the card's edge
        let used: f32 = ws.iter().sum();
        if used < w {
            *ws.last_mut().unwrap() += w - used;
        }
        let xs: Vec<f32> = ws
            .iter()
            .scan(area.left(), |x, cw| {
                let at = *x;
                *x += cw;
                Some(at)
            })
            .collect();
        let p = ui.painter().clone();
        let faint = egui::Stroke::new(1.0_f32, mix(card(), line(), 0.45));
        // ---- header ----
        let hdr = egui::Rect::from_min_size(area.min, egui::vec2(w, HDR_H));
        for (i, (title, sc, _)) in cols.iter().enumerate() {
            let r = egui::Rect::from_min_size(egui::pos2(xs[i], hdr.top()), egui::vec2(ws[i], HDR_H)).intersect(area);
            let sorted = sc.is_some_and(|c| c == self.sort_col);
            let arrow = if sorted { if self.sort_asc { " \u{25B2}" } else { " \u{25BC}" } } else { "" };
            let label = format!("{}{arrow}", crate::i18n::t(title));
            let hov = sc.is_some() && self.man.hover(&r);
            put(&p, r.left() + 8.0, r.center().y, &label, f(BODY), if hov { ink() } else { quiet() }, r.width() - 10.0);
            if let Some(c) = sc {
                self.hits.push((HitKind::HdrCol(*c), r));
            }
            if i > 0 {
                // down to the last row, not through the empty space under it
                let end = (hdr.bottom() + ids.len() as f32 * ROW_H).min(area.bottom());
                p.vline(xs[i] - 0.5, area.top()..=end, faint);
            }
        }
        p.hline(area.x_range(), hdr.bottom() - 0.5, egui::Stroke::new(1.0_f32, line()));
        // ---- rows ----
        let body = egui::Rect::from_min_max(egui::pos2(area.left(), hdr.bottom()), area.max);
        let mut bui = ui.new_child(egui::UiBuilder::new().id_salt("pel_rows").max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        bui.set_clip_rect(body.intersect(ui.clip_rect()));
        // show_rows counts this gap after every row; rows sit edge to edge,
        // so with it the list scrolled on into blank space.
        bui.spacing_mut().item_spacing = egui::Vec2::ZERO;
        egui::ScrollArea::vertical()
            .id_salt("pel_rows_scroll")
            .scroll_source(marquee::scroll_by(ui))
            .auto_shrink([false, false])
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
            .show_rows(&mut bui, ROW_H, ids.len(), |ui, range| {
                ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
                let view = ui.clip_rect();
                for k in range {
                    let id = ids[k];
                    let (rr, _) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
                    let Some(d) = self.downloads.iter().find(|d| d.id == id) else { continue };
                    let p = ui.painter();
                    let hov = self.man.hover(&rr) && view.contains(self.man.pos().unwrap_or_default());
                    if d.selected || hov {
                        p.rect_filled(rr.shrink2(egui::vec2(3.0, 1.0)), 6.0, if d.selected { bubble() } else { hover() });
                    }
                    let cell = |i: usize| egui::Rect::from_min_size(egui::pos2(xs[i], rr.top()), egui::vec2(ws[i], ROW_H));
                    let cy = rr.center().y;
                    // Name
                    let c0 = cell(0);
                    let cat = d.category();
                    pel_glyph(p, egui::pos2(c0.left() + 17.0, cy), type_glyph(cat), accent());
                    put(p, c0.left() + 34.0, cy, &d.filename, f(BODY), ink(), c0.width() - 36.0);
                    // Q
                    if matches!(d.status, Status::Queued) || !d.queue.is_empty() {
                        pel_glyph(p, cell(1).center(), "queue", quiet());
                    }
                    // Size
                    let size = d.total_bytes.filter(|t| *t > 0).or(d.est_total).map(format_bytes).unwrap_or_default();
                    put(p, cell(2).left() + 8.0, cy, &size, f(BODY), quiet(), ws[2] - 10.0);
                    // Status: a word, or how far it is, with a thin bar under it
                    let prog = d.progress();
                    let phase = self.phases.get(&id).filter(|ph| crate::engine::phase_is_finishing(ph) || d.downloaded_bytes == 0 && !crate::engine::phase_is_downloading(ph)).cloned();
                    let (word, word_c) = self.pel_state(d);
                    let running = matches!(d.status, Status::Downloading);
                    let sized = d.total_bytes.or(d.est_total).is_some_and(|t| t > 0);
                    let text = match &d.status {
                        Status::Failed(_) if self.fixing(id) => format!("{}…", crate::i18n::t("Fixing")),
                        Status::Completed => word.clone(),
                        Status::Downloading if phase.is_some() => phase.clone().unwrap_or_default(),
                        _ if sized && prog > 0.0 => format!("{:.1}%", prog * 100.0),
                        _ if d.downloaded_bytes > 0 => format_bytes(d.downloaded_bytes),
                        _ => word.clone(),
                    };
                    let c3 = cell(3);
                    // A failed row that can be repaired: the button says it
                    // all, or a clock and the time of the next try.
                    let fixable = d.retry_at == 0 && self.can_fix(d) && !self.fixing(id);
                    let again = repair::again_time(d).filter(|_| !self.fixing(id));
                    if let Some(t) = &again {
                        pel_glyph(p, egui::pos2(c3.left() + 15.0, cy), "wait", accent());
                        put(p, c3.left() + 28.0, cy, t, fs(BODY), accent(), c3.width() - 30.0);
                    } else if !fixable {
                        put(p, c3.left() + 8.0, cy, &text, fs(BODY), word_c, c3.width() - 10.0);
                    }
                    if prog > 0.0 && !matches!(d.status, Status::Completed) {
                        let x = smooth_frac(ui.ctx(), id, prog).clamp(0.0, 1.0);
                        let full = egui::Rect::from_min_max(egui::pos2(c3.left() + 8.0, rr.bottom() - 4.5), egui::pos2(c3.right() - 8.0, rr.bottom() - 2.5));
                        p.rect_filled(full, 1.0, sel());
                        p.rect_filled(full.with_max_x(full.left() + full.width() * x), 1.0, if running { accent() } else { quiet() });
                    }
                    // Time left, Speed
                    if running {
                        let eta = format_eta(d);
                        if eta != "-" {
                            put(p, cell(4).left() + 8.0, cy, &eta, f(BODY), quiet(), ws[4] - 10.0);
                        }
                        put(p, cell(5).left() + 8.0, cy, &format_speed(d.speed_bps), f(BODY), quiet(), ws[5] - 10.0);
                    }
                    // Last try
                    put(p, cell(6).left() + 8.0, cy, &d.created_at.format("%b %d %H:%M").to_string(), f(BODY), quiet(), ws[6] - 10.0);
                    self.list_view = Some(view);
                    self.name_cells.push((id, cell(0).intersect(view)));
                    self.hits.push((HitKind::Row(id), rr.intersect(view)));
                    if fixable {
                        let w = (crate::shaped::width(p, crate::i18n::t("Fix it"), &egui::FontId::proportional(10.5)) + 24.0).min(c3.width() - 8.0);
                        let room = egui::Rect::from_min_size(egui::pos2(c3.left() + 4.0, c3.top()), egui::vec2(w, c3.height()));
                        if let Some(r) = failed_cell(p, room, "", pl().error, &self.man) {
                            self.hits.push((HitKind::CtxItem(RowAct::FixIt, id), r.intersect(view)));
                        }
                    }
                }
            });
    }

    /// The box for a new address, under the list.
    fn pel_composer(&mut self, ui: &mut egui::Ui) {
        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), 42.0), egui::Sense::hover());
        let p = ui.painter().clone();
        p.rect(r, 12.0, card(), egui::Stroke::new(1.3_f32, quiet()), egui::StrokeKind::Inside);
        let cy = r.center().y;
        let typed = self.pel_entry.trim().to_string();
        let ok = typed.split_whitespace().any(is_download_url);
        let bad = !typed.is_empty() && !ok;
        // the add button (a down arrow), Batch, and a warning before them
        let go = egui::Rect::from_min_size(egui::pos2(r.right() - 12.0 - 30.0, cy - 14.0), egui::vec2(30.0, 28.0));
        p.rect_filled(go, 6.0, if ok { brand() } else { side() });
        pel_glyph(&p, go.center(), "down", if ok { egui::Color32::WHITE } else { quiet() });
        if ok {
            self.hits.push((HitKind::Pel(ENTRY_ADD), go));
            if self.man.hover(&go) {
                hover_tip(ui, "pel_add", crate::i18n::t("Add download"));
            }
        }
        let bw = text_w(&p, crate::i18n::t("Batch"), &f(BODY)) + 24.0;
        let batch = egui::Rect::from_min_size(egui::pos2(go.left() - 8.0 - bw, cy - 14.0), egui::vec2(bw, 28.0));
        self.pel_pill(&p, batch, crate::i18n::t("Batch"), HitKind::Tool(ToolId::Batch));
        let mut end = batch.left() - 8.0;
        if bad {
            let b = egui::Rect::from_center_size(egui::pos2(end - 8.0, cy), egui::Vec2::splat(16.0));
            pel_glyph(&p, b.center(), "info", pl().warning);
            if self.man.hover(&b) {
                hover_tip(ui, "pel_bad", crate::i18n::t("This is not an address. Start it with http, https or ftp."));
            }
            end = b.left() - 6.0;
        }
        let field = egui::Rect::from_min_max(egui::pos2(r.left() + 16.0, cy - 10.0), egui::pos2(end, cy + 10.0));
        let mut fui = ui.new_child(egui::UiBuilder::new().max_rect(field).layout(egui::Layout::left_to_right(egui::Align::Center)));
        fui.set_clip_rect(field);
        fui.visuals_mut().override_text_color = Some(ink());
        let te = egui::TextEdit::singleline(&mut self.pel_entry)
            .id(egui::Id::new("pel_entry"))
            .hint_text(egui::RichText::new(crate::i18n::t("Paste an address. Press Enter to add it.")).color(quiet()))
            .desired_width(field.width())
            .font(f(BODY))
            .margin(egui::Margin::ZERO)
            .frame(false);
        let resp = fui.add(te);
        text_menu(&resp, egui::Id::new("pel_entry"), &mut self.pel_entry);
        self.hits.push((HitKind::Field("pel_entry"), field));
        if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) && ok {
            self.pel_submit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filter_round_trip() {
        for (part, pick) in [(0u8, "All"), (1, "All"), (2, "All"), (0, "Video"), (1, "Music"), (2, "Apps"), (0, "q:Main"), (1, "q:Night")] {
            let f = pel_join(part, pick);
            assert_eq!(pel_split(&f), (part, pick.to_string()), "{f}");
        }
        assert_eq!(pel_join(0, "All"), "All");
        assert_eq!(pel_join(1, "All"), "Incomplete");
        assert_eq!(pel_join(2, "Video"), "Completed/Video");
        // a filter from another layout
        assert_eq!(pel_split("Failed"), (0, "Failed".to_string()));
    }
}
