//! The looping pictures behind the "Download complete" window and, with the
//! same look, the "Download File Info" window. The whole window is the
//! picture; the title bar, the fields and the buttons sit on it as glass.
//! Drawn with egui shapes in the window's own units, so they are sharp at
//! any display scale. Every picture has a day version (light theme) and a
//! night version (dark theme).
//!
//! Three pictures, chosen in Settings → Complete window (`complete_look` in
//! ui.json; "classic" keeps both windows plain):
//! - "night":  the file floats down on a parachute into a folder on the hill,
//!             which glows and shows a tick (stars and the moon, or a sunny
//!             sky with drifting clouds);
//! - "boat":   the file sails as a paper boat to a lighthouse, whose beam
//!             finds the boat where it stops and flashes a green tick;
//! - "rocket": a rocket lands on a small planet and plants a green flag.
//! The falling or sailing file shows its type (video, archive, music,
//! document, app, picture). Each loops (5.5-6 s); `t` is the time in seconds.

use egui::{pos2, Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke};

/// The window's looks: the classic card, then the three pictures.
pub const LOOKS: [(&str, &str); 4] = [("classic", "Classic"), ("night", "Night delivery"), ("boat", "Paper boat"), ("rocket", "Rocket landing")];

/// The look picked in Settings → Complete window (the classic card unless
/// another was chosen).
pub fn current() -> String {
    let s = crate::model::ui_pref_str("complete_look", "classic");
    if LOOKS.iter().any(|(k, _)| *k == s) { s } else { "classic".into() }
}

/// What kind of file a name is, for its mark in the pictures and its icon.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Video,
    Archive,
    Music,
    Doc,
    App,
    Picture,
    Other,
}

pub fn kind_of(name: &str) -> Kind {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp4" | "mkv" | "webm" | "mov" | "avi" | "m4v" | "flv" | "wmv" | "ts" | "3gp" => Kind::Video,
        "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "zst" | "iso" | "cab" | "tgz" => Kind::Archive,
        "mp3" | "m4a" | "aac" | "flac" | "wav" | "ogg" | "opus" | "wma" => Kind::Music,
        "pdf" | "doc" | "docx" | "txt" | "rtf" | "xls" | "xlsx" | "ppt" | "pptx" | "epub" | "csv" | "md" | "odt" => Kind::Doc,
        "exe" | "msi" | "apk" | "dmg" | "deb" | "rpm" | "appimage" | "msix" | "pkg" | "bat" => Kind::App,
        "jpg" | "jpeg" | "png" | "gif" | "webp" | "bmp" | "svg" | "heic" | "avif" | "tif" | "tiff" => Kind::Picture,
        _ => Kind::Other,
    }
}

/// The colour a kind is marked with.
pub fn kind_color(k: Kind) -> Color32 {
    match k {
        Kind::Video => rgb(59, 130, 246),
        Kind::Archive => rgb(245, 158, 11),
        Kind::Music => rgb(168, 85, 247),
        Kind::Doc => rgb(239, 68, 68),
        Kind::App => rgb(16, 185, 129),
        Kind::Picture => rgb(236, 72, 153),
        Kind::Other => rgb(100, 116, 139),
    }
}

/// Glass over the picture, for fields, the name pill and buttons: its fill
/// and its edge (white glass by day, dark glass by night).
pub fn glass(dark: bool) -> (Color32, Color32) {
    if dark {
        (rgba(12, 16, 34, 0.58), rgba(255, 255, 255, 0.18))
    } else {
        (rgba(255, 255, 255, 0.70), rgba(15, 23, 42, 0.13))
    }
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

/// A picture's frame: window units (0..w, 0..h) mapped onto the screen.
struct Frame<'a> {
    p: &'a Painter,
    o: Pos2,
    k: f32,
    w: f32,
    h: f32,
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
            m.colored_vertex(self.at(0.0, y0 * self.h), c0);
            m.colored_vertex(self.at(self.w, y0 * self.h), c0);
            m.colored_vertex(self.at(self.w, y1 * self.h), c1);
            m.colored_vertex(self.at(0.0, y1 * self.h), c1);
            m.add_triangle(i, i + 1, i + 2);
            m.add_triangle(i, i + 2, i + 3);
        }
        self.p.add(Shape::mesh(m));
    }
    /// The area under a curve `top(x)` down to the frame's bottom.
    fn ground(&self, top: impl Fn(f32) -> f32, step: f32, col: Color32) {
        let mut m = Mesh::default();
        let mut x = 0.0;
        while x < self.w {
            let x1 = (x + step).min(self.w);
            let i = m.vertices.len() as u32;
            m.colored_vertex(self.at(x, top(x)), col);
            m.colored_vertex(self.at(x1, top(x1)), col);
            m.colored_vertex(self.at(x1, self.h), col);
            m.colored_vertex(self.at(x, self.h), col);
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
    fn round_rect(&self, x0: f32, y0: f32, x1: f32, y1: f32, r: f32, col: Color32) {
        self.p.rect_filled(Rect::from_min_max(self.at(x0, y0), self.at(x1, y1)), r * self.k, col);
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
    /// A tick of size `s` centred on (x, y).
    fn tick(&self, x: f32, y: f32, s: f32, col: Color32) {
        let pts = vec![self.at(x - s * 0.45, y), self.at(x - s * 0.1, y + s * 0.35), self.at(x + s * 0.5, y - s * 0.35)];
        self.p.add(Shape::line(pts, Stroke::new(s * 0.22 * self.k, col)));
    }
    /// Part of a disc (a parachute's canopy), from angle a0 to a1.
    fn fan(&self, cx: f32, cy: f32, r: f32, a0: f32, a1: f32, col: Color32) {
        let mut pts = vec![(cx, cy)];
        for i in 0..=16 {
            let a = a0 + (a1 - a0) * i as f32 / 16.0;
            pts.push((cx + r * a.cos(), cy + r * a.sin()));
        }
        self.poly(&pts, col);
    }
    /// A white cloud of size `s` at (x, y).
    fn cloud(&self, x: f32, y: f32, s: f32, a: f32) {
        for (dx, dy, r) in [(-14.0, 2.0, 9.0), (0.0, -3.0, 12.0), (14.0, 2.0, 9.0), (0.0, 4.0, 9.0)] {
            self.circle(x + dx * s, y + dy * s, r * s, rgba(255, 255, 255, a));
        }
    }
    /// A file page `s` tall at (x, y) with its kind's mark.
    fn file(&self, x: f32, y: f32, s: f32, kind: Kind) {
        self.poly(&[(x - s * 0.4, y - s * 0.5), (x + s * 0.15, y - s * 0.5), (x + s * 0.4, y - s * 0.25), (x + s * 0.4, y + s * 0.5), (x - s * 0.4, y + s * 0.5)], rgb(246, 248, 251));
        mark(self, x, y + s * 0.05, s * 0.62, kind, kind_color(kind));
    }
    /// A small folder `w` wide standing on (x, y): back and tab, or front.
    fn folder(&self, x: f32, y: f32, front: bool) {
        if front {
            self.poly(&[(x - 24.0, y - 6.0), (x + 24.0, y - 6.0), (x + 21.0, y + 11.0), (x - 21.0, y + 11.0)], rgb(242, 191, 85));
        } else {
            let back = rgb(217, 152, 46);
            self.round_rect(x - 22.0, y - 16.0, x - 8.0, y - 10.0, 2.0, back);
            self.round_rect(x - 22.0, y - 12.0, x + 22.0, y + 10.0, 3.0, back);
        }
    }
    /// A parachute carrying a file of `kind`, its file's middle at (x, y).
    fn parachute(&self, x: f32, y: f32, s: f32, kind: Kind) {
        let line = rgba(255, 255, 255, 0.7);
        self.line((x - 22.0 * s, y - 33.0 * s), (x - 6.0 * s, y - 8.0 * s), 1.2, line);
        self.line((x + 22.0 * s, y - 33.0 * s), (x + 6.0 * s, y - 8.0 * s), 1.2, line);
        self.fan(x, y - 33.0 * s, 22.0 * s, std::f32::consts::PI, std::f32::consts::TAU, rgb(59, 130, 246));
        self.fan(x, y - 33.0 * s, 22.0 * s, std::f32::consts::PI, std::f32::consts::PI * 1.33, rgb(96, 165, 250));
        self.file(x, y, 20.0 * s, kind);
    }
}

/// A file kind's mark, `s` across, centred on (x, y) (also used on the
/// Download complete window's name pill, through `paint_mark`).
fn mark(f: &Frame, x: f32, y: f32, s: f32, kind: Kind, col: Color32) {
    let u = s / 24.0;
    let p = |a: f32, b: f32| (x + (a - 12.0) * u, y + (b - 12.0) * u);
    match kind {
        Kind::Video => f.poly(&[p(8.0, 5.0), p(19.0, 12.0), p(8.0, 19.0)], col),
        Kind::Archive => {
            for yy in [2.0, 6.0, 10.0] {
                let (a, b) = (p(10.5, yy), p(13.5, yy + 3.0));
                f.rect(a.0, a.1, b.0, b.1, col);
            }
            let (a, b) = (p(9.0, 14.0), p(15.0, 21.0));
            f.round_rect(a.0, a.1, b.0, b.1, 1.0, col);
        }
        Kind::Music => {
            let (c1, c2) = (p(8.0, 18.0), p(17.0, 16.0));
            f.circle(c1.0, c1.1, 3.0 * u, col);
            f.circle(c2.0, c2.1, 3.0 * u, col);
            f.line(p(10.6, 18.0), p(10.6, 6.0), 2.0 * u, col);
            f.line(p(19.6, 16.0), p(19.6, 4.0), 2.0 * u, col);
            f.poly(&[p(10.6, 6.0), p(19.6, 4.0), p(19.6, 7.0), p(10.6, 9.0)], col);
        }
        Kind::Doc => {
            for yy in [6.0, 11.0, 16.0] {
                let (a, b) = (p(5.0, yy), p(19.0, yy + 2.4));
                f.rect(a.0, a.1, b.0, b.1, col);
            }
        }
        Kind::App => {
            let (a, b) = (p(5.0, 5.0), p(19.0, 19.0));
            f.round_rect(a.0, a.1, b.0, b.1, 3.0 * u, col);
            // On a white mark (a badge) the plus is in the kind's colour.
            let plus = if col == Color32::WHITE { kind_color(kind) } else { Color32::WHITE };
            let (c, d) = (p(10.5, 8.0), p(13.5, 16.0));
            f.rect(c.0, c.1, d.0, d.1, plus);
            let (c, d) = (p(8.0, 10.5), p(16.0, 13.5));
            f.rect(c.0, c.1, d.0, d.1, plus);
        }
        Kind::Picture => {
            f.poly(&[p(4.0, 19.0), p(10.0, 10.0), p(16.0, 19.0)], col);
            f.poly(&[p(11.0, 19.0), p(15.5, 13.0), p(20.0, 19.0)], col);
            let c = p(17.0, 7.0);
            f.circle(c.0, c.1, 2.5 * u, col);
        }
        Kind::Other => {
            f.line(p(12.0, 4.0), p(12.0, 16.0), 2.6 * u, col);
            f.poly(&[p(6.5, 12.0), p(17.5, 12.0), p(12.0, 19.0)], col);
        }
    }
}

/// A kind's mark, white on its colour in a circle `d` across (the name
/// pill's icon).
pub fn paint_badge(p: &Painter, c: Pos2, d: f32, kind: Kind) {
    p.circle_filled(c, d / 2.0, kind_color(kind));
    let f = Frame { p, o: c, k: 1.0, w: 0.0, h: 0.0 };
    mark(&f, 0.0, 0.0, d * 0.62, kind, Color32::WHITE);
}

/// Paint `scene` into `r` (the whole Download complete window, 460 x 236
/// units) at time `t`, in its day or night version, the file being `kind`.
pub fn paint(p: &Painter, r: Rect, scene: &str, t: f32, dark: bool, kind: Kind) {
    let f = Frame { p, o: r.min, k: r.width() / 460.0, w: 460.0, h: 236.0 };
    match scene {
        "boat" => boat(&f, t, dark, kind),
        "rocket" => rocket(&f, t, dark),
        _ => night(&f, t, dark, kind),
    }
    // Calmer at the top (the title bar) and the bottom (the name and the
    // button), so the text reads on any part of the picture.
    if dark {
        f.sky(&[(0.0, rgba(0, 0, 0, 0.30)), (0.22, rgba(0, 0, 0, 0.0)), (0.55, rgba(0, 0, 0, 0.0)), (1.0, rgba(0, 0, 0, 0.5))]);
    } else {
        f.sky(&[(0.0, rgba(255, 255, 255, 0.35)), (0.22, rgba(255, 255, 255, 0.0)), (0.55, rgba(255, 255, 255, 0.0)), (1.0, rgba(255, 255, 255, 0.45))]);
    }
}

/// The same picture behind the Download File Info window (`r` is the whole
/// window, 562 units wide, any height): the sky and the horizon above its
/// fields (horizon near y = 96), the ground behind them; the file waits for
/// Download.
pub fn paint_start(p: &Painter, r: Rect, scene: &str, t: f32, dark: bool, kind: Kind) {
    let k = r.width() / 562.0;
    let f = Frame { p, o: r.min, k, w: 562.0, h: r.height() / k };
    match scene {
        "boat" => start_boat(&f, t, dark, kind),
        "rocket" => start_rocket(&f, t, dark),
        _ => start_night(&f, t, dark, kind),
    }
    let top = 34.0 / f.h;
    if dark {
        f.sky(&[(0.0, rgba(0, 0, 0, 0.32)), (top, rgba(0, 0, 0, 0.0)), (1.0, rgba(0, 0, 0, 0.0))]);
    } else {
        f.sky(&[(0.0, rgba(255, 255, 255, 0.40)), (top, rgba(255, 255, 255, 0.0)), (1.0, rgba(255, 255, 255, 0.0))]);
    }
}

// ---------- night delivery ----------

fn night_sky(f: &Frame, t: f32, dark: bool, sun_x: f32, horizon: f32) {
    if dark {
        f.sky(&[(0.0, rgb(7, 11, 30)), (0.6, rgb(27, 35, 80)), (1.0, rgb(42, 37, 96))]);
        for i in 0..70u32 {
            let (x, y, s, ph) = (rnd(i) * f.w, rnd(i + 100) * horizon, 0.25 + rnd(i + 200) * 0.9, rnd(i + 300) * 6.0);
            let a = 0.3 + 0.7 * (t * 1.4 + ph).sin().abs();
            f.rect(x, y, x + s, y + s, rgba(255, 255, 255, a));
        }
        // The moon, a crescent.
        f.circle(sun_x, 55.0, 17.0, rgb(239, 233, 207));
        f.circle(sun_x + 8.0, 51.0, 15.5, rgb(13, 19, 48));
    } else {
        f.sky(&[(0.0, rgb(124, 196, 255)), (0.6, rgb(207, 233, 255)), (1.0, rgb(232, 245, 255))]);
        f.circle(sun_x, 52.0, 18.0, rgb(255, 213, 74));
        f.circle(sun_x, 52.0, 26.0, rgba(255, 213, 74, 0.18));
        for (i, (x, y, s)) in [(60.0, 40.0, 1.0), (230.0, 28.0, 0.8), (380.0, 60.0, 1.1), (520.0, 34.0, 0.9)].into_iter().enumerate() {
            let cx = (x + t * (6.0 + i as f32 * 1.5)).rem_euclid(f.w + 60.0) - 30.0;
            f.cloud(cx, y, s, 0.95);
        }
    }
}

fn night(f: &Frame, t: f32, dark: bool, kind: Kind) {
    night_sky(f, t, dark, 400.0, 170.0);
    f.ground(|x| 159.0 - (x / 55.0).sin() * 11.0, 10.0, if dark { rgb(22, 28, 61) } else { rgb(139, 209, 124) });
    f.ground(|x| 180.0 - (x / 40.0).cos() * 6.0, 10.0, if dark { rgb(16, 21, 47) } else { rgb(95, 184, 106) });
    let (fx, fy) = (330.0, 150.0);
    let k = (t % 5.5) / 5.5;
    let fall = (k / 0.62).min(1.0);
    let e = 1.0 - (1.0 - fall).powi(2);
    let (px, py) = (fx + (t * 1.6).sin() * 16.0 * (1.0 - e), -30.0 + (fy - 6.0 + 30.0) * e);
    f.folder(fx, fy, false);
    if k < 0.66 {
        f.parachute(px, py, 0.85, kind);
    }
    f.folder(fx, fy, true);
    if k > 0.64 {
        let a = ((k - 0.64) / 0.08).min(1.0) * if k > 0.92 { ((1.0 - k) / 0.08).max(0.0) } else { 1.0 };
        f.circle(fx, fy - 24.0, 22.0 * a, rgba(34, 197, 94, 0.25 * a));
        f.circle(fx, fy - 24.0, 10.0, rgba(22, 163, 74, a));
        f.tick(fx, fy - 24.0, 11.0, rgba(255, 255, 255, a));
    }
}

fn start_night(f: &Frame, t: f32, dark: bool, kind: Kind) {
    night_sky(f, t, dark, 450.0, 90.0);
    f.ground(|x| 92.0 - (x / 60.0).sin() * 6.0, 10.0, if dark { rgb(22, 28, 61) } else { rgb(139, 209, 124) });
    f.ground(|x| 118.0 - (x / 45.0).cos() * 4.0, 10.0, if dark { rgb(16, 21, 47) } else { rgb(95, 184, 106) });
    // The file sways under its parachute (no folder: the owner's wish).
    f.parachute(300.0 + (t * 1.2).sin() * 12.0, 70.0 + (t * 2.0).sin() * 2.5, 0.82, kind);
}

// ---------- paper boat ----------

fn boat_colors(dark: bool) -> ([Color32; 3], Color32) {
    if dark {
        ([rgb(61, 79, 134), rgb(45, 63, 116), rgb(32, 48, 94)], rgb(38, 42, 56))
    } else {
        ([rgb(90, 169, 230), rgb(61, 143, 214), rgb(42, 115, 189)], rgb(51, 65, 85))
    }
}

fn boat_sky(f: &Frame, t: f32, dark: bool, sun: (f32, f32)) {
    if dark {
        f.sky(&[(0.0, rgb(45, 33, 80)), (0.5, rgb(184, 96, 90)), (0.75, rgb(238, 157, 100)), (1.0, rgb(243, 182, 117))]);
        f.circle(sun.0, sun.1, 26.0, rgba(255, 214, 140, 0.95));
    } else {
        f.sky(&[(0.0, rgb(159, 211, 255)), (0.6, rgb(223, 241, 255)), (1.0, rgb(255, 246, 224))]);
        f.circle(sun.0, 58.0, 20.0, rgb(255, 243, 176));
        for (i, (x, y, s)) in [(70.0, 34.0, 0.8), (250.0, 52.0, 0.7), (460.0, 30.0, 0.9)].into_iter().enumerate() {
            let cx = (x + t * (5.0 + i as f32)).rem_euclid(f.w + 60.0) - 30.0;
            f.cloud(cx, y, s, 0.9);
        }
    }
}

fn lighthouse(f: &Frame, lx: f32, top: f32, base: f32, body: Color32) {
    f.rect(lx - 7.0, top + 6.0, lx + 7.0, base, body);
    let mut y = top + 14.0;
    while y + 6.0 < base {
        f.rect(lx - 7.0, y, lx + 7.0, y + 6.0, rgb(238, 241, 246));
        y += 19.0;
    }
    f.rect(lx - 11.0, top, lx + 11.0, top + 7.0, body);
}

/// The paper boat at (bx, by), tilted, its sail marked with the file's kind.
fn paper_boat(f: &Frame, bx: f32, by: f32, tilt: f32, kind: Kind) {
    f.poly_at(bx, by, tilt, &[(-28.0, -2.0), (28.0, -2.0), (20.0, 9.0), (-20.0, 9.0)], rgb(244, 245, 248));
    f.poly_at(bx, by, tilt, &[(0.0, -35.0), (0.0, -2.0), (-18.0, -2.0)], rgb(244, 245, 248));
    f.poly_at(bx, by, tilt, &[(0.0, -35.0), (16.0, -2.0), (0.0, -2.0)], rgb(221, 225, 234));
    let (s, c) = tilt.sin_cos();
    let (mx, my) = (-6.5, -12.0);
    mark(f, bx + mx * c - my * s, by + mx * s + my * c, 9.0, kind, kind_color(kind));
}

fn boat(f: &Frame, t: f32, dark: bool, kind: Kind) {
    boat_sky(f, t, dark, (125.0, 125.0));
    let (waves, body) = boat_colors(dark);
    let (lx, lamp_y) = (410.0, 33.0);
    let k = (t % 6.0) / 6.0;
    lighthouse(f, lx, 42.0, 138.0, body);
    // Where the boat stops, and the beam that finds it there.
    let stop_x = lx - 140.0;
    let docked = k > 0.7;
    let bx = 40.0 + (k / 0.7).min(1.0) * (stop_x - 40.0);
    let by = 152.0 + (bx / 27.5 + t * 1.6).sin() * 4.0;
    let tilt = (bx / 27.5 + t * 1.6).cos() * 0.12;
    if docked {
        let a = ((k - 0.7) / 0.3 * std::f32::consts::PI).sin();
        let (tx, ty) = (bx, by - 14.0);
        let (dx, dy) = (tx - lx, ty - lamp_y);
        let len = (dx * dx + dy * dy).sqrt().max(1.0);
        let (nx, ny) = (-dy / len * 30.0, dx / len * 30.0);
        f.poly(&[(lx, lamp_y), (tx + nx, ty + ny), (tx - nx, ty - ny)], rgba(134, 239, 172, 0.42 * a));
        f.circle(tx, ty, 32.0, rgba(134, 239, 172, 0.16 * a));
        f.circle(lx, lamp_y, 7.5, rgb(22, 163, 74));
        f.tick(lx, lamp_y, 7.5, Color32::WHITE);
    } else {
        f.circle(lx, lamp_y, 5.5, rgb(245, 215, 110));
    }
    // Waves, three layers moving at their own pace, the boat on the first.
    for (n, (yb, amp, sp)) in [(145.0, 5.0, 1.0), (166.0, 4.0, 1.6), (187.0, 3.0, 2.2)].into_iter().enumerate() {
        f.ground(|x| yb + (x / 27.5 + t * sp).sin() * amp, 5.0, waves[n]);
        if n == 0 {
            paper_boat(f, bx, by, tilt, kind);
        }
    }
}

fn start_boat(f: &Frame, t: f32, dark: bool, kind: Kind) {
    boat_sky(f, t, dark, (110.0, 70.0));
    let (waves, body) = boat_colors(dark);
    lighthouse(f, 520.0, 36.0, 100.0, body);
    f.circle(520.0, 31.0, 5.5, rgb(245, 215, 110));
    for (n, (yb, amp, sp)) in [(94.0, 4.0, 1.0), (108.0, 3.0, 1.6), (124.0, 2.5, 2.2)].into_iter().enumerate() {
        f.ground(|x| yb + (x / 27.5 + t * sp).sin() * amp, 5.0, waves[n]);
        if n == 0 {
            // Waiting at the shore, bobbing.
            let bx = 150.0;
            let by = 99.0 + (bx / 27.5 + t * 1.6).sin() * 3.0;
            paper_boat(f, bx, by, (bx / 27.5 + t * 1.6).cos() * 0.1, kind);
        }
    }
}

// ---------- rocket landing ----------

fn space(f: &Frame, t: f32, dark: bool, horizon: f32) {
    if dark {
        f.sky(&[(0.0, rgb(5, 8, 22)), (1.0, rgb(9, 12, 32))]);
    } else {
        f.sky(&[(0.0, rgb(233, 216, 255)), (0.6, rgb(253, 226, 243)), (1.0, rgb(255, 241, 230))]);
    }
    for i in 0..60u32 {
        let s = 0.2 + rnd(i + 200) * 0.9;
        let x = (rnd(i) * f.w - t * 35.0 * s).rem_euclid(f.w);
        let y = rnd(i + 100) * horizon;
        let col = if dark { rgba(255, 255, 255, 0.3 + s / 2.4) } else { rgba(124, 58, 237, 0.12 + s / 6.0) };
        f.rect(x, y, x + s * 2.6, y + s * 0.8, col);
    }
}

fn planet(f: &Frame, cx: f32, cy: f32, r: f32, dark: bool) {
    let (light, edge) = if dark { (rgb(90, 119, 230), rgb(26, 36, 99)) } else { (rgb(199, 210, 254), rgb(129, 140, 248)) };
    let mut m = Mesh::default();
    m.colored_vertex(f.at(cx - 40.0, cy - r + 25.0), light);
    for i in 0..=96 {
        let a = i as f32 / 96.0 * std::f32::consts::TAU;
        m.colored_vertex(f.at(cx + r * a.cos(), cy + r * a.sin()), edge);
    }
    for i in 1..=96u32 {
        m.add_triangle(0, i, i + 1);
    }
    f.p.add(Shape::mesh(m));
    let crater = rgba(255, 255, 255, if dark { 0.07 } else { 0.25 });
    f.circle(cx - 70.0, cy - r + 25.0, 15.0, crater);
    f.circle(cx + 60.0, cy - r + 15.0, 9.0, crater);
}

fn rocket_body(f: &Frame, rx: f32, ry: f32, ang: f32, flame: f32) {
    if flame > 0.0 {
        f.poly_at(rx, ry, ang, &[(-5.0, 14.0), (0.0, 14.0 + flame), (5.0, 14.0)], rgb(245, 158, 11));
    }
    f.poly_at(rx, ry, ang, &[(0.0, -19.0), (6.0, -12.0), (8.0, -2.0), (7.5, 14.0), (-7.5, 14.0), (-8.0, -2.0), (-6.0, -12.0)], rgb(246, 248, 251));
    f.poly_at(rx, ry, ang, &[(-7.5, 5.0), (-14.0, 15.0), (-7.5, 14.0)], rgb(51, 65, 85));
    f.poly_at(rx, ry, ang, &[(7.5, 5.0), (7.5, 14.0), (14.0, 15.0)], rgb(51, 65, 85));
    let (s, c) = ang.sin_cos();
    f.circle(rx + 4.0 * s, ry - 4.0 * c, 3.5, rgb(59, 130, 246));
}

fn rocket(f: &Frame, t: f32, dark: bool) {
    space(f, t, dark, 177.0);
    let (cx, cy, r) = (280.0, 380.0, 215.0);
    planet(f, cx, cy, r, dark);
    let k = (t % 6.0) / 6.0;
    let land = (k / 0.5).min(1.0);
    let e = 1.0 - (1.0 - land).powi(3);
    let (tx, ty) = (cx - 30.0, cy - r - 17.0);
    let (rx, ry) = (60.0 + (tx - 60.0) * e, 30.0 + (ty - 30.0) * e);
    let flame = if land < 1.0 { 6.0 + (t * 30.0).sin().abs() * 6.0 } else { 0.0 };
    rocket_body(f, rx, ry, (1.0 - e) * 0.9, flame);
    if k > 0.55 {
        let a = ((k - 0.55) / 0.12).min(1.0);
        let (fx, base) = (cx + 15.0, cy - r + 1.5);
        f.line((fx, base), (fx, base - 43.0 * a), 2.0, if dark { rgb(203, 213, 225) } else { rgb(71, 85, 105) });
        if a > 0.6 {
            let w = (a - 0.6) / 0.4;
            f.poly(&[(fx, base - 43.0), (fx + 36.0 * w + (t * 6.0).sin() * 1.5, base - 36.5), (fx, base - 30.0)], rgb(22, 163, 74));
            if w > 0.8 {
                f.tick(fx + 13.0, base - 36.5, 7.5, Color32::WHITE);
            }
        }
    }
}

fn start_rocket(f: &Frame, t: f32, dark: bool) {
    space(f, t, dark, 90.0);
    planet(f, 281.0, 560.0, 470.0, dark);
    // On its pad, engine idling, ready to go.
    let (rx, ry) = (300.0, 76.0);
    f.round_rect(rx - 18.0, 89.0, rx + 18.0, 92.0, 1.5, if dark { rgb(71, 85, 105) } else { rgb(100, 116, 139) });
    rocket_body(f, rx, ry, 0.0, 2.0 + (t * 24.0).sin().abs() * 2.5);
    for i in 0..4u32 {
        let k = (t * 0.6 + i as f32 / 4.0).fract();
        f.circle(rx - 6.0 - k * 22.0 + (i as f32 * 3.0), 90.0 - k * 6.0, 2.0 + k * 4.0, rgba(203, 213, 225, 0.35 * (1.0 - k)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_kinds_from_names() {
        assert_eq!(kind_of("lazarus-5.0RC1-win32.zip"), Kind::Archive);
        assert_eq!(kind_of("Tera Mera Rishta [1080p].mp4"), Kind::Video);
        assert_eq!(kind_of("song.MP3"), Kind::Music);
        assert_eq!(kind_of("guide.pdf"), Kind::Doc);
        assert_eq!(kind_of("node-v26.msi"), Kind::App);
        assert_eq!(kind_of("photo.webp"), Kind::Picture);
        assert_eq!(kind_of("data.bin"), Kind::Other);
    }
}
