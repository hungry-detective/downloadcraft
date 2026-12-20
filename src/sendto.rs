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

fn this_computer() -> String {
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
        let r = client()?
            .post(format!("{address}/api/pair"))
            .json(&serde_json::json!({ "code": code.trim(), "name": this_computer() }))
            .send()
            .await
            .with_context(|| format!("could not reach {address} (is its Remote control on?)"))?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !ok {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("pairing refused")));
        }
        v["token"].as_str().map(str::to_string).ok_or_else(|| anyhow!("no token in the answer"))
    })?;
    let host = address.split("://").nth(1).unwrap_or(&address).split(':').next().unwrap_or("").to_string();
    let c = Computer { name: if name.trim().is_empty() { host } else { name.trim().to_string() }, address: address.clone(), token };
    let mut v = computers();
    v.retain(|x| x.address != address);
    v.push(c.clone());
    save(&v);
    Ok(c)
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

/// Send `item` (stopped already) on a thread of its own; on success the row
/// leaves this list and its unfinished data here is deleted.
pub fn send_in_background(item: DownloadItem, to: Computer) {
    std::thread::spawn(move || {
        let name = item.filename.clone();
        match send(&item, &to) {
            Ok(partial) => {
                news(format!("Sent {name} to {}{}.", to.name, if partial { " with what was downloaded so far" } else { "" }));
                let _ = crate::native_host::app_control(Some(item.id), "remove");
                if partial {
                    crate::engine::remove_partial(&item.dest_path());
                }
            }
            Err(e) => news(format!("Could not send {name} to {}: {e:#}", to.name)),
        }
    });
}

/// The row, then its data; returns whether data went along.
pub fn send(item: &DownloadItem, to: &Computer) -> Result<bool> {
    let partial = if matches!(item.status, crate::model::Status::Completed) { None } else { partial_files(&item.dest_path()) };
    block(async {
        let c = client()?;
        let auth = format!("Bearer {}", to.token);
        // Its data first (held there until the row comes), then the row.
        let stage: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
        if let Some((data, journal)) = &partial {
            for (kind, file) in [("data", data), ("journal", journal)] {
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
                    .header("Authorization", &auth)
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
            }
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
                "downloaded": if partial.is_some() { item.downloaded_bytes } else { 0 },
                "stage": if partial.is_some() { stage.as_str() } else { "" },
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
        if partial.is_some() && v["resumed"].as_bool() != Some(true) {
            return Err(anyhow!("{} took the link but could not use what was downloaded so far", to.name));
        }
        Ok(partial.is_some())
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
}
