//! Debrid accounts: a file host's link (Rapidgator, 1fichier, Nitroflare…)
//! turned into a fast direct link through the user's own account at
//! Real-Debrid, AllDebrid, Premiumize, TorBox or Mega-Debrid, with each
//! service's public API. With "Torrents through debrid" on, magnet links
//! and .torrent files are fetched by the service and come down as plain
//! files (all but Mega-Debrid).
//!
//! Settings → Debrid holds the service and its API key (in the settings
//! file, like the site logins). Only links of the file hosts below go
//! through it; anything else downloads as usual.

use anyhow::{anyhow, Context, Result};
use serde_json::Value;

/// Hosts whose links go through the debrid account.
const HOSTS: &[&str] = &[
    "rapidgator.net", "rg.to", "nitroflare.com", "nitro.download", "1fichier.com", "turbobit.net", "uploaded.net", "ul.to",
    "katfile.com", "ddownload.com", "ddl.to", "filefactory.com", "uptobox.com", "hitfile.net", "keep2share.cc", "k2s.cc",
    "fboom.me", "tezfiles.com", "uploadgig.com", "alfafile.net", "mexa.sh", "wupfile.com", "clicknupload.click",
    "dailyuploads.net", "fikper.com", "hexload.com", "drop.download", "usersdrive.com", "filespace.com", "worldbytez.com",
    "mega.nz", "mediafire.com",
];

/// Services: (key saved in ui.json, name shown).
pub const SERVICES: [(&str, &str); 6] = [
    ("", "None"),
    ("realdebrid", "Real-Debrid"),
    ("alldebrid", "AllDebrid"),
    ("premiumize", "Premiumize"),
    ("torbox", "TorBox"),
    ("megadebrid", "Mega-Debrid"),
];

const TORBOX: &str = "https://api.torbox.app/v1/api";
const MEGADEBRID: &str = "https://www.mega-debrid.eu/api.php";

fn service() -> (String, String) {
    (
        crate::model::ui_pref_str("debrid_service", "").trim().to_string(),
        crate::model::ui_pref_str("debrid_key", "").trim().to_string(),
    )
}

/// Should `url` go through the debrid account?
pub fn applies(url: &str) -> bool {
    let (svc, key) = service();
    if svc.is_empty() || key.is_empty() {
        return false;
    }
    let Ok(u) = url::Url::parse(url.trim()) else { return false };
    let host = u.host_str().unwrap_or("").trim_start_matches("www.").to_ascii_lowercase();
    HOSTS.iter().any(|h| host == *h || host.ends_with(&format!(".{h}")))
}

/// The direct link (and the file's name when the service gives it).
pub async fn unlock(client: &reqwest::Client, url: &str) -> Result<(String, Option<String>)> {
    let (svc, key) = service();
    let url = url.trim();
    let v: Value = match svc.as_str() {
        "realdebrid" => client
            .post("https://api.real-debrid.com/rest/1.0/unrestrict/link")
            .bearer_auth(&key)
            .form(&[("link", url)])
            .send()
            .await?
            .json()
            .await
            .context("Real-Debrid answered something unexpected")?,
        "alldebrid" => client
            .get("https://api.alldebrid.com/v4/link/unlock")
            .bearer_auth(&key)
            .query(&[("agent", "DownloadCraft"), ("apikey", key.as_str()), ("link", url)])
            .send()
            .await?
            .json()
            .await
            .context("AllDebrid answered something unexpected")?,
        "torbox" => return torbox_link(client, &key, url).await,
        "megadebrid" => return megadebrid_link(client, &key, url).await,
        "premiumize" => client
            .post("https://www.premiumize.me/api/transfer/directdl")
            .form(&[("apikey", key.as_str()), ("src", url)])
            .send()
            .await?
            .json()
            .await
            .context("Premiumize answered something unexpected")?,
        _ => return Err(anyhow!("no debrid service is set")),
    };
    parse(&svc, &v)
}

/// TorBox's answer: `{"success": true, "data": …}` or its error.
fn torbox_data(v: Value) -> Result<Value> {
    if v.get("success").and_then(Value::as_bool) == Some(true) {
        return Ok(v.get("data").cloned().unwrap_or(Value::Null));
    }
    let msg = v.get("detail").or_else(|| v.get("error")).and_then(Value::as_str).unwrap_or("refused the request");
    Err(anyhow!("TorBox: {msg}"))
}

/// A file host's link through TorBox: it fetches the file to its own
/// servers first (seconds for a cached one), then gives a direct link.
async fn torbox_link(client: &reqwest::Client, key: &str, url: &str) -> Result<(String, Option<String>)> {
    let form = reqwest::multipart::Form::new().text("link", url.to_string());
    let v: Value = client.post(format!("{TORBOX}/webdl/createwebdownload")).bearer_auth(key).multipart(form).send().await?.json().await.context("TorBox answered something unexpected")?;
    let d = torbox_data(v)?;
    let id = d.get("webdownload_id").and_then(Value::as_u64).ok_or_else(|| anyhow!("TorBox gave no download id"))?;
    let until = std::time::Instant::now() + std::time::Duration::from_secs(600);
    loop {
        let v: Value = client.get(format!("{TORBOX}/webdl/mylist")).bearer_auth(key).query(&[("id", id.to_string()), ("bypass_cache", "true".into())]).send().await?.json().await?;
        let item = torbox_data(v)?;
        if item.get("download_finished").and_then(Value::as_bool) == Some(true) {
            let file = item.get("files").and_then(Value::as_array).and_then(|f| f.first()).cloned().unwrap_or(Value::Null);
            let fid = file.get("id").and_then(Value::as_u64).unwrap_or(0);
            let name = file.get("short_name").or_else(|| file.get("name")).and_then(Value::as_str).map(str::to_string);
            let v: Value = client
                .get(format!("{TORBOX}/webdl/requestdl"))
                .query(&[("token", key.to_string()), ("web_id", id.to_string()), ("file_id", fid.to_string())])
                .send()
                .await?
                .json()
                .await?;
            let link = torbox_data(v)?.as_str().map(str::to_string).ok_or_else(|| anyhow!("TorBox gave no link"))?;
            return Ok((link, name));
        }
        if std::time::Instant::now() > until {
            return Err(anyhow!("TorBox did not finish fetching the file in 10 minutes"));
        }
        tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    }
}

/// Mega-Debrid signs in with the account's login and password (Settings
/// keeps them as "login:password"), then unlocks the link.
async fn megadebrid_link(client: &reqwest::Client, key: &str, url: &str) -> Result<(String, Option<String>)> {
    let (login, pass) = key.split_once(':').ok_or_else(|| anyhow!("Mega-Debrid: enter your account as login:password"))?;
    let v: Value = client
        .get(MEGADEBRID)
        .query(&[("action", "connectUser"), ("login", login), ("password", pass)])
        .send()
        .await?
        .json()
        .await
        .context("Mega-Debrid answered something unexpected")?;
    let token = match (v.get("response_code").and_then(Value::as_str), v.get("token").and_then(Value::as_str)) {
        (Some("ok"), Some(t)) => t.to_string(),
        _ => return Err(anyhow!("Mega-Debrid: {}", v.get("response_text").and_then(Value::as_str).unwrap_or("sign-in refused"))),
    };
    let v: Value = client
        .post(MEGADEBRID)
        .query(&[("action", "getLink"), ("token", token.as_str())])
        .form(&[("link", url)])
        .send()
        .await?
        .json()
        .await
        .context("Mega-Debrid answered something unexpected")?;
    parse_megadebrid(&v)
}

fn parse_megadebrid(v: &Value) -> Result<(String, Option<String>)> {
    if v.get("response_code").and_then(Value::as_str) == Some("ok") {
        // The link comes wrapped in quotes.
        if let Some(l) = v.get("debridLink").and_then(Value::as_str).map(|l| l.trim().trim_matches('"').to_string()).filter(|l| l.starts_with("http")) {
            let name = v.get("filename").and_then(Value::as_str).map(str::to_string);
            return Ok((l, name));
        }
    }
    Err(anyhow!("Mega-Debrid: {}", v.get("response_text").and_then(Value::as_str).unwrap_or("refused the link")))
}

// ---- torrents through the debrid service ----

/// Settings → Debrid → "Torrents through debrid" (and a service that can).
pub fn torrents_on() -> bool {
    let (svc, key) = service();
    !key.is_empty() && matches!(svc.as_str(), "realdebrid" | "alldebrid" | "premiumize" | "torbox") && crate::model::ui_pref_bool("debrid_torrents", false)
}

/// What a torrent became at the service: its name and plain files
/// (direct link, file name, size).
pub struct Fetched {
    pub name: String,
    pub files: Vec<(String, String, u64)>,
}

/// The torrent as the service saw it: (magnet link, or .torrent bytes).
fn torrent_source(url: &str) -> Result<(Option<String>, Option<Vec<u8>>)> {
    let t = url.trim();
    if t.to_ascii_lowercase().starts_with("magnet:") {
        return Ok((Some(t.to_string()), None));
    }
    if t.starts_with("http://") || t.starts_with("https://") {
        return Ok((None, None));
    }
    let path = t.strip_prefix("file:///").unwrap_or(t);
    Ok((None, Some(std::fs::read(path).with_context(|| format!("could not read {path}"))?)))
}

/// Hand the torrent to the service, wait while it fetches it (showing its
/// progress), then return its files' direct links.
pub async fn torrent(client: &reqwest::Client, url: &str, shared: &crate::engine::SharedState, log: &str) -> Result<Fetched> {
    let (svc, key) = service();
    let (magnet, mut bytes) = torrent_source(url)?;
    if magnet.is_none() && bytes.is_none() {
        // A .torrent on the web: read it here, send its bytes.
        bytes = Some(client.get(url).send().await?.error_for_status()?.bytes().await?.to_vec());
    }
    crate::engine::job_log_pub(log, format!("debrid: sending the torrent to {svc}"));
    let cancelled = || shared.cancelled.load(std::sync::atomic::Ordering::SeqCst);
    let phase = |p: f64| shared.set_phase(&format!("Debrid is fetching it \u{b7} {:.0}%", p.clamp(0.0, 100.0)));
    let until = std::time::Instant::now() + std::time::Duration::from_secs(6 * 3600);
    let pause = || tokio::time::sleep(std::time::Duration::from_secs(4));
    match svc.as_str() {
        "realdebrid" => {
            const RD: &str = "https://api.real-debrid.com/rest/1.0";
            let v: Value = match (&magnet, &bytes) {
                (Some(m), _) => client.post(format!("{RD}/torrents/addMagnet")).bearer_auth(&key).form(&[("magnet", m.as_str())]).send().await?.json().await?,
                (_, Some(b)) => client.put(format!("{RD}/torrents/addTorrent")).bearer_auth(&key).body(b.clone()).send().await?.json().await?,
                _ => unreachable!(),
            };
            let id = v.get("id").and_then(Value::as_str).ok_or_else(|| anyhow!("Real-Debrid: {}", v.get("error").and_then(Value::as_str).unwrap_or("refused the torrent")))?.to_string();
            loop {
                if cancelled() {
                    return Err(anyhow!("cancelled"));
                }
                let info: Value = client.get(format!("{RD}/torrents/info/{id}")).bearer_auth(&key).send().await?.json().await?;
                let status = info.get("status").and_then(Value::as_str).unwrap_or("");
                match status {
                    "waiting_files_selection" => {
                        client.post(format!("{RD}/torrents/selectFiles/{id}")).bearer_auth(&key).form(&[("files", "all")]).send().await?;
                    }
                    "downloaded" => {
                        let name = info.get("filename").and_then(Value::as_str).unwrap_or("torrent").to_string();
                        let mut files = Vec::new();
                        for l in info.get("links").and_then(Value::as_array).cloned().unwrap_or_default() {
                            let Some(l) = l.as_str() else { continue };
                            let v: Value = client.post(format!("{RD}/unrestrict/link")).bearer_auth(&key).form(&[("link", l)]).send().await?.json().await?;
                            let (direct, n) = parse("realdebrid", &v)?;
                            let size = v.get("filesize").and_then(Value::as_u64).unwrap_or(0);
                            files.push((direct.clone(), n.unwrap_or_else(|| crate::model::filename_from_url(&direct)), size));
                        }
                        return Ok(Fetched { name, files });
                    }
                    "error" | "magnet_error" | "virus" | "dead" => return Err(anyhow!("Real-Debrid could not fetch the torrent ({status})")),
                    _ => phase(info.get("progress").and_then(Value::as_f64).unwrap_or(0.0)),
                }
                if std::time::Instant::now() > until {
                    return Err(anyhow!("Real-Debrid did not finish the torrent in 6 hours"));
                }
                pause().await;
            }
        }
        "alldebrid" => {
            const AD: &str = "https://api.alldebrid.com/v4";
            let q = [("agent", "DownloadCraft"), ("apikey", key.as_str())];
            let v: Value = match (&magnet, &bytes) {
                (Some(m), _) => client.get(format!("{AD}/magnet/upload")).query(&q).query(&[("magnets[]", m.as_str())]).send().await?.json().await?,
                (_, Some(b)) => {
                    let part = reqwest::multipart::Part::bytes(b.clone()).file_name("file.torrent");
                    client.post(format!("{AD}/magnet/upload/file")).query(&q).multipart(reqwest::multipart::Form::new().part("files[]", part)).send().await?.json().await?
                }
                _ => unreachable!(),
            };
            let d = v.get("data").cloned().unwrap_or(Value::Null);
            let first = d.get("magnets").or_else(|| d.get("files")).and_then(Value::as_array).and_then(|a| a.first()).cloned().unwrap_or(Value::Null);
            let id = first.get("id").and_then(Value::as_u64).ok_or_else(|| {
                anyhow!("AllDebrid: {}", v.get("error").or_else(|| first.get("error")).and_then(|e| e.get("message")).and_then(Value::as_str).unwrap_or("refused the torrent"))
            })?;
            loop {
                if cancelled() {
                    return Err(anyhow!("cancelled"));
                }
                let v: Value = client.get(format!("{AD}/magnet/status")).query(&q).query(&[("id", id.to_string())]).send().await?.json().await?;
                let m = v.get("data").and_then(|d| d.get("magnets")).cloned().unwrap_or(Value::Null);
                let code = m.get("statusCode").and_then(Value::as_i64).unwrap_or(0);
                if code == 4 {
                    let name = m.get("filename").and_then(Value::as_str).unwrap_or("torrent").to_string();
                    let mut files = Vec::new();
                    for l in m.get("links").and_then(Value::as_array).cloned().unwrap_or_default() {
                        let Some(link) = l.get("link").and_then(Value::as_str) else { continue };
                        let v: Value = client.get(format!("{AD}/link/unlock")).query(&q).query(&[("link", link)]).send().await?.json().await?;
                        let (direct, n) = parse("alldebrid", &v)?;
                        let fname = n.or_else(|| l.get("filename").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| crate::model::filename_from_url(&direct));
                        files.push((direct, fname, l.get("size").and_then(Value::as_u64).unwrap_or(0)));
                    }
                    return Ok(Fetched { name, files });
                }
                if code >= 5 {
                    return Err(anyhow!("AllDebrid could not fetch the torrent ({})", m.get("status").and_then(Value::as_str).unwrap_or("error")));
                }
                let (done, size) = (m.get("downloaded").and_then(Value::as_f64).unwrap_or(0.0), m.get("size").and_then(Value::as_f64).unwrap_or(0.0));
                phase(if size > 0.0 { done * 100.0 / size } else { 0.0 });
                if std::time::Instant::now() > until {
                    return Err(anyhow!("AllDebrid did not finish the torrent in 6 hours"));
                }
                pause().await;
            }
        }
        "premiumize" => {
            const PM: &str = "https://www.premiumize.me/api";
            let Some(m) = magnet.clone() else {
                return Err(anyhow!("Premiumize: send a magnet link (a .torrent file is not taken through here)"));
            };
            let mut created = false;
            loop {
                if cancelled() {
                    return Err(anyhow!("cancelled"));
                }
                // Cached (or finished in the account): the files at once.
                let v: Value = client.post(format!("{PM}/transfer/directdl")).form(&[("apikey", key.as_str()), ("src", m.as_str())]).send().await?.json().await?;
                if v.get("status").and_then(Value::as_str) == Some("success") {
                    let files: Vec<(String, String, u64)> = v
                        .get("content")
                        .and_then(Value::as_array)
                        .map(|a| {
                            a.iter()
                                .filter_map(|f| {
                                    let link = f.get("link").and_then(Value::as_str)?.to_string();
                                    let path = f.get("path").and_then(Value::as_str).unwrap_or("").to_string();
                                    Some((link, path, f.get("size").and_then(Value::as_u64).unwrap_or(0)))
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    if !files.is_empty() {
                        let name = files[0].1.split('/').next().unwrap_or("torrent").to_string();
                        return Ok(Fetched { name, files });
                    }
                }
                if !created {
                    created = true;
                    let v: Value = client.post(format!("{PM}/transfer/create")).form(&[("apikey", key.as_str()), ("src", m.as_str())]).send().await?.json().await?;
                    if v.get("status").and_then(Value::as_str) != Some("success") {
                        return Err(anyhow!("Premiumize: {}", v.get("message").and_then(Value::as_str).unwrap_or("refused the torrent")));
                    }
                }
                let v: Value = client.get(format!("{PM}/transfer/list")).query(&[("apikey", key.as_str())]).send().await?.json().await?;
                if let Some(t) = v.get("transfers").and_then(Value::as_array).and_then(|a| a.iter().find(|t| t.get("src").and_then(Value::as_str) == Some(m.as_str()))) {
                    if t.get("status").and_then(Value::as_str) == Some("error") {
                        return Err(anyhow!("Premiumize could not fetch the torrent: {}", t.get("message").and_then(Value::as_str).unwrap_or("error")));
                    }
                    phase(t.get("progress").and_then(Value::as_f64).unwrap_or(0.0) * 100.0);
                }
                if std::time::Instant::now() > until {
                    return Err(anyhow!("Premiumize did not finish the torrent in 6 hours"));
                }
                pause().await;
            }
        }
        "torbox" => {
            let form = match (&magnet, &bytes) {
                (Some(m), _) => reqwest::multipart::Form::new().text("magnet", m.clone()),
                (_, Some(b)) => reqwest::multipart::Form::new().part("file", reqwest::multipart::Part::bytes(b.clone()).file_name("file.torrent")),
                _ => unreachable!(),
            };
            let v: Value = client.post(format!("{TORBOX}/torrents/createtorrent")).bearer_auth(&key).multipart(form).send().await?.json().await?;
            let d = torbox_data(v)?;
            let id = d.get("torrent_id").and_then(Value::as_u64).ok_or_else(|| anyhow!("TorBox gave no torrent id"))?;
            loop {
                if cancelled() {
                    return Err(anyhow!("cancelled"));
                }
                let v: Value = client.get(format!("{TORBOX}/torrents/mylist")).bearer_auth(&key).query(&[("id", id.to_string()), ("bypass_cache", "true".into())]).send().await?.json().await?;
                let t = torbox_data(v)?;
                if t.get("download_finished").and_then(Value::as_bool) == Some(true) || t.get("download_present").and_then(Value::as_bool) == Some(true) {
                    let name = t.get("name").and_then(Value::as_str).unwrap_or("torrent").to_string();
                    let mut files = Vec::new();
                    for f in t.get("files").and_then(Value::as_array).cloned().unwrap_or_default() {
                        let fid = f.get("id").and_then(Value::as_u64).unwrap_or(0);
                        let v: Value = client
                            .get(format!("{TORBOX}/torrents/requestdl"))
                            .query(&[("token", key.clone()), ("torrent_id", id.to_string()), ("file_id", fid.to_string())])
                            .send()
                            .await?
                            .json()
                            .await?;
                        let link = torbox_data(v)?.as_str().map(str::to_string).ok_or_else(|| anyhow!("TorBox gave no link"))?;
                        let fname = f.get("name").or_else(|| f.get("short_name")).and_then(Value::as_str).unwrap_or("file").to_string();
                        files.push((link, fname, f.get("size").and_then(Value::as_u64).unwrap_or(0)));
                    }
                    return Ok(Fetched { name, files });
                }
                let state = t.get("download_state").and_then(Value::as_str).unwrap_or("");
                if state.contains("error") || state == "failed" {
                    return Err(anyhow!("TorBox could not fetch the torrent ({state})"));
                }
                phase(t.get("progress").and_then(Value::as_f64).unwrap_or(0.0) * 100.0);
                if std::time::Instant::now() > until {
                    return Err(anyhow!("TorBox did not finish the torrent in 6 hours"));
                }
                pause().await;
            }
        }
        _ => Err(anyhow!("this debrid service does not take torrents")),
    }
}

fn parse(svc: &str, v: &Value) -> Result<(String, Option<String>)> {
    let s = |x: &Value| x.as_str().map(str::to_string);
    match svc {
        "realdebrid" => {
            if let Some(link) = v.get("download").and_then(s) {
                return Ok((link, v.get("filename").and_then(s)));
            }
            Err(anyhow!("Real-Debrid: {}", v.get("error").and_then(s).unwrap_or_else(|| "refused the link".into())))
        }
        "alldebrid" => {
            if v.get("status").and_then(|x| x.as_str()) == Some("success") {
                let d = v.get("data").cloned().unwrap_or(Value::Null);
                if let Some(link) = d.get("link").and_then(s).filter(|l| !l.is_empty()) {
                    return Ok((link, d.get("filename").and_then(s)));
                }
            }
            let msg = v.get("error").and_then(|e| e.get("message")).and_then(s).unwrap_or_else(|| "refused the link".into());
            Err(anyhow!("AllDebrid: {msg}"))
        }
        "premiumize" => {
            if v.get("status").and_then(|x| x.as_str()) == Some("success") {
                if let Some(first) = v.get("content").and_then(|c| c.as_array()).and_then(|a| a.first()) {
                    if let Some(link) = first.get("link").and_then(s) {
                        let name = first.get("path").and_then(s).map(|p| p.rsplit('/').next().unwrap_or(&p).to_string());
                        return Ok((link, name));
                    }
                }
            }
            Err(anyhow!("Premiumize: {}", v.get("message").and_then(s).unwrap_or_else(|| "refused the link".into())))
        }
        _ => Err(anyhow!("no debrid service is set")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Live, with a wrong key: each service must answer with its own
    /// refusal. `DOWNLOAD_CRAFT_DATA=<empty folder> cargo test --release
    /// live_wrong_keys -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_wrong_keys() {
        let client = reqwest::Client::builder().user_agent("DownloadCraft-test").build().unwrap();
        let magnet = "magnet:?xt=urn:btih:dd8255ecdc7ca55fb0bbf81323d87062db1f6d1c&dn=Big+Buck+Bunny";
        for svc in ["realdebrid", "alldebrid", "premiumize", "torbox", "megadebrid"] {
            crate::model::ui_pref_set_str("debrid_service", svc);
            crate::model::ui_pref_set_str("debrid_key", if svc == "megadebrid" { "nobody:wrong" } else { "wrongkey123" });
            crate::model::ui_pref_set_bool("debrid_torrents", true);
            let link = unlock(&client, "https://rapidgator.net/file/abc/test.zip").await;
            println!("{svc} link: {:?}", link.map_err(|e| format!("{e:#}")));
            if torrents_on() {
                let shared = crate::engine::SharedState::new();
                let t = torrent(&client, magnet, &shared, "test").await;
                println!("{svc} torrent: {:?}", t.map(|f| f.files.len()).map_err(|e| format!("{e:#}")));
            }
        }
    }

    #[test]
    fn reads_each_service() {
        let (l, n) = parse("realdebrid", &json!({"download": "https://x/y.zip", "filename": "y.zip"})).unwrap();
        assert_eq!((l.as_str(), n.as_deref()), ("https://x/y.zip", Some("y.zip")));
        assert!(parse("realdebrid", &json!({"error": "bad_token"})).unwrap_err().to_string().contains("bad_token"));
        let (l, _) = parse("alldebrid", &json!({"status": "success", "data": {"link": "https://a/b", "filename": "b"}})).unwrap();
        assert_eq!(l, "https://a/b");
        let (l, n) = parse("premiumize", &json!({"status": "success", "content": [{"link": "https://p/q", "path": "dir/q.mkv"}]})).unwrap();
        assert_eq!((l.as_str(), n.as_deref()), ("https://p/q", Some("q.mkv")));
        let (l, _) = parse_megadebrid(&json!({"response_code": "ok", "debridLink": "\"https://m/d.zip\""})).unwrap();
        assert_eq!(l, "https://m/d.zip");
        assert!(parse_megadebrid(&json!({"response_code": "ko", "response_text": "Bad token"})).unwrap_err().to_string().contains("Bad token"));
        assert!(torbox_data(json!({"success": false, "detail": "Bad key"})).unwrap_err().to_string().contains("Bad key"));
        assert_eq!(torbox_data(json!({"success": true, "data": "https://t/x"})).unwrap(), json!("https://t/x"));
    }
}
