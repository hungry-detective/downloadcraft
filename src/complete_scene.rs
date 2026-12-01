//! The looping pictures behind the "Download complete" window: the whole
//! window is the scene, and the title bar, file name and Open button sit on
//! it (see `complete.rs`). Drawn with egui shapes in the window's own units
//! (460 x 236), so they are sharp at any display scale.
//!
//! Three scenes, chosen in Settings (`complete_look` in ui.json):
//! - "night":  under the stars the file floats down on a parachute into an
//!             open folder on the hill, which glows and shows a tick;
//! - "boat":   at sunset the file sails as a paper boat over moving waves to
//!             a lighthouse that flashes a green tick;
//! - "rocket": a rocket lands on a small planet and plants a green flag while
//!             stars stream past.
//! Each loops (5.5-6 s); `t` is the time in seconds.

use egui::{pos2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke};

/// The window's looks: the classic card, then the three pictures.
pub const LOOKS: [(&str, &str); 4] = [("classic", "Classic"), ("night", "Night delivery"), ("boat", "Paper boat"), ("rocket", "Rocket landing")];

/// The look picked in Settings → Download complete window (the classic card
/// unless another was chosen).
pub fn current() -> String {
    let s = crate::model::ui_pref_str("complete_look", "classic");
    if LOOKS.iter().any(|(k, _)| *k == s) { s } else { "classic".into() }
}

fn rgb(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}
fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}
/// A steady pseudo-random number in 0..1 for star `i`.
fn rnd(i: u32) -> f32 {
    let mut x = i.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
    x = ((x >> ((x >> 28) + 4)) ^ x).wrapping_mul(277_803_737);
    ((x >> 22) ^ x) as f32 / u32::MAX as f32
}

/// The scene's frame: window units (0..460, 0..236) mapped onto `r`.
struct Frame<'a> {
    p: &'a Painter,
    o: Pos2,
    k: f32,
}
impl Frame<'_> {
    fn at(&self, x: f32, y: f32) -> Pos2 {
        pos2(self.o.x + x * self.k, self.o.y + y * self.k)
    }
    /// Top-to-bottom colour stops over the whole frame.
    fn sky(&self, stops: &[(f32, Color32)]) {
        let mut m = Mesh::default();
        for w in stops.windows(2) {
            let (y0, c0) = w[0];
            let (y1, c1) = w[1];
            let i = m.vertices.len() as u32;
            m.colored_vertex(self.at(0.0, y0 * 236.0), c0);
            m.colored_vertex(self.at(460.0, y0 * 236.0), c0);
            m.colored_vertex(self.at(460.0, y1 * 236.0), c1);
            m.colored_vertex(self.at(0.0, y1 * 236.0), c1);
            m.add_triangle(i, i + 1, i + 2);
            m.add_triangle(i, i + 2, i + 3);
        }
        self.p.add(Shape::mesh(m));
    }
    /// The area under a curve `top(x)` down to the frame's bottom.
    fn ground(&self, top: impl Fn(f32) -> f32, step: f32, col: Color32) {
        let mut m = Mesh::default();
        let mut x = 0.0;
        while x < 460.0 {
            let x1 = (x + step).min(460.0);
            let i = m.vertices.len() as u32;
            m.colored_vertex(self.at(x, top(x)), col);
            m.colored_vertex(self.at(x1, top(x1)), col);
            m.colored_vertex(self.at(x1, 236.0), col);
            m.colored_vertex(self.at(x, 236.0), col);
            m.add_triangle(i, i + 1, i + 2);
            m.add_triangle(i, i + 2, i + 3);
            x = x1;
        }
        self.p.add(Shape::mesh(m));
    }
    fn circle(&self, x: f32, y: f32, r: f32, col: Color32) {
        self.p.circle_filled(self.at(x, y), r * self.k, col);
    }
    fn rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, col: Color32) {
        self.p.rect_filled(Rect::from_min_max(self.at(x0, y0), self.at(x1, y1)), 0.0, col);
    }
    /// A convex shape from points (in window units).
    fn poly(&self, pts: &[(f32, f32)], col: Color32) {
        self.p.add(Shape::convex_polygon(pts.iter().map(|&(x, y)| self.at(x, y)).collect(), col, Stroke::NONE));
    }
    /// The same, turned by `ang` about (cx, cy) and moved there.
    fn poly_at(&self, cx: f32, cy: f32, ang: f32, pts: &[(f32, f32)], col: Color32) {
        let (s, c) = ang.sin_cos();
        let moved: Vec<(f32, f32)> = pts.iter().map(|&(x, y)| (cx + x * c - y * s, cy + x * s + y * c)).collect();
        self.poly(&moved, col);
    }
    fn line(&self, a: (f32, f32), b: (f32, f32), w: f32, col: Color32) {
        self.p.line_segment([self.at(a.0, a.1), self.at(b.0, b.1)], Stroke::new(w * self.k, col));
    }
    /// A white tick of size `s` centred on (x, y).
    fn tick(&self, x: f32, y: f32, s: f32, col: Color32) {
        let pts = vec![self.at(x - s * 0.45, y), self.at(x - s * 0.1, y + s * 0.35), self.at(x + s * 0.5, y - s * 0.35)];
        self.p.add(Shape::line(pts, Stroke::new(s * 0.22 * self.k, col)));
    }
    /// The upper half of a disc (a parachute's canopy), from angle a0 to a1.
    fn fan(&self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, col: Color32) {
        let mut pts = vec![(cx, cy)];
        for i in 0..=16 {
            let a = a0 + (a1 - a0) * i as f32 / 16.0;
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
        self.poly(&pts, col);
    }
    /// The app's file mark: a page with a blue play triangle.
    fn file(&self, x: f32, y: f32, s: f32) {
        self.poly(&[(x - s * 0.4, y - s * 0.5), (x + s * 0.15, y - s * 0.5), (x + s * 0.4, y - s * 0.25), (x + s * 0.4, y + s * 0.5), (x - s * 0.4, y + s * 0.5)], rgb(238, 241, 246));
        self.poly(&[(x - s * 0.12, y - s * 0.12), (x + s * 0.2, y + s * 0.08), (x - s * 0.12, y + s * 0.28)], rgb(59, 130, 246));
    }
}

/// Paint `scene` into `r` (the whole window) at time `t` (seconds).
pub fn paint(p: &Painter, r: Rect, scene: &str, t: f32) {
    let f = Frame { p, o: r.min, k: r.width() / 460.0 };
    match scene {
        "boat" => boat(&f, t),
        "rocket" => rocket(&f, t),
        _ => night(&f, t),
    }
    // Darker at the top (the title bar) and the bottom (the file name and the
    // button), so the text reads on any part of the picture.
    f.sky(&[(0.0, rgba(0, 0, 0, 0.30)), (0.22, rgba(0, 0, 0, 0.0)), (0.5, rgba(0, 0, 0, 0.0)), (1.0, rgba(0, 0, 0, 0.62))]);
}

fn night(f: &Frame, t: f32) {
    f.sky(&[(0.0, rgb(7, 11, 30)), (0.6, rgb(27, 35, 80)), (1.0, rgb(42, 37, 96))]);
    for i in 0..55u32 {
        let (x, y, s, ph) = (rnd(i) * 460.0, rnd(i + 100) * 177.0, 0.25 + rnd(i + 200) * 0.9, rnd(i + 300) * 6.0);
        let a = 0.3 + 0.7 * (t * 1.4 + ph).sin().abs();
        f.rect(x, y, x + s, y + s, rgba(255, 255, 255, a));
    }
    // The moon, a crescent.
    f.circle(400.0, 55.0, 17.0, rgb(239, 233, 207));
    f.circle(408.0, 51.0, 15.5, rgb(13, 19, 48));
    f.ground(|x| 159.0 - (x / 55.0).sin() * 11.0, 10.0, rgb(22, 28, 61));
    f.ground(|x| 180.0 - (x / 40.0).cos() * 6.0, 10.0, rgb(16, 21, 47));
    let (fx, fy) = (345.0, 150.0);
    let k = (t % 5.5) / 5.5;
    let fall = (k / 0.62).min(1.0);
    let e = 1.0 - (1.0 - fall).powi(2);
    let (px, py) = (fx + (t * 1.6).sin() * 18.0 * (1.0 - e), -30.0 + 150.0 * e);
    // The folder's back and tab.
    let back = rgb(217, 152, 46);
    f.poly(&[(fx - 40.0, fy - 20.0), (fx - 15.0, fy - 20.0), (fx - 9.0, fy - 14.0), (fx - 40.0, fy - 14.0)], back);
    f.rect(fx - 40.0, fy - 14.0, fx + 40.0, fy + 12.0, back);
    if k < 0.66 {
        // Parachute strings, canopy, and the file hanging under it.
        let s = rgba(255, 255, 255, 0.6);
        f.line((px - 22.5, py - 33.0), (px - 6.0, py - 8.0), 1.2, s);
        f.line((px + 22.5, py - 33.0), (px + 6.0, py - 8.0), 1.2, s);
        f.fan(px, py - 33.0, 22.5, std::f32::consts::PI, std::f32::consts::TAU, rgb(59, 130, 246));
        f.fan(px, py - 33.0, 22.5, std::f32::consts::PI, std::f32::consts::PI * 1.33, rgb(96, 165, 250));
        f.file(px, py, 20.0);
    }
    // The folder's front, over the landed file.
    f.poly(&[(fx - 43.0, fy - 7.0), (fx + 43.0, fy - 7.0), (fx + 38.0, fy + 13.0), (fx - 38.0, fy + 13.0)], rgb(242, 191, 85));
    if k > 0.64 {
        let a = ((k - 0.64) / 0.08).min(1.0) * if k > 0.92 { ((1.0 - k) / 0.08).max(0.0) } else { 1.0 };
        f.circle(fx, fy - 24.0, 28.0 * a, rgba(34, 197, 94, 0.25 * a));
        f.circle(fx, fy - 24.0, 12.0, rgba(22, 163, 74, a));
        f.tick(fx, fy - 24.0, 13.0, rgba(255, 255, 255, a));
    }
}

fn boat(f: &Frame, t: f32) {
    f.sky(&[(0.0, rgb(45, 33, 80)), (0.5, rgb(184, 96, 90)), (0.75, rgb(238, 157, 100)), (1.0, rgb(243, 182, 117))]);
    f.circle(125.0, 125.0, 26.0, rgba(255, 214, 140, 0.95));
    let lx = 410.0;
    let k = (t % 6.0) / 6.0;
    // The lighthouse.
    let dark = rgb(38, 42, 56);
    f.rect(lx - 7.0, 48.0, lx + 7.0, 138.0, dark);
    for i in 0..4 {
        let y = 56.0 + i as f32 * 19.0;
        f.rect(lx - 7.0, y, lx + 7.0, y + 6.0, rgb(238, 241, 246));
    }
    f.rect(lx - 11.0, 42.0, lx + 11.0, 49.0, dark);
    if k > 0.7 {
        let a = ((k - 0.7) / 0.3 * std::f32::consts::PI).sin();
        f.poly(&[(lx, 38.0), (lx - 150.0, 13.0), (lx - 150.0, 70.0)], rgba(74, 222, 128, 0.55 * a));
        f.circle(lx, 33.0, 7.5, rgb(22, 163, 74));
        f.tick(lx, 33.0, 7.5, Color32::WHITE);
    } else {
        f.circle(lx, 33.0, 5.5, rgb(245, 215, 110));
    }
    // Waves, three layers moving at their own pace, the boat on the first.
    let waves = [(145.0, 5.0, 1.0, rgb(61, 79, 134)), (166.0, 4.0, 1.6, rgb(45, 63, 116)), (187.0, 3.0, 2.2, rgb(32, 48, 94))];
    let mut boat_drawn = false;
    for (n, (yb, amp, sp, col)) in waves.iter().copied().enumerate() {
        f.ground(|x| yb + (x / 27.5 + t * sp).sin() * amp, 5.0, col);
        if n == 0 && !boat_drawn {
            boat_drawn = true;
            let bx = 40.0 + (k / 0.7).min(1.0) * (lx - 100.0 - 40.0);
            let by = 152.0 + (bx / 27.5 + t * 1.6).sin() * 4.0;
            let tilt = (bx / 27.5 + t * 1.6).cos() * 0.12;
            f.poly_at(bx, by, tilt, &[(-28.0, -2.0), (28.0, -2.0), (20.0, 9.0), (-20.0, 9.0)], rgb(244, 245, 248));
            f.poly_at(bx, by, tilt, &[(0.0, -35.0), (0.0, -2.0), (-18.0, -2.0)], rgb(244, 245, 248));
            f.poly_at(bx, by, tilt, &[(0.0, -35.0), (16.0, -2.0), (0.0, -2.0)], rgb(221, 225, 234));
            f.poly_at(bx, by, tilt, &[(-9.0, -19.0), (-2.5, -14.0), (-9.0, -9.0)], rgb(59, 130, 246));
        }
    }
}

fn rocket(f: &Frame, t: f32) {
    f.sky(&[(0.0, rgb(5, 8, 22)), (1.0, rgb(9, 12, 32))]);
    for i in 0..55u32 {
        let s = 0.2 + rnd(i + 200) * 0.9;
        let x = (rnd(i) * 460.0 - t * 35.0 * s).rem_euclid(460.0);
        let y = rnd(i + 100) * 177.0;
        f.rect(x, y, x + s * 2.6, y + s * 0.8, rgba(255, 255, 255, 0.3 + s / 2.4));
    }
    // The planet: lit from the top left (a fan from a light centre).
    let (cx, cy, r) = (280.0, 380.0, 215.0);
    let mut m = Mesh::default();
    m.colored_vertex(f.at(cx - 40.0, cy - 190.0), rgb(90, 119, 230));
    for i in 0..=72 {
        let a = i as f32 / 72.0 * std::f32::consts::TAU;
        m.colored_vertex(f.at(cx + r * a.cos(), cy + r * a.sin()), rgb(26, 36, 99));
    }
    for i in 1..=72u32 {
        m.add_triangle(0, i, i + 1);
    }
    f.p.add(Shape::mesh(m));
    f.circle(cx - 70.0, cy - 190.0, 15.0, rgba(255, 255, 255, 0.07));
    f.circle(cx + 60.0, cy - 200.0, 9.0, rgba(255, 255, 255, 0.07));
    let k = (t % 6.0) / 6.0;
    let land = (k / 0.5).min(1.0);
    let e = 1.0 - (1.0 - land).powi(3);
    let (tx, ty) = (cx - 30.0, cy - r - 17.0);
    let (rx, ry) = (60.0 + (tx - 60.0) * e, 30.0 + (ty - 30.0) * e);
    let ang = (1.0 - e) * 0.9;
    if land < 1.0 {
        let fl = 6.0 + (t * 30.0).sin().abs() * 6.0;
        f.poly_at(rx, ry, ang, &[(-5.0, 14.0), (0.0, 14.0 + fl), (5.0, 14.0)], rgb(245, 158, 11));
    }
    f.poly_at(rx, ry, ang, &[(0.0, -19.0), (6.0, -12.0), (8.0, -2.0), (7.5, 14.0), (-7.5, 14.0), (-8.0, -2.0), (-6.0, -12.0)], rgb(238, 241, 246));
    f.poly_at(rx, ry, ang, &[(-7.5, 5.0), (-14.0, 15.0), (-7.5, 14.0)], rgb(51, 65, 85));
    f.poly_at(rx, ry, ang, &[(7.5, 5.0), (7.5, 14.0), (14.0, 15.0)], rgb(51, 65, 85));
    let (s, c) = ang.sin_cos();
    f.circle(rx + 4.0 * s, ry - 4.0 * c, 3.5, rgb(59, 130, 246));
    if k > 0.55 {
        let a = ((k - 0.55) / 0.12).min(1.0);
        let (fx, base) = (cx + 15.0, cy - r + 1.5);
        f.line((fx, base), (fx, base - 43.0 * a), 2.0, rgb(203, 213, 225));
        if a > 0.6 {
            let w = (a - 0.6) / 0.4;
            f.poly(&[(fx, base - 43.0), (fx + 36.0 * w + (t * 6.0).sin() * 1.5, base - 36.5), (fx, base - 30.0)], rgb(22, 163, 74));
            if w > 0.8 {
                f.tick(fx + 13.0, base - 36.5, 7.5, Color32::WHITE);
            }
        }
    }
}
