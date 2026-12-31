//! Progress bar styles: Settings → Appearance → Progress bar (and a right
//! click on a downloading bar). One style is chosen for every download's
//! progress window, and applies at once (no Save).
//!
//! Each style paints the bar into its track; the character styles (a
//! rocket, a train, a truck…) also use the space just above it. Everything
//! is worked out from the time and the progress, with no state kept between
//! frames, so sparks, bubbles and smoke come from fixed patterns that move.

use crate::app::pl;
use crate::dm::*;
use crate::shaped::ShapeText as _;
use egui::{pos2, vec2, Color32, Painter, Pos2, Rect, Shape, Stroke};

/// The styles: (key saved in ui.json, name shown in Settings).
pub const STYLES: &[(&str, &str)] = &[
    ("classic", "Stripes and sweep"),
    ("stripes", "Racing stripes"),
    ("sweep", "Light sweep"),
    ("head", "Glowing head"),
    ("speedlines", "Speed lines"),
    ("parts", "Parts filling"),
    ("particles", "Particle trail"),
    ("chevrons", "Chevron run"),
    ("graph", "Speed graph inside"),
    ("bubbles", "Rising bubbles"),
    ("pulse", "Pulse waves"),
    ("storm", "Wave: storm"),
    ("wavebubbles", "Wave and bubbles"),
    ("wavy", "Wavy line"),
    ("rocket", "Rocket"),
    ("train", "Train"),
    ("battery", "Battery"),
    ("truck", "Delivery truck"),
    ("plane", "Paper plane"),
    ("car", "Race car"),
    ("fish", "Fish in water"),
    ("satellite", "Satellite beam"),
    ("cloud", "Cloud fills the disk"),
    ("animal", "Snail or rabbit"),
    ("belt", "Conveyor of boxes"),
    ("bike", "Cyclist"),
    ("bird", "Bird flying home"),
    ("bignumber", "Big percent and speed"),
];

/// How much room a style needs above the track (the character styles).
pub const ART_H: f32 = 26.0;

thread_local! {
    static SEEN: std::cell::RefCell<Option<(std::time::Instant, String)>> = const { std::cell::RefCell::new(None) };
}

/// Room a style draws in above its track, where space is short (the phone).
pub fn room(style: &str) -> f32 {
    let flat = ["classic", "stripes", "sweep", "head", "speedlines", "parts", "particles", "chevrons", "graph", "bubbles", "pulse"];
    if flat.contains(&style) { 0.0 } else { ART_H - 4.0 }
}

/// The style chosen in Settings, read at most once a second (every
/// progress window asks each frame; Settings writes ui.json).
pub fn current() -> String {
    if let Some(v) = SEEN.with(|s| s.borrow().as_ref().filter(|(t, _)| t.elapsed().as_millis() < 700).map(|x| x.1.clone())) {
        return v;
    }
    let v = crate::model::ui_pref_str("bar_style", "classic");
    let v = if STYLES.iter().any(|(k, _)| *k == v) { v } else { "classic".to_string() };
    SEEN.with(|s| *s.borrow_mut() = Some((std::time::Instant::now(), v.clone())));
    v
}

pub fn set(style: &str) {
    crate::model::ui_pref_set_str("bar_style", style);
    SEEN.with(|s| *s.borrow_mut() = Some((std::time::Instant::now(), style.to_string())));
}

/// The progress windows have square corners (Settings, Progress bar; asked
/// for in issue #77). Rounded unless chosen. Read at most once a second.
pub fn square_corners() -> bool {
    if let Some(v) = SQUARE.with(|s| s.get().filter(|(t, _)| t.elapsed().as_millis() < 700).map(|x| x.1)) {
        return v;
    }
    let v = crate::model::ui_pref_bool("progress_square", false);
    SQUARE.with(|s| s.set(Some((std::time::Instant::now(), v))));
    v
}

pub fn set_square_corners(on: bool) {
    crate::model::ui_pref_set_bool("progress_square", on);
    SQUARE.with(|s| s.set(Some((std::time::Instant::now(), on))));
}

thread_local! {
    static SQUARE: std::cell::Cell<Option<(std::time::Instant, bool)>> = const { std::cell::Cell::new(None) };
}

/// What a style may use besides the progress.
pub struct Ctx<'a> {
    /// Seconds, for the motion.
    pub t: f32,
    /// Bytes are arriving (paused, finished or failed bars hold still).
    pub live: bool,
    /// Speed now as a share of the best speed seen (0–1): the snail or the
    /// rabbit, how fast things move.
    pub speed: f32,
    /// Recent speeds, oldest first (the speed graph).
    pub hist: &'a [f64],
    /// The parts as (start, end, filled share), when known.
    pub parts: Option<&'a [(f32, f32, f32)]>,
}

/// A fixed pseudo-random number in 0..1 for `i` (sparks, bubbles, stars).
fn rnd(i: u32) -> f32 {
    let mut x = i.wrapping_mul(0x9E37_79B9) ^ 0x85EB_CA6B;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2C1B_3C6D);
    x ^= x >> 12;
    (x & 0xFFFF) as f32 / 65535.0
}

fn acc() -> Color32 {
    DM_ACC()
}
fn acc2() -> Color32 {
    DM_ACC2()
}
fn dark() -> Color32 {
    let a = DM_ACC();
    Color32::from_rgb((a.r() as f32 * 0.6) as u8, (a.g() as f32 * 0.6) as u8, (a.b() as f32 * 0.7) as u8)
}
fn trough() -> Color32 {
    pl().dm_line
}
fn white(a: u8) -> Color32 {
    Color32::from_white_alpha(a)
}
const SMOKE: Color32 = Color32::from_rgb(148, 163, 184);
const STEEL: Color32 = Color32::from_rgb(51, 65, 85);
const LIGHT: Color32 = Color32::from_rgb(226, 232, 240);
const ORANGE: Color32 = Color32::from_rgb(249, 115, 22);
const AMBER: Color32 = Color32::from_rgb(245, 158, 11);
const GREEN: Color32 = Color32::from_rgb(34, 197, 94);

fn poly(p: &Painter, pts: Vec<Pos2>, fill: Color32) {
    p.add(Shape::convex_polygon(pts, fill, Stroke::NONE));
}
fn line(p: &Painter, a: Pos2, b: Pos2, w: f32, c: Color32) {
    p.line_segment([a, b], Stroke::new(w, c));
}
fn ellipse(p: &Painter, c: Pos2, rx: f32, ry: f32, fill: Color32) {
    let pts = (0..20).map(|i| {
        let a = i as f32 / 20.0 * std::f32::consts::TAU;
        pos2(c.x + a.cos() * rx, c.y + a.sin() * ry)
    });
    poly(p, pts.collect(), fill);
}
fn wheel(p: &Painter, c: Pos2, r: f32, a: f32) {
    p.circle_filled(c, r, STEEL);
    line(p, c, c + vec2(a.cos(), a.sin()) * r, 1.0, Color32::from_rgb(203, 213, 225));
}

/// The plain filled bar: rounded, in the accent's two tones.
fn fill_bar(p: &Painter, track: Rect, frac: f32) -> Rect {
    let h = track.height();
    let w = if frac > 0.0 { (track.width() * frac).max(h) } else { 0.0 };
    let fill = Rect::from_min_size(track.min, vec2(w, h));
    if w > 0.0 {
        dm_gradient_x(p, fill, h / 2.0, acc(), acc2());
    }
    fill
}

fn stripes(p: &Painter, fill: Rect, t: f32, speed: f32) {
    let clip = p.with_clip_rect(fill.intersect(p.clip_rect()));
    let h = fill.height();
    let step = 12.0;
    let off = (t * speed) % step;
    let mut x = fill.min.x - h - step + off;
    while x < fill.max.x {
        poly(
            &clip,
            vec![pos2(x, fill.max.y), pos2(x + step / 2.0, fill.max.y), pos2(x + step / 2.0 + h, fill.min.y), pos2(x + h, fill.min.y)],
            white(34),
        );
        x += step;
    }
}

fn sweep(p: &Painter, fill: Rect, t: f32) {
    let clip = p.with_clip_rect(fill.intersect(p.clip_rect()));
    let w = fill.width();
    let sw = (w * 0.35).clamp(24.0, 120.0);
    let sx = fill.min.x - sw + (t / 1.6).fract() * (w + sw * 2.0);
    sheen(&clip, Rect::from_min_size(pos2(sx, fill.min.y), vec2(sw, fill.height())));
}

/// A soft white highlight that fades out to both sides. Its own mesh: the
/// shared gradient helper paints opaque colours, which turned the fading
/// ends of this highlight into a black band.
fn sheen(p: &Painter, r: Rect) {
    let clear = Color32::from_white_alpha(0);
    let mid = Color32::from_white_alpha(80);
    let xs = [r.min.x, r.center().x, r.max.x];
    let cols = [clear, mid, clear];
    let mut mesh = egui::Mesh::default();
    for (x, c) in xs.iter().zip(cols) {
        for y in [r.min.y, r.max.y] {
            mesh.vertices.push(egui::epaint::Vertex { pos: pos2(*x, y), uv: egui::epaint::WHITE_UV, color: c });
        }
    }
    // Two quads: left half (0,1,2,3) and right half (2,3,4,5).
    for q in [0u32, 2] {
        mesh.add_triangle(q, q + 1, q + 2);
        mesh.add_triangle(q + 1, q + 3, q + 2);
    }
    p.add(Shape::mesh(mesh));
}

/// A wave-topped liquid filling `r` up to `frac`.
fn liquid(p: &Painter, r: Rect, frac: f32, t: f32, amp: f32, len: f32, sp: f32) {
    let fw = r.width() * frac;
    if fw <= 0.5 {
        return;
    }
    let clip = p.with_clip_rect(r.intersect(p.clip_rect()));
    clip.rect_filled(Rect::from_min_size(r.min, vec2(fw, r.height())), r.height() / 2.0, acc());
    // A lighter wave on top and a darker one under it, running opposite ways.
    let mut top = Vec::new();
    let mut x = 0.0;
    while x <= fw {
        top.push(pos2(r.min.x + x, r.min.y + r.height() * 0.35 + (x / len + t * sp).sin() * amp));
        x += 2.0;
    }
    for (k, col, dir) in [(0.0, white(46), 1.0), (r.height() * 0.2, Color32::from_rgba_unmultiplied(29, 78, 216, 90), -1.3)] {
        let mut pts: Vec<Pos2> = top.iter().map(|q| pos2(q.x, q.y + k + ((q.x - r.min.x) / (len * 1.4) + t * sp * dir).sin() * amp * 0.5)).collect();
        pts.push(pos2(r.min.x + fw, r.max.y));
        pts.push(pos2(r.min.x, r.max.y));
        for w in pts.windows(2).take(pts.len().saturating_sub(3)) {
            let (a, b) = (w[0], w[1]);
            poly(&clip, vec![a, b, pos2(b.x, r.max.y), pos2(a.x, r.max.y)], col);
        }
    }
    // The wavy front edge.
    let front: Vec<Pos2> = (0..=12)
        .map(|i| {
            let y = r.min.y + r.height() * i as f32 / 12.0;
            pos2(r.min.x + fw + ((i as f32 / 12.0) * std::f32::consts::TAU + t * sp * 2.0).sin() * 3.0, y)
        })
        .collect();
    for w in front.windows(2) {
        poly(&clip, vec![w[0], w[1], pos2(r.min.x + fw - 6.0, w[1].y), pos2(r.min.x + fw - 6.0, w[0].y)], acc());
    }
}

/// Paint `style` into `track` (the bar's own rect). `track` should have
/// ART_H of free room above it for the character styles.
pub fn paint(p: &Painter, track: Rect, frac: f32, style: &str, c: &Ctx) {
    let frac = frac.clamp(0.0, 1.0);
    let t = if c.live { c.t } else { 0.0 };
    let h = track.height();
    let w = track.width();
    let x0 = track.min.x;
    let mid = track.center().y;
    let head = x0 + w * frac;
    // A taller box for the liquid and battery styles: the track and half
    // the room above it.
    let tall = Rect::from_min_max(pos2(x0, track.max.y - (h + ART_H * 0.55)), track.max);
    // The line the characters travel on: the track's middle.
    let ground = track.max.y;
    let base = || {
        p.rect_filled(track, h / 2.0, trough());
    };
    match style {
        "stripes" => {
            base();
            let f = fill_bar(p, track, frac);
            stripes(p, f, t, 70.0);
        }
        "sweep" => {
            base();
            let f = fill_bar(p, track, frac);
            sweep(p, f, t);
        }
        "head" => {
            base();
            fill_bar(p, track, frac);
            if frac > 0.0 {
                let s = 1.0 + 0.3 * (t * 7.0).sin().abs();
                p.circle_filled(pos2(head, mid), h * 0.75 * s + 2.0, acc().gamma_multiply(0.25));
                p.circle_filled(pos2(head, mid), h * 0.6, Color32::WHITE);
                p.circle_stroke(pos2(head, mid), h * 0.6, Stroke::new(2.5_f32, acc()));
            }
        }
        "speedlines" => {
            base();
            fill_bar(p, track, frac);
            for i in 0..6u32 {
                let k = (t * (0.9 + rnd(i) * 0.6) + rnd(i + 9)).fract();
                let x = track.max.x - k * (track.max.x - head);
                if x > head + 6.0 {
                    let y = mid + (rnd(i + 3) - 0.5) * h * 0.6;
                    line(p, pos2(x, y), pos2(x + 14.0, y), 2.0, acc().gamma_multiply(0.55));
                }
            }
        }
        "parts" => {
            base();
            // Parts fill one after another, left to right, by the whole
            // download's progress (as the owner chose), not by each
            // connection's own part.
            let n = 12;
            let spans: Vec<(f32, f32, f32)> = (0..n)
                .map(|i| {
                    let a = i as f32 / n as f32;
                    let b = (i + 1) as f32 / n as f32;
                    (a, b, ((frac - a) / (b - a)).clamp(0.0, 1.0))
                })
                .collect();
            for (i, (a, b, f)) in spans.iter().enumerate() {
                let r = Rect::from_min_max(pos2(x0 + a * w + 1.0, track.min.y), pos2(x0 + b * w - 1.0, track.max.y));
                p.rect_filled(r, 2.0, trough());
                if *f > 0.0 {
                    let done = *f >= 1.0;
                    let blink = if done || !c.live { 1.0 } else { 0.55 + 0.45 * ((t * 6.0 + i as f32).sin() * 0.5 + 0.5) };
                    let col = if done { GREEN } else { acc().gamma_multiply(blink) };
                    p.rect_filled(Rect::from_min_size(r.min, vec2(r.width() * f, h)), 2.0, col);
                }
            }
        }
        "particles" => {
            base();
            fill_bar(p, track, frac);
            if frac > 0.0 {
                for i in 0..22u32 {
                    let k = (t * 0.9 + rnd(i)).fract();
                    let x = head - k * 60.0 * (0.6 + rnd(i + 40));
                    let y = mid + (rnd(i + 80) - 0.5) * k * 22.0;
                    if x > x0 {
                        p.circle_filled(pos2(x, y), 2.4 * (1.0 - k) + 0.4, acc2().gamma_multiply(1.0 - k));
                    }
                }
            }
        }
        "chevrons" => {
            base();
            let f = fill_bar(p, track, frac);
            let clip = p.with_clip_rect(f.intersect(p.clip_rect()));
            let step = 14.0;
            let mut x = f.min.x - step + (t * 40.0) % step;
            while x < f.max.x + step {
                clip.line_segment([pos2(x - 3.0, f.min.y + 2.0), pos2(x + 1.0, mid)], Stroke::new(2.0_f32, white(150)));
                clip.line_segment([pos2(x + 1.0, mid), pos2(x - 3.0, f.max.y - 2.0)], Stroke::new(2.0_f32, white(150)));
                x += step;
            }
        }
        "graph" => {
            base();
            let f = fill_bar(p, track, frac);
            let clip = p.with_clip_rect(f.intersect(p.clip_rect()));
            let n = c.hist.len();
            if n > 1 && f.width() > 4.0 {
                let max = c.hist.iter().cloned().fold(1.0, f64::max);
                let pts: Vec<Pos2> = c.hist.iter().enumerate().map(|(i, v)| pos2(f.min.x + f.width() * i as f32 / (n - 1) as f32, f.max.y - 1.5 - (*v / max) as f32 * (h - 3.0))).collect();
                clip.add(Shape::line(pts, Stroke::new(1.5_f32, white(200))));
            }
        }
        "bubbles" => {
            base();
            let f = fill_bar(p, track, frac);
            let clip = p.with_clip_rect(f.intersect(p.clip_rect()));
            for i in 0..18u32 {
                let k = (t * (0.4 + rnd(i) * 0.4) + rnd(i + 7)).fract();
                let x = f.min.x + rnd(i + 21) * f.width();
                clip.circle_filled(pos2(x + (k * 9.0).sin(), f.max.y - k * h), 1.0 + rnd(i + 3) * 1.6, white(150));
            }
        }
        "pulse" => {
            base();
            let f = fill_bar(p, track, frac);
            let clip = p.with_clip_rect(f.intersect(p.clip_rect()));
            for k in 0..2 {
                let cx = f.min.x + ((t / 1.1 + k as f32 * 0.5).fract()) * f.width();
                for j in 0..6 {
                    let r = 6.0 + j as f32 * 5.0;
                    clip.rect_filled(Rect::from_center_size(pos2(cx, mid), vec2(r * 2.0, h)), h / 2.0, white((22 - j * 3) as u8));
                }
            }
        }
        "storm" | "wavebubbles" => {
            // Only a little taller than the plain bar.
            let tall = Rect::from_min_max(pos2(x0, track.max.y - (h + 5.0)), track.max);
            p.rect_filled(tall, tall.height() / 2.0, trough());
            let storm = style == "storm";
            liquid(p, tall, frac, t, if storm { 2.2 } else { 1.4 }, if storm { 7.0 } else { 12.0 }, if storm { 3.2 } else { 1.4 });
            if !storm {
                let clip = p.with_clip_rect(Rect::from_min_size(tall.min, vec2(tall.width() * frac, tall.height())).intersect(p.clip_rect()));
                for i in 0..16u32 {
                    let k = (t * (0.35 + rnd(i) * 0.3) + rnd(i + 5)).fract();
                    let x = tall.min.x + rnd(i + 11) * tall.width() * frac;
                    clip.circle_stroke(pos2(x + (k * 8.0).sin() * 1.5, tall.max.y - k * tall.height()), 1.0 + rnd(i + 2) * 1.5, Stroke::new(1.0_f32, white(190)));
                }
            }
        }
        "wavy" => {
            // The whole wave, 0 to 100%, always there in the trough's colour;
            // the blue fills along the same wave (moving with it) up to the
            // progress, with a light dot at its head.
            let amp = (h * 0.45).min(4.5);
            let wave = |to: f32| -> Vec<Pos2> {
                (0..=((to - x0) as i32).max(1)).map(|i| pos2(x0 + i as f32, mid + ((i as f32) / 9.0 - t * 6.0).sin() * amp)).collect()
            };
            p.add(Shape::line(wave(track.max.x), Stroke::new(4.0_f32, trough())));
            if frac > 0.0 {
                p.add(Shape::line(wave(head), Stroke::new(4.0_f32, acc())));
                let hy = mid + ((head - x0) / 9.0 - t * 6.0).sin() * amp;
                p.circle_filled(pos2(head, hy), 3.0, Color32::from_rgb(0x93, 0xc5, 0xfd));
            }
        }
        "rocket" => {
            let dash = 8.0;
            let mut x = x0;
            while x < track.max.x {
                line(p, pos2(x, mid), pos2((x + 4.0).min(track.max.x), mid), 2.0, trough());
                x += dash;
            }
            for i in 0..12u32 {
                let sx = x0 + ((rnd(i) * w - t * 30.0).rem_euclid(w));
                p.circle_filled(pos2(sx, track.max.y - rnd(i + 50) * (h + ART_H)), 0.8, SMOKE.gamma_multiply(0.6));
            }
            line(p, pos2(x0, mid), pos2(head, mid), 3.0, acc());
            for i in 0..10u32 {
                let k = (t * 1.4 + rnd(i)).fract();
                p.circle_filled(pos2(head - 4.0 - k * 36.0, mid + (rnd(i + 30) - 0.5) * 6.0 * k), 2.0 + k * 3.5, SMOKE.gamma_multiply(0.45 * (1.0 - k)));
            }
            // Its nose (13 px ahead of `rx`) stops at the bar's end: at 100%
            // the rocket ran past the window's edge and was cut off.
            let rx = (head + 12.0).min(track.max.x - 14.0);
            let ry = mid - 6.0 + (t * 20.0).sin() * 0.6;
            let flame = 6.0 + (t * 31.0).sin().abs() * 5.0;
            poly(p, vec![pos2(rx - 10.0, ry - 3.0), pos2(rx - 10.0 - flame, ry), pos2(rx - 10.0, ry + 3.0)], ORANGE);
            poly(p, vec![pos2(rx - 10.0, ry - 5.0), pos2(rx + 6.0, ry - 5.0), pos2(rx + 13.0, ry), pos2(rx + 6.0, ry + 5.0), pos2(rx - 10.0, ry + 5.0)], LIGHT);
            p.circle_filled(pos2(rx + 2.0, ry), 2.2, acc());
            poly(p, vec![pos2(rx - 10.0, ry - 5.0), pos2(rx - 6.0, ry - 5.0), pos2(rx - 12.0, ry - 10.0)], dark());
            poly(p, vec![pos2(rx - 10.0, ry + 5.0), pos2(rx - 12.0, ry + 10.0), pos2(rx - 6.0, ry + 5.0)], dark());
        }
        "train" => {
            line(p, pos2(x0, ground), pos2(track.max.x, ground), 1.5, trough());
            let mut x = x0;
            while x < track.max.x {
                p.rect_filled(Rect::from_min_size(pos2(x, ground), vec2(4.0, 3.0)), 0.0, trough());
                x += 10.0;
            }
            line(p, pos2(x0, ground), pos2(head, ground), 3.0, acc());
            let tx = (head - 34.0).max(x0);
            for i in 0..8u32 {
                let k = (t * 0.7 + rnd(i)).fract();
                p.circle_filled(pos2(tx + 29.0 - k * 22.0, ground - 22.0 - k * 10.0), 2.5 + k * 3.0, SMOKE.gamma_multiply(0.55 * (1.0 - k)));
            }
            p.rect_filled(Rect::from_min_size(pos2(tx, ground - 16.0), vec2(26.0, 12.0)), 2.0, acc());
            p.rect_filled(Rect::from_min_size(pos2(tx + 16.0, ground - 22.0), vec2(10.0, 8.0)), 1.0, dark());
            p.rect_filled(Rect::from_min_size(pos2(tx + 27.0, ground - 20.0), vec2(3.0, 6.0)), 0.0, dark());
            p.rect_filled(Rect::from_min_size(pos2(tx + 18.0, ground - 20.0), vec2(5.0, 4.0)), 0.0, acc2());
            wheel(p, pos2(tx + 6.0, ground - 3.0), 3.0, t * 12.0);
            wheel(p, pos2(tx + 20.0, ground - 3.0), 3.0, t * 12.0);
        }
        "battery" => {
            let b = Rect::from_min_max(tall.min, pos2(tall.max.x - 6.0, tall.max.y));
            p.rect_stroke(b, 4.0, Stroke::new(2.0_f32, pl().dm_dim), egui::StrokeKind::Inside);
            p.rect_filled(Rect::from_center_size(pos2(b.max.x + 3.0, b.center().y), vec2(4.0, b.height() * 0.45)), 1.0, pl().dm_dim);
            let inner = b.shrink(3.0);
            let fw = inner.width() * frac;
            if fw > 0.5 {
                p.rect_filled(Rect::from_min_size(inner.min, vec2(fw, inner.height())), 2.0, if frac < 0.2 { AMBER } else { GREEN });
                for i in 1..10 {
                    let x = inner.min.x + inner.width() * i as f32 / 10.0;
                    if x < inner.min.x + fw {
                        line(p, pos2(x, inner.min.y), pos2(x, inner.max.y), 1.5, white(60));
                    }
                }
                if fw > 18.0 {
                    let a = (128.0 + 127.0 * (t * 5.0).sin()) as u8;
                    let cx = inner.min.x + fw / 2.0;
                    let (cy, s) = (inner.center().y, inner.height() * 0.42);
                    poly(p, vec![pos2(cx + 2.0, cy - s), pos2(cx - 4.0, cy + 1.0), pos2(cx, cy + 1.0)], white(a));
                    poly(p, vec![pos2(cx, cy - 1.0), pos2(cx + 4.0, cy - 1.0), pos2(cx - 2.0, cy + s)], white(a));
                }
            }
        }
        "truck" => {
            line(p, pos2(x0, ground), pos2(track.max.x, ground), 1.5, trough());
            line(p, pos2(x0, ground), pos2(head, ground), 3.0, acc());
            let tx = (head - 44.0).max(x0);
            let bob = (t * 14.0).sin() * 0.6;
            p.rect_filled(Rect::from_min_size(pos2(tx, ground - 22.0 + bob), vec2(28.0, 17.0)), 2.0, acc());
            line(p, pos2(tx + 14.0, ground - 18.0 + bob), pos2(tx + 14.0, ground - 10.0 + bob), 1.5, Color32::WHITE);
            line(p, pos2(tx + 10.0, ground - 13.0 + bob), pos2(tx + 14.0, ground - 9.0 + bob), 1.5, Color32::WHITE);
            line(p, pos2(tx + 18.0, ground - 13.0 + bob), pos2(tx + 14.0, ground - 9.0 + bob), 1.5, Color32::WHITE);
            p.rect_filled(Rect::from_min_size(pos2(tx + 29.0, ground - 16.0 + bob), vec2(13.0, 11.0)), 3.0, dark());
            p.rect_filled(Rect::from_min_size(pos2(tx + 32.0, ground - 14.0 + bob), vec2(6.0, 4.0)), 1.0, acc2());
            wheel(p, pos2(tx + 7.0, ground - 3.0), 3.5, t * 15.0);
            wheel(p, pos2(tx + 34.0, ground - 3.0), 3.5, t * 15.0);
        }
        "plane" => {
            // Its runway: where 100% is.
            line(p, pos2(x0, mid + 2.0), pos2(track.max.x, mid + 2.0), 2.0, trough());
            let y = mid - 8.0 + (t * 2.0).sin() * 4.0;
            let mut x = x0;
            while x < head - 6.0 {
                let yy = mid - 8.0 + (t * 2.0 - (head - x) / 40.0).sin() * 4.0;
                p.circle_filled(pos2(x, yy), 1.0, acc());
                x += 6.0;
            }
            let px = head + 4.0;
            let tilt = (t * 2.0).cos() * 2.0;
            poly(p, vec![pos2(px + 12.0, y + tilt * 0.3), pos2(px - 10.0, y - 7.0), pos2(px - 5.0, y)], LIGHT);
            poly(p, vec![pos2(px + 12.0, y + tilt * 0.3), pos2(px - 5.0, y), pos2(px - 10.0, y + 7.0)], acc2());
        }
        "car" => {
            line(p, pos2(x0, ground), pos2(track.max.x, ground), 1.5, trough());
            for i in 0..8u32 {
                let x = x0 + ((rnd(i) * w - t * 160.0).rem_euclid(w));
                if x < head - 34.0 {
                    let y = ground - 8.0 - (i % 3) as f32 * 4.0;
                    line(p, pos2(x, y), pos2(x + 12.0, y), 1.5, acc().gamma_multiply(0.5));
                }
            }
            line(p, pos2(x0, ground), pos2(head, ground), 3.0, acc());
            let cx = (head - 34.0).max(x0);
            poly(p, vec![pos2(cx, ground - 6.0), pos2(cx + 6.0, ground - 13.0), pos2(cx + 22.0, ground - 13.0), pos2(cx + 34.0, ground - 7.0), pos2(cx + 34.0, ground - 4.0), pos2(cx, ground - 4.0)], Color32::from_rgb(239, 68, 68));
            p.rect_filled(Rect::from_min_size(pos2(cx + 10.0, ground - 12.0), vec2(9.0, 4.0)), 1.0, acc2());
            wheel(p, pos2(cx + 7.0, ground - 3.0), 3.5, t * 25.0);
            wheel(p, pos2(cx + 27.0, ground - 3.0), 3.5, t * 25.0);
        }
        "fish" => {
            p.rect_filled(tall, 6.0, trough());
            liquid(p, tall, frac, t, 1.6, 12.0, 1.6);
            if frac > 0.02 {
                let fx = (tall.min.x + tall.width() * frac - 14.0).max(tall.min.x + 10.0);
                let fy = tall.center().y + 2.0 + (t * 3.0).sin() * 2.0;
                let wag = (t * 12.0).sin() * 2.5;
                ellipse(p, pos2(fx, fy), 8.0, 4.5, ORANGE);
                poly(p, vec![pos2(fx - 7.0, fy), pos2(fx - 13.0, fy - 4.5 + wag), pos2(fx - 13.0, fy + 4.5 + wag)], ORANGE);
                p.circle_filled(pos2(fx + 4.0, fy - 1.0), 1.3, Color32::WHITE);
            }
        }
        "satellite" => {
            base();
            fill_bar(p, track, frac);
            // The satellite travels with the bar, 10% behind its head.
            let sx = (x0 + w * (frac - 0.10)).clamp(x0 + 14.0, track.max.x - 14.0);
            let s = pos2(sx, track.min.y - ART_H + 6.0);
            p.rect_filled(Rect::from_center_size(s, vec2(7.0, 7.0)), 1.0, LIGHT);
            p.rect_filled(Rect::from_center_size(s - vec2(9.0, 0.0), vec2(8.0, 5.0)), 0.0, acc2());
            p.rect_filled(Rect::from_center_size(s + vec2(9.0, 0.0), vec2(8.0, 5.0)), 0.0, acc2());
            let target = pos2(head, track.min.y);
            for i in 0..5u32 {
                let k = (t * 0.8 + i as f32 / 5.0).fract();
                let q = s + (target - s) * k;
                p.rect_filled(Rect::from_center_size(q, vec2(4.0, 4.0)), 1.0, acc());
            }
        }
        "cloud" => {
            base();
            fill_bar(p, track, frac);
            let cx = head.clamp(x0 + 16.0, track.max.x - 16.0);
            let cy = track.min.y - ART_H + 8.0;
            for (dx, dy, r) in [(-9.0, 1.0, 6.0), (0.0, -2.0, 8.0), (9.0, 1.0, 6.0), (0.0, 3.0, 6.0)] {
                p.circle_filled(pos2(cx + dx, cy + dy), r, Color32::from_rgb(203, 213, 225));
            }
            for i in 0..8u32 {
                let k = (t * 1.6 + rnd(i)).fract();
                let x = cx - 8.0 + rnd(i + 9) * 16.0;
                let y = cy + 8.0 + k * (track.min.y - cy - 8.0);
                line(p, pos2(x, y - 3.0), pos2(x, y), 1.5, acc());
            }
        }
        "animal" => {
            line(p, pos2(x0, ground), pos2(track.max.x, ground), 1.5, trough());
            line(p, pos2(x0, ground), pos2(head, ground), 3.0, acc());
            let ax = (head - 12.0).max(x0 + 8.0);
            if c.speed >= 0.45 {
                let hop = (t * 10.0).sin().abs() * 7.0;
                let y = ground - 7.0 - hop;
                ellipse(p, pos2(ax, y), 8.0, 5.5, LIGHT);
                p.circle_filled(pos2(ax + 7.0, y - 5.0), 4.0, LIGHT);
                ellipse(p, pos2(ax + 6.0, y - 13.0), 1.6, 5.0, LIGHT);
                ellipse(p, pos2(ax + 9.0, y - 12.0), 1.6, 5.0, LIGHT);
                p.circle_filled(pos2(ax + 8.5, y - 5.5), 1.0, STEEL);
            } else {
                p.circle_filled(pos2(ax, ground - 8.0), 6.5, Color32::from_rgb(161, 98, 7));
                p.circle_stroke(pos2(ax, ground - 8.0), 3.2, Stroke::new(1.3_f32, Color32::from_rgb(253, 230, 138)));
                p.rect_filled(Rect::from_min_size(pos2(ax - 5.0, ground - 4.0), vec2(19.0, 4.0)), 2.0, Color32::from_rgb(190, 242, 100));
                line(p, pos2(ax + 11.0, ground - 4.0), pos2(ax + 13.0, ground - 10.0), 1.3, Color32::from_rgb(190, 242, 100));
                line(p, pos2(ax + 14.0, ground - 4.0), pos2(ax + 16.0, ground - 9.0), 1.3, Color32::from_rgb(190, 242, 100));
            }
        }
        "bignumber" => {
            // The percent large and the speed at the other end, over a thin
            // bar (asked for in issue #73).
            let thin = Rect::from_min_max(pos2(x0, track.max.y - 6.0), track.max);
            p.rect_filled(thin, 3.0, trough());
            fill_bar(p, thin, frac);
            let y = track.min.y - 9.0;
            p.stext(pos2(x0, y), egui::Align2::LEFT_CENTER, format!("{:.1}%", frac * 100.0), semi(21.0), pl().dm_txt);
            let now = c.hist.last().copied().unwrap_or(0.0);
            if c.live && now > 0.0 {
                // The Settings preview has no speed of its own to show.
                let now = if now < 100.0 { now * 5.0e6 } else { now };
                p.stext(pos2(track.max.x, y + 3.0), egui::Align2::RIGHT_CENTER, crate::model::format_speed(now), reg(12.0), pl().dm_dim);
            }
        }
        "belt" => {
            let bw = w - 30.0;
            let belt = Rect::from_min_size(pos2(x0, track.min.y), vec2(bw, h));
            p.rect_filled(belt, h / 2.0, STEEL);
            let mut x = x0 + (t * 24.0) % 10.0;
            while x < x0 + bw {
                p.circle_filled(pos2(x, belt.center().y), 1.5, SMOKE);
                x += 10.0;
            }
            let bin = Rect::from_min_max(pos2(x0 + bw + 4.0, track.max.y - ART_H + 4.0), track.max);
            p.rect_filled(bin, 3.0, trough());
            let inner = bin.shrink(2.0);
            p.rect_filled(Rect::from_min_max(pos2(inner.min.x, inner.max.y - inner.height() * frac), inner.max), 2.0, acc());
            for i in 0..6 {
                let bx = x0 + ((t * 20.0 + i as f32 * bw / 6.0) % bw);
                if bx < x0 + bw - 10.0 {
                    let r = Rect::from_min_size(pos2(bx, track.min.y - 9.0), vec2(9.0, 9.0));
                    p.rect_filled(r, 1.5, AMBER);
                    line(p, pos2(r.center().x, r.min.y), pos2(r.center().x, r.max.y), 1.0, Color32::from_rgb(146, 64, 14));
                }
            }
        }
        "bike" => {
            line(p, pos2(x0, ground), pos2(track.max.x, ground), 1.5, trough());
            line(p, pos2(x0, ground), pos2(head, ground), 3.0, acc());
            let bx = (head - 30.0).max(x0);
            let a = t * 10.0;
            let r = 5.0;
            wheel(p, pos2(bx + 4.0, ground - r), r, a);
            wheel(p, pos2(bx + 22.0, ground - r), r, a);
            let fr = Stroke::new(1.8_f32, acc());
            p.line_segment([pos2(bx + 4.0, ground - r), pos2(bx + 12.0, ground - r)], fr);
            p.line_segment([pos2(bx + 12.0, ground - r), pos2(bx + 18.0, ground - 14.0)], fr);
            p.line_segment([pos2(bx + 18.0, ground - 14.0), pos2(bx + 8.0, ground - 14.0)], fr);
            p.line_segment([pos2(bx + 8.0, ground - 14.0), pos2(bx + 4.0, ground - r)], fr);
            p.line_segment([pos2(bx + 18.0, ground - 14.0), pos2(bx + 22.0, ground - r)], fr);
            let body = Stroke::new(2.2_f32, LIGHT);
            p.line_segment([pos2(bx + 9.0, ground - 16.0), pos2(bx + 14.0, ground - 25.0)], body);
            p.line_segment([pos2(bx + 14.0, ground - 25.0), pos2(bx + 19.0, ground - 18.0)], body);
            p.line_segment([pos2(bx + 9.0, ground - 16.0), pos2(bx + 12.0 + a.cos() * 3.5, ground - r + a.sin() * 3.5)], body);
            p.circle_filled(pos2(bx + 15.0, ground - 28.0), 3.0, LIGHT);
        }
        "bird" => {
            let nest = Rect::from_min_max(pos2(track.max.x - 20.0, ground - 7.0), pos2(track.max.x, ground));
            p.rect_filled(nest, 2.0, trough());
            poly(p, vec![pos2(track.max.x - 22.0, ground - 7.0), pos2(track.max.x - 10.0, ground - 18.0), pos2(track.max.x + 2.0, ground - 7.0)], trough());
            let fx = (x0 + (w - 30.0) * frac).max(x0 + 8.0);
            let y = mid - 8.0 + (t * 3.0).sin() * 4.0;
            let mut x = x0;
            while x < fx - 8.0 {
                p.circle_filled(pos2(x, mid - 6.0 + ((x - x0) / 30.0).sin() * 2.0), 0.9, acc().gamma_multiply(0.7));
                x += 6.0;
            }
            let flap = (t * 14.0).sin() * 7.0;
            let wing = Stroke::new(2.2_f32, acc());
            p.line_segment([pos2(fx - 8.0, y - flap), pos2(fx, y)], wing);
            p.line_segment([pos2(fx, y), pos2(fx + 8.0, y - flap)], wing);
            p.circle_filled(pos2(fx, y + 1.0), 2.2, dark());
        }
        // "classic": stripes with a light sweep (the look before styles).
        _ => {
            base();
            let f = fill_bar(p, track, frac);
            if c.live && frac > 0.0 {
                p.rect_filled(f.expand(2.0), h / 2.0 + 2.0, acc2().gamma_multiply(0.18));
                let f = fill_bar(p, track, frac);
                stripes(p, f, t, 28.0);
                sweep(p, f, t);
            }
        }
    }
}
