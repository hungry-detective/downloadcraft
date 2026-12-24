//! Remote control: a small web server on the local network that a phone (or
//! any browser) uses to see the downloads, add links and magnets, and pause,
//! resume or remove them.
//!
//! - Off until it is switched on (Settings → Remote control, or `--server`).
//! - A device pairs once with a 6-digit code shown in Settings (valid for ten
//!   minutes, one use); it then holds a random token, sent as
//!   `Authorization: Bearer …` with every request. Only the token's SHA-256
//!   is stored. Pairing attempts are rate-limited.
//! - The server speaks to the app through the same shared files the browser
//!   connection and the progress windows use (`queue.json`, `wake.json`,
//!   `cmd.json`), so it works the same with the window open, in the tray, or
//!   with no window at all (server mode, `crate::server`).

use crate::model::{config_dir, DownloadItem, Status};
use anyhow::{Context, Result};
use axum::extract::{Json, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Default port.
pub const DEFAULT_PORT: u16 = 8765;
/// How long a pairing code works.
const CODE_SECS: i64 = 600;

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Device {
    pub name: String,
    /// SHA-256 of the device's token (hex).
    pub token_sha: String,
    pub added: String,
}

#[derive(Serialize, Deserialize, Default)]
pub struct RemoteFile {
    /// The current pairing code and when it stops working (Unix seconds).
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub code_until: i64,
    #[serde(default)]
    pub devices: Vec<Device>,
}

fn file_path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("remote.json"))
}

pub fn load() -> RemoteFile {
    file_path().and_then(|p| crate::model::read_kept(&p)).unwrap_or_default()
}

fn save(f: &RemoteFile) {
    if let Some(p) = file_path() {
        crate::model::write_kept(&p, f);
    }
}

fn now() -> i64 {
    chrono::Local::now().timestamp()
}

fn sha_hex(s: &str) -> String {
    Sha256::digest(s.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// A fresh pairing code (and the old one stops working).
pub fn new_code() -> String {
    use rand::Rng;
    let code = format!("{:06}", rand::rng().random_range(0..1_000_000u32));
    let mut f = load();
    f.code = code.clone();
    f.code_until = now() + CODE_SECS;
    save(&f);
    code
}

/// The pairing code while it still works, and its seconds left.
/// What a pairing QR code holds: `dcpair://<ip>:<port>?code=..&name=..&s=http`.
/// The phone's scanner reads it and pairs without typing.
/// Where a file sent from another device goes: the save folder, in its
/// category folder (Video, Music, ...) when that option is on, like downloads.
pub(crate) fn folder_for(name: &str) -> std::path::PathBuf {
    sent_dir(&crate::confirm::load_prefs(), name).into()
}

fn sent_dir(prefs: &crate::confirm::UiPrefs, name: &str) -> String {
    let mut dir = std::path::PathBuf::from(&prefs.save_dir);
    // A card's folder the app cannot write to itself: received files stay on
    // the phone's storage.
    #[cfg(target_os = "android")]
    if crate::android::tree_holds(&dir) {
        dir = crate::android::downloads_dir().map(Into::into).unwrap_or(dir);
    }
    if prefs.category_folders && !name.trim().is_empty() {
        dir.push(crate::model::category_of(name));
    }
    dir.to_string_lossy().to_string()
}

pub fn pair_link() -> Option<String> {
    let (code, _) = current_code()?;
    let ip = lan_address()?;
    let port = crate::model::ui_pref_str("remote_port", "").trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(DEFAULT_PORT);
    let scheme = if https_on() { "https" } else { "http" };
    let name: String = crate::sendto::this_computer().chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c.to_string() } else { format!("%{:02X}", c as u32 & 0xFF) }).collect();
    Some(format!("dcpair://{ip}:{port}?code={code}&name={name}&s={scheme}"))
}

/// A pairing link read back: (address with scheme, code, name).
pub fn parse_pair_link(text: &str) -> Option<(String, String, String)> {
    let rest = text.trim().strip_prefix("dcpair://")?;
    let (host, query) = rest.split_once('?').unwrap_or((rest, ""));
    let mut code = String::new();
    let mut name = String::new();
    let mut scheme = "http".to_string();
    for kv in query.split('&') {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v = percent_decode(v);
        match k {
            "code" => code = v,
            "name" => name = v,
            "s" if v == "https" => scheme = v,
            _ => {}
        }
    }
    if host.is_empty() || code.is_empty() {
        return None;
    }
    Some((format!("{scheme}://{host}"), code, name))
}

/// Any text as an ASCII header value ("%E0%A6…").
pub fn percent_encode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._ ()".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        out.push(if b[i] == b'+' { b' ' } else { b[i] });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The QR code's squares for `text`: (width, dark squares row by row).
pub fn qr_squares(text: &str) -> Option<(usize, Vec<bool>)> {
    let q = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M).ok()?;
    let w = q.width();
    Some((w, q.to_colors().into_iter().map(|c| c == qrcode::Color::Dark).collect()))
}

pub fn current_code() -> Option<(String, i64)> {
    let f = load();
    let left = f.code_until - now();
    (!f.code.is_empty() && left > 0).then_some((f.code, left))
}

/// Forget a paired device (by its token's hash).
pub fn remove_device(token_sha: &str) {
    let mut f = load();
    f.devices.retain(|d| d.token_sha != token_sha);
    save(&f);
}

/// Another name for a paired device (only here).
pub fn rename_device(token_sha: &str, name: &str) {
    let mut f = load();
    for d in f.devices.iter_mut().filter(|d| d.token_sha == token_sha && !name.trim().is_empty()) {
        d.name = name.trim().to_string();
    }
    save(&f);
}

/// This computer's address on the local network (what a phone types).
pub fn lan_address() -> Option<String> {
    // No packet is sent: connecting a UDP socket only picks the route.
    let s = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    s.connect("192.168.0.1:9").or_else(|_| s.connect("10.0.0.1:9")).ok()?;
    let ip = s.local_addr().ok()?.ip();
    (!ip.is_loopback() && !ip.is_unspecified()).then(|| ip.to_string())
}

struct Shared {
    /// Failed pairing attempts in the current minute.
    fails: Mutex<(Instant, u32)>,
}

fn authorized(headers: &HeaderMap) -> bool {
    let Some(token) = headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .map(str::trim)
        .filter(|t| t.len() >= 32)
    else {
        return false;
    };
    let h = sha_hex(token);
    load().devices.iter().any(|d| d.token_sha == h)
}

fn deny() -> Response {
    (StatusCode::UNAUTHORIZED, Json(serde_json::json!({ "error": "not paired" }))).into_response()
}

#[derive(Deserialize)]
struct PairReq {
    code: String,
    #[serde(default)]
    name: String,
    /// Pairing both ways at once: the pairing device's own address and a
    /// key it made for this one, so this one can send to it too.
    #[serde(default)]
    back_address: String,
    #[serde(default)]
    back_token: String,
}

/// A key for a phone's Share-menu shortcut (iPhone Shortcuts, Android's
/// HTTP Shortcuts): paired like a device, shown once. Returns the key.
pub fn new_shortcut_key(name: &str) -> String {
    use rand::Rng;
    let token: String = (0..32).map(|_| format!("{:02x}", rand::rng().random::<u8>())).collect();
    let mut file = load();
    file.devices.push(Device {
        name: name.to_string(),
        token_sha: sha_hex(&token),
        added: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
    });
    save(&file);
    token
}

/// The link in what a phone shared: the link itself, or "Title https://…"
/// (Android shares a page's title with its address).
pub fn shared_link(text: &str) -> Option<String> {
    let t = text.trim();
    if crate::model::is_download_url(t) {
        return Some(t.to_string());
    }
    t.split_whitespace()
        .map(|w| w.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '<' | '>' | ',')))
        .find(|w| crate::model::is_download_url(w))
        .map(str::to_string)
}

async fn pair(State(st): State<Arc<Shared>>, Json(req): Json<PairReq>) -> Response {
    {
        let mut f = st.fails.lock().unwrap_or_else(|e| e.into_inner());
        if f.0.elapsed() > Duration::from_secs(60) {
            *f = (Instant::now(), 0);
        }
        if f.1 >= 5 {
            return (StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({ "error": "too many tries; wait a minute" })))
                .into_response();
        }
    }
    let mut file = load();
    let ok = !file.code.is_empty() && file.code_until > now() && req.code.trim() == file.code;
    if !ok {
        let mut f = st.fails.lock().unwrap_or_else(|e| e.into_inner());
        f.1 += 1;
        return (StatusCode::FORBIDDEN, Json(serde_json::json!({ "error": "wrong or expired code" }))).into_response();
    }
    use rand::Rng;
    let token: String = (0..32).map(|_| format!("{:02x}", rand::rng().random::<u8>())).collect();
    let name: String = req.name.chars().filter(|c| !c.is_control()).take(40).collect();
    file.devices.push(Device {
        name: if name.trim().is_empty() { "Phone".into() } else { name },
        token_sha: sha_hex(&token),
        added: chrono::Local::now().format("%Y-%m-%d %H:%M").to_string(),
    });
    // One use: the code stops working once a device has paired with it.
    file.code.clear();
    file.code_until = 0;
    save(&file);
    if !req.back_address.trim().is_empty() && req.back_token.trim().len() >= 32 {
        let shown = if req.name.trim().is_empty() { "Phone".to_string() } else { req.name.chars().filter(|c| !c.is_control()).take(40).collect() };
        crate::sendto::remember(crate::sendto::Computer {
            name: shown,
            address: crate::sendto::normalize(&req.back_address),
            token: req.back_token.trim().to_string(),
        });
    }
    Json(serde_json::json!({ "token": token, "name": crate::sendto::this_computer() })).into_response()
}

#[derive(Serialize)]
struct Row {
    id: u64,
    name: String,
    status: &'static str,
    error: String,
    done: u64,
    total: Option<u64>,
    progress: f32,
    speed: f64,
    torrent: bool,
}

fn row(d: &DownloadItem) -> Row {
    let (status, error) = match &d.status {
        Status::Queued => ("queued", String::new()),
        Status::Downloading => ("downloading", String::new()),
        Status::Paused => ("paused", String::new()),
        Status::Completed => ("done", String::new()),
        Status::Failed(e) => ("failed", e.chars().take(160).collect()),
    };
    Row {
        id: d.id,
        name: d.filename.clone(),
        status,
        error,
        done: d.downloaded_bytes,
        total: d.total_bytes,
        progress: d.progress(),
        speed: d.speed_bps,
        torrent: crate::torrent::is_torrent(&d.url),
    }
}

async fn list(headers: HeaderMap) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    let items = config_dir()
        .map(|d| d.join("queue.json"))
        .and_then(|p| crate::model::read_queue_items(&p).ok())
        .unwrap_or_default();
    let mut rows: Vec<Row> = items.iter().map(row).collect();
    rows.reverse(); // newest first
    Json(serde_json::json!({ "app": crate::model::APP_VERSION, "rows": rows })).into_response()
}

#[derive(Deserialize)]
struct AddReq {
    url: String,
}

async fn add(headers: HeaderMap, Json(req): Json<AddReq>) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    // A phone's Share menu sends the page's title with its address.
    let Some(url) = shared_link(&req.url) else {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "not a download link or magnet" }))).into_response();
    };
    note_taken(&url);
    let prefs = crate::confirm::load_prefs();
    let name = crate::model::filename_from_url(&url);
    let mut item = DownloadItem::new(0, url, crate::engine::sanitize_filename(&name), sent_dir(&prefs, &name), prefs.connections);
    match crate::model::append_to_queue(&mut item) {
        crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => {
            crate::confirm::request_start(&[id]);
            Json(serde_json::json!({ "id": id })).into_response()
        }
        crate::model::AppendResult::Error(e) => {
            (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": e }))).into_response()
        }
    }
}

/// Another Download Craft sends one of its downloads here ("Send to …"):
/// the whole row, waiting (not started) when its unfinished data follows.
#[derive(Deserialize)]
struct TakeReq {
    url: String,
    filename: String,
    #[serde(default)]
    referer: String,
    #[serde(default)]
    page_url: String,
    #[serde(default)]
    cookie: String,
    #[serde(default)]
    extra_headers: std::collections::BTreeMap<String, String>,
    #[serde(default)]
    quality_pref: String,
    /// The separate sound track of a captured video, and what is known of it.
    #[serde(default)]
    pair_url: String,
    #[serde(default)]
    pair_mime: String,
    #[serde(default)]
    duration_secs: u64,
    #[serde(default)]
    expects_audio: bool,
    #[serde(default)]
    description: String,
    #[serde(default)]
    total: Option<u64>,
    #[serde(default)]
    downloaded: u64,
    /// Its unfinished data, uploaded first (`/api/upload/{stage}/…`).
    #[serde(default)]
    stage: String,
    /// The pieces came as one tar (streams, yt-dlp, torrents), not as
    /// `.dcdata` + journal.
    #[serde(default)]
    pack: bool,
    /// The sender's file name without extension: packed names start with it.
    #[serde(default)]
    stem: String,
    #[serde(default)]
    from: String,
    /// Its `.torrent` file was uploaded too (`/api/upload/{stage}/torrent`):
    /// the sender's address is a path on that computer.
    #[serde(default)]
    torrent_file: bool,
    /// The finished file itself came (`/api/upload/{stage}/file`): it is
    /// placed in the download folder as a finished download.
    #[serde(default)]
    file: bool,
}

/// Keep an uploaded `.torrent` file in `<config>/torrents/` and return its
/// path here (the row's new address).
fn keep_torrent_file(stage: &str, filename: &str) -> Option<String> {
    if !stage_ok(stage) {
        return None;
    }
    let from = incoming_dir()?.join(format!("{stage}.torrent"));
    if !from.is_file() {
        return None;
    }
    let dir = config_dir()?.join("torrents");
    std::fs::create_dir_all(&dir).ok()?;
    let base = crate::engine::sanitize_filename(filename);
    let base = if base.is_empty() { stage.to_string() } else { base };
    let mut to = dir.join(format!("{base}.torrent"));
    let mut n = 1;
    while to.exists() {
        to = dir.join(format!("{base} ({n}).torrent"));
        n += 1;
    }
    if std::fs::rename(&from, &to).is_err() {
        std::fs::copy(&from, &to).ok()?;
        let _ = std::fs::remove_file(&from);
    }
    Some(to.to_string_lossy().to_string())
}

async fn take(headers: HeaderMap, Json(req): Json<TakeReq>) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    let mut req = req;
    note_taken(&req.url);
    if req.file {
        return take_file(req);
    }
    if req.torrent_file {
        match keep_torrent_file(&req.stage, &req.filename) {
            Some(path) => req.url = path,
            None => return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "its .torrent file did not arrive" }))).into_response(),
        }
    }
    if !crate::model::is_download_url(&req.url) && !(req.torrent_file && crate::torrent::is_torrent(&req.url)) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "not a download link" }))).into_response();
    }
    let prefs = crate::confirm::load_prefs();
    let name = crate::engine::sanitize_filename(&req.filename);
    let mut item = DownloadItem::new(0, req.url, name.clone(), sent_dir(&prefs, &name), prefs.connections);
    item.referer = req.referer;
    item.page_url = req.page_url;
    item.cookie = req.cookie;
    item.extra_headers = req.extra_headers;
    item.quality_pref = req.quality_pref;
    if req.pair_url.starts_with("http") {
        item.pair_url = req.pair_url;
        item.pair_mime = req.pair_mime;
    }
    item.duration_secs = req.duration_secs;
    item.expects_audio = req.expects_audio;
    item.total_bytes = req.total;
    item.description = if req.from.is_empty() { req.description } else { format!("From {}{}", req.from, if req.description.is_empty() { String::new() } else { format!(": {}", req.description) }) };
    let staged = (!req.stage.is_empty() && !req.pack).then(|| staged_files(&req.stage)).flatten();
    let pack = (req.pack && stage_ok(&req.stage)).then(|| incoming_dir().map(|d| d.join(format!("{}.dcpack", req.stage)))).flatten().filter(|p| p.is_file());
    if staged.is_some() || pack.is_some() {
        item.downloaded_bytes = req.downloaded;
        item.resumable = true;
    }
    match crate::model::append_to_queue(&mut item) {
        crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => {
            // Its data goes beside the file, as this computer's own.
            let mut took = false;
            let dest = config_dir()
                .and_then(|d| crate::model::read_queue_items(&d.join("queue.json")).ok())
                .and_then(|v| v.into_iter().find(|d| d.id == id))
                .map(|d| d.dest_path());
            if let (Some((data, journal)), Some(dest)) = (staged, &dest) {
                took = place_partial(&data, &journal, dest).is_ok();
            }
            if let Some(pack) = pack {
                if let Some(dest) = &dest {
                    let stem = req.stem.clone();
                    let (p2, d2) = (pack.clone(), dest.clone());
                    took = tokio::task::spawn_blocking(move || crate::sendto::unpack(&p2, &d2, &stem))
                        .await
                        .ok()
                        .and_then(Result::ok)
                        .is_some();
                }
                let _ = std::fs::remove_file(&pack);
            }
            crate::confirm::request_start(&[id]);
            Json(serde_json::json!({ "id": id, "resumed": took })).into_response()
        }
        crate::model::AppendResult::Error(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

/// A finished file sent from another device: moved into the download
/// folder (its category's) and listed as done.
fn take_file(req: TakeReq) -> Response {
    let bad = |m: &str| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": m }))).into_response();
    if !stage_ok(&req.stage) {
        return bad("bad upload name");
    }
    let Some(staged) = incoming_dir().map(|d| d.join(format!("{}.dcfile", req.stage))).filter(|p| p.is_file()) else {
        return bad("the file did not arrive");
    };
    let len = std::fs::metadata(&staged).map(|m| m.len()).unwrap_or(0);
    let prefs = crate::confirm::load_prefs();
    let name = crate::engine::sanitize_filename(&req.filename);
    let mut item = DownloadItem::new(0, req.url, name.clone(), sent_dir(&prefs, &name), prefs.connections);
    let mut dest = item.dest_path();
    if dest.exists() {
        dest = crate::model::conflict_free_dest(&dest);
        if let Some(n) = dest.file_name() {
            item.filename = n.to_string_lossy().to_string();
        }
    }
    if let Some(p) = dest.parent() {
        let _ = std::fs::create_dir_all(p);
    }
    let moved = std::fs::rename(&staged, &dest).is_ok() || (std::fs::copy(&staged, &dest).is_ok() && std::fs::remove_file(&staged).is_ok());
    if !moved {
        let _ = std::fs::remove_file(&staged);
        return (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": "could not save the file" }))).into_response();
    }
    item.referer = req.referer;
    item.page_url = req.page_url;
    item.total_bytes = Some(len);
    item.downloaded_bytes = len;
    item.status = crate::model::Status::Completed;
    item.description = if req.from.is_empty() { "Sent from another device".into() } else { format!("Sent from {}", req.from) };
    match crate::model::append_finished(&mut item) {
        crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => {
            crate::sendto::news_pub(format!("Received {} from {}.", item.filename, if req.from.is_empty() { "another device" } else { &req.from }));
            Json(serde_json::json!({ "id": id, "file": dest.to_string_lossy() })).into_response()
        }
        crate::model::AppendResult::Error(e) => (StatusCode::SERVICE_UNAVAILABLE, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

/// Links that already came in as downloads: the copy of the same link must
/// not also ask here (the PC's clipboard offers it before or after).
static TAKEN: Mutex<Vec<(String, std::time::Instant)>> = Mutex::new(Vec::new());

fn note_taken(url: &str) {
    let url = crate::model::plain_link(url);
    let mut v = TAKEN.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(u, at)| *u != url && at.elapsed().as_secs() < 60);
    v.push((url, std::time::Instant::now()));
}

/// `url` arrived as a download in the last minute.
pub fn just_taken(url: &str) -> bool {
    let url = crate::model::plain_link(url);
    TAKEN.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|(u, at)| *u == url && at.elapsed().as_secs() < 60)
}

/// Links another device offers (copied there): (link, from whom).
static OFFERS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

pub fn take_offers() -> Vec<(String, String)> {
    std::mem::take(&mut *OFFERS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[derive(Deserialize)]
struct OfferReq {
    url: String,
    #[serde(default)]
    from: String,
}

/// A link copied on a paired device: offered here (the phone opens its
/// Add sheet with it), never started by itself.
async fn offer(headers: HeaderMap, Json(req): Json<OfferReq>) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    if !crate::model::is_download_url(&req.url) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "not a download link" }))).into_response();
    }
    let from: String = req.from.chars().filter(|c| !c.is_control()).take(40).collect();
    let mut v = OFFERS.lock().unwrap_or_else(|e| e.into_inner());
    v.retain(|(u, _)| *u != req.url);
    v.push((req.url, from));
    Json(serde_json::json!({ "ok": true })).into_response()
}

/// Scripts a paired PC sent for the phone's browser: (text, from whom).
static SCRIPTS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

#[allow(dead_code)]
pub fn take_scripts() -> Vec<(String, String)> {
    std::mem::take(&mut *SCRIPTS.lock().unwrap_or_else(|e| e.into_inner()))
}

#[derive(Deserialize)]
struct ScriptReq {
    text: String,
    #[serde(default)]
    from: String,
}

/// A user script dropped on a paired PC's window: this phone's browser
/// shows its install sheet (nothing is installed without a tap there).
async fn script(headers: HeaderMap, Json(req): Json<ScriptReq>) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    if !cfg!(target_os = "android") {
        return (StatusCode::CONFLICT, Json(serde_json::json!({ "error": "this is a computer" }))).into_response();
    }
    if !crate::sendto::is_user_script(&req.text) {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "not a user script" }))).into_response();
    }
    let from: String = req.from.chars().filter(|c| !c.is_control()).take(40).collect();
    SCRIPTS.lock().unwrap_or_else(|e| e.into_inner()).push((req.text, from));
    Json(serde_json::json!({ "ok": true })).into_response()
}

fn incoming_dir() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("incoming"))
}

fn stage_ok(stage: &str) -> bool {
    (16..=64).contains(&stage.len()) && stage.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Both uploaded parts of `stage`, when they are there.
fn staged_files(stage: &str) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    if !stage_ok(stage) {
        return None;
    }
    let d = incoming_dir()?;
    let (data, journal) = (d.join(format!("{stage}.dcdata")), d.join(format!("{stage}.dcjournal")));
    (data.is_file() && journal.is_file()).then_some((data, journal))
}

/// Move uploaded data beside `dest`. The journal names the file it belongs
/// to (the sender's path): it now names this one.
fn place_partial(data: &std::path::Path, journal: &std::path::Path, dest: &std::path::Path) -> std::io::Result<()> {
    let to_data = downloadcraft_engine::data_path_in(dest, None);
    let to_journal = downloadcraft_engine::journal_path_in(dest, None);
    if let Some(p) = dest.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut j: serde_json::Value = serde_json::from_slice(&std::fs::read(journal)?).map_err(std::io::Error::other)?;
    j["key"] = serde_json::json!(dest.to_string_lossy());
    let move_file = |from: &std::path::Path, to: &std::path::Path| -> std::io::Result<()> {
        if std::fs::rename(from, to).is_err() {
            // Another drive: copy, then remove.
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)?;
        }
        Ok(())
    };
    move_file(data, &to_data)?;
    std::fs::write(&to_journal, serde_json::to_vec(&j).map_err(std::io::Error::other)?)?;
    let _ = std::fs::remove_file(journal);
    Ok(())
}

/// The unfinished data of a download about to be sent (`/api/take` with
/// the same `stage` follows): `kind` "data" (the bytes so far) or
/// "journal" (which ranges are still missing). Kept in `incoming/` until
/// the row comes.
async fn upload(headers: HeaderMap, axum::extract::Path((stage, kind)): axum::extract::Path<(String, String)>, body: axum::body::Body) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    let bad = |m: &str| (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": m }))).into_response();
    // "data-s", "pack-s": without its empty parts (`sendto::Pieces`).
    let (kind, in_pieces) = match kind.as_str() {
        "data-s" => ("data".to_string(), true),
        "pack-s" => ("pack".to_string(), true),
        _ => (kind, false),
    };
    let suffix = match kind.as_str() {
        "data" => ".dcdata",
        "journal" => ".dcjournal",
        "pack" => ".dcpack",
        "torrent" => ".torrent",
        "file" => ".dcfile",
        _ => return bad("unknown part"),
    };
    if !stage_ok(&stage) {
        return bad("bad upload name");
    }
    let Some(dir) = incoming_dir() else { return bad("no data folder") };
    let _ = std::fs::create_dir_all(&dir);
    let target = dir.join(format!("{stage}{suffix}"));
    let mut incoming = target.as_os_str().to_os_string();
    incoming.push(".incoming");
    let incoming = std::path::PathBuf::from(incoming);
    // Its progress bar here; one whose sender goes away ends as stopped.
    struct Bar(Option<String>);
    impl Drop for Bar {
        fn drop(&mut self) {
            if let Some(k) = &self.0 {
                crate::sendto::transfer_end(k, "stopped before all of it came");
            }
        }
    }
    let text = |h: &str| headers.get(h).and_then(|v| v.to_str().ok()).map(percent_decode).unwrap_or_default();
    let bar = Bar(matches!(kind.as_str(), "file" | "data" | "pack").then(|| format!("in-{stage}")));
    if let Some(k) = &bar.0 {
        let total = headers.get("content-length").and_then(|v| v.to_str().ok()).and_then(|v| v.parse().ok()).unwrap_or(0);
        let (name, from) = (text("x-dc-name"), text("x-dc-from"));
        crate::sendto::transfer_begin(k, if name.is_empty() { "A file" } else { &name }, if from.is_empty() { "another device" } else { &from }, false, total);
    }
    let written = async {
        use futures_util::StreamExt;
        use tokio::io::AsyncWriteExt;
        let mut stream = body.into_data_stream();
        let mut n: u64 = 0;
        if in_pieces {
            let mut f = std::fs::File::create(&incoming)?;
            let mut pieces = crate::sendto::Pieces::default();
            while let Some(chunk) = stream.next().await {
                let chunk = chunk.map_err(std::io::Error::other)?;
                pieces.feed(&chunk, &mut f)?;
                if let Some(k) = &bar.0 {
                    crate::sendto::transfer_add(k, chunk.len() as u64);
                }
            }
            n = pieces.whole.ok_or_else(|| std::io::Error::other("it stopped before its end"))?;
            f.set_len(n)?;
            drop(f);
            tokio::fs::rename(&incoming, &target).await?;
            return Ok::<u64, std::io::Error>(n);
        }
        let mut f = tokio::fs::File::create(&incoming).await?;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(std::io::Error::other)?;
            n += chunk.len() as u64;
            f.write_all(&chunk).await?;
            if let Some(k) = &bar.0 {
                crate::sendto::transfer_add(k, chunk.len() as u64);
            }
        }
        f.flush().await?;
        drop(f);
        tokio::fs::rename(&incoming, &target).await?;
        Ok::<u64, std::io::Error>(n)
    }
    .await;
    match written {
        Ok(n) => {
            if let Some(k) = &bar.0 {
                crate::sendto::transfer_end(k, "");
            }
            Json(serde_json::json!({ "bytes": n })).into_response()
        }
        Err(e) => {
            let _ = std::fs::remove_file(&incoming);
            (StatusCode::INTERNAL_SERVER_ERROR, Json(serde_json::json!({ "error": e.to_string() }))).into_response()
        }
    }
}

#[derive(Deserialize)]
struct ControlReq {
    #[serde(default)]
    id: Option<u64>,
    action: String,
}

async fn control(headers: HeaderMap, Json(req): Json<ControlReq>) -> Response {
    if !authorized(&headers) {
        return deny();
    }
    let r = match req.action.as_str() {
        "start" => match req.id {
            Some(id) => {
                crate::confirm::request_start(&[id]);
                Ok(())
            }
            None => Err("no id".to_string()),
        },
        a @ ("pause" | "resume" | "cancel" | "remove" | "pause_all" | "resume_all") => {
            crate::native_host::app_control(req.id, a)
        }
        _ => Err("unknown action".to_string()),
    };
    match r {
        Ok(()) => Json(serde_json::json!({ "ok": true })).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": e }))).into_response(),
    }
}

async fn page() -> Html<&'static str> {
    Html(include_str!("../assets/remote.html"))
}

/// What only a device that knows `token` (by its hash) can answer to `nonce`.
pub fn proof(token_sha: &str, nonce: &str) -> String {
    sha_hex(&format!("{token_sha}:{nonce}"))
}

/// The proof for a token itself (the asking side).
pub fn proof_of(token: &str, nonce: &str) -> String {
    proof(&sha_hex(token), nonce)
}

/// "Do you know me?" without telling the key: one proof for each paired
/// device. A paired device whose saved address no longer fits finds this one
/// again with it (`sendto::reach`).
async fn who(axum::extract::RawQuery(q): axum::extract::RawQuery) -> Response {
    let nonce = q.as_deref().and_then(|q| q.strip_prefix("n=")).unwrap_or("");
    if nonce.len() < 16 || nonce.len() > 64 {
        return (StatusCode::BAD_REQUEST, Json(serde_json::json!({ "error": "no question" }))).into_response();
    }
    let proofs: Vec<String> = load().devices.iter().map(|d| proof(&d.token_sha, nonce)).collect();
    Json(serde_json::json!({ "app": "download_craft", "proofs": proofs })).into_response()
}

/// UDP port where a running Remote control answers "who is there?"
/// (`sendto::discover`), so a phone finds the PC by name on the same Wi-Fi.
pub const FIND_PORT: u16 = 8766;
pub const FIND_ASK: &[u8] = b"DOWNLOAD-CRAFT-FIND?";

async fn answer_finders(port: u16, mut stop: tokio::sync::watch::Receiver<bool>) {
    let Ok(sock) = tokio::net::UdpSocket::bind(("0.0.0.0", FIND_PORT)).await else { return };
    let mut buf = [0u8; 64];
    loop {
        tokio::select! {
            r = sock.recv_from(&mut buf) => {
                let Ok((n, from)) = r else { continue };
                if &buf[..n] != FIND_ASK { continue; }
                let scheme = if https_on() { "https" } else { "http" };
                let answer = serde_json::json!({ "app": "download_craft", "name": crate::sendto::this_computer(), "port": port, "scheme": scheme });
                let _ = sock.send_to(answer.to_string().as_bytes(), from).await;
            }
            _ = stop.changed() => {
                if *stop.borrow() { return; }
            }
        }
    }
}

/// Serve until `stop` turns true. Listens on every address of this computer
/// (the phone is another device on the network).
pub async fn serve(port: u16, mut stop: tokio::sync::watch::Receiver<bool>) -> Result<()> {
    let app = Router::new()
        .route("/", get(page))
        .route("/api/pair", post(pair))
        .route("/api/who", get(who))
        .route("/api/list", get(list))
        .route("/api/add", post(add))
        .route("/api/control", post(control))
        .route("/api/take", post(take))
        .route("/api/offer", post(offer))
        .route("/api/script", post(script).layer(axum::extract::DefaultBodyLimit::max(8 * 1024 * 1024)))
        .route("/api/upload/{stage}/{kind}", axum::routing::put(upload).layer(axum::extract::DefaultBodyLimit::disable()))
        .with_state(Arc::new(Shared { fails: Mutex::new((Instant::now(), 0)) }));
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .with_context(|| format!("port {port} is in use or blocked"))?;
    tokio::spawn(answer_finders(port, stop.clone()));
    if https_on() {
        return serve_tls(listener, app, stop).await;
    }
    axum::serve(listener, app)
        .with_graceful_shutdown(async move {
            while !*stop.borrow() {
                if stop.changed().await.is_err() {
                    break;
                }
            }
        })
        .await
        .context("remote control server stopped")
}

/// Settings → Remote control → "Use HTTPS" (or `DOWNLOAD_CRAFT_HTTPS=1`).
pub fn https_on() -> bool {
    crate::model::ui_pref_bool("remote_https", false) || std::env::var("DOWNLOAD_CRAFT_HTTPS").is_ok_and(|v| v == "1")
}

/// This computer's certificate for the page (made once, then kept, so the
/// phone sees the same one): (certificate DER, private key DER).
fn certificate() -> Result<(Vec<u8>, Vec<u8>)> {
    let dir = config_dir().context("no settings folder")?;
    let (cp, kp) = (dir.join("remote-cert.der"), dir.join("remote-key.der"));
    if let (Ok(c), Ok(k)) = (std::fs::read(&cp), std::fs::read(&kp)) {
        return Ok((c, k));
    }
    let mut names = vec!["localhost".to_string(), "download-craft".to_string()];
    if let Some(ip) = lan_address() {
        names.push(ip);
    }
    let ck = rcgen::generate_simple_self_signed(names).context("could not make a certificate")?;
    let (c, k) = (ck.cert.der().to_vec(), ck.key_pair.serialize_der());
    let _ = std::fs::create_dir_all(&dir);
    std::fs::write(&cp, &c)?;
    std::fs::write(&kp, &k)?;
    Ok((c, k))
}

/// The certificate's SHA-256 fingerprint, as the phone's browser shows it.
pub fn fingerprint() -> Option<String> {
    let (c, _) = certificate().ok()?;
    let h = Sha256::digest(&c);
    Some(h.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":"))
}

async fn serve_tls(listener: tokio::net::TcpListener, app: Router, mut stop: tokio::sync::watch::Receiver<bool>) -> Result<()> {
    use tokio_rustls::rustls;
    let (cert, key) = certificate()?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("TLS")?
        .with_no_client_auth()
        .with_single_cert(
            vec![rustls::pki_types::CertificateDer::from(cert)],
            rustls::pki_types::PrivateKeyDer::Pkcs8(rustls::pki_types::PrivatePkcs8KeyDer::from(key)),
        )
        .context("the certificate")?;
    let acceptor = tokio_rustls::TlsAcceptor::from(Arc::new(config));
    loop {
        let (tcp, _) = tokio::select! {
            r = listener.accept() => match r { Ok(x) => x, Err(_) => continue },
            _ = stop.changed() => return Ok(()),
        };
        if *stop.borrow() {
            return Ok(());
        }
        let (acceptor, app) = (acceptor.clone(), app.clone());
        tokio::spawn(async move {
            let Ok(Ok(tls)) = tokio::time::timeout(Duration::from_secs(10), acceptor.accept(tcp)).await else { return };
            let svc = hyper_util::service::TowerToHyperService::new(app);
            let _ = hyper_util::server::conn::auto::Builder::new(hyper_util::rt::TokioExecutor::new())
                .serve_connection(hyper_util::rt::TokioIo::new(tls), svc)
                .await;
        });
    }
}

/// The running server of this process (the main window's), if any.
pub struct Handle {
    pub port: u16,
    /// Served over HTTPS (a change restarts it).
    pub https: bool,
    stop: tokio::sync::watch::Sender<bool>,
}

impl Handle {
    pub fn start(rt: &tokio::runtime::Runtime, port: u16) -> Handle {
        let (tx, rx) = tokio::sync::watch::channel(false);
        rt.spawn(async move {
            if let Err(e) = serve(port, rx).await {
                eprintln!("remote control: {e:#}");
            }
        });
        Handle { port, https: https_on(), stop: tx }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        let _ = self.stop.send(true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_text_gives_its_link() {
        assert_eq!(shared_link("https://a.example/f.zip").as_deref(), Some("https://a.example/f.zip"));
        assert_eq!(shared_link("Big Movie (2026) https://a.example/watch?v=1").as_deref(), Some("https://a.example/watch?v=1"));
        assert_eq!(shared_link("\"https://a.example/x.mp4\",").as_deref(), Some("https://a.example/x.mp4"));
        assert!(shared_link("just some words").is_none());
    }

    #[test]
    fn token_hash_is_stable_hex() {
        let h = sha_hex("abc");
        assert_eq!(h.len(), 64);
        assert_eq!(h, "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn a_proof_needs_the_right_key_and_question() {
        let (key, nonce) = ("k".repeat(64), "n".repeat(32));
        assert_eq!(proof_of(&key, &nonce), proof(&sha_hex(&key), &nonce));
        assert_ne!(proof_of(&key, &nonce), proof_of(&"x".repeat(64), &nonce));
        assert_ne!(proof_of(&key, &nonce), proof_of(&key, &"m".repeat(32)));
        assert!(!proof_of(&key, &nonce).contains(&sha_hex(&key)));
    }

    /// What 0.12.3 wrote is read by this version, with every pairing.
    #[test]
    fn pairings_of_the_last_release_are_kept() {
        let old = r#"{ "code": "", "code_until": 0, "devices": [ { "name": "Phone", "token_sha": "ab", "added": "2026-12-22 10:00" } ] }"#;
        let f: RemoteFile = serde_json::from_str(old).unwrap();
        assert_eq!((f.devices.len(), f.devices[0].name.as_str()), (1, "Phone"));
        let old = r#"[ { "name": "PC", "address": "http://192.168.1.20:8765", "token": "t" } ]"#;
        let v: Vec<crate::sendto::Computer> = serde_json::from_str(old).unwrap();
        assert_eq!(v[0].address, "http://192.168.1.20:8765");
    }

    #[test]
    fn no_token_is_not_authorized() {
        let mut h = HeaderMap::new();
        assert!(!authorized(&h));
        h.insert(axum::http::header::AUTHORIZATION, "Bearer short".parse().unwrap());
        assert!(!authorized(&h));
    }
}
