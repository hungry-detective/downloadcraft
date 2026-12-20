//! The "Download complete" window.
//!
//! The main app pops this up when a download finishes:
//! `download_craft.exe --complete <id>`. Settings → "Download complete
//! window" picks its look (`complete_look` in ui.json):
//! - "classic" (the default): the card with the Address and "The file saved
//!   as" fields, four buttons and "Don't show this dialog again";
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
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(400));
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
    eframe::run_native(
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
    )
}

impl eframe::App for CompleteApp {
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

// ---- the classic window (the default): the card measured from
// `complete_window.html` ----
//   header   1..32      check-in-circle, title, minimise and close
//   summary  40..72     32px doc icon, "Download complete" 13/600, bytes 10
//   address  82..123    label 10 at y=82, box (16,97,428,26)
//   saved    128..169   label 10 at y=128, box (16,143,428,26)
//   buttons  178..204   four buttons, 8px gaps
//   opt-out  212..226   14px checkbox at x=16, 10px label at x=34
const C_RAD: f32 = 4.0;
const C_PAD_X: f32 = 16.0;
const C_IN_R: f32 = 444.0;
const C_DOC_S: f32 = 32.0;
const C_DOC_Y: f32 = 40.0;
const C_SUM_X: f32 = 60.0;
const C_SUM_SUB_Y: f32 = 58.0;
const C_LBL_1_Y: f32 = 82.0;
const C_LBL_2_Y: f32 = 128.0;
const C_LBL_BOX_GAP: f32 = 15.0;
const C_BOX_H: f32 = 26.0;
const C_BOX_PAD: f32 = 10.0;
const C_BTN_Y: f32 = 178.0;
const C_BTN_H: f32 = 26.0;
const C_BTN_GAP: f32 = 8.0;
const C_CHK_Y: f32 = 212.0;
const C_CHK_S: f32 = 14.0;
const C_CHK_LBL_X: f32 = 34.0;
const C_CHK_TXT: &str = "Don't show this dialog again";

impl CompleteApp {
    /// The classic card: summary, the Address and "The file saved as"
    /// fields, Open / Open with / Open folder / Close, and the opt-out.
    fn paint_classic(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let item = self.item.clone();
        p.rect_filled(at(o, 0.0, 0.0, CW, CH), C_RAD, pl().cg_bg);
        p.rect_stroke(at(o, 0.0, 0.0, CW, CH), C_RAD, egui::Stroke::new(1.0_f32, pl().cg_bd), egui::StrokeKind::Inside);
        self.classic_title_bar(&ctx, ui, &p, o);
        dm_icon(&p, at(o, C_PAD_X, C_DOC_Y, C_DOC_S, C_DOC_S), DmIcon::Doc, DM_ACC(), 1.35);
        p.stext(egui::pos2(o.x + C_SUM_X, o.y + C_DOC_Y), egui::Align2::LEFT_TOP, crate::i18n::t("Download complete").to_string(), semi(13.0), pl().cg_txt);
        p.stext(egui::pos2(o.x + C_SUM_X, o.y + C_SUM_SUB_Y), egui::Align2::LEFT_TOP, classic_summary(&item), reg(10.0), pl().cg_dim);
        field(&p, o, C_LBL_1_Y, "Address", &item.url);
        field(&p, o, C_LBL_2_Y, "The file saved as", &item.dest_path().to_string_lossy());
        let path = item.dest_path();
        let mut acts = vec![("Open", "open"), ("Open folder", "folder"), ("Snooze", "snooze"), ("Close", "close")];
        #[cfg(windows)]
        acts.insert(1, ("Open with...", "open-with"));
        let bw = (C_IN_R - C_PAD_X - C_BTN_GAP * (acts.len() as f32 - 1.0)) / acts.len() as f32;
        for (i, (label, act)) in acts.iter().enumerate() {
            let r = at(o, C_PAD_X + i as f32 * (bw + C_BTN_GAP), C_BTN_Y, bw, C_BTN_H);
            let b = ui.interact(r, egui::Id::new(("cw-act", *act)), egui::Sense::click());
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            dlg_btn(&p, r, b.hovered(), label);
            if b.clicked() {
                match *act {
                    "open" => crate::app::open_path(&path, false),
                    "open-with" => open_with(&path),
                    "folder" => crate::app::open_path(&path, true),
                    "snooze" => return snooze(&ctx, item.id),
                    _ => {}
                }
                // Every action ends the dialog: the opened file, picker or
                // folder is its own process and outlives it.
                close_soon(&ctx);
            }
        }
        let cbr = at(o, C_PAD_X, C_CHK_Y, C_CHK_S, C_CHK_S);
        let lw = p.layout_no_wrap(crate::i18n::t(C_CHK_TXT).to_string(), reg(10.0), pl().cg_dim).size().x;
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
        p.stext(egui::pos2(o.x + C_CHK_LBL_X, cbr.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(C_CHK_TXT).to_string(), reg(10.0), pl().cg_dim);
        if b.clicked() {
            self.dont_show = !self.dont_show;
            crate::model::ui_pref_set_bool("show_complete", !self.dont_show);
        }
    }

    fn classic_title_bar(&mut self, ctx: &egui::Context, ui: &mut egui::Ui, p: &egui::Painter, o: egui::Pos2) {
        let c = egui::pos2(o.x + MARK_X + MARK_S / 2.0, o.y + HDR_CY);
        p.circle_stroke(c, 5.5, egui::Stroke::new(1.3_f32, DM_ACC()));
        dm_icon(p, egui::Rect::from_center_size(c, egui::Vec2::splat(8.0)), DmIcon::Check, DM_ACC(), 1.6);
        p.stext(egui::pos2(o.x + TITLE_X, o.y + HDR_CY), egui::Align2::LEFT_CENTER, crate::i18n::t("Download complete").to_string(), semi(13.0), pl().cg_txt);
        if ui.interact(at(o, 0.0, 0.0, CW - 90.0, HDR_H), egui::Id::new("cw-header"), egui::Sense::click_and_drag()).drag_started() {
            crate::platform::start_drag(ctx);
        }
        match title_buttons(ui, o.x + CW - 4.0, o.y + HDR_CY, &[WinBtn::Minimize, WinBtn::Close], "complete") {
            Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(WinBtn::Close) => close_soon(ctx),
            _ => {}
        }
    }
}

/// "Downloaded 15.49 MB (16244571 Bytes) · 1920×1080".
fn classic_summary(item: &DownloadItem) -> String {
    if item.resolution.is_empty() {
        format!("Downloaded {} ({} Bytes)", format_bytes(item.downloaded_bytes), item.downloaded_bytes)
    } else {
        format!("Downloaded {} ({} Bytes) \u{b7} {}", format_bytes(item.downloaded_bytes), item.downloaded_bytes, item.resolution)
    }
}

/// One labelled field block: a label and a single-line box, the value elided
/// in the middle so both ends of a long address or path stay readable.
fn field(p: &egui::Painter, o: egui::Pos2, y: f32, label: &str, value: &str) {
    p.stext(egui::pos2(o.x + C_PAD_X, o.y + y), egui::Align2::LEFT_TOP, crate::i18n::t(label).to_string(), reg(10.0), pl().cg_dim);
    let r = at(o, C_PAD_X, y + C_LBL_BOX_GAP, C_IN_R - C_PAD_X, C_BOX_H);
    p.rect_filled(r, 3.0, pl().cg_box_bg);
    p.rect_stroke(r, 3.0, egui::Stroke::new(1.0_f32, pl().cg_box_bd), egui::StrokeKind::Inside);
    let txt = elide_mid(p, value, reg(10.0), r.width() - 2.0 * C_BOX_PAD);
    crate::shaped::draw(p, egui::pos2(r.min.x + C_BOX_PAD, r.center().y), egui::Align2::LEFT_CENTER, &txt, reg(10.0), pl().cg_box_txt);
}

/// The classic card's button: outlined box, 10.5px label.
fn dlg_btn(p: &egui::Painter, r: egui::Rect, hov: bool, label: &str) {
    p.rect_filled(r, 3.0, if hov { pl().cg_hover } else { pl().cg_box_bg });
    p.rect_stroke(r, 3.0, egui::Stroke::new(1.0_f32, if hov { pl().cg_ctl } else { pl().cg_btn_bd }), egui::StrokeKind::Inside);
    p.stext(r.center(), egui::Align2::CENTER_CENTER, crate::i18n::t(label).to_string(), reg(10.5), pl().cg_txt);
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
        p.rect_filled(r, C_RAD * k, pl().cg_bg);
        p.rect_stroke(r, C_RAD * k, egui::Stroke::new(1.0_f32, pl().cg_bd), egui::StrokeKind::Inside);
        p.circle_stroke(pt(MARK_X + 7.0, HDR_CY), 5.5 * k, egui::Stroke::new(1.0_f32, DM_ACC()));
        p.stext(pt(TITLE_X, HDR_CY), egui::Align2::LEFT_CENTER, crate::i18n::t("Download complete").to_string(), semi(13.0 * k), pl().cg_txt);
        dm_icon(p, at(C_PAD_X, C_DOC_Y, C_DOC_S, C_DOC_S), DmIcon::Doc, DM_ACC(), 1.0);
        p.stext(pt(C_SUM_X, C_DOC_Y), egui::Align2::LEFT_TOP, crate::i18n::t("Download complete").to_string(), semi(13.0 * k), pl().cg_txt);
        p.stext(pt(C_SUM_X, C_SUM_SUB_Y), egui::Align2::LEFT_TOP, "Downloaded 15.49 MB \u{b7} 1920\u{d7}1080".to_string(), reg(10.0 * k), pl().cg_dim);
        for y in [C_LBL_1_Y, C_LBL_2_Y] {
            p.rect_filled(at(C_PAD_X, y + C_LBL_BOX_GAP, C_IN_R - C_PAD_X, C_BOX_H), 3.0 * k, pl().cg_box_bg);
            p.rect_stroke(at(C_PAD_X, y + C_LBL_BOX_GAP, C_IN_R - C_PAD_X, C_BOX_H), 3.0 * k, egui::Stroke::new(1.0_f32, pl().cg_box_bd), egui::StrokeKind::Inside);
            p.rect_filled(at(C_PAD_X, y + 2.0, 60.0, 6.0), 2.0, pl().cg_dim.gamma_multiply(0.6));
        }
        let bw = (C_IN_R - C_PAD_X - C_BTN_GAP * 3.0) / 4.0;
        for (i, l) in ["Open", "Open with...", "Open folder", "Close"].iter().enumerate() {
            let b = at(C_PAD_X + i as f32 * (bw + C_BTN_GAP), C_BTN_Y, bw, C_BTN_H);
            dlg_btn_scaled(p, b, l, k);
        }
        p.rect_stroke(at(C_PAD_X, C_CHK_Y, C_CHK_S, C_CHK_S), 2.0, egui::Stroke::new(1.0_f32, pl().cg_btn_bd), egui::StrokeKind::Inside);
        p.stext(pt(C_CHK_LBL_X, C_CHK_Y + 7.0), egui::Align2::LEFT_CENTER, crate::i18n::t(C_CHK_TXT).to_string(), reg(10.0 * k), pl().cg_dim);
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

fn dlg_btn_scaled(p: &egui::Painter, r: egui::Rect, label: &str, k: f32) {
    p.rect_filled(r, 3.0 * k, pl().cg_box_bg);
    p.rect_stroke(r, 3.0 * k, egui::Stroke::new(1.0_f32, pl().cg_btn_bd), egui::StrokeKind::Inside);
    p.stext(r.center(), egui::Align2::CENTER_CENTER, crate::i18n::t(label).to_string(), reg(10.5 * k), pl().cg_txt);
}
