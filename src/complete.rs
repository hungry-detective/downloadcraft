//! The "Download complete" window.
//!
//! The main app pops this up when a download finishes:
//! `download_craft.exe --complete <id>`. Settings → "Download complete
//! window" picks its look (`complete_look` in ui.json):
//! - "classic" (the default): a card with the file's outline icon, its name and
//!   size, the address, the folder as Explorer shows it, four buttons and "Don't show
//!   this dialog again";
//! - "night", "boat", "rocket": the whole window is a looping picture
//!   (`complete_scene`), and everything sits on it: a glass title bar
//! (minimise, close), the file's name, size and resolution, and one split
//! button, "▶ Open" | folder. Close is the title bar's ✕ (and Esc).
//!
//! The finished item is read once from `queue.json`: nothing about a
//! completed transfer changes any more.

use crate::shaped::ShapeText;
use crate::app::pl;
use crate::dm::*;
use crate::fonts::{reg, semi};
use crate::model::{config_dir, format_bytes, DownloadItem};
use std::time::{Duration, Instant};

const CW: f32 = 460.0;
const CH: f32 = 236.0;
const HDR_H: f32 = 32.0;
/// Vertical centre of the title bar (and of its controls).
const HDR_CY: f32 = 16.0;
const MARK_X: f32 = 13.0;
const MARK_S: f32 = 14.0;
const TITLE_X: f32 = 33.0;
/// Side gutter, and the bottom row (name + the Open button): 34 high, 12
/// above the window's bottom.
const PAD_X: f32 = 14.0;
const ROW_H: f32 = 34.0;
const ROW_Y: f32 = CH - 12.0 - ROW_H;
/// The Open button's colours (the app's accent, a shade darker for the
/// folder half).
const OPEN_BG: egui::Color32 = egui::Color32::from_rgb(59, 130, 246);
const FOLDER_BG: egui::Color32 = egui::Color32::from_rgb(47, 111, 224);

fn at(o: egui::Pos2, x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h))
}

fn read_item(id: u64) -> Option<DownloadItem> {
    let data = std::fs::read_to_string(config_dir()?.join("queue.json")).ok()?;
    let items: Vec<DownloadItem> = serde_json::from_str(&data).ok()?;
    items.into_iter().find(|d| d.id == id)
}

/// How long Snooze puts the dialog away.
const SNOOZE_SECS: u64 = 10 * 60;

/// Snooze: the same dialog again in [`SNOOZE_SECS`], from a new process
/// (this one ends at once, so its window claim is free by then).
fn snooze(ctx: &egui::Context, id: u64) {
    if let Ok(exe) = crate::platform::launch_path() {
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--complete").arg(id.to_string()).arg("--after").arg(SNOOZE_SECS.to_string());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00000008);
        }
        let _ = cmd.spawn();
    }
    close_soon(ctx);
}

/// Close bulletproofing: viewport Close is async and has been observed to
/// no-op; back it with a delayed process exit (harmless if the window already
/// closed). Dropping the claim file happens in the OS, so it is safe either
/// way.
fn close_soon(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    crate::threads::go(|| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        crate::app::wait_for_opening();
        std::process::exit(0);
    });
}

struct CompleteApp {
    item: DownloadItem,
    /// Its look (`complete_scene::LOOKS`): "classic" or a picture.
    scene: String,
    /// Classic look: "Don't show this dialog again" (the inverse of
    /// ui.json's `show_complete`).
    dont_show: bool,
    placed: bool,
    /// Theme key last applied, so a switch in the main app repaints this
    /// dialog while it stays open.
    theme_seen: String,
    theme_check: Instant,
    /// Frames drawn: on the third the window is on screen, and says so to
    /// the progress window waiting to hand over (see `shown_file`).
    frames: u32,
}

/// Written once this dialog is on screen: the download's progress window
/// stays until then and closes after it, so the two swap with no gap.
pub fn shown_file(id: u64) -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("win").join(format!("complete_{id}.shown")))
}

impl CompleteApp {
    fn paint(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        if self.scene == "classic" {
            return self.paint_classic(ui, o);
        }
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let item = self.item.clone();
        let win = at(o, 0.0, 0.0, CW, CH);

        // The picture is the window; it keeps moving (60 frames a second at
        // most, see `frame_cap`).
        let dark = ui.visuals().dark_mode;
        let kind = crate::complete_scene::kind_of(&item.filename);
        crate::complete_scene::paint(&p, win, &self.scene, ui.input(|i| i.time) as f32, dark, kind);
        p.rect_stroke(win, 0.0, egui::Stroke::new(1.0_f32, crate::complete_scene::glass(dark).1), egui::StrokeKind::Inside);
        ctx.request_repaint_after(Duration::from_millis(16));
        self.title_bar(&ctx, ui, &p, o);

        // ---- the Open button, at the bottom right: "Open" | folder ----
        let path = item.dest_path();
        let label = crate::i18n::t("Open").to_string();
        let lw = p.layout_no_wrap(label.clone(), semi(12.5), egui::Color32::WHITE).size().x;
        let a_w = 12.0 + 10.0 + 7.0 + lw + 14.0;
        let b_w = 36.0;
        let btn = at(o, CW - PAD_X - a_w - b_w, ROW_Y, a_w + b_w, ROW_H);
        let a_r = egui::Rect::from_min_size(btn.min, egui::vec2(a_w, ROW_H));
        let b_r = egui::Rect::from_min_max(egui::pos2(a_r.max.x, btn.min.y), btn.max);
        let a = ui.interact(a_r, egui::Id::new("cw-open"), egui::Sense::click()).on_hover_text(crate::i18n::t("Open the file"));
        let b = ui.interact(b_r, egui::Id::new("cw-folder"), egui::Sense::click()).on_hover_text(crate::i18n::t("Open its folder"));
        if a.hovered() || b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let lift = |c: egui::Color32, on: bool| if on { crate::app::mix(c, egui::Color32::WHITE, 0.14) } else { c };
        // A soft ring of the accent around it, then the two halves.
        p.rect_stroke(
            btn.expand(4.0),
            ROW_H / 2.0 + 4.0,
            egui::Stroke::new(4.0_f32, egui::Color32::from_rgba_unmultiplied(59, 130, 246, 56)),
            egui::StrokeKind::Inside,
        );
        p.rect_filled(btn, ROW_H / 2.0, lift(OPEN_BG, a.hovered()));
        let r = (ROW_H / 2.0) as u8;
        p.rect_filled(b_r, egui::CornerRadius { nw: 0, sw: 0, ne: r, se: r }, lift(FOLDER_BG, b.hovered()));
        p.line_segment([b_r.left_top(), b_r.left_bottom()], egui::Stroke::new(1.0_f32, egui::Color32::from_white_alpha(64)));
        let play = egui::Rect::from_center_size(egui::pos2(a_r.min.x + 12.0 + 5.0, a_r.center().y), egui::vec2(10.0, 10.0));
        p.add(egui::Shape::convex_polygon(
            vec![
                egui::pos2(play.min.x + 1.0, play.min.y),
                egui::pos2(play.max.x, play.center().y),
                egui::pos2(play.min.x + 1.0, play.max.y),
            ],
            egui::Color32::WHITE,
            egui::Stroke::NONE,
        ));
        p.stext(egui::pos2(play.max.x + 7.0, a_r.center().y), egui::Align2::LEFT_CENTER, label, semi(12.5), egui::Color32::WHITE);
        dm_icon(&p, egui::Rect::from_center_size(b_r.center(), egui::Vec2::splat(15.0)), DmIcon::Folder, egui::Color32::WHITE, 1.8);
        if a.clicked() || b.clicked() {
            crate::app::open_path(&path, b.clicked());
            // The opened file or folder is its own window and outlives this one.
            close_soon(&ctx);
        }

        // ---- the file, on a glass pill as tall as the button: its kind's
        // icon, the name, then size and resolution ----
        let meta = if item.resolution.is_empty() {
            format_bytes(item.downloaded_bytes)
        } else {
            format!("{} \u{b7} {}", format_bytes(item.downloaded_bytes), item.resolution)
        };
        let pill = egui::Rect::from_min_max(egui::pos2(o.x + PAD_X, btn.min.y), egui::pos2(btn.min.x - 8.0, btn.max.y));
        name_pill(&p, pill, &item.filename, &meta, kind, dark, 1.0);
    }

    /// The title bar, on the picture: mark, title, minimise and close, and
    /// the strip that drags the window.
    fn title_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, p: &egui::Painter, o: egui::Pos2) {
        let dark = ui.visuals().dark_mode;
        let ink = scene_ink(dark);
        let c = egui::pos2(o.x + MARK_X + MARK_S / 2.0, o.y + HDR_CY);
        p.circle_stroke(c, 5.5, egui::Stroke::new(1.3_f32, ink));
        dm_icon(p, egui::Rect::from_center_size(c, egui::Vec2::splat(8.0)), DmIcon::Check, ink, 1.6);
        let title = crate::i18n::t("Download complete").to_string();
        if dark {
            p.stext(egui::pos2(o.x + TITLE_X + 1.0, o.y + HDR_CY + 1.0), egui::Align2::LEFT_CENTER, title.clone(), semi(13.0), egui::Color32::from_black_alpha(140));
        }
        p.stext(egui::pos2(o.x + TITLE_X, o.y + HDR_CY), egui::Align2::LEFT_CENTER, title, semi(13.0), ink);
        if ui
            .interact(at(o, 0.0, 0.0, CW - 160.0, HDR_H), egui::Id::new("cw-header"), egui::Sense::click_and_drag())
            .drag_started()
        {
            crate::platform::start_drag(ctx);
        }
        // Snooze, as a small glass chip before the window buttons.
        let label = crate::i18n::t("Snooze").to_string();
        let lw = p.layout_no_wrap(label.clone(), reg(11.0), ink).size().x;
        let chip = egui::Rect::from_min_max(
            egui::pos2(o.x + CW - 4.0 - 74.0 - 8.0 - lw - 20.0, o.y + HDR_CY - 11.0),
            egui::pos2(o.x + CW - 4.0 - 74.0 - 8.0, o.y + HDR_CY + 11.0),
        );
        let sz = ui
            .interact(chip, egui::Id::new("cw-snooze"), egui::Sense::click())
            .on_hover_text(crate::i18n::t("Show this again in 10 minutes"));
        if sz.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let (fill, edge) = crate::complete_scene::glass(dark);
        p.rect_filled(chip, 11.0, if sz.hovered() { crate::app::mix(fill, egui::Color32::WHITE, 0.12) } else { fill });
        p.rect_stroke(chip, 11.0, egui::Stroke::new(1.0_f32, edge), egui::StrokeKind::Inside);
        p.stext(chip.center(), egui::Align2::CENTER_CENTER, label, reg(11.0), ink);
        if sz.clicked() {
            snooze(ctx, self.item.id);
            return;
        }
        // Glass hover over the picture (the theme's grey hardly shows on it).
        crate::dm::set_glass(Some(crate::complete_scene::glass(ui.visuals().dark_mode)));
        let hit = title_buttons(ui, o.x + CW - 4.0, o.y + HDR_CY, &[WinBtn::Minimize, WinBtn::Close], "complete");
        crate::dm::set_glass(None);
        match hit {
            Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(WinBtn::Close) => close_soon(ctx),
            _ => {}
        }
    }
}

/// Entry point for `--complete <id>`.
pub fn run() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let id: u64 = args
        .iter()
        .position(|a| a == "--complete")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            eprintln!("--complete needs <id>");
            std::process::exit(2);
        });
    // Snoozed ("--after <seconds>"): wait that long first, before claiming
    // the window (the snoozed dialog still holds it while it closes).
    if let Some(secs) = args.iter().position(|a| a == "--after").and_then(|i| args.get(i + 1)).and_then(|s| s.parse::<u64>().ok()) {
        std::thread::sleep(Duration::from_secs(secs.min(24 * 3600)));
    }
    // One dialog per download: a second spawn (or a Re-download while this one
    // is still up) must not stack duplicates. Windows drops the claim the
    // moment this process ends, so nothing has to clean up after a crash.
    let Some(_slot) = crate::model::claim_window_patiently(&format!("complete_{id}")) else {
        // Already on screen (left open from an earlier finish): say so, or
        // the download's progress window waited its full time limit for a
        // dialog that never came, the two windows side by side.
        if let Some(f) = shown_file(id) {
            let _ = std::fs::write(f, b"");
        }
        return Ok(());
    };
    // Not over a full-screen game, film or presentation: it shows when the
    // user is back.
    crate::platform::wait_while_busy();
    // Nothing to announce if the row was removed before we got here.
    let Some(item) = read_item(id) else {
        return Ok(());
    };
    let app = CompleteApp {
        item,
        scene: crate::complete_scene::current(),
        dont_show: !crate::model::ui_pref_bool("show_complete", true),
        placed: false,
        theme_seen: String::new(),
        theme_check: Instant::now(),
        frames: 0,
    };

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Download complete")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([CW, CH])
        .with_resizable(false)
        .with_decorations(crate::platform::system_title_bar())
        .with_transparent(!crate::platform::system_title_bar())
        // In front of the app in use, as IDM's: it opens while the user is
        // elsewhere, and behind that app nobody saw it.
        .with_always_on_top();
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    let end = eframe::run_native(
        crate::model::APP_NAME,
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            // `true`: the whole window is the concept, so Segoe UI also becomes
            // its default proportional face.
            crate::fonts::install(cc, true);
            // Standalone process: follow the theme saved in `ui.json`.
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    );
    crate::app::wait_for_opening();
    end
}

impl eframe::App for CompleteApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::platform::test_mouse(ctx, raw);
    }

    /// Frameless: the picture covers the whole window.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        crate::platform::frame_cap(ctx);
        if self.frames < 3 {
            self.frames += 1;
            ctx.request_repaint();
            // Its first frame is on screen by the second: the progress
            // window waiting to hand over can go now.
            if self.frames == 2 {
                if let Some(f) = shown_file(self.item.id) {
                    let _ = std::fs::write(f, b"");
                }
            }
        }
        if let Some(text) = crate::i18n::take_font_text() {
            crate::fonts::ensure_text(ctx, &text);
        }
        crate::fonts::ensure_text(ctx, &self.item.filename);
        // Follow theme switches made in the main app while this dialog is up
        // (separate process: ui.json is the only channel).
        if self.theme_check.elapsed() >= Duration::from_secs(1) {
            self.theme_check = Instant::now();
            let theme = crate::app::stored_theme();
            let key = format!("{}:{}", theme, crate::app::theme_is_dark(ctx, &theme));
            if key != self.theme_seen {
                self.theme_seen = key;
                crate::app::apply_theme(ctx, &theme);
            }
        }
        // Come to the front and sit in the middle of the work area: a dialog
        // spawned by a background app must not open behind it, and must not
        // hang over the taskbar.
        if !self.placed {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if crate::model::center_window(ctx, egui::vec2(CW, CH)) {
                self.placed = true;
                crate::platform::bring_to_front();
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_soon(ctx);
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let o = ui.max_rect().min;
                self.paint(ui, o);
            });
    }
}

// ---- the classic window (the default; the owner's pick of 2026-12-26) ----
//   header   0..34      check-in-circle, title; Snooze, minimise, close
//   file     39..76     its kind's outline icon; name, below it the size
//   address  87..115    a link's icon and the address
//   folder   126..154   PC > D: > Downloads > Video
//   buttons  166..195   four of one width, 7px gaps
//   opt-out  207..221   14px checkbox and its label
// Every icon is in the text's colour: dark by day, light by night.
const C_RAD: f32 = 4.0;
const C_PAD_X: f32 = 15.0;
const C_IN_R: f32 = CW - C_PAD_X;
const C_CY: f32 = 17.0;
const C_ICON_Y: f32 = 39.0;
const C_ICON_S: f32 = 37.0;
/// The name and the size line, right of the icon.
const C_COL_X: f32 = C_PAD_X + C_ICON_S + 11.0;
const C_NAME_CY: f32 = 49.0;
const C_SIZE_CY: f32 = 67.0;
const C_BOX_YS: [f32; 2] = [87.0, 126.0];
const C_BOX_H: f32 = 28.0;
const C_BOX_PAD: f32 = 8.0;
const C_BTN_Y: f32 = 166.0;
const C_BTN_H: f32 = 29.0;
const C_BTN_GAP: f32 = 7.0;
const C_CHK_Y: f32 = 207.0;
const C_CHK_S: f32 = 14.0;
const C_CHK_LBL_X: f32 = 36.0;
/// Text in the boxes and on the buttons; the small grey text.
const C_TXT: f32 = 11.5;
const C_LBL: f32 = 10.5;
const C_CHK_TXT: &str = "Don't show this dialog again";

impl CompleteApp {
    /// The classic card: the file (icon, name, size), its address and folder,
    /// Open / Open with / Open folder / Close, and the opt-out.
    fn paint_classic(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let item = self.item.clone();
        let path = item.dest_path();
        let win = at(o, 0.0, 0.0, CW, CH);
        p.rect_filled(win, C_RAD, pl().cg_bg);
        p.rect_stroke(win, C_RAD, egui::Stroke::new(1.0_f32, pl().cg_bd), egui::StrokeKind::Inside);
        if self.classic_title_bar(&ctx, ui, &p, o) {
            return;
        }
        let mouse = ui.input(|i| i.pointer.hover_pos());
        let shown = file_block(&p, o, 1.0, &item.filename, &size_line(item.downloaded_bytes, &item.resolution), &item.url);
        if shown.name_cut {
            ui.interact(at(o, C_COL_X, C_NAME_CY - 10.0, C_IN_R - C_COL_X, 20.0), egui::Id::new("cw-name"), egui::Sense::hover()).on_hover_text(&item.filename);
        }
        let hint = if shown.address_cut { item.url.as_str() } else { crate::i18n::t("Address") };
        ui.interact(shown.boxes[0], egui::Id::new("cw-address"), egui::Sense::hover()).on_hover_text(hint);
        ui.interact(egui::Rect::from_min_size(shown.boxes[1].min, egui::vec2(26.0, C_BOX_H)), egui::Id::new("cw-saved"), egui::Sense::hover()).on_hover_text(crate::i18n::t("Saved as"));
        // A folder's name opens that folder.
        for (i, (r, target)) in saved_path(&p, shown.boxes[1], path.parent().unwrap_or(&path), 1.0, mouse).into_iter().enumerate() {
            let b = ui.interact(r, egui::Id::new(("cw-part", i)), egui::Sense::click()).on_hover_text(target.to_string_lossy());
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if b.clicked() {
                crate::app::open_path(&target, false);
                close_soon(&ctx);
            }
        }
        let widths: Vec<f32> = ACTS.iter().map(|(_, _, l)| crate::shaped::width(&p, crate::i18n::t(l), &reg(C_TXT))).collect();
        let (cells, icons) = act_row(&widths, C_IN_R - C_PAD_X);
        for ((act, icon, label), (x, w)) in ACTS.iter().zip(cells) {
            let r = at(o, C_PAD_X + x, C_BTN_Y, w, C_BTN_H);
            let b = ui.interact(r, egui::Id::new(("cw-act", *act)), egui::Sense::click());
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            act_btn(&p, r, b.hovered(), icons.then_some(*icon), label, 1.0);
            if b.clicked() {
                match *act {
                    "open" => crate::app::open_path(&path, false),
                    "open-with" => open_with(&path),
                    "folder" => crate::app::open_path(&path, true),
                    _ => {}
                }
                // Every action ends the dialog: the opened file, picker or
                // folder is its own process and outlives it.
                close_soon(&ctx);
            }
        }
        let cbr = at(o, C_PAD_X, C_CHK_Y, C_CHK_S, C_CHK_S);
        let lw = p.layout_no_wrap(crate::i18n::t(C_CHK_TXT).to_string(), reg(C_LBL), pl().cg_dim).size().x;
        let hit = at(o, C_PAD_X, C_CHK_Y, (C_CHK_LBL_X - C_PAD_X) + lw, C_CHK_S);
        let b = ui.interact(hit, egui::Id::new("cw-dontshow"), egui::Sense::click());
        if b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if self.dont_show {
            p.rect_filled(cbr, 3.0, DM_ACC());
            dm_icon(&p, egui::Rect::from_center_size(cbr.center(), egui::Vec2::splat(9.0)), DmIcon::Check, egui::Color32::WHITE, 2.2);
        } else {
            p.rect_filled(cbr, 3.0, pl().cg_box_bg);
            p.rect_stroke(cbr, 3.0, egui::Stroke::new(1.0_f32, pl().cg_btn_bd), egui::StrokeKind::Inside);
        }
        mid(&p, egui::pos2(o.x + C_CHK_LBL_X, cbr.center().y), crate::i18n::t(C_CHK_TXT), reg(C_LBL), pl().cg_dim);
        if b.clicked() {
            self.dont_show = !self.dont_show;
            crate::model::ui_pref_set_bool("show_complete", !self.dont_show);
        }
    }

    /// The classic title bar; `true` when Snooze put the window away.
    fn classic_title_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, p: &egui::Painter, o: egui::Pos2) -> bool {
        let chip = classic_header(p, o, 1.0, ui.input(|i| i.pointer.hover_pos()));
        let drag = egui::Rect::from_min_max(o, egui::pos2(chip.min.x - 4.0, o.y + 2.0 * C_CY));
        if ui.interact(drag, egui::Id::new("cw-header"), egui::Sense::click_and_drag()).drag_started() {
            crate::platform::start_drag(ctx);
        }
        let sz = ui.interact(chip, egui::Id::new("cw-snooze"), egui::Sense::click()).on_hover_text(crate::i18n::t("Show this again in 10 minutes"));
        if sz.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if sz.clicked() {
            snooze(ctx, self.item.id);
            return true;
        }
        match title_buttons(ui, o.x + CW - 4.0, o.y + C_CY, &[WinBtn::Minimize, WinBtn::Close], "complete") {
            Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(WinBtn::Close) => close_soon(ctx),
            _ => {}
        }
        false
    }
}

/// Text from `pos` to the right, its capital letters in the true middle: a
/// font's line box leaves more room above them, which put the text a pixel or
/// two lower than the icon beside it.
fn mid(p: &egui::Painter, pos: egui::Pos2, text: &str, font: egui::FontId, color: egui::Color32) {
    let low = if crate::shaped::needs_shaping(text) {
        0.0
    } else {
        let g = p.layout_no_wrap("H".to_string(), font.clone(), color);
        g.mesh_bounds.center().y - g.size().y / 2.0
    };
    crate::shaped::draw(p, pos - egui::vec2(0.0, low), egui::Align2::LEFT_CENTER, text, font, color);
}

/// The classic title bar without its window buttons: mark, title and the
/// Snooze, whose place it returns.
fn classic_header(p: &egui::Painter, o: egui::Pos2, k: f32, mouse: Option<egui::Pos2>) -> egui::Rect {
    let cy = o.y + C_CY * k;
    let c = egui::pos2(o.x + (MARK_X + MARK_S / 2.0) * k, cy);
    p.circle_stroke(c, 5.5 * k, egui::Stroke::new(1.3 * k.max(0.7), pl().cg_txt));
    dm_icon(p, egui::Rect::from_center_size(c, egui::Vec2::splat(8.0 * k)), DmIcon::Check, pl().cg_txt, 1.6 * k);
    let label = crate::i18n::t("Snooze");
    let lw = crate::shaped::width(p, label, &reg(11.0 * k));
    let right = o.x + (CW - 4.0 - 74.0 - 6.0) * k;
    let chip = egui::Rect::from_min_max(egui::pos2(right - lw - 34.0 * k, cy - 12.0 * k), egui::pos2(right, cy + 12.0 * k));
    let hov = mouse.is_some_and(|m| chip.contains(m));
    // No shape behind it: grey, and the text's colour under the mouse.
    let ink = if hov { pl().cg_txt } else { pl().cg_dim };
    p.text(egui::pos2(chip.min.x + 15.5 * k, cy), egui::Align2::CENTER_CENTER, "\u{e046}", crate::fonts::icon(14.0 * k), ink);
    mid(p, egui::pos2(chip.min.x + 25.0 * k, cy), label, reg(11.0 * k), ink);
    let title = crate::i18n::t("Download complete");
    mid(p, egui::pos2(o.x + TITLE_X * k, cy), title, semi(13.0 * k), pl().cg_txt);
    chip
}

/// Where [`file_block`] put the two boxes, and what it had to shorten.
struct FileBlock {
    boxes: [egui::Rect; 2],
    name_cut: bool,
    address_cut: bool,
}

/// "Downloaded 8.30 MB (8701880 Bytes)", and a video's resolution.
fn size_line(bytes: u64, resolution: &str) -> String {
    let line = crate::i18n::t("Downloaded {size} ({bytes} Bytes)").replace("{size}", &format_bytes(bytes)).replace("{bytes}", &bytes.to_string());
    if resolution.is_empty() { line } else { format!("{line} \u{b7} {resolution}") }
}

/// What a program's icon says: its type, "EXE", "MSI", "APK".
fn program_word(name: &str) -> String {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_uppercase()).unwrap_or_default();
    if (1..=4).contains(&ext.len()) { ext } else { "APP".into() }
}

/// The file as a sheet of paper in outline, `s` tall around `c`, with its
/// kind's mark on it; a program's says its type (the owner's picks).
fn file_icon(p: &egui::Painter, c: egui::Pos2, s: f32, name: &str, ink: egui::Color32) {
    use crate::complete_scene::Kind;
    let u = s / 20.0;
    let pt = |x: f32, y: f32| c + egui::vec2(x - 12.0, y - 12.0) * u;
    let st = egui::Stroke::new(1.05 * u, ink);
    let line = |pts: &[(f32, f32)]| {
        p.add(egui::Shape::line(pts.iter().map(|&(x, y)| pt(x, y)).collect(), st));
    };
    // The sheet: round corners of 2, the top right one folded.
    let mut sheet = vec![pt(19.0, 8.0), pt(14.0, 3.0)];
    for (cx, cy, from) in [(7.0, 5.0, 270.0_f32), (7.0, 19.0, 180.0), (17.0, 19.0, 90.0)] {
        for i in 0..=6 {
            let a = (from - 15.0 * i as f32).to_radians();
            sheet.push(pt(cx + 2.0 * a.cos(), cy + 2.0 * a.sin()));
        }
    }
    p.add(egui::Shape::closed_line(sheet, st));
    line(&[(14.0, 3.0), (14.0, 7.3), (14.3, 7.8), (14.8, 8.0), (19.0, 8.0)]);
    let dot = |x: f32, y: f32, r: f32| {
        p.circle_stroke(pt(x, y), r * u, st);
    };
    match crate::complete_scene::kind_of(name) {
        Kind::App => {
            let word = program_word(name);
            let mut size = 5.0 * u;
            let w = p.layout_no_wrap(word.clone(), semi(size), ink).size().x;
            size *= (10.6 * u / w).min(1.0);
            let g = p.layout_no_wrap(word, semi(size), ink);
            p.galley(pt(12.0, 14.8) - g.mesh_bounds.center().to_vec2(), g, ink);
        }
        Kind::Video => {
            p.add(egui::Shape::closed_line(vec![pt(10.3, 11.6), pt(14.9, 14.4), pt(10.3, 17.2)], st));
        }
        Kind::Music => {
            line(&[(10.6, 17.0), (10.6, 12.0), (14.6, 11.2), (14.6, 16.1)]);
            dot(9.5, 17.0, 1.1);
            dot(13.5, 16.1, 1.1);
        }
        Kind::Archive => {
            for y in [10.4, 12.6, 14.6] {
                line(&[(12.0, y), (12.0, y + 0.9)]);
            }
            p.rect_stroke(egui::Rect::from_min_max(pt(11.0, 15.8), pt(13.0, 18.2)), 0.6 * u, st, egui::StrokeKind::Middle);
        }
        Kind::Picture => {
            p.add(egui::Shape::closed_line(vec![pt(8.3, 17.4), pt(10.9, 14.2), pt(12.7, 16.2), pt(13.9, 14.9), pt(15.8, 17.4)], st));
            dot(14.0, 12.0, 0.8);
        }
        Kind::Doc => {
            line(&[(8.8, 12.4), (15.2, 12.4)]);
            line(&[(8.8, 14.7), (15.2, 14.7)]);
            line(&[(8.8, 17.0), (12.8, 17.0)]);
        }
        Kind::Other => {}
    }
}

/// The file: its icon, beside it the name and the size line, below them the
/// address and the empty box for the folder ([`saved_path`]).
fn file_block(p: &egui::Painter, o: egui::Pos2, k: f32, name: &str, size: &str, url: &str) -> FileBlock {
    let x = |x: f32| o.x + x * k;
    let y = |y: f32| o.y + y * k;
    file_icon(p, egui::pos2(x(C_PAD_X + C_ICON_S / 2.0), y(C_ICON_Y + C_ICON_S / 2.0)), C_ICON_S * k, name, pl().cg_txt);
    let room = (C_IN_R - C_COL_X) * k;
    let small = reg(C_LBL * k);
    let size = elide_mid(p, size, small.clone(), room);
    mid(p, egui::pos2(x(C_COL_X), y(C_SIZE_CY)), &size, small, pl().cg_dim);
    let bold = semi(13.5 * k);
    let short = elide_mid(p, name, bold.clone(), room);
    mid(p, egui::pos2(x(C_COL_X), y(C_NAME_CY)), &short, bold, pl().cg_txt);
    let boxes = C_BOX_YS.map(|top| egui::Rect::from_min_max(egui::pos2(x(C_PAD_X), y(top)), egui::pos2(x(C_IN_R), y(top + C_BOX_H))));
    for r in boxes {
        p.rect_filled(r, 3.0 * k, pl().cg_box_bg);
        p.rect_stroke(r, 3.0 * k, egui::Stroke::new(1.0_f32, pl().cg_box_bd), egui::StrokeKind::Inside);
    }
    let (b, txt) = (boxes[0], reg(C_TXT * k));
    p.text(egui::pos2(b.min.x + 15.0 * k, b.center().y), egui::Align2::CENTER_CENTER, IC_LINK, crate::fonts::icon(15.0 * k), pl().cg_txt);
    let address = elide_mid(p, url, txt.clone(), b.width() - (28.0 + C_BOX_PAD) * k);
    mid(p, egui::pos2(b.min.x + 28.0 * k, b.center().y), &address, txt, pl().cg_box_txt);
    FileBlock { boxes, name_cut: short != name, address_cut: address != url }
}

/// The file's folder as Explorer shows it: a computer, then each folder, with
/// arrows between. A long one loses its first folders ("…"), then the middle
/// of the last one's name. Returns where each name
/// is and what it stands for.
fn saved_path(p: &egui::Painter, r: egui::Rect, path: &std::path::Path, k: f32, mouse: Option<egui::Pos2>) -> Vec<(egui::Rect, std::path::PathBuf)> {
    let font = reg(C_TXT * k);
    let (pad, sep, cy) = (4.0 * k, 11.0 * k, r.center().y);
    let arrow = |x: f32| {
        let tip = egui::pos2(x + sep / 2.0 + 1.5 * k, cy);
        let st = egui::Stroke::new(1.2 * k, pl().cg_dim);
        p.line_segment([tip + egui::vec2(-3.0, -3.5) * k, tip], st);
        p.line_segment([tip + egui::vec2(-3.0, 3.5) * k, tip], st);
    };
    p.text(egui::pos2(r.min.x + 15.0 * k, cy), egui::Align2::CENTER_CENTER, "\u{e30c}", crate::fonts::icon(15.0 * k), pl().cg_txt);
    let mut x = r.min.x + 25.0 * k;
    arrow(x);
    x += sep;
    let mut names = path_names(path);
    let widths: Vec<f32> = names.iter().map(|(n, _)| crate::shaped::width(p, n, &font) + 2.0 * pad).collect();
    let (skip, file_w) = fit_path(&widths, r.max.x - 4.0 * k - x, sep, 18.0 * k);
    if skip > 0 {
        p.stext(egui::pos2(x + 9.0 * k, cy), egui::Align2::CENTER_CENTER, "\u{2026}".to_string(), font.clone(), pl().cg_dim);
        x += 18.0 * k;
        arrow(x);
        x += sep;
    }
    let last = names.len().saturating_sub(1);
    let mut out = Vec::new();
    for (i, (name, target)) in names.drain(..).enumerate().skip(skip) {
        let w = if i == last { file_w } else { widths[i] };
        let cell = egui::Rect::from_min_size(egui::pos2(x, cy - 10.0 * k), egui::vec2(w, 20.0 * k));
        if mouse.is_some_and(|m| cell.contains(m)) {
            p.rect_filled(cell, 3.0 * k, pl().cg_hover);
        }
        let shown = if w < widths[i] { elide_mid(p, &name, font.clone(), w - 2.0 * pad) } else { name };
        mid(p, egui::pos2(x + pad, cy), &shown, font.clone(), pl().cg_box_txt);
        out.push((cell, target));
        x += w;
        if i < last {
            arrow(x);
            x += sep;
        }
    }
    out
}

/// Each part of a path and the place it stands for: `D:`, `Downloads`, the
/// file. A network path starts with its computer and shared folder.
fn path_names(path: &std::path::Path) -> Vec<(String, std::path::PathBuf)> {
    use std::path::Component;
    let mut out: Vec<(String, std::path::PathBuf)> = Vec::new();
    let mut so_far = std::path::PathBuf::new();
    for c in path.components() {
        so_far.push(c);
        let name = c.as_os_str().to_string_lossy().to_string();
        match c {
            Component::Prefix(_) => out.push((name, so_far.clone())),
            // "D:" alone means the drive's current folder: "D:\" is its top.
            Component::RootDir => match out.last_mut() {
                Some(drive) => drive.1 = so_far.clone(),
                None => out.push((name, so_far.clone())),
            },
            _ => out.push((name, so_far.clone())),
        }
    }
    out
}

/// How many of a path's first parts to leave out, and how wide the last (the
/// file) may be, for `widths` with `sep` between to fit in `room`; `dots` is
/// the width of the "…" that stands for the left out ones.
fn fit_path(widths: &[f32], room: f32, sep: f32, dots: f32) -> (usize, f32) {
    let Some((&file, folders)) = widths.split_last() else { return (0, 0.0) };
    // The file's name keeps at least 55% when both are long.
    let least = file.min(room * 0.55);
    for skip in 0..=folders.len() {
        let lead = if skip > 0 { dots + sep } else { 0.0 };
        let used = lead + folders[skip..].iter().map(|w| w + sep).sum::<f32>();
        if used + least <= room {
            return (skip, file.min(room - used));
        }
    }
    (folders.len(), file.min((room - dots - sep).max(0.0)))
}

/// The classic card's buttons: what each does, its icon (Material) and name.
#[cfg(windows)]
const ACTS: &[(&str, &str, &str)] = &[
    ("open", "\u{e89e}", "Open"),
    ("open-with", IC_OPEN_WITH, "Open with..."),
    ("folder", "\u{e2c8}", "Open folder"),
    ("close", "\u{e5cd}", "Close"),
];
#[cfg(not(windows))]
const ACTS: &[(&str, &str, &str)] = &[
    ("open", "\u{e89e}", "Open"),
    ("folder", "\u{e2c8}", "Open folder"),
    ("close", "\u{e5cd}", "Close"),
];
/// Three squares and a plus, drawn (`open_with_icon`): the owner's pick.
#[cfg(windows)]
const IC_OPEN_WITH: &str = "open-with";
const ACT_ICON: f32 = 15.0;
const ACT_ICON_GAP: f32 = 6.0;

/// The buttons' left edges and widths across the card: all of one width when
/// the longest name fits, else each as wide as it needs, the room left shared
/// out. The icons go when a language's names leave no room for them (`true`:
/// with icons).
fn act_row(widths: &[f32], whole: f32) -> (Vec<(f32, f32)>, bool) {
    let n = widths.len() as f32;
    let same = (whole - C_BTN_GAP * (n - 1.0)) / n;
    let icon = ACT_ICON + ACT_ICON_GAP;
    let room = same * n - widths.iter().sum::<f32>();
    let icons = room - icon * n >= 8.0 * n;
    let even = widths.iter().all(|w| w + if icons { icon } else { 0.0 } + 10.0 <= same);
    let pad = (room / n).max(0.0);
    let mut x = 0.0;
    let cells = widths
        .iter()
        .map(|w| {
            let cell = (x, if even { same } else { w + pad });
            x += cell.1 + C_BTN_GAP;
            cell
        })
        .collect();
    (cells, icons)
}

/// Three rounded squares and a plus at the top right, `s` wide around `c`.
fn open_with_icon(p: &egui::Painter, c: egui::Pos2, s: f32, color: egui::Color32) {
    let u = s / 20.0;
    let st = egui::Stroke::new((1.9 * u).max(1.0), color);
    let pt = |x: f32, y: f32| c + egui::vec2(x - 10.0, y - 10.0) * u;
    for (x, y) in [(2.0, 2.0), (2.0, 12.0), (12.0, 12.0)] {
        p.rect_stroke(egui::Rect::from_min_max(pt(x, y), pt(x + 6.0, y + 6.0)), 1.2 * u, st, egui::StrokeKind::Middle);
    }
    p.line_segment([pt(12.0, 5.0), pt(18.0, 5.0)], st);
    p.line_segment([pt(15.0, 2.0), pt(15.0, 8.0)], st);
}

/// One of them: outlined box, icon and name on one middle line.
fn act_btn(p: &egui::Painter, r: egui::Rect, hov: bool, icon: Option<&str>, label: &str, k: f32) {
    p.rect_filled(r, 3.0 * k, if hov { pl().cg_hover } else { pl().cg_box_bg });
    p.rect_stroke(r, 3.0 * k, egui::Stroke::new(1.0_f32, if hov { pl().cg_ctl } else { pl().cg_btn_bd }), egui::StrokeKind::Inside);
    let label = crate::i18n::t(label);
    let Some(icon) = icon else {
        p.stext(r.center(), egui::Align2::CENTER_CENTER, label.to_string(), reg(C_TXT * k), pl().cg_txt);
        return;
    };
    let w = crate::shaped::width(p, label, &reg(C_TXT * k));
    let x = r.center().x - (w + (ACT_ICON + ACT_ICON_GAP) * k) / 2.0;
    let c = egui::pos2(x + ACT_ICON * k / 2.0, r.center().y);
    if icon == "open-with" {
        open_with_icon(p, c, ACT_ICON * k, pl().cg_txt);
    } else {
        p.text(c, egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(ACT_ICON * k), pl().cg_txt);
    }
    mid(p, egui::pos2(x + (ACT_ICON + ACT_ICON_GAP) * k, r.center().y), label, reg(C_TXT * k), pl().cg_txt);
}

/// Windows' own "Open with" picker for one file.
fn open_with(path: &std::path::Path) {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("rundll32.exe").arg("shell32.dll,OpenAs_RunDLL").arg(path).spawn();
    }
    #[cfg(not(windows))]
    {
        crate::app::open_path(path, false);
    }
}

/// A small, still-moving copy of one look for Settings (`r` keeps the
/// window's 460:236 shape). Nothing in it reacts to the mouse.
pub fn preview(p: &egui::Painter, r: egui::Rect, look: &str, t: f32) {
    let k = r.width() / CW;
    let o = r.min;
    let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x * k, o.y + y * k), egui::vec2(w * k, h * k));
    let pt = |x: f32, y: f32| egui::pos2(o.x + x * k, o.y + y * k);
    let white = egui::Color32::WHITE;
    if look == "classic" {
        let win = at(0.0, 0.0, CW, CH);
        p.rect_filled(win, C_RAD * k, pl().cg_bg);
        p.rect_stroke(win, C_RAD * k, egui::Stroke::new(1.0_f32, pl().cg_bd), egui::StrokeKind::Inside);
        classic_header(p, o, k, None);
        let d = 3.5 * k;
        let st = egui::Stroke::new(1.0_f32, pl().cg_txt);
        let (m, x) = (egui::pos2(o.x + (CW - 60.0) * k, o.y + C_CY * k), egui::pos2(o.x + (CW - 22.0) * k, o.y + C_CY * k));
        p.line_segment([m - egui::vec2(d, 0.0), m + egui::vec2(d, 0.0)], st);
        p.line_segment([x + egui::vec2(-d, -d), x + egui::vec2(d, d)], st);
        p.line_segment([x + egui::vec2(-d, d), x + egui::vec2(d, -d)], st);
        let sample = file_block(p, o, k, "sunrise.mp4", &size_line(16_244_571, "1920\u{d7}1080"), "https://example.com/sunrise.mp4");
        let folder: std::path::PathBuf = [if cfg!(windows) { "D:\\" } else { "/" }, "Downloads", "Video"].iter().collect();
        saved_path(p, sample.boxes[1], &folder, k, None);
        let widths: Vec<f32> = ACTS.iter().map(|(_, _, l)| crate::shaped::width(p, crate::i18n::t(l), &reg(C_TXT * k)) / k).collect();
        let (cells, icons) = act_row(&widths, C_IN_R - C_PAD_X);
        for ((_, icon, l), (x, w)) in ACTS.iter().zip(cells) {
            act_btn(p, at(C_PAD_X + x, C_BTN_Y, w, C_BTN_H), false, icons.then_some(*icon), l, k);
        }
        p.rect_stroke(at(C_PAD_X, C_CHK_Y, C_CHK_S, C_CHK_S), 2.0, egui::Stroke::new(1.0_f32, pl().cg_btn_bd), egui::StrokeKind::Inside);
        mid(p, egui::pos2(o.x + C_CHK_LBL_X * k, o.y + (C_CHK_Y + 7.0) * k), crate::i18n::t(C_CHK_TXT), reg(C_LBL * k), pl().cg_dim);
        return;
    }
    let dark = p.ctx().style().visuals.dark_mode;
    let ink = scene_ink(dark);
    let name = "Tera Mera Rishta - Diya Jahan [1080p].mp4";
    let kind = crate::complete_scene::kind_of(name);
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    crate::complete_scene::paint(&clip, r, look, t, dark, kind);
    p.circle_stroke(pt(MARK_X + 7.0, HDR_CY), 5.5 * k, egui::Stroke::new(1.0_f32, ink));
    p.stext(pt(TITLE_X, HDR_CY), egui::Align2::LEFT_CENTER, crate::i18n::t("Download complete").to_string(), semi(13.0 * k), ink);
    let x = pt(CW - 30.0, HDR_CY);
    let d = 3.5 * k;
    p.line_segment([x + egui::vec2(-d, -d), x + egui::vec2(d, d)], egui::Stroke::new(1.0_f32, ink));
    p.line_segment([x + egui::vec2(-d, d), x + egui::vec2(d, -d)], egui::Stroke::new(1.0_f32, ink));
    let btn = at(CW - PAD_X - 112.0, ROW_Y, 112.0, ROW_H);
    p.rect_filled(btn, ROW_H / 2.0 * k, OPEN_BG);
    let half = (ROW_H / 2.0 * k) as u8;
    p.rect_filled(egui::Rect::from_min_max(egui::pos2(btn.max.x - 36.0 * k, btn.min.y), btn.max), egui::CornerRadius { nw: 0, sw: 0, ne: half, se: half }, FOLDER_BG);
    p.stext(egui::pos2(btn.min.x + 18.0 * k, btn.center().y), egui::Align2::LEFT_CENTER, format!("\u{25b6} {}", crate::i18n::t("Open")), semi(12.5 * k), white);
    dm_icon(p, egui::Rect::from_center_size(egui::pos2(btn.max.x - 18.0 * k, btn.center().y), egui::Vec2::splat(15.0 * k)), DmIcon::Folder, white, 1.2);
    let pill = egui::Rect::from_min_max(pt(PAD_X, ROW_Y), egui::pos2(btn.min.x - 8.0 * k, btn.max.y));
    name_pill(p, pill, name, "15.49 MB \u{b7} 1920\u{d7}1080", kind, dark, k);
    p.rect_stroke(r, 0.0, egui::Stroke::new(1.0_f32, crate::complete_scene::glass(dark).1), egui::StrokeKind::Inside);
}

/// Text on the pictures: white by night, deep slate by day.
fn scene_ink(dark: bool) -> egui::Color32 {
    if dark { egui::Color32::WHITE } else { egui::Color32::from_rgb(15, 23, 42) }
}

/// The finished file on a glass pill (`r`, as tall as the Open button): its
/// kind's icon in a coloured circle, the name, and below it `meta`. `k`
/// scales the text (Settings' small tiles).
fn name_pill(p: &egui::Painter, r: egui::Rect, name: &str, meta: &str, kind: crate::complete_scene::Kind, dark: bool, k: f32) {
    let (fill, edge) = crate::complete_scene::glass(dark);
    let rad = r.height() / 2.0;
    p.rect_filled(r, rad, fill);
    p.rect_stroke(r, rad, egui::Stroke::new(1.0_f32, edge), egui::StrokeKind::Inside);
    let d = r.height() - 10.0 * k;
    let c = egui::pos2(r.min.x + 5.0 * k + d / 2.0, r.center().y);
    crate::complete_scene::paint_badge(p, c, d, kind);
    let x = c.x + d / 2.0 + 8.0 * k;
    let w = (r.max.x - rad * 0.6 - x).max(10.0);
    let (ink, dim) = if dark {
        (egui::Color32::WHITE, egui::Color32::from_white_alpha(185))
    } else {
        (egui::Color32::from_rgb(15, 23, 42), egui::Color32::from_rgb(71, 85, 105))
    };
    let name = elide_mid(p, name, semi(12.0 * k), w);
    crate::shaped::draw(p, egui::pos2(x, r.center().y - 6.5 * k), egui::Align2::LEFT_CENTER, &name, semi(12.0 * k), ink);
    p.stext(egui::pos2(x, r.center().y + 8.0 * k), egui::Align2::LEFT_CENTER, meta.to_string(), reg(10.0 * k), dim);
}

#[cfg(test)]
#[test]
fn the_buttons_fill_the_card_and_never_overlap() {
    let whole = C_IN_R - C_PAD_X;
    for (widths, with_icons) in [(vec![28.0, 64.0, 62.0, 30.0], true), (vec![30.0, 120.0, 80.0, 40.0], true), (vec![90.0, 110.0, 105.0, 90.0], false)] {
        let (cells, icons) = act_row(&widths, whole);
        assert_eq!(icons, with_icons);
        for (c, w) in cells.iter().zip(&widths) {
            let need = if icons { ACT_ICON + ACT_ICON_GAP } else { 0.0 };
            assert!(c.1 >= w + need, "{c:?} is too narrow for {w}");
        }
        for pair in cells.windows(2) {
            assert!((pair[0].0 + pair[0].1 + C_BTN_GAP - pair[1].0).abs() < 0.01);
        }
        let last = cells[cells.len() - 1];
        assert!((last.0 + last.1 - whole).abs() < 0.01, "ends at {} of {whole}", last.0 + last.1);
    }
}

#[cfg(test)]
#[test]
fn a_program_says_its_type() {
    assert_eq!(program_word("AnyDesk.exe"), "EXE");
    assert_eq!(program_word("app.msix"), "MSIX");
    assert_eq!(program_word("Tool.AppImage"), "APP");
    assert!(size_line(8_701_880, "").contains("8701880"));
    assert!(size_line(8_701_880, "1920x1080").ends_with("1920x1080"));
}

#[cfg(test)]
#[test]
fn a_long_path_fits_its_box_and_keeps_the_file() {
    let (sep, dots) = (11.0, 18.0);
    let used = |w: &[f32], (skip, file): (usize, f32)| {
        let lead = if skip > 0 { dots + sep } else { 0.0 };
        lead + w[skip..w.len() - 1].iter().map(|x| x + sep).sum::<f32>() + file
    };
    // All of it when there is room.
    assert_eq!(fit_path(&[20.0, 60.0, 40.0, 120.0], 360.0, sep, dots), (0, 120.0));
    for w in [vec![20.0, 200.0, 150.0, 120.0], vec![20.0, 60.0, 900.0], vec![20.0, 700.0, 900.0], vec![900.0], vec![20.0, 60.0, 60.0, 60.0, 60.0, 90.0, 190.0]] {
        let fit = fit_path(&w, 360.0, sep, dots);
        assert!(used(&w, fit) <= 360.01, "{w:?} -> {fit:?}");
        assert!(fit.1 >= 150.0_f32.min(w[w.len() - 1]), "the file's name is too short: {w:?} -> {fit:?}");
    }
}

#[cfg(all(test, windows))]
#[test]
fn each_part_of_the_path_opens_its_own_folder() {
    let names = path_names(std::path::Path::new(r"D:\Downloads\Video\a.mp4"));
    let shown: Vec<_> = names.iter().map(|(n, t)| (n.as_str(), t.to_str().unwrap())).collect();
    assert_eq!(shown, [("D:", r"D:\"), ("Downloads", r"D:\Downloads"), ("Video", r"D:\Downloads\Video"), ("a.mp4", r"D:\Downloads\Video\a.mp4")]);
    let names = path_names(std::path::Path::new(r"\\nas\films\a.mp4"));
    assert_eq!(names.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(), [r"\\nas\films", "a.mp4"]);
}
