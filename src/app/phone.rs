//! The phone layout: what the main window draws on Android (and on the
//! desktop with `DOWNLOAD_CRAFT_PHONE=1`, to check it in a narrow window).
//!
//! Made for a thumb and a narrow screen, not a mouse:
//! - a bottom bar of four places: Downloads, Browser (the app's own browser
//!   on Android), Queues and Settings;
//! - Downloads: a top bar with the name, a live summary, Search and ⋮ (sort,
//!   Pause all, Resume all, Select, Clear finished, the folder); a transfer
//!   card (the speed of everything, Pause all / Resume all, one bar for all,
//!   "3 downloading · 1 paused · 925 MB of 11 GB · about 29 min left", free
//!   space and the network); filter chips; the downloads as cards with one
//!   round button for the obvious action (pause, resume, retry, open);
//! - a long press starts selecting (check circles, "N selected", Select all,
//!   Resume / Pause / Delete at the bottom);
//! - tapping a card opens its sheet: its figures, the bar of its
//!   connections, its address (a tap copies it), Open / Share / Folder and
//!   every action;
//! - "Add link" floats at the bottom right and opens the add sheet: the link
//!   with Paste, a YouTube video's quality chips, the folder (Change), a
//!   .torrent file, Later / Download;
//! - Queues: the main queue and the named ones with Start / Stop, how many
//!   at a time, and their start and stop times.
//!
//! Sheets slide up from the bottom over a dimmed list; Back or a tap on the
//! dim area closes them. Everything reuses the desktop's own code paths
//! (`commit_add`, `do_row_act`, the queues' commands), so downloads behave
//! exactly as there.

use super::phone_flow::{self, Flow};
use super::*;
use std::collections::HashMap;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind};

/// The phone layout is on: always on Android; on the desktop only for
/// checks (`DOWNLOAD_CRAFT_PHONE=1`).
pub(crate) fn phone_mode() -> bool {
    if cfg!(target_os = "android") {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DOWNLOAD_CRAFT_PHONE").is_some_and(|v| v != "0"))
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PhoneFilter {
    #[default]
    All,
    Active,
    /// Paused or failed.
    Unfinished,
    Done,
    Kind(&'static str),
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PhoneTab {
    #[default]
    Downloads,
    Queues,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PhoneSort {
    #[default]
    Newest,
    Oldest,
    Name,
    Size,
}

/// A list picture: being fetched, ready, or not to be had.
enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    Missing,
}

/// The picture to show for a download: its own, else YouTube's by video id.
fn thumb_url(d: &DownloadItem) -> Option<String> {
    let t = d.thumb.trim();
    if t.starts_with("http://") || t.starts_with("https://") {
        return Some(t.to_string());
    }
    let link = if is_youtube_video_link(&d.url) { d.url.clone() } else { d.page() };
    if is_youtube_video_link(&link) {
        return crate::engine::youtube_id(&link).map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"));
    }
    None
}

/// Fetches and shrinks a picture (kept on disk, so a restart shows it at once).
pub(crate) async fn fetch_thumb(url: String, referer: String) -> Option<egui::ColorImage> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    url.hash(&mut h);
    let file = crate::model::config_dir().map(|d| d.join("thumbs").join(format!("{:016x}.png", h.finish())));
    let bytes = match file.as_ref().and_then(|f| std::fs::read(f).ok()) {
        Some(b) => b,
        None => {
            let client = reqwest::Client::builder().timeout(std::time::Duration::from_secs(20)).build().ok()?;
            let mut ask = client.get(&url).header(reqwest::header::USER_AGENT, crate::engine::BROWSER_USER_AGENT);
            if referer.starts_with("http") {
                ask = ask.header(reqwest::header::REFERER, referer);
            }
            let answer = ask.send().await.ok()?;
            if !answer.status().is_success() {
                return None;
            }
            let raw = answer.bytes().await.ok()?;
            if raw.len() > 8 * 1024 * 1024 {
                return None;
            }
            let img = image::load_from_memory(&raw).ok()?.thumbnail(240, 240);
            let mut png = Vec::new();
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).ok()?;
            if let Some(f) = &file {
                let _ = std::fs::create_dir_all(f.parent()?);
                let _ = std::fs::write(f, &png);
            }
            png
        }
    };
    let img = image::load_from_memory(&bytes).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

/// Paints a picture over the whole tile: its longer side is cropped.
pub(crate) fn cover(p: &egui::Painter, tex: &egui::TextureHandle, tile: Rect) {
    let [w, h] = tex.size();
    let (w, h) = (w as f32, h as f32);
    let tile_ratio = tile.width() / tile.height();
    let uv = if w / h > tile_ratio {
        let keep = (h * tile_ratio) / w;
        Rect::from_min_max(pos2((1.0 - keep) / 2.0, 0.0), pos2((1.0 + keep) / 2.0, 1.0))
    } else {
        let keep = (w / tile_ratio) / h;
        Rect::from_min_max(pos2(0.0, (1.0 - keep) / 2.0), pos2(1.0, (1.0 + keep) / 2.0))
    };
    let round = if tile.height() < 32.0 { 5 } else { 12 };
    p.add(egui::epaint::RectShape::filled(tile, CornerRadius::same(round), Color32::WHITE).with_texture(tex.id(), uv));
}

#[derive(Default)]
pub(crate) struct Phone {
    /// A playlist waiting to be picked from (phone_more.rs).
    pub(crate) list: Option<phone_more::PhoneList>,
    /// "Only a part" is open in the Add sheet.
    part: bool,
    /// When `phone_only_tick` last ran.
    pub(crate) ticked: Option<Instant>,
    /// Finished files being copied to a card or USB drive (to_card.rs).
    pub(crate) to_card: std::collections::HashSet<u64>,
    pub(crate) to_card_rx: Option<std::sync::mpsc::Receiver<(u64, Result<String, String>)>>,
    /// The "PC & phone" sheet is up, and its pairing fields.
    pcs: bool,
    pair_addr: String,
    pair_code: String,
    pair_msg: String,
    pair_rx: Option<std::sync::mpsc::Receiver<Result<String, String>>>,
    found: Vec<(String, String)>,
    find_rx: Option<std::sync::mpsc::Receiver<Vec<(String, String)>>>,
    finding_done: bool,
    renaming: Option<(String, String)>,
    my_name: Option<String>,
    /// List pictures by address, and where fetched ones arrive.
    thumbs: HashMap<String, Thumb>,
    thumb_rx: Option<std::sync::mpsc::Receiver<(String, Option<egui::ColorImage>)>>,
    thumb_tx: Option<std::sync::mpsc::Sender<(String, Option<egui::ColorImage>)>>,
    tab: PhoneTab,
    /// What each running download's connections do, and all speeds together.
    flows: HashMap<u64, Flow>,
    /// Whether Android was told the light look is on.
    told_light: Option<bool>,
    filter: PhoneFilter,
    /// The pages' place, in pages (1.5 = half way from the second to the
    /// third), and the tab it was last heading for.
    page_pos: f32,
    /// Conversions with a percentage: when and at how much each was first
    /// seen, and when it last moved and to how much.
    pub(crate) conv: HashMap<u64, (std::time::Instant, u32, std::time::Instant, u32)>,
    page_was: (PhoneFilter, usize),
    /// A sideways drag of the pages: where the finger was when it began.
    page_drag: Option<f32>,
    sort: PhoneSort,
    searching: bool,
    search: String,
    /// The add sheet is up.
    pub(super) adding: bool,
    add_link: String,
    add_name: String,
    add_error: String,
    /// The folder picked in the add sheet (empty = the usual one).
    add_folder: String,
    /// The folder another app asked for: files go straight into it, not into
    /// a "Video" or "Music" folder inside it.
    pub(super) asked_folder: String,
    /// What another app sent along with a link: link, Referer, cookies, headers.
    add_from: Option<(String, String, String, std::collections::BTreeMap<String, String>)>,
    /// The download whose sheet is up.
    open: Option<u64>,
    /// Its full list of actions is up (⋮ in the download window), and that
    /// window's tab and its log's last lines (read once a second).
    more: bool,
    win_tab: u8,
    /// Part Info unfolded: in the window, and on the PC style cards.
    parts_open: Option<bool>,
    card_parts: Option<bool>,
    log_tail: Option<(u64, Instant, Vec<String>)>,
    /// Asked "Delete the file too?" for this download.
    confirm_delete: Option<u64>,
    /// When the open sheet appeared (its slide-in).
    pub(super) sheet_since: f64,
    /// Put the cursor in the add sheet's link box once it is drawn.
    focus_link: bool,
    /// The ⋮ menu's sheet is up.
    menu: bool,
    /// Selecting downloads (a long press started it) and the picked ones.
    selecting: bool,
    picked: std::collections::BTreeSet<u64>,
    /// "Delete the files too?" for the picked downloads.
    confirm_bulk: bool,
    /// A short note at the bottom ("Link copied"), until this time.
    toast: Option<(String, f64)>,
    /// Downloads seen unfinished in this run (a notice when they finish).
    pub(crate) seen_running: std::collections::HashSet<u64>,
    /// Downloads paused because the phone left Wi-Fi ("Wi-Fi only"), and
    /// when the network was last looked at.
    wifi_held: std::collections::BTreeSet<u64>,
    wifi_checked: Option<Instant>,
    /// The speed limit's sheet is up, and "Clear" was tapped once (when).
    limits: bool,
    clear_asked: Option<f64>,
    /// The copied link already taken, and since when a new one waits.
    link_used: String,
    link_since: Option<f64>,
    /// The Add button slides away while the list goes down: where the open
    /// page's list was, and whether the button is away.
    list_at: f32,
    fab_away: bool,
    /// The list is being pulled down to try failed downloads again: how far
    /// (None = this touch is not a pull).
    pull: Option<f32>,
    /// Where the finger was when the list stood at its top: the pull is
    /// counted from there (None = the list is still scrolled down).
    pull_from: Option<egui::Pos2>,
    /// How far the list stands down: the finger's way, then back up.
    pull_gap: f32,
    /// The name of a new queue being typed.
    new_queue: String,
    /// The card a long press already picked (until the finger lifts).
    held_fired: Option<u64>,
    /// Downloads that ran in this session, and those whose "try it on your
    /// PC" card was closed or used.
    ran: std::collections::HashSet<u64>,
    pc_tip_done: std::collections::HashSet<u64>,
    /// Forgotten pairings put off with "Not now" (their keys).
    pair_later: std::collections::HashSet<String>,
    pc_tip_told: std::collections::HashSet<u64>,
}

/// Sizes (points). One place, so the layout stays consistent.
const PAD: f32 = 16.0;
const TOP_H: f32 = 64.0;
const NAV_H: f32 = 76.0;
const CARD_R: u8 = 16;
const TILE: f32 = 44.0;
const ACT: f32 = 44.0;

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "Image" => "Pictures",
        "Music" => "Music",
        "Video" => "Videos",
        "Document" => "Documents",
        "Compressed" => "Archives",
        "Apps" => "Apps",
        _ => "Other",
    }
}

fn matches(f: PhoneFilter, d: &DownloadItem) -> bool {
    match f {
        PhoneFilter::All => true,
        PhoneFilter::Active => matches!(d.status, Status::Downloading | Status::Queued),
        PhoneFilter::Done => matches!(d.status, Status::Completed),
        PhoneFilter::Unfinished => matches!(d.status, Status::Paused | Status::Failed(_)),
        PhoneFilter::Kind(k) => d.category() == k,
    }
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Laid-out text for the phone screens: egui's own galley, or lines for the
/// shaper (Bengali, Hindi, Arabic... egui would draw those letter by letter).
#[derive(Clone)]
pub(super) enum Txt {
    G(std::sync::Arc<egui::Galley>),
    S { lines: Vec<String>, font: FontId, size: egui::Vec2, lh: f32 },
}

impl Txt {
    pub(super) fn size(&self) -> egui::Vec2 {
        match self {
            Txt::G(g) => g.size(),
            Txt::S { size, .. } => *size,
        }
    }
}

impl From<std::sync::Arc<egui::Galley>> for Txt {
    fn from(g: std::sync::Arc<egui::Galley>) -> Self {
        Txt::G(g)
    }
}

/// Paints laid-out text with its top-left at `pos`.
pub(super) fn put(p: &egui::Painter, pos: egui::Pos2, t: impl Into<Txt>, color: Color32) {
    match t.into() {
        Txt::G(g) => p.galley(pos, g, color),
        Txt::S { lines, font, lh, .. } => {
            for (i, l) in lines.iter().enumerate() {
                crate::shaped::paint(p, pos2(pos.x, pos.y + lh * i as f32), l, &font, color, None);
            }
        }
    }
}

/// Shaped text in at most `rows` lines no wider than `width`, "…" on the last.
fn shaped_lines(ui: &egui::Ui, text: &str, size: f32, width: f32, rows: usize) -> Txt {
    let p = ui.painter();
    let font = FontId::proportional(size);
    let width = width.max(10.0);
    let fits = |s: &str| crate::shaped::measure(p, s, &font, None).x <= width;
    let mut lines = if rows <= 1 { vec![text.to_string()] } else { crate::shaped::wrap_lines(p, text, &font, width) };
    let cut = lines.len() > rows || lines.iter().any(|l| !fits(l));
    lines.truncate(rows.max(1));
    if cut {
        // Lines wider than the room (one long word) and the last line: cut.
        for (i, l) in lines.iter_mut().enumerate() {
            let last = i + 1 == rows.max(1);
            if fits(l) && !last {
                continue;
            }
            if fits(l) && !cut {
                continue;
            }
            let mut chars: Vec<char> = l.chars().collect();
            while !chars.is_empty() && !fits(&format!("{}…", chars.iter().collect::<String>())) {
                chars.pop();
            }
            *l = format!("{}…", chars.iter().collect::<String>());
        }
    }
    let lh = crate::shaped::measure(p, "Ag", &font, None).y.max(size * 1.2);
    let w = lines.iter().map(|l| crate::shaped::measure(p, l, &font, None).x).fold(0.0_f32, f32::max);
    Txt::S { size: vec2(w, lh * lines.len() as f32), lines, font, lh }
}

/// One line of text cut with "…" to `width`.
pub(super) fn line(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32) -> Txt {
    if crate::shaped::needs_shaping(text) {
        crate::fonts::ensure_text(ui.ctx(), text);
        return shaped_lines(ui, text, size, width, 1);
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    Txt::G(ui.painter().layout_job(job))
}

/// Text that wraps to at most `rows` lines.
/// How a paired computer stands, in words (`None` = nothing to say).
fn link_text(l: crate::sendto::Link) -> Option<&'static str> {
    use crate::sendto::Link::*;
    match l {
        Connected => Some("Connected"),
        Away => Some("Not reachable now"),
        Forgotten => Some("Pair it again"),
        Unknown => None,
    }
}

fn link_color(l: crate::sendto::Link) -> Color32 {
    use crate::sendto::Link::*;
    match l {
        Connected => Color32::from_rgb(0x22, 0xC5, 0x5E),
        Forgotten => Color32::from_rgb(0xEF, 0x44, 0x44),
        _ => pl().dim,
    }
}

pub(super) fn wrapped(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32, rows: usize) -> Txt {
    if crate::shaped::needs_shaping(text) {
        crate::fonts::ensure_text(ui.ctx(), text);
        return shaped_lines(ui, text, size, width, rows);
    }
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(size), color, width.max(10.0));
    job.wrap.max_rows = rows;
    // Whole words on several rows ("unfi nished" read badly); one row may cut.
    job.wrap.break_anywhere = rows <= 1;
    job.wrap.overflow_character = Some('…');
    Txt::G(ui.painter().layout_job(job))
}

#[derive(Clone, Copy)]
pub(super) enum Glyph {
    Plus,
    Minus,
    Search,
    Settings,
    Close,
    Pause,
    Play,
    Retry,
    Check,
    Trash,
    Folder,
    Link,
    More,
    Open,
    Share,
    Globe,
    Queue,
    Download,
    Paste,
    Clock,
    Select,
    Limit,
    Devices,
    Clear,
}

/// The small icon before a tab's name.
fn tab_icon(p: &egui::Painter, r: Rect, f: PhoneFilter, c: Color32) {
    let s = r.width() / 24.0;
    let m = |x: f32, y: f32| pos2(r.left() + x * s, r.top() + y * s);
    let st = Stroke::new(1.4_f32, c);
    let frame = |x0: f32, y0: f32, x1: f32, y1: f32| {
        p.rect_stroke(Rect::from_min_max(m(x0, y0), m(x1, y1)), CornerRadius::same(2), st, StrokeKind::Middle);
    };
    match f {
        PhoneFilter::All => {
            for y in [6.0, 12.0, 18.0] {
                p.line_segment([m(8.0, y), m(22.0, y)], st);
                p.circle_filled(m(3.0, y), 1.1, c);
            }
        }
        PhoneFilter::Active => {
            p.line_segment([m(12.0, 3.0), m(12.0, 15.0)], st);
            p.add(egui::Shape::line(vec![m(6.5, 10.0), m(12.0, 15.5), m(17.5, 10.0)], st));
            p.line_segment([m(4.0, 21.0), m(20.0, 21.0)], st);
        }
        PhoneFilter::Unfinished => {
            p.circle_stroke(m(12.0, 12.0), 9.5 * s, st);
            p.line_segment([m(9.5, 8.5), m(9.5, 15.5)], st);
            p.line_segment([m(14.5, 8.5), m(14.5, 15.5)], st);
        }
        PhoneFilter::Done => {
            p.circle_stroke(m(12.0, 12.0), 9.5 * s, st);
            p.add(egui::Shape::line(vec![m(7.5, 12.5), m(11.0, 15.8), m(16.5, 9.0)], st));
        }
        PhoneFilter::Kind("Video") => {
            frame(2.0, 4.0, 22.0, 20.0);
            p.add(egui::Shape::convex_polygon(vec![m(9.5, 8.0), m(16.0, 12.0), m(9.5, 16.0)], c, Stroke::NONE));
        }
        PhoneFilter::Kind("Music") => {
            p.circle_stroke(m(7.0, 18.0), 3.2 * s, st);
            p.circle_stroke(m(18.0, 16.0), 3.2 * s, st);
            p.add(egui::Shape::line(vec![m(10.2, 18.0), m(10.2, 5.5), m(21.2, 3.5), m(21.2, 16.0)], st));
        }
        PhoneFilter::Kind("Image") => {
            frame(2.0, 4.0, 22.0, 20.0);
            p.circle_filled(m(8.0, 9.5), 1.4, c);
            p.add(egui::Shape::line(vec![m(4.0, 19.0), m(14.5, 11.0), m(21.0, 17.0)], st));
        }
        PhoneFilter::Kind("Compressed") => {
            frame(2.0, 3.0, 22.0, 9.0);
            frame(4.0, 9.0, 20.0, 21.0);
            p.line_segment([m(10.0, 13.5), m(14.0, 13.5)], st);
        }
        PhoneFilter::Kind("Apps") => {
            for (x, y) in [(3.0, 3.0), (14.0, 3.0), (3.0, 14.0), (14.0, 14.0)] {
                frame(x, y, x + 7.0, y + 7.0);
            }
        }
        PhoneFilter::Kind(_) => dm_icon(p, r, DmIcon::Doc, c, 2.0),
    }
}

/// Small line icons drawn to the 24-unit grid of `dm_icon`.
pub(super) fn glyph(p: &egui::Painter, r: Rect, g: Glyph, c: Color32) {
    let s = r.width().min(r.height()) / 24.0;
    let o = r.center() - vec2(12.0 * s, 12.0 * s);
    let m = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let st = Stroke::new((2.0 * s).max(1.2), c);
    let seg = |a: (f32, f32), b: (f32, f32)| p.line_segment([m(a.0, a.1), m(b.0, b.1)], st);
    let sq = Rect::from_center_size(r.center(), vec2(20.0 * s, 20.0 * s));
    match g {
        Glyph::Plus => {
            seg((12.0, 5.0), (12.0, 19.0));
            seg((5.0, 12.0), (19.0, 12.0));
        }
        Glyph::Minus => {
            seg((5.0, 12.0), (19.0, 12.0));
        }
        Glyph::Search => {
            p.circle_stroke(m(10.5, 10.5), 6.0 * s, st);
            seg((15.0, 15.0), (20.0, 20.0));
        }
        Glyph::Settings => dm_icon(p, sq, DmIcon::Settings, c, 2.0),
        Glyph::Close => {
            seg((6.0, 6.0), (18.0, 18.0));
            seg((18.0, 6.0), (6.0, 18.0));
        }
        Glyph::Pause => {
            seg((9.0, 6.0), (9.0, 18.0));
            seg((15.0, 6.0), (15.0, 18.0));
        }
        Glyph::Play => {
            p.add(egui::Shape::convex_polygon(vec![m(8.0, 5.5), m(19.0, 12.0), m(8.0, 18.5)], c, Stroke::NONE));
        }
        Glyph::Retry => dm_icon(p, sq, DmIcon::Refresh, c, 2.0),
        Glyph::Check => {
            seg((5.0, 12.5), (10.0, 17.5));
            seg((10.0, 17.5), (19.0, 7.0));
        }
        Glyph::Trash => {
            seg((5.0, 7.0), (19.0, 7.0));
            seg((10.0, 4.5), (14.0, 4.5));
            seg((7.0, 7.0), (8.0, 19.5));
            seg((8.0, 19.5), (16.0, 19.5));
            seg((16.0, 19.5), (17.0, 7.0));
        }
        Glyph::Folder => dm_icon(p, sq, DmIcon::Folder, c, 2.0),
        Glyph::Link => {
            p.circle_stroke(m(9.0, 15.0), 4.0 * s, st);
            p.circle_stroke(m(15.0, 9.0), 4.0 * s, st);
            seg((10.5, 13.5), (13.5, 10.5));
        }
        Glyph::More => {
            for y in [6.0, 12.0, 18.0] {
                p.circle_filled(m(12.0, y), 1.8 * s, c);
            }
        }
        Glyph::Open => {
            // A box with an arrow leaving it.
            seg((10.0, 5.0), (5.0, 5.0));
            seg((5.0, 5.0), (5.0, 19.0));
            seg((5.0, 19.0), (19.0, 19.0));
            seg((19.0, 19.0), (19.0, 14.0));
            seg((12.0, 12.0), (19.0, 5.0));
            seg((14.0, 5.0), (19.0, 5.0));
            seg((19.0, 5.0), (19.0, 10.0));
        }
        Glyph::Share => {
            p.circle_stroke(m(17.0, 6.0), 2.6 * s, st);
            p.circle_stroke(m(7.0, 12.0), 2.6 * s, st);
            p.circle_stroke(m(17.0, 18.0), 2.6 * s, st);
            seg((9.3, 10.8), (14.7, 7.2));
            seg((9.3, 13.2), (14.7, 16.8));
        }
        Glyph::Globe => {
            p.circle_stroke(m(12.0, 12.0), 8.0 * s, st);
            seg((4.0, 12.0), (20.0, 12.0));
            p.add(egui::Shape::ellipse_stroke(m(12.0, 12.0), vec2(3.6 * s, 8.0 * s), st));
        }
        Glyph::Queue => {
            seg((5.0, 7.0), (19.0, 7.0));
            seg((5.0, 12.0), (19.0, 12.0));
            seg((5.0, 17.0), (13.0, 17.0));
            p.add(egui::Shape::convex_polygon(vec![m(16.0, 14.5), m(20.0, 17.0), m(16.0, 19.5)], c, Stroke::NONE));
        }
        Glyph::Download => {
            seg((12.0, 4.0), (12.0, 15.0));
            seg((7.0, 10.5), (12.0, 15.5));
            seg((17.0, 10.5), (12.0, 15.5));
            seg((5.0, 19.5), (19.0, 19.5));
        }
        Glyph::Paste => {
            p.rect_stroke(Rect::from_min_max(m(6.0, 6.0), m(18.0, 20.0)), CornerRadius::same((2.0 * s) as u8), st, StrokeKind::Middle);
            p.rect_filled(Rect::from_min_max(m(9.0, 4.0), m(15.0, 8.0)), CornerRadius::same((1.0 * s) as u8), c);
        }
        Glyph::Clock => {
            p.circle_stroke(m(12.0, 12.0), 8.0 * s, st);
            seg((12.0, 7.5), (12.0, 12.0));
            seg((12.0, 12.0), (15.5, 14.0));
        }
        Glyph::Select | Glyph::Limit | Glyph::Devices | Glyph::Clear => {
            let ch = match g {
                Glyph::Select => "\u{e92d}",
                Glyph::Limit => "\u{e9e4}",
                Glyph::Devices => "\u{e1b1}",
                _ => "\u{e0b8}",
            };
            p.text(r.center(), Align2::CENTER_CENTER, ch, FontId::new(24.0 * s, egui::FontFamily::Name(crate::fonts::FONT_ICON.into())), c);
        }
    }
}

/// The Add button's mark: a chain link with a small plus. `t` runs 0 to 1
/// through its motion (the halves part, snap together, the plus pops in);
/// at 1 it is at rest.
fn link_mark(p: &egui::Painter, mid: egui::Pos2, s: f32, t: f32, c: Color32) {
    let ease = |x: f32| {
        let x = x.clamp(0.0, 1.0);
        x * x * (3.0 - 2.0 * x)
    };
    let gap = 5.0 * (ease(t / 0.2) - ease((t - 0.2) / 0.22));
    let joined = 1.0 - (gap / 1.5).min(1.0);
    let plus = if t < 0.12 {
        1.0 - t / 0.12
    } else {
        let x = ((t - 0.46) / 0.22).clamp(0.0, 1.0);
        if x == 0.0 { 0.0 } else { 1.0 + 2.2 * (x - 1.0).powi(3) + 1.2 * (x - 1.0).powi(2) }
    };
    let m = |x: f32, y: f32| mid + vec2((x - 12.6) * s, (y - 12.6) * s);
    let st = Stroke::new(1.9 * s, c);
    let seg = |a: (f32, f32), b: (f32, f32)| {
        p.line_segment([m(a.0, a.1), m(b.0, b.1)], st);
        for q in [a, b] {
            p.circle_filled(m(q.0, q.1), 0.95 * s, c);
        }
    };
    let g = gap * 0.62;
    crate::dm::dm_arc(p, m(7.0 - g, 12.0), 4.0 * s, 90.0, 270.0, st);
    seg((7.0 - g, 8.0), (10.4 - g, 8.0));
    seg((7.0 - g, 16.0), (10.4 - g, 16.0));
    crate::dm::dm_arc(p, m(17.0 + g, 12.0), 4.0 * s, -90.0, 0.0, st);
    seg((13.6 + g, 8.0), (17.0 + g, 8.0));
    if joined > 0.0 {
        seg((12.0 - 3.6 * joined, 12.0), (12.0 + 3.6 * joined, 12.0));
    }
    if plus > 0.05 {
        let q = 3.0 * plus;
        seg((18.6 - q, 17.6), (18.6 + q, 17.6));
        seg((18.6, 17.6 - q), (18.6, 17.6 + q));
    }
}

/// What the home page's tools do.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Tool {
    Pause,
    Resume,
    Select,
    Limit,
    Remote,
    Clear,
}

/// The tools worth showing now, the most useful first: one button for Pause
/// all and Resume all; Remote only while no paired PC answers, else Clear.
fn tools_now(live: bool, paused: bool, finished: bool, any: bool, connected: bool) -> Vec<Tool> {
    let mut v = Vec::new();
    if live {
        v.push(Tool::Pause);
    } else if paused {
        v.push(Tool::Resume);
    }
    if any {
        v.push(Tool::Select);
    }
    v.push(Tool::Limit);
    if !connected {
        v.push(Tool::Remote);
    }
    if finished && v.len() < 4 {
        v.push(Tool::Clear);
    }
    v
}

/// "2 MB/s", "1.5 MB/s", "512 KB/s".
fn limit_text(kbps: u64) -> String {
    if kbps < 1024 {
        format!("{kbps} KB/s")
    } else if kbps % 1024 == 0 {
        format!("{} MB/s", kbps / 1024)
    } else {
        format!("{:.1} MB/s", kbps as f64 / 1024.0)
    }
}

/// What tells one copied link from the next ("" = no link is copied). On
/// Android 12 and newer the text itself is not read: that would show the
/// "pasted from your clipboard" notice every time.
fn copied_link_now() -> String {
    if !crate::model::ui_pref_bool("watch_clipboard", true) {
        return String::new();
    }
    #[cfg(target_os = "android")]
    let text = {
        let r = crate::android::call("clip_link", &[]).unwrap_or_default();
        if r.starts_with("id:") {
            return r;
        }
        r.strip_prefix("text:").unwrap_or("").to_string()
    };
    #[cfg(not(target_os = "android"))]
    let text = clip_text();
    copied_link_in(&text)
}

/// The text when it is a link and nothing else.
fn copied_link_in(text: &str) -> String {
    let t = text.trim();
    if !t.contains(char::is_whitespace) && crate::model::is_download_url(t) { t.to_string() } else { String::new() }
}

/// The copied link as last seen, looked at once a second in the background
/// and only while the home page asks.
fn copied_link() -> String {
    static SEEN: std::sync::Mutex<(Option<Instant>, String)> = std::sync::Mutex::new((None, String::new()));
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::threads::go(|| loop {
            let asked = SEEN.lock().is_ok_and(|g| g.0.is_some_and(|t| t.elapsed().as_secs() < 3));
            if asked {
                let now = copied_link_now();
                if let Ok(mut g) = SEEN.lock() {
                    g.1 = now;
                }
            }
            std::thread::sleep(std::time::Duration::from_secs(1));
        });
    });
    let Ok(mut g) = SEEN.lock() else { return String::new() };
    g.0 = Some(Instant::now());
    g.1.clone()
}

/// A round icon button; true when tapped.
fn icon_button(ui: &mut egui::Ui, rect: Rect, id: egui::Id, g: Glyph, fg: Color32, fill: Color32) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let bg = if r.is_pointer_button_down_on() { with_alpha(pl().txt, 40) } else { fill };
    if bg.a() > 0 {
        ui.painter().circle_filled(rect.center(), rect.width() / 2.0, bg);
    }
    glyph(ui.painter(), rect.shrink(rect.width() * 0.25), g, fg);
    r.clicked()
}

/// A pill button; `primary` fills it with the accent. True when tapped.
pub(super) fn pill(ui: &mut egui::Ui, rect: Rect, id: egui::Id, text: &str, primary: bool, danger: bool) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let p = ui.painter();
    let radius = CornerRadius::same((rect.height() / 2.0) as u8);
    let (fill, fg) = if primary {
        (if danger { pl().error } else { pl().primary }, Color32::WHITE)
    } else {
        (with_alpha(pl().txt, 18), if danger { pl().error } else { pl().txt })
    };
    let fill = if r.is_pointer_button_down_on() { with_alpha(fill, (fill.a() as f32 * 0.75) as u8) } else { fill };
    p.rect_filled(rect, radius, fill);
    p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(15.0), fg);
    r.clicked()
}

/// A pill with an icon over its label (Open / Share / Folder). True when tapped.
fn tool_pill(ui: &mut egui::Ui, rect: Rect, id: egui::Id, g: Glyph, text: &str) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let p = ui.painter();
    let fill = if r.is_pointer_button_down_on() { with_alpha(pl().primary, 60) } else { with_alpha(pl().primary, 30) };
    p.rect_filled(rect, CornerRadius::same(16), fill);
    glyph(p, Rect::from_center_size(pos2(rect.center().x, rect.top() + 20.0), vec2(22.0, 22.0)), g, pl().primary);
    p.text(pos2(rect.center().x, rect.bottom() - 14.0), Align2::CENTER_CENTER, text, FontId::proportional(13.0), pl().txt);
    r.clicked()
}

/// A row in a menu sheet: an icon and a label. True when tapped.
pub(super) fn menu_row(ui: &mut egui::Ui, id: &str, g: Glyph, text: &str, danger: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::click());
    let p = ui.painter();
    if r.is_pointer_button_down_on() {
        p.rect_filled(rect, CornerRadius::same(12), with_alpha(pl().txt, 20));
    }
    let fg = if danger { pl().error } else { pl().txt };
    glyph(p, Rect::from_center_size(pos2(rect.left() + 20.0, rect.center().y), vec2(22.0, 22.0)), g, if danger { fg } else { pl().dim });
    p.text(pos2(rect.left() + 48.0, rect.center().y), Align2::LEFT_CENTER, text, FontId::proportional(16.0), fg);
    let _ = id;
    r.clicked()
}

/// What a download does once every byte is here ("Joining video and sound…"),
/// or `None` while it still downloads. `phase` is the engine's.
fn finishing_text(d: &DownloadItem, phase: Option<&str>) -> Option<String> {
    if !matches!(d.status, Status::Downloading) {
        return None;
    }
    if let Some(p) = phase.filter(|p| crate::engine::phase_is_finishing(p) || p.starts_with("Joining")) {
        return Some(format!("{}…", crate::engine::phase_label(p)));
    }
    let whole = d.total_bytes.is_some_and(|t| t > 0 && d.downloaded_bytes >= t);
    (whole && d.speed_bps <= 0.0).then(|| "Finishing the file…".to_string())
}

/// Seconds left of a conversion that went from `first` to `now` percent in
/// `took` seconds; `None` until it moved enough to tell.
fn convert_left(took: f64, first: u32, now: u32) -> Option<f64> {
    (now >= first + 3 && now < 100).then(|| took * (100 - now) as f64 / (now - first) as f64)
}

impl CraftApp {
    /// [`finishing_text`] with the time left, when it is known.
    fn finishing(&self, d: &DownloadItem) -> Option<String> {
        if self.phone.to_card.contains(&d.id) {
            return Some("Copying to your folder…".into());
        }
        let text = finishing_text(d, self.phases.get(&d.id).map(String::as_str))?;
        Some(match self.finishing_left(d.id) {
            Some(left) => format!("{} · {left}", text.trim_end_matches('…')),
            None => text,
        })
    }

    /// How much of a download's conversion is done (0 to 1).
    fn finishing_share(&self, id: u64) -> Option<f32> {
        crate::engine::phase_percent(self.phases.get(&id)?).map(|p| p as f32 / 100.0)
    }

    fn finishing_left(&self, id: u64) -> Option<String> {
        let (began, first, at, now) = self.phone.conv.get(&id)?;
        let secs = convert_left(at.duration_since(*began).as_secs_f64(), *first, *now)?;
        Some(time_left((secs - at.elapsed().as_secs_f64()).max(1.0))).filter(|t| !t.is_empty())
    }
}

/// The first tab the strip shows (in tabs) with the pages at `pos`: the open
/// tab is third at most, so the next one is there too.
fn tab_strip_first(pos: f32, tabs: usize, across: usize) -> f32 {
    (pos - (across as f32 - 2.0)).clamp(0.0, tabs.saturating_sub(across) as f32)
}

/// The page a let-go swipe lands on: from page `at`, now at `pos`, moving
/// at `speed` points a second (negative = to the left, the next page).
fn page_to_land(at: usize, pos: f32, speed: f32, pages: usize) -> usize {
    let moved = pos - at as f32;
    let next = (moved > 0.3 && speed < 300.0) || (moved > 0.0 && speed < -400.0);
    let back = (moved < -0.3 && speed > -300.0) || (moved < 0.0 && speed > 400.0);
    if next { (at + 1).min(pages - 1) } else if back { at.saturating_sub(1) } else { at }
}

/// How far the list must be pulled for the failed downloads to start again.
const PULL_ENOUGH: f32 = 64.0;

/// How far the list looks pulled for a finger that moved by `d`: nothing for
/// a tap or a sideways swipe, then half the finger's way, up to a limit.
fn pull_of(d: egui::Vec2) -> f32 {
    if d.y < 16.0 || d.x.abs() > d.y { 0.0 } else { ((d.y - 16.0) * 0.5).min(84.0) }
}

/// A size in three digits ("687 MB", "20.6 MB"), so a card's line has room
/// for the speed. `unit` is the size its unit is taken from.
fn three_digits(b: u64, unit: u64) -> (String, &'static str) {
    let (div, name) = match unit {
        u if u >= 1 << 30 => ((1u64 << 30) as f64, "GB"),
        u if u >= 1 << 20 => ((1u64 << 20) as f64, "MB"),
        _ => (1024.0, "KB"),
    };
    let v = b as f64 / div;
    let text = if v >= 99.95 { format!("{v:.0}") } else if v >= 9.995 { format!("{v:.1}") } else { format!("{v:.2}") };
    (text, name)
}

fn short_size(b: u64) -> String {
    let (v, unit) = three_digits(b, b);
    format!("{v} {unit}")
}

/// "79.8 of 687 MB".
fn short_of(done: u64, total: u64) -> String {
    format!("{} of {}", three_digits(done, total).0, short_size(total))
}

/// What a download does before its first byte, as the PC's progress window
/// says it ("Reading YouTube", "Waiting 5 s for YouTube"); `None` once
/// bytes arrive.
fn stage_text(d: &DownloadItem, phase: Option<&str>) -> Option<String> {
    if !matches!(d.status, Status::Downloading) || d.downloaded_bytes > 0 || d.speed_bps > 0.0 {
        return None;
    }
    Some(match phase.unwrap_or("") {
        "" | "Downloading" => "Connecting…".to_string(),
        p => format!("{}…", crate::engine::phase_label(p).trim_end_matches('…')),
    })
}

/// The status line under a card's name.
fn status_line(d: &DownloadItem) -> String {
    let size = |b: u64| crate::model::format_bytes(b);
    match &d.status {
        Status::Completed => match d.total_bytes.or(Some(d.downloaded_bytes)).filter(|b| *b > 0) {
            Some(b) => format!("Done · {} · {}", size(b), d.created_at.format("%b %-d, %H:%M")),
            None => "Done".to_string(),
        },
        Status::Failed(e) => match super::repair::again_in(d) {
            Some(t) => format!("{t} · {}", friendly_error(e)),
            None => format!("Failed · {}", friendly_error(e)),
        },
        _ => card_facts(d, None, None).0,
    }
}

/// An unfinished download's card: how much is here (or what it is doing),
/// its speed, and the time left. `phase` is the engine's.
fn card_facts(d: &DownloadItem, finishing: Option<String>, phase: Option<&str>) -> (String, String, String) {
    if let Some(f) = finishing {
        return (f, String::new(), String::new());
    }
    if let Some(stage) = stage_text(d, phase) {
        return (stage, String::new(), String::new());
    }
    let here = match d.total_bytes.filter(|t| *t > 0) {
        Some(t) => short_of(d.downloaded_bytes, t),
        None if d.downloaded_bytes > 0 => short_size(d.downloaded_bytes),
        None => String::new(),
    };
    let none = String::new;
    match d.status {
        Status::Queued => ("Waiting to start".into(), none(), none()),
        Status::Paused if d.downloaded_bytes == 0 => ("Paused".into(), none(), none()),
        Status::Paused => (format!("Paused · {here}"), none(), none()),
        _ => {
            let speed = if d.speed_bps > 0.0 { format!("{}/s", short_size(d.speed_bps as u64)) } else { none() };
            let eta = crate::model::format_eta(d);
            (here, speed, if eta == "-" || eta == "—" { none() } else { eta })
        }
    }
}

/// A failure in words a phone user understands. The full text stays in the
/// download's log; the sheet shows this plus a short detail.
fn friendly_error(e: &str) -> String {
    // The engine's own tally ("[5 tries: 0 cut, 0 stalled …]") is not the reason.
    let e = e.split(" [").next().unwrap_or(e);
    let l = e.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
    if e.trim().is_empty() {
        "something went wrong".to_string()
    } else if has(&["in this app's browser"]) {
        "sign in to YouTube in Browser, then tap Retry".to_string()
    } else if has(&["dns", "failed to lookup", "no such host", "name or service not known", "address no longer exists"]) {
        "the site's address wasn't found".to_string()
    } else if has(&["timed out", "timeout", "stalled"]) {
        "the site stopped answering".to_string()
    } else if has(&["404", "not found"]) {
        "the file isn't there any more (404)".to_string()
    } else if has(&["403", "forbidden", "refused", "401"]) {
        "the site refused the download".to_string()
    } else if has(&["no space", "disk full", "storage"]) {
        "the phone is out of space".to_string()
    } else if has(&["yt-dlp"]) {
        "open it in Browser, play the video, then tap Download".to_string()
    } else if has(&["ffmpeg"]) {
        "this needs FFmpeg (pick M4A for the sound)".to_string()
    } else if has(&["certificate", "tls", "ssl", "connection", "connect", "peer closed", "reset", "network", "sendrequest"]) {
        "the connection dropped".to_string()
    } else {
        let first = e.lines().next().unwrap_or(e).trim();
        let cut: String = first.chars().take(80).collect();
        if cut.len() < first.len() { format!("{cut}…") } else { cut }
    }
}

/// The detail under the friendly reason in a failed download's sheet: the
/// engine's own words without the link (already shown) and doc links.
fn error_detail(e: &str, url: &str) -> String {
    let mut t = e.replace(&format!(" ({url})"), "").replace(url, "the link");
    if let Some(i) = t.find(": https://docs.rs") {
        t.truncate(i);
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Every link in a pasted text (one per line, or several in a message).
fn many_links(text: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for w in text.split(|c: char| c.is_whitespace() || c == ',' || c == ';') {
        let w = w.trim_matches(|c: char| matches!(c, '"' | '\'' | '<' | '>' | '(' | ')' | '[' | ']'));
        if (w.starts_with("http://") || w.starts_with("https://") || w.starts_with("magnet:")) && !out.iter().any(|o| o == w) {
            out.push(w.to_string());
        }
    }
    out
}

/// A save folder as a phone user knows it: from "Download" on, not the
/// app's long private path.
fn short_dir(dir: &str) -> String {
    // A memory card is "/storage/<its id>/...": say so, its folders have
    // the same names as the phone's.
    if let Some((id, inside)) = dir.strip_prefix("/storage/").and_then(|r| r.split_once('/')) {
        if id.len() == 9 && id.as_bytes()[4] == b'-' {
            // (On Android 10 and older it is in the app's own folder there.)
            return format!("SD card: {}", inside.rfind("/Download/").map_or(inside, |i| &inside[i + 1..]));
        }
    }
    let norm = dir.replace('\\', "/");
    match norm.find("/Download") {
        Some(i) => norm[i + 1..].to_string(),
        None => norm,
    }
}

fn fraction(d: &DownloadItem) -> Option<f32> {
    match d.status {
        Status::Completed => Some(1.0),
        _ => d.total_bytes.filter(|t| *t > 0).map(|t| (d.downloaded_bytes as f64 / t as f64).clamp(0.0, 1.0) as f32),
    }
}

/// "5.8 MB/s" as ("5.8", "MB/s").
fn speed_parts(bps: f64) -> (String, String) {
    // Nothing moving reads "0 KB/s", not a bare dash.
    if !(bps > 0.0) {
        return ("0".into(), "KB/s".into());
    }
    let s = crate::model::format_speed(bps);
    match s.split_once(' ') {
        Some((a, b)) => (a.to_string(), b.to_string()),
        None => (s, String::new()),
    }
}

/// "about 29 min left" for `secs` seconds.
pub(crate) fn time_left(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return String::new();
    }
    let s = secs as u64;
    if s > 99 * 3600 {
        return String::new();
    }
    if s < 60 {
        format!("about {s} s left")
    } else if s < 3600 {
        format!("about {} min left", s.div_ceil(60))
    } else {
        format!("about {} h {} min left", s / 3600, (s % 3600) / 60)
    }
}

// What only a phone has, and its stand-in on the desktop (phone layout checks).

fn os_share(path: &std::path::Path) {
    #[cfg(target_os = "android")]
    crate::android::share_file(path);
    #[cfg(not(target_os = "android"))]
    open_path(path, true);
}

pub(super) fn os_browser(url: &str) {
    #[cfg(target_os = "android")]
    crate::android::open_browser(url);
    #[cfg(not(target_os = "android"))]
    crate::platform::open_url(if url.is_empty() { "https://www.google.com/" } else { url });
}

pub(super) fn clip_text() -> String {
    arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).unwrap_or_default()
}

fn clip_set(text: &str) {
    if let Ok(mut c) = arboard::Clipboard::new() {
        let _ = c.set_text(text.to_string());
    }
}

/// Whether a PC could do better: not when the file is gone, the phone is
/// full or there is no network.
fn pc_may_manage(error: &str) -> bool {
    let e = error.to_lowercase();
    !["no space", "disk full", "not enough space", "404", "410", "not found", "no internet", "unreachable", "dns error"].iter().any(|k| e.contains(k))
}

/// The first link in a text (a whole shared message may hold one).
fn first_link(text: &str) -> Option<String> {
    text.split_whitespace()
        .map(|w| w.trim_end_matches(|c: char| ")]>\"'.,".contains(c)))
        .find(|w| w.starts_with("http://") || w.starts_with("https://") || w.starts_with("magnet:") || w.starts_with("ftp://"))
        .map(str::to_string)
}

impl CraftApp {
    /// The whole main window in the phone layout (instead of the desktop's
    /// title bar, side list and table).
    pub(crate) fn phone_ui(&mut self, ctx: &egui::Context) {
        // For checks on the desktop: DOWNLOAD_CRAFT_PHONE_OPEN=<tab 0-3>
        // opens the first unfinished download's window at that tab.
        #[cfg(not(target_os = "android"))]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            if !self.downloads.is_empty() {
                ONCE.call_once(|| {
                    if let Some(tab) = std::env::var("DOWNLOAD_CRAFT_PHONE_OPEN").ok().and_then(|v| v.parse().ok()) {
                        self.phone.win_tab = tab;
                        self.phone.open = self.downloads.iter().find(|d| !matches!(d.status, Status::Completed)).map(|d| d.id);
                    }
                });
            }
        }
        self.take_offered_links(false);
        self.phone_only_tick();
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
        // Comfortable text for a thumb: egui's own widgets (text boxes) a
        // little larger than the desktop's.
        ctx.style_mut(|s| {
            s.spacing.interact_size.y = 44.0;
            s.spacing.button_padding = vec2(14.0, 10.0);
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(16.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(16.0));
        });
        // Every unfinished download is noted: its notice comes when it ends.
        for d in self.downloads.iter().filter(|d| !d.prefetch && !matches!(d.status, Status::Completed)) {
            self.phone.seen_running.insert(d.id);
        }
        // Back: close what is in front (a sheet, the menu, selecting, search).
        let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack));
        if back {
            if self.phone.confirm_bulk {
                self.phone.confirm_bulk = false;
            } else if self.phone.confirm_delete.is_some() {
                self.phone.confirm_delete = None;
            } else if self.phone.open.is_some() && self.phone.more && self.phone_has_window() {
                self.phone.more = false;
            } else if self.phone.open.is_some() {
                self.phone.open = None;
            } else if self.phone.adding {
                self.phone.adding = false;
            } else if self.login_dlg.is_some() {
                self.login_dlg = None;
            } else if self.phone.pcs {
                self.phone.pcs = false;
            } else if self.phone.limits {
                self.phone.limits = false;
            } else if self.phone.menu {
                self.phone.menu = false;
            } else if self.phone.selecting {
                self.phone.selecting = false;
                self.phone.picked.clear();
            } else if self.phone.searching {
                self.phone.searching = false;
                self.phone.search.clear();
            } else if self.phone.tab != PhoneTab::Downloads {
                self.phone.tab = PhoneTab::Downloads;
            }
        }
        if self.phone.adding {
            self.phone_probe_tick(ctx);
        }
        self.phone_flows_tick(ctx);

        // ---- top bar ----
        egui::TopBottomPanel::top("phone_top")
            .exact_height(TOP_H)
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin::symmetric(PAD as i8, 0)))
            .show_separator_line(false)
            .show(ctx, |ui| self.phone_top_bar(ui));

        // ---- bottom: the places, or the picked downloads' actions ----
        egui::TopBottomPanel::bottom("phone_nav")
            .exact_height(NAV_H)
            .frame(egui::Frame::new().fill(pl().bg))
            .show_separator_line(false)
            .show(ctx, |ui| {
                if self.phone.selecting {
                    self.phone_select_bar(ui);
                } else {
                    self.phone_nav(ui);
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pl().bg))
            .show(ctx, |ui| match self.phone.tab {
                PhoneTab::Downloads => {
                    self.phone_update_card(ui);
                    self.phone_device_cards(ui);
                    self.phone_pair_again(ui);
                    self.phone_pc_tip(ui);
                    self.phone_tools(ui);
                    self.phone_tab_strip(ui);
                    self.phone_list(ui);
                    if !self.phone.selecting {
                        self.phone_fab(ui, ctx);
                    }
                }
                PhoneTab::Queues => self.phone_queues(ui),
            });

        // ---- a short note at the bottom ----
        if let Some((text, mut until)) = self.phone.toast.clone() {
            let now = ctx.input(|i| i.time);
            // Set where no clock was at hand: shown from now.
            if until < 0.0 {
                until = now + 2.2;
                self.phone.toast = Some((text.clone(), until));
            }
            if now > until {
                self.phone.toast = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
                egui::Area::new(egui::Id::new("phone_toast"))
                    .order(egui::Order::Tooltip)
                    .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -NAV_H - 84.0))
                    .show(ctx, |ui| {
                        egui::Frame::new()
                            .fill(Color32::from_rgb(0x30, 0x33, 0x3A))
                            .corner_radius(CornerRadius::same(20))
                            .inner_margin(egui::Margin::symmetric(18, 10))
                            .show(ui, |ui| ui.label(egui::RichText::new(text).size(14.0).color(Color32::WHITE)));
                    });
            }
        }

        // ---- sheets (topmost) ----
        if self.phone.confirm_bulk {
            self.phone_bulk_delete_sheet(ctx);
        } else if self.phone.adding {
            self.phone_add_sheet(ctx);
        } else if self.login_dlg.is_some() {
            self.phone_login_sheet(ctx);
        } else if self.phone.list.is_some() {
            self.phone_list_sheet(ctx);
        } else if self.refresh_dlg.is_some() {
            self.phone_refresh_sheet(ctx);
        } else if self.phone.pcs {
            self.phone_pcs_sheet(ctx);
        } else if self.phone.limits {
            self.phone_limit_sheet(ctx);
        } else if self.phone.menu {
            self.phone_menu_sheet(ctx);
        } else if let Some(id) = self.phone.open {
            if self.phone_has_window() && !self.phone.more && self.phone.confirm_delete != Some(id) {
                self.phone_window(ctx, id);
            } else if self.downloads.iter().any(|d| d.id == id) {
                self.phone_item_sheet(ctx, id);
            } else {
                self.phone.open = None;
            }
        }
    }

    fn phone_toast(&mut self, ctx: &egui::Context, text: &str) {
        self.phone.toast = Some((text.to_string(), ctx.input(|i| i.time) + 2.2));
    }

    /// Open the add sheet with `link` in it (a link shared with the app, the
    /// browser's "This video", a magnet...).
    pub(crate) fn phone_take_link(&mut self, link: &str) {
        self.phone.tab = PhoneTab::Downloads;
        self.phone.open = None;
        self.phone.menu = false;
        self.phone.adding = true;
        self.phone.add_link = link.trim().to_string();
        self.phone.add_error.clear();
        self.phone.add_name.clear();
        self.phone.add_folder.clear();
        self.add_quality.clear();
        self.add_lang.clear();
        self.phone.sheet_since = 0.0;
        self.phone.focus_link = false;
    }

    fn phone_open_add(&mut self, ctx: &egui::Context) {
        // The copied link is taken: the button rests until the next one.
        self.phone.link_used = copied_link();
        self.phone.adding = true;
        self.phone.add_error.clear();
        self.phone.add_name.clear();
        self.phone.add_folder.clear();
        self.add_quality.clear();
        self.add_lang.clear();
        // A link copied before: straight into the box.
        if self.phone.add_link.trim().is_empty() {
            if let Some(url) = self.clipboard_url.take() {
                self.phone.add_link = url;
            } else if let Some(l) = first_link(&clip_text()).filter(|l| !self.downloads.iter().any(|d| d.url == *l)) {
                self.phone.add_link = l;
            }
        }
        self.phone.sheet_since = ctx.input(|i| i.time);
        self.phone.focus_link = self.phone.add_link.trim().is_empty();
    }

    /// The add sheet's link checked in the background (the desktop dialog's
    /// own probe): a YouTube video's title and qualities, a file's name and size.
    fn phone_probe_tick(&mut self, ctx: &egui::Context) {
        let link = self.phone.add_link.trim().to_string();
        if self.add_url != link {
            self.add_url = link.clone();
        }
        let settled = match &self.probe_wait {
            Some((u, since)) if *u == link => since.elapsed() >= std::time::Duration::from_millis(350),
            _ => {
                self.probe_wait = Some((link.clone(), Instant::now()));
                ctx.request_repaint_after(std::time::Duration::from_millis(360));
                false
            }
        };
        if settled && !link.is_empty() && link != self.probe_done_for {
            self.probe_done_for = link.clone();
            self.probe_name = None;
            self.probe_size = None;
            self.start_probe(link);
        }
        let mut got = Vec::new();
        if let Some(rx) = self.probe_rx.as_ref() {
            while let Ok(r) = rx.try_recv() {
                got.push(r);
            }
        }
        for (sz, nm, sides, last) in got {
            if last {
                self.probing = false;
                self.probe_size = sz;
            }
            if !sides.is_empty() {
                self.add_yt_sides = sides;
            }
            if let Some(n) = nm {
                self.probe_name = Some(n);
            }
        }
        if self.probing {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }

    /// Paints a download's picture into `tile` (cropped to fill it, round
    /// corners); false when it has none (yet), so the type tile shows.
    fn paint_thumb(&mut self, ctx: &egui::Context, p: &egui::Painter, d: &DownloadItem, tile: Rect) -> bool {
        let Some(url) = thumb_url(d) else { return false };
        self.paint_picture(ctx, p, url, d.page(), tile)
    }

    /// The picture at `url`, fetched for the page `referer`, as above.
    pub(crate) fn paint_picture(&mut self, ctx: &egui::Context, p: &egui::Painter, url: String, referer: String, tile: Rect) -> bool {
        if self.phone.thumb_tx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.phone.thumb_tx = Some(tx);
            self.phone.thumb_rx = Some(rx);
        }
        if let Some(rx) = &self.phone.thumb_rx {
            while let Ok((u, img)) = rx.try_recv() {
                let t = match img {
                    Some(img) => Thumb::Ready(ctx.load_texture(format!("thumb:{u}"), img, egui::TextureOptions::LINEAR)),
                    None => Thumb::Missing,
                };
                self.phone.thumbs.insert(u, t);
            }
        }
        match self.phone.thumbs.get(&url) {
            Some(Thumb::Ready(tex)) => {
                cover(p, tex, tile);
                true
            }
            Some(Thumb::Missing) => false,
            Some(Thumb::Loading) => false,
            None => {
                self.phone.thumbs.insert(url.clone(), Thumb::Loading);
                let tx = self.phone.thumb_tx.clone();
                let ctx = ctx.clone();
                self.rt.spawn(async move {
                    let img = fetch_thumb(url.clone(), referer).await;
                    if let Some(tx) = tx {
                        let _ = tx.send((url, img));
                    }
                    ctx.request_repaint();
                });
                false
            }
        }
    }

    fn phone_summary(&self) -> String {
        let active: Vec<&DownloadItem> = self.downloads.iter().filter(|d| !d.prefetch).collect();
        let n_active = active.iter().filter(|d| matches!(d.status, Status::Downloading | Status::Queued)).count();
        let speed: f64 = active.iter().filter(|d| matches!(d.status, Status::Downloading)).map(|d| d.speed_bps).sum();
        if n_active > 0 {
            let mut s = format!("{n_active} downloading");
            if speed > 0.0 {
                s.push_str(&format!(" · {}", crate::model::format_speed(speed)));
            }
            s
        } else if active.is_empty() {
            "Ready".to_string()
        } else {
            let done = active.iter().filter(|d| matches!(d.status, Status::Completed)).count();
            format!("{done} of {} done", active.len())
        }
    }

    fn phone_top_bar(&mut self, ui: &mut egui::Ui) {
        let rect = ui.max_rect();
        let mid = rect.center().y;
        let right = rect.right();
        if self.phone.selecting {
            let close = Rect::from_center_size(pos2(rect.left() + ACT / 2.0 - 6.0, mid), vec2(ACT, ACT));
            if icon_button(ui, close, egui::Id::new("phone_sel_close"), Glyph::Close, pl().txt, Color32::TRANSPARENT) {
                self.phone.selecting = false;
                self.phone.picked.clear();
            }
            let n = self.phone.picked.len();
            ui.painter().text(pos2(close.right() + 10.0, mid), Align2::LEFT_CENTER, format!("{n} selected"), FontId::proportional(19.0), pl().txt);
            let all = Rect::from_min_max(pos2(right - 110.0, mid - 20.0), pos2(right, mid + 20.0));
            if pill(ui, all, egui::Id::new("phone_sel_all"), "Select all", false, false) {
                let ids = self.phone_rows(self.phone.filter).iter().map(|d| d.id).collect::<Vec<_>>();
                if ids.iter().all(|id| self.phone.picked.contains(id)) {
                    self.phone.picked.clear();
                } else {
                    self.phone.picked.extend(ids);
                }
            }
            return;
        }
        if self.phone.searching && self.phone.tab == PhoneTab::Downloads {
            // Search: the box takes the bar; X closes it and clears.
            let close = Rect::from_center_size(pos2(right - ACT / 2.0, mid), vec2(ACT, ACT));
            if icon_button(ui, close, egui::Id::new("phone_search_close"), Glyph::Close, pl().txt, Color32::TRANSPARENT) {
                self.phone.searching = false;
                self.phone.search.clear();
            }
            let field = Rect::from_min_max(pos2(rect.left(), mid - 22.0), pos2(close.left() - 8.0, mid + 22.0));
            ui.painter().rect_filled(field, CornerRadius::same(22), with_alpha(pl().txt, 16));
            glyph(ui.painter(), Rect::from_center_size(pos2(field.left() + 22.0, mid), vec2(20.0, 20.0)), Glyph::Search, pl().dim);
            let edit = egui::TextEdit::singleline(&mut self.phone.search)
                .id(egui::Id::new("phone_search"))
                .hint_text("Search downloads")
                .frame(false)
                .font(FontId::proportional(16.0))
                .text_color(pl().txt)
                .vertical_align(egui::Align::Center);
            ui.put(Rect::from_min_max(pos2(field.left() + 42.0, field.top()), pos2(field.right() - 12.0, field.bottom())), edit);
            return;
        }
        // The mark: a round accent badge with the download arrow.
        let mark = Rect::from_center_size(pos2(rect.left() + 18.0, mid), vec2(36.0, 36.0));
        let p = ui.painter();
        p.circle_filled(mark.center(), 18.0, pl().primary);
        let a = mark.center();
        let st = Stroke::new(2.4_f32, Color32::WHITE);
        p.line_segment([a + vec2(0.0, -8.0), a + vec2(0.0, 6.0)], st);
        p.line_segment([a + vec2(-6.0, 0.5), a + vec2(0.0, 6.5)], st);
        p.line_segment([a + vec2(6.0, 0.5), a + vec2(0.0, 6.5)], st);
        let text_x = mark.right() + 12.0;
        // Downloads has three buttons (folder, search, menu).
        let buttons = if self.phone.tab == PhoneTab::Downloads { 3.0 } else { 2.0 };
        let room = right - buttons * ACT - 8.0 - text_x;
        let (head, sub) = match self.phone.tab {
            PhoneTab::Downloads => ("Downloads".to_string(), self.phone_summary()),
            PhoneTab::Queues => {
                let waiting = self.downloads.iter().filter(|d| matches!(d.status, Status::Queued | Status::Paused)).count();
                ("Queues".to_string(), format!("{} queue{} · {waiting} waiting", self.queues.len() + 1, if self.queues.is_empty() { "" } else { "s" }))
            }
        };
        let title = line(ui, &head, 19.0, pl().txt, room);
        let sub = line(ui, &sub, 13.0, pl().dim, room);
        let top = mid - (title.size().y + sub.size().y + 2.0) / 2.0;
        put(ui.painter(), pos2(text_x, top), title.clone(), pl().txt);
        put(ui.painter(), pos2(text_x, top + title.size().y + 2.0), sub, pl().dim);

        if self.phone.tab != PhoneTab::Downloads {
            return;
        }
        let more = Rect::from_center_size(pos2(right - ACT / 2.0, mid), vec2(ACT, ACT));
        let search = more.translate(vec2(-ACT - 4.0, 0.0));
        // The download folder in one tap (it was only in the ⋮ menu).
        let folder = search.translate(vec2(-ACT - 4.0, 0.0));
        if icon_button(ui, folder, egui::Id::new("phone_folder_btn"), Glyph::Folder, pl().txt, Color32::TRANSPARENT) {
            open_path(&crate::model::default_download_dir(), false);
        }
        if icon_button(ui, search, egui::Id::new("phone_search_btn"), Glyph::Search, pl().txt, Color32::TRANSPARENT) {
            self.phone.searching = true;
            focus_field(ui.ctx(), "phone_search");
        }
        if icon_button(ui, more, egui::Id::new("phone_more_btn"), Glyph::More, pl().txt, Color32::TRANSPARENT) {
            self.phone.menu = true;
            self.phone.sheet_since = ui.input(|i| i.time);
        }
    }

    /// The bottom bar's rounded box, the whole width inside the margins.
    fn phone_bar(ui: &egui::Ui) -> Rect {
        let full = ui.max_rect();
        let bar = Rect::from_min_max(pos2(full.left() + PAD, full.top() + 4.0), pos2(full.right() - PAD, full.top() + 66.0));
        ui.painter().rect(bar, CornerRadius::same(26), pl().surface, Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
        bar.shrink2(vec2(5.0, 0.0))
    }

    /// The bottom bar: Downloads, Browser, Queues, Settings.
    fn phone_nav(&mut self, ui: &mut egui::Ui) {
        let rect = Self::phone_bar(ui);
        let w = rect.width() / 4.0;
        let items = [(Glyph::Download, "Downloads"), (Glyph::Globe, "Browser"), (Glyph::Queue, "Queues"), (Glyph::Settings, "Settings")];
        for (i, (g, label)) in items.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, rect.height()));
            let r = ui.interact(cell, egui::Id::new(("phone_nav", i)), Sense::click());
            let on = (i == 0 && self.phone.tab == PhoneTab::Downloads) || (i == 2 && self.phone.tab == PhoneTab::Queues);
            let p = ui.painter();
            let fg = if on { pl().primary } else { pl().dim };
            let press = r.is_pointer_button_down_on();
            if on || press {
                let wash = if on { with_alpha(pl().primary, 36) } else { with_alpha(pl().txt, 20) };
                p.rect_filled(cell.shrink2(vec2(1.0, 5.0)), CornerRadius::same(21), wash);
            }
            glyph(p, Rect::from_center_size(pos2(cell.center().x, cell.top() + 22.0), vec2(22.0, 22.0)), *g, fg);
            p.text(pos2(cell.center().x, cell.top() + 45.0), Align2::CENTER_CENTER, *label, FontId::proportional(12.0), if on { pl().txt } else { pl().dim });
            if r.clicked() {
                match i {
                    0 => self.phone.tab = PhoneTab::Downloads,
                    1 => os_browser(""),
                    2 => self.phone.tab = PhoneTab::Queues,
                    _ => Self::open_settings_window(),
                }
            }
        }
    }

    /// Selecting: Resume, Pause, Delete for the picked downloads.
    fn phone_select_bar(&mut self, ui: &mut egui::Ui) {
        let rect = Self::phone_bar(ui);
        let w = rect.width() / 3.0;
        let items = [(Glyph::Play, "Resume"), (Glyph::Pause, "Pause"), (Glyph::Trash, "Delete")];
        let none = self.phone.picked.is_empty();
        for (i, (g, label)) in items.iter().enumerate() {
            let cell = Rect::from_min_size(pos2(rect.left() + w * i as f32, rect.top()), vec2(w, rect.height()));
            let r = ui.interact(cell, egui::Id::new(("phone_sel_act", i)), Sense::click());
            let p = ui.painter();
            let fg = if none { with_alpha(pl().dim, 120) } else if i == 2 { pl().error } else { pl().txt };
            if r.is_pointer_button_down_on() && !none {
                p.rect_filled(cell.shrink(6.0), CornerRadius::same(14), with_alpha(pl().txt, 20));
            }
            glyph(p, Rect::from_center_size(pos2(cell.center().x, cell.top() + 22.0), vec2(22.0, 22.0)), *g, fg);
            p.text(pos2(cell.center().x, cell.top() + 45.0), Align2::CENTER_CENTER, *label, FontId::proportional(12.0), fg);
            if r.clicked() && !none {
                let ids: Vec<u64> = self.phone.picked.iter().copied().collect();
                match i {
                    0 => {
                        for id in ids {
                            if self.downloads.iter().any(|d| d.id == id && matches!(d.status, Status::Paused | Status::Failed(_) | Status::Queued)) {
                                self.do_row_act(RowAct::Resume, id);
                            }
                        }
                        self.phone.selecting = false;
                        self.phone.picked.clear();
                    }
                    1 => {
                        for id in ids {
                            if self.downloads.iter().any(|d| d.id == id && matches!(d.status, Status::Downloading | Status::Queued)) {
                                self.do_row_act(RowAct::Pause, id);
                            }
                        }
                        self.phone.selecting = false;
                        self.phone.picked.clear();
                    }
                    _ => {
                        self.phone.confirm_bulk = true;
                        self.phone.sheet_since = ui.input(|i| i.time);
                    }
                }
            }
        }
    }

    /// Looks at what the running downloads' connections do, twice a second.
    fn phone_flows_tick(&mut self, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        self.phone.flows.retain(|id, _| self.tasks.contains_key(id));
        for (id, task) in &self.tasks {
            let flow = self.phone.flows.entry(*id).or_default();
            if !flow.due(now) {
                continue;
            }
            let sh = &task.shared;
            let totals = sh.part_total.lock().map(|g| g.clone()).unwrap_or_default();
            let dones = sh.part_done.lock().map(|g| g.clone()).unwrap_or_default();
            let parts: Vec<(u64, u64, u64)> = totals.iter().enumerate().map(|(i, (a, b))| (*a, *b, dones.get(i).copied().unwrap_or(0))).collect();
            let torrent = sh.torrent.lock().ok().and_then(|g| g.clone());
            let frags = (sh.frag_index.load(Ordering::SeqCst), sh.frag_count.load(Ordering::SeqCst));
            let speed = self.downloads.iter().find(|d| d.id == *id).map_or(0.0, |d| d.speed_bps);
            flow.take(now, &parts, frags, torrent.as_ref(), speed);
        }
    }

    /// The tools under the title: as many as fit, so nothing has to slide.
    fn phone_tools(&mut self, ui: &mut egui::Ui) {
        const H: f32 = 40.0;
        const GAP: f32 = 8.0;
        const ICON: f32 = 17.0;
        let now = ui.input(|i| i.time);
        let has = |f: &dyn Fn(&Status) -> bool| self.downloads.iter().any(|d| !d.prefetch && f(&d.status));
        let live = has(&|s| matches!(s, Status::Downloading | Status::Queued));
        let paused = has(&|s| matches!(s, Status::Paused));
        let finished = has(&|s| matches!(s, Status::Completed));
        let mut tools = tools_now(live, paused, finished, has(&|_| true), crate::sendto::connected());
        if self.phone.clear_asked.is_some_and(|t| now - t > 3.0) {
            self.phone.clear_asked = None;
        }
        let asked = self.phone.clear_asked.is_some();
        if asked {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(500));
        }
        let limit = self.speed_limit_kbps;
        let face = |t: Tool| match t {
            Tool::Pause => (Glyph::Pause, "Pause all".to_string()),
            Tool::Resume => (Glyph::Play, "Resume all".to_string()),
            Tool::Select => (Glyph::Select, "Select".to_string()),
            Tool::Limit => (Glyph::Limit, if limit > 0 { limit_text(limit) } else { "Limit".to_string() }),
            Tool::Remote => (Glyph::Devices, "Remote".to_string()),
            Tool::Clear => (Glyph::Clear, if asked { "Sure?".to_string() } else { "Clear".to_string() }),
        };
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), H + 8.0), Sense::hover());
        let row = Rect::from_min_size(outer.min + vec2(PAD, 4.0), vec2(outer.width() - 2.0 * PAD, H));
        // Each as wide as its words, the room left shared; a little smaller
        // on a narrow phone, and one fewer when even that does not fit.
        let (wide, k) = loop {
            let wide: Vec<f32> = tools.iter().map(|t| ICON + 6.0 + ui.painter().layout_no_wrap(face(*t).1, FontId::proportional(13.0), pl().txt).size().x).collect();
            let n = tools.len() as f32;
            let k = (row.width() - GAP * (n - 1.0) - 14.0 * n) / wide.iter().sum::<f32>();
            if k >= 0.88 || tools.len() < 3 {
                break (wide, k.min(1.0));
            }
            tools.pop();
        };
        let n = tools.len() as f32;
        let spare = (row.width() - GAP * (n - 1.0) - wide.iter().sum::<f32>() * k) / n;
        let mut x = row.left();
        let mut hit = None;
        for (t, w) in tools.iter().zip(&wide) {
            let r = Rect::from_min_size(pos2(x, row.top()), vec2(w * k + spare, H));
            x = r.right() + GAP;
            let resp = ui.interact(r, egui::Id::new(("phone_tool", *t as u8)), Sense::click());
            let p = ui.painter();
            let on = (*t == Tool::Limit && limit > 0) || (*t == Tool::Select && self.phone.selecting);
            let (fill, edge, ink) = if *t == Tool::Resume {
                (pl().primary, pl().primary, Color32::WHITE)
            } else if *t == Tool::Clear && asked {
                (pl().surface, pl().error, pl().error)
            } else if on {
                (super::theme::mix(pl().surface, pl().primary, 0.14), pl().primary, pl().primary)
            } else {
                (pl().surface, pl().card_bd, pl().txt)
            };
            p.rect(r, CornerRadius::same(10), fill, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
            if resp.is_pointer_button_down_on() {
                p.rect_filled(r, CornerRadius::same(10), with_alpha(pl().txt, 24));
            }
            let (g, words) = face(*t);
            let from = r.left() + spare / 2.0;
            glyph(p, Rect::from_center_size(pos2(from + ICON * k / 2.0, r.center().y), vec2(ICON * k, ICON * k)), g, ink);
            p.text(pos2(from + (ICON + 6.0) * k, r.center().y), Align2::LEFT_CENTER, words, FontId::proportional(13.0 * k), ink);
            if *t == Tool::Limit && (resp.long_touched() || resp.secondary_clicked()) {
                hit = Some((*t, true));
            } else if resp.clicked() {
                hit = Some((*t, false));
            }
        }
        let Some((t, long)) = hit else { return };
        match t {
            Tool::Pause => self.stop_all(),
            Tool::Resume => self.resume_all(),
            Tool::Select => {
                self.phone.selecting = !self.phone.selecting;
                self.phone.picked.clear();
            }
            Tool::Limit => {
                let last = crate::model::ui_pref_str("phone_limit", "").parse::<u64>().unwrap_or(0);
                if long || (limit == 0 && last == 0) {
                    self.phone.limits = true;
                    self.phone.sheet_since = now;
                } else {
                    self.phone_set_limit(if limit > 0 { 0 } else { last });
                }
            }
            Tool::Remote => {
                self.phone.pcs = true;
                self.phone.sheet_since = now;
            }
            Tool::Clear if asked => {
                self.phone.clear_asked = None;
                let ids: Vec<u64> = self.downloads.iter().filter(|d| matches!(d.status, Status::Completed)).map(|d| d.id).collect();
                let n = ids.len();
                for id in ids {
                    self.do_row_act(RowAct::Remove, id);
                }
                self.phone_toast(ui.ctx(), &format!("{n} removed from the list, the files stay"));
            }
            Tool::Clear => self.phone.clear_asked = Some(now),
        }
    }

    /// The limit for all downloads together; the number is kept for the next
    /// tap on Limit.
    fn phone_set_limit(&mut self, kbps: u64) {
        let keep = if kbps > 0 { kbps } else { self.speed_limit_kbps };
        if keep > 0 {
            crate::model::ui_pref_set_str("phone_limit", &keep.to_string());
        }
        self.speed_limit_kbps = kbps;
        self.refresh_speed_limit();
        self.save_ui_state();
    }

    /// Choose the speed limit.
    fn phone_limit_sheet(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let keep = self.phone_sheet(ctx, "phone_limits", |app, ui| {
            ui.label(egui::RichText::new("Speed limit").size(20.0).color(pl().txt));
            ui.label(egui::RichText::new("For all downloads together. Tap Limit to turn it on or off, hold it to change the number.").size(13.5).color(pl().dim));
            ui.add_space(8.0);
            let all = [0u64, 256, 512, 1024, 2048, 3072, 5120, 10240, 20480];
            for three in all.chunks(3) {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                let w = (row.width() - 16.0) / 3.0;
                for (i, k) in three.iter().enumerate() {
                    let r = Rect::from_min_size(pos2(row.left() + i as f32 * (w + 8.0), row.top()), vec2(w, 44.0));
                    let name = if *k == 0 { "No limit".to_string() } else { limit_text(*k) };
                    if pill(ui, r, egui::Id::new(("phone_limit", *k)), &name, app.speed_limit_kbps == *k, false) {
                        app.phone_set_limit(*k);
                        close = true;
                    }
                }
                ui.add_space(4.0);
            }
        });
        if !keep || close {
            self.phone.limits = false;
        }
    }

    /// The list's tabs, with how many downloads each has.
    fn phone_tabs(&self) -> Vec<(PhoneFilter, &'static str, usize)> {
        let count = |f: PhoneFilter| self.downloads.iter().filter(|d| !d.prefetch && matches(f, d)).count();
        let mut tabs = vec![
            (PhoneFilter::All, "All", count(PhoneFilter::All)),
            (PhoneFilter::Active, "Downloading", count(PhoneFilter::Active)),
            (PhoneFilter::Unfinished, "Unfinished", count(PhoneFilter::Unfinished)),
            (PhoneFilter::Done, "Finished", count(PhoneFilter::Done)),
        ];
        for k in ["Video", "Music", "Image", "Document", "Compressed", "Apps", "Other"] {
            let f = PhoneFilter::Kind(k);
            let n = count(f);
            if n > 0 || self.phone.filter == f {
                tabs.push((f, kind_label(k), n));
            }
        }
        tabs
    }

    /// The tab strip: four whole tabs across the screen, moving along with
    /// the pages so the next one shows too; at rest none is cut.
    fn phone_tab_strip(&mut self, ui: &mut egui::Ui) {
        const H: f32 = 48.0;
        const ACROSS: usize = 4;
        const ICON: f32 = 14.0;
        const GAP: f32 = 5.0;
        let tabs = self.phone_tabs();
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), H), Sense::hover());
        ui.painter().hline(outer.x_range(), outer.bottom() - 0.5, Stroke::new(1.0_f32, pl().card_bd));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(outer));
        child.set_clip_rect(outer.intersect(ui.clip_rect()));
        let ui = &mut child;
        let slot = outer.width() / ACROSS as f32;
        let pos = self.phone.page_pos.clamp(0.0, (tabs.len() - 1) as f32);
        let first = tab_strip_first(pos, tabs.len(), ACROSS);
        // One size for all: the largest whose longest name fits.
        let mut size = 14.0;
        while size > 10.0 && tabs.iter().any(|t| line(ui, t.1, size, pl().txt, 400.0).size().x + ICON + GAP + 6.0 > slot) {
            size -= 0.5;
        }
        for (i, (f, label, _)) in tabs.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(outer.left() + (i as f32 - first) * slot, outer.top()), vec2(slot, H));
            if !rect.intersects(outer) {
                continue;
            }
            let near = (1.0 - (pos - i as f32).abs()).clamp(0.0, 1.0);
            let col = pl().dim.lerp_to_gamma(pl().txt, near);
            let name = line(ui, label, size, col, slot);
            let (nw, nh) = (name.size().x, name.size().y);
            let x = rect.center().x - (ICON + GAP + nw) / 2.0;
            let r = ui.interact(rect, egui::Id::new(("phone_tab", *label)), Sense::click());
            let p = ui.painter();
            tab_icon(p, Rect::from_center_size(pos2(x + ICON / 2.0, rect.center().y), vec2(ICON, ICON)), *f, col);
            put(p, pos2(x + ICON + GAP, rect.center().y - nh / 2.0), name, col);
            if r.clicked() {
                self.phone.filter = *f;
            }
        }
        let bar = Rect::from_min_size(pos2(outer.left() + (pos - first) * slot, outer.bottom() - 3.0), vec2(slot, 3.0));
        ui.painter().rect_filled(bar, CornerRadius::same(1), pl().primary);
    }

    /// The tabs' pages side by side: a swipe drags them, letting go lands
    /// on the next one (or back).
    fn phone_list(&mut self, ui: &mut egui::Ui) {
        let tabs = self.phone_tabs();
        let last = (tabs.len() - 1) as f32;
        let mut at = tabs.iter().position(|t| t.0 == self.phone.filter).unwrap_or(0);
        self.phone.filter = tabs[at].0;
        ui.add_space(10.0);
        let area = ui.available_rect_before_wrap();
        // A swipe over the tab strip moves the pages as well.
        let swipes = Rect::from_min_max(pos2(area.left(), area.top() - 58.0), area.max);
        let w = area.width().max(1.0);
        let (was, was_at) = self.phone.page_was;
        if was == self.phone.filter && was_at != at {
            // A tab came or went before it: the same page, no slide.
            self.phone.page_pos = at as f32;
        }

        let (origin, now, down, speed) = ui.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.pointer.primary_down(), i.pointer.velocity().x));
        match (down, origin, now) {
            (true, Some(o), Some(n)) => {
                if self.phone.page_drag.is_none() {
                    let d = n - o;
                    let ours = swipes.contains(o) && ui.ctx().layer_id_at(o) == Some(ui.layer_id());
                    if ours && d.x.abs() > 16.0 && d.x.abs() > 1.6 * d.y.abs() {
                        self.phone.page_drag = Some(n.x);
                    }
                }
                if let Some(x0) = self.phone.page_drag {
                    // One page at a time; past the ends it gives way a little.
                    let to = at as f32 - ((n.x - x0) / w).clamp(-1.0, 1.0);
                    self.phone.page_pos = if to < 0.0 { to * 0.25 } else if to > last { last + (to - last) * 0.25 } else { to };
                }
            }
            _ => {
                if self.phone.page_drag.take().is_some() {
                    at = page_to_land(at, self.phone.page_pos, speed, tabs.len());
                    self.phone.filter = tabs[at].0;
                }
                let goal = at as f32;
                let gap = goal - self.phone.page_pos;
                if gap.abs() > 1.0 {
                    // A tab further along: only the last step slides.
                    self.phone.page_pos = goal - gap.signum();
                }
                let gap = goal - self.phone.page_pos;
                if gap.abs() < 0.003 {
                    self.phone.page_pos = goal;
                } else {
                    let dt = ui.input(|i| i.stable_dt).min(0.05);
                    self.phone.page_pos += gap * (1.0 - (-dt * 14.0).exp());
                    ui.ctx().request_repaint();
                }
            }
        }
        self.phone.page_was = (self.phone.filter, at);

        let pos = self.phone.page_pos;
        for (i, (f, _, _)) in tabs.iter().enumerate() {
            let off = i as f32 - pos;
            if off.abs() >= 0.999 {
                continue;
            }
            let rect = area.translate(vec2(off * w, 0.0));
            let mut page = ui.new_child(egui::UiBuilder::new().id_salt(("phone_page", i)).max_rect(rect));
            page.set_clip_rect(area.intersect(ui.clip_rect()));
            self.phone_page(&mut page, *f);
        }
        ui.allocate_rect(area, Sense::hover());
    }

    /// The downloads the list shows, in the chosen order.
    fn phone_rows(&self, filter: PhoneFilter) -> Vec<&DownloadItem> {
        let needle = self.phone.search.trim().to_lowercase();
        let mut rows: Vec<&DownloadItem> = self
            .downloads
            .iter()
            .filter(|d| !d.prefetch && matches(filter, d))
            .filter(|d| needle.is_empty() || d.filename.to_lowercase().contains(&needle) || d.url.to_lowercase().contains(&needle))
            .collect();
        match self.phone.sort {
            PhoneSort::Newest => rows.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id))),
            PhoneSort::Oldest => rows.sort_by(|a, b| a.created_at.cmp(&b.created_at).then(a.id.cmp(&b.id))),
            PhoneSort::Name => rows.sort_by_key(|d| d.filename.to_lowercase()),
            PhoneSort::Size => rows.sort_by(|a, b| b.total_bytes.unwrap_or(b.downloaded_bytes).cmp(&a.total_bytes.unwrap_or(a.downloaded_bytes))),
        }
        rows
    }

    /// One tab's downloads.
    fn phone_page(&mut self, ui: &mut egui::Ui, filter: PhoneFilter) {
        let rows: Vec<DownloadItem> = self.phone_rows(filter).into_iter().cloned().collect();
        let needle = self.phone.search.trim().to_string();
        if rows.is_empty() {
            let rect = ui.available_rect_before_wrap();
            let c = pos2(rect.center().x, rect.top() + rect.height() * 0.30);
            let p = ui.painter();
            p.circle_filled(c, 40.0, with_alpha(pl().primary, 30));
            let st = Stroke::new(3.0_f32, pl().primary);
            p.line_segment([c + vec2(0.0, -16.0), c + vec2(0.0, 12.0)], st);
            p.line_segment([c + vec2(-11.0, 2.0), c + vec2(0.0, 13.0)], st);
            p.line_segment([c + vec2(11.0, 2.0), c + vec2(0.0, 13.0)], st);
            let (head, body) = if !needle.is_empty() {
                ("Nothing matches", "Try another word.".to_string())
            } else if filter != PhoneFilter::All && self.downloads.iter().any(|d| !d.prefetch) {
                match filter {
                    PhoneFilter::Active => ("Nothing downloading", "What downloads now shows here.".to_string()),
                    PhoneFilter::Unfinished => ("Nothing unfinished", "Paused and failed downloads show here.".to_string()),
                    PhoneFilter::Done => ("Nothing finished yet", "Finished downloads show here.".to_string()),
                    _ => ("Nothing here", "Swipe to see the other downloads.".to_string()),
                }
            } else {
                ("Your downloads show here", "Tap the link button, share a link with Download Craft,\nor find a video with the Browser.".to_string())
            };
            p.text(c + vec2(0.0, 66.0), Align2::CENTER_CENTER, head, FontId::proportional(18.0), pl().txt);
            let g = wrapped(ui, &body, 14.0, pl().dim, rect.width() - 2.0 * PAD, 3);
            let gw = g.size().x;
            put(ui.painter(), pos2(c.x - gw / 2.0, c.y + 84.0), g, pl().dim);
            if filter == self.phone.filter {
                self.pull_to_retry(ui, rect, 0.0);
            }
            return;
        }

        let mut tapped: Option<u64> = None;
        let mut cancel: Option<u64> = None;
        let mut open = *self.phone.card_parts.get_or_insert_with(|| crate::model::ui_pref_bool("phone_card_parts", true));
        let mut held: Option<u64> = None;
        let mut act: Option<(RowAct, u64)> = None;
        let selecting = self.phone.selecting;
        if !ui.input(|i| i.pointer.any_down()) && !ui.input(|i| i.pointer.any_released()) {
            self.phone.held_fired = None;
        }
        let gap = if filter == self.phone.filter { self.phone.pull_gap } else { 0.0 };
        let list = egui::ScrollArea::vertical()
            .id_salt("phone_list")
            .auto_shrink([false, false])
            // Pulled down it stays at its top: the finger moves the gap.
            .scroll_source(if gap > 0.0 { egui::scroll_area::ScrollSource::NONE } else { egui::scroll_area::ScrollSource::ALL })
            .show(ui, |ui| {
                ui.add_space(gap);
                ui.spacing_mut().item_spacing.y = 10.0;
                let width = ui.available_width();
                for d in &rows {
                    let has_bar = matches!(d.status, Status::Downloading | Status::Paused | Status::Queued);
                    // An unfinished one in the look chosen in Settings.
                    let look = phone_flow::look();
                    let live = matches!(d.status, Status::Downloading);
                    let h = if has_bar { phone_flow::card_height(look, open) } else { 76.0 };
                    let (outer, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
                    let card = Rect::from_min_max(pos2(outer.left() + PAD, outer.top()), pos2(outer.right() - PAD, outer.bottom()));
                    let picked = self.phone.picked.contains(&d.id);
                    let p = ui.painter();
                    let fill = if picked {
                        with_alpha(pl().primary, 34)
                    } else if resp.is_pointer_button_down_on() {
                        pl().surface_lt
                    } else {
                        pl().surface
                    };
                    p.rect_filled(card, CornerRadius::same(CARD_R), fill);
                    // PC style has the file's picture and its own words to tap.
                    let pc = has_bar && look == "pc";
                    if has_bar {
                        let finishing = self.finishing(d);
                        let frac = if finishing.is_some() { self.finishing_share(d.id) } else { fraction(d) };
                        let (amount, speed, left) = card_facts(d, finishing, self.phases.get(&d.id).map(String::as_str));
                        let t = ui.input(|i| i.time) as f32;
                        let face = phone_flow::Face { name: &d.filename, frac, amount, speed, left, flow: self.phone.flows.get(&d.id), live, paused: matches!(d.status, Status::Paused), t, behind: pl().bg, open };
                        let taps = phone_flow::card_face(ui, card, look, if selecting && !pc { 40.0 } else { 0.0 }, &face);
                        if let Some(taps) = taps.filter(|_| !selecting) {
                            let hit = |r: Rect, key: &str| ui.interact(r.expand2(vec2(9.0, 9.0)), egui::Id::new(("phone_card", key, d.id)), Sense::click()).clicked();
                            if hit(taps.parts, "parts") {
                                open = !open;
                            }
                            if hit(taps.main, "main") {
                                act = Some((if face.paused { RowAct::Resume } else { RowAct::Pause }, d.id));
                            }
                            if hit(taps.cancel, "cancel") {
                                cancel = Some(d.id);
                            }
                        }
                        if live {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                        }
                    }
                    let p = ui.painter();
                    let bd = if picked { with_alpha(pl().primary, 160) } else { pl().card_bd };
                    p.rect_stroke(card, CornerRadius::same(CARD_R), Stroke::new(1.0_f32, bd), StrokeKind::Inside);

                    // Type tile (a check circle while selecting).
                    let kind = d.category();
                    let tile = Rect::from_min_size(pos2(card.left() + 14.0, card.top() + 16.0), vec2(TILE, TILE));
                    let tile = if pc { phone_flow::tile_at(card) } else if has_bar { Rect::from_center_size(pos2(card.left() + 28.0, card.center().y), vec2(28.0, 28.0)) } else { tile };
                    if selecting {
                        if picked {
                            p.circle_filled(tile.center(), 14.0, pl().primary);
                            glyph(p, Rect::from_center_size(tile.center(), vec2(18.0, 18.0)), Glyph::Check, Color32::WHITE);
                        } else {
                            p.circle_stroke(tile.center(), 13.0, Stroke::new(2.0_f32, pl().dim));
                        }
                    } else if !has_bar || pc {
                        if !self.paint_thumb(ui.ctx(), p, d, tile) {
                            file_tile(p, tile, kind);
                        }
                    }

                    // The one obvious action (none while selecting).
                    let action = match d.status {
                        Status::Downloading | Status::Queued => Some((Glyph::Pause, RowAct::Pause)),
                        Status::Paused => Some((Glyph::Play, RowAct::Resume)),
                        Status::Failed(_) => Some((Glyph::Retry, RowAct::FixIt)),
                        Status::Completed => Some((Glyph::Open, RowAct::OpenFile)),
                    };
                    let btn = if has_bar { phone_flow::button_at(look, card) } else { pos2(card.right() - 14.0 - ACT / 2.0, tile.center().y) };
                    let btn = Rect::from_center_size(btn, vec2(ACT, ACT));
                    if !selecting && !pc {
                        if let Some((g, a)) = action {
                            let done = matches!(d.status, Status::Completed);
                            let (fg, bg) = if has_bar { (pl().txt, Color32::TRANSPARENT) } else if done { (pl().success, with_alpha(pl().success, 30)) } else { (pl().primary, with_alpha(pl().primary, 30)) };
                            if icon_button(ui, btn, egui::Id::new(("phone_act", d.id)), g, fg, bg) {
                                act = Some((a, d.id));
                            }
                        }
                    }

                    // Name and status.
                    if !has_bar {
                        let x = tile.right() + 12.0;
                        let room = if selecting { card.right() - 14.0 - x } else { btn.left() - 10.0 - x };
                        let name = line(ui, &d.filename, 15.5, pl().txt, room);
                        let st_color = if matches!(d.status, Status::Failed(_)) { pl().error } else { pl().dim };
                        let status = line(ui, &status_line(d), 13.0, st_color, room);
                        let p = ui.painter();
                        put(p, pos2(x, tile.top() + 1.0), name, pl().txt);
                        put(p, pos2(x, tile.top() + 25.0), status, st_color);
                    }
                    // A long press: held still on the card for half a second.
                    let long = resp.is_pointer_button_down_on()
                        && ui.input(|i| {
                            i.pointer.press_start_time().is_some_and(|t| i.time - t > 0.5)
                                && i.pointer.press_origin().zip(i.pointer.latest_pos()).is_some_and(|(a, b)| a.distance(b) < 12.0)
                        });
                    if long && self.phone.held_fired != Some(d.id) {
                        self.phone.held_fired = Some(d.id);
                        held = Some(d.id);
                    } else if long {
                        // Already handled: wait for the finger to lift.
                    } else if resp.is_pointer_button_down_on() {
                        ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
                    }
                    if resp.secondary_clicked() {
                        held = Some(d.id);
                    } else if resp.clicked() && act.is_none() && self.phone.held_fired != Some(d.id) {
                        tapped = Some(d.id);
                    }
                }
                // Room so the last card can scroll above "Add link".
                ui.add_space(76.0);
            });
        if filter == self.phone.filter {
            self.pull_to_retry(ui, list.inner_rect, list.state.offset.y);
            if self.man.slid() {
                (tapped, act) = (None, None);
            }
            // Going down the list the Add button is out of the way; going up,
            // or at either end, it is back.
            let (at, end) = (list.state.offset.y, list.content_size.y - list.inner_rect.height());
            if at < 4.0 || at > end - 4.0 || at < self.phone.list_at - 2.0 {
                self.phone.fab_away = false;
            } else if at > self.phone.list_at + 2.0 {
                self.phone.fab_away = true;
            }
            self.phone.list_at = at;
        }
        if self.phone.card_parts != Some(open) {
            self.phone.card_parts = Some(open);
            crate::model::ui_pref_set_bool("phone_card_parts", open);
        }
        if let Some(id) = cancel {
            // Out of the list, after asking about what is downloaded.
            if self.downloads.iter().any(|d| d.id == id && d.downloaded_bytes > 0) {
                self.phone.open = Some(id);
                self.phone.confirm_delete = Some(id);
                self.phone.sheet_since = ui.input(|i| i.time);
            } else {
                self.do_row_act(RowAct::Remove, id);
            }
        } else if let Some(id) = held {
            self.phone.selecting = true;
            self.phone.picked.insert(id);
        } else if let Some((a, id)) = act {
            if matches!(a, RowAct::OpenFile) {
                self.phone_open_file(ui.ctx(), id);
            } else {
                self.do_row_act(a, id);
            }
        } else if let Some(id) = tapped {
            if self.phone.selecting {
                if !self.phone.picked.remove(&id) {
                    self.phone.picked.insert(id);
                }
                if self.phone.picked.is_empty() {
                    self.phone.selecting = false;
                }
            } else {
                self.phone.open = Some(id);
                self.phone.more = false;
                self.phone.confirm_delete = None;
                self.phone.sheet_since = ui.input(|i| i.time);
            }
        }
    }

    /// The list pulled down past its top: it follows the finger, and failed
    /// downloads start again when the finger lifts. With none failed it says
    /// so: a list that did not move looked broken (issue #76). Off with the
    /// switch in Settings.
    fn pull_to_retry(&mut self, ui: &egui::Ui, list: Rect, offset: f32) {
        let (pressed, released, down, origin, now) = ui.input(|i| {
            // Touched and let go within one frame: egui has forgotten where.
            let touched = i.events.iter().find_map(|e| match e {
                egui::Event::PointerButton { pos, pressed: true, .. } => Some(*pos),
                _ => None,
            });
            let origin = i.pointer.press_origin().or(touched);
            (i.pointer.primary_pressed(), i.pointer.primary_released(), i.pointer.primary_down(), origin, i.pointer.interact_pos())
        });
        if pressed {
            let free = origin.is_some_and(|o| list.contains(o) && ui.ctx().layer_id_at(o) == Some(ui.layer_id()));
            let can = free && !self.phone.selecting && crate::model::ui_pref_bool("pull_to_retry", true);
            self.phone.pull = can.then_some(0.0);
            // From the touch itself: a quick pull is over in a few frames.
            self.phone.pull_from = origin.filter(|_| offset <= 1.0);
        }
        let Some(was) = self.phone.pull else {
            // Let go: the list goes back up.
            if self.phone.pull_gap > 0.0 {
                let dt = ui.input(|i| i.stable_dt).min(0.05);
                self.phone.pull_gap *= (-dt * 16.0).exp();
                if self.phone.pull_gap < 0.5 {
                    self.phone.pull_gap = 0.0;
                }
                ui.ctx().request_repaint();
            }
            return;
        };
        let failed = self.downloads.iter().filter(|d| !d.prefetch && matches!(d.status, Status::Failed(_))).count();
        // A sideways swipe or a held card: not a pull.
        if self.phone.page_drag.is_some() || self.phone.held_fired.is_some() {
            self.phone.pull = None;
            ui.ctx().request_repaint();
            return;
        }
        if released || !down {
            // The finger's last way came with its lifting, after the last
            // frame: a quick pull did nothing without it.
            let was = match (self.phone.pull_from, now) {
                (Some(from), Some(n)) if released => pull_of(self.man.lifted().map_or(n, |l| l.1) - from),
                _ => was,
            };
            self.phone.pull = None;
            ui.ctx().request_repaint();
            if was >= PULL_ENOUGH && failed == 0 {
                self.phone_note("Nothing to try again: no download has failed");
            } else if was >= PULL_ENOUGH {
                self.retry_all_failed();
                self.phone_note(&if failed == 1 { "Trying 1 failed download again".to_string() } else { format!("Trying {failed} failed downloads again") });
            }
            return;
        }
        let Some(n) = now else { return };
        // Scrolled down still: the pull begins where the list reaches its top.
        if offset > 1.0 {
            self.phone.pull_from = None;
            self.phone.pull = Some(0.0);
            self.phone.pull_gap = 0.0;
            return;
        }
        let pull = pull_of(n - *self.phone.pull_from.get_or_insert(n));
        self.phone.pull = Some(pull);
        self.phone.pull_gap = pull;
        if pull <= 0.0 {
            return;
        }
        ui.ctx().request_repaint();
        let ready = pull >= PULL_ENOUGH && failed > 0;
        let text = if failed == 0 {
            crate::i18n::t("No failed downloads").to_string()
        } else {
            format!("{} ({failed})", crate::i18n::t(if ready { "Let go to try again" } else { "Pull down to try again" }))
        };
        let font = egui::FontId::proportional(14.0);
        let p = ui.painter().with_clip_rect(list);
        let col = if ready { Color32::WHITE } else { pl().txt };
        let w = p.layout_no_wrap(text.clone(), font.clone(), col).size().x + 56.0;
        let pill = Rect::from_center_size(pos2(list.center().x, list.top() - 22.0 + pull), vec2(w.min(list.width() - 2.0 * PAD), 38.0));
        p.rect(pill, 19.0, if ready { pl().primary } else { pl().surface_lt }, Stroke::new(1.0_f32, pl().card_bd), egui::StrokeKind::Inside);
        // The arrow turns as the finger goes, all the way round when enough.
        let c = pos2(pill.left() + 22.0, pill.center().y);
        let turn = (pull / PULL_ENOUGH).min(1.0) * std::f32::consts::TAU;
        let at = |a: f32, r: f32| c + vec2(a.cos(), a.sin()) * r;
        let arc: Vec<egui::Pos2> = (0..=20).map(|i| at(turn + i as f32 / 20.0 * 5.0, 7.0)).collect();
        p.add(egui::Shape::line(arc, Stroke::new(2.0_f32, col)));
        let end = turn + 5.0;
        p.add(egui::Shape::convex_polygon(vec![at(end - 0.1, 11.0), at(end - 0.1, 3.0), at(end + 0.65, 7.0)], col, Stroke::NONE));
        crate::shaped::draw(&p, pos2(pill.left() + 40.0, pill.center().y), Align2::LEFT_CENTER, &text, font, col);
        ui.ctx().request_repaint();
    }

    /// Where a finished download's file is (None when it is gone).
    fn phone_file_of(&self, id: u64) -> Option<std::path::PathBuf> {
        let d = self.downloads.iter().find(|d| d.id == id)?;
        let p = std::path::Path::new(&d.save_dir).join(&d.filename);
        p.exists().then_some(p)
    }

    fn phone_open_file(&mut self, ctx: &egui::Context, id: u64) {
        match self.phone_file_of(id) {
            Some(p) => open_path(&p, false),
            None => self.phone_toast(ctx, "The file isn't there any more"),
        }
    }

    /// "Add link", floating over the list's bottom right. Its mark moves
    /// while a copied link waits to be added.
    fn phone_fab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let now = ctx.input(|i| i.time);
        let link = copied_link();
        let waits = !link.is_empty() && link != self.phone.link_used && !self.downloads.iter().any(|d| d.url == link);
        let mut t = 1.0;
        if waits {
            // Once at once, then again every few seconds.
            const PLAY: f64 = 1.05;
            const EVERY: f64 = 3.6;
            let at = (now - *self.phone.link_since.get_or_insert(now)) % EVERY;
            if at < PLAY {
                t = (at / PLAY) as f32;
                ctx.request_repaint();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(EVERY - at));
            }
        } else {
            self.phone.link_since = None;
        }
        let there = ctx.animate_bool_with_time(egui::Id::new("phone_fab_there"), !self.phone.fab_away, 0.18);
        if there <= 0.01 {
            return;
        }
        let full = ui.max_rect();
        let d = 48.0;
        let fab = Rect::from_min_size(pos2(full.right() - PAD - d, full.bottom() - 12.0 - d + (1.0 - there) * 72.0), vec2(d, d));
        let r = ui.interact(fab, egui::Id::new("phone_fab"), Sense::click());
        let p = ui.painter();
        let c = fab.center();
        // A tiny bounce as the halves meet.
        let hit = (1.0 - (t - 0.44).abs() / 0.07).max(0.0);
        p.circle_filled(c, d / 2.0 + 2.5, pl().bg);
        p.circle_filled(c, d / 2.0 * (1.0 + 0.07 * hit), if r.is_pointer_button_down_on() { super::theme::mix(pl().primary, pl().bg, 0.2) } else { pl().primary });
        link_mark(p, c, 1.0, t, Color32::WHITE);
        if r.clicked() {
            self.phone_open_add(ctx);
        }
    }

    /// The Queues page: the main queue and the named ones.
    fn phone_queues(&mut self, ui: &mut egui::Ui) {
        enum QAct {
            Start(Option<usize>),
            Stop(Option<usize>),
            Max(Option<usize>, i64),
            Delete(usize),
            Add,
        }
        let mut todo: Vec<QAct> = Vec::new();
        let mut times_changed = false;
        egui::ScrollArea::vertical().id_salt("phone_queues").auto_shrink([false, false]).show(ui, |ui| {
            ui.add_space(6.0);
            let w = ui.available_width();
            let names: Vec<Option<usize>> = std::iter::once(None).chain((0..self.queues.len()).map(Some)).collect();
            for q in names {
                let (name, running, max) = match q {
                    None => ("Main queue".to_string(), self.queue_running, self.max_concurrent),
                    Some(i) => (self.queues[i].name.clone(), self.queues[i].running, self.queues[i].max),
                };
                let qname = q.map(|i| self.queues[i].name.clone()).unwrap_or_default();
                let items: Vec<&DownloadItem> = self.downloads.iter().filter(|d| !d.prefetch && d.queue == qname).collect();
                let waiting = items.iter().filter(|d| matches!(d.status, Status::Queued | Status::Paused)).count();
                let active = items.iter().filter(|d| matches!(d.status, Status::Downloading)).count();
                let done = items.iter().filter(|d| matches!(d.status, Status::Completed)).count();
                let h = if q.is_some() { 206.0 } else { 156.0 };
                let (outer, _) = ui.allocate_exact_size(vec2(w, h + 10.0), Sense::hover());
                let card = Rect::from_min_max(pos2(outer.left() + PAD, outer.top()), pos2(outer.right() - PAD, outer.top() + h));
                let p = ui.painter();
                p.rect_filled(card, CornerRadius::same(CARD_R), pl().surface);
                p.rect_stroke(card, CornerRadius::same(CARD_R), Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
                glyph(p, Rect::from_center_size(pos2(card.left() + 26.0, card.top() + 28.0), vec2(22.0, 22.0)), Glyph::Queue, pl().primary);
                p.text(pos2(card.left() + 48.0, card.top() + 22.0), Align2::LEFT_CENTER, &name, FontId::proportional(17.0), pl().txt);
                let state = if running { "Running" } else { "Not running" };
                p.text(
                    pos2(card.left() + 48.0, card.top() + 42.0),
                    Align2::LEFT_CENTER,
                    format!("{state} · {active} downloading · {waiting} waiting · {done} done"),
                    FontId::proportional(12.5),
                    if running { pl().success } else { pl().dim },
                );
                let go = Rect::from_min_size(pos2(card.left() + 16.0, card.top() + 62.0), vec2(card.width() - 32.0, 44.0));
                if pill(ui, go, egui::Id::new(("phone_q_go", q.map(|i| i as i64).unwrap_or(-1))), if running { "Stop queue" } else { "Start queue" }, !running, false) {
                    todo.push(if running { QAct::Stop(q) } else { QAct::Start(q) });
                }
                // At the same time: − N +
                let row_y = card.top() + 130.0;
                ui.painter().text(pos2(card.left() + 16.0, row_y), Align2::LEFT_CENTER, "At the same time", FontId::proportional(14.0), pl().txt);
                let plus = Rect::from_center_size(pos2(card.right() - 16.0 - 18.0, row_y), vec2(36.0, 36.0));
                let minus = plus.translate(vec2(-84.0, 0.0));
                ui.painter().text(pos2((plus.center().x + minus.center().x) / 2.0, row_y), Align2::CENTER_CENTER, max.to_string(), FontId::proportional(17.0), pl().txt);
                let key = q.map(|i| i as i64).unwrap_or(-1);
                if icon_button(ui, minus, egui::Id::new(("phone_q_minus", key)), Glyph::Minus, pl().txt, with_alpha(pl().txt, 18)) {
                    todo.push(QAct::Max(q, -1));
                }
                if icon_button(ui, plus, egui::Id::new(("phone_q_plus", key)), Glyph::Plus, pl().txt, with_alpha(pl().txt, 18)) {
                    todo.push(QAct::Max(q, 1));
                }
                if let Some(i) = q {
                    // Start / stop times ("HH:MM", empty = never).
                    let ty = card.top() + 178.0;
                    let half = (card.width() - 32.0 - 52.0) / 2.0;
                    for (k, label) in [(0, "Start at"), (1, "Stop at")] {
                        let x = card.left() + 16.0 + k as f32 * (half + 8.0);
                        let field = Rect::from_min_size(pos2(x, ty - 18.0), vec2(half, 36.0));
                        ui.painter().rect_filled(field, CornerRadius::same(10), with_alpha(pl().txt, 14));
                        let value = if k == 0 { &mut self.queues[i].start_at } else { &mut self.queues[i].stop_at };
                        let edit = egui::TextEdit::singleline(value)
                            .id(egui::Id::new(("phone_q_time", i, k)))
                            .hint_text(format!("{label} HH:MM"))
                            .frame(false)
                            .font(FontId::proportional(14.0))
                            .vertical_align(egui::Align::Center);
                        if ui.put(field.shrink2(vec2(10.0, 2.0)), edit).changed() {
                            times_changed = true;
                        }
                    }
                    let del = Rect::from_center_size(pos2(card.right() - 16.0 - 22.0, ty), vec2(40.0, 40.0));
                    if icon_button(ui, del, egui::Id::new(("phone_q_del", i)), Glyph::Trash, pl().error, with_alpha(pl().error, 24)) {
                        todo.push(QAct::Delete(i));
                    }
                }
            }
            // A new queue.
            let (row, _) = ui.allocate_exact_size(vec2(w, 56.0), Sense::hover());
            let field = Rect::from_min_max(pos2(row.left() + PAD, row.top() + 6.0), pos2(row.right() - PAD - 100.0, row.bottom() - 6.0));
            ui.painter().rect_filled(field, CornerRadius::same(14), with_alpha(pl().txt, 14));
            ui.put(
                field.shrink2(vec2(14.0, 2.0)),
                egui::TextEdit::singleline(&mut self.phone.new_queue)
                    .id(egui::Id::new("phone_q_new"))
                    .hint_text("New queue's name")
                    .frame(false)
                    .font(FontId::proportional(15.0))
                    .vertical_align(egui::Align::Center),
            );
            let add = Rect::from_min_max(pos2(field.right() + 8.0, field.top()), pos2(row.right() - PAD, field.bottom()));
            if pill(ui, add, egui::Id::new("phone_q_add"), "Add", true, false) && !self.phone.new_queue.trim().is_empty() {
                todo.push(QAct::Add);
            }
            let note = wrapped(
                ui,
                "Move a download into a queue from its sheet. A queue with times starts and stops by itself each day while the app runs.",
                12.5,
                pl().dim,
                w - 2.0 * PAD,
                3,
            );
            let (r, _) = ui.allocate_exact_size(vec2(w, note.size().y + 10.0), Sense::hover());
            put(ui.painter(), pos2(r.left() + PAD, r.top() + 4.0), note, pl().dim);
            ui.add_space(20.0);
            crate::settings::keep_typing_in_view(ui);
        });
        if times_changed {
            let ok = |s: &str| s.trim().is_empty() || crate::model::parse_hhmm(s.trim()).is_some();
            if self.queues.iter().all(|q| ok(&q.start_at) && ok(&q.stop_at)) {
                self.save_ui_state();
            }
        }
        for a in todo {
            match a {
                QAct::Start(None) => self.start_queue(),
                QAct::Stop(None) => self.stop_queue(),
                QAct::Start(Some(i)) => {
                    self.queues[i].running = true;
                    self.fill_next();
                }
                QAct::Stop(Some(i)) => self.stop_named_queue(i),
                QAct::Max(q, by) => {
                    let cur = q.map(|i| self.queues[i].max).unwrap_or(self.max_concurrent) as i64;
                    let v = (cur + by).clamp(1, 16) as usize;
                    match q {
                        Some(i) => self.queues[i].max = v,
                        None => self.max_concurrent = v,
                    }
                    self.fill_next();
                    self.save_ui_state();
                }
                QAct::Delete(i) => {
                    let qn = self.queues[i].name.clone();
                    self.stop_named_queue(i);
                    for d in self.downloads.iter_mut().filter(|d| d.queue == qn) {
                        d.queue.clear();
                    }
                    self.queues.remove(i);
                    self.save_queue();
                    self.save_ui_state();
                }
                QAct::Add => {
                    let name = self.phone.new_queue.trim().to_string();
                    if name != "Main" && !self.queues.iter().any(|q| q.name == name) {
                        self.queues.push(crate::model::QueueDef { name, max: 2, ..Default::default() });
                        self.save_ui_state();
                    }
                    self.phone.new_queue.clear();
                }
            }
        }
    }

    /// The dimmed backdrop and the sheet's card rising from the bottom; the
    /// body is drawn by `body` inside it. False when the backdrop was tapped
    /// (the sheet should close).
    pub(super) fn phone_sheet(&mut self, ctx: &egui::Context, id: &str, body: impl FnOnce(&mut Self, &mut egui::Ui)) -> bool {
        let screen = ctx.screen_rect();
        let t = ((ctx.input(|i| i.time) - self.phone.sheet_since) / 0.18).clamp(0.0, 1.0) as f32;
        if t < 1.0 {
            ctx.request_repaint();
        }
        let ease = 1.0 - (1.0 - t).powi(3);
        let mut keep = true;
        egui::Area::new(egui::Id::new((id, "scrim")))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let r = ui.allocate_rect(screen, Sense::click());
                ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha((120.0 * ease) as u8));
                if r.clicked() {
                    keep = false;
                }
            });
        // Swipe down to close: a drag that starts on the sheet moves it with
        // the finger; let go far enough down and it closes, else it springs back.
        let off_id = egui::Id::new((id, "drag_off"));
        let rect_id = egui::Id::new((id, "sheet_rect"));
        let last_rect: Option<Rect> = ctx.data(|d| d.get_temp(rect_id));
        let (origin, latest, down) = ctx.input(|i| (i.pointer.press_origin(), i.pointer.latest_pos(), i.pointer.primary_down()));
        // (how far down, how fast (points/s), sliding away)
        let (mut off, mut speed, mut leaving): (f32, f32, bool) = ctx.data(|d| d.get_temp(off_id)).unwrap_or_default();
        let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.05);
        let height = last_rect.map_or(400.0, |r| r.height());
        // A list in the sheet that scrolls by itself (said each frame).
        let own: Option<Rect> = ctx.data_mut(|d| d.remove_temp::<Option<Rect>>(egui::Id::new("sheet_scrolls"))).flatten();
        let origin = origin.filter(|o| off > 0.0 || own.is_none_or(|r| !r.contains(*o)));
        match (down, origin, latest, last_rect) {
            // Where the sheet was when the finger came down: `r` moves with it.
            (true, Some(o), Some(l), Some(r)) if !leaving && r.translate(vec2(0.0, -off)).contains(o) => {
                let (dx, dy) = (l.x - o.x, l.y - o.y);
                if off > 0.0 || (dy > 12.0 && dy > dx.abs() * 1.5) {
                    let to = (dy - 12.0).max(0.0);
                    speed = speed * 0.6 + (to - off) / dt * 0.4;
                    off = to;
                    ctx.request_repaint();
                }
            }
            _ if off > 0.0 || leaving => {
                // Let go: away when far enough down or flicked, else back.
                leaving = leaving || speed > 900.0 || (off > (height / 3.0).min(160.0) && speed > -900.0);
                speed = 0.0;
                if leaving {
                    off += (height / 0.16) * dt;
                    keep = off < height;
                } else {
                    off *= (-dt * 18.0).exp();
                    if off < 0.5 {
                        off = 0.0;
                    }
                }
                ctx.request_repaint();
            }
            _ => {}
        }
        if !keep {
            (off, speed, leaving) = (0.0, 0.0, false);
        }
        ctx.data_mut(|d| d.insert_temp(off_id, (off, speed, leaving)));
        let area = egui::Area::new(egui::Id::new((id, "sheet")))
            .order(egui::Order::Tooltip)
            // Free to leave the screen: egui's default pushed it back up, so
            // it never followed the finger (nor rose when it opened).
            .constrain(false)
            .anchor(Align2::LEFT_BOTTOM, vec2(0.0, (1.0 - ease) * 120.0 + off))
            .show(ctx, |ui| {
                ui.set_width(screen.width());
                egui::Frame::new()
                    .fill(pl().modal_bg)
                    .stroke(Stroke::new(1.0_f32, pl().modal_bd))
                    .corner_radius(CornerRadius { nw: 24, ne: 24, sw: 0, se: 0 })
                    .inner_margin(egui::Margin { left: 20, right: 20, top: 10, bottom: 24 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // The grab handle.
                        let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                        ui.painter().rect_filled(Rect::from_center_size(h.center(), vec2(40.0, 4.0)), CornerRadius::same(2), with_alpha(pl().txt, 60));
                        body(self, ui);
                    });
            });
        ctx.data_mut(|d| d.insert_temp(rect_id, area.response.rect));
        keep
    }

    /// The ⋮ menu: sort, Pause all, Resume all, Select, Clear finished...
    fn phone_menu_sheet(&mut self, ctx: &egui::Context) {
        let mut close = false;
        let keep = self.phone_sheet(ctx, "phone_menu", |app, ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(egui::RichText::new("Sort by").size(13.0).color(pl().dim));
            ui.add_space(4.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            let opts = [(PhoneSort::Newest, "Newest"), (PhoneSort::Oldest, "Oldest"), (PhoneSort::Name, "Name"), (PhoneSort::Size, "Size")];
            let cw = (row.width() - 3.0 * 8.0) / 4.0;
            for (i, (s, label)) in opts.iter().enumerate() {
                let r = Rect::from_min_size(pos2(row.left() + i as f32 * (cw + 8.0), row.top()), vec2(cw, 40.0));
                if pill(ui, r, egui::Id::new(("phone_sort", i)), label, app.phone.sort == *s, false) {
                    app.phone.sort = *s;
                }
            }
            ui.add_space(10.0);
            if menu_row(ui, "pause", Glyph::Pause, "Pause all", false) {
                app.stop_all();
                close = true;
            }
            if menu_row(ui, "resume", Glyph::Play, "Resume all", false) {
                app.resume_all();
                close = true;
            }
            if menu_row(ui, "select", Glyph::Check, "Select downloads", false) {
                app.phone.selecting = true;
                close = true;
            }
            if menu_row(ui, "clear", Glyph::Close, "Clear finished from the list", false) {
                let ids: Vec<u64> = app.downloads.iter().filter(|d| matches!(d.status, Status::Completed)).map(|d| d.id).collect();
                for id in ids {
                    app.do_row_act(RowAct::Remove, id);
                }
                close = true;
            }
            let wifi_only = crate::model::ui_pref_bool("phone_wifi_only", false);
            if menu_row(ui, "wifi", Glyph::Check, if wifi_only { "Wi-Fi only: on (tap to allow mobile data)" } else { "Wi-Fi only: off (downloads use mobile data)" }, false) {
                crate::model::ui_pref_set_bool("phone_wifi_only", !wifi_only);
                app.phone.wifi_checked = None;
                close = true;
            }
            if menu_row(ui, "pcs", Glyph::Share, "PC & phone: send between them", false) {
                app.phone.pcs = true;
                app.phone.sheet_since = ui.input(|i| i.time);
                close = true;
            }
            if menu_row(ui, "history", Glyph::Clock, "Download history", false) {
                crate::history::spawn();
                close = true;
            }
            if menu_row(ui, "folder", Glyph::Folder, "Open the download folder", false) {
                open_path(&crate::model::default_download_dir(), false);
                close = true;
            }
            if menu_row(ui, "browser", Glyph::Globe, "Find a video with the Browser", false) {
                os_browser("");
                close = true;
            }
            if menu_row(ui, "settings", Glyph::Settings, "Settings", false) {
                Self::open_settings_window();
                close = true;
            }
            let new = !super::phone_update::now().tag.is_empty();
            if menu_row(ui, "about", Glyph::Download, if new { "About: a new version is out" } else { "About and updates" }, false) {
                Self::open_phone_about();
                close = true;
            }
        });
        if !keep || close {
            self.phone.menu = false;
        }
    }

    /// A link copied on a paired PC: the Add sheet opens with it; in the
    /// background a notice says so too.
    pub(crate) fn take_offered_links(&mut self, background: bool) {
        // The PC sent this very link as a download meanwhile ("Send to
        // phone"): it runs already, the Add sheet has nothing to ask.
        if self.phone.adding && !self.phone.add_link.is_empty() && crate::remote::just_taken(&self.phone.add_link) {
            self.phone.adding = false;
            self.phone.add_link.clear();
        }
        for (url, from) in crate::remote::take_offers() {
            if crate::remote::just_taken(&url) {
                continue;
            }
            let who = if from.is_empty() { "your PC".to_string() } else { from };
            self.phone_take_link(&url);
            self.phone_note(&format!("Link copied on {who}"));
            #[cfg(target_os = "android")]
            if background {
                crate::android::call("notify", &[&format!("Link from {who}"), &url]);
            }
            let _ = background;
        }
    }

    pub(crate) fn phone_note(&mut self, text: &str) {
        self.phone.toast = Some((text.to_string(), -1.0));
    }

    /// "PC & phone": paired computers, pairing (both ways at once), and
    /// whether computers may send to this phone.
    fn phone_pcs_sheet(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.phone.pair_rx {
            if let Ok(r) = rx.try_recv() {
                self.phone.pair_msg = match r {
                    Ok(name) => {
                        self.phone.pair_code.clear();
                        format!("Paired with {name}. Both can send to each other now.")
                    }
                    Err(e) => e,
                };
                self.phone.pair_rx = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
        }
        let keep = self.phone_sheet(ctx, "phone_pcs", |app, ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(egui::RichText::new("PC & phone").size(20.0).color(pl().txt));
            let small = |ui: &mut egui::Ui, t: &str| {
                let g = wrapped(ui, t, 13.5, pl().dim, ui.available_width(), 6);
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
                put(ui.painter(), r.min, g, pl().dim);
            };
            small(ui, "Pair once: then this phone and your PC can send links, unfinished downloads and finished files to each other (same Wi-Fi).");
            ui.add_space(4.0);

            let field = |ui: &mut egui::Ui, text: &mut String, id: &str, hint: &str| {
                egui::Frame::new()
                    .fill(with_alpha(pl().txt, 14))
                    .stroke(Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(id)).hint_text(hint).frame(false).font(FontId::proportional(16.0)).text_color(pl().txt).desired_width(ui.available_width()))
                    });
            };
            // ---- paired computers ----
            let pcs = crate::sendto::links();
            if !pcs.is_empty() {
                ui.label(egui::RichText::new("Paired").size(13.0).color(pl().dim));
                for (c, link) in &pcs {
                    let editing = app.phone.renaming.as_ref().is_some_and(|(a, _)| *a == c.address);
                    if editing {
                        let mut text = app.phone.renaming.as_ref().map(|(_, n)| n.clone()).unwrap_or_default();
                        field(ui, &mut text, "pc_rename", "A name, e.g. Office PC");
                        let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 42.0), Sense::hover());
                        let half = (row.width() - 8.0) / 2.0;
                        let save = Rect::from_min_size(row.min, vec2(half, row.height()));
                        let cancel = Rect::from_min_size(pos2(row.left() + half + 8.0, row.top()), vec2(half, row.height()));
                        if pill(ui, save, egui::Id::new(("pc_rn_ok", &c.address)), "Save name", true, false) {
                            crate::sendto::rename(&c.address, &text);
                            app.phone.renaming = None;
                        } else if pill(ui, cancel, egui::Id::new(("pc_rn_no", &c.address)), "Cancel", false, false) {
                            app.phone.renaming = None;
                        } else {
                            app.phone.renaming = Some((c.address.clone(), text));
                        }
                        continue;
                    }
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
                    let p = ui.painter();
                    let host = c.address.split("://").nth(1).unwrap_or(&c.address).to_string();
                    p.text(pos2(row.left(), row.top() + 14.0), Align2::LEFT_CENTER, &c.name, FontId::proportional(16.0), pl().txt);
                    p.text(pos2(row.left(), row.top() + 34.0), Align2::LEFT_CENTER, link_text(*link).unwrap_or(&host), FontId::proportional(12.0), link_color(*link));
                    let rm = Rect::from_min_max(pos2(row.right() - 88.0, row.top() + 6.0), pos2(row.right(), row.bottom() - 6.0));
                    let rn = Rect::from_min_max(pos2(rm.left() - 92.0, row.top() + 6.0), pos2(rm.left() - 8.0, row.bottom() - 6.0));
                    if pill(ui, rn, egui::Id::new(("pc_rn", &c.address)), "Rename", false, false) {
                        app.phone.renaming = Some((c.address.clone(), c.name.clone()));
                    }
                    if pill(ui, rm, egui::Id::new(("pc_rm", &c.address)), "Remove", false, true) {
                        crate::sendto::forget(&c.address);
                    }
                }
                ui.add_space(6.0);
            }

            // ---- pair with a computer ----
            ui.label(egui::RichText::new("Pair with a computer").size(13.0).color(pl().dim));
            small(ui, "On the PC: Settings > Remote control > turn it on. Scan the QR code it shows, or find it below (same Wi-Fi) and type the code.");
            if let Some(rx) = &app.phone.find_rx {
                if let Ok(v) = rx.try_recv() {
                    app.phone.found = v;
                    app.phone.find_rx = None;
                    app.phone.finding_done = true;
                } else {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
                }
            }
            {
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
                if pill(ui, row, egui::Id::new("pc_scan"), "Scan the PC's QR code", true, false) {
                    #[cfg(target_os = "android")]
                    let _ = crate::android::call("scan_qr", &[]);
                }
            }
            let finding = app.phone.find_rx.is_some();
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
            if pill(ui, row, egui::Id::new("pc_find"), if finding { "Looking on this Wi-Fi…" } else { "Find computers on this Wi-Fi" }, false, false) && !finding {
                let (tx, rx) = std::sync::mpsc::channel();
                crate::threads::go(move || {
                    let _ = tx.send(crate::sendto::discover());
                });
                app.phone.find_rx = Some(rx);
                app.phone.found.clear();
            }
            let found = app.phone.found.clone();
            for (name, address) in &found {
                let host = address.split("://").nth(1).unwrap_or(address).to_string();
                let chosen = app.phone.pair_addr == host;
                let (row, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
                let p = ui.painter();
                p.rect_filled(row, CornerRadius::same(14), if chosen { with_alpha(pl().primary, 40) } else { with_alpha(pl().txt, 10) });
                p.text(pos2(row.left() + 16.0, row.top() + 17.0), Align2::LEFT_CENTER, name, FontId::proportional(16.0), pl().txt);
                p.text(pos2(row.left() + 16.0, row.top() + 37.0), Align2::LEFT_CENTER, &host, FontId::proportional(12.0), pl().dim);
                p.text(pos2(row.right() - 16.0, row.center().y), Align2::RIGHT_CENTER, if chosen { "chosen" } else { "tap to choose" }, FontId::proportional(13.0), pl().dim);
                if resp.clicked() {
                    app.phone.pair_addr = host;
                }
            }
            if app.phone.finding_done && found.is_empty() && !finding {
                small(ui, "No computer answered. Check that Remote control is on there and both are on the same Wi-Fi, or type its address.");
            }
            field(ui, &mut app.phone.pair_addr, "pair_addr", "PC address, e.g. 192.168.1.20:8765");
            field(ui, &mut app.phone.pair_code, "pair_code", "Code (6 digits)");
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::hover());
            let busy = app.phone.pair_rx.is_some();
            if pill(ui, row, egui::Id::new("pair_go"), if busy { "Pairing…" } else { "Pair" }, true, false)
                && !busy
                && !app.phone.pair_addr.trim().is_empty()
                && !app.phone.pair_code.trim().is_empty()
            {
                // This phone listens too, so the pairing works both ways.
                crate::model::ui_pref_set_bool("remote_enabled", true);
                app.remote_tick();
                let (tx, rx) = std::sync::mpsc::channel();
                let (addr, code) = (app.phone.pair_addr.clone(), app.phone.pair_code.clone());
                crate::threads::go(move || {
                    let r = crate::sendto::pair(&addr, &code, "").map(|c| c.name).map_err(|e| format!("Could not pair: {e:#}"));
                    let _ = tx.send(r);
                });
                app.phone.pair_rx = Some(rx);
                app.phone.pair_msg.clear();
            }
            if !app.phone.pair_msg.is_empty() {
                let m = app.phone.pair_msg.clone();
                small(ui, &m);
            }
            ui.add_space(6.0);

            // ---- this phone ----
            ui.label(egui::RichText::new("This phone").size(13.0).color(pl().dim));
            let mut mine = app.phone.my_name.clone().unwrap_or_else(crate::sendto::this_computer);
            field(ui, &mut mine, "my_device_name", "This phone's name");
            if app.phone.my_name.as_deref() != Some(mine.as_str()) {
                crate::model::ui_pref_set_str("device_name", mine.trim());
                app.phone.my_name = Some(mine);
            }
            small(ui, "Computers see this phone by this name.");
            let on = crate::model::ui_pref_bool("remote_enabled", false);
            if menu_row(ui, "pcs_listen", Glyph::Check, if on { "Computers can send to this phone: on" } else { "Computers can send to this phone: off" }, false) {
                crate::model::ui_pref_set_bool("remote_enabled", !on);
                app.remote_tick();
            }
            if on {
                let port = crate::model::ui_pref_str("remote_port", "").trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(crate::remote::DEFAULT_PORT);
                let addr = crate::remote::lan_address().map(|ip| format!("{ip}:{port}")).unwrap_or_else(|| "not on Wi-Fi".into());
                let code = crate::remote::current_code().map(|(c, _)| c);
                small(ui, &format!("To pair from the PC (Settings > Remote control > Send to another computer): address {addr}{}", code.as_ref().map(|c| format!(", code {c}")).unwrap_or_default()));
                let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 44.0), Sense::hover());
                if pill(ui, row, egui::Id::new("pcs_code"), if code.is_some() { "New code" } else { "Show a pairing code" }, false, false) {
                    crate::remote::new_code();
                }
            }
        });
        if !keep {
            self.phone.pcs = false;
        }
    }

    /// "Delete the picked downloads" with or without their files.
    fn phone_bulk_delete_sheet(&mut self, ctx: &egui::Context) {
        let mut act: Option<RowAct> = None;
        let n = self.phone.picked.len();
        let keep = self.phone_sheet(ctx, "phone_bulk", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            ui.label(egui::RichText::new(format!("Delete {n} download{}?", if n == 1 { "" } else { "s" })).size(19.0).color(pl().txt));
            ui.label(egui::RichText::new("Remove them from the list only, or delete their files from this phone too.").size(14.0).color(pl().dim));
            ui.add_space(6.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let left = Rect::from_min_size(row.min, vec2(half, row.height()));
            let right = Rect::from_min_size(pos2(left.right() + 12.0, row.top()), vec2(half, row.height()));
            if pill(ui, left, egui::Id::new("phone_bulk_keep"), "List only", false, false) {
                act = Some(RowAct::Remove);
            }
            if pill(ui, right, egui::Id::new("phone_bulk_files"), "Files too", true, true) {
                act = Some(RowAct::RemoveFile);
            }
        });
        if let Some(a) = act {
            let ids: Vec<u64> = self.phone.picked.iter().copied().collect();
            for id in ids {
                self.do_row_act(a, id);
            }
            self.phone.picked.clear();
            self.phone.selecting = false;
            self.phone.confirm_bulk = false;
        } else if !keep {
            self.phone.confirm_bulk = false;
        }
    }

    /// "This site needs a login" (login_dlg.rs) as the phone's sheet.
    fn phone_login_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.login_dlg.take() else { return };
        if !self.downloads.iter().any(|d| d.id == dlg.id) {
            return;
        }
        if !std::mem::replace(&mut dlg.shown, true) {
            self.phone.sheet_since = ctx.input(|i| i.time);
        }
        let (mut go, mut cancel) = (false, false);
        let keep = self.phone_sheet(ctx, "phone_login", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(egui::RichText::new("This site needs a login").size(20.0).color(pl().txt));
            let g = wrapped(ui, &dlg.why(), 13.5, if dlg.again { pl().error } else { pl().dim }, ui.available_width(), 4);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y), Sense::hover());
            put(ui.painter(), r.min, g, pl().dim);
            let field = |ui: &mut egui::Ui, text: &mut String, id: &str, hint: &str, secret: bool| {
                egui::Frame::new()
                    .fill(with_alpha(pl().txt, 14))
                    .stroke(Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(egui::TextEdit::singleline(text).id(egui::Id::new(id)).password(secret).hint_text(hint).frame(false).font(FontId::proportional(16.0)).text_color(pl().txt).desired_width(ui.available_width()))
                    })
                    .inner
            };
            field(ui, &mut dlg.user, "phone_login_user", "User name", false);
            let pass = field(ui, &mut dlg.pass, "phone_login_pass", "Password", true);
            go = pass.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if let Some(e) = &dlg.error {
                ui.label(egui::RichText::new(e).size(13.0).color(pl().error));
            }
            if menu_row(ui, "login_keep", Glyph::Check, if dlg.keep { "Remember for this site: on" } else { "Remember for this site: off" }, false) {
                dlg.keep = !dlg.keep;
            }
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let left = Rect::from_min_size(row.min, vec2(half, row.height()));
            let right = Rect::from_min_size(pos2(left.right() + 12.0, row.top()), vec2(half, row.height()));
            cancel = pill(ui, left, egui::Id::new("phone_login_cancel"), "Cancel", false, false);
            go |= pill(ui, right, egui::Id::new("phone_login_go"), "Try again", true, false);
        });
        if keep && !cancel {
            self.login_dlg = Some(dlg);
            if go {
                self.apply_login();
            }
        }
    }

    fn phone_add_sheet(&mut self, ctx: &egui::Context) {
        let mut pick_folder = false;
        let mut pick_torrent = false;
        let keep = self.phone_sheet(ctx, "phone_add", |app, ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(egui::RichText::new("Add a download").size(20.0).color(pl().txt));
            let field = |ui: &mut egui::Ui, text: &mut String, id: &str, hint: &str, room: f32| {
                egui::Frame::new()
                    .fill(with_alpha(pl().txt, 14))
                    .stroke(Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin { left: 14, right: 14 + room as i8, top: 12, bottom: 12 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .id(egui::Id::new(id))
                                .hint_text(hint)
                                .frame(false)
                                .font(FontId::proportional(16.0))
                                .text_color(pl().txt)
                                .desired_width(ui.available_width()),
                        )
                    })
                    .inner
            };
            let link = field(ui, &mut app.phone.add_link, "phone_add_link", "Paste or type a link", 84.0);
            if app.phone.focus_link {
                app.phone.focus_link = false;
                link.request_focus();
            }
            if link.changed() {
                app.phone.add_error.clear();
                app.add_quality.clear();
                    app.add_lang.clear();
            }
            // Paste (and × once there is a link).
            let y = link.rect.center().y;
            // The field's inside right edge (the box spans the sheet).
            let edge = ui.max_rect().right() - 14.0;
            if app.phone.add_link.is_empty() {
                if pill(ui, Rect::from_min_max(pos2(edge - 76.0, y - 18.0), pos2(edge + 4.0, y + 18.0)), egui::Id::new("phone_add_paste"), "Paste", false, false) {
                    let clip = clip_text();
                    app.phone.add_link = first_link(&clip).unwrap_or_else(|| clip.trim().to_string());
                    app.phone.add_error.clear();
                }
            } else {
                // Both inside the box, 8 points from its edge.
                let x = Rect::from_center_size(pos2(edge + 14.0 - 8.0 - 18.0, y), vec2(36.0, 36.0));
                if icon_button(ui, x, egui::Id::new("phone_add_clear"), Glyph::Close, pl().dim, with_alpha(pl().txt, 14)) {
                    app.phone.add_link.clear();
                    app.phone.add_error.clear();
                    link.request_focus();
                }
                let pr = x.translate(vec2(-42.0, 0.0));
                if icon_button(ui, pr, egui::Id::new("phone_add_paste2"), Glyph::Paste, pl().dim, with_alpha(pl().txt, 14)) {
                    let clip = clip_text();
                    app.phone.add_link = first_link(&clip).unwrap_or_else(|| clip.trim().to_string());
                    app.add_quality.clear();
                    app.add_lang.clear();
                }
            }

            // What the link is: a video's title, a file's size.
            let url = app.phone.add_link.trim().to_string();
            let is_yt = has_qualities(&url);
            if !url.is_empty() && app.probe_done_for == url {
                let mut facts = Vec::new();
                if let Some(n) = &app.probe_name {
                    facts.push(n.clone());
                }
                if let Some(s) = app.probe_size.filter(|s| *s > 0) {
                    facts.push(crate::model::format_bytes(s));
                }
                if app.probing && facts.is_empty() {
                    facts.push("Checking the link…".to_string());
                }
                // A video's picture beside them.
                if let Some(pic) = app.picture_of(&url) {
                    let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 60.0), Sense::hover());
                    let tile = Rect::from_min_size(row.min, vec2(96.0, 60.0));
                    let p = ui.painter().clone();
                    if !app.paint_picture(ui.ctx(), &p, pic, url.clone(), tile) {
                        p.rect_filled(tile, 12.0, with_alpha(pl().txt, 14));
                        glyph(&p, Rect::from_center_size(tile.center(), vec2(20.0, 20.0)), Glyph::Play, pl().dim);
                    }
                    // The size on its own line: a long title pushed it away.
                    let size = app.probe_size.filter(|s| *s > 0).map(crate::model::format_bytes);
                    let name = app.probe_name.clone().or_else(|| if app.probing { Some("Checking the link…".to_string()) } else { None });
                    let lines: Vec<_> = [(name, 2), (size, 1)]
                        .into_iter()
                        .filter_map(|(t, n)| Some(wrapped(ui, &t?, 13.5, pl().dim, row.width() - 108.0, n)))
                        .collect();
                    let mut y = row.center().y - lines.iter().map(|g| g.size().y).sum::<f32>() / 2.0;
                    for g in lines {
                        let h = g.size().y;
                        put(&p, pos2(tile.right() + 12.0, y), g, pl().dim);
                        y += h;
                    }
                } else if !facts.is_empty() {
                    let g = wrapped(ui, &facts.join(" · "), 13.5, pl().dim, ui.available_width(), 2);
                    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                    put(ui.painter(), r.min, g, pl().dim);
                }
            }
            // A video: its qualities as chips.
            if is_yt {
                ui.label(egui::RichText::new(if app.add_yt_sides.is_empty() && app.probing { "Quality · reading this video's qualities…" } else { "Quality" }).size(13.0).color(pl().dim));
                egui::ScrollArea::horizontal()
                    .id_salt("phone_add_q")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let link = app.phone.add_link.trim().to_string();
                            for (k, l) in qualities_of(&link, &app.add_yt_sides) {
                                let k = k.as_str();
                                // Only the qualities this video has: picture
                                // sizes wait until its list is read.
                                let numeric = k.ends_with('p');
                                if numeric && app.add_yt_sides.is_empty() {
                                    continue;
                                }
                                let mut label = l.replace(" · fastest", "").replace(" (4K)", "");
                                // Its size, when the video's list named it.
                                let side = if numeric {
                                    k.trim_end_matches('p').parse::<u64>().ok()
                                } else if k.is_empty() {
                                    app.add_yt_sides.first().copied()
                                } else {
                                    Some(0)
                                };
                                if let Some(bytes) = side.and_then(|sd| crate::youtube::known_size(&link, sd)) {
                                    label = format!("{label} · {}{}", if k == "mp3" || k == "aac" { "~" } else { "" }, crate::model::format_bytes(bytes));
                                }
                                let on = k.eq_ignore_ascii_case(app.add_quality.trim());
                                if choice_chip(ui, &label, on) && !on {
                                    app.add_quality = k.to_string();
                                    // Its size is known from the list; reading the
                                    // link again emptied the chips for a moment.
                                    app.probe_size = side.and_then(|sd| crate::youtube::known_size(&link, sd));
                                    if !is_youtube_video_link(&link) {
                                        // A post: ask for the size (its chips stay).
                                        app.probe_done_for.clear();
                                    }
                                }
                            }
                        });
                    });
            }
            // Its sound in several languages: which one.
            let tracks = crate::youtube::sound_tracks(&app.phone.add_link);
            if is_yt && !tracks.is_empty() {
                ui.label(egui::RichText::new("Sound language").size(13.0).color(pl().dim));
                egui::ScrollArea::horizontal()
                    .id_salt("phone_add_sound")
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let now = app.add_sound();
                            for (i, (code, name)) in tracks.iter().enumerate() {
                                // The first is the original: nothing to ask for.
                                let on = if now.is_empty() { i == 0 } else { *code == now };
                                if choice_chip(ui, name, on) && !on {
                                    app.add_lang = if i == 0 { String::new() } else { code.clone() };
                                }
                            }
                        });
                    });
            }
            // A video that is part of a playlist: the whole list instead.
            let list = if crate::engine::is_youtube_list(&url) { Some(url.clone()) } else { crate::engine::video_in_list(&url).map(|l| l.1) };
            if let Some(list) = list {
                if menu_row(ui, "phone_add_list", Glyph::Queue, "Download the whole playlist", false) {
                    app.list_playlist(list);
                    app.phone.adding = false;
                    app.phone.add_link.clear();
                    app.phone_note("Reading the playlist…");
                }
            }
            // Only a part of it: from where to where.
            if is_yt && menu_row(ui, "phone_add_part", Glyph::Clock, if app.phone.part { "Only a part: from, to" } else { "Only a part of the video" }, false) {
                app.phone.part = !app.phone.part;
                (app.add_part_from, app.add_part_to) = Default::default();
            }
            if is_yt && app.phone.part {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let half = (ui.available_width() - 10.0) / 2.0;
                    for (k, text, hint) in [(0, &mut app.add_part_from, "From, 1:30"), (1, &mut app.add_part_to, "To, 5:40")] {
                        ui.allocate_ui(vec2(half, 46.0), |ui| {
                            field(ui, text, if k == 0 { "phone_part_a" } else { "phone_part_b" }, hint, 0.0);
                        });
                    }
                });
            }
            field(ui, &mut app.phone.add_name, "phone_add_name", "File name (optional)", 0.0);

            // Where it goes, with Change.
            let dir = if app.phone.add_folder.is_empty() {
                crate::model::default_download_dir().to_string_lossy().into_owned()
            } else {
                app.phone.add_folder.clone()
            };
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 40.0), Sense::hover());
            glyph(ui.painter(), Rect::from_center_size(pos2(row.left() + 11.0, row.center().y), vec2(20.0, 20.0)), Glyph::Folder, pl().dim);
            let shown = line(ui, &short_dir(&dir), 14.0, pl().txt, row.width() - 140.0);
            put(ui.painter(), pos2(row.left() + 30.0, row.center().y - shown.size().y / 2.0), shown, pl().txt);
            let change = Rect::from_min_max(pos2(row.right() - 96.0, row.top() + 2.0), pos2(row.right(), row.bottom() - 2.0));
            if pill(ui, change, egui::Id::new("phone_add_dir"), "Change", false, false) {
                pick_folder = true;
            }
            if !app.phone.add_error.is_empty() {
                ui.label(egui::RichText::new(&app.phone.add_error).size(13.0).color(pl().error));
            }
            ui.add_space(2.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let later = Rect::from_min_size(row.min, vec2(half, row.height()));
            let go = Rect::from_min_size(pos2(later.right() + 12.0, row.top()), vec2(half, row.height()));
            let enter = link.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if pill(ui, later, egui::Id::new("phone_add_later"), "Later", false, false) {
                app.phone_commit_add(false);
            }
            if pill(ui, go, egui::Id::new("phone_add_go"), "Download", true, false) || enter {
                app.phone_commit_add(true);
            }
            // Or let a paired computer download it.
            for (i, c) in crate::sendto::computers().iter().enumerate() {
                let link = app.phone.add_link.trim().to_string();
                let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
                ui.painter().text(row.center(), Align2::CENTER_CENTER, format!("Download it on {} instead", c.name), FontId::proportional(14.0), pl().primary);
                if r.clicked() && crate::model::is_download_url(&link) {
                    let name = app.phone.add_name.trim().to_string();
                    let name = if name.is_empty() { app.probe_name.clone().filter(|_| app.probe_done_for == link).unwrap_or_default() } else { name };
                    crate::sendto::send_link_in_background(link, name, app.add_quality_full(), c.clone());
                    app.phone_note(&format!("Sending to {}…", c.name));
                    app.phone.adding = false;
                    let _ = i;
                }
            }
            // A .torrent file from the phone.
            let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
            ui.painter().text(row.center(), Align2::CENTER_CENTER, "Open a .torrent file", FontId::proportional(14.0), pl().primary);
            if r.clicked() {
                pick_torrent = true;
            }
        });
        // Pickers wait for the user: after the sheet is drawn, not inside it.
        let now = if self.phone.add_folder.is_empty() { crate::model::default_download_dir() } else { self.phone.add_folder.clone().into() };
        if let Some(d) = crate::platform::ask_path(ctx, "phone_add_dir", pick_folder, move || rfd::FileDialog::new().set_directory(now).pick_folder()) {
            self.phone.add_folder = d.to_string_lossy().into_owned();
        }
        if let Some(f) = crate::platform::ask_path(ctx, "phone_add_torrent", pick_torrent, || rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).pick_file()) {
            self.phone.add_link = f.to_string_lossy().into_owned();
            self.phone.add_error.clear();
        }
        if !keep {
            self.phone.adding = false;
        }
        if !self.phone.adding && self.phone.part {
            self.phone.part = false;
            (self.add_part_from, self.add_part_to) = Default::default();
        }
    }

    /// Hand the sheet's link to the desktop's own add path.
    fn phone_commit_add(&mut self, start: bool) {
        let link = self.phone.add_link.trim().to_string();
        if link.is_empty() {
            self.phone.add_error = "Paste a link first.".to_string();
            return;
        }
        // Several links pasted at once (a list from a chat or a page): each
        // one is its own download, with the sheet's folder.
        let many = many_links(&link);
        if many.len() > 1 {
            let folder = self.phone.add_folder.clone();
            let mut added = 0;
            for l in &many {
                if self.downloads.iter().any(|d| d.url == *l) {
                    continue;
                }
                self.add_url = l.clone();
                self.add_file.clear();
                self.add_dir = folder.clone();
                self.add_quality.clear();
        self.add_lang.clear();
                self.show_add = false;
                self.commit_add(start);
                if self.show_add {
                    self.show_add = false;
                } else {
                    added += 1;
                }
            }
            self.phone.adding = false;
            self.phone.add_link.clear();
            self.phone.add_folder.clear();
            self.phone.filter = PhoneFilter::All;
            self.phone.toast = Some((format!("{added} of {} links added", many.len()), -1.0));
            return;
        }
        let local_torrent = link.to_ascii_lowercase().ends_with(".torrent") && std::path::Path::new(&link).is_file();
        if !link.contains("://") && !link.starts_with("magnet:") && !local_torrent {
            self.phone.add_error = "That doesn't look like a link. It should start with https://".to_string();
            return;
        }
        let log_before = self.log.len();
        self.add_url = link;
        self.add_file = self.phone.add_name.trim().to_string();
        // No name typed: the video's title the sheet already read (never
        // its id or "download_N.bin" first), with the chosen kind's extension.
        if self.add_file.is_empty() {
            if let Some(n) = self.probe_name.clone().filter(|_| self.probe_done_for == self.add_url) {
                let q = self.add_quality.trim().to_ascii_lowercase();
                let ext = match q.as_str() {
                    "mp3" | "audio" => Some("mp3"),
                    "m4a" | "audio-m4a" => Some("m4a"),
                    "aac" | "audio-aac" => Some("aac"),
                    _ if has_qualities(&self.add_url) => Some("mp4"),
                    _ => None,
                };
                self.add_file = match ext {
                    Some(e) => format!("{}.{e}", std::path::Path::new(&n).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or(n.clone())),
                    None => n,
                };
            }
        }
        self.add_dir = self.phone.add_folder.clone();
        if let Some((_, referer, cookie, headers)) = self.phone.add_from.take_if(|f| f.0 == self.add_url) {
            (self.add_referer, self.add_cookie, self.add_headers) = (referer, cookie, headers);
        }
        self.show_add = false;
        self.commit_add(start);
        if self.show_add {
            // It refused: its reason is the last line it logged.
            self.show_add = false;
            let why = self.log.get(log_before..).and_then(|l| l.last()).map(|l| {
                let l = l.split_once("] ").map(|(_, r)| r).unwrap_or(l);
                let l = l.strip_prefix("Add download: ").unwrap_or(l);
                let mut c = l.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
            });
            self.phone.add_error = why.unwrap_or_else(|| "Couldn't add that link.".to_string());
            return;
        }
        self.phone.adding = false;
        self.phone.add_link.clear();
        self.phone.add_name.clear();
        self.phone.add_folder.clear();
        self.phone.asked_folder.clear();
        self.add_quality.clear();
        self.add_lang.clear();
        self.phone.filter = PhoneFilter::All;
    }

    /// The open download is unfinished: it has the PC's kind of window.
    fn phone_has_window(&self) -> bool {
        self.phone.open.and_then(|id| self.downloads.iter().find(|d| d.id == id)).is_some_and(|d| matches!(d.status, Status::Downloading | Status::Queued | Status::Paused))
    }

    /// An unfinished download, laid out as the PC's progress window: its
    /// percent and name, four tabs, the whole file's bar, then Part Info
    /// with the segments and their table. ⋮ has everything else.
    fn phone_window(&mut self, ctx: &egui::Context, id: u64) {
        use crate::dm::{dm_icon, DmIcon, DM_OK, DM_YEL};
        let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else { return };
        let flow = self.phone.flows.get(&id).cloned();
        let live = matches!(d.status, Status::Downloading);
        let torrent = crate::torrent::is_torrent(&d.url);
        let finishing = self.finishing(&d);
        let share = self.finishing_share(id);
        let frac = if finishing.is_some() { share } else { fraction(&d) };
        let phase = self.tasks.get(&id).and_then(|t| t.shared.phase.lock().ok().map(|p| p.clone())).unwrap_or_default();
        let swarm = self.tasks.get(&id).and_then(|t| t.shared.torrent.lock().ok().and_then(|g| g.clone()));
        let limit = self.tasks.get(&id).map_or(d.limit_kbps, |t| t.shared.limit_bps.load(Ordering::SeqCst) / 1024);
        let mut open = *self.phone.parts_open.get_or_insert_with(|| crate::model::ui_pref_bool("phone_parts_open", true));
        let mut tab = self.phone.win_tab;
        if tab == 3 && self.phone.log_tail.as_ref().is_none_or(|(i, t, _)| *i != id || t.elapsed().as_millis() > 1000) {
            let text = crate::engine::job_log_path(&id.to_string()).and_then(|p| std::fs::read(p).ok()).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            let mut last: Vec<String> = text.lines().rev().filter(|l| !l.trim().is_empty()).take(4).map(str::to_string).collect();
            last.reverse();
            self.phone.log_tail = Some((id, Instant::now(), last));
        }
        let (mut more, mut close, mut act, mut copy_log) = (false, false, None::<RowAct>, false);
        let (mut new_limit, mut new_conns) = (None::<u64>, None::<usize>);

        let keep = self.phone_sheet(ctx, "phone_window", |app, ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            let t = ui.input(|i| i.time) as f32;
            // A touch target somewhat larger than what is drawn.
            let tap = |ui: &mut egui::Ui, r: Rect, key: &str| ui.interact(r.expand2(vec2(6.0, 8.0)), egui::Id::new(("phone_win", key, id)), Sense::click()).clicked();

            // ---- percent-name, more, close ----
            let (r, _) = ui.allocate_exact_size(vec2(w, 32.0), Sense::hover());
            let y = r.center().y;
            let p = ui.painter().clone();
            let c = pos2(r.left() + 9.0, y);
            let st = Stroke::new(1.8_f32, pl().acc);
            p.circle_stroke(c, 9.0, st);
            p.line_segment([c - vec2(0.0, 4.5), c + vec2(0.0, 4.0)], st);
            p.line_segment([c + vec2(-3.5, 0.8), c + vec2(0.0, 4.3)], st);
            p.line_segment([c + vec2(3.5, 0.8), c + vec2(0.0, 4.3)], st);
            let x_btn = Rect::from_center_size(pos2(r.right() - 9.0, y), vec2(20.0, 20.0));
            let m_btn = x_btn.translate(vec2(-38.0, 0.0));
            let title = match frac {
                Some(f) => format!("{}%-{}", (f * 100.0) as u32, d.filename),
                None => d.filename.clone(),
            };
            let g = line(ui, &title, 15.5, pl().dm_txt, m_btn.left() - 12.0 - (r.left() + 27.0));
            let gh = g.size().y;
            put(&p, pos2(r.left() + 27.0, y - gh / 2.0), g, pl().dm_txt);
            dm_icon(&p, x_btn, DmIcon::Close, pl().dm_dim, 2.0);
            for k in -1..=1 {
                p.circle_filled(m_btn.center() + vec2(0.0, k as f32 * 5.5), 1.7, pl().dm_dim);
            }
            close = tap(ui, x_btn, "close");
            more = tap(ui, m_btn, "more");

            // ---- the tabs, as on the PC: icon and word, the open one underlined ----
            let (r, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
            p.line_segment([pos2(r.left() - 20.0, r.bottom()), pos2(r.right() + 20.0, r.bottom())], Stroke::new(1.0_f32, pl().dm_line));
            for (i, (icon, name)) in [(DmIcon::Info, "Info"), (DmIcon::Chart, "Speed"), (DmIcon::Sliders, "Settings"), (DmIcon::Doc, "Log")].into_iter().enumerate() {
                let cell = Rect::from_min_size(pos2(r.left() + i as f32 * w / 4.0, r.top()), vec2(w / 4.0, r.height()));
                let on = tab == i as u8;
                let color = if on { pl().dm_txt } else { pl().dm_dim };
                let g = p.layout_no_wrap(name.to_string(), if on { semi(13.0) } else { FontId::proportional(13.0) }, color);
                let x = cell.center().x - (g.size().x + 20.0) / 2.0;
                dm_icon(&p, Rect::from_min_size(pos2(x, cell.center().y - 7.5), vec2(15.0, 15.0)), icon, color, 2.0);
                p.galley(pos2(x + 20.0, cell.center().y - g.size().y / 2.0), g, color);
                if on {
                    p.rect_filled(Rect::from_min_max(pos2(cell.left() + 3.0, r.bottom() - 2.0), pos2(cell.right() - 3.0, r.bottom())), CornerRadius::same(1), pl().acc);
                }
                if ui.interact(cell, egui::Id::new(("phone_win_tab", i)), Sense::click()).clicked() {
                    tab = i as u8;
                }
            }

            // ---- the tab's page ----
            ui.add_space(9.0);
            let (r, _) = ui.allocate_exact_size(vec2(w, 78.0), Sense::hover());
            let row = |i: usize| r.top() + 26.0 * i as f32 + 13.0;
            match tab {
                0 => {
                    let half = (w - 20.0) / 2.0;
                    let status = match (&finishing, live) {
                        (Some(f), _) => f.clone(),
                        // What it does before the first byte ("Finding peers").
                        (None, true) => stage_text(&d, Some(&phase)).unwrap_or_else(|| "Downloading".to_string()),
                        _ if matches!(d.status, Status::Paused) => "Paused".to_string(),
                        _ => "Waiting".to_string(),
                    };
                    let eta = crate::model::format_eta(&d);
                    let left = if finishing.is_some() {
                        app.finishing_left(id).map(|t| t.trim_end_matches(" left").to_string()).unwrap_or_else(|| "Almost done".into())
                    } else if live && !eta.is_empty() {
                        eta.trim_end_matches(" left").to_string()
                    } else {
                        "-".into()
                    };
                    let size = d.total_bytes.filter(|t| *t > 0).map(crate::model::format_bytes).unwrap_or_else(|| "Unknown".into());
                    let speed = if live && finishing.is_none() && d.speed_bps > 0.0 { crate::model::format_speed(d.speed_bps) } else { "-".into() };
                    let cells = [
                        ("Status", status, if live { pl().dm_txt } else { DM_YEL }),
                        ("Speed", speed, pl().dm_txt),
                        ("Size", size, pl().dm_txt),
                        ("Time left", left, pl().dm_txt),
                        ("Downloaded", crate::model::format_bytes(d.downloaded_bytes), pl().dm_txt),
                        ("Resume", if d.resumable { "Yes".into() } else if d.downloaded_bytes > 0 { "No".into() } else { "-".into() }, if d.resumable { DM_OK } else { pl().dm_lbl }),
                    ];
                    for (i, (k, v, color)) in cells.into_iter().enumerate() {
                        let x = r.left() + (i % 2) as f32 * (half + 20.0);
                        let kr = p.text(pos2(x, row(i / 2)), Align2::LEFT_CENTER, k, FontId::proportional(13.0), pl().dm_dim);
                        let g = line(ui, &v, 13.0, color, x + half - kr.right() - 8.0);
                        let s = g.size();
                        put(&p, pos2(x + half - s.x, row(i / 2) - s.y / 2.0), g, color);
                    }
                }
                1 => {
                    let speed = if live { crate::model::format_speed(d.speed_bps) } else { "-".into() };
                    p.text(pos2(r.left(), r.top() + 9.0), Align2::LEFT_CENTER, speed, semi(14.0), pl().dm_txt);
                    let n = flow.as_ref().map_or(0, Flow::connected);
                    let what = if torrent { "peers" } else { "connections" };
                    p.text(pos2(r.right(), r.top() + 9.0), Align2::RIGHT_CENTER, format!("{n} {what}"), FontId::proportional(13.0), pl().dm_dim);
                    let none = std::collections::VecDeque::new();
                    phone_flow::graph(&p, Rect::from_min_max(pos2(r.left(), r.top() + 22.0), r.max), flow.as_ref().map_or(&none, |f| &f.hist), live);
                }
                2 => {
                    let label = |i: usize, t: &str| p.text(pos2(r.left(), row(i)), Align2::LEFT_CENTER, t, FontId::proportional(13.0), pl().dm_dim);
                    // Speed limit for this download, while it runs.
                    label(0, "Speed limit");
                    let mut x = r.right();
                    for (k, name) in [(5120, "5 MB"), (2048, "2 MB"), (1024, "1 MB"), (512, "512 KB"), (0, "Off")] {
                        let on = limit == k;
                        let g = p.layout_no_wrap(name.to_string(), FontId::proportional(12.0), if on { Color32::WHITE } else { pl().dm_dim });
                        let b = Rect::from_min_max(pos2(x - g.size().x - 14.0, row(0) - 10.0), pos2(x, row(0) + 10.0));
                        p.rect(b, CornerRadius::same(10), if on { pl().acc } else { Color32::TRANSPARENT }, Stroke::new(1.0_f32, if on { pl().acc } else { pl().dm_box_bd }), StrokeKind::Inside);
                        p.galley(b.center() - g.size() / 2.0, g, pl().dm_dim);
                        if ui.interact(b.expand2(vec2(2.0, 3.0)), egui::Id::new(("phone_win_limit", k)), Sense::click()).clicked() {
                            new_limit = Some(k);
                        }
                        x = b.left() - 5.0;
                    }
                    // − value + on the two lines below.
                    let step = |ui: &mut egui::Ui, i: usize, value: &str, wide: f32, key: &str| -> i32 {
                        let next = Rect::from_center_size(pos2(r.right() - 12.0, row(i)), vec2(24.0, 22.0));
                        let prev = next.translate(vec2(-wide - 24.0, 0.0));
                        let mut by = 0;
                        for (b, sign) in [(prev, -1), (next, 1)] {
                            p.rect_stroke(b, CornerRadius::same(6), Stroke::new(1.0_f32, pl().dm_box_bd), StrokeKind::Inside);
                            let st = Stroke::new(1.6_f32, pl().dm_txt);
                            p.line_segment([b.center() - vec2(4.5, 0.0), b.center() + vec2(4.5, 0.0)], st);
                            if sign > 0 {
                                p.line_segment([b.center() - vec2(0.0, 4.5), b.center() + vec2(0.0, 4.5)], st);
                            }
                            if ui.interact(b.expand2(vec2(8.0, 2.0)), egui::Id::new(("phone_win_step", key, sign)), Sense::click()).clicked() {
                                by = sign;
                            }
                        }
                        p.text(pos2((prev.right() + next.left()) / 2.0, row(i)), Align2::CENTER_CENTER, value, FontId::proportional(13.0), pl().dm_txt);
                        by
                    };
                    if torrent {
                        label(1, "Peers");
                        p.text(pos2(r.right(), row(1)), Align2::RIGHT_CENTER, "As many as there are", FontId::proportional(13.0), pl().dm_txt);
                    } else {
                        label(1, "Connections");
                        let by = step(ui, 1, &d.connections.to_string(), 44.0, "conns");
                        if by != 0 {
                            new_conns = Some((d.connections as i32 + by).clamp(1, 32) as usize);
                        }
                    }
                    label(2, "Bar style");
                    let styles = crate::bars::STYLES;
                    let now = crate::bars::current();
                    let at = styles.iter().position(|(k, _)| *k == now).unwrap_or(0);
                    let by = step(ui, 2, styles[at].1, 160.0, "bar");
                    if by != 0 {
                        crate::bars::set(styles[(at as i32 + by).rem_euclid(styles.len() as i32) as usize].0);
                    }
                }
                _ => {
                    let lines = app.phone.log_tail.as_ref().map(|t| t.2.clone()).unwrap_or_default();
                    if lines.is_empty() {
                        p.text(r.center(), Align2::CENTER_CENTER, "Nothing logged yet", FontId::proportional(13.0), pl().dm_dim);
                    }
                    for (i, l) in lines.iter().enumerate() {
                        let g = line(ui, l, 11.5, pl().dm_dim, w);
                        put(&p, pos2(r.left(), r.top() + i as f32 * 19.5), g, pl().dm_dim);
                    }
                    if ui.interact(r, egui::Id::new("phone_win_log"), Sense::click()).clicked() {
                        copy_log = !lines.is_empty();
                    }
                }
            }

            // ---- the whole file's bar, in the PC's bar styles ----
            let style = crate::bars::current();
            ui.add_space(8.0 + crate::bars::room(&style));
            let (track, _) = ui.allocate_exact_size(vec2(w, 12.0), Sense::hover());
            if frac.is_none() && live {
                phone_flow::whole_bar(&p, track, None, true, true, t);
            } else {
                let hist: Vec<f64> = flow.as_ref().map(|f| f.hist.iter().copied().collect()).unwrap_or_default();
                let best = hist.iter().copied().fold(0.0, f64::max);
                let speed = if best > 0.0 { (d.speed_bps / best).min(1.0) as f32 } else { 0.0 };
                crate::bars::paint(&p, track, frac.unwrap_or(0.0), &style, &crate::bars::Ctx { t, live, speed, hist: &hist, parts: None });
            }
            ui.add_space(10.0);

            // ---- Part Info ----
            let (r, _) = ui.allocate_exact_size(vec2(w, 34.0), Sense::hover());
            p.line_segment([pos2(r.left() - 20.0, r.top()), pos2(r.right() + 20.0, r.top())], Stroke::new(1.0_f32, pl().dm_line));
            let y = r.center().y + 1.0;
            dm_icon(&p, Rect::from_center_size(pos2(r.left() + 6.0, y), vec2(13.0, 13.0)), if open { DmIcon::ChevronUp } else { DmIcon::Chevron }, pl().dm_dim, 2.0);
            let count = |k: &str| swarm.as_ref().and_then(|s| s.get(k)).and_then(|v| v.as_u64()).unwrap_or(0);
            let head = if torrent { format!("{} seeds  ·  {} peers", count("seeds"), count("peers")) } else { "Part Info".to_string() };
            let hr = p.text(pos2(r.left() + 18.0, y), Align2::LEFT_CENTER, head, FontId::proportional(13.0), pl().dm_dim);
            if tap(ui, Rect::from_min_max(pos2(r.left(), hr.top()), hr.max), "parts") {
                open = !open;
                crate::model::ui_pref_set_bool("phone_parts_open", open);
            }
            let cancel = p.text(pos2(r.right(), y), Align2::RIGHT_CENTER, "Cancel", FontId::proportional(13.5), pl().dm_dim);
            let paused = matches!(d.status, Status::Paused);
            let main = p.text(pos2(cancel.left() - 22.0, y), Align2::RIGHT_CENTER, if paused { "Resume" } else { "Pause" }, FontId::proportional(13.5), pl().dm_txt);
            let icon = Rect::from_center_size(pos2(main.left() - 10.0, y), vec2(13.0, 13.0));
            dm_icon(&p, icon, if paused { DmIcon::Play } else { DmIcon::Pause }, pl().dm_txt, 2.0);
            if tap(ui, main.union(icon), "main") {
                act = Some(if paused { RowAct::Resume } else { RowAct::Pause });
            }
            if tap(ui, cancel, "cancel") {
                // As on the PC: it stops, what came is kept, the window goes.
                act = (!paused).then_some(RowAct::Pause);
                close = true;
            }
            let (strip, _) = ui.allocate_exact_size(vec2(w, 6.0), Sense::hover());
            phone_flow::part_strip(&p, strip, flow.as_ref(), live);
            if open {
                ui.add_space(3.0);
                let (r, _) = ui.allocate_exact_size(vec2(w, phone_flow::ROW * (phone_flow::ROWS + 1) as f32), Sense::hover());
                if let Some(f) = &flow {
                    if phone_flow::part_table(ui, r, f, live, id) {
                        ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new("sheet_scrolls"), Some(r)));
                    }
                } else {
                    p.text(r.center(), Align2::CENTER_CENTER, "Its parts show here while it runs", FontId::proportional(13.0), pl().dm_dim);
                }
            }
            if live {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            }
        });

        self.phone.win_tab = tab;
        self.phone.parts_open = Some(open);
        if let Some(k) = new_limit {
            if let Some(t) = self.tasks.get(&id) {
                t.shared.limit_bps.store(k * 1024, Ordering::SeqCst);
            }
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.limit_kbps = k;
            }
            self.save_queue();
        }
        if let Some(n) = new_conns {
            if let Some(t) = self.tasks.get(&id) {
                t.shared.want_conns.store(n as u64, Ordering::SeqCst);
            }
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.connections = n;
            }
            self.save_queue();
        }
        if copy_log {
            if let Some(text) = crate::engine::job_log_path(&id.to_string()).and_then(|p| std::fs::read_to_string(p).ok()) {
                clip_set(&text);
                self.phone_toast(ctx, "Log copied");
            }
        }
        if let Some(a) = act {
            self.do_row_act(a, id);
        }
        if more {
            self.phone.more = true;
        }
        if close || !keep {
            self.phone.open = None;
        }
    }

    fn phone_item_sheet(&mut self, ctx: &egui::Context, id: u64) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else { return };
        // Its connections, while it runs.
        let flow = self.phone.flows.get(&id).cloned();
        let file = self.phone_file_of(id);
        let queues: Vec<String> = self.queues.iter().map(|q| q.name.clone()).collect();
        let mut act: Option<RowAct> = None;
        let mut close = false;
        let mut copied = false;
        let mut file_act: Option<u8> = None;
        let mut send_to: Option<usize> = None;
        let confirming = self.phone.confirm_delete == Some(id);
        let keep = self.phone_sheet(ctx, "phone_item", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let w = ui.available_width();
            let kind = d.category();
            let (head, _) = ui.allocate_exact_size(vec2(w, TILE), Sense::hover());
            let tile = Rect::from_min_size(head.min, vec2(TILE, TILE));
            let p = ui.painter();
            if !_app.paint_thumb(ui.ctx(), p, &d, tile) {
                file_tile(p, tile, kind);
            }
            let name = wrapped(ui, &d.filename, 17.0, pl().txt, w - TILE - 12.0, 2);
            let ny = head.center().y - name.size().y / 2.0;
            put(ui.painter(), pos2(tile.right() + 12.0, ny), name, pl().txt);
            ui.add_space(4.0);

            let failed = matches!(d.status, Status::Failed(_));
            let finishing = _app.finishing(&d);
            let share = _app.finishing_share(d.id);
            let st = wrapped(ui, &finishing.clone().or_else(|| stage_text(&d, _app.phases.get(&d.id).map(String::as_str))).unwrap_or_else(|| status_line(&d)), 14.0, if failed { pl().error } else { pl().dim }, w, 4);
            let (r, _) = ui.allocate_exact_size(st.size(), Sense::hover());
            put(ui.painter(), r.min, st, pl().dim);
            if !matches!(d.status, Status::Completed) {
                let live = matches!(d.status, Status::Downloading);
                let (bar, _) = ui.allocate_exact_size(vec2(w, 8.0), Sense::hover());
                let frac = if finishing.is_some() { share } else { fraction(&d) };
                phone_flow::whole_bar(ui.painter(), bar, frac, live, true, ui.input(|i| i.time) as f32);
                if live {
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                }
            }
            ui.add_space(4.0);

            // The figures, two to a row.
            let mut figs: Vec<(&str, String)> = Vec::new();
            let size = d.total_bytes.filter(|t| *t > 0).map(crate::model::format_bytes).unwrap_or_else(|| "Unknown".into());
            figs.push(("File size", size));
            figs.push(("Downloaded", crate::model::format_bytes(d.downloaded_bytes)));
            if matches!(d.status, Status::Downloading) {
                figs.push(("Speed", if finishing.is_some() { "All downloaded".into() } else { crate::model::format_speed(d.speed_bps) }));
                let eta = crate::model::format_eta(&d);
                figs.push(("Time left", if finishing.is_some() { _app.finishing_left(d.id).map(|t| t.trim_end_matches(" left").to_string()).unwrap_or_else(|| "Almost done".into()) } else if eta.is_empty() { "—".into() } else { eta }));
                figs.push((if crate::torrent::is_torrent(&d.url) { "Peers" } else { "Connections" }, flow.as_ref().map_or(1, Flow::connected).to_string()));
            }
            figs.push(("Resume", if d.resumable { "Yes".into() } else if d.downloaded_bytes > 0 { "No".into() } else { "Not known yet".into() }));
            figs.push(("Added", d.created_at.format("%b %-d, %H:%M").to_string()));
            figs.push(("Queue", if d.queue.is_empty() { "Main".into() } else { d.queue.clone() }));
            let colw = (w - 12.0) / 2.0;
            for pair in figs.chunks(2) {
                let (row, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
                for (i, (k, v)) in pair.iter().enumerate() {
                    let x = row.left() + i as f32 * (colw + 12.0);
                    ui.painter().text(pos2(x, row.top() + 8.0), Align2::LEFT_CENTER, *k, FontId::proportional(12.0), pl().dim);
                    let g = line(ui, v, 14.5, pl().txt, colw);
                    put(ui.painter(), pos2(x, row.top() + 18.0), g, pl().txt);
                }
            }
            if let Status::Failed(e) = &d.status {
                let detail = error_detail(e, &d.url);
                if !detail.is_empty() {
                    let g = wrapped(ui, &detail, 12.0, pl().dim, w, 3);
                    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                    put(ui.painter(), r.min, g, pl().dim);
                }
            }
            // Where it goes, and its address (a tap copies it).
            let fact = |ui: &mut egui::Ui, g: Glyph, text: &str, id: &str| -> bool {
                let galley = wrapped(ui, text, 13.0, pl().dim, w - 30.0, 2);
                let (r, resp) = ui.allocate_exact_size(vec2(w, galley.size().y.max(22.0)), Sense::click());
                glyph(ui.painter(), Rect::from_min_size(r.min, vec2(18.0, 18.0)), g, pl().dim);
                put(ui.painter(), pos2(r.left() + 28.0, r.top() + 1.0), galley, pl().dim);
                let _ = id;
                resp.clicked()
            };
            fact(ui, Glyph::Folder, &short_dir(&d.save_dir), "dir");
            if fact(ui, Glyph::Link, &format!("{}  (tap to copy)", d.url), "url") {
                copied = true;
            }
            ui.add_space(6.0);

            // A finished file: Open, Share, Folder.
            if matches!(d.status, Status::Completed) && file.is_some() && !confirming {
                let (row, _) = ui.allocate_exact_size(vec2(w, 62.0), Sense::hover());
                let third = (row.width() - 16.0) / 3.0;
                for (i, (g, label)) in [(Glyph::Open, "Open"), (Glyph::Share, "Share"), (Glyph::Folder, "Folder")].iter().enumerate() {
                    let r = Rect::from_min_size(pos2(row.left() + i as f32 * (third + 8.0), row.top()), vec2(third, row.height()));
                    if tool_pill(ui, r, egui::Id::new(("phone_file_act", i)), *g, label) {
                        file_act = Some(i as u8);
                    }
                }
            }
            // A site the phone cannot read by itself: its page in the app's
            // browser, which catches the video while it plays.
            if let Status::Failed(why) = &d.status {
                if why.contains("yt-dlp") && d.url.starts_with("http") && !confirming {
                    let (row, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
                    if pill(ui, row, egui::Id::new("phone_find_in_browser"), "Find the video in Browser", true, false) {
                        os_browser(&d.url);
                    }
                }
            }
            // Send to a paired computer: a finished file goes itself, an
            // unfinished one with what is downloaded so far.
            if !confirming {
                for (i, c) in crate::sendto::computers().iter().enumerate() {
                    let (row, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
                    // A failed download: the PC has more tools (yt-dlp, FFmpeg, its
                    // browser's cookies), so offer it first and highlighted.
                    let failed = matches!(d.status, Status::Failed(_));
                    let label = if matches!(d.status, Status::Completed) {
                        format!("Send the file to {}", c.name)
                    } else if failed {
                        format!("Try it on {} instead", c.name)
                    } else {
                        format!("Continue on {}", c.name)
                    };
                    if pill(ui, row, egui::Id::new(("phone_send_to", i)), &label, failed, false) {
                        send_to = Some(i);
                    }
                }
            }
            // A torrent: choose its files.
            if crate::torrent::is_torrent(&d.url) && !confirming {
                let (row, _) = ui.allocate_exact_size(vec2(w, 44.0), Sense::hover());
                if pill(ui, row, egui::Id::new("phone_torrent_files"), "Choose the torrent's files", false, false) {
                    act = Some(RowAct::TorrentFiles);
                }
            }
            // Move to another queue (unfinished downloads, when there are queues).
            if !queues.is_empty() && !matches!(d.status, Status::Completed) && !confirming {
                ui.horizontal_wrapped(|ui| {
                    ui.label(egui::RichText::new("Queue:").size(13.0).color(pl().dim));
                    let current = d.queue.clone();
                    let names: Vec<String> = std::iter::once("Main".to_string()).chain(queues.iter().cloned()).collect();
                    for (i, n) in names.iter().enumerate() {
                        let on = (i == 0 && current.is_empty()) || *n == current;
                        if ui.selectable_label(on, n).clicked() && !on {
                            act = Some(RowAct::MoveToQueue(i as u8));
                        }
                    }
                });
            }

            if confirming {
                ui.label(egui::RichText::new("Delete the file from this phone too?").size(15.0).color(pl().txt));
                ui.add_space(2.0);
            }
            let (row, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let left = Rect::from_min_size(row.min, vec2(half, row.height()));
            let right = Rect::from_min_size(pos2(left.right() + 12.0, row.top()), vec2(half, row.height()));
            if confirming {
                if pill(ui, left, egui::Id::new("phone_keep_file"), "Keep the file", false, false) {
                    act = Some(RowAct::Remove);
                }
                if pill(ui, right, egui::Id::new("phone_del_file"), "Delete it", true, true) {
                    act = Some(RowAct::RemoveFile);
                }
            } else {
                let main = match d.status {
                    Status::Downloading | Status::Queued => Some(("Pause", RowAct::Pause)),
                    Status::Paused => Some(("Resume", RowAct::Resume)),
                    Status::Failed(_) if _app.can_fix(&d) => Some(("Fix it", RowAct::FixIt)),
                    Status::Failed(_) => Some(("Try again", RowAct::Resume)),
                    Status::Completed => Some(("Download again", RowAct::Redownload)),
                };
                if pill(ui, left, egui::Id::new("phone_remove"), "Remove", false, true) {
                    if matches!(d.status, Status::Completed) || d.downloaded_bytes > 0 {
                        // A file (or part of one) is on the phone: ask.
                        request_confirm(ui.ctx(), id);
                    } else {
                        act = Some(RowAct::Remove);
                    }
                }
                if let Some((label, a)) = main {
                    let primary = !matches!(d.status, Status::Completed);
                    if pill(ui, right, egui::Id::new("phone_main_act"), label, primary, false) {
                        act = Some(a);
                    }
                }
            }
        });
        if let Some(want) = take_confirm(ctx) {
            self.phone.confirm_delete = Some(want);
        }
        if copied {
            clip_set(&d.url);
            self.phone_toast(ctx, "Link copied");
        }
        if let Some(i) = send_to {
            if matches!(d.status, Status::Completed) {
                if let Some(to) = crate::sendto::computers().get(i).cloned() {
                    self.phone_note(&format!("Sending {} to {}…", d.filename, to.name));
                    crate::sendto::send_in_background(d.clone(), to);
                }
                // Home shows how far it is.
                self.phone.open = None;
                self.phone.tab = PhoneTab::Downloads;
            } else {
                if let Some(to) = crate::sendto::computers().get(i) {
                    self.phone_note(&format!("Sending {} to {} with what is downloaded so far…", d.filename, to.name));
                }
                self.send_row_to(id, i);
                self.phone.open = None;
            }
        }
        if let (Some(i), Some(f)) = (file_act, file.as_ref()) {
            match i {
                0 => open_path(f, false),
                1 => os_share(f),
                _ => open_path(f, true),
            }
        }
        if let Some(a) = act {
            let removing = matches!(a, RowAct::Remove | RowAct::RemoveFile);
            self.do_row_act(a, id);
            if removing {
                close = true;
            }
        }
        if !keep || close {
            self.phone.open = None;
            self.phone.confirm_delete = None;
        }
    }

    // ---- the Android side's hooks (src/android.rs) ----

    /// The app's work without drawing: while Android shows another screen
    /// (the browser, another app) or a screen of ours is over the list.
    #[allow(dead_code)]
    /// The newest download that failed here and that a paired PC may manage
    /// (it has yt-dlp, FFmpeg and the browser's cookies).
    fn pc_tip_row(&self) -> Option<(u64, String)> {
        self.downloads
            .iter()
            .rev()
            .find(|d| !d.prefetch && self.phone.ran.contains(&d.id) && !self.phone.pc_tip_done.contains(&d.id) && matches!(&d.status, Status::Failed(e) if pc_may_manage(e)))
            .map(|d| (d.id, d.filename.clone()))
    }

    fn note_running(&mut self) {
        for d in &self.downloads {
            if matches!(d.status, Status::Downloading) {
                self.phone.ran.insert(d.id);
                // Started again: a new failure may be offered again.
                self.phone.pc_tip_done.remove(&d.id);
                self.phone.pc_tip_told.remove(&d.id);
            }
        }
    }

    /// "X does not recognise this phone": pairing again is the only way, so
    /// Home says so before anything is sent.
    fn phone_pair_again(&mut self, ui: &mut egui::Ui) {
        let Some((pc, _)) = crate::sendto::links().into_iter().find(|(c, l)| *l == crate::sendto::Link::Forgotten && !self.phone.pair_later.contains(&c.token)) else { return };
        let w = ui.available_width() - 2.0 * PAD - 32.0;
        let title = wrapped(ui, &format!("Pair with {} again", pc.name), 15.0, pl().txt, w, 2);
        let why = wrapped(ui, "It does not recognise this phone any more, so nothing can be sent. On the PC open Settings > Remote control and press Show code.", 13.0, pl().dim, w, 5);
        let h = title.size().y + why.size().y + 4.0 + 14.0 + 40.0 + 28.0;
        let (o, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 8.0), Sense::hover());
        let card = Rect::from_min_max(pos2(o.left() + PAD, o.top() + 4.0), pos2(o.right() - PAD, o.bottom() - 4.0));
        ui.painter().rect(card, CornerRadius::same(CARD_R), pl().surface, Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
        let (x, y) = (card.left() + 16.0, card.top() + 14.0);
        let sub_y = y + title.size().y + 4.0;
        put(ui.painter(), pos2(x, y), title, pl().txt);
        put(ui.painter(), pos2(x, sub_y), why, pl().dim);
        let y = card.bottom() - 14.0 - 40.0;
        let half = (w - 10.0) / 2.0;
        let no = Rect::from_min_size(pos2(x, y), vec2(half, 40.0));
        let yes = Rect::from_min_size(pos2(no.right() + 10.0, y), vec2(half, 40.0));
        if pill(ui, no, egui::Id::new("pair_again_no"), "Not now", false, false) {
            self.phone.pair_later.insert(pc.token.clone());
        }
        if pill(ui, yes, egui::Id::new("pair_again_yes"), "Pair again", true, false) {
            crate::sendto::pairing_again(&pc);
            self.phone.pcs = true;
        }
    }

    /// "X failed here. Your PC may be able to download it."
    fn phone_pc_tip(&mut self, ui: &mut egui::Ui) {
        self.note_running();
        let Some((id, name)) = self.pc_tip_row() else { return };
        let Some(pc) = crate::sendto::computers().first().cloned() else { return };
        let (o, _) = ui.allocate_exact_size(vec2(ui.available_width(), 132.0), Sense::hover());
        let card = Rect::from_min_max(pos2(o.left() + PAD, o.top() + 4.0), pos2(o.right() - PAD, o.bottom() - 4.0));
        ui.painter().rect(card, CornerRadius::same(CARD_R), pl().surface, Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
        let w = card.width() - 32.0;
        let g = line(ui, &format!("{name} failed here"), 15.0, pl().txt, w);
        put(ui.painter(), pos2(card.left() + 16.0, card.top() + 14.0), g, pl().txt);
        let g = line(ui, &format!("{} may be able to download it.", pc.name), 13.0, pl().dim, w);
        put(ui.painter(), pos2(card.left() + 16.0, card.top() + 38.0), g, pl().dim);
        let y = card.bottom() - 14.0 - 40.0;
        let half = (w - 10.0) / 2.0;
        let no = Rect::from_min_size(pos2(card.left() + 16.0, y), vec2(half, 40.0));
        let yes = Rect::from_min_size(pos2(no.right() + 10.0, y), vec2(half, 40.0));
        if pill(ui, no, egui::Id::new("pc_tip_no"), "Not now", false, false) {
            self.phone.pc_tip_done.insert(id);
        }
        if pill(ui, yes, egui::Id::new("pc_tip_yes"), "Send to PC", true, false) {
            self.phone.pc_tip_done.insert(id);
            self.send_row_to(id, 0);
        }
    }

    /// While the app is out of sight: a notice about it, once.
    fn pc_tip_notice(&mut self) {
        self.note_running();
        let Some((id, name)) = self.pc_tip_row() else { return };
        if !self.phone.pc_tip_told.insert(id) {
            return;
        }
        if let Some(pc) = crate::sendto::computers().first() {
            #[cfg(target_os = "android")]
            crate::android::call("notify", &[&format!("{name} failed"), &format!("{} may be able to download it. Tap to send it.", pc.name)]);
            let _ = (&name, pc);
        }
    }

    /// Files coming from, or going to, a paired device.
    fn phone_device_cards(&mut self, ui: &mut egui::Ui) {
        let v = crate::sendto::transfers();
        if v.is_empty() {
            return;
        }
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(150));
        for t in v.iter().rev().take(3) {
            let (o, _) = ui.allocate_exact_size(vec2(ui.available_width(), super::transfers::transfer_h(t) + 8.0), Sense::hover());
            super::transfers::paint_transfer(ui, Rect::from_min_max(pos2(o.left() + PAD, o.top() + 4.0), pos2(o.right() - PAD, o.bottom() - 4.0)), t);
        }
    }

    /// The "new version" card on Home: Update, then how far the download is,
    /// then Install.
    fn phone_update_card(&mut self, ui: &mut egui::Ui) {
        let u = super::phone_update::now();
        // Also a check that failed or found nothing: the About page says that.
        if u.tag.is_empty() || !crate::model::is_newer_version(crate::model::APP_VERSION, &u.tag) {
            return;
        }
        let busy = u.busy();
        let button = u.button();
        let room = ui.available_width() - 2.0 * PAD - 32.0 - if button.is_some() { 122.0 } else { 0.0 };
        let title = wrapped(ui, &u.title(), 16.0, pl().txt, room, 2);
        let sub = wrapped(ui, &u.detail(), 12.5, pl().dim, room, 4);
        let text_h = title.size().y + 4.0 + sub.size().y;
        let h = (text_h + if busy { 22.0 } else { 0.0 }).max(44.0) + 28.0;
        let (outer, _) = ui.allocate_exact_size(vec2(ui.available_width(), h + 8.0), Sense::hover());
        let card = Rect::from_min_max(pos2(outer.left() + PAD, outer.top() + 4.0), pos2(outer.right() - PAD, outer.bottom() - 4.0));
        let p = ui.painter().clone();
        p.rect_filled(card, CornerRadius::same(CARD_R), with_alpha(pl().primary, 40));
        p.rect_stroke(card, CornerRadius::same(CARD_R), Stroke::new(1.0_f32, with_alpha(pl().primary, 120)), StrokeKind::Inside);
        let top = if busy { card.top() + 14.0 } else { card.center().y - text_h / 2.0 };
        let sub_y = top + title.size().y + 4.0;
        put(&p, pos2(card.left() + 16.0, top), title, pl().txt);
        put(&p, pos2(card.left() + 16.0, sub_y), sub, pl().dim);
        if busy {
            let bar = Rect::from_min_max(pos2(card.left() + 16.0, card.bottom() - 22.0), pos2(card.right() - 16.0, card.bottom() - 14.0));
            phone_flow::whole_bar(&p, bar, u.share(), true, true, ui.input(|i| i.time) as f32);
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        }
        if let Some(word) = button {
            let btn = Rect::from_min_size(pos2(card.right() - 124.0, card.center().y - 22.0), vec2(110.0, 44.0));
            if pill(ui, btn, egui::Id::new("phone_update_now"), word, true, false) {
                self.phone_install_update();
            }
        }
    }

    /// What only the phone app does by itself. Called on every page and in
    /// the background: Home draws once a second, so `droid_tick`, which waits
    /// for a quiet moment, never runs while it is open.
    pub(crate) fn phone_only_tick(&mut self) {
        if self.phone.ticked.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500)) {
            return;
        }
        self.phone.ticked = Some(Instant::now());
        self.phone_list_tick();
        self.wifi_only_tick();
        #[cfg(target_os = "android")]
        self.card_tick();
        self.pc_tip_notice();
        self.phone_update_tick();
        self.phone_ytdlp_tick();
    }

    pub(crate) fn droid_tick(&mut self, ctx: &egui::Context) {
        // Android's own sheets follow the app's light or dark look.
        let light = !ctx.style().visuals.dark_mode;
        if self.phone.told_light != Some(light) {
            self.phone.told_light = Some(light);
            #[cfg(target_os = "android")]
            crate::android::call("pref_set", &["light", if light { "1" } else { "" }]);
        }
        self.poll_tasks();
        self.poll_verify_jobs();
        self.write_progress_snapshot();
        self.check_scheduler();
        if crate::pulse::there("wake.json") {
            self.check_wake();
        }
        self.check_inbox(ctx);
        // Remote control (PC & phone) also while the app is in the background.
        self.remote_tick();
        self.take_offered_links(true);
        self.phone_only_tick();
        for d in self.downloads.iter().filter(|d| !d.prefetch && !matches!(d.status, Status::Completed)) {
            self.phone.seen_running.insert(d.id);
        }
    }

    /// "Wi-Fi only": every 3 s, downloads pause on mobile data (or a metered
    /// hotspot) and the ones paused that way go on when Wi-Fi is back.
    fn wifi_only_tick(&mut self) {
        if self.phone.wifi_checked.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(3)) {
            return;
        }
        self.phone.wifi_checked = Some(Instant::now());
        let on = crate::model::ui_pref_bool("phone_wifi_only", false);
        #[cfg(target_os = "android")]
        let net = crate::android::network();
        #[cfg(not(target_os = "android"))]
        let net = String::from("wifi");
        let costly = on && (net.starts_with("mobile") || net.contains("metered"));
        if costly {
            let live: Vec<u64> = self
                .downloads
                .iter()
                .filter(|d| !d.prefetch && matches!(d.status, Status::Downloading | Status::Queued))
                .map(|d| d.id)
                .collect();
            if !live.is_empty() {
                for id in &live {
                    self.pause(*id);
                    self.phone.wifi_held.insert(*id);
                }
                self.phone.toast = Some(("On mobile data: paused until Wi-Fi (Wi-Fi only is on)".into(), -1.0));
            }
        } else if !self.phone.wifi_held.is_empty() && (!on || !net.is_empty() && !net.starts_with("none")) {
            let held: Vec<u64> = std::mem::take(&mut self.phone.wifi_held).into_iter().collect();
            for id in held {
                if self.downloads.iter().any(|d| d.id == id && matches!(d.status, Status::Paused)) {
                    self.resume(id);
                }
            }
            self.phone.toast = Some(("Back on Wi-Fi: downloads go on".into(), -1.0));
        }
    }

    /// The notification's facts: (how many run or wait, title, text,
    /// percent or -1, one line per download).
    #[allow(dead_code)]
    pub(crate) fn droid_notice(&self) -> (usize, String, String, i32, String) {
        let live: Vec<&DownloadItem> = self
            .downloads
            .iter()
            .filter(|d| !d.prefetch && matches!(d.status, Status::Downloading | Status::Queued))
            .collect();
        // Files going to or coming from a paired device keep the phone awake
        // too (they stalled with the screen off).
        // A finished file on its way to a card or USB drive.
        if live.is_empty() && !self.phone.to_card.is_empty() {
            let name = self.downloads.iter().find(|d| self.phone.to_card.contains(&d.id)).map(|d| d.filename.clone()).unwrap_or_default();
            return (1, "Copying to your folder".into(), name, -1, String::new());
        }
        let moving: Vec<crate::sendto::Transfer> = crate::sendto::transfers().into_iter().filter(|t| t.ended.is_none()).collect();
        if live.is_empty() {
            // The app's own update keeps the phone awake like a download.
            let u = super::phone_update::now();
            if moving.is_empty() && u.busy() && !u.tag.is_empty() {
                return (1, u.title(), u.detail(), u.share().map_or(-1, |f| (f * 100.0) as i32), String::new());
            }
            let Some(t) = moving.first() else { return (0, String::new(), String::new(), -1, String::new()) };
            let title = format!("{} {}", if t.sending { "Sending to" } else { "Receiving from" }, t.peer);
            let pct = |t: &crate::sendto::Transfer| if t.total > 0 { (t.done.min(t.total) * 100 / t.total) as i32 } else { -1 };
            let text = if t.total > 0 { format!("{} of {}", crate::model::format_bytes(t.done), crate::model::format_bytes(t.total)) } else { "Connecting…".into() };
            let lines: Vec<String> = moving.iter().take(6).map(|t| {
                let name: String = t.name.chars().take(36).collect();
                if pct(t) >= 0 { format!("{name} — {}%", pct(t)) } else { name }
            }).collect();
            return (moving.len(), title, text, pct(t), lines.join("\n"));
        }
        let running = live.iter().filter(|d| matches!(d.status, Status::Downloading)).count();
        let speed: f64 = live.iter().map(|d| d.speed_bps).sum();
        // Every running one has all its bytes: say what is being done to them.
        let ends: Vec<Option<String>> = live.iter().map(|d| self.finishing(d)).collect();
        if running > 0 && ends.iter().zip(&live).all(|(e, d)| e.is_some() || matches!(d.status, Status::Queued)) {
            let what = ends.iter().flatten().next().cloned().unwrap_or_default();
            // One converting: its own bar. Several: a moving one.
            let pct = if running == 1 { live.iter().find_map(|d| self.finishing_share(d.id)).map_or(-1, |f| (f * 100.0) as i32) } else { -1 };
            let names: Vec<String> = live.iter().zip(&ends).filter(|(_, e)| e.is_some()).take(6).map(|(d, _)| d.filename.chars().take(36).collect()).collect();
            return (live.len(), what, names.first().cloned().unwrap_or_default(), pct, names.join("\n"));
        }
        let title = if running > 0 {
            format!("{running} downloading · {}", crate::model::format_speed(speed))
        } else {
            format!("{} waiting to start", live.len())
        };
        let (done, total) = live
            .iter()
            .filter_map(|d| d.total_bytes.filter(|t| *t > 0).map(|t| (d.downloaded_bytes.min(t), t)))
            .fold((0u64, 0u64), |a, b| (a.0 + b.0, a.1 + b.1));
        let pct = if total > 0 { (done * 100 / total) as i32 } else { -1 };
        // One that has not begun yet: what it does ("Reading YouTube").
        let stage = live.iter().find(|d| matches!(d.status, Status::Downloading)).filter(|_| running == 1).and_then(|d| stage_text(d, self.phases.get(&d.id).map(String::as_str)));
        let mut text = if let Some(stage) = stage {
            stage
        } else if total > 0 {
            format!("{} of {}", crate::model::format_bytes(done), crate::model::format_bytes(total))
        } else {
            crate::model::format_bytes(live.iter().map(|d| d.downloaded_bytes).sum())
        };
        if speed > 0.0 && total > done {
            let tl = time_left((total - done) as f64 / speed);
            if !tl.is_empty() {
                text.push_str(&format!(" · {tl}"));
            }
        }
        let lines: Vec<String> = live
            .iter()
            .take(6)
            .map(|d| {
                let name: String = d.filename.chars().take(36).collect();
                let pct = fraction(d).map(|f| format!("{}%", (f * 100.0) as u32)).unwrap_or_else(|| crate::model::format_bytes(d.downloaded_bytes));
                format!("{name} — {pct}")
            })
            .collect();
        (live.len(), title, text, pct, lines.join("\n"))
    }

    /// Downloads that finished since last asked: (id, name, file).
    #[allow(dead_code)]
    pub(crate) fn droid_finished(&mut self) -> Vec<(u64, String, String)> {
        let mut out = Vec::new();
        for d in &self.downloads {
            if matches!(d.status, Status::Completed) && self.phone.seen_running.remove(&d.id) {
                let path = std::path::Path::new(&d.save_dir).join(&d.filename);
                out.push((d.id, d.filename.clone(), path.to_string_lossy().into_owned()));
            }
        }
        out
    }

    /// One thing Android passed in (see Platform.incoming in the Java side).
    #[allow(dead_code)]
    pub(crate) fn droid_incoming(&mut self, line: &str) {
        let mut f = line.split('\t');
        match f.next().unwrap_or("") {
            // A scanned pairing QR code: pair at once (both ways).
            "qr" => {
                let text = f.next().unwrap_or("").trim().to_string();
                match crate::remote::parse_pair_link(&text) {
                    Some((addr, code, name)) => {
                        crate::model::ui_pref_set_bool("remote_enabled", true);
                        self.remote_tick();
                        self.phone_note(&format!("Pairing with {}…", if name.is_empty() { &addr } else { &name }));
                        crate::threads::go(move || {
                            let r = crate::sendto::pair(&addr, &code, &name);
                            crate::sendto::news_pub(match r {
                                Ok(c) => format!("Paired with {}. Both can send to each other now.", c.name),
                                Err(e) => format!("Could not pair: {e:#}"),
                            });
                        });
                    }
                    None => self.phone_note("That QR code is not a Download Craft pairing code"),
                }
            }
            "url" => {
                let link = f.next().unwrap_or("").trim();
                if !link.is_empty() {
                    self.phone_take_link(link);
                    // From an app that names more than the link (issue #69).
                    let mut next = || f.next().unwrap_or("").trim().to_string();
                    let (name, folder, referer, cookie, agent, headers) = (next(), next(), next(), next(), next(), next());
                    if !name.is_empty() {
                        self.phone.add_name = name;
                    }
                    self.phone.asked_folder = folder.clone();
                    self.phone.add_folder = folder;
                    let mut headers: std::collections::BTreeMap<String, String> = serde_json::from_str(&headers).unwrap_or_default();
                    if !agent.is_empty() {
                        headers.insert("User-Agent".to_string(), agent);
                    }
                    self.phone.add_from = Some((link.to_string(), referer, cookie, headers));
                }
            }
            // The share sheet asks what a link of any kind is: answered with "facts".
            "link" => {
                let mut next = || f.next().unwrap_or("").trim().to_string();
                let (id, url, referer, cookie, agent, headers) = (next(), next(), next(), next(), next(), next());
                let opts = crate::engine::EngineOpts {
                    user_agent: if !agent.is_empty() { agent } else if self.user_agent.trim().is_empty() { format!("download_craft/{}", crate::model::APP_VERSION) } else { self.user_agent.clone() },
                    timeout_secs: self.timeout_secs,
                    proxy_url: self.proxy_url.clone(),
                    referer,
                    cookie,
                    captured_headers: crate::engine::CapturedHeaders::for_url(&url, &serde_json::from_str(&headers).unwrap_or_default()),
                    ..Default::default()
                };
                self.rt.spawn(async move {
                    let mut v = link_facts(opts, &url).await;
                    v["subs"] = crate::model::ui_pref_bool("subtitles", false).into();
                    #[cfg(target_os = "android")]
                    crate::android::call("facts", &[&id, &v.to_string()]);
                    let _ = (id, v);
                });
            }
            // The browser asks what a video page offers: answered with "facts".
            "facts" => {
                let id = f.next().unwrap_or("").to_string();
                let url = f.next().unwrap_or("").trim().to_string();
                let cookie = f.next().unwrap_or("").trim().to_string();
                let page = f.next().unwrap_or("").to_string();
                let opts = crate::engine::EngineOpts {
                    user_agent: if self.user_agent.trim().is_empty() { format!("download_craft/{}", crate::model::APP_VERSION) } else { self.user_agent.clone() },
                    timeout_secs: self.timeout_secs,
                    proxy_url: self.proxy_url.clone(),
                    cookie,
                    ..Default::default()
                };
                self.rt.spawn(async move {
                    let v = page_video_facts(opts, &url, &page).await;
                    #[cfg(target_os = "android")]
                    crate::android::call("facts", &[&id, &v.to_string()]);
                    let _ = (id, v);
                });
            }
            // The browser's download: the page's cookies, agent and address.
            "dl" => {
                let url = f.next().unwrap_or("").trim().to_string();
                let name = f.next().unwrap_or("").trim().to_string();
                let referer = f.next().unwrap_or("").trim().to_string();
                let cookie = f.next().unwrap_or("").trim().to_string();
                let agent = f.next().unwrap_or("").trim().to_string();
                // The page itself (the Referer can be an embedded player's site).
                let page = f.next().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).unwrap_or_else(|| referer.clone());
                let thumb = f.next().unwrap_or("").trim().to_string();
                let quality = f.next().unwrap_or("").trim().to_string();
                let on = f.next().unwrap_or("").trim().to_string();
                // The site's own "x-..." request headers, which its server may want again.
                let tokens: std::collections::BTreeMap<String, String> = f.next().and_then(|j| serde_json::from_str(j.trim()).ok()).unwrap_or_default();
                // The folder another app asked for (the share sheet showed it).
                let folder = f.next().unwrap_or("").trim().to_string();
                if url.is_empty() {
                    return;
                }
                // Chosen in the browser: a paired computer downloads it.
                if !on.is_empty() {
                    match crate::sendto::computers().into_iter().find(|c| c.name == on) {
                        Some(to) => {
                            let mut item = DownloadItem::new(0, url, name, String::new(), 8);
                            (item.referer, item.page_url, item.cookie, item.thumb, item.quality_pref) = (referer, page, cookie, thumb, quality);
                            if !agent.is_empty() {
                                item.extra_headers.insert("User-Agent".to_string(), agent);
                            }
                            item.extra_headers.extend(tokens);
                            crate::sendto::send_row_link_in_background(item, to);
                        }
                        None => crate::sendto::news_pub(format!("{on} is not paired any more.")),
                    }
                    return;
                }
                let log_before = self.log.len();
                self.add_url = url;
                self.add_file = name;
                self.add_dir.clear();
                // A row waits for a fresh link ("Refresh download address").
                // Only the same thing again: the wait starts by itself when a
                // link has died, and the next film is not that one's link.
                let again = |id: u64| self.downloads.iter().find(|d| d.id == id).is_some_and(|d| same_thing(&d.filename, &d.page(), &self.add_file, &page));
                if let Some(w) = crate::model::refresh_wait().filter(|w| again(w.id)) {
                    let mut headers = tokens;
                    if !agent.is_empty() {
                        headers.insert("User-Agent".to_string(), agent);
                    }
                    let item = crate::native_host::InboxItem { url: std::mem::take(&mut self.add_url), cookie: Some(cookie), page_url: Some(page), referer: Some(referer), headers: Some(headers), ..Default::default() };
                    self.apply_refreshed_link(w.id, item);
                    return;
                }
                // "1080p@part=30-60": the part goes in its own fields.
                let (quality, part) = crate::engine::split_part(&quality);
                (self.add_part_from, self.add_part_to) = part.map(|(a, b)| (format!("{a}"), format!("{b}"))).unwrap_or_default();
                self.add_quality = quality;
                self.add_lang.clear();
                self.add_referer = referer.clone();
                self.add_page = page;
                self.add_thumb = thumb;
                self.add_cookie = cookie;
                self.add_headers.clear();
                if !agent.is_empty() {
                    self.add_headers.insert("User-Agent".to_string(), agent);
                }
                self.add_headers.extend(tokens);
                self.show_add = false;
                // For this download only: the usual folder stays the usual one.
                self.phone.asked_folder = folder.clone();
                let usual = (!folder.is_empty()).then(|| std::mem::replace(&mut self.add_dir, folder));
                self.commit_add(true);
                self.phone.asked_folder.clear();
                if let Some(d) = usual {
                    self.dir_at_open = d.clone();
                    self.add_dir = d;
                }
                if self.show_add {
                    self.show_add = false;
                    let why = self.log.get(log_before..).and_then(|l| l.last()).cloned().unwrap_or_default();
                    // The same link at the same quality is in the list: a
                    // paused one goes on, a finished one is named.
                    let was = why.contains("already queued").then(|| {
                        let q = self.add_quality_full();
                        self.downloads.iter().find(|d| d.url == self.add_url.trim() && crate::model::same_quality(&d.quality_pref, &q))
                    });
                    let was = was.flatten().map(|d| (d.id, d.filename.clone(), d.status.clone()));
                    let (title, body) = match was {
                        Some((_, name, Status::Completed)) => ("Already downloaded", name),
                        Some((id, name, Status::Paused)) => {
                            self.resume(id);
                            ("Going on with a paused download", name)
                        }
                        Some((_, name, _)) => ("Already in your list", name),
                        None => ("Download Craft couldn't add that", why.split_once("] ").map_or(why.clone(), |(_, w)| w.to_string())),
                    };
                    let _ = notify_rust::Notification::new().summary(title).body(&body).show();
                }
                self.phone.tab = PhoneTab::Downloads;
                self.phone.filter = PhoneFilter::All;
            }
            "file" => {
                let path = f.next().unwrap_or("").trim().to_string();
                if path.to_ascii_lowercase().ends_with(".torrent") {
                    self.phone_take_link(&path);
                } else if let Ok(text) = std::fs::read_to_string(&path) {
                    // A text file of links: the first one in the add sheet.
                    if let Some(l) = first_link(&text) {
                        self.phone_take_link(&l);
                    }
                }
            }
            "cmd" => match f.next().unwrap_or("") {
                "pauseall" => self.stop_all(),
                "resumeall" => self.resume_all(),
                // The "New update available" notice was tapped.
                "update" if super::phone_update::now().tag.is_empty() => super::phone_update::ask(false),
                "subtitles" => crate::model::ui_pref_set_bool("subtitles", true),
                "nosubtitles" => crate::model::ui_pref_set_bool("subtitles", false),
                _ => {}
            },
            _ => {}
        }
    }
}

/// A link that came now is for the download `was` (its name and page): the
/// same name, or the same page when the new one has no name of its own.
fn same_thing(was: &str, was_page: &str, name: &str, page: &str) -> bool {
    let plain = |s: &str| {
        let stem = std::path::Path::new(s.trim()).file_stem().map(|s| s.to_string_lossy().to_lowercase()).unwrap_or_default();
        stem.chars().filter(|c| c.is_alphanumeric()).collect::<String>()
    };
    if name.trim().is_empty() || crate::engine::weak_capture_name(name) {
        return !page.is_empty() && page == was_page;
    }
    plain(name) == plain(was)
}

/// One of a row of choices in a sheet; filled when it is the chosen one.
pub(super) fn choice_chip(ui: &mut egui::Ui, label: &str, on: bool) -> bool {
    let g = line(ui, label, 14.0, if on { Color32::WHITE } else { pl().txt }, 300.0);
    let (rect, r) = ui.allocate_exact_size(vec2(g.size().x + 26.0, 36.0), Sense::click());
    let p = ui.painter();
    if on {
        p.rect_filled(rect, CornerRadius::same(18), pl().primary);
    } else {
        p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
    }
    put(p, rect.center() - g.size() / 2.0, g, if on { Color32::WHITE } else { pl().txt });
    r.clicked()
}

/// What the video page at `url` offers, for the browser's own sheet (`page`:
/// what the page's own player said, "" when not known):
/// `{"title", "thumb", "q": [{"key", "label", "size"}], "s": [{"key", "label"}]}`
/// (`s`: the sound's languages, when there are several); `q` is empty when
/// the app cannot read that site itself.
#[allow(dead_code)]
async fn page_video_facts(opts: crate::engine::EngineOpts, url: &str, page: &str) -> serde_json::Value {
    let wait = std::time::Duration::from_secs(20);
    let none = serde_json::json!({ "title": "", "thumb": "", "q": [] });
    let Ok(client) = opts.build_client() else { return none };
    if let Some(id) = crate::engine::youtube_id(url) {
        // The open page's own player first, then YouTube is asked.
        let (title, sides) = match crate::youtube::facts_from_page(url, page) {
            Some(f) => f,
            None => match tokio::time::timeout(wait, crate::youtube::video_facts(&client, url)).await {
                Ok(Ok(f)) => f,
                _ => (crate::youtube::oembed_title(&client, &id).await.unwrap_or_default(), Vec::new()),
            },
        };
        let mut q = Vec::new();
        for (key, label) in YT_QUALITIES {
            let height = key.strip_suffix('p').and_then(|h| h.parse::<u64>().ok());
            if height.is_some_and(|h| !sides.contains(&h)) {
                continue;
            }
            let side = if key.is_empty() { sides.first().copied() } else { Some(height.unwrap_or(0)) };
            let size = side.and_then(|s| crate::youtube::known_size(url, s)).map(crate::model::format_bytes).unwrap_or_default();
            let label = match (key, sides.first()) {
                ("", Some(best)) => format!("Best ({best}p)"),
                _ => label.replace(" · fastest", ""),
            };
            // MP3 and AAC are made from the sound: their size is a guess.
            let size = if matches!(key, "mp3" | "aac") && !size.is_empty() { format!("~{size}") } else { size };
            q.push(serde_json::json!({ "key": key, "label": label, "size": size }));
        }
        let title = if title.starts_with("youtube_") { String::new() } else { title };
        let sound: Vec<_> = crate::youtube::sound_tracks(url)
            .into_iter()
            .enumerate()
            // The original is what is taken anyway.
            .map(|(i, (code, name))| serde_json::json!({ "key": if i == 0 { String::new() } else { format!(" +lang={code}") }, "label": name }))
            .collect();
        return serde_json::json!({ "title": title, "thumb": format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"), "q": q, "s": sound });
    }
    if crate::social::site_of(url).is_none() {
        return none;
    }
    // X, TikTok, Facebook: the best one, and a smaller one when there is.
    let (best, small) = tokio::join!(
        tokio::time::timeout(wait, crate::social::read(url, "", &opts.cookie)),
        tokio::time::timeout(wait, crate::social::read(url, "480p", &opts.cookie)),
    );
    let Ok(Ok(best)) = best else { return none };
    if !best.photos.is_empty() {
        let mut o = opts.clone();
        o.referer = best.referer.clone();
        o.cookie = String::new();
        let weigh = async |links: Vec<&String>| {
            let mut sum = 0;
            for l in links {
                sum += tokio::time::timeout(wait, crate::engine::probe(&client, &o, l)).await.ok()?.0?;
            }
            Some(crate::model::format_bytes(sum))
        };
        // A video made of them: its size shows when it is made.
        let all = if best.song.is_some() { String::new() } else { weigh(best.photos.iter().collect()).await.unwrap_or_default() };
        let mut q = vec![serde_json::json!({ "key": "", "label": if best.song.is_some() { "Video" } else { "Photo" }, "size": all })];
        if let Some(song) = &best.song {
            q.push(serde_json::json!({ "key": "m4a", "label": "Song (M4A)", "size": weigh(vec![song]).await.unwrap_or_default() }));
            q.push(serde_json::json!({ "key": "mp3", "label": "Song (MP3)", "size": "" }));
        }
        return serde_json::json!({ "title": best.title, "thumb": best.thumb, "about": if best.song.is_some() { "A photo with a song" } else { "A photo" }, "photo": best.song.is_none(), "still": best.song.is_some(), "q": q });
    }
    let mut q = Vec::new();
    let small = small.ok().and_then(|r| r.ok()).filter(|s| s.height > 0 && s.height < best.height);
    for (key, found) in [("", Some(&best)), ("480p", small.as_ref())] {
        let Some(found) = found else { continue };
        let mut o = opts.clone();
        o.referer = found.referer.clone();
        if !found.cookie.is_empty() {
            o.cookie = found.cookie.clone();
        }
        let mut size = tokio::time::timeout(wait, crate::engine::probe(&client, &o, &found.video)).await.ok().and_then(|p| p.0);
        if let (Some(v), Some(a)) = (size, &found.audio) {
            let sound = tokio::time::timeout(wait, crate::engine::probe(&client, &o, a)).await.ok().and_then(|p| p.0);
            size = sound.map(|a| v + a);
        }
        let height = if found.height > 0 { format!("{}p", found.height) } else { String::new() };
        let label = match (key, height.as_str()) {
            ("", "") => "Best".to_string(),
            ("", h) => format!("Best ({h})"),
            (_, h) => h.to_string(),
        };
        q.push(serde_json::json!({ "key": key, "label": label, "size": size.filter(|s| *s > 0).map(crate::model::format_bytes).unwrap_or_default() }));
    }
    serde_json::json!({ "title": best.title, "thumb": best.thumb, "q": q })
}

/// What a shared link is, for the share sheet: a video with its qualities, or
/// a file with its size. "app": the app itself has to ask more about it (a
/// playlist, a folder).
async fn link_facts(opts: crate::engine::EngineOpts, url: &str) -> serde_json::Value {
    if crate::engine::is_youtube_list(url) || crate::folders::is_folder_link(url) || crate::hf::is_model_page(url) || crate::hosts::is_folder(url) {
        return serde_json::json!({ "app": true, "q": [] });
    }
    let one = |title: String, name: String, size: Option<u64>, about: String| {
        let size = size.filter(|s| *s > 0).map(crate::model::format_bytes).unwrap_or_default();
        serde_json::json!({ "title": title, "name": name, "about": about, "thumb": "", "q": [{ "key": "", "label": "Download", "size": size }] })
    };
    if has_qualities(url) {
        let mut v = page_video_facts(opts.clone(), url, "").await;
        if v["q"].as_array().is_some_and(|q| !q.is_empty()) {
            v["video"] = true.into();
            // YouTube did not show the page (it asks for a sign-in): the
            // title alone is still given out.
            if v["title"].as_str().is_none_or(|t| matches!(t.trim(), "" | "- YouTube" | "YouTube") || t.starts_with("youtube_")) {
                v["title"] = "".into();
                if let (Some(id), Ok(client)) = (crate::engine::youtube_id(url), opts.build_client()) {
                    v["title"] = crate::youtube::oembed_title(&client, &id).await.unwrap_or_default().into();
                }
            }
            return v;
        }
        // A story without a sign-in: nobody else can read it, so the sheet
        // says so at once and offers the app's Browser to sign in.
        if crate::social::facebook_only_here(url) {
            let read = tokio::time::timeout(std::time::Duration::from_secs(20), crate::social::read(url, "", &opts.cookie)).await;
            if let Some(why) = read.ok().and_then(|r| r.err()).as_ref().and_then(|e| e.downcast_ref::<crate::social::OnlySignedIn>()) {
                return serde_json::json!({ "title": "Facebook story", "about": why.short(), "q": [] });
            }
        }
        // Instagram, and a site whose own reader found nothing.
        let Ok(client) = opts.build_client() else { return one(String::new(), String::new(), None, String::new()) };
        let found = crate::engine::post_facts(&client, &opts, url, |_| {}).await.unwrap_or_default();
        let best = found.sides.first().map_or("Best".to_string(), |h| format!("Best ({h}p)"));
        let size = found.size.map(crate::model::format_bytes).unwrap_or_default();
        let mut q = vec![serde_json::json!({ "key": "", "label": best, "size": size })];
        q.extend(found.sides.iter().skip(1).take(4).map(|h| serde_json::json!({ "key": format!("{h}p"), "label": format!("{h}p"), "size": "" })));
        q.push(serde_json::json!({ "key": "mp3", "label": "Audio (MP3)", "size": "" }));
        return serde_json::json!({ "title": found.title, "thumb": found.thumb, "video": true, "q": q });
    }
    let link_name = filename_from_url(url);
    let Ok(client) = opts.build_client() else { return one(String::new(), link_name, None, String::new()) };
    let (size, _, ctype, disp) = crate::engine::probe(&client, &opts, url).await;
    if crate::engine::is_stream_manifest(url, ctype.as_deref(), "") {
        let facts = crate::engine::stream_facts(&client, &opts, url).await;
        let about = facts.map(|(secs, _)| format!("Video stream · {}", crate::engine::fmt_clock(secs as f64))).unwrap_or_else(|| "Video stream".into());
        return one(String::new(), String::new(), facts.and_then(|f| f.1), about);
    }
    if ctype.as_deref().is_some_and(|c| c.contains("text/html")) {
        // A page: the video in it, when there is one.
        let shared = Arc::new(crate::engine::SharedState::new());
        return match crate::engine::resolve_media(&client, &opts, url, &shared).await {
            Some(hit) => {
                let size = crate::engine::probe(&client, &opts, &hit.url).await.0;
                let title = hit.title.trim().to_string();
                let name = if title.is_empty() { String::new() } else { crate::engine::title_filename(&title, None) };
                one(title, name, size, "Video from this page".into())
            }
            None => serde_json::json!({ "title": "", "about": "This is a web page", "page": true, "q": [] }),
        };
    }
    one(String::new(), disp.filter(|n| !n.trim().is_empty()).unwrap_or(link_name), size, String::new())
}

/// The item sheet's "Remove" asks first; the closure that draws it cannot
/// borrow the app, so the request goes through egui's temp memory.
fn request_confirm(ctx: &egui::Context, id: u64) {
    ctx.data_mut(|m| m.insert_temp(egui::Id::new("phone_confirm_delete"), id));
}

fn take_confirm(ctx: &egui::Context) -> Option<u64> {
    ctx.data_mut(|m| m.remove_temp::<u64>(egui::Id::new("phone_confirm_delete")))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A dead link waits for its fresh one; the next film is a new download.
    #[test]
    fn a_fresh_link_goes_only_to_its_own_download() {
        assert!(same_thing("Film (2026).mp4", "https://a/1", "Film (2026).mkv", "https://b/9"));
        assert!(!same_thing("Show - Ep 1.mp4", "https://player/", "Show - Ep 2.mp4", "https://player/"));
        assert!(same_thing("Film.mp4", "https://a/1", "", "https://a/1"));
        assert!(!same_thing("Film.mp4", "", "", ""));
    }

    /// A quick swipe comes whole between two frames: no tap on the card.
    #[test]
    fn a_swipe_within_one_frame_is_no_tap() {
        let go = |to: egui::Pos2| {
            let ctx = egui::Context::default();
            let mut man = ManState::default();
            let button = |pos, pressed| egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            let raw = egui::RawInput { events: vec![button(pos2(50.0, 50.0), true), button(to, false)], ..Default::default() };
            let _ = ctx.run(raw, |c| man.begin(c));
            man.slid()
        };
        assert!(go(pos2(50.0, 200.0)) && !go(pos2(53.0, 52.0)));
        // As Android tells the quickest one: let go "where it was pressed".
        let touch = |phase, y| egui::Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(1), phase, pos: pos2(50.0, y), force: None };
        let ctx = egui::Context::default();
        let mut man = ManState::default();
        let raw = egui::RawInput { events: vec![touch(egui::TouchPhase::Start, 50.0), touch(egui::TouchPhase::End, 200.0)], ..Default::default() };
        let _ = ctx.run(raw, |c| man.begin(c));
        assert!(man.slid() && man.lifted() == Some((pos2(50.0, 50.0), pos2(50.0, 200.0))));
    }

    /// After a drag out of the window the lost release frees the pointer,
    /// and is no click.
    #[test]
    fn a_lost_release_lets_the_pointer_go() {
        let ctx = egui::Context::default();
        let mut man = ManState::default();
        let press = egui::Event::PointerButton { pos: pos2(50.0, 50.0), button: egui::PointerButton::Primary, pressed: true, modifiers: Default::default() };
        let raw = egui::RawInput { events: vec![egui::Event::PointerMoved(pos2(50.0, 50.0)), press], ..Default::default() };
        let _ = ctx.run(raw, |c| man.begin(c));
        assert!(man.down_left() && ctx.input(|i| i.pointer.primary_down()));
        let mut raw = egui::RawInput { events: vec![egui::Event::PointerMoved(pos2(50.0, 80.0))], ..Default::default() };
        release_left(&mut raw);
        let _ = ctx.run(raw, |c| man.begin(c));
        assert!(!man.down_left() && !ctx.input(|i| i.pointer.primary_down()));
        assert!(!man.clicked(&Rect::from_min_size(pos2(0.0, 0.0), vec2(100.0, 100.0))));
    }

    #[test]
    fn a_conversion_tells_its_share_and_time_left() {
        assert_eq!(crate::engine::phase_percent("Converting to MP3 · 40%"), Some(40));
        assert_eq!(crate::engine::phase_percent("Converting to MP3"), None);
        assert_eq!(crate::engine::phase_percent("Merging"), None);
        assert_eq!(crate::engine::phase_percent("Downloading · 40%"), None);
        assert_eq!(convert_left(4.0, 0, 40), Some(6.0));
        assert_eq!(convert_left(4.0, 10, 11), None);
    }

    /// At rest the strip begins with a whole tab and shows the open one.
    #[test]
    fn the_tab_strip_cuts_no_tab() {
        for tabs in 4..=11 {
            for at in 0..tabs {
                let first = tab_strip_first(at as f32, tabs, 4);
                assert_eq!(first.fract(), 0.0);
                let first = first as usize;
                assert!(first <= at && at < first + 4 && first + 4 <= tabs, "{tabs} tabs, open {at}, first {first}");
                assert!(at + 1 == tabs || at + 1 < first + 4);
            }
        }
    }

    /// Pulling down counts; a tap, a swipe and scrolling do not.
    #[test]
    fn only_a_long_pull_down_tries_again() {
        assert_eq!(pull_of(vec2(0.0, 10.0)), 0.0);
        assert_eq!(pull_of(vec2(0.0, -300.0)), 0.0);
        assert_eq!(pull_of(vec2(200.0, 150.0)), 0.0);
        assert!(pull_of(vec2(5.0, 80.0)) < PULL_ENOUGH);
        assert!(pull_of(vec2(5.0, 150.0)) >= PULL_ENOUGH);
        assert!(pull_of(vec2(0.0, 900.0)) < 90.0);
    }

    /// A swipe goes one page on, back, or nowhere.
    #[test]
    fn a_swipe_lands_on_a_page() {
        assert_eq!(page_to_land(1, 1.5, 0.0, 4), 2);
        assert_eq!(page_to_land(1, 1.1, -900.0, 4), 2);
        assert_eq!(page_to_land(1, 0.6, 0.0, 4), 0);
        assert_eq!(page_to_land(1, 0.9, 900.0, 4), 0);
        assert_eq!(page_to_land(1, 1.2, 0.0, 4), 1);
        assert_eq!(page_to_land(1, 1.6, 900.0, 4), 1);
        assert_eq!(page_to_land(3, 3.1, -900.0, 4), 3);
        assert_eq!(page_to_land(0, -0.1, 900.0, 4), 0);
    }

    /// A video with all its bytes says what is still being done.
    #[test]
    fn a_whole_video_says_it_is_being_joined() {
        let mut d = DownloadItem::new(1, "https://example.com/v".into(), "v.mp4".into(), String::new(), 1);
        (d.status, d.total_bytes, d.downloaded_bytes) = (Status::Downloading, Some(100), 100);
        assert_eq!(finishing_text(&d, Some("Merging")).as_deref(), Some("Joining video and sound…"));
        // Before the first byte the phone says what the PC says.
        let mut new = d.clone();
        new.downloaded_bytes = 0;
        assert_eq!(card_facts(&new, None, Some("Reading YouTube")).0, "Reading YouTube…");
        assert_eq!(card_facts(&new, None, None).0, "Connecting…");
        assert_eq!(stage_text(&d, Some("Reading YouTube")), None, "bytes are here");
        new.status = Status::Paused;
        assert_eq!(card_facts(&new, None, Some("Reading YouTube")).0, "Paused");
        assert_eq!(finishing_text(&d, Some("Converting to MP3 · 40%")).as_deref(), Some("Converting to MP3 · 40%…"));
        assert_eq!(finishing_text(&d, None).as_deref(), Some("Finishing the file…"));
        d.downloaded_bytes = 50;
        assert_eq!(finishing_text(&d, Some("Downloading")), None);
        d.status = Status::Completed;
        assert_eq!(finishing_text(&d, Some("Merging")), None);
    }

    /// Live: `cargo test --release live_video_facts -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_video_facts() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let v = rt.block_on(page_video_facts(crate::engine::EngineOpts { timeout_secs: 30, ..Default::default() }, "https://m.youtube.com/watch?v=psuRGfAaju4", ""));
        println!("{v:#}");
        assert!(!v["title"].as_str().unwrap().is_empty());
        assert!(v["q"].as_array().unwrap().iter().any(|q| q["key"] == "720p" && q["size"] != ""));
    }

    #[test]
    fn failures_in_plain_words() {
        let tls = "error sending request for url (https://a.b/c): client error (SendRequest): connection error: peer closed connection without sending TLS close_notify: https://docs.rs/x [5 tries: 0 cut, 0 stalled, 0 restarted]";
        assert_eq!(friendly_error(tls), "the connection dropped");
        assert_eq!(error_detail(tls, "https://a.b/c").contains("https://"), false);
        assert_eq!(friendly_error("HTTP 404 Not Found"), "the file isn't there any more (404)");
        assert_eq!(friendly_error(&format!("{}: YouTube says: Sign in to confirm your age", crate::engine::SIGN_IN_FIRST)), "sign in to YouTube in Browser, then tap Retry");
        assert_eq!(friendly_error("operation timed out"), "the site stopped answering");
        assert_eq!(short_dir("/storage/emulated/0/Android/data/x/files/Download/Other"), "Download/Other");
        assert_eq!(short_dir("/storage/0A1B-2C3D/Download/Download Craft"), "SD card: Download/Download Craft");
        assert_eq!(short_dir("/storage/0A1B-2C3D/Android/data/x/files/Download/Video"), "SD card: Download/Video");
    }

    /// One button for Pause all and Resume all; Remote only while no PC is
    /// connected, and never more than four.
    #[test]
    fn the_tools_follow_what_is_going_on() {
        use Tool::*;
        assert_eq!(tools_now(true, true, true, true, false), [Pause, Select, Limit, Remote]);
        assert_eq!(tools_now(false, true, true, true, false), [Resume, Select, Limit, Remote]);
        assert_eq!(tools_now(true, false, true, true, true), [Pause, Select, Limit, Clear]);
        assert_eq!(tools_now(false, false, true, true, false), [Select, Limit, Remote, Clear]);
        assert_eq!(tools_now(false, false, false, false, false), [Limit, Remote]);
        assert_eq!((limit_text(512).as_str(), limit_text(2048).as_str(), limit_text(1536).as_str()), ("512 KB/s", "2 MB/s", "1.5 MB/s"));
    }

    /// The Add button moves for a link, not for other text.
    #[test]
    fn only_a_copied_link_counts() {
        for l in ["https://www.facebook.com/share/v/1AbC/", " https://youtu.be/abc\n", "https://a.com/file.zip", "magnet:?xt=urn:btih:c12fe1c06bba254a9dc9f519b335aa7c1367a88a"] {
            assert_eq!(copied_link_in(l), l.trim());
        }
        for t in ["", "hello", "see https://a.com/x.zip now", "youtube.com is nice", "12345"] {
            assert_eq!(copied_link_in(t), "", "{t}");
        }
    }

    #[test]
    fn card_sizes_are_short() {
        let mb = |v: f64| (v * 1048576.0) as u64;
        assert_eq!(short_of(mb(79.75), mb(686.65)), "79.8 of 687 MB");
        assert_eq!(short_of(mb(80.0), mb(1372.0)), "0.08 of 1.34 GB");
        assert_eq!(short_size(mb(20.57)), "20.6 MB");
        assert_eq!(short_size(512 * 1024), "512 KB");
    }

    #[test]
    fn phone_helpers() {
        assert_eq!(many_links("see https://a.com/x.zip\nhttps://b.org/y.mp4, https://a.com/x.zip"), vec!["https://a.com/x.zip", "https://b.org/y.mp4"]);
        assert_eq!(many_links("magnet:?xt=urn:btih:abc").len(), 1);
        assert_eq!(first_link("Watch this: https://youtu.be/abc. Nice!"), Some("https://youtu.be/abc".to_string()));
        assert_eq!(first_link("no link here"), None);
        assert_eq!(time_left(30.0), "about 30 s left");
        assert_eq!(time_left(29.0 * 60.0), "about 29 min left");
        assert_eq!(time_left(3700.0), "about 1 h 1 min left");
        assert_eq!(speed_parts(0.0).0.is_empty(), false);
    }
}
