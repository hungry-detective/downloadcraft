use anyhow::{anyhow, Result};
use futures_util::StreamExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncSeekExt, AsyncWriteExt};

mod urls;
mod probe;
mod resolve;
mod pages;
mod hls;
mod tools;
mod ytdlp;
mod adaptive;
mod mp4join;
mod webmjoin;
pub mod space;
mod dash;
pub(crate) mod subtitles;
mod phone_part;
mod single;
mod shielded;
mod phone_ytdlp;
mod post_facts;
mod slides;
mod networks;
pub(crate) use urls::*;
pub(crate) use probe::*;
pub(crate) use resolve::*;
pub(crate) use pages::*;
pub(crate) use hls::*;
pub(crate) use tools::*;
pub(crate) use ytdlp::*;
pub(crate) use adaptive::*;
pub(crate) use dash::*;
pub(crate) use single::*;
pub(crate) use shielded::*;
pub(crate) use phone_ytdlp::*;
pub(crate) use post_facts::*;

/// Shared state between the UI thread and the download task.
pub struct SharedState {
    /// Where the server is and how far ("Germany · about 24 ms (near)"),
    /// worked out beside the download (src/geo.rs).
    pub server: Arc<std::sync::Mutex<String>>,
    /// This download's own speed cap (bytes/s, 0 = none).
    pub limit_bps: Arc<AtomicU64>,
    pub downloaded: AtomicU64,
    pub total: AtomicU64,
    pub has_total: AtomicBool,
    /// Duration/audio expectations from the player, manifest or extractor.
    pub expected_duration: AtomicU64,
    pub expects_audio: AtomicBool,
    /// Transfer rate in bytes/s reported by the helper itself (yt-dlp). Left at
    /// 0 by the built-in engine, which lets the UI measure the rate from the
    /// byte counter instead.
    pub speed_bps: AtomicU64,
    pub paused: AtomicBool,
    pub cancelled: AtomicBool,
    /// Set only after the engine and all final validation have succeeded.
    pub succeeded: AtomicBool,
    /// The engine fetched a picture and its sound apart and muxed them (the
    /// app's own YouTube reader does, with no pair link on the row): the
    /// file's size is not the legs' sum, so the row must not compare them.
    pub merged: AtomicBool,
    /// External tools pause by stopping and restarting from their partial files.
    pub external_helper: AtomicBool,
    /// Engine-detected filename (Content-Disposition / video title).
    pub resolved_name: std::sync::Mutex<Option<String>>,
    /// The subtitle tracks seen while the video was read (subtitles.rs).
    pub subs: std::sync::Mutex<Vec<subtitles::Track>>,
    /// Where the pieces kept for "only a part" of a stream begin (ms).
    pub part_from: AtomicU64,
    /// A picture of what is being downloaded, when a reader found one.
    pub thumb: std::sync::Mutex<Option<String>>,
    /// Whether the server supports range resume.
    pub resumable: AtomicBool,
    /// Per-part (start, end) byte ranges for segmented downloads.
    pub part_total: std::sync::Mutex<Vec<(u64, u64)>>,
    /// Per-part downloaded bytes (same indexing as part_total).
    pub part_done: std::sync::Mutex<Vec<u64>>,
    /// Byte ranges `[from, to)` already in the file, in file order, and a
    /// count that goes up when they are begun again (`mp4join::follow`).
    pub written: std::sync::Mutex<(Vec<(u64, u64)>, u64)>,
    /// Set when YouTube answers with a bot-check wall (HTTP 429 /sorry).
    pub rate_limited: AtomicBool,
    /// A torrent's live swarm for the progress window's Part Info: seeds,
    /// peers, the connected peers and each file's progress (src/torrent.rs).
    pub torrent: std::sync::Mutex<Option<serde_json::Value>>,
    /// What the transfer is doing when it is not moving bytes — the helper's
    /// own phase names ("Getting info", "Merging"), empty for the built-in
    /// engine, which is always transferring once it has started. yt-dlp spends
    /// its first seconds solving YouTube's player challenge with nothing on the
    /// wire, which used to read as a stalled download.
    pub phase: std::sync::Mutex<String>,
    /// Terminal engine error text (e.g. checksum mismatch, unrecoverable
    /// HTTP error). Set once by the download task before it exits.
    pub error: std::sync::Mutex<Option<String>>,
    /// A non-fatal remark for the row's log: a fallback that likely cost the
    /// audio track, a helper that could not be used, and so on. Never decides
    /// the status.
    pub note: std::sync::Mutex<Option<String>>,
    /// Resolution of the video that actually got fetched — "1280×720" from the
    /// helper's chosen format (yt-dlp info fields), or the finished file's own
    /// frame size read back with ffprobe. Empty while unknown, so the UI can
    /// show what really landed instead of the browser's guess.
    pub resolution: std::sync::Mutex<String>,
    /// Set once a live HLS playlist is being recorded. The UI uses it to treat
    /// Stop as "finish the recording" instead of "pause for later".
    pub live: AtomicBool,
    /// Fragment index/count while a helper fetches a fragmented stream
    /// (count 0 = not fragmented). Such a stream has no size until it is
    /// done, so this is what the progress bar and Part Info show.
    pub frag_index: AtomicU64,
    pub frag_count: AtomicU64,
    /// yt-dlp has already run for this download (the fallback chain must not
    /// start it twice).
    pub ytdlp_tried: AtomicBool,
    /// The app's own YouTube reader failed for this download: later
    /// resolves (expired links, retries) go straight to the other paths.
    pub youtube_own_failed: AtomicBool,
    /// Connections asked for while it runs (0 = none): passed to the engine
    /// by `sync_engine_progress`.
    pub want_conns: AtomicU64,
}

impl SharedState {
    pub fn new() -> Self {
        Self {
            server: Arc::new(std::sync::Mutex::new(String::new())),
            limit_bps: Arc::new(AtomicU64::new(0)),
            downloaded: AtomicU64::new(0),
            total: AtomicU64::new(0),
            has_total: AtomicBool::new(false),
            expected_duration: AtomicU64::new(0),
            expects_audio: AtomicBool::new(false),
            speed_bps: AtomicU64::new(0),
            paused: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            succeeded: AtomicBool::new(false),
            merged: AtomicBool::new(false),
            external_helper: AtomicBool::new(false),
            resolved_name: std::sync::Mutex::new(None),
            subs: Default::default(),
            part_from: AtomicU64::new(0),
            thumb: std::sync::Mutex::new(None),
            resumable: AtomicBool::new(false),
            part_total: std::sync::Mutex::new(Vec::new()),
            part_done: std::sync::Mutex::new(Vec::new()),
            rate_limited: AtomicBool::new(false),
            torrent: std::sync::Mutex::new(None),
            phase: std::sync::Mutex::new(String::new()),
            error: std::sync::Mutex::new(None),
            note: std::sync::Mutex::new(None),
            resolution: std::sync::Mutex::new(String::new()),
            live: AtomicBool::new(false),
            frag_index: AtomicU64::new(0),
            frag_count: AtomicU64::new(0),
            ytdlp_tried: AtomicBool::new(false),
            youtube_own_failed: AtomicBool::new(false),
            written: std::sync::Mutex::new((Vec::new(), 0)),
            want_conns: AtomicU64::new(0),
        }
    }

    /// Set the current stage label (see [`SharedState::phase`]).
    pub fn set_phase(&self, p: impl Into<String>) {
        if let Ok(mut g) = self.phase.lock() {
            let p = p.into();
            if *g != p {
                *g = p;
            }
        }
    }

    /// Record a non-fatal remark for the row's log (first one wins, so the
    /// most specific cause survives later fallbacks).
    pub fn set_note(&self, n: impl Into<String>) {
        if let Ok(mut g) = self.note.lock() {
            if g.is_none() {
                *g = Some(n.into());
            }
        }
    }

    /// The current stage label, or an empty string.
    pub fn phase_now(&self) -> String {
        self.phase
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    /// Record the first terminal error (subsequent ones are ignored).
    pub fn set_error(&self, e: impl Into<String>) {
        if let Ok(mut g) = self.error.lock() {
            if g.is_none() {
                *g = Some(e.into());
            }
        }
    }

    /// Record the real resolution of the fetched video ("1280×720"). Ignored
    /// when empty so a late unknown never clobbers a known value.
    pub fn set_resolution(&self, r: impl Into<String>) {
        let r = r.into();
        if r.is_empty() {
            return;
        }
        if let Ok(mut g) = self.resolution.lock() {
            if *g != r {
                *g = r;
            }
        }
    }

    /// The recorded resolution, or an empty string.
    pub fn resolution_now(&self) -> String {
        self.resolution
            .lock()
            .map(|g| g.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }
}

/// Map an I/O error to a user-facing message, with a clear text for a
/// full disk instead of a raw OS code.
pub(crate) fn io_message(e: &std::io::Error) -> String {
    #[cfg(windows)]
    const DISK_FULL: i32 = 112; // ERROR_DISK_FULL
    #[cfg(not(windows))]
    const DISK_FULL: i32 = 28; // ENOSPC
    if e.raw_os_error() == Some(DISK_FULL) {
        return "disk is full — free space and resume to retry".to_string();
    }
    format!("file error: {e}")
}

/// Split "720p@part=130-340.5" into ("720p", Some((130.0, 340.5))). A
/// quality without a valid part comes back whole with `None`. The part
/// rides on the quality so it travels with the download everywhere the
/// quality does (the queue, the browser bridge, the Download File Info
/// window).
pub fn split_part(pref: &str) -> (String, Option<(f64, f64)>) {
    let Some((q, part)) = pref.split_once("@part=") else {
        return (pref.to_string(), None);
    };
    let range = part.split_once('-').and_then(|(a, b)| Some((a.trim().parse::<f64>().ok()?, b.trim().parse::<f64>().ok()?)));
    match range {
        Some((a, b)) if a.is_finite() && b.is_finite() && a >= 0.0 && b > a + 0.5 => (q.to_string(), Some((a, b))),
        _ => (q.to_string(), None),
    }
}

/// Video choices beyond the quality, carried on it as " +word" tokens
/// ("1080p +mkv +lang=en", before any "@part="), so they travel with the
/// download like the part does. yt-dlp does all of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VideoExtras {
    /// Save as MKV (keeps any codec and every track) instead of MP4.
    pub mkv: bool,
    /// "Most compatible": H.264 video and AAC sound, which every player,
    /// TV and phone plays.
    pub compat: bool,
    /// AV1 video: the smallest file at the same quality (newer players).
    pub av1: bool,
    /// One file per chapter (besides the whole video).
    pub chapters: bool,
    /// Only the subtitles (.srt), no video.
    pub subs_only: bool,
    /// The sound track in this language ("en", "es", …) when there are
    /// several; the default one otherwise.
    pub lang: String,
}

impl VideoExtras {
    pub fn is_empty(&self) -> bool {
        *self == VideoExtras::default()
    }
    /// Nothing beyond the sound's language, which the app's own YouTube
    /// reader takes by itself.
    pub fn at_most_lang(&self) -> bool {
        VideoExtras { lang: String::new(), ..self.clone() }.is_empty()
    }
    /// The " +word" tokens, to add to a quality.
    pub fn tokens(&self) -> String {
        let mut s = String::new();
        for (on, word) in [(self.mkv, "mkv"), (self.compat, "compat"), (self.av1, "av1"), (self.chapters, "chapters"), (self.subs_only, "subs")] {
            if on {
                s.push_str(" +");
                s.push_str(word);
            }
        }
        if !self.lang.is_empty() {
            s.push_str(" +lang=");
            s.push_str(&self.lang);
        }
        s
    }
    /// How people read them: "MKV · H.264 + AAC · chapters · sound: en".
    pub fn label(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        if self.subs_only {
            v.push("subtitles only".into());
        }
        if self.compat {
            v.push("H.264 + AAC".into());
        }
        if self.av1 {
            v.push("AV1".into());
        }
        if self.mkv {
            v.push("MKV".into());
        }
        if self.chapters {
            v.push("split into chapters".into());
        }
        if !self.lang.is_empty() {
            v.push(format!("sound: {}", self.lang));
        }
        v.join(" \u{b7} ")
    }
}

/// "1080p +mkv +lang=en@part=1-9" → ("1080p@part=1-9", the extras).
pub fn split_extras(pref: &str) -> (String, VideoExtras) {
    let (head, tail) = match pref.find("@part=") {
        Some(i) => (&pref[..i], &pref[i..]),
        None => (pref, ""),
    };
    // A leading space lets "+mkv" (no quality) split like "720p +mkv".
    let spaced = format!(" {head}");
    let mut parts = spaced.split(" +");
    let base = parts.next().unwrap_or("").trim().to_string();
    let mut x = VideoExtras::default();
    for t in parts.map(str::trim) {
        match t {
            "mkv" => x.mkv = true,
            "compat" => x.compat = true,
            "av1" => x.av1 = true,
            "chapters" => x.chapters = true,
            "subs" => x.subs_only = true,
            _ => {
                if let Some(l) = t.strip_prefix("lang=") {
                    x.lang = l.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(12).collect();
                }
            }
        }
    }
    (format!("{base}{tail}"), x)
}

/// `quality` with the sound in `lang` ("" = the original), before any "@part=".
pub fn with_sound(quality: &str, lang: &str) -> String {
    let (q, mut x) = split_extras(quality.trim());
    x.lang = lang.to_string();
    let at = q.find("@part=").unwrap_or(q.len());
    format!("{}{}{}", q[..at].trim_end(), x.tokens(), &q[at..]).trim().to_string()
}

/// The quality as people read it: "720p · part 2:10–5:40".
pub fn quality_label(pref: &str) -> String {
    if zip_entry_of(pref).is_some() {
        return "from the ZIP".into();
    }
    let (pref, extras) = split_extras(pref);
    if !extras.is_empty() {
        let q = quality_label(&pref);
        return if q.trim().is_empty() { extras.label() } else { format!("{q} \u{b7} {}", extras.label()) };
    }
    let pref = pref.as_str();
    let (q, part) = split_part(pref);
    match part {
        Some((a, b)) if q.trim().is_empty() => format!("part {}–{}", fmt_clock(a), fmt_clock(b)),
        Some((a, b)) => format!("{} · part {}–{}", q.trim(), fmt_clock(a), fmt_clock(b)),
        None => q,
    }
}

/// Seconds as "2:10" / "1:02:10".
pub fn fmt_clock(secs: f64) -> String {
    let s = secs.max(0.0).round() as u64;
    let (h, m, x) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 { format!("{h}:{m:02}:{x:02}") } else { format!("{m}:{x:02}") }
}

/// What servers are told the app is, as IDM does: a current browser's user
/// agent unless the user set their own. Some servers serve byte ranges only
/// to browsers: a pixeldrain mirror answered the app's own
/// "download_craft/x" with the whole 3.8 GB file (200) to a range request,
/// so the file came over one connection, slowly, while a browser's got 206.
pub const BROWSER_USER_AGENT: &str =
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/142.0.0.0 Safari/537.36";

/// The app naming itself, for sites that refuse a browser's agent from a
/// program (see `fallback_chain`). Not "download_craft/…": that prefix
/// means "default" to `effective_user_agent`.
pub const APP_USER_AGENT: &str =
    concat!("DownloadCraft/", env!("CARGO_PKG_VERSION"), " (+https://github.com/hungry-detective/downloadcraft)");

pub fn effective_user_agent(set: &str) -> String {
    let t = set.trim();
    if t.is_empty() || t.starts_with("download_craft/") {
        BROWSER_USER_AGENT.to_string()
    } else {
        t.to_string()
    }
}

/// Per-download + global options for the engine.
#[derive(Debug, Clone)]
pub struct EngineOpts {
    pub speed_limit_bps: u64,
    pub timeout_secs: u64,
    pub max_retries: u32,
    pub user_agent: String,
    pub referer: String,
    /// The YouTube video this is, for its cover picture ("" = not one, or
    /// the page is the referer).
    pub video_id: String,
    pub cookie: String,
    pub username: String,
    pub password: String,
    pub proxy_url: String,
    /// Allow the engine to rename the file from server/video metadata.
    /// CLI one-shot downloads set this false to honor an explicit -o path.
    pub allow_rename: bool,
    /// Optional expected SHA-256 hex digest; verified after transfer.
    /// Empty = skip verification.
    pub expected_sha256: String,
    pub expected_duration_secs: u64,
    pub require_audio: bool,
    /// When true, an existing destination file is replaced instead of
    /// auto-renaming to `name (1).ext`.
    pub overwrite_existing: bool,
    /// Preferred YouTube quality from the extension menu ("720p", "1080p60",
    /// ...). Empty = best available. Honored at resolve time by picking the
    /// highest stream at or below it.
    pub quality_pref: String,
    /// Only this part of the video, in seconds (from, to): yt-dlp fetches
    /// just that section and cuts it exactly. Set from a "@part=" suffix on
    /// the quality (see [`split_part`]).
    pub part: Option<(f64, f64)>,
    /// Live scheduler override (speed windows): when present, the rate
    /// limiter honors it over `speed_limit_bps` without restarts.
    pub global_limit: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// This download's own live cap (bytes/s, 0 = none): its progress window.
    pub own_limit: Option<std::sync::Arc<std::sync::atomic::AtomicU64>>,
    /// Maximum concurrent connections to ONE host across every download
    /// (Queue v2). 0 = no extra cap. Enforced process-wide, so three
    /// simultaneous jobs cannot open 3×8 sockets to the same server.
    pub per_host_conns: usize,
    /// Origin / Authorization / CDN x-* headers the browser player sent with
    /// the captured media, replayed so token-checked CDNs don't answer 403.
    pub captured_headers: CapturedHeaders,
    /// The player's site ("https://player.example"), sent as Origin to every
    /// other site this download asks. Set for the second try of a stream whose
    /// server refused the first: a player's own requests always carry it.
    pub page_origin: String,
    /// The browser's side of a captured download: its request headers,
    /// method/body, server IP and proxy (see model::BrowserContext).
    pub browser: Option<crate::model::BrowserContext>,
    /// YouTube visitor id for a yt-dlp retry after a bot check (empty =
    /// yt-dlp's own). Set only by the fallback chain.
    pub ytdlp_visitor_data: String,
    /// Name of this download's log (the queue id); empty = no log.
    pub log_key: String,
    /// Mirrors of the file (other URLs serving the same bytes).
    pub mirrors: Vec<String>,
    /// Allow HTTP/2 (off by default: one TCP connection per segment is the
    /// whole point of a segmented download). The fallback chain turns it on
    /// for servers that refuse HTTP/1.1.
    pub http2: bool,
    /// Connect over IPv6 too (off: connections are bound to IPv4, see
    /// client_builder). The fallback chain turns it on for a host that has
    /// no working IPv4 path or failed its name lookup.
    pub any_ip: bool,
    /// Go out by this address (one of several networks used at once).
    pub bind_to: Option<std::net::IpAddr>,
    /// yt-dlp presents a browser's TLS fingerprint (`--impersonate`, its
    /// bundled curl_cffi): set for the Cloudflare retry in `fallback_chain`.
    pub impersonate: bool,
    /// The browser's own user agent for yt-dlp (`--user-agent`): a bot
    /// shield's clearance cookie taken from the browser holds only with it.
    pub ytdlp_user_agent: String,
    /// HTTP Digest login learned from the server's challenge (shared by
    /// every clone of these options).
    pub digest: Arc<std::sync::Mutex<Option<DigestAuth>>>,
    /// MKV, most compatible, chapters, subtitles only, sound language
    /// (taken off the quality by `download`).
    pub extras: VideoExtras,
    /// A site rule accepts this site's bad certificates.
    pub ignore_certs: bool,
}

/// An HTTP Digest challenge (RFC 7616, MD5 / qop=auth).
#[derive(Debug, Clone, Default)]
pub struct DigestAuth {
    realm: String,
    nonce: String,
    opaque: Option<String>,
    qop_auth: bool,
    nc: u32,
}

impl DigestAuth {
    /// Parse `WWW-Authenticate: Digest realm="…", nonce="…", qop="auth"`.
    pub fn parse(header: &str) -> Option<Self> {
        let rest = header.trim().strip_prefix("Digest")?.trim();
        let mut d = DigestAuth::default();
        let mut algo_ok = true;
        for part in split_auth_params(rest) {
            let (k, v) = part.split_once('=')?;
            let v = v.trim().trim_matches('"').to_string();
            match k.trim().to_ascii_lowercase().as_str() {
                "realm" => d.realm = v,
                "nonce" => d.nonce = v,
                "opaque" => d.opaque = Some(v),
                "qop" => d.qop_auth = v.split(',').any(|q| q.trim() == "auth"),
                "algorithm" => algo_ok = v.eq_ignore_ascii_case("MD5"),
                _ => {}
            }
        }
        (algo_ok && !d.nonce.is_empty()).then_some(d)
    }

    /// The Authorization header for one request.
    pub fn header(&mut self, user: &str, pass: &str, method: &str, uri: &str) -> String {
        use md5::{Digest, Md5};
        let hex = |s: String| format!("{:x}", Md5::digest(s.as_bytes()));
        let ha1 = hex(format!("{user}:{}:{pass}", self.realm));
        let ha2 = hex(format!("{method}:{uri}"));
        self.nc += 1;
        let nc = format!("{:08x}", self.nc);
        let cnonce = format!("{:016x}", chrono::Local::now().timestamp_nanos_opt().unwrap_or(0) as u64 ^ 0x9e37_79b9_7f4a_7c15);
        let mut h = if self.qop_auth {
            let resp = hex(format!("{ha1}:{}:{nc}:{cnonce}:auth:{ha2}", self.nonce));
            format!(r#"Digest username="{user}", realm="{}", nonce="{}", uri="{uri}", qop=auth, nc={nc}, cnonce="{cnonce}", response="{resp}""#, self.realm, self.nonce)
        } else {
            let resp = hex(format!("{ha1}:{}:{ha2}", self.nonce));
            format!(r#"Digest username="{user}", realm="{}", nonce="{}", uri="{uri}", response="{resp}""#, self.realm, self.nonce)
        };
        if let Some(o) = &self.opaque {
            h.push_str(&format!(r#", opaque="{o}""#));
        }
        h.push_str(", algorithm=MD5");
        h
    }
}

/// Split `a="x, y", b=z` on the commas between parameters.
fn split_auth_params(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (Vec::new(), String::new(), false);
    for c in s.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                cur.push(c);
            }
            ',' if !quoted => {
                if !cur.trim().is_empty() {
                    out.push(cur.trim().to_string());
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// Ask the server once, without credentials, whether it wants a Digest
/// login; remember the challenge for every later request.
async fn learn_digest(client: &reqwest::Client, opts: &EngineOpts, url: &str) {
    let Ok(resp) = client.get(url).header(reqwest::header::RANGE, "bytes=0-0").send().await else { return };
    if resp.status() != reqwest::StatusCode::UNAUTHORIZED {
        return;
    }
    for v in resp.headers().get_all(reqwest::header::WWW_AUTHENTICATE) {
        if let Some(d) = v.to_str().ok().and_then(DigestAuth::parse) {
            *mutex_guard(&opts.digest) = Some(d);
            return;
        }
    }
}

/// Request headers captured by the extension for one download. They are
/// sent only to the site they were captured from, never to unrelated hosts a
/// playlist or redirect points at (bearer tokens must not leak).
#[derive(Debug, Clone, Default)]
pub struct CapturedHeaders {
    site: String,
    headers: Vec<(String, String)>,
    /// Subtitle files the page's player loaded.
    pub(crate) subs: Vec<subtitles::Track>,
}

impl CapturedHeaders {
    /// A site rule's own headers, sent to that site whatever their name.
    pub fn with_rule_headers(mut self, url: &str, extra: Vec<(String, String)>) -> Self {
        if extra.is_empty() {
            return self;
        }
        if let Some(site) = site_of_url(url) {
            self.site = site;
            for (k, v) in extra {
                let k = k.to_ascii_lowercase();
                self.headers.retain(|(h, _)| *h != k);
                self.headers.push((k, v));
            }
        }
        self
    }

    pub fn for_url(url: &str, headers: &std::collections::BTreeMap<String, String>) -> Self {
        let subs = headers.get(subtitles::SENT_AS).map(|v| subtitles::sent(v)).unwrap_or_default();
        let Some(site) = site_of_url(url) else { return Self { subs, ..Self::default() } };
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
            // "!name": another app on the phone asked for it, so any name goes.
            .filter_map(|(k, v)| match k.strip_prefix('!') {
                Some(own) => (!own_business(own)).then(|| (own.to_string(), v)),
                None => replayable_header(&k).then_some((k, v)),
            })
            .filter(|(k, v)| k != subtitles::SENT_AS && !v.is_empty() && !v.contains(['\r', '\n']))
            .collect();
        if headers.is_empty() { Self { subs, ..Self::default() } } else { Self { site, headers, subs } }
    }

    fn applies_to(&self, url: &str) -> bool {
        !self.headers.is_empty() && site_of_url(url).as_deref() == Some(self.site.as_str())
    }
}

/// Which captured request headers may be replayed by the engine. Cookie and
/// Referer travel in their own fields; hop-by-hop, range and fetch-metadata
/// headers are the engine's own business.
pub fn replayable_header(name: &str) -> bool {
    name == "origin" || name == "authorization" || (name.starts_with("x-") && name != "x-client-data")
}

/// Headers the engine always sets by itself.
fn own_business(name: &str) -> bool {
    name.is_empty()
        || matches!(
            name,
            "host" | "range" | "if-range" | "content-length" | "connection" | "accept-encoding" | "transfer-encoding" | "te" | "upgrade" | "cookie" | "referer" | "user-agent"
        )
}

/// Registrable site of a URL's host ("a.b.example.co.uk" -> "example.co.uk",
/// "rr1.googlevideo.com" -> "googlevideo.com"). Approximate public-suffix
/// handling: a two-letter country TLD under a short second level (co.uk,
/// com.au) keeps three labels.
fn site_of_url(url: &str) -> Option<String> {
    let host = reqwest::Url::parse(url).ok()?.host_str()?.trim_end_matches('.').to_ascii_lowercase();
    if host.parse::<std::net::IpAddr>().is_ok() || !host.contains('.') {
        return Some(host);
    }
    // Multi-tenant hosting: every customer has its own subdomain, so the
    // site is the whole host (d111.cloudfront.net is not d222's).
    const SHARED_SUFFIXES: &[&str] = &[
        "cloudfront.net", "akamaized.net", "akamaihd.net", "edgesuite.net", "azureedge.net",
        "blob.core.windows.net", "fastly.net", "b-cdn.net", "r2.dev", "r2.cloudflarestorage.com",
        "workers.dev", "pages.dev", "github.io", "githubusercontent.com", "gitlab.io",
        "herokuapp.com", "appspot.com", "web.app", "firebaseapp.com", "netlify.app",
        "vercel.app", "amazonaws.com", "storage.googleapis.com", "googleusercontent.com",
        "digitaloceanspaces.com", "backblazeb2.com", "onrender.com", "fly.dev",
    ];
    if SHARED_SUFFIXES.iter().any(|s| host.ends_with(&format!(".{s}"))) {
        return Some(host);
    }
    let labels: Vec<&str> = host.split('.').collect();
    let n = labels.len();
    let keep = if n >= 3 && labels[n - 1].len() == 2 && labels[n - 2].len() <= 3 { 3 } else { 2 };
    Some(labels[n.saturating_sub(keep)..].join("."))
}

impl EngineOpts {
    /// The browser's headers that go with a request to `url`: those captured
    /// for its site, and the player's Origin for any other site than its own.
    pub(crate) fn headers_for(&self, url: &str) -> Vec<(String, String)> {
        let mut out = if self.captured_headers.applies_to(url) { self.captured_headers.headers.clone() } else { Vec::new() };
        let origin = self.page_origin.trim();
        if !origin.is_empty() && !out.iter().any(|(n, _)| n == "origin") && cross_origin(origin, url).is_some() {
            out.push(("origin".to_string(), origin.to_string()));
        }
        out
    }
}

/// The site `page` is on ("https://player.example"), when `url` is on another
/// host: what a browser sends that host as Origin.
pub(crate) fn cross_origin(page: &str, url: &str) -> Option<String> {
    let p = reqwest::Url::parse(page.trim()).ok().filter(|p| matches!(p.scheme(), "http" | "https"))?;
    let u = reqwest::Url::parse(url).ok()?;
    (p.host_str()? != u.host_str()?).then(|| p.origin().ascii_serialization())
}

/// The length a Facebook or Instagram file's own link names (`efg`, a small
/// JSON with "duration_s"). A page with several videos (stories) can hand
/// over another one's length; the link never does.
pub fn link_duration(url: &str) -> Option<u64> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?;
    if !(host.ends_with(".fbcdn.net") || host.ends_with(".cdninstagram.com")) {
        return None;
    }
    let efg = u.query_pairs().find(|(k, _)| k == "efg")?.1;
    let facts: serde_json::Value = serde_json::from_slice(&crate::model::base64_decode(&efg)?).ok()?;
    facts.get("duration_s")?.as_u64().filter(|s| *s > 0 && *s < 86_400)
}

impl Default for EngineOpts {
    fn default() -> Self {
        Self {
            speed_limit_bps: 0,
            own_limit: None,
            timeout_secs: 60,
            max_retries: 5,
            user_agent: String::new(),
            referer: String::new(),
            cookie: String::new(),
            username: String::new(),
            video_id: String::new(),
            password: String::new(),
            proxy_url: String::new(),
            allow_rename: true,
            expected_sha256: String::new(),
            expected_duration_secs: 0,
            require_audio: false,
            overwrite_existing: false,
            quality_pref: String::new(),
            part: None,
            global_limit: None,
            per_host_conns: 0,
            captured_headers: CapturedHeaders::default(),
            page_origin: String::new(),
            browser: None,
            ytdlp_visitor_data: String::new(),
            log_key: String::new(),
            mirrors: Vec::new(),
            http2: false,
            any_ip: false,
            bind_to: None,
            impersonate: false,
            ytdlp_user_agent: String::new(),
            digest: Default::default(),
            extras: VideoExtras::default(),
            ignore_certs: false,
        }
    }
}

// ---- per-download log (IDM keeps one per download) -------------------------

/// The stage an engine names as its transfer starts, telling which one
/// downloads: shown for a few seconds before the status says Downloading.
pub const PHASE_APP_ENGINE: &str = "Downloading using app engine";
pub const PHASE_YTDLP: &str = "Downloading using yt-dlp";

/// Whether `phase` only says the transfer is under way (no stage to name).
/// A phase that runs after every byte has arrived (a merge, an MP3
/// conversion): the row names it even though the bar is full.
pub fn phase_is_finishing(phase: &str) -> bool {
    phase == "Merging" || phase == "Making the video" || phase.starts_with("Converting")
}

/// How far a finishing phase is: "Converting to MP3 · 40%" is 40.
pub fn phase_percent(phase: &str) -> Option<u32> {
    phase_is_finishing(phase).then(|| phase.rsplit_once(" · ")?.1.strip_suffix('%')?.trim().parse().ok()).flatten()
}

/// A stage as people read it: "Merging" is the video and its sound being
/// joined into one file.
pub fn phase_label(phase: &str) -> String {
    match phase {
        "Merging" => "Joining video and sound".to_string(),
        p => p.to_string(),
    }
}

pub fn phase_is_downloading(phase: &str) -> bool {
    phase == "Downloading" || phase == PHASE_APP_ENGINE || phase == PHASE_YTDLP
}

/// Where download `key`'s log lives (`<config>/logs/<key>.log`).
pub fn job_log_path(key: &str) -> Option<PathBuf> {
    if key.is_empty() || !key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return None;
    }
    crate::model::config_dir().map(|d| d.join("logs").join(format!("{key}.log")))
}

/// Append one line to download `key`'s log, keeping the file small.
/// [`job_log`] for other modules (the torrent one).
pub fn job_log_pub(key: &str, line: String) {
    job_log(key, line)
}

pub fn job_log(key: &str, line: impl AsRef<str>) {
    let Some(path) = job_log_path(key) else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(&path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        if let Ok(old) = std::fs::read_to_string(&path) {
            // Halved at a character boundary: a Bengali or emoji name in the
            // log must not make the cut panic.
            let mut mid = old.len() / 2;
            while !old.is_char_boundary(mid) {
                mid += 1;
            }
            let keep = &old[mid..];
            let cut = keep.find('\n').map(|i| &keep[i + 1..]).unwrap_or(keep);
            let _ = std::fs::write(&path, cut);
        }
    }
    use std::io::Write;
    // One write per line: connections logging at the same moment would
    // otherwise interleave their pieces ("[01:57:57[01:57:57] ] …").
    let text = format!("[{}] {}\n", chrono::Local::now().format("%H:%M:%S"), line.as_ref().replace(['\r', '\n'], " "));
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// The folder chosen for unfinished downloads (Settings -> Download Engine
/// -> Temporary folder); None = next to the file.
pub fn work_dir() -> Option<PathBuf> {
    let d = crate::model::ui_pref_str("temp_dir", "");
    let d = d.trim();
    (!d.is_empty()).then(|| PathBuf::from(d))
}

/// Unfinished engine data for `dest`, in the temporary folder or next to it.
pub fn has_partial(dest: &std::path::Path) -> bool {
    downloadcraft_engine::has_partial(dest) || work_dir().is_some_and(|w| downloadcraft_engine::has_partial_in(dest, Some(&w)))
}

/// Drop the engine's unfinished data for `dest` wherever it is.
/// Where a preview player reads each download now (row id → byte, when):
/// set by `preview.rs`, read by the running download, whose free
/// connections then fill from there first.
static PLAYERS: std::sync::Mutex<Option<std::collections::HashMap<u64, (u64, std::time::Instant)>>> = std::sync::Mutex::new(None);

/// A preview player of download `id` reads (or waits) at byte `pos`.
pub fn set_player_at(id: u64, pos: u64) {
    if let Ok(mut g) = PLAYERS.lock() {
        g.get_or_insert_with(Default::default).insert(id, (pos, std::time::Instant::now()));
    }
}

/// Where a preview player of download `key` (its row id) read in the last
/// 15 seconds.
pub fn player_at(key: &str) -> Option<u64> {
    let id: u64 = key.parse().ok()?;
    let mut g = PLAYERS.lock().ok()?;
    let map = g.as_mut()?;
    map.retain(|_, (_, t)| t.elapsed() < std::time::Duration::from_secs(15));
    map.get(&id).map(|(p, _)| *p)
}

/// When each file's download was last started, by its path. Clean-up of an
/// older download with the same name goes on for seconds after it was
/// removed, and must not take the new one's data (a 1.75 GB download then
/// failed at 100%: its unfinished file was gone).
static STARTED: std::sync::Mutex<Option<std::collections::HashMap<PathBuf, std::time::Instant>>> = std::sync::Mutex::new(None);

/// The path as Windows compares it (no difference between A and a).
pub fn path_key(dest: &std::path::Path) -> PathBuf {
    if cfg!(windows) {
        PathBuf::from(dest.to_string_lossy().to_lowercase().replace('/', "\\"))
    } else {
        dest.to_path_buf()
    }
}

/// A download to `dest` starts now.
pub fn note_started(dest: &std::path::Path) {
    let mut g = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    g.get_or_insert_with(Default::default).insert(path_key(dest), std::time::Instant::now());
}

/// Whether a download to `dest` started after `t`: its data is a new one's.
pub fn started_after(dest: &std::path::Path, t: std::time::Instant) -> bool {
    let g = STARTED.lock().unwrap_or_else(|e| e.into_inner());
    g.as_ref().and_then(|m| m.get(&path_key(dest))).is_some_and(|s| *s > t)
}

pub fn remove_partial(dest: &std::path::Path) {
    downloadcraft_engine::remove_partial(dest);
    remove_hls_parts(dest);
    remove_work_dirs(dest);
    if let Some(w) = work_dir() {
        downloadcraft_engine::remove_partial_in(dest, Some(&w));
    }
}

/// Stop a background download (the Download dialog's early start) so another
/// can continue it: raise its stop flag and wait — at most `max`, back as
/// soon as it ends — for it to write its journal and let go of its files.
/// Aborting right away left no journal (the engine writes one every 3 s and
/// on stop), so the app started the file again from 0 % and its progress
/// showed "Connecting…" before jumping back up. Returns whether it ended.
pub fn stop_for_handover<T>(shared: &SharedState, handle: &tokio::task::JoinHandle<T>, max: std::time::Duration) -> bool {
    shared.cancelled.store(true, Ordering::SeqCst);
    let deadline = std::time::Instant::now() + max;
    while !handle.is_finished() && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let ended = handle.is_finished();
    handle.abort();
    ended
}

/// Move `from`'s unfinished data so it continues as `to` (the journal is
/// keyed by the URL, not the path, so a resume picks it up under the new
/// name). Data next to the file and in the temporary folder both move.
/// Returns whether anything was moved.
pub fn move_partial(from: &std::path::Path, to: &std::path::Path) -> bool {
    let wd = work_dir();
    let mut pairs = vec![
        (downloadcraft_engine::data_path(from), downloadcraft_engine::data_path(to)),
        (downloadcraft_engine::journal_path(from), downloadcraft_engine::journal_path(to)),
    ];
    if let Some(w) = wd.as_deref() {
        pairs.push((downloadcraft_engine::data_path_in(from, Some(w)), downloadcraft_engine::data_path_in(to, Some(w))));
        pairs.push((downloadcraft_engine::journal_path_in(from, Some(w)), downloadcraft_engine::journal_path_in(to, Some(w))));
    }
    // The file may already have a partial of its own (a paused download
    // whose link was clicked again: the Download window's early start began
    // from 0 in its scratch folder). Keep whichever has more bytes of the
    // same file; replacing a 15% partial with a few seconds' worth made
    // every part start again from its beginning.
    let done = |dest: &std::path::Path| -> Option<(u64, u64)> {
        let mut js = vec![downloadcraft_engine::journal_path(dest)];
        if let Some(w) = wd.as_deref() {
            js.push(downloadcraft_engine::journal_path_in(dest, Some(w)));
        }
        js.iter()
            .filter_map(|j| downloadcraft_engine::journal_progress(j))
            .max_by_key(|(_, d)| *d)
    };
    if let (Some((t_from, d_from)), Some((t_to, d_to))) = (done(from), done(to)) {
        if t_from == t_to && d_to >= d_from && has_partial(to) {
            return false;
        }
    }
    let mut moved = false;
    for (a, b) in pairs {
        if !a.is_file() {
            continue;
        }
        // The journal belongs to its file's path (the engine's resume key):
        // re-key it for the new one, or the moved bytes are thrown away and
        // the download starts again from 0.
        if a.to_string_lossy().ends_with(".dcjournal") {
            downloadcraft_engine::rekey_journal(&a, &to.to_string_lossy());
        }
        if let Some(dir) = b.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::remove_file(&b);
        // A rename across drives fails: copy, then remove.
        let ok = std::fs::rename(&a, &b).is_ok() || (std::fs::copy(&a, &b).is_ok() && std::fs::remove_file(&a).is_ok());
        moved |= ok;
    }
    moved
}

/// Every unfinished-data path of `dest` (for deleting leftovers).
pub fn partial_paths(dest: &std::path::Path) -> Vec<PathBuf> {
    let mut v = vec![
        downloadcraft_engine::data_path(dest),
        downloadcraft_engine::journal_path(dest),
        dest.with_extension("dcftp"),
        dest.with_extension("dcftpparts"),
    ];
    if let Some(w) = work_dir() {
        v.push(downloadcraft_engine::data_path_in(dest, Some(&w)));
        v.push(downloadcraft_engine::journal_path_in(dest, Some(&w)));
    }
    v
}

impl EngineOpts {
    pub fn build_client(&self) -> Result<reqwest::Client> {
        Ok(self.client_builder()?.build()?)
    }

    /// A client that connects to the server address the browser used for
    /// `url` (same CDN edge, IP-bound tokens) - only when that address
    /// answers right now; None = use the normal client.
    pub async fn pinned_client(&self, url: &str) -> Option<reqwest::Client> {
        let ip: std::net::IpAddr = self.browser.as_ref()?.server_ip.parse().ok()?;
        // The client binds IPv4 (see client_builder): IPv6 cannot be pinned.
        if !ip.is_ipv4() {
            return None;
        }
        let u = reqwest::Url::parse(url).ok()?;
        let host = u.host_str()?.to_string();
        if host.parse::<std::net::IpAddr>().is_ok() || proxy_choice(&self.proxy_url) != ProxyChoice::System {
            return None;
        }
        let port = u.port_or_known_default()?;
        let addr = std::net::SocketAddr::new(ip, port);
        let reach = tokio::time::timeout(std::time::Duration::from_secs(3), tokio::net::TcpStream::connect(addr)).await;
        if !matches!(reach, Ok(Ok(_))) {
            return None;
        }
        self.client_builder().ok()?.resolve(&host, addr).build().ok()
    }

    fn client_builder(&self) -> Result<reqwest::ClientBuilder> {
        // HTTP/1.1 only: several media servers RST or truncate H2 streams
        // from non-browser TLS stacks, while plain H1 range GETs work.
        // IPv4-only egress: a broken IPv6 path (tunnel/relay) completes TCP
        // but serves bot-wall 403s and mid-stream cuts on media edges, while
        // the identical request over IPv4 returns 206 (verified live:
        // curl -4 206 vs curl -6 connection failure on the same URL that
        // our Happy-Eyeballs client kept failing). Binding the source to
        // IPv4 steers every connection at the verified-good path.
        // P2: pooled keepalive connections (segmented/chunked/HLS/DASH open
        // dozens of short requests per file) + TCP keepalives so throttled
        // CDN idle sockets don't die mid-range. H2/IPv6 stay OFF until a
        // live CDN proof run clears them (see docs/ROADMAP.md).
        // Captured headers ride on every request, and on a redirect reqwest
        // strips only Authorization/Cookie: an x-* token or Origin would
        // follow a redirect to any host. Refuse redirects that leave the
        // captured site instead (the browser already resolved its own).
        let redirect = match self.captured_headers.headers.is_empty() {
            true => reqwest::redirect::Policy::limited(10),
            false => {
                let site = self.captured_headers.site.clone();
                reqwest::redirect::Policy::custom(move |attempt| {
                    if attempt.previous().len() >= 10 {
                        attempt.error("too many redirects")
                    } else if site_of_url(attempt.url().as_str()).as_deref() != Some(site.as_str()) {
                        attempt.error("redirected to another site while carrying captured browser headers; capture the video again from its page")
                    } else {
                        attempt.follow()
                    }
                })
            }
        };
        let mut b = reqwest::Client::builder()
            .user_agent(effective_user_agent(&self.user_agent))
            .redirect(redirect)
            .tcp_nodelay(true)
            .pool_idle_timeout(std::time::Duration::from_secs(30))
            .pool_max_idle_per_host(16)
            .tcp_keepalive(std::time::Duration::from_secs(60));
        if self.timeout_secs > 0 {
            // Connect timeout ONLY: reqwest's `timeout` limits the whole
            // transfer, which wrongly kills big files on slow links.
            b = b.connect_timeout(std::time::Duration::from_secs(self.timeout_secs));
        }
        // Settings → Network: held to one adapter (a VPN's), which is also
        // the kill switch (nothing starts while it is down), and the DNS.
        let bind = crate::netlock::bind_ip().map_err(anyhow::Error::msg)?.or(self.bind_to);
        match bind {
            Some(ip) => b = b.local_address(ip),
            None if !self.any_ip => b = b.local_address(std::net::IpAddr::from([0, 0, 0, 0])),
            None => {}
        }
        if let Some(r) = crate::netlock::resolver(bind) {
            b = b.dns_resolver(r);
        }
        if !self.http2 {
            b = b.http1_only();
        }
        if ignore_cert_errors() || self.ignore_certs {
            b = b.danger_accept_invalid_certs(true);
        }
        match proxy_choice(&self.proxy_url) {
            ProxyChoice::Direct => b = b.no_proxy(),
            ProxyChoice::Pac(script) => {
                b = b.no_proxy().proxy(reqwest::Proxy::custom(move |u| {
                    crate::sysproxy::pac_proxy_for(&script, u.as_str()).and_then(|p| reqwest::Url::parse(&p).ok())
                }));
            }
            ProxyChoice::Manual(url) => {
                // Settings → Proxy can limit its own proxy to http or https
                // pages; a browser's proxy (same field) covers everything.
                let mine = crate::model::ui_pref_str("proxy_url", "").trim() == url;
                let only = crate::model::ui_pref_str("proxy_protocols", "http,https");
                let has = |k: &str| only.split(',').any(|p| p.trim() == k);
                let (http, https) = (has("http"), has("https"));
                b = b.no_proxy();
                b = match (mine, http, https) {
                    (true, true, false) => b.proxy(reqwest::Proxy::http(&url)?),
                    (true, false, true) => b.proxy(reqwest::Proxy::https(&url)?),
                    (true, false, false) => b,
                    _ => b.proxy(reqwest::Proxy::all(&url)?),
                };
            }
            ProxyChoice::System => {
                if crate::sysproxy::auto_configured() {
                    // Windows uses a PAC script / auto-detect: ask it per host.
                    b = b.proxy(reqwest::Proxy::custom(|u| {
                        crate::sysproxy::proxy_for(u.as_str()).and_then(|p| reqwest::Url::parse(&p).ok())
                    }));
                }
            }
        }
        Ok(b)
    }

    /// The proxy a download of `url` goes through: the one set in Settings,
    /// else what the system's PAC script picks (for tools like yt-dlp that
    /// do not read it themselves).
    /// An empty string means "connect directly" (yt-dlp's `--proxy ""`).
    pub fn effective_proxy(&self, url: &str) -> Option<String> {
        match proxy_choice(&self.proxy_url) {
            ProxyChoice::Direct => Some(String::new()),
            ProxyChoice::Pac(script) => Some(crate::sysproxy::pac_proxy_for(&script, url).unwrap_or_default()),
            ProxyChoice::Manual(u) => Some(u),
            ProxyChoice::System => crate::sysproxy::proxy_for(url),
        }
    }

    pub(crate) fn get(&self, client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
        self.apply(client.get(url), Some(url))
    }

    fn post(&self, client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
        self.apply(client.post(url), Some(url))
    }

    fn head(&self, client: &reqwest::Client, url: &str) -> reqwest::RequestBuilder {
        self.apply(client.head(url), Some(url))
    }

    pub(crate) fn apply(
        &self,
        mut r: reqwest::RequestBuilder,
        url: Option<&str>,
    ) -> reqwest::RequestBuilder {
        r = r
            .header(reqwest::header::ACCEPT, "*/*")
            .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9");
        // Google Drive refuses a cross-site CORS fetch (403): its files are
        // fetched the way a typed-in address is.
        r = if url.is_some_and(crate::gdrive::is_google_host) {
            r.header("Sec-Fetch-Dest", "document")
                .header("Sec-Fetch-Mode", "navigate")
                .header("Sec-Fetch-Site", "none")
        } else {
            // Browser streaming headers: FB/IG and other media CDNs throttle
            // or drop non-browser Range requests. These match what the
            // extension captures from a real navigation.
            r.header("Sec-Fetch-Dest", "empty")
                .header("Sec-Fetch-Mode", "cors")
                .header("Sec-Fetch-Site", "cross-site")
        };
        // Client Hints: strict googlevideo edges (SABR/adaptive serving)
        // 403 Range requests that lack them — the legacy progressive edge
        // doesn't care, which is why small files always worked. Derived
        // from the configured UA so the two can never disagree (a lying
        // hint pair is more suspicious than none at all).
        if let Some(v) = chrome_major(&effective_user_agent(&self.user_agent)) {
            r = r
                .header(
                    "sec-ch-ua",
                    format!("\"Chromium\";v=\"{v}\", \"Google Chrome\";v=\"{v}\", \"Not-A.Brand\";v=\"99\""),
                )
                .header("sec-ch-ua-mobile", "?0")
                .header("sec-ch-ua-platform", format!("\"{}\"", client_hint_platform(&effective_user_agent(&self.user_agent))));
        }
        // The browser's own request headers for this capture (User-Agent,
        // Accept, Accept-Language, client hints) replace the defaults above:
        // the server sees the same request the browser made.
        if let Some(b) = self.browser.as_ref().filter(|b| !b.headers.is_empty()) {
            let mut map = reqwest::header::HeaderMap::new();
            for (k, v) in &b.headers {
                if k == "content-type" && !b.is_post() {
                    continue;
                }
                if let (Ok(n), Ok(v)) = (
                    reqwest::header::HeaderName::from_bytes(k.as_bytes()),
                    reqwest::header::HeaderValue::from_str(v),
                ) {
                    map.insert(n, v);
                }
            }
            r = r.headers(map);
        }
        // Default page referer for social CDNs when the caller captured none:
        // bare CDN hosts (fbcdn/instagram) often 403 Range requests with no
        // Referer while serving the same bytes with one.
        let mut referer = self.referer.trim().to_string();
        if referer.is_empty() {
            if let Some(u) = url {
                let low = u.to_ascii_lowercase();
                if low.contains("fbcdn.net") || low.contains("facebook.com") {
                    referer = "https://www.facebook.com/".to_string();
                } else if low.contains("cdninstagram.com") || low.contains("instagram.com") {
                    referer = "https://www.instagram.com/".to_string();
                }
            }
        }
        if !referer.is_empty() {
            r = r.header(reqwest::header::REFERER, referer);
        }
        if !self.cookie.trim().is_empty() {
            r = r.header(reqwest::header::COOKIE, self.cookie.trim().to_string());
        }
        // In place of the defaults above, never beside them (`header` adds a
        // second one).
        let mut own = reqwest::header::HeaderMap::new();
        for (name, value) in url.map(|u| self.headers_for(u)).unwrap_or_default() {
            if let (Ok(n), Ok(v)) = (
                reqwest::header::HeaderName::from_bytes(name.as_bytes()),
                reqwest::header::HeaderValue::from_str(&value),
            ) {
                own.insert(n, v);
            }
        }
        r = r.headers(own);
        let digest = if self.username.trim().is_empty() { None } else { mutex_guard(&self.digest).clone() };
        if let (Some(mut d), Some(u)) = (digest, url) {
            let uri = reqwest::Url::parse(u)
                .map(|x| format!("{}{}", x.path(), x.query().map(|q| format!("?{q}")).unwrap_or_default()))
                .unwrap_or_else(|_| "/".into());
            let h = d.header(self.username.trim(), &self.password, "GET", &uri);
            if let Some(stored) = mutex_guard(&self.digest).as_mut() {
                stored.nc = d.nc;
            }
            r = r.header(reqwest::header::AUTHORIZATION, h);
        } else if !self.username.trim().is_empty() {
            r = r.basic_auth(
                self.username.trim(),
                if self.password.is_empty() {
                    None
                } else {
                    Some(self.password.clone())
                },
            );
        }
        r
    }
}

/// Streaming write buffer for the network loops. `tokio::fs::File` turns
/// every `write_all` into a blocking-pool round trip, so a stream that yields
/// 8–16 KiB chunks pays one dispatch per chunk; a 1 MiB buffer cuts that ~64×
/// and keeps the socket drain loop off the disk path.
const WRITE_BUF: usize = 1 << 20;

fn client_hint_platform(ua: &str) -> &'static str {
    if ua.contains("Android") { "Android" }
    else if ua.contains("iPhone") || ua.contains("iPad") { "iOS" }
    else if ua.contains("Windows") { "Windows" }
    else if ua.contains("Macintosh") { "macOS" }
    else if ua.contains("CrOS") { "Chrome OS" }
    else if ua.contains("Linux") { "Linux" }
    else { "Unknown" }
}

pub(crate) async fn wait_if_paused(shared: &Arc<SharedState>) -> Result<()> {
    loop {
        if shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        if !shared.paused.load(Ordering::SeqCst) {
            return Ok(());
        }
        tokio::time::sleep(std::time::Duration::from_millis(150)).await;
    }
}

/// Serialize jobs targeting the same destination (two concurrent writers
/// would interleave part/work files). Returns None when another job owns
/// the destination right now — callers fail loudly instead of corrupting.
fn claim_dest_job(dest: &std::path::Path) -> Option<crate::model::FsGuard> {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dest.to_string_lossy().hash(&mut h);
    let g = crate::model::fs_lock(&format!("job-{:x}", h.finish()));
    g.owned().then_some(g)
}

static WORK_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Unique sidecar dir per job so concurrent/retried jobs never share part
/// files (`dcwork-<pid>-<n>`).
fn unique_work_dir(dest: &std::path::Path) -> std::path::PathBuf {
    let n = WORK_COUNTER.fetch_add(1, Ordering::SeqCst);
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "dl".to_string());
    let parent = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    parent.join(format!("{stem}.dcwork-{}-{n}", std::process::id()))
}

/// Delete a download's work folders: the picture + sound legs kept for a
/// resume ("<name>.dcwork") and any one-off ones a crash left behind
/// ("<name>.dcwork-<pid>-<n>"). Only folders named after this file.
pub fn remove_work_dirs(dest: &std::path::Path) {
    let _ = std::fs::remove_dir_all(adaptive_work_dir(dest));
    let (Some(parent), Some(stem)) = (dest.parent(), dest.file_stem().map(|s| s.to_string_lossy().to_string())) else {
        return;
    };
    let prefix = format!("{stem}.dcwork-");
    if let Ok(rd) = std::fs::read_dir(parent) {
        for e in rd.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) && e.path().is_dir() {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
}

/// `https://host/dir/movie.mp4/index.m3u8?t=…` → `https://host/dir/movie.mp4?t=…`:
/// a stream a server makes on the fly from one video file names that file
/// just before its playlist.
pub(crate) fn vod_file_url(url: &str) -> Option<String> {
    let mut u = url::Url::parse(url).ok()?;
    let path = u.path().to_string();
    let (dir, last) = path.rsplit_once('/')?;
    let last = last.to_ascii_lowercase();
    if !last.ends_with(".m3u8") || !(last.starts_with("index") || last.starts_with("master") || last.starts_with("playlist")) {
        return None;
    }
    let file = dir.rsplit('/').next()?.to_ascii_lowercase();
    if ![".mp4", ".mkv", ".m4v", ".mov", ".webm"].iter().any(|e| file.ends_with(e)) {
        return None;
    }
    u.set_path(dir);
    Some(u.to_string())
}

/// yt-dlp's unfinished files for `dest` (`<name>.f398.mp4.part`,
/// `<name>.mp4.part`, `<name>….ytdl`, fragments), next to it or in the
/// hidden parts folder yt-dlp works in: a download it started can only be
/// continued by yt-dlp itself.
fn ytdlp_partial_paths(dest: &std::path::Path) -> Vec<PathBuf> {
    let (Some(dir), Some(stem)) = (dest.parent(), dest.file_stem().map(|s| s.to_string_lossy().to_string())) else {
        return Vec::new();
    };
    let prefix = format!("{stem}.");
    let mut found = Vec::new();
    for folder in [dir.to_path_buf(), dir.join(PARTS_DIR)] {
        for e in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(name) = e.file_name().into_string() else { continue };
            let Some(rest) = name.strip_prefix(&prefix) else { continue };
            if rest.contains(".part") || rest.ends_with("ytdl") || rest.ends_with(".temp") || rest == "part" {
                found.push(e.path());
            }
        }
    }
    found
}

/// Every unfinished piece a stream, yt-dlp or merge download keeps for
/// `dest` (folders whole): HLS's "<name>.parts" and older loose segments,
/// the "<name>.dcwork…" folders (video+audio merge, MP3), yt-dlp's part
/// files. "Send to another computer" packs these, so the other computer
/// goes on where this one stopped.
pub fn work_paths(dest: &std::path::Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = Vec::new();
    for p in [hls_dir(dest), adaptive_work_dir(dest), mp3_work_dir(dest)] {
        if p.exists() {
            v.push(p);
        }
    }
    v.extend(hls_loose_parts(dest).into_iter().map(|(_, p)| p));
    if let (Some(parent), Some(stem)) = (dest.parent(), dest.file_stem().map(|s| s.to_string_lossy().to_string())) {
        let prefix = format!("{stem}.dcwork-");
        for e in std::fs::read_dir(parent).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                v.push(e.path());
            }
        }
    }
    v.extend(ytdlp_partial_paths(dest));
    v.sort();
    v.dedup();
    v
}

pub fn has_ytdlp_partials(dest: &std::path::Path) -> bool {
    !ytdlp_partial_paths(dest).is_empty()
}

/// Delete yt-dlp's unfinished files for `dest` (see [`has_ytdlp_partials`]),
/// and the hidden parts folder once nothing else is left in it.
pub fn remove_ytdlp_partials(dest: &std::path::Path) {
    for p in ytdlp_partial_paths(dest) {
        let _ = if p.is_dir() { std::fs::remove_dir_all(&p) } else { std::fs::remove_file(&p) };
    }
    if let Some(dir) = dest.parent() {
        // Only removes an empty folder.
        let _ = std::fs::remove_dir(dir.join(PARTS_DIR));
    }
}

/// The picture leg of an adaptive (picture + sound) download: the engine
/// writes it like any file (`.dcdata` + journal), so preview can play it.
pub fn adaptive_video_leg(dest: &std::path::Path) -> PathBuf {
    adaptive_work_dir(dest).join("v")
}

/// yt-dlp's unfinished file for `dest` that preview can play: the largest
/// `.part` (the picture when picture and sound come apart).
pub fn ytdlp_live_part(dest: &std::path::Path) -> Option<PathBuf> {
    ytdlp_partial_paths(dest)
        .into_iter()
        .filter(|p| p.is_file() && p.to_string_lossy().ends_with(".part"))
        .filter_map(|p| std::fs::metadata(&p).ok().map(|m| (m.len(), p)))
        .max_by_key(|(n, _)| *n)
        .map(|(_, p)| p)
}

/// Whether a download still has a work folder on disk (see `remove_work_dirs`).
pub fn has_work_dirs(dest: &std::path::Path) -> bool {
    adaptive_work_dir(dest).exists() || hls_dir(dest).exists() || mp3_work_dir(dest).exists()
}

/// Where an MP3 download keeps its sound and the MP3 being made, until the
/// MP3 is ready ("<name>.dcwork-mp3"; `remove_work_dirs` clears it).
fn mp3_work_dir(dest: &std::path::Path) -> std::path::PathBuf {
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "dl".to_string());
    dest.with_file_name(format!("{stem}.dcwork-mp3"))
}

/// The work folder of an adaptive (picture + sound) download: one per
/// destination, the same on every attempt, so a paused, failed or restarted
/// download continues its legs from the bytes already there (the engine's
/// journal checks each leg's size against the fresh link). Only one job may
/// write a destination at a time (`claim_dest_job`).
fn adaptive_work_dir(dest: &std::path::Path) -> std::path::PathBuf {
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_else(|| "dl".to_string());
    let parent = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    parent.join(format!("{stem}.dcwork"))
}

/// Resume binding sidecar (P0): ties `.dcpart` bytes to the exact URL +
/// total (+ connection split) that wrote them. Offset-only resume corrupts
/// files when a re-capture (new signed URL, same filename) or a changed
/// server file reuses the name — the old prefix belongs to different bytes.
/// A missing sidecar (legacy partials, fixture seeds) still resumes by
/// length once, then gets bound; a mismatch discards the stale prefix.
#[derive(serde::Serialize, serde::Deserialize)]
struct ResumeMeta {
    url: String,
    total: Option<u64>,
    conns: usize,
}

fn resume_meta_path(dest: &std::path::Path) -> std::path::PathBuf {
    dest.with_extension("dcmeta")
}

/// Resume metadata is useful only while partial data exists. Call after
/// successful completion/verification; retain it for paused/failed jobs.
fn cleanup_completed_resume(dest: &std::path::Path) {
    if !dest.is_file() || dest.with_extension("dcpart").exists()
        || (0..16).any(|i| dest.with_extension(format!("dcpart{i}")).exists())
        || has_partial(dest) {
        return;
    }
    let _ = std::fs::remove_file(resume_meta_path(dest));
}

fn cleanup_completed_job(dest: &std::path::Path, shared: &Arc<SharedState>) {
    let resolved = mutex_guard(&shared.resolved_name).clone();
    let actual = resolved.map(|n| dest.with_file_name(n)).unwrap_or_else(|| dest.to_path_buf());
    cleanup_completed_resume(&actual);
}

fn read_resume_meta(dest: &std::path::Path) -> Option<ResumeMeta> {
    let raw = std::fs::read_to_string(resume_meta_path(dest)).ok()?;
    serde_json::from_str(&raw).ok()
}

fn write_resume_meta(dest: &std::path::Path, url: &str, total: Option<u64>, conns: usize) {
    let m = ResumeMeta { url: url.to_string(), total, conns };
    if let Ok(json) = serde_json::to_string(&m) {
        let _ = std::fs::write(resume_meta_path(dest), json);
    }
}

fn meta_matches(meta: &ResumeMeta, url: &str, total: Option<u64>, conns: usize) -> bool {
    if meta.url != url || meta.conns != conns {
        return false;
    }
    match (meta.total, total) {
        (Some(a), Some(b)) => a == b,
        // Unknown on either side: can't prove staleness, keep resuming.
        _ => true,
    }
}

/// Validated resume offset for `dest` (.dcpart length) against the given
/// URL/total/split. Drops stale prefixes (and ALL segmented parts `dcpart{i}`
/// for i in 0..16 — a halved re-split has fewer parts than the failed one)
/// on mismatch and (re)binds the sidecar.
pub(crate) fn resume_offset(
    dest: &std::path::Path,
    part_ext: &str,
    url: &str,
    total: Option<u64>,
    conns: usize,
) -> u64 {
    let part = dest.with_extension(part_ext);
    let have = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
    match read_resume_meta(dest) {
        Some(meta) if meta_matches(&meta, url, total, conns) => {
            // Adopt a newly learned total into the binding.
            if meta.total.is_none() && total.is_some() {
                write_resume_meta(dest, url, total, conns);
            }
            // Clamp absurd prefixes (total shrank server-side): the 416
            // paths handle the restart; never resume past the end.
            if let Some(t) = total {
                if t > 0 && have >= t {
                    return have;
                }
            }
            have
        }
        Some(_) => {
            // Bound to different bytes: discard, never resume across URLs.
            let _ = std::fs::remove_file(&part);
            for i in 0..16 {
                let _ = std::fs::remove_file(dest.with_extension(format!("dcpart{i}")));
            }
            let _ = std::fs::remove_file(resume_meta_path(dest));
            write_resume_meta(dest, url, total, conns);
            0
        }
        None => {
            // Legacy/unbound partial: resume once by length, then bind it.
            // (One-time hole for pre-sidecar files; self-heals on next run.)
            write_resume_meta(dest, url, total, conns);
            have
        }
    }
}
/// Shared token-bucket rate limiter: lives in the reusable engine crate.
pub use downloadcraft_engine::RateLimiter;

/// A link for the log: its site and path; what follows `?` is left out
/// (signed links carry tokens there, and logs get pasted into reports).
pub(crate) fn short_link(url: &str) -> String {
    match url.split_once('?') {
        Some((head, _)) => format!("{head}?…"),
        None => url.to_string(),
    }
}

/// "3m 14s", "1h 02m", "8.4s".
pub(crate) fn log_duration(d: std::time::Duration) -> String {
    let s = d.as_secs();
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, s % 3600 / 60)
    } else if s >= 60 {
        format!("{}m {:02}s", s / 60, s % 60)
    } else {
        format!("{:.1}s", d.as_secs_f64())
    }
}

/// "45% (512.0 MB of 1.12 GB)", or just the size when the total is unknown.
pub(crate) fn log_progress(shared: &SharedState) -> String {
    let got = shared.downloaded.load(Ordering::SeqCst);
    let total = shared.total.load(Ordering::SeqCst);
    if shared.has_total.load(Ordering::SeqCst) && total > 0 {
        format!("{}% ({} of {})", (got as f64 * 100.0 / total as f64).min(100.0) as u32, crate::model::format_bytes(got), crate::model::format_bytes(total))
    } else {
        crate::model::format_bytes(got)
    }
}

/// The top of a download's log: what is downloaded, where to, and with
/// which settings, so a copied log tells the whole story. Values the user
/// keeps private (cookies, a proxy's address, a link's tokens) are never
/// written, only whether they were used.
fn log_header(log: &str, url: &str, dest: &std::path::Path, connections: usize, opts: &EngineOpts, shared: &SharedState) {
    job_log(log, format!("──── Download Craft {} · {} ────", crate::model::APP_VERSION, crate::crash::system()));
    let name = dest.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let folder = dest.parent().map(|d| d.display().to_string()).unwrap_or_default();
    job_log(log, format!("file: {name}  (folder: {folder})"));
    job_log(log, format!("link: {}", short_link(url)));
    let limit = shared.limit_bps.load(Ordering::SeqCst).max(opts.speed_limit_bps);
    let proxy = match proxy_choice(&opts.proxy_url) {
        ProxyChoice::System => if cfg!(windows) { "Windows' setting" } else { "system setting" },
        ProxyChoice::Direct => "none",
        ProxyChoice::Pac(_) => "a PAC script",
        ProxyChoice::Manual(_) => "set by hand",
    };
    let agent = if opts.user_agent.trim().is_empty() || opts.user_agent.starts_with("download_craft/") { "a browser's" } else { "custom" };
    let yes = |b: bool| if b { "yes" } else { "no" };
    let quality = if opts.quality_pref.trim().is_empty() { String::new() } else { format!(" · quality {}", opts.quality_pref.trim()) };
    job_log(
        log,
        format!(
            "settings: {connections} connections · speed limit {} · proxy {proxy} · {agent} user agent · referer {} · cookies {}{quality}",
            if limit > 0 { format!("{}/s", crate::model::format_bytes(limit)) } else { "off".into() },
            yes(!opts.referer.trim().is_empty()),
            yes(!opts.cookie.trim().is_empty()),
        ),
    );
}

/// Entry point used by the UI. Downloads `url` to `dest` with N connections.
/// If `url` is an HTML page (e.g. YouTube), a direct media stream is
/// auto-detected first, like the video capture in classic download managers.
/// Plain (non-encrypted) HLS VOD playlists (.m3u8) are assembled
/// segment-by-segment; DASH (.mpd) likewise; `ftp://` URLs go to the
/// plain-FTP backend.
/// `DOWNLOAD_CRAFT_DEBUG`: when each start-up step of a download happens.
pub(crate) fn dbg_step(what: &str) {
    static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
    if std::env::var_os("DOWNLOAD_CRAFT_DEBUG").is_some() {
        let t = START.get_or_init(std::time::Instant::now).elapsed();
        eprintln!("[dbg] {:>6.2}s {what}", t.as_secs_f64());
    }
}

/// A row's quality naming one file inside a ZIP on the server
/// ("@zip=docs/a.pdf"): "Download only some files…" makes such rows.
pub const ZIP_ENTRY: &str = "@zip=";

/// The file inside a ZIP a row asks for, if it does.
pub fn zip_entry_of(quality: &str) -> Option<&str> {
    quality.strip_prefix(ZIP_ENTRY).filter(|n| !n.is_empty())
}

/// One file out of a ZIP still on the server: its table of contents is read
/// again (a few KB at the end of the archive), then only that file's bytes
/// are fetched and unpacked on the way. Progress counts the compressed
/// bytes; when done, the row shows the unpacked size.
async fn download_zip_entry(url: &str, inner: &str, dest: &std::path::Path, opts: &EngineOpts, shared: &Arc<SharedState>, log: &str) -> Result<()> {
    let client = opts.build_client()?;
    let (o, c) = (opts.clone(), client.clone());
    let request: downloadcraft_engine::RequestFn = Arc::new(move |u: &str| o.get(&c, u));
    shared.set_phase("Reading the ZIP's table of contents");
    let entries = downloadcraft_engine::zip::list_remote(&request, url).await.map_err(|e| anyhow!("could not read the ZIP: {e}"))?;
    let entry = entries
        .into_iter()
        .find(|e| e.name == inner)
        .ok_or_else(|| anyhow!("{inner} is no longer inside this ZIP"))?;
    if !entry.can_extract() {
        return Err(anyhow!("{inner} is packed in a way this cannot unpack (method {})", entry.method));
    }
    shared.set_phase("");
    shared.total.store(entry.compressed_size, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    shared.downloaded.store(0, Ordering::SeqCst);
    let sh = shared.clone();
    let written = downloadcraft_engine::zip::extract_remote_with(&request, url, &entry, dest, move |n| {
        sh.downloaded.store(n, Ordering::SeqCst);
        !sh.cancelled.load(Ordering::SeqCst)
    })
    .await
    .map_err(|e| anyhow!("{e}"))?;
    shared.total.store(written, Ordering::SeqCst);
    shared.downloaded.store(written, Ordering::SeqCst);
    job_log(log, format!("done: {inner} ({} unpacked) from the ZIP", crate::model::format_bytes(written)));
    Ok(())
}

pub async fn download(url: String, dest: PathBuf, connections: usize, opts: EngineOpts, shared: Arc<SharedState>) -> Result<()> {
    // FTP makes its file at full size at once, so its room is taken already
    // (a disk too small refuses that by itself).
    if url.get(..3).is_some_and(|s| s.eq_ignore_ascii_case("ftp")) || url.get(..4).is_some_and(|s| s.eq_ignore_ascii_case("sftp")) {
        return download_job(url, dest, connections, opts, shared).await;
    }
    let (d, s, log) = (dest.clone(), shared.clone(), opts.log_key.clone());
    let (u, d2, o, s2) = (url.clone(), dest.clone(), opts.clone(), shared.clone());
    space::with_room(d, s, log, download_job(url, dest, connections, opts, shared)).await?;
    subtitles::save_beside(&u, &d2, &o, &s2).await;
    Ok(())
}

async fn download_job(
    mut url: String, dest: PathBuf, connections: usize, mut opts: EngineOpts, shared: Arc<SharedState>,
) -> Result<()> {
    dbg_step("download() called");
    if opts.own_limit.is_none() {
        opts.own_limit = Some(shared.limit_bps.clone());
    }
    if opts.expected_duration_secs > 0 {
        opts.expected_duration_secs = link_duration(&url).unwrap_or(opts.expected_duration_secs);
    }
    shared.expected_duration.store(opts.expected_duration_secs, Ordering::SeqCst);
    shared.expects_audio.store(opts.require_audio, Ordering::SeqCst);
    let log = opts.log_key.clone();
    log_header(&log, &url, &dest, connections, &opts, &shared);
    let started = std::time::Instant::now();
    // "Torrents through debrid": the service fetches it; its files come
    // down as plain downloads (one file here, several as rows of their own).
    if crate::torrent::is_torrent(&url) && crate::debrid::torrents_on() {
        job_log(&log, format!("start: {url} (through debrid)"));
        let client = opts.build_client()?;
        let got = crate::debrid::torrent(&client, &url, &shared, &log).await?;
        shared.set_phase("");
        match got.files.len() {
            0 => return Err(anyhow!("the debrid service gave no files for this torrent")),
            1 => {
                let (direct, name, _) = got.files.into_iter().next().unwrap_or_default();
                let name = name.rsplit('/').next().unwrap_or(&name).to_string();
                mutex_guard(&shared.resolved_name).replace(sanitize_filename(&name));
                job_log(&log, format!("debrid: one file, {name}"));
                url = direct;
            }
            n => {
                let folder = dest.parent().map(|p| p.join(sanitize_filename(&got.name))).unwrap_or_else(|| PathBuf::from(sanitize_filename(&got.name)));
                job_log(&log, format!("debrid: {n} files, queued into {}", folder.display()));
                for (direct, name, size) in got.files {
                    // "Folder/sub/file.ext" keeps its folders.
                    let mut dir = folder.clone();
                    let parts: Vec<&str> = name.split('/').filter(|p| !p.is_empty()).collect();
                    let file = parts.last().map(|s| s.to_string()).unwrap_or_else(|| "file".into());
                    for p in parts.iter().take(parts.len().saturating_sub(1)).skip(usize::from(parts.len() > 1 && parts[0] == got.name)) {
                        dir.push(sanitize_filename(p));
                    }
                    let mut item = crate::model::DownloadItem::new(0, direct, sanitize_filename(&file), dir.to_string_lossy().to_string(), connections);
                    if size > 0 {
                        item.total_bytes = Some(size);
                    }
                    item.description = format!("Torrent through debrid: {}", got.name);
                    if let crate::model::AppendResult::Added(id) = crate::model::append_to_queue(&mut item) {
                        let _ = crate::native_host::app_control(Some(id), "resume");
                    }
                }
                // This row's work is done by the new rows: it leaves the list.
                if let Ok(id) = log.parse::<u64>() {
                    let _ = crate::native_host::app_control(Some(id), "remove");
                }
                return Err(anyhow!("cancelled"));
            }
        }
    }
    // Magnet links and .torrent files go to BitTorrent (src/torrent.rs).
    if crate::torrent::is_torrent(&url) {
        job_log(&log, format!("start: {url} (BitTorrent)"));
        return crate::torrent::download(&url, &dest, shared, &log).await;
    }
    // Albums, galleries, artists' pages: every picture, through gallery-dl.
    if crate::gallery::is_gallery(&url) {
        job_log(&log, format!("start: {url} (gallery)"));
        let client = opts.build_client()?;
        return crate::gallery::download(&url, &dest, client, shared, &log).await;
    }
    // One file out of a ZIP on the server ("Download only some files…").
    if let Some(inner) = zip_entry_of(&opts.quality_pref).map(str::to_string) {
        job_log(&log, format!("start: {} (only {inner} from the ZIP)", short_link(&url)));
        let r = download_zip_entry(&url, &inner, &dest, &opts, &shared, &log).await;
        if r.is_err() && shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        return r;
    }
    // MKV / most compatible / chapters / subtitles only / sound language:
    // taken off the quality here; yt-dlp does them (the app's own readers
    // know none of them).
    let (q, extras) = split_extras(&opts.quality_pref);
    let extras_on = !extras.is_empty();
    if extras_on {
        opts.quality_pref = q;
        opts.extras = extras;
        job_log(&log, format!("asked for: {}", opts.extras.label()));
    }
    // Only a part of the video (from-to): yt-dlp fetches just that section
    // (FFmpeg reads it from the server) and cuts it exactly. Works for
    // YouTube and other pages as well as direct video and stream links.
    let (quality, part) = split_part(&opts.quality_pref);
    if let Some((from, to)) = part {
        opts.quality_pref = quality;
        opts.part = Some((from, to));
        // The finished file is checked against the part's length, not the
        // whole video's (that read as "incomplete").
        let len = (to - from).max(1.0).round() as u64;
        opts.expected_duration_secs = len;
        shared.expected_duration.store(len, Ordering::SeqCst);
        job_log(&log, format!("start: {url} (only {} to {}, through yt-dlp)", fmt_clock(from), fmt_clock(to)));
        #[cfg(target_os = "android")]
        if opts.part.is_some() {
            return phone_part::download(url, dest, connections, opts, shared, (from, to)).await;
        }
        let client = opts.build_client()?;
        if ffmpeg_path().is_none() {
            shared.set_phase("Fetching ffmpeg");
            ensure_ffmpeg(&client).await.map_err(|e| anyhow!("downloading a part needs FFmpeg, and {e:#}"))?;
        }
        let exe = ensure_ytdlp(&client).await?;
        return download_with_ytdlp(&exe, &url, &dest, connections, &opts, &shared).await;
    }
    // Another sound language of a YouTube video: the app's own reader first.
    let own_sound = opts.extras.at_most_lang() && is_youtube_page(&url) && youtube_id(&url).is_some() && youtube_own_reader_allowed(&opts);
    if extras_on && !own_sound && !crate::torrent::is_torrent(&url) {
        job_log(&log, format!("start: {url} (through yt-dlp: {})", opts.extras.label()));
        let client = opts.build_client()?;
        if ffmpeg_path().is_none() && (opts.extras.mkv || opts.extras.compat || opts.extras.av1 || opts.extras.chapters || opts.extras.subs_only) {
            shared.set_phase("Fetching ffmpeg");
            let _ = ensure_ffmpeg(&client).await;
        }
        let exe = ensure_ytdlp(&client).await?;
        return download_with_ytdlp(&exe, &url, &dest, connections, &opts, &shared).await;
    }
    // A file host's link through the user's debrid account (src/debrid.rs).
    let url = if crate::debrid::applies(&url) {
        let client = opts.build_client()?;
        let (direct, name) = crate::debrid::unlock(&client, &url).await?;
        job_log(&log, format!("debrid: {url} -> direct link"));
        if let Some(n) = name.filter(|n| !n.trim().is_empty()) {
            mutex_guard(&shared.resolved_name).replace(sanitize_filename(&n));
        }
        direct
    } else {
        url
    };
    job_log(&log, format!("start: {} ({connections} connections)", short_link(&url)));
    // The server's country and distance, for the progress window: its own
    // client is built in the background (building one took ~20 ms that
    // every download waited for before its first request).
    {
        let (o2, u2, server) = (opts.clone(), url.clone(), shared.server.clone());
        tokio::spawn(async move {
            if let Ok(client) = o2.build_client() {
                let proxied = matches!(proxy_choice(&o2.proxy_url), ProxyChoice::Pac(_) | ProxyChoice::Manual(_));
                crate::geo::measure_owned(u2, proxied, client, server).await;
            }
        });
    }
    if let Err(e) = download_inner(url.clone(), dest.clone(), connections, opts.clone(), shared.clone()).await {
        // Cancel or pause pressed: not a failure, and nothing to retry (the
        // log read "failed … gave up", which looked like an error in reports).
        if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" {
            job_log(&log, format!("stopped by you after {}, at {}", log_duration(started.elapsed()), log_progress(&shared)));
            return Err(e);
        }
        job_log(&log, format!("failed: {e:#}"));
        if let Err(e) = fallback_chain(e, &url, &dest, connections, &opts, &shared).await {
            let why = explain_failure(&format!("{e:#}"));
            job_log(&log, format!("gave up after {}, at {}: {e:#}", log_duration(started.elapsed()), log_progress(&shared)));
            if let Some(w) = &why {
                job_log(&log, format!("what to try: {w}"));
            }
            return Err(match why {
                Some(why) => e.context(why),
                None => e,
            });
        }
    }
    if let Some(n) = mutex_guard(&shared.note).clone() {
        job_log(&log, format!("note: {n}"));
    }
    {
        let got = shared.downloaded.load(Ordering::SeqCst);
        let took = started.elapsed();
        let name = mutex_guard(&shared.resolved_name).clone();
        let saved = match name {
            Some(n) => dest.with_file_name(n),
            None => dest.clone(),
        };
        job_log(
            &log,
            format!(
                "done: {} in {} (average {}/s), saved as {}",
                crate::model::format_bytes(got),
                log_duration(took),
                crate::model::format_bytes((got as f64 / took.as_secs_f64().max(0.001)) as u64),
                saved.display()
            ),
        );
    }
    verify_completed_media(&dest, &shared).await?;
    cleanup_completed_job(&dest, &shared);
    Ok(())
}

/// The phone's advice when a YouTube video asks for a sign-in.
pub(crate) const SIGN_IN_FIRST: &str = "YouTube wants you to sign in: sign in to YouTube in this app's Browser, then tap Retry";

/// Whether YouTube refused because nobody is signed in: an age check, a
/// private or members' video, or its "not a bot" question.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) fn wants_sign_in(err: &str) -> bool {
    let e = err.to_ascii_lowercase();
    ["sign in", "log in", "login", "private video", "is private", "members-only", "members only", "available to this channel's members", "age-restricted", "age restricted", "inappropriate for some users", "not a bot"]
        .iter()
        .any(|w| e.contains(w))
}

#[cfg(test)]
#[test]
fn a_sign_in_is_offered_only_when_it_helps() {
    for yes in [
        "YouTube says: Sign in to confirm your age",
        "ERROR: [youtube] abc: Private video. Sign in if you've been granted access to this video",
        "ERROR: [youtube] abc: Join this channel to get access to members-only content",
        "YouTube says: Sign in to confirm you\u{2019}re not a bot",
    ] {
        assert!(wants_sign_in(yes), "{yes}");
    }
    for no in ["YouTube says: This video is no longer available", "HTTP 403 Forbidden", "ERROR: [youtube] abc: Video unavailable. The uploader has not made this video available in your country"] {
        assert!(!wants_sign_in(no), "{no}");
    }
}

/// Whether `url` answers from behind Cloudflare's bot shield (or another CDN
/// that marks its challenge): what makes a TLS-fingerprint retry worth it.
async fn bot_shielded(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> bool {
    let Ok(resp) = opts.get(client, url).header(reqwest::header::RANGE, "bytes=0-0").send().await else {
        return false;
    };
    // 412 is what Akamai, DataDome and others answer a handshake they do
    // not trust, whatever they call themselves.
    resp.status().as_u16() == 412 || shield_headers(resp.headers())
}

/// A bot shield's marks: Cloudflare, DDoS-Guard, Akamai, DataDome,
/// Imperva (Incapsula), Sucuri, AWS WAF.
fn shield_headers(h: &reqwest::header::HeaderMap) -> bool {
    let server = h.get(reqwest::header::SERVER).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
    ["cf-ray", "cf-mitigated", "x-datadome", "x-iinfo", "x-sucuri-id", "x-amzn-waf-action", "akamai-grn"].iter().any(|k| h.contains_key(*k))
        || ["cloudflare", "ddos-guard", "akamaighost", "datadome", "sucuri"].iter().any(|s| server.contains(s))
        || h.get("x-cdn").and_then(|v| v.to_str().ok()).is_some_and(|v| v.to_ascii_lowercase().contains("incapsula"))
}

/// The site did not answer (in time): the network, not the page.
fn no_answer(e: &anyhow::Error) -> bool {
    let net = |r: &reqwest::Error| r.is_timeout() || r.is_connect();
    e.chain().any(|c| c.downcast_ref::<reqwest::Error>().is_some_and(net)) || {
        let low = format!("{e:#}").to_ascii_lowercase();
        ["took too long", "timed out", "error sending request"].iter().any(|w| low.contains(w))
    }
}

/// Read a page with `read` (given the try's number, from 0), again after each
/// of `waits` seconds while the site gives no answer: several large downloads
/// can fill the line so that a page does not come through in a minute.
async fn when_network_is_busy<T, F, Fut>(log: &str, shared: &SharedState, waits: &[u64], mut read: F) -> Result<T>
where
    F: FnMut(usize) -> Fut,
    Fut: std::future::Future<Output = Result<T>>,
{
    let mut n = 0;
    loop {
        let err = match read(n).await {
            Ok(v) => return Ok(v),
            Err(e) => e,
        };
        let Some(&secs) = waits.get(n).filter(|_| no_answer(&err)) else { return Err(err) };
        n += 1;
        job_log(log, format!("no answer from the site ({err:#}), the network may be busy: try {} of {}", n + 1, waits.len() + 1));
        shared.set_phase("Network busy, trying again");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(secs);
        while std::time::Instant::now() < until {
            if shared.cancelled.load(Ordering::SeqCst) {
                return Err(anyhow!("cancelled"));
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
    }
}

/// Safety net after the main path failed, in order:
/// 1. YouTube: yt-dlp, when it has not run yet (the native engine went
///    first) - and once more with the page's visitor id after a bot check;
/// 2. a refused file the extension sent: fetched inside the browser page
///    itself (its own session and origin).
/// The extension's own "download in the browser" is the last step; it hears
/// about the failure through the native host and takes over from there.
async fn fallback_chain(
    err: anyhow::Error,
    url: &str,
    dest: &PathBuf,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
) -> Result<()> {
    if shared.cancelled.load(Ordering::SeqCst) || err.to_string() == "cancelled" {
        return Err(err);
    }
    // Every other way goes through the same proxy.
    if proxy_sign_in(&format!("{err:#}").to_ascii_lowercase()) {
        return Err(err);
    }
    // A signed link whose time is over is refused whoever asks: the other
    // ways only threw away what had arrived.
    if let Some(secs) = downloadcraft_engine::link_expired(url).filter(|_| is_final_http_error(&err)) {
        let life = log_duration(std::time::Duration::from_secs(secs));
        job_log(&opts.log_key, format!("the site's link worked for {life} only, and that time is over"));
        return Err(if format!("{err:#}").contains("link expired") {
            err
        } else {
            final_err(format!("link expired: the site's link works for {life} only. Click Download on its page again for a fresh one"))
        });
    }
    let dbg = std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok();
    let actual = mutex_guard(&shared.resolved_name).clone().map(|n| dest.with_file_name(n)).unwrap_or_else(|| dest.clone());
    let yt_page = if is_youtube_page(url) {
        Some(url.to_string())
    } else if is_googlevideo_url(url) && is_youtube_page(&opts.referer) {
        Some(opts.referer.clone())
    } else {
        None
    };
    let mut err = err;
    if let Some(page) = yt_page {
        let client = opts.build_client()?;
        if !shared.ytdlp_tried.load(Ordering::SeqCst) {
            if let Ok(exe) = ensure_ytdlp(&client).await {
                if dbg {
                    eprintln!("[dbg] native YouTube engine failed ({err:#}); continuing with yt-dlp");
                }
                shared.set_note(format!("the app's own YouTube engine failed ({err:#}) - yt-dlp took over"));
                job_log(&opts.log_key, "falling back to yt-dlp");
                reset_counters(shared);
                match download_with_ytdlp(&exe, &page, &actual, connections, opts, shared).await {
                    Ok(()) => return Ok(()),
                    Err(e) => err = e,
                }
            }
        }
        // A bot check ("Sign in to confirm you're not a bot") can clear with
        // the page's own visitor id when there are no cookies to send.
        let visitor = opts.browser.as_ref().map(|b| b.visitor_data.clone()).unwrap_or_default();
        let bot = format!("{err:#}").to_ascii_lowercase();
        if !visitor.is_empty() && opts.cookie.trim().is_empty() && (bot.contains("not a bot") || bot.contains("sign in to confirm")) {
            if let Ok(exe) = ensure_ytdlp(&client).await {
                let mut o2 = opts.clone();
                o2.ytdlp_visitor_data = visitor;
                reset_counters(shared);
                match download_with_ytdlp(&exe, &page, &actual, connections, &o2, shared).await {
                    Ok(()) => return Ok(()),
                    Err(e) => err = e,
                }
            }
        }
        // The phone: a video for signed-in people only, and the app's own
        // browser is signed in. Its cookies go to yt-dlp here on the phone,
        // and from there to YouTube alone.
        #[cfg(target_os = "android")]
        if opts.cookie.trim().is_empty() && wants_sign_in(&format!("{err:#}")) {
            match crate::android::youtube_cookies() {
                Some(cookie) => {
                    if let Ok(exe) = ensure_ytdlp(&client).await {
                        job_log(&opts.log_key, "YouTube wants a sign-in: trying as you, with the app browser's sign-in");
                        let mut o2 = opts.clone();
                        o2.cookie = cookie;
                        reset_counters(shared);
                        match download_with_ytdlp(&exe, &page, &actual, connections, &o2, shared).await {
                            Ok(()) => return Ok(()),
                            Err(e) => err = e,
                        }
                    }
                }
                None => err = err.context(SIGN_IN_FIRST),
            }
        }
    }
    // A player's stream host that wants to know which site the player is on:
    // a browser's request to another site always names it (Origin), ours did
    // not ("Forbidden, Origin: (none)", IMDb's embedded players). Once more
    // with it, for the playlist and every piece.
    let refused = {
        let e = format!("{err:#}");
        ["(400 ", "(401 ", "(403 "].iter().any(|c| e.contains(c))
    };
    if refused && opts.page_origin.is_empty() && !shared.ytdlp_tried.load(Ordering::SeqCst) && opts.browser.as_ref().is_none_or(|b| !b.is_post()) {
        if let Some(origin) = cross_origin(&opts.referer, url) {
            job_log(&opts.log_key, format!("refused without the player's site: trying again as {origin} asks for it"));
            let mut o2 = opts.clone();
            o2.page_origin = origin;
            reset_counters(shared);
            match Box::pin(download_inner(url.to_string(), dest.clone(), connections, o2, shared.clone())).await {
                Ok(()) => return Ok(()),
                Err(e) if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" => return Err(e),
                Err(e) => job_log(&opts.log_key, format!("with the player's site too: {e:#}")),
            }
        }
    }
    // A browser's user agent with a handshake that is not a browser's is
    // what some sites refuse (403): SourceForge's /download links,
    // Wikimedia's upload servers. Both serve a program that names itself
    // (Wikimedia asks for exactly that), so try once as Download Craft —
    // only with a browser-like agent (the defaults are) and no headers
    // captured from a browser, where the browser's own identity matters.
    // Cookies alone do not hold it back: the phone's browser always sends
    // them, and SourceForge refused every download from it (#76).
    // Some servers (Hetzner's speed test files) drop the connection outright
    // instead of answering 403: the same retry when nothing arrived at all.
    let dropped = {
        let e = format!("{err:#}").to_ascii_lowercase();
        (e.contains("close_notify") || e.contains("unexpected eof") || e.contains("connection closed before message completed"))
            && shared.downloaded.load(Ordering::SeqCst) == 0
    };
    if !shared.ytdlp_tried.load(Ordering::SeqCst)
        && (format!("{err:#}").contains("403") || dropped)
        && url.starts_with("http")
        && effective_user_agent(&opts.user_agent).starts_with("Mozilla/")
        && opts.captured_headers.headers.is_empty()
    {
        job_log(&opts.log_key, if dropped { "the server dropped a browser's user agent: trying once as Download Craft" } else { "refused with a browser's user agent: trying once as Download Craft" });
        let mut o2 = opts.clone();
        o2.user_agent = APP_USER_AGENT.to_string();
        reset_counters(shared);
        match Box::pin(download_inner(url.to_string(), dest.clone(), connections, o2, shared.clone())).await {
            Ok(()) => return Ok(()),
            Err(e) if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" => return Err(e),
            Err(e) => job_log(&opts.log_key, format!("as Download Craft too: {e:#}")),
        }
    }
    // Cloudflare (and similar bot shields) refusing the app but not the
    // browser: the request is the same, the TLS handshake is not, and that
    // fingerprint is what it checks. yt-dlp's bundled curl_cffi presents
    // Chrome's handshake, with the captured cookies, Referer and headers.
    // Works for HLS playlists and plain files alike.
    let low = format!("{err:#}").to_ascii_lowercase();
    if !shared.ytdlp_tried.load(Ordering::SeqCst)
        && (low.contains("403") || low.contains("412") || low.contains("429") || low.contains("503") || low.contains("challenge"))
        && url.starts_with("http")
        // The phone's yt-dlp has no browser handshake (curl_cffi is not
        // made for Android).
        && !cfg!(target_os = "android")
    {
        let client = opts.build_client()?;
        if bot_shielded(&client, opts, url).await {
            if let Ok(exe) = ensure_ytdlp(&client).await {
                job_log(&opts.log_key, "refused by a bot shield: retrying with a browser's TLS fingerprint");
                shared.set_note("the site's bot shield refused the app - retried as a browser (TLS fingerprint)");
                let mut o2 = opts.clone();
                o2.impersonate = true;
                reset_counters(shared);
                // A plain file (not a stream's playlist): several browser
                // connections at once (src/engine/shielded.rs).
                let low_path = url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase();
                if connections > 1 && !low_path.ends_with(".m3u8") && !low_path.ends_with(".mpd") {
                    match download_shielded(&exe, url, &actual, connections, &o2, shared).await {
                        Ok(true) => return Ok(()),
                        Ok(false) => reset_counters(shared),
                        Err(e) if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" => return Err(e),
                        Err(e) => {
                            job_log(&opts.log_key, format!("shielded on several connections: {e:#}; trying on one"));
                            reset_counters(shared);
                        }
                    }
                }
                match download_with_ytdlp(&exe, url, &actual, connections, &o2, shared).await {
                    Ok(()) => return Ok(()),
                    Err(e) if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" => return Err(e),
                    Err(e) => err = e,
                }
                // A challenge the handshake alone does not pass: the
                // browser already passed it, so its clearance cookie and
                // its user agent (the cookie holds only with that agent).
                if let Some((cookie, ua)) = crate::grabber::browser_cookies(url).await.filter(|(c, _)| c.as_str() != opts.cookie.trim()) {
                    job_log(&opts.log_key, "still refused: retrying with the browser's cookies for this site and its user agent");
                    shared.set_note("retried as the browser: its handshake, cookies and user agent");
                    let mut o3 = o2.clone();
                    o3.cookie = cookie;
                    if !ua.is_empty() {
                        o3.user_agent = ua.clone();
                        o3.ytdlp_user_agent = ua;
                    }
                    reset_counters(shared);
                    match download_with_ytdlp(&exe, url, &actual, connections, &o3, shared).await {
                        Ok(()) => return Ok(()),
                        Err(e) => err = e,
                    }
                }
            }
        }
    }
    // A company server that wants a Windows login (NTLM / Kerberos): the
    // pooled client cannot answer it, Windows' own HTTP stack can.
    let low = format!("{err:#}").to_ascii_lowercase();
    if low.contains("401") && url.starts_with("http") && crate::winauth::server_wants_windows_login(opts, url).await {
        job_log(&opts.log_key, "server wants an NTLM/Negotiate login: using Windows' HTTP stack");
        shared.set_note("Windows login (NTLM/Negotiate) - one connection");
        reset_counters(shared);
        match crate::winauth::download(url, &actual, opts, shared).await {
            Ok(()) => return Ok(()),
            Err(e) => err = e,
        }
    }
    // No connection at all: a name lookup that failed for a moment, or a
    // host reachable only over IPv6 (connections are bound to IPv4). One
    // more try after a pause, allowing IPv6.
    let low = format!("{err:#}").to_ascii_lowercase();
    if !opts.any_ip && shared.downloaded.load(Ordering::SeqCst) == 0 && unreachable_host(&low) {
        job_log(&opts.log_key, "could not reach the server: trying again (IPv6 allowed)");
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        let mut o2 = opts.clone();
        o2.any_ip = true;
        reset_counters(shared);
        match download_inner(url.to_string(), dest.clone(), connections, o2, shared.clone()).await {
            Ok(()) => return Ok(()),
            Err(e) => err = e,
        }
    }
    // A server that refuses HTTP/1.1 (505, or a protocol error before any
    // byte): try once more over HTTP/2.
    let low = format!("{err:#}").to_ascii_lowercase();
    if !opts.http2
        && shared.downloaded.load(Ordering::SeqCst) == 0
        && (low.contains("505") || low.contains("http2") || low.contains("protocol") || low.contains("connection closed before message completed"))
    {
        job_log(&opts.log_key, "retrying over HTTP/2");
        let mut o2 = opts.clone();
        o2.http2 = true;
        reset_counters(shared);
        match download_inner(url.to_string(), dest.clone(), connections, o2, shared.clone()).await {
            Ok(()) => return Ok(()),
            Err(e) => err = e,
        }
    }
    let from_ext = opts.browser.as_ref().is_some_and(|b| b.from_extension);
    let page = opts.referer.trim();
    let refused = is_final_http_error(&err) || format!("{err:#}").contains("web page instead of the file");
    if from_ext && refused && page.starts_with("http") && !is_youtube_page(page) {
        if dbg {
            eprintln!("[dbg] refused ({err:#}); asking the browser page to fetch it");
        }
        reset_counters(shared);
        job_log(&opts.log_key, "server refused the app: fetching inside the browser page");
        match page_fetch_file(url, page, &actual, shared).await {
            Ok(()) => {
                shared.set_note("the server refused the app, so the file was fetched inside the browser page");
                return Ok(());
            }
            Err(e) if dbg => eprintln!("[dbg] page fetch failed: {e:#}"),
            Err(_) => {}
        }
    }
    Err(err)
}

fn reset_counters(shared: &SharedState) {
    shared.downloaded.store(0, Ordering::SeqCst);
    shared.total.store(0, Ordering::SeqCst);
    shared.has_total.store(false, Ordering::SeqCst);
}

static PAGE_FETCH_SEQ: AtomicU64 = AtomicU64::new(0);

/// Ask the browser extension (through the native host) to fetch `url` inside
/// the page `page` - with that page's own cookies, origin and referrer - and
/// save what it gets to `dest`. Needs the browser open with that page.
async fn page_fetch_file(url: &str, page: &str, dest: &PathBuf, shared: &Arc<SharedState>) -> Result<()> {
    let dir = crate::native_host::page_fetch_dir().ok_or_else(|| anyhow!("no config dir"))?;
    tokio::fs::create_dir_all(&dir).await?;
    let id = format!(
        "{:x}-{:x}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_millis(),
        PAGE_FETCH_SEQ.fetch_add(1, Ordering::SeqCst)
    );
    let req = dir.join(format!("{id}.req.json"));
    let part = dir.join(format!("{id}.part"));
    let res = dir.join(format!("{id}.res"));
    let errf = dir.join(format!("{id}.err"));
    let notopen = dir.join(format!("{id}.notopen"));
    tokio::fs::write(&req, serde_json::json!({ "url": url, "page": page }).to_string()).await?;
    let cleanup = || {
        for f in [&req, &part, &res, &errf, &notopen] {
            let _ = std::fs::remove_file(f);
        }
    };
    // 20 s for the browser to start answering, then as long as data flows.
    let mut last_len = 0u64;
    let mut last_move = std::time::Instant::now();
    let mut started = false;
    loop {
        if shared.cancelled.load(Ordering::SeqCst) {
            cleanup();
            return Err(anyhow!("cancelled"));
        }
        if res.exists() {
            break;
        }
        if errf.exists() {
            let why = std::fs::read_to_string(&errf).unwrap_or_default();
            cleanup();
            return Err(anyhow!("the browser could not fetch it either: {why}"));
        }
        // A browser without the page said so; another may have it.
        if !started && notopen.exists() && last_move.elapsed() > std::time::Duration::from_secs(5) {
            cleanup();
            return Err(anyhow!("the page is not open in the browser any more"));
        }
        let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if len != last_len {
            last_len = len;
            last_move = std::time::Instant::now();
            started = true;
            shared.downloaded.store(len, Ordering::SeqCst);
        }
        let wait = if started { 60 } else { 20 };
        if last_move.elapsed() > std::time::Duration::from_secs(wait) {
            cleanup();
            return Err(anyhow!("the browser did not answer (is the page still open?)"));
        }
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let size = std::fs::metadata(&res).map(|m| m.len()).unwrap_or(0);
    if tokio::fs::rename(&res, dest).await.is_err() {
        tokio::fs::copy(&res, dest).await?;
    }
    cleanup();
    shared.total.store(size, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    shared.downloaded.store(size, Ordering::SeqCst);
    Ok(())
}

async fn download_inner(
    mut url: String,
    mut dest: PathBuf,
    connections: usize,
    mut opts: EngineOpts,
    shared: Arc<SharedState>,
) -> Result<()> {
    shared.set_phase("Getting info");
    // Settings -> Site logins: a saved login for this host.
    if opts.username.trim().is_empty() {
        if let Some((u, p)) = crate::model::login_for(&url) {
            opts.username = u;
            opts.password = p;
        }
    }
    // The browser's user agent and proxy for a capture it handed over: the
    // server and the network path stay the ones that worked in the browser.
    if let Some(b) = opts.browser.clone() {
        if let Some(ua) = b.headers.get("user-agent").filter(|u| !u.trim().is_empty()) {
            opts.user_agent = ua.clone();
        }
        if opts.proxy_url.trim().is_empty() && !b.proxy.is_empty()
            && crate::model::ui_pref_bool("proxy_from_browser", true)
        {
            opts.proxy_url = b.proxy.clone();
            job_log(&opts.log_key, "proxy: the browser's own".to_string());
            if proxy_refuses(&opts, &url).await {
                return Err(final_err(PROXY_SIGN_IN.to_string()));
            }
        }
        if b.is_post() {
            let _job = claim_dest_job(&dest).ok_or_else(|| anyhow!("this destination is already downloading elsewhere"))?;
            return post_download(&url, &dest, connections, &opts, &shared).await;
        }
    }
    // Mediafire, Pixeldrain, Mega: the link is a page; download the file
    // behind it (src/hosts.rs). Mega's arrives encrypted and is decrypted
    // once it is all here.
    if crate::hosts::is_file_page(&url) {
        let client = opts.build_client()?;
        let r = crate::hosts::resolve(&client, &url).await?;
        job_log(&opts.log_key, format!("file host: {} -> {}", url, crate::crash::redact(&r.url)));
        if let Some(k) = r.mega_key {
            let log = opts.log_key.clone();
            Box::pin(download(r.url, dest.clone(), connections, opts, shared)).await?;
            let d = dest.clone();
            tokio::task::spawn_blocking(move || crate::hosts::mega_decrypt_file(&d, &k))
                .await
                .map_err(|e| anyhow!("{e}"))?
                .map_err(|e| anyhow!("decrypting the Mega file: {e:#}"))?;
            job_log(&log, "Mega: decrypted");
            return Ok(());
        }
        url = r.url;
    }
    // Google Drive / Docs: the share link is a page; download what it serves.
    if crate::gdrive::is_drive_url(&url) {
        let client = opts.build_client()?;
        let mut name = None;
        let got = crate::gdrive::resolve(&client, &opts, &url, &mut name).await;
        // "view" is the link's last word, not the file's name: the real one
        // shows even when Drive then refuses the file.
        let no_name = dest.file_name().and_then(|n| n.to_str()).is_none_or(|n| matches!(n, "view" | "edit" | "open" | "uc" | "download") || crate::model::is_fallback_filename(n));
        if let Some(n) = name.filter(|_| no_name && opts.allow_rename) {
            let n = sanitize_filename(&n);
            dest.set_file_name(&n);
            mutex_guard(&shared.resolved_name).replace(n);
        }
        url = got?;
    }
    // A post on X, TikTok or Facebook: read by the app itself
    // (src/social.rs) and downloaded on its own engine; yt-dlp below when
    // the post cannot be read that way.
    if let Some(site) = crate::social::site_of(&url).filter(|_| crate::social::allowed(&opts.quality_pref) || (crate::social::facebook_only_here(&url) && crate::social::allowed(""))) {
        if own_social(&url, site, &mut dest, connections, &opts, &shared).await? {
            return Ok(());
        }
        // A 32-bit phone has no yt-dlp to take over: the post's page is no file.
        if cfg!(all(target_os = "android", not(target_pointer_width = "64"))) {
            return Err(anyhow!("the app could not get this {} video here (no yt-dlp on a phone): open it in Browser, play the video, then tap Download", site.name()));
        }
    }
    // Resolve Vimeo before probing the CDN: a successful fragment response
    // proves nothing about the full video's size or completeness.
    let resolve_page = match vimeo_download_target(&url, &opts.referer)? {
        Some(page) => Some(page),
        // A post on Instagram, TikTok, X or Reddit: yt-dlp knows each site's
        // player (the video and its separate audio, the real qualities).
        None if social_video_page(&url) => Some(url.clone()),
        None => fragment_page(&normalize_media_url(&url), &opts.referer)?,
    };
    if let Some(page) = resolve_page {
        let _job = claim_dest_job(&dest).ok_or_else(|| anyhow!("this destination is already downloading elsewhere"))?;
        if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
            dest = crate::model::conflict_free_dest(&dest);
            if let Some(name) = dest.file_name() {
                mutex_guard(&shared.resolved_name).replace(name.to_string_lossy().to_string());
            }
        }
        let client = opts.build_client()?;
        let exe = ensure_ytdlp(&client).await?;
        shared.total.store(0, Ordering::SeqCst);
        shared.has_total.store(false, Ordering::SeqCst);
        shared.downloaded.store(0, Ordering::SeqCst);
        // Fail on extraction errors; never fall back to saving a fragment.
        return download_with_ytdlp(&exe, &page, &dest, connections, &opts, &shared).await;
    }
    // Facebook slice URLs (bytestart/byteend) can only ever return that
    // preview slice: normalize to the full-file URL before any probe, and
    // drop the stale slice prefix (it starts at ~byte 967, not 0, so it
    // can never be resumed into a full file).
    let normalized = normalize_media_url(&url);
    if normalized != url {
        url = normalized;
        let _ = tokio::fs::remove_file(dest.with_extension("dcpart")).await;
        let _ = tokio::fs::remove_file(dest.with_extension("dcmeta")).await;
        for i in 0..16 {
            let _ = tokio::fs::remove_file(dest.with_extension(format!("dcpart{i}"))).await;
        }
        shared.downloaded.store(0, Ordering::SeqCst);
    }
    // Player wrapper pages ("/jwplayer/?source=<encoded media>"): the real
    // stream is in the query. Unwrap before routing so the playlist router
    // and the progressive path never see the HTML shell.
    if let Some(inner) = unwrap_player_url(&url) {
        url = inner;
        let _ = tokio::fs::remove_file(dest.with_extension("dcpart")).await;
        let _ = tokio::fs::remove_file(dest.with_extension("dcmeta")).await;
        for i in 0..16 {
            let _ = tokio::fs::remove_file(dest.with_extension(format!("dcpart{i}"))).await;
        }
        shared.downloaded.store(0, Ordering::SeqCst);
    }
    // Route playlists before the progressive path so we never save a
    // playlist file as if it were the video.
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("ftp://") || lower.starts_with("ftps://") || lower.starts_with("ftpes://") {
        // Plain-FTP backend (P3): own connection, same resume contract.
        let _job = claim_dest_job(&dest).ok_or_else(|| {
            anyhow!("this destination is already downloading elsewhere — wait for it or remove the duplicate queue entry")
        })?;
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
            let resumable_here = dest.with_extension("dcpart").exists();
            if !resumable_here {
                dest = crate::model::conflict_free_dest(&dest);
                if let Some(name) = dest
                    .file_name()
                    .map(|s| s.to_string_lossy().to_string())
                {
                    mutex_guard(&shared.resolved_name).replace(name);
                }
            }
        } else if opts.overwrite_existing && dest.exists() {
            let _ = tokio::fs::remove_file(&dest).await;
        }
        let limiter = std::sync::Arc::new(
            RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
        );
        return crate::ftp::download_ftp(&url, &dest, &opts, shared, limiter, connections).await;
    }
    // A stream made on the fly from one file (`movie.mp4/index.m3u8`, the
    // nginx "vod" style): the file itself downloads over every connection
    // and resumes, instead of hundreds of small pieces in a `.parts` folder.
    if let Some(file) = vod_file_url(&url) {
        if let Ok(client) = opts.build_client() {
            let (total, _, ctype, _) = probe(&client, &opts, &file).await;
            let media = ctype.as_deref().is_none_or(|c| {
                let c = c.to_ascii_lowercase();
                c.starts_with("video/") || c.starts_with("audio/") || c.contains("octet-stream")
            });
            if total.is_some_and(|t| t > 1_000_000) && media {
                job_log(&opts.log_key, "the stream is made from one file: downloading that file itself");
                url = file;
            }
        }
    }
    if is_playlist_url(&url) {
        if url.to_ascii_lowercase().split(['?', '#']).next().unwrap_or("").ends_with(".mpd")
            || url.contains(".mpd")
        {
            return download_dash(&url, dest, connections, opts, shared).await;
        }
        return download_hls(&url, &dest, connections, &opts, &shared).await;
    }
    // Same-destination jobs would interleave part files: serialize them.
    let _job = claim_dest_job(&dest).ok_or_else(|| {
        anyhow!("this destination is already downloading elsewhere — wait for it or remove the duplicate queue entry")
    })?;
    dbg_step("before client");
    let client = match opts.pinned_client(&url).await {
        Some(c) => c,
        None => opts.build_client()?,
    };
    dbg_step("client ready");
    if !opts.username.trim().is_empty() && mutex_guard(&opts.digest).is_none() {
        learn_digest(&client, &opts, &url).await;
    }

    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }

    // Direct media delivery hosts (NOT watch/reel pages): when the total is
    // already known (browser-measured size or a previous resume), verify
    // liveness + range support with ONE cheap Range probe instead of the
    // full HEAD + Range probe. On expiring signed links every extra request
    // burns freshness — but zero verification is worse: a dead/expired URL
    // would burn ~100 futile chunks that each return zero bytes
    // (`got 0 of …`). A 206 keeps the seeded total and uses chunked ranges;
    // anything else falls through to the plain probe path below.
    let direct_delivery = {
        let low = url.to_ascii_lowercase();
        low.contains("fbcdn")
            || low.contains("scontent")
            || low.contains("lookaside.")
            || low.contains("fbsbx.com")
            || low.contains("cdninstagram.com")
    };
    let seeded_total = if shared.has_total.load(Ordering::SeqCst) {
        Some(shared.total.load(Ordering::SeqCst))
    } else {
        None
    };
    // A captured social asset can be stale by the time the row runs (signed
    // links expire), but when the row still remembers the video's *page* that
    // page is the better source anyway - it carries the audio leg too. Only
    // verify the asset when there is no page to fall back to, so re-downloading
    // an old capture is not refused by its dead asset link.
    let social = social_page_url(&url, &opts.referer);
    let mut range_verified: Option<Option<u64>> = None; // Some(x) = probe ran
    if direct_delivery && seeded_total.is_some() && social.is_none() {
        match probe_range_once(&client, &opts, &url, seeded_total).await {
            Ok(verified) => range_verified = Some(verified),
            Err(e) => return Err(e), // expired/refused: fail fast, loudly
        }
    }
    let (mut total_opt, mut supports_range, ctype, disp) = match range_verified {
        Some(verified) => (verified.or(seeded_total), verified.is_some(), None, None),
        None => probe(&client, &opts, &url).await,
    };
    dbg_step("probe done");
    job_log(
        &opts.log_key,
        format!(
            "server: {}, {}{}",
            total_opt.map(crate::model::format_bytes).unwrap_or_else(|| "size not given".into()),
            if supports_range { "can resume (sends parts)" } else { "sends the file only whole (one connection, no resume)" },
            ctype.as_deref().map(|t| format!(", {}", t.split(';').next().unwrap_or(t).trim())).unwrap_or_default()
        ),
    );
    // Some CDNs use opaque manifest URLs. Route by the actual response
    // type as well as extension, instead of saving playlist text as video.
    if let Some(mime) = ctype.as_deref() {
        let mime = mime.to_ascii_lowercase();
        if mime.contains("mpegurl") || mime.contains("dash+xml") {
            drop(_job);
            return if mime.contains("dash+xml") {
                download_dash(&url, dest, connections, opts, shared).await
            } else {
                download_hls(&url, &dest, connections, &opts, &shared).await
            };
        }
    }
    // …and by content when the type is generic (text/plain, octet-stream,
    // xml) and the URL names no media file: the first bytes say #EXTM3U or
    // <MPD for manifests the browser extension caught by sniffing. Manifests
    // are small, so a multi-megabyte body is never sniffed (each extra
    // request spends freshness on expiring signed links).
    const MANIFEST_MAX: u64 = 2 * 1024 * 1024;
    if range_verified.is_none()
        && !has_direct_ext(&url)
        && opaque_manifest_type(ctype.as_deref())
        && total_opt.map_or(true, |t| t <= MANIFEST_MAX)
    {
        match sniff_manifest(&client, &opts, &url).await {
            Some(ManifestKind::Dash) => {
                drop(_job);
                return download_dash(&url, dest, connections, opts, shared).await;
            }
            Some(ManifestKind::Hls) => {
                drop(_job);
                return download_hls(&url, &dest, connections, &opts, &shared).await;
            }
            None => {}
        }
    }
    // Pre-seeded totals imply resume support until proven otherwise; the
    // first response corrects this (single_stream updates it live).
    shared
        .resumable
        .store(supports_range, Ordering::SeqCst);
    // Documented name priority (P1): server Content-Disposition >
    // resolved media title (page path below) > this probe's disposition >
    // URL fallback (queue/extension name). Here: honor the disposition…
    let probe_is_html = ctype
        .as_deref()
        .map(|c| c.contains("text/html"))
        .unwrap_or(false);
    if opts.allow_rename {
        if let Some(n) = disp {
            dest.set_file_name(&n);
            mutex_guard(&shared.resolved_name).replace(n);
        } else if !probe_is_html {
            // …or at least fix the extension from the MIME type when the
            // URL yielded no usable name (`download_123.bin` or bare
            // `song` + video/mp4 → `song.mp4`).
            if let Some(cur) = dest.file_name().map(|s| s.to_string_lossy().to_string()) {
                let fixed = if crate::model::is_fallback_filename(&cur) {
                    ctype
                        .as_deref()
                        .and_then(crate::model::ext_for_mime)
                        .map(|ext| cur.trim_end_matches(".bin").to_string() + ext)
                } else if !cur.contains('.') {
                    ctype
                        .as_deref()
                        .and_then(crate::model::ext_for_mime)
                        .map(|ext| cur.clone() + ext)
                } else {
                    None
                };
                if let Some(fixed) = fixed {
                    dest.set_file_name(&fixed);
                    mutex_guard(&shared.resolved_name).replace(fixed);
                }
            }
        }
    }
    let mut is_html = ctype
        .as_deref()
        .map(|c| c.contains("text/html"))
        .unwrap_or(false);
    // No type from the probe and no media file in the address: look at what
    // the server sends (a page reached this way was saved as the video).
    if !is_html && ctype.is_none() && !has_direct_ext(&url) && !is_playlist_url(&url) {
        is_html = sniff_html(&client, &opts, &url).await;
    }
    // On YouTube hosts always resolve first: the probe alone is
    // meaningless there (walls, page variants), the page/API decides.
    let is_yt = url.contains("youtube.com") || url.contains("youtu.be");
    // YouTube gates its 1080p+ streams behind the browser-only SABR protocol:
    // to any non-browser client they hand out roughly their first minute and
    // then 403 forever (verified live — changed headers, the row's own
    // captured cookies, freshly resolved URLs and a fetch from a signed-in
    // page all hit the same wall). yt-dlp speaks that protocol, so when one
    // is installed — or can be fetched once — it takes every quality above
    // the progressive file. Anything it cannot do falls through to the
    // built-in engine below, progressive fallback and all.
    // The app's own reader goes first (Auto and App first): every quality
    // on the app's own connections. When it cannot read the video, yt-dlp
    // takes over as before.
    let mut ytdlp_says: Option<String> = None;
    let mut own_hit: Option<ResolvedMedia> = None;
    let mut yt_no_answer = false;
    // A download yt-dlp started (the app's reader could not read the page
    // then) continues in yt-dlp: the app's engine cannot use its files and
    // would begin again at 0.
    let ytdlp_started = is_yt && has_ytdlp_partials(&dest);
    if ytdlp_started {
        job_log(&opts.log_key, "yt-dlp's unfinished files are here: yt-dlp continues them");
    }
    if is_yt && !ytdlp_started && youtube_own_reader_allowed(&opts) && youtube_id(&url).is_some() {
        let read = when_network_is_busy(&opts.log_key, &shared, &[5, 15], |n| {
            let limit = std::time::Duration::from_secs(if n == 0 { 60 } else { 120 });
            crate::youtube::resolve_within(&client, &opts, &url, &shared, limit)
        });
        match read.await {
            Ok(hit) => {
                job_log(&opts.log_key, "read by the app's own YouTube reader");
                own_hit = Some(hit);
            }
            Err(e) if e.to_string() == "cancelled" => return Err(e),
            Err(e) => {
                shared.youtube_own_failed.store(true, Ordering::SeqCst);
                job_log(&opts.log_key, &format!("the app's YouTube reader could not read the page ({e:#}): yt-dlp takes over"));
                // No answer in time is the network's doing: nothing to report.
                yt_no_answer = no_answer(&e);
                if !yt_no_answer {
                    crate::crash::reader_failed("YouTube", &format!("{e:#}"));
                }
                if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                    eprintln!("[dbg] youtube own reader failed: {e:#}");
                }
            }
        }
    }
    if is_yt && own_hit.is_none() && (youtube_ytdlp_first(&opts) || ytdlp_started) {
        match ensure_ytdlp(&client).await {
            Ok(exe) => {
                match download_with_ytdlp(&exe, &url, &dest, connections, &opts, &shared).await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                            eprintln!("[dbg] yt-dlp path skipped: {e:#}");
                        }
                        job_log(&opts.log_key, format!("yt-dlp could not download it either: {e:#}"));
                        ytdlp_says = site_refusal(&format!("{e:#}"));
                    }
                }
            }
            Err(e) => {
                if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                    eprintln!("[dbg] yt-dlp unavailable: {e:#}");
                }
                job_log(&opts.log_key, format!("yt-dlp is not there: {e:#}"));
            }
        }
    }
    // Facebook/Instagram rarely serve one progressive file: their players
    // stream adaptive representations (a video-only DASH quality plus a
    // separate audio-only one) and the browser captures whichever of those it
    // was fetching - so the transfer "completes" as a silent video. Verified
    // live: a captured reel rep of 722.80 MiB whose page also lists a 51.25
    // MiB m4a, and `bv*+ba` merges the two into an mp4 that has sound. The
    // row still remembers the page it came from, so hand *that* page to
    // yt-dlp. Anything it cannot do falls through to the captured asset.
    //
    // Unlike the YouTube branch above this is not gated on the quality menu:
    // there, a low request means the built-in engine can finish the job on its
    // own (the progressive file), while here the captured asset is one leg of
    // an adaptive pair - there is no quality at which it contains sound.
    if let Some(page) = social {
        match ensure_ytdlp(&client).await {
            Ok(exe) => {
                // The helper reports the merged size itself; the browser's
                // measurement describes one leg of the pair, not the result.
                shared.total.store(0, Ordering::SeqCst);
                shared.has_total.store(false, Ordering::SeqCst);
                match download_with_ytdlp(&exe, &page, &dest, connections, &opts, &shared).await {
                    Ok(()) => return Ok(()),
                    Err(e) => {
                        shared.set_note(format!(
                            "captured file kept as-is: merging the page failed ({e:#}) - it may have no sound"
                        ));
                        if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                            eprintln!("[dbg] social page path skipped: {e:#}");
                        }
                    }
                }
            }
            Err(e) => {
                shared.set_note(format!(
                    "captured file kept as-is: no yt-dlp for the audio merge ({e:#}) - it may have no sound"
                ));
                if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                    eprintln!("[dbg] social page path: yt-dlp unavailable: {e:#}");
                }
            }
        }
    }
    // A web page on any other site (a video's page): yt-dlp knows thousands
    // of sites' players, while the app's own reader below only takes what the
    // page shows plainly - on some sites a preview or an ad clip, which then
    // failed the media check. yt-dlp first; when it cannot read the page, the
    // app's own reader as before.
    let wants_page = dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("html") || e.eq_ignore_ascii_case("htm"));
    if is_html && !is_yt && !wants_page && !shared.ytdlp_tried.load(Ordering::SeqCst) {
        let helper = ensure_ytdlp(&client).await;
        if let Err(e) = &helper {
            job_log(&opts.log_key, format!("a web page, but no yt-dlp to read it: {e:#}"));
        }
        if let Ok(exe) = helper {
            shared.ytdlp_tried.store(true, Ordering::SeqCst);
            // The helper reports the real size; a page's length is not it.
            shared.total.store(0, Ordering::SeqCst);
            shared.has_total.store(false, Ordering::SeqCst);
            job_log(&opts.log_key, "a web page: asking yt-dlp for its video");
            match download_with_ytdlp(&exe, &url, &dest, connections, &opts, &shared).await {
                Ok(()) => {
                    // Named after the page's address, the file often has no
                    // extension: give it its container's, from its first bytes.
                    if dest.extension().is_none() {
                        if let Some(ext) = media_ext_of(&dest) {
                            let named = dest.with_extension(ext);
                            if !named.exists() && std::fs::rename(&dest, &named).is_ok() {
                                if let Some(n) = named.file_name() {
                                    mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().into_owned());
                                }
                            }
                        }
                    }
                    return Ok(());
                }
                Err(e) => {
                    job_log(&opts.log_key, format!("yt-dlp could not read the page ({e:#}); reading it here"));
                    ytdlp_says = site_refusal(&format!("{e:#}"));
                }
            }
        }
    }
    if is_html || is_yt {
        let page_url = url.clone();
        let from_own_reader = own_hit.is_some();
        let resolved = match own_hit.take() {
            Some(hit) => Some(hit),
            None => resolve_media(&client, &opts, &url, &shared).await,
        };
        match resolved {
            Some(hit) => {
                url = hit.url;
                // media servers expect the page as referer
                if opts.referer.trim().is_empty() {
                    opts.referer = page_url.clone();
                }
                if !hit.title.trim().is_empty() {
                    // A captured CDN name ("50k.mp4", "videoplayback") is not
                    // a title: the resolved one replaces it even when the
                    // caller asked to keep the destination as it is.
                    let weak = dest
                        .file_name()
                        .and_then(|n| n.to_str())
                        .map_or(true, weak_capture_name);
                    if opts.allow_rename || weak {
                        let name = title_filename(&hit.title, Some(&dest));
                        dest.set_file_name(&name);
                        mutex_guard(&shared.resolved_name).replace(name);
                    }
                }
                // A playlist reached through the resolver (player wrapper
                // ?source=...) must go through the segment assembler, not the
                // progressive path that would save the manifest text.
                if is_playlist_url(&url) {
                    drop(_job);
                    let low = url.to_ascii_lowercase();
                    if low.split(['?', '#']).next().unwrap_or("").ends_with(".mpd")
                        || low.contains(".mpd")
                    {
                        return download_dash(&url, dest, connections, opts, shared).await;
                    }
                    return download_hls(&url, &dest, connections, &opts, &shared).await;
                }
                // The sound alone, read by the app's own YouTube reader: the
                // M4A on the app's connections, then (unless M4A was asked
                // for) an MP3 made from it with FFmpeg.
                if from_own_reader && wants_audio_only(&opts.quality_pref) && hit.pair_url.is_none() {
                    drop(_job);
                    shared.set_phase(PHASE_APP_ENGINE);
                    // What the sound becomes: an MP3, a plain AAC file, or
                    // (M4A) nothing: the file as served.
                    let (ext, label) = if wants_aac(&opts.quality_pref) { ("aac", "AAC") } else { ("mp3", "MP3") };
                    let mp3 = !wants_m4a(&opts.quality_pref);
                    // A phone converts without FFmpeg (Android's codecs + LAME).
                    if mp3 && ffmpeg_path().is_none() && !cfg!(target_os = "android") {
                        shared.set_phase("Fetching ffmpeg");
                        ensure_ffmpeg(&client).await.map_err(|e| anyhow!("{label} needs FFmpeg, and {e:#}; pick M4A to save the sound as it is"))?;
                    }
                    // MP3: the sound and the MP3 being made live in the
                    // download's work folder ("<name>.dcwork-mp3"), so a
                    // Pause or Cancel while converting leaves nothing
                    // half-made beside your files, and Resume goes straight
                    // back to converting with the sound already here.
                    let conv = mp3_work_dir(&dest);
                    let sound = conv.join("sound.m4a");
                    if mp3 && sound.is_file() {
                        job_log(&opts.log_key, "the sound is already downloaded: converting it again");
                        let len = tokio::fs::metadata(&sound).await.map(|m| m.len()).unwrap_or(0);
                        shared.total.store(len, Ordering::SeqCst);
                        shared.has_total.store(true, Ordering::SeqCst);
                        shared.downloaded.store(len, Ordering::SeqCst);
                    } else {
                        download_adaptive(url.clone(), None, dest.clone(), connections, opts.clone(), shared.clone()).await?;
                        if mp3 {
                            hide_dir(&conv);
                            tokio::fs::rename(&dest, &sound).await.map_err(|e| anyhow!("could not keep the sound for the MP3: {e}"))?;
                        }
                    }
                    if mp3 {
                        shared.set_phase(format!("Converting to {label}"));
                        // The file takes the name asked for ("<title>.mp3"),
                        // never "<title> (1).mp3".
                        let own_name = dest.extension().map(|e| e.eq_ignore_ascii_case(ext)).unwrap_or(false);
                        let out = if own_name && !dest.exists() { dest.clone() } else { conflict_free_ext(&dest, ext) };
                        let work = conv.join(format!("converting.{ext}"));
                        job_log(&opts.log_key, format!("converting to {label}"));
                        if ext == "aac" {
                            ffmpeg_to_aac(&sound, &work, Some(&shared)).await?;
                        } else {
                            ffmpeg_to_mp3(&sound, &work, Some(&shared)).await?;
                        }
                        if let Err(e) = tokio::fs::rename(&work, &out).await {
                            let _ = tokio::fs::remove_file(&work).await;
                            return Err(anyhow!("could not name the {label}: {e}"));
                        }
                        let _ = tokio::fs::remove_dir_all(&conv).await;
                        job_log(&opts.log_key, format!("{label} ready"));
                        if let Some(n) = out.file_name() {
                            mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().into_owned());
                        }
                        let len = tokio::fs::metadata(&out).await.map(|m| m.len()).unwrap_or(0);
                        // The file is not the stream's size any more: the
                        // row must not compare them (as for a merge).
                        shared.merged.store(true, Ordering::SeqCst);
                        shared.total.store(len, Ordering::SeqCst);
                        shared.has_total.store(true, Ordering::SeqCst);
                        shared.downloaded.store(len, Ordering::SeqCst);
                    }
                    return Ok(());
                }
                // Adaptive video+audio pair (1080p+ menu choice): merge via
                // ffmpeg on completion instead of a small progressive file.
                // Drop our dest claim first: download_adaptive takes its own.
                if let Some(pair) = hit.pair_url.filter(|p| p.starts_with("http")) {
                    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
                        eprintln!("[dbg] pair video={}", url);
                        eprintln!("[dbg] pair audio={}", pair);
                    }
                    drop(_job);
                    if from_own_reader {
                        shared.set_phase(PHASE_APP_ENGINE);
                    }
                    // YouTube adaptive legs can die mid-file at ~20%:
                    // SABR-gated qualities serve only a ~2 MB preview outside
                    // the browser, and stream URLs expire/session-lock fast
                    // (403). Retry once with a fresh resolve — downgrading to
                    // 720p progressive for gated qualities — instead of
                    // failing at 19-20% and telling the user to click again.
                    opts.video_id = youtube_id(&page_url).filter(|_| is_yt).unwrap_or_default();
                    match download_adaptive(
                        url.clone(),
                        Some(pair.clone()),
                        dest.clone(),
                        connections,
                        opts.clone(),
                        shared.clone(),
                    )
                    .await
                    {
                        Ok(()) => return Ok(()),
                        // The own reader's links failing: yt-dlp (in the
                        // fallback chain) is the better next step than the
                        // old 360p path.
                        Err(e) if from_own_reader => return Err(e),
                        Err(e) => {
                            let msg = format!("{e:#}");
                            let sabr = msg.contains("serves only the first");
                            let refused = msg.contains("refused this link (403)")
                                || msg.contains("expired");
                            if !(sabr || refused) {
                                return Err(e);
                            }
                            let mut opts2 = opts.clone();
                            if sabr {
                                // Not a quality problem: YouTube caps *every*
                                // adaptive (gir=yes) leg to roughly its first
                                // minute for non-browser clients, so 720p fails
                                // exactly like 1080p. Clearing the preference
                                // asks the resolver for the muxed progressive
                                // file, which YouTube serves in full (no
                                // ffmpeg needed either).
                                opts2.quality_pref = String::new();
                            }
                            match resolve_media(&client, &opts2, &page_url, &shared).await {
                                Some(hit2) => {
                                    if sabr && opts2.allow_rename {
                                        note_youtube_downgrade(&hit2, &mut dest, &shared);
                                    }
                                    return download_adaptive(
                                        hit2.url,
                                        hit2.pair_url.filter(|p| p.starts_with("http")),
                                        dest,
                                        connections,
                                        opts2,
                                        shared,
                                    )
                                    .await
                                    .map_err(|e2| {
                                        let m2 = format!("{e2:#}");
                                        if sabr && (m2.contains("serves only the first") || m2.contains("refused this link (403)")) {
                                            anyhow!("{m2} (retried as the progressive file automatically — YouTube serves only the first ~1 minute of 1080p+ streams to non-browser clients, so 360p is all the built-in engine can finish; install yt-dlp (`winget install yt-dlp`) for the higher qualities)")
                                        } else {
                                            e2
                                        }
                                    });
                                }
                                None => return Err(e),
                            }
                        }
                    }
                }
                let (t2, r2, ctype2, d2) = probe(&client, &opts, &url).await;
                total_opt = t2;
                supports_range = r2;
                shared.resumable.store(r2, Ordering::SeqCst);
                // A "media" link that answers HTML is a dead end (error page),
                // not a file — fail loudly instead of saving garbage.
                if ctype2
                    .as_deref()
                    .map(|c| c.contains("text/html"))
                    .unwrap_or(false)
                {
                    return Err(anyhow!(
                        "resolved link is a web page, not a file — try the browser extension"
                    ));
                }
                if opts.allow_rename {
                    if let Some(n) = d2 {
                        dest.set_file_name(&n);
                        mutex_guard(&shared.resolved_name).replace(n);
                    }
                }
            }
            None => {
                if shared.rate_limited.load(Ordering::SeqCst) {
                    return Err(anyhow!(
                        "YouTube is rate-limiting this network right now (bot check) — open the video in your browser, click the floating ⬇ Download this video button, and pick a quality there; the app will confirm the download"
                    ));
                }
                // yt-dlp read the site's own answer (removed, private,
                // region-locked, sign-in): that is the reason, not a missing
                // link.
                if let Some(why) = ytdlp_says.take() {
                    return Err(anyhow!("{why}"));
                }
                if yt_no_answer {
                    return Err(anyhow!("YouTube did not answer in time: the internet connection is very busy or slow right now. Resume goes on from where it stopped"));
                }
                return Err(anyhow!(
                    "page has no downloadable video link — open it in your browser and click the floating ⬇ Download this video button, then pick a quality"
                ));
            }
        }
    }
    if let Some(t) = total_opt {
        shared.total.store(t, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
    }

    // Avoid silently overwriting a finished file: pick `name (1).ext`
    // when the destination already exists and no resume state refers to it.
    // Explicit CLI output paths (allow_rename=false) keep exact semantics.
    // The Add dialog's "overwrite" choice (and redownload flows, which clear
    // state first) replace the file instead.
    if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
        let resumable_here = dest.with_extension("dcpart").exists()
            || (0..16).any(|i| dest.with_extension(format!("dcpart{i}")).exists())
            || has_partial(&dest);
        if !resumable_here {
            dest = crate::model::conflict_free_dest(&dest);
            if let Some(name) = dest
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
            {
                mutex_guard(&shared.resolved_name).replace(name);
            }
        }
    } else if opts.overwrite_existing && dest.exists() {
        let _ = tokio::fs::remove_file(&dest).await;
    }

    let conns = connections.clamp(1, 32);
    // Facebook/Instagram CDNs throttle parallel Range requests (idle-socket
    // drops, short segments, 403/416 on later ranges). Start those hosts on
    // a single sequential stream instead of burning retries on N-way Ranges.
    // (P2: `effective_conns` shrinks further via halving on cut storms.)
    let fragile_cdn = is_fragile_cdn(&url);
    let mut effective_conns = if fragile_cdn { 1 } else { conns };

    // One shared bucket so N segments together honor the global cap.
    let limiter = std::sync::Arc::new(
        RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
    );
    // Transfer attempts (max 3 legs): fresh-link retry for refused
    // googlevideo URLs, then single-connection fallback for hosts that
    // throttle or botch parallel Range requests (FB/IG CDN class).
    let mut retried_fresh = false;
    let mut fell_back_single = fragile_cdn;
    let mut last_segmented;
    loop {
        // googlevideo's strict ~2 MiB window is a per-request limit inside
        // the segmented engine (`max_request`), not a smaller split.
        let seg_parts = effective_conns;
        // One connection still goes through the engine when it has a
        // partial download to continue (the last halving step).
        let use_segmented = supports_range
            && matches!(total_opt, Some(t) if t >= 1024 * 1024)
            && (seg_parts > 1 || has_partial(&dest))
            && !fell_back_single;
        last_segmented = use_segmented;
        let r = if use_segmented {
            segmented(
                &client,
                &opts,
                &url,
                &dest,
                total_opt.unwrap(),
                seg_parts,
                shared.clone(),
                limiter.clone(),
            )
            .await
        } else if (fragile_cdn || is_googlevideo_url(&url)) && supports_range && matches!(total_opt, Some(t) if t > 0) {
            // Small bounded ranges only (see chunked_stream): throttling
            // signed CDNs cut big streams, and strict googlevideo edges
            // 403 open-ended, HEAD, and >~2 MiB ranges outright (verified
            // live) while serving identical 1 MiB windows with 206.
            // (Unverified/ignored ranges go single-stream below.)
            chunked_stream(
                &client,
                &opts,
                &url,
                &dest,
                total_opt.unwrap(),
                shared.clone(),
                limiter.clone(),
            )
            .await
        } else {
            single_stream(&client, &opts, &url, &dest, shared.clone(), limiter.clone()).await
        };
        match r {
            Ok(()) => {
                // A plain-stream fallback finished: the engine's partial
                // data (kept in case that failed too) is no longer needed.
                if !last_segmented {
                    remove_partial(&dest);
                }
                break;
            }
            Err(e)
                if !retried_fresh
                    && is_final_http_error(&e)
                    && is_googlevideo_url(&url)
                    && is_youtube_page(&opts.referer) =>
            {
                retried_fresh = true;
                match resolve_media(&client, &opts, &opts.referer, &shared).await {
                    Some(hit) if hit.url != url && is_googlevideo_url(&hit.url) => {
                        // Drop partials of the refused stream: resuming them
                        // against a different URL would corrupt the file.
                        // (The resume sidecar is dropped too; the new URL
                        // rebinds it on first write.)
                        let _ = tokio::fs::remove_file(dest.with_extension("dcpart")).await;
                        let _ = tokio::fs::remove_file(dest.with_extension("dcmeta")).await;
                        remove_partial(&dest);
                        for i in 0..16 {
                            let _ = tokio::fs::remove_file(
                                dest.with_extension(format!("dcpart{i}")),
                            )
                            .await;
                        }
                        shared.downloaded.store(0, Ordering::SeqCst);
                        url = hit.url;
                        let (t3, r3, _, _) = probe(&client, &opts, &url).await;
                        total_opt = t3;
                        supports_range = r3;
                        shared.resumable.store(r3, Ordering::SeqCst);
                        if let Some(t) = total_opt {
                            shared.total.store(t, Ordering::SeqCst);
                            shared.has_total.store(true, Ordering::SeqCst);
                        } else {
                            shared.has_total.store(false, Ordering::SeqCst);
                        }
                        continue;
                    }
                    _ => {
                        return Err(anyhow!(
                            "{e:#} (a fresh link was tried and also refused — replay the video in your browser and pick a new quality row)"
                        ));
                    }
                }
            }
            // The link's time is over: no other way of asking helps, and what
            // arrived stays for a fresh link.
            Err(e) if last_segmented && is_final_http_error(&e) && downloadcraft_engine::link_expired(&url).is_some() => return Err(e),
            Err(e)
                if !fell_back_single
                    && last_segmented
                    && (is_final_http_error(&e)
                        || segmented_throttled(&e.to_string())) =>
            {
                // Parallel Ranges defeated (see seg_fallback): the resume
                // binding drops stale part sets on every re-split, and the
                // progress bar holds its max meanwhile.
                let chunked_ok = (fragile_cdn || is_googlevideo_url(&url))
                    && supports_range
                    && matches!(total_opt, Some(t) if t > 0);
                match seg_fallback(is_final_http_error(&e), effective_conns, chunked_ok) {
                    SegFallback::Halve(h) => {
                        effective_conns = h;
                        continue;
                    }
                    SegFallback::Chunked => {
                        fell_back_single = true;
                        for i in 0..16 {
                            let _ = tokio::fs::remove_file(
                                dest.with_extension(format!("dcpart{i}")),
                            )
                            .await;
                        }
                        continue;
                    }
                    SegFallback::Single => {
                        fell_back_single = true;
                        for i in 0..16 {
                            let _ = tokio::fs::remove_file(
                                dest.with_extension(format!("dcpart{i}")),
                            )
                            .await;
                        }
                        supports_range = false;
                        shared.resumable.store(false, Ordering::SeqCst);
                        continue;
                    }
                }
            }
            Err(e) => return Err(e),
        }
    }
    // Integrity gate: a mismatched file is deleted and reported as failure
    // rather than left on disk looking complete.
    if !opts.expected_sha256.trim().is_empty() {
        if let Err(e) = verify_checksum(&dest, &opts.expected_sha256).await {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Issue #69: an app on the phone asks for headers of any name; the
    /// ones the engine sets itself are left alone.
    #[test]
    fn headers_another_app_asked_for_are_sent() {
        let given = [("!Accept-Language", "bn"), ("!Range", "bytes=0-1"), ("Accept", "*/*"), ("X-Key", "1")];
        let map = given.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let h = CapturedHeaders::for_url("http://media.example/f.mp4", &map).headers;
        assert_eq!(h, vec![("accept-language".to_string(), "bn".to_string()), ("x-key".to_string(), "1".to_string())]);
        let url = "http://media.example/f.mp4";
        let opts = EngineOpts { captured_headers: CapturedHeaders::for_url(url, &map), ..Default::default() };
        let sent = opts.apply(reqwest::Client::new().get(url), Some(url)).build().unwrap();
        let langs: Vec<_> = sent.headers().get_all("accept-language").iter().collect();
        assert_eq!(langs, ["bn"], "in place of ours, not beside it");
    }

    /// Live: the length and size estimate of a real stream (set DC_STREAM_URL
    /// and DC_STREAM_REFERER), as the Add dialog shows them.
    #[test]
    #[ignore]
    fn live_stream_facts() {
        let url = std::env::var("DC_STREAM_URL").expect("DC_STREAM_URL");
        let opts = EngineOpts { referer: std::env::var("DC_STREAM_REFERER").unwrap_or_default(), ..Default::default() };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let facts = rt.block_on(async {
            let client = opts.build_client().unwrap();
            stream_facts(&client, &opts, &url).await
        });
        eprintln!("facts: {facts:?}");
        assert!(facts.is_some_and(|(secs, _)| secs > 60));
    }

    /// Live: download DC_URL the way a row does (8 connections) into the
    /// temp folder and print what arrived.
    #[test]
    #[ignore]
    fn live_download() {
        let url = std::env::var("DC_URL").expect("DC_URL");
        let dest = std::env::temp_dir().join("dc_live_download").join("file.bin");
        let _ = std::fs::remove_dir_all(dest.parent().unwrap());
        std::fs::create_dir_all(dest.parent().unwrap()).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let shared = std::sync::Arc::new(SharedState::new());
        let r = rt.block_on(download(url, dest.clone(), 8, EngineOpts::default(), shared));
        // The server may name the file (Content-Disposition): any file there.
        let len: u64 = std::fs::read_dir(dest.parent().unwrap()).unwrap().flatten().filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum();
        eprintln!("result: {r:?}, {len} bytes");
        assert!(r.is_ok() && len > 0);
    }

    /// A page that does not come through on a full line is asked for again;
    /// any other failure is not, and Cancel ends the wait.
    #[tokio::test]
    async fn a_page_without_an_answer_is_read_again() {
        let shared = SharedState::new();
        let slow = |fails: usize| move |n: usize| async move {
            if n < fails { Err(anyhow!("reading the page took too long")) } else { Ok(n) }
        };
        assert_eq!(when_network_is_busy("", &shared, &[0, 0], slow(2)).await.unwrap(), 2);
        assert!(no_answer(&when_network_is_busy("", &shared, &[0, 0], slow(9)).await.unwrap_err()));
        let mut asked = 0;
        let r: Result<()> = when_network_is_busy("", &shared, &[0, 0], |_| {
            asked += 1;
            async { Err(anyhow!("this video is private")) }
        })
        .await;
        assert!(r.is_err() && asked == 1);
        // A server that takes the request and says nothing.
        let srv = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = reqwest::Client::builder().no_proxy().timeout(std::time::Duration::from_millis(200)).build().unwrap();
        let e = client.get(format!("http://{}", srv.local_addr().unwrap())).send().await.unwrap_err();
        assert!(no_answer(&anyhow::Error::from(e)));
        shared.cancelled.store(true, Ordering::SeqCst);
        let e = when_network_is_busy("", &shared, &[30], slow(9)).await.unwrap_err();
        assert_eq!(e.to_string(), "cancelled");
    }

    /// A signed link that died half way (itch.io, 60 seconds): said so, what
    /// arrived is kept for a fresh link, and nothing else is tried.
    #[tokio::test]
    async fn a_dead_signed_link_keeps_what_arrived() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const LEN: usize = 6 * 1024 * 1024;
        let srv = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", srv.local_addr().unwrap());
        let (sent, refused) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
        let (s2, r2) = (sent.clone(), refused.clone());
        tokio::spawn(async move {
            while let Ok((mut c, _)) = srv.accept().await {
                let (sent, refused) = (s2.clone(), r2.clone());
                tokio::spawn(async move {
                    let mut head = Vec::new();
                    let mut buf = [0u8; 4096];
                    while !head.windows(4).any(|w| w == b"\r\n\r\n") {
                        match c.read(&mut buf).await {
                            Ok(n) if n > 0 => head.extend_from_slice(&buf[..n]),
                            _ => return,
                        }
                    }
                    let head = String::from_utf8_lossy(&head).to_ascii_lowercase();
                    if sent.load(Ordering::SeqCst) >= 3 * 1024 * 1024 {
                        refused.fetch_add(1, Ordering::SeqCst);
                        let _ = c.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                        return;
                    }
                    let (a, b) = head
                        .lines()
                        .find_map(|l| l.strip_prefix("range: bytes="))
                        .and_then(|r| r.trim().split_once('-'))
                        .map_or((0, LEN - 1), |(a, b)| (a.parse().unwrap_or(0), b.parse().unwrap_or(LEN - 1)));
                    let h = format!("HTTP/1.1 206 Partial Content\r\nAccept-Ranges: bytes\r\nETag: \"v1\"\r\nContent-Range: bytes {a}-{b}/{LEN}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b + 1 - a);
                    let _ = c.write_all(h.as_bytes()).await;
                    if !head.starts_with("head") {
                        // Cut half way, as a dropped connection.
                        let n = (b + 1 - a).min(3 * 1024 * 1024);
                        let _ = c.write_all(&vec![7u8; n]).await;
                        sent.fetch_add(n, Ordering::SeqCst);
                    }
                    let _ = c.flush().await;
                });
            }
        });
        let dir = std::env::temp_dir().join(format!("dce-it-{}-signed", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("game.zip");
        let shared = Arc::new(SharedState::new());
        let url = format!("{base}/game.zip?X-Amz-Date=20200101T000000Z&X-Amz-Expires=60");
        let err = download(url, dest.clone(), 8, EngineOpts::default(), shared.clone()).await.expect_err("the link is dead");
        assert!(format!("{err:#}").contains("link expired"), "{err:#}");
        assert!(has_partial(&dest), "what arrived is gone");
        assert!(shared.downloaded.load(Ordering::SeqCst) > 0);
        assert!(refused.load(Ordering::SeqCst) <= 2, "asked {} times more", refused.load(Ordering::SeqCst));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_refused_page_referer_falls_back_to_its_origin() {
        assert_eq!(
            cross_origin_referer("https://vidsrc.su/embed/tv/66732/1/4", "https://cdn.example/a/b.m3u8").as_deref(),
            Some("https://vidsrc.su/")
        );
        // Same host, or already just an origin: nothing to change.
        assert_eq!(cross_origin_referer("https://vidsrc.su/embed/tv/1", "https://vidsrc.su/x.m3u8"), None);
        assert_eq!(cross_origin_referer("https://vidsrc.su/", "https://cdn.example/x.m3u8"), None);
        assert!(refused_status(&anyhow!("playlist HTTP: HTTP status client error (400 Bad Request) for url (x)")));
        assert!(!refused_status(&anyhow!("playlist HTTP: HTTP status client error (404 Not Found) for url (x)")));
    }

    #[test]
    fn cleaning_stops_when_the_same_name_starts_again() {
        let dest = std::env::temp_dir().join("dc-claims").join("Film.mp4");
        let removed = std::time::Instant::now();
        assert!(!started_after(&dest, removed));
        std::thread::sleep(std::time::Duration::from_millis(5));
        note_started(&dest);
        assert!(started_after(&dest, removed));
        assert!(!started_after(&dest, std::time::Instant::now()));
        #[cfg(windows)]
        assert_eq!(path_key(std::path::Path::new("C:/A/Film.MP4")), path_key(std::path::Path::new(r"c:\a\film.mp4")));
        let taken = [dest.with_file_name("Film (1).mp4")];
        assert_eq!(crate::model::next_free_name(&dest, |p| taken.contains(&p.to_path_buf())).as_deref(), Some("Film (2).mp4"));
    }

    #[test]
    fn ytdlp_leftovers_go_with_their_download_only() {
        let dir = std::env::temp_dir().join("dc_ytdlp_leftovers_test");
        let _ = std::fs::remove_dir_all(&dir);
        let parts = dir.join(PARTS_DIR);
        std::fs::create_dir_all(&parts).unwrap();
        let dest = dir.join("Movie.mp4");
        for f in ["Movie.f399.mp4.part", "Movie.f251.webm.part-Frag3", "Movie.mp4.ytdl"] {
            std::fs::write(parts.join(f), "x").unwrap();
        }
        std::fs::write(dir.join("Movie.mp4.part"), "x").unwrap();
        // Another download's pieces in the same parts folder stay.
        std::fs::write(parts.join("Other.f137.mp4.part"), "x").unwrap();
        assert!(has_ytdlp_partials(&dest));
        remove_ytdlp_partials(&dest);
        assert!(!has_ytdlp_partials(&dest));
        assert!(parts.join("Other.f137.mp4.part").exists());
        // Once the other one is gone too, the hidden folder goes with it.
        std::fs::remove_file(parts.join("Other.f137.mp4.part")).unwrap();
        remove_ytdlp_partials(&dest);
        assert!(!parts.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stream_made_from_one_file_names_that_file() {
        assert_eq!(
            vod_file_url("https://stream.sunplex.net/Movies/S/Spider.Man.mp4/index.m3u8?t=1").as_deref(),
            Some("https://stream.sunplex.net/Movies/S/Spider.Man.mp4?t=1")
        );
        assert_eq!(vod_file_url("https://cdn.example/video/master.m3u8"), None);
        assert_eq!(vod_file_url("https://cdn.example/a.mp4/seg-1.ts"), None);
    }

    #[test]
    fn a_refused_youtube_probe_still_knows_size_and_ranges() {
        let u = "https://rr3---sn-x.googlevideo.com/videoplayback?itag=401&mime=video%2Fmp4&clen=1124418801&dur=1371.7";
        let (t, r, c, _) = with_stream_facts((None, false, None, None), u);
        assert_eq!((t, r, c.as_deref()), (Some(1124418801), true, Some("video/mp4")));
        // A real probe answer wins, and other hosts are left alone.
        assert_eq!(with_stream_facts((Some(5), false, None, None), u).0, Some(5));
        let other = "https://example.com/v.mp4?clen=99";
        assert_eq!(with_stream_facts((None, false, None, None), other).0, None);
    }

    #[test]
    fn removing_a_video_removes_its_work_folders() {
        // Issue #27: "Remove & Delete" left "<name>.dcwork" (picture and
        // sound legs) behind; nothing else in the folder may go with it.
        let dir = std::env::temp_dir().join(format!("dc_workdirs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("Show.mp4");
        for d in ["Show.dcwork", "Show.dcwork-123-0", "Show.parts", "Other.dcwork", "Show folder"] {
            std::fs::create_dir_all(dir.join(d)).unwrap();
            std::fs::write(dir.join(d).join("v.dcdata"), b"x").unwrap();
        }
        assert!(has_work_dirs(&dest));
        remove_partial(&dest);
        assert!(!dir.join("Show.dcwork").exists());
        assert!(!dir.join("Show.dcwork-123-0").exists());
        assert!(!dir.join("Show.parts").exists());
        assert!(!has_work_dirs(&dest));
        assert!(dir.join("Other.dcwork").exists(), "another download's folder stays");
        assert!(dir.join("Show folder").exists(), "a folder that only starts with the name stays");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_takes_the_server_date() {
        let p = std::env::temp_dir().join(format!("dc_date_{}.bin", std::process::id()));
        std::fs::write(&p, b"x").unwrap();
        set_file_date(&p, "Wed, 21 Oct 2015 07:28:00 GMT");
        let m = std::fs::metadata(&p).unwrap().modified().unwrap();
        let secs = m.duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let _ = std::fs::remove_file(&p);
        assert_eq!(secs, 1_445_412_480);
    }

    #[test]
    fn sanitize_names() {
        assert_eq!(sanitize_filename("a/b\\c:d.mp4"), "a_b_c_d.mp4");
        assert_eq!(sanitize_filename("   "), "download.bin");
        // A long Bengali title (3 bytes a letter) keeps its quality tag.
        let long = format!("{} [1080p].mp4", "খেজুর আর হুজুরের মধ্যে পার্থক্য কি ".repeat(3));
        let short = sanitize_filename(&long);
        assert!(short.len() <= 120, "{}", short.len());
        assert!(short.ends_with(" [1080p].mp4"), "{short}");
        // multibyte truncation must not panic or split chars
        let long = format!("{}.mp4", "ف".repeat(200));
        let out = sanitize_filename(&long);
        assert!(out.ends_with(".mp4"));
        assert!(out.len() <= 124);
        assert!(String::from_utf8(out.clone().into_bytes()).is_ok());
    }

    #[test]
    fn capture_names_that_are_not_titles() {
        // The names that produced "50k.mp4" / "6.6k.mp4" in the first place.
        for n in [
            "50k.mp4",
            "6.6k.mp4",
            "1080.mp4",
            "1080p.mp4",
            "videoplayback.mp4",
            "index.m4s",
            "download.bin",
            "youtube_abc123.mp4",
            "a1b2c3d4e5f6.mp4",
        ] {
            assert!(weak_capture_name(n), "{n}");
        }
        for n in [
            "Never Gonna Give You Up.mp4",
            "Python Tutorial — Part 1.mp4",
            "খেজুর আর হুজুর.mp4",
            "Mr. Robot S01E01.mkv",
            "dQw4w9WgXcQ.mp4",
        ] {
            assert!(!weak_capture_name(n), "{n}");
        }
    }

    #[test]
    fn resolved_titles_keep_the_captured_extension() {
        let captured = std::path::Path::new("50k.mp4");
        assert_eq!(
            title_filename("Never Gonna Give You Up", Some(captured)),
            "Never Gonna Give You Up.mp4"
        );
        // A title that already names a media file is not given a second one.
        assert_eq!(title_filename("Song.m4a", Some(captured)), "Song.m4a");
        // A video from a list keeps its number.
        let p = |s: &'static str| Some(std::path::Path::new(s));
        assert_eq!(title_filename("Dream", p("01 - Dre.mp4")), "01 - Dream.mp4");
        assert_eq!(title_filename("Home", p("S02E05 - Home.mp4")), "S02E05 - Home.mp4");
        assert_eq!(title_filename("01 - Dream", p("01 - 01 - Dream.mp4")), "01 - Dream.mp4");
        assert_eq!(title_filename("Dream", p("2024 - x.mp4")), "Dream.mp4");
        // Bengali is kept as it is.
        assert_eq!(
            title_filename("খেজুর আর হুজুর", Some(captured)),
            "খেজুর আর হুজুর.mp4"
        );
        // No captured name: the caller fixes the extension from the MIME type.
        assert_eq!(
            title_filename("Never Gonna Give You Up", None),
            "Never Gonna Give You Up"
        );
        // A non-media extension on the captured name is not trusted.
        assert_eq!(
            title_filename("Title", Some(std::path::Path::new("50k.tmp"))),
            "Title"
        );
    }

    #[test]
    fn ytdlp_stage_lines() {
        // Lines exactly as a merged YouTube download emits them: extraction
        // first (seconds with nothing on the wire), then the transfer, then the
        // merge. These names are what the row and progress window show in place
        // of a motionless 0%.
        assert_eq!(
            phase_for_line("[youtube] jNQXAC9IVRw: Downloading webpage"),
            Some("Getting info")
        );
        assert_eq!(
            phase_for_line("[download] Destination: C:\\x\\y.mp4"),
            Some("Downloading")
        );
        assert_eq!(
            phase_for_line("[Merger] Merging formats into \"y.mp4\""),
            Some("Merging")
        );
        // The first line of a stream can arrive with a stray carriage return,
        // and unrelated chatter must not invent a stage.
        assert_eq!(
            phase_for_line("\r[youtube] Extracting URL: https://x"),
            Some("Getting info")
        );
        assert_eq!(phase_for_line("some unrelated log line"), None);
    }

    #[test]
    fn ytdlp_progress_lines_are_read() {
        // Captured live from yt-dlp (`--newline`, local HTTP server). The
        // reader used to look for the `download:` type prefix, which yt-dlp
        // strips before printing, so a whole yt-dlp transfer ran with no
        // progress, no size and no speed in the UI.
        let p = parse_progress_line("dcp@1024|20480000|NA|339953.0865917366").unwrap();
        assert_eq!(p.done, Some(1024.0));
        assert_eq!(p.total, Some(20480000.0));
        assert_eq!(p.estimate, None);
        assert!(p.speed.unwrap() > 300_000.0);
        assert_eq!(p.height, None);
        assert_eq!(p.width, None);
        assert!(!p.video);
        // Captured live: the template now also carries the chosen format's
        // frame size and video codec, so the row can show the resolution that
        // really arrived.
        let q = parse_progress_line("dcp@731403|731403|NA|153588.99|720|1280|398+140|h264").unwrap();
        assert_eq!(q.height, Some(720.0));
        assert_eq!(q.width, Some(1280.0));
        assert!(q.video);
        assert_eq!(resolution_label(q.width, q.height).as_deref(), Some("1280×720"));
        // A photo format carries the picture's pixel size in the very same
        // fields, and yt-dlp prints `none` for its codec: that is not a video,
        // so there is no resolution to report even though 1080×1080 is there.
        let photo = parse_progress_line("dcp@5|10|NA|1|1080|1080|jpg|none").unwrap();
        assert_eq!(photo.height, Some(1080.0));
        assert!(!photo.video);
        // An audio-only leg has no frame size: it must not invent one, and a
        // width with no height is not a resolution either.
        let a = parse_progress_line("dcp@5|10|NA|1|NA|NA|140|none").unwrap();
        assert!(!a.video);
        assert_eq!(resolution_label(a.width, a.height), None);
        assert_eq!(resolution_label(Some(1280.0), None), None);
        assert_eq!(resolution_label(None, Some(480.0)).as_deref(), Some("480p"));
        // Garbage values are rejected, not surfaced as a bogus number.
        assert_eq!(resolution_label(Some(0.0), Some(0.0)), None);
        assert_eq!(resolution_label(Some(99999.0), Some(99999.0)), None);
        assert_eq!(resolution_height("1280×720"), Some(720));
        assert_eq!(resolution_height("720p"), Some(720));
        assert_eq!(resolution_height("-"), None);
        // The marker has to be part of the *template*, since the type prefix
        // never reaches stdout.
        let tpl = ytdlp_progress_template();
        assert!(tpl.starts_with("download:"));
        assert!(tpl.contains(PROGRESS_MARK));
        assert!(tpl.contains("%(progress.downloaded_bytes)s"));
        assert!(tpl.contains("%(info.height)s"));
        assert!(tpl.contains("%(info.width)s"));
        assert!(tpl.contains("%(info.vcodec)s"));
        // Other lines are ignored, a leading CR is tolerated, and `NA` fields
        // simply stay unknown instead of zeroing the counters.
        assert!(parse_progress_line("[download] Destination: x.mp4").is_none());
        assert_eq!(parse_progress_line("\rdcp@5|10|NA|1").unwrap().done, Some(5.0));
        let estimate_only = parse_progress_line("dcp@7|NA|900|NA").unwrap();
        assert_eq!(estimate_only.total, None);
        assert_eq!(estimate_only.estimate, Some(900.0));
    }

    #[test]
    fn a_decoded_picture_is_not_a_video() {
        // Live ffprobe answers (`-of json`). ffprobe decodes pictures as
        // streams, so every one of these used to come back as a frame size —
        // which is how a downloaded photo announced a resolution it has not
        // got, and how an MP3's cover art became one.
        let photo = r#"{"streams":[{"codec_name":"mjpeg","width":558,"height":296,"avg_frame_rate":"25/1","disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(photo), None);
        // Cover art inside an audio file: the stream is flagged.
        let cover = r#"{"streams":[{"codec_name":"mjpeg","width":320,"height":240,"avg_frame_rate":"0/0","disposition":{"attached_pic":1}}]}"#;
        assert_eq!(resolution_from_ffprobe(cover), None);
        // A PNG screenshot: image codec and a single frame.
        let shot = r#"{"streams":[{"codec_name":"png","width":1920,"height":1080,"nb_frames":"1","disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(shot), None);
        // An animated GIF has many frames; the codec is what rejects it.
        let gif = r#"{"streams":[{"codec_name":"gif","width":480,"height":270,"nb_frames":"120","disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(gif), None);
        // A single frame is a picture, not a video.
        let one = r#"{"streams":[{"codec_name":"h264","width":640,"height":360,"nb_frames":"1","disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(one), None);
        // A real video: live answer for a 640×360 H.264 MP4.
        let clip = r#"{"streams":[{"codec_name":"h264","width":640,"height":360,"avg_frame_rate":"25/1","nb_frames":"50","disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(clip).as_deref(), Some("640×360"));
        // A file with no readable media (a ZIP) reports an empty answer.
        assert_eq!(resolution_from_ffprobe("{}"), None);
        assert_eq!(resolution_from_ffprobe(""), None);
        // A width with no height is still not a resolution.
        let half = r#"{"streams":[{"codec_name":"h264","width":640,"disposition":{"attached_pic":0}}]}"#;
        assert_eq!(resolution_from_ffprobe(half), None);
        // The codec rule on its own: audio-only, unreadable and picture codecs
        // are not video; the ones a real stream uses are.
        assert!(!is_video_codec("none"));
        assert!(!is_video_codec("NA"));
        assert!(!is_video_codec("unknown"));
        assert!(!is_video_codec(""));
        assert!(!is_video_codec("mjpeg"));
        assert!(!is_video_codec("PNG"));
        assert!(!is_video_codec("webp"));
        assert!(is_video_codec("h264"));
        assert!(is_video_codec("vp9"));
        assert!(is_video_codec("av01"));
        assert!(is_video_codec("hevc"));
    }

    #[test]
    fn merged_progress_sizes_add_up_across_legs() {
        // Live shape of a merged download: the video leg reports its size, then
        // the audio leg restarts its counter at 0 - and on some sites reports no
        // size of its own. Folding only the bytes left the UI showing more
        // downloaded than the file held ("Downloaded 847.65 MB" beside "Size
        // 722.80 MB").
        let line = |s: &str| parse_progress_line(s).unwrap();
        let mut f = MergedProgress::default();
        assert_eq!(f.step(&line("dcp@1000|2300|NA|10")), (1000, Some(2300)));
        assert_eq!(f.step(&line("dcp@2300|2300|NA|10")), (2300, Some(2300)));
        // The audio leg starts: counter back to 0, size not named yet.
        assert_eq!(f.step(&line("dcp@0|NA|NA|10")), (2300, None));
        assert_eq!(f.step(&line("dcp@10|NA|NA|10")), (2310, None));
        // …and once it names its size, both legs add up and bytes stay below it.
        let (dl, total) = f.step(&line("dcp@100|700|NA|10"));
        assert_eq!((dl, total), (2400, Some(3000)));
        assert!(dl <= total.unwrap());
        // An estimate is a size too.
        let mut g = MergedProgress::default();
        assert_eq!(g.step(&line("dcp@5|NA|900|NA")), (5, Some(900)));
    }

    #[test]
    fn zip_entry_reads_a_release_archive() {
        use std::io::Write;
        // One stored and one deflated file, laid out like a release zip.
        fn zip(files: &[(&str, &[u8], bool)]) -> Vec<u8> {
            let (mut out, mut dir) = (Vec::new(), Vec::new());
            for (name, data, deflate) in files {
                let body = if *deflate {
                    let mut e = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                    e.write_all(data).unwrap();
                    e.finish().unwrap()
                } else {
                    data.to_vec()
                };
                let method: u16 = if *deflate { 8 } else { 0 };
                let local = out.len() as u32;
                out.extend_from_slice(b"PK\x03\x04");
                out.extend_from_slice(&[20, 0, 0, 0]);
                out.extend_from_slice(&method.to_le_bytes());
                out.extend_from_slice(&[0; 8]); // time, date, crc
                out.extend_from_slice(&(body.len() as u32).to_le_bytes());
                out.extend_from_slice(&(data.len() as u32).to_le_bytes());
                out.extend_from_slice(&(name.len() as u16).to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(name.as_bytes());
                out.extend_from_slice(&body);
                dir.extend_from_slice(b"PK\x01\x02");
                dir.extend_from_slice(&[20, 0, 20, 0, 0, 0]);
                dir.extend_from_slice(&method.to_le_bytes());
                dir.extend_from_slice(&[0; 8]);
                dir.extend_from_slice(&(body.len() as u32).to_le_bytes());
                dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
                dir.extend_from_slice(&(name.len() as u16).to_le_bytes());
                dir.extend_from_slice(&[0; 12]); // extra, comment, disk, attrs
                dir.extend_from_slice(&local.to_le_bytes());
                dir.extend_from_slice(name.as_bytes());
            }
            let at = out.len() as u32;
            let n = files.len() as u16;
            out.extend_from_slice(&dir);
            out.extend_from_slice(b"PK\x05\x06");
            out.extend_from_slice(&[0; 4]);
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&n.to_le_bytes());
            out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
            out.extend_from_slice(&at.to_le_bytes());
            out.extend_from_slice(&[0, 0]);
            out
        }
        let exe = b"MZ portable runtime ".repeat(500);
        let z = zip(&[("README.md", b"hi", false), ("deno/deno.exe", &exe, true)]);
        assert_eq!(zip_entry(&z, "deno.exe").unwrap(), exe);
        assert_eq!(zip_entry(&z, "README.md").unwrap(), b"hi");
        assert!(zip_entry(&z, "missing").is_err());
        assert!(zip_entry(&z[..z.len() / 2], "deno.exe").is_err());
    }

    #[test]
    fn fragment_downloads_do_not_snowball_or_drift() {
        let line = |s: &str| parse_progress_line(s).unwrap();
        // Several fragments in flight: the counter dips now and then. Each
        // dip used to count as a new leg and add the whole total again - an
        // HLS movie claimed 18 GB downloaded after a resume.
        let mut f = MergedProgress::default();
        let mut last = 0;
        for done in [500_000_000u64, 498_000_000, 520_000_000, 519_500_000, 530_000_000] {
            let l = format!("dcp@{done}|NA|2300000000|6000000|960|1920|hls-3574|avc1|120|1340");
            let (dl, total) = f.step(&line(&l));
            assert!(dl >= last && dl <= 530_000_000, "{dl}");
            last = dl;
            // The estimate moves with every fragment: no size is published.
            assert_eq!(total, None);
        }
        // The fragment fields are read.
        let p = line("dcp@1|NA|5|1|NA|NA|hls-1|avc1|120|1340");
        assert_eq!((p.frag_index, p.frag_count), (Some(120.0), Some(1340.0)));
        assert_eq!(line("dcp@1|2|NA|1").frag_count, None);
        // A different format id is the next leg, even when its counter has not
        // dropped below half (the audio leg of a merge).
        let mut g = MergedProgress::default();
        g.step(&line("dcp@1000|1000|NA|1|720|1280|137|avc1"));
        let (dl, total) = g.step(&line("dcp@900|900|NA|1|NA|NA|140|none"));
        assert_eq!((dl, total), (1900, Some(1900)));
    }

    #[test]
    fn resume_metadata_is_removed_only_for_completed_files() {
        let dir = std::env::temp_dir().join(format!("dc-cleanup-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("movie.mp4");
        let meta = resume_meta_path(&dest);
        std::fs::write(&meta, "resume").unwrap();
        cleanup_completed_resume(&dest);
        assert!(meta.exists()); // interrupted, no finished file
        std::fs::write(&dest, "complete").unwrap();
        std::fs::write(dest.with_extension("dcpart"), "partial").unwrap();
        cleanup_completed_resume(&dest);
        assert!(meta.exists()); // active partial data still needs its binding
        std::fs::remove_file(dest.with_extension("dcpart")).unwrap();
        cleanup_completed_resume(&dest);
        assert!(!meta.exists());
        assert!(dest.exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn general_fragments_need_a_complete_source() {
        assert!(is_media_fragment("https://cdn.example.org/seg-003.ts"));
        assert!(is_media_fragment("https://cdn.example.org/part.m4s"));
        assert!(is_media_fragment("https://cdn.example.org/v.mp4?range=100-200"));
        assert!(!is_media_fragment("https://cdn.example.org/short.mp4"));
        assert!(!is_media_fragment("https://cdn.example.org/movie.ts"));
        assert!(!is_media_fragment("https://cdn.example.org/file.zip?range=100-200"));
        assert!(fragment_page("https://cdn.example.org/part.m4s", "").is_err());
        assert_eq!(fragment_page("https://cdn.example.org/part.m4s", "https://example.org/watch/1").unwrap().as_deref(), Some("https://example.org/watch/1"));
        assert_eq!(cookie_domain("https://player.example.org/watch/1"), ".player.example.org");
    }

    #[test]
    fn generic_hls_separate_audio_is_detected_from_manifest_evidence() {
        assert!(hls_external_audio("#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",URI=\"audio.m3u8\"\n"));
        assert!(!hls_external_audio("#EXTM3U\n#EXT-X-MEDIA:TYPE=SUBTITLES,URI=\"subs.m3u8\"\n"));
        assert!(!hls_external_audio("#EXTM3U\n#EXTINF:2,\nseg0.ts\n#EXT-X-ENDLIST\n"));
    }

    #[test]
    fn completed_duration_checks_allow_short_and_silent_sources() {
        let silent = r#"{"format":{"duration":"3.0"},"streams":[{"codec_type":"video"}]}"#;
        assert!(completed_media_check(silent, 3, false).is_ok());
        assert!(completed_media_check(silent, 0, false).is_ok());
        assert!(completed_media_check(silent, 2700, false).unwrap_err().to_string().contains("incomplete media"));
        assert!(completed_media_check(silent, 3, true).unwrap_err().to_string().contains("no audio"));
        let sound = r#"{"format":{"duration":"2699.5"},"streams":[{"codec_type":"video"},{"codec_type":"audio"}]}"#;
        assert!(completed_media_check(sound, 2700, true).is_ok());
        assert!(completed_media_check(r#"{"streams":[]}"#, 2700, false).is_err());
    }

    #[test]
    fn encrypted_mp4_tracks_are_detected_from_the_box_tree() {
        fn bx(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
            let mut v = ((body.len() + 8) as u32).to_be_bytes().to_vec();
            v.extend_from_slice(kind);
            v.extend_from_slice(body);
            v
        }
        let file = |entry: &[u8; 4], mdat: &[u8]| {
            let mut stsd = vec![0u8; 8];
            stsd[7] = 1;
            stsd.extend(bx(entry, &[0u8; 16]));
            let moov = bx(b"moov", &bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &bx(b"stsd", &stsd))))));
            let mut v = bx(b"ftyp", b"isom    ");
            v.extend(moov);
            v.extend(bx(b"mdat", mdat));
            v
        };
        let dir = std::env::temp_dir().join(format!("dc-drm-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let write = |name: &str, bytes: Vec<u8>| { let p = dir.join(name); std::fs::write(&p, bytes).unwrap(); p };
        assert!(mp4_encrypted(&write("enc.mp4", file(b"encv", b"x"))));
        assert!(mp4_encrypted(&write("enca.m4a", file(b"enca", b"x"))));
        // Clear tracks, even with "encv" bytes inside the media data.
        assert!(!mp4_encrypted(&write("clear.mp4", file(b"avc1", b"..encv..enca.."))));
        assert!(!mp4_encrypted(&write("text.txt", b"encv encv encv".to_vec())));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn vimeo_manifests_bypass_video_only_hls_concat() {
        let manifest = "https://vod-adaptive-ak.vimeocdn.com/video/master.m3u8?token=signed";
        let player = "https://player.vimeo.com/video/123?h=unlisted";
        assert_eq!(vimeo_download_target(manifest, player).unwrap().as_deref(), Some(player));
        assert_eq!(vimeo_download_target(manifest, "https://example.com/watch").unwrap().as_deref(), Some(manifest));
        assert!(vimeo_download_target("https://vod-adaptive-ak.vimeocdn.com/video.mp4", "").is_err());
        assert_eq!(vimeo_download_target("https://vod.vimeocdn.com/full.mp4", "").unwrap(), None);
        assert!(!vimeo_needs_audio("https://vimeocdn.com.evil.test/master.m3u8"));
    }

    #[test]
    fn vimeo_format_selection_requires_audio() {
        assert_eq!(audio_required_format("", true), "bv+ba[ext=m4a]/bv+ba/b[acodec!=none]");
        assert_eq!(audio_required_format("", false), "b[acodec!=none]");
        assert!(audio_required_format("720p", true).contains("bv[height<=720]+ba"));
        assert!(audio_required_format("720p", false).contains("[acodec!=none]"));
    }

    #[test]
    fn vimeo_finished_file_must_have_an_audio_track() {
        assert!(ffprobe_has_audio(r#"{"streams":[{"codec_type":"video"},{"codec_type":"audio"}]}"#).unwrap());
        assert!(!ffprobe_has_audio(r#"{"streams":[{"codec_type":"video"}]}"#).unwrap());
        assert!(!ffprobe_has_audio(r#"{"streams":[]}"#).unwrap());
        assert!(ffprobe_has_audio("invalid").is_err());
    }

    #[test]
    fn vimeo_range_captures_are_not_full_files() {
        assert!(is_vimeo_fragment("https://vod-adaptive-ak.vimeocdn.com/v2/range/prot/token/avf/v.mp4?range=3938712-4982381"));
        assert!(is_vimeo_fragment("https://vod.vimeocdn.com/v2/range/prot/token/v.mp4"));
        assert!(is_vimeo_fragment("https://vod.vimeocdn.com/v.mp4?range=0-99"));
        assert!(!is_vimeo_fragment("https://vod.vimeocdn.com/full.mp4"));
        assert!(!is_vimeo_fragment("https://vimeocdn.com.evil.test/v2/range/v.mp4"));
        assert!(is_vimeo_video_page("https://player.vimeo.com/video/123?h=secret"));
        assert!(is_vimeo_video_page("https://vimeo.com/123/secret"));
        assert!(!is_vimeo_video_page("https://vimeo.com/user123"));
        assert!(!is_vimeo_video_page("https://vimeo.com/"));
        assert!(!is_vimeo_video_page("ftp://vimeo.com/123"));
        assert_eq!(cookie_domain("https://player.vimeo.com/video/123?h=secret"), ".vimeo.com");
    }

    #[tokio::test]
    async fn vimeo_fragment_without_player_fails_before_transfer() {
        let shared = Arc::new(SharedState::new());
        let result = download(
            "https://vod.vimeocdn.com/v2/range/prot/token/v.mp4?range=0-99".to_string(),
            std::env::temp_dir().join("downloadcraft-vimeo-fragment-guard.mp4"),
            1, EngineOpts::default(), shared.clone(),
        ).await;
        assert!(result.unwrap_err().to_string().contains("playback fragment"));
        assert_eq!(shared.downloaded.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn social_pages_are_used_for_audio_merges() {
        // A captured Facebook/Instagram representation is video-only; the page
        // is where the matching audio track lives. Only a page naming ONE video
        // may be handed over - a feed could resolve to a different video - and
        // the cookie jar domain has to match the site or every cookie is
        // dropped and the site answers as a logged-out visitor.
        let asset = "https://scontent.fdac90-1.fna.fbcdn.net/o1/v/t2/f2/m366/AQM3.mp4?efg=eyJ2ZW5jb2Rl";
        assert_eq!(
            social_page_url(asset, "https://www.facebook.com/reel/1136332525739217").as_deref(),
            Some("https://www.facebook.com/reel/1136332525739217")
        );
        assert_eq!(
            social_page_url("https://scontent.xx.fbcdn.net/v/t42/a.mp4", "https://www.facebook.com/watch/?v=123")
                .as_deref(),
            Some("https://www.facebook.com/watch/?v=123")
        );
        assert_eq!(
            social_page_url("https://scontent.xx.fbcdn.net/x.mp4", "https://www.instagram.com/reel/abc/")
                .as_deref(),
            Some("https://www.instagram.com/reel/abc/")
        );
        // A feed, a group or the home page is not the video's own page.
        assert_eq!(social_page_url(asset, "https://www.facebook.com/"), None);
        assert_eq!(social_page_url(asset, "https://www.facebook.com/groups/1/"), None);
        // Non-social assets are never redirected to a page, and neither is a
        // missing referer.
        assert_eq!(
            social_page_url("https://cdn.example/v.mp4", "https://www.facebook.com/reel/9"),
            None
        );
        assert_eq!(social_page_url(asset, "   "), None);
        assert_eq!(
            cookie_domain("https://www.facebook.com/reel/1"),
            ".facebook.com"
        );
        assert_eq!(
            cookie_domain("https://scontent.xx.fbcdn.net/x.mp4"),
            ".facebook.com"
        );
        assert_eq!(
            cookie_domain("https://www.instagram.com/reel/1"),
            ".instagram.com"
        );
        assert_eq!(
            cookie_domain("https://rr1---sn.googlevideo.com/x"),
            ".youtube.com"
        );
    }

    #[test]
    fn resume_meta_binding() {
        // Sidecar binds .dcpart bytes to the exact URL+total+split (P0):
        // same URL resumes, different URL discards, legacy unbound
        // partials resume once by length.
        let dir = std::env::temp_dir().join(format!("dc_meta_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let dest = dir.join("v.mp4");
        let part = dest.with_extension("dcpart");
        let url_a = "https://cdn.example/v.mp4?tok=a";
        let url_b = "https://cdn.example/v.mp4?tok=b";

        // Fresh: no partial, binds and returns 0.
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(1000), 1), 0);
        assert!(resume_meta_path(&dest).exists());

        // Same URL: prefix resumes.
        std::fs::write(&part, vec![7u8; 400]).unwrap();
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(1000), 1), 400);

        // Total learned later is adopted, still resumes.
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(1000), 1), 400);

        // Different total for same URL: stale prefix discarded.
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(2000), 1), 0);
        assert!(!part.exists());

        // Different URL: stale prefix discarded (the FB slice case).
        std::fs::write(&part, vec![7u8; 100]).unwrap();
        write_resume_meta(&dest, url_a, Some(1000), 1);
        assert_eq!(resume_offset(&dest, "dcpart", url_b, Some(1000), 1), 0);
        assert!(!part.exists());

        // Legacy partial without sidecar: resumes once, then binds.
        std::fs::write(&part, vec![7u8; 50]).unwrap();
        let _ = std::fs::remove_file(resume_meta_path(&dest));
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(1000), 1), 50);
        assert!(read_resume_meta(&dest).is_some());

        // Split change (1 -> 4 conns): segmented parts dropped.
        let p0 = dest.with_extension("dcpart0");
        std::fs::write(&p0, vec![7u8; 10]).unwrap();
        assert_eq!(resume_offset(&dest, "dcpart", url_a, Some(1000), 4), 0);
        assert!(!p0.exists());

        // meta_matches unit rules.
        let m = ResumeMeta { url: url_a.into(), total: Some(1000), conns: 1 };
        assert!(meta_matches(&m, url_a, Some(1000), 1));
        assert!(!meta_matches(&m, url_b, Some(1000), 1));
        assert!(!meta_matches(&m, url_a, Some(999), 1));
        assert!(!meta_matches(&m, url_a, Some(1000), 4));
        assert!(meta_matches(&m, url_a, None, 1)); // unknown: wildcard

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn halve_schedule() {
        // P2: 16→8→4→2, then give up splitting (single stream).
        assert_eq!(halve_conns(16), Some(8));
        assert_eq!(halve_conns(8), Some(4));
        assert_eq!(halve_conns(4), Some(2));
        assert_eq!(halve_conns(3), Some(2));
        assert_eq!(halve_conns(2), Some(1));
        assert_eq!(halve_conns(1), None);
        // Throttling signatures halve; hard refusals go straight single.
        assert!(segmented_throttled("segment short: got 1 of 100 bytes — retrying the range"));
        assert!(segmented_throttled("HTTP 416 Range Not Satisfiable"));
        assert!(segmented_throttled("HTTP status client error (429 Too Many Requests)"));
        assert!(segmented_throttled("Range Not Satisfiable"));
        assert!(!segmented_throttled("network: connection reset"));
    }

    #[test]
    fn seg_fallback_table() {
        // P-speed decision table after a segmented failure.
        let is = |f: SegFallback| match f {
            SegFallback::Halve(h) => format!("halve:{h}"),
            SegFallback::Chunked => "chunked".to_string(),
            SegFallback::Single => "single".to_string(),
        };
        assert_eq!(is(seg_fallback(false, 16, true)), "halve:8");
        assert_eq!(is(seg_fallback(false, 3, true)), "halve:2");
        // Two connections step down to one engine connection first.
        assert_eq!(is(seg_fallback(false, 2, true)), "halve:1");
        assert_eq!(is(seg_fallback(false, 1, true)), "chunked");
        assert_eq!(is(seg_fallback(false, 1, false)), "single");
        assert_eq!(is(seg_fallback(true, 8, true)), "chunked");
        assert_eq!(is(seg_fallback(true, 8, false)), "single");
        assert_eq!(is(seg_fallback(true, 1, false)), "single");
    }


    #[test]
    fn fb_slice_normalize() {
        // Real failure: scontent slice URL (bytestart/byteend) can only
        // return ~1.1 MB while the full file is ~9.4 MB.
        let slice = "https://scontent-lga3-2.xx.fbcdn.net/o1/v/t2/f2/m366/A.mp4?oh=abc&oe=xyz&bytestart=967&byteend=1193530";
        let full = normalize_media_url(slice);
        assert!(!full.contains("bytestart"), "{full}");
        assert!(!full.contains("byteend"), "{full}");
        assert!(full.contains("oh=abc"), "{full}");
        assert!(full.contains("oe=xyz"), "{full}");
        assert!(is_fragile_cdn(slice));
        assert!(is_fragile_cdn(&full));
        // Non-social hosts untouched.
        let other = "https://cdn.example/v.mp4?bytestart=1&byteend=2";
        assert_eq!(normalize_media_url(other), other);
        // No slice params: identity.
        let plain = "https://scontent.fdac90-1.fna.fbcdn.net/v.mp4?oh=1";
        assert_eq!(normalize_media_url(plain), plain);
    }

    #[test]
    fn social_video_pages() {
        for u in [
            "https://www.instagram.com/reel/C9xYz_AbC12/",
            "https://www.instagram.com/p/C9xYz-AbC12/?img_index=1",
            "https://www.instagram.com/someone/reel/C9xYzAbC12/",
            "https://www.tiktok.com/@some.user/video/7301234567890123456",
            "https://www.tiktok.com/@/video/7301234567890123456",
            "https://x.com/someone/status/1790000000000000000",
            "https://twitter.com/someone/status/1790000000000000000/video/1",
            "https://www.reddit.com/r/videos/comments/1abcde/some_title/",
            "https://old.reddit.com/r/videos/comments/1abcde/",
            "https://v.redd.it/abc123xyz",
        ] {
            assert!(social_video_page(u), "{u}");
        }
        for u in [
            "https://www.instagram.com/someone/",
            "https://www.instagram.com/explore/",
            "https://www.tiktok.com/@some.user",
            "https://www.tiktok.com/foryou",
            "https://x.com/someone",
            "https://x.com/home",
            "https://www.reddit.com/r/videos/",
            "https://www.youtube.com/watch?v=abc",
            "https://example.com/reel/abc",
        ] {
            assert!(!social_video_page(u), "{u}");
        }
        assert!(wants_audio_only("audio") && wants_audio_only(" Audio ") && !wants_audio_only("720p"));
    }

    #[test]
    fn dispositions() {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(
            reqwest::header::CONTENT_DISPOSITION,
            reqwest::header::HeaderValue::from_static("attachment; filename=\"my file.zip\""),
        );
        assert_eq!(disposition_filename(&h).as_deref(), Some("my file.zip"));
        h.insert(
            reqwest::header::CONTENT_DISPOSITION,
            reqwest::header::HeaderValue::from_static(
                "attachment; filename*=UTF-8''%D9%81%D8%A7%D8%B1%D8%B3%DB%8C.mp3",
            ),
        );
        assert_eq!(disposition_filename(&h).as_deref(), Some("فارسی.mp3"));
        // P1: semicolons inside quotes must not split the value.
        h.insert(
            reqwest::header::CONTENT_DISPOSITION,
            reqwest::header::HeaderValue::from_static("attachment; filename=\"a;b.mp4\""),
        );
        assert_eq!(disposition_filename(&h).as_deref(), Some("a;b.mp4"));
        // P1: parameter names are case-insensitive; quoted filename* works.
        h.insert(
            reqwest::header::CONTENT_DISPOSITION,
            reqwest::header::HeaderValue::from_static("attachment; FileName*=UTF-8''clip%20hd.mp4"),
        );
        assert_eq!(disposition_filename(&h).as_deref(), Some("clip hd.mp4"));
        // P1: filename* wins over filename; unsafe chars sanitized.
        h.insert(
            reqwest::header::CONTENT_DISPOSITION,
            reqwest::header::HeaderValue::from_static("attachment; filename=\"a/b.mp4\"; filename*=UTF-8''c:d.mp4"),
        );
        assert_eq!(disposition_filename(&h).as_deref(), Some("c_d.mp4"));
        let empty = reqwest::header::HeaderMap::new();
        assert_eq!(disposition_filename(&empty), None);
    }

    #[test]
    fn youtube_cipher_fixtures() {
        // Classic-shape player JS: helper object + decipher function.
        let js = r#"var XX={aB:function(a){a.reverse()},MB:function(a,b){a.splice(0,b)},kB:function(a,b){var c=a[0];a[0]=a[b%a.length];a[b%a.length]=c}};var Y=function(a){a=a.split("");XX.aB(a);XX.MB(a,2);XX.kB(a,1);return a.join("")};"#;
        let ops = parse_sig_ops(js).expect("classic decipher parses");
        assert_eq!(ops, vec![SigOp::Reverse, SigOp::Splice(2), SigOp::Swap(1)]);
        // "abcdef" → reverse "fedcba" → splice 2 "dcba" → swap(1) "cdba".
        assert_eq!(apply_sig_ops("abcdef", &ops), "cdba");
        assert_eq!(apply_sig_ops("", &ops), "");
        assert_eq!(apply_sig_ops("x", &[SigOp::Swap(5)]), "x");
        // signatureCipher assembly.
        let cipher = "url=https%3A%2F%2Fx%2Fv%3Fitag%3D18&sp=sig&s=abcdef";
        assert_eq!(
            decipher_signature_cipher(cipher, &ops).as_deref(),
            Some("https://x/v?itag=18&sig=cdba")
        );
        assert_eq!(decipher_signature_cipher("url=&s=", &ops), None);
        assert_eq!(decipher_signature_cipher("nonsense", &ops), None);
        // Throttle-param fix: a SECOND simple-shape function is the n-code.
        let js2 = js.to_string()
            + r#"var Z=function(a){a=a.split("");XX.MB(a,3);return a.join("")};"#;
        assert_eq!(
            try_simple_n(&js2, &ops, "abcdef").as_deref(),
            Some("def")
        );
        // Single candidate (decipher only) → no confident n transform.
        assert_eq!(try_simple_n(js, &ops, "abcdef"), None);
        // Exotic shapes bail instead of guessing.
        assert_eq!(parse_sig_ops("var x = 1;"), None);
        assert_eq!(
            parse_sig_ops("var Y=function(a){return a;}"),
            None
        );
        // Player JS URL extraction.
        let html = r#"<html><head><script>var cfg = {"jsUrl":"/s/player/abc/base.js"};</script></head></html>"#;
        assert_eq!(
            youtube_player_js_url(html).as_deref(),
            Some("https://www.youtube.com/s/player/abc/base.js")
        );
        assert_eq!(youtube_player_js_url("<html></html>"), None);
        // ratebypass hygiene.
        assert_eq!(
            with_ratebypass("https://r1.googlevideo.com/v?x=1"),
            "https://r1.googlevideo.com/v?x=1&ratebypass=yes"
        );
        assert_eq!(
            with_ratebypass("https://r1.googlevideo.com/v?ratebypass=yes"),
            "https://r1.googlevideo.com/v?ratebypass=yes"
        );
        assert_eq!(
            with_ratebypass("https://cdn.example/v.mp4"),
            "https://cdn.example/v.mp4"
        );
        // n-param rewrite (pure part).
        let fixed = fix_n_param("https://h/v?n=abcdef&x=1", &js2, &ops);
        assert_eq!(fixed, "https://h/v?n=def&x=1");
        assert_eq!(
            fix_n_param("https://h/v?x=1", &js2, &ops),
            "https://h/v?x=1"
        );
    }

    #[test]
    fn youtube_fixture() {
        let html = r#"<html><head></head><body><script>var ytInitialPlayerResponse = {"videoDetails":{"title":"My Vid"},"streamingData":{"formats":[{"mimeType":"video/mp4; codecs=\"avc1\"","width":640,"url":"https://cdn/x/360.mp4"},{"mimeType":"video/mp4; codecs=\"avc1\"","width":1280,"url":"https://cdn/x/720.mp4"},{"mimeType":"video/webm","width":1920,"url":"https://cdn/x/1080.webm"}]}};</script></body></html>"#;
        let hit = resolve_youtube(html).expect("should resolve");
        assert_eq!(hit.0, "https://cdn/x/720.mp4");
        assert_eq!(hit.1, "My Vid.mp4");
    }

    #[test]
    fn unwraps_player_wrapper_urls() {
        // jwplayer/dooplay wrapper: the stream is the encoded source param.
        let wrapped = "https://sunplex.net/jwplayer/?source=https%3A%2F%2Fstream.sunplex.net%2FMovies%2FNayyi%2520Navelli%2Findex.m3u8";
        let inner = unwrap_player_url(wrapped).expect("should unwrap");
        assert!(inner.starts_with("https://stream.sunplex.net/"));
        assert!(inner.ends_with(".m3u8"));
        // A plain URL without a media-ish query stays put.
        assert!(unwrap_player_url("https://example.com/watch?v=abc").is_none());
        assert!(unwrap_player_url("https://cdn.example/v.mp4").is_none());
        // Release folder survives for a generic playlist name.
        assert_eq!(
            url_name_stem("https://stream.sunplex.net/Movies/Nayyi%20Navelli/index.m3u8"),
            "Nayyi Navelli"
        );
        // …but a real filename is used as-is.
        assert_eq!(
            url_name_stem("https://cdn/x/Release.2026.1080p.mp4"),
            "Release.2026.1080p"
        );
    }

    #[test]
    fn generic_fixture() {
        let html = r#"<html><head><meta property="og:title" content="Cool Clip"><meta property="og:video:url" content="https://cdn.example/v.mp4?x=1"></head></html>"#;
        let hit = resolve_generic(html, "https://example.com/p").expect("should resolve");
        assert_eq!(hit.0, "https://cdn.example/v.mp4?x=1");
        assert_eq!(hit.1, "Cool Clip.mp4");
        let bare = resolve_generic(
            "<a href=\"https://cdn.example/files/a.mkv\">dl</a>",
            "https://example.com/p",
        )
        .expect("bare link");
        assert_eq!(bare.0, "https://cdn.example/files/a.mkv");
    }

    #[test]
    fn social_captions_name_the_file() {
        // Placeholder page names are never filenames.
        assert!(is_placeholder_title("Facebook"));
        assert!(is_placeholder_title("  facebook. "));
        assert!(is_placeholder_title("See posts, photos and more on Facebook."));
        assert!(!is_placeholder_title("Smrity's Home Diary"));

        // A Facebook reel: og:title is only the site name, og:description is
        // the caption — the name IDM saves the file under.
        let reel = r#"<html><head><meta property="og:title" content="Facebook"><meta property="og:description" content="Ei caption ta file name hobe | Facebook"><meta property="og:video:url" content="https://video.xx.fbcdn.net/v/a.mp4"></head></html>"#;
        let hit = resolve_generic(reel, "https://www.facebook.com/reel/123456").expect("reel");
        assert_eq!(hit.0, "https://video.xx.fbcdn.net/v/a.mp4");
        assert_eq!(hit.1, "Ei caption ta file name hobe.mp4");

        // Instagram's og:description is a likes/comments preamble + caption.
        let ig = r#"<meta property="og:description" content="12.3K likes, 45 comments - someone on January 2, 2026: &amp;quot;the reel caption here&amp;quot;"><meta property="og:video" content="https://cdn.example/r.mp4">"#;
        let ig_hit = resolve_generic(ig, "https://www.instagram.com/reel/abc/").expect("ig");
        assert_eq!(ig_hit.1, "the reel caption here.mp4");

        // A plain page with a description keeps using its title.
        let plain = r#"<meta property="og:title" content="Cool Clip"><meta property="og:description" content="Some marketing blurb for the clip"><meta property="og:video:url" content="https://cdn.example/v.mp4">"#;
        let plain_hit = resolve_generic(plain, "https://example.com/p").expect("plain");
        assert_eq!(plain_hit.1, "Cool Clip.mp4");

        // No caption and a placeholder title: never "Facebook.mp4".
        let bare = r#"<meta property="og:title" content="Facebook"><meta property="og:video:url" content="https://video.xx.fbcdn.net/v/b.mp4">"#;
        let bare_hit = resolve_generic(bare, "https://www.facebook.com/watch/?v=9").expect("bare");
        assert_eq!(bare_hit.1, "video.mp4");
    }

    #[test]
    fn meta_orders() {
        let html = r#"<meta content="https://c/v.webm" property="og:video">"#;
        assert_eq!(
            meta_content(html, "og:video").as_deref(),
            Some("https://c/v.webm")
        );
        assert_eq!(tag_text("<title>  Hi </title>", "title").as_deref(), Some("Hi"));
        assert_eq!(guess_ext("https://h/f.MKV?1"), ".mkv");
        assert_eq!(with_ext("A", ".mp4"), "A.mp4");
        assert_eq!(with_ext("A.mp4", ".mp4"), "A.mp4");
    }

    #[test]
    fn hostile_pages_never_panic() {
        // marker with no object behind it (truncated page)
        assert_eq!(resolve_youtube("<script>var ytInitialPlayerResponse = "), None);
        assert_eq!(resolve_youtube(""), None);
        // truncated JSON object
        assert_eq!(
            resolve_youtube("ytInitialPlayerResponse = {\"videoDetails\":{\"title\":\"x\""),
            None
        );
        // unbalanced braces inside strings
        assert_eq!(
            resolve_youtube("ytInitialPlayerResponse = {\"a\":\"}{\"}"),
            None
        );
        // sorry-wall page: no streams, must return None (flag set upstream)
        let sorry = "<html><body>unusual traffic <a href=\"/sorry/index\">x</a></body></html>";
        assert_eq!(resolve_youtube(sorry), None);
        assert_eq!(resolve_generic(sorry, "https://www.youtube.com/watch?v=x"), None);
        // multibyte text around a media link must not panic on slicing
        let tricky = "فارسی https://cdn.example/ünïcode-vïd.mp4\" multibyte tail 日本語";
        let hit = resolve_generic(tricky, "https://example.com/p");
        assert!(hit.is_some());
        // youtube ids
        assert_eq!(
            youtube_id("https://www.youtube.com/watch?v=aqz-KE-bpKQ").as_deref(),
            Some("aqz-KE-bpKQ")
        );
        assert_eq!(
            youtube_id("https://youtu.be/aqz-KE-bpKQ").as_deref(),
            Some("aqz-KE-bpKQ")
        );
        assert_eq!(
            youtube_id("https://www.youtube.com/shorts/aqz-KE-bpKQ").as_deref(),
            Some("aqz-KE-bpKQ")
        );
        assert_eq!(youtube_id("https://www.youtube.com/"), None);
        // empty probe-ish inputs
        assert_eq!(disposition_filename(&reqwest::header::HeaderMap::new()), None);
        assert_eq!(sanitize_filename(""), "download.bin");
    }

    #[test]
    fn dash_helpers() {
        // EXT-X-KEY attribute parsing (quoted commas safe).
        let attrs = hls_key_attrs("#EXT-X-KEY:METHOD=AES-128,URI=\"https://k/x.key\",IV=0x1234");
        assert_eq!(hls_attr(&attrs, "METHOD").as_deref(), Some("AES-128"));
        assert_eq!(hls_attr(&attrs, "uri").as_deref(), Some("https://k/x.key"));
        assert_eq!(hls_attr(&attrs, "iv").as_deref(), Some("0x1234"));
        // Key policy: none/plain ok; SAMPLE-AES rejected; rotation (P3)
        // yields a per-segment schedule instead of an error.
        let plain = hls_key_schedule("#EXTM3U\n#EXTINF:6,\ns.ts\n", "https://h/pl.m3u8").unwrap();
        assert_eq!(plain.len(), 1);
        assert!(plain[0].is_none());
        let aes = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\",IV=0xAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n#EXTINF:6,\ns.ts\n";
        let sched = hls_key_schedule(aes, "https://h/pl.m3u8").unwrap();
        assert_eq!(sched.len(), 1);
        let slot = sched[0].clone().expect("key");
        assert_eq!(slot.uri, "https://h/k");
        assert_eq!(slot.iv_hex.as_deref(), Some("0xAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA"));
        // Key change mid-playlist: segments before/after differ (rotation).
        let rot = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"a\"\n#EXTINF:6,\ns0.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"b\"\n#EXTINF:6,\ns1.ts\n#EXT-X-ENDLIST\n";
        let rsched = hls_key_schedule(rot, "https://h/pl.m3u8").unwrap();
        assert_eq!(rsched.len(), 2);
        assert_eq!(rsched[0].as_ref().unwrap().uri, "https://h/a");
        assert_eq!(rsched[1].as_ref().unwrap().uri, "https://h/b");
        // METHOD=NONE clears back to plain.
        let none = "#EXTM3U\n#EXT-X-KEY:METHOD=AES-128,URI=\"a\"\n#EXTINF:6,\ns0.ts\n#EXT-X-KEY:METHOD=NONE\n#EXTINF:6,\ns1.ts\n";
        let nsched = hls_key_schedule(none, "https://h/pl.m3u8").unwrap();
        assert!(nsched[0].is_some());
        assert!(nsched[1].is_none());
        assert!(hls_key_schedule("#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"k\"", "https://h/x").is_err());
        assert!(hls_key_schedule("#EXT-X-KEY:METHOD=AES-128", "https://h/x").is_err());
        // EXT-X-MAP init sections.
        let map = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6,\ns0.ts\n";
        assert_eq!(
            hls_map_init(map, "https://h/v/pl.m3u8").unwrap().as_deref(),
            Some("https://h/v/init.mp4")
        );
        assert!(hls_map_init("#EXTM3U\n#EXTINF:6,\ns0.ts\n", "https://h/x").unwrap().is_none());
        assert!(hls_map_init("#EXT-X-MAP:URI=\"i.mp4\",BYTERANGE=\"16@0\"", "https://h/x").is_err());
        // IV forms: explicit hex, else sequence-based.
        assert_eq!(parse_hex_iv("0x00000000000000000000000000000001"), Some(1u128.to_be_bytes()));
        assert_eq!(parse_hex_iv("short"), None);
        // ISO durations + counts.
        assert_eq!(parse_pt_duration("PT1H2M3.5S"), Some(3723.5));
        assert_eq!(parse_pt_duration("PT60S"), Some(60.0));
        assert_eq!(parse_pt_duration("nope"), None);
        assert_eq!(dash_seg_count(Some(60.0), 6.0), Some(10));
        assert_eq!(dash_seg_count(Some(61.0), 6.0), Some(11));
        assert_eq!(dash_seg_count(None, 6.0), None);
        assert_eq!(dash_seg_count(Some(60.0), 0.0), None);
        assert_eq!(dash_expand("seg-$Number$.m4s", 7, "v1", 8000), "seg-7.m4s");
        assert_eq!(dash_expand("seg-$Number%05d$.m4s", 7, "v1", 8000), "seg-00007.m4s");
        assert_eq!(dash_expand("$RepresentationID$/$Bandwidth$/s.m4s", 1, "vid", 8000), "vid/8000/s.m4s");
        // $Time$ timelines and escaped query strings.
        assert_eq!(dash_expand_at("v/$Time$.m4s", 3, "v1", 8000, Some(540000)), "v/540000.m4s");
        assert_eq!(dash_expand_at("v/$Time%010d$.m4s", 3, "v1", 8000, Some(42)), "v/0000000042.m4s");
        assert_eq!(xml_attr(r#"<SegmentTemplate media="s-$Number$.m4s?a=1&amp;b=2">"#, "media").as_deref(), Some("s-$Number$.m4s?a=1&b=2"));
        // MPD structure parse.
        let mpd = r#"<?xml version="1.0"?><MPD mediaPresentationDuration="PT60S" type="static"><Period><AdaptationSet mimeType="video/mp4"><SegmentTemplate timescale="30" duration="180" startNumber="1" media="v-$Number$.m4s" initialization="v-init.mp4"/><Representation id="v1" bandwidth="5000000" width="1920" height="1080" codecs="avc1.640028"></Representation></AdaptationSet><AdaptationSet mimeType="audio/mp4"><SegmentTemplate timescale="44" duration="100" media="a-$Number$.m4s" initialization="a-init.mp4"/><Representation id="a1" bandwidth="128000" codecs="mp4a.40.2"></Representation></AdaptationSet></Period></MPD>"#;
        let (vv, aa) = parse_mpd(mpd).expect("mpd");
        assert_eq!(vv.len(), 1);
        assert_eq!(aa.len(), 1);
        assert_eq!(vv[0].width, 1920);
        assert_eq!(vv[0].seg_media.as_deref(), Some("v-$Number$.m4s"));
        assert_eq!(vv[0].seg_init.as_deref(), Some("v-init.mp4"));
        assert_eq!(vv[0].seg_dur_secs, Some(6.0));
        assert_eq!(dash_seg_count(Some(60.0), vv[0].seg_dur_secs.unwrap()), Some(10));
        assert!(parse_mpd("<MPD></MPD>").is_err());
        let drm = mpd.replace("<Period>", "<Period><AdaptationSet><ContentProtection/></AdaptationSet>");
        let _ = drm;
    }

    #[test]
    fn dash_timeline() {
        let times = |tl: &str, ts: f64, dur: Option<f64>| timeline_times(&format!("<SegmentTimeline>{tl}</SegmentTimeline>"), ts, dur);
        assert_eq!(times(r#"<S t="1000" d="6" r="2" />"#, 1.0, None).unwrap(), Some(vec![1000, 1006, 1012]));
        assert_eq!(times(r#"<S t="0" d="6" /><S t="6" d="6" r="1" />"#, 1.0, None).unwrap(), Some(vec![0, 6, 12]));
        // No timeline: None (duration math fallback).
        assert_eq!(timeline_times("<SegmentTemplate duration=\"6\" />", 1.0, None).unwrap(), None);
        // A gap, and durations that vary (audio's do): each piece's own time.
        assert_eq!(times(r#"<S t="0" d="6" /><S t="12" d="6" /><S d="4" r="1"/>"#, 1.0, None).unwrap(), Some(vec![0, 12, 18, 22]));
        assert_eq!(times("<S\n t=\"0\" d=\"440320\"/><S d=\"441344\" r=\"3\"/>", 44100.0, None).unwrap().unwrap().len(), 5);
        // Open repeat: to the next entry, else to the period's end (60 s of 6 s).
        assert_eq!(times(r#"<S t="0" d="6" r="-1" />"#, 1.0, Some(60.0)).unwrap().unwrap().len(), 10);
        assert_eq!(times(r#"<S t="0" d="6" r="-1" /><S t="18" d="5"/>"#, 1.0, None).unwrap(), Some(vec![0, 6, 12, 18]));
        // Open repeat without period: loud error.
        assert!(times(r#"<S t="0" d="6" r="-1" />"#, 1.0, None).is_err());
        // A long film in short pieces fits; an endless list does not.
        assert_eq!(times(r#"<S t="0" d="1" r="5000" />"#, 1.0, None).unwrap().unwrap().len(), 5001);
        assert_eq!(times(r#"<S t="0" d="1" r="90000" />"#, 1.0, None).unwrap(), None);
        // End-to-end: rep carries the timeline count over duration math.
        let mpd = r#"<?xml version="1.0"?><MPD type="static"><Period><AdaptationSet mimeType="video/mp4"><SegmentTemplate timescale="1" startNumber="1" media="s-$Number$.m4s"/><SegmentTimeline><S t="0" d="6" r="2" /></SegmentTimeline><Representation id="v1" bandwidth="1000" width="640" height="360" codecs="avc1.64001e"></Representation></AdaptationSet></Period></MPD>"#;
        let (vv, _) = parse_mpd(mpd).expect("timeline mpd");
        assert_eq!(vv[0].timeline, Some(vec![0, 6, 12]));
        // Addresses under the manifest's, the period's and the track's BaseURL.
        let mpd = r#"<MPD type="static"><BaseURL>https://cdn.example/v/</BaseURL><Period><BaseURL>one/</BaseURL><AdaptationSet mimeType="video/mp4"><SegmentTemplate duration="6" media="s-$Number$.m4s"/><Representation id="a" bandwidth="1"><BaseURL>hd/</BaseURL></Representation><Representation id="b" bandwidth="2"></Representation></AdaptationSet></Period><Period><AdaptationSet mimeType="audio/mp4"><Representation id="c" bandwidth="1"><BaseURL>/a.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>"#;
        let (vv, aa) = parse_mpd(mpd).expect("based mpd");
        let at = "https://site.example/x/list.mpd";
        assert_eq!((vv[0].base(at), vv[1].base(at)), ("https://cdn.example/v/one/hd/".into(), "https://cdn.example/v/one/".into()));
        assert_eq!(aa[0].base(at), "https://cdn.example/a.mp4");
    }

    #[test]
    fn helper_versions_compare_as_release_numbers() {
        assert!(version_older("2026.08.19", "2026.10.07"));
        assert!(version_older("2026.08.19", "2026.08.19.1"));
        assert!(!version_older("2026.10.07", "2026.08.19"));
        assert!(!version_older("2026.08.19", "2026.08.19"));
        assert!(version_older("6.0", "b6.1.1"));
        assert!(!version_older("9.0.2-full_build-www.gyan.dev", "b6.1.1"));
        assert!(!version_older("unknown", "2026.10.07"));
        assert!(!version_older("2026.08.19", "nightly"));
    }

    #[test]
    fn opaque_manifests_are_recognized_by_content() {
        assert_eq!(manifest_kind_of(b"\xef\xbb\xbf#EXTM3U\n#EXTINF:4,\ns.ts"), Some(ManifestKind::Hls));
        assert_eq!(manifest_kind_of(b"<?xml version=\"1.0\"?>\n<MPD xmlns=\"urn:mpeg:dash:schema:mpd:2011\">"), Some(ManifestKind::Dash));
        assert_eq!(manifest_kind_of(b"<!doctype html><title>x</title>"), None);
        assert_eq!(manifest_kind_of(b"\x00\x00\x00\x20ftypisom"), None);
        assert!(opaque_manifest_type(None));
        assert!(opaque_manifest_type(Some("text/plain; charset=utf-8")));
        assert!(opaque_manifest_type(Some("application/octet-stream")));
        assert!(!opaque_manifest_type(Some("video/mp4")));
        assert!(!opaque_manifest_type(Some("text/html")));
    }

    #[test]
    fn captured_headers_stay_on_their_site() {
        assert_eq!(site_of_url("https://a.b.example.com/x").as_deref(), Some("example.com"));
        assert_eq!(site_of_url("https://cdn.example.co.uk/x").as_deref(), Some("example.co.uk"));
        assert_eq!(site_of_url("http://127.0.0.1:8080/x").as_deref(), Some("127.0.0.1"));
        // Shared hosting: one customer's subdomain is not another's site.
        assert_eq!(site_of_url("https://d111.cloudfront.net/a").as_deref(), Some("d111.cloudfront.net"));
        assert_ne!(site_of_url("https://d111.cloudfront.net/a"), site_of_url("https://d222.cloudfront.net/a"));
        let map = std::collections::BTreeMap::from([
            ("Authorization".to_string(), "Bearer t".to_string()),
            ("x-token".to_string(), "1".to_string()),
            ("range".to_string(), "bytes=0-".to_string()),
        ]);
        let opts = EngineOpts {
            captured_headers: CapturedHeaders::for_url("https://media.example.com/m/master", &map),
            ..EngineOpts::default()
        };
        let client = opts.build_client().unwrap();
        let same = opts.get(&client, "https://seg.example.com/s0.ts").build().unwrap();
        assert_eq!(same.headers().get("authorization").unwrap(), "Bearer t");
        assert_eq!(same.headers().get("x-token").unwrap(), "1");
        assert!(same.headers().get("range").is_none());
        let other = opts.get(&client, "https://ads.other.net/s0.ts").build().unwrap();
        assert!(other.headers().get("authorization").is_none());
        assert!(!CapturedHeaders::for_url("https://h.example/x", &std::collections::BTreeMap::new()).applies_to("https://h.example/x"));
    }

    #[test]
    fn hls_helpers() {
        // playlists recognised, mpd rejected from generic resolve
        assert!(is_playlist_url("https://cdn.example/v/playlist.m3u8?x=1"));
        assert!(is_playlist_url("https://cdn.example/v/manifest.mpd"));
        assert!(!is_playlist_url("https://cdn.example/v/clip.mp4"));
        assert!(has_direct_ext("https://cdn.example/a/b.mp4?token=1"));
        assert!(!has_direct_ext("https://cdn.example/a/playlist.m3u8"));
        // master variant pick: highest bandwidth wins
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1920x1080\nhi.m3u8\n";
        assert_eq!(
            hls_pick_variant(master, "https://cdn.example/v/master.m3u8").as_deref(),
            Some("https://cdn.example/v/hi.m3u8")
        );
        assert_eq!(hls_pick_variant("#EXTM3U\n#EXT-X-TARGETDURATION:6\n", "https://h/x.m3u8"), None);
        // media segments: comments skipped, relative resolved
        let media = "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXTINF:6.0,\nseg0.ts\n#EXTINF:6.0,\nhttps://other.example/s1.ts\n#EXT-X-ENDLIST\n";
        assert_eq!(
            hls_segments(media, "https://cdn.example/v/pl.m3u8"),
            vec![
                "https://cdn.example/v/seg0.ts".to_string(),
                "https://other.example/s1.ts".to_string()
            ]
        );
        // ld+json embedUrl accepted, playlists skipped
        let ld = r#"<html><head><title>T</title><script type="application/ld+json">{"@type":"VideoObject","embedUrl":"https://cdn.example/e/v.mp4"}</script></head></html>"#;
        let hit = resolve_generic(ld, "https://example.com/p").expect("ld+json");
        assert_eq!(hit.0, "https://cdn.example/e/v.mp4");
        let pl = r#"<html><head><meta property="og:video" content="https://cdn.example/v/pl.m3u8"></head></html>"#;
        assert_eq!(resolve_generic(pl, "https://example.com/p"), None);
    }

    #[test]
    fn aes_roundtrip() {
        let key = [0x0Bu8; 16];
        let iv = 7u128.to_be_bytes();
        let plain: Vec<u8> = (0..256).map(|i| (i % 251) as u8).collect();
        let enc = aes_cbc_encrypt_test(&plain, &key, &iv);
        assert_eq!(enc.len(), plain.len() + 16, "aligned input gets a full padding block");
        assert_ne!(&enc[..plain.len()], &plain[..]);
        let dec = aes128_cbc_decrypt(&enc, &key, &iv).expect("decrypt");
        assert_eq!(dec, plain, "PKCS7 padding is removed");
        let short: Vec<u8> = (0..250).map(|i| i as u8).collect();
        assert_eq!(aes128_cbc_decrypt(&aes_cbc_encrypt_test(&short, &key, &iv), &key, &iv).unwrap(), short);
        assert!(aes128_cbc_decrypt(&enc[..enc.len() - 1], &key, &iv).is_err());
        assert!(aes128_cbc_decrypt(&enc, &[0u8; 16], &iv).is_ok()); // wrong key still yields blocks
    }

    #[tokio::test]
    async fn limiter_and_checksum() {
        // Unlimited limiter never waits.
        let free = RateLimiter::new(0);
        free.consume(1_000_000).await;
        // Scheduler override: global atomic wins over the fixed cap.
        let g = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(u64::MAX));
        let lim = RateLimiter::new(1000).with_global(Some(g.clone()));
        assert_eq!(lim.effective_limit(), 1000);
        g.store(100, Ordering::SeqCst);
        assert_eq!(lim.effective_limit(), 100);
        g.store(0, Ordering::SeqCst);
        assert_eq!(lim.effective_limit(), 0);
        lim.consume(10).await; // unlimited under override: returns fast
        // Empty checksum request is a no-op.
        let dir = std::env::temp_dir();
        let p = dir.join("download_craft_checksum_test.bin");
        std::fs::write(&p, b"abc").unwrap();
        verify_checksum(&p, "").await.unwrap();
        // Known SHA-256 of "abc".
        verify_checksum(
            &p,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        )
        .await
        .unwrap();
        assert!(verify_checksum(&p, &"0".repeat(64)).await.is_err());
        assert!(verify_checksum(&p, "not-hex").await.is_err());
        let _ = std::fs::remove_file(&p);
    }

    /// Minimal in-process HTTP/1.1 fixture (localhost only): serves a
    /// deterministic body with Range support, a redirect, a Range-ignoring
    /// endpoint, and a flaky endpoint that fails its first requests.
    /// Exercises the real engine over real sockets — no external network.
    /// Extra: HLS playlists/segments (plain + AES-128) and DASH manifests.
    /// Encrypts like real HLS packagers: PKCS7-padded (a full block when the
    /// input is already aligned), as RFC 8216 requires.
    fn aes_cbc_encrypt_test(plain: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Vec<u8> {
        let pad = 16 - plain.len() % 16;
        let mut padded = plain.to_vec();
        padded.extend(std::iter::repeat_n(pad as u8, pad));
        crate::aes128::cbc_encrypt(key, iv, &padded)
    }

    async fn serve_conn(
        mut s: tokio::net::TcpStream,
        body: std::sync::Arc<Vec<u8>>,
        flaky_hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        fb_hits: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    ) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let mut raw = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            match s.read(&mut chunk).await {
                Ok(0) => break,
                Ok(n) => {
                    raw.extend_from_slice(&chunk[..n]);
                    if raw.len() > 1_000_000
                        || raw.windows(4).any(|w| w == b"\r\n\r\n")
                    {
                        break;
                    }
                }
                Err(_) => break,
            }
        }
        let head = String::from_utf8_lossy(&raw).into_owned();
        let mut lines = head.lines();
        let rl = lines.next().unwrap_or("").to_string();
        let mut it = rl.split_whitespace();
        let method = it.next().unwrap_or("").to_string();
        let path = it.next().unwrap_or("/").to_string();
        let mut range: Option<(u64, u64)> = None;
        for l in lines {
            if l.trim().is_empty() {
                break;
            }
            if let Some((k, v)) = l.split_once(':') {
                if k.trim().eq_ignore_ascii_case("range") {
                    let v = v.trim().strip_prefix("bytes=").unwrap_or("").trim();
                    if let Some((a, b)) = v.split_once('-') {
                        if let Ok(start) = a.trim().parse::<u64>() {
                            let end = b.trim().parse::<u64>().unwrap_or(u64::MAX);
                            range = Some((start, end));
                        }
                    }
                }
            }
        }
        let is_head = method.eq_ignore_ascii_case("HEAD");
        // Text responses served immediately (playlists, manifests).
        let text_resp: Option<(&str, String)> = match path.as_str() {
            "/hls/pl.m3u8" => Some((
                "application/vnd.apple.mpegurl",
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nlo.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5000000\nhi.m3u8\n".to_string(),
            )),
            // Opaque manifest: extensionless URL, generic type (deep detection).
            "/hls/opaque" => Some((
                "text/plain",
                "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000\nlo.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=5000000\nhi.m3u8\n".to_string(),
            )),
            "/hls/lo.m3u8" | "/hls/hi.m3u8" => Some((
                "application/vnd.apple.mpegurl",
                "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:6.0,\ns0.ts\n#EXTINF:6.0,\ns1.ts\n#EXTINF:6.0,\ns2.ts\n#EXT-X-ENDLIST\n".to_string(),
            )),
            "/hls-enc/pl.m3u8" => Some((
                "application/vnd.apple.mpegurl",
                "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-KEY:METHOD=AES-128,URI=\"key\"\n#EXTINF:6.0,\ns0.ts\n#EXTINF:6.0,\ns1.ts\n#EXTINF:6.0,\ns2.ts\n#EXT-X-ENDLIST\n".to_string(),
            )),
            "/hls-rot/pl.m3u8" => Some((
                "application/vnd.apple.mpegurl",
                "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-KEY:METHOD=AES-128,URI=\"k1\"\n#EXTINF:6.0,\ns0.ts\n#EXTINF:6.0,\ns1.ts\n#EXT-X-KEY:METHOD=AES-128,URI=\"k2\",IV=0xAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA\n#EXTINF:6.0,\ns2.ts\n#EXT-X-ENDLIST\n".to_string(),
            )),
            "/hls-map/pl.m3u8" => Some((
                "application/vnd.apple.mpegurl",
                "#EXTM3U\n#EXT-X-TARGETDURATION:6\n#EXT-X-MEDIA-SEQUENCE:0\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:6.0,\ns0.ts\n#EXTINF:6.0,\ns1.ts\n#EXT-X-ENDLIST\n".to_string(),
            )),
            "/dash/vonly.mpd" => Some((
                "application/dash+xml",
                "<?xml version=\"1.0\"?><MPD mediaPresentationDuration=\"PT18S\" type=\"static\"><Period><AdaptationSet mimeType=\"video/mp4\"><Representation id=\"v1\" bandwidth=\"1000000\" width=\"640\" height=\"360\" codecs=\"avc1.64001e\"><BaseURL>v.mp4</BaseURL></Representation></AdaptationSet></Period></MPD>".to_string(),
            )),
            "/dash/both.mpd" => Some((
                "application/dash+xml",
                "<?xml version=\"1.0\"?><MPD mediaPresentationDuration=\"PT18S\" type=\"static\"><Period><AdaptationSet mimeType=\"video/mp4\"><Representation id=\"v1\" bandwidth=\"1000000\" width=\"640\" height=\"360\" codecs=\"avc1.64001e\"><BaseURL>v.mp4</BaseURL></Representation></AdaptationSet><AdaptationSet mimeType=\"audio/mp4\"><Representation id=\"a1\" bandwidth=\"128000\" codecs=\"mp4a.40.2\"><BaseURL>a.m4a</BaseURL></Representation></AdaptationSet></Period></MPD>".to_string(),
            )),
            "/dash/tpl.mpd" => Some((
                "application/dash+xml",
                "<?xml version=\"1.0\"?><MPD mediaPresentationDuration=\"PT18S\" type=\"static\"><Period><AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate timescale=\"1\" duration=\"6\" startNumber=\"1\" media=\"seg-$Number$.m4s\" initialization=\"init.mp4\"/><Representation id=\"v1\" bandwidth=\"1000000\" width=\"640\" height=\"360\" codecs=\"avc1.64001e\"></Representation></AdaptationSet></Period></MPD>".to_string(),
            )),
            "/dash/tl.mpd" => Some((
                "application/dash+xml",
                "<?xml version=\"1.0\"?><MPD type=\"static\"><Period><AdaptationSet mimeType=\"video/mp4\"><SegmentTemplate timescale=\"1\" startNumber=\"1\" media=\"seg-$Number$.m4s\" initialization=\"init.mp4\"/><SegmentTimeline><S t=\"0\" d=\"6\" r=\"2\" /></SegmentTimeline><Representation id=\"v1\" bandwidth=\"1000000\" width=\"640\" height=\"360\" codecs=\"avc1.64001e\"></Representation></AdaptationSet></Period></MPD>".to_string(),
            )),
            _ => None,
        };
        if let Some((ct, t)) = text_resp {
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {ct}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                t.len()
            );
            let _ = s.write_all(resp.as_bytes()).await;
            if !is_head {
                let _ = s.write_all(t.as_bytes()).await;
            }
            let _ = s.flush().await;
            return;
        }
        // Facebook-CDN simulations (clean-but-early closes, like fbcdn):
        // /fbcut honors Range but cuts every connection after 64 KiB while
        // advertising the full window (headers promise, body stops).
        // /fbempty answers ranges with an empty 200 (`got 0 of …`).
        // /fbexpire serves twice, then 403s (signed-URL expiry mid-file).
        // /fb200cut ignores Range (full 200) but cuts every body at 64 KiB.
        const FB_CUT: usize = 64 * 1024;
        let fb_path = path.trim_start_matches('/');
        let fb_mode = ["fbcut", "fbempty", "fbexpire", "fb200cut"]
            .iter()
            .find(|m| fb_path == **m)
            .copied();
        // Strict googlevideo-style edge: HEAD, open-ended, and >2 MiB
        // ranges 403 (verified live); small bounded ranges serve 206.
        if fb_path == "strict" {
            const STRICT_MAX: u64 = 2 * 1024 * 1024;
            let bad = match range {
                None => true, // plain/HEAD without Range
                Some((s, e)) => e == u64::MAX || e.saturating_sub(s).saturating_add(1) > STRICT_MAX,
            };
            if bad {
                let r = "HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.flush().await;
                return;
            }
            let len = body.len() as u64;
            let (start, end) = range.unwrap();
            let end = end.min(len.saturating_sub(1));
            if start >= len {
                let r = format!("HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.flush().await;
                return;
            }
            let payload = &body[start as usize..=end as usize];
            let r = format!("HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", payload.len());
            let _ = s.write_all(r.as_bytes()).await;
            if !is_head {
                let _ = s.write_all(payload).await;
            }
            let _ = s.flush().await;
            return;
        }
        if let Some(mode) = fb_mode {
            let n = fb_hits.fetch_add(1, Ordering::SeqCst);
            if mode == "fbexpire" && n >= 2 {
                let r = "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.flush().await;
                return;
            }
            if mode == "fbempty" {
                let r = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.flush().await;
                return;
            }
            let len = body.len() as u64;
            if mode == "fb200cut" {
                // Range ignored: whole body promised, cut early.
                let cut = (FB_CUT as u64).min(len);
                let r = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {len}\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.write_all(&body[..cut as usize]).await;
                let _ = s.flush().await;
                return;
            }
            // fbcut / fbexpire-early: honor the range, then cut the body.
            let (start, end) = range.unwrap_or((0, len.saturating_sub(1)));
            let end = end.min(len.saturating_sub(1));
            if start >= len {
                let r = format!(
                    "HTTP/1.1 416 Range Not Satisfiable\r\nContent-Range: bytes */{len}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                let _ = s.write_all(r.as_bytes()).await;
                let _ = s.flush().await;
                return;
            }
            let window = &body[start as usize..=end as usize];
            let cut = window.len().min(FB_CUT);
            let r = format!(
                "HTTP/1.1 206 Partial Content\r\nContent-Type: application/octet-stream\r\nAccept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                window.len()
            );
            let _ = s.write_all(r.as_bytes()).await;
            if !is_head {
                let _ = s.write_all(&window[..cut]).await;
            }
            let _ = s.flush().await;
            return;
        }
        if path == "/hls-enc/key" {
            let key = [0x0Bu8; 16];
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 16\r\nConnection: close\r\n\r\n";
            let _ = s.write_all(resp.as_bytes()).await;
            if !is_head {
                let _ = s.write_all(&key).await;
            }
            let _ = s.flush().await;
            return;
        }
        // Rotating keys (P3): k1 serves segments 0-1 (sequence IVs), k2
        // serves segment 2 (explicit IV in the playlist).
        if path == "/hls-rot/k1" || path == "/hls-rot/k2" {
            let key = if path.ends_with("k1") { [0x0Au8; 16] } else { [0x0Bu8; 16] };
            let resp = "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: 16\r\nConnection: close\r\n\r\n";
            let _ = s.write_all(resp.as_bytes()).await;
            if !is_head {
                let _ = s.write_all(&key).await;
            }
            let _ = s.flush().await;
            return;
        }
        // Binary payload override for segment/media paths (else full body).
        let third = body.len() / 3;
        let seg_bin: Option<Vec<u8>> = (|| {
            if let Some(n) = path
                .strip_prefix("/hls/s")
                .and_then(|s| s.strip_suffix(".ts"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                if n < 3 {
                    return Some(body[n * third..(n + 1) * third].to_vec());
                }
            }
            if let Some(n) = path
                .strip_prefix("/hls-enc/s")
                .and_then(|s| s.strip_suffix(".ts"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                if n < 3 {
                    let plain = &body[n * third..(n + 1) * third];
                    return Some(aes_cbc_encrypt_test(plain, &[0x0Bu8; 16], &(n as u128).to_be_bytes()));
                }
            }
            // Rotating-key segments (P3): s0/s1 under k1 (sequence IVs),
            // s2 under k2 (the playlist's explicit IV).
            if let Some(n) = path
                .strip_prefix("/hls-rot/s")
                .and_then(|s| s.strip_suffix(".ts"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                if n < 3 {
                    let plain = &body[n * third..(n + 1) * third];
                    if n < 2 {
                        return Some(aes_cbc_encrypt_test(plain, &[0x0Au8; 16], &(n as u128).to_be_bytes()));
                    }
                    return Some(aes_cbc_encrypt_test(plain, &[0x0Bu8; 16], &[0xAAu8; 16]));
                }
            }
            // EXT-X-MAP playlist (P3): plaintext segments + fixed init.
            if let Some(n) = path
                .strip_prefix("/hls-map/s")
                .and_then(|s| s.strip_suffix(".ts"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                if n < 2 {
                    return Some(body[n * third..(n + 1) * third].to_vec());
                }
            }
            if path == "/hls-map/init.mp4" {
                return Some(b"HLSMAPINIT".to_vec());
            }
            if path == "/dash/v.mp4" {
                return Some(body[..body.len() / 2].to_vec());
            }
            if path == "/dash/a.m4a" {
                return Some(body[body.len() / 2..].to_vec());
            }
            // Templated DASH segments: thirds prove ordered assembly, and a
            // fixed init marker proves headers lead the stream.
            if let Some(n) = path
                .strip_prefix("/dash/seg-")
                .and_then(|s| s.strip_suffix(".m4s"))
                .and_then(|s| s.parse::<usize>().ok())
            {
                if (1..=3).contains(&n) {
                    let i = n - 1;
                    return Some(body[i * third..(i + 1) * third].to_vec());
                }
            }
            if path == "/dash/init.mp4" {
                return Some(b"DASHINIT".to_vec());
            }
            None
        })();
        let body: &[u8] = seg_bin.as_deref().unwrap_or(&body);
        let len = body.len() as u64;
        // (status, extra headers, payload range)
        let (status, extra, payload): (&str, String, &[u8]) = if path == "/redirect" {
            ("HTTP/1.1 302 Found", "Location: /file\r\n".to_string(), &[])
        } else if path == "/flaky"
            && flaky_hits.fetch_add(1, Ordering::SeqCst) < 3
        {
            // Fail the probe HEAD + probe fallback + first GET: the engine
            // must retry the single stream and still finish.
            ("HTTP/1.1 500 Internal Server Error", String::new(), &[])
        } else if path == "/norange" {
            ("HTTP/1.1 200 OK", "Accept-Ranges: none\r\n".to_string(), &body[..])
        } else if path == "/forbidden" {
            // Permanent refusal: engine must fail fast with guidance.
            ("HTTP/1.1 403 Forbidden", String::new(), &[])
        } else if let Some((start, end)) = range {
            let end = end.min(len.saturating_sub(1));
            if start >= len {
                (
                    "HTTP/1.1 416 Range Not Satisfiable",
                    format!("Content-Range: bytes */{len}\r\n"),
                    &[],
                )
            } else {
                (
                    "HTTP/1.1 206 Partial Content",
                    format!(
                        "Accept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\n"
                    ),
                    &body[start as usize..=end as usize],
                )
            }
        } else {
            (
                "HTTP/1.1 200 OK",
                "Accept-Ranges: bytes\r\n".to_string(),
                &body[..],
            )
        };
        let mut resp = format!(
            "{status}\r\nContent-Type: application/octet-stream\r\n{extra}"
        );
        // Error responses carry no Content-Length so the probe learns nothing.
        if !status.contains(" 500 ") {
            resp.push_str(&format!("Content-Length: {}\r\n", payload.len()));
        }
        resp.push_str("Connection: close\r\n\r\n");
        let _ = s.write_all(resp.as_bytes()).await;
        if !is_head && !payload.is_empty() {
            let _ = s.write_all(payload).await;
        }
        let _ = s.flush().await;
    }

    fn matrix_opts() -> EngineOpts {
        EngineOpts {
            user_agent: "idm-test/1".to_string(),
            timeout_secs: 15,
            max_retries: 4,
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn facebook_cdn_matrix() {
        // Simulates the fbcdn failure modes from the field: mid-range cuts,
        // empty ranges, mid-file expiry, and range-ignoring servers — over
        // real sockets, asserting the engine finishes, fails fast, or fails
        // honestly (never a truncated file masquerading as success).
        use std::sync::atomic::AtomicUsize;
        const LEN: usize = 300 * 1024; // < 1 MiB chunk: resume aggregation
        let body: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
        let want = body.clone();
        let body = std::sync::Arc::new(body);
        let flaky_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let fb_hits = std::sync::Arc::new(AtomicUsize::new(0));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fb fixture");
        let addr = listener.local_addr().expect("fb fixture addr");
        let fb_h = fb_hits.clone();
        let srv = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((s, _)) => {
                        let b = body.clone();
                        let f = flaky_hits.clone();
                        let h = fb_h.clone();
                        tokio::spawn(async move { serve_conn(s, b, f, h).await });
                    }
                    Err(_) => break,
                }
            }
        });
        let base = format!("http://{addr}");
        let dir =
            std::env::temp_dir().join(format!("dc_fb_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let opts = || EngineOpts {
            user_agent: "idm-test/1".to_string(),
            timeout_secs: 5,
            max_retries: 2, // keep the suite fast; policy is what matters
            ..Default::default()
        };
        let client = opts().build_client().unwrap();

        // 1. Range probe semantics: 206 → total, 200 → none, 403 → dead.
        assert_eq!(
            probe_range_once(&client, &opts(), &format!("{base}/fbcut"), Some(LEN as u64)).await.ok(),
            Some(Some(LEN as u64))
        );
        assert_eq!(
            probe_range_once(&client, &opts(), &format!("{base}/fb200cut"), Some(LEN as u64)).await.ok(),
            Some(None)
        );
        assert!(
            probe_range_once(&client, &opts(), &format!("{base}/forbidden"), Some(LEN as u64))
                .await
                .is_err()
        );

        // 2. Cutter honors ranges but cuts every connection at 64 KiB:
        // chunked sequential ranges must still assemble the exact file.
        let dest = dir.join("fbcut.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        chunked_stream(
            &client,
            &opts(),
            &format!("{base}/fbcut"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect("chunked survives cuts");
        assert_eq!(std::fs::read(&dest).unwrap(), want);
        assert_eq!(shared.downloaded.load(Ordering::SeqCst), LEN as u64);

        // 3. Resume into chunked: stale prefix is continued, not rewritten.
        let dest = dir.join("fbresume.bin");
        std::fs::write(dest.with_extension("dcpart"), &want[..100 * 1024]).unwrap();
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        chunked_stream(
            &client,
            &opts(),
            &format!("{base}/fbcut"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect("chunked resume");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 4. Empty ranges fail loudly with cause — never a phantom file.
        let dest = dir.join("fbempty.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        let err = chunked_stream(
            &client,
            &opts(),
            &format!("{base}/fbempty"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect_err("empty ranges must fail");
        assert!(
            format!("{err:#}").contains("empty range"),
            "must name the cause, got: {err:#}"
        );
        assert!(!dest.exists(), "no truncated file may be finalized");

        // 5. Mid-file expiry: progress then 403 → "expired", not generic.
        // (Reset the fixture counter: earlier scenarios already spent it.)
        fb_hits.store(0, Ordering::SeqCst);
        let dest = dir.join("fbexpire.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        let err = chunked_stream(
            &client,
            &opts(),
            &format!("{base}/fbexpire"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect_err("expiry must fail");
        assert!(
            format!("{err:#}").contains("expired"),
            "must say expired, got: {err:#}"
        );

        // 6. Range-ignoring cutter: honest failure, no truncated success.
        let dest = dir.join("fb200cut.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        let err = chunked_stream(
            &client,
            &opts(),
            &format!("{base}/fb200cut"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect_err("range-hostile cutter must fail");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("tries:"),
            "must carry the attempt summary, got: {msg}"
        );
        assert!(!dest.exists(), "no truncated file may be finalized");

        // 7. End-to-end single stream through the cutter (unknown-total path).
        let dest = dir.join("fbsingle.bin");
        download(
            format!("{base}/fbcut"),
            dest.clone(),
            1,
            opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("single survives cuts");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        let _ = std::fs::remove_dir_all(&dir);
        srv.abort();
    }

    #[tokio::test]
    async fn strict_edge_matrix() {
        // googlevideo SABR-style edge (verified live): HEAD, open-ended,
        // and >2 MiB ranges 403; small bounded ranges serve 206. Chunked
        // sequential ranges must complete; big single ranges must fail
        // loudly (this is why strict hosts route to chunked_stream).
        use std::sync::atomic::AtomicUsize;
        const LEN: usize = 5 * 1024 * 1024; // forces multiple 1 MiB chunks
        let body: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
        let want = body.clone();
        let body = std::sync::Arc::new(body);
        let flaky_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let fb_hits = std::sync::Arc::new(AtomicUsize::new(0));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind strict fixture");
        let addr = listener.local_addr().expect("strict fixture addr");
        let fb_h = fb_hits.clone();
        let srv = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((s, _)) => {
                        let b = body.clone();
                        let f = flaky_hits.clone();
                        let h = fb_h.clone();
                        tokio::spawn(async move { serve_conn(s, b, f, h).await });
                    }
                    Err(_) => break,
                }
            }
        });
        let base = format!("http://{addr}");
        let dir =
            std::env::temp_dir().join(format!("dc_strict_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let opts = || EngineOpts {
            user_agent: "idm-test/1".to_string(),
            timeout_secs: 5,
            max_retries: 2,
            ..Default::default()
        };
        let client = opts().build_client().unwrap();

        // 1. Small-range probe verifies liveness + total.
        assert_eq!(
            probe_range_once(&client, &opts(), &format!("{base}/strict"), Some(LEN as u64)).await.ok(),
            Some(Some(LEN as u64))
        );

        // 2. Chunked 1 MiB ranges complete byte-exact through the strict edge.
        let dest = dir.join("strict.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        chunked_stream(
            &client,
            &opts(),
            &format!("{base}/strict"),
            &dest,
            LEN as u64,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect("chunked survives strict edge");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 3. A 5 MiB single bounded range 403s immediately (final refusal —
        // by design it keeps its type for fallback routing, no summary).
        let dest = dir.join("strict-single.bin");
        let shared = Arc::new(SharedState::new());
        shared.total.store(LEN as u64, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        let err = single_stream(
            &client,
            &opts(),
            &format!("{base}/strict"),
            &dest,
            shared.clone(),
            std::sync::Arc::new(RateLimiter::new(0)),
        )
        .await
        .expect_err("5 MiB single range must 403");
        assert!(
            format!("{err:#}").contains("403"),
            "must name the refusal, got: {err:#}"
        );
        assert!(!dest.exists(), "no truncated file may be finalized");

        let _ = std::fs::remove_dir_all(&dir);
        srv.abort();
    }

    #[test]
    fn quality_selection() {
        assert_eq!(chrome_major("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36"), Some(126));
        assert_eq!(chrome_major("download_craft/0.7.0"), None);
        assert_eq!(chrome_major(""), None);
        assert_eq!(quality_cap("1080p"), Some(1080));
        assert_eq!(quality_cap("1080p60"), Some(1080));
        assert_eq!(quality_cap("720p"), Some(720));
        assert_eq!(quality_cap(" 480p "), Some(480));
        // The Facebook panel's own labels ("720p HD") and the extension's
        // ladder fallback ("1080p") must both parse to a cap, or the clicked
        // row is silently ignored and yt-dlp downloads "best" instead.
        assert_eq!(quality_cap("720p HD"), Some(720));
        assert_eq!(quality_cap("1080p HD"), Some(1080));
        assert_eq!(quality_cap(""), None);
        assert_eq!(quality_cap("HD"), None);
        assert_eq!(quality_cap("SD"), None);
        assert_eq!(quality_cap("100p"), None);
        assert_eq!(quality_cap("5000p"), None);
        // The selector keeps the cap and the muxed fallback, so a working
        // machine with ffmpeg still lands the merged 720p mp4 - and quality
        // leads, so a 720p pick can never fall back to a 360p mp4 stream.
        // (Live-checked against yt-dlp: 720p -> 398+140, 1080p -> 616+140,
        // 480p -> 397+140, every one at the asked height.)
        let f = ytdlp_format_with("720p", true);
        assert!(f.starts_with("bv*[height<=720]+ba[ext=m4a]"), "{f}");
        assert!(f.contains("b[height<=720]"), "{f}");
        assert_eq!(ytdlp_format_with("720p", false), "b[height<=720]/b");
        assert_eq!(ytdlp_format_with("", true), "bv*+ba[ext=m4a]/bv*+ba/b");
        assert_eq!(ytdlp_format_with("", false), "b");
        // Whatever this machine has, the string is one of the two strategies.
        let live = ytdlp_format("720p");
        assert!(
            live.starts_with("bv*[height<=720]+ba[ext=m4a]") || live == "b[height<=720]/b",
            "{live}"
        );
        // No cap: higher always wins.
        assert!(better_stream(&None, 360, None));
        assert!(better_stream(&Some((360, String::new())), 720, None));
        assert!(!better_stream(&Some((720, String::new())), 360, None));
        // Cap 720: highest at/below wins; above-cap fallback goes closest.
        assert!(better_stream(&Some((1080, String::new())), 720, Some(720)));
        assert!(better_stream(&Some((360, String::new())), 720, Some(720)));
        assert!(!better_stream(&Some((720, String::new())), 1080, Some(720)));
        assert!(better_stream(&Some((1440, String::new())), 1080, Some(720)));
        assert!(!better_stream(&Some((1080, String::new())), 1440, Some(720)));
    }

    #[test]
    fn adaptive_pair_selection() {
        let fmts = serde_json::json!([
            {"url": "https://x/v360", "mimeType": "video/mp4", "width": 640, "height": 360},
            {"url": "https://x/v720", "mimeType": "video/mp4", "width": 1280, "height": 720},
            {"url": "https://x/v1080", "mimeType": "video/mp4", "width": 1920, "height": 1080},
            {"url": "https://x/a-low", "mimeType": "audio/mp4", "bitrate": 64000},
            {"url": "https://x/a-high", "mimeType": "audio/mp4", "bitrate": 128000},
            {"mimeType": "video/mp4", "width": 1920, "height": 1080},
        ]);
        let arr = fmts.as_array().unwrap();
        // No cap: best video + best audio.
        let (s, v, a) = pick_adaptive_pair(arr, None).unwrap();
        assert_eq!((s, v.as_str(), a.as_str()), (1080, "https://x/v1080", "https://x/a-high"));
        // Cap 720: exact fit wins, audio still best.
        let (s, v, a) = pick_adaptive_pair(arr, Some(720)).unwrap();
        assert_eq!((s, v.as_str(), a.as_str()), (720, "https://x/v720", "https://x/a-high"));
        // Cap 480: highest at/below wins (360 here).
        let (s, v, _) = pick_adaptive_pair(arr, Some(480)).unwrap();
        assert_eq!((s, v.as_str()), (360, "https://x/v360"));
        // No direct video at all: no pair (ciphered-only needs deciphering).
        let novid = serde_json::json!([
            {"url": "https://x/a", "mimeType": "audio/mp4", "bitrate": 64000},
        ]);
        assert!(pick_adaptive_pair(novid.as_array().unwrap(), None).is_none());
        // No audio at all: no pair (nothing to merge with).
        let noaud = serde_json::json!([
            {"url": "https://x/v", "mimeType": "video/mp4", "width": 640, "height": 360},
        ]);
        assert!(pick_adaptive_pair(noaud.as_array().unwrap(), None).is_none());
    }

    #[tokio::test]
    async fn local_http_matrix() {
        use std::sync::atomic::AtomicUsize;
        const LEN: usize = 3 * 1024 * 1024; // >= 1 MiB forces segmented path
        let body: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
        let body = std::sync::Arc::new(body);
        let flaky_hits = std::sync::Arc::new(AtomicUsize::new(0));
        let fb_hits = std::sync::Arc::new(AtomicUsize::new(0));

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind fixture");
        let addr = listener.local_addr().expect("fixture addr");
        let srv = tokio::spawn(async move {
            loop {
                match listener.accept().await {
                    Ok((s, _)) => {
                        let b = body.clone();
                        let f = flaky_hits.clone();
                        let h = fb_hits.clone();
                        tokio::spawn(async move { serve_conn(s, b, f, h).await });
                    }
                    Err(_) => break,
                }
            }
        });
        let base = format!("http://{addr}");
        let dir =
            std::env::temp_dir().join(format!("dc_matrix_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();

        // 0. Error pages never poison totals: a 403 carrying
        // `Content-Length: 0` must probe as unknown (not total 0), or every
        // downstream check treats the file as already complete/empty.
        let pclient = matrix_opts().build_client().unwrap();
        let (t, r, _, _) = probe(&pclient, &matrix_opts(), &format!("{base}/forbidden")).await;
        assert_eq!((t, r), (None, false));
        let (t, r, _, _) = probe(&pclient, &matrix_opts(), &format!("{base}/file")).await;
        assert_eq!(t, Some(LEN as u64));
        assert!(r);

        // 1. Segmented multi-connection download, byte-exact.
        let dest = dir.join("seg.bin");
        let shared = Arc::new(SharedState::new());
        download(
            format!("{base}/file"),
            dest.clone(),
            4,
            matrix_opts(),
            shared.clone(),
        )
        .await
        .expect("segmented");
        let got = std::fs::read(&dest).unwrap();
        let want: Vec<u8> = (0..LEN).map(|i| (i % 251) as u8).collect();
        assert_eq!(got, want);
        assert_eq!(shared.downloaded.load(Ordering::SeqCst), LEN as u64);

        // 2. Resume: stale .dcpart prefix must be continued, not rewritten.
        let dest = dir.join("resume.bin");
        std::fs::write(dest.with_extension("dcpart"), &want[..100 * 1024]).unwrap();
        download(format!("{base}/file"), dest.clone(), 1, matrix_opts(), Arc::new(SharedState::new()))
            .await
            .expect("resume");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 3. Redirect is followed to the real file.
        let dest = dir.join("redir.bin");
        download(
            format!("{base}/redirect"),
            dest.clone(),
            1,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("redirect");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 4. Server ignoring Range with a stale part restarts cleanly.
        let dest = dir.join("norange.bin");
        std::fs::write(dest.with_extension("dcpart"), b"stale-partial").unwrap();
        download(
            format!("{base}/norange"),
            dest.clone(),
            1,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("norange restart");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 5. Flaky endpoint: probe + first GET fail, retry still finishes.
        let dest = dir.join("flaky.bin");
        download(
            format!("{base}/flaky"),
            dest.clone(),
            1,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("flaky retry");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 6. Hard 403: fail fast with an actionable message (no retry storm).
        let dest = dir.join("denied.bin");
        let err = download(
            format!("{base}/forbidden"),
            dest.clone(),
            4,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect_err("403 must fail");
        let msg = format!("{err:#}");
        assert!(
            msg.contains("403"),
            "refusal must name the status, got: {msg}"
        );
        assert!(is_final_http_error(&final_err("HTTP 403 Forbidden".into())));
        assert!(!is_final_http_error(&anyhow!("HTTP 403 Forbidden")));
        assert!(!is_final_http_error(&anyhow!("network: reset by peer")));
        assert!(is_googlevideo_url("https://r1---sn-abc.googlevideo.com/videoplayback?x=1"));
        assert!(!is_googlevideo_url("https://cdn.example/v.mp4"));
        assert!(is_youtube_page("https://www.youtube.com/watch?v=x"));
        assert!(is_youtube_page("https://youtu.be/x"));
        assert!(!is_youtube_page("https://vimeo.com/1"));

        // These assembly fixtures contain deterministic random bytes, not
        // playable media. Exercise the transfer/assembly layer directly;
        // completed-media validation has separate real-file regressions.
        // 7. HLS plain VOD: master → best variant → parallel segments → exact.
        let dest = dir.join("hls.bin");
        download_inner(
            format!("{base}/hls/pl.m3u8"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("hls vod");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 7b. Opaque HLS: text/plain at an extensionless URL is sniffed and
        // assembled as a stream, never saved as playlist text.
        let dest = dir.join("hlsopaque.bin");
        download_inner(
            format!("{base}/hls/opaque"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("opaque hls");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 8. HLS AES-128: key fetch + per-segment decrypt → exact.
        let dest = dir.join("hlsaes.bin");
        download_inner(
            format!("{base}/hls-enc/pl.m3u8"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("hls aes");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 8b. HLS key rotation (P3): s0/s1 under k1, s2 under k2+IV.
        let dest = dir.join("hlsrot.bin");
        download_inner(
            format!("{base}/hls-rot/pl.m3u8"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("hls rotation");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        // 8c. HLS EXT-X-MAP (P3): init section leads the assembled file.
        let dest = dir.join("hlsmap.bin");
        download_inner(
            format!("{base}/hls-map/pl.m3u8"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("hls map");
        let third = want.len() / 3;
        let mut want_map = b"HLSMAPINIT".to_vec();
        want_map.extend_from_slice(&want[..2 * third]);
        assert_eq!(std::fs::read(&dest).unwrap(), want_map);

        // 9. DASH video-only manifest → assembled track delivered.
        let dest = dir.join("dashv.bin");
        download_inner(
            format!("{base}/dash/vonly.mpd"),
            dest.clone(),
            4,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("dash video-only");
        assert_eq!(std::fs::read(&dest).unwrap(), want[..want.len() / 2]);

        // 9b. DASH SegmentTemplate (init + 3 media segments): parallel
        // fetch with strictly ordered assembly (init must lead).
        let dest = dir.join("dashtpl.bin");
        download_inner(
            format!("{base}/dash/tpl.mpd"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("dash template");
        let mut want_tpl = b"DASHINIT".to_vec();
        want_tpl.extend_from_slice(&want);
        assert_eq!(std::fs::read(&dest).unwrap(), want_tpl);

        // 9c. DASH SegmentTimeline (`r="2"` → 3 segments, no MPD duration):
        // count comes from the timeline, assembly identical to 9b.
        let dest = dir.join("dashtl.bin");
        download_inner(
            format!("{base}/dash/tl.mpd"),
            dest.clone(),
            6,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("dash timeline");
        assert_eq!(std::fs::read(&dest).unwrap(), want_tpl);

        // 10. DASH video+audio without ffmpeg → loud guidance, not garbage.
        let dest = dir.join("dashboth.bin");
        let err = download(
            format!("{base}/dash/both.mpd"),
            dest.clone(),
            4,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect_err("dash mux needs ffmpeg");
        assert!(
            format!("{err:#}").contains("ffmpeg"),
            "mux failure must name ffmpeg, got: {err:#}"
        );

        // 11. Adaptive pair, audio-less leg → direct delivery, exact.
        let dest = dir.join("pairv.bin");
        download_adaptive(
            format!("{base}/file"),
            None,
            dest.clone(),
            4,
            matrix_opts(),
            Arc::new(SharedState::new()),
        )
        .await
        .expect("adaptive video-only");
        assert_eq!(std::fs::read(&dest).unwrap(), want);

        srv.abort();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Live HLS: the recorder follows a playlist that grows, appends each new
    /// segment exactly once, stops at ENDLIST, and lands the bytes as `.ts`
    /// (the name the container really is).
    #[tokio::test]
    async fn live_hls_records_until_endlist() {
        use std::sync::atomic::AtomicUsize;
        let calls = std::sync::Arc::new(AtomicUsize::new(0));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind live fixture");
        let addr = listener.local_addr().expect("live fixture addr");
        let c = calls.clone();
        let srv = tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else {
                    break;
                };
                let c = c.clone();
                tokio::spawn(async move {
                    use tokio::io::{AsyncReadExt, AsyncWriteExt};
                    let mut buf = vec![0u8; 2048];
                    let n = s.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("/")
                        .trim_start_matches('/')
                        .to_string();
                    let (body, ctype) = if path.starts_with("live.m3u8") {
                        let call = c.fetch_add(1, Ordering::SeqCst);
                        let pl = if call == 0 {
                            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:0\n#EXTINF:2.0,\ns0.ts\n#EXTINF:2.0,\ns1.ts\n"
                        } else {
                            "#EXTM3U\n#EXT-X-VERSION:3\n#EXT-X-TARGETDURATION:2\n#EXT-X-MEDIA-SEQUENCE:2\n#EXTINF:2.0,\ns2.ts\n#EXTINF:2.0,\ns3.ts\n#EXT-X-ENDLIST\n"
                        };
                        (pl.as_bytes().to_vec(), "application/vnd.apple.mpegurl")
                    } else {
                        (
                            format!("SEG:{path};").into_bytes(),
                            "video/mp2t",
                        )
                    };
                    let head = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = s.write_all(head.as_bytes()).await;
                    let _ = s.write_all(&body).await;
                    let _ = s.flush().await;
                });
            }
        });

        let dir = std::env::temp_dir().join(format!("dc_live_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("stream.mp4");
        let shared = Arc::new(SharedState::new());
        let opts = EngineOpts {
            timeout_secs: 5,
            max_retries: 2,
            ..Default::default()
        };
        download_hls(
            &format!("http://{addr}/live.m3u8"),
            &dest,
            1,
            &opts,
            &shared,
        )
        .await
        .expect("live capture finishes on ENDLIST");

        assert!(shared.live.load(Ordering::SeqCst), "row must know it is live");
        // MPEG-TS bytes keep an honest extension, and the row follows it.
        let ts = dest.with_extension("ts");
        assert!(ts.is_file(), "expected {}", ts.display());
        assert!(!dest.exists(), "the .mp4 name must not lie");
        let got = String::from_utf8_lossy(&std::fs::read(&ts).unwrap()).to_string();
        assert_eq!(got, "SEG:s0.ts;SEG:s1.ts;SEG:s2.ts;SEG:s3.ts;");
        assert_eq!(
            mutex_guard(&shared.resolved_name).as_deref(),
            Some("stream.ts")
        );
        assert!(shared.has_total.load(Ordering::SeqCst));
        assert_eq!(
            shared.total.load(Ordering::SeqCst),
            std::fs::metadata(&ts).unwrap().len()
        );

        srv.abort();
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Live playlists refresh with the target duration, so the wait must be
    /// parsed from the tag and stay in a sane range.
    #[test]
    fn live_helpers() {
        assert_eq!(hls_target_duration("#EXT-X-TARGETDURATION:9\n"), 9);
        assert_eq!(hls_target_duration("#EXT-X-TARGETDURATION:2.0\n"), 2);
        assert_eq!(hls_target_duration("#EXTM3U\n"), 6);
        assert_eq!(host_of("https://www.Example.com:8443/a.m3u8"), "example.com");
        assert_eq!(host_of("not a url"), "");
    }

    /// Queue v2: "connections per server" is one process-wide allowance per
    /// host, so a burst of jobs aimed at the same server can never hold more
    /// sockets than the user allows — and another host is never blocked by it.
    #[tokio::test]
    async fn per_host_cap_limits_concurrency() {
        // 0 is the default and means "no extra cap": no permit at all.
        assert!(host_slot("https://capoff.test/a", 0).await.is_none());

        let held = host_slot("https://capone.test/a", 1)
            .await
            .expect("first connection takes the only slot");
        let blocked = tokio::time::timeout(
            std::time::Duration::from_millis(120),
            host_slot("https://capone.test/b", 1),
        )
        .await;
        assert!(blocked.is_err(), "a second connection must wait its turn");

        // Finishing the first hands the slot to the waiting one.
        drop(held);
        let next = tokio::time::timeout(
            std::time::Duration::from_millis(500),
            host_slot("https://capone.test/c", 1),
        )
        .await
        .expect("the freed slot lets the next connection in")
        .expect("permit");
        drop(next);

        // A cap on one host never throttles a different host.
        let a = host_slot("https://host-a.test/x", 1).await.expect("h1");
        let b = tokio::time::timeout(
            std::time::Duration::from_millis(300),
            host_slot("https://host-b.test/x", 1),
        )
        .await
        .expect("another host is not blocked")
        .expect("h2 permit");
        drop((a, b));
    }
}

#[cfg(test)]
mod platform_helper_tests {
    use super::*;
    #[test]
    fn supported_runtime_versions_are_not_just_executable_names(){
        assert!(runtime_version_supported("node","v22.0.0"));
        assert!(!runtime_version_supported("node","v18.20.0"));
        assert!(runtime_version_supported("deno","deno 2.3.0"));
        assert!(!runtime_version_supported("deno","deno 2.2.9"));
        assert!(!runtime_version_supported("node","unrecognized"));
    }
    #[test]
    fn helper_status_and_download_selection_use_the_same_precedence(){
        let system=Some(PathBuf::from("system"));let local=Some(PathBuf::from("managed"));let custom=Some(PathBuf::from("custom"));
        assert_eq!(select_ytdlp(YtdlpSource::Managed,system.clone(),None,None),(None,false));
        assert_eq!(select_ytdlp(YtdlpSource::Managed,system.clone(),None,local.clone()),(local.clone(),true));
        assert_eq!(select_ytdlp(YtdlpSource::Custom,system.clone(),custom.clone(),local.clone()),(custom,false));
        assert_eq!(select_ytdlp(YtdlpSource::Custom,system.clone(),None,local.clone()),(local.clone(),true));
        assert_eq!(select_ytdlp(YtdlpSource::Path,system.clone(),None,local.clone()),(system,false));
        assert_eq!(select_ytdlp(YtdlpSource::Path,None,None,local.clone()),(local,true));
    }
}

#[cfg(test)]
mod audit_cookie_tests {
    use super::*;
    #[tokio::test]
    async fn audit_concurrent_cookie_jars_are_independent_and_private() {
        let a=write_cookie_jar("session=secret", ".example.com").await.unwrap().unwrap();
        let b=write_cookie_jar("session=secret", ".example.com").await.unwrap().unwrap();
        assert_ne!(a.0,b.0,"same-site jobs must not share a credential file");
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&a.0).unwrap().permissions().mode() & 0o777, 0o600);
        }
        drop(a);
        assert!(b.0.is_file(),"finishing one job must not remove another job's cookies");
        let path=b.0.clone();
        drop(b);
        assert!(!path.exists());
    }
}

#[cfg(all(test, unix))]
mod audit_helper_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    static NEXT: AtomicU64=AtomicU64::new(0);
    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let p=std::env::temp_dir().join(format!("dc-helper-test-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
            std::fs::create_dir_all(&p).unwrap();Self(p)
        }
        fn script(&self,body:&str) -> PathBuf {
            let p=self.0.join("helper.py");
            std::fs::write(&p,format!("#!/usr/bin/env python3\n{body}\n")).unwrap();
            std::fs::set_permissions(&p,std::fs::Permissions::from_mode(0o700)).unwrap();p
        }
    }
    impl Drop for Temp { fn drop(&mut self) {let _=std::fs::remove_dir_all(&self.0);} }
    #[tokio::test]
    async fn helper_progress_stays_visible_despite_print_quiet_mode() {
        // `--print` makes yt-dlp quiet; without `--progress` the window showed
        // 0 B until the end. The fake refuses to run without the flag.
        let temp=Temp::new();let dest=temp.0.join("clip.mp4");
        let exe=temp.script("import sys,pathlib,json\nif '--progress' not in sys.argv: sys.exit(3)\np=(pathlib.Path(next((a[5:] for a in sys.argv if a.startswith('home:')),'.'))/sys.argv[sys.argv.index('-o')+1]).with_suffix('.mp4')\np.write_bytes(b'video bytes')\nprint('dcfile@'+json.dumps(str(p)))");
        download_with_ytdlp(&exe,"https://example.com/media",&dest,1,&EngineOpts::default(),&Arc::new(SharedState::new())).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(),b"video bytes");
    }
    #[tokio::test]
    async fn exact_reported_output_is_used_and_neighboring_files_are_untouched() {
        let temp=Temp::new();let dest=temp.0.join("clip.mp4");
        let neighbor=temp.0.join("clip-notes.txt");std::fs::write(&neighbor,b"keep me").unwrap();
        let exe=temp.script("import sys,pathlib,json\np=(pathlib.Path(next((a[5:] for a in sys.argv if a.startswith('home:')),'.'))/sys.argv[sys.argv.index('-o')+1]).with_suffix('.mkv')\np.write_bytes(b'video bytes')\nprint('dcfile@'+json.dumps(str(p)))");
        download_with_ytdlp(&exe,"https://example.com/media",&dest,1,&EngineOpts::default(),&Arc::new(SharedState::new())).await.unwrap();
        assert_eq!(std::fs::read(&dest).unwrap(),b"video bytes");
        assert_eq!(std::fs::read(&neighbor).unwrap(),b"keep me");
        std::fs::remove_file(&dest).unwrap();
        let exe=temp.script("import sys,pathlib,json\np=(pathlib.Path(next((a[5:] for a in sys.argv if a.startswith('home:')),'.'))/sys.argv[sys.argv.index('-o')+1]).with_name('clip-notes.txt')\nprint('dcfile@'+json.dumps(str(p)))");
        assert!(download_with_ytdlp(&exe,"https://example.com/media",&dest,1,&EngineOpts::default(),&Arc::new(SharedState::new())).await.is_err());
        assert!(!dest.exists());assert_eq!(std::fs::read(&neighbor).unwrap(),b"keep me");
    }
    #[tokio::test]
    async fn aborting_a_download_kills_the_child_and_removes_private_cookies() {
        let temp=Temp::new();let pidfile=temp.0.join("pid");let jarfile=temp.0.join("jar-path");
        let exe=temp.script(&format!("import sys,pathlib,os,time\npathlib.Path({:?}).write_text(str(os.getpid()))\npathlib.Path({:?}).write_text(sys.argv[sys.argv.index('--cookies')+1])\ntime.sleep(60)",pidfile.to_str().unwrap(),jarfile.to_str().unwrap()));
        let childfile=temp.0.join("child-pid");
        let body=std::fs::read_to_string(&exe).unwrap().replace("time.sleep(60)",
            &format!("import subprocess\nchild=subprocess.Popen([sys.executable,'-c','import time;time.sleep(60)'])\npathlib.Path({:?}).write_text(str(child.pid))\ntime.sleep(60)",childfile.to_str().unwrap()));
        std::fs::write(&exe,body).unwrap();
        let dest=temp.0.join("video.mp4");
        let shared=Arc::new(SharedState::new());let state=shared.clone();
        let task=tokio::spawn(async move {
            let opts=EngineOpts{cookie:"session=secret".into(),..EngineOpts::default()};
            download_with_ytdlp(&exe,"https://example.com/media",&dest,1,&opts,&state).await
        });
        for _ in 0..200 {
            if childfile.is_file() {break;}
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
        assert!(childfile.is_file(),"mock helper and merger must launch");
        assert!(shared.external_helper.load(Ordering::SeqCst));
        let childpid=std::fs::read_to_string(&childfile).unwrap();
        let pid=std::fs::read_to_string(&pidfile).unwrap();
        let jar=PathBuf::from(std::fs::read_to_string(&jarfile).unwrap());assert!(jar.is_file());
        task.abort();let _=task.await;
        assert!(!jar.exists(),"abort must remove credentials");
        let mut gone=false;
        for _ in 0..100 {
            let status=std::process::Command::new("kill").args(["-0",pid.trim()]).stderr(std::process::Stdio::null()).status().unwrap();
            if !status.success() {gone=true;break;}
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(gone,"aborted helper must not keep downloading");
        let mut child_stopped=false;
        for _ in 0..100 {
            let out=std::process::Command::new("ps").args(["-o","stat=","-p",childpid.trim()]).output().unwrap();
            let state=String::from_utf8_lossy(&out.stdout);
            if state.trim().is_empty() || state.trim().starts_with('Z') {child_stopped=true;break;}
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        assert!(child_stopped,"an aborted helper's merger must stop too");
    }
    #[test]
    fn browser_platform_hint_matches_the_configured_user_agent() {
        for (ua,want) in [("Mozilla Macintosh Chrome/126.0","macOS"),("Mozilla X11 Linux Chrome/126.0","Linux"),("Mozilla Windows Chrome/126.0","Windows")] {
            let opts=EngineOpts{user_agent:ua.into(),..EngineOpts::default()};
            let req=opts.get(&reqwest::Client::new(),"https://example.com").build().unwrap();
            assert_eq!(req.headers().get("sec-ch-ua-platform").unwrap(),&format!("\"{want}\""));
        }
    }
}

#[cfg(test)]
mod browser_capture_tests {
    use super::*;

    fn browser_ctx(method: &str, body: &[u8], headers: &[(&str, &str)]) -> crate::model::BrowserContext {
        crate::model::BrowserContext {
            method: method.to_string(),
            body: crate::model::base64_encode(body),
            headers: headers.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            from_extension: true,
            ..Default::default()
        }
    }

    #[test]
    fn browser_headers_replace_the_defaults() {
        let opts = EngineOpts {
            user_agent: "Mozilla/5.0 Chrome/130.0".into(),
            browser: Some(browser_ctx("", b"", &[("user-agent", "UA/browser"), ("accept-language", "bn-BD"), ("accept", "text/html")])),
            ..Default::default()
        };
        let client = opts.build_client().unwrap();
        let req = opts.get(&client, "https://files.example/a.zip").build().unwrap();
        let h = req.headers();
        assert_eq!(h.get_all("user-agent").iter().count(), 1);
        assert_eq!(h["user-agent"], "UA/browser");
        assert_eq!(h.get_all("accept-language").iter().count(), 1);
        assert_eq!(h["accept-language"], "bn-BD");
        assert_eq!(h["accept"], "text/html");
        // A GET never carries the form's Content-Type.
        let get = EngineOpts { browser: Some(browser_ctx("", b"", &[("content-type", "x/y")])), ..Default::default() };
        assert!(get.get(&client, "https://files.example/a").build().unwrap().headers().get("content-type").is_none());
    }

    /// Serves `body` only to a POST carrying `form` (like a report export).
    async fn post_only_server(form: &'static [u8], body: Vec<u8>) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let body = std::sync::Arc::new(body);
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = listener.accept().await else { break };
                let body = body.clone();
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut buf = [0u8; 4096];
                    loop {
                        let n = s.read(&mut buf).await.unwrap_or(0);
                        if n == 0 { return; }
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..end]).to_lowercase();
                            let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).map(|v| v.trim().parse().unwrap_or(0)).unwrap_or(0);
                            if raw.len() < end + 4 + len { continue; }
                            let got = &raw[end + 4..end + 4 + len];
                            let ok = head.starts_with("post ") && got == form && head.contains("content-type: application/x-www-form-urlencoded");
                            let resp = if ok {
                                let mut r = format!("HTTP/1.1 200 OK\r\nContent-Type: application/pdf\r\nContent-Disposition: attachment; filename=\"report.pdf\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).into_bytes();
                                r.extend_from_slice(&body);
                                r
                            } else {
                                b"HTTP/1.1 405 Method Not Allowed\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                            };
                            let _ = s.write_all(&resp).await;
                            return;
                        }
                    }
                });
            }
        });
        format!("http://{addr}/export")
    }

    #[tokio::test]
    async fn a_form_download_is_repeated_as_a_post_with_its_body() {
        let want: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
        let url = post_only_server(b"from=2026-01-01&to=2026-02-01", want.clone()).await;
        let dir = std::env::temp_dir().join(format!("dc-post-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("export");
        let opts = EngineOpts {
            browser: Some(browser_ctx("POST", b"from=2026-01-01&to=2026-02-01", &[("content-type", "application/x-www-form-urlencoded")])),
            ..Default::default()
        };
        let shared = Arc::new(SharedState::new());
        download(url, dest.clone(), 4, opts, shared.clone()).await.unwrap();
        // Saved under the server's name (the placeholder name gave way).
        let saved = dir.join("report.pdf");
        assert_eq!(std::fs::read(&saved).unwrap(), want);
        assert_eq!(mutex_guard(&shared.resolved_name).as_deref(), Some("report.pdf"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_refused_file_is_fetched_through_the_browser_page() {
        // Plays the native host + extension: answer the request file the way
        // the extension's chunks would arrive.
        let dir = crate::native_host::page_fetch_dir().unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let fake_host = tokio::spawn({
            let dir = dir.clone();
            async move {
                for _ in 0..100 {
                    for e in std::fs::read_dir(&dir).unwrap().flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        let Some(id) = name.strip_suffix(".req.json") else { continue };
                        let req: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(e.path()).unwrap()).unwrap();
                        if req["url"] != "https://cdn.example/locked.bin" { continue; }
                        assert_eq!(req["page"], "https://site.example/page");
                        std::fs::write(dir.join(format!("{id}.part")), b"page-fetched bytes").unwrap();
                        std::fs::rename(dir.join(format!("{id}.part")), dir.join(format!("{id}.res"))).unwrap();
                        return true;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                false
            }
        });
        let out = std::env::temp_dir().join(format!("dc-pagefetch-{}.bin", std::process::id()));
        let shared = Arc::new(SharedState::new());
        page_fetch_file("https://cdn.example/locked.bin", "https://site.example/page", &out, &shared).await.unwrap();
        assert!(fake_host.await.unwrap());
        assert_eq!(std::fs::read(&out).unwrap(), b"page-fetched bytes");
        assert_eq!(shared.total.load(Ordering::SeqCst), 18);
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn digest_login_matches_the_rfc_example() {
        // RFC 2617 section 3.5.
        let mut d = DigestAuth::parse(r#"Digest realm="testrealm@host.com", qop="auth,auth-int", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc069c403ebaf9f0171e9517f40e41""#).unwrap();
        use md5::{Digest, Md5};
        let ha1 = format!("{:x}", Md5::digest(b"Mufasa:testrealm@host.com:Circle Of Life"));
        assert_eq!(ha1, "939e7578ed9e3c518a452acee763bce9");
        let h = d.header("Mufasa", "Circle Of Life", "GET", "/dir/index.html");
        assert!(h.starts_with(r#"Digest username="Mufasa", realm="testrealm@host.com""#));
        assert!(h.contains("qop=auth, nc=00000001"));
        assert!(h.contains(r#"opaque="5ccc069c403ebaf9f0171e9517f40e41""#));
        assert!(DigestAuth::parse("Basic realm=x").is_none());
        assert!(DigestAuth::parse(r#"Digest realm="r", nonce="n", algorithm=SHA-256"#).is_none());
    }

    #[test]
    fn youtube_lists_are_told_apart_from_videos() {
        assert!(is_youtube_list("https://www.youtube.com/playlist?list=PL123"));
        assert!(is_youtube_list("https://www.youtube.com/@SomeChannel/videos"));
        assert!(is_youtube_list("https://youtube.com/channel/UC123"));
        assert!(!is_youtube_list("https://www.youtube.com/watch?v=abc&list=PL123"));
        assert!(!is_youtube_list("https://www.youtube.com/watch?v=abc"));
        assert!(!is_youtube_list("https://example.com/@user"));
    }

    #[test]
    fn youtube_order_setting_decides_who_goes_first() {
        let hd = EngineOpts { quality_pref: "1080p".into(), ..Default::default() };
        let sd = EngineOpts { quality_pref: "360p".into(), ..Default::default() };
        // Auto (no setting): yt-dlp for what YouTube gates, the app's engine
        // for the progressive stream.
        assert!(ytdlp_preferred(&hd));
        assert!(!ytdlp_preferred(&sd));
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;

    /// Issue #60: a VPN add-on's proxy answers 407 to the app. Said at once
    /// and in plain words, and never downloaded around the VPN.
    #[tokio::test]
    async fn a_proxy_that_wants_a_sign_in_is_told_at_once() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            while let Ok((mut s, _)) = listener.accept().await {
                tokio::spawn(async move {
                    let mut b = [0u8; 2048];
                    let _ = s.read(&mut b).await;
                    let _ = s.write_all(b"HTTP/1.1 407 Proxy Authentication Required\r\nProxy-Authenticate: Basic realm=\"vpn\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                });
            }
        });
        let dir = std::env::temp_dir().join(format!("dc-407-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for link in ["https://files.example/a.rar", "http://files.example/a.rar"] {
            let opts = EngineOpts {
                browser: Some(crate::model::BrowserContext { proxy: format!("http://{addr}"), ..Default::default() }),
                ..Default::default()
            };
            let t = std::time::Instant::now();
            let e = download(link.into(), dir.join("a.rar"), 8, opts, Arc::new(SharedState::new())).await.unwrap_err();
            let text = format!("{e:#}");
            assert!(text.contains("proxy asks for a sign-in"), "{text}");
            assert!(t.elapsed().as_secs() < 10, "{:?}", t.elapsed());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unreachable_hosts_are_told_apart_from_refusals() {
        assert!(unreachable_host("network: error sending request: dns error: failed to lookup address information"));
        assert!(unreachable_host("connect: no route to host"));
        assert!(!unreachable_host("http 404 not found"));
        assert!(!unreachable_host("server refused (403 forbidden)"));
    }

    #[test]
    fn redirect_loops_and_bad_certificates_are_explained() {
        assert!(explain_failure("error following redirect: too many redirects").unwrap().contains("login"));
        assert!(explain_failure("invalid peer certificate: UnknownIssuer").unwrap().contains("certificate"));
        assert!(explain_failure("HTTP 500").is_none());
    }

    #[test]
    fn ipv6_is_allowed_only_when_asked() {
        let o = EngineOpts { any_ip: true, ..Default::default() };
        assert!(o.build_client().is_ok());
        assert!(EngineOpts::default().build_client().is_ok());
    }
}

#[cfg(test)]
mod ffmpeg_facts_tests {
    use super::*;

    #[test]
    fn reads_ffmpeg_report() {
        let video = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'a.mp4':\n  Duration: 00:00:12.50, start: 0.000000, bitrate: 7553 kb/s\n  Stream #0:0[0x1](und): Video: h264 (Constrained Baseline) (avc1 / 0x31637661), yuv420p(progressive), 1280x720 [SAR 1:1 DAR 16:9], 7476 kb/s, 30 fps (default)\n  Stream #0:1[0x2](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, mono, fltp, 69 kb/s (default)\nAt least one output file must be specified\n";
        let f = parse_ffmpeg_facts(video).unwrap();
        assert_eq!(f.duration, Some(12.5));
        assert!(f.has_audio && f.audio_known);
        assert_eq!(f.resolution().as_deref(), Some("1280×720"));
        // Cover art in an audio file is not video.
        let cover = "Input #0, mov,mp4,m4a,3gp,3g2,mj2, from 'b.m4a':\n  Duration: 01:02:03.25, start: 0.000000, bitrate: 86 kb/s\n  Stream #0:0[0x1](und): Audio: aac (LC) (mp4a / 0x6134706D), 44100 Hz, mono, fltp, 69 kb/s (default)\n  Stream #0:1[0x0]: Video: mjpeg (Baseline), yuvj420p(pc, bt470bg/unknown/unknown), 600x600 [SAR 1:1 DAR 1:1], 90k tbr, 90k tbn (attached pic)\n";
        let f = parse_ffmpeg_facts(cover).unwrap();
        assert_eq!(f.duration, Some(3723.25));
        assert_eq!(f.resolution(), None);
        // Not a media file: no answer, so nothing is failed on it.
        assert_eq!(parse_ffmpeg_facts("x.bin: Invalid data found when processing input\n"), None);
        assert_eq!(parse_ffmpeg_facts("Input #0, mpegts, from 'c.ts':\n  Duration: N/A, bitrate: N/A\n").map(|f| f.duration), Some(None));
    }

    #[test]
    fn length_and_sound_check() {
        assert!(completed_facts_check(Some(600.0), true, 600, true).is_ok());
        assert!(completed_facts_check(Some(590.0), true, 600, true).is_ok());
        assert!(completed_facts_check(Some(300.0), true, 600, false).is_err());
        assert!(completed_facts_check(Some(600.0), false, 600, true).is_err());
        assert!(completed_facts_check(None, true, 600, false).is_err());
        assert!(completed_facts_check(None, true, 0, false).is_ok());
    }
}

#[cfg(test)]
mod part_tests {
    use super::*;

    #[test]
    fn a_part_rides_on_the_quality() {
        assert_eq!(split_part("720p@part=130-340.5"), ("720p".to_string(), Some((130.0, 340.5))));
        assert_eq!(split_part("@part=5-10"), (String::new(), Some((5.0, 10.0))));
        assert_eq!(split_part("1080p"), ("1080p".to_string(), None));
        // Broken or backwards: no part.
        assert_eq!(split_part("720p@part=50-20"), ("720p".to_string(), None));
        assert_eq!(split_part("720p@part=x-20"), ("720p".to_string(), None));
        assert_eq!(quality_label("720p@part=130-340"), "720p · part 2:10–5:40");
        assert_eq!(quality_label("@part=3600-3725"), "part 1:00:00–1:02:05");
        assert_eq!(quality_label("mp3"), "mp3");
    }
}

#[cfg(test)]
mod video_extras_tests {
    use super::*;

    #[test]
    fn a_sound_language_rides_on_the_quality() {
        assert_eq!(with_sound("1080p", "bn"), "1080p +lang=bn");
        assert_eq!(with_sound("mp3 +lang=bn", "en-US"), "mp3 +lang=en-US");
        assert_eq!(with_sound("+lang=bn", ""), "");
        assert_eq!(with_sound("720p +mkv@part=1-9", "es"), "720p +mkv +lang=es@part=1-9");
        // The sound alone: the language before any other choice.
        let f = with_lang("ba[acodec^=mp4a]/ba[ext=m4a]/ba/b", "bn");
        assert!(f.starts_with("ba[language^=bn][acodec^=mp4a]/ba[language^=bn][ext=m4a]/ba[language^=bn]/"), "{f}");
        assert!(f.ends_with("/ba[acodec^=mp4a]/ba[ext=m4a]/ba/b"), "{f}");
        assert!(with_lang(&phone_format("720p"), "bn").contains("+ba[language^=bn][ext=m4a]"));
        assert!(sound_missing("bn", Some("en-US")) && sound_missing("bn", None));
        assert!(!sound_missing("en", Some("en-US")) && !sound_missing("en-US", Some("en")) && !sound_missing("", None));
    }

    #[test]
    fn extras_ride_on_the_quality() {
        let (q, x) = split_extras("1080p +mkv +compat +lang=es@part=10-20");
        assert_eq!(q, "1080p@part=10-20");
        assert!(x.mkv && x.compat && !x.chapters && !x.subs_only);
        assert_eq!(x.lang, "es");
        assert_eq!(x.tokens(), " +mkv +compat +lang=es");
        let (q, x) = split_extras("1080p +av1");
        assert!(q == "1080p" && x.av1 && x.tokens() == " +av1");
        assert!(with_extras(ytdlp_format_with(&q, true), &q, &x, true).starts_with("bv*[vcodec^=av01][height<=1080]+ba"));
        let (q, x) = split_extras("+subs +chapters");
        assert_eq!(q, "");
        assert!(x.subs_only && x.chapters);
        let (q, x) = split_extras("720p");
        assert_eq!((q.as_str(), x.is_empty()), ("720p", true));
        assert_eq!(quality_label("720p +mkv"), "720p \u{b7} MKV");
        // Most compatible asks for H.264 + AAC first, then the plain choice.
        let f = with_extras(ytdlp_format_with("720p", true), "720p", &x_of(" +compat"), true);
        assert!(f.starts_with("bv*[vcodec^=avc1][height<=720]+ba[acodec^=mp4a]/"), "{f}");
        assert!(f.ends_with(&ytdlp_format_with("720p", true)), "{f}");
        // A sound language first, the default track after.
        let f = with_extras(ytdlp_format_with("", true), "", &x_of(" +lang=de"), true);
        assert!(f.starts_with("bv*+ba[language^=de]"), "{f}");
        assert!(f.ends_with("bv*+ba[ext=m4a]/bv*+ba/b"), "{f}");
    }

    fn x_of(tokens: &str) -> VideoExtras {
        split_extras(tokens).1
    }
}

#[cfg(test)]
mod ytdlp_info_tests {
    use super::*;
    #[test]
    fn na_fields_do_not_spoil_the_line() {
        let v = ytdlp_info_json(r#"{"duration":213,"acodec":"mp4a.40.2","live":false,"manifest":NA}"#).unwrap();
        assert_eq!(v["duration"], 213);
        assert_eq!(v["acodec"], "mp4a.40.2");
        assert!(v["manifest"].is_null());
        let w = ytdlp_info_json(r#"{"duration":NA,"acodec":NA,"live":NA,"manifest":"https://x/m.m3u8"}"#).unwrap();
        assert!(w["duration"].is_null());
        assert_eq!(w["manifest"], "https://x/m.m3u8");
        // A real "NA" inside a string stays.
        let t = ytdlp_info_json(r#"{"acodec":"NA","manifest":NA}"#).unwrap();
        assert_eq!(t["acodec"], "NA");
    }
}

#[cfg(test)]
#[test]
fn a_facebook_links_own_length_wins_over_the_pages() {
    let efg = crate::model::base64_encode(br#"{"vencode_tag":"dash_vp9","video_id":18,"duration_s":20,"bitrate":156817}"#);
    let url = format!("https://scontent.fdac90-1.fna.fbcdn.net/o1/v/t2/a.mp4?_nc_cat=105&efg={}&oh=1", efg.replace('=', "%3D"));
    assert_eq!(link_duration(&url), Some(20));
    assert_eq!(link_duration(&url.replace("fbcdn.net", "example.net")), None);
    assert_eq!(link_duration("https://scontent.fbcdn.net/a.mp4?efg=zzz"), None);
}

#[cfg(test)]
#[test]
fn the_players_site_goes_to_other_sites_only() {
    let o = EngineOpts { page_origin: "https://player.example".into(), ..Default::default() };
    assert_eq!(o.headers_for("https://cdn.example/seg/x"), vec![("origin".to_string(), "https://player.example".to_string())]);
    assert!(o.headers_for("https://player.example/x").is_empty());
    assert!(EngineOpts::default().headers_for("https://cdn.example/x").is_empty());
    assert_eq!(cross_origin("https://player.example/embed/1?a=b", "https://cdn.example/x").as_deref(), Some("https://player.example"));
    assert_eq!(cross_origin("", "https://cdn.example/x"), None);
}

/// SourceForge from the phone's browser (#76): a page and 403 for a browser's
/// user agent, the file for a program that names itself. The browser's
/// cookies must not hold the second try back.
#[cfg(test)]
#[tokio::test]
async fn a_site_that_refuses_the_phones_browser_serves_the_app() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 4096]);
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(n) if n > 0 => raw.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&raw).to_ascii_lowercase();
                let (code, kind, body) = if head.contains("user-agent: mozilla/") {
                    ("403 Forbidden", "text/html", b"<!DOCTYPE html><html><body>Just a moment</body></html>".to_vec())
                } else {
                    ("200 OK", "application/octet-stream", vec![7u8; 5000])
                };
                let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await;
                if !head.starts_with("head") {
                    let _ = s.write_all(&body).await;
                }
                let _ = s.shutdown().await;
            });
        }
    });
    let dir = std::env::temp_dir().join(format!("dce-it-{}-sfagent", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("rescue.iso");
    let url = format!("http://{addr}/files/rescue.iso");
    let opts = EngineOpts {
        user_agent: "Mozilla/5.0 (Linux; Android 16) AppleWebKit/537.36 Chrome/143.0 Mobile Safari/537.36".into(),
        cookie: "visitor=1".into(),
        referer: format!("http://{addr}/files/"),
        max_retries: 1,
        ..Default::default()
    };
    let shared = Arc::new(SharedState::new());
    let first = download_inner(url.clone(), dest.clone(), 4, opts.clone(), shared.clone()).await.expect_err("refused as a browser");
    assert!(!dest.exists(), "the page must not be kept as the file");
    fallback_chain(first, &url, &dest, 4, &opts, &shared).await.expect("downloads as Download Craft");
    let got = std::fs::read(&dest).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(got, vec![7u8; 5000]);
}

/// A stream host that answers only requests naming the player's site, its
/// playlist and pieces at links without a file type (IMDb's players).
#[cfg(test)]
#[tokio::test]
async fn a_stream_that_wants_the_players_site_downloads() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = listener.accept().await {
            tokio::spawn(async move {
                let (mut raw, mut buf) = (Vec::new(), [0u8; 4096]);
                while !raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf).await {
                        Ok(n) if n > 0 => raw.extend_from_slice(&buf[..n]),
                        _ => return,
                    }
                }
                let head = String::from_utf8_lossy(&raw).to_ascii_lowercase();
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                let (code, body) = if !head.contains("origin: https://player.example\r\n") {
                    ("403 Forbidden", b"Forbidden\nOrigin: (none)".to_vec())
                } else if path == "/seg/list" {
                    ("200 OK", b"#EXTM3U\n#EXT-X-TARGETDURATION:4\n#EXTINF:4,\n/seg/one\n#EXTINF:4,\n/seg/two\n#EXT-X-ENDLIST\n".to_vec())
                } else {
                    ("200 OK", vec![if path == "/seg/one" { b'a' } else { b'b' }; 3000])
                };
                let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).as_bytes()).await;
                if !head.starts_with("head") {
                    let _ = s.write_all(&body).await;
                }
                let _ = s.shutdown().await;
            });
        }
    });
    let dir = std::env::temp_dir().join(format!("dce-it-{}-origin", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let dest = dir.join("film.mp4");
    let url = format!("http://{addr}/seg/list");
    let opts = EngineOpts { referer: "https://player.example/".into(), max_retries: 1, ..Default::default() };
    let shared = Arc::new(SharedState::new());
    let first = download_inner(url.clone(), dest.clone(), 4, opts.clone(), shared.clone()).await.expect_err("refused without the site");
    fallback_chain(first, &url, &dest, 4, &opts, &shared).await.expect("downloads once the site is named");
    let saved = mutex_guard(&shared.resolved_name).clone().map_or(dest.clone(), |n| dest.with_file_name(n));
    let got = std::fs::read(&saved).unwrap_or_else(|e| panic!("{}: {e}, there: {:?}", saved.display(), std::fs::read_dir(&dir).unwrap().flatten().map(|f| f.file_name()).collect::<Vec<_>>()));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(got.len(), 6000);
    assert!(got[..3000].iter().all(|b| *b == b'a') && got[3000..].iter().all(|b| *b == b'b'));
}
