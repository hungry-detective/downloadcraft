//! Queues (`--queues`): its own window. A list of queues on the left (Main
//! and the user's own), and for the chosen one a single row of controls
//! (Start / Stop, how many at once, what to do when all are done) above the
//! downloads waiting and running in it, in the order they start.
//!
//! The running app owns the queues: this window reads `queue.json` and the
//! app's `queues-state.json` (which queues run, the start order) once a
//! second, and its buttons go back through `cmd.json`, like the progress
//! windows'.

use crate::app::pl;
use crate::dm::*;
use crate::model::{DownloadItem, Status};
use crate::shaped::ShapeText;

const W: f32 = 660.0;
const H: f32 = 450.0;
const SIDE_W: f32 = 170.0;
const ROW_H: f32 = 36.0;

pub fn spawn() {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--queues");
    crate::platform::start_program(cmd, "the Queues window");
}

#[derive(Default, Clone)]
struct QState {
    name: String,
    running: bool,
    max: usize,
    start_at: String,
    stop_at: String,
}

#[derive(Default)]
struct AppState {
    main_running: bool,
    max: usize,
    finish: String,
    active: Vec<u64>,
    order: Vec<u64>,
    queues: Vec<QState>,
}

struct QueuesWin {
    sel: String,
    items: Vec<DownloadItem>,
    state: AppState,
    read_at: Option<std::time::Instant>,
    /// A row being dragged to a new place, and where the press was.
    drag: Option<(u64, egui::Pos2)>,
    new_name: String,
    start_at: String,
    stop_at: String,
    times_for: String,
    placed: bool,
    done: bool,
}

pub fn run() -> eframe::Result<()> {
    let mut app = QueuesWin {
        sel: String::new(),
        items: Vec::new(),
        state: AppState::default(),
        read_at: None,
        drag: None,
        new_name: String::new(),
        start_at: String::new(),
        stop_at: String::new(),
        times_for: "\u{0}".into(),
        placed: false,
        done: false,
    };
    app.read();
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Queues")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([W, if own { H } else { H - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        crate::model::APP_NAME,
        crate::platform::native_options_drawn_first(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

/// One order for the app (see `check_cmd` in `app/state.rs`).
fn send(cmd: serde_json::Value) {
    let Some(p) = crate::model::config_dir().map(|d| d.join("cmd.json")) else { return };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() {
        return;
    }
    let mut val: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = val.as_array_mut() {
        arr.push(cmd);
        if let Ok(json) = serde_json::to_string(&val) {
            let _ = crate::model::atomic_write(&p, json.as_bytes());
        }
    }
}

impl eframe::App for QueuesWin {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::platform::test_mouse(ctx, raw);
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        if self.done {
            return;
        }
        if !self.placed {
            self.placed = crate::model::center_window(ctx, egui::vec2(W, H));
            if self.placed {
                crate::platform::bring_to_front();
            }
            ctx.request_repaint();
        }
        if self.read_at.is_none_or(|t| t.elapsed().as_millis() > 900) {
            self.read();
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
            self.close(ctx);
            return;
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl QueuesWin {
    fn close(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.done = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        crate::threads::go(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }

    fn read(&mut self) {
        self.read_at = Some(std::time::Instant::now());
        let dir = crate::model::config_dir();
        if let Some(v) = dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("queue.json")).ok())
            .and_then(|s| serde_json::from_str::<Vec<DownloadItem>>(s.trim_start_matches('\u{feff}')).ok())
        {
            self.items = v;
        }
        let v: serde_json::Value = dir
            .as_ref()
            .and_then(|d| std::fs::read_to_string(d.join("queues-state.json")).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(serde_json::Value::Null);
        let ids = |k: &str| v.get(k).and_then(|x| x.as_array()).map(|a| a.iter().filter_map(|x| x.as_u64()).collect()).unwrap_or_default();
        let s = |x: &serde_json::Value, k: &str| x.get(k).and_then(|y| y.as_str()).unwrap_or("").to_string();
        self.state = AppState {
            main_running: v.get("main_running").and_then(|x| x.as_bool()).unwrap_or(false),
            max: v.get("max").and_then(|x| x.as_u64()).unwrap_or(3) as usize,
            finish: s(&v, "finish"),
            active: ids("active"),
            order: ids("order"),
            queues: v
                .get("queues")
                .and_then(|x| x.as_array())
                .map(|a| {
                    a.iter()
                        .map(|q| QState {
                            name: s(q, "name"),
                            running: q.get("running").and_then(|x| x.as_bool()).unwrap_or(false),
                            max: q.get("max").and_then(|x| x.as_u64()).unwrap_or(2) as usize,
                            start_at: s(q, "start_at"),
                            stop_at: s(q, "stop_at"),
                        })
                        .collect()
                })
                .unwrap_or_default(),
        };
        if !self.sel.is_empty() && !self.state.queues.iter().any(|q| q.name == self.sel) {
            self.sel.clear();
        }
    }

    /// The chosen queue's downloads that are not finished: running ones
    /// first, then the waiting ones in their start order, then the rest.
    fn members(&self) -> Vec<&DownloadItem> {
        let mut v: Vec<&DownloadItem> = self
            .items
            .iter()
            .filter(|d| d.queue == self.sel && !matches!(d.status, Status::Completed))
            .collect();
        let rank = |d: &DownloadItem| -> (u8, usize) {
            if self.state.active.contains(&d.id) || matches!(d.status, Status::Downloading) {
                (0, 0)
            } else if let Some(p) = self.state.order.iter().position(|x| *x == d.id) {
                (1, p)
            } else if matches!(d.status, Status::Queued) {
                (2, 0)
            } else {
                (3, 0)
            }
        };
        v.sort_by_key(|d| rank(d));
        v
    }

    fn draw(&mut self, ui: &mut egui::Ui, own: bool) {
        let ctx = ui.ctx().clone();
        let card = ui.max_rect();
        let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
        let p = ui.painter().clone();
        let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h));
        p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);

        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(egui::pos2(o.x + 41.0, o.y + 20.0), egui::Align2::LEFT_CENTER, "Queues", semi(13.0), pl().dm_txt);
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + W - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, W - 80.0, 39.0), egui::Id::new("qw-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            if title_buttons(ui, o.x + W - 4.0, o.y + 20.0, &[WinBtn::Close], "qw") == Some(WinBtn::Close) {
                self.close(&ctx);
                return;
            }
        }

        // ---- the queues ----
        let side = at(DM_X, 52.0, SIDE_W, H - 52.0 - 66.0);
        dm_box(&p, side);
        let mut y = side.min.y + 6.0;
        let mut names: Vec<(String, bool, usize)> = vec![(String::new(), self.state.main_running, self.count("")) ];
        for q in &self.state.queues {
            names.push((q.name.clone(), q.running, self.count(&q.name)));
        }
        for (name, running, n) in names {
            let r = egui::Rect::from_min_size(egui::pos2(side.min.x + 4.0, y), egui::vec2(SIDE_W - 8.0, 32.0));
            let b = ui.interact(r, egui::Id::new(("qw-q", name.clone())), egui::Sense::click());
            let sel = self.sel == name;
            if sel {
                p.rect_filled(r, 6.0, DM_ACC().gamma_multiply(0.2));
            } else if b.hovered() {
                p.rect_filled(r, 6.0, pl().dm_hover);
            }
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.circle_filled(egui::pos2(r.min.x + 12.0, r.center().y), 4.0, if running { DM_OK } else { pl().dm_line });
            let label = if name.is_empty() { "Main".to_string() } else { name.clone() };
            p.stext(egui::pos2(r.min.x + 24.0, r.center().y), egui::Align2::LEFT_CENTER, elide_left(&label, 16), if sel { semi(12.0) } else { reg(12.0) }, pl().dm_txt);
            p.stext(egui::pos2(r.max.x - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, n.to_string(), reg(11.0), pl().dm_dim);
            if b.clicked() {
                self.sel = name;
            }
            y += 34.0;
        }
        // A new queue.
        let nb = egui::Rect::from_min_size(egui::pos2(side.min.x + 6.0, side.max.y - 38.0), egui::vec2(SIDE_W - 46.0, 30.0));
        dm_field(ui, "qw-new", nb, nb.max.x - 8.0, &mut self.new_name, "New queue", false);
        let add_r = egui::Rect::from_min_size(egui::pos2(nb.max.x + 4.0, nb.min.y), egui::vec2(30.0, 30.0));
        let add = ui.interact(add_r, egui::Id::new("qw-add"), egui::Sense::click());
        btn_flat(&p, add_r, add.hovered(), "+");
        let name = self.new_name.trim().to_string();
        let can_add = !name.is_empty() && name != "Main" && !self.state.queues.iter().any(|q| q.name == name);
        if (add.clicked() || (ctx.input(|i| i.key_pressed(egui::Key::Enter)) && ctx.memory(|m| m.has_focus(egui::Id::new("qw-new"))))) && can_add {
            send(serde_json::json!({ "action": "queue_add", "name": name }));
            self.state.queues.push(QState { name: name.clone(), max: 2, ..Default::default() });
            self.sel = name;
            self.new_name.clear();
        }

        // ---- the chosen queue: one row of controls ----
        let x0 = DM_X + SIDE_W + 16.0;
        let wi = W - x0 - DM_X;
        let main = self.sel.is_empty();
        let q = self.state.queues.iter().find(|q| q.name == self.sel).cloned();
        let (running, max) = match &q {
            Some(q) => (q.running, q.max),
            None => (self.state.main_running, self.state.max),
        };
        let members = self.members();
        let rows: Vec<(u64, String, String, String, bool, bool)> = members
            .iter()
            .map(|d| {
                let live = self.state.active.contains(&d.id) || matches!(d.status, Status::Downloading);
                let (state, col_live) = match &d.status {
                    _ if live => {
                        let pct = d.total_bytes.filter(|t| *t > 0).map(|t| (d.downloaded_bytes as f64 / t as f64 * 100.0).round() as u64);
                        (pct.map_or("Downloading".to_string(), |p| format!("Downloading · {p}%")), true)
                    }
                    Status::Queued => ("Waiting".to_string(), false),
                    Status::Paused => ("Paused".to_string(), false),
                    Status::Failed(_) => ("Failed".to_string(), false),
                    _ => (String::new(), false),
                };
                let size = d.total_bytes.filter(|t| *t > 0).map(crate::model::format_bytes).unwrap_or_default();
                let movable = self.state.order.contains(&d.id);
                (d.id, d.filename.clone(), state, size, col_live, movable)
            })
            .collect();
        drop(members);
        let downloading = rows.iter().filter(|r| r.4).count();
        let waiting = rows.len() - downloading;
        // One row of cards, all the same height, right to left: Start, then
        // when-done (Main) or the start and stop times, then At once; the
        // name and its state take the rest. Each card: a small label on top,
        // its control under it.
        const CARD_H: f32 = 54.0;
        const GAP: f32 = 6.0;
        let ry = 52.0;
        let lab_y = ry + 13.0;
        let ctl_y = ry + 24.0; // controls are 22 high: 24..46
        let go_r = at(x0 + wi - 80.0, ry, 80.0, CARD_H);
        let cap = |x: f32, text: &str| {
            p.stext(egui::pos2(o.x + x, o.y + lab_y), egui::Align2::LEFT_CENTER, text, reg(9.5), pl().dm_dim);
        };
        let mut right = x0 + wi - 80.0 - GAP;
        if main {
            let cw = 132.0;
            let cx = right - cw;
            dm_box(&p, at(cx, ry, cw, CARD_H));
            cap(cx + 10.0, "When all are done");
            let cur = match self.state.finish.as_str() {
                "shutdown" => "Shut down",
                "sleep" => "Sleep",
                "hibernate" => "Hibernate",
                "exit" => "Exit Download Craft",
                _ => "Do nothing",
            };
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(at(cx + 8.0, ctl_y, cw - 16.0, 22.0)));
            child.spacing_mut().interact_size.y = 22.0;
            child.spacing_mut().button_padding = egui::vec2(6.0, 1.0);
            egui::ComboBox::from_id_salt("qw-finish").width(cw - 16.0).height(200.0).selected_text(cur).show_ui(&mut child, |ui| {
                for (k, l) in [("nothing", "Do nothing"), ("exit", "Exit Download Craft"), ("shutdown", "Shut down"), ("sleep", "Sleep"), ("hibernate", "Hibernate")] {
                    if ui.selectable_label(self.state.finish == k, l).clicked() {
                        send(serde_json::json!({ "action": "finish", "value": k }));
                        self.state.finish = k.to_string();
                    }
                }
            });
            right = cx - GAP;
        } else if let Some(q) = &q {
            if self.times_for != q.name {
                self.times_for = q.name.clone();
                self.start_at = q.start_at.clone();
                self.stop_at = q.stop_at.clone();
            }
            let cw = 132.0;
            let cx = right - cw;
            dm_box(&p, at(cx, ry, cw, CARD_H));
            let (start_x, stop_x) = (cx + 8.0, cx + 8.0 + 55.0 + 6.0);
            cap(start_x + 2.0, "Start at");
            cap(stop_x + 2.0, "Stop at");
            let a = at(start_x, ctl_y, 55.0, 22.0);
            dm_field(ui, "qw-start", a, a.max.x - 5.0, &mut self.start_at, "HH:MM", false);
            let b = at(stop_x, ctl_y, 55.0, 22.0);
            dm_field(ui, "qw-stop", b, b.max.x - 5.0, &mut self.stop_at, "HH:MM", false);
            let ok = |s: &str| s.trim().is_empty() || crate::model::parse_hhmm(s.trim()).is_some();
            if (self.start_at != q.start_at || self.stop_at != q.stop_at) && ok(&self.start_at) && ok(&self.stop_at) {
                send(serde_json::json!({ "action": "queue_times", "name": q.name, "start_at": self.start_at.trim(), "stop_at": self.stop_at.trim() }));
                let (sa, so) = (self.start_at.trim().to_string(), self.stop_at.trim().to_string());
                if let Some(m) = self.state.queues.iter_mut().find(|x| x.name == q.name) {
                    m.start_at = sa;
                    m.stop_at = so;
                }
            }
            right = cx - GAP;
        }
        // At once: - n +
        let aw = 86.0;
        let ax = right - aw;
        dm_box(&p, at(ax, ry, aw, CARD_H));
        cap(ax + 10.0, "At once");
        let mut nx = ax + 9.0;
        for (label, d) in [("\u{2212}", -1i64), ("+", 1)] {
            let r = at(nx, ctl_y, 22.0, 22.0);
            let b = ui.interact(r, egui::Id::new(("qw-max", label)), egui::Sense::click());
            btn_flat(&p, r, b.hovered(), label);
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if b.clicked() {
                let v = (max as i64 + d).clamp(1, 16) as usize;
                if v != max {
                    send(serde_json::json!({ "action": "queue_max", "name": self.sel, "value": v }));
                    self.set_max(v);
                }
            }
            if d < 0 {
                p.stext(at(nx + 22.0, ctl_y, 24.0, 22.0).center(), egui::Align2::CENTER_CENTER, max.to_string(), semi(12.5), pl().dm_txt);
                nx += 46.0;
            }
        }
        // The name and its state, in the card that is left.
        let tw = ax - GAP - x0;
        dm_box(&p, at(x0, ry, tw, CARD_H));
        let room = ((tw - 20.0) / 7.5).max(6.0) as usize;
        let title = if main { "Main queue".to_string() } else { self.sel.clone() };
        p.stext(egui::pos2(o.x + x0 + 10.0, o.y + lab_y + 4.0), egui::Align2::LEFT_CENTER, elide_left(&title, room), semi(13.5), pl().dm_txt);
        let status = if running { format!("Running \u{b7} {downloading} on, {waiting} waiting") } else { format!("Stopped \u{b7} {waiting} waiting") };
        p.stext(egui::pos2(o.x + x0 + 10.0, o.y + ctl_y + 13.0), egui::Align2::LEFT_CENTER, elide_left(&status, ((tw - 20.0) / 5.4).max(8.0) as usize), reg(10.5), if running { DM_OK } else { pl().dm_dim });
        // Start / Stop: a card-high button.
        let go = ui.interact(go_r, egui::Id::new("qw-go"), egui::Sense::click());
        if running {
            btn_flat(&p, go_r, go.hovered(), "Stop");
        } else {
            dm_gradient(&p, go_r, DM_RAD, DM_ACC(), DM_ACC2());
            if go.hovered() {
                p.rect_filled(go_r, DM_RAD, egui::Color32::from_white_alpha(22));
            }
            p.stext(go_r.center(), egui::Align2::CENTER_CENTER, "Start", semi(13.0), egui::Color32::WHITE);
        }
        if go.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if go.clicked() {
            send(serde_json::json!({ "action": if running { "queue_stop" } else { "queue_start" }, "name": self.sel }));
            self.set_running(!running);
        }

        // ---- what is in it, in start order ----
        let list_r = at(x0, 116.0, wi, H - 116.0 - 66.0);
        dm_box(&p, list_r);
        let inner = list_r.shrink2(egui::vec2(2.0, 3.0));
        if rows.is_empty() {
            let msg = if main {
                "Nothing waiting. Downloads added with \"Start later\" wait here."
            } else {
                "Empty. Right-click a download → Move to queue to put it here."
            };
            p.stext(list_r.center(), egui::Align2::CENTER_CENTER, msg, reg(11.5), pl().dm_dim);
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            // The mouse drags rows to a new place; a finger scrolls.
            let by = egui::scroll_area::ScrollSource { drag: child.input(|i| i.any_touches()), ..egui::scroll_area::ScrollSource::ALL };
            let mut seen: Vec<(u64, egui::Rect)> = Vec::new();
            let mut last = 0;
            egui::ScrollArea::vertical().scroll_source(by).auto_shrink([false, false]).show_rows(&mut child, ROW_H, rows.len(), |ui, range| {
                last = range.end;
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                for (n, (id, name, state, size, live, movable)) in rows[range.clone()].iter().enumerate() {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
                    if *movable {
                        seen.push((*id, r));
                    }
                    let pp = ui.painter();
                    if resp.hovered() || self.drag.is_some_and(|d| d.0 == *id) {
                        pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 5.0, pl().dm_hover);
                    }
                    pp.stext(egui::pos2(r.min.x + 12.0, r.center().y), egui::Align2::LEFT_CENTER, format!("{}", range.start + n + 1), reg(11.0), pl().dm_dim);
                    pp.stext(egui::pos2(r.min.x + 36.0, r.center().y), egui::Align2::LEFT_CENTER, elide_left(name, 28), reg(12.0), pl().dm_txt);
                    pp.stext(egui::pos2(r.max.x - 196.0, r.center().y), egui::Align2::LEFT_CENTER, state.clone(), reg(11.0), if *live { DM_OK } else { pl().dm_dim });
                    pp.stext(egui::pos2(r.max.x - 70.0, r.center().y), egui::Align2::RIGHT_CENTER, size.clone(), reg(11.0), pl().dm_dim);
                    // ↑ ↓ change the start order; × takes it out of its queue.
                    let mut bx = r.max.x - 62.0;
                    let buttons: Vec<(&str, serde_json::Value)> = {
                        let mut v = Vec::new();
                        if *movable {
                            v.push(("↑", serde_json::json!({ "action": "queue_move", "id": id, "dir": -1 })));
                            v.push(("↓", serde_json::json!({ "action": "queue_move", "id": id, "dir": 1 })));
                        }
                        if !main {
                            v.push(("×", serde_json::json!({ "action": "queue_unassign", "id": id })));
                        }
                        v
                    };
                    for (label, cmd) in buttons {
                        let br = egui::Rect::from_min_size(egui::pos2(bx, r.center().y - 12.0), egui::vec2(24.0, 24.0));
                        let b = ui.interact(br, egui::Id::new(("qw-b", *id, label)), egui::Sense::click());
                        if b.hovered() {
                            ui.painter().rect_filled(br, 5.0, pl().dm_hover2);
                            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.painter().stext(br.center(), egui::Align2::CENTER_CENTER, label, semi(12.0), pl().dm_txt);
                        if b.clicked() {
                            send(cmd);
                            self.read_at = None;
                        }
                        bx += 20.0;
                    }
                }
            });
            let after = rows.iter().skip(last).find(|r| r.5).map(|r| r.0);
            self.drag_rows(&ctx, &p, inner, &seen, after);
        }

        // ---- bottom ----
        let act_y = H - 54.0;
        p.stext(egui::pos2(o.x + DM_X, o.y + act_y + 18.0), egui::Align2::LEFT_CENTER, if main { "Right-click downloads in the list → Move to queue." } else { "" }, reg(11.0), pl().dm_dim);
        let close_r = at(W - DM_X - 90.0, act_y, 90.0, 34.0);
        if !main {
            let del_r = at(W - DM_X - 90.0 - 10.0 - 110.0, act_y, 110.0, 34.0);
            let del = ui.interact(del_r, egui::Id::new("qw-del"), egui::Sense::click());
            if del.hovered() {
                p.rect_filled(del_r, DM_RAD, pl().dm_hover);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.stext(del_r.center(), egui::Align2::CENTER_CENTER, "Delete queue", reg(11.5), pl().dm_warn);
            if del.clicked() {
                send(serde_json::json!({ "action": "queue_delete", "name": self.sel }));
                let gone = self.sel.clone();
                self.state.queues.retain(|x| x.name != gone);
                self.sel.clear();
                return;
            }
        }
        let x_b = ui.interact(close_r, egui::Id::new("qw-close"), egui::Sense::click());
        btn_flat(&p, close_r, x_b.hovered(), "Close");
        if x_b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if x_b.clicked() {
            self.close(&ctx);
        }
    }

    /// Drag a waiting row to a new place: press on it (not on its buttons),
    /// move, let go; a line shows where it lands. `after`: the waiting row
    /// that follows the ones in sight.
    fn drag_rows(&mut self, ctx: &egui::Context, p: &egui::Painter, view: egui::Rect, rows: &[(u64, egui::Rect)], after: Option<u64>) {
        let (pressed, down, pos) = ctx.input(|i| (i.pointer.primary_pressed() && !i.any_touches(), i.pointer.primary_down(), i.pointer.interact_pos()));
        let Some(pos) = pos else { return };
        if pressed && view.contains(pos) {
            self.drag = rows.iter().find(|(_, r)| r.contains(pos) && pos.x < r.max.x - 66.0).map(|(id, _)| (*id, pos));
        }
        let Some((id, start)) = self.drag else { return };
        let moved = (pos.y - start.y).abs() > 5.0;
        // It lands before the first row whose middle is below the pointer.
        let at = rows.iter().position(|(_, r)| pos.y < r.center().y);
        if down {
            if moved {
                let y = at.map(|i| rows[i].1.top()).or(rows.last().map(|r| r.1.bottom())).unwrap_or(pos.y);
                p.with_clip_rect(view).hline(view.x_range(), y, egui::Stroke::new(2.0_f32, DM_ACC()));
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            }
            ctx.request_repaint();
            return;
        }
        self.drag = None;
        let before = at.map(|i| rows[i].0).or(after);
        if moved && before != Some(id) {
            send(serde_json::json!({ "action": "queue_move", "id": id, "before": before.unwrap_or(0) }));
            self.read_at = None;
        }
    }

    fn count(&self, queue: &str) -> usize {
        self.items.iter().filter(|d| d.queue == queue && !matches!(d.status, Status::Completed)).count()
    }

    fn set_running(&mut self, on: bool) {
        if self.sel.is_empty() {
            self.state.main_running = on;
        } else if let Some(q) = self.state.queues.iter_mut().find(|q| q.name == self.sel) {
            q.running = on;
        }
    }

    fn set_max(&mut self, v: usize) {
        if self.sel.is_empty() {
            self.state.max = v;
        } else if let Some(q) = self.state.queues.iter_mut().find(|q| q.name == self.sel) {
            q.max = v;
        }
    }
}
