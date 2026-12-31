//! The Statistics window (`--stats`, Tools → Statistics): how much was
//! downloaded (today, this month, ever), how fast, how reliably, the last 30
//! days as bars and the sites most downloaded from. "Keep a record" turns
//! counting off (ui.json `stats_off`); Reset starts again from nothing.
//! Reads `stats.json` (see `model::stats`) every 2 seconds.

use crate::app::pl;
use crate::fonts::{reg, semi};
use crate::model::{claim_window, format_bytes, Stats};
use crate::shaped::ShapeText;
use std::time::{Duration, Instant};

const SW: f32 = 560.0;
const SH: f32 = 600.0;

struct StatsApp {
    s: Stats,
    read_at: Instant,
    placed: bool,
    /// Reset was pressed once: the second press (within 5 s) resets.
    reset_armed: Option<Instant>,
}

/// Opens the window (a process of its own).
pub fn spawn() {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--stats");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }
    crate::platform::start_program(cmd, "the statistics window");
}

pub fn run() -> eframe::Result<()> {
    let Some(_slot) = claim_window("stats") else {
        return Ok(());
    };
    let app = StatsApp { s: crate::model::stats(), read_at: Instant::now(), placed: false, reset_armed: None };
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Statistics")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([SW, SH])
        .with_resizable(false)
        .with_decorations(crate::platform::system_title_bar())
        .with_transparent(!crate::platform::system_title_bar());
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

fn close_soon(ctx: &egui::Context) {
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    crate::threads::go(|| {
        std::thread::sleep(Duration::from_millis(400));
        std::process::exit(0);
    });
}

/// "4.2 MB/s" (or "—" for nothing measured).
fn speed(bps: f64) -> String {
    if bps <= 0.0 {
        "\u{2014}".into()
    } else {
        crate::model::format_speed(bps)
    }
}

impl eframe::App for StatsApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        if self.read_at.elapsed() >= Duration::from_secs(2) {
            self.read_at = Instant::now();
            self.s = crate::model::stats();
        }
        if self.reset_armed.is_some_and(|t| t.elapsed() > Duration::from_secs(5)) {
            self.reset_armed = None;
        }
        ctx.request_repaint_after(Duration::from_millis(500));
        if !self.placed {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            if crate::model::center_window(ctx, egui::vec2(SW, SH)) {
                self.placed = true;
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            close_soon(ctx);
        }
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.paint(ui));
    }
}

impl StatsApp {
    fn paint(&mut self, ui: &mut egui::Ui) {
        let t = pl();
        let ctx = ui.ctx().clone();
        let full = ui.max_rect();
        let p = ui.painter().clone();
        let (shape, round) = crate::platform::window_shape(full, 14.0);
        p.rect(shape, round, t.modal_bg, egui::Stroke::new(1.0_f32, t.card_bd), egui::StrokeKind::Inside);
        let o = full.min;
        let x0 = o.x + 22.0;
        let w = full.width() - 44.0;
        let s = self.s.clone();
        let tr = |x: &str| crate::i18n::t(x).to_string();

        // ---- title bar ----
        let bar = egui::Rect::from_min_size(o, egui::vec2(full.width(), 44.0));
        if ui.interact(bar.with_max_x(bar.max.x - 50.0), egui::Id::new("stats-drag"), egui::Sense::click_and_drag()).drag_started() {
            crate::platform::start_drag(&ctx);
        }
        p.stext(egui::pos2(x0 - 4.0, o.y + 22.0), egui::Align2::LEFT_CENTER, tr("Statistics"), semi(14.0), t.txt);
        if crate::dm::title_buttons(ui, full.max.x - 6.0, o.y + 22.0, &[crate::dm::WinBtn::Close], "stats") == Some(crate::dm::WinBtn::Close) {
            close_soon(&ctx);
        }
        p.hline(full.x_range(), bar.max.y, egui::Stroke::new(1.0_f32, t.card_bd));
        let mut y = bar.max.y + 10.0;
        let since = if crate::model::stats_on() && s.since.is_empty() {
            tr("Counted since an earlier version (speed and sites from now on)")
        } else if crate::model::stats_on() {
            format!("{} {}", tr("Counted since"), s.since)
        } else {
            tr("Not counting: \u{201c}Keep a record\u{201d} is off")
        };
        p.stext(egui::pos2(x0, y + 8.0), egui::Align2::LEFT_CENTER, since, reg(11.5), t.dim);
        y += 24.0;

        // ---- two rows of tiles ----
        let done = s.files;
        let tried = done + s.failed;
        let rate = if tried > 0 { format!("{:.0}%", done as f64 * 100.0 / tried as f64) } else { "\u{2014}".into() };
        let avg = if s.secs > 0.0 { s.timed_bytes as f64 / s.secs } else { 0.0 };
        let rows: [[(String, String); 4]; 2] = [
            [
                (format_bytes(s.day_bytes), tr("Today")),
                (format_bytes(s.month_bytes), tr("This month")),
                (format_bytes(s.total_bytes), tr("All time")),
                (done.to_string(), tr("Files")),
            ],
            [
                (speed(avg), tr("Average speed")),
                (speed(s.best_bps), tr("Fastest download")),
                (s.failed.to_string(), tr("Failed")),
                (rate, tr("Succeeded")),
            ],
        ];
        let gap = 10.0;
        let tw = (w - gap * 3.0) / 4.0;
        for row in rows.iter() {
            for (i, (value, label)) in row.iter().enumerate() {
                let r = egui::Rect::from_min_size(egui::pos2(x0 + i as f32 * (tw + gap), y), egui::vec2(tw, 62.0));
                p.rect(r, 10.0, t.surface_lt, egui::Stroke::new(1.0_f32, t.card_bd), egui::StrokeKind::Inside);
                p.stext(egui::pos2(r.min.x + 12.0, r.min.y + 23.0), egui::Align2::LEFT_CENTER, value.clone(), semi(16.0), t.txt);
                p.stext(egui::pos2(r.min.x + 12.0, r.min.y + 45.0), egui::Align2::LEFT_CENTER, label.clone(), reg(11.0), t.dim);
            }
            y += 62.0 + gap;
        }

        // ---- the last 30 days ----
        y += 6.0;
        p.stext(egui::pos2(x0, y), egui::Align2::LEFT_TOP, tr("The last 30 days"), semi(12.5), t.txt);
        y += 22.0;
        let chart = egui::Rect::from_min_size(egui::pos2(x0, y), egui::vec2(w, 96.0));
        p.rect(chart, 10.0, t.surface_lt, egui::Stroke::new(1.0_f32, t.card_bd), egui::StrokeKind::Inside);
        let today = chrono::Local::now();
        let days: Vec<(String, u64)> = (0..30)
            .rev()
            .map(|n| {
                let d = (today - chrono::Duration::days(n)).format("%Y-%m-%d").to_string();
                let b = s.days.get(&d).copied().unwrap_or(0);
                (d, b)
            })
            .collect();
        let top = days.iter().map(|d| d.1).max().unwrap_or(0).max(1);
        let inner = chart.shrink2(egui::vec2(12.0, 12.0));
        let bw = inner.width() / 30.0;
        let mut hover: Option<(String, u64)> = None;
        for (i, (d, b)) in days.iter().enumerate() {
            let col = egui::Rect::from_min_max(egui::pos2(inner.min.x + i as f32 * bw, inner.min.y), egui::pos2(inner.min.x + (i + 1) as f32 * bw, inner.max.y));
            let h = if *b == 0 { 2.0 } else { (inner.height() * *b as f32 / top as f32).max(3.0) };
            let bar = egui::Rect::from_min_max(egui::pos2(col.min.x + 2.0, col.max.y - h), egui::pos2(col.max.x - 2.0, col.max.y));
            let on = ui.rect_contains_pointer(col);
            let c = if *b == 0 { t.card_bd } else if on { t.primary } else { t.primary.gamma_multiply(0.7) };
            p.rect_filled(bar, 2.0, c);
            if on {
                hover = Some((d.clone(), *b));
            }
        }
        let tip = match hover {
            Some((d, b)) => format!("{d}: {}", format_bytes(b)),
            None => format!("{} {}", tr("Most in a day:"), if top > 1 { format_bytes(top) } else { "\u{2014}".into() }),
        };
        p.stext(egui::pos2(chart.max.x, chart.min.y - 14.0), egui::Align2::RIGHT_CENTER, tip, reg(11.0), t.dim);
        y = chart.max.y + 16.0;

        // ---- the sites ----
        p.stext(egui::pos2(x0, y), egui::Align2::LEFT_TOP, tr("Sites downloaded from most"), semi(12.5), t.txt);
        y += 22.0;
        let mut sites: Vec<(&String, &crate::model::SiteStat)> = s.sites.iter().collect();
        sites.sort_by(|a, b| b.1.bytes.cmp(&a.1.bytes).then(b.1.files.cmp(&a.1.files)));
        let most = sites.first().map(|x| x.1.bytes).unwrap_or(0).max(1);
        let list = egui::Rect::from_min_max(egui::pos2(x0, y), egui::pos2(x0 + w, full.max.y - 60.0));
        p.rect(list, 10.0, t.surface_lt, egui::Stroke::new(1.0_f32, t.card_bd), egui::StrokeKind::Inside);
        if sites.is_empty() {
            p.stext(list.center(), egui::Align2::CENTER_CENTER, tr("Sites show here once downloads finish."), reg(11.5), t.dim);
        }
        let row_h = 26.0;
        let fit = ((list.height() - 12.0) / row_h).floor().max(0.0) as usize;
        for (i, (host, st)) in sites.iter().take(fit).enumerate() {
            let ry = list.min.y + 6.0 + i as f32 * row_h;
            let r = egui::Rect::from_min_size(egui::pos2(list.min.x + 12.0, ry), egui::vec2(list.width() - 24.0, row_h));
            let frac = st.bytes as f32 / most as f32;
            let track = egui::Rect::from_min_size(egui::pos2(r.min.x, r.max.y - 5.0), egui::vec2(r.width() * 0.42, 3.0));
            p.rect_filled(track, 1.5, t.card_bd);
            p.rect_filled(egui::Rect::from_min_size(track.min, egui::vec2(track.width() * frac, 3.0)), 1.5, t.primary);
            p.stext(egui::pos2(r.min.x, r.min.y + 9.0), egui::Align2::LEFT_CENTER, host.to_string(), reg(12.0), t.txt);
            let fails = if st.failed > 0 { format!(" \u{b7} {} {}", st.failed, tr("failed")) } else { String::new() };
            let right = format!("{} \u{b7} {} {}{fails}", format_bytes(st.bytes), st.files, tr("files"));
            p.stext(egui::pos2(r.max.x, r.min.y + 9.0), egui::Align2::RIGHT_CENTER, right, reg(11.5), t.dim);
        }

        // ---- bottom: keep a record, reset ----
        let by = full.max.y - 32.0;
        let mut on = crate::model::stats_on();
        let cb = egui::Rect::from_min_size(egui::pos2(x0, by - 8.0), egui::vec2(16.0, 16.0));
        let label = tr("Keep a record");
        let lw = crate::shaped::width(&p, &label, &reg(12.0));
        let hit = ui.interact(cb.with_max_x(cb.max.x + 8.0 + lw), egui::Id::new("stats-keep"), egui::Sense::click());
        if on {
            p.rect_filled(cb, 4.0, t.primary);
            crate::dm::dm_icon(&p, cb.shrink(3.0), crate::dm::DmIcon::Check, egui::Color32::WHITE, 2.0);
        } else {
            p.rect_stroke(cb, 4.0, egui::Stroke::new(1.0_f32, t.dim), egui::StrokeKind::Inside);
        }
        p.stext(egui::pos2(cb.max.x + 8.0, cb.center().y), egui::Align2::LEFT_CENTER, label, reg(12.0), t.txt);
        if hit.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            on = !on;
            crate::model::ui_pref_set_bool("stats_off", !on);
        }
        let armed = self.reset_armed.is_some();
        let rl = if armed { tr("Click again to reset") } else { tr("Reset statistics\u{2026}") };
        let rw = crate::shaped::width(&p, &rl, &semi(12.0)) + 28.0;
        let rr = egui::Rect::from_min_size(egui::pos2(x0 + w - rw, by - 15.0), egui::vec2(rw, 30.0));
        let resp = ui.interact(rr, egui::Id::new("stats-reset"), egui::Sense::click());
        let red = egui::Color32::from_rgb(220, 70, 70);
        if armed || resp.hovered() {
            p.rect_filled(rr, 8.0, if armed { red } else { t.surface_lt });
        }
        p.rect_stroke(rr, 8.0, egui::Stroke::new(1.0_f32, if armed { red } else { t.card_bd }), egui::StrokeKind::Inside);
        p.stext(rr.center(), egui::Align2::CENTER_CENTER, rl, semi(12.0), if armed { egui::Color32::WHITE } else { t.txt });
        if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
            if armed {
                crate::model::reset_stats();
                self.s = crate::model::stats();
                self.reset_armed = None;
            } else {
                self.reset_armed = Some(Instant::now());
            }
        }
    }
}
