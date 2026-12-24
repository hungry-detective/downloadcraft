//! Selecting rows of the main list with a drag of the mouse, as in Explorer:
//! the rows the rectangle touches are selected; with Ctrl they are added.
//! A finished file is still dragged out of the list by its name (or from
//! anywhere on the row once it is selected).

use super::*;

pub(crate) struct Marquee {
    origin: egui::Pos2,
    /// Selected before, and kept (Ctrl).
    base: std::collections::HashSet<u64>,
    /// The press began where a selection may start.
    may: bool,
    active: bool,
}

/// The rows of `rows` that `rect` touches.
fn touched(rect: egui::Rect, rows: impl IntoIterator<Item = (u64, egui::Rect)>) -> std::collections::HashSet<u64> {
    rows.into_iter().filter(|(_, r)| r.width() > 0.0 && r.height() > 0.0 && r.intersects(rect)).map(|(id, _)| id).collect()
}

/// A list scrolls by a drag only under a finger: the mouse selects with it.
pub(crate) fn scroll_by(ui: &egui::Ui) -> egui::scroll_area::ScrollSource {
    egui::scroll_area::ScrollSource { drag: ui.input(|i| i.any_touches()), ..egui::scroll_area::ScrollSource::ALL }
}

impl CraftApp {
    /// One frame of the drag; true while it owns the mouse.
    pub(super) fn marquee_step(&mut self, ctx: &egui::Context) -> bool {
        let Some(view) = self.list_view else {
            self.marquee = None;
            return false;
        };
        let (Some(origin), Some(pos)) = (self.man.press_origin(), self.man.pos()) else {
            // The button is up (or the pointer left the window): the release
            // of a drag is no click on what is under it.
            let was = !self.man.down_left() && self.marquee.take().is_some_and(|m| m.active);
            if was {
                self.man.consume();
            }
            return was;
        };
        if self.marquee.as_ref().is_none_or(|m| m.origin != origin) {
            let add = ctx.input(|i| i.modifiers.command);
            self.marquee = Some(Marquee {
                origin,
                base: if add { self.selected_ids().into_iter().collect() } else { Default::default() },
                may: self.marquee_may_start(ctx, view, origin),
                active: false,
            });
        }
        let Some(m) = self.marquee.as_mut() else { return false };
        if !m.may {
            return false;
        }
        m.active |= origin.distance(pos) > 8.0;
        if !m.active {
            return false;
        }
        let rect = egui::Rect::from_two_pos(origin, view.clamp(pos));
        let rows = touched(rect, self.hits.iter().filter_map(|(k, r)| if let HitKind::Row(id) = k { Some((*id, *r)) } else { None }));
        for d in &mut self.downloads {
            d.selected = m.base.contains(&d.id) || rows.contains(&d.id);
        }
        let p = ctx.layer_painter(egui::LayerId::new(egui::Order::Foreground, egui::Id::new("list_marquee"))).with_clip_rect(view);
        p.rect(rect, 2.0, pl().primary.gamma_multiply(0.14), egui::Stroke::new(1.0_f32, pl().primary), egui::StrokeKind::Inside);
        ctx.request_repaint();
        true
    }

    fn marquee_may_start(&self, ctx: &egui::Context, view: egui::Rect, at: egui::Pos2) -> bool {
        let busy = (self.show_add && !add_in_window())
            || self.show_queues
            || self.show_about
            || self.show_grabber
            || self.details_id.is_some()
            || self.drop_menu.is_some()
            || self.ctx_menu.is_some()
            || self.hdr_menu.is_some()
            || self.resize_cap.is_some()
            || ctx.input(|i| i.any_touches());
        // Not on the scroll bars.
        let inside = egui::Rect::from_min_max(view.min, view.max - egui::vec2(12.0, 0.0));
        if busy || !inside.contains(at) {
            return false;
        }
        match self.hits.iter().rev().find(|(_, r)| r.contains(at)) {
            None => true,
            Some((HitKind::Row(id), _)) => !self.drags_out(*id, at),
            // A button on a card.
            Some(_) => false,
        }
    }

    /// A drag from `at` on this row takes its finished file along.
    fn drags_out(&self, id: u64, at: egui::Pos2) -> bool {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return false };
        let by_name = self.name_cells.is_empty() || self.name_cells.iter().any(|(i, r)| *i == id && r.contains(at));
        matches!(d.status, Status::Completed) && (d.selected || by_name) && d.dest_path().is_file()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_drag_touches_the_rows_it_crosses() {
        let row = |y: f32, h: f32| egui::Rect::from_min_size(egui::pos2(10.0, y), egui::vec2(200.0, h));
        // The last one is scrolled out of sight.
        let rows = [(1, row(10.0, 30.0)), (2, row(40.0, 30.0)), (3, row(70.0, 30.0)), (4, row(45.0, 0.0))];
        let hit = |a: (f32, f32), b: (f32, f32)| {
            let mut v: Vec<u64> = touched(egui::Rect::from_two_pos(a.into(), b.into()), rows).into_iter().collect();
            v.sort_unstable();
            v
        };
        assert_eq!(hit((100.0, 105.0), (40.0, 5.0)), [1, 2, 3]);
        assert_eq!(hit((40.0, 45.0), (100.0, 60.0)), [2]);
        assert!(hit((240.0, 5.0), (280.0, 100.0)).is_empty());
    }
}
