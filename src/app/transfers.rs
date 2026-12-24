//! Progress bars for files sent to, or coming from, a paired device: a
//! small stack at the window's bottom right (PC), cards on Home (phone).

use super::*;
use egui::{pos2, vec2, Align2, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind};

pub(crate) const TRANSFER_H: f32 = 72.0;

/// Its height: a failed one has room for the whole reason.
pub(crate) fn transfer_h(t: &crate::sendto::Transfer) -> f32 {
    if t.ended.as_ref().is_some_and(|(_, e)| !e.is_empty()) { TRANSFER_H + 34.0 } else { TRANSFER_H }
}

/// One transfer: its name, "Sending to X", a bar, and how far it is.
pub(crate) fn paint_transfer(ui: &mut egui::Ui, r: Rect, t: &crate::sendto::Transfer) {
    let p = ui.painter().with_clip_rect(r.intersect(ui.clip_rect()));
    p.rect(r, CornerRadius::same(12), pl().surface, Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
    let (x0, x1) = (r.left() + 14.0, r.right() - 14.0);
    let failed = t.ended.as_ref().is_some_and(|(_, e)| !e.is_empty());
    let frac = if t.ended.is_some() && !failed { 1.0 } else if t.total > 0 { (t.done as f64 / t.total as f64).clamp(0.0, 1.0) as f32 } else { 0.0 };
    let pct = p.text(pos2(x1, r.top() + 18.0), Align2::RIGHT_CENTER, if t.total == 0 { String::new() } else { format!("{:.0}%", frac * 100.0) }, FontId::proportional(13.0), pl().txt);
    fit_text(ui, &p, pos2(x0, r.top() + 18.0), &t.name, 13.5, pl().txt, pct.left() - 10.0 - x0);
    let who = match (&t.ended, t.sending) {
        (None, true) if t.total == 0 => format!("Connecting to {}\u{2026}", t.peer),
        (None, true) => format!("Sending to {}", t.peer),
        (None, false) => format!("Receiving from {}", t.peer),
        (Some((_, e)), true) if e.is_empty() => format!("Sent to {}", t.peer),
        (Some((_, e)), false) if e.is_empty() => format!("Received from {}", t.peer),
        (Some((_, e)), _) => format!("Failed: {e}"),
    };
    if failed {
        crate::fonts::ensure_text(ui.ctx(), &who);
        let mut job = egui::text::LayoutJob::simple(who, FontId::proportional(12.5), pl().txt, x1 - x0);
        job.wrap.max_rows = 3;
        let g = p.layout_job(job);
        p.galley(pos2(x0, r.top() + 32.0), g, pl().txt);
        p.rect_filled(Rect::from_min_size(pos2(x0, r.bottom() - 12.0), vec2(x1 - x0, 4.0)), 2.0, egui::Color32::from_rgb(0xEF, 0x44, 0x44));
        return;
    }
    let secs = t.started.elapsed().as_secs_f64();
    let right = if t.total == 0 {
        String::new()
    } else if t.ended.is_none() && secs > 0.5 {
        format!("{} of {}  \u{b7}  {}/s", crate::model::format_bytes(t.done), crate::model::format_bytes(t.total), crate::model::format_bytes((t.done as f64 / secs) as u64))
    } else {
        crate::model::format_bytes(t.total)
    };
    let rr = p.text(pos2(x1, r.top() + 38.0), Align2::RIGHT_CENTER, right, FontId::proportional(11.5), pl().dim);
    fit_text(ui, &p, pos2(x0, r.top() + 38.0), &who, 11.5, pl().dim, rr.left() - 10.0 - x0);
    let bar = Rect::from_min_size(pos2(x0, r.bottom() - 16.0), vec2(x1 - x0, 6.0));
    p.rect_filled(bar, 3.0, pl().card_bd);
    let col = if t.ended.is_some() { egui::Color32::from_rgb(0x22, 0xC5, 0x5E) } else { pl().primary };
    if frac > 0.0 {
        p.rect_filled(Rect::from_min_size(bar.min, vec2((bar.width() * frac).max(6.0), 6.0)), 3.0, col);
    }
}

/// One line at `at` (left, middle), cut with "…" to `w`; any script.
fn fit_text(ui: &egui::Ui, p: &egui::Painter, at: egui::Pos2, text: &str, size: f32, col: egui::Color32, w: f32) {
    crate::fonts::ensure_text(ui.ctx(), text);
    let font = FontId::proportional(size);
    let width = |s: &str| p.layout_no_wrap(s.to_string(), font.clone(), col).size().x;
    let mut s = text.to_string();
    if width(&s) > w {
        let chars: Vec<char> = text.chars().collect();
        let (mut lo, mut hi) = (0, chars.len());
        while lo < hi {
            let mid = (lo + hi).div_ceil(2);
            if width(&format!("{}\u{2026}", chars[..mid].iter().collect::<String>())) <= w {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        s = format!("{}\u{2026}", chars[..lo].iter().collect::<String>());
    }
    p.stext(at, Align2::LEFT_CENTER, s, font, col);
}

impl CraftApp {
    /// The PC's stack, over whichever layout is up.
    pub(crate) fn transfers_overlay(&mut self, ctx: &egui::Context) {
        let v = crate::sendto::transfers();
        if v.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(150));
        egui::Area::new(egui::Id::new("device_transfers"))
            .order(egui::Order::Foreground)
            .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -40.0))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                for t in v.iter().rev().take(4) {
                    let (r, _) = ui.allocate_exact_size(vec2(340.0, transfer_h(t)), Sense::hover());
                    paint_transfer(ui, r, t);
                }
            });
    }
}
