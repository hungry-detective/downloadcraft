//! P3.3 companions: Drop Basket (`--basket`) and Mini status (`--mini`).
//!
//! - Basket: tiny always-on-top window. Paste a URL + Add, or DROP `.txt`
//!   (one URL per line) / `.url` files onto it — dropped links queue
//!   straight into the shared `queue.json`.
//! - Mini: compact live status (active count, total speed, overall bar) with
//!   Open-main / Pause-all / Resume / Close. Orders travel via `cmd.json`
//!   (`pause_all` / `resume_all`), consumed by the main app.

use crate::model::{
    append_to_queue, apply_rename_template, category_of, config_dir, is_download_url, AppendResult,
    DownloadItem,
};

fn ui_prefs() -> (String, usize, String, bool) {
    // (save_dir, connections, rename_template, category_folders)
    let v: serde_json::Value = config_dir()
        .and_then(|p| std::fs::read_to_string(p.join("ui.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let dir = v
        .get("save_dir")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| {
            dirs::download_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned())
        });
    let conns = v
        .get("connections_default")
        .and_then(|x| x.as_u64())
        .map(|n| (n as usize).clamp(1, 32))
        .unwrap_or(16);
    let tpl = v
        .get("rename_template")
        .and_then(|x| x.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("{name}")
        .to_string();
    let cat = v
        .get("category_folders")
        .and_then(|x| x.as_bool())
        .unwrap_or(true);
    (dir, conns, tpl, cat)
}

fn queue_one(url: &str) -> &'static str {
    let url = url.trim().trim_matches(|c| c == '"' || c == '\'');
    if !is_download_url(url) || url.len() > 2048 {
        return "not a URL";
    }
    let (base, conns, tpl, cat) = ui_prefs();
    let mut name = apply_rename_template(
        &tpl,
        &crate::model::filename_from_url(url),
        url,
    );
    if name.trim().is_empty() {
        name = crate::model::filename_from_url(url);
    }
    let mut dir = std::path::PathBuf::from(&base);
    if cat {
        dir.push(category_of(&name));
    }
    let mut item = DownloadItem::new(
        0,
        url.to_string(),
        crate::engine::sanitize_filename(&name),
        dir.to_string_lossy().to_string(),
        conns,
    );
    match append_to_queue(&mut item) {
        AppendResult::Added(_) => "queued",
        AppendResult::AlreadyQueued(_) => "already queued",
        AppendResult::Error(_) => "queue error",
    }
}

/// URLs inside a dropped file: `.url` (URL= line) or plain text (any token).
pub(crate) fn urls_from_dropped(path: &std::path::Path) -> Vec<String> {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    let data = match std::fs::read_to_string(path) {
        Ok(d) => d,
        Err(_) => return Vec::new(),
    };
    if ext == "url" {
        return data
            .lines()
            .filter_map(|l| {
                let t = l.trim();
                t.strip_prefix("URL=")
                    .or_else(|| t.strip_prefix("url="))
                    .map(|u| u.trim().to_string())
            })
            .collect();
    }
    if ext == "txt" || ext == "lnk" || ext.is_empty() {
        return data
            .split(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            .filter(|t| is_download_url(t))
            .map(|t| t.to_string())
            .collect();
    }
    Vec::new()
}

fn read_queue() -> Vec<DownloadItem> {
    config_dir()
        .and_then(|p| std::fs::read_to_string(p.join("queue.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn send_cmd(action: &str) {
    let Some(p) = config_dir().map(|d| d.join("cmd.json")) else {
        return;
    };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() { return; }
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = v.as_array_mut() {
        arr.push(serde_json::json!({ "action": action }));
        if let Ok(json) = serde_json::to_string_pretty(&v) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}

/// Open the Drop Basket (Tools → Drop Basket): a process of its own.
pub fn spawn_basket() {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--basket");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }
    crate::platform::start_program(cmd, "the Drop Basket");
}

fn launch_main() {
    let Ok(exe) = crate::platform::launch_path() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000008);
    }
    let _ = cmd.spawn();
}

fn centered_window(title: &str, w: f32, h: f32) -> eframe::NativeOptions {
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(crate::platform::app_id())
        .with_title(title)
        .with_inner_size([w, if own { h } else { h - 40.0 }])
        .with_always_on_top()
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    crate::platform::native_options_drawn_first(viewport)
}

fn center_on_first(ctx: &egui::Context, done: &mut bool, w: f32, h: f32) {
    if *done {
        return;
    }
    // Retries until the monitor geometry is known, then lands in the middle of
    // the work area (taskbar excluded), in front.
    if crate::model::center_window(ctx, egui::vec2(w, h)) {
        *done = true;
        crate::platform::bring_to_front();
    }
}

/// The card and title bar these small windows share with the app's other
/// windows. Returns the card's top-left (as if the title bar were there)
/// and whether the window was closed.
fn frame_and_title(ui: &mut egui::Ui, title: &str, w: f32) -> (egui::Pos2, bool) {
    use crate::app::pl;
    use crate::dm::*;
    use crate::shaped::ShapeText;
    let own = !crate::platform::system_title_bar();
    let ctx = ui.ctx().clone();
    let card = ui.max_rect();
    let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
    let p = ui.painter().clone();
    p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
    if !own {
        return (o, false);
    }
    dm_mark(&p, egui::Rect::from_min_size(o + egui::vec2(15.0, 11.0), egui::Vec2::splat(18.0)));
    p.stext(o + egui::vec2(41.0, 20.0), egui::Align2::LEFT_CENTER, title, semi(13.0), pl().dm_txt);
    p.line_segment([o + egui::vec2(1.0, 39.5), o + egui::vec2(w - 1.0, 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
    if ui.interact(egui::Rect::from_min_size(o, egui::vec2(w - 50.0, 39.0)), egui::Id::new("small-head"), egui::Sense::click_and_drag()).drag_started() {
        crate::platform::start_drag(&ctx);
    }
    let closed = title_buttons(ui, o.x + w - 4.0, o.y + 20.0, &[WinBtn::Close], "small") == Some(WinBtn::Close);
    (o, closed)
}

/// A button in the app's style: filled in the accent (`primary`) or flat.
fn small_btn(ui: &egui::Ui, r: egui::Rect, id: &str, label: &str, primary: bool) -> bool {
    use crate::app::pl;
    use crate::dm::*;
    use crate::shaped::ShapeText;
    let p = ui.painter();
    let b = ui.interact(r, egui::Id::new(("small-btn", id)), egui::Sense::click());
    if b.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if primary {
        dm_gradient(p, r, DM_RAD, DM_ACC(), DM_ACC2());
        if b.hovered() {
            p.rect_filled(r, DM_RAD, egui::Color32::from_white_alpha(22));
        }
        p.stext(r.center(), egui::Align2::CENTER_CENTER, label, semi(12.5), egui::Color32::WHITE);
    } else {
        btn_flat(p, r, b.hovered(), label);
    }
    let _ = pl();
    b.clicked()
}

fn close_now(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    crate::threads::go(|| {
        std::thread::sleep(std::time::Duration::from_millis(400));
        std::process::exit(0);
    });
}

// ---------------------------------------------------------------- basket ---

const BW: f32 = 420.0;
const BH: f32 = 500.0;

struct BasketApp {
    url: String,
    notice: String,
    centered: bool,
    /// The window takes links dragged from a browser (src/linkdrop.rs).
    drop_ready: bool,
    items: Vec<DownloadItem>,
    last: std::time::Instant,
}

impl BasketApp {
    fn refresh(&mut self) {
        self.items = read_queue();
        self.last = std::time::Instant::now();
    }

    fn ingest_drops(&mut self, ctx: &egui::Context) {
        // Links dragged from a browser, and files (src/linkdrop.rs).
        if let Some(d) = crate::linkdrop::take() {
            let mut n = 0;
            let mut msgs = Vec::new();
            let mut links = d.links;
            for p in &d.files {
                if !p.is_dir() {
                    links.extend(urls_from_dropped(p));
                }
            }
            for u in links {
                let r = queue_one(&u);
                if r == "queued" {
                    n += 1;
                } else if msgs.len() < 2 {
                    msgs.push(r.to_string());
                }
            }
            self.notice = if n > 0 {
                format!("Queued {n} link{}.", if n == 1 { "" } else { "s" })
            } else if msgs.is_empty() {
                "Nothing to download in what was dropped.".to_string()
            } else {
                msgs.join("; ")
            };
            self.refresh();
        }
        let dropped: Vec<std::path::PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if dropped.is_empty() {
            return;
        }
        let mut n = 0;
        let mut msgs = Vec::new();
        for p in dropped {
            if p.is_dir() {
                continue;
            }
            for u in urls_from_dropped(&p) {
                let r = queue_one(&u);
                if r == "queued" {
                    n += 1;
                } else if msgs.len() < 3 {
                    msgs.push(format!("{}: {r}", p.display()));
                }
            }
        }
        self.notice = if n > 0 {
            format!("Queued {n} link(s) from dropped files.")
        } else if msgs.is_empty() {
            "No URLs found in dropped files (.txt / .url).".to_string()
        } else {
            msgs.join("; ")
        };
        self.refresh();
    }

    fn add(&mut self) {
        if self.url.trim().is_empty() {
            return;
        }
        let r = queue_one(&self.url);
        self.notice = if r == "queued" { "Queued.".to_string() } else { r.to_string() };
        if r == "queued" {
            self.url.clear();
        }
        self.refresh();
    }
}

/// Entry point for `--basket`.
pub fn run_basket() -> eframe::Result<()> {
    let Some(_slot) = crate::model::claim_window("basket") else { return Ok(()) };
    let mut app = BasketApp {
        url: String::new(),
        notice: "Paste a link, or drag links or .txt / .url files here.".to_string(),
        centered: false,
        drop_ready: false,
        items: Vec::new(),
        last: std::time::Instant::now() - std::time::Duration::from_secs(10),
    };
    app.refresh();
    eframe::run_native(
        "Drop Basket",
        centered_window("Drop Basket", BW, BH),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            // Spawned as its own process: pick up whatever theme `ui.json`
            // holds (written by the main app / the Settings window).
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for BasketApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        crate::platform::frame_cap(ctx);
        use crate::app::pl;
        use crate::dm::*;
        use crate::shaped::ShapeText;
        center_on_first(ctx, &mut self.centered, BW, BH);
        if self.centered && !self.drop_ready {
            self.drop_ready = crate::linkdrop::accept();
        }
        self.ingest_drops(ctx);
        if self.last.elapsed() >= std::time::Duration::from_secs(2) {
            self.refresh();
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_now(ctx);
            return;
        }
        let hovering_files = ctx.input(|i| !i.raw.hovered_files.is_empty()) || crate::linkdrop::hovering();
        if crate::linkdrop::hovering() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let (o, closed) = frame_and_title(ui, "Drop Basket", BW);
            if closed {
                close_now(ui.ctx());
                return;
            }
            let p = ui.painter().clone();
            let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(o + egui::vec2(x, y), egui::vec2(w, h));
            let wi = BW - 2.0 * DM_X;
            // ---- a link ----
            let field = at(DM_X, 52.0, wi - 84.0, DM_BOX_H);
            dm_field(ui, "basket-url", field, field.max.x - 13.0, &mut self.url, "https://…", false);
            if small_btn(ui, at(DM_X + wi - 76.0, 52.0, 76.0, DM_BOX_H), "add", "Add", true) || ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.add();
            }
            p.stext(o + egui::vec2(DM_X, 52.0 + DM_BOX_H + 14.0), egui::Align2::LEFT_CENTER, elide_mid(&p, &self.notice, reg(11.0), wi), reg(11.0), pl().dm_dim);
            // ---- the drop area ----
            let drop = at(DM_X, 116.0, wi, 70.0);
            let edge = if hovering_files { DM_ACC() } else { pl().dm_box_bd };
            p.rect_filled(drop, DM_RAD, if hovering_files { DM_ACC().gamma_multiply(0.12) } else { pl().dm_line.gamma_multiply(0.4) });
            p.add(egui::Shape::dashed_line(
                &[drop.left_top(), drop.right_top(), drop.right_bottom(), drop.left_bottom(), drop.left_top()],
                egui::Stroke::new(1.2_f32, edge),
                6.0,
                4.0,
            ));
            p.stext(drop.center() - egui::vec2(0.0, 8.0), egui::Align2::CENTER_CENTER, if hovering_files { "Drop to download" } else { "Drag links here" }, semi(12.0), if hovering_files { DM_ACC() } else { pl().dm_txt });
            p.stext(drop.center() + egui::vec2(0.0, 12.0), egui::Align2::CENTER_CENTER, "from a web page, or .txt / .url files of links", reg(10.5), pl().dm_dim);
            // ---- the queue, newest first ----
            let ly = 200.0;
            // Only what is still to do: finished downloads are in the app.
            let open: Vec<&DownloadItem> = self.items.iter().rev().filter(|d| !matches!(d.status, crate::model::Status::Completed)).collect();
            let head = match open.len() {
                0 => "Nothing waiting".to_string(),
                1 => "1 download waiting or running".to_string(),
                n => format!("{n} downloads waiting or running"),
            };
            p.stext(o + egui::vec2(DM_X, ly + 8.0), egui::Align2::LEFT_CENTER, head, reg(11.0), pl().dm_lbl);
            let list = at(DM_X, ly + 22.0, wi, BH - ly - 22.0 - 16.0);
            dm_box(&p, list);
            if open.is_empty() {
                p.stext(list.center(), egui::Align2::CENTER_CENTER, "Links you add here start downloading in the app.", reg(11.0), pl().dm_dim);
            }
            let mut y = list.min.y + 6.0;
            for d in open.into_iter().take(10) {
                if y + 26.0 > list.max.y {
                    break;
                }
                let dot = match d.status {
                    crate::model::Status::Completed => DM_OK,
                    crate::model::Status::Downloading => DM_ACC(),
                    crate::model::Status::Failed(_) => egui::Color32::from_rgb(0xef, 0x44, 0x44),
                    _ => DM_YEL,
                };
                p.circle_filled(egui::pos2(list.min.x + 14.0, y + 12.0), 3.5, dot);
                crate::fonts::ensure_text(ui.ctx(), &d.filename);
                p.stext(egui::pos2(list.min.x + 26.0, y + 12.0), egui::Align2::LEFT_CENTER, elide_mid(&p, &d.filename, reg(11.5), wi - 110.0), reg(11.5), pl().dm_txt);
                p.stext(egui::pos2(list.max.x - 10.0, y + 12.0), egui::Align2::RIGHT_CENTER, d.status.label(), reg(10.5), pl().dm_dim);
                y += 26.0;
            }
        });
    }
}

// ------------------------------------------------------------------ mini ---

const MW: f32 = 360.0;
const MH: f32 = 210.0;

struct MiniApp {
    centered: bool,
    active: usize,
    queued: usize,
    speed: f64,
    frac: f32,
}

/// Entry point for `--mini`.
pub fn run_mini() -> eframe::Result<()> {
    let mut app = MiniApp { centered: false, active: 0, queued: 0, speed: 0.0, frac: 0.0 };
    refresh_mini(&mut app);
    eframe::run_native(
        "Download Craft Mini",
        centered_window("Download Craft Mini", MW, MH),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            // Spawned as its own process: pick up whatever theme `ui.json`
            // holds (written by the main app / the Settings window).
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

fn refresh_mini(app: &mut MiniApp) {
    let items = read_queue();
    let snap: serde_json::Value = config_dir()
        .and_then(|p| std::fs::read_to_string(p.join("progress.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let mut active = 0;
    let mut queued = 0;
    let mut speed = 0.0;
    let mut dl = 0u64;
    let mut total = 0u64;
    let mut any_total = false;
    for d in &items {
        match d.status {
            crate::model::Status::Downloading => {
                active += 1;
                let id = d.id.to_string();
                let e = snap.get("items").and_then(|m| m.get(&id));
                let s = e
                    .and_then(|x| x.get("speed"))
                    .and_then(|x| x.as_f64())
                    .unwrap_or(d.speed_bps);
                speed += s;
                let dd = e
                    .and_then(|x| x.get("downloaded"))
                    .and_then(|x| x.as_u64())
                    .unwrap_or(d.downloaded_bytes);
                dl += dd;
                if let Some(t) = e
                    .and_then(|x| x.get("total"))
                    .and_then(|x| x.as_u64())
                    .or(d.total_bytes)
                {
                    total += t;
                    any_total = true;
                }
            }
            crate::model::Status::Queued | crate::model::Status::Paused => queued += 1,
            _ => {}
        }
    }
    app.active = active;
    app.queued = queued;
    app.speed = speed;
    app.frac = if any_total && total > 0 {
        (dl as f32 / total as f32).clamp(0.0, 1.0)
    } else {
        0.0
    };
}

impl eframe::App for MiniApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        crate::platform::frame_cap(ctx);
        use crate::app::pl;
        use crate::dm::*;
        use crate::shaped::ShapeText;
        center_on_first(ctx, &mut self.centered, MW, MH);
        refresh_mini(self);
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_now(ctx);
            return;
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            let (o, closed) = frame_and_title(ui, "Download Craft Mini", MW);
            if closed {
                close_now(ui.ctx());
                return;
            }
            let p = ui.painter().clone();
            let wi = MW - 2.0 * DM_X;
            let line = format!(
                "{} downloading · {} waiting",
                self.active, self.queued
            );
            p.stext(o + egui::vec2(DM_X, 62.0), egui::Align2::LEFT_CENTER, line, semi(14.0), pl().dm_txt);
            let speed = if self.speed > 0.0 { crate::model::format_speed(self.speed) } else { "idle".to_string() };
            p.stext(o + egui::vec2(DM_X + wi, 62.0), egui::Align2::RIGHT_CENTER, speed, semi(13.0), DM_ACC());
            // ---- everything running, as one bar ----
            let bar = egui::Rect::from_min_size(o + egui::vec2(DM_X, 84.0), egui::vec2(wi, 10.0));
            p.rect_filled(bar, 5.0, pl().dm_trough);
            let frac = crate::app::smooth_frac(ui.ctx(), 0, self.frac);
            if frac > 0.0 {
                dm_gradient_x(&p, egui::Rect::from_min_size(bar.min, egui::vec2(bar.width() * frac, bar.height())), 5.0, DM_ACC(), DM_ACC2());
            }
            p.stext(o + egui::vec2(DM_X + wi, 108.0), egui::Align2::RIGHT_CENTER, format!("{:.0}%", self.frac * 100.0), reg(11.0), pl().dm_dim);
            // ---- what to do ----
            let by = MH - 58.0;
            let bw = (wi - 16.0) / 3.0;
            if small_btn(ui, egui::Rect::from_min_size(o + egui::vec2(DM_X, by), egui::vec2(bw, 36.0)), "open", "Open app", true) {
                launch_main();
            }
            if small_btn(ui, egui::Rect::from_min_size(o + egui::vec2(DM_X + bw + 8.0, by), egui::vec2(bw, 36.0)), "pause", "Pause all", false) {
                send_cmd("pause_all");
            }
            if small_btn(ui, egui::Rect::from_min_size(o + egui::vec2(DM_X + 2.0 * (bw + 8.0), by), egui::vec2(bw, 36.0)), "resume", "Resume", false) {
                send_cmd("resume_all");
            }
        });
    }
}
