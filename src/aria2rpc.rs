//! aria2's JSON-RPC on `127.0.0.1:6800/jsonrpc`, so tools made for aria2
//! (AriaNg, the "Aria2 Explorer" / "Aria2 for Chrome" browser add-ons,
//! scripts) can hand downloads to Download Craft and watch them.
//!
//! Written from aria2's public RPC description: requests are JSON-RPC 2.0
//! over HTTP POST (one call or a list), GET with `method`, `id` and
//! base64 `params`, or a WebSocket on the same address (`ws://…/jsonrpc`),
//! which also carries aria2's notifications (`aria2.onDownloadStart`,
//! `…Pause`, `…Stop`, `…Complete`, `…Error`) as rows change. The first parameter of every call is `"token:<secret>"`
//! (Settings shows the secret; a call without the right one is refused).
//! A download's GID is its row id as 16 hex digits.
//!
//! The rows live in the app: adding one writes `queue.json` and asks the app
//! to start it (`cmd.json`); status comes from `queue.json` and the app's
//! live `progress.json`. Off by default (Settings → Browser Integration).

use serde_json::{json, Value};

pub const PORT: u16 = 6800;
const MAX_BODY: usize = 8 << 20;

/// Whether the aria2 RPC is on (Settings → Browser Integration).
pub fn enabled() -> bool {
    crate::model::ui_pref_bool("aria2_rpc", false)
}

/// The secret callers must send ("token:<secret>"): made once, kept in
/// ui.json.
pub fn secret() -> String {
    let s = crate::model::ui_pref_str("aria2_secret", "");
    if !s.trim().is_empty() {
        return s.trim().to_string();
    }
    let b: [u8; 12] = rand::random();
    let s: String = b.iter().map(|x| format!("{x:02x}")).collect();
    crate::model::ui_pref_set_str("aria2_secret", &s);
    s
}

/// A number from ui.json (the app saves its settings as numbers).
fn pref_num(key: &str, default: u64) -> u64 {
    crate::model::config_dir()
        .and_then(|p| std::fs::read_to_string(p.join("ui.json")).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.get(key).and_then(Value::as_u64))
        .unwrap_or(default)
}

pub fn gid(id: u64) -> String {
    format!("{id:016x}")
}

fn id_of(gid: &Value) -> Option<u64> {
    u64::from_str_radix(gid.as_str()?.trim(), 16).ok()
}

/// aria2's error object.
#[derive(Debug)]
struct RpcError(i64, String);

fn err<T>(msg: impl Into<String>) -> Result<T, RpcError> {
    Err(RpcError(1, msg.into()))
}

fn rows() -> Vec<crate::model::DownloadItem> {
    crate::model::config_dir()
        .and_then(|d| crate::model::read_queue_items(&d.join("queue.json")).ok())
        .unwrap_or_default()
}

/// The app's live numbers: id → (downloaded, total, speed).
fn live() -> std::collections::HashMap<u64, (u64, Option<u64>, f64)> {
    let v: Value = crate::model::config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("progress.json")).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(Value::Null);
    let mut out = std::collections::HashMap::new();
    if let Some(items) = v.get("items").and_then(Value::as_object) {
        for (k, it) in items {
            if let Ok(id) = k.parse::<u64>() {
                let d = it.get("downloaded").and_then(Value::as_u64).unwrap_or(0);
                let t = it.get("total").and_then(Value::as_u64);
                let s = it.get("speed").and_then(Value::as_f64).unwrap_or(0.0);
                out.insert(id, (d, t, s));
            }
        }
    }
    out
}

fn status_word(s: &crate::model::Status) -> &'static str {
    use crate::model::Status::*;
    match s {
        Downloading => "active",
        Queued => "waiting",
        Paused => "paused",
        Completed => "complete",
        Failed(_) => "error",
    }
}

/// A row as aria2's `tellStatus` answers (numbers as strings, as aria2
/// sends them), cut to `keys` when given.
fn status_of(d: &crate::model::DownloadItem, live: &std::collections::HashMap<u64, (u64, Option<u64>, f64)>, keys: Option<&Vec<Value>>) -> Value {
    let (done, total, speed) = match live.get(&d.id) {
        Some((dn, t, s)) => (*dn, t.or(d.total_bytes), *s),
        None => (d.downloaded_bytes, d.total_bytes, 0.0),
    };
    let total = total.unwrap_or(0);
    let done = if matches!(d.status, crate::model::Status::Completed) && total > 0 { total } else { done };
    let path = d.dest_path().to_string_lossy().replace('\\', "/");
    let mut v = json!({
        "gid": gid(d.id),
        "status": status_word(&d.status),
        "totalLength": total.to_string(),
        "completedLength": done.to_string(),
        "uploadLength": "0",
        "downloadSpeed": (speed.max(0.0) as u64).to_string(),
        "uploadSpeed": "0",
        "connections": if live.contains_key(&d.id) { d.connections.to_string() } else { "0".to_string() },
        "numPieces": "1",
        "pieceLength": total.max(1).to_string(),
        "dir": d.save_dir.replace('\\', "/"),
        "files": [{
            "index": "1",
            "path": path,
            "length": total.to_string(),
            "completedLength": done.to_string(),
            "selected": "true",
            "uris": [{ "uri": d.url, "status": "used" }],
        }],
    });
    if let crate::model::Status::Failed(e) = &d.status {
        v["errorCode"] = json!("1");
        v["errorMessage"] = json!(e);
    }
    if is_torrent(&d.url) {
        v["bittorrent"] = json!({ "info": { "name": d.filename } });
    }
    if let Some(keys) = keys.filter(|k| !k.is_empty()) {
        let keep: Vec<&str> = keys.iter().filter_map(Value::as_str).collect();
        if let Some(o) = v.as_object_mut() {
            o.retain(|k, _| keep.contains(&k.as_str()));
        }
    }
    v
}

fn is_torrent(url: &str) -> bool {
    let l = url.to_ascii_lowercase();
    l.starts_with("magnet:") || l.ends_with(".torrent")
}

/// Options aria2 callers send with a new download.
fn add_row(url: String, opts: &Value) -> Result<u64, RpcError> {
    let s = |k: &str| opts.get(k).and_then(Value::as_str).map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let dir = s("dir").unwrap_or_else(|| {
        let pref = crate::model::ui_pref_str("save_dir", "");
        if pref.trim().is_empty() {
            dirs::download_dir().map(|p| p.to_string_lossy().to_string()).unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned())
        } else {
            pref
        }
    });
    let name = s("out").unwrap_or_else(|| crate::model::filename_from_url(&url));
    let conns = s("split")
        .or_else(|| s("max-connection-per-server"))
        .and_then(|n| n.parse::<usize>().ok())
        .unwrap_or_else(|| pref_num("connections_default", 16) as usize)
        .clamp(1, 32);
    let mut item = crate::model::DownloadItem::new(0, url, crate::engine::sanitize_filename(&name), dir, conns);
    if let Some(r) = s("referer") {
        item.referer = r;
    }
    // "header": one string or a list of "Name: value".
    let headers: Vec<String> = match opts.get("header") {
        Some(Value::String(h)) => vec![h.clone()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    };
    for h in headers {
        if let Some((k, v)) = h.split_once(':') {
            let (k, v) = (k.trim(), v.trim());
            match k.to_ascii_lowercase().as_str() {
                "cookie" => item.cookie = v.to_string(),
                "referer" => item.referer = v.to_string(),
                _ => {
                    item.extra_headers.insert(k.to_string(), v.to_string());
                }
            }
        }
    }
    if let Some(l) = s("max-download-limit").and_then(|l| limit_kbps(&l)) {
        item.limit_kbps = l;
    }
    match crate::model::append_to_queue(&mut item) {
        crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => {
            let _ = crate::native_host::app_control(Some(id), "resume");
            Ok(id)
        }
        crate::model::AppendResult::Error(e) => err(e),
    }
}

/// aria2's speed "1M", "500K", "1048576" → KB/s.
fn limit_kbps(s: &str) -> Option<u64> {
    let s = s.trim();
    let (n, mul) = match s.chars().last()? {
        'k' | 'K' => (&s[..s.len() - 1], 1024),
        'm' | 'M' => (&s[..s.len() - 1], 1024 * 1024),
        _ => (s, 1),
    };
    let bytes = n.trim().parse::<u64>().ok()? * mul;
    Some(bytes / 1024)
}

/// One call, its token already checked and taken off.
fn call(method: &str, p: &[Value]) -> Result<Value, RpcError> {
    let arg = |i: usize| p.get(i).cloned().unwrap_or(Value::Null);
    let find = |g: &Value| -> Result<crate::model::DownloadItem, RpcError> {
        let id = id_of(g).ok_or(RpcError(1, "GID not valid".into()))?;
        rows().into_iter().find(|d| d.id == id).ok_or(RpcError(1, format!("GID {} is not found", g.as_str().unwrap_or(""))))
    };
    let control = |g: &Value, action: &str| -> Result<Value, RpcError> {
        let d = find(g)?;
        crate::native_host::app_control(Some(d.id), action).map_err(|e| RpcError(1, e))?;
        Ok(json!(gid(d.id)))
    };
    let list = |pick: &dyn Fn(&crate::model::Status) -> bool, offset: i64, num: i64, keys: Option<&Vec<Value>>| -> Value {
        let live = live();
        let v: Vec<Value> = rows().iter().filter(|d| pick(&d.status)).map(|d| status_of(d, &live, keys)).collect();
        let n = v.len() as i64;
        // A negative offset counts from the end (aria2 lists those backwards).
        let (start, rev) = if offset < 0 { ((n + offset).max(0), true) } else { (offset.min(n), false) };
        let take = num.max(0) as usize;
        if rev {
            let end = (start + 1) as usize;
            json!(v[..end.min(v.len())].iter().rev().take(take).cloned().collect::<Vec<_>>())
        } else {
            json!(v.into_iter().skip(start as usize).take(take).collect::<Vec<_>>())
        }
    };
    use crate::model::Status::*;
    match method {
        "aria2.addUri" => {
            let uris = arg(0);
            let url = uris.as_array().and_then(|a| a.iter().filter_map(Value::as_str).find(|u| !u.trim().is_empty())).map(|u| u.trim().to_string());
            let url = url.ok_or(RpcError(1, "No URI to download.".into()))?;
            let url = crate::model::plain_link(&url);
            if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ftp://") || url.starts_with("magnet:")) {
                return err("Only http, https, ftp and magnet links are taken.");
            }
            Ok(json!(gid(add_row(url, &arg(1))?)))
        }
        "aria2.addTorrent" => {
            let b64 = arg(0).as_str().unwrap_or("").to_string();
            let bytes = crate::cnl::b64_decode(&b64).ok_or(RpcError(1, "The torrent is not valid base64.".into()))?;
            if !bytes.starts_with(b"d") {
                return err("Not a .torrent file.");
            }
            let keep = crate::model::config_dir().ok_or(RpcError(1, "no data folder".into()))?.join("torrent").join("added");
            std::fs::create_dir_all(&keep).map_err(|e| RpcError(1, e.to_string()))?;
            let file = keep.join(format!("rpc-{}.torrent", chrono::Local::now().format("%Y%m%d%H%M%S%3f")));
            std::fs::write(&file, &bytes).map_err(|e| RpcError(1, e.to_string()))?;
            let mut opts = arg(2);
            if opts.get("out").is_none() {
                if let Some(o) = opts.as_object_mut() {
                    o.insert("out".into(), json!("torrent"));
                } else {
                    opts = json!({ "out": "torrent" });
                }
            }
            Ok(json!(gid(add_row(file.to_string_lossy().to_string(), &opts)?)))
        }
        "aria2.addMetalink" => err("Metalink is not supported by Download Craft."),
        "aria2.remove" | "aria2.forceRemove" => {
            let d = find(&arg(0))?;
            let action = if matches!(d.status, Downloading) { "cancel" } else { "remove" };
            crate::native_host::app_control(Some(d.id), action).map_err(|e| RpcError(1, e))?;
            Ok(json!(gid(d.id)))
        }
        "aria2.pause" | "aria2.forcePause" => control(&arg(0), "pause"),
        "aria2.unpause" => control(&arg(0), "resume"),
        "aria2.pauseAll" | "aria2.forcePauseAll" => {
            crate::native_host::app_control(None, "pause_all").map_err(|e| RpcError(1, e))?;
            Ok(json!("OK"))
        }
        "aria2.unpauseAll" => {
            crate::native_host::app_control(None, "resume_all").map_err(|e| RpcError(1, e))?;
            Ok(json!("OK"))
        }
        "aria2.removeDownloadResult" => {
            let d = find(&arg(0))?;
            if !matches!(d.status, Completed | Failed(_)) {
                return err("Only a finished download's result can be removed.");
            }
            crate::native_host::app_control(Some(d.id), "remove").map_err(|e| RpcError(1, e))?;
            Ok(json!("OK"))
        }
        "aria2.purgeDownloadResult" => {
            for d in rows().iter().filter(|d| matches!(d.status, Completed | Failed(_))) {
                let _ = crate::native_host::app_control(Some(d.id), "remove");
            }
            Ok(json!("OK"))
        }
        "aria2.tellStatus" => {
            let d = find(&arg(0))?;
            Ok(status_of(&d, &live(), arg(1).as_array()))
        }
        "aria2.tellActive" => Ok(list(&|s| matches!(s, Downloading), 0, i64::MAX, arg(0).as_array())),
        "aria2.tellWaiting" => Ok(list(&|s| matches!(s, Queued | Paused), arg(0).as_i64().unwrap_or(0), arg(1).as_i64().unwrap_or(1000), arg(2).as_array())),
        "aria2.tellStopped" => Ok(list(&|s| matches!(s, Completed | Failed(_)), arg(0).as_i64().unwrap_or(0), arg(1).as_i64().unwrap_or(1000), arg(2).as_array())),
        "aria2.getFiles" => {
            let d = find(&arg(0))?;
            Ok(status_of(&d, &live(), None)["files"].clone())
        }
        "aria2.getUris" => {
            let d = find(&arg(0))?;
            Ok(json!([{ "uri": d.url, "status": "used" }]))
        }
        "aria2.getPeers" | "aria2.getServers" => {
            find(&arg(0))?;
            Ok(json!([]))
        }
        "aria2.getOption" => {
            let d = find(&arg(0))?;
            Ok(json!({ "dir": d.save_dir, "out": d.filename, "split": d.connections.to_string(), "max-connection-per-server": d.connections.to_string() }))
        }
        "aria2.changeOption" | "aria2.changeGlobalOption" | "aria2.changePosition" | "aria2.changeUri" | "aria2.saveSession" | "aria2.shutdown" | "aria2.forceShutdown" => {
            // Accepted and left alone: Download Craft's own settings rule
            // (and it is not closed from outside).
            if method == "aria2.changePosition" {
                return Ok(json!(0));
            }
            if method == "aria2.changeUri" {
                return Ok(json!([0, 0]));
            }
            Ok(json!("OK"))
        }
        "aria2.getGlobalOption" => {
            let dir = crate::model::ui_pref_str("save_dir", "");
            Ok(json!({
                "dir": dir,
                "max-concurrent-downloads": pref_num("max_concurrent", 3).to_string(),
                "split": pref_num("connections_default", 16).to_string(),
                "max-connection-per-server": pref_num("connections_default", 16).to_string(),
                "continue": "true",
            }))
        }
        "aria2.getGlobalStat" => {
            let all = rows();
            let live = live();
            let speed: f64 = live.values().map(|v| v.2.max(0.0)).sum();
            let count = |f: &dyn Fn(&crate::model::Status) -> bool| all.iter().filter(|d| f(&d.status)).count().to_string();
            Ok(json!({
                "downloadSpeed": (speed as u64).to_string(),
                "uploadSpeed": "0",
                "numActive": count(&|s| matches!(s, Downloading)),
                "numWaiting": count(&|s| matches!(s, Queued | Paused)),
                "numStopped": count(&|s| matches!(s, Completed | Failed(_))),
                "numStoppedTotal": count(&|s| matches!(s, Completed | Failed(_))),
            }))
        }
        "aria2.getVersion" => Ok(json!({
            "version": "1.37.0",
            "enabledFeatures": ["Async DNS", "BitTorrent", "GZip", "HTTPS", "Message Digest"],
            "downloadCraft": crate::model::APP_VERSION,
        })),
        "aria2.getSessionInfo" => Ok(json!({ "sessionId": format!("{:040x}", std::process::id()) })),
        "system.listMethods" => Ok(json!(METHODS)),
        "system.listNotifications" => Ok(json!([
            "aria2.onDownloadStart", "aria2.onDownloadPause", "aria2.onDownloadStop",
            "aria2.onDownloadComplete", "aria2.onDownloadError", "aria2.onBtDownloadComplete"
        ])),
        _ => Err(RpcError(-32601, "Method not found.".into())),
    }
}

const METHODS: &[&str] = &[
    "aria2.addUri", "aria2.addTorrent", "aria2.addMetalink", "aria2.remove", "aria2.forceRemove", "aria2.pause", "aria2.pauseAll",
    "aria2.forcePause", "aria2.forcePauseAll", "aria2.unpause", "aria2.unpauseAll", "aria2.tellStatus", "aria2.getUris",
    "aria2.getFiles", "aria2.getPeers", "aria2.getServers", "aria2.tellActive", "aria2.tellWaiting", "aria2.tellStopped",
    "aria2.changePosition", "aria2.changeUri", "aria2.getOption", "aria2.changeOption", "aria2.getGlobalOption",
    "aria2.changeGlobalOption", "aria2.getGlobalStat", "aria2.purgeDownloadResult", "aria2.removeDownloadResult",
    "aria2.getVersion", "aria2.getSessionInfo", "aria2.shutdown", "aria2.forceShutdown", "aria2.saveSession",
    "system.multicall", "system.listMethods", "system.listNotifications",
];

/// Check and take off the token, then run the call.
fn checked(method: &str, params: &[Value], secret: &str) -> Result<Value, RpcError> {
    // system.listMethods / listNotifications need no token (as in aria2).
    if method == "system.listMethods" || method == "system.listNotifications" {
        return call(method, params);
    }
    let want = format!("token:{secret}");
    // system.multicall carries no token of its own (as in aria2: AriaNg and
    // the add-ons put it in each call inside); one in front is skipped.
    if method == "system.multicall" {
        let rest = match params.first().and_then(Value::as_str) {
            Some(_) => &params[1..],
            None => params,
        };
        let calls = rest.first().and_then(Value::as_array).cloned().unwrap_or_default();
        let out: Vec<Value> = calls
            .iter()
            .map(|c| {
                let m = c.get("methodName").and_then(Value::as_str).unwrap_or("");
                let p = c.get("params").and_then(Value::as_array).cloned().unwrap_or_default();
                if m == "system.multicall" {
                    return json!({ "code": 1, "message": "Recursive system.multicall forbidden." });
                }
                match checked(m, &p, secret) {
                    Ok(v) => json!([v]),
                    Err(RpcError(code, message)) => json!({ "code": code, "message": message }),
                }
            })
            .collect();
        return Ok(json!(out));
    }
    match params.first().and_then(Value::as_str) {
        Some(t) if constant_eq(t.as_bytes(), want.as_bytes()) => {}
        _ => return Err(RpcError(1, "Unauthorized".into())),
    }
    call(method, &params[1..])
}

fn constant_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// One JSON-RPC request object → its response object.
fn answer(req: &Value, secret: &str) -> Value {
    let id = req.get("id").cloned().unwrap_or(Value::Null);
    let Some(method) = req.get("method").and_then(Value::as_str) else {
        return json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32600, "message": "Invalid Request." } });
    };
    let params = req.get("params").and_then(Value::as_array).cloned().unwrap_or_default();
    match checked(method, &params, secret) {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(RpcError(code, message)) => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } }),
    }
}

/// A whole HTTP body: one request or a list of them.
pub fn handle(body: &[u8], secret: &str) -> Value {
    match serde_json::from_slice::<Value>(body) {
        Ok(Value::Array(reqs)) => json!(reqs.iter().map(|r| answer(r, secret)).collect::<Vec<_>>()),
        Ok(req) => answer(&req, secret),
        Err(_) => json!({ "jsonrpc": "2.0", "id": null, "error": { "code": -32700, "message": "Parse error." } }),
    }
}

fn reply(v: Value, callback: Option<String>) -> axum::response::Response {
    use axum::response::IntoResponse;
    let (body, kind) = match callback.filter(|c| !c.is_empty() && c.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_' || ch == '.')) {
        Some(cb) => (format!("{cb}({v})"), "text/javascript"),
        None => (v.to_string(), "application/json-rpc"),
    };
    (
        [
            (axum::http::header::CONTENT_TYPE, kind),
            (axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN, "*"),
            (axum::http::header::ACCESS_CONTROL_ALLOW_HEADERS, "Content-Type"),
            (axum::http::header::ACCESS_CONTROL_ALLOW_METHODS, "POST, GET, OPTIONS"),
        ],
        body,
    )
        .into_response()
}

/// The notification aria2 sends when a download's state turns into `word`
/// (see [`status_word`]); None for "waiting" (aria2 sends none).
fn notice_for(word: &str) -> Option<&'static str> {
    Some(match word {
        "active" => "aria2.onDownloadStart",
        "paused" => "aria2.onDownloadPause",
        "complete" => "aria2.onDownloadComplete",
        "error" => "aria2.onDownloadError",
        "removed" => "aria2.onDownloadStop",
        _ => return None,
    })
}

/// The notifications owed between two looks at the rows (id → state
/// word): a row whose state changed, or that left the list ("removed").
/// Rows seen for the first time are announced only when active.
fn notices(before: &std::collections::HashMap<u64, &'static str>, now: &std::collections::HashMap<u64, &'static str>) -> Vec<Value> {
    let mut out = Vec::new();
    let mut ids: Vec<u64> = now.keys().chain(before.keys()).copied().collect();
    ids.sort_unstable();
    ids.dedup();
    for id in ids {
        let word = match (before.get(&id), now.get(&id)) {
            (Some(a), Some(b)) if a != b => *b,
            (None, Some(b)) if *b == "active" => *b,
            (Some(a), None) if *a != "complete" && *a != "error" => "removed",
            _ => continue,
        };
        if let Some(method) = notice_for(word) {
            out.push(json!({ "jsonrpc": "2.0", "method": method, "params": [{ "gid": gid(id) }] }));
        }
    }
    out
}

fn states() -> std::collections::HashMap<u64, &'static str> {
    rows().iter().map(|d| (d.id, status_word(&d.status))).collect()
}

/// One WebSocket client: each text message is a request (or a list), each
/// answer goes back on the socket; every second the rows are looked at and
/// changes are pushed as notifications.
async fn websocket(mut socket: axum::extract::ws::WebSocket) {
    use axum::extract::ws::Message;
    let mut seen = tokio::task::spawn_blocking(states).await.unwrap_or_default();
    let mut tick = tokio::time::interval(std::time::Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {
            msg = socket.recv() => {
                let text = match msg {
                    Some(Ok(Message::Text(t))) => t.to_string(),
                    Some(Ok(Message::Binary(b))) => String::from_utf8_lossy(&b).into_owned(),
                    Some(Ok(Message::Ping(_) | Message::Pong(_))) => continue,
                    _ => return,
                };
                if text.len() > MAX_BODY {
                    return;
                }
                let secret = secret();
                let v = tokio::task::spawn_blocking(move || handle(text.as_bytes(), &secret)).await.unwrap_or(Value::Null);
                if socket.send(Message::Text(v.to_string().into())).await.is_err() {
                    return;
                }
            }
            _ = tick.tick() => {
                let now = tokio::task::spawn_blocking(states).await.unwrap_or_default();
                for n in notices(&seen, &now) {
                    if socket.send(Message::Text(n.to_string().into())).await.is_err() {
                        return;
                    }
                }
                seen = now;
            }
        }
    }
}

fn router() -> axum::Router {
    use axum::routing::post;
    let posted = |body: axum::body::Bytes| async move {
        let secret = secret();
        let v = tokio::task::spawn_blocking(move || handle(&body, &secret)).await.unwrap_or(Value::Null);
        reply(v, None)
    };
    // GET /jsonrpc?method=…&id=…&params=<base64 JSON>[&jsoncallback=…],
    // or a WebSocket asked for on the same address.
    let got = |ws: Result<axum::extract::ws::WebSocketUpgrade, axum::extract::ws::rejection::WebSocketUpgradeRejection>, uri: axum::http::Uri| async move {
        if let Ok(ws) = ws {
            use axum::response::IntoResponse;
            return ws.max_message_size(MAX_BODY).on_upgrade(websocket).into_response();
        }
        let q: std::collections::HashMap<String, String> = url::form_urlencoded::parse(uri.query().unwrap_or("").as_bytes()).into_owned().collect();
        let params: Value = q
            .get("params")
            .and_then(|p| crate::cnl::b64_decode(&p.replace(' ', "+")))
            .and_then(|b: Vec<u8>| serde_json::from_slice(&b).ok())
            .unwrap_or(json!([]));
        let req = json!({ "jsonrpc": "2.0", "method": q.get("method").cloned().unwrap_or_default(), "id": q.get("id").cloned().unwrap_or_default(), "params": params });
        let secret = secret();
        let v = tokio::task::spawn_blocking(move || answer(&req, &secret)).await.unwrap_or(Value::Null);
        reply(v, q.get("jsoncallback").cloned())
    };
    axum::Router::new()
        .route("/jsonrpc", post(posted).get(got).options(|| async { reply(Value::Null, None) }))
        .layer(axum::extract::DefaultBodyLimit::max(MAX_BODY))
}

/// Start listening on a thread of its own. The port may be taken (aria2
/// itself runs): then it says so and stays off.
pub fn start() -> Result<(), String> {
    let _ = secret();
    let listener = std::net::TcpListener::bind(("127.0.0.1", PORT)).map_err(|e| format!("port {PORT} is in use ({e})"))?;
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    std::thread::Builder::new()
        .name("aria2-rpc".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
            rt.block_on(async move {
                let Ok(l) = tokio::net::TcpListener::from_std(listener) else { return };
                let _ = axum::serve(l, router()).await;
            });
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_need_the_token() {
        let r = handle(br#"{"jsonrpc":"2.0","id":"q","method":"aria2.getVersion","params":["token:nope"]}"#, "s3cret");
        assert_eq!(r["error"]["message"], "Unauthorized");
        let r = handle(br#"{"jsonrpc":"2.0","id":"q","method":"aria2.getVersion","params":["token:s3cret"]}"#, "s3cret");
        assert_eq!(r["result"]["version"], "1.37.0");
        assert_eq!(r["id"], "q");
        let r = handle(br#"{"jsonrpc":"2.0","id":1,"method":"system.listMethods"}"#, "s3cret");
        assert!(r["result"].as_array().unwrap().iter().any(|m| m == "aria2.addUri"));
    }

    #[test]
    fn multicall_and_batches_answer_each() {
        let r = handle(
            br#"{"jsonrpc":"2.0","id":1,"method":"system.multicall","params":["token:k",[{"methodName":"aria2.getVersion","params":["token:k"]},{"methodName":"aria2.nothing","params":["token:k"]}]]}"#,
            "k",
        );
        let out = r["result"].as_array().unwrap();
        assert_eq!(out[0][0]["version"], "1.37.0");
        assert_eq!(out[1]["code"], -32601);
        // As AriaNg sends it: no token on the multicall, one in each call;
        // a call inside without it is refused on its own.
        let r = handle(
            br#"{"jsonrpc":"2.0","id":2,"method":"system.multicall","params":[[{"methodName":"aria2.getVersion","params":["token:k"]},{"methodName":"aria2.getVersion","params":[]}]]}"#,
            "k",
        );
        let out = r["result"].as_array().unwrap();
        assert_eq!(out[0][0]["version"], "1.37.0");
        assert_eq!(out[1]["message"], "Unauthorized");
        let r = handle(br#"[{"id":1,"method":"aria2.getVersion","params":["token:k"]},{"id":2,"method":"aria2.getVersion","params":[]}]"#, "k");
        assert_eq!(r[0]["result"]["version"], "1.37.0");
        assert_eq!(r[1]["error"]["message"], "Unauthorized");
        assert_eq!(handle(b"not json", "k")["error"]["code"], -32700);
    }

    #[test]
    fn notifications_follow_state_changes() {
        let m = |v: &[(u64, &'static str)]| v.iter().copied().collect::<std::collections::HashMap<_, _>>();
        let before = m(&[(1, "waiting"), (2, "active"), (3, "active"), (4, "complete"), (5, "paused")]);
        let now = m(&[(1, "active"), (2, "complete"), (3, "active"), (4, "complete"), (6, "active"), (7, "waiting")]);
        let got: Vec<(String, String)> = notices(&before, &now)
            .iter()
            .map(|n| (n["method"].as_str().unwrap().to_string(), n["params"][0]["gid"].as_str().unwrap().to_string()))
            .collect();
        assert_eq!(
            got,
            vec![
                ("aria2.onDownloadStart".into(), gid(1)),
                ("aria2.onDownloadComplete".into(), gid(2)),
                ("aria2.onDownloadStop".into(), gid(5)),
                ("aria2.onDownloadStart".into(), gid(6)),
            ]
        );
    }

    /// A real WebSocket client: calls answer on the socket.
    #[tokio::test(flavor = "multi_thread")]
    async fn websocket_answers_calls() {
        use futures_util::{SinkExt, StreamExt};
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move { axum::serve(l, router()).await });
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://127.0.0.1:{port}/jsonrpc")).await.unwrap();
        ws.send(tokio_tungstenite::tungstenite::Message::Text(r#"{"jsonrpc":"2.0","id":"w","method":"system.listMethods"}"#.into())).await.unwrap();
        let reply = loop {
            if let tokio_tungstenite::tungstenite::Message::Text(t) = ws.next().await.unwrap().unwrap() {
                let v: Value = serde_json::from_str(&t).unwrap();
                if v["id"] == "w" {
                    break v;
                }
            }
        };
        assert!(reply["result"].as_array().unwrap().iter().any(|m| m == "aria2.addUri"));
    }

    #[test]
    fn gids_and_limits() {
        assert_eq!(gid(42), "000000000000002a");
        assert_eq!(id_of(&json!("000000000000002a")), Some(42));
        assert_eq!(limit_kbps("1M"), Some(1024));
        assert_eq!(limit_kbps("512K"), Some(512));
        assert_eq!(limit_kbps("2048"), Some(2));
    }
}
