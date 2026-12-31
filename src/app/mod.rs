use crate::dm::*;
use crate::shaped::ShapeText;
use crate::engine::{download, EngineOpts, SharedState};
use crate::manual::ManState;
use crate::model::*;
use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

mod theme;
mod widgets;
mod state;
mod menus;
mod tools;
mod updates;
mod queue;
mod petal;
mod pelican;
mod tasks;
mod add_dialog;
mod hits;
mod marquee;
mod preview_pane;
pub(crate) mod phone;
pub(crate) mod phone_flow;
pub(crate) mod phone_more;
pub(crate) mod phone_update;
mod transfers;
mod login_dlg;
pub(crate) mod repair;
#[cfg(target_os = "android")]
mod to_card;
mod windows;
mod panels;
pub(crate) use theme::*;
pub(crate) use widgets::*;
pub(crate) use phone::phone_mode;

#[cfg(windows)]
type PlatformTray = tray_icon::TrayIcon;
#[cfg(target_os = "linux")]
type PlatformTray = crate::tray_menu::Tray;
#[cfg(not(any(windows, target_os = "linux")))]
type PlatformTray = ();

// ---------- Material Icons codepoints (font bundled under assets/fonts) ----------
pub(crate) const MI_SEARCH: &str = "\u{e8b6}";
pub(crate) const MI_PLAY: &str = "\u{e037}";
pub(crate) const MI_STOP: &str = "\u{e047}";
pub(crate) const MI_IMAGE: &str = "\u{e3f4}";
pub(crate) const MI_MUSIC: &str = "\u{e405}";
pub(crate) const MI_GRID: &str = "\u{e9b0}";
/// Nine dots in a 3×3 grid (sidebar "All"; the concept draws its dotted
/// "everything" tile this way, and it keeps All distinct from Apps).
pub(crate) const MI_APPS_DOTS: &str = "\u{e5c3}";
pub(crate) const MI_DOC: &str = "\u{e873}";
pub(crate) const MI_ARCHIVE: &str = "\u{e149}";
pub(crate) const MI_CLOUD_DL: &str = "\u{e2c0}";
pub(crate) const MI_PAUSE: &str = "\u{e034}";
pub(crate) const MI_COPY: &str = "\u{e14d}";
pub(crate) const MI_PUBLIC: &str = "\u{e80b}";
/// Torrents (Petal's "Add torrent"): peers in a network.
const MI_MAGNET: &str = "\u{e9f4}";
pub(crate) const MI_DELETE: &str = "\u{e872}";
// ---- icons added for the main-window redesign (main_window.html) ----
/// Plus (toolbar "Add URL").
pub(crate) const MI_ADD: &str = "\u{e145}";
/// Rounded rect with a play mark (sidebar "Videos", table Video rows).
pub(crate) const MI_SLIDESHOW: &str = "\u{e41b}";
/// Three shrinking rules (sidebar "Queued").
pub(crate) const MI_FILTER: &str = "\u{e152}";
/// Circle with an X (sidebar "Failed").
pub(crate) const MI_CANCEL: &str = "\u{e5c9}";
/// Circle with a clock (sidebar "Unfinished").
pub(crate) const MI_SCHEDULE: &str = "\u{e8b5}";
/// Circle with a tick (sidebar "Finished").
pub(crate) const MI_CHECK_CIRCLE: &str = "\u{e86c}";
/// Outlined circle with a play mark (toolbar "Resume").
pub(crate) const MI_PLAY_CIRCLE: &str = "\u{e039}";
/// Filled circle with pause bars (toolbar "Stop All").
pub(crate) const MI_PAUSE_CIRCLE: &str = "\u{e035}";
/// Outlined circle with pause bars (toolbar "Stop").
pub(crate) const MI_STOP_CIRCLE: &str = "\u{e1a2}";
/// Three equal rules (toolbar "Open Queue").
pub(crate) const MI_REORDER: &str = "\u{e8fe}";
/// Slider rules (toolbar "Settings").
pub(crate) const MI_TUNE: &str = "\u{e429}";
/// Page with a folded corner (table "Other"/unknown rows).
pub(crate) const MI_INSERT_FILE: &str = "\u{e24d}";
/// Collapsed / expanded affordances for the sidebar sections.
const MI_OPEN: &str = "\u{e89e}";
const MI_SPEED: &str = "\u{e9e4}";
pub(crate) const MI_ARROW_DOWN: &str = "\u{e5db}";
const MI_CHECK: &str = "\u{e5ca}";
/// Popup-menu label prefixes: a ticked choice, and an unticked one in the
/// same group (indented to line up with the ticked one).
const POPUP_CHECK: &str = "\u{1}";
const POPUP_INDENT: &str = "\u{2}";
/// A menu section's heading row ("Mode", "Layout").
const POPUP_HEAD: &str = "\u{3}";
const MI_FOLDER_OPEN: &str = "\u{e2c8}";
const MI_INFO: &str = "\u{e88e}";
const MI_REPLAY: &str = "\u{e042}";
const MI_TRANSFORM: &str = "\u{e428}";
const MI_UNARCHIVE: &str = "\u{e169}";
const MI_PLAYLIST_ADD: &str = "\u{e03b}";
const MI_LINK: &str = "\u{e157}";
const MI_DELETE_SWEEP: &str = "\u{e16c}";
/// playlist_play: the queue's Start.
const MI_QUEUE_PLAY: &str = "\u{e05f}";
const MI_VIEW_LIST: &str = "\u{e8ef}";
const MI_ALARM: &str = "\u{e855}";
const MI_REFRESH: &str = "\u{e5d5}";
/// build (a wrench): "Fix it".
const MI_BUILD: &str = "\u{e869}";
const MI_VERIFIED: &str = "\u{e8e8}";
const MI_DELETE_FOREVER: &str = "\u{e92b}";
pub(crate) const MI_CHEVRON_RIGHT: &str = "\u{e5cc}";
pub(crate) const MI_EXPAND_MORE: &str = "\u{e5cf}";
/// Arrow onto a tray (sidebar "Downloading").
pub(crate) const MI_GET_APP: &str = "\u{e884}";

struct ActiveTask {
    shared: Arc<SharedState>,
    handle: tokio::task::JoinHandle<()>,
    last_sample: Instant,
    last_bytes: u64,
    /// When this run started and the bytes already there (a resume), for
    /// Statistics' speed.
    began: Instant,
    began_bytes: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SortCol {
    Name,
    Size,
    Status,
    Speed,
    Eta,
    Date,
    /// The folder it is saved in.
    Folder,
    /// The finished run's average speed.
    AvgSpeed,
    /// How long the finished run took.
    Took,
}

/// Columns off in the list (`hidden_cols` in ui.json; the newer ones start
/// off, so the list looks as it did).
pub(crate) fn hidden_cols() -> Vec<SortCol> {
    crate::model::ui_pref_str("hidden_cols", "folder,avg_speed,took")
        .split(',')
        .filter_map(|k| SortCol::from_key(k.trim()))
        .filter(|c| *c != SortCol::Name)
        .collect()
}

impl SortCol {
    /// Every column, in their first order.
    pub(crate) const ALL: [SortCol; 9] = [
        SortCol::Name,
        SortCol::Size,
        SortCol::Status,
        SortCol::Speed,
        SortCol::Eta,
        SortCol::Date,
        SortCol::Folder,
        SortCol::AvgSpeed,
        SortCol::Took,
    ];
    fn key(&self) -> &'static str {
        match self {
            SortCol::Name => "name",
            SortCol::Size => "size",
            SortCol::Status => "status",
            SortCol::Speed => "speed",
            SortCol::Eta => "eta",
            SortCol::Date => "date",
            SortCol::Folder => "folder",
            SortCol::AvgSpeed => "avg_speed",
            SortCol::Took => "took",
        }
    }
    fn from_key(s: &str) -> Option<SortCol> {
        match s {
            "name" => Some(SortCol::Name),
            "size" => Some(SortCol::Size),
            "status" => Some(SortCol::Status),
            "speed" => Some(SortCol::Speed),
            "eta" => Some(SortCol::Eta),
            "date" => Some(SortCol::Date),
            "folder" => Some(SortCol::Folder),
            "avg_speed" => Some(SortCol::AvgSpeed),
            "took" => Some(SortCol::Took),
            _ => None,
        }
    }
    /// The header icon of every column (Name's sits at the left).
    fn icon(&self) -> Option<&'static str> {
        match self {
            SortCol::Size => Some("\u{e623}"),   // sd_storage
            SortCol::Status => Some("\u{e917}"), // donut_large
            SortCol::Speed => Some("\u{e9e4}"),  // speed
            SortCol::Eta => Some("\u{e8b5}"),    // schedule
            SortCol::Date => Some("\u{e935}"),   // calendar_today
            SortCol::Name => Some("\u{e24d}"),   // insert_drive_file
            SortCol::Folder => Some("\u{e2c7}"), // folder
            SortCol::AvgSpeed => Some("\u{e9e4}"), // speed
            SortCol::Took => Some("\u{e425}"),   // timer
        }
    }
    fn title(&self) -> &'static str {
        crate::i18n::t(self.english_title())
    }

    fn english_title(&self) -> &'static str {
        // Classic names the columns the classic way.
        if crate::skins::active() == "classic" {
            return match self {
                SortCol::Name => "File Name",
                SortCol::Size => "Size",
                SortCol::Status => "Status",
                SortCol::Speed => "Transfer rate",
                SortCol::Eta => "Time left",
                SortCol::Date => "Last Try Date",
                SortCol::Folder => "Save To",
                SortCol::AvgSpeed => "Average speed",
                SortCol::Took => "Time taken",
            };
        }
        match self {
            SortCol::Name => "Name",
            SortCol::Size => "Size",
            SortCol::Status => "Status",
            SortCol::Speed => "Speed",
            SortCol::Eta => "Time Left",
            SortCol::Date => "Date",
            SortCol::Folder => "Save To",
            SortCol::AvgSpeed => "Avg Speed",
            SortCol::Took => "Took",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ToolId {
    AddUrl,
    StartQueue,
    StopQueue,
    StopAll,
    Queues,
    Settings,
    Grabber,
    /// Toolbar "Resume": resume the checked rows (all paused when none).
    ResumeSel,
    /// Toolbar "Stop": pause the checked rows (all active when none).
    StopSel,
    /// Toolbar "Delete": remove the checked rows (dimmed while none is checked).
    Delete,
    /// Petal: show downloads as cards / as the table.
    ViewCards,
    ViewTable,
    /// Petal: import a list of links (File → Import).
    Batch,
    /// Petal: take every finished download off the list.
    ClearDone,
    /// Add a torrent (a magnet link on the clipboard, or .torrent files).
    AddTorrent,
}

/// Manual hit-test targets. Layout records (kind, rect) every frame;
/// `process_hits` matches pointer state against them in reverse
/// (topmost first) with click consumption. Never touches egui hit-test.
#[derive(Clone)]
pub(crate) enum HitKind {
    Tool(ToolId),
    MenuBtn(u8), // 0 File, 1 Tasks, 2 Tools, 3 View, 4 Help, 5 Pelican's Menu
    /// Pelican layout controls (`app/pelican.rs`, `pelican_act`).
    Pel(u16),
    MenuItem(u8), // action code (1..14, 20..22, 30..34)
    SideRow(String),
    /// Sidebar section header fold/unfold: 0 = Categories, 1 = Status.
    SideToggle(u8),
    RowCheck(u64),
    Row(u64),
    HdrCol(SortCol),
    HdrCheck,
    /// The divider between a column and its right neighbour.
    ResizeCol(SortCol),
    CtxItem(RowAct, u64),
    /// A right-click menu row that opens a submenu (0 = Convert, 1 = Move
    /// to queue): hovering shows it, a click keeps the menu open.
    CtxSub(u8),
    Btn(ButtonId),
    Check(CheckId),
    Slider(SliderId, f64, f64, bool), // id, min, max, log
    Field(&'static str),
    ComboAnchor,
    /// Queue v2 reorder: (item id, -1 up / +1 down).
    QMove(u64, i32),
}

/// Active manual divider drag: table column resize (window edges are the
/// OS's job now that the app uses native decorations).
#[derive(Clone, Copy)]
enum ResizeCap {
    /// Dragging the divider on the right edge of `col`.
    Col { col: SortCol, start_x: f32, start_w: f32 },
}

/// One line of the right-click menu.
pub(crate) enum CtxEntry {
    Item { label: String, icon: &'static str, hint: &'static str, act: RowAct, danger: bool },
    /// Not possible now (the file is gone): grey, and a click does nothing.
    Off { label: String, icon: &'static str },
    Sep,
    /// Opens `items` (label, short tag, action) to the side.
    Sub { label: String, icon: &'static str, key: u8, items: Vec<(String, &'static str, RowAct)> },
}

/// A menu row: icon, label, and a shortcut hint or a submenu chevron.
fn ctx_row(p: &egui::Painter, r: egui::Rect, icon: &str, label: &str, hint: &str, col: egui::Color32, chevron: bool) {
    p.stext(egui::pos2(r.min.x + 17.0, r.center().y), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(15.0), col);
    let right = if chevron {
        p.stext(egui::pos2(r.max.x - 12.0, r.center().y), egui::Align2::CENTER_CENTER, MI_CHEVRON_RIGHT, crate::fonts::icon(15.0), pl().dim);
        r.max.x - 24.0
    } else if !hint.is_empty() {
        let g = p.layout_no_wrap(hint.to_string(), egui::FontId::proportional(10.5), pl().dim);
        let w = g.size().x;
        p.galley(egui::pos2(r.max.x - 10.0 - w, r.center().y - g.size().y / 2.0), g, pl().dim);
        r.max.x - 18.0 - w
    } else {
        r.max.x - 8.0
    };
    let tx = r.min.x + 32.0;
    let shown = truncate_to_width(p, label, egui::FontId::proportional(12.0), col, (right - tx).max(20.0));
    crate::shaped::draw(p, egui::pos2(tx, r.center().y), egui::Align2::LEFT_CENTER, &shown, egui::FontId::proportional(12.0), col);
}

/// What the one-click update reports while it runs.
enum SelfUpdMsg {
    Status(String),
    Installed(usize),
    Failed(String),
}

#[derive(Clone, Copy)]
pub(crate) enum RowAct {
    Resume,
    Redownload,
    Pause,
    Remove,
    RemoveFile,
    OpenFolder,
    OpenFile,
    CopyUrl,
    RefreshAddress,
    /// Repair a failed download (`repair.rs`).
    FixIt,
    /// Move to a queue: 0 = Main, n = the n-th named queue.
    MoveToQueue(u8),
    /// The selected ones in a queue that takes one at a time.
    OneByOne,
    /// List a ZIP's files and fetch only the picked ones.
    ZipPick,
    /// Unpack a finished ZIP, RAR or 7z.
    Extract,
    /// The download's own progress window (segments, speed, log).
    ShowProgress,
    /// Convert a finished file with ffmpeg: 0 = MP3, 1 = MP4, 2 = smaller MP4.
    Convert(u8),
    Details,
    VerifyChecksum,
    /// A torrent's "Choose files" window.
    TorrentFiles,
    TorrentMissing,
    /// Save the torrent's .torrent file somewhere.
    SaveTorrent,
    /// Send it to a paired computer (its place in `sendto::computers()`).
    SendTo(u8),
    /// Play it from its start while it downloads (src/preview.rs).
    Preview,
    /// A finished file that was moved: point the row at its new place.
    LocateFile,
}

struct ZipPick {
    /// The ZIP's own row (its referer, cookie and sign-in go to the new rows).
    row_id: u64,
    name: String,
    url: String,
    out_dir: std::path::PathBuf,
    opts: EngineOpts,
    entries: Vec<(downloadcraft_engine::zip::ZipEntry, bool)>,
    status: String,
    busy: bool,
}

enum ZipMsg {
    Listed(Result<Vec<downloadcraft_engine::zip::ZipEntry>, String>),
    Status(String),
    Done(String),
}

/// A download the Add dialog runs in the background while it is open, in a
/// private temporary folder; Download continues it as the real file.
struct AddPreStart {
    url: String,
    shared: Arc<SharedState>,
    handle: tokio::task::JoinHandle<anyhow::Result<()>>,
    dest: std::path::PathBuf,
}

pub struct CraftApp {
    rt: Arc<tokio::runtime::Runtime>,
    downloads: Vec<DownloadItem>,
    tasks: HashMap<u64, ActiveTask>,
    next_id: u64,
    log: Vec<String>,
    filter: String,
    search: String,
    sort_col: SortCol,
    sort_asc: bool,
    show_add: bool,
    show_queues: bool,
    show_about: bool,
    add_url: String,
    /// The name the dialog filled in by itself (from the link or the
    /// server). While the name field still holds it, a new link renames it;
    /// once the user types their own, it stays.
    add_file_auto: String,
    /// The download the Add dialog started while it is open (IDM's way).
    add_pre: Option<AddPreStart>,
    add_dir: String,
    /// The folder downloads go to by themselves (what `add_dir` starts as).
    dir_at_open: String,
    add_file: String,
    add_conns: usize,
    connections_default: usize,
    speed_limit_kbps: u64,
    scheduler_enabled: bool,
    scheduler_time: String,
    scheduler_started: bool,
    /// Wake the computer from sleep a minute before the scheduled start.
    scheduler_wake: bool,
    /// The day (YYYY-MM-DD) the scheduler last started the queue.
    scheduler_day: String,
    /// The wake timer is set for this moment (unix seconds).
    sched_armed_for: Option<i64>,
    /// The computer is asked to stay awake (downloads are running).
    awake_on: bool,
    clipboard_rx: std::sync::mpsc::Receiver<String>,
    /// A download link found on the clipboard that is not in the list yet.
    /// It is not shown as a banner (that pushed the list down); instead the
    /// toolbar's Add URL button lights up and clicking it pastes this.
    clipboard_url: Option<String>,
    browser_msg: String,
    pending_browser_install: Option<String>,
    /// mtime of ui.json at our last load/save — a newer stamp means the
    /// standalone Settings window wrote, so we reload (no restart needed).
    last_ui_mtime: std::cell::Cell<Option<std::time::SystemTime>>,
    last_inbox_check: Instant,
    last_prog_write: Instant,
    /// progress.json is gone (no download runs): idle frames touch no file.
    progress_file_cleared: bool,
    /// queue.json's time and size at the last merge: an unchanged file is
    /// not read again every 2 seconds (only every 30 s).
    queue_disk_seen: Option<(std::time::SystemTime, u64, Instant)>,
    /// Every queue id ever seen this session (seeded from disk at load).
    /// Lets `save_queue` tell foreign additions (merge) apart from our own
    /// deletions (drop) when another process changed the file meanwhile.
    known_ids: std::collections::HashSet<u64>,
    col_order: Vec<SortCol>,
    /// Columns turned off in the header's right-click menu.
    col_hidden: Vec<SortCol>,
    col_w: std::collections::HashMap<SortCol, f32>,
    /// Column widths as drawn last frame (a drag starts from these) and the
    /// list's sideways scroll, which the header follows.
    col_shown: Vec<(SortCol, f32)>,
    list_hoff: f32,
    // ---- power features ----
    max_concurrent: usize,
    /// The last queue state written for the Queues window.
    queue_state_last: String,
    /// Named queues besides Main, and the one shown in the Queues window.
    queues: Vec<crate::model::QueueDef>,
    queue_sel: usize,
    queue_new_name: String,
    /// Answers of queue-sync size checks: (row id, size on the server).
    sync_rx: Option<std::sync::mpsc::Receiver<(u64, Option<u64>)>>,
    sync_tx: Option<std::sync::mpsc::Sender<(u64, Option<u64>)>>,
    /// A playlist being listed by yt-dlp: (playlist URL, answer).
    playlist_rx: Option<(String, std::sync::mpsc::Receiver<Result<(String, Vec<(String, String)>), String>>)>,
    /// The "ZIP: pick files" window and its worker's messages.
    zip_pick: Option<ZipPick>,
    /// Which submenu of the right-click menu is open (see HitKind::CtxSub).
    ctx_sub: Option<u8>,
    zip_rx: Option<std::sync::mpsc::Receiver<ZipMsg>>,
    /// ffmpeg conversions report here (one line each when they end).
    conv_tx: std::sync::mpsc::Sender<String>,
    conv_rx: std::sync::mpsc::Receiver<String>,
    /// Finished archives whose test failed: (file, reason). Their rows turn
    /// Failed (see `extract_archive`).
    bad_archive_tx: std::sync::mpsc::Sender<(std::path::PathBuf, String)>,
    bad_archive_rx: std::sync::mpsc::Receiver<(std::path::PathBuf, String)>,
    /// "Today / this month" line for the sidebar footer, refreshed now and then.
    stats_line: String,
    stats_at: Instant,
    /// Download quota (IDM "download limits"): at most `quota_mb` per
    /// `quota_hours`; rows paused by it, to resume when the window frees.
    quota_mb: u64,
    quota_hours: u64,
    quota_log: std::collections::VecDeque<(Instant, u64)>,
    quota_last: u64,
    quota_paused: Vec<u64>,
    /// The "close to the limit" warning was shown for this window.
    quota_warned: bool,
    /// Cap on simultaneous connections per host across every download
    /// (0 = no extra cap). Loaded from ui.json so Settings can change it.
    per_host_conns: usize,
    /// Pop the standalone "Download complete" dialog when a download finishes.
    /// Its own "Don't show this dialog again" checkbox clears this.
    show_complete: bool,
    /// Auto-open the IDM-style progress window when a download starts.
    progress_windows: bool,
    /// Sounds for finished / failed downloads (Settings -> Storage).
    sounds: bool,
    queue_running: bool,
    had_active: bool,
    timeout_secs: u64,
    max_retries: u32,
    user_agent: String,
    proxy_url: String,
    antivirus_cmd: String,
    finish_action: String,
    /// Extract finished archives (Settings → On completion).
    extract_auto: bool,
    /// Which kinds, as "zip rar 7z".
    extract_types: String,
    /// Into a new folder named after the archive (else next to it).
    extract_into_folder: bool,
    /// Delete the archive once everything in it is out.
    extract_delete: bool,
    category_folders: bool,
    close_to_tray: bool,
    /// The window kept the OS caption (`platform::system_title_bar`, read
    /// once at launch): the OS owns drag, resize and the window buttons.
    os_caption: bool,
    /// Interface size (Settings → Appearance), as an egui zoom factor.
    ui_scale: f32,
    /// No interface size saved yet: a big screen at Windows' 100 % (a 4K
    /// monitor) picks a larger one once the monitor is known.
    ui_scale_auto: bool,
    /// Start with Windows (on by default); the Run entry follows this copy.
    start_with_windows: bool,
    /// Launched at sign-in: go to the tray as soon as the window exists.
    start_hidden: bool,
    startup_frames: u8,
    /// Startup integrations are reconciled after the native window is
    /// created, so filesystem work cannot delay the desktop dock/taskbar icon.
    startup_maintenance_rx: std::sync::mpsc::Receiver<Vec<String>>,
    theme: String,
    theme_applied: String,
    /// Finished downloads whose file is no longer where it was saved
    /// (moved or deleted): shown as "Missing". Looked at every 5 s, off
    /// the window's thread.
    missing: std::collections::HashSet<u64>,
    missing_rx: Option<std::sync::mpsc::Receiver<std::collections::HashSet<u64>>>,
    missing_at: std::time::Instant,
    /// The theme the Theme menu is pointing at, shown live until the
    /// pointer leaves it.
    theme_preview: Option<String>,
    /// The row a Shift+click range starts from (the last plain or Ctrl click).
    sel_anchor: Option<u64>,
    /// The row the arrow keys are on.
    sel_anchor_cursor: Option<u64>,
    /// The remote control's server while it is switched on (Settings).
    remote: Option<crate::remote::Handle>,
    /// Settings → Network's status-bar line ("Via VPN (10.8.0.2)"),
    /// refreshed with the remote check every two seconds.
    net_line: String,
    remote_checked: Option<Instant>,
    /// Petal shows the table instead of cards (its view switch).
    petal_table: bool,
    /// Pelican: the side list shows icons only.
    pel_narrow: bool,
    /// Pelican: the address typed in the box under the list.
    pel_entry: String,
    /// The main window is moved into the middle of the work area once, on the
    /// first frame where egui knows the screen geometry.
    placement_done: bool,
    /// Last press on the title bar (when, where): a second one inside 420 ms
    /// and 24 px is the OS's missing "double-click the caption" gesture.
    tb_press: Option<(std::time::Instant, egui::Pos2)>,
    tray: Option<PlatformTray>,
    /// What the tray menu lists now (running downloads and percentages,
    /// the autostart tick): it is rebuilt only when this changes.
    tray_sig: String,
    tray_checked: Option<Instant>,
    details_id: Option<u64>,
    /// The "Refresh download address" window, for one row.
    refresh_dlg: Option<RefreshDlg>,
    /// Repairs running in the background: (row, automatic, answer).
    fix_jobs: Vec<(u64, bool, std::sync::mpsc::Receiver<repair::FixDone>)>,
    /// The repairs a row had, so the next "Fix it" does something else.
    fix_tried: std::collections::HashMap<u64, Vec<repair::Fix>>,
    /// A row whose new folder is being picked (just pressed).
    fix_folder: Option<(u64, bool)>,
    /// `start` opens no progress window (an automatic try).
    quiet_start: bool,
    login_dlg: Option<login_dlg::LoginDlg>,
    probing: bool,
    probe_size: Option<u64>,
    probe_name: Option<String>,
    probe_done_for: String,
    /// A link waiting to be checked, and since when it has stayed the same
    /// (checked after a short pause, not at every keystroke).
    probe_wait: Option<(String, Instant)>,
    probe_rx: Option<std::sync::mpsc::Receiver<(Option<u64>, Option<String>, Vec<u64>, bool)>>,
    /// A YouTube link's picture sizes (2160, 1080…): the quality list offers
    /// only these. Empty = not known (every quality is offered).
    add_yt_sides: Vec<u64>,
    /// The picture of the post pasted in Add: (its link, the picture's).
    probe_thumb: std::sync::Arc<std::sync::Mutex<(String, String)>>,
    /// The link they belong to.
    add_sides_of: String,
    /// A file host's folder being listed (its outcome, for the log).
    host_folder_rx: Option<std::sync::mpsc::Receiver<String>>,
    /// YouTube subscriptions: when they were last looked at, and the look
    /// in progress (its notes).
    subs_checked_at: Option<Instant>,
    subs_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    add_adv: bool,
    /// The Add dialog's quality list (YouTube links) is open.
    /// The Add window's Quality and Audio lists are open, and where.
    add_choice_open: [bool; 2],
    add_choice_at: Option<egui::Rect>,
    /// Selecting rows with a drag of the mouse (`marquee.rs`).
    marquee: Option<marquee::Marquee>,
    /// Where the list's rows are this frame, and the cells with their names.
    list_view: Option<egui::Rect>,
    name_cells: Vec<(u64, egui::Rect)>,
    add_checksum: String,
    /// Add download → advanced: only this part of a video ("2:10", "5:40").
    add_part_from: String,
    add_part_to: String,
    add_overwrite: bool,
    verify_jobs: Vec<(u64, std::sync::mpsc::Receiver<anyhow::Result<String>>)>,
    // ---- P3: site grabber ----
    show_grabber: bool,
    grab_url: String,
    grab_preset: usize,
    grab_exts: String,
    grab_depth: bool,
    /// How many links deep the grabber follows (1-5) and whether it stays
    /// in the start page's folder.
    grab_levels: usize,
    grab_stay: bool,
    /// Saved grabber setups and the name typed for the current one.
    grab_projects: Vec<crate::model::GrabProject>,
    grab_project_name: String,
    grab_busy: bool,
    grab_results: Vec<crate::grabber::GrabLink>,
    /// Which results are ticked (same order as `grab_results`).
    grab_sel: Vec<bool>,
    /// The grabber's extra options (other types, linked pages, projects).
    grab_more: bool,
    grab_notice: String,
    grab_rx: Option<std::sync::mpsc::Receiver<Result<Vec<crate::grabber::GrabLink>, String>>>,
    // ---- P3: folder rules + rename templates ----
    folder_rules: Vec<crate::model::FolderRule>,
    rename_template: String,
    // ---- P3: speed windows + update checker ----
    speed_windows: Vec<crate::model::SpeedWindow>,
    speed_windows_on: bool,
    speed_limit_live: std::sync::Arc<std::sync::atomic::AtomicU64>,
    update_check_on: bool,
    /// Column titles without their icons (Settings → Appearance).
    hide_col_icons: bool,
    /// This press already started a drag out of the list.
    drag_out_done: bool,
    /// A drag out of the window just ended: tell egui the button is up.
    lost_release: bool,
    /// Our own drop handler is on the window (`linkdrop::accept_on`).
    #[cfg_attr(not(windows), allow(dead_code))]
    drop_ready: bool,
    update_status: String,
    update_busy: bool,
    update_rx: Option<std::sync::mpsc::Receiver<(String, Option<crate::selfupdate::Asset>, bool)>>,
    /// Portable-update asset URL from the last check (P5), if any.
    update_asset: Option<crate::selfupdate::Asset>,
    /// One-click update in progress: its messages, and "installed, restart
    /// when the downloads are done".
    selfupd_rx: Option<std::sync::mpsc::Receiver<SelfUpdMsg>>,
    update_restart_ready: bool,
    /// The running self-update was started by the app itself (a newer
    /// release found at start-up), not by "Update now".
    update_auto: bool,
    /// First-run helper fetch (yt-dlp, ffmpeg, Deno): its log lines.
    helpers_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    helpers_started: bool,
    /// The last update state written for the About window.
    update_state_sent: String,
    /// A newer release exists: only then does the title bar show its update
    /// chip. (An asset URL can be missing while an update still exists.)
    update_found: bool,
    /// The answer coming is for "go back to this version".
    update_back: bool,
    update_auto_done: bool,
    /// When GitHub was last asked: the app often runs for days from the tray,
    /// and a check only at launch never saw a release made meanwhile.
    update_checked_at: Option<Instant>,
    // ---- P5: per-download speed history (EWMA input + Details graph) ----
    // Last ≤60 half-second samples per download id, pruned with tasks.
    speed_hist: std::collections::HashMap<u64, std::collections::VecDeque<f64>>,
    /// Stage label per active task (yt-dlp's "Getting info"/"Merging"): what a
    /// transfer is doing while it is not moving bytes yet. Pruned with tasks.
    phases: std::collections::HashMap<u64, String>,
    // TEMPORARY input diagnostics (removed after the hover investigation):
    // ring buffer of recent pointer/selection/action states, flushed to
    // input.log so pointer delivery can be verified without watching.
    diag_lines: Vec<String>,
    diag_last: Instant,
    diag_acts: u64,
    diag_std_hover: u64,
    diag_std_click: u64,
    diag_hits_n: usize,
    // ---- manual pointer routing (bypasses egui hit-testing) ----
    man: ManState,
    /// The phone layout's own state (Android; `phone.rs`).
    phone: phone::Phone,
    /// Pointer routing of the Add download window (its own input).
    add_man: ManState,
    hits: Vec<(HitKind, egui::Rect)>,
    man_hover_dbg: String,
    ctx_menu: Option<(u64, egui::Pos2)>,
    /// The column titles' right-click menu (show / hide their icons).
    hdr_menu: Option<egui::Pos2>,
    /// Queues panel: the row being dragged to a new place (its id, and
    /// where the press started).
    qdrag: Option<(u64, egui::Pos2)>,
    drop_menu: Option<u8>,
    /// Where the open dropdown was placed: it stays there while it is open,
    /// even when the Theme menu's preview swaps in a layout whose menu
    /// button sits elsewhere (or has none).
    drop_anchor: Option<(u8, egui::Pos2)>,
    finish_open: bool,
    resize_cap: Option<ResizeCap>,
    /// The press that is down (or just released) began on a column divider:
    /// its release must not also count as a click that sorts the column.
    col_drag_used: bool,
    slider_cap: Option<SliderCap>,
    // Add-dialog advanced fields (kept on self so manual buttons in
    // process_hits can commit without dialog locals).
    add_referer: String,
    add_cookie: String,
    /// Captured request headers of the browser capture being added (not
    /// editable; consumed by the next commit).
    add_headers: std::collections::BTreeMap<String, String>,
    /// The browser's side of the capture being confirmed (see BrowserContext).
    add_browser: Option<crate::model::BrowserContext>,
    /// The page of the capture in the Add dialog.
    add_page: String,
    /// The page's picture for the item being added (phone browser).
    add_thumb: String,
    /// Mirrors typed into the Add box ("url | mirror | mirror").
    add_mirrors: Vec<String>,
    /// Details dialog "Start at" text while it is being typed, per row id:
    /// only a complete HH:MM is saved to the row, so reloading the field
    /// from the row every frame threw away each keystroke of "02:30".
    det_start_draft: (u64, String),
    add_user: String,
    /// This download's own proxy (the Add dialog's advanced part).
    add_proxy: String,
    /// "This video, or the whole playlist?" is open; `true` = Download was
    /// pressed, `false` = Add.
    list_ask: Option<bool>,
    add_pass: String,
    /// Preferred quality from the extension menu (used by the size probe so
    /// the Add dialog can show the chosen stream's size, and honored by the
    /// engine at download time).
    add_quality: String,
    /// The sound language picked for a video that has several ("" = its
    /// original); used only while the link's list holds it (`add_sound`).
    add_lang: String,
    captured_media: HashMap<String, (u64, bool)>,
    // Details-dialog checksum staging (validated live; see Details tab).
    det_sum: String,
    /// Details of a finished file: the extra fields (note, referer,
    /// checksum, login) shown.
    det_more: bool,
    det_for: Option<u64>,
    // Autofocus request for the Add dialog URL field.
    add_focus_req: bool,
    // Recent-folders menu (the path field's caret): open flag + caret rect, so
    // the outside-click test and the render agree.
    add_recent_open: bool,
    add_caret: Option<egui::Rect>,
    /// Sidebar sections (`main_window.html`): Categories and Status fold away.
    cats_open: bool,
    status_open: bool,
    /// Classic's Categories tree: All Downloads, Unfinished, Finished open?
    classic_open: [bool; 3],
    /// Petal's sidebar folded to its icons (more room for the cards).
    petal_side_mini: bool,
}

impl CraftApp {
    pub fn new(rt: Arc<tokio::runtime::Runtime>) -> Self {
        crate::selfupdate::warm_portable_dir();
        let _ = app_opened_at(); // pin "opened" to start-up
        let dl_dir = dirs::download_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        // Not on Android: every read there shows Android's "pasted from
        // your clipboard" notice; the phone's add sheet reads it once.
        #[cfg(not(target_os = "android"))]
        crate::threads::go(move || clipboard_watch(tx));
        #[cfg(target_os = "android")]
        drop(tx);
        let (conv_tx_init, conv_rx_init) = std::sync::mpsc::channel();
        let (bad_archive_tx, bad_archive_rx) = std::sync::mpsc::channel();
        let (maintenance_tx, startup_maintenance_rx) = std::sync::mpsc::channel();
        let mut app = Self {
            rt,
            downloads: Vec::new(),
            tasks: HashMap::new(),
            next_id: 1,
            log: vec!["Download Craft ready.".to_string()],
            filter: "All".to_string(),
            search: String::new(),
            sort_col: SortCol::Date,
            sort_asc: false,
            show_add: false,
            show_queues: false,
            show_about: false,
            add_url: String::new(),
            add_file_auto: String::new(),
            add_pre: None,
            dir_at_open: dl_dir.clone(),
            add_dir: dl_dir,
            add_file: String::new(),
            add_conns: 8,
            // 12 parallel ranges per file out of the box: the modern
            // equivalent of IDM's 8 against today's fatter pipes, while the
            // fragile-CDN detector still collapses those hosts to one stream.
            connections_default: 16,
            speed_limit_kbps: 0,
            // Kept across starts, so a schedule for tonight survives a restart.
            scheduler_enabled: crate::model::ui_pref_bool("scheduler_enabled", false),
            scheduler_time: crate::model::ui_pref_str("scheduler_time", "02:00"),
            scheduler_started: false,
            scheduler_wake: crate::model::ui_pref_bool("scheduler_wake", false),
            scheduler_day: String::new(),
            sched_armed_for: None,
            awake_on: false,
            clipboard_rx: rx,
            clipboard_url: None,
            browser_msg: String::new(),
            pending_browser_install: None,
            last_ui_mtime: std::cell::Cell::new(None),
            last_inbox_check: Instant::now(),
            last_prog_write: Instant::now(),
            progress_file_cleared: false,
            queue_disk_seen: None,
            known_ids: std::collections::HashSet::new(),
            col_order: SortCol::ALL.to_vec(),
            col_hidden: hidden_cols(),
            col_w: Default::default(),
            col_shown: Vec::new(),
            list_hoff: 0.0,
            max_concurrent: 3,
            queue_state_last: String::new(),
        per_host_conns: 0,
            show_complete: true,
            // Starting a download opens its IDM-style progress window by
            // default. Users can turn this off in Settings.
            progress_windows: true,
            sounds: false,
            stats_line: String::new(),
            queues: Vec::new(),
            queue_sel: 0,
            queue_new_name: String::new(),
            sync_rx: None,
            sync_tx: None,
            playlist_rx: None,
            zip_pick: None,
            ctx_sub: None,
            zip_rx: None,
            conv_tx: conv_tx_init,
            conv_rx: conv_rx_init,
            bad_archive_tx,
            bad_archive_rx,
            stats_at: Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or_else(Instant::now),
            quota_mb: 0,
            quota_hours: 1,
            quota_log: Default::default(),
            quota_last: 0,
            quota_paused: Vec::new(),
            quota_warned: false,
            queue_running: false,
            had_active: false,
            timeout_secs: 60,
            max_retries: 5,
            user_agent: crate::platform::default_user_agent().to_string(),
            proxy_url: String::new(),
            antivirus_cmd: String::new(),
            finish_action: "nothing".to_string(),
            extract_auto: false,
            extract_types: "zip rar 7z tar".to_string(),
            extract_into_folder: true,
            extract_delete: false,
            category_folders: true,
            // Closing the window tucks the app into the tray (IDM-style); the
            // tray's Exit is how you quit. The Tasks menu switches it off.
            close_to_tray: cfg!(any(windows, target_os = "linux")),
            os_caption: crate::platform::system_title_bar(),
            ui_scale: 1.0,
            ui_scale_auto: true,
            start_with_windows: cfg!(windows),
            start_hidden: crate::autostart::is_startup_launch(&std::env::args().collect::<Vec<_>>()),
            startup_frames: 0,
            startup_maintenance_rx,
            theme: "dark".to_string(),
            theme_applied: String::new(),
            missing: std::collections::HashSet::new(),
            missing_rx: None,
            missing_at: std::time::Instant::now() - std::time::Duration::from_secs(60),
            theme_preview: None,
            sel_anchor: None,
            sel_anchor_cursor: None,
            remote: None,
            net_line: String::new(),
            remote_checked: None,
            petal_table: crate::model::ui_pref_bool("petal_table", false),
            pel_narrow: crate::model::ui_pref_bool("pelican_narrow", false),
            pel_entry: String::new(),
            placement_done: false,
            tb_press: None,
            tray: None,
            tray_sig: String::new(),
            tray_checked: None,
            details_id: None,
            refresh_dlg: None,
            fix_jobs: Vec::new(),
            fix_tried: Default::default(),
            fix_folder: None,
            quiet_start: false,
            login_dlg: None,
            probing: false,
            probe_size: None,
            probe_name: None,
            probe_done_for: String::new(),
            probe_wait: None,
            probe_rx: None,
            add_yt_sides: Vec::new(),
            probe_thumb: Default::default(),
            add_sides_of: String::new(),
            host_folder_rx: None,
            // The first look a minute after start (not while it opens).
            subs_checked_at: Some(Instant::now() - crate::subs::EVERY + std::time::Duration::from_secs(60)),
            subs_rx: None,
            add_adv: false,
            add_choice_open: [false; 2],
            add_choice_at: None,
            marquee: None,
            list_view: None,
            name_cells: Vec::new(),
            add_checksum: String::new(),
            add_part_from: String::new(),
            add_part_to: String::new(),
            add_overwrite: false,
            verify_jobs: Vec::new(),
            show_grabber: false,
            grab_url: String::new(),
            grab_preset: 0,
            grab_exts: String::new(),
            grab_depth: false,
            grab_levels: 1,
            grab_stay: true,
            grab_projects: crate::model::grab_projects(),
            grab_project_name: String::new(),
            grab_busy: false,
            grab_results: Vec::new(),
            grab_sel: Vec::new(),
            grab_more: false,
            grab_notice: String::new(),
            grab_rx: None,
            folder_rules: crate::model::default_folder_rules(),
            rename_template: "{name}".to_string(),
            speed_windows: vec![crate::model::SpeedWindow {
                start: "02:00".to_string(),
                end: "06:00".to_string(),
                limit_kbps: 0,
            }],
            speed_windows_on: false,
            speed_limit_live: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX)),
            update_check_on: true,
            hide_col_icons: false,
            hdr_menu: None,
            qdrag: None,
            drag_out_done: false,
            lost_release: false,
            drop_ready: false,
            update_status: String::new(),
            update_busy: false,
            update_rx: None,
            update_asset: None,
            selfupd_rx: None,
            update_restart_ready: false,
            update_auto: false,
            helpers_rx: None,
            helpers_started: false,
            update_state_sent: String::new(),
            update_found: false,
            update_back: false,
            update_auto_done: false,
            update_checked_at: None,
            speed_hist: std::collections::HashMap::new(),
            phases: std::collections::HashMap::new(),
            diag_lines: Vec::new(),
            diag_last: Instant::now(),
            diag_acts: 0,
            diag_std_hover: 0,
            diag_std_click: 0,
            diag_hits_n: 0,
            man: ManState::default(),
            phone: Default::default(),
            add_man: ManState::default(),
            hits: Vec::new(),
            man_hover_dbg: "-".to_string(),
            ctx_menu: None,
            drop_menu: None,
            drop_anchor: None,
            finish_open: false,
            resize_cap: None,
            col_drag_used: false,
            slider_cap: None,
            add_referer: String::new(),
            add_cookie: String::new(),
            add_headers: std::collections::BTreeMap::new(),
            add_browser: None,
            add_page: String::new(),
            add_thumb: String::new(),
            add_mirrors: Vec::new(),
            det_start_draft: (u64::MAX, String::new()),
            add_user: String::new(),
            add_proxy: String::new(),
            list_ask: None,
            add_pass: String::new(),
            add_quality: String::new(),
            add_lang: String::new(),
            captured_media: HashMap::new(),
            det_sum: String::new(),
            det_more: false,
            det_for: None,
            add_focus_req: false,
            add_recent_open: false,
            add_caret: None,
            cats_open: true,
            status_open: true,
            classic_open: [true, false, false],
            petal_side_mini: crate::model::ui_pref_bool("petal_side_mini", false),
        };
        app.load_queue();
        crate::platform::go_on_with_downloads();
        app.load_ui_state();
        app.last_ui_mtime.set(
            Self::ui_state_path()
                .and_then(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok()),
        );
        // These startup integrations can touch several browser config
        // directories and invoke OS tools. Keep them off the window-creation
        // path so the desktop can show the app immediately.
        let start_with_windows = app.start_with_windows;
        crate::threads::go(move || {
            crate::model::sweep_stale_locks();
            let mut notes = Vec::new();
            // A copy run on a data folder of its own (a test profile, server
            // mode) leaves the browsers talking to the everyday app.
            let own_data = std::env::var_os("DOWNLOAD_CRAFT_DATA").is_some_and(|v| !v.is_empty());
            for b in crate::platform::HOST_BROWSERS.iter().filter(|_| !own_data) {
                match ensure_native_host(b) {
                    Ok(true) => notes.push(format!("Browser host ready for {b}.")),
                    Err(e) => notes.push(format!("Browser host ({b}) unavailable: {e}")),
                    Ok(false) => {}
                }
            }
            // Keep the extension copy current after the window is visible.
            notes.extend(crate::extsync::sync());
            if !own_data {
                crate::autostart::sync(start_with_windows);
                crate::autostart::register_magnet();
            }
            crate::selfupdate::cleanup();
            let _ = maintenance_tx.send(notes);
        });
        app.poll_inbox();
        app.merge_queue_from_disk();
        app.check_wake();
        crate::model::touch_heartbeat();
        app
    }

}

/// Start a console program without a console window. This app is a
/// windows-subsystem binary, so every console child it starts (reg, shutdown,
/// cmd …) would otherwise flash a black window — six of them on every launch,
/// one per browser probed by `ensure_native_host`.
#[cfg(windows)]
pub(crate) fn quiet(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
pub(crate) fn quiet(_cmd: &mut std::process::Command) {}

/// Open a file (or reveal it in Explorer when `reveal`).
#[cfg(windows)]
pub(crate) fn open_path(path: &std::path::Path, reveal: bool) {
    if reveal {
        if path.exists() {
            select_in_file_manager(path);
        } else if let Some(parent) = path.parent() {
            // The file itself is gone: the folder it was meant for is still
            // the useful answer.
            let _ = std::process::Command::new("explorer").arg(parent.display().to_string().replace('/', "\\")).spawn();
        }
    } else if path.exists() {
        // Straight to the shell's "open", never through cmd.exe: a file
        // named "x&calc" would have run calc (cmd reads & as "and then").
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(hwnd: isize, op: *const u16, file: *const u16, params: *const u16, dir: *const u16, show: i32) -> isize;
        }
        let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let op = wide(std::ffi::OsStr::new("open"));
        let file = wide(path.as_os_str());
        let dir = path.parent().map(|d| wide(d.as_os_str()));
        unsafe {
            ShellExecuteW(0, op.as_ptr(), file.as_ptr(), std::ptr::null(), dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()), 1);
        }
    }
}

#[cfg(not(windows))]
pub(crate) fn open_path(path: &std::path::Path, reveal: bool) { crate::platform::open(path,reveal); }

/// Show `path` selected in the file manager.
#[cfg(windows)]
fn select_in_file_manager(path: &std::path::Path) {
    let path = path.to_path_buf();
    let opening = Opening::new();
    // The new folder window may take the front (this app is in it now).
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(u32::MAX) };
    crate::threads::go(move || {
        if !select_in_open_window(&path) {
            select_by_explorer(&path);
        }
        drop(opening);
    });
}

/// Folders asked for and not handed to Explorer yet.
static OPENING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Counted in [`OPENING`] while it lives, also when its thread never ran.
#[cfg(windows)]
struct Opening;

#[cfg(windows)]
impl Opening {
    fn new() -> Self {
        OPENING.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Opening
    }
}

#[cfg(windows)]
impl Drop for Opening {
    fn drop(&mut self) {
        OPENING.fetch_sub(1, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Before a small window's process ends: a folder it was asked to open is
/// given the time to open (at most 20 s). The Download complete window ended
/// at once, and "Open folder" did nothing when Explorer was not that quick.
pub(crate) fn wait_for_opening() {
    for _ in 0..400 {
        if OPENING.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

/// The shell's own way: an Explorer window already open at that folder comes
/// to the front with the file selected, instead of one more window each time.
#[cfg(windows)]
fn select_in_open_window(path: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::System::Com::{CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED};
    use windows_sys::Win32::UI::Shell::{ILCreateFromPathW, ILFree, SHOpenFolderAndSelectItems};
    let shown = path.display().to_string().replace('/', "\\");
    let wide: Vec<u16> = std::ffi::OsStr::new(&shown).encode_wide().chain(Some(0)).collect();
    unsafe {
        let com = CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) >= 0;
        let id = ILCreateFromPathW(wide.as_ptr());
        let ok = !id.is_null() && SHOpenFolderAndSelectItems(id, 0, std::ptr::null(), 0) >= 0;
        if !id.is_null() {
            ILFree(id);
        }
        if com {
            CoUninitialize();
        }
        ok
    }
}

#[cfg(windows)]
fn select_by_explorer(path: &std::path::Path) {
    use std::os::windows::process::CommandExt;
    // `/select,"<path>"` has to reach Explorer *verbatim*. Built as one
    // `Command::arg`, Rust escapes the quotes (`\"`), which Explorer does not
    // parse: it drops the switch and opens its default folder instead - a file
    // downloaded into `Downloads\Video` made "Open folder" land in
    // `OneDrive\Documents`. `raw_arg` appends it unescaped, the documented
    // form, and the path is quoted because it may contain spaces.
    // Explorer reads only backslashes: a folder saved as `C:/Users/...`
    // made it open its default folder (Desktop) instead.
    let shown = path.display().to_string().replace('/', "\\");
    let _ = std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{shown}\""))
        .spawn();
}

#[cfg(not(windows))]
fn select_in_file_manager(path: &std::path::Path) {
    if let Some(parent) = path.parent() {
        let _ = std::process::Command::new("xdg-open").arg(parent).spawn();
    }
}

/// Write the native-messaging manifest + launcher and register it (HKCU, no admin).
/// Zero-config: the unpacked extension carries a pinned key, so its ID is
/// always this value — nothing to paste.
pub(crate) const EXTENSION_ID: &str = "pgdhmfgefjnfijmlheboncdmfhcnoikk";
/// IDs the Edge / Opera stores give the same extension once it is listed
/// there (each store assigns its own); the host accepts them too.
pub(crate) const STORE_EXTENSION_IDS: &[&str] = &[
    // Microsoft Edge Add-ons (Partner Center Store ID 0RDCK9S0J3J6).
    "bmjjepniglflidaclilkibodbkdogoio",
];
/// Firefox add-on IDs the native host answers: the addons.mozilla.org one
/// first, then the placeholder that self-installed builds up to 0.9.17 carry.
pub(crate) const FIREFOX_EXTENSION_IDS: &[&str] =
    &["send-to-download-craft@hungry-detective.github.io", "send-to-download-craft@example"];

#[cfg(windows)]
pub(crate) fn install_native_host(browser: &str) -> Result<String, String> {
    let base = crate::model::config_dir()
        .map(|p| p.join("native-host"))
        .ok_or_else(|| "no config dir".to_string())?;
    std::fs::create_dir_all(&base).map_err(|e| e.to_string())?;

    let exe = crate::platform::launch_path().map_err(|e| e.to_string())?;
    let bat = base.join("download_craft_host.bat");
    // NOTE: `@echo off` is mandatory — cmd echoes every command to stdout
    // by default, which corrupts the length-prefixed native-messaging
    // protocol and makes Chrome report the host as unreachable.
    std::fs::write(
        &bat,
        format!("@echo off\r\n\"{}\" --native-host %*\r\n", exe.display()),
    )
    .map_err(|e| e.to_string())?;
    // cmd reads a .bat in the OEM code page, so a path with "č" or "ř"
    // (often the user name) came out garbled and the host never started
    // (issue #5). Such a path is given to the browser as the program itself;
    // `native_host::launched_directly` recognises that launch.
    let host = if exe.to_string_lossy().is_ascii() { bat.clone() } else { exe.clone() };

    // Native host name (must match the browser extension's HOST constant).
    const HOST_NAME: &str = "com.download_craft";
    let manifest_path = base.join(format!("{browser}.json"));
    let manifest = match browser {
        "firefox" => serde_json::json!({
            "name": HOST_NAME,
            "description": "Download Craft native host",
            "path": host.to_string_lossy(),
            "type": "stdio",
            "allowed_extensions": FIREFOX_EXTENSION_IDS
        }),
        _ => serde_json::json!({
            "name": HOST_NAME,
            "description": "Download Craft native host",
            "path": host.to_string_lossy(),
            "type": "stdio",
            "allowed_origins": std::iter::once(EXTENSION_ID)
                .chain(STORE_EXTENSION_IDS.iter().copied())
                .map(|id| format!("chrome-extension://{id}/"))
                .collect::<Vec<_>>()
        }),
    };
    std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;

    let key = native_host_key(browser);
    let mut rc = std::process::Command::new("reg");
    rc.args(["add", key, "/ve", "/d", &manifest_path.to_string_lossy(), "/f"]);
    quiet(&mut rc);
    let out = rc.output().map_err(|e| format!("reg failed: {e}"))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).to_string());
    }
    // Best-effort cleanup of the legacy host registration.
    let legacy_key = legacy_host_key(browser);
    let mut rc = std::process::Command::new("reg");
    rc.args(["delete", legacy_key, "/f"]);
    quiet(&mut rc);
    let _ = rc.output();
    Ok(manifest_path.to_string_lossy().to_string())
}

#[cfg(not(windows))]
pub(crate) fn install_native_host(browser: &str) -> Result<String,String> { crate::platform::install_native_host(browser) }

/// Whether `browser` has this app registered as its native host: the
/// registration exists and its manifest file is still on disk.
#[cfg(windows)]
pub(crate) fn native_host_status(browser: &str) -> bool {
    registry_default(native_host_key(browser)).is_some_and(|p| std::path::Path::new(&p).is_file())
}

/// The default value of an `HKCU\…` key, read as Unicode. `reg query`
/// prints in the OEM code page, which garbled non-ASCII manifest paths.
#[cfg(windows)]
fn registry_default(key: &str) -> Option<String> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_SZ};
    let sub = key.strip_prefix(r"HKCU\")?;
    let wide: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buf = vec![0u16; 1024];
    let mut len = (buf.len() * 2) as u32;
    // SAFETY: `wide` is NUL-terminated and `buf`/`len` describe a writable
    // buffer; a null value name reads the key's default value.
    let rc = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            wide.as_ptr(),
            std::ptr::null(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut len,
        )
    };
    if rc != 0 {
        return None;
    }
    let chars = (len as usize / 2).min(buf.len());
    Some(String::from_utf16_lossy(&buf[..chars]).trim_end_matches('\0').to_string())
}

#[cfg(not(windows))]
pub(crate) fn native_host_status(browser: &str) -> bool {
    crate::platform::native_host_directory(browser)
        .map(|d| d.join("com.download_craft.json").is_file())
        .unwrap_or(false)
}

/// Registry key for a Chromium-family / Firefox native host (HKCU, no admin).
/// Opera / Brave / Vivaldi share the Chromium layout with vendor keys.
fn native_host_key(browser: &str) -> &'static str {
    match browser {
        "chrome" => r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.download_craft",
        "edge" => r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.download_craft",
        "brave" => r"HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.download_craft",
        "opera" => r"HKCU\Software\Opera Software\NativeMessagingHosts\com.download_craft",
        "vivaldi" => r"HKCU\Software\Vivaldi\NativeMessagingHosts\com.download_craft",
        _ => r"HKCU\Software\Mozilla\NativeMessagingHosts\com.download_craft",
    }
}

fn legacy_host_key(browser: &str) -> &'static str {
    match browser {
        "chrome" => r"HKCU\Software\Google\Chrome\NativeMessagingHosts\com.idm_rust",
        "edge" => r"HKCU\Software\Microsoft\Edge\NativeMessagingHosts\com.idm_rust",
        "brave" => r"HKCU\Software\BraveSoftware\Brave-Browser\NativeMessagingHosts\com.idm_rust",
        "opera" => r"HKCU\Software\Opera Software\NativeMessagingHosts\com.idm_rust",
        "vivaldi" => r"HKCU\Software\Vivaldi\NativeMessagingHosts\com.idm_rust",
        _ => r"HKCU\Software\Mozilla\NativeMessagingHosts\com.idm_rust",
    }
}
/// IDM-style zero-config: verify the native host is registered to THIS
/// binary on every launch, reinstalling silently when missing or stale
/// (first run, portable exe moved or renamed, etc.).
/// Returns Ok(true) when something was (re)installed.
/// Best-effort: failures are reported to the caller, never fatal.
#[cfg(windows)]
fn ensure_native_host(browser: &str) -> Result<bool, String> {
    let base = crate::model::config_dir()
        .map(|p| p.join("native-host"))
        .ok_or_else(|| "no config dir".to_string())?;
    let exe = crate::platform::launch_path().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().into_owned();
    let manifest_path = base.join(format!("{browser}.json"));
    let manifest_s = manifest_path.to_string_lossy().into_owned();
    // Fresh = manifest exists and names this exact binary, in the form
    // `install_native_host` picks: directly, or through its launcher.
    let direct = !exe_s.is_ascii();
    let manifest = std::fs::read_to_string(&manifest_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok());
    // …and lets in every extension this version knows, store copies
    // included: a file written by an older version (only the self-installed
    // IDs) refused the Edge and Firefox store extensions.
    let ids_current = manifest.as_ref().is_some_and(|v| host_allows_current_ids(browser, v));
    let fresh = ids_current
        && manifest
        .and_then(|v| {
            v.get("path")
                .and_then(|p| p.as_str())
                .map(|s| s.to_string())
        })
        .map(|host| {
            if direct {
                host == exe_s
            } else {
                std::fs::read_to_string(&host)
                    .map(|c| c.contains(exe_s.as_str()))
                    .unwrap_or(false)
            }
        })
        .unwrap_or(false);
    let registered = registry_default(native_host_key(browser)).is_some_and(|v| v == manifest_s);
    if fresh && registered {
        return Ok(false);
    }
    install_native_host(browser)?;
    Ok(true)
}

/// Whether a browser host manifest lets in every extension ID this version
/// allows (`allowed_extensions` for Firefox, `allowed_origins` otherwise).
fn host_allows_current_ids(browser: &str, manifest: &serde_json::Value) -> bool {
    let listed = |key: &str| -> Vec<String> {
        manifest
            .get(key)
            .and_then(|a| a.as_array())
            .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    if browser == "firefox" {
        let have = listed("allowed_extensions");
        FIREFOX_EXTENSION_IDS.iter().all(|id| have.iter().any(|h| h == id))
    } else {
        let have = listed("allowed_origins");
        std::iter::once(EXTENSION_ID)
            .chain(STORE_EXTENSION_IDS.iter().copied())
            .all(|id| have.iter().any(|h| *h == format!("chrome-extension://{id}/")))
    }
}

#[cfg(test)]
mod resume_tests {
    #[test]
    fn a_video_with_a_work_folder_is_not_lost() {
        let dir = std::env::temp_dir().join("dc_resume_workdir_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut d = crate::model::DownloadItem::new(1, "https://www.youtube.com/watch?v=abcdefghijk".into(), "Clip.mp4".into(), dir.to_string_lossy().into(), 8);
        d.downloaded_bytes = 200_000_000;
        // Nothing on disk: the bytes are gone.
        assert!(super::resume_file_missing(&d));
        // The picture and sound parts in the work folder: still there.
        std::fs::create_dir_all(dir.join("Clip.dcwork")).unwrap();
        std::fs::write(dir.join("Clip.dcwork").join("v.dcjournal"), "{}").unwrap();
        assert!(!super::resume_file_missing(&d));
        // yt-dlp's unfinished file counts too.
        std::fs::remove_dir_all(dir.join("Clip.dcwork")).unwrap();
        assert!(super::resume_file_missing(&d));
        std::fs::write(dir.join("Clip.f398.mp4.part"), "x").unwrap();
        assert!(!super::resume_file_missing(&d));
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod host_id_tests {
    #[test]
    fn an_old_host_manifest_without_the_store_ids_is_rewritten() {
        let old_edge = serde_json::json!({"allowed_origins": ["chrome-extension://pgdhmfgefjnfijmlheboncdmfhcnoikk/"]});
        assert!(!super::host_allows_current_ids("edge", &old_edge));
        let new_edge = serde_json::json!({"allowed_origins": std::iter::once(super::EXTENSION_ID)
            .chain(super::STORE_EXTENSION_IDS.iter().copied())
            .map(|id| format!("chrome-extension://{id}/")).collect::<Vec<_>>()});
        assert!(super::host_allows_current_ids("edge", &new_edge));
        let old_ff = serde_json::json!({"allowed_extensions": ["send-to-download-craft@example"]});
        assert!(!super::host_allows_current_ids("firefox", &old_ff));
        let new_ff = serde_json::json!({"allowed_extensions": super::FIREFOX_EXTENSION_IDS});
        assert!(super::host_allows_current_ids("firefox", &new_ff));
    }
}

#[cfg(not(windows))]
fn ensure_native_host(browser:&str)->Result<bool,String>{
    crate::platform::install_native_host(browser).map(|_|true)
}

/// Opt-in update check (P3.4, extended P5): compare the running version
/// against the latest GitHub release tag, and locate the portable Windows
/// asset when one is newer. Network failures become a status string —
/// never a popup, never an auto-download. The third field says "a newer
/// release exists", which is what puts the chip in the title bar.
async fn update_check_async() -> (String, Option<crate::selfupdate::Asset>, bool) {
    let current = env!("CARGO_PKG_VERSION");
    let client = match reqwest::Client::builder()
        .user_agent(format!("download_craft/{current}"))
        .connect_timeout(std::time::Duration::from_secs(15))
        .build()
    {
        Ok(c) => c,
        Err(e) => return (format!("Update check failed: {e:#}"), None, false),
    };
    // DOWNLOAD_CRAFT_UPDATE_API points the check at another release JSON
    // (used to test updates end to end without publishing one).
    let api = std::env::var("DOWNLOAD_CRAFT_UPDATE_API")
        .ok()
        .filter(|u| !u.trim().is_empty())
        .unwrap_or_else(|| "https://api.github.com/repos/hungry-detective/downloadcraft/releases/latest".to_string());
    let resp = client
        .get(api)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await;
    let api_answer: Result<serde_json::Value, String> = match resp {
        Err(e) => Err(format!("Update check failed (network): {e:#}")),
        Ok(r) if !r.status().is_success() => Err(format!("Update check failed: HTTP {}", r.status())),
        Ok(r) => r.json().await.map_err(|e| format!("Update check failed (parse): {e:#}")),
    };
    // GitHub's API allows 60 unsigned calls an hour per connection (shared by
    // everyone behind the same address) and answers 403 past that: read the
    // release from the ordinary web pages instead, which have no such limit.
    let v = match api_answer {
        Ok(v) => v,
        Err(why) => match release_from_web(&client).await {
            Some(v) => v,
            None => return (why, None, false),
        },
    };
    let tag = v.get("tag_name").and_then(|t| t.as_str()).unwrap_or("");
    if tag.is_empty() {
        return ("Update check failed: no releases found.".to_string(), None, false);
    }
    // What the About window shows about the newest release.
    crate::about::save_release_info(&v, crate::model::is_newer_version(current, tag));
    if crate::model::is_newer_version(current, tag) {
        let url = v
            .get("html_url")
            .and_then(|u| u.as_str())
            .unwrap_or("https://github.com/hungry-detective/downloadcraft/releases");
        (
            format!("Update available: {tag} (you have v{current}) — {url}"),
            crate::selfupdate::pick_asset(&v),
            true,
        )
    } else {
        (format!("Up to date (v{current})."), None, false)
    }
}

/// The latest release read from github.com's own pages, in the shape of the
/// API's answer (tag, page, notes, files with their SHA-256): the fallback
/// when the API refuses (its hourly limit).
async fn release_from_web(client: &reqwest::Client) -> Option<serde_json::Value> {
    const REPO: &str = "hungry-detective/downloadcraft";
    // /releases/latest redirects to /releases/tag/<tag>.
    let r = client.get(format!("https://github.com/{REPO}/releases/latest")).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    let page = r.url().to_string();
    let tag = page.rsplit_once("/releases/tag/")?.1.split(['?', '#']).next()?.to_string();
    if tag.is_empty() || tag.contains('/') {
        return None;
    }
    let html = client
        .get(format!("https://github.com/{REPO}/releases/expanded_assets/{tag}"))
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;
    let assets = web_release_assets(&html, REPO, &tag);
    if assets.is_empty() {
        return None;
    }
    // The notes, for the About window's highlights: this release's section.
    let body = match client.get(format!("https://raw.githubusercontent.com/{REPO}/{tag}/RELEASE-NOTES.md")).send().await {
        Ok(r) if r.status().is_success() => {
            let t = r.text().await.unwrap_or_default();
            t.split("## Install").next().unwrap_or("").to_string()
        }
        _ => String::new(),
    };
    Some(serde_json::json!({ "tag_name": tag, "html_url": page, "body": body, "assets": assets }))
}

/// Each file of a release's "expanded assets" page: its name, link and
/// SHA-256 (sizes there are rounded, so none is given).
fn web_release_assets(html: &str, repo: &str, tag: &str) -> Vec<serde_json::Value> {
    let prefix = format!("href=\"/{repo}/releases/download/{tag}/");
    let mut out = Vec::new();
    for item in html.split("<li").skip(1) {
        let Some(at) = item.find(&prefix) else { continue };
        let rest = &item[at + prefix.len()..];
        let Some(name) = rest.split('"').next().filter(|n| !n.is_empty() && !n.contains('/')) else { continue };
        let digest = item.find("sha256:").map(|i| &item[i..]).and_then(|d| {
            let hex: String = d["sha256:".len()..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
            (hex.len() == 64).then(|| format!("sha256:{}", hex.to_ascii_lowercase()))
        });
        let mut a = serde_json::json!({
            "name": name,
            "browser_download_url": format!("https://github.com/{repo}/releases/download/{tag}/{name}"),
        });
        if let Some(d) = digest {
            a["digest"] = serde_json::json!(d);
        }
        out.push(a);
    }
    out
}

/// A failed download's toast: what went wrong, the next step, and Retry
/// (and Open page, when it came from one) right on it.
fn notify_failed(id: u64, name: &str, reason: &str, page: &str) {
    let (name, reason, page) = (name.to_string(), reason.to_string(), page.to_string());
    off_ui(move || notify_failed_now(id, &name, &reason, &page));
}
fn notify_failed_now(id: u64, name: &str, reason: &str, page: &str) {
    let step = crate::i18n::t(crate::model::failure_next_step(reason)).to_string();
    let short: String = reason.chars().take(140).collect();
    let body = format!("{name}\n{short}\n{step}");
    #[cfg(windows)]
    {
        use tauri_winrt_notification::Toast;
        let page = page.trim().to_string();
        let mut toast = Toast::new(Toast::POWERSHELL_APP_ID)
            .title(crate::i18n::t("Download failed"))
            .text1(&format!("{name} \u{2014} {short}"))
            .text2(&step)
            .add_button(crate::i18n::t("Fix it"), "retry");
        if page.starts_with("http") {
            toast = toast.add_button(crate::i18n::t("Open page"), "page");
        }
        let toast = toast.on_activated(move |action| {
            match action.as_deref() {
                Some("retry") => {
                    crate::model::send_app_cmd(serde_json::json!({ "id": id, "action": "fix" }));
                }
                Some("page") => crate::platform::open_url(&page),
                _ => {}
            }
            Ok(())
        });
        if toast.show().is_ok() {
            return;
        }
    }
    let _ = page;
    notify_now("Download Craft — download failed", &body);
}

/// The same folder three times for one site: offer to do it by itself.
fn notify_place(o: &crate::places::Offer) {
    let o = o.clone();
    off_ui(move || {
        let title = crate::i18n::t("Always save there?");
        let body = format!("{}  \u{2192}  {}", o.site, o.folder);
        #[cfg(windows)]
        {
            use tauri_winrt_notification::Toast;
            let o = o.clone();
            let toast = Toast::new(Toast::POWERSHELL_APP_ID)
                .title(title)
                .text1(&body)
                .text2(crate::i18n::t("You saved three downloads from this site in this folder."))
                .add_button(crate::i18n::t("Always"), "yes")
                .add_button(crate::i18n::t("No"), "no")
                .on_activated(move |a| {
                    match a.as_deref() {
                        Some("yes") => crate::places::answer(&o, true),
                        Some("no") => crate::places::answer(&o, false),
                        _ => {}
                    }
                    Ok(())
                });
            if toast.show().is_ok() {
                return;
            }
        }
        notify_now(title, &format!("{body}\n{}", crate::i18n::t("Say yes or no in Settings, Site rules.")));
    });
}

/// "Download Craft X is out": a desktop notification that opens About &
/// Updates (where it installs with one click) when clicked.
fn notify_update(version: &str) {
    let version = version.to_string();
    off_ui(move || notify_update_now(&version));
}
fn notify_update_now(version: &str) {
    let title = crate::i18n::t("A new version of Download Craft is ready");
    let body = format!("{version} — {}", crate::i18n::t("open About & Updates to install it. Your settings and downloads are kept."));
    let open_about = || {
        if let Ok(exe) = crate::platform::launch_path() {
            let mut cmd = std::process::Command::new(exe);
            cmd.arg("--about");
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x0000_0008);
            }
            let _ = cmd.spawn();
        }
    };
    #[cfg(windows)]
    {
        use tauri_winrt_notification::Toast;
        let toast = Toast::new(Toast::POWERSHELL_APP_ID)
            .title(title)
            .text1(&body)
            .add_button(crate::i18n::t("Update"), "about")
            .on_activated(move |_| {
                open_about();
                Ok(())
            });
        if toast.show().is_ok() {
            return;
        }
    }
    let _ = open_about;
    notify_now(title, &body);
}

/// Best-effort desktop toast (ignored when unsupported).
fn notify(title: &str, body: &str) {
    let (title, body) = (title.to_string(), body.to_string());
    off_ui(move || {
        // Held while the user plays or presents; shown when they are back.
        crate::platform::wait_while_busy();
        notify_now(&title, &body)
    });
}

/// Desktop notifications are shown from their own thread: on some Windows 10
/// PCs showing one blocks for many seconds, which froze the window (#30).
fn off_ui(f: impl FnOnce() + Send + 'static) {
    if std::thread::Builder::new().name("notify".into()).spawn(f).is_err() {
        // No thread to spare: skip the notice rather than block the window.
    }
}

fn notify_now(title: &str, body: &str) {
    if !crate::platform::notify_ready() {
        return;
    }
    let _ = notify_rust::Notification::new()
        .summary(title)
        .body(body)
        .show();
}

/// "23:30" -> (23, 30); anything else -> None.
fn parse_hhmm(s: &str) -> Option<(u32, u32)> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m) = (h.trim().parse::<u32>().ok()?, m.trim().parse::<u32>().ok()?);
    (h < 24 && m < 60).then_some((h, m))
}

/// The archive passwords saved in Settings, one per line, in trying order.
/// Add passwords (a Click'n'Load package's) to the saved archive
/// passwords, first in line; ones already saved move up.
pub(crate) fn remember_archive_passwords(new: &[String]) {
    let new: Vec<String> = new.iter().map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect();
    if new.is_empty() {
        return;
    }
    let mut all = new.clone();
    all.extend(archive_passwords().into_iter().filter(|p| !new.contains(p)));
    all.truncate(200);
    crate::model::ui_pref_set_str("archive_passwords", &all.join("\n"));
}

/// The saved password that opened an archive moves to the top of the list.
pub(crate) fn remember_archive_password(passwords: &[String], used: Option<String>) {
    if let Some(pw) = used {
        let mut list = passwords.to_vec();
        list.retain(|p| p.trim() != pw);
        list.insert(0, pw);
        crate::model::ui_pref_set_str("archive_passwords", &list.join("\n"));
    }
}

pub(crate) fn archive_passwords() -> Vec<String> {
    crate::model::ui_pref_str("archive_passwords", "")
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

/// A single YouTube video (not a playlist or channel page).
/// Add download opens in its own window (ui.json "add_window", read once).
fn add_in_window() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| crate::model::ui_pref_bool("add_window", true))
}

/// Where the Add download window opens (screen points): the main window's
/// centre the first time, then wherever the user left it.
static ADD_WIN_POS: std::sync::Mutex<Option<egui::Pos2>> = std::sync::Mutex::new(None);
/// Frames drawn since the Add window opened (it is shown after the first two).
static ADD_WIN_FRAMES: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

fn is_youtube_video_link(url: &str) -> bool {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
    (host == "youtu.be" || host == "youtube.com" || host.ends_with(".youtube.com"))
        && crate::engine::youtube_id(url).is_some()
        && !crate::engine::is_youtube_list(url)
}

/// "2:10" / "1:02:10" / "130" -> seconds.
fn parse_clock(text: &str) -> Option<f64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    let mut total = 0.0;
    for part in t.split(':') {
        let v: f64 = part.trim().parse().ok()?;
        if !v.is_finite() || v < 0.0 {
            return None;
        }
        total = total * 60.0 + v;
    }
    Some(total)
}

/// Add download → Part from / to: `None` when both are empty, the range
/// in seconds otherwise (an empty From is the start), or what is wrong.
fn part_range(from: &str, to: &str) -> Result<Option<(f64, f64)>, String> {
    if from.trim().is_empty() && to.trim().is_empty() {
        return Ok(None);
    }
    let a = if from.trim().is_empty() { Some(0.0) } else { parse_clock(from) };
    let Some(a) = a else { return Err("write the part's start like 1:30 or 1:02:30.".into()) };
    let Some(b) = parse_clock(to) else { return Err("write where the part ends, like 5:40.".into()) };
    if b <= a + 0.5 {
        return Err("the part must end after it starts.".into());
    }
    Ok(Some((a, b)))
}

/// A slow, smooth "breath" for attention highlights: 0 → 1 → 0 once every
/// 2.4 s, easing in and out (a cosine), starting from 0.
fn breath(elapsed: f64) -> f32 {
    let phase = (elapsed / 2.4).fract() as f32;
    0.5 - 0.5 * (phase * std::f32::consts::TAU).cos()
}

/// The qualities the Add dialog offers for a YouTube link: (preference the
/// engine reads, label).
const YT_QUALITIES: [(&str, &str); 10] = [
    ("", "Best"),
    ("2160p", "2160p (4K)"),
    ("1440p", "1440p"),
    ("1080p", "1080p"),
    ("720p", "720p"),
    ("480p", "480p"),
    ("360p", "360p"),
    // M4A first: YouTube's own sound as served, so it is ready at once
    // and keeps the original quality; MP3 is made from it afterwards.
    ("m4a", "Audio (M4A) · fastest"),
    ("mp3", "Audio (MP3)"),
    // AAC as a plain .aac (YouTube's own AAC track, never Opus).
    ("aac", "Audio (AAC)"),
];

impl CraftApp {
    /// The sound language picked for the link in Add, "" for the original.
    fn add_sound(&self) -> String {
        let known = !self.add_lang.is_empty() && crate::youtube::sound_tracks(self.add_url.trim()).iter().any(|(c, _)| *c == self.add_lang);
        if known { self.add_lang.clone() } else { String::new() }
    }

    /// How much taller than its plain form the Add window is: the gear's panel.
    fn add_extra_h(&self) -> f32 {
        if self.add_adv { DM_PANEL_H + 14.0 } else { 0.0 }
    }

    /// The quality picked in Add, with its sound language on it.
    fn add_quality_full(&self) -> String {
        match self.add_sound() {
            l if l.is_empty() => self.add_quality.trim().to_string(),
            l => crate::engine::with_sound(&self.add_quality, &l),
        }
    }
}

/// Whether the Add windows offer a quality for this link: a YouTube video, or
/// a post on Facebook, Instagram, TikTok, X or Reddit.
pub(crate) fn has_qualities(url: &str) -> bool {
    is_youtube_video_link(url) || crate::engine::is_post_link(url)
}

/// What a quality weighs, when it was read ("" when not).
pub(crate) fn quality_size(url: &str, key: &str) -> String {
    let side = match key {
        "" => crate::youtube::known_sides(url).first().copied(),
        "m4a" => Some(0),
        k => k.strip_suffix('p').and_then(|n| n.parse().ok()),
    };
    side.and_then(|s| crate::youtube::known_size(url, s)).map(format_bytes).unwrap_or_default()
}

/// What stands over the qualities in their list.
pub(crate) fn quality_head(url: &str) -> &'static str {
    if crate::social::known_photo_post(url).is_some() { "Photo" } else { "Video" }
}

/// The rows of the quality list: the video's sizes, and the sound alone.
pub(crate) fn quality_rows(url: &str, offered: &[(String, String)]) -> Vec<crate::dm::Choice> {
    let photo = crate::social::known_photo_post(url).is_some();
    offered
        .iter()
        .map(|(k, l)| {
            let sound = matches!(k.as_str(), "mp3" | "m4a" | "aac");
            crate::dm::Choice {
                icon: if sound { IC_MUSIC } else if photo { file_icon("Image") } else { IC_HD },
                name: if sound { k.to_uppercase() } else { l.clone() },
                small: quality_size(url, k),
                col: sound as usize,
            }
        })
        .collect()
}

/// The rows of the sound language list; the first is the original.
pub(crate) fn sound_rows(tracks: &[(String, String)]) -> Vec<crate::dm::Choice> {
    tracks
        .iter()
        .enumerate()
        .map(|(i, t)| crate::dm::Choice {
            icon: if i == 0 { IC_SOUND } else { IC_LANG },
            name: plain_language(&t.1).to_string(),
            small: crate::i18n::t(if i == 0 { "Original" } else { "Dub" }).to_string(),
            col: 0,
        })
        .collect()
}

/// "English (original)" is "English": the list says the rest beside it.
fn plain_language(name: &str) -> &str {
    match name.rsplit_once(" (") {
        Some((n, tail)) if tail.eq_ignore_ascii_case("original)") => n,
        _ => name.strip_suffix(" original").unwrap_or(name),
    }
}

/// The qualities to offer for `url`, (key, label): YouTube's usual list, or
/// just what a post comes in (its sizes are often odd ones, like 576p).
pub(crate) fn qualities_of(url: &str, sides: &[u64]) -> Vec<(String, String)> {
    let own = |k: &str, l: &str| (k.to_string(), l.to_string());
    if is_youtube_video_link(url) {
        return YT_QUALITIES.iter().filter(|(k, _)| yt_quality_offered(k, sides)).map(|(k, l)| own(k, l)).collect();
    }
    // A post of pictures: the pictures, or the song that plays with them.
    if let Some((song, _)) = crate::social::known_photo_post(url) {
        return if song { vec![own("", "Photo + song"), own("m4a", "Audio (M4A)"), own("mp3", "Audio (MP3)")] } else { vec![own("", "Photo")] };
    }
    let mut v = vec![own("", "Best")];
    v.extend(sides.iter().filter(|s| **s >= 144).map(|s| (format!("{s}p"), format!("{s}p"))));
    v.push(own("m4a", "Audio (M4A)"));
    v.push(own("mp3", "Audio (MP3)"));
    v
}

#[test]
fn posts_offer_their_own_qualities() {
    let keys = |u: &str, s: &[u64]| qualities_of(u, s).into_iter().map(|q| q.0).collect::<Vec<_>>();
    assert_eq!(keys("https://x.com/a/status/1790000000000000000", &[1080, 576]), ["", "1080p", "576p", "m4a", "mp3"]);
    assert_eq!(keys("https://www.youtube.com/watch?v=abcdefghijk", &[720, 360]), ["", "720p", "360p", "m4a", "mp3", "aac"]);
    assert!(!has_qualities("https://example.com/a.zip"));
}

/// A quality of `YT_QUALITIES` the video has: Best and the sound always;
/// a size only when the video is offered in it (all of them while the
/// sizes are not known yet).
fn yt_quality_offered(key: &str, sides: &[u64]) -> bool {
    match key.trim_end_matches('p').parse::<u64>() {
        Ok(h) if key.ends_with('p') => sides.is_empty() || sides.contains(&h),
        _ => true,
    }
}

/// A paused HTTP download whose unfinished data is no longer on disk.
fn resume_file_missing(d: &DownloadItem) -> bool {
    if d.downloaded_bytes == 0 || crate::torrent::is_torrent(&d.url) {
        return false;
    }
    let low = d.url.to_ascii_lowercase();
    if !(low.starts_with("http://") || low.starts_with("https://")) || low.contains(".m3u8") || low.contains(".mpd") {
        return false;
    }
    let dest = d.dest_path();
    let part = std::path::PathBuf::from(format!("{}.part", dest.display()));
    // A video from YouTube or Facebook keeps its picture and sound parts in
    // its work folder (`<name>.dcwork`), not next to the file: those count
    // too, or Resume after Cancel reset such a download to 0.
    !crate::engine::has_partial(&dest)
        && !crate::engine::has_work_dirs(&dest)
        && !crate::engine::has_ytdlp_partials(&dest)
        && !dest.exists()
        && !part.exists()
}

/// The tray's menu: the running downloads with their percentages (a click
/// opens that download's progress window), then the everyday actions. Shown
/// and drawn by `tray_menu` (each row only as wide as it needs).
#[cfg(any(windows, target_os = "linux"))]
fn tray_entries(running: &[(u64, String)], autostart: bool) -> Vec<crate::tray_menu::Entry> {
    use crate::tray_menu::Entry;
    let t = |s: &str| crate::i18n::t(s).to_string();
    // Every row with a small picture, drawn from the app's own icon font, so
    // the menu reads at a glance: the window first, the running downloads,
    // what to do with them, the everyday tools, Exit last.
    const NEUTRAL: u32 = 0x8A8F98;
    let item = |id: &str, label: String, enabled: bool, glyph: &str, rgb: u32| Entry {
        id: id.to_string(),
        label,
        enabled,
        icon: tray_glyph_rgba(glyph, rgb),
        separator: false,
    };
    let sep = || Entry { id: String::new(), label: String::new(), enabled: false, icon: None, separator: true };
    let mut v = vec![item("tray-show", t("Show Download Craft"), true, MI_OPEN, 0x1E6FD9), sep()];
    if running.is_empty() {
        v.push(item("tray-none", t("No downloads running"), false, MI_CHECK_CIRCLE, NEUTRAL));
    } else {
        for (id, label) in running.iter().take(10) {
            v.push(item(&format!("tray-dl-{id}"), label.clone(), true, MI_ARROW_DOWN, 0x1E6FD9));
        }
        if running.len() > 10 {
            v.push(item("tray-more", format!("+{} more", running.len() - 10), false, MI_ARROW_DOWN, NEUTRAL));
        }
    }
    v.push(sep());
    v.push(item("tray-pause-all", t("Pause all"), !running.is_empty(), MI_PAUSE_CIRCLE, 0xD98200));
    v.push(item("tray-resume-all", t("Resume all"), true, MI_PLAY_CIRCLE, 0x2E9E44));
    v.push(sep());
    v.push(item("tray-clip", t("Add the link on the clipboard"), true, MI_ADD, NEUTRAL));
    v.push(item("tray-folder", t("Open download folder"), true, MI_FOLDER_OPEN, 0xC48A1E));
    v.push(item("tray-settings", t("Settings"), true, MI_TUNE, NEUTRAL));
    v.push(item("tray-update", t("Check for updates"), true, MI_ARROW_DOWN, NEUTRAL));
    // A tick when on, nothing when off (as a check-box row reads).
    let mut auto = item("tray-autostart", t(if cfg!(windows) { "Start with Windows" } else { "Start when you sign in" }), true, "\u{e5ca}", 0x2E9E44); // check
    if !autostart {
        auto.icon = None;
    }
    v.push(auto);
    v.push(sep());
    v.push(item("tray-exit", t("Exit"), true, "\u{e8ac}", 0xC42B1C)); // power_settings_new
    v
}

/// A tray menu picture: one glyph of the app's icon font, centred in a
/// square of `tray_menu::ICON_PX` in `rgb`, transparent around it (RGBA).
#[cfg(any(windows, target_os = "linux"))]
fn tray_glyph_rgba(glyph: &str, rgb: u32) -> Option<Vec<u8>> {
    use ab_glyph::{Font, FontRef};
    const SIZE: u32 = crate::tray_menu::ICON_PX;
    static FONT: &[u8] = include_bytes!("../../assets/fonts/MaterialIcons-Regular.ttf");
    let font = FontRef::try_from_slice(FONT).ok()?;
    let c = glyph.chars().next()?;
    let outline = font.outline_glyph(font.glyph_id(c).with_scale(SIZE as f32 * 1.05))?;
    let b = outline.px_bounds();
    let (ox, oy) = (((SIZE as f32 - b.width()) / 2.0).floor() as i32, ((SIZE as f32 - b.height()) / 2.0).floor() as i32);
    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    let (r, g, bl) = ((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8);
    outline.draw(|x, y, cov| {
        let (px, py) = (x as i32 + ox, y as i32 + oy);
        if (0..SIZE as i32).contains(&px) && (0..SIZE as i32).contains(&py) {
            let i = ((py as u32 * SIZE + px as u32) * 4) as usize;
            rgba[i] = r;
            rgba[i + 1] = g;
            rgba[i + 2] = bl;
            rgba[i + 3] = (cov.clamp(0.0, 1.0) * 255.0) as u8;
        }
    });
    Some(rgba)
}

/// Build the system tray icon (uses the bundled app icon).
#[cfg(windows)]
fn build_tray() -> Option<tray_icon::TrayIcon> {
    let img = image::load_from_memory(include_bytes!("../../assets/icon.png"))
        .ok()?
        .to_rgba8();
    let (w, h) = (img.width(), img.height());
    let icon = tray_icon::Icon::from_rgba(img.into_raw(), w, h).ok()?;
    crate::tray_menu::set_entries(tray_entries(&[], false));
    // Clicks are acted on as they arrive, on the tray's own message loop, so
    // Show and Exit work even if the frame loop has gone to sleep: a left
    // click brings the app up, a right click opens the app's own menu.
    tray_icon::TrayIconEvent::set_event_handler(Some(|ev: tray_icon::TrayIconEvent| match ev {
        tray_icon::TrayIconEvent::Click { button: tray_icon::MouseButton::Right, button_state: tray_icon::MouseButtonState::Up, .. } => {
            if let Some(id) = crate::tray_menu::show_at_cursor() {
                crate::tray::act(&id);
            }
        }
        tray_icon::TrayIconEvent::Click { button: tray_icon::MouseButton::Left, button_state: tray_icon::MouseButtonState::Up, .. }
        | tray_icon::TrayIconEvent::DoubleClick { button: tray_icon::MouseButton::Left, .. } => {
            crate::tray::act("tray-show");
        }
        _ => {}
    }));
    tray_icon::TrayIconBuilder::new()
        .with_tooltip(crate::tray::tooltip())
        .with_icon(icon)
        .build()
        .ok()
}

// macOS uses the regular Dock window. Linux: `tray_linux.rs`.
#[cfg(not(any(windows, target_os = "linux")))]
fn build_tray()->Option<PlatformTray>{None}
#[cfg(target_os = "linux")]
fn build_tray() -> Option<PlatformTray> {
    crate::tray_menu::build()
}

fn clipboard_watch(tx: std::sync::mpsc::Sender<String>) {
    let mut last = String::new();
    let mut cb = arboard::Clipboard::new().ok();
    loop {
        std::thread::sleep(std::time::Duration::from_secs(2));
        // Settings → Appearance → Clipboard (issue #24): when off, the
        // clipboard is read only on an Add URL click.
        if !crate::model::ui_pref_bool("watch_clipboard", true) {
            continue;
        }
        let text = cb
            .as_mut()
            .and_then(|c| c.get_text().ok())
            .unwrap_or_default();
        let t = text.trim().to_string();
        if t != last && is_download_url(&t) {
            last = t.clone();
            // Settings → Remote control: a link copied here is offered to
            // the paired phones too.
            if crate::model::ui_pref_bool("offer_copied_links", true) {
                crate::sendto::offer_link(crate::model::plain_link(&t));
            }
            let _ = tx.send(crate::model::plain_link(&t));
        }
    }
}

// Column widths.
/// The list's left gutter (it held a tick box per row; rows are now picked
/// with click, Ctrl+click and Shift+click, as in a file manager).
const CHECK_W: f32 = 6.0;
const SIZE_W: f32 = 96.0;
const STATUS_W: f32 = 104.0;
const SPEED_W: f32 = 74.0;
const ETA_W: f32 = 74.0;
const DATE_W: f32 = 104.0;

/// The left button is up, told where nothing can take it for a click.
pub(crate) fn release_left(raw: &mut egui::RawInput) {
    raw.events.insert(
        0,
        egui::Event::PointerButton {
            pos: egui::pos2(-1.0, -1.0),
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        },
    );
}

impl eframe::App for CraftApp {
    /// After a drag out of the window the button's release never came (the
    /// system ran the drag): the list then followed the mouse as if held.
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::platform::test_mouse(ctx, raw);
        if std::mem::take(&mut self.lost_release) {
            release_left(raw);
        }
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // The graphics device is gone (issue #20): this window can never
        // draw again, so save the queue and start a fresh copy of the app,
        // which opens a new device. Downloads resume from their saved parts.
        if crate::platform::gpu_lost() {
            self.save_queue();
            crate::platform::restart_window();
        }
        crate::platform::frame_cap(ctx);
        crate::platform::rest_when_idle(ctx, !self.tasks.is_empty() || self.show_add);
        if let Ok(notes) = self.startup_maintenance_rx.try_recv() {
            for note in notes {
                self.push_log(note);
            }
        }
        // Script fonts load the first time a name needs them (see fonts).
        for d in &self.downloads {
            crate::fonts::ensure_text(ctx, &d.filename);
        }
        crate::fonts::ensure_text(ctx, &self.add_file);
        if let Some(text) = crate::i18n::take_font_text() {
            crate::fonts::ensure_text(ctx, &text);
        }
        crate::tray::set_context(ctx);
        self.watch_ui_state();
        // The tray helpers work on the native window (parking = visible but
        // far off-screen, because a hidden window stops painting and eframe
        // then stops running frames altogether).
        {
            use raw_window_handle::HasWindowHandle;
            if let Ok(handle) = frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
                    crate::tray::set_hwnd(w.hwnd.get());
                    crate::still::watch(ctx, w.hwnd.get());
                    if !self.drop_ready {
                        self.drop_ready = crate::linkdrop::accept_on(ctx, w.hwnd.get());
                    }
                    // The global show/hide key, once the window is known.
                    static KEY: std::sync::Once = std::sync::Once::new();
                    KEY.call_once(crate::hotkey::start);
                }
            }
        }
        // Started at sign-in: straight to the tray (minimized when the tray
        // is off, so it is never running with no way back to it).
        #[cfg(target_os = "linux")]
        self.start_hidden_on_linux(ctx);
        if self.start_hidden && cfg!(not(target_os = "linux")) && self.frame_count_for_startup() {
            self.start_hidden = false;
            if self.close_to_tray {
                if self.tray.is_none() {
                    self.tray = build_tray();
                }
                crate::tray::park();
            } else {
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
            }
        }
        // Every frame is counted, and a watchdog thread restarts the loop if the
        // frames stop: Windows hands out no `WM_PAINT` for a window it has
        // nothing to draw for, which used to leave the parked app asleep and its
        // tray menu dead (see `tray::start_keepalive`).
        crate::tray::frame_tick();
        crate::tray::start_keepalive();

        // Open in the middle of the work area (Windows would cascade the
        // window). Positions the *outer* rectangle, so the title bar does not
        // push the visible card off centre, and never fights a maximized
        // window. A move the user makes afterwards is left alone.
        if !self.placement_done {
            let info = ctx.input(|i| i.viewport().clone());
            if info.maximized == Some(true) {
                self.placement_done = true;
            } else {
                let size = info
                    .outer_rect
                    .or(info.inner_rect)
                    .map(|r| r.size())
                    .unwrap_or(egui::vec2(1050.0, 600.0));
                if crate::model::center_window(ctx, size) {
                    self.placement_done = true;
                }
            }
        }
        // Launched from the shell, a fresh window can still come up behind the
        // app that was in front. Ask for the foreground once, after the window
        // has its final size and position.
        if self.placement_done && !crate::tray::is_parked() {
            static STARTUP_RAISED: std::sync::atomic::AtomicBool =
                std::sync::atomic::AtomicBool::new(false);
            if !STARTUP_RAISED.swap(true, std::sync::atomic::Ordering::SeqCst) {
                crate::tray::show();
            }
        }
        // Manual pointer routing: snapshot input, then match layout rects
        // recorded below (process_hits runs after all layout, topmost first).
        crate::crash::step("drawing the window");
        self.man.begin(ctx);
        // Interface size: text, icons and spacing grow together, so nothing
        // laid out by hand drifts from its hit area.
        if self.ui_scale_auto {
            if let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
                self.ui_scale_auto = false;
                // The monitor's width at Windows' own scale.
                let wide = m.x * ctx.zoom_factor();
                self.ui_scale = crate::model::zoom_for_screen(wide);
                // The other windows read it: they do not measure the screen.
                let pct = (self.ui_scale * 100.0).round() as u64;
                let known = crate::model::ui_prefs().and_then(|v| v.get("ui_scale_auto")?.as_u64()).unwrap_or(100);
                if pct != known && !phone_mode() {
                    crate::model::ui_pref_set_u64("ui_scale_auto", pct);
                }
            }
        }
        // The phone layout is sized for a thumb: Android's own display size
        // scales it, not the desktop's interface size.
        if phone_mode() {
            self.ui_scale = 1.0;
        }
        let old_zoom = ctx.zoom_factor();
        if (old_zoom - self.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(self.ui_scale);
            self.fit_window_to_zoom(ctx, old_zoom);
        }
        // Borderless window: the edges resize it (see `handle_window_edges`).
        self.handle_window_edges(ctx);
        self.hits.clear();
        self.list_view = None;
        self.name_cells.clear();
        while let Ok(url) = self.clipboard_rx.try_recv() {
            if !self.downloads.iter().any(|d| d.url == url)
                && self.clipboard_url.as_deref() != Some(url.as_str())
            {
                self.clipboard_url = Some(url);
            }
        }

        if let Some(m) = self.host_folder_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.host_folder_rx = None;
            self.push_log(m);
        }
        crate::crash::step("checking downloads");
        crate::crash::RUNNING.store(self.tasks.len(), std::sync::atomic::Ordering::Relaxed);
        if self.selfupd_rx.is_some() || self.update_busy {
            self.publish_update_state();
        }
        self.poll_tasks();
        self.poll_verify_jobs();
        crate::crash::step("saving progress");
        self.write_progress_snapshot();
        crate::crash::step("checking the scheduler");
        self.check_scheduler();
        crate::crash::step("checking for downloads to start");
        // A Download window's "Download" starts at once: its start request
        // is looked for every frame, not on the 2-second round below, which
        // kept a clicked download waiting up to 2 s before anything
        // happened. (`pulse` looks on the disk, and asks for a frame.)
        if crate::pulse::there("wake.json") {
            self.check_wake();
        }
        // Pause, Resume and the rest from the other windows as well: they
        // took up to 2 s. Changed settings are read first, as in that round.
        if crate::pulse::there("cmd.json") {
            self.watch_ui_state();
            self.check_cmd();
        }
        self.check_inbox(ctx);
        // The rest of the frame is drawing (the label above stayed on through
        // it, so a freeze in drawing was reported as these file checks).
        crate::crash::step("drawing the window");
        // Repaint often while a transfer is live so the speed column and the
        // progress windows move in real time; idle, a few times a second is
        // plenty (pointer input repaints immediately on its own). Parked in
        // the tray nobody watches the charts, so a slower tick keeps the
        // app fully alive (inbox, completions, heartbeat) without burning
        // frames on an invisible window.
        // Footprint: every repaint redraws the whole window, so idle it only
        // wakes once a second (inbox, schedule, completions) and a live list
        // four times a second - enough for the speed column. Input repaints
        // at once anyway.
        // Minimized or in the tray nobody sees the window: wake every two
        // seconds (the inbox and the queue still run), not every second.
        let hidden = crate::tray::is_parked() || ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        // While something downloads, ten times a second even when hidden:
        // this loop measures the speed and writes progress.json, so the
        // progress windows (watched while the main window is minimized)
        // moved only every 2 s, and the speed once a second at best.
        self.check_missing_files();
        let tick_ms = if !self.tasks.is_empty() {
            100
        } else if hidden {
            2000
        } else {
            1000
        };
        ctx.request_repaint_after(std::time::Duration::from_millis(tick_ms));

        // theme (re-applied when the user switches it, and while "system"
        // follows the OS: the resolved key carries the OS's answer)
        // A look the Theme menu is pointing at shows until the pointer
        // leaves it (set again by the menu each frame it stays).
        let shown = self.theme_preview.take().unwrap_or_else(|| self.theme.clone());
        let resolved = format!("{}:{}:{}", shown, theme_is_dark(ctx, &shown), accent_pref());
        if self.theme_applied != resolved {
            apply_theme(ctx, &shown);
            // The native title bar follows the app theme (Windows otherwise
            // keeps it dark for as long as the OS itself is dark), in a shade
            // of its own: the page colour made it look like there was none.
            crate::tray::theme_caption(theme_is_dark(ctx, &shown));
            self.theme_applied = resolved;
        }

        // system tray
        if self.close_to_tray && self.tray.is_none() {
            self.tray = build_tray();
        }
        // The panel is gone (or restarting): the icon went with it, and a
        // hidden window must not be left without a way back.
        #[cfg(target_os = "linux")]
        if self.close_to_tray && self.tray.is_some() && !crate::tray_menu::online() {
            std::mem::forget(self.tray.take());
            crate::tray::restore();
        }
        if !self.close_to_tray {
            #[cfg(target_os = "linux")]
            crate::tray_menu::stop();
            self.tray = None;
            // Turning the tray off must not leave the window parked off-screen
            // (but a quit in flight is on its way out: don't flash it back).
            if !crate::tray::quitting() {
                crate::tray::restore();
            }
        }
        // The menu itself is handled in `tray::install_menu_handler`, which acts
        // on the click without waiting for a frame; this loop is the fallback
        // for the case where that handler could not be installed.
        #[cfg(windows)]
        while let Ok(ev) = tray_icon::menu::MenuEvent::receiver().try_recv() {
            if ev.id() == "tray-show" {
                crate::tray::show();
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else if ev.id() == "tray-exit" {
                crate::tray::request_quit();
            }
        }
        #[cfg(windows)]
        while let Ok(ev) = tray_icon::TrayIconEvent::receiver().try_recv() {
            if matches!(
                ev,
                tray_icon::TrayIconEvent::Click {
                    button: tray_icon::MouseButton::Left,
                    button_state: tray_icon::MouseButtonState::Up,
                    ..
                } | tray_icon::TrayIconEvent::DoubleClick {
                    button: tray_icon::MouseButton::Left,
                    ..
                }
            ) {
                crate::tray::show();
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
        #[cfg(any(windows, target_os = "linux"))]
        self.tray_tick(ctx);
        self.remote_tick();
        // Another launch (Start menu, pinned shortcut) asked us to come
        // forward. Only this thread can win the foreground lock, so the
        // request sat in a flag until now instead of raising from the listener.
        // The show/hide key with the window in front: off to the tray.
        for line in crate::sendto::take_news() {
            // A phone shows it at the bottom too (it has no log on screen).
            if cfg!(target_os = "android") {
                self.phone_note(&line);
            }
            self.push_log(line);
        }
        if crate::hotkey::take_hide_request() && !crate::tray::quitting() {
            if self.tray.is_none() {
                self.tray = build_tray();
            }
            self.park_to_tray();
        }
        if crate::tray::take_show_request() && !crate::tray::quitting() {
            crate::tray::show();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Tray's Exit asks for a clean shutdown; the menu handler starts it and
        // nudges a paint, so this frame runs even if the loop had gone to sleep.
        if crate::tray::take_quit() {
            self.close_to_tray = false;
            // Drop the icon *now*: the window can close before another frame
            // runs, and an icon left behind lingers in the tray as a ghost.
            self.tray = None;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        // close button => minimize to tray instead of quitting (only if tray lives)
        if self.close_to_tray
            && self.tray.is_some()
            && ctx.input(|i| i.viewport().close_requested())
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            // Parking (not hiding) keeps the app running: hiding the window
            // stops WM_PAINT, which stops eframe frames, which froze transfers
            // and the browser inbox while "in the tray".
            self.park_to_tray();
        } else if cfg!(windows)
            && self.close_to_tray
            && self.tray.is_some()
            && ctx.input(|i| i.viewport().minimized) == Some(true)
            && !crate::tray::is_parked()
        {
            // A minimized window doesn't paint either, and that freezes the
            // same work; minimizing therefore also goes to the tray.
            crate::tray::park();
        }

        // The window is borderless: the title bar below is the app's own
        // (`main.rs` turns the OS caption off). Dragging and Aero snap go
        // through the OS move loop, the resize strips through
        // `handle_window_edges`.

        // For checks: DOWNLOAD_CRAFT_ADD=<link> opens Add with that link (and
        // DOWNLOAD_CRAFT_OPEN_ALL=1 or 2 its Quality or Audio list).
        #[cfg(not(target_os = "android"))]
        {
            static ONCE: std::sync::Once = std::sync::Once::new();
            ONCE.call_once(|| {
                if let Ok(link) = std::env::var("DOWNLOAD_CRAFT_ADD") {
                    if phone::phone_mode() {
                        self.phone_take_link(&link);
                    } else {
                        self.add_url = link;
                        self.show_add = true;
                        let which = std::env::var("DOWNLOAD_CRAFT_OPEN_ALL").unwrap_or_default();
                        self.add_choice_open = [which == "1", which == "2"];
                    }
                }
            });
        }

        // Android (or DOWNLOAD_CRAFT_PHONE=1): the phone layout instead of
        // the desktop's title bar, side list and table (`phone.rs`).
        if phone::phone_mode() {
            self.phone_ui(ctx);
            return;
        }

        // ---- per-frame counts, shared by the sidebar and the status bar ----
        let n_all = self.downloads.iter().filter(|d| !d.prefetch).count();
        let mut n_done = 0usize;
        let mut n_active = 0usize;
        let mut n_paused = 0usize;
        let mut n_failed = 0usize;
        let mut n_queued = 0usize;
        let mut cat_n: std::collections::HashMap<&str, usize> =
            std::collections::HashMap::new();
        for d in self.downloads.iter().filter(|d| !d.prefetch) {
            *cat_n.entry(d.category()).or_default() += 1;
            match &d.status {
                Status::Completed => n_done += 1,
                Status::Downloading => n_active += 1,
                Status::Paused => n_paused += 1,
                Status::Failed(_) => n_failed += 1,
                Status::Queued => n_queued += 1,
            }
        }
        let n_incomplete = n_all - n_done;

        // ================= title bar =================
        // `main_window_titlebar.html`: one 46 px row carrying the brand, the
        // File/Tasks/Tools/Theme/Help menus, the list search, the update chip
        // and the window buttons. The taskbar (Add URL, Resume, Stop …) stays
        // in the workspace card below — only the menu row and the search moved
        // up here. The OS caption is off (`main.rs` drops the decorations), so
        // this row is also what drags the window; `handle_window_edges` owns
        // the resize strips. Dropdowns still render at the end of update
        // (topmost).
        let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        // Petal's title bar continues into its toolbar strip: one colour.
        let title_fill = if crate::skins::active() == "petal" { pl().header_bg } else { pl().bg };
        let pelican = crate::skins::active() == "pelican";
        if pelican {
            self.pelican_titlebar(ctx, maximized);
        } else {
        self.craft_titlebar(ctx, maximized, title_fill);
        }
        // Menu/dropdown actions run from process_hits (see do_menu_act).


        // ================= bottom status bar =================
        // (Pelican has none: its address box ends the window.)
        if !pelican {
        // The concept's `.status-bar`: session totals on the left, state on the
        // right — a full-width strip under both cards. Declared before the
        // side panel so it spans the whole window instead of only the
        // workspace's column.
        self.status_bar(ctx);


        // ================= left sidebar (collapsible tree) =================
        // The concept draws the sidebar as its own bordered card inset from the
        // window edge (`.sidebar`): scrolling nav rows on top, a ruled footer
        // pinned to the bottom.
        }
        let petal = crate::skins::active() == "petal";
        if pelican {
            self.pelican_sidebar(ctx, &cat_n);
            self.pelican_details(ctx);
        } else if petal {
            self.petal_toolbar(ctx);
            self.petal_sidebar(ctx, n_all, n_active, n_incomplete, n_done, n_failed, &cat_n);
        } else if crate::skins::active() == "classic" {
            self.classic_sidebar(ctx, n_all, n_active, n_queued, n_paused, n_done, n_failed, n_incomplete, &cat_n);
        } else {
        self.craft_sidebar(ctx, n_all, n_active, n_queued, n_paused, n_done, n_failed, n_incomplete, &cat_n);

        }

        // ================= main area (toolbar + list, beside the sidebar) =================
        // The workspace is its own bordered card (`.content-area`), inset by the
        // same 12px gutter as the sidebar card.
        if pelican {
            self.pelican_main(ctx);
        } else {
        self.preview_pane(ctx);
        self.craft_main(ctx, petal);
        }

        // ================= browser install result =================
        // (row/menu actions dispatch from process_hits at the end of update)
        if let Some(which) = self.pending_browser_install.take() {
            match install_native_host(&which) {
                Ok(manifest) => {
                    self.push_log(format!("Native host installed for {which}."));
                    self.browser_msg = format!("Installed {which} host ({manifest})");
                }
                Err(e) => self.browser_msg = format!("Install failed: {e}"),
            }
        }

        // ================= modal backdrop (dim only — never intercepts clicks) =================
        // Add download in its own window leaves the main one as it is.
        if (self.show_add && !add_in_window())
            || self.show_queues
            || self.show_grabber
            || self.show_about
            || self.details_id.is_some()
        {
            ctx.layer_painter(egui::LayerId::new(
                egui::Order::Middle,
                egui::Id::new("modal_dim"),
            ))
            .rect_filled(
                ctx.screen_rect(),
                0.0,
                pl().scrim,
            );
        }

        self.list_shortcuts(ctx);
        self.take_dropped_files(ctx);
        if self.stats_at.elapsed() >= std::time::Duration::from_secs(30) {
            self.stats_at = Instant::now();
            // As the background thread last read it: read here, a disk that
            // had to wake up froze the window for 16 s (issue #67).
            let today = crate::pulse::today();
            self.stats_line = if today > 0 { format!("today {}", format_bytes(today)) } else { String::new() };
        }
        self.enforce_quota();
        self.tick_queues();
        self.watch_torrent_folder();
        self.take_bad_archives();
        while let Ok(line) = self.conv_rx.try_recv() {
            self.push_log(line);
        }
        self.poll_zip();
        self.fix_folder_tick(ctx);
        let listed = self.playlist_rx.as_ref().and_then(|(u, rx)| rx.try_recv().ok().map(|r| (u.clone(), r)));
        if let Some((url, res)) = listed {
            self.playlist_rx = None;
            match res {
                Ok((title, items)) if !items.is_empty() => {
                    let n = items.len();
                    match crate::playlist::open_window(&url, &title, items) {
                        Ok(()) => self.push_log(format!("{title}: {n} videos - pick them in the window that opened.")),
                        Err(e) => self.push_log(format!("Playlist: {e}")),
                    }
                }
                Ok(_) => self.push_log("The playlist is empty (or private)."),
                Err(e) => self.push_log(format!("Playlist: {e}")),
            }
        }
        // ================= dialogs =================
        if !self.show_add && (self.add_pre.is_some() || !self.add_file_auto.is_empty()) {
            // Cancelled (or closed): its background download goes with it,
            // and so does a name the dialog chose itself (left behind, it
            // looked typed and was never replaced by the next link's).
            self.stop_add_prestart(None);
            if self.add_file == self.add_file_auto {
                self.add_file.clear();
            }
            self.add_file_auto.clear();
        }
        if !self.show_add && !self.probe_done_for.is_empty() {
            self.probe_done_for.clear();
            self.probe_rx = None;
            self.probing = false;
        }
        self.add_dialog_frame(ctx);
        if !self.show_add {
            self.add_recent_open = false;
            self.add_caret = None;
            ADD_WIN_FRAMES.store(0, std::sync::atomic::Ordering::Relaxed);
        }

        // ================= site grabber (P3.1) =================
        self.grabber_modal(ctx);

        self.zip_pick_window(ctx);

        self.queues_modal(ctx);

        self.draw_refresh_dialog(ctx);
        self.draw_login_dialog(ctx);
        self.details_window(ctx);

        self.about_window(ctx);
        self.transfers_overlay(ctx);

        // ================= manual popups (topmost) + input processing ====
        // Dropdown (menubar) and row context menu render here so their hit
        // rects are recorded last (processed first = topmost wins).
        if let Some(m) = self.drop_menu {
            self.render_drop_menu(ctx, m);
        } else {
            self.drop_anchor = None;
        }
        if let Some(pos) = self.hdr_menu {
            let label = if self.hide_col_icons { "Show column icons" } else { "Hide column icons" };
            let mut items = vec![(crate::i18n::t(label).to_string(), Some(HitKind::MenuItem(61)))];
            // Every column but Name, ticked when shown (62 + its place in ALL).
            for (i, c) in SortCol::ALL.iter().enumerate().skip(1) {
                let tick = if self.col_hidden.contains(c) { "\u{2003}  " } else { "\u{2713}  " };
                items.push((format!("{tick}{}", c.title()), Some(HitKind::MenuItem(62 + i as u8))));
            }
            self.render_popup(ctx, "hdr_menu", pos, 210.0, items);
        }
        if let Some((id, pos)) = self.ctx_menu {
            self.render_ctx_menu(ctx, id, pos);
        }
        self.process_hits(ctx);
        self.diag_hits_n = self.hits.len();
        // What follows this frame is eframe's: painting it and handing it to
        // the graphics driver (where an OpenGL driver can stall).
        let minimized = ctx.input(|i| i.viewport().minimized.unwrap_or(false));
        crate::crash::window_state(if crate::tray::is_parked() {
            "in the tray"
        } else if minimized {
            "minimized"
        } else {
            "on screen"
        });
        crate::crash::step("showing the frame (graphics driver)");
    }
}

impl CraftApp {
    /// The interface size changed: the window grows (or shrinks) with it, so
    /// the content keeps the room it had, and its least size follows (a 4K
    /// screen at 200 % could not make the window big enough). Capped to the
    /// monitor; a maximized window is left alone.
    fn fit_window_to_zoom(&mut self, ctx: &egui::Context, old_zoom: f32) {
        let info = ctx.input(|i| i.viewport().clone());
        let k = self.ui_scale / old_zoom.max(0.1);
        // The new zoom takes effect next frame: this frame's commands, like
        // the monitor and window sizes read here, are in the old zoom's
        // points. The least size is 840x480 points of the new zoom.
        let cap = |v: egui::Vec2, f: f32| info.monitor_size.map_or(v, |m| v.min(m * f));
        let least = cap(egui::vec2(840.0, 480.0) * k, 0.9);
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(least));
        if info.maximized == Some(true) || info.fullscreen == Some(true) || crate::tray::is_parked() {
            return;
        }
        if let Some(r) = info.inner_rect {
            let want = cap(r.size() * k, 0.92).max(least);
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(want));
            // Placed in the same frame and the same points as the new size:
            // right after start in the middle of the work area, later where
            // it is, kept inside the work area.
            let outer = info.outer_rect.unwrap_or(r);
            let extra = outer.size() - r.size();
            let size = want + extra;
            if let Some(work) = crate::model::work_area_rect(ctx) {
                let at = if ctx.cumulative_pass_nr() < 60 {
                    work.center() - size / 2.0
                } else {
                    outer.min
                };
                let x = at.x.min(work.max.x - size.x).max(work.min.x);
                let y = at.y.min(work.max.y - size.y).max(work.min.y);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                self.placement_done = true;
            }
        }
    }
}

/// Byte counts cannot override a failed audio/duration/checksum validation.
fn task_can_complete(shared: &SharedState, bytes_landed: bool) -> bool {
    bytes_landed && shared.succeeded.load(Ordering::SeqCst)
        && !shared.cancelled.load(Ordering::SeqCst)
}
#[cfg(test)]
mod audit_completion_tests {
    #[test]
    fn column_dividers_follow_the_pointer() {
        use super::{dragged_width, col_min, SortCol};
        // Only the dragged column changes; the others keep their widths and
        // move along (IDM).
        assert_eq!(dragged_width(SortCol::Size, 90.0, 15.0), 105.0);
        assert_eq!(dragged_width(SortCol::Name, 300.0, 120.0), 420.0);
        // Never below the column's minimum, never absurdly wide.
        assert_eq!(dragged_width(SortCol::Size, 90.0, -500.0), col_min(SortCol::Size));
        assert_eq!(dragged_width(SortCol::Status, 110.0, 5000.0), 900.0);
    }
    use super::*;
    #[test]
    fn dead_links_open_the_refresh_window_and_other_failures_do_not() {
        assert!(dead_link_reason("error sending request for url (https://x/f.zip): client error (Connect): dns error: No such host is known. (os error 11001)").unwrap().contains("no longer exists"));
        assert!(dead_link_reason("server answered 404 Not Found").unwrap().contains("404"));
        assert!(dead_link_reason("HTTP 403 Forbidden").unwrap().contains("403"));
        assert!(dead_link_reason("connection ended early (got 1 of 2) — resume to retry").is_none());
        assert!(dead_link_reason("not enough disk space").is_none());
    }
    #[test]
    fn validation_failure_never_becomes_completed_from_full_byte_count() {
        let s=SharedState::new();
        s.downloaded.store(100,Ordering::SeqCst);
        s.total.store(100,Ordering::SeqCst);
        s.set_error("finished media has no audio track");
        assert!(!task_can_complete(&s,true));
        let success=SharedState::new();
        success.succeeded.store(true,Ordering::SeqCst);
        assert!(task_can_complete(&success,true));
        assert!(!task_can_complete(&success,false));
        success.cancelled.store(true,Ordering::SeqCst);
        assert!(!task_can_complete(&success,true));
    }
}

#[cfg(test)]
mod web_release_tests {
    #[test]
    fn release_files_are_read_from_the_web_page() {
        let html = r#"<ul><li class="Box-row"><a href="/o/r/releases/download/v1.2.3/App-1.2.3-windows-x64-portable.zip" rel="nofollow"><span>App</span></a>
            <span class="Truncate-text">sha256:F6D0809D84A8650D7EC87A3BD3014E4B2420C4D36DAA6E748B16CFA104071F48</span></li>
            <li class="Box-row"><a href="/o/r/releases/download/v1.2.3/App-1.2.3.deb">deb</a></li>
            <li class="Box-row"><a href="/o/r/archive/refs/tags/v1.2.3.zip">Source code</a></li></ul>"#;
        let a = super::web_release_assets(html, "o/r", "v1.2.3");
        assert_eq!(a.len(), 2);
        let v = serde_json::json!({ "assets": a });
        let picked = crate::selfupdate::pick_asset_for_cpu(&v, "windows", "", "x86_64").unwrap();
        assert_eq!(picked.name, "App-1.2.3-windows-x64-portable.zip");
        assert_eq!(picked.url, "https://github.com/o/r/releases/download/v1.2.3/App-1.2.3-windows-x64-portable.zip");
        assert_eq!(picked.sha256.as_deref(), Some("f6d0809d84a8650d7ec87a3bd3014e4b2420c4d36daa6e748b16cfa104071f48"));
        assert!(a[1].get("digest").is_none());
    }
}

#[cfg(test)]
mod part_range_tests {
    use super::*;
    #[test]
    fn part_fields() {
        assert_eq!(part_range("", ""), Ok(None));
        assert_eq!(part_range("2:10", "5:40"), Ok(Some((130.0, 340.0))));
        assert_eq!(part_range("", "1:00:00"), Ok(Some((0.0, 3600.0))));
        assert!(part_range("5:40", "2:10").is_err());
        assert!(part_range("abc", "2:10").is_err());
        assert!(part_range("1:00", "").is_err());
    }
}
