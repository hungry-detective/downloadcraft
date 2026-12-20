//! Preview while downloading: play a video or a song from its start before
//! it is complete.
//!
//! A small server on `127.0.0.1` (a random port, and a random key in every
//! address, so no web page can guess it) serves a download's file as it
//! stands: the finished file, the engine's unfinished `<file>.dcdata` (full
//! size, holes where nothing arrived yet) or a one-connection `.dcpart`.
//! Players ask for byte ranges; a range not there yet is waited for (the
//! engine's journal, rewritten every few seconds after the data is flushed,
//! says which ranges are still missing), up to a minute without progress.
//!
//! The player: VLC or mpv when installed (they play anything, MKV too),
//! else the default browser (MP4, WebM, MP3, M4A…).

use crate::model::{config_dir, DownloadItem};
use std::sync::OnceLock;

/// (port, key) of the running server.
static SERVER: OnceLock<(u16, String)> = OnceLock::new();

const VIDEO_AUDIO: &[&str] = &["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "flv", "wmv", "3gp", "mp3", "m4a", "aac", "opus", "ogg", "oga", "wav", "flac", "wma"];

/// Whether a file of this name can be previewed.
pub fn can_preview(name: &str) -> bool {
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    VIDEO_AUDIO.contains(&ext.as_str())
}

fn mime(name: &str) -> &'static str {
    match name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default().as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mkv" => "video/x-matroska",
        "mov" => "video/quicktime",
        "avi" => "video/x-msvideo",
        "ts" => "video/mp2t",
        "mp3" => "audio/mpeg",
        "m4a" | "aac" => "audio/mp4",
        "opus" | "ogg" | "oga" => "audio/ogg",
        "wav" => "audio/wav",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
}

fn row(id: u64) -> Option<DownloadItem> {
    config_dir()
        .and_then(|d| crate::model::read_queue_items(&d.join("queue.json")).ok())
        .and_then(|v| v.into_iter().find(|d| d.id == id))
}

/// Where a download's bytes are now, and what is there.
#[derive(Debug, Clone, PartialEq)]
enum Source {
    /// The finished file: all of it.
    Whole(std::path::PathBuf, u64),
    /// The engine's data file and its journal (missing ranges).
    Parts { data: std::path::PathBuf, journal: std::path::PathBuf, total: u64 },
    /// A one-connection download: bytes 0..its length.
    Growing(std::path::PathBuf, Option<u64>),
}

fn source_of(d: &DownloadItem) -> Option<Source> {
    let dest = d.dest_path();
    if matches!(d.status, crate::model::Status::Completed) {
        let len = std::fs::metadata(&dest).ok()?.len();
        return Some(Source::Whole(dest, len));
    }
    let mut places = vec![None];
    if let Some(w) = crate::engine::work_dir() {
        places.push(Some(w));
    }
    for w in places {
        let data = downloadcraft_engine::data_path_in(&dest, w.as_deref());
        let journal = downloadcraft_engine::journal_path_in(&dest, w.as_deref());
        if data.is_file() {
            let total = d.total_bytes.or_else(|| journal_of(&journal).map(|j| j.0)).or_else(|| std::fs::metadata(&data).ok().map(|m| m.len()))?;
            return Some(Source::Parts { data, journal, total });
        }
    }
    let part = dest.with_extension("dcpart");
    if part.is_file() {
        return Some(Source::Growing(part, d.total_bytes));
    }
    // Finished a moment ago (renamed into place).
    let len = std::fs::metadata(&dest).ok()?.len();
    Some(Source::Whole(dest, len))
}

/// (total, missing ranges) from the engine's journal.
fn journal_of(path: &std::path::Path) -> Option<(u64, Vec<(u64, u64)>)> {
    let v: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let total = v.get("total")?.as_u64()?;
    let rem = v
        .get("remaining")?
        .as_array()?
        .iter()
        .filter_map(|r| Some((r.get(0)?.as_u64()?, r.get(1)?.as_u64()?)))
        .collect();
    Some((total, rem))
}

/// How many bytes from `pos` on are there now (0: none yet).
fn ready_from(pos: u64, total: u64, missing: &[(u64, u64)]) -> u64 {
    if pos >= total {
        return 0;
    }
    let mut end = total;
    for &(a, b) in missing {
        if a <= pos && pos < b {
            return 0;
        }
        if a > pos && a < end {
            end = a;
        }
    }
    end - pos
}

/// The file's size and how many bytes are readable at `pos` now; None when
/// the download is gone. A finished download turns into its whole file.
fn readable(id: u64, pos: u64) -> Option<(std::path::PathBuf, u64, u64)> {
    let d = row(id)?;
    match source_of(&d)? {
        Source::Whole(p, len) => Some((p, len, len.saturating_sub(pos))),
        Source::Parts { data, journal, total } => {
            // No journal yet (the first seconds): nothing is known as safe.
            let missing = journal_of(&journal).map(|j| j.1).unwrap_or_else(|| vec![(0, total)]);
            Some((data, total, ready_from(pos, total, &missing)))
        }
        Source::Growing(p, total) => {
            let len = std::fs::metadata(&p).ok()?.len();
            Some((p, total.unwrap_or(len), len.saturating_sub(pos)))
        }
    }
}

/// Parse "bytes=a-b" / "bytes=a-" / "bytes=-n".
fn range(h: Option<&str>, total: u64) -> Option<(u64, u64)> {
    let r = h?.trim().strip_prefix("bytes=")?.split(',').next()?.trim();
    let (a, b) = r.split_once('-')?;
    if a.is_empty() {
        let n: u64 = b.parse().ok()?;
        return Some((total.saturating_sub(n), total.saturating_sub(1)));
    }
    let a: u64 = a.parse().ok()?;
    let b = if b.is_empty() { total.saturating_sub(1) } else { b.parse::<u64>().ok()?.min(total.saturating_sub(1)) };
    (a <= b).then_some((a, b))
}

async fn serve_file(key: String, path: axum::extract::Path<(String, u64, String)>, headers: axum::http::HeaderMap) -> axum::response::Response {
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    let axum::extract::Path((k, id, name)) = path;
    if k != key {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some((_, total, _)) = tokio::task::spawn_blocking(move || readable(id, 0)).await.ok().flatten() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let asked = range(headers.get(header::RANGE).and_then(|v| v.to_str().ok()), total);
    let (start, end) = asked.unwrap_or((0, total.saturating_sub(1)));
    if total == 0 || start >= total {
        return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{total}"))]).into_response();
    }
    // The bytes, as they become ready: read what is there, wait for the rest.
    let stream = futures_util::stream::unfold((start, std::time::Instant::now()), move |(pos, mut last)| async move {
        if pos > end {
            return None;
        }
        loop {
            let got = tokio::task::spawn_blocking(move || readable(id, pos)).await.ok().flatten();
            let Some((file, _, ready)) = got else { return None };
            if ready > 0 {
                let n = ready.min(end - pos + 1).min(512 * 1024) as usize;
                let chunk = tokio::task::spawn_blocking(move || -> std::io::Result<Vec<u8>> {
                    use std::io::{Read, Seek, SeekFrom};
                    let mut f = std::fs::File::open(&file)?;
                    f.seek(SeekFrom::Start(pos))?;
                    let mut buf = vec![0u8; n];
                    let mut got = 0;
                    while got < n {
                        let k = f.read(&mut buf[got..])?;
                        if k == 0 {
                            break;
                        }
                        got += k;
                    }
                    buf.truncate(got);
                    Ok(buf)
                })
                .await;
                match chunk {
                    Ok(Ok(buf)) if !buf.is_empty() => {
                        let next = pos + buf.len() as u64;
                        return Some((Ok::<Vec<u8>, std::io::Error>(buf), (next, std::time::Instant::now())));
                    }
                    _ => {}
                }
            }
            // Not there yet: wait for the download, at most a minute without
            // any progress (then the player sees the end of the stream).
            if last.elapsed() > std::time::Duration::from_secs(60) {
                return None;
            }
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            if ready > 0 {
                last = std::time::Instant::now();
            }
        }
    });
    let status = if asked.is_some() { StatusCode::PARTIAL_CONTENT } else { StatusCode::OK };
    let mut resp = axum::response::Response::new(axum::body::Body::from_stream(stream));
    *resp.status_mut() = status;
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime(&name)));
    h.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("bytes"));
    if let Ok(v) = header::HeaderValue::from_str(&(end - start + 1).to_string()) {
        h.insert(header::CONTENT_LENGTH, v);
    }
    if asked.is_some() {
        if let Ok(v) = header::HeaderValue::from_str(&format!("bytes {start}-{end}/{total}")) {
            h.insert(header::CONTENT_RANGE, v);
        }
    }
    resp
}

/// Start the server once (a thread of its own); its port and key.
fn server() -> Option<(u16, String)> {
    if let Some(s) = SERVER.get() {
        return Some(s.clone());
    }
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).ok()?;
    listener.set_nonblocking(true).ok()?;
    let port = listener.local_addr().ok()?.port();
    let key: String = (0..12).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
    let k2 = key.clone();
    std::thread::Builder::new()
        .name("preview".into())
        .spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() else { return };
            rt.block_on(async move {
                let Ok(l) = tokio::net::TcpListener::from_std(listener) else { return };
                let app = axum::Router::new().route(
                    "/p/{key}/{id}/{name}",
                    axum::routing::get(move |p, h| serve_file(k2.clone(), p, h)),
                );
                let _ = axum::serve(l, app).await;
            });
        })
        .ok()?;
    let _ = SERVER.set((port, key));
    SERVER.get().cloned()
}

/// The address a player opens for download `id`.
pub fn address(id: u64) -> Option<String> {
    let d = row(id)?;
    let (port, key) = server()?;
    let name: String = url::form_urlencoded::byte_serialize(d.filename.as_bytes()).collect();
    Some(format!("http://127.0.0.1:{port}/p/{key}/{id}/{name}"))
}

/// A player that plays a stream from an address: VLC or mpv.
fn player() -> Option<std::path::PathBuf> {
    let mut c: Vec<std::path::PathBuf> = Vec::new();
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let b = std::path::PathBuf::from(base);
            c.push(b.join("VideoLAN").join("VLC").join("vlc.exe"));
            c.push(b.join("mpv").join("mpv.exe"));
            c.push(b.join("Programs").join("mpv").join("mpv.exe"));
        }
    }
    c.extend(["/usr/bin/vlc", "/usr/bin/mpv", "/Applications/VLC.app/Contents/MacOS/VLC"].map(std::path::PathBuf::from));
    c.into_iter().find(|p| p.is_file())
}

/// Preview download `id`: why not, when it cannot be.
pub fn open(id: u64) -> Result<(), String> {
    let d = row(id).ok_or("That download is gone.")?;
    if !can_preview(&d.filename) {
        return Err("Only videos and songs can be previewed.".into());
    }
    if source_of(&d).is_none() {
        return Err("Nothing of it is on disk yet: start it first (streams and site videos can be previewed once finished).".into());
    }
    let addr = address(id).ok_or("The preview could not start.")?;
    // Tests: the address goes to a file instead of a player.
    if let Some(f) = std::env::var_os("DOWNLOAD_CRAFT_PREVIEW_TO") {
        return std::fs::write(f, &addr).map_err(|e| e.to_string());
    }
    match player() {
        Some(p) => std::process::Command::new(p).arg(&addr).spawn().map(|_| ()).map_err(|e| e.to_string()),
        None => {
            crate::platform::open_url(&addr);
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_bytes_follow_the_journal() {
        let missing = vec![(100, 200), (300, 400)];
        assert_eq!(ready_from(0, 500, &missing), 100);
        assert_eq!(ready_from(150, 500, &missing), 0);
        assert_eq!(ready_from(200, 500, &missing), 100);
        assert_eq!(ready_from(450, 500, &missing), 50);
        assert_eq!(ready_from(500, 500, &missing), 0);
        assert_eq!(range(Some("bytes=10-19"), 100), Some((10, 19)));
        assert_eq!(range(Some("bytes=90-"), 100), Some((90, 99)));
        assert_eq!(range(Some("bytes=-10"), 100), Some((90, 99)));
        assert_eq!(range(Some("bytes=10-500"), 100), Some((10, 99)));
        assert!(can_preview("a.MKV") && !can_preview("a.zip"));
    }
}
