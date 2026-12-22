//! "Send to another computer": a download of this list goes to another
//! Download Craft (on the same network, its Remote control on), with its
//! link, name, cookies and headers; an unfinished one takes its data along
//! (`<file>.dcdata` and `<file>.dcjournal`, which name no paths), so the
//! other computer goes on where this one stopped.
//!
//! The other computer is paired once, like a phone: its Settings →
//! Remote control shows a 6-digit code; this computer sends it to
//! `/api/pair` and keeps the token it gets (`computers.json`). Sending is
//! `/api/upload/{stage}/data|journal` (held there), then `/api/take` (the
//! row, which places the data and starts). Once the other computer has it all, the row leaves this list
//! (a move, not a copy).
//!
//! Streams (HLS pieces), yt-dlp's part files, merge work folders and
//! unfinished torrents have no `.dcdata`: their pieces travel as one tar
//! (`/api/upload/{stage}/pack`, see [`pack_paths`]), unpacked beside the
//! file there, so those go on where they stopped too.

use crate::model::{config_dir, DownloadItem};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Computer {
    pub name: String,
    /// "http://192.168.1.20:8765" (or https).
    pub address: String,
    pub token: String,
}

fn path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("computers.json"))
}

pub fn computers() -> Vec<Computer> {
    path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

fn save(v: &[Computer]) {
    if let (Some(p), Ok(json)) = (path(), serde_json::to_string_pretty(v)) {
        let _ = crate::model::atomic_write(&p, json.as_bytes());
    }
}

pub fn forget(address: &str) {
    let mut v = computers();
    v.retain(|c| c.address != address);
    save(&v);
}

/// "192.168.1.20" / "pc:8765" / "https://pc:8765/" → "http(s)://host:port".
pub fn normalize(address: &str) -> String {
    let a = address.trim().trim_end_matches('/');
    let (scheme, rest) = match a.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("http".to_string(), a),
    };
    let rest = rest.split('/').next().unwrap_or("");
    let has_port = rest.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    if has_port {
        format!("{scheme}://{rest}")
    } else {
        format!("{scheme}://{rest}:{}", crate::remote::DEFAULT_PORT)
    }
}

/// The other computer's own certificate is self-made (Remote control's
/// HTTPS): it is accepted, the pairing token is what proves who asks.
fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(std::time::Duration::from_secs(8))
        .user_agent(format!("download_craft/{}", crate::model::APP_VERSION))
        .build()?)
}

/// This device's name as others see it: the one set in Settings (or the
/// phone's PC & phone sheet), else the system's.
pub fn this_computer() -> String {
    let own = crate::model::ui_pref_str("device_name", "");
    if !own.trim().is_empty() {
        return own.trim().to_string();
    }
    #[cfg(target_os = "android")]
    if let Some(n) = crate::android::call("device_name", &[]).filter(|n| !n.trim().is_empty()) {
        return n;
    }
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Download Craft".into())
}

/// Run a future to its end from any thread (Settings, the main window).
fn block<T>(f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(f)
}

/// Pair with the computer at `address` using the code it shows.
pub fn pair(address: &str, code: &str, name: &str) -> Result<Computer> {
    let address = normalize(address);
    let token = block(async {
        // Both ways at once when this device listens too: a key for the
        // other one, and where to reach this one.
        let (back_address, back_token) = match (crate::model::ui_pref_bool("remote_enabled", false), crate::remote::lan_address()) {
            (true, Some(ip)) => {
                let port = crate::model::ui_pref_str("remote_port", "").trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(crate::remote::DEFAULT_PORT);
                let scheme = if crate::remote::https_on() { "https" } else { "http" };
                let host = address.split("://").nth(1).unwrap_or(&address).split(':').next().unwrap_or("").to_string();
                (format!("{scheme}://{ip}:{port}"), crate::remote::new_shortcut_key(if name.trim().is_empty() { &host } else { name.trim() }))
            }
            _ => (String::new(), String::new()),
        };
        let r = client()?
            .post(format!("{address}/api/pair"))
            .json(&serde_json::json!({ "code": code.trim(), "name": this_computer(), "back_address": back_address, "back_token": back_token }))
            .send()
            .await
            .with_context(|| format!("could not reach {address} (is its Remote control on?)"))?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !ok {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("pairing refused")));
        }
        let token = v["token"].as_str().map(str::to_string).ok_or_else(|| anyhow!("no token in the answer"))?;
        Ok((token, v["name"].as_str().unwrap_or("").trim().to_string()))
    })?;
    let (token, their_name) = token;
    let host = address.split("://").nth(1).unwrap_or(&address).split(':').next().unwrap_or("").to_string();
    // The name typed here, else the name the computer gives itself, else its address.
    let name = if !name.trim().is_empty() { name.trim().to_string() } else if !their_name.is_empty() { their_name } else { host };
    let c = Computer { name, address: address.clone(), token };
    let mut v = computers();
    v.retain(|x| x.address != address);
    v.push(c.clone());
    save(&v);
    Ok(c)
}

/// Offers a copied link to every paired device (their Add sheet opens
/// with it). Quietly skips devices that are off or away.
pub fn offer_link(url: String) {
    let to = computers();
    if to.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        let _ = block(async {
            let c = reqwest::Client::builder().danger_accept_invalid_certs(true).connect_timeout(std::time::Duration::from_secs(3)).timeout(std::time::Duration::from_secs(6)).build()?;
            for d in &to {
                let _ = c
                    .post(format!("{}/api/offer", d.address))
                    .header("Authorization", format!("Bearer {}", d.token))
                    .json(&serde_json::json!({ "url": url, "from": this_computer() }))
                    .send()
                    .await;
            }
            Ok(())
        });
    });
}

/// Download Craft computers and phones with Remote control on, on this
/// network: (name, address). Asks by UDP broadcast and waits ~1.5 s.
pub fn discover() -> Vec<(String, String)> {
    use std::net::UdpSocket;
    let mut found: Vec<(String, String)> = Vec::new();
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) else { return found };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(250)));
    let mut targets = vec![std::net::Ipv4Addr::BROADCAST];
    if let Some(ip) = crate::remote::lan_address().and_then(|a| a.parse::<std::net::Ipv4Addr>().ok()) {
        let o = ip.octets();
        targets.push(std::net::Ipv4Addr::new(o[0], o[1], o[2], 255));
    }
    let mine = crate::remote::lan_address();
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let mut asked = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut buf = [0u8; 1024];
    while std::time::Instant::now() < until {
        if asked.elapsed() >= std::time::Duration::from_millis(500) {
            for t in &targets {
                let _ = sock.send_to(crate::remote::FIND_ASK, (*t, crate::remote::FIND_PORT));
            }
            asked = std::time::Instant::now();
        }
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) else { continue };
        if v["app"] != "download_craft" {
            continue;
        }
        let ip = from.ip().to_string();
        if mine.as_deref() == Some(ip.as_str()) {
            continue;
        }
        let address = format!("{}://{ip}:{}", v["scheme"].as_str().unwrap_or("http"), v["port"].as_u64().unwrap_or(crate::remote::DEFAULT_PORT as u64));
        let name = v["name"].as_str().unwrap_or(&ip).to_string();
        if !found.iter().any(|(_, a)| *a == address) {
            found.push((name, address));
        }
    }
    found
}

/// Gives a paired device another name (only here).
pub fn rename(address: &str, name: &str) {
    let mut v = computers();
    for c in v.iter_mut() {
        if c.address == address && !name.trim().is_empty() {
            c.name = name.trim().to_string();
        }
    }
    if let (Some(p), Ok(s)) = (path(), serde_json::to_string_pretty(&v)) {
        let _ = std::fs::write(p, s);
    }
}

/// Adds (or replaces, by address) a paired device.
pub fn remember(c: Computer) {
    let mut v = computers();
    v.retain(|x| x.address != c.address);
    v.push(c);
    save(&v);
}

pub fn news_pub(s: String) {
    news(s);
}

/// Sends a link only (the other device downloads it), from the Add sheet.
pub fn send_link_in_background(url: String, filename: String, quality: String, to: Computer) {
    std::thread::spawn(move || {
        // No name typed: the link's own file name when it has one (else the
        // other side named it download.bin).
        let filename = if filename.trim().is_empty() {
            let f = crate::model::filename_from_url(&url);
            if f.contains('.') && !f.starts_with("download") { f } else { String::new() }
        } else {
            filename
        };
        let mut item = DownloadItem::new(0, url, filename.clone(), String::new(), 8);
        item.quality_pref = quality;
        let shown = if filename.is_empty() { item.url.clone() } else { filename };
        match send_parts(&item, &to, None, None, "") {
            Ok(_) => news(format!("Sent {shown} to {}: it downloads there.", to.name)),
            Err(e) => news(format!("Could not send {shown} to {}: {e:#}", to.name)),
        }
    });
}

/// Messages for the main window's log (from the sending threads).
static NEWS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn take_news() -> Vec<String> {
    std::mem::take(&mut *NEWS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn news(s: String) {
    NEWS.lock().unwrap_or_else(|e| e.into_inner()).push(s);
}

/// The unfinished data of `dest` (beside it, or in the temporary folder).
pub fn partial_files(dest: &std::path::Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut places = vec![None];
    if let Some(w) = crate::engine::work_dir() {
        places.push(Some(w));
    }
    places.into_iter().find_map(|w| {
        let d = downloadcraft_engine::data_path_in(dest, w.as_deref());
        let j = downloadcraft_engine::journal_path_in(dest, w.as_deref());
        (d.is_file() && j.is_file()).then_some((d, j))
    })
}

/// The pieces to pack for an unfinished download with no `.dcdata`: a
/// torrent's file or folder as it is so far (BitTorrent checks what is
/// there and fetches the rest), else the stream / yt-dlp / merge pieces
/// (`engine::work_paths`).
pub fn pack_paths(item: &DownloadItem) -> Vec<std::path::PathBuf> {
    let dest = item.dest_path();
    if crate::torrent::is_torrent(&item.url) {
        return if dest.exists() { vec![dest] } else { Vec::new() };
    }
    crate::engine::work_paths(&dest)
}

/// The `.torrent` file on this computer that `url` names (not a magnet or
/// web link): it has to travel with the row.
pub fn local_torrent_file(url: &str) -> Option<std::path::PathBuf> {
    if !crate::torrent::is_torrent(url) || url.starts_with("magnet:") || url.starts_with("http://") || url.starts_with("https://") {
        return None;
    }
    let p = std::path::PathBuf::from(url.strip_prefix("file:///").unwrap_or(url));
    p.is_file().then_some(p)
}

/// Write `paths` (files and whole folders) into a tar at `out`, each named
/// relative to `base` with "/" between folders.
fn write_pack(base: &std::path::Path, paths: &[std::path::PathBuf], out: &std::path::Path) -> Result<u64> {
    let f = std::fs::File::create(out)?;
    let mut tar = tar::Builder::new(std::io::BufWriter::new(f));
    tar.follow_symlinks(false);
    for p in paths {
        let rel = p.strip_prefix(base).map_err(|_| anyhow!("{} is not beside the file", p.display()))?;
        if p.is_dir() {
            tar.append_dir_all(rel, p)?;
        } else if p.is_file() {
            tar.append_path_with_name(p, rel)?;
        }
    }
    tar.into_inner()?.into_inner().map_err(|e| anyhow!("{e}"))?.sync_all()?;
    Ok(std::fs::metadata(out)?.len())
}

/// Unpack a pack sent by [`send`] beside `dest`: names that began with the
/// sender's file name (`old_stem`) take this one's (it may have become
/// "name (1)"). Names that climb out of the folder are refused. Returns
/// the files written.
pub fn unpack(pack: &std::path::Path, dest: &std::path::Path, old_stem: &str) -> Result<usize> {
    let base = dest.parent().ok_or_else(|| anyhow!("no folder"))?;
    let new_stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let rename = |c: &str| -> String {
        if !old_stem.is_empty() && old_stem != new_stem {
            if let Some(rest) = c.strip_prefix(old_stem) {
                if rest.is_empty() || rest.starts_with('.') {
                    return format!("{new_stem}{rest}");
                }
            }
        }
        c.to_string()
    };
    let mut ar = tar::Archive::new(std::fs::File::open(pack)?);
    let mut n = 0;
    for e in ar.entries()? {
        let mut e = e?;
        let path = e.path()?.into_owned();
        let mut to = base.to_path_buf();
        for c in path.components() {
            match c {
                std::path::Component::Normal(s) => to.push(rename(&s.to_string_lossy())),
                std::path::Component::CurDir => {}
                _ => return Err(anyhow!("refused a name that leaves the folder: {}", path.display())),
            }
        }
        match e.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&to)?,
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p)?;
                }
                e.unpack(&to)?;
                n += 1;
            }
            _ => {} // links and the rest: never written
        }
    }
    Ok(n)
}

/// Send `item` (stopped already) on a thread of its own; on success the row
/// leaves this list and its unfinished data here is deleted.
pub fn send_in_background(item: DownloadItem, to: Computer) {
    std::thread::spawn(move || {
        let name = item.filename.clone();
        let finished = matches!(item.status, crate::model::Status::Completed) && item.dest_path().is_file();
        match send(&item, &to) {
            // A finished file is copied: it stays here too.
            Ok(_) if finished => news(format!("Sent {name} to {} (the file itself).", to.name)),
            Ok(partial) => {
                news(format!("Sent {name} to {}{}.", to.name, if partial { " with what was downloaded so far" } else { "" }));
                let _ = crate::native_host::app_control(Some(item.id), "remove");
                if partial {
                    crate::engine::remove_partial(&item.dest_path());
                    crate::engine::remove_ytdlp_partials(&item.dest_path());
                    // A torrent's unfinished file or folder went along.
                    if crate::torrent::is_torrent(&item.url) {
                        let d = item.dest_path();
                        let _ = if d.is_dir() { std::fs::remove_dir_all(&d) } else { std::fs::remove_file(&d) };
                    }
                }
            }
            Err(e) => news(format!("Could not send {name} to {}: {e:#}", to.name)),
        }
    });
}

/// The row, then its data; returns whether data went along.
pub fn send(item: &DownloadItem, to: &Computer) -> Result<bool> {
    let done = matches!(item.status, crate::model::Status::Completed);
    // A finished file: the file itself goes.
    if done && item.dest_path().is_file() {
        return send_file(item, to).map(|_| false);
    }
    let partial = if done { None } else { partial_files(&item.dest_path()) };
    // No `.dcdata`: a stream's, yt-dlp's or a torrent's pieces, packed.
    let dest = item.dest_path();
    let packed: Option<(std::path::PathBuf, u64)> = if done || partial.is_some() {
        None
    } else {
        let paths = pack_paths(item);
        match (paths.is_empty(), dest.parent()) {
            (false, Some(base)) => {
                let out = std::env::temp_dir().join(format!("dc-send-{}-{}.tar", item.id, std::process::id()));
                Some((out.clone(), write_pack(base, &paths, &out).context("could not pack what was downloaded so far")?))
            }
            _ => None,
        }
    };
    let old_stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let r = send_parts(item, to, partial.as_ref(), packed.as_ref(), &old_stem);
    if let Some((tar, _)) = &packed {
        let _ = std::fs::remove_file(tar);
    }
    r
}

/// Upload one file to `/api/upload/{stage}/{kind}`; checks that all of it
/// arrived.
async fn upload_file(c: &reqwest::Client, to: &Computer, auth: &str, stage: &str, kind: &str, file: &std::path::Path) -> Result<()> {
    let len = std::fs::metadata(file)?.len();
    let f = tokio::fs::File::open(file).await?;
    let stream = futures_util::stream::unfold(f, |mut f| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 256 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                Some((Ok::<Vec<u8>, std::io::Error>(buf), f))
            }
            Err(e) => Some((Err(e), f)),
        }
    });
    let r = c
        .put(format!("{}/api/upload/{stage}/{kind}", to.address))
        .header("Authorization", auth)
        .header("Content-Length", len)
        .body(reqwest::Body::wrap_stream(stream))
        .send()
        .await
        .with_context(|| format!("could not reach {}", to.name))?;
    let status = r.status();
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    if status.as_u16() == 401 {
        return Err(anyhow!("{} no longer knows this computer: pair it again", to.name));
    }
    if !status.is_success() || v["bytes"].as_u64() != Some(len) {
        return Err(anyhow!("its {kind} did not arrive whole ({})", v["error"].as_str().unwrap_or("size differs")));
    }
    Ok(())
}

/// A finished file, uploaded whole, then its row (`file: true`).
fn send_file(item: &DownloadItem, to: &Computer) -> Result<()> {
    let path = item.dest_path();
    block(async {
        let c = client()?;
        let auth = format!("Bearer {}", to.token);
        let stage: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
        upload_file(&c, to, &auth, &stage, "file", &path).await?;
        let r = c
            .post(format!("{}/api/take", to.address))
            .header("Authorization", &auth)
            .json(&serde_json::json!({
                "url": item.url,
                "filename": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| item.filename.clone()),
                "referer": item.referer,
                "page_url": item.page_url,
                "stage": stage,
                "file": true,
                "from": this_computer(),
            }))
            .send()
            .await
            .with_context(|| format!("could not reach {}", to.name))?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !ok {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("refused")));
        }
        Ok(())
    })
}

fn send_parts(
    item: &DownloadItem,
    to: &Computer,
    partial: Option<&(std::path::PathBuf, std::path::PathBuf)>,
    packed: Option<&(std::path::PathBuf, u64)>,
    old_stem: &str,
) -> Result<bool> {
    let carried = partial.is_some() || packed.is_some();
    // A torrent from a .torrent file on this computer: the file goes along.
    let torrent_file = local_torrent_file(&item.url);
    block(async {
        let c = client()?;
        let auth = format!("Bearer {}", to.token);
        // Its data first (held there until the row comes), then the row.
        let stage: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
        if let Some((data, journal)) = partial {
            upload_file(&c, to, &auth, &stage, "data", data).await?;
            upload_file(&c, to, &auth, &stage, "journal", journal).await?;
        }
        if let Some((tar, _)) = packed {
            upload_file(&c, to, &auth, &stage, "pack", tar).await?;
        }
        if let Some(t) = &torrent_file {
            upload_file(&c, to, &auth, &stage, "torrent", t).await?;
        }
        let r = c
            .post(format!("{}/api/take", to.address))
            .header("Authorization", &auth)
            .json(&serde_json::json!({
                "url": item.url,
                "filename": item.filename,
                "referer": item.referer,
                "page_url": item.page_url,
                "cookie": item.cookie,
                "extra_headers": item.extra_headers,
                "quality_pref": item.quality_pref,
                "description": item.description,
                "total": item.total_bytes,
                "downloaded": if carried { item.downloaded_bytes } else { 0 },
                "stage": if carried || torrent_file.is_some() { stage.as_str() } else { "" },
                "torrent_file": torrent_file.is_some(),
                "pack": packed.is_some(),
                "stem": old_stem,
                "from": this_computer(),
            }))
            .send()
            .await
            .with_context(|| format!("could not reach {}", to.name))?;
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if status.as_u16() == 401 {
            return Err(anyhow!("{} no longer knows this computer: pair it again", to.name));
        }
        if !status.is_success() {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("refused")));
        }
        if carried && v["resumed"].as_bool() != Some(true) {
            return Err(anyhow!("{} took the link but could not use what was downloaded so far", to.name));
        }
        Ok(carried)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_completed() {
        assert_eq!(normalize("192.168.1.20"), "http://192.168.1.20:8765");
        assert_eq!(normalize("pc:9000/"), "http://pc:9000");
        assert_eq!(normalize("https://pc:8765/x"), "https://pc:8765");
    }

    /// A stream's pieces and yt-dlp's part files travel in one tar and land
    /// beside the other computer's file, renamed when its name differs.
    #[test]
    fn packed_pieces_land_beside_the_new_name() {
        let here = std::env::temp_dir().join(format!("dc-pack-src-{}", std::process::id()));
        let there = std::env::temp_dir().join(format!("dc-pack-dst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&here);
        let _ = std::fs::remove_dir_all(&there);
        std::fs::create_dir_all(here.join("Movie.parts")).unwrap();
        std::fs::create_dir_all(here.join(".download_craft_parts")).unwrap();
        std::fs::write(here.join("Movie.parts").join("00001.seg"), b"seg one").unwrap();
        std::fs::write(here.join(".download_craft_parts").join("Movie.f137.mp4.part"), b"video so far").unwrap();
        std::fs::write(here.join("Other.mp4.part"), b"not ours").unwrap();
        let dest = here.join("Movie.mp4");
        let paths = crate::engine::work_paths(&dest);
        assert_eq!(paths.len(), 2, "{paths:?}");
        let tar = here.join("pack.tar");
        write_pack(&here, &paths, &tar).unwrap();
        let n = unpack(&tar, &there.join("Movie (1).mp4"), "Movie").unwrap();
        assert_eq!(n, 2);
        assert_eq!(std::fs::read(there.join("Movie (1).parts").join("00001.seg")).unwrap(), b"seg one");
        assert_eq!(std::fs::read(there.join(".download_craft_parts").join("Movie (1).f137.mp4.part")).unwrap(), b"video so far");
        assert!(!there.join("Other.mp4.part").exists());
        let _ = std::fs::remove_dir_all(&here);
        let _ = std::fs::remove_dir_all(&there);
    }

    #[test]
    fn a_pack_cannot_write_outside_the_folder() {
        let dir = std::env::temp_dir().join(format!("dc-pack-evil-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tar_path = dir.join("evil.tar");
        {
            let mut b = tar::Builder::new(std::fs::File::create(&tar_path).unwrap());
            let mut h = tar::Header::new_gnu();
            let data = b"x";
            h.set_size(1);
            h.set_entry_type(tar::EntryType::Regular);
            // Written by hand: the tar crate refuses ".." in set_path.
            h.as_old_mut().name[..12].copy_from_slice(b"../escape.tx");
            h.set_cksum();
            b.append(&h, &data[..]).unwrap();
            b.finish().unwrap();
        }
        assert!(unpack(&tar_path, &dir.join("in").join("Movie.mp4"), "Movie").is_err());
        assert!(!dir.join("escape.tx").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
