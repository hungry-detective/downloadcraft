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
//! Streams (HLS pieces) and yt-dlp downloads have no size while they run:
//! they play from the start as they grow, without seeking ([`Live`]).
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
    // The picture leg of a picture + sound download plays too (no sound).
    let leg = crate::engine::adaptive_video_leg(&dest);
    let mut spots: Vec<(std::path::PathBuf, Option<std::path::PathBuf>)> = places.into_iter().map(|w| (dest.clone(), w)).collect();
    spots.push((leg, None));
    for (dest, w) in spots {
        let data = downloadcraft_engine::data_path_in(&dest, w.as_deref());
        let journal = downloadcraft_engine::journal_path_in(&dest, w.as_deref());
        if data.is_file() {
            let total = journal_of(&journal).map(|j| j.0).or(d.total_bytes).or_else(|| std::fs::metadata(&data).ok().map(|m| m.len()))?;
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

/// A download whose size is not known while it runs, played from its start
/// as it grows: a stream's pieces (HLS, in order, init section first) or
/// yt-dlp's `.part` file.
#[derive(Debug, Clone, PartialEq)]
enum Live {
    /// "<name>.parts": `init.seg`, then `00000.seg`…, `count` pieces.
    Pieces { dir: std::path::PathBuf, dest: std::path::PathBuf },
    /// yt-dlp's unfinished file; `same` when the finished file has the
    /// same bytes (one format, nothing merged after).
    Part { part: std::path::PathBuf, dest: std::path::PathBuf, same: bool },
}

fn live_of(d: &DownloadItem) -> Option<Live> {
    if matches!(d.status, crate::model::Status::Completed) {
        return None;
    }
    let dest = d.dest_path();
    let dir = crate::engine::hls_dir(&dest);
    if dir.join("map.json").is_file() {
        return Some(Live::Pieces { dir, dest });
    }
    let part = crate::engine::ytdlp_live_part(&dest)?;
    // "Movie.f137.mp4.part": one of several formats merged at the end.
    let name = part.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let same = !name.split('.').any(|w| w.len() > 1 && w.starts_with('f') && w[1..].bytes().all(|b| b.is_ascii_digit()));
    Some(Live::Part { part, dest, same })
}

/// What the player gets at `pos`.
#[derive(Debug, PartialEq)]
enum LiveRead {
    Data(Vec<u8>),
    /// Not there yet.
    Wait,
    /// The end of it.
    End,
}

fn read_at(path: &std::path::Path, pos: u64, n: usize) -> Option<Vec<u8>> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    f.seek(SeekFrom::Start(pos)).ok()?;
    let mut buf = vec![0u8; n];
    let mut got = 0;
    while got < n {
        match f.read(&mut buf[got..]) {
            Ok(0) | Err(_) => break,
            Ok(k) => got += k,
        }
    }
    buf.truncate(got);
    (!buf.is_empty()).then_some(buf)
}

/// Read up to `n` bytes at `pos` of a live download. The pieces joined in
/// order are the finished file's bytes, so once they are merged (the folder
/// goes away) the merged file goes on at the same place.
fn live_read(live: &Live, done: bool, pos: u64, n: usize) -> LiveRead {
    let merged = |dest: &std::path::Path| -> LiveRead {
        for f in [dest.with_extension("dcpart"), dest.to_path_buf()] {
            if let Some(b) = read_at(&f, pos, n) {
                return LiveRead::Data(b);
            }
        }
        if done && std::fs::metadata(dest).map(|m| m.len() <= pos).unwrap_or(true) {
            LiveRead::End
        } else {
            LiveRead::Wait
        }
    };
    match live {
        Live::Pieces { dir, dest } => {
            let count = std::fs::read(dir.join("map.json"))
                .ok()
                .and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok())
                .and_then(|v| v.get("count").and_then(|c| c.as_u64()));
            let Some(count) = count else { return merged(dest) };
            let init = dir.join("init.seg");
            let pieces = init.is_file().then_some(init).into_iter().chain((0..count as usize).map(|i| dir.join(format!("{i:05}.seg"))));
            let mut off = 0u64;
            for p in pieces {
                match std::fs::metadata(&p) {
                    Ok(m) if pos < off + m.len() => {
                        return read_at(&p, pos - off, n).map(LiveRead::Data).unwrap_or_else(|| merged(dest));
                    }
                    Ok(m) => off += m.len(),
                    // Not there yet, or already merged into the file.
                    Err(_) => return merged(dest),
                }
            }
            if dir.exists() {
                LiveRead::Wait
            } else {
                merged(dest)
            }
        }
        Live::Part { part, dest, same } => {
            if let Some(b) = read_at(part, pos, n) {
                return LiveRead::Data(b);
            }
            if part.is_file() {
                return LiveRead::Wait;
            }
            if *same {
                merged(dest)
            } else {
                LiveRead::End
            }
        }
    }
}

/// Serve a live download from its start (no size, no seeking).
async fn serve_live(id: u64, live: Live, name: &str, headers: &axum::http::HeaderMap) -> axum::response::Response {
    use axum::http::{header, StatusCode};
    use axum::response::IntoResponse;
    // A player that asks for a later place cannot get it: there is no size.
    if let Some((a, _)) = range(headers.get(header::RANGE).and_then(|v| v.to_str().ok()), u64::MAX) {
        if a > 0 {
            return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, "bytes */*")]).into_response();
        }
    }
    let stream = futures_util::stream::unfold((0u64, std::time::Instant::now(), live), move |(pos, last, live)| async move {
        loop {
            let l2 = live.clone();
            let r = tokio::task::spawn_blocking(move || {
                let done = row(id).map(|d| matches!(d.status, crate::model::Status::Completed)).unwrap_or(true);
                live_read(&l2, done, pos, 512 * 1024)
            })
            .await
            .unwrap_or(LiveRead::End);
            match r {
                LiveRead::Data(b) => {
                    let next = pos + b.len() as u64;
                    return Some((Ok::<Vec<u8>, std::io::Error>(b), (next, std::time::Instant::now(), live)));
                }
                LiveRead::End => return None,
                LiveRead::Wait => {
                    if last.elapsed() > std::time::Duration::from_secs(60) {
                        return None;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(400)).await;
                }
            }
        }
    });
    let mut resp = axum::response::Response::new(axum::body::Body::from_stream(stream));
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, header::HeaderValue::from_static(mime(name)));
    h.insert(header::ACCEPT_RANGES, header::HeaderValue::from_static("none"));
    resp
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
    // Streams and yt-dlp downloads: from the start, as they grow.
    if let Some(live) = tokio::task::spawn_blocking(move || row(id).and_then(|d| live_of(&d))).await.ok().flatten() {
        return serve_live(id, live, &name, &headers).await;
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
            let Some((file, total, ready)) = got else { return None };
            // The download fills from where the player reads first.
            if ready < (4 << 20).min(total.saturating_sub(pos)) {
                crate::engine::set_player_at(id, pos + ready);
            }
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
    if source_of(&d).is_none() && live_of(&d).is_none() {
        return Err("Nothing of it is on disk yet: start it first.".into());
    }
    let addr = address(id).ok_or("The preview could not start.")?;
    // Tests: the address goes to a file instead of a player.
    if let Some(f) = std::env::var_os("DOWNLOAD_CRAFT_PREVIEW_TO") {
        return std::fs::write(f, &addr).map_err(|e| e.to_string());
    }
    match player() {
        Some(p) => {
            let mut cmd = std::process::Command::new(p);
            cmd.arg(&addr);
            crate::platform::start_program(cmd, "the player");
            Ok(())
        }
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

    /// A stream's pieces play in order (init first) while they arrive, wait
    /// for a missing one, and go on in the merged file at the same place.
    #[test]
    fn stream_pieces_play_while_they_arrive() {
        let base = std::env::temp_dir().join(format!("dc-live-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let dest = base.join("Movie.mp4");
        let dir = crate::engine::hls_dir(&dest);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("map.json"), r#"{"count":3,"done":[]}"#).unwrap();
        std::fs::write(dir.join("init.seg"), b"II").unwrap();
        std::fs::write(dir.join("00000.seg"), b"aaa").unwrap();
        std::fs::write(dir.join("00002.seg"), b"ccc").unwrap();
        let live = Live::Pieces { dir: dir.clone(), dest: dest.clone() };
        assert_eq!(live_read(&live, false, 0, 100), LiveRead::Data(b"II".to_vec()));
        assert_eq!(live_read(&live, false, 3, 100), LiveRead::Data(b"aa".to_vec()));
        assert_eq!(live_read(&live, false, 5, 100), LiveRead::Wait);
        std::fs::write(dir.join("00001.seg"), b"bbb").unwrap();
        assert_eq!(live_read(&live, false, 5, 100), LiveRead::Data(b"bbb".to_vec()));
        assert_eq!(live_read(&live, false, 9, 100), LiveRead::Data(b"cc".to_vec()));
        assert_eq!(live_read(&live, false, 11, 100), LiveRead::Wait);
        // Merged: the folder goes, the file holds the same bytes.
        std::fs::remove_dir_all(&dir).unwrap();
        std::fs::write(&dest, b"IIaaabbbccc").unwrap();
        assert_eq!(live_read(&live, false, 8, 100), LiveRead::Data(b"ccc".to_vec()));
        assert_eq!(live_read(&live, true, 11, 100), LiveRead::End);
        // yt-dlp's part of one of two formats: ends with the part.
        let part = base.join("Movie.f137.mp4.part");
        std::fs::write(&part, b"vid").unwrap();
        let p = Live::Part { part: part.clone(), dest: dest.clone(), same: false };
        assert_eq!(live_read(&p, false, 0, 100), LiveRead::Data(b"vid".to_vec()));
        assert_eq!(live_read(&p, false, 3, 100), LiveRead::Wait);
        std::fs::remove_file(&part).unwrap();
        assert_eq!(live_read(&p, false, 3, 100), LiveRead::End);
        let _ = std::fs::remove_dir_all(&base);
    }
}
