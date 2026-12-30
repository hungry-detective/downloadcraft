//! No drawing for mouse movements that change nothing (issue #77).
//!
//! egui draws the whole window again for every movement of the mouse over
//! it, up to sixty times a second: 14-20% of a processor core on a good PC,
//! most of a weak one. But the main window looks different only when the
//! mouse goes into or out of something. While it is drawn, everything it
//! compares the mouse with is noted here ([`note`]); a movement that stays
//! inside the same things is then kept back by our winit (`set_move_filter`),
//! which hands the position over before the next click or turn of the wheel.

#[cfg(any(windows, test))]
use egui::Pos2;
use egui::Rect;

/// (Kept back on Windows only so far.)
#[cfg(any(windows, test))]
/// What the window looked like to the mouse when it was last drawn.
#[derive(Default)]
pub struct Areas {
    /// Everything the mouse was compared with.
    pub areas: Vec<Rect>,
    /// egui's own controls (text boxes, scroll bars): every movement near
    /// them counts, they look at the exact place.
    pub live: Vec<Rect>,
}

#[cfg(any(windows, test))]
impl Areas {
    /// Does going from `from` to `to` change what the window shows?
    pub fn matters(&self, from: Pos2, to: Pos2) -> bool {
        self.live.iter().any(|r| r.contains(to) || r.contains(from)) || self.areas.iter().any(|r| r.contains(from) != r.contains(to))
    }
}

/// egui takes a click this near a control as one on it.
#[cfg(windows)]
const NEAR: f32 = 8.0;

#[cfg(windows)]
mod imp {
    use super::*;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicIsize, Ordering::Relaxed};

    #[derive(Default)]
    struct State {
        /// Being filled by the frame that is drawn now.
        next: Vec<Rect>,
        /// Of the last whole frame; None: every movement counts.
        shown: Option<Areas>,
        scale: f32,
        /// The last position the window was told.
        told: Option<Pos2>,
    }
    thread_local!(static STATE: RefCell<State> = RefCell::new(State::default()));
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    pub fn note(r: Rect) {
        STATE.with_borrow_mut(|s| s.next.push(r));
    }

    pub fn begin() {
        STATE.with_borrow_mut(|s| s.next.clear());
    }

    /// The main window: its frames are followed from now on.
    pub fn watch(ctx: &egui::Context, hwnd: isize) {
        if WINDOW.swap(hwnd, Relaxed) != 0 {
            return;
        }
        ctx.on_end_pass("still", std::sync::Arc::new(ended));
        winit::platform::windows::set_move_filter(needed);
    }

    fn ended(ctx: &egui::Context) {
        if ctx.viewport_id() != egui::ViewportId::ROOT {
            return;
        }
        restless(ctx);
        // Anything floating (a menu, a tip that follows the mouse, a dialog)
        // or a held button: every movement counts.
        let busy = ctx.input(|i| i.pointer.any_down()) || ctx.dragged_id().is_some();
        let shown = (!busy).then(|| {
            ctx.viewport(|v| {
                let mut a = Areas::default();
                for (layer, widgets) in v.this_pass.widgets.layers() {
                    if layer.order > egui::Order::Middle && !widgets.is_empty() {
                        return None;
                    }
                    for w in widgets {
                        let near = w.interact_rect.expand(NEAR);
                        if w.sense.senses_click() {
                            a.live.push(near);
                        } else {
                            // (A list that scrolls when dragged, a panel's
                            // edge: only going in and out shows.)
                            a.areas.push(w.interact_rect);
                            if w.sense.senses_drag() {
                                a.areas.push(near);
                            }
                        }
                    }
                }
                Some(a)
            })
        });
        let scale = ctx.pixels_per_point();
        STATE.with_borrow_mut(|s| {
            let mut next = std::mem::take(&mut s.next);
            s.scale = scale;
            s.shown = shown.flatten().map(|mut a| {
                a.areas.append(&mut next);
                a
            });
        });
    }

    /// Ten seconds in a row drawn over 20 times a second though nobody
    /// touched the window: what asked for it is written down, once, in
    /// `logs/idle.log`, to be read when somebody reports it.
    fn restless(ctx: &egui::Context) {
        use std::time::Instant;
        thread_local!(static COUNT: RefCell<Option<(Instant, u32, bool)>> = const { RefCell::new(None) });
        let touched = ctx.input(|i| !i.raw.events.is_empty());
        let report = COUNT.with_borrow_mut(|c| {
            let (since, n, done) = c.get_or_insert((Instant::now(), 0, false));
            if touched || *done {
                (*since, *n) = (Instant::now(), 0);
                return None;
            }
            *n += 1;
            if since.elapsed().as_secs() < 10 {
                return None;
            }
            let much = *n;
            (*since, *n) = (Instant::now(), 0);
            *done = much > 200;
            done.then_some(much)
        });
        let Some(n) = report else { return };
        let why: Vec<String> = ctx.repaint_causes().iter().map(|c| c.to_string()).collect();
        if let Some(d) = crate::model::config_dir().map(|d| d.join("logs")) {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("idle.log"), format!("Download Craft {}: drew {n} times in 10 s with nobody touching it.\nAsked for by: {}\n", crate::model::APP_VERSION, why.join(", ")));
        }
    }

    /// Asked by winit for every movement: must the window hear of it?
    fn needed(hwnd: isize, x: f64, y: f64, forced: bool) -> bool {
        if hwnd != WINDOW.load(Relaxed) {
            return true;
        }
        STATE.with(|s| {
            let Ok(mut s) = s.try_borrow_mut() else { return true };
            let to = Pos2::new(x as f32, y as f32) / s.scale.max(0.1);
            let yes = forced
                || match (&s.shown, s.told) {
                    (Some(a), Some(from)) => a.matters(from, to),
                    _ => true,
                };
            if yes {
                s.told = Some(to);
            }
            yes
        })
    }
}

#[cfg(windows)]
pub use imp::{begin, note, watch};

#[cfg(not(windows))]
pub fn note(_: Rect) {}
#[cfg(not(windows))]
pub fn begin() {}
#[cfg(not(windows))]
pub fn watch(_: &egui::Context, _: isize) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_movement_that_changes_something_counts() {
        let r = |x: f32, y: f32| Rect::from_min_size(Pos2::new(x, y), egui::vec2(100.0, 20.0));
        let a = Areas { areas: vec![r(0.0, 0.0), r(0.0, 20.0)], live: vec![r(300.0, 300.0)] };
        let p = Pos2::new;
        // inside one button, and over nothing at all
        assert!(!a.matters(p(5.0, 5.0), p(90.0, 15.0)));
        assert!(!a.matters(p(200.0, 100.0), p(250.0, 200.0)));
        // from one button to the next, onto one, and off it
        assert!(a.matters(p(5.0, 5.0), p(5.0, 25.0)));
        assert!(a.matters(p(200.0, 5.0), p(50.0, 5.0)));
        assert!(a.matters(p(50.0, 5.0), p(200.0, 5.0)));
        // a text box looks at the exact place
        assert!(a.matters(p(310.0, 305.0), p(311.0, 305.0)));
        assert!(a.matters(p(310.0, 305.0), p(200.0, 100.0)));
    }
}
