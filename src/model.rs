use chrono::{DateTime, Local, Timelike};

/// Public application version. Keep this aligned with Cargo and extension manifests.
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Queued,
    Downloading,
    Paused,
    Completed,
    Failed(String),
}

impl Status {
    pub fn label(&self) -> String {
        match self {
            Status::Queued => "Queued".to_string(),
            Status::Downloading => "Downloading".to_string(),
            Status::Paused => "Paused".to_string(),
            Status::Completed => "Completed".to_string(),
            Status::Failed(e) => format!("Failed: {}", shorten(e, 40)),
        }
    }

    pub fn is_active(&self) -> bool {
        matches!(self, Status::Downloading)
    }
}

fn shorten(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    // Byte slicing panics on multibyte boundaries (called every frame via
    // Status::label with network-controlled error text) — cut at a char edge.
    let cut = s
        .char_indices()
        .take_while(|(i, _)| *i < n)
        .last()
        .map(|(i, c)| i + c.len_utf8())
        .unwrap_or(0);
    format!("{}…", &s[..cut])
}

/// OS-held interprocess lock. Lock files persist; the handle owns the lock,
/// which the OS releases on close/crash. A long download must never lose its
/// destination lock merely because a timestamp is old.
pub struct FsGuard {
    _file: Option<std::fs::File>,
}
impl FsGuard {
    pub fn owned(&self) -> bool {
        self._file.is_some()
    }
}
pub fn fs_lock(name: &str) -> FsGuard {
    fn acquire(name: &str) -> Option<std::fs::File> {
        let path = config_dir()?.join(format!("{name}.lock"));
        std::fs::create_dir_all(path.parent()?).ok()?;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path)
            .ok()?;
        for _ in 0..100 {
            match file.try_lock() {
                Ok(()) => return Some(file),
                Err(std::fs::TryLockError::WouldBlock) => {
                    std::thread::sleep(std::time::Duration::from_millis(20))
                }
                Err(_) => return None,
            }
        }
        None
    }
    FsGuard {
        _file: acquire(name),
    }
}

/// Lock files left by finished work: every download leaves a
/// `job-<hash>.lock` for its destination (3,000+ piled up in a year of use),
/// and old test runs left `audit-held-<pid>.lock`. Run once at start: a file
/// older than a day that nobody holds is removed; a held one is kept.
pub fn sweep_stale_locks() {
    let Some(dir) = config_dir() else { return };
    let Ok(rd) = std::fs::read_dir(&dir) else { return };
    let day = std::time::Duration::from_secs(24 * 3600);
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if !name.ends_with(".lock") || !(name.starts_with("job-") || name.starts_with("audit-held-")) {
            continue;
        }
        let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.elapsed().ok()).is_some_and(|a| a > day);
        if !old {
            continue;
        }
        let Ok(f) = std::fs::OpenOptions::new().read(true).write(true).open(e.path()) else { continue };
        if f.try_lock().is_ok() {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Liveness heartbeat for the main window (`main.lock` timestamp, refreshed
/// every few seconds). Standalone dialogs use this instead of counting
/// process names (two dialogs used to look like "main is running").
pub fn touch_heartbeat() {
    if let Some(p) = config_dir().map(|d| d.join("main.lock")) {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&p, chrono::Local::now().to_rfc3339());
    }
}

/// The main window is closing: say so at once, so a capture dialog opened
/// right after does not take the app for running.
pub fn clear_heartbeat() {
    if let Some(p) = config_dir().map(|d| d.join("main.lock")) {
        let _ = std::fs::remove_file(p);
    }
}

/// Whether the main instance still holds its `win/main` slot. The OS drops
/// that lock when the owning process ends and only then, so it is the
/// authoritative answer to "is the app running" — unlike a timestamp, which
/// goes stale whenever the GUI stops drawing frames (minimized, covered, or
/// on a desktop that simply stops scheduling the window).
fn main_instance_held() -> bool {
    let Some(dir) = config_dir().map(|d| d.join("win")) else {
        return false;
    };
    let _ = std::fs::create_dir_all(&dir);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // The same no-sharing open the owner uses: it fails while the slot
        // is taken and succeeds (for this probe) when it is free.
        opts.share_mode(0);
    }
    let Ok(file) = opts.open(dir.join("main")) else {
        // Windows refuses the open outright while the owner holds the slot.
        return cfg!(windows);
    };
    #[cfg(unix)]
    {
        if let Err(std::fs::TryLockError::WouldBlock) = file.try_lock() {
            return true;
        }
        let _ = file.unlock();
    }
    let _ = &file;
    false
}

pub fn is_main_live() -> bool {
    // The instance lock first: the OS holds it for exactly as long as the
    // process lives, so a minimized window can never look like a dead app.
    if main_instance_held() {
        return true;
    }
    // No slot claimed (an older build, or a launcher that skipped it): a
    // fresh heartbeat still counts.
    let Some(p) = config_dir().map(|d| d.join("main.lock")) else {
        return false;
    };
    let Ok(data) = std::fs::read_to_string(&p) else {
        return false;
    };
    chrono::DateTime::parse_from_rfc3339(data.trim())
        // Refreshed every 2 s while the app runs; 30 s here kept a just-closed
        // app "running" long enough to queue captures that then sat there.
        .map(|dt| chrono::Local::now().timestamp() - dt.timestamp() < 10)
        .unwrap_or(false)
}

static HEARTBEAT_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Refresh the heartbeat from a thread of its own. The GUI loop only runs
/// while frames are being drawn, and a minimized window can be skipped by the
/// compositor for minutes: when the heartbeat came from that loop, `main.lock`
/// went stale and a capture dialog declared the running app stopped.
pub fn start_heartbeat() {
    if HEARTBEAT_ON.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    crate::threads::go(|| {
        while HEARTBEAT_ON.load(std::sync::atomic::Ordering::SeqCst) {
            touch_heartbeat();
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}

/// Shutdown: stop refreshing and remove the timestamp together, so a dialog
/// opened right after does not take the closing app for running.
pub fn stop_heartbeat() {
    HEARTBEAT_ON.store(false, std::sync::atomic::Ordering::SeqCst);
    clear_heartbeat();
}

fn is_zero<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadItem {
    /// The folder was picked for this download: a site rule leaves it.
    #[serde(skip)]
    pub own_dir: bool,
    pub id: u64,
    pub url: String,
    pub filename: String,
    pub save_dir: String,
    pub total_bytes: Option<u64>,
    pub downloaded_bytes: u64,
    pub status: Status,
    /// This download's own speed limit (KB/s, 0 = none), set from its
    /// progress window; kept for later runs.
    #[serde(default)]
    pub limit_kbps: u64,
    #[serde(default)]
    pub speed_bps: f64,
    pub created_at: DateTime<Local>,
    pub connections: usize,
    #[serde(default)]
    pub selected: bool,
    #[serde(default)]
    pub referer: String,
    /// The web page the file came from (a reel's or a film's own address),
    /// kept apart from `referer`, which can be only a site's root or a
    /// player's address. Used to show where it came from and to find a new
    /// link when this one dies.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub page_url: String,
    /// A picture of it (the page's og:image, a video's poster), shown in
    /// the phone's list; YouTube's comes from the video id.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub thumb: String,
    #[serde(default)]
    pub cookie: String,
    /// Origin / Authorization / x-* headers the browser player sent with the
    /// captured media (see engine::CapturedHeaders). Cleared on completion
    /// like the cookie.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub extra_headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    /// This download's own proxy ("" = the one in Settings; "direct" = none).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy: String,
    /// Android: the folder on a card or USB drive the finished file is copied
    /// to ("" = none, or it is there).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub move_to: String,
    #[serde(default)]
    pub resumable: bool,
    /// Optional expected SHA-256 hex digest for integrity verification.
    /// Empty = no verification. Clean-room feature inspired by
    /// multi-protocol managers (no reference code copied).
    #[serde(default)]
    pub checksum_sha256: String,
    /// Free-text note from the IDM-style Download File Info dialog.
    /// Empty = none. Never used for engine behavior.
    #[serde(default)]
    pub description: String,
    /// Adaptive pair: companion audio URL for a video-only stream, merged
    /// with ffmpeg on completion (P1.3). Empty = single-file download.
    #[serde(default)]
    pub pair_url: String,
    #[serde(default)]
    pub pair_mime: String,
    /// Replace an existing destination file instead of auto-renaming.
    #[serde(default)]
    pub overwrite_existing: bool,
    /// Preferred YouTube quality picked in the extension menu (e.g. "720p",
    /// "1080p60"). Empty = best available. The engine picks the highest
    /// stream at or below it (ciphered pages expose no direct URLs, so the
    /// choice can only be honored server-side at resolve time).
    #[serde(default)]
    pub quality_pref: String,
    /// The resolution that actually landed on disk ("1280×720"), read from the
    /// helper's chosen format or the finished file with ffprobe. Empty =
    /// unknown. Display only — never decides status.
    #[serde(default)]
    pub resolution: String,
    /// Media duration in seconds from the extension (best-effort, P4).
    /// Used to check the completed file when ffprobe is available.
    #[serde(default)]
    pub duration_secs: u64,
    /// Positive audio evidence from the captured player; unknown stays false.
    #[serde(default)]
    pub expects_audio: bool,
    /// Per-download retry budget (P5). None = use the global setting.
    /// Some(n) overrides it for this item only (clamped 1–20 at use).
    #[serde(default)]
    pub max_retries: Option<u32>,
    /// Per-download stall timeout in seconds (P5). None = global.
    #[serde(default)]
    pub timeout_secs: Option<u64>,
    /// Checksum-mismatch auto-repair latch (P5): set once the app spends
    /// its single automatic from-scratch redownload after a mismatch, so
    /// a persistently corrupt source fails loudly instead of looping.
    #[serde(default)]
    pub checksum_repaired: bool,
    /// Started by an open Download window, before Start was pressed: the
    /// main app downloads it out of sight, and Start reveals it (Cancel
    /// discards it with its data). Never shown in the list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub prefetch: bool,
    /// Paused by hand, on its own: starting the queue leaves it alone (Stop
    /// all, a stopped queue or the quota pause without this).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub held: bool,
    /// Failed on the network: when it is tried again by itself (unix
    /// seconds, 0 = not), and how many such tries it had (app/repair.rs).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry_at: i64,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub retry_n: u32,
    /// A stream fetched in fragments (HLS/DASH) has no size until it is
    /// done: its size guessed from the fragments so far, for the bar, the
    /// "~" size and the time left. Display only, never decides completion.
    #[serde(skip)]
    pub est_total: Option<u64>,
    /// Queue v2 ordering: higher runs first; ties keep creation order.
    #[serde(default)]
    pub priority: i64,
    /// Queue v2 scheduled start, "HH:MM" local. Empty = as soon as the queue
    /// can take it. A time already past starts immediately.
    #[serde(default)]
    pub start_at: String,
    /// What the browser knew about this download when the extension caught
    /// it (method/body, its request headers, server IP, proxy). None for
    /// downloads added any other way.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser: Option<BrowserContext>,
    /// Other URLs for the same file (mirrors): connections spread over them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub mirrors: Vec<String>,
    /// Named queue this row belongs to; empty = the Main queue.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub queue: String,
    /// How long its last run took to finish, in seconds (0 = not known).
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub took_secs: u64,
    /// That run's average speed, bytes per second (0 = not known).
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub avg_bps: f64,
}

fn is_zero_u64(v: &u64) -> bool {
    *v == 0
}
fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

/// A named queue besides Main (IDM: several queues, each with its own
/// schedule and number of simultaneous downloads).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct QueueDef {
    pub name: String,
    /// Downloads at the same time.
    pub max: usize,
    /// Start / stop by itself at this local time ("HH:MM"; empty = never).
    #[serde(default)]
    pub start_at: String,
    #[serde(default)]
    pub stop_at: String,
    /// Check finished files for a newer version on the server every N hours
    /// (0 = never) and download the changed ones again (IDM's queue sync).
    #[serde(default)]
    pub sync_hours: u64,
    #[serde(skip)]
    pub running: bool,
    /// Date the start / stop time last fired (once a day each).
    #[serde(skip)]
    pub fired_start: String,
    #[serde(skip)]
    pub fired_stop: String,
    #[serde(skip)]
    pub last_sync: Option<std::time::Instant>,
}

/// "https://a/f.iso | https://b/f.iso": the first is the download, the rest
/// are mirrors of it (IDM's alternative addresses).
pub fn split_mirrors(text: &str) -> (String, Vec<String>) {
    let mut parts = text.split(['|', '\n']).map(str::trim).filter(|s| !s.is_empty());
    let main = parts.next().unwrap_or("").to_string();
    let mirrors = parts.filter(|u| is_download_url(u) && *u != main).map(str::to_string).collect();
    (main, mirrors)
}

/// The browser's side of a captured download, so the app can repeat the
/// request the way the browser made it (IDM sends the same).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct BrowserContext {
    /// "POST" for form downloads; empty = GET.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub method: String,
    /// POST body, base64.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub body: String,
    /// The browser's own request headers (User-Agent, Accept, Accept-Language,
    /// client hints, Content-Type of a POST). Never cookies or credentials:
    /// those travel in their own, site-bound fields.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub headers: std::collections::BTreeMap<String, String>,
    /// The server address the browser was connected to.
    #[serde(default, alias = "serverIp", skip_serializing_if = "String::is_empty")]
    pub server_ip: String,
    /// The browser's proxy ("http://host:port", "socks5://host:port").
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy: String,
    /// YouTube's visitor id from the page (helps yt-dlp past bot checks).
    #[serde(default, alias = "visitorData", skip_serializing_if = "String::is_empty")]
    pub visitor_data: String,
    /// Sent by the browser extension (it can take the download back).
    #[serde(default, alias = "fromExtension")]
    pub from_extension: bool,
}

/// Request headers from the browser that the app may repeat. Hop-by-hop,
/// range, cookie and credential headers are never among them.
pub fn browser_header_allowed(name: &str) -> bool {
    matches!(
        name,
        "user-agent" | "accept" | "accept-language" | "content-type" | "upgrade-insecure-requests" | "dnt"
    ) || name.starts_with("sec-ch-ua")
        || name.starts_with("sec-fetch-")
}

impl BrowserContext {
    /// Clean what the extension sent (this is the trust boundary).
    pub fn sanitized(mut self) -> Option<Self> {
        self.method = self.method.trim().to_ascii_uppercase();
        if self.method != "POST" {
            self.method.clear();
            self.body.clear();
        }
        if self.body.len() > 2 * 1024 * 1024 || base64_decode(&self.body).is_none() {
            self.body.clear();
            if self.method == "POST" {
                // A POST whose body could not be kept cannot be repeated.
                self.method.clear();
            }
        }
        self.headers = std::mem::take(&mut self.headers)
            .into_iter()
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            .filter(|(k, v)| browser_header_allowed(k) && !v.is_empty() && v.len() <= 2048 && !v.contains(['\r', '\n']))
            .take(24)
            .collect();
        if self.server_ip.parse::<std::net::IpAddr>().is_err() {
            self.server_ip.clear();
        }
        let p = self.proxy.trim().to_ascii_lowercase();
        if !(p.starts_with("http://") || p.starts_with("https://") || p.starts_with("socks5://") || p.starts_with("socks5h://") || p.starts_with("socks4://"))
            || self.proxy.len() > 300
            || self.proxy.contains(['\r', '\n', ' '])
        {
            self.proxy.clear();
        }
        if self.visitor_data.len() > 200 || !self.visitor_data.chars().all(|c| c.is_ascii_alphanumeric() || "-_%=.".contains(c)) {
            self.visitor_data.clear();
        }
        let empty = self.method.is_empty() && self.headers.is_empty() && self.server_ip.is_empty()
            && self.proxy.is_empty() && self.visitor_data.is_empty() && !self.from_extension;
        (!empty).then_some(self)
    }

    pub fn is_post(&self) -> bool {
        self.method == "POST"
    }
}

/// Standard base64 (with or without padding). None on bad input.
pub fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let val = |c: u8| -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        } as u32)
    };
    let bytes: Vec<u8> = s.bytes().filter(|b| !b.is_ascii_whitespace() && *b != b'=').collect();
    if bytes.len() % 4 == 1 {
        return None;
    }
    let mut out = Vec::with_capacity(bytes.len() * 3 / 4);
    for chunk in bytes.chunks(4) {
        let mut acc = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            acc |= val(c)? << (18 - 6 * i);
        }
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

/// Standard base64 with padding.
pub fn base64_encode(data: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for c in data.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if c.len() > 1 { T[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if c.len() > 2 { T[n as usize & 63] as char } else { '=' });
    }
    out
}

impl DownloadItem {
    /// The page this file came from: the saved page, else the referer when
    /// it is a page (not a file address).
    pub fn page(&self) -> String {
        let p = self.page_url.trim();
        if p.starts_with("http://") || p.starts_with("https://") {
            return p.to_string();
        }
        let r = self.referer.trim();
        if r.starts_with("http://") || r.starts_with("https://") { r.to_string() } else { String::new() }
    }

    pub fn new(id: u64, url: String, filename: String, save_dir: String, connections: usize) -> Self {
        let filename = fit_name_to_folder(&save_dir, &filename);
        Self {
            own_dir: false,
            id,
            url,
            filename,
            save_dir,
            total_bytes: None,
            downloaded_bytes: 0,
            status: Status::Queued,
            limit_kbps: 0,
            speed_bps: 0.0,
            created_at: Local::now(),
            connections: connections.clamp(1, 32),
            selected: false,
            referer: String::new(),
            page_url: String::new(),
            thumb: String::new(),
            cookie: String::new(),
            extra_headers: std::collections::BTreeMap::new(),
            username: String::new(),
            password: String::new(),
            proxy: String::new(),
            move_to: String::new(),
            resumable: false,
            checksum_sha256: String::new(),
            description: String::new(),
            pair_url: String::new(),
            pair_mime: String::new(),
            overwrite_existing: false,
            quality_pref: String::new(),
            resolution: String::new(),
            duration_secs: 0,
            expects_audio: false,
            max_retries: None,
            timeout_secs: None,
            checksum_repaired: false,
            prefetch: false,
            held: false,
            retry_at: 0,
            retry_n: 0,
            est_total: None,
            priority: 0,
            start_at: String::new(),
            browser: None,
            mirrors: Vec::new(),
            queue: String::new(),
            took_secs: 0,
            avg_bps: 0.0,
        }
    }

    pub fn dest_path(&self) -> std::path::PathBuf {
        std::path::Path::new(&self.save_dir).join(&self.filename)
    }

    /// Effective retry budget: per-download override or the global setting.
    pub fn eff_retries(&self, global: u32) -> u32 {
        self.max_retries.unwrap_or(global).clamp(1, 20).max(1)
    }

    /// The user agent this link was found with (the phone's browser, another
    /// app): cookies and links are often good for that one only.
    pub fn own_agent(&self) -> Option<&str> {
        self.extra_headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.trim()).filter(|v| !v.is_empty())
    }

    /// Effective stall timeout: per-download override or the global setting.
    pub fn eff_timeout(&self, global: u64) -> u64 {
        self.timeout_secs.unwrap_or(global).clamp(5, 600).max(5)
    }

    pub fn progress(&self) -> f32 {
        match self.total_bytes.or(self.est_total) {
            Some(t) if t > 0 => (self.downloaded_bytes as f64 / t as f64).clamp(0.0, 1.0) as f32,
            _ => 0.0,
        }
    }

    pub fn category(&self) -> &'static str {
        category_of(&self.filename)
    }
}

/// Queue v2: whether a row's "start at" time has arrived. Blank = now.
/// A time already past also means now (set it and it runs), and an
/// unparsable value never blocks a download forever.
pub fn start_at_due(s: &str, now: DateTime<Local>) -> bool {
    let t = s.trim();
    if t.is_empty() {
        return true;
    }
    match parse_hhmm(t) {
        Some(mins) => {
            let now_secs = now.hour() * 3600 + now.minute() * 60 + now.second();
            mins as u32 * 60 <= now_secs
        }
        None => true,
    }
}

pub fn category_of(filename: &str) -> &'static str {    let ext = filename
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico" => "Image",
        "mp3" | "wav" | "flac" | "ogg" | "m4a" | "opus" | "aac" | "wma" | "weba" | "oga" | "aiff" | "alac" | "ape" | "mka" => "Music",
        "mp4" | "mkv" | "avi" | "mov" | "webm" | "ts" | "m4s" | "m4v" | "flv" | "wmv" | "3gp" | "mpg" | "mpeg" => "Video",
        "pdf" | "doc" | "docx" | "txt" | "epub" => "Document",
        "zip" | "rar" | "7z" | "tar" | "gz" | "tgz" | "xz" | "txz" | "bz2" | "zst" => "Compressed",
        "exe" | "msi" | "msix" | "appx" | "apk" | "dmg" | "deb" | "rpm" | "appimage" => "Apps",
        _ => "Other",
    }
}

/// The named queues the user made (Queues panel), Main not included.
pub fn queue_names() -> Vec<String> {
    let v = ui_prefs().unwrap_or_default();
    v.get("queues")
        .and_then(|q| q.as_array())
        .map(|a| a.iter().filter_map(|q| q.get("name")?.as_str().map(str::to_string)).filter(|n| !n.trim().is_empty()).collect())
        .unwrap_or_default()
}

/// Options -> Connection -> Exceptions: the connection count set for this
/// URL's server (or a parent domain of it), if any.
pub fn conn_exception(url: &str) -> Option<usize> {
    let host = reqwest::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    ui_pref_str("conn_exceptions", "")
        .split(';')
        .filter_map(|e| {
            let (h, n) = e.split_once('=')?;
            Some((h.trim().trim_start_matches("*.").to_ascii_lowercase(), n.trim().parse::<usize>().ok()?))
        })
        .filter(|(h, _)| !h.is_empty() && (host == *h || host.ends_with(&format!(".{h}"))))
        .max_by_key(|(h, _)| h.len())
        .map(|(_, n)| n.clamp(1, 32))
}

// ---- site rules: one site's own way of downloading ------------------------

/// Settings → Site rules: how downloads from one site (and its subdomains)
/// are made. Empty fields keep the normal settings.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct SiteRule {
    /// "example.com" (also matches "cdn.example.com").
    pub host: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub user_agent: String,
    /// Sent when the download has no referer of its own.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub referer: String,
    /// Extra request headers, one "Name: value" per line.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub headers: String,
    /// Connections (0 = the normal number).
    #[serde(default)]
    pub connections: usize,
    /// Speed limit in KB/s (0 = none of its own).
    #[serde(default)]
    pub limit_kbps: u64,
    /// "" = the normal proxy, "direct" = none, else a proxy URL.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub proxy: String,
    /// Accept bad certificates from this site only.
    #[serde(default)]
    pub ignore_certs: bool,
    /// Save its files in this folder ("" = where they would go).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub folder: String,
    /// The quality its videos get ("1080p") when none was picked.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub quality: String,
}

impl SiteRule {
    /// "Name: value" lines that make sense as headers.
    pub fn header_pairs(&self) -> Vec<(String, String)> {
        self.headers
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                let (k, v) = (k.trim(), v.trim());
                let ok = !k.is_empty() && !v.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
                let banned = ["host", "content-length", "range", "connection", "transfer-encoding"];
                (ok && !banned.contains(&k.to_ascii_lowercase().as_str())).then(|| (k.to_string(), v.to_string()))
            })
            .collect()
    }
}

fn site_rules_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("my_site_rules.json"))
}

pub fn site_rules() -> Vec<SiteRule> {
    site_rules_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn save_site_rules(v: &[SiteRule]) {
    if let (Some(p), Ok(json)) = (site_rules_path(), serde_json::to_string_pretty(v)) {
        let _ = atomic_write(&p, json.as_bytes());
    }
}

/// The same folder, however it is written (Windows ignores case).
pub fn same_folder(a: &str, b: &str) -> bool {
    let n = |s: &str| {
        let s = s.trim().replace('\\', "/").trim_end_matches('/').to_string();
        if cfg!(windows) { s.to_lowercase() } else { s }
    };
    n(a) == n(b)
}

/// The host as typed: "https://www.Example.com/x" -> "www.example.com".
pub fn rule_host(s: &str) -> String {
    let s = s.trim().trim_start_matches("https://").trim_start_matches("http://").trim_start_matches("*.");
    s.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

/// The rule for this URL's site: the longest host that matches.
pub fn site_rule_in(rules: &[SiteRule], url: &str) -> Option<SiteRule> {
    let host = reqwest::Url::parse(url).ok()?.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    rules
        .iter()
        .filter(|r| {
            let h = rule_host(&r.host);
            !h.is_empty() && (host == h || host.ends_with(&format!(".{h}")))
        })
        .max_by_key(|r| r.host.len())
        .cloned()
}

pub fn site_rule(url: &str) -> Option<SiteRule> {
    site_rule_in(&site_rules(), url)
}

#[cfg(test)]
mod site_rule_tests {
    use super::*;

    #[test]
    fn the_closest_rule_wins() {
        let rules = vec![
            SiteRule { host: "example.com".into(), connections: 2, ..Default::default() },
            SiteRule { host: "https://cdn.Example.com/".into(), connections: 4, ..Default::default() },
        ];
        assert_eq!(site_rule_in(&rules, "https://example.com/a").map(|r| r.connections), Some(2));
        assert_eq!(site_rule_in(&rules, "https://x.cdn.example.com/a").map(|r| r.connections), Some(4));
        assert_eq!(site_rule_in(&rules, "https://www.example.com/a").map(|r| r.connections), Some(2));
        assert!(site_rule_in(&rules, "https://notexample.com/a").is_none());
        let r = SiteRule { headers: "X-Token: abc\nHost: bad\nbroken line\nAccept: */*".into(), ..Default::default() };
        assert_eq!(r.header_pairs(), vec![("X-Token".to_string(), "abc".to_string()), ("Accept".to_string(), "*/*".to_string())]);
    }
}

/// What to do about a failed download, read from its error: one short
/// sentence naming the next step.
pub fn failure_next_step(reason: &str) -> &'static str {
    let r = reason.to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|w| r.contains(w));
    if has(&["sign in to confirm", "not a bot", "bot check"]) {
        "YouTube wants a sign-in check: open the video in your browser, sign in, then Retry."
    } else if has(&["link expired", "expired", "http 410", "(http 403", "403 forbidden", "refresh"]) {
        "The link expired: open its page again and send it from the browser, or right-click the row and pick Refresh address."
    } else if has(&["login", "web page instead", "http 401", "unauthorized", "members-only", "private video"]) {
        "The site needs you signed in: download it from the browser with the extension's button."
    } else if has(&["no space", "disk full", "os error 112", "not enough space"]) {
        "The disk is full: free some space or choose another folder, then Retry."
    } else if has(&["access is denied", "permission denied", "os error 5"]) {
        "Download Craft may not write to that folder: pick another folder, then Retry."
    } else if has(&["http 404", "not found", "does not exist", "video unavailable", "removed"]) {
        "The file is no longer on the server: find a new link for it."
    } else if has(&["429", "throttl", "too many requests", "rate limit"]) {
        "The server is limiting downloads: wait a few minutes, use fewer connections, then Retry."
    } else if has(&["requested format is not available", "no single-file format"]) {
        "That quality is not offered for this video: pick a lower one, or install ffmpeg in Settings > Plugins."
    } else if has(&["ffmpeg"]) {
        "ffmpeg is missing or failed: get it in Settings > Plugins, then Retry."
    } else if has(&["yt-dlp"]) {
        "The video helper failed: update yt-dlp in Settings > Plugins, then Retry."
    } else if has(&["drm", "encrypted", "widevine"]) {
        "This video is copy-protected and cannot be saved."
    } else if has(&["timed out", "timeout", "connection", "dns", "network", "unreachable", "reset", "kill switch", "adapter"]) {
        "The connection dropped: check the internet (or the VPN), then Retry."
    } else if has(&["checksum", "sha-256", "mismatch"]) {
        "The file does not match its checksum: Retry, or get it from another mirror."
    } else {
        "Retry; if it fails again, open its page and send the download from the browser."
    }
}

pub fn format_bytes(b: u64) -> String {
    const UNITS: &[&str] = &["B", "KB", "MB", "GB", "TB"];
    let mut v = b as f64;
    let mut u = 0;
    while v >= 1024.0 && u < UNITS.len() - 1 {
        v /= 1024.0;
        u += 1;
    }
    if u == 0 {
        format!("{} {}", b, UNITS[u])
    } else {
        format!("{:.2} {}", v, UNITS[u])
    }
}

pub fn format_speed(bps: f64) -> String {
    if bps <= 0.0 {
        return "-".to_string();
    }
    if speed_in_bits() {
        return format_bits(bps);
    }
    format!("{}/s", format_bytes(bps as u64))
}

/// A speed in bits per second, as internet plans are sold ("48.2 Mbps";
/// 1000s, not 1024s).
pub fn format_bits(bytes_per_sec: f64) -> String {
    let b = bytes_per_sec * 8.0;
    if b >= 1e9 {
        format!("{:.2} Gbps", b / 1e9)
    } else if b >= 1e6 {
        format!("{:.1} Mbps", b / 1e6)
    } else if b >= 1e3 {
        format!("{:.0} kbps", b / 1e3)
    } else {
        format!("{b:.0} bps")
    }
}

/// Settings "Show speeds in bits" (`speed_bits` in ui.json). Read from the
/// file at most every 2 seconds: speeds are drawn many times a frame.
pub fn speed_in_bits() -> bool {
    use std::sync::Mutex;
    static CACHE: Mutex<Option<(std::time::Instant, bool)>> = Mutex::new(None);
    let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    match *c {
        Some((at, v)) if at.elapsed() < std::time::Duration::from_secs(2) => v,
        _ => {
            let v = ui_pref_bool("speed_bits", false);
            *c = Some((std::time::Instant::now(), v));
            v
        }
    }
}

pub fn format_eta(item: &DownloadItem) -> String {
    if item.speed_bps <= 1.0 {
        return "-".to_string();
    }
    if let Some(total) = item.total_bytes.or(item.est_total) {
        let left = total.saturating_sub(item.downloaded_bytes) as f64;
        let secs = (left / item.speed_bps) as u64;
        if secs >= 3600 {
            format!("{} h {} m left", secs / 3600, (secs % 3600) / 60)
        } else if secs >= 60 {
            format!("{} m {} s left", secs / 60, secs % 60)
        } else {
            format!("{} s left", secs)
        }
    } else {
        "-".to_string()
    }
}

/// Last-resort filename from a URL. Placeholder segments that carry no
/// real name (`videoplayback`, `watch`, `play`, `reel`, API paths…),
/// all-digit IDs (`/reel/113054…`), and raw hash-looking segments are
/// skipped in favor of an earlier meaningful segment; otherwise a
/// timestamped default.
pub fn filename_from_url(raw: &str) -> String {
    if crate::gallery::is_gallery(raw) {
        return crate::gallery::folder_name(raw);
    }
    // Torrents: the magnet's own name (dn=), or the .torrent file's name
    // without ".torrent"; the real name arrives with the metadata.
    if crate::torrent::is_torrent(raw) {
        if let Some(n) = crate::torrent::magnet_name(raw) {
            return crate::engine::sanitize_filename(&n);
        }
        let last = raw.trim().split(['?', '#']).next().unwrap_or("").rsplit(['/', '\\']).next().unwrap_or("");
        let stem = last.strip_suffix(".torrent").or_else(|| last.strip_suffix(".TORRENT")).unwrap_or(last);
        return if stem.is_empty() || stem.starts_with("magnet:") {
            "Torrent".to_string()
        } else {
            crate::engine::sanitize_filename(stem)
        };
    }
    filename_from_url_plain(raw)
}

/// A stream's playlist (`…/movie.mp4/index.m3u8`, `…/Film/master.m3u8`,
/// `…/manifest.mpd`) is saved as one video: named after the file or folder
/// it belongs to, as `.mp4`, never "index.m3u8".
fn stream_name(segs: &[&str]) -> Option<String> {
    let last = segs.last()?.split('?').next()?;
    let low = last.to_ascii_lowercase();
    let dot = low.rfind('.')?;
    if !matches!(&low[dot..], ".m3u8" | ".m3u" | ".mpd") {
        return None;
    }
    let stem = &last[..dot];
    let generic = |s: &str| {
        let s = s.to_ascii_lowercase();
        s.is_empty()
            || ["index", "master", "playlist", "manifest", "prog_index", "chunklist", "media", "main", "stream", "video", "hls", "dash", "mono", "output", "out"]
                .iter()
                .any(|g| s == *g || (s.starts_with(g) && s[g.len()..].bytes().all(|b| b.is_ascii_digit() || b == b'_' || b == b'-')))
            // A quality folder ("720p", "v1080", "1080"), an id or a hash.
            || s.trim_start_matches(['v', 'h']).trim_end_matches('p').bytes().all(|b| b.is_ascii_digit())
            || (s.len() >= 24 && s.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
    };
    if !generic(stem) {
        return Some(format!("{}.mp4", percent_decode(stem)));
    }
    for seg in segs[..segs.len() - 1].iter().rev() {
        let name = percent_decode(seg);
        let lower = name.to_ascii_lowercase();
        if [".mp4", ".mkv", ".m4v", ".mov", ".webm"].iter().any(|e| lower.ends_with(e)) {
            return Some(name);
        }
        if !generic(&name) {
            return Some(format!("{name}.mp4"));
        }
    }
    Some("video.mp4".to_string())
}

fn filename_from_url_plain(raw: &str) -> String {
    const PLACEHOLDERS: &[&str] = &[
        "videoplayback", "watch", "play", "player", "download", "media",
        "api", "v", "video", "audio", "file", "get", "stream", "content",
        "reel", "reels", "embed", "post", "posts", "share",
    ];
    if let Ok(u) = url::Url::parse(raw) {
        if let Some(segs) = u.path_segments() {
            let all: Vec<&str> = segs.filter(|s| !s.is_empty()).collect();
            if let Some(n) = stream_name(&all) {
                return n;
            }
            for seg in all.iter().rev() {
                let clean = seg.split('?').next().unwrap_or(seg);
                let low = clean.to_ascii_lowercase();
                if clean.is_empty() || PLACEHOLDERS.contains(&low.as_str()) {
                    continue;
                }
                // Numeric IDs (`/reel/113054…`, `/posts/123`) are not names.
                if !clean.is_empty() && clean.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                // Raw hash/blob ids (32+ hex chars, no extension) are not names.
                let is_hash = clean.len() >= 32
                    && clean.bytes().all(|b| b.is_ascii_hexdigit())
                    && !clean.contains('.');
                if is_hash {
                    continue;
                }
                return percent_decode(clean);
            }
        }
    }
    format!("download_{}.bin", chrono::Local::now().timestamp())
}

/// Extension for a `Content-Type` (with parameters tolerated): the correct
/// suffix when the URL itself carries no usable name (P1). Unknown types
/// yield None so callers keep the safe `.bin` default.
pub fn ext_for_mime(mime: &str) -> Option<&'static str> {
    let m = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    match m.as_str() {
        "video/mp4" => Some(".mp4"),
        "video/webm" => Some(".webm"),
        "video/x-matroska" | "video/mkv" => Some(".mkv"),
        "video/quicktime" => Some(".mov"),
        "video/x-msvideo" => Some(".avi"),
        "audio/mpeg" | "audio/mp3" => Some(".mp3"),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => Some(".m4a"),
        "audio/webm" | "audio/opus" => Some(".webm"),
        "audio/wav" | "audio/x-wav" => Some(".wav"),
        "audio/flac" => Some(".flac"),
        "audio/ogg" => Some(".ogg"),
        "image/png" => Some(".png"),
        "image/jpeg" => Some(".jpg"),
        "image/gif" => Some(".gif"),
        "image/webp" => Some(".webp"),
        "image/avif" => Some(".avif"),
        "image/heic" | "image/heif" => Some(".heic"),
        "image/bmp" | "image/x-ms-bmp" => Some(".bmp"),
        "image/tiff" => Some(".tiff"),
        "image/x-icon" | "image/vnd.microsoft.icon" => Some(".ico"),
        "image/svg+xml" => Some(".svg"),
        "application/pdf" => Some(".pdf"),
        "application/zip" => Some(".zip"),
        "application/x-rar-compressed" | "application/vnd.rar" => Some(".rar"),
        "application/x-7z-compressed" => Some(".7z"),
        "application/gzip" | "application/x-gzip" => Some(".gz"),
        "application/x-msdownload" | "application/octet-stream" => None,
        _ => None,
    }
}

/// The MIME type of a file extension (`"jpg"`), for a file handed to the
/// browser (dragging a download onto a page's upload box).
pub fn mime_for_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "zip" => "application/zip",
        "txt" => "text/plain",
        "csv" => "text/csv",
        "json" => "application/json",
        "doc" => "application/msword",
        "docx" => "application/vnd.openxmlformats-officedocument.wordprocessingml.document",
        "xlsx" => "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet",
        "pptx" => "application/vnd.openxmlformats-officedocument.presentationml.presentation",
        _ => "application/octet-stream",
    }
}

/// `name` with the extension `mime` names when it has none of its own: a
/// file served from an address without one (Civitai's original images come
/// from `…/blobs-managed-public/7DKFBPEAVXB9VHPBCH8B5AGB30`) would otherwise
/// be saved with no extension at all. A name that has one keeps it.
pub fn with_mime_ext(name: &str, mime: &str) -> String {
    let has_ext = std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| (1..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
    match ext_for_mime(mime) {
        Some(ext) if !has_ext && !name.trim().is_empty() => format!("{}{ext}", name.trim_end_matches('.')),
        _ => name.to_string(),
    }
}

/// True for `download_<ts>.bin` last-resort names (no real name survived).
pub fn is_fallback_filename(name: &str) -> bool {
    let n = name.trim();
    n.starts_with("download_") && n.ends_with(".bin")
}

/// URL fallback name with the extension corrected from a known MIME type:
/// `download_123.bin` + `video/mp4` → `download_123.mp4`, and extensionless
/// `song` + `audio/mpeg` → `song.mp3`. Anything already suffixed is
/// returned untouched.
pub fn filename_from_url_with_mime(raw: &str, mime: Option<&str>) -> String {
    let ext = mime.and_then(ext_for_mime);
    let base = filename_from_url(raw);
    if is_fallback_filename(&base) {
        if let Some(ext) = ext {
            return base.trim_end_matches(".bin").to_string() + ext;
        }
        return base;
    }
    if !base.contains('.') {
        if let Some(ext) = ext {
            return base + ext;
        }
    }
    base
}

fn percent_decode(s: &str) -> String {
    let mut raw: Vec<u8> = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                raw.push(hex);
                i += 3;
                continue;
            }
        }
        raw.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&raw).into_owned()
}

/// The real link inside a Chinese download manager's link (Thunder /
/// Xunlei `thunder://`, FlashGet `flashget://`, QQ Xuanfeng `qqdl://`):
/// base64 of the address, Thunder's wrapped in "AA…ZZ", FlashGet's in
/// "[FLASHGET]…[FLASHGET]" (plus an "&…" tail). None for any other link.
pub fn decode_vendor_link(s: &str) -> Option<String> {
    let t = s.trim();
    let (scheme, rest) = t.split_once("://")?;
    let scheme = scheme.to_ascii_lowercase();
    if !matches!(scheme.as_str(), "thunder" | "flashget" | "qqdl") {
        return None;
    }
    let b64 = rest.split('&').next()?.trim_end_matches('/');
    let raw = base64_decode(b64)?;
    let text = String::from_utf8_lossy(&raw).trim().to_string();
    let inner = match scheme.as_str() {
        "thunder" => text.strip_prefix("AA").and_then(|x| x.strip_suffix("ZZ")).unwrap_or(&text).to_string(),
        "flashget" => text.trim_start_matches("[FLASHGET]").trim_end_matches("[FLASHGET]").to_string(),
        _ => text,
    };
    let inner = inner.trim().to_string();
    let lower = inner.to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("ftp://") || lower.starts_with("magnet:?")).then_some(inner)
}

/// A link as the app takes it: a Thunder / FlashGet / QQ link becomes the
/// address inside it; anything else stays as it is.
pub fn plain_link(s: &str) -> String {
    decode_vendor_link(s).unwrap_or_else(|| s.trim().to_string())
}

pub fn is_download_url(s: &str) -> bool {
    let decoded = decode_vendor_link(s);
    let t = decoded.as_deref().unwrap_or(s).trim();
    // Magnet links and .torrent files/links download through BitTorrent.
    if crate::torrent::is_torrent(t) {
        return t.len() < 8192;
    }
    // "gallery:<address>" asks for gallery-dl on any site it knows.
    if let Some(rest) = t.strip_prefix("gallery:") {
        return (rest.starts_with("http://") || rest.starts_with("https://")) && rest.len() < 2048;
    }
    // FTPS: `ftps://` (implicit on 990, else explicit) and `ftpes://`.
    (t.starts_with("http://")
        || t.starts_with("https://")
        || t.starts_with("ftp://")
        || t.starts_with("ftps://")
        || t.starts_with("ftpes://"))
        && t.len() < 2048
        && !t.contains(' ')
}

/// Bytes at `path`: a file's length, or every file under a folder (a
/// torrent of several files is saved as one).
pub fn size_on_disk(path: &std::path::Path) -> u64 {
    match std::fs::metadata(path) {
        Ok(m) if m.is_file() => m.len(),
        Ok(m) if m.is_dir() => std::fs::read_dir(path)
            .map(|rd| rd.flatten().map(|e| size_on_disk(&e.path())).sum())
            .unwrap_or(0),
        _ => 0,
    }
}

/// Public product name shown everywhere in the UI.
pub const APP_NAME: &str = "Download Craft";
/// Config/storage slug: `%APPDATA%/download_craft` (v0.5+).
pub const APP_SLUG: &str = "download_craft";
/// Previous slug, kept only for one-time migration of existing installs.
const LEGACY_SLUG: &str = "idm_rust";

/// App config directory, e.g. `%APPDATA%/download_craft`.
pub fn config_dir() -> Option<std::path::PathBuf> {
    // Server mode (Docker) keeps its settings, queue and pairings in a
    // folder of its own.
    if let Some(d) = std::env::var_os("DOWNLOAD_CRAFT_DATA").filter(|v| !v.is_empty()) {
        return Some(std::path::PathBuf::from(d));
    }
    // Portable (a USB stick): everything in `data` next to the program.
    if let Some(d) = portable_data_dir() {
        return Some(d);
    }
    installed_config_dir()
}

/// Where an installed copy keeps its settings (AppData).
pub fn installed_config_dir() -> Option<std::path::PathBuf> {
    dirs::config_dir().map(|p| p.join(APP_SLUG))
}

/// The folder the program itself is in.
fn program_dir() -> Option<std::path::PathBuf> {
    std::env::current_exe().ok()?.parent().map(std::path::Path::to_path_buf)
}

/// The marker that makes a copy portable.
pub const PORTABLE_MARKER: &str = "portable.txt";

/// Portable mode: a `portable.txt` next to the program keeps settings, the
/// download list and the helpers in a `data` folder beside it (a copy on a
/// USB stick carries its own, and leaves nothing on the computer's disk).
/// Checked once per process.
pub fn portable_data_dir() -> Option<std::path::PathBuf> {
    static DIR: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(|| {
        let dir = program_dir()?;
        dir.join(PORTABLE_MARKER).is_file().then(|| dir.join("data"))
    })
    .clone()
}

/// Where a portable copy keeps `part` (issue #82): in its own `data` folder.
/// What is there at the `usual` place already stays in use, so nothing is
/// fetched twice and a loaded extension keeps its folder.
pub fn beside_program(part: &std::path::Path, usual: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    pick_place(portable_data_dir().map(|d| d.join(part)), usual)
}

fn pick_place(own: Option<std::path::PathBuf>, usual: Option<std::path::PathBuf>) -> Option<std::path::PathBuf> {
    match (own, usual) {
        (Some(own), Some(usual)) if !own.exists() && usual.exists() => Some(usual),
        (Some(own), _) => Some(own),
        (None, usual) => usual,
    }
}

#[test]
fn a_portable_copy_keeps_its_helpers_with_it() {
    let dir = std::env::temp_dir().join(format!("dc-portable-place-{}", std::process::id()));
    let (own, usual) = (dir.join("own"), dir.join("usual"));
    assert_eq!(pick_place(None, Some(usual.clone())), Some(usual.clone()));
    assert_eq!(pick_place(Some(own.clone()), Some(usual.clone())), Some(own.clone()));
    std::fs::create_dir_all(&usual).unwrap();
    assert_eq!(pick_place(Some(own.clone()), Some(usual.clone())), Some(usual.clone()));
    std::fs::create_dir_all(&own).unwrap();
    assert_eq!(pick_place(Some(own.clone()), Some(usual)), Some(own));
    let _ = std::fs::remove_dir_all(&dir);
}

pub fn is_portable() -> bool {
    portable_data_dir().is_some()
}

/// Turn portable mode on (copy the settings and list next to the program
/// and leave the marker) or off (copy them back, remove the marker). Takes
/// effect when Download Craft next starts. Returns what was done.
pub fn set_portable(on: bool) -> Result<String, String> {
    let dir = program_dir().ok_or("the program's folder is unknown")?;
    let marker = dir.join(PORTABLE_MARKER);
    let data = dir.join("data");
    let installed = installed_config_dir().ok_or("no settings folder on this computer")?;
    if on {
        std::fs::create_dir_all(&data).map_err(|e| format!("the program's folder cannot be written ({e}); copy Download Craft to a folder or stick you can write to first"))?;
        copy_tree(&installed, &data, false);
        std::fs::write(
            &marker,
            "Download Craft keeps its settings, download list and helpers in the \"data\" folder next to this file.\r\nDelete this file to use the copy in AppData again.\r\n",
        )
        .map_err(|e| e.to_string())?;
        Ok(format!("Portable: settings and the download list are copied to {}. Restart Download Craft to use them.", data.display()))
    } else {
        if data.is_dir() {
            copy_tree(&data, &installed, true);
        }
        std::fs::remove_file(&marker).map_err(|e| e.to_string())?;
        Ok(format!("Settings and the download list are back in {}. Restart Download Craft to use them.", installed.display()))
    }
}

/// Copy a settings folder's files into another (window slots and locks
/// stay behind). `replace`: newer files overwrite the other side's.
fn copy_tree(from: &std::path::Path, to: &std::path::Path, replace: bool) {
    let Ok(rd) = std::fs::read_dir(from) else { return };
    let _ = std::fs::create_dir_all(to);
    for e in rd.flatten() {
        let name = e.file_name();
        let n = name.to_string_lossy();
        if n == "win" || n.ends_with(".lock") {
            continue;
        }
        let (src, dst) = (e.path(), to.join(&name));
        if src.is_dir() {
            copy_tree(&src, &dst, replace);
        } else if replace || !dst.exists() {
            let _ = std::fs::copy(&src, &dst);
        }
    }
}

/// Default destination when the OS has no configured Downloads directory.
pub fn default_download_dir() -> std::path::PathBuf {
    if let Some(d) = std::env::var_os("DOWNLOAD_CRAFT_DOWNLOADS").filter(|v| !v.is_empty()) {
        return std::path::PathBuf::from(d);
    }
    dirs::download_dir().or_else(|| dirs::home_dir().map(|p| p.join("Downloads")))
        .unwrap_or_else(|| std::path::PathBuf::from("Downloads"))
}

/// Claim the single-instance slot for a standalone window (`name` values look
/// like `progress_12` / `complete_12`). Windows enforces the exclusivity and
/// releases it when the owning process ends, so a window the user closed frees
/// its slot immediately — that is what lets a later Retry pop a fresh one
/// instead of a duplicate. `None` means another process already holds it.
pub fn claim_window(name: &str) -> Option<std::fs::File> {
    let dir = config_dir()?.join("win");
    let _ = std::fs::create_dir_all(&dir);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(false);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // No other process may even open it while this handle lives.
        opts.share_mode(0);
    }
    let file = opts.open(dir.join(name)).ok()?;
    #[cfg(unix)]
    file.try_lock().ok()?;
    Some(file)
}

/// Another process holds window slot `name` (see `claim_window`): its window
/// is open. A look only: the file is opened and closed again at once, and
/// `claim_window_patiently` (the dialogs' own claim) tries again if it
/// lands in that instant.
pub fn window_held(name: &str) -> bool {
    let Some(dir) = config_dir().map(|d| d.join("win")) else { return false };
    let path = dir.join(name);
    if !path.exists() {
        return false;
    }
    match claim_window(name) {
        Some(f) => {
            drop(f);
            false
        }
        None => true,
    }
}

/// `claim_window`, tried three times 15 ms apart: another process may be
/// looking at the slot (`window_held`) at that very moment.
pub fn claim_window_patiently(name: &str) -> Option<std::fs::File> {
    for i in 0..3 {
        if let Some(f) = claim_window(name) {
            return Some(f);
        }
        if i < 2 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    None
}

/// The monitor's work area in points: the desktop minus the taskbar (and any
/// other docked bar), so a window centred inside it can never end up half
/// behind the taskbar. Falls back to the whole monitor when the work area is
/// not known yet.
pub fn work_area_rect(ctx: &egui::Context) -> Option<egui::Rect> {
    let monitor = ctx.input(|i| i.viewport().monitor_size);
    #[cfg(windows)]
    {
        // Points are pixels / (Windows' scale x the interface size): the
        // same points `OuterPosition` is read in. Windows' scale alone put a
        // zoomed window (a 4K screen at 200 %) off to the right and down.
        let zoom = ctx.zoom_factor();
        let scale = ctx
            .input(|i| i.viewport().native_pixels_per_point)
            .filter(|s| *s > 0.05)
            .map(|s| s * zoom);
        if let (Some(scale), Some((l, t, r, b))) = (scale, primary_work_area_px()) {
            let rect = egui::Rect::from_min_max(
                egui::pos2(l / scale, t / scale),
                egui::pos2(r / scale, b / scale),
            );
            // egui reports monitor_size in points; if the scaled work area
            // disagrees with it wildly the scale factor was wrong (mixed DPI),
            // so prefer the monitor rectangle in that case.
            let plausible = match monitor {
                Some(m) => {
                    rect.width() > m.x * 0.25
                        && rect.width() < m.x * 2.5
                        && rect.height() > m.y * 0.25
                        && rect.height() < m.y * 2.5
                }
                None => rect.width() > 200.0 && rect.height() > 200.0,
            };
            if plausible {
                return Some(rect);
            }
        }
    }
    monitor.map(|m| egui::Rect::from_min_size(egui::Pos2::ZERO, m))
}

/// The main screen's work area in points at Windows' own scale, asked before
/// a window exists. None elsewhere.
pub fn work_area_unzoomed() -> Option<egui::Vec2> {
    #[cfg(windows)]
    {
        let (l, t, r, b) = primary_work_area_px()?;
        // A program Windows still scales itself is told 96 and unscaled pixels, which fit together as well.
        let scale = (crate::platform::system_dpi() as f32 / 96.0).max(0.5);
        Some(egui::vec2((r - l) / scale, (b - t) / scale))
    }
    #[cfg(not(windows))]
    None
}

/// `SPI_GETWORKAREA` of the primary monitor, in physical pixels.
#[cfg(windows)]
fn primary_work_area_px() -> Option<(f32, f32, f32, f32)> {
    #[repr(C)]
    struct Rect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }
    const SPI_GETWORKAREA: u32 = 0x0030;
    #[link(name = "user32")]
    unsafe extern "system" {
        fn SystemParametersInfoW(
            action: u32,
            param: u32,
            data: *mut std::ffi::c_void,
            win_ini: u32,
        ) -> i32;
    }
    let mut r = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    let ok = unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as *mut _, 0) };
    (ok != 0).then(|| (r.left as f32, r.top as f32, r.right as f32, r.bottom as f32))
}

/// A window that opens where the user last left it (issue #27): the
/// Download File Info window and the progress window. The spot is kept in
/// ui.json under `key` as "x,y" (points).
pub struct WindowSpot {
    key: &'static str,
    saved: Option<egui::Pos2>,
    placed: bool,
    seen: Option<egui::Pos2>,
    moved_at: Option<std::time::Instant>,
}

impl WindowSpot {
    pub fn new(key: &'static str) -> Self {
        let saved = ui_pref_str(key, "").split_once(',').and_then(|(x, y)| {
            Some(egui::pos2(x.trim().parse().ok()?, y.trim().parse().ok()?))
        });
        Self { key, saved, placed: false, seen: None, moved_at: None }
    }

    /// Whether the window has a spot of its own (saved earlier, or found
    /// after the user moved it): then it stays there, not re-centred.
    pub fn has_spot(&self) -> bool {
        self.saved.is_some()
    }

    /// Call every frame with the window's size. Places it once (its saved
    /// spot when that is still on a screen, else the middle of the work
    /// area) and then remembers where the user moves it. Returns whether
    /// it has been placed.
    pub fn tick(&mut self, ctx: &egui::Context, size: egui::Vec2) -> bool {
        if !self.placed {
            self.placed = match self.saved.filter(|p| on_a_screen(ctx, *p)) {
                Some(p) => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
                    self.seen = Some(p);
                    true
                }
                None => {
                    self.saved = None;
                    self.center(ctx, size)
                }
            };
            return self.placed;
        }
        let Some(now) = ctx.input(|i| i.viewport().outer_rect).map(|r| r.min) else {
            return true;
        };
        match self.seen {
            // A few points of slack: Windows rounds a placed window to whole
            // pixels, which is not the user moving it.
            Some(was) if (now - was).length() > 3.0 => {
                self.seen = Some(now);
                self.moved_at = Some(std::time::Instant::now());
            }
            None => self.seen = Some(now),
            _ => {}
        }
        // Saved once the window has rested for a moment (not on every
        // frame of a drag).
        if self.moved_at.is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(400)) {
            self.moved_at = None;
            self.saved = Some(now);
            ui_pref_set_str(self.key, &format!("{:.0},{:.0}", now.x, now.y));
        }
        if self.moved_at.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(450));
        }
        true
    }

    /// Move the just-placed window by `by` (a second window opening beside
    /// the first); like `center`, not a move to remember.
    pub fn nudge(&mut self, ctx: &egui::Context, by: egui::Vec2) {
        if let Some(p) = self.seen {
            let q = p + by;
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(q));
            self.seen = Some(q);
            self.moved_at = None;
        }
    }

    /// Put the window in the middle of the work area; this move is the
    /// window's own, not one to remember.
    pub fn center(&mut self, ctx: &egui::Context, size: egui::Vec2) -> bool {
        match center_pos(ctx, size) {
            Some(p) => {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
                self.seen = Some(p);
                self.moved_at = None;
                true
            }
            None => false,
        }
    }

    /// The window grew (more part rows): keep its spot, moved up only as
    /// far as it takes to stay above the taskbar on the main screen.
    pub fn keep_on_screen(&mut self, ctx: &egui::Context, size: egui::Vec2) {
        let (Some(at), Some(area)) = (ctx.input(|i| i.viewport().outer_rect).map(|r| r.min), work_area_rect(ctx)) else {
            return;
        };
        if !area.contains(at) {
            return; // another screen: left as it is
        }
        let y = at.y.min((area.max.y - size.y - 32.0).max(area.min.y));
        if y < at.y - 0.5 {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(at.x, y)));
            self.seen = Some(egui::pos2(at.x, y));
            self.moved_at = None;
        }
    }
}

/// Whether a point (in points) is on one of the screens connected now: a
/// window saved on a screen that is gone opens in the middle instead.
fn on_a_screen(ctx: &egui::Context, p: egui::Pos2) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::POINT;
        use windows_sys::Win32::Graphics::Gdi::{MonitorFromPoint, MONITOR_DEFAULTTONULL};
        let scale = ctx.input(|i| i.viewport().native_pixels_per_point).filter(|s| *s > 0.05).unwrap_or(1.0) * ctx.zoom_factor();
        // A little inside the corner: the title bar must be reachable.
        let pt = POINT { x: ((p.x + 40.0) * scale) as i32, y: ((p.y + 10.0) * scale) as i32 };
        !unsafe { MonitorFromPoint(pt, MONITOR_DEFAULTTONULL) }.is_null()
    }
    #[cfg(not(windows))]
    {
        work_area_rect(ctx).is_none_or(|a| a.expand(40.0).contains(p))
    }
}

/// Put a fixed-size window in the middle of the work area. Returns `false`
/// while the monitor geometry is still unknown so callers retry next frame
/// instead of latching a bad position (Windows cascades otherwise).
pub fn center_window(ctx: &egui::Context, size: egui::Vec2) -> bool {
    match center_pos(ctx, size) {
        Some(p) => {
            ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(p));
            true
        }
        None => false,
    }
}

/// Where `center_window` puts a window of `size` (None while the monitor
/// geometry is unknown).
pub fn center_pos(ctx: &egui::Context, size: egui::Vec2) -> Option<egui::Pos2> {
    let work = work_area_rect(ctx)?;
    if work.width() < 120.0 || work.height() < 120.0 {
        return None;
    }
    // Clamp to the top-left corner: a window taller than the work area should
    // hug the top edge rather than run off the bottom.
    let x = (work.center().x - size.x / 2.0).max(work.min.x);
    let y = (work.center().y - size.y / 2.0).max(work.min.y);
    Some(egui::pos2(x, y))
}

/// Deletes a finished download's file (or a torrent's own folder) the way
/// the user chose: to the Recycle Bin (the Trash on macOS/Linux) unless
/// ui.json's `delete_for_good` is on. When the bin refuses (a network drive,
/// a removable disk without one), the file is deleted for good. Leftovers
/// such as part files never go to the bin: use `std::fs` for those.
pub fn delete_user_file(path: &std::path::Path) -> std::io::Result<()> {
    if !path.exists() {
        return Ok(());
    }
    if !ui_pref_bool("delete_for_good", false) && trash::delete(path).is_ok() && !path.exists() {
        return Ok(());
    }
    if path.is_dir() {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// Read a boolean preference out of ui.json (the main app's settings file)
/// with a default, so standalone windows honour app settings without pulling
/// in the app module.
pub fn ui_pref_bool(key: &str, default: bool) -> bool {
    ui_prefs().and_then(|v| v.get(key).and_then(|x| x.as_bool())).unwrap_or(default)
}

/// All of ui.json. The main window's process has it in memory (`pulse`):
/// the window must not wait for the disk while it draws.
pub fn ui_prefs() -> Option<std::sync::Arc<serde_json::Value>> {
    if let Some(v) = crate::pulse::prefs() {
        return Some(v);
    }
    let text = std::fs::read_to_string(config_dir()?.join("ui.json")).ok()?;
    serde_json::from_str(&text).ok().map(std::sync::Arc::new)
}

/// Read a string preference out of ui.json with a default, for the helper
/// logic that runs outside the app window (which helper executable to use).
pub fn ui_pref_str(key: &str, default: &str) -> String {
    ui_prefs()
        .and_then(|v| v.get(key).and_then(|x| x.as_str()).map(str::to_string))
        .unwrap_or_else(|| default.to_string())
}

/// Merge one boolean into ui.json, leaving every other key alone. The main app
/// watches that file's mtime and reloads it, so the change lands live.
pub fn ui_pref_set_bool(key: &str, value: bool) {
    let _guard=fs_lock("ui-settings");
    if !_guard.owned() { return; }
    let Some(p) = config_dir().map(|d| d.join("ui.json")) else {
        return;
    };
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    obj.insert(key.to_string(), serde_json::Value::Bool(value));
    if let Ok(json) = serde_json::to_string_pretty(&v) {
        let _ = atomic_write(&p, json.as_bytes());
    }
}

/// Merge one number into ui.json (the interface size from Ctrl +/-).
pub fn ui_pref_set_u64(key: &str, value: u64) {
    let _guard = fs_lock("ui-settings");
    if !_guard.owned() {
        return;
    }
    let Some(p) = config_dir().map(|d| d.join("ui.json")) else { return };
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert(key.to_string(), serde_json::json!(value));
        if let Ok(json) = serde_json::to_string_pretty(&v) {
            let _ = atomic_write(&p, json.as_bytes());
        }
    }
}

/// The interface size the user picked, if any. A bare 100 is not a pick:
/// Settings' Save used to write it for everyone.
pub fn picked_zoom(v: &serde_json::Value) -> Option<f32> {
    let n = v.get("ui_scale")?.as_u64()?;
    let picked = n != 100 || v.get("ui_scale_picked").and_then(|x| x.as_bool()).unwrap_or(false);
    picked.then(|| n.clamp(75, 300) as f32 / 100.0)
}

/// The interface size in these settings: picked, or what the main window
/// chose for its screen.
pub fn zoom_in(v: &serde_json::Value) -> f32 {
    picked_zoom(v)
        .or_else(|| Some(v.get("ui_scale_auto")?.as_u64()?.clamp(75, 300) as f32 / 100.0))
        .unwrap_or(1.0)
}

/// The interface size as a zoom factor, for every window.
pub fn ui_zoom() -> f32 {
    ui_prefs().map_or(1.0, |v| zoom_in(&v))
}

/// The size that suits a screen this wide (in points at the system's own
/// scale) when nobody picked one: a 4K screen at 100% shows tiny text.
pub fn zoom_for_screen(wide: f32) -> f32 {
    if wide >= 4400.0 {
        2.0
    } else if wide >= 3200.0 {
        1.5
    } else {
        1.0
    }
}

/// The user picked an interface size (in percent).
pub fn set_ui_scale(pct: u64) {
    ui_pref_set_bool("ui_scale_picked", true);
    ui_pref_set_u64("ui_scale", pct);
}

/// Merge one string into ui.json (used when an action commits a helper choice
/// right away, e.g. "Re-download" switching to the app's own ffmpeg).
pub fn ui_pref_set_str(key: &str, value: &str) {
    let Some(p) = config_dir().map(|d| d.join("ui.json")) else {
        return;
    };
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = v.as_object_mut() else {
        return;
    };
    obj.insert(key.to_string(), serde_json::Value::String(value.to_string()));
    if let Ok(json) = serde_json::to_string_pretty(&v) {
        let _ = atomic_write(&p, json.as_bytes());
    }
}

/// One-time migration from the legacy `idm_rust` config dir: moves
/// queue/settings/inbox files so existing installs keep their history.
/// Safe to call on every startup (no-op once migrated).
pub fn migrate_config() {
    let base = match dirs::config_dir() {
        Some(p) => p,
        None => return,
    };
    let (old, new) = (base.join(LEGACY_SLUG), base.join(APP_SLUG));
    if !new.exists() && old.exists() {
        if std::fs::create_dir_all(&new).is_ok() {
            if let Ok(entries) = std::fs::read_dir(&old) {
                for e in entries.flatten() {
                    let dest = new.join(e.file_name());
                    if !dest.exists() {
                        let _ = std::fs::rename(e.path(), &dest);
                    }
                }
            }
            // Remove the legacy dir only when fully drained.
            if std::fs::read_dir(&old).map(|mut e| e.next().is_none()).unwrap_or(false) {
                let _ = std::fs::remove_dir(&old);
            }
        }
    }
}

pub fn relative_time(dt: &chrono::DateTime<chrono::Local>) -> String {
    let secs = (chrono::Local::now() - *dt).num_seconds().max(0);
    // In the interface language ({n} is the number).
    let say = |s: &str, n: i64| crate::i18n::t(s).replace("{n}", &n.to_string());
    if secs < 60 {
        crate::i18n::t("just now").to_string()
    } else if secs < 3600 {
        say("{n} minutes ago", secs / 60)
    } else if secs < 86400 {
        say("{n} hours ago", secs / 3600)
    } else {
        say("{n} days ago", secs / 86400)
    }
}

/// Normalize a user-supplied SHA-256 hex string: trim, lowercase, strip
/// optional `sha256:` prefix. Returns "" when empty.
pub fn normalize_sha256(s: &str) -> String {
    let mut t = s.trim().to_lowercase();
    if let Some(rest) = t.strip_prefix("sha256:") {
        t = rest.trim().to_string();
    }
    t
}

/// True when `s` looks like a 64-char hex SHA-256 digest.
pub fn is_valid_sha256(s: &str) -> bool {
    let t = normalize_sha256(s);
    t.len() == 64 && t.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Compute the SHA-256 hex digest of a file (streamed, low memory).
pub fn sha256_of_file(path: &std::path::Path) -> anyhow::Result<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path)?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    use std::io::Read;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    Ok(format!("{:x}", h.finalize()))
}

/// Pick a non-colliding destination: if `dest` exists (and is not a
/// leftover `.dcpart` situation handled by the engine), append ` (1)`,
/// ` (2)`, ... before the extension. Pure clean-room implementation.
pub fn conflict_free_dest(dest: &std::path::Path) -> std::path::PathBuf {
    if !dest.exists() {
        return dest.to_path_buf();
    }
    let parent = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "download".to_string());
    let ext = dest
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    for i in 1..10000 {
        let cand = parent.join(format!("{stem} ({i}){ext}"));
        if !cand.exists() {
            return cand;
        }
    }
    dest.to_path_buf()
}

/// `film.mp4` → `film (1).mp4`, `film (2).mp4`…: the first name that is not
/// `taken`.
pub fn next_free_name(dest: &std::path::Path, taken: impl Fn(&std::path::Path) -> bool) -> Option<String> {
    let stem = dest.file_stem()?.to_string_lossy().to_string();
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..10000).map(|i| format!("{stem} ({i}){ext}")).find(|n| !taken(&dest.with_file_name(n)))
}

/// Atomically write `data` to `path` (temp file + rename) so a crash or
/// power loss never leaves a half-written queue/settings file.
/// Read a small JSON file that must not get lost (pairings). One that cannot
/// be read or is damaged comes from the copy `write_kept` keeps beside it.
pub fn read_kept<T: serde::de::DeserializeOwned>(path: &std::path::Path) -> Option<T> {
    let read = |p: &std::path::Path| {
        let s = std::fs::read_to_string(p).ok()?;
        serde_json::from_str::<T>(s.trim_start_matches('\u{feff}')).ok()
    };
    read(path).or_else(|| read(&path.with_extension("json.bak")))
}

/// Write it, and its copy after it (never both half done).
pub fn write_kept<T: serde::Serialize>(path: &std::path::Path, value: &T) {
    if let Ok(json) = serde_json::to_string_pretty(value) {
        if atomic_write(path, json.as_bytes()).is_ok() {
            let _ = atomic_write(&path.with_extension("json.bak"), json.as_bytes());
        }
    }
}

pub fn atomic_write(path: &std::path::Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() { std::fs::create_dir_all(parent)?; }
    static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {fn drop(&mut self){let _=std::fs::remove_file(&self.0);}}
    let name=path.file_name().ok_or_else(||std::io::Error::other("No state filename"))?.to_string_lossy();
    for _ in 0..100 {
        let id=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let temp=path.with_file_name(format!(".{name}.{}.{id}.tmp",std::process::id()));
        let mut options=std::fs::OpenOptions::new();options.write(true).create_new(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&temp) {
            Ok(mut file) => {
                let cleanup=Temp(temp);
                std::io::Write::write_all(&mut file,data)?;
                drop(file);
                std::fs::rename(&cleanup.0,path)?;
                if name=="ui.json" && config_dir().is_some_and(|d| d.join("ui.json")==path) {
                    crate::pulse::prefs_written(data);
                }
                return Ok(());
            }
            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("Cannot create a private state file"))
}

/// The queue and inbox can contain captured session credentials. Also protect
/// existing state files before any app, dialog, CLI or native-host mode starts.
pub fn secure_config_directory() -> std::io::Result<()> {
    #[cfg(unix)]
    if let Some(dir)=config_dir() {
        use std::os::unix::fs::{DirBuilderExt,PermissionsExt};
        let mut builder=std::fs::DirBuilder::new();builder.recursive(true).mode(0o700).create(&dir)?;
        std::fs::set_permissions(dir,std::fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// One type→folder routing rule (P3.2): comma-separated extensions map to a
/// subfolder under the save directory. First match wins (ordered in UI).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FolderRule {
    #[serde(default)]
    pub exts: String,
    #[serde(default)]
    pub folder: String,
}

impl FolderRule {
    pub fn matches(&self, filename: &str) -> bool {
        let ext = filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext.is_empty() || ext == filename.to_ascii_lowercase() {
            return false;
        }
        self.exts
            .split([',', ';', ' '])
            .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
            .any(|e| !e.is_empty() && e == ext)
    }
}

pub fn default_folder_rules() -> Vec<FolderRule> {
    vec![
        FolderRule { exts: "mp4,mkv,webm,mov,avi".into(), folder: "Video".into() },
        FolderRule { exts: "mp3,m4a,flac,ogg,wav".into(), folder: "Music".into() },
        FolderRule { exts: "png,jpg,jpeg,gif,webp,svg".into(), folder: "Image".into() },
        FolderRule { exts: "pdf,doc,docx,txt,epub".into(), folder: "Document".into() },
        FolderRule { exts: "zip,rar,7z,tar,gz".into(), folder: "Compressed".into() },
        FolderRule { exts: "exe,msi".into(), folder: "Apps".into() },
    ]
}

/// Render a rename template: {name} stem, {ext} extension with dot,
/// {date} YYYYMMDD, {host} source host. Empty/blank results fall back to
/// the original stem; the extension is preserved when missing.
pub fn apply_rename_template(tpl: &str, filename: &str, url: &str) -> String {
    let t = tpl.trim();
    if t.is_empty() {
        return filename.to_string();
    }
    let (stem, ext) = match filename.rfind('.') {
        Some(i) if i > 0 => (filename[..i].to_string(), filename[i..].to_string()),
        _ => (filename.to_string(), String::new()),
    };
    let host = url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_string()))
        .unwrap_or_default();
    let date = chrono::Local::now().format("%Y%m%d").to_string();
    let mut out = t
        .replace("{name}", &stem)
        .replace("{ext}", &ext)
        .replace("{date}", &date)
        .replace("{host}", &host);
    out = out.trim().to_string();
    if out.is_empty() || out == ext {
        return filename.to_string();
    }
    if !ext.is_empty() && !out.to_ascii_lowercase().ends_with(&ext.to_ascii_lowercase()) {
        out.push_str(&ext);
    }
    crate::engine::sanitize_filename(&out)
}

/// Position of a non-completed item writing the same destination file.
/// A fresh capture of the same video (new signed URL, same filename) must
/// refresh that entry instead of queueing a colliding duplicate: two tasks
/// on one destination fail with "already downloading elsewhere", and stale
/// part files from a different URL would corrupt resume.
pub fn find_dest_clash(items: &[DownloadItem], dest: &std::path::Path) -> Option<usize> {
    items.iter().position(|d| {
        !matches!(d.status, Status::Completed) && d.dest_path() == dest
    })
}

/// Drop resume state that belongs to a previous URL for `dest` (sidecar
/// `.dcpart`/segment files + HLS maps). Called when an entry's URL is
/// replaced: offsets from another (possibly sliced) URL must never be
/// resumed into the new file.
pub fn drop_resume_state(dest: &std::path::Path) {
    let _ = std::fs::remove_file(dest.with_extension("dcpart"));
    let _ = std::fs::remove_file(dest.with_extension("dcmeta"));
    for i in 0..16 {
        let _ = std::fs::remove_file(dest.with_extension(format!("dcpart{i}")));
    }
    let _ = std::fs::remove_file(dest.with_extension("hlsmap"));
    crate::engine::remove_partial(dest);
    let _ = std::fs::remove_file(dest.with_extension("dcftp"));
    let _ = std::fs::remove_file(dest.with_extension("dcftpparts"));
}

/// Queue a command for the main window (`cmd.json`, read by its
/// `check_cmd`): what the progress windows and the Download window send.
/// Returns whether it was written.
pub fn send_app_cmd(cmd: serde_json::Value) -> bool {
    let Some(p) = config_dir().map(|d| d.join("cmd.json")) else { return false };
    let _guard = fs_lock("cmd");
    if !_guard.owned() {
        return false;
    }
    let mut v: serde_json::Value = std::fs::read_to_string(&p)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!([]));
    let Some(arr) = v.as_array_mut() else { return false };
    arr.push(cmd);
    match serde_json::to_string_pretty(&v) {
        Ok(json) => atomic_write(&p, json.as_bytes()).is_ok(),
        Err(_) => false,
    }
}

/// Whether `new` is a fresh link to the very file `old` points at, so what is
/// already downloaded can continue: the same address, or the same server and
/// path with a new token or signature in the query (an expired link captured
/// again, "Refresh download address"). YouTube-style stream addresses share
/// one path for every quality and slice, so they never count. The engine
/// still compares the server's ETag / Last-Modified and size before it
/// continues, and starts over by itself if the file changed.
pub fn same_file_link(old: &str, new: &str) -> bool {
    if old == new {
        return true;
    }
    let (Ok(a), Ok(b)) = (url::Url::parse(old), url::Url::parse(new)) else { return false };
    let host = a.host_str().unwrap_or("").to_ascii_lowercase();
    if host.ends_with("googlevideo.com") || a.path().ends_with("/videoplayback") || a.path() == "/" {
        return false;
    }
    a.scheme() == b.scheme() && a.host_str() == b.host_str() && a.port() == b.port() && a.path() == b.path()
}

/// A row is being refreshed from `old_url` to `new_url` (or restarted after
/// failing). Keep the bytes on disk when it is the same file; drop them when
/// it is not (another file's bytes must never be resumed into this one).
/// Returns whether the partial was kept.
pub fn keep_or_drop_resume(dest: &std::path::Path, old_url: &str, new_url: &str) -> bool {
    if same_file_link(old_url, new_url) && crate::engine::has_partial(dest) {
        return true;
    }
    drop_resume_state(dest);
    false
}

/// Bytes of `dest` already on disk in an unfinished download (from its
/// resume journal), or 0.
pub fn partial_bytes(dest: &std::path::Path) -> u64 {
    let mut js = vec![downloadcraft_engine::journal_path(dest)];
    if let Some(w) = crate::engine::work_dir() {
        js.push(downloadcraft_engine::journal_path_in(dest, Some(&w)));
    }
    js.iter().filter_map(|j| downloadcraft_engine::journal_progress(j)).map(|(_, d)| d).max().unwrap_or(0)
}

// ---- saved site logins (IDM "Site logins") ----------------------------------

/// A login used automatically for one site.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SiteLogin {
    /// "example.com" (also its subdomains) or "files.example.com".
    pub host: String,
    pub user: String,
    pub pass: String,
}

#[derive(Serialize, Deserialize)]
struct StoredLogin {
    host: String,
    user: String,
    /// The password, protected for this Windows user (DPAPI) and base64'd;
    /// elsewhere base64 in a file only the user can read.
    pass: String,
}

fn logins_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("logins.json"))
}

#[cfg(windows)]
fn protect(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB};
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(&input, std::ptr::null(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), std::ptr::null(), std::ptr::null(), std::ptr::null(), 0, &mut out)
        }
    };
    if ok == 0 || out.pbData.is_null() {
        return None;
    }
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec() };
    unsafe {
        LocalFree(out.pbData as _);
    }
    Some(v)
}

#[cfg(not(windows))]
fn protect(data: &[u8], _encrypt: bool) -> Option<Vec<u8>> {
    Some(data.to_vec())
}

/// The saved logins (passwords decrypted).
/// A saved Site Grabber setup (IDM's grabber projects): run it again later
/// to pick up what the site added.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct GrabProject {
    pub name: String,
    pub url: String,
    pub exts: String,
    pub follow: bool,
    pub levels: usize,
    pub stay: bool,
}

fn grab_projects_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("grab_projects.json"))
}

pub fn grab_projects() -> Vec<GrabProject> {
    grab_projects_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_grab_projects(list: &[GrabProject]) -> bool {
    let Some(p) = grab_projects_path() else { return false };
    serde_json::to_string_pretty(list).ok().is_some_and(|j| std::fs::write(p, j).is_ok())
}

pub fn site_logins() -> Vec<SiteLogin> {
    let stored: Vec<StoredLogin> = logins_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    stored
        .into_iter()
        .filter_map(|s| {
            let pass = protect(&base64_decode(&s.pass)?, false)?;
            Some(SiteLogin { host: s.host, user: s.user, pass: String::from_utf8(pass).ok()? })
        })
        .collect()
}

/// Save the logins (passwords protected for this user).
pub fn save_site_logins(list: &[SiteLogin]) -> bool {
    let Some(p) = logins_path() else { return false };
    let stored: Vec<StoredLogin> = list
        .iter()
        .filter(|l| !l.host.trim().is_empty() && !l.user.trim().is_empty())
        .filter_map(|l| {
            Some(StoredLogin {
                host: l.host.trim().trim_start_matches("*.").to_ascii_lowercase(),
                user: l.user.trim().to_string(),
                pass: base64_encode(&protect(l.pass.as_bytes(), true)?),
            })
        })
        .collect();
    let ok = serde_json::to_string_pretty(&stored).ok().is_some_and(|j| atomic_write(&p, j.as_bytes()).is_ok());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600));
    }
    ok
}

/// The saved login for `url`'s host (or a parent domain), if any.
pub fn login_for(url: &str) -> Option<(String, String)> {
    let host = url::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
    site_logins()
        .into_iter()
        .filter(|l| host == l.host || host.ends_with(&format!(".{}", l.host)))
        .max_by_key(|l| l.host.len())
        .map(|l| (l.user, l.pass))
}

// ---- refresh download address (IDM) ----------------------------------------

/// "Refresh download address": row `id` waits (until `until`, unix seconds)
/// for the next link the browser extension sends, which then replaces its
/// expired link instead of opening a new download.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub struct RefreshWait {
    pub id: u64,
    pub until: i64,
}

fn refresh_wait_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("refresh_wait.json"))
}

/// The row waiting for a fresh link, if the wait has not run out.
pub fn refresh_wait() -> Option<RefreshWait> {
    let w: RefreshWait = serde_json::from_str(&std::fs::read_to_string(refresh_wait_path()?).ok()?).ok()?;
    (w.until > Local::now().timestamp()).then_some(w)
}

/// Start (Some) or end (None) a wait for a fresh link.
pub fn set_refresh_wait(w: Option<RefreshWait>) {
    let Some(p) = refresh_wait_path() else { return };
    match w {
        Some(w) => {
            let _ = atomic_write(&p, serde_json::to_string(&w).unwrap_or_default().as_bytes());
        }
        None => {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Bind `dest`'s single-stream resume state to a new URL for the same file
/// (a refreshed link), so the bytes already on disk are kept.
pub fn rebind_resume(dest: &std::path::Path, new_url: &str) {
    let meta = dest.with_extension("dcmeta");
    if let Some(mut v) = std::fs::read_to_string(&meta).ok().and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok()) {
        v["url"] = serde_json::Value::from(new_url);
        let _ = std::fs::write(&meta, v.to_string());
    }
}

/// Outcome of `append_to_queue`.
#[derive(Debug, Clone, PartialEq)]
pub enum AppendResult {
    /// Entry added, or an existing dead entry refreshed in place — start it.
    Added(u64),
    /// The URL is already queued and still usable (id of the existing row).
    AlreadyQueued(u64),
    /// The queue file could not be read or written. Callers must NOT fall
    /// back to "write a fresh file": that silently deletes every entry we
    /// failed to parse. Surface the message instead.
    Error(String),
}

/// Read the shared queue, tolerating a UTF-8 BOM (editors and PowerShell
/// snapshots add one and `serde_json` rejects it). A file that exists but
/// does not parse is an error — never an empty queue, or the next write
/// would destroy it.
pub fn read_queue_items(path: &std::path::Path) -> Result<Vec<DownloadItem>, String> {
    let data = match std::fs::read_to_string(path) {
        Ok(d) => d,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
    };
    let data = data.trim_start_matches('\u{feff}');
    if data.trim().is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_str(data).map_err(|e| format!("{} is not valid JSON: {e}", path.display()))
}

fn write_queue(path: &std::path::Path, items: &[DownloadItem]) -> Result<(), String> {
    let json = serde_json::to_string_pretty(items)
        .map_err(|e| format!("cannot serialize the queue: {e}"))?;
    atomic_write(path, json.as_bytes()).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

/// Whether a finished file is where it was saved (on Android also in a folder
/// only the document interface opens).
pub fn is_there(path: &std::path::Path) -> bool {
    #[cfg(target_os = "android")]
    return crate::android::there(path);
    #[cfg(not(target_os = "android"))]
    path.exists()
}

/// Is this row effectively gone — a failure, or a "Completed" row whose file
/// no longer exists? Such an entry must never block a fresh capture.
fn entry_is_dead(d: &DownloadItem) -> bool {
    match &d.status {
        Status::Failed(_) => true,
        Status::Completed => !is_there(&d.dest_path()),
        _ => false,
    }
}

/// Look up a queued URL. Returns `(id, dead)`; `dead` mirrors what
/// `append_to_queue` would do with a fresh capture of the same URL.
pub fn queued_entry(url: &str, quality: &str) -> Option<(u64, bool)> {
    let path = config_dir()?.join("queue.json");
    let items = read_queue_items(&path).ok()?;
    let d = items.into_iter().find(|d| d.url == url && same_quality(&d.quality_pref, quality))?;
    Some((d.id, entry_is_dead(&d) || picture_only(&d, "")))
}

/// Status of queue row `id`, as the queue file has it.
pub fn queued_status(id: u64) -> Option<Status> {
    let path = config_dir()?.join("queue.json");
    read_queue_items(&path).ok()?.into_iter().find(|d| d.id == id).map(|d| d.status)
}

/// Two requests for one page URL are the same download only at the same
/// quality: a YouTube watch page queued at 1080p and again at 720p is two
/// files.
pub fn same_quality(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// `d` is a Facebook post's picture as 0.15.4 saved it, without its song, and
/// the post is wanted now as the video of both (`name`): the row becomes that
/// video, the picture's file stays on the disk.
pub fn picture_only(d: &DownloadItem, name: &str) -> bool {
    let ends = |n: &str, l: &[&str]| n.trim().rsplit_once('.').is_some_and(|(_, e)| l.contains(&e.to_ascii_lowercase().as_str()));
    let video = ends(name, &["mp4"]) || crate::social::known_photo_post(&d.url).is_some_and(|p| p.0);
    video && matches!(d.status, Status::Completed) && crate::social::facebook_only_here(&d.url) && ends(&d.filename, &["jpg", "png", "webp"])
}

#[test]
fn a_posts_old_picture_does_not_stop_its_video() {
    let dir = std::env::temp_dir().join(format!("dc-picture-row-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("Post.jpg"), b"picture").unwrap();
    let queue = dir.join("queue.json");
    let link = "https://www.facebook.com/share/p/1DjGbBKCLt/";
    let row = |name: &str| DownloadItem::new(0, link.into(), name.into(), dir.to_string_lossy().into_owned(), 8);
    let mut old = row("Post.jpg");
    old.id = 7;
    old.status = Status::Completed;
    write_queue(&queue, &[old]).unwrap();
    assert!(matches!(append_to_queue_at(&queue, &mut row("Post.jpg")), AppendResult::AlreadyQueued(7)));
    assert!(matches!(append_to_queue_at(&queue, &mut row("Post.mp4")), AppendResult::Added(7)));
    let rows = read_queue_items(&queue).unwrap();
    assert!(rows.len() == 1 && rows[0].filename == "Post.mp4" && matches!(rows[0].status, Status::Queued));
    assert!(dir.join("Post.jpg").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

/// `dest`, or "name (n).ext" when another queued row (or a file on disk)
/// already owns that path.
fn dest_free_of_queue(items: &[DownloadItem], dest: &std::path::Path) -> std::path::PathBuf {
    let taken = |p: &std::path::Path| p.exists() || items.iter().any(|d| d.dest_path() == p);
    if !taken(dest) {
        return dest.to_path_buf();
    }
    let parent = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "download".to_string());
    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..1000)
        .map(|n| parent.join(format!("{stem} ({n}){ext}")))
        .find(|p| !taken(p))
        .unwrap_or_else(|| dest.to_path_buf())
}

/// Append an item to the shared queue file with a fresh id (used by the
/// standalone dialogs). Holds the queue lock across read-assign-write so
/// concurrent writers can no longer collide on ids. A non-completed entry for
/// the SAME destination file (fresh capture, new signed URL) is refreshed in
/// place — new URL/meta, progress reset — and its id is returned, so a
/// re-click never creates a colliding duplicate.
pub fn append_to_queue(item: &mut DownloadItem) -> AppendResult {
    if let Some(inner) = decode_vendor_link(&item.url) {
        if item.filename.trim().is_empty() || item.filename == filename_from_url(&item.url) {
            item.filename = filename_from_url(&inner);
        }
        item.url = inner;
    }
    // Settings → Site rules: this site's files have their own folder.
    // (the page's site counts, not only the server that keeps the file).
    if let Some(r) = crate::places::rule(&item.url, &item.page()) {
        if !item.own_dir && !r.folder.trim().is_empty() {
            item.save_dir = r.folder.trim().to_string();
        }
        if item.quality_pref.is_empty() && !r.quality.is_empty() && crate::app::has_qualities(&item.url) {
            item.quality_pref = r.quality.clone();
        }
    }
    item.filename = fit_name_to_folder(&item.save_dir, &item.filename);
    let _guard = fs_lock("queue");
    if !_guard.owned() { return AppendResult::Error("Queue is busy; retry shortly".into()); }
    let path = match config_dir() {
        Some(d) => d.join("queue.json"),
        None => return AppendResult::Error("no config directory".to_string()),
    };
    append_to_queue_at(&path, item)
}

/// Room kept for the files a download writes beside its name while it
/// runs: `<name>.dcwork\part-NN`, or yt-dlp's
/// `.download_craft_parts\<name>.f137.mp4.part`.
const PATH_SPARE: usize = 40;

/// Windows refuses a path past 260 characters (MAX_PATH) unless long paths
/// are turned on: a long video title in a deep folder failed to save. The
/// name is shortened to fit (extension and a closing " [1080p]" tag kept),
/// down to 24 characters; elsewhere it is left alone.
pub fn fit_name_to_folder(dir: &str, name: &str) -> String {
    if !cfg!(windows) {
        return name.to_string();
    }
    let dir_len = dir.trim_end_matches(['\\', '/']).encode_utf16().count() + 1;
    let room = 259usize.saturating_sub(dir_len + PATH_SPARE);
    let len = name.encode_utf16().count();
    if len <= room {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(d) if d > 0 && name.len() - d <= 12 => name.split_at(d),
        _ => (name, ""),
    };
    let (stem, tag) = match stem.rfind(" [") {
        Some(i) if stem.ends_with(']') && stem.len() - i <= 24 => stem.split_at(i),
        _ => (stem, ""),
    };
    let keep = room.max(24).saturating_sub(ext.encode_utf16().count() + tag.encode_utf16().count());
    let mut used = 0;
    let cut: String = stem
        .chars()
        .take_while(|c| {
            used += c.len_utf16();
            used <= keep
        })
        .collect();
    let cut = cut.trim_end();
    if cut.is_empty() {
        return name.to_string();
    }
    format!("{cut}{tag}{ext}")
}

/// Add a download that already finished elsewhere (the browser extension's
/// "Download in browser") as a Completed row, so it shows in the app's list
/// with Open file / Open folder. A row for the same file is not added twice.
pub fn record_finished(item: &mut DownloadItem) -> AppendResult {
    let _guard = fs_lock("queue");
    if !_guard.owned() { return AppendResult::Error("Queue is busy; retry shortly".into()); }
    let path = match config_dir() {
        Some(d) => d.join("queue.json"),
        None => return AppendResult::Error("no config directory".to_string()),
    };
    let mut items = match read_queue_items(&path) {
        Ok(v) => v,
        Err(e) => return AppendResult::Error(e),
    };
    if let Some(d) = items.iter().find(|d| d.dest_path() == item.dest_path()) {
        return AppendResult::AlreadyQueued(d.id);
    }
    item.id = next_queue_id(&path, &items);
    item.status = Status::Completed;
    items.push(item.clone());
    match write_queue(&path, &items) {
        Ok(()) => AppendResult::Added(item.id),
        Err(e) => AppendResult::Error(e),
    }
}

/// Next queue id. Ids are never reused, even after the newest row is
/// removed: the main window treats an id it has seen disappear as deleted
/// and silently drops a later row that reuses it (a dialog's "starting it"
/// then started nothing). A high-water mark beside the queue file keeps the
/// counter moving. Callers must hold the queue lock.
pub fn next_queue_id(queue_path: &std::path::Path, items: &[DownloadItem]) -> u64 {
    let mark = queue_path.with_extension("lastid");
    let last = std::fs::read_to_string(&mark)
        .ok()
        .and_then(|s| s.trim().parse::<u64>().ok())
        .unwrap_or(0);
    let id = items.iter().map(|d| d.id).max().unwrap_or(0).max(last) + 1;
    let _ = std::fs::write(&mark, id.to_string());
    id
}

/// Path-injected core of `append_to_queue` (unit-tested without touching the
/// real queue). Callers must hold the queue lock.
fn append_to_queue_at(path: &std::path::Path, item: &mut DownloadItem) -> AppendResult {
    let mut items = match read_queue_items(path) {
        Ok(v) => v,
        Err(e) => return AppendResult::Error(e),
    };
    if let Some(pos) = items.iter().position(|d| d.url == item.url && same_quality(&d.quality_pref, &item.quality_pref)) {
        // Same URL again. Reuse the row unless it is dead (failed, or finished
        // with the file gone) — then refresh it so "Start Download" always
        // works instead of dead-ending on "already in queue".
        if !entry_is_dead(&items[pos]) && !picture_only(&items[pos], &item.filename) {
            return AppendResult::AlreadyQueued(items[pos].id);
        }
        // The fresh capture's data replaces the dead row's (only identity and
        // queue settings stay): keeping the old cookie/headers/referer — the
        // very ones that expired — made the retry fail the same way.
        let old = &items[pos];
        // A failed download keeps what it already has: the same link (or a
        // fresh one to the same file) continues from there.
        let kept = !matches!(old.status, Status::Completed)
            && old.dest_path() == item.dest_path()
            && keep_or_drop_resume(&old.dest_path(), &old.url, &item.url);
        if !kept {
            drop_resume_state(&old.dest_path());
        }
        let mut fresh = item.clone();
        fresh.id = old.id;
        fresh.created_at = old.created_at;
        fresh.priority = old.priority;
        fresh.start_at = old.start_at.clone();
        fresh.downloaded_bytes = if kept { partial_bytes(&old.dest_path()) } else { 0 };
        fresh.speed_bps = 0.0;
        fresh.status = Status::Queued;
        fresh.selected = false;
        let id = fresh.id;
        item.id = id;
        items[pos] = fresh;
        return match write_queue(path, &items) {
            Ok(()) => AppendResult::Added(id),
            Err(e) => AppendResult::Error(e),
        };
    }
    // Another quality of the same page wanting the same file name gets its
    // own name instead of taking over that row.
    if let Some(pos) = find_dest_clash(&items, &item.dest_path()) {
        // A different download (another quality, or another URL while that
        // row is running or paused) gets its own name. Taking over an active
        // row swapped its URL and deleted its partial files mid-transfer.
        let active = matches!(items[pos].status, Status::Downloading | Status::Paused);
        if (items[pos].url == item.url && !same_quality(&items[pos].quality_pref, &item.quality_pref))
            || (active && items[pos].url != item.url)
        {
            let free = dest_free_of_queue(&items, &item.dest_path());
            if let Some(name) = free.file_name() {
                item.filename = name.to_string_lossy().to_string();
            }
        }
    }
    if let Some(pos) = find_dest_clash(&items, &item.dest_path()) {
        let id = items[pos].id;
        let created = items[pos].created_at;
        let fresh_url = item.url.clone();
        let same_url = items[pos].url == fresh_url;
        let old_url = std::mem::replace(&mut items[pos].url, fresh_url);
        items[pos].filename = item.filename.clone();
        items[pos].save_dir = item.save_dir.clone();
        items[pos].referer = std::mem::take(&mut item.referer);
        items[pos].cookie = std::mem::take(&mut item.cookie);
        items[pos].extra_headers = std::mem::take(&mut item.extra_headers);
        items[pos].username = std::mem::take(&mut item.username);
        items[pos].password = std::mem::take(&mut item.password);
        if !item.proxy.trim().is_empty() {
            items[pos].proxy = std::mem::take(&mut item.proxy);
        }
        let checksum_changed = items[pos].checksum_sha256 != item.checksum_sha256;
        items[pos].checksum_sha256 = std::mem::take(&mut item.checksum_sha256);
        items[pos].pair_url = std::mem::take(&mut item.pair_url);
        items[pos].pair_mime = std::mem::take(&mut item.pair_mime);
        items[pos].quality_pref = std::mem::take(&mut item.quality_pref);
        items[pos].duration_secs = item.duration_secs;
        items[pos].expects_audio = item.expects_audio;
        items[pos].max_retries = item.max_retries;
        items[pos].timeout_secs = item.timeout_secs;
        if checksum_changed {
            // New checksum, new latch: the repair retry applies per digest.
            items[pos].checksum_repaired = false;
        }
        items[pos].overwrite_existing = item.overwrite_existing;
        items[pos].total_bytes = item.total_bytes;
        items[pos].resolution = String::new();
        if !same_url {
            // A fresh link to the same file continues; different bytes (or
            // a slice of them) never resume old parts.
            let dp = items[pos].dest_path();
            items[pos].downloaded_bytes =
                if keep_or_drop_resume(&dp, &old_url, &items[pos].url) { partial_bytes(&dp) } else { 0 };
        }
        items[pos].speed_bps = 0.0;
        items[pos].status = Status::Queued;
        items[pos].created_at = created;
        return match write_queue(path, &items) {
            Ok(()) => AppendResult::Added(id),
            Err(e) => AppendResult::Error(e),
        };
    }
    let id = next_queue_id(path, &items);
    item.id = id;
    item.status = Status::Queued;
    items.push(item.clone());
    match write_queue(path, &items) {
        Ok(()) => AppendResult::Added(id),
        Err(e) => AppendResult::Error(e),
    }
}

/// Lists a file that is already complete (sent from another device): a
/// new row as Completed, never started.
pub fn append_finished(item: &mut DownloadItem) -> AppendResult {
    let _guard = fs_lock("queue");
    if !_guard.owned() {
        return AppendResult::Error("Queue is busy; retry shortly".into());
    }
    let Some(path) = config_dir().map(|d| d.join("queue.json")) else { return AppendResult::Error("no config directory".to_string()) };
    let mut items = match read_queue_items(&path) {
        Ok(v) => v,
        Err(e) => return AppendResult::Error(e),
    };
    let id = next_queue_id(&path, &items);
    item.id = id;
    item.status = Status::Completed;
    items.push(item.clone());
    match write_queue(&path, &items) {
        Ok(()) => AppendResult::Added(id),
        Err(e) => AppendResult::Error(e),
    }
}

/// Adds a backup's downloads to the list at `path` (Settings → Back up and
/// move). A download already in the list (same link and quality, or same
/// file) is skipped; the rest get new numbers, and unfinished ones come in
/// paused (never started by themselves on another computer). The main app
/// merges new numbers in by itself. Returns how many were added.
pub fn import_queue_items(path: &std::path::Path, new: Vec<DownloadItem>) -> Result<usize, String> {
    let _guard = fs_lock("queue");
    if !_guard.owned() {
        return Err("The download list is busy; try again in a moment.".into());
    }
    let mut items = read_queue_items(path)?;
    let mut added = 0;
    for mut it in new {
        if items.iter().any(|d| (d.url == it.url && same_quality(&d.quality_pref, &it.quality_pref)) || d.dest_path() == it.dest_path()) {
            continue;
        }
        it.id = next_queue_id(path, &items);
        if !matches!(it.status, Status::Completed | Status::Failed(_)) {
            it.status = Status::Paused;
        }
        it.speed_bps = 0.0;
        it.selected = false;
        items.push(it);
        added += 1;
    }
    if added > 0 {
        write_queue(path, &items)?;
    }
    Ok(added)
}

/// A daily speed window (P3.4): HH:MM–HH:MM at `limit_kbps` (0 = full speed).
/// Overnight ranges (22:00–06:00) wrap midnight.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SpeedWindow {
    #[serde(default = "SpeedWindow::d02")]
    pub start: String,
    #[serde(default = "SpeedWindow::d06")]
    pub end: String,
    #[serde(default)]
    pub limit_kbps: u64,
}

impl SpeedWindow {
    fn d02() -> String {
        "02:00".to_string()
    }
    fn d06() -> String {
        "06:00".to_string()
    }
    pub fn start_min(&self) -> Option<u16> {
        parse_hhmm(&self.start)
    }
    pub fn end_min(&self) -> Option<u16> {
        parse_hhmm(&self.end)
    }
    pub fn active_at(&self, now_min: u16) -> bool {
        match (self.start_min(), self.end_min()) {
            (Some(s), Some(e)) => {
                if s <= e {
                    now_min >= s && now_min < e
                } else {
                    now_min >= s || now_min < e
                }
            }
            _ => false,
        }
    }
}

pub fn parse_hhmm(s: &str) -> Option<u16> {
    let (h, m) = s.trim().split_once(':')?;
    let h: u16 = h.parse().ok()?;
    let m: u16 = m.parse().ok()?;
    if h > 23 || m > 59 {
        return None;
    }
    Some(h * 60 + m)
}

/// True when `latest` is newer than `current` (`v` prefix + whitespace OK).
pub fn is_newer_version(current: &str, latest: &str) -> bool {
    fn parts(s: &str) -> Vec<u64> {
        s.trim()
            .trim_start_matches(['v', 'V'])
            .split(|c| c == '.' || c == '-' || c == '+')
            .filter_map(|p| {
                p.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u64>()
                    .ok()
            })
            .collect()
    }
    let (a, b) = (parts(current), parts(latest));
    let n = a.len().max(b.len()).max(1);
    for i in 0..n {
        let (x, y) = (*a.get(i).unwrap_or(&0), *b.get(i).unwrap_or(&0));
        if x != y {
            return y > x;
        }
    }
    false
}

/// The release asset for this kind of system: `os` is "windows", "macos"
/// or "linux"; on Linux `linux_kind` is the package wanted first
/// ("appimage", "deb" or "rpm"). A Mac got the Windows zip before (#41).
pub fn pick_os_asset(v: &serde_json::Value, os: &str, linux_kind: &str) -> Option<String> {
    pick_os_asset_for(v, os, linux_kind, std::env::consts::ARCH)
}

/// The processor a release file is for, from its name: "arm64", "x64",
/// "x86", or "" when the name does not say (older releases: x64).
pub fn asset_cpu(name: &str) -> &'static str {
    let l = name.to_ascii_lowercase();
    if l.contains("arm64") || l.contains("aarch64") {
        "arm64"
    } else if l.contains("x86_64") || l.contains("x64") || l.contains("amd64") {
        "x64"
    } else if l.contains("x86") || l.contains("i686") || l.contains("win32") {
        "x86"
    } else {
        ""
    }
}

/// Rust's name of a processor (`std::env::consts::ARCH`) as release files
/// spell it.
pub fn release_cpu(arch: &str) -> &'static str {
    match arch {
        "aarch64" => "arm64",
        "x86" => "x86",
        _ => "x64",
    }
}

/// [`pick_os_asset`] for a given processor (`std::env::consts::ARCH`).
/// Only files for that processor are taken (a file whose name says none
/// counts as x64). Windows on ARM falls back to the x64 build, which it
/// runs emulated; 32-bit Windows has no fallback.
pub fn pick_os_asset_for(v: &serde_json::Value, os: &str, linux_kind: &str, arch: &str) -> Option<String> {
    if os == "windows" {
        return pick_windows_asset_for(v, arch);
    }
    if os == "android" {
        // One APK for every phone processor.
        return v.get("assets")?.as_array()?.iter().find_map(|a| {
            let n = a.get("name")?.as_str()?.to_ascii_lowercase();
            (n.ends_with(".apk") && !n.contains("symbols")).then(|| a.get("browser_download_url")?.as_str().map(str::to_string))?
        });
    }
    let want = release_cpu(arch);
    let fits = |n: &str| {
        let cpu = asset_cpu(n);
        cpu == want || (cpu.is_empty() && want == "x64") || os == "macos"
    };
    let assets = v.get("assets")?.as_array()?;
    let names: Vec<(String, &str)> = assets
        .iter()
        .filter_map(|a| Some((a.get("name")?.as_str()?.to_ascii_lowercase(), a.get("browser_download_url")?.as_str()?)))
        .filter(|(n, _)| fits(n) && !n.contains("symbols"))
        .collect();
    let find = |f: &dyn Fn(&str) -> bool| names.iter().find(|(n, _)| f(n)).map(|(_, u)| u.to_string());
    match os {
        "macos" => find(&|n| (n.contains("macos") || n.contains("darwin")) && (n.ends_with(".zip") || n.ends_with(".dmg"))),
        "linux" => {
            let appimage = |n: &str| n.ends_with(".appimage");
            let deb = |n: &str| n.ends_with(".deb");
            let rpm = |n: &str| n.ends_with(".rpm");
            let pacman = |n: &str| n.ends_with(".pkg.tar.zst");
            let first: &dyn Fn(&str) -> bool = match linux_kind {
                "deb" => &deb,
                "rpm" => &rpm,
                "pacman" => &pacman,
                _ => &appimage,
            };
            find(first).or_else(|| find(&appimage)).or_else(|| find(&deb)).or_else(|| find(&rpm))
        }
        _ => None,
    }
}

/// Pick the portable Windows asset from a GitHub `releases/latest` payload
/// (P5): a `.zip` whose name mentions windows (+64-bit when several).
/// Pure helper, fixture-tested below.
pub fn pick_windows_asset(v: &serde_json::Value) -> Option<String> {
    pick_windows_asset_for(v, std::env::consts::ARCH)
}

/// [`pick_windows_asset`] for a given processor (`std::env::consts::ARCH`).
pub fn pick_windows_asset_for(v: &serde_json::Value, arch: &str) -> Option<String> {
    let want = release_cpu(arch);
    let own = pick_windows_cpu(v, want);
    if own.is_none() && want == "arm64" {
        return pick_windows_cpu(v, "x64");
    }
    own
}

/// This copy is the Windows 7 build (Rust's `x86_64-win7-windows-msvc`).
const WIN7_BUILD: bool = cfg!(target_vendor = "win7");

fn pick_windows_cpu(v: &serde_json::Value, want: &str) -> Option<String> {
    let assets = v.get("assets")?.as_array()?;
    let names: Vec<(&str, &str)> = assets
        .iter()
        .filter_map(|a| {
            let name = a.get("name")?.as_str()?;
            let url = a.get("browser_download_url")?.as_str()?;
            Some((name, url))
        })
        // Debugging symbols for freeze reports are never an update.
        .filter(|(n, _)| !n.to_ascii_lowercase().contains("symbols"))
        // The Windows 7 build updates only to the Windows 7 build, and the
        // others never to it (each runs only where it was made for).
        .filter(|(n, _)| n.to_ascii_lowercase().contains("win7") == WIN7_BUILD)
        .filter(|(n, _)| {
            let cpu = asset_cpu(n);
            cpu == want || (cpu.is_empty() && want == "x64")
        })
        .collect();
    let is_zip = |n: &str| n.to_ascii_lowercase().ends_with(".zip");
    let is_win = |n: &str| n.to_ascii_lowercase().contains("windows");
    let is_64 = |n: &str| {
        let l = n.to_ascii_lowercase();
        l.contains("x86_64") || l.contains("x64")
    };
    // Portable build first, then any 64-bit windows zip, then any windows
    // zip, then any zip at all.
    let portable = names
        .iter()
        .find(|(n, _)| is_zip(n) && is_win(n) && n.to_ascii_lowercase().contains("portable"));
    let win64 = names.iter().find(|(n, _)| is_zip(n) && is_win(n) && is_64(n));
    let win = names.iter().find(|(n, _)| is_zip(n) && is_win(n));
    let any = names.iter().find(|(n, _)| is_zip(n));
    portable
        .or(win64)
        .or(win)
        .or(any)
        .map(|(_, u)| u.to_string())
}

#[cfg(test)]
mod mime_ext_tests {
    use super::with_mime_ext;

    #[test]
    fn a_name_without_an_extension_takes_the_mime_one() {
        assert_eq!(with_mime_ext("7DKFBPEAVXB9VHPBCH8B5AGB30", "image/jpeg"), "7DKFBPEAVXB9VHPBCH8B5AGB30.jpg");
        assert_eq!(with_mime_ext("photo", "image/avif; q=1"), "photo.avif");
        assert_eq!(with_mime_ext("photo.webp", "image/jpeg"), "photo.webp");
        assert_eq!(with_mime_ext("report.final.pdf", "application/pdf"), "report.final.pdf");
        // "v1.2 release" has no real extension (a space and a long tail).
        assert_eq!(with_mime_ext("v1.2 release notes", "application/pdf"), "v1.2 release notes.pdf");
        assert_eq!(with_mime_ext("blob", "application/octet-stream"), "blob");
        assert_eq!(with_mime_ext("", "image/png"), "");
    }
}

#[cfg(test)]
mod vendor_link_tests {
    use super::*;

    #[test]
    fn thunder_flashget_and_qqdl_links_open() {
        // thunder:// = base64("AA" + link + "ZZ")
        assert_eq!(
            decode_vendor_link("thunder://QUFodHRwOi8vZXhhbXBsZS5jb20vYS56aXBaWg==").as_deref(),
            Some("http://example.com/a.zip")
        );
        // flashget:// = base64("[FLASHGET]" + link + "[FLASHGET]") + "&tail"
        assert_eq!(
            decode_vendor_link("Flashget://W0ZMQVNIR0VUXWh0dHA6Ly9leGFtcGxlLmNvbS9hLnppcFtGTEFTSEdFVF0=&123").as_deref(),
            Some("http://example.com/a.zip")
        );
        assert_eq!(decode_vendor_link("qqdl://aHR0cDovL2V4YW1wbGUuY29tL2EuemlwL2I=").as_deref(), Some("http://example.com/a.zip/b"));
        assert!(decode_vendor_link("https://example.com/a.zip").is_none());
        assert!(decode_vendor_link("thunder://bm90IGEgbGluaw==").is_none(), "not a link inside");
        assert!(is_download_url("thunder://QUFodHRwOi8vZXhhbXBsZS5jb20vYS56aXBaWg=="));
        assert_eq!(plain_link(" https://x.y/z "), "https://x.y/z");
    }
}

#[cfg(test)]
mod recycle_bin_tests {
    /// Ignored by default: it really puts a tiny file in the Recycle Bin.
    /// `cargo test --release deleted_file_goes_to_the_bin -- --ignored`
    #[test]
    #[ignore]
    fn deleted_file_goes_to_the_bin() {
        let dir = std::env::temp_dir().join(format!("dc-bin-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Download Craft bin test.txt");
        std::fs::write(&f, b"test").unwrap();
        super::delete_user_file(&f).unwrap();
        assert!(!f.exists());
        // A torrent's own folder goes the same way.
        let sub = dir.join("Torrent folder");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(sub.join("a.bin"), b"x").unwrap();
        super::delete_user_file(&sub).unwrap();
        assert!(!sub.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod stream_name_tests {
    use super::filename_from_url;
    #[test]
    fn a_stream_is_named_after_its_video_not_index_m3u8() {
        assert_eq!(filename_from_url("https://cdn.example/movies/spider-man-brand-new-day.mp4/index.m3u8"), "spider-man-brand-new-day.mp4");
        assert_eq!(filename_from_url("https://cdn.example/hls/My%20Film/720p/index.m3u8?token=1"), "My Film.mp4");
        assert_eq!(filename_from_url("https://cdn.example/a/trailer.m3u8"), "trailer.mp4");
        assert_eq!(filename_from_url("https://cdn.example/9f8e7d6c5b4a39281706f5e4d3c2b1a0/master.m3u8"), "video.mp4");
        assert_eq!(filename_from_url("https://cdn.example/show/ep1/manifest.mpd"), "ep1.mp4");
        // Ordinary files are untouched.
        assert_eq!(filename_from_url("https://cdn.example/files/setup.exe"), "setup.exe");
    }
}

#[cfg(test)]
mod path_fit_tests {
    #[test]
    #[cfg(windows)]
    fn a_long_title_fits_under_max_path() {
        let dir = format!("C:\\Users\\someone\\{}", "Deep Folder\\".repeat(8));
        let name = format!("{} [1080p].mp4", "A very long video title ".repeat(12));
        let fit = super::fit_name_to_folder(&dir, &name);
        let full = std::path::Path::new(&dir).join(&fit);
        assert!(full.to_string_lossy().len() + super::PATH_SPARE <= 259, "{fit}");
        assert!(fit.ends_with(" [1080p].mp4"), "{fit}");
        assert_eq!(super::fit_name_to_folder("C:\\Downloads", "short.zip"), "short.zip");
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_failure_names_its_next_step() {
        assert!(failure_next_step("HTTP 403 Forbidden (link expired)").contains("expired"));
        assert!(failure_next_step("There is not enough space on the disk. (os error 112)").contains("disk is full"));
        assert!(failure_next_step("Sign in to confirm you're not a bot").contains("sign-in"));
        assert!(failure_next_step("something odd").starts_with("Retry"));
    }

    #[test]
    fn device_names_never_become_files() {
        assert_eq!(crate::engine::sanitize_filename("CON.txt"), "_CON.txt");
        assert_eq!(crate::engine::sanitize_filename("nul"), "_nul");
        assert_eq!(crate::engine::sanitize_filename("com1.mp4"), "_com1.mp4");
        assert_eq!(crate::engine::sanitize_filename("console.mp4"), "console.mp4");
        assert_eq!(crate::engine::sanitize_filename("C:evil.dll"), "C_evil.dll");
    }

    use super::*;

    /// Issue #70: a 4K screen's automatic size reaches every window, also
    /// when Settings' Save had written 100 before.
    #[test]
    fn the_interface_size_of_every_window() {
        let zoom = |v: serde_json::Value| zoom_in(&v);
        assert_eq!(zoom(serde_json::json!({})), 1.0);
        assert_eq!(zoom(serde_json::json!({ "ui_scale_auto": 150 })), 1.5);
        assert_eq!(zoom(serde_json::json!({ "ui_scale": 100, "ui_scale_auto": 150 })), 1.5);
        assert_eq!(zoom(serde_json::json!({ "ui_scale": 100, "ui_scale_picked": true, "ui_scale_auto": 150 })), 1.0);
        assert_eq!(zoom(serde_json::json!({ "ui_scale": 125, "ui_scale_auto": 150 })), 1.25);
        assert_eq!((zoom_for_screen(1920.0), zoom_for_screen(3840.0), zoom_for_screen(5120.0)), (1.0, 1.5, 2.0));
    }

    #[test]
    fn queue_start_times() {
        use chrono::TimeZone;
        let at = |h, m| Local.with_ymd_and_hms(2026, 10, 21, h, m, 0).unwrap();
        // Blank means now; a time already past also means now.
        assert!(start_at_due("", at(10, 0)));
        assert!(start_at_due("08:30", at(10, 0)));
        assert!(start_at_due("10:00", at(10, 0)));
        // A later clock time holds the row back.
        assert!(!start_at_due("23:30", at(10, 0)));
        // Garbage never blocks a download forever.
        assert!(start_at_due("later", at(10, 0)));
    }

    #[test]
    fn categories() {
        assert_eq!(category_of("a.mp3"), "Music");
        assert_eq!(category_of("a.MP4"), "Video");
        assert_eq!(category_of("a.png"), "Image");
        assert_eq!(category_of("a.pdf"), "Document");
        assert_eq!(category_of("a.zip"), "Compressed");
        assert_eq!(category_of("a.exe"), "Apps");
        assert_eq!(category_of("a.xyz"), "Other");
        assert_eq!(category_of("noext"), "Other");
    }

    #[test]
    fn queue_read_tolerates_bom_and_flags_corruption() {
        let dir = std::env::temp_dir().join("dc_queue_read_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("queue.json");

        // Missing file = empty queue, not an error.
        let _ = std::fs::remove_file(&p);
        assert_eq!(read_queue_items(&p).unwrap().len(), 0);

        // A UTF-8 BOM (editors/PowerShell snapshots add one) must not make the
        // queue look empty — treating it as empty is how a rewrite silently
        // deletes every existing row.
        let item = DownloadItem::new(
            1,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        let json = serde_json::to_string_pretty(&vec![item]).unwrap();
        std::fs::write(&p, format!("\u{feff}{json}")).unwrap();
        let items = read_queue_items(&p).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].url, "https://e.com/a.zip");

        // Genuine corruption is an error, never an empty list: callers must
        // refuse to write rather than wipe the queue.
        std::fs::write(&p, "{ not json").unwrap();
        assert!(read_queue_items(&p).is_err());

        // A blank file is an empty queue.
        std::fs::write(&p, "  \n").unwrap();
        assert_eq!(read_queue_items(&p).unwrap().len(), 0);
    }

    #[test]
    fn dead_entries_do_not_block_requeue() {
        let dir = std::env::temp_dir().join("dc_dead_entry_test");
        let _ = std::fs::create_dir_all(&dir);
        let mut item = DownloadItem::new(
            1,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );

        // Finished with the file present = live (must not be re-downloaded).
        item.status = Status::Completed;
        std::fs::write(item.dest_path(), b"x").unwrap();
        assert!(!entry_is_dead(&item));

        // Finished with the file GONE = dead: a re-capture must be allowed.
        std::fs::remove_file(item.dest_path()).unwrap();
        assert!(entry_is_dead(&item));

        // Failed is dead even when a partial file lingers.
        std::fs::write(item.dest_path(), b"y").unwrap();
        item.status = Status::Failed("early end".into());
        assert!(entry_is_dead(&item));

        // Live states are never dead.
        for s in [Status::Queued, Status::Downloading, Status::Paused] {
            item.status = s;
            assert!(!entry_is_dead(&item));
        }
    }

    #[test]
    fn dead_row_is_refreshed_not_blocked() {
        let dir = std::env::temp_dir().join("dc_append_dead_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("queue.json");

        // A finished row whose file is gone must not block a re-download.
        let mut old = DownloadItem::new(
            1,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        old.status = Status::Completed;
        old.downloaded_bytes = 999;
        std::fs::write(&p, serde_json::to_string_pretty(&vec![old]).unwrap()).unwrap();

        let mut fresh = DownloadItem::new(
            0,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        fresh.total_bytes = Some(1024);
        assert_eq!(append_to_queue_at(&p, &mut fresh), AppendResult::Added(1));

        let items = read_queue_items(&p).unwrap();
        assert_eq!(items.len(), 1, "must refresh in place, not duplicate");
        assert_eq!(items[0].id, 1);
        assert!(matches!(items[0].status, Status::Queued));
        assert_eq!(items[0].downloaded_bytes, 0);
        assert_eq!(items[0].total_bytes, Some(1024));

        // A live row is reused, not duplicated.
        let mut again = DownloadItem::new(
            0,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        assert_eq!(append_to_queue_at(&p, &mut again), AppendResult::AlreadyQueued(1));
        assert_eq!(read_queue_items(&p).unwrap().len(), 1);
    }

    #[test]
    fn a_failed_row_captured_again_keeps_its_bytes() {
        let dir = std::env::temp_dir().join("dc_append_failed_resume_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("queue.json");
        let dest = dir.join("big.zip");
        // A partial with 600 of 1000 bytes on disk.
        std::fs::write(downloadcraft_engine::data_path(&dest), vec![0u8; 1000]).unwrap();
        std::fs::write(
            downloadcraft_engine::journal_path(&dest),
            format!(
                r#"{{"v":1,"key":{},"total":1000,"etag":null,"last_modified":null,"remaining":[[600,1000]]}}"#,
                serde_json::to_string(&dest.to_string_lossy()).unwrap()
            ),
        )
        .unwrap();
        let row = |url: &str| DownloadItem::new(0, url.into(), "big.zip".into(), dir.to_string_lossy().into(), 8);
        let mut old = row("https://e.com/big.zip?token=old");
        old.id = 1;
        old.status = Status::Failed("connection lost".into());
        old.downloaded_bytes = 600;
        std::fs::write(&p, serde_json::to_string_pretty(&vec![old]).unwrap()).unwrap();

        // The same link again: continues from 600.
        assert_eq!(append_to_queue_at(&p, &mut row("https://e.com/big.zip?token=old")), AppendResult::Added(1));
        let items = read_queue_items(&p).unwrap();
        assert_eq!(items[0].downloaded_bytes, 600);
        assert!(crate::engine::has_partial(&dest));

        // A fresh token for the same file (a refreshed link): still kept.
        let mut items = read_queue_items(&p).unwrap();
        items[0].status = Status::Failed("link expired".into());
        std::fs::write(&p, serde_json::to_string_pretty(&items).unwrap()).unwrap();
        assert_eq!(append_to_queue_at(&p, &mut row("https://e.com/big.zip?token=new")), AppendResult::Added(1));
        assert!(crate::engine::has_partial(&dest));

        // Another file into the same name: the old bytes go.
        let mut items = read_queue_items(&p).unwrap();
        items[0].status = Status::Paused;
        std::fs::write(&p, serde_json::to_string_pretty(&items).unwrap()).unwrap();
        let _ = append_to_queue_at(&p, &mut row("https://other.org/big.zip"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn fresh_links_to_the_same_file() {
        assert!(same_file_link("https://e.com/a.zip?t=1", "https://e.com/a.zip?t=2"));
        assert!(same_file_link("https://e.com/a.zip", "https://e.com/a.zip"));
        assert!(!same_file_link("https://e.com/a.zip", "https://e.com/b.zip"));
        assert!(!same_file_link("https://e.com/a.zip", "https://f.com/a.zip"));
        assert!(!same_file_link(
            "https://r1.googlevideo.com/videoplayback?itag=137",
            "https://r1.googlevideo.com/videoplayback?itag=22"
        ));
    }

    #[test]
    fn other_quality_of_one_page_is_its_own_download() {
        let dir = std::env::temp_dir().join("dc_append_quality_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("queue.json");
        std::fs::write(&p, "[]").unwrap();
        let page = "https://www.youtube.com/watch?v=x";
        let item = |q: &str| {
            let mut d = DownloadItem::new(0, page.into(), "Video.mp4".into(), dir.to_string_lossy().into(), 8);
            d.quality_pref = q.into();
            d
        };
        assert_eq!(append_to_queue_at(&p, &mut item("1080p")), AppendResult::Added(1));
        // Same page, other quality, same suggested name: a second row with
        // its own file, never "already queued" or a takeover of row 1.
        assert_eq!(append_to_queue_at(&p, &mut item("720p")), AppendResult::Added(2));
        let items = read_queue_items(&p).unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].quality_pref, "1080p");
        assert_eq!(items[0].filename, "Video.mp4");
        assert_eq!(items[1].filename, "Video (1).mp4");
        // The same quality again is still a duplicate.
        assert_eq!(append_to_queue_at(&p, &mut item("720P")), AppendResult::AlreadyQueued(2));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removed_ids_are_never_reused() {
        let dir = std::env::temp_dir().join("dc_append_ids_test");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("queue.json");
        std::fs::write(&p, "[]").unwrap();
        let item = |n: &str| DownloadItem::new(0, format!("https://e.com/{n}"), n.into(), dir.to_string_lossy().into(), 8);
        assert_eq!(append_to_queue_at(&p, &mut item("a.zip")), AppendResult::Added(1));
        assert_eq!(append_to_queue_at(&p, &mut item("b.zip")), AppendResult::Added(2));
        // The newest row is removed (CLI `remove`, main window delete)…
        let mut items = read_queue_items(&p).unwrap();
        items.retain(|d| d.id != 2);
        write_queue(&p, &items).unwrap();
        // …and the next capture must not inherit its id.
        assert_eq!(append_to_queue_at(&p, &mut item("c.zip")), AppendResult::Added(3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_queue_is_never_wiped() {
        let dir = std::env::temp_dir().join("dc_append_corrupt_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("queue.json");
        std::fs::write(&p, "!!! not json !!!").unwrap();
        let before = std::fs::read_to_string(&p).unwrap();

        let mut item = DownloadItem::new(
            0,
            "https://e.com/a.zip".into(),
            "a.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        assert!(matches!(
            append_to_queue_at(&p, &mut item),
            AppendResult::Error(_)
        ));
        assert_eq!(
            std::fs::read_to_string(&p).unwrap(),
            before,
            "an unreadable queue must be left untouched, never overwritten"
        );
    }

    #[test]
    fn bom_queue_rows_survive_append() {
        let dir = std::env::temp_dir().join("dc_append_bom_test");
        let _ = std::fs::create_dir_all(&dir);
        let p = dir.join("queue.json");
        let keep = DownloadItem::new(
            7,
            "https://e.com/keep.zip".into(),
            "keep.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        std::fs::write(
            &p,
            format!("\u{feff}{}", serde_json::to_string_pretty(&vec![keep]).unwrap()),
        )
        .unwrap();

        let mut item = DownloadItem::new(
            0,
            "https://e.com/new.zip".into(),
            "new.zip".into(),
            dir.to_string_lossy().into(),
            8,
        );
        assert!(matches!(
            append_to_queue_at(&p, &mut item),
            AppendResult::Added(_)
        ));
        let urls: Vec<String> = read_queue_items(&p)
            .unwrap()
            .into_iter()
            .map(|d| d.url)
            .collect();
        assert!(
            urls.contains(&"https://e.com/keep.zip".to_string()),
            "existing rows must survive a BOM"
        );
        assert!(urls.contains(&"https://e.com/new.zip".to_string()));
    }

    #[test]
    fn byte_formats() {
        assert_eq!(format_bytes(0), "0 B");
        assert_eq!(format_bytes(1536), "1.50 KB");
        assert_eq!(format_bytes(1024 * 1024 * 927 + 1024 * 1024 / 2), "927.50 MB");
        assert_eq!(format_speed(0.0), "-");
        assert_eq!(format_speed(1024.0 * 1024.0 * 4.91), "4.91 MB/s");
    }

    #[test]
    fn url_checks() {
        assert!(is_download_url("https://example.com/f.zip"));
        assert!(is_download_url("ftp://example.com/f.zip"));
        assert!(is_download_url("ftps://example.com/f.zip"));
        assert!(!is_download_url("not a url"));
        assert_eq!(filename_from_url("https://h/x/my%20file.zip?a=b"), "my file.zip");
        assert_eq!(filename_from_url("https://h/x/%D9%81%D8%A7%D8%B1%D8%B3%DB%8C.mp3"), "فارسی.mp3");
        // placeholders and raw hashes fall back instead of becoming the name
        let fb = filename_from_url("https://h/watch?v=x");
        assert!(fb.starts_with("download_") && fb.ends_with(".bin"), "{fb}");
        assert_eq!(filename_from_url("https://h/v/abc123/videoplayback?x=1"), "abc123");
        // numeric IDs and reel paths are not names either (P1)
        let reel = filename_from_url("https://www.facebook.com/reel/1130540689426081");
        assert!(reel.starts_with("download_"), "{reel}");
        let posts = filename_from_url("https://www.facebook.com/posts/12345");
        assert!(posts.starts_with("download_"), "{posts}");
        // real file tails still win over placeholder parents
        assert_eq!(
            filename_from_url("https://scontent.xx.fbcdn.net/o1/v/t2/AQabc123.mp4?oh=1&oe=2"),
            "AQabc123.mp4"
        );
    }

    #[test]
    fn mime_naming_matrix() {
        // P1: extension-from-MIME only rescues last-resort names.
        assert_eq!(ext_for_mime("video/mp4"), Some(".mp4"));
        assert_eq!(ext_for_mime("video/mp4; charset=binary"), Some(".mp4"));
        assert_eq!(ext_for_mime("VIDEO/WEBM"), Some(".webm"));
        assert_eq!(ext_for_mime("audio/mp4"), Some(".m4a"));
        assert_eq!(ext_for_mime("audio/mpeg"), Some(".mp3"));
        assert_eq!(ext_for_mime("image/jpeg"), Some(".jpg"));
        assert_eq!(ext_for_mime("application/pdf"), Some(".pdf"));
        assert_eq!(ext_for_mime("application/octet-stream"), None);
        assert_eq!(ext_for_mime("text/html"), None);
        assert_eq!(ext_for_mime(""), None);
        assert!(is_fallback_filename("download_123.bin"));
        assert!(!is_fallback_filename("clip.mp4"));
        // 10-URL acceptance: meaningful names untouched, fallbacks fixed.
        assert_eq!(
            filename_from_url_with_mime("https://cdn.example/a/my%20clip.mp4", Some("video/mp4")),
            "my clip.mp4"
        );
        let song = filename_from_url_with_mime("https://cdn.example/a/song", Some("audio/mpeg"));
        assert_eq!(song, "song.mp3");
        assert_eq!(
            filename_from_url_with_mime("https://h/x/file.unknown", Some("video/webm")),
            "file.unknown"
        );
        let reel = filename_from_url_with_mime(
            "https://www.facebook.com/reel/1130540689426081",
            Some("video/mp4"),
        );
        assert!(reel.starts_with("download_") && reel.ends_with(".mp4"), "{reel}");
        let ytid = filename_from_url_with_mime(
            "https://youtu.be/aqz-KE-bpKQ",
            Some("video/mp4"),
        );
        assert_eq!(ytid, "aqz-KE-bpKQ.mp4");
        let disp = filename_from_url_with_mime("https://h/dl?id=7", Some("application/pdf"));
        assert_eq!(disp, "dl.pdf");
        // unknown mime: usable bare names stay, true fallbacks keep .bin
        let keep = filename_from_url_with_mime("https://h/nameless", Some("text/html"));
        assert_eq!(keep, "nameless");
        let keep2 = filename_from_url_with_mime("https://h/nameless", None);
        assert_eq!(keep2, "nameless");
    }

    #[test]
    fn relative_shapes() {
        let now = chrono::Local::now();
        assert_eq!(relative_time(&now), "just now");
        assert!(relative_time(&(now - chrono::Duration::hours(14))).contains("14 hours ago"));
        assert!(relative_time(&(now - chrono::Duration::days(2))).contains("2 days ago"));
    }

    #[test]
    fn dest_clash_refresh() {
        let dir = std::env::temp_dir().join("dc_clash_test");
        let _ = std::fs::create_dir_all(&dir);
        let dir_s = dir.to_string_lossy().to_string();
        let mut a = DownloadItem::new(1, "https://h/v1.mp4".into(), "v.mp4".into(), dir_s.clone(), 4);
        a.status = Status::Failed("old".into());
        let items = vec![a];
        let dest = std::path::Path::new(&dir_s).join("v.mp4");
        assert_eq!(find_dest_clash(&items, &dest), Some(0));
        let other = std::path::Path::new(&dir_s).join("other.mp4");
        assert_eq!(find_dest_clash(&items, &other), None);
        let mut done = DownloadItem::new(2, "https://h/v2.mp4".into(), "v.mp4".into(), dir_s, 4);
        done.status = Status::Completed;
        assert_eq!(find_dest_clash(&vec![done], &dest), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn p5_overrides_and_compat() {
        // P5: per-download overrides fall back to globals, clamped.
        let mut d = DownloadItem::new(1, "https://h/v.mp4".into(), "v.mp4".into(), "C:\\T".into(), 4);
        assert_eq!(d.eff_retries(5), 5);
        assert_eq!(d.eff_timeout(60), 60);
        d.max_retries = Some(99);
        d.timeout_secs = Some(1);
        assert_eq!(d.eff_retries(5), 20);
        assert_eq!(d.eff_timeout(60), 5);
        d.max_retries = Some(0);
        assert_eq!(d.eff_retries(5), 1);
        // Old queue.json entries (no new keys) still parse with safe
        // defaults: no override, no repair spent, no duration.
        let old = r#"{"id":7,"url":"https://h/v.mp4","filename":"v.mp4","save_dir":"C:\\T","total_bytes":100,"downloaded_bytes":10,"status":"Queued","created_at":"2026-10-15T00:00:00+06:00","connections":8}"#;
        let back: DownloadItem = serde_json::from_str(old).expect("old queue parses");
        assert_eq!(back.max_retries, None);
        assert_eq!(back.timeout_secs, None);
        assert!(!back.checksum_repaired);
        assert_eq!(back.duration_secs, 0);
        assert_eq!(back.eff_retries(5), 5);
    }

    #[test]
    fn sha256_helpers() {
        assert_eq!(normalize_sha256("  SHA256:ABC "), "abc");
        assert!(is_valid_sha256(&"a".repeat(64)));
        assert!(!is_valid_sha256("xyz"));
        assert!(!is_valid_sha256(""));
        // conflict_free_dest returns input when nothing exists
        let p = std::path::Path::new("no_such_dir_xyz/no_such_file.bin");
        assert_eq!(conflict_free_dest(p), p.to_path_buf());
    }

    #[test]
    fn folder_rules_and_templates() {
        let rules = default_folder_rules();
        assert!(rules.iter().find(|r| r.folder == "Video").unwrap().matches("a.MP4"));
        assert!(!rules.iter().find(|r| r.folder == "Video").unwrap().matches("a.mp3"));
        assert!(!rules.iter().find(|r| r.folder == "Video").unwrap().matches("noext"));
        assert_eq!(
            apply_rename_template("{name} [{date}]{ext}", "Vid.mp4", "https://h/x"),
            format!("Vid [{}].mp4", chrono::Local::now().format("%Y%m%d"))
        );
        assert_eq!(
            apply_rename_template("{name} from {host}{ext}", "a.mkv", "https://cdn.example/x"),
            "a from cdn.example.mkv"
        );
        assert_eq!(apply_rename_template("prefix_{name}", "a.mp4", "https://h"), "prefix_a.mp4");
        assert_eq!(apply_rename_template("", "a.mp4", "https://h"), "a.mp4");
        assert_eq!(apply_rename_template("   ", "a.mp4", "https://h"), "a.mp4");
    }

    #[test]
    fn windows_and_versions() {
        assert_eq!(parse_hhmm("02:00"), Some(120));
        assert_eq!(parse_hhmm("23:59"), Some(1439));
        assert_eq!(parse_hhmm("24:00"), None);
        assert_eq!(parse_hhmm("abc"), None);
        let w = SpeedWindow { start: "22:00".into(), end: "06:00".into(), limit_kbps: 0 };
        assert!(w.active_at(23 * 60));
        assert!(w.active_at(5 * 60));
        assert!(!w.active_at(12 * 60));
        let d = SpeedWindow { start: "02:00".into(), end: "06:00".into(), limit_kbps: 0 };
        assert!(d.active_at(3 * 60));
        assert!(!d.active_at(7 * 60));
        assert!(is_newer_version("0.6.0", "v0.7.0"));
        assert!(!is_newer_version("0.7.0", "0.6.0"));
        assert!(!is_newer_version("0.6.0", "0.6.0"));
        assert!(is_newer_version("0.6", "0.6.1"));
        assert!(!is_newer_version("  v0.6.0 ", "0.6.0"));
    }

    #[test]
    fn update_asset_pick() {
        // P5: portable windows zip wins; then 64-bit; then any windows
        // zip; then any zip; nothing zip-like gives None.
        let v: serde_json::Value = serde_json::json!({
            "tag_name": "v0.8.0",
            "assets": [
                {"name": "DownloadCraft-0.8.0-linux-x64.tar.gz", "browser_download_url": "https://h/l.tgz"},
                {"name": "DownloadCraft-0.8.0-windows-x64.zip", "browser_download_url": "https://h/w64.zip"},
                {"name": "DownloadCraft-0.8.0-windows-x64-portable.zip", "browser_download_url": "https://h/port.zip"},
                {"name": "notes.txt", "browser_download_url": "https://h/n.txt"}
            ]
        });
        assert_eq!(pick_windows_asset_for(&v, "x86_64").as_deref(), Some("https://h/port.zip"));
        let v2: serde_json::Value = serde_json::json!({
            "assets": [
                {"name": "app-windows-x64.zip", "browser_download_url": "https://h/a.zip"},
                {"name": "app-linux.zip", "browser_download_url": "https://h/b.zip"}
            ]
        });
        assert_eq!(pick_windows_asset_for(&v2, "x86_64").as_deref(), Some("https://h/a.zip"));
        let v3: serde_json::Value = serde_json::json!({"assets": []});
        assert_eq!(pick_windows_asset_for(&v3, "x86_64"), None);
        assert_eq!(pick_windows_asset_for(&serde_json::json!({}), "x86_64"), None);
    }

    #[test]
    fn update_asset_for_each_system() {
        let v = serde_json::json!({ "assets": [
            {"name": "downloadcraft-0.11.24-1.x86_64.rpm", "browser_download_url": "https://h/r.rpm"},
            {"name": "DownloadCraft-0.11.24-macos-Universal.zip", "browser_download_url": "https://h/m.zip"},
            {"name": "DownloadCraft-0.11.24-windows-x64-portable.zip", "browser_download_url": "https://h/w.zip"},
            {"name": "DownloadCraft-0.11.24-x86_64.AppImage", "browser_download_url": "https://h/a.AppImage"},
            {"name": "DownloadCraft-Chrome-0.11.41.zip", "browser_download_url": "https://h/c.zip"},
            {"name": "downloadcraft_0.11.24_amd64.deb", "browser_download_url": "https://h/d.deb"}
        ]});
        // An x86-64 computer's choice, whatever computer runs the test.
        let pick = |os: &str, kind: &str| pick_os_asset_for(&v, os, kind, "x86_64");
        assert_eq!(pick("windows", "").as_deref(), Some("https://h/w.zip"));
        assert_eq!(pick("macos", "").as_deref(), Some("https://h/m.zip"));
        assert_eq!(pick("linux", "appimage").as_deref(), Some("https://h/a.AppImage"));
        assert_eq!(pick("linux", "deb").as_deref(), Some("https://h/d.deb"));
        assert_eq!(pick("linux", "rpm").as_deref(), Some("https://h/r.rpm"));
        assert_eq!(pick("freebsd", ""), None);
    }

    #[test]
    fn update_asset_for_each_processor() {
        // GitHub lists files by name, so the ARM and 32-bit ones come
        // first or last; each copy must still take its own.
        let v = serde_json::json!({ "assets": [
            {"name": "downloadcraft-0.12.0-1.x86_64.rpm", "browser_download_url": "https://h/r64.rpm"},
            {"name": "DownloadCraft-0.12.0-macos-Universal.zip", "browser_download_url": "https://h/m.zip"},
            {"name": "DownloadCraft-0.12.0-windows-arm64.zip", "browser_download_url": "https://h/warm.zip"},
            {"name": "DownloadCraft-0.12.0-windows-arm64-setup.exe", "browser_download_url": "https://h/warm.exe"},
            {"name": "DownloadCraft-0.12.0-windows-x64-portable.zip", "browser_download_url": "https://h/w64.zip"},
            {"name": "DownloadCraft-0.12.0-windows-x86.zip", "browser_download_url": "https://h/w32.zip"},
            {"name": "DownloadCraft-0.12.0-x86_64.AppImage", "browser_download_url": "https://h/a64.AppImage"},
            {"name": "DownloadCraft-arm64-0.12.0.AppImage", "browser_download_url": "https://h/aarm.AppImage"},
            {"name": "downloadcraft-arm64-0.12.0-1.aarch64.rpm", "browser_download_url": "https://h/rarm.rpm"},
            {"name": "downloadcraft_0.12.0_amd64.deb", "browser_download_url": "https://h/d64.deb"},
            {"name": "downloadcraft_0.12.0_arm64.deb", "browser_download_url": "https://h/darm.deb"},
            {"name": "DownloadCraft-0.12.0-windows-x64-win7.zip", "browser_download_url": "https://h/w7.zip"},
            {"name": "downloadcraft-0.12.0-1-x86_64.pkg.tar.zst", "browser_download_url": "https://h/arch.pkg.tar.zst"}
        ]});
        let w = |arch| pick_os_asset_for(&v, "windows", "", arch);
        assert_eq!(w("x86_64").as_deref(), Some("https://h/w64.zip"));
        assert_eq!(w("aarch64").as_deref(), Some("https://h/warm.zip"));
        assert_eq!(w("x86").as_deref(), Some("https://h/w32.zip"));
        let l = |kind, arch| pick_os_asset_for(&v, "linux", kind, arch);
        assert_eq!(l("appimage", "x86_64").as_deref(), Some("https://h/a64.AppImage"));
        assert_eq!(l("appimage", "aarch64").as_deref(), Some("https://h/aarm.AppImage"));
        assert_eq!(l("deb", "aarch64").as_deref(), Some("https://h/darm.deb"));
        assert_eq!(l("rpm", "x86_64").as_deref(), Some("https://h/r64.rpm"));
        assert_eq!(l("rpm", "aarch64").as_deref(), Some("https://h/rarm.rpm"));
        // Arch gets its own package; the Windows 7 zip is never an update
        // for the other Windows builds (checked above: x86_64 = w64.zip).
        assert_eq!(l("pacman", "x86_64").as_deref(), Some("https://h/arch.pkg.tar.zst"));
        assert_eq!(pick_os_asset_for(&v, "macos", "", "aarch64").as_deref(), Some("https://h/m.zip"));
        // A release without ARM files: Windows on ARM runs the x64 build,
        // 32-bit Windows and ARM Linux get nothing.
        let old = serde_json::json!({ "assets": [
            {"name": "DownloadCraft-0.11.30-windows-x64-portable.zip", "browser_download_url": "https://h/w64.zip"},
            {"name": "DownloadCraft-0.11.30-x86_64.AppImage", "browser_download_url": "https://h/a64.AppImage"}
        ]});
        assert_eq!(pick_os_asset_for(&old, "windows", "", "aarch64").as_deref(), Some("https://h/w64.zip"));
        assert_eq!(pick_os_asset_for(&old, "windows", "", "x86"), None);
        assert_eq!(pick_os_asset_for(&old, "linux", "appimage", "aarch64"), None);
        // The old pickers (first match by name) still take the x64 files.
        let first = |f: &dyn Fn(&str) -> bool| {
            v["assets"].as_array().unwrap().iter().map(|a| a["name"].as_str().unwrap().to_ascii_lowercase()).find(|n| f(n))
        };
        assert_eq!(first(&|n| n.ends_with(".appimage")).unwrap(), "downloadcraft-0.12.0-x86_64.appimage");
        assert_eq!(first(&|n| n.ends_with(".rpm")).unwrap(), "downloadcraft-0.12.0-1.x86_64.rpm");
        assert_eq!(first(&|n| n.ends_with(".deb")).unwrap(), "downloadcraft_0.12.0_amd64.deb");
        assert_eq!(first(&|n| n.ends_with(".zip") && n.contains("windows") && n.contains("portable")).unwrap(), "downloadcraft-0.12.0-windows-x64-portable.zip");
    }
}

/// Overlay only fields owned by this writer, preserving plugin preferences.
pub fn merge_ui_values(mut current:serde_json::Value,patch:serde_json::Value)->serde_json::Value {
    if !current.is_object(){current=serde_json::json!({});}
    if let (Some(target),Some(changes))=(current.as_object_mut(),patch.as_object()) {
        for (key,value) in changes {target.insert(key.clone(),value.clone());}
    }
    current
}
#[cfg(test)]
mod preference_merge_tests {
    #[test]fn main_window_save_keeps_helper_locations(){
        let saved=super::merge_ui_values(serde_json::json!({"ytdlp_source":"custom","ytdlp_custom_path":"/home/user/yt-dlp","ffmpeg_custom_path":"/home/user/ffmpeg","theme":"dark"}),serde_json::json!({"columns":["name"],"theme":"light"}));
        assert_eq!(saved["ytdlp_source"],"custom");assert_eq!(saved["ffmpeg_custom_path"],"/home/user/ffmpeg");assert_eq!(saved["theme"],"light");
    }
}

#[cfg(test)]
mod audit_lock_tests {
    use super::*;
    #[test]
    fn audit_active_lock_is_not_stolen_after_twenty_seconds() {
        let name=format!("audit-held-{}",std::process::id());
        let first=fs_lock(&name);
        assert!(first.owned());
        let path=config_dir().unwrap().join(format!("{name}.lock"));
        let file=std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_times(std::fs::FileTimes::new().set_modified(std::time::SystemTime::now()-std::time::Duration::from_secs(60))).unwrap();
        let second=fs_lock(&name);
        assert!(!second.owned(),"a live owner's lock must never expire");
        drop(second);drop(first);
        assert!(fs_lock(&name).owned());
        // Runs against the real data folder: leave nothing behind.
        let _ = std::fs::remove_file(&path);
    }
}

#[cfg(all(test,unix))]
mod audit_private_state_tests {
    #[test]
    fn replacing_state_makes_credentials_private_and_cleans_temporary_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir=std::env::temp_dir().join(format!("dc-private-state-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();let p=dir.join("state.json");
        std::fs::write(&p,b"old").unwrap();
        std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o644)).unwrap();
        super::atomic_write(&p,b"private").unwrap();
        assert_eq!(std::fs::read(&p).unwrap(),b"private");
        assert_eq!(std::fs::metadata(&p).unwrap().permissions().mode() & 0o777,0o600);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(),1);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

// ---- batch download patterns (IDM "Add batch download") --------------------

/// Expand `https://site/img[001-120].jpg` (or `(001-120)`, `[a-z]`) into
/// every URL it names. Several groups multiply. Numbers keep the width of the
/// first bound (001, 002, …). None when the text holds no range or would
/// produce more than 10,000 URLs.
pub fn expand_batch(pattern: &str) -> Option<Vec<String>> {
    // One range group: (start index, end index, values).
    fn group(s: &str, open: usize) -> Option<(usize, Vec<String>)> {
        let close_ch = if s[open..].starts_with('[') { ']' } else { ')' };
        let rel = s[open + 1..].find(close_ch)?;
        let inner = &s[open + 1..open + 1 + rel];
        let (a, b) = inner.split_once('-')?;
        let (a, b) = (a.trim(), b.trim());
        let vals: Vec<String> = if !a.is_empty() && a.chars().all(|c| c.is_ascii_digit()) && b.chars().all(|c| c.is_ascii_digit()) && !b.is_empty() {
            let (x, y): (u64, u64) = (a.parse().ok()?, b.parse().ok()?);
            if y < x || y - x > 10_000 {
                return None;
            }
            let width = if a.len() > 1 && a.starts_with('0') { a.len() } else { 0 };
            (x..=y).map(|n| format!("{n:0width$}")).collect()
        } else if a.len() == 1 && b.len() == 1 {
            let (x, y) = (a.chars().next()?, b.chars().next()?);
            if !(x.is_ascii_alphabetic() && y.is_ascii_alphabetic()) || y < x {
                return None;
            }
            (x..=y).map(|c| c.to_string()).collect()
        } else {
            return None;
        };
        Some((open + 1 + rel + 1, vals))
    }
    let mut parts: Vec<Vec<String>> = Vec::new();
    let mut lit = String::new();
    let mut i = 0;
    let mut groups = 0;
    while i < pattern.len() {
        let c = pattern[i..].chars().next()?;
        if c == '[' || c == '(' {
            if let Some((next, vals)) = group(pattern, i) {
                parts.push(vec![std::mem::take(&mut lit)]);
                parts.push(vals);
                groups += 1;
                i = next;
                continue;
            }
        }
        lit.push(c);
        i += c.len_utf8();
    }
    parts.push(vec![lit]);
    if groups == 0 {
        return None;
    }
    let total: usize = parts.iter().map(|p| p.len()).try_fold(1usize, |acc, n| acc.checked_mul(n))?;
    if total > 10_000 {
        return None;
    }
    let mut out = vec![String::new()];
    for p in parts {
        out = out.iter().flat_map(|pre| p.iter().map(move |v| format!("{pre}{v}"))).collect();
    }
    Some(out.into_iter().filter(|u| is_download_url(u)).collect())
}

// ---- URL lists, including IDM's export (.ef2) ------------------------------

/// One link from an imported list.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ImportedLink {
    pub url: String,
    pub referer: String,
    pub filename: String,
    pub cookie: String,
}

/// Read a URL list: one URL per line, or IDM's export format (`.ef2`):
/// `<` / URL / `referer: …` / `User-Agent: …` / `filename: …` / `>` blocks.
pub fn parse_url_list(text: &str) -> Vec<ImportedLink> {
    let mut out: Vec<ImportedLink> = Vec::new();
    let mut cur: Option<ImportedLink> = None;
    for line in text.lines() {
        let t = line.trim().trim_start_matches('\u{feff}');
        if t == "<" {
            cur = Some(ImportedLink::default());
            continue;
        }
        if t == ">" {
            if let Some(l) = cur.take().filter(|l| is_download_url(&l.url)) {
                out.push(l);
            }
            continue;
        }
        if let Some(l) = cur.as_mut() {
            let low = t.to_ascii_lowercase();
            if l.url.is_empty() && is_download_url(t) {
                l.url = t.to_string();
            } else if let Some(v) = low.strip_prefix("referer:").map(|_| t[8..].trim()) {
                l.referer = v.to_string();
            } else if let Some(v) = low.strip_prefix("filename:").map(|_| t[9..].trim()) {
                l.filename = v.to_string();
            } else if let Some(v) = low.strip_prefix("cookie:").map(|_| t[7..].trim()) {
                l.cookie = v.to_string();
            }
            continue;
        }
        let u = t.trim_matches(|c| c == '"' || c == '\'');
        if is_download_url(u) {
            out.push(ImportedLink { url: u.to_string(), ..Default::default() });
        }
    }
    let mut seen = std::collections::HashSet::new();
    out.retain(|l| seen.insert(l.url.clone()));
    out
}

// ---- statistics -------------------------------------------------------------

/// Bytes and files finished today, this month and ever, plus what the
/// Statistics window shows: speed, sites, failures and the last 31 days.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Stats {
    pub day: String,
    pub day_bytes: u64,
    pub month: String,
    pub month_bytes: u64,
    pub total_bytes: u64,
    pub files: u64,
    /// The first day recorded (since the last Reset).
    #[serde(default)]
    pub since: String,
    /// Downloads that failed (a retry that then succeeds still counts once).
    #[serde(default)]
    pub failed: u64,
    /// Bytes and seconds of finished runs, for the average speed.
    #[serde(default)]
    pub timed_bytes: u64,
    #[serde(default)]
    pub secs: f64,
    /// The fastest finished download's average speed (bytes/s; only runs of
    /// 2 s or more count, so a cached file does not win).
    #[serde(default)]
    pub best_bps: f64,
    /// Bytes per day ("YYYY-MM-DD"), the last 31 days.
    #[serde(default)]
    pub days: std::collections::BTreeMap<String, u64>,
    /// Per site (host without "www."): files, bytes, failures.
    #[serde(default)]
    pub sites: std::collections::BTreeMap<String, SiteStat>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SiteStat {
    #[serde(default)]
    pub files: u64,
    #[serde(default)]
    pub bytes: u64,
    #[serde(default)]
    pub failed: u64,
}

fn stats_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("stats.json"))
}

/// The statistics, rolled over to today's day and month.
pub fn stats() -> Stats {
    let s: Stats = stats_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default();
    roll_stats(s, &Local::now())
}

fn roll_stats(mut s: Stats, now: &DateTime<Local>) -> Stats {
    let (day, month) = (now.format("%Y-%m-%d").to_string(), now.format("%Y-%m").to_string());
    if s.day != day {
        s.day = day.clone();
        s.day_bytes = 0;
    }
    if s.month != month {
        s.month = month;
        s.month_bytes = 0;
    }
    // A fresh record starts today; one from before this field existed keeps
    // no date (the window says "since an earlier version").
    if s.since.is_empty() && s.total_bytes == 0 && s.files == 0 {
        s.since = day;
    }
    let oldest = (*now - chrono::Duration::days(30)).format("%Y-%m-%d").to_string();
    s.days.retain(|d, _| *d >= oldest);
    s
}

/// Statistics are kept unless Statistics' "Keep a record" is off.
pub fn stats_on() -> bool {
    !ui_pref_bool("stats_off", false)
}

fn change_stats(f: impl FnOnce(&mut Stats)) {
    if !stats_on() {
        return;
    }
    let _guard = fs_lock("stats");
    if !_guard.owned() {
        return;
    }
    let mut s = stats();
    f(&mut s);
    if let (Some(p), Ok(j)) = (stats_path(), serde_json::to_string(&s)) {
        let _ = atomic_write(&p, j.as_bytes());
    }
    crate::pulse::note_today(s.day_bytes);
}

/// Count one finished download (its size on disk).
pub fn record_finished_bytes(bytes: u64) {
    change_stats(|s| {
        s.day_bytes += bytes;
        s.month_bytes += bytes;
        s.total_bytes += bytes;
        s.files += 1;
        let day = s.day.clone();
        *s.days.entry(day).or_default() += bytes;
    });
}

fn stat_site(url: &str) -> String {
    let h = crate::engine::host_of(url);
    if h.is_empty() {
        // Magnets and other links without a host.
        url.split(':').next().unwrap_or("other").to_ascii_lowercase()
    } else {
        h
    }
}

/// A finished download's site, and this run's bytes and seconds (speed).
pub fn record_stat_done(url: &str, bytes: u64, secs: f64) {
    let site = stat_site(url);
    change_stats(|s| {
        let e = s.sites.entry(site).or_default();
        e.files += 1;
        e.bytes += bytes;
        if secs > 0.0 && bytes > 0 {
            s.timed_bytes += bytes;
            s.secs += secs;
            if secs >= 2.0 {
                s.best_bps = s.best_bps.max(bytes as f64 / secs);
            }
        }
    });
}

/// A failed download, by site.
pub fn record_stat_failed(url: &str) {
    let site = stat_site(url);
    change_stats(|s| {
        s.failed += 1;
        s.sites.entry(site).or_default().failed += 1;
    });
}

/// Statistics → Reset: everything back to nothing, counted from today.
pub fn reset_stats() {
    let _guard = fs_lock("stats");
    if let Some(p) = stats_path() {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod stats_roll_tests {
    use super::*;

    #[test]
    fn days_roll_over_and_old_days_go() {
        let now = Local::now();
        let mut s = Stats { day: "2000-01-01".into(), day_bytes: 5, month: "2000-01".into(), month_bytes: 9, ..Default::default() };
        s.days.insert("2000-01-01".into(), 5);
        let today = now.format("%Y-%m-%d").to_string();
        s.days.insert(today.clone(), 7);
        let r = roll_stats(s, &now);
        assert_eq!((r.day_bytes, r.month_bytes), (0, 0));
        assert_eq!(r.day, today);
        assert_eq!(r.since, today);
        assert_eq!(r.days.len(), 1, "days older than 30 are dropped");
        // An old stats.json (no new fields) still reads.
        let old: Stats = serde_json::from_str(r#"{"day":"2026-12-18","day_bytes":1,"month":"2026-12","month_bytes":2,"total_bytes":3,"files":4}"#).unwrap();
        assert_eq!(old.files, 4);
        assert!(old.sites.is_empty());
    }
}

#[cfg(test)]
mod batch_import_tests {
    use super::*;

    #[test]
    fn batch_patterns_expand() {
        let v = expand_batch("https://s.example/img[008-011].jpg").unwrap();
        assert_eq!(v, ["https://s.example/img008.jpg", "https://s.example/img009.jpg", "https://s.example/img010.jpg", "https://s.example/img011.jpg"]);
        let v = expand_batch("https://s.example/(a-c)/p(1-2).zip").unwrap();
        assert_eq!(v.len(), 6);
        assert_eq!(v[0], "https://s.example/a/p1.zip");
        assert_eq!(v[5], "https://s.example/c/p2.zip");
        assert!(expand_batch("https://s.example/plain.zip").is_none());
        assert!(expand_batch("https://s.example/x[1-99999].zip").is_none());
        // Parentheses that are not a range stay as they are.
        assert!(expand_batch("https://s.example/Movie (2024).mp4").is_none());
    }

    #[test]
    fn idm_export_and_plain_lists_import() {
        let ef2 = "<\r\nhttps://cdn.example/a.zip\r\nreferer: https://site.example/page\r\nUser-Agent: Mozilla/5.0\r\nfilename: a (1).zip\r\n>\r\n<\r\nhttps://cdn.example/b.iso\r\n>\r\n";
        let v = parse_url_list(ef2);
        assert_eq!(v.len(), 2);
        assert_eq!(v[0].url, "https://cdn.example/a.zip");
        assert_eq!(v[0].referer, "https://site.example/page");
        assert_eq!(v[0].filename, "a (1).zip");
        assert_eq!(v[1].referer, "");
        let plain = parse_url_list("\"https://x.example/1.zip\"\nnot a url\nhttps://x.example/1.zip\nhttps://x.example/2.zip");
        assert_eq!(plain.iter().map(|l| l.url.as_str()).collect::<Vec<_>>(), ["https://x.example/1.zip", "https://x.example/2.zip"]);
    }
}
