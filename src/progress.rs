//! IDM-style standalone per-download progress window.
//!
//! Launched as a separate window when a download starts from a confirm dialog
//! or the main Add dialog: `download_craft.exe --progress <id>`.
//!
//! The surface is the card drawn in `Downloading gui concepts.html` — frameless
//! and transparent, so that rounded card *is* the window: title bar with the
//! IDM percentage prefix, the Info/Speed/Settings segmented tabs, the info
//! rows, the accent progress bar and the Part Info strip + table. Every offset
//! below is that layout in egui space, origin = card top-left, card border
//! included (the concept renders 522 wide, 553 tall at its six sample parts).
//!
//! The main app (which owns the engine tasks) publishes live numbers to
//! `progress.json` several times a second; this window polls that file +
//! `queue.json` and draws
//! them. Pause/Resume/Cancel go back through `cmd.json`, polled by the main
//! app. The window is a view, not a control: closing it (or minimising it)
//! leaves the transfer running, and only the explicit Pause/Cancel buttons
//! change what the download does.

use crate::shaped::ShapeText;
use crate::app::pl;
use crate::dm::*;
use crate::model::{config_dir, format_bytes, DownloadItem, Status};
use std::time::{Duration, Instant};
fn queue_path() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("queue.json"))
}

fn progress_path() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("progress.json"))
}

fn cmd_path() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("cmd.json"))
}

fn read_queue() -> Vec<DownloadItem> {
    queue_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[derive(Debug, Default, Clone)]
struct Snap {
    downloaded: u64,
    total: Option<u64>,
    speed: f64,
    resumable: bool,
    live: bool,
    /// Stage the transfer is in while it is not moving bytes (yt-dlp's
    /// "Getting info"/"Merging"); empty for the built-in engine.
    phase: String,
    /// The resolution the fetched stream really has ("1280×720"), straight
    /// from the helper's chosen format. Empty while unknown.
    resolution: String,
    /// Where the server is and how far (empty until measured).
    server: String,
    parts: Vec<(u64, u64, u64)>, // (start, end, done)
    /// (index, count) while a helper fetches a fragmented stream, which has
    /// no size until it is done: the bar and Part Info count fragments.
    fragments: Option<(u64, u64)>,
    /// A torrent's swarm: Part Info shows its peers instead of byte ranges.
    torrent: Option<TorrentSnap>,
}

/// A torrent's swarm, as the main app publishes it (src/torrent.rs).
#[derive(Debug, Default, Clone)]
struct TorrentSnap {
    seeds: u64,
    peers: u64,
    connecting: u64,
    /// Addresses heard of (trackers, DHT) but not connected.
    seen: u64,
    /// (address, client, received bytes, bytes/s), fastest first.
    list: Vec<(String, String, u64, f64)>,
    /// (name, size, have) per file being fetched.
    files: Vec<(String, u64, u64)>,
}

impl TorrentSnap {
    fn from_json(v: &serde_json::Value) -> Option<Self> {
        let o = v.as_object()?;
        let n = |k: &str| o.get(k).and_then(|x| x.as_u64()).unwrap_or(0);
        let mut t = TorrentSnap { seeds: n("seeds"), peers: n("peers"), connecting: n("connecting"), seen: n("seen"), ..Default::default() };
        for p in o.get("list").and_then(|x| x.as_array()).into_iter().flatten() {
            let s = |i: usize| p.get(i).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let u = |i: usize| p.get(i).and_then(|x| x.as_u64()).unwrap_or(0);
            let f = p.get(3).and_then(|x| x.as_f64()).unwrap_or(0.0);
            t.list.push((s(0), s(1), u(2), f));
        }
        for f in o.get("files").and_then(|x| x.as_array()).into_iter().flatten() {
            let name = f.get(0).and_then(|x| x.as_str()).unwrap_or("").to_string();
            let u = |i: usize| f.get(i).and_then(|x| x.as_u64()).unwrap_or(0);
            t.files.push((name, u(1), u(2)));
        }
        Some(t)
    }

    /// Table rows: one per connected peer, or one "finding peers" row.
    fn rows(&self) -> usize {
        self.list.len().max(1)
    }
}

fn read_snap(id: u64) -> Snap {
    let mut out = Snap::default();
    let data = progress_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .unwrap_or_default();
    if data.is_empty() {
        return out;
    }
    let v: serde_json::Value = serde_json::from_str(&data).unwrap_or(serde_json::Value::Null);
    let e = match v.get("items").and_then(|m| m.get(&id.to_string())) {
        Some(e) => e,
        None => return out,
    };
    out.live = true;
    out.downloaded = e.get("downloaded").and_then(|x| x.as_u64()).unwrap_or(0);
    out.total = e.get("total").and_then(|x| x.as_u64());
    out.speed = e.get("speed").and_then(|x| x.as_f64()).unwrap_or(0.0);
    out.resumable = e.get("resumable").and_then(|x| x.as_bool()).unwrap_or(false);
    out.phase = e
        .get("phase")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    out.resolution = e
        .get("resolution")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    out.server = e.get("server").and_then(|x| x.as_str()).unwrap_or("").to_string();
    if let Some(arr) = e.get("parts").and_then(|x| x.as_array()) {
        for p in arr.iter().take(32) {
            let n = |i: usize| p.get(i).and_then(|x| x.as_u64()).unwrap_or(0);
            out.parts.push((n(0), n(1), n(2)));
        }
    }
    out.torrent = e.get("torrent").and_then(TorrentSnap::from_json);
    if let Some(f) = e.get("fragments").and_then(|x| x.as_array()) {
        let n = |i: usize| f.get(i).and_then(|x| x.as_u64()).unwrap_or(0);
        if n(1) > 0 {
            out.fragments = Some((n(0).min(n(1)), n(1)));
        }
    }
    out
}

fn read_ui_prefs() -> (String, String) {
    let v: serde_json::Value = config_dir()
        .and_then(|p| std::fs::read_to_string(p.join("ui.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let lim = v
        .get("speed_limit_kbps")
        .and_then(|x| x.as_u64())
        .unwrap_or(0)
        .to_string();
    let fin = v
        .get("finish_action")
        .and_then(|x| x.as_str())
        .unwrap_or("nothing")
        .to_string();
    (lim, fin)
}

/// This download's own speed limit (KB/s, 0 = none).
/// Ask the app to run this download with `n` connections from now on.
fn send_cmd_conns(id: u64, n: usize) {
    let Some(p) = cmd_path() else { return };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() { return; }
    let mut val: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = val.as_array_mut() {
        arr.push(serde_json::json!({ "action": "conns", "id": id, "value": n }));
        if let Ok(json) = serde_json::to_string_pretty(&val) {
            let _ = crate::model::atomic_write(&p, json.as_bytes());
        }
    }
}

fn send_cmd_limit(id: u64, kbps: u64) {
    let Some(p) = cmd_path() else { return };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() { return; }
    let mut val: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = val.as_array_mut() {
        arr.push(serde_json::json!({ "action": "limit_one", "id": id, "kbps": kbps }));
        if let Ok(json) = serde_json::to_string_pretty(&val) {
            let _ = crate::model::atomic_write(&p, json.as_bytes());
        }
    }
}

/// Command with a payload (`limit` kbps, `finish` action).
fn send_cmd_kv(action: &str, k: &str, v: serde_json::Value) {
    let Some(p) = cmd_path() else { return };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() { return; }
    let mut val: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = val.as_array_mut() {
        let mut obj = serde_json::Map::new();
        obj.insert("action".to_string(), serde_json::Value::String(action.to_string()));
        obj.insert(k.to_string(), v);
        arr.push(serde_json::Value::Object(obj));
        if let Ok(json) = serde_json::to_string_pretty(&val) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}
/// Set once the user has closed the window, so the Close it sends is not
/// intercepted again.

fn send_cmd(id: u64, action: &str) {
    let Some(p) = cmd_path() else { return };
    let _guard = crate::model::fs_lock("cmd");
    if !_guard.owned() { return; }
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    if let Some(arr) = v.as_array_mut() {
        arr.retain(|e| !(e.get("id").and_then(|x| x.as_u64()) == Some(id)));
        arr.push(serde_json::json!({ "id": id, "action": action }));
        if let Ok(json) = serde_json::to_string_pretty(&v) {
            if let Some(parent) = p.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, &p);
            }
        }
    }
}

/// Open a file/folder with the OS default handler on any platform.
fn open_path(p: &std::path::Path) {
    #[cfg(windows)]
    {
        let mut c = std::process::Command::new("explorer");
        c.arg(p);
        crate::platform::start_program(c, "the folder");
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg(p).spawn();
    }
    #[cfg(all(not(windows), not(target_os = "macos")))]
    {
        let _ = std::process::Command::new("xdg-open").arg(p).spawn();
    }
}

fn fmt_eta(left: u64, speed: f64) -> String {
    if speed <= 1.0 {
        return "-".to_string();
    }
    let secs = (left as f64 / speed) as u64;
    if secs >= 3600 {
        format!("{} h {} m left", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{} m {} s left", secs / 60, secs % 60)
    } else {
        format!("{} s left", secs)
    }
}

/// Media length as IDM words it: "1 h 49 min", "6 min 23 s", "19 s".
fn fmt_duration(secs: u64) -> String {
    if secs >= 3600 {
        format!("{} h {} min", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{} min {} s", secs / 60, secs % 60)
    } else {
        format!("{secs} s")
    }
}

// ================= concept geometry =================
// `Downloading gui concepts.html` (measured in Chrome, border-box), tightened:
// the concept spaced its info rows 27 px apart and padded every block, which
// left the card both wide and airy. Same layout, denser rhythm.
//   card     470 wide (468 content + 2x1px border), 361 + 22n tall
//   header   1..38     mark 18 at (15,10), title 14/500 at x=41, controls 14
//   tabs     38..72    trough (15,46,440,26), three 145.33x22 segments
//   info     72..265   eight 13px rows at y=84 step 22, right edge 455
//   progress 265..273  track (15,266,440,7), r4, accent gradient fill
//   parts    273..     rule, Part Info row (h15 at y=293), strip (y=315,h9),
//                      table header (y=331,h20), rows at y=351 step 22, pad 10

/// Concept card width, border-box.
const PG_W: f32 = 470.0;
/// Card height with no part list: title + tabs + info + progress + rule.
const PG_MIN_H: f32 = 286.0 + ART_ROOM;
/// Card height with the part list collapsed but its header row still shown
/// (the chevron and the Pause/Close actions must stay reachable).
const PG_PART_HEAD_H: f32 = 320.0 + ART_ROOM;
/// Dead state (the item left the queue): title + notice + Close.
const PG_DEAD_H: f32 = 148.0;

const HDR_H: f32 = 38.0;
/// With Windows' own frame (Windows 10, or the setting), its caption has
/// the title and the buttons: the window's own header is moved out of view
/// and the window is this much shorter.
fn os_hdr() -> f32 {
    if crate::platform::system_title_bar() { 36.0 } else { 0.0 }
}
const MARK_X: f32 = 15.0;
const MARK_Y: f32 = 10.0;
const MARK_S: f32 = 18.0;
const TITLE_X: f32 = 41.0;
/// Vertical centre of the header (and of its two window controls).
const HDR_CY: f32 = 19.0;
const CTL_X1: f32 = 416.0;

const SEG_X: f32 = 15.0;
const SEG_Y: f32 = 44.0;
const SEG_W: f32 = 440.0;
const SEG_H: f32 = 24.0;
const SEG_PAD: f32 = 2.0;
const TAB_H: f32 = 20.0;
const TAB_ICON: f32 = 11.0;
/// Gap between the two neighbouring tabs of the strip.
const TAB_GAP: f32 = 3.0;

/// Content gutter (the concept's 15px padding inside the 1px border).
const PAD_X: f32 = 15.0;
/// Content right edge.
const IN_R: f32 = 455.0;
const INFO_Y: f32 = 84.0;
const ROW_STEP: f32 = 22.0;
const ROW_H: f32 = 15.0;

/// Room between the last info row and the bar for the progress bar styles
/// that draw above it (satellite, cloud, train, rocket…: `bars::ART_H`):
/// the satellite and the cloud sat on "Resume Support" without it.
const ART_ROOM: f32 = 18.0;
const PROG_Y: f32 = 266.0 + ART_ROOM;
const PROG_W: f32 = 440.0;
// A bold bar: the first thing the eye finds in the window.
const PROG_H: f32 = 11.0;

const PART_Y: f32 = 284.0 + ART_ROOM;
const HEAD_Y: f32 = 293.0 + ART_ROOM;
const HEAD_H: f32 = 15.0;
const STRIP_Y: f32 = 315.0 + ART_ROOM;
const STRIP_H: f32 = 9.0;
const TBL_HDR_Y: f32 = 331.0 + ART_ROOM;
const TBL_HDR_H: f32 = 20.0;
const TBL_Y: f32 = 351.0 + ART_ROOM;
const TBL_STEP: f32 = 22.0;
const TBL_PAD: f32 = 4.0;
const FOOT_PAD: f32 = 10.0;
/// Table columns: # | Status (flex) | Downloaded | Total, both right on IN_R.
const COL_NUM_W: f32 = 24.0;
/// A torrent peer's address column ("185.148.0.207:25518").
const PEER_ADDR_W: f32 = 128.0;
const COL_DL_X: f32 = IN_R - 170.0;
const COL_TOT_X: f32 = IN_R - 80.0;

/// Part rows the card grows to; beyond this the table scrolls.
const MAX_PART_ROWS: usize = 6;

/// Card height with `n` part rows — 511 at the concept's six samples.
fn card_h(n: usize) -> f32 {
    361.0 + ART_ROOM + TBL_STEP * n as f32
}

/// The concept's tabs, plus the per-download log.
const TABS: [(DmIcon, &str); 4] = [
    (DmIcon::Info, "Info"),
    (DmIcon::Chart, "Speed"),
    (DmIcon::Sliders, "Settings"),
    (DmIcon::Doc, "Log"),
];

/// Card-local rect (origin = the card's top-left, border included).
fn at(o: egui::Pos2, x: f32, y: f32, w: f32, h: f32) -> egui::Rect {
    egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h))
}

/// One concept info row: dim 13px label at the gutter, value right on IN_R.
/// The action of a next-step sentence, short enough for one row: the part
/// after its colon, up to the first alternative.
fn short_step(s: &str) -> String {
    let tail = s.split_once(": ").map(|(_, b)| b).unwrap_or(s);
    let first = tail.split([';']).next().unwrap_or(tail);
    let first = first.split(", or ").next().unwrap_or(first).split(", then").next().unwrap_or(first);
    let t = first.trim().trim_end_matches('.');
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn info_row(
    p: &egui::Painter,
    o: egui::Pos2,
    i: usize,
    label: &str,
    value: String,
    col: egui::Color32,
    font: egui::FontId,
) {
    let label = crate::i18n::t(label);
        let y = o.y + INFO_Y + ROW_STEP * i as f32;
        let lw = crate::shaped::width(p, label, &reg(13.0));
        crate::shaped::draw(
            p,
            egui::pos2(o.x + PAD_X, y),
            egui::Align2::LEFT_TOP,
            label,
            reg(13.0),
            pl().dm_lbl,
        );
        // The value can be a filename in any script, so it is drawn shaped.
        let v = elide_mid(p, &value, font.clone(), IN_R - PAD_X - lw - 12.0);
        crate::shaped::draw(
            p,
            egui::pos2(o.x + IN_R, y),
            egui::Align2::RIGHT_TOP,
            &v,
            font,
            col,
        );
    }

/// One compact label/value row (the concept's `.kv`): a dim label on the
/// gutter, the value right on the content edge. Denser than the Info tab's
/// rows, which stay exactly as they are.
fn kv_row(
    p: &egui::Painter,
    o: egui::Pos2,
    y: f32,
    label: &str,
    value: String,
    col: egui::Color32,
    font: egui::FontId,
) {
    let label = crate::i18n::t(label);
    let lf = reg(12.0);
    let lw = crate::shaped::width(p, label, &lf);
    crate::shaped::draw(
        p,
        egui::pos2(o.x + PAD_X, y),
        egui::Align2::LEFT_TOP,
        label,
        lf,
        pl().dm_lbl,
    );
    let v = elide_mid(p, &value, font.clone(), IN_R - PAD_X - lw - 12.0);
    crate::shaped::draw(
        p,
        egui::pos2(o.x + IN_R, y),
        egui::Align2::RIGHT_TOP,
        &v,
        font,
        col,
    );
}

struct ProgressApp {
    id: u64,
    /// The user (or a finished download) closed this window: it no longer
    /// reacts to a second close.
    closing: bool,
    /// Gone: the host drops it (and with it the window and its slot).
    closed: bool,
    /// This download's window slot (`claim_window("progress_<id>")`): a
    /// second request for the same download is ignored while it is open.
    _slot: Option<std::fs::File>,
    /// Extra windows open a little lower-right of the first, not on top.
    cascade: f32,
    cascaded: bool,
    /// Frames drawn: shown once the first ones are drawn (no white flash).
    frames: u32,
    /// Speed samples for the Speed tab graph (newest last).
    speed_hist: std::collections::VecDeque<f64>,
    /// Tail of this download's log (Log tab), re-read once a second.
    log_lines: Vec<String>,
    /// When "Copy log" was pressed (a short "Copied").
    log_copied: Option<Instant>,
    log_at: Instant,
    /// Where the window opens and stays: where the user last left it
    /// (issue #27), else the middle of the work area.
    spot: crate::model::WindowSpot,
    /// The card's height changed since the window was placed.
    resized: bool,
    /// This window saw the transfer running (not opened on a finished one).
    saw_live: bool,
    last_poll: Instant,
    item: Option<DownloadItem>,
    snap: Snap,
    /// 0 Info, 1 Speed, 2 Settings — the concept's tabs.
    tab: u8,
    limit_input: String,
    /// Connections just asked for with − / +, shown until the row has them.
    conns_asked: Option<usize>,
    limit_known: Option<u64>,
    /// The speed-limit field is in MB/s (else KB/s).
    limit_mb: bool,
    finish_sel: String,
    /// Last height sent to the OS, so the window is only resized on change.
    win_h: f32,
    /// Frames drawn since the last resize. The window is shown only once its
    /// size has held for two frames: a window shown and then resized showed
    /// its old picture stretched to the new size until the next frame
    /// (about half a second: tall, narrow text, Part Info cut off).
    since_resize: u32,
    /// The interface size its window was last drawn at (0: not yet).
    zoom: f32,
    /// Shown on screen yet, and frames drawn in all.
    shown: bool,
    frames_total: u32,
    /// When the download was seen finished, and when the Download complete
    /// dialog was seen on screen (it takes over from this window).
    finished_at: Option<std::time::SystemTime>,
    dialog_seen: Option<Instant>,
    /// When the dialog's window lock was first seen held.
    dialog_held: Option<Instant>,
    /// When the host first drew this window.
    opened_at: Option<Instant>,
    /// Chevron state of the part section.
    parts_open: bool,
    /// The engine label the transfer started with, and when it was first
    /// seen: shown in Status for a few seconds.
    engine_seen: Option<(String, Instant)>,
    /// Part-table scroll offset in pixels (long part lists).
    scroll: f32,
    /// The transfer finished and the "Download complete" dialog took over:
    /// this window closes itself.
    handoff: bool,
    /// Whether the app still runs: when it was last looked for, and how
    /// often in a row it was missing.
    app_check: Instant,
    app_missed: u8,
    /// The height the window was made with.
    open_h: f32,
    /// Frames drawn since it is on screen.
    seen_frames: u8,
    /// Theme key last applied: a switch in the main app repaints this window
    /// while it stays open (separate process, so ui.json is the channel).
    theme_seen: String,
    theme_check: Instant,
}

impl ProgressApp {
    fn refresh(&mut self) {
        let items = read_queue();
        self.item = items.into_iter().find(|d| d.id == self.id);
        self.snap = read_snap(self.id);
        // The app was closed by force: its last figures would stay here for
        // good ("Downloading", with a speed). Two looks 1.5 s apart, so a
        // restart of the app does not show.
        if self.snap.live {
            if self.app_check.elapsed() >= Duration::from_millis(1500) {
                self.app_check = Instant::now();
                self.app_missed = if crate::model::is_main_live() { 0 } else { self.app_missed.saturating_add(1) };
            }
            if self.app_missed >= 2 {
                self.snap = Snap::default();
                if let Some(it) = self.item.as_mut().filter(|d| !matches!(d.status, Status::Completed)) {
                    it.status = Status::Paused;
                    it.speed_bps = 0.0;
                }
            }
        }
        if self.engine_seen.is_none()
            && (self.snap.phase == crate::engine::PHASE_APP_ENGINE || self.snap.phase == crate::engine::PHASE_YTDLP)
        {
            self.engine_seen = Some((self.snap.phase.clone(), Instant::now()));
        }
        // Speed graph: the last ~30 s (one sample per refresh).
        self.speed_hist.push_back(if self.snap.live { self.snap.speed.max(0.0) } else { 0.0 });
        while self.speed_hist.len() > 120 {
            self.speed_hist.pop_front();
        }
        if self.tab == 3 && self.log_at.elapsed() >= Duration::from_secs(1) {
            self.log_at = Instant::now();
            self.log_lines = crate::engine::job_log_path(&self.id.to_string())
                .and_then(|p| std::fs::read_to_string(p).ok())
                .map(|t| t.lines().rev().take(600).map(str::to_string).collect::<Vec<_>>().into_iter().rev().collect())
                .unwrap_or_default();
        }
        // Queue file lags live counters: prefer the snapshot while active.
        // Keep displayed progress monotonic across retry legs (see app).
        if self.snap.live {
            if let Some(it) = self.item.as_mut() {
                // Only a *known* snapshot total may replace the row's size: the
                // helper reports none between the legs of a merged transfer, and
                // adopting that blank flipped the window to "Unknown".
                if let Some(t) = self.snap.total.filter(|t| *t > 0) {
                    if it.total_bytes != Some(t) {
                        it.total_bytes = Some(t);
                        it.downloaded_bytes = self.snap.downloaded;
                    }
                }
                it.downloaded_bytes = it.downloaded_bytes.max(self.snap.downloaded);
                // Never show more downloaded than the size (a retried range can
                // overshoot the engine's own total).
                if let Some(t) = it.total_bytes {
                    it.downloaded_bytes = it.downloaded_bytes.min(t);
                }
                it.speed_bps = self.snap.speed;
            }
        }
        self.last_poll = Instant::now();
        // Watched: this window saw the download live, or not yet finished
        // (queued, starting). A short download opened with Download File
        // Info could finish between two looks and never be seen live: its
        // window then stayed open beside "Download complete".
        if self.snap.live || self.item.as_ref().is_some_and(|d| !matches!(d.status, Status::Completed)) {
            self.saw_live = true;
        }
        // A finished transfer watched here: with "Download complete" on, that
        // dialog takes over. This window stays until the dialog is on screen
        // and closes just after (it closed first and the dialog came a
        // moment later: an empty gap); at most 4 s if the dialog never
        // comes. With it off this window closes and nothing more appears
        // (issue #27). A window opened on an already finished download stays.
        let finished = !self.snap.live && matches!(self.item.as_ref().map(|d| &d.status), Some(Status::Completed));
        self.handoff = false;
        if finished && self.saw_live {
            if !crate::model::ui_pref_bool("show_complete", true) {
                self.handoff = true;
            } else {
                let done_at = *self.finished_at.get_or_insert_with(std::time::SystemTime::now);
                // On screen: it says so in its file, or it holds its window
                // lock (its process is up) for a little while already.
                let said = crate::complete::shown_file(self.id)
                    .and_then(|f| std::fs::metadata(f).ok())
                    .and_then(|m| m.modified().ok())
                    .is_some_and(|t| t + Duration::from_secs(2) >= done_at);
                let held = crate::model::window_held(&format!("complete_{}", self.id));
                let held_for = if held { Some(*self.dialog_held.get_or_insert_with(Instant::now)) } else { None };
                let dialog_up = said || held_for.is_some_and(|t| t.elapsed() >= Duration::from_millis(350));
                if dialog_up {
                    self.dialog_seen.get_or_insert_with(Instant::now);
                    self.handoff = true;
                } else {
                    self.handoff = done_at.elapsed().is_ok_and(|e| e >= Duration::from_millis(2500));
                }
                // Until "Download complete" is up, this window still looks
                // like the download at 100%: never its finished state (Open
                // file / Open folder), which flashed before the dialog came.
                if !self.handoff {
                    if let Some(it) = self.item.as_mut() {
                        if let Some(t) = it.total_bytes.filter(|t| *t > 0) {
                            it.downloaded_bytes = t;
                        }
                        it.status = Status::Downloading;
                        it.speed_bps = 0.0;
                    }
                }
            }
        }
    }

    /// Its height is final: not a live download still waiting for its parts.
    fn parts_known(&self) -> bool {
        !self.snap.live
            || !self.parts_open
            || !self.snap.parts.is_empty()
            || self.snap.fragments.is_some()
            || self.snap.torrent.is_some()
    }

    /// Close this window: the host stops showing it (which is what closes
    /// it); the process ends with its last window (see `Host`).
    fn close_soon(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        self.closed = true;
    }

    /// The user closed the window (its X, Close, Alt+F4): the view goes away,
    /// the transfer does not. Closing a detail window must never change what
    /// the download is doing — Pause and Cancel are the explicit actions for
    /// that. The automatic close after completion goes through `close_soon`
    /// directly.
    fn close_by_user(&mut self, ctx: &egui::Context) {
        if self.closing {
            return;
        }
        self.closing = true;
        self.close_soon(ctx);
    }

    /// Progress as a 0..1 fraction: bytes of the size, or fragments of a
    /// stream that has no size yet (unknown and neither = 0).
    fn frac(&self, item: &DownloadItem) -> f32 {
        match (item.total_bytes, self.snap.fragments) {
            (Some(t), _) if t > 0 => (item.downloaded_bytes as f32 / t as f32).clamp(0.0, 1.0),
            (_, Some((i, n))) if n > 0 => (i as f32 / n as f32).clamp(0.0, 1.0),
            _ => 0.0,
        }
    }

    /// Time left from the fragment pace when the stream has no size: the
    /// bytes so far over the share of fragments done gives the whole.
    fn fragment_eta(&self, item: &DownloadItem) -> Option<String> {
        let (i, n) = self.snap.fragments?;
        if i == 0 || item.downloaded_bytes == 0 {
            return None;
        }
        let whole = item.downloaded_bytes as f64 * n as f64 / i as f64;
        Some(fmt_eta((whole as u64).saturating_sub(item.downloaded_bytes), item.speed_bps))
    }
}

/// Entry point for `--progress <id>`.
///
/// Every progress window lives in one process (the "host"): each process
/// costs about 200 MB for its graphics driver, so five downloads used to
/// cost a gigabyte. The first `--progress` becomes the host; later ones hand
/// their download to it (a file in `<config>/progress-open/`) and exit.
pub fn run() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let id: u64 = args
        .iter()
        .position(|a| a == "--progress")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse().ok())
        .unwrap_or_else(|| {
            eprintln!("--progress needs <id>");
            std::process::exit(2);
        });
    // Not over a full-screen game or presentation: the window comes when the
    // user is back, if its download still runs.
    if crate::platform::quiet_now() {
        crate::platform::wait_while_busy();
        let running = config_dir()
            .and_then(|d| std::fs::read_to_string(d.join("queue.json")).ok())
            .and_then(|s| serde_json::from_str::<Vec<crate::model::DownloadItem>>(&s).ok())
            .and_then(|v| v.into_iter().find(|d| d.id == id))
            .is_some_and(|d| matches!(d.status, crate::model::Status::Downloading | crate::model::Status::Queued));
        if !running {
            return Ok(());
        }
    }
    let mut host_slot = crate::model::claim_window("progress_host");
    if host_slot.is_none() {
        if hand_to_host(id) {
            return Ok(());
        }
        // The host did not take it (it was just closing): become the host.
        host_slot = crate::model::claim_window("progress_host");
    }
    let mut host = Host { windows: Vec::new(), root_frames: 0, _slot: host_slot, last_scan: Instant::now(), ended: false };
    host.open(id);
    if host.windows.is_empty() {
        return Ok(());
    }
    // The root window is never seen: 1x1, clear, with no taskbar button and
    // far off the screen. Every progress window is a viewport of its own,
    // so any of them can close while the others stay. (A hidden root gets
    // no frames, and the progress windows are drawn from its frame.)
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(crate::platform::app_id())
        .with_title("Download Craft")
        .with_inner_size([1.0, 1.0])
        .with_position([-32000.0, -32000.0])
        .with_decorations(false)
        .with_transparent(true)
        .with_taskbar(false)
        .with_mouse_passthrough(true);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    crate::platform::start_programs_apart();
    let end = eframe::run_native(
        "Download Craft",
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            // `true`: this whole window is the concept, so Segoe UI also
            // becomes its default proportional face.
            crate::fonts::install(cc, true);
            // Standalone process: follow the theme saved in `ui.json`.
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(host))
        }),
    );
    crate::app::wait_for_opening();
    end
}

/// Where other processes ask the host for a window: one empty file per
/// download id.
fn open_requests_dir() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("progress-open"))
}

/// The downloads whose windows are open in this process.
static OPEN_NOW: std::sync::Mutex<Vec<u64>> = std::sync::Mutex::new(Vec::new());

/// The host starts again (its graphics device was lost): the command line
/// opens the first window, and the others are asked for as usual.
pub fn ask_again(args: &mut Vec<String>) {
    let Ok(ids) = OPEN_NOW.try_lock() else { return };
    let Some((first, rest)) = ids.split_first() else { return };
    *args = vec!["--progress".to_string(), first.to_string()];
    if let Some(dir) = open_requests_dir() {
        let _ = std::fs::create_dir_all(&dir);
        for id in rest {
            let _ = std::fs::write(dir.join(id.to_string()), b"");
        }
    }
}

/// Ask the running host to open `id`'s window. True when it did (or the
/// window is already open); false when no host picked it up in time.
fn hand_to_host(id: u64) -> bool {
    // Already open in the host: its slot is held.
    match crate::model::claim_window(&format!("progress_{id}")) {
        None => return true,
        Some(slot) => drop(slot),
    }
    let Some(dir) = open_requests_dir() else { return false };
    let _ = std::fs::create_dir_all(&dir);
    let req = dir.join(id.to_string());
    if std::fs::write(&req, b"").is_err() {
        return false;
    }
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(3) {
        if !req.exists() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = std::fs::remove_file(&req);
    false
}

/// A new window for download `id`, or `None` when its window is already
/// open somewhere.
fn new_window(id: u64, cascade: f32) -> Option<ProgressApp> {
    // One window per download: a second start (Resume, Retry, a Redownload
    // while one is open) must not stack duplicates, while a window the user
    // closed must be replaceable straight away. Windows drops the claim the
    // moment the window's slot is released or the process ends.
    let slot = crate::model::claim_window(&format!("progress_{id}"))?;
    // Seed controls from shared settings (global limit + finish action).
    let (limit_input, finish_sel) = read_ui_prefs();
    let mut app = ProgressApp {
        closing: false,
        closed: false,
        _slot: Some(slot),
        cascade,
        cascaded: false,
        frames: 0,
        speed_hist: Default::default(),
        log_lines: Vec::new(),
        log_copied: None,
        log_at: Instant::now().checked_sub(Duration::from_secs(5)).unwrap_or_else(Instant::now),
        id,
        spot: crate::model::WindowSpot::new("pos_progress"),
        resized: false,
        saw_live: false,
        last_poll: Instant::now() - Duration::from_secs(10),
        item: None,
        snap: Snap::default(),
        tab: 0,
        limit_input,
        conns_asked: None,
        limit_known: None,
        limit_mb: false,
        finish_sel,
        win_h: 0.0,
        since_resize: 0,
        zoom: 0.0,
        shown: false,
        frames_total: 0,
        finished_at: None,
        dialog_seen: None,
        dialog_held: None,
        opened_at: None,
        // Part Info stays the way the user left it (issue #27).
        parts_open: crate::model::ui_pref_bool("progress_parts_open", true),
        engine_seen: None,
        scroll: 0.0,
        handoff: false,
        app_check: Instant::now(),
        app_missed: 0,
        open_h: 0.0,
        seen_frames: 0,
        theme_seen: String::new(),
        theme_check: Instant::now(),
    };
    app.refresh();
    Some(app)
}

/// The process that shows every progress window.
struct Host {
    windows: Vec<ProgressApp>,
    /// Frames the root has drawn (it is hidden again on the first ones:
    /// eframe shows a window after its first frame).
    root_frames: u32,
    _slot: Option<std::fs::File>,
    last_scan: Instant,
    ended: bool,
}

impl Host {
    fn open(&mut self, id: u64) {
        if self.windows.iter().any(|w| w.id == id && !w.closed) {
            return;
        }
        let cascade = 28.0 * (self.windows.len() % 8) as f32;
        if let Some(w) = new_window(id, cascade) {
            self.windows.push(w);
        }
    }

    /// Windows other processes asked for.
    fn take_requests(&mut self) {
        let Some(dir) = open_requests_dir() else { return };
        // Requests wait (their files stay) while the user plays or presents.
        if crate::platform::quiet_now() {
            return;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let _ = std::fs::remove_file(e.path());
            if let Ok(id) = name.parse::<u64>() {
                self.open(id);
            }
        }
    }
}

impl eframe::App for Host {
    /// Transparent and frameless: the concept's rounded card is painted by
    /// hand, so the surface behind it must stay clear.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        crate::platform::frame_cap(ctx);
        if self.ended {
            return;
        }
        // The invisible root: out of Alt+Tab (it is "shown", off the screen).
        if self.root_frames < 20 {
            self.root_frames += 1;
            crate::platform::hide_tiny_windows();
        }
        if self.last_scan.elapsed() >= Duration::from_millis(200) {
            self.last_scan = Instant::now();
            self.take_requests();
        }
        if let Ok(mut open) = OPEN_NOW.lock() {
            open.clear();
            open.extend(self.windows.iter().filter(|w| !w.closed).map(|w| w.id));
        }
        let system_bar = crate::platform::system_title_bar();
        // All of them share one interface size: the tallest must fit.
        let tall = self.windows.iter().filter(|w| !w.closed).map(|w| w.win_h).fold(0.0, f32::max);
        if tall > 0.0 {
            crate::platform::small_size(ctx, egui::vec2(PG_W, tall));
        }
        for w in self.windows.iter_mut().filter(|w| !w.closed) {
            // Made only once its height is known (a live download's parts are
            // waited for, 0.3 s at most): with Direct3D, a window resized
            // while hidden came up with its first, smaller picture stretched
            // over it for half a second.
            let opened = *w.opened_at.get_or_insert_with(Instant::now);
            if w.open_h == 0.0 {
                if !w.parts_known() && opened.elapsed() < Duration::from_millis(300) {
                    if w.last_poll.elapsed() >= Duration::from_millis(30) {
                        w.refresh();
                    }
                    ctx.request_repaint_after(Duration::from_millis(16));
                    continue;
                }
                w.open_h = w.wanted_h(ctx);
                w.win_h = w.open_h;
            }
            let title = w.item.as_ref().map(|d| d.filename.clone()).unwrap_or_else(|| format!("Download #{}", w.id));
            let mut vb = egui::ViewportBuilder::default()
                .with_app_id(crate::platform::app_id())
                .with_title(title)
                .with_inner_size([PG_W, w.open_h])
                .with_resizable(false)
                .with_decorations(system_bar)
                .with_transparent(!system_bar)
                .with_always_on_top();
            // Created hidden and shown once its first frames are drawn (no
            // white flash). Only the first builder says "hidden": a
            // visibility in every frame's builder made egui re-apply it,
            // and another window blinked when one closed.
            if w.frames == 0 {
                vb = vb.with_visible(false);
            }
            if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
                vb = vb.with_icon(std::sync::Arc::new(icon));
            }
            if w.frames < 3 {
                w.frames += 1;
                ctx.request_repaint();
            }
            let vid = egui::ViewportId::from_hash_of(("progress_window", w.id));
            // Shown once drawn, at a size that has held for two frames (see
            // `since_resize`); at most 30 frames late if it keeps changing.
            let settled = w.since_resize >= 2;
            let show_now = !w.shown && w.frames >= 2 && (settled || opened.elapsed() >= Duration::from_millis(800));
            if show_now {
                w.shown = true;
            }
            w.frames_total = w.frames_total.saturating_add(1);
            // And drawn again right after it shows: a picture given to a
            // hidden window may not be the one Windows puts up.
            if !w.shown || w.seen_frames < 4 {
                w.seen_frames += u8::from(w.shown);
                ctx.request_repaint();
            }
            ctx.show_viewport_immediate(vid, vb, |wctx, _| {
                crate::platform::fill_corners(wctx);
                crate::platform::see_through();
                crate::platform::square_windows(crate::bars::square_corners());
                // The interface size changed while it is open: the window
                // is made for the size of that moment.
                let zoom = wctx.zoom_factor();
                if w.zoom != 0.0 && w.zoom != zoom {
                    wctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(PG_W, w.win_h)));
                }
                w.zoom = zoom;
                if show_now {
                    wctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
                w.frame_ui(wctx)
            });
        }
        // Closed windows go (their slots with them).
        self.windows.retain(|w| !w.closed);
        if self.windows.is_empty() {
            // The last window closed: the process ends. A request that came
            // in meanwhile is taken first.
            self.take_requests();
            if self.windows.is_empty() {
                self.ended = true;
                self._slot = None;
                ctx.send_viewport_cmd_to(egui::ViewportId::ROOT, egui::ViewportCommand::Close);
                // Viewport Close is async and has been seen to no-op: back
                // it with a process exit (harmless if already closed).
                crate::threads::go(|| {
                    std::thread::sleep(Duration::from_millis(400));
                    crate::app::wait_for_opening();
                    std::process::exit(0);
                });
                return;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(200));
    }
}

impl ProgressApp {
    /// The height its content asks for.
    fn wanted_h(&self, ctx: &egui::Context) -> f32 {
        // The card follows the concept's own rules: one 25px row per part,
        // everything else fixed. A monitor-sized cap keeps a 32-connection
        // list usable — the table scrolls instead of leaving the screen.
        //
        // Every tab carries the part section (its header row holds the state
        // actions), so the height no longer depends on the tab.
        // A fragmented stream shows one row (see `fragment_parts`).
        let parts = self
            .snap
            .parts
            .len()
            .max(self.snap.fragments.map_or(0, |_| 1))
            .max(self.snap.torrent.as_ref().map_or(0, TorrentSnap::rows));
        let want_h = match &self.item {
            None => PG_DEAD_H,
            // The header row is always there: it carries the state actions
            // (Pause/Resume/Cancel, and Open file/folder + Close once the
            // transfer is done), so a finished download is not a dead end
            // even though the engine drops the part snapshot at the end.
            // Six rows at most: more connections scroll inside the table
            // instead of making the window taller.
            Some(_) if parts > 0 && self.parts_open => card_h(parts.min(MAX_PART_ROWS)),
            Some(_) => PG_PART_HEAD_H,
        };
        // The whole screen counts, not what is left of it at a large
        // interface size: that size gives way instead (`small_size`), or the
        // row with Pause and Cancel was cut off.
        let high = crate::model::work_area_unzoomed().map(|a| a.y).or_else(|| crate::model::work_area_rect(ctx).map(|w| w.height()));
        (match high {
            Some(h) => want_h.min((h - 40.0).max(PG_MIN_H)),
            None => want_h,
        }) - os_hdr()
    }

    /// One frame of this download's window (`ctx` is its own viewport).
    fn frame_ui(&mut self, ctx: &egui::Context) {
        if let Some(text) = crate::i18n::take_font_text() {
            crate::fonts::ensure_text(ctx, &text);
        }
        if let Some(it) = &self.item {
            crate::fonts::ensure_text(ctx, &it.filename);
        }
        // Alt+F4 / the taskbar's Close: same as the window's own X.
        if ctx.input(|i| i.viewport().close_requested())
            && !self.handoff
            && !self.closing
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.close_by_user(ctx);
        }
        // Theme switches made in the main app while this window is open: the
        // process only read ui.json at start-up, so poll the resolved key
        // (which also catches OS flips under "system").
        if self.theme_check.elapsed() >= Duration::from_secs(1) {
            self.theme_check = Instant::now();
            let theme = crate::app::stored_theme();
            let key = format!("{}:{}", theme, crate::app::theme_is_dark(ctx, &theme));
            if key != self.theme_seen {
                self.theme_seen = key;
                crate::app::apply_theme(ctx, &theme);
            }
        }
        // Fast enough that the speed readout visibly moves while a transfer
        // runs: the app republishes progress.json about ten times a second.
        if self.last_poll.elapsed() >= Duration::from_millis(100) {
            self.refresh();
        }
        // Finished and waiting for "Download complete": look every frame, so
        // this window goes the moment the dialog is up (it lingered about a
        // second: checks every 100-200 ms, then a redraw to close).
        let waiting = self.finished_at.is_some() && !self.handoff && !self.closed;
        if waiting {
            self.refresh();
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        if self.handoff {
            // Gone from the screen at once; the window itself closes with
            // the host's next frame, asked for now.
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(false));
            self.close_soon(ctx);
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        // The app republishes progress ten times a second: the speed and
        // sizes follow it as IDM's do (the bar's glide redraws on its own).
        ctx.request_repaint_after(Duration::from_millis(100));

        let want_h = self.wanted_h(ctx);
        if (self.win_h - want_h).abs() > 0.5 {
            self.win_h = want_h;
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(PG_W, want_h)));
            self.resized = true;
            self.since_resize = 0;
        } else {
            self.since_resize = self.since_resize.saturating_add(1);
        }
        // Drawn again at once at the new size (the host otherwise waits up
        // to 200 ms, while Windows stretches the old picture).
        if self.since_resize < 3 {
            ctx.request_repaint_of(egui::ViewportId::ROOT);
        }
        // Placed once (where the user last left it, else the middle). A size
        // change afterwards (part rows appearing, Part Info folded) keeps the
        // window where it is (it used to snap back to the middle, issue #27),
        // only nudged up to stay above the taskbar.
        let placed = self.spot.tick(ctx, egui::vec2(PG_W, want_h));
        if placed && !self.cascaded {
            self.cascaded = true;
            if self.cascade > 0.0 {
                self.spot.nudge(ctx, egui::vec2(self.cascade, self.cascade));
            }
        }
        if placed && self.resized {
            self.resized = false;
            if self.spot.has_spot() {
                self.spot.keep_on_screen(ctx, egui::vec2(PG_W, want_h));
            } else if !self.spot.center(ctx, egui::vec2(PG_W, want_h)) {
                // Never moved by the user: stays in the middle as it grows.
                self.resized = true;
            } else if self.cascade > 0.0 {
                // A second window: beside the first, not on top of it.
                self.spot.nudge(ctx, egui::vec2(self.cascade, self.cascade));
            }
        }

        let item = self.item.clone();
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE)
            .show(ctx, |ui| {
                let o = ui.max_rect().min - egui::vec2(0.0, os_hdr());
                match item.as_ref() {
                    Some(it) => self.paint(ui, it, o),
                    None => self.paint_dead(ui, o),
                }
            });
    }
}

impl ProgressApp {
    /// Card background, title bar and the tab strip — every state shares it.
    fn chrome(&mut self, ui: &mut egui::Ui, o: egui::Pos2, title: &str) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        p.rect(
            ui.max_rect(),
            if crate::bars::square_corners() { 0.0 } else { 8.0 },
            pl().dm_card,
            egui::Stroke::new(1.0_f32, pl().dm_line),
            egui::StrokeKind::Inside,
        );
        dm_mark(&p, at(o, MARK_X, MARK_Y, MARK_S, MARK_S));
        // The title carries the item's name, so it goes through the shaper too.
        crate::shaped::draw(
            &p,
            egui::pos2(o.x + TITLE_X, o.y + HDR_CY),
            egui::Align2::LEFT_CENTER,
            title,
            semi(14.0),
            pl().dm_txt,
        );
        // The bar drags the window, like the capture popup's header.
        if ui
            .interact(
                at(o, 0.0, 0.0, PG_W - 100.0, HDR_H),
                egui::Id::new("pg-header"),
                egui::Sense::click_and_drag(),
            )
            .drag_started()
        {
            crate::platform::start_drag(&ctx);
        }
        match title_buttons(ui, o.x + PG_W - 4.0, o.y + HDR_CY, &[WinBtn::Minimize, WinBtn::Close], "progress") {
            Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
            Some(WinBtn::Close) => self.close_by_user(&ctx),
            _ => {}
        }
    }

    /// The concept's segmented control: an inset trough with a hairline
    /// border, and the three tabs as separate pills inside it (the active one
    /// is the accent pill, the others are plain until hovered).
    fn tabs(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        // No trough: the tabs sit on the window's own background, with a
        // hairline under the row and an accent underline under the open tab.
        let base_y = o.y + SEG_Y + SEG_H;
        p.line_segment(
            [egui::pos2(o.x + 1.0, base_y - 0.5), egui::pos2(o.x + PG_W - 1.0, base_y - 0.5)],
            egui::Stroke::new(1.0_f32, pl().dm_line),
        );
        let inner = SEG_W - 2.0 * SEG_PAD;
        let tw = (inner - TAB_GAP * (TABS.len() as f32 - 1.0)) / TABS.len() as f32;
        for (i, (icon, name)) in TABS.iter().enumerate() {
            let x = SEG_X + SEG_PAD + i as f32 * (tw + TAB_GAP);
            let r = at(o, x, SEG_Y + SEG_PAD, tw, TAB_H);
            let b = ui.interact(r, egui::Id::new(("pg-tab", i)), egui::Sense::click());
            let sel = self.tab as usize == i;
            if sel {
                p.rect_filled(
                    egui::Rect::from_min_max(egui::pos2(r.min.x + 6.0, base_y - 2.0), egui::pos2(r.max.x - 6.0, base_y)),
                    1.0,
                    DM_ACC2(),
                );
            }
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let col = if sel { pl().dm_txt } else if b.hovered() { pl().dm_txt.gamma_multiply(0.8) } else { pl().dm_lbl };
            let font = if sel { semi(11.0) } else { reg(11.0) };
            let gw = p
                .layout_no_wrap((*name).to_string(), font.clone(), col)
                .size()
                .x;
            let x0 = r.center().x - (TAB_ICON + 5.0 + gw) / 2.0;
            dm_icon(
                &p,
                egui::Rect::from_center_size(
                    egui::pos2(x0 + TAB_ICON / 2.0, r.center().y),
                    egui::Vec2::splat(TAB_ICON),
                ),
                *icon,
                col,
                1.8,
            );
            p.stext(
                egui::pos2(x0 + TAB_ICON + 5.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                (*name).to_string(),
                font,
                col,
            );
            if b.clicked() {
                self.tab = i as u8;
            }
        }
    }

    /// The card for a live queue item: chrome, tabs, the active tab's body,
    /// the progress bar and the part section. The part section belongs to the
    /// card, not to the Info tab: every tab keeps its collapse toggle and the
    /// state actions.
    fn paint(&mut self, ui: &mut egui::Ui, item: &DownloadItem, o: egui::Pos2) {
        let p = ui.painter().clone();
        let frac = self.frac(item);
        let pct = (frac * 100.0).floor() as u64;
        // IDM's title: "<pct>%-<name>" (the design shows 39%-Stories-…).
        let finishing = self.snap.live && crate::engine::phase_is_finishing(&self.snap.phase);
        let raw_title = if finishing {
            // "MP3 43%-<name>" while converting, "Merging-<name>" for a merge.
            let p = &self.snap.phase;
            match p.rsplit_once(" · ") {
                Some((_, n)) if p.starts_with("Converting to MP3") => format!("MP3 {n}-{}", item.filename),
                _ => format!("{}-{}", crate::engine::phase_label(p.split(" · ").next().unwrap_or(p)), item.filename),
            }
        } else if item.total_bytes.unwrap_or(0) > 0 || frac > 0.0 {
            format!("{pct}%-{}", item.filename)
        } else {
            item.filename.clone()
        };
        let title = elide_mid(&p, &raw_title, semi(14.0), CTL_X1 - 34.0 - TITLE_X);
        self.chrome(ui, o, &title);
        self.tabs(ui, o);
        let downloading = self.snap.live
            && matches!(item.status, Status::Downloading | Status::Queued);
        match self.tab {
            1 => self.body_speed(ui, o, item, downloading),
            2 => self.body_settings(ui, o),
            3 => self.body_log(ui, o),
            _ => self.body_info(ui, o, item, downloading),
        }
        // The bar glides to each new value instead of jumping (IDM's).
        let frac = crate::app::smooth_frac(ui.ctx(), item.id, frac);
        self.progress_bar(ui, o, item, frac);
        self.parts(ui, o, item, downloading);
    }

    /// The item left the queue (removed or cancelled elsewhere).
    fn paint_dead(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let title = format!("Download #{}", self.id);
        self.chrome(ui, o, &title);
        p.stext(
            egui::pos2(o.x + PAD_X, o.y + 66.0),
            egui::Align2::LEFT_TOP,
            "No longer in the queue.",
            reg(13.0),
            pl().dm_dim,
        );
        let r = at(o, PAD_X, 96.0, 92.0, 32.0);
        let b = ui.interact(r, egui::Id::new("pg-dead-close"), egui::Sense::click());
        btn_flat(&p, r, b.hovered(), "Close");
        if b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if b.clicked() {
            self.close_soon(&ctx);
        }
    }

    /// True while a helper is in a stage that moves no bytes yet (YouTube's
    /// player challenge, a merge). The size may well be known already — the
    /// extension measured it before the transfer started — so "nothing has
    /// arrived" is the signal, not "size unknown".
    fn preparing(&self) -> bool {
        self.snap.live
            && self.snap.downloaded == 0
            && !self.snap.phase.is_empty()
            && !crate::engine::phase_is_downloading(&self.snap.phase)
    }

    /// The stage a live transfer is in before its first byte, worded for the
    /// Status row on its own ("Reading YouTube", "Waiting 5s for YouTube",
    /// "yt-dlp fallback — getting info"), or "Getting info" while nothing
    /// named one yet. `None` once bytes move: the status label says it.
    fn stage_text(&self) -> Option<String> {
        if !self.snap.live {
            return None;
        }
        // Which engine downloads, for its first seconds: green for the app's
        // own, blue for yt-dlp.
        if let Some((label, at)) = &self.engine_seen {
            if at.elapsed() < std::time::Duration::from_secs(4) {
                return Some(label.clone());
            }
        }
        // Every byte is in and a merge or an MP3 conversion runs: say so
        // (with its percentage) instead of a full bar saying "Downloading".
        if crate::engine::phase_is_finishing(&self.snap.phase) {
            return Some(crate::engine::phase_label(&self.snap.phase));
        }
        if self.snap.downloaded > 0 {
            return None;
        }
        Some(match self.snap.phase.as_str() {
            "" | "Downloading" => "Getting info".to_string(),
            p if crate::engine::phase_is_downloading(p) => "Getting info".to_string(),
            p => p.to_string(),
        })
    }

    /// The Status row's colour for an engine label (`None` = the usual).
    fn stage_color(&self, text: &str) -> Option<egui::Color32> {
        match text {
            crate::engine::PHASE_APP_ENGINE => Some(egui::Color32::from_rgb(0x34, 0xd3, 0x99)),
            crate::engine::PHASE_YTDLP => Some(egui::Color32::from_rgb(0x60, 0xa5, 0xfa)),
            _ => None,
        }
    }

    /// Concept Info tab: the detail rows, laid out in order. The resolution row
    /// is the one that comes and goes: a ZIP, a PDF or a photo has no frame
    /// size, and a "Resolution: -" row on a file that has no frames at all
    /// reads as a bug rather than as information.
    fn body_info(&mut self, ui: &mut egui::Ui, o: egui::Pos2, item: &DownloadItem, downloading: bool) {
        let p = ui.painter().clone();
        let status_col = match &item.status {
            Status::Completed => DM_OK,
            Status::Failed(_) => pl().dm_warn,
            Status::Paused | Status::Queued => DM_YEL,
            _ => pl().dm_txt,
        };
        // Rows are placed by their position, so the ones below a skipped row
        // move up instead of leaving a hole.
        let mut i = 0usize;
        let mut row = |label: &str, value: String, col: egui::Color32, font: egui::FontId| {
            let at = i;
            i += 1;
            info_row(&p, o, at, label, value, col, font);
        };
        row("Name:", item.filename.clone(), pl().dm_txt, reg(13.0));
        // A helper in a stage that moves no bytes yet (YouTube's player
        // challenge, a merge) is named here: "Downloading" with 0 of "-" and
        // no speed reads as a hang, and this can last ten seconds.
        let stage = if downloading { self.stage_text() } else { None };
        let stage_col = stage.as_deref().and_then(|s| self.stage_color(s)).unwrap_or(status_col);
        row(
            "Status:",
            stage.unwrap_or_else(|| item.status.label()),
            stage_col,
            reg(13.0),
        );
        // Live value while a video is arriving, the recorded one otherwise.
        // Empty means the file has no frames (or none ffprobe could read), and
        // then the row is left out entirely.
        let resolution = if !self.snap.resolution.is_empty() {
            self.snap.resolution.clone()
        } else {
            item.resolution.clone()
        };
        if !resolution.is_empty() {
            row("Resolution:", resolution, pl().dm_txt, reg(13.0));
        }
        // A stream has no size until it is done: IDM says so and shows the
        // duration instead of a number that changes with every fragment.
        let size = match item.total_bytes {
            Some(t) => format_bytes(t),
            None if item.duration_secs > 0 => format!("Unknown ({})", fmt_duration(item.duration_secs)),
            None if self.snap.fragments.is_some_and(|(i, _)| i > 0) && item.downloaded_bytes > 0 && !self.snap.live => {
                let (i, n) = self.snap.fragments.unwrap_or((1, 1));
                format!("~{} ({})", format_bytes((item.downloaded_bytes as f64 * n as f64 / i.max(1) as f64) as u64), crate::i18n::t("estimate"))
            }
            None if self.snap.fragments.is_some() => "Unknown (stream)".into(),
            None => "-".into(),
        };
        row("Size:", size, pl().dm_txt, reg(13.0));
        row(
            "Downloaded:",
            format_bytes(item.downloaded_bytes),
            pl().dm_txt,
            reg(13.0),
        );
        // Joining video and sound (or converting): no download speed, and
        // "Almost done" rather than "0 s left".
        let finishing = self.snap.live && crate::engine::phase_is_finishing(&self.snap.phase);
        row(
            "Speed:",
            if downloading && !finishing && item.speed_bps > 0.0 {
                crate::model::format_speed(item.speed_bps)
            } else {
                "-".into()
            },
            pl().dm_txt,
            reg(13.0),
        );
        if let Status::Failed(e) = &item.status {
            // A failed download: what to do next instead of a time left.
            let next = crate::app::repair::again_in(item).unwrap_or_else(|| short_step(crate::i18n::t(crate::model::failure_next_step(e))));
            row("Next step:", next, pl().dm_warn, reg(13.0));
        } else {
        row(
            "Remaining Time:",
            match item.total_bytes {
                _ if matches!(item.status, Status::Paused) => "Paused".into(),
                _ if downloading && finishing => "Almost done".into(),
                Some(t) if downloading => fmt_eta(t.saturating_sub(item.downloaded_bytes), item.speed_bps),
                None if downloading => self.fragment_eta(item).unwrap_or_else(|| "-".into()),
                _ => "-".into(),
            },
            pl().dm_txt,
            reg(13.0),
        );
        }
        let res = item.resumable || self.snap.resumable;
        // The server's place and distance share this line (src/geo.rs).
        let yes_no = if res { "Yes" } else { "No" };
        let server = self.snap.server.trim();
        row(
            if server.is_empty() { "Resume Support:" } else { "Resume · Server:" },
            if server.is_empty() { yes_no.into() } else { format!("{yes_no}  ·  {server}") },
            if res { DM_OK } else { pl().dm_lbl },
            if res { semi(13.0) } else { reg(13.0) },
        );
        // The status row carries the full server error as hover text (the
        // design's single line can only hold the short form).
        if let Status::Failed(e) = &item.status {
            ui.interact(
                at(o, PAD_X, INFO_Y + ROW_STEP, IN_R - PAD_X, ROW_H),
                egui::Id::new("pg-status"),
                egui::Sense::hover(),
            )
            .on_hover_text(format!("{e}

{} {}", crate::i18n::t("Next step:"), crate::i18n::t(crate::model::failure_next_step(e))));
        }
    }

    /// Concept Speed tab: thread count, live rate and the global cap.
    ///
    /// The rows keep the right edge of the Info tab but sit on the concept's
    /// denser rhythm; below them the cap gets a compact field and a compact
    /// accent button, with the two hint lines that explain it.
    fn body_speed(&mut self, ui: &mut egui::Ui, o: egui::Pos2, item: &DownloadItem, downloading: bool) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let live_conns = self.snap.parts.iter().filter(|(s, e, d)| s + d <= *e).count();
        // While it runs, − / + change its connections at once (the engine
        // holds the new count; the app saves it on the row).
        let shown = self.conns_asked.unwrap_or(item.connections);
        if self.conns_asked == Some(item.connections) {
            self.conns_asked = None;
        }
        let btns = downloading && !item.url.starts_with("magnet:");
        kv_row(
            &p,
            o,
            84.0,
            "Connections:",
            {
                let text = if downloading && live_conns > 0 {
                    format!("up to {shown}, {live_conns} parts left")
                } else {
                    format!("up to {shown}")
                };
                if btns { format!("{text}        ") } else { text }
            },
            pl().dm_txt,
            reg(12.0),
        );
        if btns {
            for (k, glyph, delta) in [(0, "\u{2212}", -1i32), (1, "+", 1)] {
                let r = egui::Rect::from_min_size(egui::pos2(o.x + IN_R - 46.0 + k as f32 * 24.0, 81.0), egui::vec2(22.0, 20.0));
                let resp = ui.interact(r, egui::Id::new(("pg-conns", k)), egui::Sense::click());
                p.rect_filled(r, 5.0, if resp.hovered() { pl().dm_hover2 } else { pl().dm_line });
                p.stext(r.center(), egui::Align2::CENTER_CENTER, glyph, reg(13.0), pl().dm_txt);
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let next = (shown as i32 + delta).clamp(1, 32) as usize;
                if resp.clicked() && next != shown {
                    self.conns_asked = Some(next);
                    send_cmd_conns(self.id, next);
                }
            }
        }
        kv_row(
            &p,
            o,
            111.0,
            "Current Speed:",
            if downloading && item.speed_bps > 0.0 {
                crate::model::format_speed(item.speed_bps)
            } else {
                "-".into()
            },
            pl().dm_txt,
            reg(12.0),
        );

        // ---- speed limit: one row — label, number, unit, Apply ----
        let row_y = 136.0;
        p.stext(
            egui::pos2(o.x + PAD_X, o.y + row_y + 15.0),
            egui::Align2::LEFT_CENTER,
            "This download:",
            reg(12.0),
            pl().dm_lbl,
        );
        let field = at(o, PAD_X + 104.0, row_y, 132.0, 30.0);
        dm_field(ui, "pg_limit", field, field.max.x - 10.0, &mut self.limit_input, "No limit", false);
        // KB/s | MB/s, so the number means what it says.
        let seg = at(o, PAD_X + 244.0, row_y, 104.0, 30.0);
        p.rect_filled(seg, DM_RAD, pl().dm_line);
        for (k, label) in ["KB/s", "MB/s"].iter().enumerate() {
            let r = egui::Rect::from_min_size(egui::pos2(seg.min.x + 3.0 + k as f32 * 49.0, seg.min.y + 3.0), egui::vec2(49.0, 24.0));
            let on = self.limit_mb == (k == 1);
            let resp = ui.interact(r, egui::Id::new(("pg-unit", k)), egui::Sense::click());
            if on {
                p.rect_filled(r, DM_RAD - 1.0, DM_ACC().gamma_multiply(0.9));
            } else if resp.hovered() {
                p.rect_filled(r, DM_RAD - 1.0, pl().dm_hover2);
            }
            p.stext(r.center(), egui::Align2::CENTER_CENTER, *label, semi(11.0), if on { egui::Color32::WHITE } else { pl().dm_dim });
            if resp.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                self.limit_mb = k == 1;
            }
        }
        let apply = at(o, IN_R - 76.0, row_y, 76.0, 30.0);
        let ab = ui.interact(apply, egui::Id::new("pg-apply"), egui::Sense::click());
        dm_gradient(&p, apply, DM_RAD, DM_ACC(), DM_ACC2());
        p.stext(apply.center(), egui::Align2::CENTER_CENTER, "Apply", semi(12.0), egui::Color32::WHITE);
        if ab.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if ab.clicked() {
            // Empty or 0 = no limit; decimals allowed ("1.5" MB/s).
            let txt = self.limit_input.trim().replace(',', ".");
            let v: f64 = if txt.is_empty() { 0.0 } else { txt.parse().unwrap_or(-1.0) };
            if v >= 0.0 {
                let kbps = (v * if self.limit_mb { 1024.0 } else { 1.0 }).round() as u64;
                send_cmd_limit(self.id, kbps);
                self.limit_known = Some(kbps);
            } else {
                self.limit_known = None;
            }
        }
        let fmt_cap = |k: u64| {
            if k >= 1024 {
                format!("{:.1} MB/s", k as f64 / 1024.0).replace(".0 MB", " MB")
            } else {
                format!("{k} KB/s")
            }
        };
        let note = match self.limit_known {
            Some(0) => "No limit — downloads use the full speed.".to_string(),
            Some(k) => format!("Every download is limited to {} in all (applied now).", fmt_cap(k)),
            None => "Limits every download in all · empty or 0 = no limit.".to_string(),
        };
        p.stext(egui::pos2(o.x + PAD_X, o.y + row_y + 40.0), egui::Align2::LEFT_CENTER, note, reg(10.5), pl().dm_dim);

        // ---- speed over the last half minute ----
        let g = at(o, PAD_X, 192.0, PROG_W, 66.0);
        p.rect_filled(g, 6.0, pl().dm_trough);
        p.rect_stroke(g, 6.0, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
        let plot = egui::Rect::from_min_max(egui::pos2(g.left() + 8.0, g.top() + 18.0), egui::pos2(g.right() - 8.0, g.bottom() - 6.0));
        for k in 1..=2 {
            let y = plot.top() + plot.height() * k as f32 / 3.0;
            p.hline(plot.x_range(), y, egui::Stroke::new(1.0_f32, pl().dm_line.gamma_multiply(0.7)));
        }
        p.stext(egui::pos2(g.left() + 8.0, g.top() + 9.0), egui::Align2::LEFT_CENTER, "Speed · last 30 s", reg(9.5), pl().dm_dim);
        let peak = self.speed_hist.iter().cloned().fold(0.0_f64, f64::max);
        if peak > 0.0 && self.speed_hist.len() > 1 {
            let n = self.speed_hist.len();
            let top = peak * 1.1;
            let pts: Vec<egui::Pos2> = self
                .speed_hist
                .iter()
                .enumerate()
                .map(|(i, v)| {
                    egui::pos2(
                        plot.left() + plot.width() * i as f32 / (n - 1) as f32,
                        plot.bottom() - plot.height() * (*v / top) as f32,
                    )
                })
                .collect();
            // A soft fill under the line: one quad (two triangles) per step.
            let mut mesh = egui::Mesh::default();
            let fill_top = DM_ACC().gamma_multiply(0.32);
            let fill_bot = DM_ACC().gamma_multiply(0.02);
            for w in pts.windows(2) {
                let base = mesh.vertices.len() as u32;
                mesh.colored_vertex(w[0], fill_top);
                mesh.colored_vertex(w[1], fill_top);
                mesh.colored_vertex(egui::pos2(w[1].x, plot.bottom()), fill_bot);
                mesh.colored_vertex(egui::pos2(w[0].x, plot.bottom()), fill_bot);
                mesh.add_triangle(base, base + 1, base + 2);
                mesh.add_triangle(base, base + 2, base + 3);
            }
            p.add(egui::Shape::mesh(mesh));
            p.add(egui::Shape::line(pts.clone(), egui::Stroke::new(1.8_f32, DM_ACC())));
            if let Some(last) = pts.last() {
                p.circle_filled(*last, 3.5, DM_ACC());
                p.circle_stroke(*last, 5.5, egui::Stroke::new(1.0_f32, DM_ACC().gamma_multiply(0.4)));
            }
            let now = self.speed_hist.back().copied().unwrap_or(0.0);
            p.stext(
                egui::pos2(g.right() - 8.0, g.top() + 9.0),
                egui::Align2::RIGHT_CENTER,
                format!("now {}  ·  peak {}", crate::model::format_speed(now), crate::model::format_speed(peak)),
                reg(9.5),
                pl().dm_txt,
            );
        } else {
            p.stext(plot.center(), egui::Align2::CENTER_CENTER, "The graph appears while it downloads", reg(10.0), pl().dm_dim);
        }
    }

    /// The engine's log for this download: connections, retries, fallbacks.
    fn body_log(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let p = ui.painter().clone();
        if self.log_lines.is_empty() {
            p.stext(
                egui::pos2(o.x + PAD_X, o.y + 86.0),
                egui::Align2::LEFT_TOP,
                "Nothing logged yet. Each start, connection, retry and fallback of this download shows up here.",
                reg(10.5),
                pl().dm_dim,
            );
            return;
        }
        // Copy the whole log (to paste into a report), or open its file.
        let ctx = ui.ctx().clone();
        let mut right = o.x + PAD_X + PROG_W;
        for (label, act) in [("Open file", 1u8), ("Copy log", 0u8)] {
            let w = p.layout_no_wrap(label.to_string(), reg(10.5), pl().dm_dim).size().x + 14.0;
            let r = egui::Rect::from_min_size(egui::pos2(right - w, o.y + 76.0), egui::vec2(w, 20.0));
            let b = ui.interact(r, egui::Id::new(("log-act", act)), egui::Sense::click());
            if b.hovered() {
                p.rect_filled(r, 5.0, pl().dm_hover);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.stext(r.center(), egui::Align2::CENTER_CENTER, label, reg(10.5), if b.hovered() { pl().dm_txt } else { pl().dm_dim });
            if b.clicked() {
                let path = crate::engine::job_log_path(&self.id.to_string());
                if act == 0 {
                    let all = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()).unwrap_or_else(|| self.log_lines.join("
"));
                    ctx.copy_text(all);
                    self.log_copied = Some(Instant::now());
                } else if let Some(p) = path {
                    open_path(&p);
                }
            }
            right -= w + 6.0;
        }
        if self.log_copied.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
            p.stext(egui::pos2(right - 4.0, o.y + 86.0), egui::Align2::RIGHT_CENTER, "Copied", reg(10.5), DM_OK);
            ctx.request_repaint_after(Duration::from_millis(300));
        }
        // Every line, wrapped and scrollable, the newest at the bottom.
        let area = egui::Rect::from_min_size(egui::pos2(o.x + PAD_X, o.y + 100.0), egui::vec2(PROG_W, 160.0));
        let font = egui::FontId::monospace(10.0);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area));
        egui::ScrollArea::vertical().id_salt("log-lines").stick_to_bottom(true).auto_shrink([false, false]).show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for line in &self.log_lines {
                let col = if line.contains("failed") || line.contains("gave up") || line.contains(" lost:") {
                    egui::Color32::from_rgb(0xf0, 0x80, 0x70)
                } else if line.contains("what to try") {
                    DM_YEL
                } else if line.contains("] done:") {
                    DM_OK
                } else {
                    pl().dm_txt
                };
                ui.add(egui::Label::new(egui::RichText::new(line).font(font.clone()).color(col)).wrap().selectable(true));
            }
        });
    }

    /// Concept Settings tab: what happens when the queue drains.
    ///
    /// The five choices are cards in a three-column grid (radio, icon, label);
    /// the picked one is outlined in the accent and tinted with it. The block
    /// sits in the middle of the pane, like the concept's centred pane.
    fn body_settings(&mut self, ui: &mut egui::Ui, o: egui::Pos2) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        // The block sits in the middle of the pane, like the concept's
        // centred pane: equal air above and below, no dead band.
        let y0 = 104.0;
        p.stext(
            egui::pos2(o.x + PAD_X, o.y + y0),
            egui::Align2::LEFT_TOP,
            "When the queue drains:",
            reg(11.0),
            pl().dm_lbl,
        );
        p.stext(
            egui::pos2(o.x + PAD_X, o.y + y0 + 19.0),
            egui::Align2::LEFT_TOP,
            "Choose what Download Craft does once the last item in the queue finishes.",
            reg(10.0),
            pl().dm_dim,
        );
        // value, label, Material glyph
        const OPTS: [(&str, &str, &str); 5] = [
            ("nothing", "Nothing", "\u{e15d}"),
            ("exit", "Exit app", "\u{e879}"),
            ("shutdown", "Shut down", "\u{e8ac}"),
            ("sleep", "Sleep", "\u{ef44}"),
            ("hibernate", "Hibernate", "\u{eb3b}"),
        ];
        let grid_y = o.y + y0 + 38.0;
        // Three to a row (five choices: two rows).
        let cw = (PROG_W - 12.0) / 3.0;
        for (i, (val, label, glyph)) in OPTS.iter().enumerate() {
            let col = (i % 3) as f32;
            let row = (i / 3) as f32;
            let r = egui::Rect::from_min_size(
                egui::pos2(o.x + PAD_X + col * (cw + 6.0), grid_y + row * 39.0),
                egui::vec2(cw, 33.0),
            );
            let b = ui.interact(r, egui::Id::new(("pg-fin", i)), egui::Sense::click());
            let sel = self.finish_sel == *val;
            p.rect_filled(
                r,
                7.0,
                if sel {
                    pl().dm_line
                } else if b.hovered() {
                    pl().dm_hover2
                } else {
                    pl().dm_line
                },
            );
            if sel {
                // The accent tint sits on top of the card fill, so the card
                // keeps its own surface under the colour.
                p.rect_filled(
                    r,
                    7.0,
                    egui::Color32::from_rgba_unmultiplied(DM_ACC().r(), DM_ACC().g(), DM_ACC().b(), 42),
                );
            }
            p.rect_stroke(
                r,
                7.0,
                egui::Stroke::new(1.0_f32, if sel { DM_ACC() } else { pl().dm_box_bd }),
                egui::StrokeKind::Inside,
            );
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            // radio
            let rc = egui::pos2(r.min.x + 15.0, r.center().y);
            if sel {
                p.circle_filled(rc, 6.0, DM_ACC());
                p.circle_filled(rc, 2.2, egui::Color32::WHITE);
            } else {
                p.circle_stroke(rc, 6.0, egui::Stroke::new(1.0_f32, pl().dm_box_bd));
            }
            // icon + label
            let icol = if sel { DM_ACC() } else { pl().dm_dim };
            p.stext(
                egui::pos2(r.min.x + 28.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                (*glyph).to_string(),
                crate::fonts::icon(13.0),
                icol,
            );
            p.stext(
                egui::pos2(r.min.x + 48.0, r.center().y),
                egui::Align2::LEFT_CENTER,
                (*label).to_string(),
                if sel { semi(11.0) } else { reg(11.0) },
                if sel { pl().dm_txt } else { pl().dm_dim },
            );
            if b.clicked() {
                self.finish_sel = (*val).to_string();
                send_cmd_kv("finish", "value", serde_json::Value::from(*val));
            }
        }
        p.stext(
            egui::pos2(o.x + PAD_X, o.y + y0 + 123.0),
            egui::Align2::LEFT_TOP,
            "Only applies when the queue runs out of items — active downloads are not interrupted.",
            reg(10.0),
            pl().dm_lbl,
        );
    }

    /// The accent progress bar (every tab keeps it: it is the "still
    /// running" signal), with the exact numbers as hover text.
    fn progress_bar(&mut self, ui: &mut egui::Ui, o: egui::Pos2, item: &DownloadItem, frac: f32) {
        let p = ui.painter().clone();
        let track = at(o, PAD_X, PROG_Y, PROG_W, PROG_H);
        // Before a single byte has arrived the bar sweeps a segment instead of
        // sitting empty: yt-dlp resolves YouTube's player challenge for several
        // seconds first, and a frozen bar is indistinguishable from a stalled
        // download. (The size is often already known from the browser probe, so
        // "no bytes yet" — not "no size" — is the signal.)
        let preparing = self.preparing();
        if preparing {
            // The plain track only behind the sweep: every bar style draws
            // its own (a flat bar showed behind the wavy line).
            p.rect_filled(track, PROG_H / 2.0, pl().dm_line);
            let t = ui.input(|i| i.time) as f32;
            let span = PROG_W * 0.32;
            // ~2.5s per sweep: detectable without being a strobe at the
            // window's 150ms repaint cadence.
            let left = (t * 0.4).fract() * (PROG_W + span) - span;
            let l = (track.min.x + left).max(track.min.x);
            let r = (track.min.x + left + span).min(track.max.x);
            if r - l > 1.0 {
                dm_gradient_x(
                    &p,
                    egui::Rect::from_min_size(egui::pos2(l, track.min.y), egui::vec2(r - l, PROG_H)),
                    PROG_H / 2.0,
                    DM_ACC(),
                    DM_ACC2(),
                );
            }
        } else {
            // The style chosen in Settings → Appearance → Progress bar (and
            // by a right click on this bar). The old "part by part" switch
            // still asks for the parts look.
            let mut style = crate::bars::current();
            if style == "classic" && crate::model::ui_pref_bool("segmented_progress_bar", false) {
                style = "parts".to_string();
            }
            let live = self.snap.live && !matches!(item.status, Status::Paused | Status::Completed | Status::Failed(_));
            let parts = self.part_spans(item);
            let hist: Vec<f64> = self.speed_hist.iter().copied().collect();
            let best = hist.iter().cloned().fold(0.0, f64::max);
            let speed = if best > 0.0 { (hist.last().copied().unwrap_or(0.0) / best) as f32 } else { 0.0 };
            let ctx = crate::bars::Ctx { t: ui.input(|i| i.time) as f32, live, speed, hist: &hist, parts: parts.as_deref() };
            crate::bars::paint(&p, track, frac, &style, &ctx);
            if live {
                ui.ctx().request_repaint_after(Duration::from_millis(33));
            }
        }
        // Right click on the bar: choose its style (Settings, live).
        let bar_area = egui::Rect::from_min_max(track.min - egui::vec2(0.0, crate::bars::ART_H), track.max + egui::vec2(0.0, 4.0));
        if ui.interact(bar_area, egui::Id::new("pg-bar-style"), egui::Sense::click()).secondary_clicked() {
            crate::settings::open_at("Progress bar");
        }
        // No tooltip on the bar: the same numbers are in the Info tab above it.
    }

    /// The bar's parts as (start, end, filled), each a fraction of the file:
    /// `None` for a single-stream download, which keeps the one filling bar.
    fn part_spans(&self, item: &DownloadItem) -> Option<Vec<(f32, f32, f32)>> {
        if self.snap.parts.len() < 2 || matches!(item.status, Status::Completed) {
            return None;
        }
        let total = self
            .snap
            .parts
            .iter()
            .map(|(_, e, _)| e + 1)
            .max()
            .unwrap_or(0)
            .max(item.total_bytes.unwrap_or(0));
        if total == 0 {
            return None;
        }
        let tf = total as f32;
        Some(
            self.snap
                .parts
                .iter()
                .map(|(s, e, d)| {
                    let len = (e + 1).saturating_sub(*s).max(1);
                    (*s as f32 / tf, (e + 1) as f32 / tf, (*d as f32 / len as f32).clamp(0.0, 1.0))
                })
                .collect(),
        )
    }

    /// Part Info section: rule, header row with the state actions, the part
    /// strip and the per-part table (scrolled when it outgrows the card).
    fn parts(&mut self, ui: &mut egui::Ui, o: egui::Pos2, item: &DownloadItem, downloading: bool) {
        let ctx = ui.ctx().clone();
        let p = ui.painter().clone();
        let done = matches!(item.status, Status::Completed);
        let failed = matches!(item.status, Status::Failed(_));
        let paused = matches!(item.status, Status::Paused);
        // A live transfer always has parts; a finished/failed one has none
        // (the engine drops the snapshot), which must not cost the header row
        // its actions.
        // A helper fetching a fragmented stream has no byte ranges, only a
        // fragment count: that is its part list (IDM shows one too).
        let frags = self.snap.fragments.filter(|_| self.snap.parts.is_empty());
        let swarm = self.snap.torrent.clone();
        let has_parts = !self.snap.parts.is_empty() || frags.is_some() || swarm.is_some();
        p.line_segment(
            [
                egui::pos2(o.x + 1.0, o.y + PART_Y + 0.5),
                egui::pos2(o.x + PG_W - 1.0, o.y + PART_Y + 0.5),
            ],
            egui::Stroke::new(1.0_f32, pl().dm_line),
        );
        let chev = egui::Rect::from_center_size(
            egui::pos2(o.x + 25.0, o.y + HEAD_Y + HEAD_H / 2.0),
            egui::Vec2::splat(12.0),
        );
        // A torrent has no parts of its own: its header counts the swarm.
        let head = match &swarm {
            Some(t) => format!("Peers  ·  {} seeds  ·  {} peers  ·  {} connecting", t.seeds, t.peers, t.connecting),
            None => "Part Info".to_string(),
        };
        // The words open and close the list too, not only the arrow (#73).
        let words = crate::shaped::measure(&p, &head, &reg(12.0), None).x;
        let mut press = chev.expand(6.0);
        press.max.x = o.x + 37.0 + words + 6.0;
        let cb = ui.interact(press, egui::Id::new("pg-chev"), egui::Sense::click());
        let cb = if has_parts {
            cb.on_hover_text(if self.parts_open {
                "Hide the part list"
            } else {
                "Show the part list"
            })
        } else {
            cb
        };
        if cb.hovered() && has_parts {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        dm_icon(
            &p,
            chev,
            if self.parts_open {
                DmIcon::ChevronUp
            } else {
                DmIcon::Chevron
            },
            if cb.hovered() { pl().dm_txt } else { pl().dm_dim },
            2.0,
        );
        p.stext(
            egui::pos2(o.x + 37.0, o.y + HEAD_Y + HEAD_H / 2.0),
            egui::Align2::LEFT_CENTER,
            head,
            reg(12.0),
            pl().dm_dim,
        );
        if cb.clicked() && has_parts {
            self.parts_open = !self.parts_open;
            crate::model::ui_pref_set_bool("progress_parts_open", self.parts_open);
        }
        // Right cluster, right-aligned on the content edge: the concept's
        // [Pause] [Close], swapping in whatever this state can actually do.
        let actions: Vec<(Option<DmIcon>, &str, &str)> = if done {
            vec![
                (Some(DmIcon::Doc), "Open file", "file"),
                (Some(DmIcon::Folder), "Open folder", "dir"),
                (None, "Close", "close"),
            ]
        } else if failed {
            vec![
                (Some(DmIcon::Refresh), "Fix it", "fix"),
                (Some(DmIcon::Folder), "Open folder", "dir"),
                (None, "Close", "close"),
            ]
        } else if paused {
            // The row is already stopped: Cancel just puts the window away
            // (the title bar's × does the same).
            vec![
                (Some(DmIcon::Play), "Resume", "resume"),
                (None, "Cancel", "close"),
            ]
        } else if !downloading {
            vec![(None, "Cancel", "cancel")]
        } else {
            // Pause and Cancel only, as IDM: Cancel stops the transfer (the
            // partial file is kept, so it can be resumed from the list) and
            // closes the window, which made a separate Close the same button.
            vec![
                (Some(DmIcon::Pause), "Pause", "pause"),
                (None, "Cancel", "stop"),
            ]
        };
        let mut right = IN_R;
        for (icon, label, act) in actions.iter().rev() {
            let gw = p
                .layout_no_wrap((*label).to_string(), reg(12.0), pl().dm_dim)
                .size()
                .x;
            let iw = if icon.is_some() { 17.0 } else { 0.0 };
            let w = iw + gw;
            let r = egui::Rect::from_min_size(
                egui::pos2(o.x + right - w, o.y + HEAD_Y - 4.0),
                egui::vec2(w, HEAD_H + 8.0),
            );
            let b = ui.interact(r, egui::Id::new(("pg-act", act)), egui::Sense::click());
            let col = if b.hovered() { pl().dm_txt } else { pl().dm_dim };
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if let Some(ic) = icon {
                // Centre the icon on the letters' height (cap height above the
                // baseline), not on the text box, which includes the space
                // below the line, so the icon and "Pause" sit level.
                let g = p.layout_no_wrap((*label).to_string(), reg(12.0), col);
                let top = r.center().y - g.size().y / 2.0;
                // The middle of the letters as drawn (their ink, not the
                // line box): "Pause" and "Resume" have no letters below the
                // line, so this is the middle of the capital's height.
                let mid = top + g.mesh_bounds.center().y;
                dm_icon(
                    &p,
                    egui::Rect::from_center_size(
                        egui::pos2(r.min.x + 6.0, mid),
                        egui::Vec2::splat(14.0),
                    ),
                    *ic,
                    col,
                    2.0,
                );
            }
            p.stext(
                egui::pos2(r.min.x + iw, r.center().y),
                egui::Align2::LEFT_CENTER,
                (*label).to_string(),
                reg(12.0),
                col,
            );
            if b.clicked() {
                match *act {
                    "pause" => send_cmd(self.id, "pause"),
                    "resume" => send_cmd(self.id, "resume"),
                    "fix" => send_cmd(self.id, "fix"),
                    "cancel" => send_cmd(self.id, "cancel"),
                    "stop" => {
                        send_cmd(self.id, "cancel");
                        self.closing = true;
                        self.close_soon(&ctx);
                    }
                    "close" => self.close_by_user(&ctx),
                    "file" => open_path(&item.dest_path()),
                    "dir" => {
                        if let Some(dir) = item.dest_path().parent() {
                            open_path(dir);
                        }
                    }
                    _ => {}
                }
            }
            right -= w + 18.0;
        }
        // No snapshot (finished, failed or not yet started): the header row
        // above *is* the whole section — it still holds the state actions.
        if !has_parts || !self.parts_open {
            return;
        }
        if let Some((i, n)) = frags {
            self.fragment_parts(&p, o, i, n, downloading);
            return;
        }
        if let Some(t) = swarm {
            self.torrent_parts(ui, &p, o, &t, downloading);
            return;
        }

        // ---- part strip: one segment per part, as wide as its byte span ----
        let strip = at(o, PAD_X, STRIP_Y, PROG_W, STRIP_H);
        let n = self.snap.parts.len();
        let lens: Vec<u64> = self
            .snap
            .parts
            .iter()
            .map(|(s, e, _)| e.saturating_sub(*s) + 1)
            .collect();
        let sum = lens.iter().sum::<u64>().max(1);
        let corner = |first: bool, last: bool| egui::CornerRadius {
            nw: if first { 2 } else { 0 },
            sw: if first { 2 } else { 0 },
            ne: if last { 2 } else { 0 },
            se: if last { 2 } else { 0 },
        };
        let mut x = strip.min.x;
        for (i, (_, _, d)) in self.snap.parts.iter().enumerate() {
            let len = lens[i];
            let w = strip.width() * (len as f32 / sum as f32);
            let seg = egui::Rect::from_min_size(egui::pos2(x, strip.min.y), egui::vec2(w, STRIP_H));
            let f = if len > 0 {
                (*d as f32 / len as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            // Green finished/receiving, amber while it has nothing yet (the
            // concept's "Connecting..."), slate otherwise.
            let base = if f >= 1.0 {
                DM_OK
            } else if f > 0.0 || !downloading {
                pl().dm_box_bd
            } else {
                DM_YEL
            };
            p.rect_filled(seg, corner(i == 0, i + 1 == n), base);
            if f > 0.0 && f < 1.0 {
                p.rect_filled(
                    egui::Rect::from_min_size(seg.min, egui::vec2(seg.width() * f, STRIP_H)),
                    corner(i == 0, false),
                    DM_OK,
                );
            }
            x += w;
        }

        // ---- table: header row, then one row per part ----
        // A stream arrives in hundreds of pieces: listing them all put the
        // finished ones on top and called every piece not begun yet
        // "Connecting...". Like IDM, list only what is arriving now (or the
        // next piece), with how many are done in the header.
        let many = n > 32;
        let shown: Vec<usize> = if many {
            let unfinished = |i: &usize| self.snap.parts[*i].2 < lens[*i];
            let active: Vec<usize> = (0..n).filter(|i| unfinished(i) && self.snap.parts[*i].2 > 0).collect();
            if active.is_empty() { (0..n).filter(unfinished).take(1).collect() } else { active }
        } else {
            (0..n).collect()
        };
        let pieces_done = (0..n).filter(|&i| self.snap.parts[i].2 >= lens[i]).count();
        let hdr_y = o.y + TBL_HDR_Y + 4.0;
        p.stext(
            egui::pos2(o.x + PAD_X, hdr_y),
            egui::Align2::LEFT_TOP,
            "#",
            reg(10.0),
            pl().dm_head,
        );
        p.stext(
            egui::pos2(o.x + PAD_X + COL_NUM_W, hdr_y),
            egui::Align2::LEFT_TOP,
            if many { format!("Status  ·  {pieces_done} of {n} pieces done") } else { "Status".to_string() },
            reg(10.0),
            pl().dm_head,
        );
        p.stext(
            egui::pos2(o.x + COL_DL_X + 90.0, hdr_y),
            egui::Align2::RIGHT_TOP,
            "Downloaded",
            reg(10.0),
            pl().dm_head,
        );
        p.stext(
            egui::pos2(o.x + COL_TOT_X + 80.0, hdr_y),
            egui::Align2::RIGHT_TOP,
            "Total",
            reg(10.0),
            pl().dm_head,
        );
        p.line_segment(
            [
                egui::pos2(o.x + PAD_X, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
                egui::pos2(o.x + IN_R, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
            ],
            egui::Stroke::new(1.0_f32, pl().dm_line),
        );
        let rows_top = o.y + TBL_Y;
        let rows_bottom = (ui.max_rect().max.y - 1.0 - FOOT_PAD).max(rows_top);
        let rows_rect = egui::Rect::from_min_max(
            egui::pos2(o.x + 1.0, rows_top),
            egui::pos2(o.x + PG_W - 1.0, rows_bottom),
        );
        let table_h = TBL_STEP * shown.len() as f32;
        let max_scroll = (table_h - rows_rect.height()).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        let rows = ui.interact(rows_rect, egui::Id::new("pg-rows"), egui::Sense::hover());
        if rows.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                self.scroll = (self.scroll - dy).clamp(0.0, max_scroll);
            }
        }
        let pc = p.with_clip_rect(rows_rect);
        for (row, &i) in shown.iter().enumerate() {
            let d = &self.snap.parts[i].2;
            let y = rows_top + TBL_STEP * row as f32 - self.scroll;
            if y > rows_bottom || y + TBL_STEP < rows_top {
                continue;
            }
            let len = lens[i];
            let f = if len > 0 {
                (*d as f32 / len as f32).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (status, col) = if len > 0 && *d >= len {
                ("Finished", DM_OK)
            } else if downloading && f > 0.0 {
                ("Receiving Data", DM_OK)
            } else if downloading {
                ("Connecting...", DM_YEL)
            } else if f > 0.0 {
                ("Incomplete", pl().dm_dim)
            } else {
                ("Waiting", pl().dm_lbl)
            };
            pc.stext(
                egui::pos2(o.x + PAD_X, y + TBL_PAD),
                egui::Align2::LEFT_TOP,
                (i + 1).to_string(),
                reg(10.0),
                pl().dm_lbl,
            );
            pc.stext(
                egui::pos2(o.x + PAD_X + COL_NUM_W, y + TBL_PAD),
                egui::Align2::LEFT_TOP,
                status,
                reg(10.0),
                col,
            );
            pc.stext(
                egui::pos2(o.x + COL_DL_X + 90.0, y + TBL_PAD),
                egui::Align2::RIGHT_TOP,
                // The concept leaves the cell blank while a part has nothing.
                if *d > 0 { format_bytes(*d) } else { String::new() },
                reg(10.0),
                pl().dm_dim,
            );
            pc.stext(
                egui::pos2(o.x + COL_TOT_X + 80.0, y + TBL_PAD),
                egui::Align2::RIGHT_TOP,
                // A stream segment not yet fetched has no size to show (its
                // placeholder slot is one byte wide).
                if len <= 1 && *d == 0 { String::new() } else { format_bytes(len) },
                reg(10.0),
                pl().dm_dim,
            );
            if row + 1 < shown.len() {
                pc.line_segment(
                    [
                        egui::pos2(o.x + 1.0, y + TBL_STEP - 0.5),
                        egui::pos2(o.x + PG_W - 1.0, y + TBL_STEP - 0.5),
                    ],
                    egui::Stroke::new(1.0_f32, pl().dm_trough),
                );
            }
        }
        if max_scroll > 0.0 {
            let bar_h = (rows_rect.height() * rows_rect.height() / table_h).max(24.0);
            let t = self.scroll / max_scroll;
            let y = rows_top + (rows_rect.height() - bar_h) * t;
            // The same thin, see-through handle as the main list's bars.
            p.rect_filled(
                egui::Rect::from_min_size(egui::pos2(o.x + PG_W - 7.0, y), egui::vec2(4.0, bar_h)),
                2.0,
                pl().dm_dim.gamma_multiply(if rows.hovered() { 0.55 } else { 0.30 }),
            );
        }
    }

    /// Part Info for a torrent: the strip is the files (each as wide as its
    /// size, filled as far as it has arrived), and the table is the peers
    /// connected now, fastest first, with what each has sent.
    fn torrent_parts(&mut self, ui: &egui::Ui, p: &egui::Painter, o: egui::Pos2, t: &TorrentSnap, downloading: bool) {
        // ---- strip: one segment per file ----
        let strip = at(o, PAD_X, STRIP_Y, PROG_W, STRIP_H);
        let sum = t.files.iter().map(|f| f.1).sum::<u64>().max(1);
        if t.files.is_empty() {
            p.rect_filled(strip, 2.0, pl().dm_box_bd);
        }
        let mut x = strip.min.x;
        for (i, (_, len, have)) in t.files.iter().enumerate() {
            let w = strip.width() * (*len as f32 / sum as f32);
            let seg = egui::Rect::from_min_size(egui::pos2(x, strip.min.y), egui::vec2(w, STRIP_H));
            let f = if *len > 0 { (*have as f32 / *len as f32).clamp(0.0, 1.0) } else { 1.0 };
            p.rect_filled(seg, 1.0, if f >= 1.0 { DM_OK } else { pl().dm_box_bd });
            if f > 0.0 && f < 1.0 {
                p.rect_filled(egui::Rect::from_min_size(seg.min, egui::vec2(seg.width() * f, STRIP_H)), 1.0, DM_OK);
            }
            // A hairline between files.
            if i > 0 {
                p.line_segment([seg.left_top(), seg.left_bottom()], egui::Stroke::new(1.0_f32, pl().dm_card));
            }
            x += w;
        }

        // ---- table: the connected peers ----
        let hdr_y = o.y + TBL_HDR_Y + 4.0;
        // Columns: #, the peer's address, its client, what it sent, its speed
        // (each value in its own column, as the part table has them).
        let client_x = o.x + PAD_X + COL_NUM_W + PEER_ADDR_W;
        for (x, align, text) in [
            (o.x + PAD_X, egui::Align2::LEFT_TOP, "#"),
            (o.x + PAD_X + COL_NUM_W, egui::Align2::LEFT_TOP, "Peer"),
            (client_x, egui::Align2::LEFT_TOP, "Client"),
            (o.x + COL_DL_X + 90.0, egui::Align2::RIGHT_TOP, "Received"),
            (o.x + COL_TOT_X + 80.0, egui::Align2::RIGHT_TOP, "Speed"),
        ] {
            p.stext(egui::pos2(x, hdr_y), align, text, reg(10.0), pl().dm_head);
        }
        p.line_segment(
            [
                egui::pos2(o.x + PAD_X, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
                egui::pos2(o.x + IN_R, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
            ],
            egui::Stroke::new(1.0_f32, pl().dm_line),
        );
        let rows_top = o.y + TBL_Y;
        let rows_bottom = (ui.max_rect().max.y - 1.0 - FOOT_PAD).max(rows_top);
        let rows_rect = egui::Rect::from_min_max(egui::pos2(o.x + 1.0, rows_top), egui::pos2(o.x + PG_W - 1.0, rows_bottom));
        if t.list.is_empty() {
            let (text, col) = if downloading {
                (format!("Finding peers…  ({} known)", t.seen), DM_YEL)
            } else {
                ("No peers connected".to_string(), pl().dm_lbl)
            };
            p.stext(egui::pos2(o.x + PAD_X + COL_NUM_W, rows_top + TBL_PAD), egui::Align2::LEFT_TOP, text, reg(10.0), col);
            return;
        }
        let n = t.list.len();
        let table_h = TBL_STEP * n as f32;
        let max_scroll = (table_h - rows_rect.height()).max(0.0);
        self.scroll = self.scroll.clamp(0.0, max_scroll);
        let rows = ui.interact(rows_rect, egui::Id::new("pg-rows"), egui::Sense::hover());
        if rows.hovered() {
            let dy = ui.input(|i| i.smooth_scroll_delta.y);
            if dy != 0.0 {
                self.scroll = (self.scroll - dy).clamp(0.0, max_scroll);
            }
        }
        let pc = p.with_clip_rect(rows_rect);
        let addr_w = PEER_ADDR_W - 8.0;
        let client_w = (o.x + COL_DL_X + 90.0 - 64.0) - client_x;
        let fit = |pc: &egui::Painter, s: &str, w: f32, col: egui::Color32| -> String {
            let mut c = s.to_string();
            if pc.layout_no_wrap(c.clone(), reg(10.0), col).size().x <= w {
                return c;
            }
            while !c.is_empty() && pc.layout_no_wrap(format!("{c}…"), reg(10.0), col).size().x > w {
                c.pop();
            }
            format!("{c}…")
        };
        for (i, (addr, client, got, speed)) in t.list.iter().enumerate() {
            let y = rows_top + TBL_STEP * i as f32 - self.scroll;
            if y > rows_bottom || y + TBL_STEP < rows_top {
                continue;
            }
            pc.stext(egui::pos2(o.x + PAD_X, y + TBL_PAD), egui::Align2::LEFT_TOP, (i + 1).to_string(), reg(10.0), pl().dm_lbl);
            let col = if *speed > 0.0 { DM_OK } else { pl().dm_dim };
            pc.stext(egui::pos2(o.x + PAD_X + COL_NUM_W, y + TBL_PAD), egui::Align2::LEFT_TOP, fit(&pc, addr, addr_w, col), reg(10.0), col);
            if !client.is_empty() {
                pc.stext(egui::pos2(client_x, y + TBL_PAD), egui::Align2::LEFT_TOP, fit(&pc, client, client_w, pl().dm_dim), reg(10.0), pl().dm_dim);
            }
            pc.stext(
                egui::pos2(o.x + COL_DL_X + 90.0, y + TBL_PAD),
                egui::Align2::RIGHT_TOP,
                if *got > 0 { format_bytes(*got) } else { String::new() },
                reg(10.0),
                pl().dm_dim,
            );
            pc.stext(
                egui::pos2(o.x + COL_TOT_X + 80.0, y + TBL_PAD),
                egui::Align2::RIGHT_TOP,
                if *speed >= 1.0 { crate::model::format_speed(*speed) } else { String::new() },
                reg(10.0),
                col,
            );
            if i + 1 < n {
                pc.line_segment(
                    [egui::pos2(o.x + 1.0, y + TBL_STEP - 0.5), egui::pos2(o.x + PG_W - 1.0, y + TBL_STEP - 0.5)],
                    egui::Stroke::new(1.0_f32, pl().dm_trough),
                );
            }
        }
        if max_scroll > 0.0 {
            let bar_h = (rows_rect.height() * rows_rect.height() / table_h).max(24.0);
            let tt = self.scroll / max_scroll;
            let y = rows_top + (rows_rect.height() - bar_h) * tt;
            p.rect_filled(
                egui::Rect::from_min_size(egui::pos2(o.x + PG_W - 7.0, y), egui::vec2(4.0, bar_h)),
                2.0,
                pl().dm_dim.gamma_multiply(if rows.hovered() { 0.55 } else { 0.30 }),
            );
        }
    }

    /// Part Info for a fragmented stream: the strip fills with the fragments
    /// done, and one row says how many of how many.
    fn fragment_parts(&self, p: &egui::Painter, o: egui::Pos2, i: u64, n: u64, downloading: bool) {
        let strip = at(o, PAD_X, STRIP_Y, PROG_W, STRIP_H);
        p.rect_filled(strip, 2.0, if downloading && i == 0 { DM_YEL } else { pl().dm_box_bd });
        let f = (i as f32 / n.max(1) as f32).clamp(0.0, 1.0);
        if f > 0.0 {
            p.rect_filled(
                egui::Rect::from_min_size(strip.min, egui::vec2(strip.width() * f, STRIP_H)),
                2.0,
                DM_OK,
            );
        }
        let hdr_y = o.y + TBL_HDR_Y + 4.0;
        for (x, align, text) in [
            (o.x + PAD_X, egui::Align2::LEFT_TOP, "#"),
            (o.x + PAD_X + COL_NUM_W, egui::Align2::LEFT_TOP, "Status"),
            (o.x + COL_DL_X + 90.0, egui::Align2::RIGHT_TOP, "Fragments"),
            (o.x + COL_TOT_X + 80.0, egui::Align2::RIGHT_TOP, "Total"),
        ] {
            p.stext(egui::pos2(x, hdr_y), align, text, reg(10.0), pl().dm_head);
        }
        p.line_segment(
            [
                egui::pos2(o.x + PAD_X, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
                egui::pos2(o.x + IN_R, o.y + TBL_HDR_Y + TBL_HDR_H - 0.5),
            ],
            egui::Stroke::new(1.0_f32, pl().dm_line),
        );
        let y = o.y + TBL_Y;
        let (status, col) = if i >= n {
            ("Finished", DM_OK)
        } else if downloading && i > 0 {
            ("Receiving fragments", DM_OK)
        } else if downloading {
            ("Connecting...", DM_YEL)
        } else {
            ("Incomplete", pl().dm_dim)
        };
        p.stext(egui::pos2(o.x + PAD_X, y + TBL_PAD), egui::Align2::LEFT_TOP, "1", reg(10.0), pl().dm_lbl);
        p.stext(egui::pos2(o.x + PAD_X + COL_NUM_W, y + TBL_PAD), egui::Align2::LEFT_TOP, status, reg(10.0), col);
        p.stext(
            egui::pos2(o.x + COL_DL_X + 90.0, y + TBL_PAD),
            egui::Align2::RIGHT_TOP,
            i.to_string(),
            reg(10.0),
            pl().dm_dim,
        );
        p.stext(
            egui::pos2(o.x + COL_TOT_X + 80.0, y + TBL_PAD),
            egui::Align2::RIGHT_TOP,
            n.to_string(),
            reg(10.0),
            pl().dm_dim,
        );
    }
}
