//! How a running download looks on the phone: its card in the list, in the
//! look chosen in Settings (Layout), and the segments strip and table of its
//! window. Direct downloads show their connections' byte ranges, streams and
//! torrents their pieces.

use super::theme::mix;
use super::*;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Stroke};
use std::collections::VecDeque;

/// (key in ui.json, name, what it shows).
pub(crate) const LOOKS: &[(&str, &str, &str)] = &[
    ("pc", "PC style", "A small copy of the download window, with its connections"),
    ("fill", "Filling card", "The whole card is the progress bar"),
    ("ring", "Ring", "Each green arc is one connection"),
];

/// The file is looked at in this many equal cells.
pub(crate) const CELLS: usize = 120;
/// Up to this many parts are drawn as themselves; more as cells.
const MOST_LANES: usize = 32;

/// The look chosen (read again now and then).
pub(crate) fn look() -> &'static str {
    if let Some((t, v)) = CHOSEN.with(|s| s.get()) {
        if t.elapsed().as_millis() < 700 {
            return v;
        }
    }
    let saved = crate::model::ui_pref_str("phone_card", LOOKS[0].0);
    let v = LOOKS.iter().find(|l| l.0 == saved).unwrap_or(&LOOKS[0]).0;
    CHOSEN.with(|s| s.set(Some((Instant::now(), v))));
    v
}

thread_local! {
    static CHOSEN: std::cell::Cell<Option<(Instant, &'static str)>> = const { std::cell::Cell::new(None) };
}

/// Save a look; it shows at once.
pub(crate) fn choose(look: &str) {
    crate::model::ui_pref_set_str("phone_card", look);
    CHOSEN.with(|s| s.set(None));
}

/// One connection's part, or one piece of a stream.
#[derive(Clone, Default)]
pub(crate) struct Lane {
    from: f32,
    to: f32,
    fill: f32,
    done: u64,
    len: u64,
}

/// What a download is doing, looked at twice a second.
#[derive(Clone, Default)]
pub(crate) struct Flow {
    lanes: Vec<Lane>,
    /// The parts are pieces of a stream, not ranges of one connection each.
    stream: bool,
    /// A torrent's peers: name, bytes sent, speed.
    peers: Vec<(String, u64, f64)>,
    torrent: bool,
    /// Pieces here, and of how many (streams and torrents).
    pieces: Option<(usize, usize)>,
    connected: usize,
    /// How much of each cell is here.
    cells: Vec<f32>,
    pub(crate) hist: VecDeque<f64>,
    last: Option<f64>,
}

const HIST: usize = 48;

pub(crate) fn remember(hist: &mut VecDeque<f64>, speed: f64) {
    if hist.len() >= HIST {
        hist.pop_front();
    }
    hist.push_back(speed);
}

impl Flow {
    pub(crate) fn due(&self, now: f64) -> bool {
        self.last.is_none_or(|t| now - t >= 0.5 || now < t)
    }

    /// Take in the parts (first byte, last byte, bytes done), a stream
    /// helper's count, or a torrent's own report.
    pub(crate) fn take(&mut self, now: f64, parts: &[(u64, u64, u64)], frags: (u64, u64), torrent: Option<&serde_json::Value>, speed: f64) {
        self.last = Some(now);
        remember(&mut self.hist, speed);
        self.torrent = torrent.is_some();
        // A stream's pieces all begin at byte 0: they stand one after another.
        self.stream = parts.len() > 1 && parts.iter().all(|p| p.0 == parts[0].0);
        let total = parts.iter().map(|p| p.1 + 1).max().unwrap_or(1).max(1) as f64;
        let n = parts.len().max(1) as f32;
        self.lanes = parts
            .iter()
            .enumerate()
            .map(|(i, &(a, b, done))| {
                let len = (b + 1).saturating_sub(a).max(1);
                let done = done.min(len);
                let (from, to) = if self.stream { (i as f32 / n, (i + 1) as f32 / n) } else { ((a as f64 / total) as f32, ((b + 1) as f64 / total) as f32) };
                Lane { from, to, fill: (done as f64 / len as f64) as f32, done, len }
            })
            .collect();

        let mut cells = vec![0.0_f32; CELLS];
        self.peers.clear();
        self.pieces = None;
        if let Some(t) = torrent {
            if let Some(map) = t.get("map").and_then(|m| m.as_array()) {
                for (c, v) in cells.iter_mut().zip(map) {
                    *c = v.as_u64().unwrap_or(0) as f32 / 100.0;
                }
            }
            if let Some(p) = t.get("pieces").and_then(|p| p.as_array()) {
                let at = |i: usize| p.get(i).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                self.pieces = (at(1) > 0).then(|| (at(0), at(1)));
            }
            for p in t.get("list").and_then(|l| l.as_array()).into_iter().flatten() {
                let text = |i: usize| p.get(i).and_then(|v| v.as_str()).unwrap_or("");
                let name = if text(1).is_empty() { text(0) } else { text(1) };
                self.peers.push((name.to_string(), p.get(2).and_then(|v| v.as_u64()).unwrap_or(0), p.get(3).and_then(|v| v.as_f64()).unwrap_or(0.0)));
            }
            let n = |k: &str| t.get(k).and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            self.connected = n("seeds") + n("peers");
        } else if self.lanes.is_empty() && frags.1 > 0 {
            for (i, c) in cells.iter_mut().enumerate() {
                *c = (frags.0 as f32 / frags.1 as f32 * CELLS as f32 - i as f32).clamp(0.0, 1.0);
            }
            self.pieces = Some((frags.0 as usize, frags.1 as usize));
            self.connected = 1;
        } else {
            let size = 1.0 / CELLS as f32;
            for l in self.lanes.iter().filter(|l| l.fill > 0.0) {
                let end = l.from + (l.to - l.from) * l.fill;
                let last = ((end / size).ceil() as usize).min(CELLS);
                for (i, c) in cells.iter_mut().enumerate().take(last).skip((l.from / size) as usize) {
                    let a = i as f32 * size;
                    *c += ((end.min(a + size) - l.from.max(a)) / size).max(0.0);
                }
            }
            for c in &mut cells {
                // Rounding leaves a finished cell a hair short.
                *c = if *c > 0.995 { 1.0 } else { *c };
            }
            let begun = |l: &&Lane| l.done < l.len && (!self.stream || l.done > 0);
            self.connected = self.lanes.iter().filter(begun).count();
            if self.stream {
                self.pieces = Some((self.lanes.iter().filter(|l| l.done >= l.len).count(), self.lanes.len()));
            }
        }
        self.cells = cells;
    }

    pub(crate) fn connected(&self) -> usize {
        self.connected
    }

    /// The parts are drawn as themselves, each where it lies in the file.
    fn as_lanes(&self) -> bool {
        !self.torrent && (1..=MOST_LANES).contains(&self.lanes.len())
    }

    /// The table under the segments: a part's (or peer's) number, what it
    /// does and its colour, what it has, and its size (or the peer's speed).
    fn table(&self, live: bool) -> Vec<(usize, String, Color32, String, String)> {
        let size = crate::model::format_bytes;
        let some = |b: u64| if b > 0 { size(b) } else { String::new() };
        if self.torrent {
            let speed = |v: f64| if v > 0.0 { crate::model::format_speed(v) } else { "–".to_string() };
            return self.peers.iter().enumerate().map(|(i, (n, got, v))| (i + 1, n.clone(), pl().dm_txt, some(*got), speed(*v))).collect();
        }
        // A stream's hundreds of pieces: only those arriving now.
        let at_work = |l: &Lane| l.done > 0 && l.done < l.len;
        self.lanes
            .iter()
            .enumerate()
            .filter(|(_, l)| self.lanes.len() <= MOST_LANES || at_work(l))
            .map(|(i, l)| {
                let (word, color) = if l.done >= l.len {
                    ("Finished", crate::dm::DM_OK)
                } else if !live {
                    (if l.done > 0 { "Incomplete" } else { "Waiting" }, pl().dm_dim)
                } else if l.done > 0 {
                    ("Receiving Data", crate::dm::DM_OK)
                } else {
                    ("Connecting...", crate::dm::DM_YEL)
                };
                (i + 1, word.to_string(), color, some(l.done), if l.len > 1 { size(l.len) } else { String::new() })
            })
            .collect()
    }
}

/// Part Info's strip, as in the PC's progress window: green where the file
/// is here, amber for a connection with nothing yet.
pub(crate) fn part_strip(p: &egui::Painter, r: Rect, f: Option<&Flow>, live: bool) {
    let base = pl().dm_box_bd;
    p.rect_filled(r, CornerRadius::same(2), base);
    let Some(f) = f else { return };
    let green = crate::dm::DM_OK;
    let x = |v: f32| r.left() + r.width() * v;
    if f.as_lanes() {
        for l in &f.lanes {
            if l.done > 0 {
                p.rect_filled(Rect::from_min_max(pos2(x(l.from), r.top()), pos2(x(l.from + (l.to - l.from) * l.fill), r.bottom())), CornerRadius::same(1), green);
            } else if live {
                p.rect_filled(Rect::from_min_max(pos2(x(l.from), r.top()), pos2(x(l.to), r.bottom())), CornerRadius::same(1), crate::dm::DM_YEL);
            }
        }
    } else {
        for (i, c) in f.cells.iter().enumerate().filter(|(_, c)| **c > 0.0) {
            let (a, b) = (i as f32 / CELLS as f32, (i + 1) as f32 / CELLS as f32);
            p.rect_filled(Rect::from_min_max(pos2(x(a), r.top()), pos2(x(b), r.bottom())), CornerRadius::ZERO, mix(base, green, 0.25 + 0.75 * c));
        }
    }
}

pub(crate) const ROW: f32 = 23.0;
/// The table shows this many rows; the rest scroll.
pub(crate) const ROWS: usize = 4;

/// Part Info's table, `ROW * (ROWS + 1)` high: its titles, then the rows.
/// The scroll bar has its own lane at the right edge, clear of the numbers.
/// True while there is more to scroll to.
pub(crate) fn part_table(ui: &mut egui::Ui, r: Rect, f: &Flow, live: bool, id: u64) -> bool {
    const LANE: f32 = 14.0;
    let rows = f.table(live);
    let right = r.right() - LANE;
    let (c1, c3) = (r.left() + 24.0, right - 78.0);
    let font = FontId::proportional(12.0);
    let titles = if f.torrent { ["#", "Peer", "Downloaded", "Speed"] } else { ["#", "Status", "Downloaded", "Total"] };
    let p = ui.painter().clone();
    let y = r.top() + ROW / 2.0;
    for (x, align, t) in [(r.left(), Align2::LEFT_CENTER, titles[0]), (c1, Align2::LEFT_CENTER, titles[1]), (c3, Align2::RIGHT_CENTER, titles[2]), (right, Align2::RIGHT_CENTER, titles[3])] {
        p.text(pos2(x, y), align, t, font.clone(), pl().dm_lbl);
    }
    p.line_segment([pos2(r.left(), r.top() + ROW), pos2(right, r.top() + ROW)], Stroke::new(1.0_f32, pl().dm_line));

    let body = Rect::from_min_max(pos2(r.left(), r.top() + ROW), r.max);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("part_table", id)).max_rect(body));
    let out = egui::ScrollArea::vertical()
        .id_salt(("part_rows", id))
        .auto_shrink([false, false])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show_viewport(&mut child, |ui, seen| {
            ui.set_height(rows.len() as f32 * ROW);
            let p = ui.painter().clone();
            let top = ui.max_rect().top();
            let first = (seen.top() / ROW).max(0.0) as usize;
            for (i, (n, word, color, got, of)) in rows.iter().enumerate().skip(first).take(ROWS + 2) {
                let y = top + i as f32 * ROW + ROW / 2.0;
                p.text(pos2(r.left(), y), Align2::LEFT_CENTER, n.to_string(), font.clone(), pl().dm_lbl);
                // A peer's long name stops before the numbers.
                let q = p.with_clip_rect(p.clip_rect().intersect(Rect::from_x_y_ranges(c1..=c3 - 74.0, f32::MIN..=f32::MAX)));
                q.text(pos2(c1, y), Align2::LEFT_CENTER, word, font.clone(), *color);
                p.text(pos2(c3, y), Align2::RIGHT_CENTER, got, font.clone(), pl().dm_dim);
                p.text(pos2(right, y), Align2::RIGHT_CENTER, of, font.clone(), pl().dm_dim);
                if i + 1 < rows.len() {
                    p.line_segment([pos2(r.left(), y + ROW / 2.0), pos2(right, y + ROW / 2.0)], Stroke::new(1.0_f32, pl().dm_trough));
                }
            }
        });
    let (whole, shown) = (out.content_size.y, body.height());
    if whole <= shown + 1.0 {
        return false;
    }
    let h = (shown * shown / whole).max(18.0);
    let y = body.top() + (shown - h) * (out.state.offset.y / (whole - shown)).clamp(0.0, 1.0);
    p.rect_filled(Rect::from_min_size(pos2(r.right() - 4.0, y), vec2(4.0, h)), CornerRadius::same(2), wash(pl().dm_dim, 110));
    true
}

fn trough() -> Color32 {
    wash(pl().txt, 22)
}

/// The colour of what is arriving now: the accent, lighter.
fn bright() -> Color32 {
    mix(pl().primary, Color32::WHITE, 0.55)
}

/// A light running along the filled part, clipped to it.
fn shine(p: &egui::Painter, fill: Rect, t: f32, width: f32) {
    let go = fill.width() + width;
    if fill.width() < 3.0 {
        return;
    }
    // The same pace on short and long bars.
    let x = fill.left() - width + (t * 90.0) % go.max(90.0);
    let r = Rect::from_min_size(pos2(x, fill.top()), vec2(width, fill.height())).intersect(fill);
    if r.width() > 0.5 {
        p.rect_filled(r, CornerRadius::same(3), wash(bright(), 170));
    }
}

/// The whole file's bar. `frac` unknown: a short block slides along.
pub(crate) fn whole_bar(p: &egui::Painter, r: Rect, frac: Option<f32>, live: bool, moving: bool, t: f32) {
    let round = CornerRadius::same((r.height() / 2.0) as u8);
    p.rect_filled(r, round, trough());
    let color = if live { pl().primary } else { pl().dim };
    match frac {
        Some(f) if f > 0.0 => {
            let fill = Rect::from_min_size(r.min, vec2((r.width() * f.min(1.0)).max(r.height()), r.height()));
            p.rect_filled(fill, round, color);
            if live && moving {
                shine(p, fill, t, 26.0);
            }
        }
        None if live => {
            let w = r.width() * 0.25;
            p.rect_filled(Rect::from_min_size(pos2(r.left() + (t * 0.6).fract() * (r.width() - w), r.top()), vec2(w, r.height())), round, color);
        }
        _ => {}
    }
}

/// The recent speeds as a filled line.
pub(crate) fn graph(p: &egui::Painter, r: Rect, hist: &VecDeque<f64>, live: bool) {
    let color = if live { pl().primary } else { pl().dim };
    let top = hist.iter().copied().fold(0.0, f64::max) * 1.12;
    if hist.len() < 2 || top <= 0.0 {
        p.line_segment([r.left_bottom(), r.right_bottom()], Stroke::new(1.5_f32, wash(color, 120)));
        return;
    }
    // The newest at the right edge. A young one is stretched, so the line
    // spans the box within a few seconds.
    let step = r.width() / (hist.len().max(12) - 1) as f32;
    let x0 = r.right() - step * (hist.len() - 1) as f32;
    let pts: Vec<egui::Pos2> = hist.iter().enumerate().map(|(i, v)| pos2(x0 + i as f32 * step, r.bottom() - r.height() * (v / top) as f32)).collect();
    let mut mesh = egui::Mesh::default();
    for q in &pts {
        mesh.colored_vertex(*q, wash(color, 80));
        mesh.colored_vertex(pos2(q.x, r.bottom()), wash(color, 10));
    }
    for i in 0..pts.len() as u32 - 1 {
        let k = i * 2;
        mesh.add_triangle(k, k + 1, k + 2);
        mesh.add_triangle(k + 1, k + 2, k + 3);
    }
    p.add(egui::Shape::mesh(mesh));
    let head = pts[pts.len() - 1];
    p.add(egui::Shape::line(pts, Stroke::new(2.0_f32, color)));
    if live {
        p.circle_filled(head - vec2(2.0, 0.0), 3.0, bright());
    }
}

/// What a card shows.
pub(crate) struct Face<'a> {
    pub name: &'a str,
    pub frac: Option<f32>,
    /// "79.8 of 687 MB" (or what it is doing), its speed, the time left.
    pub amount: String,
    pub speed: String,
    pub left: String,
    pub flow: Option<&'a Flow>,
    pub live: bool,
    pub paused: bool,
    pub t: f32,
    /// What is behind the card (its corners are cut with it).
    pub behind: Color32,
    /// PC style: the connections under Part Info are shown.
    pub open: bool,
}

/// PC style's words that can be tapped.
pub(crate) struct Taps {
    pub parts: Rect,
    pub main: Rect,
    pub cancel: Rect,
}

/// PC style shows this many connections.
const CARD_ROWS: usize = 3;

pub(crate) fn card_height(look: &str, open: bool) -> f32 {
    match look {
        "fill" => 84.0,
        "ring" => 96.0,
        _ if open => 142.0 + 20.0 * CARD_ROWS as f32,
        _ => 136.0,
    }
}

/// Where the card's pause button goes (its middle).
pub(crate) fn button_at(look: &str, card: Rect) -> egui::Pos2 {
    pos2(card.right() - 24.0, if look == "ring" { card.center().y } else { card.top() + 25.0 })
}

fn percent(f: Option<f32>) -> String {
    f.map(|f| format!("{}%", (f * 100.0) as u32)).unwrap_or_default()
}

/// A card's face on its background; `inset` is kept free at the left (the
/// tick while selecting). PC style leaves room for the file's picture at
/// `tile_at` and tells where its words are.
pub(crate) fn card_face(ui: &egui::Ui, card: Rect, look: &str, inset: f32, c: &Face) -> Option<Taps> {
    let p = ui.painter();
    let (txt, dim) = (pl().txt, pl().dim);
    let left = card.left() + 14.0 + inset;
    let right = card.right() - 14.0;
    let room = button_at(look, card).x - 18.0;
    // One line with its middle at `y`; returns where it ends.
    let say = |x: f32, y: f32, text: &str, size: f32, color: Color32, width: f32| -> f32 {
        let g = phone::line(ui, text, size, color, width.max(10.0));
        let s = g.size();
        phone::put(p, pos2(x, y - s.y / 2.0), g, color);
        x + s.x
    };
    // Amount, speed and time left on one line.
    let facts = |left: f32, y: f32| {
        let font = FontId::proportional(13.0);
        let time = p.text(pos2(right, y), Align2::RIGHT_CENTER, &c.left, font.clone(), dim);
        let end = say(left, y, &c.amount, 13.0, dim, right - left - time.width() - if c.speed.is_empty() { 8.0 } else { 86.0 });
        if !c.speed.is_empty() {
            let g = p.layout_no_wrap(c.speed.clone(), font, txt);
            // In the middle, moved over when the sides leave no room there.
            let mid = ((left + right - g.size().x) / 2.0).max(end + 10.0).min(time.left() - 10.0 - g.size().x);
            p.galley(pos2(mid, y - g.size().y / 2.0), g, txt);
        }
    };
    match look {
        "fill" => {
            let base = mix(pl().surface, pl().primary, if c.live { 0.30 } else { 0.14 });
            let f = c.frac.unwrap_or(if c.live { 1.0 } else { 0.0 });
            let done = Rect::from_min_size(card.min, vec2(card.width() * f, card.height()));
            if done.width() > 0.5 {
                p.rect_filled(done, CornerRadius::ZERO, base);
                if c.live {
                    // Slanted stripes running to the right.
                    let q = p.with_clip_rect(done.intersect(p.clip_rect()));
                    let lit = mix(pl().surface, pl().primary, 0.42);
                    let (step, slant) = (30.0, 22.0);
                    let mut x = done.left() - step * 2.0 - slant + (c.t * 34.0) % step;
                    while x < done.right() {
                        let (a, b) = (card.top(), card.bottom());
                        q.add(egui::Shape::convex_polygon(vec![pos2(x + slant, a), pos2(x + slant + 14.0, a), pos2(x + 14.0, b), pos2(x, b)], lit, Stroke::NONE));
                        x += step;
                    }
                    if c.frac.is_some() {
                        p.vline(done.right(), card.y_range(), Stroke::new(2.0_f32, bright()));
                    }
                }
            }
            part_strip(p, Rect::from_min_max(pos2(card.left(), card.bottom() - 6.0), card.max), c.flow, c.live);
            round_corners(p, card, c.behind);
            let y = card.top() + 25.0;
            let pc = p.text(pos2(room, y), Align2::RIGHT_CENTER, percent(c.frac), crate::dm::semi(20.0), txt);
            say(left, y, c.name, 15.5, txt, pc.left() - 10.0 - left);
            facts(left, card.top() + 57.0);
        }
        "ring" => {
            let (mid, radius) = (pos2(left + 34.0, card.center().y), 30.0);
            ring(p, mid, radius, c);
            p.text(mid, Align2::CENTER_CENTER, percent(c.frac), crate::dm::semi(15.0), txt);
            let x = mid.x + radius + 18.0;
            let w = room - 4.0 - x;
            say(x, card.top() + 24.0, c.name, 15.5, txt, w);
            let big = if c.speed.is_empty() { if c.live { "–" } else { "Paused" } } else { &c.speed };
            say(x, card.top() + 48.0, big, 18.0, txt, w);
            let more = if c.left.is_empty() { c.amount.clone() } else { format!("{}  ·  {}", c.amount, c.left) };
            say(x, card.top() + 72.0, &more, 13.0, dim, w);
        }
        _ => {
            // The file's picture is at the left of these two lines.
            let x = tile_at(card).right() + 12.0;
            let title = if c.frac.is_some() { format!("{}-{}", percent(c.frac), c.name) } else { c.name.to_string() };
            say(x, card.top() + 24.0, &title, 15.5, txt, right - x);
            facts(x, card.top() + 46.0);
            let track = Rect::from_min_max(pos2(left, card.top() + 70.0), pos2(right, card.top() + 82.0));
            if c.frac.is_none() && c.live {
                whole_bar(p, track, None, true, true, c.t);
            } else {
                // The window's bar style, when it needs no room above it.
                let style = crate::bars::current();
                let style = if crate::bars::room(&style) > 0.0 { "classic" } else { style.as_str() };
                let hist: Vec<f64> = c.flow.map(|f| f.hist.iter().copied().collect()).unwrap_or_default();
                let best = hist.iter().copied().fold(0.0, f64::max);
                let speed = hist.last().filter(|_| best > 0.0).map_or(0.0, |v| (v / best) as f32);
                crate::bars::paint(p, track, c.frac.unwrap_or(0.0), style, &crate::bars::Ctx { t: c.t, live: c.live, speed, hist: &hist, parts: None });
            }
            // Part Info between the two bars, as in the window.
            use crate::dm::{dm_icon, DmIcon};
            let y = card.top() + 101.0;
            let font = FontId::proportional(13.0);
            let mark = Rect::from_center_size(pos2(left + 6.0, y), vec2(13.0, 13.0));
            dm_icon(p, mark, if c.open { DmIcon::ChevronUp } else { DmIcon::Chevron }, dim, 2.0);
            let (head, resume) = (if c.flow.is_some_and(|f| f.torrent) { "Peers" } else { "Part Info" }, c.paused);
            let parts = p.text(pos2(left + 18.0, y), Align2::LEFT_CENTER, head, font.clone(), dim).union(mark);
            let cancel = p.text(pos2(right, y), Align2::RIGHT_CENTER, "Cancel", font.clone(), dim);
            let main = p.text(pos2(cancel.left() - 22.0, y), Align2::RIGHT_CENTER, if resume { "Resume" } else { "Pause" }, font, txt);
            let icon = Rect::from_center_size(pos2(main.left() - 10.0, y), vec2(13.0, 13.0));
            dm_icon(p, icon, if resume { DmIcon::Play } else { DmIcon::Pause }, txt, 2.0);
            part_strip(p, Rect::from_min_max(pos2(left, card.top() + 117.0), pos2(right, card.top() + 123.0)), c.flow, c.live);
            if c.open {
                let mut rows = c.flow.map(|f| f.table(c.live)).unwrap_or_default();
                // Those at work first; the finished ones after them.
                rows.sort_by_key(|r| (r.1 == "Finished", r.0));
                let small = FontId::proportional(12.0);
                for i in 0..CARD_ROWS {
                    let y = card.top() + 142.0 + 20.0 * i as f32;
                    let Some((n, word, color, got, of)) = rows.get(i) else {
                        if i == 0 {
                            p.text(pos2(left, y), Align2::LEFT_CENTER, "Its connections show here while it runs", small.clone(), dim);
                        }
                        break;
                    };
                    p.text(pos2(left, y), Align2::LEFT_CENTER, n.to_string(), small.clone(), dim);
                    let q = p.with_clip_rect(p.clip_rect().intersect(Rect::from_x_y_ranges(left..=right - 150.0, f32::MIN..=f32::MAX)));
                    q.text(pos2(left + 22.0, y), Align2::LEFT_CENTER, word, small.clone(), *color);
                    p.text(pos2(right - 78.0, y), Align2::RIGHT_CENTER, got, small.clone(), dim);
                    p.text(pos2(right, y), Align2::RIGHT_CENTER, of, small.clone(), dim);
                    if i + 1 < CARD_ROWS.min(rows.len()) {
                        p.line_segment([pos2(left, y + 10.0), pos2(right, y + 10.0)], Stroke::new(1.0_f32, pl().dm_line));
                    }
                }
            }
            return Some(Taps { parts, main: main.union(icon), cancel });
        }
    }
    None
}

/// Where PC style keeps the file's icon or thumbnail.
pub(crate) fn tile_at(card: Rect) -> Rect {
    Rect::from_min_size(card.min + vec2(14.0, 13.0), vec2(44.0, 44.0))
}

/// Paint over the four corners, so what fills the card ends in its curve.
fn round_corners(p: &egui::Painter, r: Rect, behind: Color32) {
    let k = 16.0_f32;
    for (corner, sx, sy) in [(r.left_top(), 1.0, 1.0), (r.right_top(), -1.0, 1.0), (r.right_bottom(), -1.0, -1.0), (r.left_bottom(), 1.0, -1.0)] {
        let mid = corner + vec2(sx * k, sy * k);
        let mut m = egui::Mesh::default();
        // A hair outside, so no edge of the fill shines through.
        m.colored_vertex(corner - vec2(sx, sy), behind);
        for i in 0..=10u32 {
            let a = std::f32::consts::FRAC_PI_2 * i as f32 / 10.0;
            m.colored_vertex(mid - vec2(sx * a.sin() * k, sy * a.cos() * k), behind);
            if i > 0 {
                m.add_triangle(0, i, i + 1);
            }
        }
        // The slivers beside the corner point.
        let n = m.vertices.len() as u32;
        m.colored_vertex(corner + vec2(sx * k, -sy), behind);
        m.colored_vertex(corner + vec2(-sx, sy * k), behind);
        m.add_triangle(0, n, 1);
        m.add_triangle(0, 11, n + 1);
        p.add(egui::Shape::mesh(m));
    }
}

/// The segments as a ring, from the top around.
fn ring(p: &egui::Painter, mid: egui::Pos2, radius: f32, c: &Face) {
    let arc = |a: f32, b: f32, color: Color32| {
        if b - a > 0.001 {
            crate::dm::dm_arc(p, mid, radius, -90.0 + 360.0 * a, -90.0 + 360.0 * b, Stroke::new(6.0_f32, color));
        }
    };
    let (base, green) = (pl().dm_box_bd, crate::dm::DM_OK);
    match c.flow {
        Some(f) if f.as_lanes() && f.lanes.len() > 1 => {
            let gap = if f.lanes.len() > 16 { 0.004 } else { 0.014 };
            for l in &f.lanes {
                let to = (l.to - gap).max(l.from + 0.002);
                arc(l.from, to, if c.live && l.done == 0 { crate::dm::DM_YEL } else { base });
                arc(l.from, l.from + (to - l.from) * l.fill, green);
            }
        }
        Some(f) if !f.cells.is_empty() && !f.as_lanes() => {
            let n = (CELLS / 3) as f32;
            for (i, three) in f.cells.chunks(3).enumerate() {
                let share = three.iter().sum::<f32>() / 3.0;
                let color = if share > 0.0 { mix(base, green, 0.25 + 0.75 * share) } else { base };
                arc(i as f32 / n, (i + 1) as f32 / n, color);
            }
        }
        _ => {
            for i in 0..8 {
                let (a, b) = (i as f32 / 8.0, (i + 1) as f32 / 8.0);
                arc(a, b, base);
                arc(a, b.min(c.frac.unwrap_or(0.0)), green);
            }
        }
    }
}

/// A pretend download for the choices in Settings.
pub(crate) fn sample(t: f64) -> (Flow, f32) {
    let len = 90_000_000u64;
    let share = |i: u64, t: f64| ((t * (0.07 + 0.008 * ((i * 5) % 7) as f64) + 0.09 * ((i * 3) % 5) as f64) % 1.15).min(1.0);
    let at = |t: f64| -> Vec<(u64, u64, u64)> { (0..8).map(|i| (i * len, (i + 1) * len - 1, (share(i, t) * len as f64) as u64)).collect() };
    let speed = |t: f64| 2.0e6 + 6.0e5 * (t * 1.3).sin() + 3.0e5 * (t * 3.1).sin();
    let mut f = Flow::default();
    for k in (1..HIST).rev() {
        remember(&mut f.hist, speed(t - k as f64 * 0.5));
    }
    f.take(t - 0.5, &at(t - 0.5), (0, 0), None, speed(t - 0.5));
    let now = at(t);
    f.take(t, &now, (0, 0), None, speed(t));
    let done: u64 = now.iter().map(|p| p.2).sum();
    (f, (done as f64 / (8 * len) as f64) as f32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn connections_lie_where_their_bytes_are() {
        let mut f = Flow::default();
        f.take(1.0, &[(0, 499, 250), (500, 999, 0)], (0, 0), None, 10.0);
        assert!(f.due(1.6) && !f.due(1.2));
        f.take(2.0, &[(0, 499, 500), (500, 999, 100)], (0, 0), None, 10.0);
        assert!(f.as_lanes() && !f.stream);
        assert_eq!(f.connected(), 1, "one part is finished");
        assert_eq!((f.lanes[1].from, f.lanes[1].to), (0.5, 1.0));
        assert_eq!((f.cells[0], f.cells[59], f.cells[60], f.cells[CELLS - 1]), (1.0, 1.0, 1.0, 0.0));
        let words: Vec<String> = f.table(true).into_iter().map(|r| r.1).collect();
        assert_eq!(words, ["Finished", "Receiving Data"]);
        assert_eq!(f.table(false)[1].1, "Incomplete");
    }

    #[test]
    fn stream_pieces_stand_in_a_row() {
        let parts: Vec<(u64, u64, u64)> = (0..240).map(|i| (0, 99, if i < 120 { 100 } else if i < 124 { 50 } else { 0 })).collect();
        let mut f = Flow::default();
        f.take(1.0, &parts, (0, 0), None, 1.0);
        assert!(f.stream && !f.as_lanes());
        assert_eq!((f.connected(), f.pieces), (4, Some((120, 240))));
        assert_eq!((f.cells[0], f.cells[59], f.cells[119]), (1.0, 1.0, 0.0));
        assert!((f.cells[60] - 0.5).abs() < 0.01);
        assert_eq!(f.table(true).len(), 4, "only the pieces at work are listed");
        f.take(2.0, &[], (30, 60), None, 1.0);
        assert_eq!((f.cells[59], f.cells[60]), (1.0, 0.0), "a helper's count");
    }

    #[test]
    fn torrents_show_pieces_and_peers() {
        let mut map = vec![0u64; CELLS];
        map[3] = 100;
        let t = serde_json::json!({ "map": map, "pieces": [5, 600], "seeds": 2, "peers": 3, "list": [["1.2.3.4:1", "qBittorrent", 1000, 50.0], ["5.6.7.8:1", "", 0, 0.0]] });
        let mut f = Flow::default();
        f.take(1.0, &[], (0, 0), Some(&t), 1.0);
        assert_eq!((f.cells[3], f.cells[4]), (1.0, 0.0));
        assert_eq!((f.connected(), f.pieces), (5, Some((5, 600))));
        let rows = f.table(true);
        assert_eq!((rows[0].1.as_str(), rows[1].1.as_str()), ("qBittorrent", "5.6.7.8:1"));
    }

    #[test]
    fn every_look_paints() {
        let ctx = egui::Context::default();
        // The app's own font names, on egui's built-in fonts.
        let mut fonts = egui::FontDefinitions::default();
        let plain = fonts.families[&egui::FontFamily::Proportional].clone();
        for name in ["segoe", "popup-semibold", crate::fonts::FONT_ICON] {
            fonts.families.insert(egui::FontFamily::Name(name.into()), plain.clone());
        }
        ctx.set_fonts(fonts);
        let (f, frac) = sample(20.0);
        assert!((0.0..=1.0).contains(&frac));
        let _ = ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                for (k, _, _) in LOOKS {
                    let r = Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, card_height(k, true)));
                    for (flow, frac, live) in [(Some(&f), Some(frac), true), (None, None, true), (None, Some(0.0), false)] {
                        let face = Face { name: "a.mp4", frac, amount: "1 of 2 MB".into(), speed: String::new(), left: String::new(), flow, live, paused: !live, t: 20.0, behind: Color32::BLACK, open: true };
                        assert_eq!(card_face(ui, r, k, 0.0, &face).is_some(), *k == "pc");
                    }
                }
                part_strip(ui.painter(), Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, 6.0)), Some(&f), true);
                assert!(part_table(ui, Rect::from_min_size(pos2(0.0, 0.0), vec2(320.0, ROW * (ROWS + 1) as f32)), &f, true, 1), "8 parts: 4 shown, the rest scroll");
            });
        });
    }
}
