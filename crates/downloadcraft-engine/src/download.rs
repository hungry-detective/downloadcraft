//! The download loop: a monitor that opens connections while there is work,
//! and workers that each fetch one segment at a time.

use crate::journal::Journal;
use crate::segments::{Claim, SegmentMap, OPEN_END};
use crate::{
    file, remove_partial_in, sniff, Control, Downloader, Error, Event, Job, Outcome, Progress,
    SegmentView,
};
use futures_util::StreamExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

const TICK: Duration = Duration::from_millis(200);
/// Another connection that received data this recently counts as healthy.
const HEALTHY_WINDOW: Duration = Duration::from_secs(5);
/// Link refreshes allowed per run.
const MAX_REFRESHES: u32 = 3;
/// After this long without a reason to cut connections, try one more (30 s
/// held a download at half its connections for minutes after one hiccup).
const CAP_PROBE: Duration = Duration::from_secs(8);
/// Wait at most this long for a reply while other connections are working
/// (a server at its connection limit often just never answers).
const BUSY_ANSWER: Duration = Duration::from_secs(10);
/// A connection silent this long while others receive data is dead, not
/// slow: drop it and let a fresh one take its part (the full stall timeout
/// held the end of the file for up to a minute).
const SOFT_STALL: Duration = Duration::from_secs(6);
/// The same at the end of the file, when nothing is left but what silent
/// connections hold: everything waits for them, and a fresh connection costs
/// one round trip. Doubled each time it happens (a line that stutters).
const TAIL_STALL: Duration = Duration::from_millis(1200);
/// A failed request is tried again at the latest after this long. The time a
/// download holds out is not shorter for it (see `note_failure`): a server
/// that is back after 12 s is then noticed at 13, not at 16.
const LONGEST_WAIT: Duration = Duration::from_secs(4);
/// How often a waiting connection looks up from its socket (to see a
/// restart request or a stall).
const WAKE: Duration = Duration::from_millis(250);
/// How often each connection's speed is measured.
const SPEED_EVERY: Duration = Duration::from_millis(200);

/// At most this long reading the unwanted rest of a split part's reply.
const DRAIN_TIME: Duration = Duration::from_millis(1500);

/// How much of a split part's reply is worth reading to keep its
/// connection: half a second of this connection's speed, between 256 KiB
/// and 2 MiB.
fn drain_budget(speed: f64) -> u64 {
    ((speed * 0.5) as u64).clamp(256 * 1024, 2 << 20)
}
/// Connection failures in a row, with others working, before one fewer is
/// kept: a single refused or timed-out connect is usually just a hiccup.
const QUIET_FAILS_BEFORE_CUT: u32 = 3;
/// Connections opened at once; more (up to the number set) are added two at
/// a time, and kept only while each step raises the speed by GROW_GAIN.
/// A server that shares one rate among all its connections is then not
/// given connections that only add work.
const OPEN_AT_ONCE: usize = 8;
/// The smallest step; a step is otherwise half the connections open (8 →
/// 12 → 16): two steps of two each took about 13 s to reach 16, longer than
/// many downloads, on servers that cap each connection (measured with
/// tools/bench/grow.py: 8.6 s for 300 MB where 16 connections need 4.7).
const GROW_STEP: usize = 2;
/// How long a step is measured before it is judged (the speed before the
/// first step: GROW_BASE). Checked four times a second: on the speed
/// meter's one-second tick each window began and ended late, and the first
/// step came after 3 s.
const GROW_TRIAL: Duration = Duration::from_millis(1500);
const GROW_BASE: Duration = Duration::from_millis(1000);
const GROW_SETTLE: Duration = Duration::from_millis(400);
const GROW_GAIN: f64 = 1.10;
/// Not worth growing for less than this left to fetch.
const GROW_MIN_LEFT: u64 = 32 * 1024 * 1024;

/// Servers that refused connections past a number (pixeldrain mirrors allow
/// about 4 a person): later downloads from the same host start at that
/// number instead of opening 8 and being refused (IDM's way). Kept while the
/// app runs.
static HOST_LIMITS: std::sync::OnceLock<Mutex<std::collections::HashMap<String, usize>>> = std::sync::OnceLock::new();

fn host_of(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    rest.split(['/', '?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

/// The connections a host accepted when it last refused more. A signed
/// link that stops working within minutes gets one: see [`expires_soon`].
pub fn host_limit(url: &str) -> Option<usize> {
    if expires_soon(url) {
        return Some(1);
    }
    let map = HOST_LIMITS.get_or_init(Default::default);
    lock(map).get(&host_of(url)).copied()
}

/// A pre-signed link that stops working within minutes (Amazon S3,
/// Cloudflare R2, Google Cloud Storage: `X-Amz-Expires` / `X-Goog-Expires`
/// seconds counted from `X-Amz-Date` / `X-Goog-Date`; itch.io's downloads
/// expire a minute after the click). Every request made after that is
/// refused, so such a link is read the way a browser reads it: one
/// connection, one request from start to end.
pub fn expires_soon(url: &str) -> bool {
    const SOON: i64 = 15 * 60;
    match signed_life(url) {
        Some((Some(at), life)) => at + life - unix_now() <= SOON,
        Some((None, life)) => life <= SOON,
        None => false,
    }
}

/// How many seconds a pre-signed link works, when that time is over: every
/// request for it is refused now, whoever asks and however.
pub fn link_expired(url: &str) -> Option<u64> {
    match signed_life(url) {
        Some((Some(at), life)) if at + life <= unix_now() => Some(life.max(0) as u64),
        _ => None,
    }
}

fn unix_now() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

/// A pre-signed link's signing time, when it names one, and for how many
/// seconds it works.
fn signed_life(url: &str) -> Option<(Option<i64>, i64)> {
    let query = url.split_once('?').map(|(_, q)| q.split('#').next().unwrap_or(q))?;
    let mut expires: Option<i64> = None;
    let mut signed: Option<i64> = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        match k.to_ascii_lowercase().as_str() {
            "x-amz-expires" | "x-goog-expires" => expires = v.trim().parse().ok(),
            "x-amz-date" | "x-goog-date" => signed = signature_time(v),
            _ => {}
        }
    }
    Some((signed, expires?))
}

/// A signature's time, `20261129T161411Z`, as seconds since 1970 (UTC).
fn signature_time(v: &str) -> Option<i64> {
    let v = v.trim().as_bytes();
    if v.len() != 16 || v[8] != b'T' || v[15] != b'Z' {
        return None;
    }
    let num = |a: usize, b: usize| std::str::from_utf8(&v[a..b]).ok()?.parse::<i64>().ok();
    let (year, month, day) = (num(0, 4)?, num(4, 6)?, num(6, 8)?);
    let (h, m, sec) = (num(9, 11)?, num(11, 13)?, num(13, 15)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || h > 23 || m > 59 || sec > 60 {
        return None;
    }
    // Days since 1970-01-01 for a date in the proleptic Gregorian calendar.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + h * 3600 + m * 60 + sec)
}

fn remember_host_limit(url: &str, n: usize) {
    let host = host_of(url);
    if host.is_empty() {
        return;
    }
    let map = HOST_LIMITS.get_or_init(Default::default);
    let mut m = lock(map);
    let e = m.entry(host).or_insert(n);
    *e = (*e).min(n).max(1);
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// `bytes 0-99/1000` → (0, 99, Some(1000)); `bytes 0-99/*` → (0, 99, None).
pub(crate) fn parse_content_range(v: &str) -> Option<(u64, u64, Option<u64>)> {
    let rest = v.trim().strip_prefix("bytes")?.trim_start();
    let (range, total) = rest.split_once('/')?;
    let (a, b) = range.trim().split_once('-')?;
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?, total))
}

/// File name from a `Content-Disposition` header (`filename*=` preferred).
fn disposition_name(v: &str) -> Option<String> {
    let mut plain = None;
    for part in v.split(';') {
        let (k, val) = match part.split_once('=') {
            Some(kv) => kv,
            None => continue,
        };
        let k = k.trim().to_ascii_lowercase();
        let val = val.trim().trim_matches('"');
        if k == "filename*" {
            let enc = val.splitn(3, '\'').nth(2).unwrap_or(val);
            let name = percent_decode(enc);
            if !name.is_empty() {
                return Some(name);
            }
        } else if k == "filename" && !val.is_empty() {
            plain = Some(val.to_string());
        }
    }
    plain
}

fn percent_decode(s: &str) -> String {
    let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let (Some(h), Some(l)) = (hex(b[i + 1]), hex(b[i + 2])) {
                out.push(h << 4 | l);
                i += 3;
                continue;
            }
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Milliseconds since this process first asked (never 0).
fn now_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

/// Per-connection counters shared with the monitor.
struct WorkerStat {
    bytes: AtomicU64,
    active: AtomicBool,
    /// Got a 2xx reply and is reading its body.
    streaming: AtomicBool,
    restart: AtomicBool,
    started: Mutex<Instant>,
    /// When it last received data, as [`now_ms`] (0: not yet). An atomic:
    /// it is set for every piece received, and a lock there cost a lock
    /// per piece.
    last_byte: AtomicU64,
    last_restart: Mutex<Option<Instant>>,
}

impl WorkerStat {
    fn new() -> Self {
        Self {
            bytes: AtomicU64::new(0),
            active: AtomicBool::new(false),
            streaming: AtomicBool::new(false),
            restart: AtomicBool::new(false),
            started: Mutex::new(Instant::now()),
            last_byte: AtomicU64::new(0),
            last_restart: Mutex::new(None),
        }
    }
}

#[derive(Default)]
struct Meta {
    etag: Option<String>,
    last_modified: Option<String>,
    content_type: Option<String>,
    filename: Option<String>,
}

/// How one attempt on a segment ended badly.
enum Fail {
    Cancelled,
    Fatal(Error),
    Retry { msg: String, progressed: bool },
    Throttled { status: u16, retry_after: Option<Duration> },
    Refused { status: u16, url: String },
    /// The server ignores ranges and another connection carries on alone.
    RangeIgnored,
}

struct Run {
    dl: Downloader,
    /// Mirrors still in use (see Job::mirrors).
    mirrors: Mutex<Vec<String>>,
    has_mirrors: bool,
    job: Job,
    data: PathBuf,
    journal: PathBuf,
    key: String,
    map: Mutex<SegmentMap>,
    progress: Arc<Progress>,
    control: Arc<Control>,
    url: RwLock<String>,
    cap: AtomicUsize,
    /// The most connections allowed so far by the growth steps.
    grow_to: AtomicUsize,
    last_cut: Mutex<Instant>,
    /// The connections there were before unanswered requests lowered `cap`.
    before_cuts: AtomicUsize,
    /// The last connection failed too: not a limit of the server, the line or
    /// the server was down. This many connections open again once data comes.
    outage: AtomicUsize,
    /// The server's limit as it looks now, kept for later downloads once this
    /// one goes on under it (a link that ends refuses everyone the same way).
    host_cap: AtomicUsize,
    /// "Busy" answers in a row while nothing worked.
    busy: AtomicU32,
    /// Silent connections replaced at the end of the file.
    tail_stalls: AtomicU32,
    last_tail: Mutex<Option<Instant>>,
    live: AtomicUsize,
    /// Most connections seen receiving data at the same time.
    proven: AtomicUsize,
    /// Fastest one connection has gone in this run (bytes/s).
    best_speed: Mutex<f64>,
    peak: AtomicUsize,
    ranges_ok: AtomicBool,
    /// Wakes the monitor at once: the first reply named the size and showed
    /// ranges work, so more connections can open now, not at the next tick
    /// (a small file was done before the tick and still waited for it).
    wake: tokio::sync::Notify,
    single: AtomicBool,
    /// The server refuses any request with a Range (HTTP 400: Google Docs'
    /// "Download as PDF" export): the file comes in one plain request.
    no_range: AtomicBool,
    stats: Mutex<Vec<Arc<WorkerStat>>>,
    speeds: Mutex<Vec<f64>>,
    meta: Mutex<Meta>,
    fail_streak: AtomicU32,
    /// Last time any connection wrote data.
    last_progress: Mutex<Instant>,
    fatal: Mutex<Option<Error>>,
    stop: AtomicBool,
    refreshes: AtomicU32,
    refreshed: AtomicBool,
    refresh_lock: tokio::sync::Mutex<()>,
    dirty: AtomicBool,
    resumed: u64,
    dest_is_html: bool,
}

impl Run {
    fn emit(&self, e: Event) {
        if let Some(f) = &self.dl.events {
            f(&e);
        }
    }

    fn stopping(&self) -> bool {
        self.stop.load(Ordering::SeqCst) || self.control.is_cancelled()
    }

    fn set_fatal(&self, e: Error) {
        // A connection could not open the unfinished file: it is gone.
        let e = match e {
            Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound => data_gone(),
            e => e,
        };
        let mut g = lock(&self.fatal);
        if g.is_none() {
            *g = Some(e);
        }
        self.stop.store(true, Ordering::SeqCst);
    }

    /// Leave when more connections run than allowed (the live count drops
    /// here, exactly once).
    fn over_cap(&self) -> bool {
        loop {
            let live = self.live.load(Ordering::SeqCst);
            if live <= self.cap.load(Ordering::SeqCst).max(1) {
                return false;
            }
            if self.live.compare_exchange(live, live - 1, Ordering::SeqCst, Ordering::SeqCst).is_ok() {
                return true;
            }
        }
    }

    fn reduce_cap(&self, to: usize, reason: String) {
        let to = to.max(1);
        *lock(&self.last_cut) = Instant::now();
        let old = self.cap.fetch_min(to, Ordering::SeqCst);
        if to < old {
            self.emit(Event::ConnectionsReduced { to, reason });
        }
    }

    /// Data comes again after an outage: all connections at once, not one
    /// more every few seconds. And the server's limit is believed.
    fn recover_cap(&self) {
        if self.streaming_count(usize::MAX) == 0 {
            return;
        }
        self.busy.store(0, Ordering::SeqCst);
        let back = self.outage.swap(0, Ordering::SeqCst);
        if back > 0 && !self.single.load(Ordering::SeqCst) {
            self.before_cuts.store(0, Ordering::SeqCst);
            let back = back.min(self.grow_to.load(Ordering::SeqCst));
            if self.cap.fetch_max(back, Ordering::SeqCst) < back {
                self.emit(Event::ConnectionsAdded { to: back });
            }
        }
        if self.host_cap.load(Ordering::SeqCst) > 0 && lock(&self.last_cut).elapsed() > Duration::from_secs(3) {
            self.keep_host_cap();
        }
    }

    fn keep_host_cap(&self) {
        let n = self.host_cap.swap(0, Ordering::SeqCst);
        if n > 0 {
            remember_host_limit(&self.job.url, n);
        }
    }

    /// Additive increase: after a quiet spell, allow one more connection
    /// again (the limit may have been temporary).
    fn probe_cap(&self, configured: usize) {
        if self.single.load(Ordering::SeqCst) {
            return;
        }
        let mut cut = lock(&self.last_cut);
        let configured = configured.min(self.grow_to.load(Ordering::SeqCst));
        if cut.elapsed() >= CAP_PROBE && self.cap.load(Ordering::SeqCst) < configured {
            self.cap.fetch_add(1, Ordering::SeqCst);
            *cut = Instant::now();
        }
    }

    /// Sleep, waking early when the download stops.
    async fn nap(&self, d: Duration) {
        let until = Instant::now() + d;
        while Instant::now() < until && !self.stopping() {
            tokio::time::sleep(Duration::from_millis(150).min(until - Instant::now())).await;
        }
    }

    fn others_healthy(&self, me: usize) -> bool {
        lock(&self.stats).iter().enumerate().any(|(i, s)| {
            i != me
                && s.active.load(Ordering::SeqCst)
                && (s.streaming.load(Ordering::SeqCst)
                    || {
                        let at = s.last_byte.load(Ordering::Relaxed);
                        at > 0 && now_ms().saturating_sub(at) < HEALTHY_WINDOW.as_millis() as u64
                    })
        })
    }

    /// Other connections receiving data right now.
    fn streaming_count(&self, me: usize) -> usize {
        lock(&self.stats)
            .iter()
            .enumerate()
            .filter(|(i, s)| *i != me && s.active.load(Ordering::SeqCst) && s.streaming.load(Ordering::SeqCst))
            .count()
    }

    fn others_connecting(&self, me: usize) -> bool {
        lock(&self.stats).iter().enumerate().any(|(i, s)| i != me && s.active.load(Ordering::SeqCst))
    }

    /// Adopt what a reply says about the file; refuse a different file.
    fn learn(&self, total: Option<u64>, range_reply: bool) -> Result<(), Fail> {
        let mut m = lock(&self.map);
        match (m.total(), total) {
            (Some(a), Some(b)) if a != b => {
                return Err(Fail::Fatal(Error::FileChanged(format!("its size is now {b} bytes, it was {a}"))));
            }
            (None, Some(t)) => {
                file::set_len(&self.data, t).map_err(|e| Fail::Fatal(Error::Io(e)))?;
                m.set_total(t);
                self.progress.set_total(t);
            }
            _ => {}
        }
        drop(m);
        if range_reply {
            self.ranges_ok.store(true, Ordering::SeqCst);
            self.progress.resumable.store(true, Ordering::SeqCst);
        }
        self.wake.notify_one();
        Ok(())
    }

    /// Which mirror connection `w` uses (None = the main URL).
    fn mirror_for(&self, w: usize) -> Option<String> {
        let m = lock(&self.mirrors);
        let i = w % (m.len() + 1);
        (i > 0).then(|| m[i - 1].clone())
    }

    fn drop_mirror(&self, url: &str, why: &str) {
        let mut m = lock(&self.mirrors);
        if let Some(i) = m.iter().position(|u| u == url) {
            m.remove(i);
            drop(m);
            self.emit(Event::Retry { worker: 0, error: format!("mirror {url} dropped: {why}") });
        }
    }

    /// The If-Range value for a part request: the file's strong ETag, else
    /// its Last-Modified (unless dates are ignored). None before the file's
    /// identity is known, or with mirrors (each has its own).
    fn if_range(&self) -> Option<String> {
        if self.has_mirrors {
            return None;
        }
        let meta = lock(&self.meta);
        if let Some(e) = meta.etag.clone().filter(|v| !v.starts_with("W/")) {
            return Some(e);
        }
        if self.dl.config.ignore_modified {
            return None;
        }
        meta.last_modified.clone()
    }

    /// The first ETag / Last-Modified seen is the file's identity.
    fn check_validators(&self, etag: Option<String>, lm: Option<String>) -> Result<(), Fail> {
        // Mirrors each have their own ETag/date: the size is the identity.
        if self.has_mirrors {
            return Ok(());
        }
        let mut meta = lock(&self.meta);
        let strong = |e: &Option<String>| e.clone().filter(|v| !v.starts_with("W/"));
        if let (Some(a), Some(b)) = (strong(&meta.etag), strong(&etag)) {
            if a != b {
                return Err(Fail::Fatal(Error::FileChanged(format!("its ETag changed ({a} → {b})"))));
            }
        }
        let compare_dates = !self.dl.config.ignore_modified;
        if let (true, Some(a), Some(b)) = (compare_dates, &meta.last_modified, &lm) {
            if a != b {
                return Err(Fail::Fatal(Error::FileChanged(format!("Last-Modified changed ({a} → {b})"))));
            }
        }
        if meta.etag.is_none() {
            meta.etag = etag;
        }
        if meta.last_modified.is_none() {
            meta.last_modified = lm;
        }
        Ok(())
    }

    /// Only one connection from now on: the server ignores ranges.
    fn go_single(&self) {
        if !self.single.swap(true, Ordering::SeqCst) {
            self.cap.store(1, Ordering::SeqCst);
            self.ranges_ok.store(false, Ordering::SeqCst);
            self.progress.resumable.store(false, Ordering::SeqCst);
            self.emit(Event::RangesUnsupported);
        }
    }

    fn note_failure(&self, progressed: bool, msg: String, worker: usize) -> Option<u32> {
        if progressed {
            self.fail_streak.store(0, Ordering::SeqCst);
            self.emit(Event::Retry { worker, error: msg });
            return Some(0);
        }
        let streak = self.fail_streak.fetch_add(1, Ordering::SeqCst) + 1;
        let budget = self.dl.config.max_retries.max(1) * (self.cap.load(Ordering::SeqCst).clamp(1, 4) as u32);
        // The waits are never longer than LONGEST_WAIT, so the number of tries
        // alone would give up sooner: the time counts as well.
        let held_out: Duration = (1..self.dl.config.max_retries.max(1)).map(old_wait).sum();
        if streak >= budget && (held_out < LONGEST_WAIT || lock(&self.last_progress).elapsed() >= held_out) {
            self.set_fatal(Error::Network(msg));
            return None;
        }
        self.emit(Event::Retry { worker, error: msg });
        Some(streak)
    }

    /// A refusal (401/403/404/410) on `failed_url`: a per-IP connection
    /// limit while others still work, otherwise an expired link.
    async fn on_refused(&self, worker: usize, status: u16, failed_url: &str) -> Result<(), ()> {
        // Extra connections refused at the very start, before the first ones
        // have answered: give those a moment to show the link works.
        if !self.others_healthy(worker) && self.others_connecting(worker) {
            self.nap(Duration::from_secs(2)).await;
        }
        // Data already came and other connections are still open: the
        // server limits connections per person (it refused a reopened or
        // extra one), it did not refuse the file. Those connections may be
        // throttled to a crawl just then, so "healthy" alone is not the test.
        let got_bytes = lock(&self.stats).iter().any(|s| s.bytes.load(Ordering::SeqCst) > 0);
        if self.others_healthy(worker) || (got_bytes && self.others_connecting(worker)) {
            let live = self.live.load(Ordering::SeqCst);
            let to = live.saturating_sub(1).max(1);
            self.host_cap.store(to, Ordering::SeqCst);
            self.reduce_cap(to, format!("the server refused an extra connection (HTTP {status})"));
            return Err(());
        }
        let anything = self.resumed > 0 || lock(&self.map).written() > 0 || self.refreshes.load(Ordering::SeqCst) > 0;
        if !anything {
            self.set_fatal(Error::Http { status, url: failed_url.to_string() });
            return Err(());
        }
        let _g = self.refresh_lock.lock().await;
        if *self.url.read().unwrap_or_else(|e| e.into_inner()) != failed_url {
            return Ok(()); // someone refreshed meanwhile
        }
        if self.refreshes.fetch_add(1, Ordering::SeqCst) >= MAX_REFRESHES {
            self.expired(status);
            return Err(());
        }
        // "Try original url": a refused redirect target (signed CDN link)
        // gets a fresh signature from the address it came from.
        if failed_url != self.job.url {
            *self.url.write().unwrap_or_else(|e| e.into_inner()) = self.job.url.clone();
            self.emit(Event::UrlRefreshed { url: self.job.url.clone() });
            return Ok(());
        }
        if let Some(f) = self.dl.refresh.clone() {
            if let Some(new) = f(failed_url.to_string()).await.filter(|u| u != failed_url) {
                *self.url.write().unwrap_or_else(|e| e.into_inner()) = new.clone();
                self.refreshed.store(true, Ordering::SeqCst);
                self.emit(Event::UrlRefreshed { url: new });
                return Ok(());
            }
        }
        self.expired(status);
        Err(())
    }

    fn expired(&self, status: u16) {
        let downloaded = lock(&self.map).written();
        self.set_fatal(Error::LinkExpired { status, downloaded });
    }

    fn snapshot(&self) {
        let m = lock(&self.map);
        let views: Vec<SegmentView> = m
            .segments()
            .iter()
            .map(|s| SegmentView { start: s.start, end: s.end, done: s.pos - s.start, written: s.written - s.start, active: s.owner.is_some() })
            .collect();
        let done: u64 = views.iter().map(|v| v.done).sum();
        drop(m);
        let mut v = views;
        v.sort_by_key(|s| s.start);
        *lock(&self.progress.segments) = v;
        self.progress.downloaded.store(done, Ordering::SeqCst);
        self.progress.connections.store(self.live.load(Ordering::SeqCst), Ordering::SeqCst);
    }

    /// Flush data, then write the journal (never the other way round).
    /// The rest is a matter of two seconds. Saving forces what was written
    /// onto the disk, and the finish would wait for that: a third of a
    /// second of a 1 GB file that takes three. Slower ones do save: the disk
    /// keeps up, and has less left to write at the end.
    fn nearly_done(&self, began: Instant) -> bool {
        let Some(total) = lock(&self.map).total() else { return false };
        let came: u64 = lock(&self.stats).iter().map(|s| s.bytes.load(Ordering::SeqCst)).sum();
        let left = total.saturating_sub(self.resumed + came) as f64;
        let speed = came as f64 / began.elapsed().as_secs_f64().max(0.1);
        speed > 100e6 && left < speed * 2.0
    }

    async fn save_journal(self: &Arc<Self>) {
        // Deleted or moved by something else meanwhile (Windows lets that
        // happen to an open file): say so now, not after the last byte.
        if !self.data.exists() {
            self.set_fatal(data_gone());
            return;
        }
        if !self.ranges_ok.load(Ordering::SeqCst) || self.single.load(Ordering::SeqCst) {
            return;
        }
        let (total, remaining) = {
            let m = lock(&self.map);
            match m.total() {
                Some(t) => (t, m.journal_ranges()),
                None => return,
            }
        };
        let j = {
            let meta = lock(&self.meta);
            Journal::new(&self.key, total, meta.etag.clone(), meta.last_modified.clone(), remaining)
        };
        let (data, path, durable) = (self.data.clone(), self.journal.clone(), self.dl.config.durable);
        self.dirty.store(false, Ordering::SeqCst);
        let _ = tokio::task::spawn_blocking(move || {
            if durable {
                file::sync(&data)?;
            }
            j.save(&path)
        })
        .await;
    }
}

pub(crate) async fn run(
    dl: &Downloader,
    job: Job,
    progress: Arc<Progress>,
    control: Arc<Control>,
) -> Result<Outcome, Error> {
    match run_once(dl, job.clone(), progress.clone(), control.clone(), 32).await {
        Err(Error::FileChanged(why)) if !control.is_cancelled() => {
            if let Some(f) = &dl.events {
                f(&Event::Restarted { reason: why });
            }
            remove_partial_in(&job.dest, job.work_dir.as_deref());
            // Again on one connection: some servers' caches hold different
            // builds of the same file (arXiv's PDFs: same size, ETags
            // alternating between requests), so parts from several
            // connections can never agree, while one stream is one build.
            let fresh = Job { size_hint: None, ranges_hint: false, ..job };
            run_once(dl, fresh, progress, control, 1).await
        }
        r => r,
    }
}

fn load_resume(job: &Job, key: &str) -> Option<Journal> {
    let j = Journal::load(&job.journal())?;
    let len = std::fs::metadata(job.data()).ok()?.len();
    (j.key == key && len == j.total && job.size_hint.is_none_or(|t| t == j.total)).then_some(j)
}

async fn run_once(
    dl: &Downloader,
    job: Job,
    progress: Arc<Progress>,
    control: Arc<Control>,
    most_conns: usize,
) -> Result<Outcome, Error> {
    let mut cfg = dl.config.clone();
    cfg.connections = cfg.connections.min(most_conns);
    let conns = cfg.connections.clamp(1, 32);
    let min_split = cfg.min_split.max(64 * 1024);
    let key = job.resume_key.clone().unwrap_or_else(|| job.url.clone());
    let data = job.data();
    for dir in [job.dest.parent(), data.parent()].into_iter().flatten() {
        if !dir.as_os_str().is_empty() {
            std::fs::create_dir_all(dir)?;
        }
    }
    let mut meta = Meta::default();
    let (map, ranges_ok) = match load_resume(&job, &key) {
        Some(j) => {
            meta.etag = j.etag.clone();
            meta.last_modified = j.last_modified.clone();
            (SegmentMap::from_remaining(j.total, &j.remaining, min_split), true)
        }
        None => {
            remove_partial_in(&job.dest, job.work_dir.as_deref());
            match job.size_hint {
                Some(t) if job.ranges_hint && t > 0 => {
                    file::create(&data, Some(t))?;
                    // A link that dies within minutes is one piece: cut in
                    // eight and read by its one connection, each piece was a
                    // new request, and the last ones came too late (itch.io,
                    // 403 at 127 of 145 MB).
                    let parts = if expires_soon(&job.url) { 1 } else { conns };
                    (SegmentMap::even(t, parts, min_split), true)
                }
                _ => {
                    file::create(&data, None)?;
                    (SegmentMap::whole(None, min_split), false)
                }
            }
        }
    };
    let resumed = map.written();
    if let Some(t) = map.total() {
        progress.set_total(t);
    }
    progress.resumable.store(ranges_ok, Ordering::SeqCst);
    let dest_is_html = job
        .dest
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "html" | "htm" | "xhtml" | "shtml"));
    let run = Arc::new(Run {
        // With this run's own connection limit (`most_conns`).
        dl: {
            let mut d = dl.clone();
            d.config = cfg.clone();
            d
        },
        mirrors: Mutex::new(job.mirrors.clone()),
        has_mirrors: !job.mirrors.is_empty() || cfg.size_identity,
        url: RwLock::new(job.url.clone()),
        journal: job.journal(),
        data,
        key,
        map: Mutex::new(map),
        progress,
        control,
        cap: AtomicUsize::new(conns.min(OPEN_AT_ONCE).min(host_limit(&job.url).unwrap_or(usize::MAX))),
        grow_to: AtomicUsize::new(conns.min(OPEN_AT_ONCE).min(host_limit(&job.url).unwrap_or(usize::MAX))),
        last_cut: Mutex::new(Instant::now()),
        before_cuts: AtomicUsize::new(0),
        outage: AtomicUsize::new(0),
        host_cap: AtomicUsize::new(0),
        busy: AtomicU32::new(0),
        tail_stalls: AtomicU32::new(0),
        last_tail: Mutex::new(None),
        live: AtomicUsize::new(0),
        peak: AtomicUsize::new(0),
        proven: AtomicUsize::new(0),
        best_speed: Mutex::new(0.0),
        ranges_ok: AtomicBool::new(ranges_ok),
        wake: tokio::sync::Notify::new(),
        single: AtomicBool::new(false),
        no_range: AtomicBool::new(false),
        stats: Mutex::new(Vec::new()),
        speeds: Mutex::new(Vec::new()),
        meta: Mutex::new(meta),
        fail_streak: AtomicU32::new(0),
        last_progress: Mutex::new(Instant::now()),
        fatal: Mutex::new(None),
        stop: AtomicBool::new(false),
        refreshes: AtomicU32::new(0),
        refreshed: AtomicBool::new(false),
        refresh_lock: tokio::sync::Mutex::new(()),
        dirty: AtomicBool::new(false),
        resumed,
        dest_is_html,
        job,
    });
    if resumed > 0 {
        run.emit(Event::Resumed { bytes: resumed });
    }
    monitor(run).await
}

fn spawn_worker(run: &Arc<Run>, set: &mut tokio::task::JoinSet<()>) {
    let id = {
        let mut stats = lock(&run.stats);
        stats.push(Arc::new(WorkerStat::new()));
        lock(&run.speeds).push(0.0);
        stats.len() - 1
    };
    let live = run.live.fetch_add(1, Ordering::SeqCst) + 1;
    run.peak.fetch_max(live, Ordering::SeqCst);
    set.spawn(worker(run.clone(), id));
}

async fn monitor(run: Arc<Run>) -> Result<Outcome, Error> {
    let cfg = run.dl.config.clone();
    let mut set = tokio::task::JoinSet::new();
    let mut last_journal = Instant::now();
    let mut saving: Option<tokio::task::JoinHandle<()>> = None;
    let mut last_speed = Instant::now();
    let mut last_judge = Instant::now();
    let began = Instant::now();
    let mut last_pause = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or_else(Instant::now);
    let mut last_bytes: Vec<u64> = Vec::new();
    let mut growth = Growth::default();
    let mut last_grow = Instant::now();
    // The most connections: the job's, or what was asked while running.
    let mut configured = cfg.connections.clamp(1, 32).min(host_limit(&run.job.url).unwrap_or(32));
    loop {
        while set.try_join_next().is_some() {}
        if let Some(n) = run.control.take_connections() {
            // Asked by the user: held there, no more growth steps. Fewer
            // connections end as each finishes its current read (over_cap).
            configured = n;
            growth.done = true;
            run.grow_to.store(n, Ordering::SeqCst);
            run.cap.store(n, Ordering::SeqCst);
            // Fewer: the extra connections end their piece now (what they
            // hold goes back to the pool), not when it is done.
            let live = run.live.load(Ordering::SeqCst);
            if live > n {
                let stats = lock(&run.stats).clone();
                for s in stats.iter().filter(|s| s.active.load(Ordering::SeqCst)).take(live - n) {
                    s.restart.store(true, Ordering::SeqCst);
                }
                run.emit(Event::ConnectionsReduced { to: n, reason: "asked".into() });
            } else {
                run.emit(Event::ConnectionsAdded { to: n });
            }
            run.wake.notify_one();
        }
        if run.stopping() {
            break;
        }
        let (complete, claimable) = {
            let m = lock(&run.map);
            (m.is_complete(), m.claimable())
        };
        if complete && set.is_empty() {
            break;
        }
        // Open connections while there is work: one until the first reply
        // proves ranges work and names the size, then up to the cap.
        if !complete && claimable && !run.control.is_paused() {
            let parallel = run.ranges_ok.load(Ordering::SeqCst)
                && !run.single.load(Ordering::SeqCst)
                && lock(&run.map).total().is_some();
            let cap = run.cap.load(Ordering::SeqCst).max(1);
            while run.live.load(Ordering::SeqCst) < cap
                && (parallel || run.live.load(Ordering::SeqCst) == 0)
                && lock(&run.map).claimable()
            {
                spawn_worker(&run, &mut set);
                if !parallel {
                    break;
                }
            }
        }
        if set.is_empty() && !complete && !claimable {
            run.set_fatal(Error::Network("download stopped with data missing".into()));
            break;
        }
        run.snapshot();
        run.recover_cap();
        run.probe_cap(configured);
        // A pause stops every connection at once: no speed while paused, or
        // just after, says anything about a slow connection.
        if run.control.is_paused() {
            last_pause = Instant::now();
        }
        // Speeds every 200 ms (the loop's tick) in the first 1.5 s, then
        // every second as before. Measured once a second, a download
        // shorter than that never knew which connection crawled, so its
        // piece was never split (the file waited 0.6 s for it). Later on,
        // 200 ms windows are too noisy: healthy connections on a server
        // sharing one rate read as crawling and were split again and again.
        // Reopening slow connections is still judged once a second.
        let every = if began.elapsed() < Duration::from_millis(1500) { SPEED_EVERY } else { Duration::from_secs(1) };
        if last_speed.elapsed() >= every {
            let judge = last_judge.elapsed() >= Duration::from_secs(1)
                && last_pause.elapsed() >= cfg.slow_restart_after.unwrap_or_default() + Duration::from_secs(2);
            if judge {
                last_judge = Instant::now();
            }
            measure(&run, &cfg, &mut last_bytes, last_speed.elapsed(), judge);
            last_speed = Instant::now();
        }
        if last_grow.elapsed() >= Duration::from_millis(250) {
            grow(&run, configured, &mut growth);
            last_grow = Instant::now();
        }
        // The save (a disk flush, then the journal) runs beside the loop:
        // awaited here it held up new connections and speed checks.
        if run.dirty.load(Ordering::SeqCst)
            && last_journal.elapsed() >= cfg.journal_interval
            && !run.nearly_done(began)
            && saving.as_ref().is_none_or(|h| h.is_finished())
        {
            let r = run.clone();
            saving = Some(tokio::spawn(async move { r.save_journal().await }));
            last_journal = Instant::now();
        }
        if set.is_empty() {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = run.wake.notified() => {}
            }
        } else {
            tokio::select! {
                _ = tokio::time::sleep(TICK) => {}
                _ = set.join_next() => {}
                _ = run.wake.notified() => {}
            }
        }
    }

    // Stop or finish: let workers write what they have, then cut the rest.
    run.stop.store(true, Ordering::SeqCst);
    let grace = Instant::now() + Duration::from_secs(2);
    while !set.is_empty() && Instant::now() < grace {
        let _ = tokio::time::timeout(Duration::from_millis(100), set.join_next()).await;
    }
    set.abort_all();
    while set.join_next().await.is_some() {}
    // A periodic save still running finishes first: two saves at once
    // would race on the journal file.
    if let Some(h) = saving.take() {
        let _ = h.await;
    }
    run.snapshot();

    let fatal = lock(&run.fatal).take();
    let complete = lock(&run.map).is_complete();
    if let Some(e) = fatal {
        run.save_journal().await;
        return Err(e);
    }
    if !complete {
        run.save_journal().await;
        return Err(Error::Cancelled);
    }
    finish(&run).await
}

/// More connections while they help: with every allowed connection busy,
/// the speed is measured over GROW_TRIAL, a step of GROW_STEP is tried and
/// measured the same way, and growth goes on only while a step raised the
/// speed by GROW_GAIN; the first step that did not ends it. Measured as
/// bytes received over each window (not the smoothed per-second speeds,
/// which still rise while a download warms up).
#[derive(Default)]
struct Growth {
    /// The window being measured: bytes received when it began, and when.
    window: Option<(u64, Instant)>,
    /// The speed before the step being tried (None: measuring the base).
    before: Option<f64>,
    /// When every allowed connection was first running: the window starts
    /// a moment later, past the burst new connections bring (their first
    /// bytes arrive at once and read as a gain that is not there).
    ready_at: Option<Instant>,
    /// The connections before the step being tried.
    from_conns: usize,
    done: bool,
}

fn grow(run: &Run, configured: usize, g: &mut Growth) {
    if g.done || run.single.load(Ordering::SeqCst) || !run.ranges_ok.load(Ordering::SeqCst) {
        return;
    }
    let to = run.grow_to.load(Ordering::SeqCst);
    let cap = run.cap.load(Ordering::SeqCst);
    if cap < to {
        // A server limit was met: no more steps.
        g.done = true;
        return;
    }
    let bytes: u64 = lock(&run.stats).iter().map(|s| s.bytes.load(Ordering::SeqCst)).sum();
    let live = run.live.load(Ordering::SeqCst);
    let left = {
        let m = lock(&run.map);
        m.total().map(|t| t.saturating_sub(m.written())).unwrap_or(0)
    };
    if to >= configured || left < GROW_MIN_LEFT {
        return;
    }
    // A window starts with every allowed connection running, and goes on
    // through the moment a connection takes its next part (the count dips
    // by one or two then; restarting the window there never let it end).
    if live + GROW_STEP < to || (g.window.is_none() && live < to) {
        g.window = None;
        g.ready_at = None;
        return;
    }
    if g.window.is_none() && g.ready_at.get_or_insert_with(Instant::now).elapsed() < GROW_SETTLE {
        return;
    }
    let Some((from, since)) = g.window else {
        g.window = Some((bytes, Instant::now()));
        return;
    };
    if since.elapsed() < if g.before.is_none() { GROW_BASE } else { GROW_TRIAL } {
        return;
    }
    let rate = bytes.saturating_sub(from) as f64 / since.elapsed().as_secs_f64();
    if let Some(before) = g.before {
        // The gain a step must bring grows with the step: a third of what
        // the added connections would bring if each were capped (8 → 12:
        // +17%, 12 → 16: +11%), never under GROW_GAIN. A flat 10% let
        // measuring noise on a busy machine pass for a gain on a server
        // whose speed more connections cannot raise.
        let prev = g.from_conns.max(1) as f64;
        let wanted = (1.0 + (to as f64 - prev) / prev / 3.0).max(GROW_GAIN);
        if rate < before * wanted {
            g.done = true;
            run.emit(Event::ConnectionsSettled { at: to });
            return;
        }
    }
    // The base (or a step that helped): try the next step.
    let next = (to + GROW_STEP.max(to / 2)).min(configured);
    g.before = Some(rate);
    g.from_conns = to;
    g.window = None;
    g.ready_at = None;
    run.grow_to.store(next, Ordering::SeqCst);
    run.cap.fetch_max(next, Ordering::SeqCst);
    run.wake.notify_one();
    run.emit(Event::ConnectionsAdded { to: next });
}

/// Speeds per connection, and reopening the very slow ones.
fn measure(run: &Run, cfg: &crate::Config, last: &mut Vec<u64>, dt: Duration, judge: bool) {
    let stats = lock(&run.stats).clone();
    let mut speeds = lock(&run.speeds);
    last.resize(stats.len(), 0);
    speeds.resize(stats.len(), 0.0);
    let secs = dt.as_secs_f64().max(0.001);
    let streaming = stats.iter().filter(|s| s.active.load(Ordering::SeqCst) && s.streaming.load(Ordering::SeqCst)).count();
    run.proven.fetch_max(streaming, Ordering::SeqCst);
    for (i, s) in stats.iter().enumerate() {
        let b = s.bytes.load(Ordering::SeqCst);
        let inst = (b - last[i]) as f64 / secs;
        last[i] = b;
        speeds[i] = if speeds[i] == 0.0 { inst } else { 0.4 * speeds[i] + 0.6 * inst };
    }
    let best = speeds.iter().copied().fold(0.0_f64, f64::max);
    lock(&run.map).set_speeds(speeds.clone(), best);
    let best = {
        let mut b = lock(&run.best_speed);
        *b = b.max(best);
        *b
    };
    let Some(after) = cfg.slow_restart_after.filter(|_| judge) else { return };
    let active: Vec<usize> = (0..stats.len()).filter(|&i| stats[i].active.load(Ordering::SeqCst)).collect();
    if active.is_empty() {
        return;
    }
    // Compared with the others while there are enough of them, else with
    // the fastest this download has gone (the last two crawling alone).
    // Never below half the best: when every connection still running is a
    // crawling one, their own median would call none of them slow.
    let median = if active.len() >= 3 {
        let mut v: Vec<f64> = active.iter().map(|&i| speeds[i]).collect();
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    } else {
        0.0
    }
    .max(best * 0.5);
    if median <= 0.0 {
        return;
    }
    // Every connection crawling at once is the network or the server (a
    // phone between cells, a server holding back everyone), not one bad
    // connection: reopening them all only adds handshakes and refusals.
    let fastest_now = active.iter().map(|&i| speeds[i]).fold(0.0_f64, f64::max);
    if fastest_now < best * 0.1 {
        return;
    }
    // Anything a crawling connection holds past half a megabyte is worth a
    // fresh connection (the file waits for its slowest part).
    let big = 512 * 1024;
    let m = lock(&run.map);
    let mut reopened = false;
    for &i in &active {
        let s = &stats[i];
        let owns_big = m.segments().iter().any(|seg| seg.owner == Some(i) && seg.remaining() >= big);
        let recent = lock(&s.last_restart).is_some_and(|t| t.elapsed() < Duration::from_secs(30));
        if owns_big && !recent && speeds[i] < cfg.slow_ratio * median && lock(&s.started).elapsed() >= after {
            // One reopen per judgement: a burst of them is a burst of new
            // TLS handshakes the server may count against us.
            if std::mem::replace(&mut reopened, true) {
                break;
            }
            s.restart.store(true, Ordering::SeqCst);
            *lock(&s.last_restart) = Some(Instant::now());
            run.emit(Event::SlowRestart { worker: i });
        }
    }
}

fn data_gone() -> Error {
    Error::Io(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "the unfinished file was deleted or moved while it was downloading; press Resume to download it again",
    ))
}

async fn finish(run: &Arc<Run>) -> Result<Outcome, Error> {
    run.keep_host_cap();
    if !run.data.exists() {
        return Err(data_gone());
    }
    let (size, total_known) = {
        let m = lock(&run.map);
        (m.total().unwrap_or_else(|| m.written()), m.total().is_some())
    };
    let data = run.data.clone();
    // No flush to the disk here: the journal is removed below, so nothing
    // relies on the data being on the disk yet, and Windows writes its
    // cache out by itself within seconds. Forcing it cost up to a second
    // at the end of a 1 GB download, varying run to run (MDM, IDM and
    // browsers do not flush either). The periodic save still flushes
    // before each journal, so a resume never trusts data still in memory.
    if !total_known {
        tokio::task::spawn_blocking(move || file::set_len(&data, size))
            .await
            .map_err(|e| Error::Io(std::io::Error::other(e)))??;
    }
    let head = file::read_head(&run.data, 512);
    let detected = sniff::sniff(&head);
    if detected == Some("html") && run.dl.config.reject_html && !run.dest_is_html {
        return Err(Error::HtmlPage);
    }
    if tokio::fs::rename(&run.data, &run.job.dest).await.is_err() {
        let _ = tokio::fs::remove_file(&run.job.dest).await;
        if tokio::fs::rename(&run.data, &run.job.dest).await.is_err() {
            // Work folder on another drive: copy, then drop the working copy.
            tokio::fs::copy(&run.data, &run.job.dest).await?;
            let _ = tokio::fs::remove_file(&run.data).await;
        }
    }
    let _ = tokio::fs::remove_file(&run.journal).await;
    let meta = lock(&run.meta);
    Ok(Outcome {
        path: run.job.dest.clone(),
        size,
        final_url: run.url.read().unwrap_or_else(|e| e.into_inner()).clone(),
        content_type: meta.content_type.clone(),
        filename: meta.filename.clone(),
        resumed: run.resumed,
        peak_connections: run.peak.load(Ordering::SeqCst),
        url_refreshed: run.refreshed.load(Ordering::SeqCst),
        detected,
        last_modified: meta.last_modified.clone(),
    })
}

/// Drops the live count when a worker ends (unless `over_cap` already did).
struct LiveGuard<'a>(&'a Run, bool);

impl Drop for LiveGuard<'_> {
    fn drop(&mut self) {
        if !self.1 {
            self.0.live.fetch_sub(1, Ordering::SeqCst);
        }
        // A connection ending may leave work another can take now.
        self.0.wake.notify_one();
    }
}

async fn worker(run: Arc<Run>, w: usize) {
    let mut guard = LiveGuard(&run, false);
    let stat = lock(&run.stats)[w].clone();
    let _permit = match &run.dl.gate {
        Some(g) => g.clone().acquire_owned().await.ok(),
        None => None,
    };
    let mut out: Option<Arc<std::fs::File>> = None;
    // This connection's failures in a row that brought nothing in.
    let mut quiet_fails = 0u32;
    loop {
        if run.stopping() {
            break;
        }
        if run.over_cap() {
            guard.1 = true;
            break;
        }
        while run.control.is_paused() && !run.stopping() {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        let claim = {
            let speeds = lock(&run.speeds).clone();
            let want = run.control.playing_at();
            lock(&run.map).claim_near(w, &|i| speeds.get(i).copied().unwrap_or(0.0), want)
        };
        let Some(claim) = claim else { break };
        // A new request can run at a very different speed (another server
        // slot, another path): its speed is measured afresh, or a connection
        // fast on its last piece hides that its new one crawls.
        if let Some(v) = lock(&run.speeds).get_mut(w) {
            *v = 0.0;
        }
        run.emit(Event::Connecting { worker: w, from: claim.pos, to: claim.end });
        *lock(&stat.started) = Instant::now();
        stat.restart.store(false, Ordering::SeqCst);
        stat.active.store(true, Ordering::SeqCst);
        let mirror = run.mirror_for(w);
        let res = fetch(&run, w, &stat, claim, &mut out, mirror.as_deref()).await;
        // A mirror that refuses or serves something else is dropped; the
        // segment goes back to the pool for the main URL or another mirror.
        let res = match (res, mirror) {
            (Err(f), Some(m)) if !matches!(f, Fail::Cancelled | Fail::Retry { progressed: true, .. }) => {
                let why = match &f {
                    Fail::Fatal(e) => e.to_string(),
                    Fail::Refused { status, .. } => format!("HTTP {status}"),
                    Fail::Retry { msg, .. } => msg.clone(),
                    Fail::Throttled { status, .. } => format!("HTTP {status}"),
                    _ => "ignores ranges".into(),
                };
                run.drop_mirror(&m, &why);
                Ok(())
            }
            (r, _) => r,
        };
        stat.active.store(false, Ordering::SeqCst);
        stat.streaming.store(false, Ordering::SeqCst);
        lock(&run.map).release(claim.id, w);
        if matches!(res, Ok(()) | Err(Fail::Retry { progressed: true, .. })) {
            quiet_fails = 0;
        }
        match res {
            Ok(()) => {}
            Err(Fail::Cancelled) => break,
            Err(Fail::Fatal(e)) => {
                run.set_fatal(e);
                break;
            }
            Err(Fail::RangeIgnored) => break,
            Err(Fail::Retry { msg, progressed }) => {
                // Nothing came through while other connections are working
                // (or just were): that is the server's connection limit, not
                // a broken link. The last connection keeps trying instead.
                // One such failure is usually a hiccup (a lost SYN, a slow
                // TLS handshake): try again shortly, and give the slot up
                // only when it keeps happening on this connection.
                let live = run.live.load(Ordering::SeqCst);
                let recent = lock(&run.last_progress).elapsed() < cfg_stall(&run) * 2;
                if !progressed && live > 1 && (run.others_healthy(w) || recent) {
                    quiet_fails += 1;
                    // No answer at all while others stream is the server's
                    // connection limit (it takes the socket and stays
                    // silent): give the slot up now, retrying only waits.
                    let ignored = msg.starts_with("no answer");
                    if ignored || quiet_fails >= QUIET_FAILS_BEFORE_CUT {
                        run.before_cuts.fetch_max(live, Ordering::SeqCst);
                        run.reduce_cap(live.saturating_sub(1), format!("the server did not take another connection ({msg})"));
                        break;
                    }
                    run.emit(Event::Retry { worker: w, error: msg });
                    run.nap(backoff(quiet_fails)).await;
                    continue;
                }
                if !progressed && live <= 1 {
                    run.outage.fetch_max(run.before_cuts.load(Ordering::SeqCst), Ordering::SeqCst);
                }
                match run.note_failure(progressed, msg, w) {
                    // Cut after bringing data in: reconnect at once (the
                    // half-second wait cost every cut on a server that drops
                    // connections). Only cuts with nothing in back off.
                    Some(_) if progressed => {}
                    Some(streak) => run.nap(backoff(streak)).await,
                    None => break,
                }
            }
            Err(Fail::Throttled { status, retry_after }) => {
                let cap = run.cap.load(Ordering::SeqCst);
                // "Busy" while other connections are receiving data is the
                // server's per-client limit: settle on the ones that work
                // (halving on every refusal fell to one connection).
                let working = run.streaming_count(w);
                if working > 0 {
                    // Never below what the server has already served at
                    // once: a connection asking for its next piece is often
                    // refused only because its last one is not closed yet.
                    let allowed = working.max(run.proven.load(Ordering::SeqCst));
                    run.reduce_cap(allowed, format!("the server allows {allowed} connection(s) (HTTP {status})"));
                    break;
                }
                // 503 with nothing working is the server being down for a
                // moment, not this download asking too much (429).
                let down = status == 503 && retry_after.is_none();
                let tries = run.busy.fetch_add(1, Ordering::SeqCst);
                if down {
                    run.outage.fetch_max(cap, Ordering::SeqCst);
                }
                if cap > 1 {
                    run.reduce_cap(cap / 2, format!("the server is throttling (HTTP {status})"));
                } else if run.note_failure(false, format!("server is throttling (HTTP {status})"), w).is_none() {
                    *lock(&run.fatal) = Some(Error::Throttled { status });
                    break;
                }
                let wait = retry_after.unwrap_or_else(|| {
                    let streak = run.fail_streak.load(Ordering::SeqCst);
                    if down { backoff(streak.max(tries / 2)) } else { old_wait(streak.max(2)) }
                });
                run.nap(wait.min(Duration::from_secs(60))).await;
            }
            Err(Fail::Refused { status, url }) => {
                if run.on_refused(w, status, &url).await.is_err() {
                    break;
                }
            }
        }
    }
}

fn cfg_stall(run: &Run) -> Duration {
    run.dl.config.stall_timeout
}

fn backoff(streak: u32) -> Duration {
    old_wait(streak).min(LONGEST_WAIT)
}

fn old_wait(streak: u32) -> Duration {
    Duration::from_millis(500u64 << streak.min(6)).min(Duration::from_secs(30))
}

enum End {
    Body,
    Reached,
    Restart,
}

async fn fetch(
    run: &Arc<Run>,
    w: usize,
    stat: &WorkerStat,
    claim: Claim,
    out: &mut Option<Arc<std::fs::File>>,
    mirror: Option<&str>,
) -> Result<(), Fail> {
    let cfg = &run.dl.config;
    let url = match mirror {
        Some(m) => m.to_string(),
        None => run.url.read().unwrap_or_else(|e| e.into_inner()).clone(),
    };
    let Claim { id, pos, end } = claim;
    // A short-lived link is read to the end in one request.
    let req_end = match cfg.max_request.filter(|_| !expires_soon(&run.job.url)) {
        Some(mr) => end.min(pos.saturating_add(mr.max(64 * 1024))),
        None => end,
    };
    let range = if req_end == OPEN_END {
        format!("bytes={pos}-")
    } else {
        format!("bytes={pos}-{}", req_end - 1)
    };
    let plain = pos == 0 && run.no_range.load(Ordering::SeqCst);
    let mut req = (run.dl.request)(&url);
    if !plain {
        req = req.header(reqwest::header::RANGE, range);
        // Resuming (or any later part): "only if it is still the same
        // file". A server whose file changed then answers with the whole new
        // file (200, new ETag/date), which `check_validators` turns into "the
        // file changed" instead of new bytes landing next to old ones.
        if let Some(v) = run.if_range() {
            req = req.header(reqwest::header::IF_RANGE, v);
        }
    }
    let send = req.send();
    let answer = if run.others_healthy(w) { cfg.stall_timeout.min(BUSY_ANSWER) } else { cfg.stall_timeout };
    let resp = match tokio::time::timeout(answer, send).await {
        Err(_) => {
            return Err(Fail::Retry { msg: format!("no answer in {}s", answer.as_secs()), progressed: false })
        }
        Ok(Err(e)) => return Err(Fail::Retry { msg: format!("network: {e}"), progressed: false }),
        Ok(Ok(r)) => r,
    };
    let status = resp.status().as_u16();
    match status {
        200 | 206 => {}
        416 => {
            let total = lock(&run.map).total();
            if total.is_some_and(|t| pos >= t) {
                return Ok(());
            }
            return Err(Fail::Fatal(Error::FileChanged("the server rejected the byte range (HTTP 416)".into())));
        }
        429 | 503 => {
            let retry_after = resp
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.trim().parse::<u64>().ok())
                .map(Duration::from_secs);
            return Err(Fail::Throttled { status, retry_after });
        }
        // A server that refuses the Range header itself (it answers the
        // same link without one): once, from the start, one plain request.
        400 if pos == 0 && !run.no_range.swap(true, Ordering::SeqCst) => {
            run.go_single();
            return Err(Fail::Retry {
                msg: "the server refuses byte ranges (HTTP 400): downloading it in one request".into(),
                progressed: false,
            });
        }
        401 | 403 | 404 | 410 | 451 => return Err(Fail::Refused { status, url }),
        408 | 425 | 500..=599 => {
            return Err(Fail::Retry { msg: format!("HTTP {status}"), progressed: false })
        }
        _ => return Err(Fail::Fatal(Error::Http { status, url })),
    }

    let h = resp.headers();
    let text = |name: reqwest::header::HeaderName| h.get(name).and_then(|v| v.to_str().ok()).map(str::to_string);
    let etag = text(reqwest::header::ETAG);
    let lm = text(reqwest::header::LAST_MODIFIED);
    let ctype = text(reqwest::header::CONTENT_TYPE);
    let disposition = text(reqwest::header::CONTENT_DISPOSITION);
    let partial = status == 206;
    let mut skip = 0u64;
    let expected: Option<u64>;
    if partial {
        match text(reqwest::header::CONTENT_RANGE).as_deref().and_then(parse_content_range) {
            Some((a, b, total)) => {
                if a != pos {
                    return Err(Fail::Retry {
                        msg: format!("the server sent bytes from {a} instead of {pos}"),
                        progressed: false,
                    });
                }
                expected = Some(b.saturating_sub(a) + 1);
                run.learn(total, true)?;
            }
            None if pos == 0 => {
                expected = resp.content_length();
                run.learn(None, false)?;
            }
            None => {
                return Err(Fail::Retry { msg: "206 reply without Content-Range".into(), progressed: false });
            }
        }
    } else {
        // 200: the server ignored our Range.
        expected = resp.content_length();
        let multi = lock(&run.map).segments().len() > 1;
        if pos > 0 || multi {
            run.go_single();
        }
        // Nothing is on disk yet: let this one stream carry the whole file
        // instead of re-reading the start for every segment.
        if pos == 0 && multi {
            lock(&run.map).absorb(id);
        }
        run.learn(expected, false)?;
        if pos > 0 {
            if run.live.load(Ordering::SeqCst) > 1 {
                return Err(Fail::RangeIgnored);
            }
            skip = pos;
        }
    }
    run.check_validators(etag, lm)?;
    stat.streaming.store(true, Ordering::SeqCst);
    {
        let mut meta = lock(&run.meta);
        if meta.content_type.is_none() {
            meta.content_type = ctype.clone();
        }
        if meta.filename.is_none() {
            meta.filename = disposition.as_deref().and_then(disposition_name);
        }
    }
    if cfg.reject_html
        && !run.dest_is_html
        && ctype.as_deref().is_some_and(|c| c.to_ascii_lowercase().contains("text/html"))
    {
        return Err(Fail::Fatal(Error::HtmlPage));
    }
    // Follow-up requests go straight to the redirect target (one round trip
    // less); a refusal there falls back to the original URL.
    let landed = resp.url().as_str().to_string();
    if landed != url && mirror.is_none() {
        let mut cur = run.url.write().unwrap_or_else(|e| e.into_inner());
        if *cur == url {
            *cur = landed;
        }
    }

    let mut buf: Vec<u8> = Vec::with_capacity(cfg.write_buffer);
    let mut wr = Writer::new(cfg.write_buffer);
    let mut buf_off = pos;
    let mut got = 0u64;
    let mut body_bytes = 0u64;
    let mut stream = resp.bytes_stream();
    let ended: Result<End, Fail> = loop {
        if run.stopping() {
            break Err(Fail::Cancelled);
        }
        while run.control.is_paused() && !run.stopping() {
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
        if stat.restart.swap(false, Ordering::SeqCst) {
            break Ok(End::Restart);
        }
        // Wait for the next chunk in short steps (`next()` is safe to drop
        // and call again): a restart request is seen within half a second
        // even on a dead socket, and a connection silent for SOFT_STALL while
        // others stream is replaced instead of waiting out the stall timeout.
        enum Next<T> {
            Item(T),
            BodyEnd,
            Interrupted,
            Stalled(Duration),
        }
        // A chunk already waiting is taken at once: a timer for every
        // chunk (about 100,000 per gigabyte) cost CPU the transfer needs.
        let ready = futures_util::FutureExt::now_or_never(stream.next());
        let waited = Instant::now();
        let next = if let Some(r) = ready {
            match r {
                Some(item) => Next::Item(item),
                None => Next::BodyEnd,
            }
        } else { loop {
            match tokio::time::timeout(WAKE, stream.next()).await {
                Ok(Some(item)) => break Next::Item(item),
                Ok(None) => break Next::BodyEnd,
                Err(_) => {
                    let quiet = waited.elapsed();
                    if run.stopping() || stat.restart.load(Ordering::SeqCst) {
                        break Next::Interrupted;
                    }
                    // Others received data while this one was silent (or
                    // still are): the server is fine, this connection is dead.
                    let server_alive = run.streaming_count(w) > 0 || lock(&run.last_progress).elapsed() < quiet;
                    // Nothing else to fetch: the file waits for this one.
                    // Several that went silent together count once.
                    let last = *lock(&run.last_tail);
                    let together = last.is_some_and(|t| waited < t);
                    let tail = TAIL_STALL * (1 << run.tail_stalls.load(Ordering::SeqCst).saturating_sub(together as u32).min(4));
                    if quiet >= tail && got > 0 && lock(&run.last_progress).elapsed() + TAIL_STALL / 2 < quiet && !lock(&run.map).claimable() {
                        if !together {
                            run.tail_stalls.fetch_add(1, Ordering::SeqCst);
                            *lock(&run.last_tail) = Some(Instant::now());
                        }
                        break Next::Stalled(quiet);
                    }
                    if quiet >= cfg.stall_timeout || (quiet >= SOFT_STALL && server_alive) {
                        break Next::Stalled(quiet);
                    }
                }
            }
        } };
        let chunk = match next {
            Next::Interrupted => continue, // stop / restart: handled at the top of the loop
            Next::Stalled(quiet) => {
                break Err(Fail::Retry { msg: format!("stalled: no data for {}s", quiet.as_secs()), progressed: got > 0 })
            }
            Next::BodyEnd => break Ok(End::Body),
            Next::Item(Err(e)) => break Err(Fail::Retry { msg: format!("network: {e}"), progressed: got > 0 }),
            Next::Item(Ok(b)) => b,
        };
        body_bytes += chunk.len() as u64;
        let mut data = &chunk[..];
        if skip > 0 {
            let cut = (skip as usize).min(data.len());
            data = &data[cut..];
            skip -= cut as u64;
            if data.is_empty() {
                continue;
            }
        }
        let acc = lock(&run.map).take(id, w, data.len() as u64) as usize;
        if acc > 0 {
            buf.extend_from_slice(&data[..acc]);
            got += acc as u64;
            stat.bytes.fetch_add(acc as u64, Ordering::SeqCst);
            stat.last_byte.store(now_ms(), Ordering::Relaxed);
            if let Some(l) = &run.dl.limiter {
                l.consume(acc as u64).await;
            }
        }
        if acc < data.len() {
            break Ok(End::Reached);
        }
        // A very fast connection writes four times as much at once: fewer
        // writes keep a disk that is the slowest part from falling behind.
        // The others write sooner, so a crash costs them little.
        if buf.len() >= cfg.write_buffer
            && (buf.len() >= cfg.write_buffer * 4 || lock(&run.speeds).get(w).copied().unwrap_or(0.0) < 32e6)
        {
            if let Err(e) = flush(run, out, id, &mut buf, &mut buf_off, &mut wr).await {
                break Err(Fail::Fatal(Error::Io(e)));
            }
        }
    };
    // Whatever happened, what was received goes to disk and is recorded.
    let written = match flush(run, out, id, &mut buf, &mut buf_off, &mut wr).await {
        Ok(()) => wr.settle(run, id).await,
        Err(e) => {
            let _ = wr.settle(run, id).await;
            Err(e)
        }
    };
    if let Err(e) = written {
        return Err(Fail::Fatal(Error::Io(e)));
    }
    // Its part was split and it reached the new end: when little of this
    // reply is left, read it to the end (and drop it) so the connection,
    // its TLS session and its grown TCP window go back to the pool for the
    // next part instead of a new handshake.
    if matches!(ended, Ok(End::Reached)) {
        if let Some(left) = expected.map(|x| x.saturating_sub(body_bytes)) {
            let speed = lock(&run.speeds).get(w).copied().unwrap_or(0.0);
            // Only while there is another piece this connection could
            // fetch, and never past the moment the download is whole: the
            // finish waits for every connection, and a drain still running
            // then held a finished download for 0.6 s.
            let reusable = || {
                let m = lock(&run.map);
                m.claimable() && !m.is_complete()
            };
            if left > 0 && left <= drain_budget(speed) && reusable() {
                let until = Instant::now() + DRAIN_TIME;
                let mut n = 0u64;
                while n < left && Instant::now() < until && !run.stopping() && reusable() {
                    match tokio::time::timeout(Duration::from_millis(50), stream.next()).await {
                        Ok(Some(Ok(c))) => n += c.len() as u64,
                        Ok(_) => break,
                        Err(_) => {}
                    }
                }
            }
        }
    }
    drop(stream);
    match ended? {
        End::Reached | End::Restart => Ok(()),
        End::Body => {
            let (p, e) = lock(&run.map).bounds(id).unwrap_or((0, 0));
            if p >= e {
                return Ok(());
            }
            if e == OPEN_END {
                if expected.is_some_and(|x| body_bytes < x) {
                    return Err(Fail::Retry {
                        msg: format!("connection ended early (got {body_bytes} of {} bytes)", expected.unwrap_or(0)),
                        progressed: got > 0,
                    });
                }
                lock(&run.map).close_open(id);
                return Ok(());
            }
            if expected.is_some_and(|x| body_bytes >= x) {
                // The server sent everything it promised, just less than we
                // asked for (or a max_request window ended): carry on.
                return Ok(());
            }
            Err(Fail::Retry {
                msg: format!("connection ended early (got {got} of {} bytes)", e - pos),
                progressed: got > 0,
            })
        }
    }
}

/// One connection's disk writes: at most one in flight on a blocking thread
/// while the connection keeps reading into its other buffer (awaiting each
/// write stopped the socket for the length of every 512 KiB write).
struct Writer {
    /// The write in flight, and the file offset its data ends at.
    pending: Option<(tokio::task::JoinHandle<std::io::Result<Vec<u8>>>, u64)>,
    /// The buffer the last finished write gave back, reused for the next.
    spare: Vec<u8>,
}

impl Writer {
    fn new(cap: usize) -> Self {
        Self { pending: None, spare: Vec::with_capacity(cap) }
    }

    /// Wait for the write in flight, then record its bytes as on disk.
    async fn settle(&mut self, run: &Arc<Run>, id: u64) -> std::io::Result<()> {
        let Some((task, end)) = self.pending.take() else { return Ok(()) };
        let mut data = task.await.map_err(std::io::Error::other)??;
        data.clear();
        self.spare = data;
        lock(&run.map).mark_written(id, end);
        run.dirty.store(true, Ordering::SeqCst);
        run.fail_streak.store(0, Ordering::SeqCst);
        *lock(&run.last_progress) = Instant::now();
        Ok(())
    }
}

/// Hand the buffer to a blocking thread to write at its offset, after the
/// previous write (so they are recorded in order). `buf` comes back empty,
/// ready to fill while this write runs; [`Writer::settle`] finishes it.
async fn flush(
    run: &Arc<Run>,
    out: &mut Option<Arc<std::fs::File>>,
    id: u64,
    buf: &mut Vec<u8>,
    off: &mut u64,
    wr: &mut Writer,
) -> std::io::Result<()> {
    wr.settle(run, id).await?;
    if buf.is_empty() {
        return Ok(());
    }
    let f = match out {
        Some(f) => f.clone(),
        None => {
            let f = Arc::new(file::open_writer(&run.data)?);
            *out = Some(f.clone());
            f
        }
    };
    let data = std::mem::replace(buf, std::mem::take(&mut wr.spare));
    let at = *off;
    *off += data.len() as u64;
    let task = tokio::task::spawn_blocking(move || file::write_all_at(&f, &data, at).map(|_| data));
    wr.pending = Some((task, *off));
    Ok(())
}

#[cfg(test)]
mod expiry_tests {
    use super::*;

    #[test]
    fn short_lived_signed_links_are_recognised() {
        assert_eq!(signature_time("19700101T000000Z"), Some(0));
        assert_eq!(signature_time("20000301T000000Z"), Some(951_868_800));
        let now = chrono_like_now();
        let soon = format!("https://bucket.s3.amazonaws.com/f.zip?X-Amz-Date={now}&X-Amz-Expires=60&X-Amz-Signature=ab");
        assert!(expires_soon(&soon));
        assert_eq!(host_limit(&soon), Some(1));
        let later = format!("https://bucket.s3.amazonaws.com/f.zip?X-Amz-Date={now}&X-Amz-Expires=86400");
        assert!(!expires_soon(&later));
        assert!(expires_soon("https://storage.googleapis.com/b/f?X-Goog-Expires=300"));
        assert!(!expires_soon("https://example.com/file.zip?expires=60"));
        assert!(!expires_soon("https://example.com/file.zip"));
        // Over: said only when the link names when it was signed.
        assert_eq!(link_expired("https://b.r2.example/f?X-Amz-Date=20200101T000000Z&X-Amz-Expires=60"), Some(60));
        assert_eq!(link_expired(&soon), None);
        assert_eq!(link_expired("https://storage.googleapis.com/b/f?X-Goog-Expires=300"), None);
    }

    /// Now as a signature time (UTC), worked out without a date crate.
    fn chrono_like_now() -> String {
        let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i64;
        let (days, rem) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));
        // civil_from_days
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let y = yoe + era * 400 + i64::from(m <= 2);
        format!("{y:04}{m:02}{d:02}T{:02}{:02}{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_range() {
        assert_eq!(parse_content_range("bytes 0-99/1000"), Some((0, 99, Some(1000))));
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, 9, None)));
        assert_eq!(parse_content_range("bytes */1000"), None);
        assert_eq!(parse_content_range("items 0-1/2"), None);
    }

    #[test]
    fn disposition() {
        assert_eq!(disposition_name("attachment; filename=\"a b.zip\""), Some("a b.zip".into()));
        assert_eq!(
            disposition_name("attachment; filename=\"x.bin\"; filename*=UTF-8''%E0%A6%95.mp4"),
            Some("ক.mp4".into())
        );
        assert_eq!(disposition_name("inline"), None);
    }
}
