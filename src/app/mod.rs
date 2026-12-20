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
mod preview_pane;
mod phone;
pub(crate) use theme::*;
pub(crate) use widgets::*;
pub(crate) use phone::phone_mode;

#[cfg(windows)]
type PlatformTray = tray_icon::TrayIcon;
#[cfg(not(windows))]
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
    /// Move to a queue: 0 = Main, n = the n-th named queue.
    MoveToQueue(u8),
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
    /// A file host's folder being listed (its outcome, for the log).
    host_folder_rx: Option<std::sync::mpsc::Receiver<String>>,
    /// YouTube subscriptions: when they were last looked at, and the look
    /// in progress (its notes).
    subs_checked_at: Option<Instant>,
    subs_rx: Option<std::sync::mpsc::Receiver<Vec<String>>>,
    add_adv: bool,
    /// The Add dialog's quality list (YouTube links) is open.
    add_quality_open: bool,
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
    /// Mirrors typed into the Add box ("url | mirror | mirror").
    add_mirrors: Vec<String>,
    /// Details dialog "Start at" text while it is being typed, per row id:
    /// only a complete HH:MM is saved to the row, so reloading the field
    /// from the row every frame threw away each keystroke of "02:30".
    det_start_draft: (u64, String),
    add_user: String,
    add_pass: String,
    /// Preferred quality from the extension menu (used by the size probe so
    /// the Add dialog can show the chosen stream's size, and honored by the
    /// engine at download time).
    add_quality: String,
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
        let _ = app_opened_at(); // pin "opened" to start-up
        let dl_dir = dirs::download_dir()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || clipboard_watch(tx));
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
            close_to_tray: cfg!(windows),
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
            probing: false,
            probe_size: None,
            probe_name: None,
            probe_done_for: String::new(),
            probe_wait: None,
            probe_rx: None,
            add_yt_sides: Vec::new(),
            host_folder_rx: None,
            // The first look a minute after start (not while it opens).
            subs_checked_at: Some(Instant::now() - crate::subs::EVERY + std::time::Duration::from_secs(60)),
            subs_rx: None,
            add_adv: false,
            add_quality_open: false,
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
            add_mirrors: Vec::new(),
            det_start_draft: (u64::MAX, String::new()),
            add_user: String::new(),
            add_pass: String::new(),
            add_quality: String::new(),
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
        app.load_ui_state();
        app.last_ui_mtime.set(
            Self::ui_state_path()
                .and_then(|p| std::fs::metadata(&p).and_then(|m| m.modified()).ok()),
        );
        // These startup integrations can touch several browser config
        // directories and invoke OS tools. Keep them off the window-creation
        // path so the desktop can show the app immediately.
        let start_with_windows = app.start_with_windows;
        std::thread::spawn(move || {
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
fn quiet(cmd: &mut std::process::Command) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    cmd.creation_flags(CREATE_NO_WINDOW);
}
#[cfg(not(windows))]
fn quiet(_cmd: &mut std::process::Command) {}

/// Open a file (or reveal it in Explorer when `reveal`).
#[cfg(windows)]
pub(crate) fn open_path(path: &std::path::Path, reveal: bool) {
    if reveal {
        if path.exists() {
            select_in_file_manager(path);
        } else if let Some(parent) = path.parent() {
            // The file itself is gone: the folder it was meant for is still
            // the useful answer.
            let _ = std::process::Command::new("explorer").arg(parent).spawn();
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
    use std::os::windows::process::CommandExt;
    // `/select,"<path>"` has to reach Explorer *verbatim*. Built as one
    // `Command::arg`, Rust escapes the quotes (`\"`), which Explorer does not
    // parse: it drops the switch and opens its default folder instead - a file
    // downloaded into `Downloads\Video` made "Open folder" land in
    // `OneDrive\Documents`. `raw_arg` appends it unescaped, the documented
    // form, and the path is quoted because it may contain spaces.
    let _ = std::process::Command::new("explorer")
        .raw_arg(format!("/select,\"{}\"", path.display()))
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
            .add_button(crate::i18n::t("Retry"), "retry");
        if page.starts_with("http") {
            toast = toast.add_button(crate::i18n::t("Open page"), "page");
        }
        let toast = toast.on_activated(move |action| {
            match action.as_deref() {
                Some("retry") => {
                    crate::model::send_app_cmd(serde_json::json!({ "id": id, "action": "resume" }));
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
#[cfg(windows)]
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
    let mut auto = item("tray-autostart", t("Start with Windows"), true, "\u{e5ca}", 0x2E9E44); // check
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
#[cfg(windows)]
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

// Portable first version uses the regular taskbar/Dock window. This avoids
// depending on an AppIndicator service or a second GTK event loop.
#[cfg(not(windows))]
fn build_tray()->Option<PlatformTray>{None}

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

impl eframe::App for CraftApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        // The graphics device is gone (issue #20): this window can never
        // draw again, so save the queue and start a fresh copy of the app,
        // which opens a new device. Downloads resume from their saved parts.
        if crate::platform::gpu_lost() {
            self.save_queue();
            if let Ok(exe) = crate::platform::launch_path() {
                let args: Vec<String> = std::env::args().skip(1).collect();
                let _ = std::process::Command::new(exe).args(&args).env(crate::RELAUNCHED, "1").spawn();
            }
            std::process::exit(0);
        }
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
                    // The global show/hide key, once the window is known.
                    static KEY: std::sync::Once = std::sync::Once::new();
                    KEY.call_once(crate::hotkey::start);
                }
            }
        }
        // Started at sign-in: straight to the tray (minimized when the tray
        // is off, so it is never running with no way back to it).
        if self.start_hidden && self.frame_count_for_startup() {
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
                if wide >= 4400.0 {
                    self.ui_scale = 2.0;
                } else if wide >= 3200.0 {
                    self.ui_scale = 1.5;
                }
            }
        }
        let old_zoom = ctx.zoom_factor();
        if (old_zoom - self.ui_scale).abs() > 0.001 {
            ctx.set_zoom_factor(self.ui_scale);
            self.fit_window_to_zoom(ctx, old_zoom);
        }
        // Borderless window: the edges resize it (see `handle_window_edges`).
        self.handle_window_edges(ctx);
        self.hits.clear();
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
        self.check_scheduler();
        // A Download window's "Download" starts at once: its start request
        // is looked for every frame (one file check), not on the 2-second
        // round below, which kept a clicked download waiting up to 2 s
        // before anything happened.
        if crate::model::config_dir().is_some_and(|d| d.join("wake.json").exists()) {
            self.check_wake();
        }
        if self.last_inbox_check.elapsed().as_secs() >= 2 {
            self.last_inbox_check = Instant::now();
            crate::model::touch_heartbeat();
            // Notes the browser extension sent (e.g. a site changed layout).
            for note in crate::native_host::take_extension_notes() {
                self.push_log(format!("Browser extension: {note}"));
            }
            crate::crash::step("reading the download list from disk");
            self.watch_ui_state();
            self.merge_queue_from_disk();
            self.check_wake();
            crate::crash::step("handling requests from other windows");
            self.check_cmd();
            self.publish_queue_state();
            self.publish_update_state();
            self.refresh_speed_limit();
            // Opt-in update check, once per session (silent unless newer).
            // Then again every six hours while it runs (issue #10: a release
            // went unnoticed until the next launch).
            let due = self
                .update_checked_at
                .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(6 * 3600));
            if self.update_check_on
                && (!self.update_auto_done || due)
                && !self.update_busy
                && self.selfupd_rx.is_none()
                && !self.update_restart_ready
            {
                self.update_auto_done = true;
                self.update_checked_at = Some(Instant::now());
                self.start_update_check();
            }
            self.poll_self_update();
            self.check_subscriptions();
            // Missing helpers are fetched in the background right after the
            // first start, so a new user's first video download just works.
            if !self.helpers_started {
                self.helpers_started = true;
                // Something missing (a helper, the browser connection, the
                // extension): the "Get ready" window shows what, and fixes
                // what it can at once. Otherwise helpers are only refreshed.
                if crate::model::ui_pref_bool("setup_at_start", true) && crate::setup::something_missing() {
                    // The window does the downloading: two processes must
                    // not fetch the same helper into the same file.
                    crate::setup::spawn(true);
                } else {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.helpers_rx = Some(rx);
                    self.rt.spawn(async move {
                        let _ = tx.send(crate::engine::prepare_helpers().await);
                    });
                }
            }
            if let Some(lines) = self.helpers_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.helpers_rx = None;
                for l in lines {
                    self.push_log(l);
                }
            }
            // Installed while downloads were running: restart as soon as the
            // last one stops (an interrupted one resumes after the restart).
            if self.update_restart_ready
                && ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("update_restart_now"))).unwrap_or(false)
            {
                self.update_auto = false;
                self.restart_for_update();
            }
            if self.update_restart_ready && self.update_auto && self.tasks.is_empty() {
                self.update_auto = false;
                notify("Download Craft updated", "Restarting into the new version…");
                self.restart_for_update();
            }
            if let Some(rx) = self.update_rx.as_ref() {
                let mut got = None;
                while let Ok(m) = rx.try_recv() {
                    got = Some(m);
                }
                if let Some((m, asset, found)) = got {
                    self.update_busy = false;
                    self.update_status = m.clone();
                    self.update_asset = asset;
                    self.update_found = found;
                    if m.starts_with("Update available") {
                        self.push_log(m.clone());
                    }
                    // Everyone hears of a new release, once per version: the
                    // title bar's chip alone went unnoticed (above all with
                    // the window in the tray).
                    if found {
                        let tag = m
                            .strip_prefix("Update available: ")
                            .and_then(|r| r.split_whitespace().next())
                            .unwrap_or("")
                            .trim_start_matches('v')
                            .to_string();
                        if !tag.is_empty() && crate::model::ui_pref_str("update_notified", "") != tag {
                            crate::model::ui_pref_set_str("update_notified", &tag);
                            notify_update(&tag);
                        }
                    }
                    // A portable copy updates itself: download, check, replace
                    // every file in its folder, then restart into the new
                    // version once no download is running.
                    let portable = cfg!(windows) && crate::selfupdate::portable_dir().is_some();
                    let auto = crate::model::ui_pref_bool("update_auto", true);
                    if found && portable && auto && self.update_asset.is_some() && self.selfupd_rx.is_none() {
                        self.push_log("Installing the update in the background…");
                        self.update_auto = true;
                        self.start_self_update();
                    }
                }
            }
            if self.poll_inbox() {
                // Extension sent something: pop the app up with the prefilled
                // Add dialog (out of the tray if that's where it lives).
                crate::tray::show();
                ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
        }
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
        if !self.close_to_tray {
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
        #[cfg(windows)]
        self.tray_tick(ctx);
        self.remote_tick();
        // Another launch (Start menu, pinned shortcut) asked us to come
        // forward. Only this thread can win the foreground lock, so the
        // request sat in a flag until now instead of raising from the listener.
        // The show/hide key with the window in front: off to the tray.
        for line in crate::sendto::take_news() {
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
        } else if self.close_to_tray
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
        egui::TopBottomPanel::top("titlebar")
            .exact_height(TB_H)
            .frame(egui::Frame::new().fill(title_fill).inner_margin(egui::Margin {
                left: 12,
                right: 8,
                top: 0,
                bottom: 0,
            }))
            .show(ctx, |ui| {
                let (bar, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), TB_H),
                    egui::Sense::hover(),
                );
                let p = ui.painter().clone();
                let cy = bar.center().y;
                // Interactive children: a press on one of these must never
                // turn into a window drag.
                let mut live: Vec<egui::Rect> = Vec::new();

                // Where the window buttons start: the brand and the menus
                // stop before it, so a narrow window (one squeezed by a
                // work-area change) never draws its name over Close.
                let room = if self.os_caption { bar.right() } else { bar.right() - (WIN_BTN_W * 3.0 + 4.0) } - 4.0;

                // ---- brand: the dialog mark + the product name ----
                let mark = egui::Rect::from_center_size(
                    egui::pos2(bar.left() + 9.0, cy),
                    egui::Vec2::splat(18.0),
                );
                let name = p.layout_no_wrap(
                    crate::model::APP_NAME.to_owned(),
                    crate::fonts::semi(13.0),
                    pl().txt,
                );
                let mut x = mark.right() + 6.0 + name.size().x + 11.0;
                if mark.right() <= room {
                    crate::dm::dm_mark(&p, mark);
                }
                if x <= room {
                    p.galley(
                        egui::pos2(mark.right() + 6.0, cy - name.size().y / 2.0),
                        name.clone(),
                        pl().txt,
                    );
                    p.vline(x, (cy - 9.0)..=(cy + 9.0), egui::Stroke::new(1.0_f32, pl().card_bd));
                }
                x += 9.0;

                // ---- menus (`.menu-item`): the same dropdowns, now up here ----
                for (m, label) in ["File", "Tasks", "Tools", "Theme", "Help"].iter().enumerate() {
                    let label = crate::i18n::t(label);
                    let gsz = crate::shaped::measure(&p, label, &crate::fonts::reg(11.0), None);
                    let r = egui::Rect::from_min_size(
                        egui::pos2(x, cy - 12.0),
                        egui::vec2(gsz.x + 12.0, 24.0),
                    );
                    if r.right() > room {
                        break;
                    }
                    let hov = self.man.hover(&r);
                    // With a menu open, pointing at another menu opens that
                    // one, as in every Windows menu bar (issue #39).
                    if hov && self.drop_menu.is_some_and(|d| d < 5 && d != m as u8) {
                        self.drop_menu = Some(m as u8);
                        ctx.request_repaint();
                    }
                    let open = self.drop_menu == Some(m as u8);
                    if hov || open {
                        p.rect_filled(r, 5.0, pl().surface_lt);
                    }
                    crate::shaped::paint(
                        &p,
                        egui::pos2(r.center().x - gsz.x / 2.0, cy - gsz.y / 2.0),
                        label,
                        &crate::fonts::reg(11.0),
                        if hov || open { pl().txt } else { pl().dim },
                        None,
                    );
                    self.hits.push((HitKind::MenuBtn(m as u8), r));
                    live.push(r);
                    x = r.right() + 1.0;
                }

                // ---- right edge, built inwards from the window buttons:
                // controls · update chip · search (`.win-controls` order) ----
                let ctrl_l = if self.os_caption {
                    bar.right()
                } else {
                    bar.right() - (WIN_BTN_W * 3.0 + 4.0)
                };
                let buttons: &[(DmIcon, u8)] = if self.os_caption {
                    &[]
                } else {
                    &[
                        (DmIcon::Minimize, 0u8),
                        (
                            if maximized { DmIcon::Restore } else { DmIcon::Maximize },
                            1,
                        ),
                        (DmIcon::Close, 2),
                    ]
                };
                for (i, (icon, kind)) in buttons.iter().enumerate() {
                    let r = egui::Rect::from_min_size(
                        egui::pos2(ctrl_l + i as f32 * (WIN_BTN_W + 1.0), cy - 15.0),
                        egui::vec2(WIN_BTN_W, 30.0),
                    );
                    let hov = self.man.hover(&r);
                    let close = *kind == 2;
                    if hov {
                        p.rect_filled(r, 4.0, if close { pl().error } else { pl().surface_lt });
                    }
                    dm_icon(
                        &p,
                        egui::Rect::from_center_size(r.center(), egui::Vec2::splat(16.0)),
                        *icon,
                        if hov {
                            if close { egui::Color32::WHITE } else { pl().txt }
                        } else {
                            pl().dim
                        },
                        1.6,
                    );
                    if self.man.clicked(&r) {
                        match kind {
                            0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                            1 => {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized))
                            }
                            _ => {
                                if self.close_to_tray && self.tray.is_some() {
                                    self.park_to_tray();
                                } else {
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                            }
                        }
                    }
                    live.push(r);
                }
                let mut right = ctrl_l - 8.0;

                // ---- update chip: only when a newer release was found on
                // launch (`.update-btn`). A circle at rest; the word "Update"
                // grows out of it on hover. The glyph is the concept's arrow
                // *without* its baseline (the line under it read as a second,
                // unrelated icon).
                // Every stage of an update shows here: found ("Update", opens
                // the About & Updates window), downloading and installing in
                // the background ("Updating 45%"), and installed while
                // downloads were running ("Restart": swaps in the new version
                // now; the running downloads resume after it).
                let installing = self.selfupd_rx.is_some();
                let stage: Option<(String, &str, egui::Color32, bool)> = if self.update_restart_ready {
                    Some(("Restart to update".to_owned(), MI_REFRESH, pl().success, true))
                } else if installing {
                    let pct: String = self.update_status.chars().filter(|c| c.is_ascii_digit()).collect();
                    let label = if self.update_status.contains('%') && !pct.is_empty() {
                        format!("Updating {pct}%")
                    } else {
                        "Updating…".to_owned()
                    };
                    Some((label, MI_ARROW_DOWN, pl().primary, false))
                } else if self.update_found && !self.update_busy {
                    Some(("Update".to_owned(), MI_ARROW_DOWN, pl().primary, true))
                } else {
                    None
                };
                if let Some((word, glyph, accent, clickable)) = stage {
                    // The first stage rests as a circle; the later ones keep
                    // their word showing, since they report something.
                    let always = self.update_restart_ready || installing;
                    let rest = egui::Rect::from_min_size(
                        egui::pos2(right - 28.0, cy - 14.0),
                        egui::vec2(28.0, 28.0),
                    );
                    let hov = self.man.hover(&rest);
                    let t = if always { 1.0 } else { ctx.animate_bool_with_time(egui::Id::new("update_chip"), hov, 0.22) };
                    if installing {
                        ctx.request_repaint_after(std::time::Duration::from_millis(250));
                    }
                    // Blink for the first seconds after an update is found,
                    // so it is noticed; then it rests.
                    let now = ui.input(|i| i.time);
                    let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("update_chip_since"), || now));
                    // A slow, smooth breath (one every 2.4 s, four of them):
                    // the quick blink looked nervous.
                    let blink = if now - since < 9.6 && !hov {
                        ctx.request_repaint_after(std::time::Duration::from_millis(33));
                        breath(now - since)
                    } else {
                        0.0
                    };
                    let label = p.layout_no_wrap(
                        word.clone(),
                        crate::fonts::semi(10.5),
                        accent,
                    );
                    let w = 28.0 + t * (label.size().x + 10.0);
                    let chip = egui::Rect::from_min_size(
                        egui::pos2(right - w, cy - 14.0),
                        egui::vec2(w, 28.0),
                    );
                    let chip_hov = self.man.hover(&chip);
                    p.rect_filled(chip, 14.0, wash(pl().txt, if chip_hov && clickable { 20 } else { 12 }));
                    if always {
                        p.rect_stroke(chip, 14.0, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                    }
                    if blink > 0.0 {
                        p.rect_filled(chip, 14.0, accent.gamma_multiply(0.30 * blink));
                        p.rect_stroke(chip, 14.0, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.7 * blink)), egui::StrokeKind::Inside);
                    }
                    // The whole arrow (head included) from the icon font: the
                    // hand-drawn strokes lost their head at this size.
                    let ib = egui::Rect::from_min_size(
                        egui::pos2(chip.left() + 7.0, cy - 7.0),
                        egui::Vec2::splat(14.0),
                    );
                    p.stext(
                        egui::pos2(chip.left() + 14.0, cy),
                        egui::Align2::CENTER_CENTER,
                        glyph,
                        crate::fonts::icon(16.0),
                        accent,
                    );
                    if t > 0.01 {
                        p.galley(
                            egui::pos2(ib.right() + 5.0, cy - label.size().y / 2.0),
                            p.layout_no_wrap(
                                word.clone(),
                                crate::fonts::semi(10.5),
                                accent.gamma_multiply(t),
                            ),
                            accent,
                        );
                    }
                    if clickable && self.man.clicked(&chip) {
                        if self.update_restart_ready {
                            // Handled after the frame: restarting closes it.
                            ctx.data_mut(|d| d.insert_temp(egui::Id::new("update_restart_now"), true));
                        } else {
                            // The About & Updates window: details, Update now.
                            crate::about::spawn();
                        }
                    }
                    live.push(chip);
                    right = chip.left() - 8.0;
                }

                // ---- search: a round magnifier at rest; clicking it opens
                // the box with the cursor in it. It stays open while it has
                // the cursor or holds a search, and closes when you click
                // elsewhere with it empty. ----
                // As wide as the free stretch of the bar allows (issue #8),
                // between 150 px and 230 px: a search box, not a bar.
                let search_full = (right - x - 24.0).clamp(150.0, 230.0);
                let search_id = egui::Id::new("search");
                let focused = ui.memory(|m| m.has_focus(search_id));
                let open_w = ctx.data(|d| d.get_temp::<f32>(egui::Id::new("search_w"))).unwrap_or(28.0);
                let hot = egui::Rect::from_min_size(egui::pos2(right - open_w, cy - 14.0), egui::vec2(open_w, 28.0));
                let hov = self.man.hover(&hot);
                // Clicked and waiting for the cursor to land in the box.
                let req_id = egui::Id::new("search_req");
                let mut requested = ctx.data(|d| d.get_temp::<bool>(req_id)).unwrap_or(false);
                if !focused && self.search.is_empty() && self.man.clicked(&hot) {
                    requested = true;
                }
                if requested && focused {
                    requested = false;
                }
                ctx.data_mut(|d| d.insert_temp(req_id, requested));
                let open = requested || focused || !self.search.is_empty();
                let t = ctx.animate_bool_with_time(egui::Id::new("search_open"), open, 0.18);
                let w = 28.0 + t * (search_full - 28.0);
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("search_w"), w));
                if requested && !focused && t > 0.6 {
                    ui.memory_mut(|m| m.request_focus(search_id));
                }
                let pill = egui::Rect::from_min_size(
                    egui::pos2(right - w, cy - 14.0),
                    egui::vec2(w, 28.0),
                );
                // Focused: a hairline in the border colour, no accent glow.
                p.rect(
                    pill,
                    14.0,
                    wash(pl().txt, if focused { 16 } else if hov { 16 } else { 10 }),
                    egui::Stroke::new(
                        1.0_f32,
                        if focused { pl().card_bd } else { egui::Color32::TRANSPARENT },
                    ),
                    egui::StrokeKind::Inside,
                );
                p.stext(
                    egui::pos2(pill.left() + 14.0 + 3.5 * t, cy),
                    egui::Align2::CENTER_CENTER,
                    MI_SEARCH.to_string(),
                    crate::fonts::icon(if t > 0.5 { 15.0 } else { 17.0 }),
                    if hov { pl().txt } else { pl().dim },
                );
                if t > 0.35 {
                    let inner = egui::Rect::from_min_max(
                        egui::pos2(pill.left() + 32.0, pill.top() + 4.0),
                        egui::pos2(pill.right() - 10.0, pill.bottom() - 4.0),
                    );
                    let mut fui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(inner)
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    fui.set_clip_rect(inner);
                    mtext_bare(
                        &mut fui,
                        "search",
                        &mut self.search,
                        "Search in the List",
                        inner.width(),
                        crate::fonts::reg(10.5),
                    );
                }
                self.hits.push((HitKind::Field("search"), pill));
                live.push(pill);

                // ---- the strip itself moves the window, through the OS: a
                // custom drag hook would lose Aero snap. A second press
                // inside the double-click window toggles maximize instead
                // (there is no OS caption left to do that for us). ----
                let over_live = self
                    .man
                    .pos()
                    .map_or(false, |q| live.iter().any(|r| r.contains(q)));
                if !over_live && !self.os_caption {
                    if let Some(q) = self.man.pos() {
                        if self.man.press_started_in(&bar) {
                            let now = std::time::Instant::now();
                            let again = matches!(
                                self.tb_press,
                                Some((t, p))
                                    if now.duration_since(t).as_millis() <= 420
                                        && p.distance(q) <= 24.0
                            );
                            if again {
                                self.tb_press = None;
                                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                            } else {
                                self.tb_press = Some((now, q));
                                crate::platform::start_drag(&ctx);
                            }
                        }
                    }
                }
            });
        }
        // Menu/dropdown actions run from process_hits (see do_menu_act).


        // ================= bottom status bar =================
        // (Pelican has none: its address box ends the window.)
        if !pelican {
        // The concept's `.status-bar`: session totals on the left, state on the
        // right — a full-width strip under both cards. Declared before the
        // side panel so it spans the whole window instead of only the
        // workspace's column.
        egui::TopBottomPanel::bottom("statusbar")
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin {
                left: 14,
                right: 14,
                top: 3,
                bottom: 3,
            }))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let active = self.tasks.len();
                    let total = self.downloads.len();
                    let total_speed: f64 = self.downloads.iter().map(|d| d.speed_bps).sum();
                    let mut left = crate::i18n::t("{active} downloading · {total} in list")
                        .replace("{active}", &active.to_string())
                        .replace("{total}", &total.to_string());
                    if total_speed > 0.0 {
                        left.push_str(&format!("   ↓ {}", format_speed(total_speed)));
                    }
                    if !self.net_line.is_empty() {
                        left.push_str(&format!("   ·   {}", self.net_line));
                    }
                    crate::shaped::label(ui, &left, egui::FontId::proportional(10.5), pl().dim, false);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let q = crate::i18n::t(if self.queue_running { "Queue: running" } else { "Queue: idle" });
                        crate::shaped::label(ui, q, egui::FontId::proportional(10.5), pl().dim, false);
                    });
                });
            });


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
        egui::SidePanel::left("cats")
            .resizable(false)
            .exact_width(198.0)
            .frame(
                egui::Frame::new()
                    .fill(pl().bg)
                    .inner_margin(egui::Margin {
                        left: 12,
                        right: 6,
                        top: 12,
                        bottom: 12,
                    }),
            )
            .show(ctx, |ui| {
                // The card is built from explicit heights below, so the
                // style's 10px item spacing must not creep in between the
                // scroll area and the pinned footer — that made the sidebar
                // card 12px taller than the download-list card.
                ui.spacing_mut().item_spacing.y = 0.0;
                let card_h = ui.available_height();
                let foot_h = 24.0;
                let pad = 8.0;
                let list_h = (card_h - pad * 2.0 - foot_h).max(80.0);
                egui::Frame::new()
                    .fill(pl().central_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(radius())
                    .inner_margin(egui::Margin::same(8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let cur = self.filter.clone();
                        let cats: [(&str, &str, &str); 6] = [
                            ("Image", MI_IMAGE, crate::i18n::t("Pictures")),
                            ("Video", MI_SLIDESHOW, crate::i18n::t("Videos")),
                            ("Music", MI_MUSIC, crate::i18n::t("Music")),
                            ("Document", MI_DOC, crate::i18n::t("Documents")),
                            ("Compressed", MI_ARCHIVE, crate::i18n::t("Compressed")),
                            ("Apps", MI_GRID, crate::i18n::t("Apps")),
                        ];
                        let statuses: [(&str, &str, &str, usize, bool); 5] = [
                            ("Downloading", MI_GET_APP, crate::i18n::t("Downloading"), n_active, n_active > 0),
                            ("Queued", MI_FILTER, crate::i18n::t("Queued"), n_queued, false),
                            ("Paused", MI_PAUSE, crate::i18n::t("Paused"), n_paused, false),
                            ("Completed", MI_CHECK_CIRCLE, crate::i18n::t("Finished"), n_done, false),
                            ("Failed", MI_CANCEL, crate::i18n::t("Failed"), n_failed, false),
                        ];
                        egui::ScrollArea::vertical()
                            .id_salt("side_nav")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                // Flush rows: the 1px-in highlight inset gives
                                // the concept's 2px gap without paying for it in
                                // layout, so the whole tree fits in the card.
                                ui.spacing_mut().item_spacing.y = 0.0;
                                // Manual rows: paint (+record hit); process_hits
                                // applies selection. `cur` snapshot avoids
                                // borrow issues.
                                let nav = |ui: &mut egui::Ui,
                                           hits: &mut Vec<(HitKind, egui::Rect)>,
                                           man: &ManState,
                                           cur: &str,
                                           key: &str,
                                           icon: &str,
                                           label: &str,
                                           n: Option<usize>,
                                           dot: bool| {
                                    let r = side_nav_row(
                                        ui,
                                        man,
                                        cur == key,
                                        icon,
                                        label,
                                        n,
                                        dot,
                                        key,
                                    );
                                    hits.push((HitKind::SideRow(key.to_string()), r));
                                };
                                nav(
                                    ui,
                                    &mut self.hits,
                                    &self.man,
                                    &cur,
                                    "All",
                                    MI_APPS_DOTS,
                                    crate::i18n::t("All"),
                                    Some(n_all),
                                    false,
                                );
                                ui.add_space(4.0);
                                let hdr =
                                    side_section(ui, &self.man, "Categories", self.cats_open);
                                self.hits.push((HitKind::SideToggle(0), hdr));
                                if self.cats_open {
                                    for (key, icon, label) in cats {
                                        let n = cat_n.get(key).copied().unwrap_or(0);
                                        nav(
                                            ui,
                                            &mut self.hits,
                                            &self.man,
                                            &cur,
                                            key,
                                            icon,
                                            label,
                                            Some(n),
                                            false,
                                        );
                                    }
                                }
                                ui.add_space(4.0);
                                let hdr =
                                    side_section(ui, &self.man, "Status", self.status_open);
                                self.hits.push((HitKind::SideToggle(1), hdr));
                                if self.status_open {
                                    for (key, icon, label, n, dot) in statuses {
                                        nav(
                                            ui,
                                            &mut self.hits,
                                            &self.man,
                                            &cur,
                                            key,
                                            icon,
                                            label,
                                            Some(n),
                                            dot,
                                        );
                                    }
                                    // Legacy "Unfinished" view kept reachable
                                    // (same as Incomplete).
                                    let r = side_nav_row(
                                        ui,
                                        &self.man,
                                        cur == "Unfinished" || cur == "Incomplete",
                                        MI_SCHEDULE,
                                        crate::i18n::t("Unfinished"),
                                        Some(n_incomplete),
                                        false,
                                        "Unfinished",
                                    );
                                    self.hits
                                        .push((HitKind::SideRow("Unfinished".to_string()), r));
                                }
                            });
                        // ---- pinned footer (`.sidebar-footer`) ----
                        let (fr, _) = ui.allocate_exact_size(
                            egui::vec2(ui.available_width(), foot_h),
                            egui::Sense::hover(),
                        );
                        ui.painter().hline(
                            fr.x_range(),
                            fr.top() + 0.5,
                            egui::Stroke::new(1.0_f32, pl().card_bd),
                        );
                        ui.painter().stext(
                            egui::pos2(fr.min.x, fr.center().y + 3.0),
                            egui::Align2::LEFT_CENTER,
                            if self.stats_line.is_empty() {
                                crate::i18n::t("{active} active · {total} total").replace("{active}", &n_active.to_string()).replace("{total}", &n_all.to_string())
                            } else {
                                format!("{} · {}", crate::i18n::t("{active} active · {total} total").replace("{active}", &n_active.to_string()).replace("{total}", &n_all.to_string()), self.stats_line)
                            },
                            egui::FontId::proportional(10.0),
                            pl().dim,
                        );
                    });
            });

        }

        // ================= main area (toolbar + list, beside the sidebar) =================
        // The workspace is its own bordered card (`.content-area`), inset by the
        // same 12px gutter as the sidebar card.
        if pelican {
            self.pelican_main(ctx);
        } else {
        self.preview_pane(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(if petal {
                egui::Margin::ZERO
            } else {
                egui::Margin {
                    left: 6,
                    right: 12,
                    top: 12,
                    bottom: 12,
                }
            }))
            .show(ctx, |ui| {
                if petal {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    ui.add_space(12.0);
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.vertical(|ui| {
                            ui.set_width(ui.available_width() - 12.0);
                            self.petal_tiles(ui);
                        });
                    });
                    if self.petal_table {
                        ui.add_space(4.0);
                    }
                    let ids = self.visible_ids();
                    if self.petal_table {
                        // fall through to the table below, inset like the cards
                    } else if ids.is_empty() {
                        ui.add_space(60.0);
                        ui.vertical_centered(|ui| {
                            ui.label(egui::RichText::new(MI_CLOUD_DL).font(crate::fonts::icon(48.0)).color(pl().dim));
                            ui.add_space(8.0);
                            ui.label(egui::RichText::new("No downloads here").size(14.0).color(pl().dim));
                        });
                    } else {
                        self.petal_cards(ui, &ids);
                    }
                    if !self.petal_table {
                        return;
                    }
                }
                let avail = ui.available_size();
                let (outer, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
                // Petal's table sits in the page's gutter like its cards.
                let outer = if petal {
                    egui::Rect::from_min_max(outer.min + egui::vec2(24.0, 4.0), outer.max - egui::vec2(12.0, 12.0))
                } else {
                    outer
                };
                // One card for the toolbar and the list, a hairline between
                // them (the toolbar's height is known once it has laid out).
                // Classic's panes are rounded like the other looks' cards.
                let card_r = if crate::skins::active() == "classic" { 10.0 } else { radius() };
                ui.painter().rect(
                    outer,
                    card_r,
                    pl().central_bg,
                    egui::Stroke::new(1.0_f32, pl().card_bd),
                    egui::StrokeKind::Inside,
                );
                // Everything below lives inside the cards' 1px border.
                let mut card = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(outer.shrink(1.0))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                let ui = &mut card;
                // The card's vertical rhythm is entirely explicit (the toolbar,
                // the header band and the rows each place themselves), so the
                // style's 10px item spacing is switched off here — it used to
                // add a phantom gap around the column header.
                ui.spacing_mut().item_spacing.y = 0.0;
                // ---- toolbar card: Add URL, the actions, Settings ----
                // (Petal has its own strip at the top: none here.)
                if !petal {
                // Manual routing: paint (+record hit); process_hits acts.
                let n_checked = self.selected_ids().len();
                let mut tools: Vec<(ToolId, &str, &str, bool, &str)> = Vec::new();
                let classic = crate::skins::active() == "classic";
                let has_done = self.downloads.iter().any(|d| matches!(d.status, Status::Completed) && !d.prefetch);
                if classic {
                    // The classic download manager's toolbar, in its order.
                    let t = |s: &'static str| crate::i18n::t(s);
                    tools.push((ToolId::AddTorrent, MI_MAGNET, t("Add torrent"), true, t("Add a torrent: a magnet link on the clipboard, or pick .torrent files")));
                    tools.push((ToolId::ResumeSel, MI_PLAY_CIRCLE, t("Resume"), true, t("Resume the selected downloads (all paused when none is selected)")));
                    tools.push((ToolId::StopSel, MI_PAUSE_CIRCLE, t("Stop"), true, t("Stop the selected downloads (all active when none is selected)")));
                    tools.push((ToolId::StopAll, MI_STOP_CIRCLE, t("Stop All"), true, t("Stop every active download now")));
                    tools.push((ToolId::Delete, MI_DELETE, t("Delete"), n_checked > 0, t("Remove the selected downloads from the list")));
                    tools.push((ToolId::ClearDone, MI_DELETE_SWEEP, t("Delete Completed"), has_done, t("Take every finished download off the list (the files stay)")));
                    // Batch and Scheduler before Options (the owner's order).
                    tools.push((ToolId::Batch, MI_PLAYLIST_ADD, t("Batch"), true, t("Add many links at once from a list file (.txt, IDM .ef2)")));
                    tools.push((ToolId::Queues, MI_ALARM, t("Scheduler"), true, t("Queues and their schedules")));
                    tools.push((ToolId::Settings, MI_TUNE, t("Options"), true, t("Open Settings")));
                    tools.push((ToolId::StartQueue, MI_QUEUE_PLAY, t("Start Queue"), true, t("Start the main queue")));
                    tools.push((ToolId::StopQueue, MI_STOP, t("Stop Queue"), !self.tasks.is_empty(), t("Stop the main queue")));
                    tools.push((ToolId::Grabber, MI_PUBLIC, t("Grabber"), true, t("Collect file links from a web page")));
                }
                if !classic {
                // First after Add URL, so a narrow window drops it last.
                tools.push((ToolId::AddTorrent, MI_MAGNET, crate::i18n::t("Add torrent"), true, crate::i18n::t("Add a torrent: a magnet link on the clipboard, or pick .torrent files")));
                tools.push((ToolId::Batch, MI_PLAYLIST_ADD, crate::i18n::t("Batch"), true, crate::i18n::t("Add many links at once from a list file (.txt, IDM .ef2)")));
                tools.push((ToolId::ResumeSel, MI_PLAY_CIRCLE, crate::i18n::t("Resume"), true, crate::i18n::t("Resume the selected downloads (all paused when none is checked)")));
                tools.push((ToolId::StopSel, MI_PAUSE_CIRCLE, crate::i18n::t("Stop"), true, crate::i18n::t("Pause the selected downloads (all active when none is checked)")));
                tools.push((ToolId::StopAll, MI_STOP_CIRCLE, crate::i18n::t("Stop All"), true, crate::i18n::t("Pause every active download now")));
                tools.push((ToolId::Delete, MI_DELETE, crate::i18n::t("Delete"), n_checked > 0, crate::i18n::t("Remove the checked rows from the list")));
                tools.push((ToolId::Queues, MI_REORDER, crate::i18n::t("Queues"), true, crate::i18n::t("Queues: start, stop, schedule (also in Tasks)")));
                tools.push((ToolId::Grabber, MI_PUBLIC, crate::i18n::t("Grabber"), true, crate::i18n::t("Collect file links from a web page")));
                if crate::skins::active() == "ledger" {
                    tools.push((ToolId::StartQueue, MI_QUEUE_PLAY, crate::i18n::t("Start Queue"), true, crate::i18n::t("Start the main queue")));
                    tools.push((ToolId::StopQueue, MI_STOP, crate::i18n::t("Stop Queue"), !self.tasks.is_empty(), crate::i18n::t("Stop the main queue")));
                }
                }
                ui.add_space(7.0);
                ui.horizontal(|ui| {
                    ui.add_space(7.0);
                    ui.spacing_mut().item_spacing = egui::vec2(TOOL_GAP, 2.0);
                    // A narrow window: the buttons drop their labels, then
                    // the last ones go (Queues and Grabber are also in the
                    // Tasks / Tools menus), so nothing runs into Settings.
                    let sq = if crate::skins::ledger_like() { LEDGER_TOOL_H } else { TOOL_H };
                    // Classic has no Settings square at the end (Options is a tool).
                    let room = ui.available_width() - if classic { 0.0 } else { sq + 8.0 + TOOL_GAP } - 6.0;
                    let font = egui::FontId::proportional(12.0);
                    let label_w = |l: &str| ui.painter().layout_no_wrap(l.to_owned(), font.clone(), pl().txt).size().x;
                    let _ = label_w;
                    let add_w = tool_w(ui, crate::i18n::t("Add URL"));
                    let sep_w = 13.0 + TOOL_GAP;
                    // Measured with labels beside the glyphs first.
                    let was_stacked = CRAFT_LAST.load(std::sync::atomic::Ordering::Relaxed);
                    CRAFT_STACKED.store(false, std::sync::atomic::Ordering::Relaxed);
                    CRAFT_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                    let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                    let slack = if was_stacked { 6.0 } else { 0.0 };
                    let mut icons_only = add_w + TOOL_GAP + sep_w + full + slack > room;
                    let craft = crate::skins::active() == "craft";
                    if craft && icons_only {
                        // Labels still beside their icons, on tighter padding.
                        CRAFT_TIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
                        let add = tool_w(ui, crate::i18n::t("Add URL"));
                        let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                        icons_only = add + TOOL_GAP + sep_w + full + slack > room;
                        if icons_only {
                            CRAFT_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    if craft && icons_only {
                        // Labels under small glyphs take far less width.
                        CRAFT_STACKED.store(true, std::sync::atomic::Ordering::Relaxed);
                        let add = tool_w(ui, crate::i18n::t("Add URL"));
                        let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                        icons_only = add + TOOL_GAP + sep_w + full > room;
                        if icons_only {
                            CRAFT_STACKED.store(false, std::sync::atomic::Ordering::Relaxed);
                        }
                    }
                    CRAFT_LAST.store(craft_stacked(), std::sync::atomic::Ordering::Relaxed);
                    let mut fit = tools.len();
                    if classic {
                        // Classic keeps every label: first at its normal
                        // width, then on a tighter fit (narrower buttons) so
                        // the default window shows every tool; only a
                        // narrower one drops the last tools (all are in the
                        // menus too).
                        icons_only = false;
                        let count = |ui: &egui::Ui| {
                            let add = tool_w(ui, crate::i18n::t("Add URL"));
                            let mut used = add + TOOL_GAP + sep_w;
                            let mut n = 0;
                            for t in &tools {
                                let w = tool_w(ui, t.2) + TOOL_GAP;
                                if used + w > room {
                                    break;
                                }
                                used += w;
                                n += 1;
                            }
                            n
                        };
                        CLASSIC_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                        fit = count(ui);
                        if fit < tools.len() {
                            CLASSIC_TIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
                            fit = count(ui);
                        }
                    } else if icons_only {
                        while fit > 0 && add_w + TOOL_GAP + sep_w + fit as f32 * (sq + TOOL_GAP) > room {
                            fit -= 1;
                        }
                    }
                    // Classic: the room left over is shared out between the
                    // gaps, so the last tool ends as far from the card's
                    // right edge as Add URL starts from its left (7 px).
                    if classic && fit > 0 {
                        let tools_w: f32 = tools.iter().take(fit).map(|t| tool_w(ui, t.2)).sum();
                        let avail = ui.available_width();
                        let add_now = tool_w(ui, crate::i18n::t("Add URL"));
                        let gap = (avail - 7.0 - add_now - 13.0 - tools_w) / (fit as f32 + 1.0);
                        ui.spacing_mut().item_spacing.x = gap.clamp(TOOL_GAP, TOOL_GAP + 48.0);
                    }
                    // Craft: the room left at the end is shared out between
                    // the buttons, so every gap (Settings' too) is the same.
                    if craft && !icons_only {
                        let used: f32 = add_w + TOOL_GAP + sep_w + tools.iter().take(fit).map(|t| tool_w(ui, t.2) + TOOL_GAP).sum::<f32>();
                        let share = ((room - used) / (fit as f32 + 1.0)).clamp(0.0, 48.0);
                        ui.spacing_mut().item_spacing.x = TOOL_GAP + share;
                    }
                    let r = add_url_button(ui, &self.man, self.clipboard_url.is_some());
                    self.hits.push((HitKind::Tool(ToolId::AddUrl), r));
                    // A hairline between the primary action and the rest.
                    let (sep, _) = ui.allocate_exact_size(egui::vec2(13.0, TOOL_H), egui::Sense::hover());
                    ui.painter().vline(sep.center().x, (sep.min.y + 6.0)..=(sep.max.y - 6.0), egui::Stroke::new(1.0_f32, pl().card_bd));
                    for (id, icon, label, enabled, tip) in tools.into_iter().take(fit) {
                        // Icon only: the label moves into the tooltip.
                        let (label, tip) = if icons_only { ("", label) } else { (label, tip) };
                        let r = tool_button(ui, &self.man, icon, label, enabled, tip);
                        self.hits.push((HitKind::Tool(id), r));
                    }
                    // Settings: an icon at the far end (Classic has Options in
                    // the row itself).
                    if !classic {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.add_space(8.0);
                            let r = tool_button(ui, &self.man, MI_TUNE, "", true, crate::i18n::t("Open Settings in its own window"));
                            self.hits.push((HitKind::Tool(ToolId::Settings), r));
                        });
                    }
                });
                ui.add_space(7.0);
                // The toolbar ends here: a hairline, then the list.
                let split = ui.cursor().min.y;
                ui.painter().hline(
                    (outer.min.x + 1.0)..=(outer.max.x - 1.0),
                    split + 0.5,
                    egui::Stroke::new(1.0_f32, pl().card_bd),
                );
                ui.add_space(1.0);
                }
                // A link found on the clipboard is surfaced on the toolbar's
                // Add URL button (see `add_url_button`), not as a banner here:
                // the banner pushed the whole list down by a row.
                // Bulk actions for the checked rows live in the toolbar itself
                // (Delete sits next to Stop All): a bar that appeared only while
                // something was checked pushed the whole list down by a row's
                // worth of height, so it is gone.
                let ids = self.visible_ids();
                if ids.is_empty() {
                    ui.centered_and_justified(|ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 4.0;
                            ui.add_space(40.0);
                            ui.label(
                                egui::RichText::new(MI_CLOUD_DL)
                                    .font(crate::fonts::icon(48.0))
                                    .color(pl().surface_lt),
                            );
                            ui.add_space(8.0);
                            ui.label(
                                egui::RichText::new("No downloads yet").size(14.0).color(pl().dim),
                            );
                            ui.label(
                                egui::RichText::new("Click Add URL to start downloading.")
                                    .size(12.0)
                                    .color(pl().dim),
                            );
                        });
                    });
                } else if crate::skins::active() == "petal" && !self.petal_table {
                    // (Petal's grid returns before this card; its List view
                    // is the table below.)
                    self.petal_cards(ui, &ids);
                } else {
                    // ---- fully manual table: explicit geometry for header
                    // and rows + manual pointer routing (no egui hit-test) ----
                    // Column metrics follow `main_window.html`: contiguous
                    // columns (no gutters), Name left-aligned, every numeric
                    // column right-aligned, and one rule under the header.
                    // Ledger: a compact list with grid lines, as desktop
                    // download managers have it.
                    let ledger = crate::skins::ledger_like();
                    let classic_list = crate::skins::active() == "classic";
                    let row_h: f32 = if ledger { 26.0 } else { 34.0 };
                    let hdr_h: f32 = if ledger { 26.0 } else { 30.0 };
                    let cols: Vec<SortCol> = self.col_order.iter().copied().filter(|c| !self.col_hidden.contains(c)).collect();
                    // The always-visible vertical bar keeps its own strip.
                    let avail_w = ui.available_width() - SB_SPACE;
                    // Every column keeps its own width (IDM): widening one moves
                    // the ones to its right, and the list scrolls sideways when
                    // they no longer fit. Name fills the free room until the
                    // user gives it a width of its own.
                    let fixed: Vec<(SortCol, f32)> = cols
                        .iter()
                        .filter(|c| **c != SortCol::Name)
                        .map(|c| (*c, col_w_of(&self.col_w, *c)))
                        .collect();
                    let fixed_sum: f32 = fixed.iter().map(|(_, w)| *w).sum();
                    // Name also takes any room left over, so a wide window has
                    // no empty band at the right of the list.
                    let fill = avail_w - CHECK_W - fixed_sum;
                    let name_w = match self.col_w.get(&SortCol::Name) {
                        Some(w) => w.max(fill),
                        None => fill.max(col_min(SortCol::Name)),
                    };
                    let col_ws: Vec<f32> = cols
                        .iter()
                        .map(|c| {
                            if *c == SortCol::Name {
                                name_w
                            } else {
                                fixed
                                    .iter()
                                    .find(|(fc, _)| fc == c)
                                    .map(|(_, w)| *w)
                                    .unwrap_or_else(|| col_w_of(&self.col_w, *c))
                            }
                        })
                        .collect();
                    let total_w: f32 = CHECK_W + col_ws.iter().sum::<f32>();
                    self.col_shown = cols.iter().copied().zip(col_ws.iter().copied()).collect();
                    // Select-all state, snapshotted before the header.
                    let all_sel = !ids.is_empty()
                        && ids.iter().all(|id| {
                            self.downloads
                                .iter()
                                .find(|d| d.id == *id)
                                .map(|d| d.selected)
                                .unwrap_or(false)
                        });
                    // ---- header row: sticky above the rows, and moved
                    // sideways with them when the list scrolls horizontally ----
                    let hdr_top = ui.cursor().min;
                    let hdr_clip = egui::Rect::from_min_size(
                        hdr_top,
                        egui::vec2(ui.available_width(), hdr_h),
                    )
                    .intersect(ui.clip_rect());
                    ui.allocate_exact_size(egui::vec2(ui.available_width(), hdr_h), egui::Sense::hover());
                    let mut hdr_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .max_rect(egui::Rect::from_min_size(
                                egui::pos2(hdr_top.x - self.list_hoff, hdr_top.y),
                                egui::vec2(total_w + 40.0, hdr_h),
                            ))
                            .layout(egui::Layout::left_to_right(egui::Align::Center)),
                    );
                    hdr_ui.set_clip_rect(hdr_clip);
                    if ledger {
                        // One filled band behind every title, the check
                        // column and the strip past the last column too.
                        ui.painter().rect_filled(hdr_clip, 0.0, pl().central_bg);
                    }
                    hdr_ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let (cr, _) = ui.allocate_exact_size(
                            egui::vec2(CHECK_W, hdr_h),
                            egui::Sense::hover(),
                        );
                        // The row layout can push cells below the band's top;
                        // every cell is put on the band so its title sits in
                        // the middle.
                        let _ = (cr, all_sel);
                        for (ci, col) in cols.iter().enumerate() {
                            let w = col_ws[ci];
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(w, hdr_h),
                                egui::Sense::hover(),
                            );
                            let r = egui::Rect::from_min_size(egui::pos2(r.min.x, hdr_top.y), egui::vec2(w, hdr_h));
                            let sorted = self.sort_col == *col;
                            let arrow = if sorted {
                                if self.sort_asc { " ▲" } else { " ▼" }
                            } else {
                                ""
                            };
                            let txt = if ledger {
                                format!("{}{}", col.title(), arrow)
                            } else {
                                format!("{}{}", col.title().to_uppercase(), arrow)
                            };
                            if ledger {
                                // A filled header band with a divider per column.
                                ui.painter().rect_filled(r, 0.0, pl().central_bg);
                                ui.painter().vline(r.max.x - 0.5, r.y_range(), egui::Stroke::new(1.0_f32, pl().card_bd));
                            }
                            let color = if self.man.hover(&r) || sorted {
                                pl().txt
                            } else {
                                pl().dim
                            };
                            // Size, Status, Speed, Time Left and Date: an icon and the
                            // title, centred over values that are centred too. Name
                            // reads from the left.
                            let icon = if self.hide_col_icons { None } else { col.icon() };
                            match icon {
                                // Name: its icon over the rows' file marks, its
                                // title over the file names (read from the left).
                                Some(icon) if matches!(*col, SortCol::Name) => {
                                    let p = ui.painter();
                                    p.stext(egui::pos2(r.min.x + 17.0, r.center().y), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(12.5), color);
                                    let shown = truncate_to_width(p, &txt, egui::FontId::proportional(9.5), color, (r.width() - 40.0).max(12.0));
                                    crate::shaped::draw(p, egui::pos2(r.min.x + 32.0, r.center().y), egui::Align2::LEFT_CENTER, &shown, egui::FontId::proportional(9.5), color);
                                }
                                Some(icon) => header_icon_text(ui.painter(), r, icon, &txt, color),
                                None if matches!(*col, SortCol::Name) => cell_text(ui.painter(), r, &txt, 9.5, color, false),
                                // Icons hidden: the title alone, still centred
                                // over its centred values.
                                None => {
                                    let p = ui.painter();
                                    let f = egui::FontId::proportional(9.5);
                                    let shown = truncate_to_width(p, &txt, f.clone(), color, (r.width() - 12.0).max(12.0));
                                    crate::shaped::draw(p, r.center(), egui::Align2::CENTER_CENTER, &shown, f, color);
                                }
                            }
                            self.hits.push((HitKind::HdrCol(*col), r.intersect(hdr_clip)));
                            {
                                // Divider grab strip on the column's right edge
                                // (`.resizer`): a faint line always, so it can
                                // be found, and an accent bar while hovered or
                                // dragged.
                                let zr = egui::Rect::from_min_size(
                                    egui::pos2(r.max.x - 4.0, r.min.y),
                                    egui::vec2(8.0, hdr_h),
                                );
                                let dragging = matches!(self.resize_cap,
                                    Some(ResizeCap::Col { col: c, .. }) if c == *col);
                                if self.man.hover(&zr) || dragging {
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_size(
                                            egui::pos2(r.max.x - 1.5, r.min.y + 5.0),
                                            egui::vec2(3.0, hdr_h - 10.0),
                                        ),
                                        1.5,
                                        pl().primary,
                                    );
                                } else {
                                    ui.painter().rect_filled(
                                        egui::Rect::from_min_size(
                                            egui::pos2(r.max.x - 0.5, r.min.y + 8.0),
                                            egui::vec2(1.0, hdr_h - 16.0),
                                        ),
                                        0.0,
                                        pl().card_bd,
                                    );
                                }
                                self.hits.push((HitKind::ResizeCol(*col), zr.intersect(hdr_clip)));
                            }
                        }
                    });
                    let (hr, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), 1.0),
                        egui::Sense::hover(),
                    );
                    ui.painter().rect_filled(hr, 0.0, pl().card_bd);
                    // ---- body rows: manual geometry inside scroll content.
                    // Row screen rects come straight from layout, so manual
                    // hit-testing stays exact under scrolling ----
                    // Both bars always shown, below and beside the rows.
                    modern_scrollbars(ui);
                    let body_top = ui.cursor().min.y;
                    let body_h = (ui.available_height() - 4.0).max(80.0);
                    ui.scope(|ui| {
                            egui::ScrollArea::both()
                                .id_salt("dl_v")
                                .max_height(body_h)
                                .auto_shrink([false, false])
                                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                                .show(ui, |ui| {
                                    // Rows are flush: the list's rhythm comes
                                    // from row_h plus the faint row rule, not
                                    // from the style's 10px item spacing.
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    // A row that is scrolled out of sight still
                                    // has a rect (egui only clips the paint),
                                    // so its hit would reach over the toolbar
                                    // and swallow the buttons there. Every hit
                                    // is therefore clipped to the viewport.
                                    // Rows never paint above the line under the
                                    // column titles.
                                    let c = ui.clip_rect();
                                    ui.set_clip_rect(egui::Rect::from_min_max(
                                        egui::pos2(c.min.x, c.min.y.max(body_top)),
                                        c.max,
                                    ));
                                    let view = ui.clip_rect();
                                    // How far the rows are scrolled sideways:
                                    // the header follows it.
                                    let hoff = (view.min.x - ui.max_rect().min.x).max(0.0);
                                    if (hoff - self.list_hoff).abs() > 0.5 {
                                        self.list_hoff = hoff;
                                        ui.ctx().request_repaint();
                                    }
                                    for id in &ids {
                                        let id = *id;
                                        let (sel, fname, cat, size_s, prog, spd, eta, date, st, preparing, sized) = {
                                            let d = self
                                                .downloads
                                                .iter()
                                                .find(|d| d.id == id)
                                                .unwrap();
                                            // Nothing has arrived yet: the row is in a
                                            // phase that moves no bytes (YouTube's player
                                            // challenge, a merge), where a motionless 0%
                                            // reads as a hang. Say what is happening
                                            // instead. A known size does not rule this
                                            // out — the browser probe often measured it
                                            // before the transfer even started.
                                            let preparing = match self.phases.get(&id) {
                                                // A live capture has no percentage to
                                                // show, so the pill names the state.
                                                Some(p) if p == "Recording live" => {
                                                    "LIVE".to_string()
                                                }
                                                Some(p)
                                                    if (d.downloaded_bytes == 0
                                                        && !crate::engine::phase_is_downloading(p))
                                                        || crate::engine::phase_is_finishing(p) =>
                                                {
                                                    p.clone()
                                                }
                                                _ => String::new(),
                                            };
                                            (
                                                d.selected,
                                                d.filename.clone(),
                                                d.category().to_string(),
                                                // Size unknown (no length from the
                                                // server, or a 0 it sent): what has
                                                // arrived so far, as IDM shows it.
                                                d.total_bytes
                                                    .filter(|t| *t > 0 || d.downloaded_bytes == 0)
                                                    .map(format_bytes)
                                                    .or_else(|| d.est_total.map(|t| format!("~{}", format_bytes(t))))
                                                    .or_else(|| (d.downloaded_bytes > 0).then(|| format_bytes(d.downloaded_bytes)))
                                                    .unwrap_or_else(|| "--".into()),
                                                d.progress(),
                                                d.speed_bps,
                                                format_eta(d),
                                                relative_time(&d.created_at),
                                                d.status.clone(),
                                                preparing,
                                                d.total_bytes.or(d.est_total).is_some_and(|t| t > 0),
                                            )
                                        };
                                        // Row spacer = hit + paint rect.
                                        let (rrect, rresp) = ui.allocate_exact_size(
                                            egui::vec2(total_w, row_h),
                                            egui::Sense::hover(),
                                        );
                                        // What a screen reader says for the row.
                                        let spoken = format!("{fname}, {}, {}%", st.label(), (prog * 100.0) as u32);
                                        rresp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &spoken));
                                        let hl = if ledger { rrect } else { rrect.shrink2(egui::vec2(2.0, 1.0)) };
                                        let hr_ = if ledger { 0.0 } else { 6.0 };
                                        if sel {
                                            // The tint alone marks the selection (no outline).
                                            ui.painter().rect_filled(hl, hr_, pl().sel_bg);
                                        } else if self.man.hover(&rrect) {
                                            ui.painter().rect_filled(hl, hr_, pl().hover_bg);
                                        }
                                        if ledger {
                                            // Grid lines between the columns.
                                            let mut gx = rrect.min.x + CHECK_W;
                                            for w in &col_ws {
                                                gx += *w;
                                                ui.painter().vline(gx - 0.5, rrect.y_range(), egui::Stroke::new(1.0_f32, pl().card_bd.gamma_multiply(0.6)));
                                            }
                                        }
                                        // `.downloads td { border-bottom: 1px
                                        // solid rgba(30,41,59,.5) }` — with the
                                        // rows flush, this faint rule is what
                                        // keeps them readable.
                                        ui.painter().hline(
                                            rrect.x_range(),
                                            rrect.max.y,
                                            egui::Stroke::new(
                                                1.0_f32,
                                                pl().card_bd.gamma_multiply(if ledger { 0.8 } else { 0.55 }),
                                            ),
                                        );
                                        self.hits.push((HitKind::Row(id), rrect.intersect(view)));
                                // Cells painted at explicit sub-rects: pure
                                // paint, no widgets, no cursor use — the row
                                // spacer above already advanced the cursor.
                                let p = ui.painter();
                                let mut x = rrect.min.x + CHECK_W;
                                for (ci, col) in cols.iter().enumerate() {
                                    let w = col_ws[ci];
                                    let crect = egui::Rect::from_min_size(
                                        egui::pos2(x, rrect.min.y),
                                        egui::vec2(w, row_h),
                                    );
                                    match col {
                                        SortCol::Name => {
                                            name_cell(
                                                &p,
                                                crect,
                                                file_icon(&cat),
                                                &fname,
                                                &cat,
                                            );
                                        }
                                        SortCol::Size => {
                                            cell_text_center(&p, crect, &size_s, 11.0, pl().dim);
                                        }
                                        // Classic: the status as plain words (a
                                        // percentage while unfinished).
                                        SortCol::Status if classic_list => {
                                            let (text, col) = match &st {
                                                Status::Completed => ("Complete".to_string(), pl().txt),
                                                Status::Failed(_) => ("Error".to_string(), pl().fail),
                                                Status::Queued if prog <= 0.0 => (String::new(), pl().dim),
                                                Status::Downloading if !preparing.is_empty() => (preparing.clone(), pl().txt),
                                                // No size known: a percentage would only ever read 0.
                                                Status::Paused if !sized => (crate::i18n::t("Paused").to_string(), pl().txt),
                                                _ => (format!("{:.2}%", prog * 100.0), pl().txt),
                                            };
                                            cell_text_center(&p, crect, &text, 11.0, col);
                                        }
                                        SortCol::Status => match &st {
                                            Status::Downloading => {
                                                // While a phase that moves no bytes is
                                                // running, the text names it instead of
                                                // sitting on a motionless 0%.
                                                let text = if preparing.is_empty() {
                                                    format!("{}% {}", (prog * 100.0) as u32, crate::i18n::t("Downloading"))
                                                } else {
                                                    preparing.clone()
                                                };
                                                status_bar_at(&p, crect, &text, smooth_frac(ui.ctx(), id, prog), pl().primary);
                                            }
                                            Status::Queued => {
                                                cell_text_center(&p, crect, "Added", 10.5, pl().dim);
                                            }
                                            Status::Paused => {
                                                status_bar_at(
                                                    &p,
                                                    crect,
                                                    &if sized {
                                                        format!("{}% {}", (prog * 100.0) as u32, crate::i18n::t("Paused"))
                                                    } else {
                                                        crate::i18n::t("Paused").to_string()
                                                    },
                                                    smooth_frac(ui.ctx(), id, prog),
                                                    egui::Color32::from_rgb(0xf5, 0x9e, 0x0b),
                                                );
                                            }
                                            Status::Completed if self.missing.contains(&id) => {
                                                // Moved or deleted since it finished.
                                                status_dot_at(&p, crect, crate::i18n::t("Missing"), egui::Color32::from_rgb(0xf5, 0x9e, 0x0b));
                                            }
                                            Status::Completed => {
                                                status_dot_at(&p, crect, crate::i18n::t("Finished"), pl().done);
                                            }
                                            Status::Failed(_) => {
                                                status_dot_at(&p, crect, crate::i18n::t("Failed"), pl().fail);
                                            }
                                        },
                                        SortCol::Speed => {
                                            let spd_s = if spd > 0.0 {
                                                format_speed(spd)
                                            } else {
                                                "-".to_string()
                                            };
                                            cell_text_center(&p, crect, &spd_s, 10.0, pl().dim);
                                        }
                                        SortCol::Eta => {
                                            let eta_s: &str =
                                                if eta == "-" { "-" } else { &eta };
                                            cell_text_center(&p, crect, eta_s, 10.0, pl().dim);
                                        }
                                        SortCol::Date => {
                                            cell_text_center(&p, crect, &date, 10.0, pl().dim);
                                        }
                                        SortCol::Folder => {
                                            let dir = self.downloads.iter().find(|d| d.id == id).map(|d| d.save_dir.clone()).unwrap_or_default();
                                            cell_text_center(&p, crect, &elide_left(&dir, ((crect.width() - 12.0) / 6.0).max(6.0) as usize), 10.0, pl().dim);
                                        }
                                        SortCol::AvgSpeed => {
                                            let v = self.downloads.iter().find(|d| d.id == id).map(|d| d.avg_bps).unwrap_or(0.0);
                                            cell_text_center(&p, crect, &format_speed(v), 10.0, pl().dim);
                                        }
                                        SortCol::Took => {
                                            let v = self.downloads.iter().find(|d| d.id == id).map(|d| d.took_secs).unwrap_or(0);
                                            cell_text_center(&p, crect, &took_text(v), 10.0, pl().dim);
                                        }
                                    }
                                    x += w;
                                }
                            }
                        });
                    });
                }
            });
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
            let s = crate::model::stats();
            self.stats_line = if s.day_bytes > 0 { format!("today {}", format_bytes(s.day_bytes)) } else { String::new() };
        }
        self.enforce_quota();
        self.tick_queues();
        self.watch_torrent_folder();
        self.take_bad_archives();
        while let Ok(line) = self.conv_rx.try_recv() {
            self.push_log(line);
        }
        self.poll_zip();
        let listed = self.playlist_rx.as_ref().and_then(|(u, rx)| rx.try_recv().ok().map(|r| (u.clone(), r)));
        if let Some((url, res)) = listed {
            self.playlist_rx = None;
            match res {
                Ok((title, items)) if !items.is_empty() => {
                    let n = items.len();
                    let links: Vec<crate::native_host::PageLink> =
                        items.into_iter().map(|(url, text)| crate::native_host::PageLink { url, text }).collect();
                    match crate::native_host::open_links_window(&url, &title, "", &links) {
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
        if self.show_add {
            if self.add_focus_req && !add_in_window() {
                // Focus lands without any click (hit-test independent).
                self.add_focus_req = false;
                focus_field(ctx, "add_url");
            }
            // Esc backs out of the menu first, then the dialog (a modal this
            // tall can otherwise be hard to dismiss).
            if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                if self.add_recent_open {
                    self.add_recent_open = false;
                } else {
                    self.show_add = false;
                    self.add_focus_req = false;
                }
            }
            // auto-probe once per URL; a new link starts its own check at
            // once (it waited for the previous link's, whose late answer
            // could land on the new one).
            let settled = {
                let now_url = self.add_url.trim().to_string();
                match &self.probe_wait {
                    Some((u, since)) if *u == now_url => since.elapsed() >= std::time::Duration::from_millis(350),
                    _ => {
                        self.probe_wait = Some((now_url, Instant::now()));
                        ctx.request_repaint_after(std::time::Duration::from_millis(360));
                        false
                    }
                }
            };
            if settled
                && !self.add_url.trim().is_empty()
                && self.add_url.trim() != self.probe_done_for
            {
                // The old link's own file name counts as chosen by the
                // dialog too (a pasted-over link left "EQaa…" as the name).
                let old_auto = (!self.probe_done_for.is_empty()).then(|| filename_from_url(&self.probe_done_for));
                self.probe_done_for = self.add_url.trim().to_string();
                // A new link: the old one's background download goes, and a
                // name the dialog chose itself follows the link.
                self.stop_add_prestart(None);
                if self.add_file.trim().is_empty()
                    || self.add_file == self.add_file_auto
                    || old_auto.as_deref() == Some(self.add_file.as_str())
                {
                    self.add_file = filename_from_url(self.add_url.trim());
                    self.add_file_auto = self.add_file.clone();
                }
                self.start_probe(self.add_url.trim().to_string());
            }
            // collect probe result
            let mut got: Vec<(Option<u64>, Option<String>, Vec<u64>, bool)> = Vec::new();
            if let Some(rx) = self.probe_rx.as_ref() {
                while let Ok(r) = rx.try_recv() {
                    got.push(r);
                }
            }
            for (sz, nm, sides, last) in got {
                // An early message (a YouTube video's title and qualities)
                // leaves the size still being measured.
                if last {
                    self.probing = false;
                    self.probe_size = sz;
                }
                if !sides.is_empty() {
                    self.add_yt_sides = sides;
                }
                if let Some(n) = nm {
                    self.probe_name = Some(n.clone());
                    // The link's own last part ("SyGA5e0zi8M" for a youtu.be
                    // link) is a name the dialog chose itself too: a pasted
                    // YouTube link kept its id instead of the video's title,
                    // even after refresh.
                    let from_link = self.add_file == filename_from_url(self.add_url.trim());
                    if self.add_file.trim().is_empty() || self.add_file == self.add_file_auto || from_link {
                        self.add_file = crate::model::apply_rename_template(
                            &self.rename_template,
                            &n,
                            &self.add_url,
                        );
                        self.add_file_auto = self.add_file.clone();
                    }
                }
                if last {
                    self.maybe_add_prestart();
                }
            }
            // Its own window (like Settings), the owner's choice; ui.json
            // "add_window": false keeps it inside the main window.
            if add_in_window() {
                let adv_h = if self.add_adv { DM_PANEL_H + 14.0 } else { 0.0 };
                let size = egui::vec2(DM_W, DM_H + adv_h);
                // Centred on the main window when it opens; where the user
                // moves it after that.
                let pos = {
                    let mut g = ADD_WIN_POS.lock().unwrap_or_else(|e| e.into_inner());
                    if g.is_none() {
                        let outer = ctx.input(|i| i.viewport().outer_rect).unwrap_or(ctx.screen_rect());
                        *g = Some(outer.center() - size / 2.0);
                    }
                    g.unwrap_or_default()
                };
                let mut vb = egui::ViewportBuilder::default()
                    .with_title("Add download")
                    .with_app_id(crate::platform::app_id())
                    .with_inner_size(size)
                    .with_position(pos)
                    .with_resizable(false)
                    .with_decorations(false)
                    .with_transparent(true)
                    .with_taskbar(true);
                // Opened hidden and shown once its first frames are drawn:
                // otherwise Windows shows an empty white window for a moment
                // (#29).
                let drawn = ADD_WIN_FRAMES.load(std::sync::atomic::Ordering::Relaxed);
                vb = vb.with_visible(drawn >= 2);
                if drawn < 3 {
                    ADD_WIN_FRAMES.store(drawn + 1, std::sync::atomic::Ordering::Relaxed);
                    ctx.request_repaint();
                }
                if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")) {
                    vb = vb.with_icon(std::sync::Arc::new(icon));
                }
                let main_hits = std::mem::take(&mut self.hits);
                ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("add_download_window"), vb, |wctx, _| {
                    // Its own pointer routing: the window's input, its hits.
                    std::mem::swap(&mut self.man, &mut self.add_man);
                    self.man.begin(wctx);
                    self.hits.clear();
                    if (wctx.zoom_factor() - self.ui_scale).abs() > 0.001 {
                        wctx.set_zoom_factor(self.ui_scale);
                    }
                    if self.add_focus_req {
                        self.add_focus_req = false;
                        focus_field(wctx, "add_url");
                    }
                    if wctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                        if self.add_recent_open {
                            self.add_recent_open = false;
                        } else {
                            self.show_add = false;
                        }
                    }
                    if wctx.input(|i| i.viewport().close_requested()) {
                        self.show_add = false;
                    }
                    self.add_dialog_body(wctx, true);
                    self.process_hits(wctx);
                    std::mem::swap(&mut self.man, &mut self.add_man);
                });
                self.hits = main_hits;
            } else {
                self.add_dialog_body(ctx, false);
            }
        }
        if !self.show_add {
            self.add_recent_open = false;
            self.add_caret = None;
            ADD_WIN_FRAMES.store(0, std::sync::atomic::Ordering::Relaxed);
        }

        // ================= site grabber (P3.1) =================
        if self.show_grabber {
            // Collect finished crawl without holding borrows across UI code.
            let mut got_grab: Option<Result<Vec<crate::grabber::GrabLink>, String>> = None;
            if let Some(rx) = self.grab_rx.as_ref() {
                while let Ok(r) = rx.try_recv() {
                    got_grab = Some(r);
                }
            }
            if let Some(r) = got_grab {
                self.grab_busy = false;
                match r {
                    Ok(links) => {
                        self.grab_sel = vec![true; links.len()];
                        self.grab_notice = if links.is_empty() {
                            "No files found on that page. If it needs a sign-in or loads as you scroll, open it in your browser and try again.".to_string()
                        } else {
                            String::new()
                        };
                        self.grab_results = links;
                    }
                    Err(e) => self.grab_notice = e,
                }
            }
            if self.grab_busy {
                ctx.request_repaint();
            }
            let mut open = self.show_grabber;
            let grab_w = modal_width(ctx, 560.0);
            egui::Window::new("Site Grabber")
                .id(egui::Id::new("grab_modal"))
                .order(egui::Order::Foreground)
                .open(&mut open)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .pivot(egui::Align2::CENTER_CENTER)
                .collapsible(false)
                .resizable(false)
                .default_width(grab_w)
                .min_width(grab_w.min(320.0))
                .max_width(grab_w)
                .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
                .frame(modal_frame())
                .show(ctx, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    let full = ui.available_width();
                    ui.label(egui::RichText::new("Finds the files on a web page: videos, pictures, music, documents. Pages that need a sign-in or load as you scroll (Google Photos, Instagram) work when they are open in your browser.").size(11.5).color(pl().dim));
                    ui.add_space(6.0);
                    // The page and the one button.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let fw = (full - 118.0).max(120.0);
                        let r = mfield(ui, "grab_url", &mut self.grab_url, "https://example.com/gallery", fw);
                        self.hits.push((HitKind::Field("grab_url"), r));
                        let r = mbutton(ui, &self.man, if self.grab_busy { "Looking…" } else { "Find files" }, 110.0, 34.0, self.grab_results.is_empty());
                        if !self.grab_busy {
                            self.hits.push((HitKind::Btn(ButtonId::GrabStart), r));
                        }
                    });
                    // Extra options, closed by default.
                    let r = mcheck(ui, &self.man, "More options", self.grab_more);
                    self.hits.push((HitKind::Btn(ButtonId::GrabMore), r));
                    if self.grab_more {
                        egui::Frame::new()
                            .fill(pl().surface)
                            .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 6.0;
                                let inner = ui.available_width();
                                msection(ui, "OTHER FILE TYPES");
                                let r = mfield(ui, "grab_exts", &mut self.grab_exts, "e.g. srt, torrent (the usual types are always found)", inner);
                                self.hits.push((HitKind::Field("grab_exts"), r));
                                ui.add_space(2.0);
                                let r = mcheck(ui, &self.man, "Also look in pages it links to (same site)", self.grab_depth);
                                self.hits.push((HitKind::Check(CheckId::GrabDepth), r));
                                if self.grab_depth {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        ui.add_space(26.0);
                                        ui.label(egui::RichText::new("Levels deep").size(12.0).color(pl().txt));
                                        let r = mbutton(ui, &self.man, "−", 28.0, 26.0, false);
                                        self.hits.push((HitKind::Btn(ButtonId::GrabLevelsDown), r));
                                        ui.label(egui::RichText::new(self.grab_levels.to_string()).size(12.5).strong().color(pl().txt));
                                        let r = mbutton(ui, &self.man, "+", 28.0, 26.0, false);
                                        self.hits.push((HitKind::Btn(ButtonId::GrabLevelsUp), r));
                                    });
                                    ui.horizontal(|ui| {
                                        ui.add_space(26.0);
                                        let r = mcheck(ui, &self.man, "Stay inside the start page's folder", self.grab_stay);
                                        self.hits.push((HitKind::Check(CheckId::GrabStay), r));
                                    });
                                }
                                ui.add_space(2.0);
                                msection(ui, "SAVED PAGES");
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let mut load: Option<crate::model::GrabProject> = None;
                                    let mut delete: Option<usize> = None;
                                    egui::ComboBox::from_id_salt("grab_projects")
                                        .width(150.0)
                                        .selected_text(if self.grab_projects.is_empty() { "None saved" } else { "Open a saved page…" })
                                        .show_ui(ui, |ui| {
                                            for (i, p) in self.grab_projects.iter().enumerate() {
                                                ui.horizontal(|ui| {
                                                    if ui.selectable_label(false, &p.name).on_hover_text(&p.url).clicked() {
                                                        load = Some(p.clone());
                                                    }
                                                    if ui.small_button("✕").on_hover_text("Delete this one").clicked() {
                                                        delete = Some(i);
                                                    }
                                                });
                                            }
                                        });
                                    let name_w = (ui.available_width() - 90.0).max(100.0);
                                    let r = mfield(ui, "grab_project_name", &mut self.grab_project_name, "Name", name_w);
                                    self.hits.push((HitKind::Field("grab_project_name"), r));
                                    let r = mbutton(ui, &self.man, "Save", 80.0, 32.0, false);
                                    self.hits.push((HitKind::Btn(ButtonId::GrabSave), r));
                                    if let Some(p) = load {
                                        self.grab_url = p.url;
                                        self.grab_exts = p.exts;
                                        self.grab_depth = p.follow;
                                        self.grab_levels = p.levels.clamp(1, 5);
                                        self.grab_stay = p.stay;
                                        self.grab_project_name = p.name.clone();
                                        self.grab_notice = format!("Loaded \"{}\" - press Find files.", p.name);
                                    }
                                    if let Some(i) = delete {
                                        self.grab_projects.remove(i);
                                        crate::model::save_grab_projects(&self.grab_projects);
                                    }
                                });
                            });
                    }
                    if !self.grab_notice.is_empty() {
                        ui.add_space(2.0);
                        ui.label(egui::RichText::new(&self.grab_notice).size(11.5).color(pl().notice));
                    }
                    // Results: type filter with counts, a tick list.
                    if self.grab_busy || !self.grab_results.is_empty() {
                        ui.add_space(4.0);
                        egui::Frame::new()
                            .fill(pl().surface)
                            .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                            .corner_radius(8.0)
                            .inner_margin(egui::Margin::symmetric(10, 8))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                if self.grab_busy {
                                    ui.horizontal(|ui| {
                                        ui.spinner();
                                        ui.label(egui::RichText::new("Reading the page (and your browser's copy, if it is open there)…").size(12.0).color(pl().txt));
                                    });
                                    return;
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                    let total = self.grab_results.len();
                                    let r = mchip(ui, &self.man, &format!("All  {total}"), self.grab_preset == 0);
                                    self.hits.push((HitKind::Btn(ButtonId::GrabPresetPick(0)), r));
                                    for (k, (key, label)) in crate::grabber::KINDS.iter().enumerate() {
                                        let n = self.grab_results.iter().filter(|l| l.kind == *key).count();
                                        if n == 0 {
                                            continue;
                                        }
                                        let r = mchip(ui, &self.man, &format!("{label}  {n}"), self.grab_preset == k + 1);
                                        self.hits.push((HitKind::Btn(ButtonId::GrabPresetPick(k as u8 + 1)), r));
                                    }
                                });
                                ui.add_space(6.0);
                                let shown = self.grab_shown();
                                let on = shown.iter().filter(|&&i| self.grab_sel.get(i).copied().unwrap_or(false)).count();
                                let r = mcheck(ui, &self.man, &format!("Select all   ({on} of {} ticked)", shown.len()), on == shown.len() && on > 0);
                                self.hits.push((HitKind::Btn(ButtonId::GrabAll), r));
                                let mut seen_kind: std::collections::HashMap<&str, usize> = Default::default();
                                egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 1.0;
                                    let clip = ui.clip_rect();
                                    for &i in shown.iter().take(800) {
                                        let l = &self.grab_results[i];
                                        let nth = {
                                            let e = seen_kind.entry(l.kind.as_str()).or_insert(0);
                                            *e += 1;
                                            *e
                                        };
                                        let kind_word = crate::grabber::KINDS.iter().find(|k| k.0 == l.kind).map_or("File", |k| k.1.trim_end_matches('s'));
                                        let name = if l.name.is_empty() { format!("{kind_word} {nth}") } else { l.name.clone() };
                                        let host = url::Url::parse(&l.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                                        let tail = if l.note.is_empty() { host } else { format!("{}  ·  {host}", l.note) };
                                        let r = mcheck(ui, &self.man, &format!("{name}     {tail}"), self.grab_sel.get(i).copied().unwrap_or(false));
                                        if clip.intersects(r) {
                                            self.hits.push((HitKind::Btn(ButtonId::GrabRow(i as u16)), r.intersect(clip)));
                                        }
                                    }
                                    if shown.len() > 800 {
                                        ui.label(egui::RichText::new(format!("…and {} more (all are downloaded with Select all)", shown.len() - 800)).size(11.0).color(pl().dim));
                                    }
                                });
                            });
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        if !self.grab_results.is_empty() && !self.grab_busy {
                            let shown = self.grab_shown();
                            let on = shown.iter().filter(|&&i| self.grab_sel.get(i).copied().unwrap_or(false)).count();
                            let r = mbutton(ui, &self.man, &format!("Download selected ({on})"), 190.0, 34.0, true);
                            self.hits.push((HitKind::Btn(ButtonId::GrabQueue), r));
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let r = mbutton(ui, &self.man, "Close", 90.0, 34.0, false);
                            self.hits.push((HitKind::Btn(ButtonId::GrabClose), r));
                        });
                    });
                });
            self.show_grabber = open && self.show_grabber;
        }

        if self.zip_pick.is_some() {
            let mut open = true;
            let mut fetch = false;
            let p = self.zip_pick.as_mut().unwrap();
            egui::Window::new(format!("ZIP contents - {}", p.name))
                .open(&mut open)
                .collapsible(false)
                .default_width(560.0)
                .show(ctx, |ui| {
                    ui.label(&p.status);
                    if !p.entries.is_empty() {
                        ui.horizontal(|ui| {
                            if ui.button("All").clicked() {
                                p.entries.iter_mut().for_each(|(e, on)| *on = e.can_extract());
                            }
                            if ui.button("None").clicked() {
                                p.entries.iter_mut().for_each(|(_, on)| *on = false);
                            }
                            let (n, bytes) = p.entries.iter().filter(|(_, on)| *on).fold((0, 0u64), |a, (e, _)| (a.0 + 1, a.1 + e.compressed_size));
                            ui.label(format!("{n} picked, {} to fetch", format_bytes(bytes)));
                        });
                        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                            for (e, on) in p.entries.iter_mut() {
                                ui.add_enabled_ui(e.can_extract(), |ui| {
                                    ui.checkbox(on, format!("{}   ({})", e.name, format_bytes(e.size)));
                                });
                            }
                        });
                        ui.label(format!("Saved to: {}", p.out_dir.display()));
                        ui.add_enabled_ui(!p.busy, |ui| {
                            if ui.button("Download picked files").clicked() {
                                fetch = true;
                            }
                        });
                    }
                });
            if fetch {
                self.zip_fetch_selected();
            }
            if !open {
                self.zip_pick = None;
            }
        }

        if self.show_queues {
            let mut open = true;
            let n_items = self.downloads.len();
            let n_active = self.tasks.len();
            let sched_fired = self.scheduler_started;
            let log: Vec<String> = self.log.iter().rev().take(60).cloned().collect();
            let q_w = modal_width(ctx, 540.0);
            egui::Window::new("Queues")
                .id(egui::Id::new("queues_modal"))
                .order(egui::Order::Foreground)
                .open(&mut open)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .pivot(egui::Align2::CENTER_CENTER)
                .collapsible(false)
                .resizable(false)
                .default_width(q_w)
                .min_width(q_w.min(320.0))
                .max_width(q_w)
                .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
                .frame(modal_frame())
                .show(ctx, |ui| {
                // The Next-up list grows the body past a short window;
                // scroll the body and keep the Close button on screen.
                let body_max =
                    (ctx.screen_rect().height() * 0.86 - 120.0).clamp(180.0, 760.0);
                egui::ScrollArea::vertical()
                    .max_height(body_max)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                    // ---- named queues (IDM: several queues) ----
                    ui.horizontal_wrapped(|ui| {
                        // One height for the tabs, the name box and the button
                        // (issue #10: the box stood taller than its row).
                        const ROW_H: f32 = 26.0;
                        let tab = |ui: &mut egui::Ui, on: bool, text: String| {
                            ui.add(egui::Button::selectable(on, text).min_size(egui::vec2(0.0, ROW_H)))
                        };
                        if tab(ui, self.queue_sel == 0, "Main".to_owned()).clicked() {
                            self.queue_sel = 0;
                        }
                        for i in 0..self.queues.len() {
                            let label = format!("{}{}", self.queues[i].name, if self.queues[i].running { " ▶" } else { "" });
                            if tab(ui, self.queue_sel == i + 1, label).clicked() {
                                self.queue_sel = i + 1;
                            }
                        }
                        ui.add(
                            egui::TextEdit::singleline(&mut self.queue_new_name)
                                .hint_text("new queue name")
                                .desired_width(140.0)
                                .min_size(egui::vec2(140.0, ROW_H))
                                .vertical_align(egui::Align::Center)
                                .margin(egui::Margin::symmetric(8, 0)),
                        );
                        let name = self.queue_new_name.trim().to_string();
                        if ui.add(egui::Button::new("Add queue").min_size(egui::vec2(0.0, ROW_H))).clicked() && !name.is_empty() && name != "Main" && !self.queues.iter().any(|q| q.name == name) {
                            self.queues.push(crate::model::QueueDef { name, max: 2, ..Default::default() });
                            self.queue_sel = self.queues.len();
                            self.queue_new_name.clear();
                            self.save_ui_state();
                        }
                    });
                    ui.separator();
                    if self.queue_sel > 0 && self.queue_sel <= self.queues.len() {
                        let i = self.queue_sel - 1;
                        let mut changed = false;
                        let mut delete = false;
                        let mut toggle: Option<bool> = None;
                        {
                            let q = &mut self.queues[i];
                            let members = self.downloads.iter().filter(|d| d.queue == q.name).count();
                            ui.label(format!("Queue {}: {members} item(s){}", q.name, if q.running { ", running" } else { "" }));
                            ui.horizontal(|ui| {
                                if ui.button(if q.running { "Stop this queue" } else { "Start this queue" }).clicked() {
                                    toggle = Some(!q.running);
                                }
                                if ui.button("Delete queue").clicked() {
                                    delete = true;
                                }
                            });
                            ui.horizontal(|ui| {
                                ui.label("Downloads at the same time:");
                                changed |= ui.add(egui::DragValue::new(&mut q.max).range(1..=16)).changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label("Start at (HH:MM):");
                                changed |= ui.add(egui::TextEdit::singleline(&mut q.start_at).desired_width(60.0)).changed();
                                ui.label("Stop at:");
                                changed |= ui.add(egui::TextEdit::singleline(&mut q.stop_at).desired_width(60.0)).changed();
                            });
                            ui.horizontal(|ui| {
                                ui.label("Check finished files for newer versions every");
                                changed |= ui.add(egui::DragValue::new(&mut q.sync_hours).range(0..=720)).changed();
                                ui.label("hours (0 = never)");
                            });
                            ui.small("Move rows here with right-click → Move to queue.");
                        }
                        if let Some(run) = toggle {
                            if run {
                                self.queues[i].running = true;
                                self.fill_next();
                            } else {
                                self.stop_named_queue(i);
                            }
                        }
                        if delete {
                            let name = self.queues[i].name.clone();
                            self.stop_named_queue(i);
                            for d in self.downloads.iter_mut().filter(|d| d.queue == name) {
                                d.queue.clear();
                            }
                            self.queues.remove(i);
                            self.queue_sel = 0;
                            changed = true;
                            self.save_queue();
                        }
                        if changed {
                            self.save_ui_state();
                        }
                    } else {
                    ui.label(format!("{n_items} item(s) in queue, {n_active} active."));
                    ui.horizontal(|ui| {
                        let r = mbutton(ui, &self.man, "Start Queue", 130.0, 32.0, false);
                        self.hits.push((HitKind::Btn(ButtonId::QStart), r));
                        let r = mbutton(ui, &self.man, "Stop Queue", 130.0, 32.0, false);
                        self.hits.push((HitKind::Btn(ButtonId::QStop), r));
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "Max simultaneous downloads: {}",
                            self.max_concurrent
                        ))
                        .color(pl().dim),
                    );
                    let r = mslider(
                        ui,
                        &self.man,
                        "",
                        1.0,
                        16.0,
                        self.slider_get(SliderId::QMax),
                        false,
                    );
                    self.hits.push((
                        HitKind::Slider(SliderId::QMax, 1.0, 16.0, false),
                        r,
                    ));
                    // Queue v2: live ordering. The list is exactly the pump's
                    // start order (priority, then oldest first).
                    ui.separator();
                    ui.label(
                        egui::RichText::new("Next up — the first row starts first")
                            .color(pl().dim),
                    );
                    let order = self.queued_order();
                    if order.is_empty() {
                        ui.small("Nothing waiting — every row is running or finished.");
                    } else {
                        egui::ScrollArea::vertical()
                            .max_height(132.0)
                            .show(ui, |ui| {
                                let mut row_rects: Vec<(u64, egui::Rect)> = Vec::new();
                                for (i, id) in order.iter().take(24).enumerate() {
                                    let row = self.downloads.iter().find(|d| d.id == *id);
                                    let mut name = row
                                        .map(|d| d.filename.clone())
                                        .unwrap_or_else(|| format!("#{id}"));
                                    if name.chars().count() > 42 {
                                        name = name.chars().take(41).collect::<String>() + "…";
                                    }
                                    let at = row.map(|d| d.start_at.clone()).unwrap_or_default();
                                    let dragging_this = self.qdrag.is_some_and(|(d, _)| d == *id);
                                    let hr = ui.horizontal(|ui| {
                                        // A grip: rows can be dragged to a new place.
                                        ui.label(egui::RichText::new("\u{e945}").font(crate::fonts::icon(14.0)).color(pl().dim));
                                        let when = if at.is_empty() {
                                            String::new()
                                        } else {
                                            format!("  (at {at})")
                                        };
                                        ui.label(
                                            egui::RichText::new(format!("{}. {name}{when}", i + 1))
                                                .size(11.0),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                let r = mbutton(ui, &self.man, "Down", 40.0, 22.0, false);
                                                self.hits.push((HitKind::QMove(*id, 1), r));
                                                let r = mbutton(ui, &self.man, "Up", 32.0, 22.0, false);
                                                self.hits.push((HitKind::QMove(*id, -1), r));
                                            },
                                        );
                                    });
                                    if dragging_this {
                                        ui.painter().rect_filled(hr.response.rect, 4.0, pl().sel_bg.gamma_multiply(0.6));
                                    }
                                    row_rects.push((*id, hr.response.rect));
                                }
                                self.queue_drag(ui, &row_rects);
                            });
                    }
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label("When queue finishes:");
                        let cur = match self.finish_action.as_str() {
                            "shutdown" => "Shut down",
                            "sleep" => "Sleep",
                            "hibernate" => "Hibernate",
                            "exit" => "Exit Download Craft",
                            _ => "Do nothing",
                        };
                        let g = ui.painter().layout_no_wrap(
                            cur.to_string(),
                            egui::FontId::proportional(12.5),
                            pl().txt,
                        );
                        let (r, _) = ui.allocate_exact_size(
                            egui::vec2((g.size().x + 40.0).max(140.0), 28.0),
                            egui::Sense::hover(),
                        );
                        if self.man.hover(&r) {
                            ui.painter().rect_filled(r, 6.0, pl().surface_lt);
                        }
                        ui.painter().rect_stroke(
                            r,
                            6.0,
                            egui::Stroke::new(1.0_f32, pl().modal_bd),
                            egui::StrokeKind::Inside,
                        );
                        ui.painter().galley(
                            egui::pos2(r.min.x + 10.0, r.center().y - g.size().y / 2.0),
                            g,
                            pl().txt,
                        );
                        // dropdown arrow
                        dm_icon(
                            ui.painter(),
                            egui::Rect::from_center_size(egui::pos2(r.max.x - 14.0, r.center().y), egui::Vec2::splat(10.0)),
                            DmIcon::Chevron,
                            pl().dim,
                            2.0,
                        );
                        self.hits.push((HitKind::ComboAnchor, r));
                    });
                    ui.separator();
                    let r = mcheck(
                        ui,
                        &self.man,
                        "Start queue automatically at (HH:MM):",
                        self.scheduler_enabled,
                    );
                    self.hits.push((HitKind::Check(CheckId::SchedOn), r));
                    let before = self.scheduler_time.clone();
                    let r = mtext(ui, "sched_time", &mut self.scheduler_time, "HH:MM", 90.0, false);
                    self.hits.push((HitKind::Field("sched_time"), r));
                    if self.scheduler_time != before && parse_hhmm(&self.scheduler_time).is_some() {
                        crate::model::ui_pref_set_str("scheduler_time", self.scheduler_time.trim());
                    }
                    let r = mcheck(
                        ui,
                        &self.man,
                        "Wake the computer from sleep to start it",
                        self.scheduler_wake,
                    );
                    self.hits.push((HitKind::Check(CheckId::SchedWake), r));
                    if !sched_fired {
                        ui.small("Waiting for scheduled time…");
                    } else {
                        ui.small("Scheduler already fired this session.");
                        let r = mbutton(ui, &self.man, "Reset Scheduler", 140.0, 30.0, false);
                        self.hits.push((HitKind::Btn(ButtonId::QSchedReset), r));
                    }
                    }
                    ui.separator();
                    ui.collapsing("Log", |ui| {
                        egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                            for line in &log {
                                ui.monospace(line);
                            }
                        });
                    });
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.with_layout(
                        egui::Layout::right_to_left(egui::Align::Center),
                        |ui| {
                            let r = mbutton(ui, &self.man, "Close", 110.0, 36.0, false);
                            self.hits.push((HitKind::Btn(ButtonId::QClose), r));
                        },
                    );
                });
            });
            let was_open = self.show_queues;
            self.show_queues = open;
            if was_open && !open {
                self.save_ui_state();
            }
        }

        self.draw_refresh_dialog(ctx);
        if let Some(did) = self.details_id {
            let snap = self.downloads.iter().find(|d| d.id == did).cloned();
            match snap {
                None => self.details_id = None,
                Some(item) => {
                    let active = self.tasks.contains_key(&did);
                    let paused = matches!(item.status, Status::Paused);
                    let finished = matches!(item.status, Status::Completed);
                    let pct = (item.progress() * 100.0).clamp(0.0, 100.0);
                    // Editing buffers: `item` is this frame's snapshot, so the
                    // inputs edit locals that are written back after the UI.
                    if self.det_for != Some(did) {
                        self.det_for = Some(did);
                        self.det_sum = item.checksum_sha256.clone();
                        self.det_more = false;
                    }
                    // A finished file shows only what people use: where it
                    // is (Move), its address, the page it came from, Open
                    // and Open folder. "More details" shows the rest.
                    let more = !finished || self.det_more;
                    let mut desc = item.description.clone();
                    let mut user = item.username.clone();
                    let mut pass = item.password.clone();
                    if self.det_start_draft.0 != item.id {
                        self.det_start_draft = (item.id, item.start_at.clone());
                    }
                    let mut start_at = self.det_start_draft.1.clone();
                    let mut sum = self.det_sum.clone();
                    let mut referer = item.referer.clone();

                    let det_w = modal_width(ctx, DP_W);
                    let mut open = true;

                    egui::Window::new("details_modal")
                        .id(egui::Id::new("details_modal"))
                        .order(egui::Order::Foreground)
                        .open(&mut open)
                        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                        .pivot(egui::Align2::CENTER_CENTER)
                        .title_bar(false)
                        .collapsible(false)
                        .resizable(false)
                        .default_width(det_w)
                        .min_width(det_w.min(320.0))
                        .max_width(det_w)
                        .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
                        .frame(
                            egui::Frame::new()
                                .fill(pl().modal_bg)
                                .stroke(egui::Stroke::new(1.0_f32, pl().modal_bd))
                                .corner_radius(12.0)
                                .inner_margin(egui::Margin::ZERO),
                        )
                        .show(ctx, |ui| {
                            ui.set_width(det_w);
                            // The dialog is a card: no window item spacing
                            // between the header, the content and the bar.
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // ---- title bar: file badge · name · close ----
                            let (bar, _) = ui.allocate_exact_size(
                                egui::vec2(det_w, 40.0),
                                egui::Sense::hover(),
                            );
                            let p = ui.painter().clone();
                            p.line_segment(
                                [
                                    egui::pos2(bar.min.x, bar.max.y - 0.5),
                                    egui::pos2(bar.max.x, bar.max.y - 0.5),
                                ],
                                egui::Stroke::new(1.0_f32, pl().modal_bd),
                            );
                            p.stext(
                                egui::pos2(bar.min.x + 22.0, bar.center().y),
                                egui::Align2::CENTER_CENTER,
                                file_icon(crate::model::category_of(&item.filename)).to_string(),
                                crate::fonts::icon(16.0),
                                pl().warning,
                            );
                            let close_r = egui::Rect::from_center_size(
                                egui::pos2(bar.max.x - 21.5, bar.center().y),
                                egui::vec2(25.0, 25.0),
                            );
                            let close_hover = self.man.hover(&close_r);
                            if close_hover {
                                p.rect_filled(close_r, 6.0, pl().surface_lt);
                            }
                            p.stext(
                                close_r.center(),
                                egui::Align2::CENTER_CENTER,
                                "\u{e5cd}".to_string(),
                                crate::fonts::icon(14.0),
                                if close_hover { pl().txt } else { pl().dim },
                            );
                            self.hits.push((HitKind::Btn(ButtonId::DClose), close_r));
                            // Filename between icon and X, elided on overflow.
                            // Drawn through the shaper so a Bangla caption name
                            // keeps its conjuncts and matra order.
                            let title_l = bar.min.x + 40.0;
                            let title_w = (close_r.min.x - 8.0 - title_l).max(40.0);
                            let shown = truncate_to_width(
                                &p,
                                &item.filename,
                                crate::fonts::semi(12.0),
                                pl().txt,
                                title_w,
                            );
                            crate::shaped::draw(
                                &p,
                                egui::pos2(title_l, bar.center().y),
                                egui::Align2::LEFT_CENTER,
                                &shown,
                                crate::fonts::semi(12.0),
                                pl().txt,
                            );

                            // ---- content (mock `.dlg-body`) ----
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 13,
                                    right: 13,
                                    top: 9,
                                    bottom: 10,
                                })
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    let row_w = det_w - 26.0;
                                    ui.set_width(row_w);
                                    let soft = mix(pl().modal_bg, pl().modal_bd, 0.45);

                                    let (status_txt, status_col) = match &item.status {
                                        Status::Queued => ("Queued".to_string(), pl().dim),
                                        Status::Downloading => (
                                            if item.downloaded_bytes == 0 {
                                                "Connecting…".to_string()
                                            } else {
                                                "Downloading".to_string()
                                            },
                                            pl().primary,
                                        ),
                                        Status::Paused => ("Paused".to_string(), pl().warning),
                                        Status::Completed => ("Complete".to_string(), pl().success),
                                        Status::Failed(_) => ("Failed".to_string(), pl().error),
                                    };

                                    // ---- meta strip: Type | Status | Size ----
                                    let (strip, _) = ui.allocate_exact_size(
                                        egui::vec2(row_w, 48.0),
                                        egui::Sense::hover(),
                                    );
                                    {
                                        let p = ui.painter();
                                        p.rect(
                                            strip,
                                            8.0,
                                            pl().surface,
                                            egui::Stroke::new(1.0_f32, soft),
                                            egui::StrokeKind::Inside,
                                        );
                                        let fr = [1.5_f32, 0.95, 1.0];
                                        let sum_fr: f32 = fr.iter().sum();
                                        let mut cx = strip.min.x;
                                        for i in 0..3 {
                                            let cw = row_w * fr[i] / sum_fr;
                                            if i > 0 {
                                                p.line_segment(
                                                    [
                                                        egui::pos2(cx, strip.min.y + 6.0),
                                                        egui::pos2(cx, strip.max.y - 6.0),
                                                    ],
                                                    egui::Stroke::new(1.0_f32, soft),
                                                );
                                            }
                                            let tx = cx + 11.0;
                                            let tw = (cw - 22.0).max(10.0);
                                            p.stext(
                                                egui::pos2(tx, strip.min.y + 5.0),
                                                egui::Align2::LEFT_TOP,
                                                ["TYPE", "STATUS", "SIZE"][i],
                                                crate::fonts::reg(8.0),
                                                pl().dim,
                                            );
                                            let vy = strip.min.y + 17.0;
                                            match i {
                                                0 => {
                                                    let tv = truncate_to_width(
                                                        p,
                                                        &dp_type_label(&item.filename),
                                                        crate::fonts::reg(11.0),
                                                        pl().txt,
                                                        tw,
                                                    );
                                                    p.stext(
                                                        egui::pos2(tx, vy),
                                                        egui::Align2::LEFT_TOP,
                                                        tv,
                                                        crate::fonts::reg(11.0),
                                                        pl().txt,
                                                    );
                                                }
                                                1 => {
                                                    p.circle_filled(
                                                        egui::pos2(tx + 2.5, vy + 5.5),
                                                        2.5,
                                                        status_col,
                                                    );
                                                    let sv = truncate_to_width(
                                                        p,
                                                        &status_txt,
                                                        crate::fonts::reg(11.0),
                                                        status_col,
                                                        (tw - 10.0).max(10.0),
                                                    );
                                                    p.stext(
                                                        egui::pos2(tx + 10.0, vy),
                                                        egui::Align2::LEFT_TOP,
                                                        sv,
                                                        crate::fonts::reg(11.0),
                                                        status_col,
                                                    );
                                                }
                                                _ => {
                                                    let raw = match item.total_bytes {
                                                        Some(t) if t > 0 => t,
                                                        _ => item.downloaded_bytes,
                                                    };
                                                    p.stext(
                                                        egui::pos2(tx, vy),
                                                        egui::Align2::LEFT_TOP,
                                                        format_bytes(raw),
                                                        crate::fonts::reg(11.0),
                                                        pl().txt,
                                                    );
                                                    p.stext(
                                                        egui::pos2(tx, vy + 14.0),
                                                        egui::Align2::LEFT_TOP,
                                                        format!("{} bytes", thousands(raw)),
                                                        crate::fonts::reg(8.5),
                                                        pl().dim,
                                                    );
                                                }
                                            }
                                            cx += cw;
                                        }
                                    }

                                    // Live progress for anything not finished:
                                    // one slim bar plus a summary line under the
                                    // meta strip (the concept has no room for a
                                    // second dialog).
                                    if !finished {
                                        ui.add_space(8.0);
                                        let (br, _) = ui.allocate_exact_size(
                                            egui::vec2(row_w, 4.0),
                                            egui::Sense::hover(),
                                        );
                                        let pb = ui.painter();
                                        pb.rect_filled(br, 2.0, pl().track);
                                        let fill = br.width() * smooth_frac(ui.ctx(), item.id, item.progress() as f32);
                                        if fill > 0.5 {
                                            pb.rect_filled(
                                                egui::Rect::from_min_size(
                                                    br.min,
                                                    egui::vec2(fill, br.height()),
                                                ),
                                                2.0,
                                                pl().primary,
                                            );
                                        }
                                        let eta = format_eta(&item);
                                        let mut bits = vec![format!("{pct}%")];
                                        if item.speed_bps > 1.0 {
                                            bits.push(format_speed(item.speed_bps));
                                        }
                                        if eta != "-" {
                                            bits.push(format!("{eta} left"));
                                        }
                                        ui.add_space(3.0);
                                        dp_value(ui, &bits.join("  ·  "), pl().dim, 10.0, row_w);
                                        ui.add_space(3.0);
                                    } else {
                                        ui.add_space(8.0);
                                    }

                                    // ---- Save to + Move ----
                                    let dest = item.dest_path();
                                    let exists = dest.exists();
                                    let shown = if exists {
                                        dest.to_string_lossy().to_string()
                                    } else if finished {
                                        "The file has been moved.".to_string()
                                    } else {
                                        item.save_dir.clone()
                                    };
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, if finished { "Saved in" } else { "Save to" });
                                        if finished {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let r = dp_small(ui, &self.man, "Move", 56.0);
                                                    self.hits.push((HitKind::Btn(ButtonId::DMove), r));
                                                    let w = ui.available_width();
                                                    dp_value(ui, &shown, pl().dim, 9.5, w);
                                                },
                                            );
                                        } else {
                                            let w = ui.available_width();
                                            dp_value(ui, &shown, pl().dim, 9.5, w);
                                        }
                                    });
                                    ui.add_space(4.0);

                                    // ---- Address (media URL) + copy ----
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "Address");
                                        let text_w = (ui.available_width() - 30.0).max(40.0);
                                        dp_value(ui, &item.url, pl().primary, 9.5, text_w);
                                        let r = dp_icon(ui, &self.man, MI_COPY);
                                        self.hits.push((HitKind::Btn(ButtonId::DCopyAddr), r));
                                    });
                                    if more {
                                        ui.add_space(5.0);
                                        dp_rule_soft(ui, soft);
                                        ui.add_space(5.0);
                                    } else {
                                        ui.add_space(4.0);
                                    }

                                    // ---- Description (live note) ----
                                    if more {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "Description");
                                        let w = ui.available_width();
                                        let r = dp_input(ui, "det_desc", &mut desc, "Add a note", w, false, false);
                                        self.hits.push((HitKind::Field("det_desc"), r));
                                    });
                                    ui.add_space(4.0);
                                    }

                                    // ---- Start at + clock (Queue v2: start
                                    // this row no earlier than HH:MM; blank =
                                    // as soon as a slot is free) ----
                                    if !finished {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "Start at");
                                        let w = (ui.available_width() - 30.0).max(40.0);
                                        let r = dp_input(
                                            ui,
                                            "det_start",
                                            &mut start_at,
                                            "HH:MM (blank = now)",
                                            w,
                                            false,
                                            false,
                                        );
                                        self.hits.push((HitKind::Field("det_start"), r));
                                        dp_icon(ui, &self.man, MI_SCHEDULE);
                                    });
                                    if !start_at.trim().is_empty()
                                        && crate::model::parse_hhmm(&start_at).is_none()
                                    {
                                        ui.add_space(2.0);
                                        dp_value(
                                            ui,
                                            "Use HH:MM (24-hour), e.g. 23:30.",
                                            pl().error,
                                            10.0,
                                            row_w,
                                        );
                                    }
                                    ui.add_space(4.0);
                                    }

                                    // ---- Web page + Referer ----
                                    let web = page_url_of(&item.page());
                                    if finished && !web.is_empty() {
                                        // One row like Address: the page it
                                        // came from, copy beside it.
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            dp_lbl(ui, "From page");
                                            let text_w = (ui.available_width() - 30.0).max(40.0);
                                            dp_value(ui, &web, pl().primary, 9.5, text_w);
                                            let r = dp_icon(ui, &self.man, MI_COPY);
                                            self.hits.push((HitKind::Btn(ButtonId::DCopyPage), r));
                                        });
                                        ui.add_space(4.0);
                                    } else if !web.is_empty() {
                                        dp_value(
                                            ui,
                                            "The web page from which this file was obtained:",
                                            pl().dim,
                                            9.5,
                                            row_w,
                                        );
                                        ui.add_space(2.0);
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            let text_w = (ui.available_width() - 26.0).max(40.0);
                                            dp_value(ui, &web, pl().primary, 10.5, text_w);
                                            let r = dp_icon(ui, &self.man, MI_COPY);
                                            self.hits.push((HitKind::Btn(ButtonId::DCopyPage), r));
                                        });
                                        ui.add_space(7.0);
                                    }
                                    if more {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "Referer");
                                        let w = ui.available_width();
                                        let r = dp_input(
                                            ui,
                                            "det_ref",
                                            &mut referer,
                                            "https://… (empty = none)",
                                            w,
                                            false,
                                            false,
                                        );
                                        self.hits.push((HitKind::Field("det_ref"), r));
                                    });
                                    ui.add_space(4.0);
                                    }

                                    // ---- Integrity + Verify ----
                                    if more && (finished || !item.checksum_sha256.trim().is_empty()) {
                                        ui.horizontal(|ui| {
                                            ui.spacing_mut().item_spacing.x = 10.0;
                                            dp_lbl(ui, "Integrity");
                                            if finished {
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        let vr = dp_small(ui, &self.man, "Verify", 62.0);
                                                        self.hits.push((
                                                            HitKind::Btn(ButtonId::DVerify),
                                                            vr,
                                                        ));
                                                        let w = ui.available_width();
                                                        let r = dp_input(
                                                            ui,
                                                            "det_sum",
                                                            &mut sum,
                                                            "SHA-256 (optional)",
                                                            w,
                                                            false,
                                                            false,
                                                        );
                                                        self.hits.push((HitKind::Field("det_sum"), r));
                                                    },
                                                );
                                            } else {
                                                let w = ui.available_width();
                                                let r = dp_input(
                                                    ui,
                                                    "det_sum",
                                                    &mut sum,
                                                    "SHA-256 (optional)",
                                                    w,
                                                    false,
                                                    false,
                                                );
                                                self.hits.push((HitKind::Field("det_sum"), r));
                                            }
                                        });
                                        let norm = crate::model::normalize_sha256(&sum);
                                        if !sum.trim().is_empty()
                                            && !crate::model::is_valid_sha256(&norm)
                                        {
                                            ui.add_space(2.0);
                                            dp_value(
                                                ui,
                                                "Invalid SHA-256 — 64 hex characters expected.",
                                                pl().error,
                                                10.0,
                                                row_w,
                                            );
                                        }
                                        ui.add_space(4.0);
                                    }

                                    if more {
                                    dp_rule_soft(ui, soft);
                                    ui.add_space(5.0);

                                    // ---- Login + Password side by side ----
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let half = ((row_w - 8.0) / 2.0).max(60.0);
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(half, DP_ROW_H),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                ui.add(egui::Label::new(
                                                    egui::RichText::new("Login")
                                                        .font(crate::fonts::reg(10.5))
                                                        .color(pl().dim),
                                                ));
                                                let w = ui.available_width();
                                                let r = dp_input(
                                                    ui, "det_user", &mut user, "", w, false, false,
                                                );
                                                self.hits.push((HitKind::Field("det_user"), r));
                                            },
                                        );
                                        ui.allocate_ui_with_layout(
                                            egui::vec2(half, DP_ROW_H),
                                            egui::Layout::left_to_right(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 7.0;
                                                ui.add(egui::Label::new(
                                                    egui::RichText::new("Password")
                                                        .font(crate::fonts::reg(10.5))
                                                        .color(pl().dim),
                                                ));
                                                let w = ui.available_width();
                                                let r = dp_input(
                                                    ui, "det_pass", &mut pass, "", w, true, false,
                                                );
                                                self.hits.push((HitKind::Field("det_pass"), r));
                                            },
                                        );
                                    });
                                    }
                                });

                            // ---- bottom bar (mock `.bottom-bar`) ----
                            let (rule, _) = ui.allocate_exact_size(
                                egui::vec2(det_w, 1.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().line_segment(
                                [rule.left_center(), rule.right_center()],
                                egui::Stroke::new(1.0_f32, pl().modal_bd),
                            );
                            egui::Frame::new()
                                .inner_margin(egui::Margin {
                                    left: 13,
                                    right: 13,
                                    top: 9,
                                    bottom: 10,
                                })
                                .show(ui, |ui| {
                                    if finished {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        let r = dp_button(
                                            ui,
                                            &self.man,
                                            if self.det_more { "Less" } else { "More details" },
                                            false,
                                        );
                                        self.hits.push((HitKind::Btn(ButtonId::DMore), r));
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                let r = dp_button(ui, &self.man, "Open", true);
                                                self.hits.push((HitKind::Btn(ButtonId::DOpen), r));
                                                let r = dp_button(ui, &self.man, "Open folder", false);
                                                self.hits.push((HitKind::Btn(ButtonId::DOpenFolder), r));
                                            },
                                        );
                                    });
                                    } else {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 8.0;
                                        if active || paused {
                                            let r = dp_button(
                                                ui,
                                                &self.man,
                                                if paused { "Resume" } else { "Pause" },
                                                false,
                                            );
                                            self.hits.push((HitKind::Btn(ButtonId::DResume), r));
                                        }
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                ui.spacing_mut().item_spacing.x = 8.0;
                                                let r =
                                                    dp_button(ui, &self.man, "OK", true);
                                                self.hits
                                                    .push((HitKind::Btn(ButtonId::DClose), r));
                                                let r =
                                                    dp_button(ui, &self.man, "Open", false);
                                                self.hits
                                                    .push((HitKind::Btn(ButtonId::DOpen), r));
                                            },
                                        );
                                    });
                                    }
                                });
                        });

                    // Persist the live edits (one write per changed field).
                    self.det_start_draft.1 = start_at.clone();
                    let mut dirty = false;
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == did) {
                        if d.description != desc {
                            d.description = desc;
                            dirty = true;
                        }
                        if d.username != user {
                            d.username = user;
                            dirty = true;
                        }
                        if d.password != pass {
                            d.password = pass;
                            dirty = true;
                        }
                        // Bad input never sticks: the previous schedule stays.
                        let next_start = start_at.trim().to_string();
                        if crate::model::parse_hhmm(&next_start).is_some() || next_start.is_empty() {
                            if d.start_at != next_start {
                                d.start_at = next_start;
                                dirty = true;
                            }
                        }
                        let next_ref = referer.trim().to_string();
                        if d.referer != next_ref {
                            d.referer = next_ref;
                            dirty = true;
                        }
                    }
                    self.det_sum = sum;
                    let norm = crate::model::normalize_sha256(&self.det_sum);
                    if norm.is_empty() || crate::model::is_valid_sha256(&norm) {
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == did) {
                            if d.checksum_sha256 != norm {
                                d.checksum_sha256 = norm;
                                dirty = true;
                            }
                        }
                    }
                    if dirty {
                        self.save_queue();
                    }
                    if !open {
                        self.details_id = None;
                        self.det_for = None;
                    }
                }
            }
        }

        if self.show_about {
            // About concept: a fixed 480 px card — centered header, brand row,
            // copy, credit box, update buttons, and a bordered footer. The whole
            // card is painted from its origin so the concept's pixel geometry
            // survives; hits go on the manual table like every other modal.
            let p = pl();
            let ab_w = modal_width(ctx, 480.0);
            let pad = 26.0;
            let body_w = (ab_w - pad * 2.0).max(120.0);
            let soft = mix(p.modal_bg, p.modal_bd, 0.45);
            let accent = p.primary;
            let dark = p.txt.r() > 128;
            let accent_hi = if dark {
                mix(p.primary, egui::Color32::WHITE, 0.18)
            } else {
                mix(p.primary, egui::Color32::BLACK, 0.12)
            };
            let green = p.success;
            let header_h = 46.0;
            let footer_h = 58.0;
            let btn_h = 34.0;

            let f_title = egui::FontId::proportional(13.0);
            let f_name = crate::fonts::semi(18.0);
            let f_tag = crate::fonts::semi(9.0);
            let f_body = egui::FontId::proportional(12.0);
            let f_small = egui::FontId::proportional(10.5);
            let f_ver = egui::FontId::proportional(11.0);
            let f_ver_b = crate::fonts::semi(11.0);
            let mono = egui::FontId::monospace(10.0);

            // Galleys are measured before the window opens so the card's height
            // is known exactly (the concept is a pixel layout, not a flow one).
            let lay = |t: &str, f: egui::FontId, c: egui::Color32, w: f32| {
                ctx.fonts(|fo| fo.layout(t.to_owned(), f, c, w))
            };
            let para = |spans: &[(&str, egui::Color32)]| {
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = body_w;
                for (t, c) in spans {
                    job.append(
                        t,
                        0.0,
                        egui::text::TextFormat {
                            font_id: f_body.clone(),
                            color: *c,
                            line_height: Some(19.8),
                            ..Default::default()
                        },
                    );
                }
                ctx.fonts(|fo| fo.layout_job(job))
            };
            let desc1 = para(&[
                ("A lightweight download manager written in ", p.dim),
                ("Rust + egui", p.txt),
                (
                    ". MIT licensed — free for open-source, closed-source, and commercial use.",
                    p.dim,
                ),
            ]);
            let desc2 = para(&[(
                "Multi-connection segmented downloads, queue, scheduler, browser extension host.",
                p.dim,
            )]);
            let desc3 = para(&[("Interface design inspired by modern download managers.", p.dim)]);
            let credit = {
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = body_w - 13.0 - 14.0 - 9.0 - 13.0;
                job.append(
                    "Icons: Material Icons font (Apache-2.0, © Google). See ",
                    0.0,
                    egui::text::TextFormat {
                        font_id: f_small.clone(),
                        color: p.dm_lbl,
                        line_height: Some(16.3),
                        ..Default::default()
                    },
                );
                job.append(
                    " NOTICE.md ",
                    0.0,
                    egui::text::TextFormat {
                        font_id: mono.clone(),
                        color: p.dm_dim,
                        background: p.dm_card,
                        line_height: Some(16.3),
                        ..Default::default()
                    },
                );
                job.append(
                    ".",
                    0.0,
                    egui::text::TextFormat {
                        font_id: f_small.clone(),
                        color: p.dm_lbl,
                        line_height: Some(16.3),
                        ..Default::default()
                    },
                );
                ctx.fonts(|fo| fo.layout_job(job))
            };
            let g_name = lay("Download Craft", f_name.clone(), p.txt, body_w);
            let g_ver = {
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = body_w;
                for (t, f, c) in [
                    ("Version ", f_ver.clone(), p.dim),
                    (crate::model::APP_VERSION, f_ver_b.clone(), accent_hi),
                    (" — check this to confirm your build.", f_ver.clone(), p.dim),
                ] {
                    job.append(
                        t,
                        0.0,
                        egui::text::TextFormat {
                            font_id: f,
                            color: c,
                            ..Default::default()
                        },
                    );
                }
                ctx.fonts(|fo| fo.layout_job(job))
            };
            let status_g = if self.update_status.trim().is_empty() {
                None
            } else {
                Some(lay(&self.update_status, f_small.clone(), p.dim, body_w))
            };
            let hint_g = if self.update_asset.is_some() && !self.update_restart_ready {
                Some(lay(
                    "Update now downloads the new version, checks it, replaces this copy's files and restarts. Your list and settings stay.",
                    f_small.clone(),
                    p.dm_lbl,
                    body_w,
                ))
            } else {
                None
            };

            let brand_h = g_name.size().y.max(46.0) + 4.0 + g_ver.size().y;
            let credit_h = credit.size().y.max(14.0) + 18.0;
            let mut body_h = 18.0 + brand_h + 16.0 + 1.0 + 14.0;
            body_h += desc1.size().y + 10.0 + desc2.size().y + 10.0 + desc3.size().y + 14.0;
            body_h += credit_h + 14.0 + btn_h;
            if let Some(g) = &status_g {
                body_h += 8.0 + g.size().y;
            }
            if let Some(g) = &hint_g {
                body_h += 8.0 + g.size().y;
            }
            body_h += 16.0;
            // Natural height: the layout is absolute, so clamping it would push
            // the footer over the copy. It is sized to fit the app's smallest
            // window (840x480) instead.
            let ab_h = header_h + body_h + footer_h;

            let mut open = true;
            egui::Window::new("About")
                .id(egui::Id::new("about_modal"))
                .order(egui::Order::Foreground)
                .open(&mut open)
                .title_bar(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .pivot(egui::Align2::CENTER_CENTER)
                .collapsible(false)
                .resizable(false)
                .fixed_size(egui::vec2(ab_w, ab_h))
                .frame(egui::Frame::new().inner_margin(egui::Margin::ZERO))
                .show(ctx, |ui| {
                    // Painting alone leaves the window's used rect empty, which
                    // would anchor a zero-sized area at the screen centre. Claim
                    // the card so the anchor/pivot place it exactly.
                    ui.set_min_size(egui::vec2(ab_w, ab_h));
                    let card = ui.max_rect();
                    let pf = ui.painter().clone();
                    // ---- card: faint top-lit gradient, 1 px border ----
                    crate::dm::dm_gradient(
                        &pf,
                        card,
                        14.0,
                        mix(p.modal_bg, p.primary, 0.05),
                        p.modal_bg,
                    );
                    pf.rect_stroke(
                        card,
                        14.0,
                        egui::Stroke::new(1.0_f32, p.modal_bd),
                        egui::StrokeKind::Inside,
                    );
                    pf.hline(
                        card.x_range(),
                        card.top() + 0.5,
                        egui::Stroke::new(1.0_f32, wash(accent, 110)),
                    );

                    // ---- header: centered title + close ----
                    let head = egui::Rect::from_min_size(card.min, egui::vec2(ab_w, header_h));
                    pf.hline(
                        card.x_range(),
                        head.bottom() - 0.5,
                        egui::Stroke::new(1.0_f32, soft),
                    );
                    let title_g = pf.layout_no_wrap("About".to_owned(), f_title.clone(), p.txt);
                    pf.galley(
                        egui::pos2(
                            head.center().x - title_g.size().x / 2.0,
                            head.center().y - title_g.size().y / 2.0,
                        ),
                        title_g,
                        p.txt,
                    );
                    let xr = egui::Rect::from_center_size(
                        egui::pos2(head.right() - 24.0, head.center().y),
                        egui::vec2(28.0, 28.0),
                    );
                    let xh = self.man.hover(&xr);
                    if xh {
                        pf.rect_filled(xr, 7.0, p.dm_hover);
                    }
                    pf.text(
                        xr.center(),
                        egui::Align2::CENTER_CENTER,
                        "\u{e5cd}".to_string(),
                        crate::fonts::icon(12.0),
                        if xh { p.txt } else { p.dm_lbl },
                    );
                    self.hits.push((HitKind::Btn(ButtonId::AbClose), xr));

                    // ---- body ----
                    let bx = card.left() + pad;
                    let mut y = head.bottom() + 18.0;
                    // brand tile
                    let tile = egui::Rect::from_min_size(egui::pos2(bx, y), egui::vec2(46.0, 46.0));
                    pf.rect(
                        tile,
                        12.0,
                        wash(accent, 26),
                        egui::Stroke::new(1.0_f32, wash(accent, 72)),
                        egui::StrokeKind::Inside,
                    );
                    pf.text(
                        tile.center(),
                        egui::Align2::CENTER_CENTER,
                        "\u{e92d}".to_string(),
                        crate::fonts::icon(26.0),
                        accent,
                    );
                    // name + MIT tag, version under it
                    let tx = tile.right() + 14.0;
                    let block_h = g_name.size().y + 4.0 + g_ver.size().y;
                    let ty = tile.center().y - block_h / 2.0;
                    pf.galley(egui::pos2(tx, ty), g_name.clone(), p.txt);
                    let tag_g = pf.layout_no_wrap("MIT".to_owned(), f_tag.clone(), green);
                    let tag = egui::Rect::from_min_size(
                        egui::pos2(
                            tx + g_name.size().x + 8.0,
                            ty + g_name.size().y / 2.0 - 8.5,
                        ),
                        egui::vec2(tag_g.size().x + 16.0, 17.0),
                    );
                    pf.rect(
                        tag,
                        8.5,
                        wash(green, 30),
                        egui::Stroke::new(1.0_f32, wash(green, 64)),
                        egui::StrokeKind::Inside,
                    );
                    pf.galley(tag.center() - tag_g.size() / 2.0, tag_g, green);
                    pf.galley(
                        egui::pos2(tx, ty + g_name.size().y + 4.0),
                        g_ver.clone(),
                        p.dim,
                    );
                    y += brand_h + 16.0;
                    // divider
                    pf.hline(bx..=card.right() - pad, y, egui::Stroke::new(1.0_f32, soft));
                    y += 1.0 + 14.0;
                    // copy
                    for g in [&desc1, &desc2, &desc3] {
                        pf.galley(egui::pos2(bx, y), g.clone(), p.dim);
                        y += g.size().y + 10.0;
                    }
                    y += 4.0; // the last paragraph's 14 px margin
                    // credit box
                    let cb = egui::Rect::from_min_size(egui::pos2(bx, y), egui::vec2(body_w, credit_h));
                    pf.rect(
                        cb,
                        9.0,
                        mix(p.modal_bg, p.surface_lt, 0.30),
                        egui::Stroke::new(1.0_f32, soft),
                        egui::StrokeKind::Inside,
                    );
                    pf.text(
                        egui::pos2(bx + 13.0 + 7.0, y + 9.0 + 7.0),
                        egui::Align2::CENTER_CENTER,
                        "\u{e88e}".to_string(),
                        crate::fonts::icon(14.0),
                        p.dm_lbl,
                    );
                    pf.galley(egui::pos2(bx + 13.0 + 14.0 + 9.0, y + 9.0), credit.clone(), p.dm_lbl);
                    y += credit_h + 14.0;
                    // ---- update buttons (opt-in; the asset queues like any
                    // other file, never a silent self-replace) ----
                    let b1 = about_btn(
                        &pf,
                        &self.man,
                        bx,
                        y,
                        if self.update_busy {
                            "Checking…"
                        } else {
                            "Check for updates"
                        },
                        Some("\u{e5d5}"),
                        false,
                    );
                    self.hits.push((HitKind::Btn(ButtonId::UpdCheck), b1));
                    if self.update_restart_ready {
                        let b2 = about_btn(&pf, &self.man, b1.right() + 8.0, y, "Restart now", Some("\u{e5d5}"), true);
                        self.hits.push((HitKind::Btn(ButtonId::UpdRestart), b2));
                    } else if self.update_asset.is_some() && !self.update_busy {
                        let b2 = about_btn(
                            &pf,
                            &self.man,
                            b1.right() + 8.0,
                            y,
                            "Update now",
                            Some("\u{e171}"),
                            true,
                        );
                        self.hits.push((HitKind::Btn(ButtonId::UpdDownload), b2));
                    }
                    y += btn_h;
                    if let Some(g) = &status_g {
                        y += 8.0;
                        pf.galley(egui::pos2(bx, y), g.clone(), p.dim);
                        y += g.size().y;
                    }
                    if let Some(g) = &hint_g {
                        y += 8.0;
                        pf.galley(egui::pos2(bx, y), g.clone(), p.dm_lbl);
                    }

                    // ---- footer ----
                    let foot = egui::Rect::from_min_max(
                        egui::pos2(card.left(), card.bottom() - footer_h),
                        card.max,
                    );
                    pf.rect_filled(foot, 0.0, mix(p.modal_bg, egui::Color32::BLACK, 0.12));
                    pf.hline(
                        card.x_range(),
                        foot.top() + 0.5,
                        egui::Stroke::new(1.0_f32, soft),
                    );
                    let cw = {
                        let g = pf.layout_no_wrap("Close".to_owned(), f_body.clone(), egui::Color32::WHITE);
                        30.0 + g.size().x
                    };
                    let close_r = egui::Rect::from_min_size(
                        egui::pos2(card.right() - pad - cw, foot.center().y - btn_h / 2.0),
                        egui::vec2(cw, btn_h),
                    );
                    about_btn(
                        &pf,
                        &self.man,
                        close_r.left(),
                        close_r.top(),
                        "Close",
                        None,
                        true,
                    );
                    self.hits.push((HitKind::Btn(ButtonId::AbClose), close_r));
                });
        }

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
