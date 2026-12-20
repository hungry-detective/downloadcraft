//! Back up and move: one `.dcbackup` file (a zip) with the parts the user
//! ticks: settings, passwords and account keys, the download list, history,
//! YouTube subscriptions, their own themes and the statistics. Import lists
//! what a file holds and brings in only the parts ticked.
//!
//! Inside the zip: `manifest.json` (app, version, date, parts), then one
//! entry per part (`settings.json`, `secrets.json`, `queue.json`,
//! `history.jsonl`, `subscriptions.json`, `stats.json`, `themes/<file>`).
//! Settings are merged key by key into `ui.json` (the main app reloads it by
//! itself); downloads join the list under new numbers (the main app merges
//! them in), unfinished ones paused.

use crate::model::DownloadItem;
use serde_json::{Map, Value};
use std::io::{Read, Write};
use std::path::Path;

/// (key, name shown, what it holds, ticked by default on export).
pub const PARTS: [(&str, &str, &str, bool); 7] = [
    ("settings", "Settings", "Every option, the look, queues and folder rules", true),
    ("secrets", "Passwords and account keys", "Proxy password, archive passwords, debrid key", false),
    ("list", "Download list", "Every download, finished or not (unfinished ones come in paused)", true),
    ("history", "History", "Finished downloads, kept after their rows were removed", true),
    ("subs", "YouTube subscriptions", "Channels and the videos already taken", true),
    ("themes", "Your own themes", "Theme files you added", true),
    ("stats", "Statistics", "How much was downloaded", false),
];

/// ui.json keys that hold secrets: exported only with "secrets".
fn is_secret(key: &str) -> bool {
    matches!(key, "proxy_pass" | "archive_passwords" | "logins" | "debrid_key")
        || key.ends_with("_password")
        || key.ends_with("_token")
        || key.ends_with("_api_key")
}

/// ui.json keys that belong to this computer only (window places, paths of
/// its own programs, what was already announced): never exported.
fn is_local(key: &str) -> bool {
    key.starts_with("pos_")
        || key.ends_with("_custom_path")
        || matches!(key, "update_notified" | "start_with_windows" | "portable" | "frame_guard")
}

/// Today's default file name: "Download Craft backup 2026-12-18.dcbackup".
pub fn default_name() -> String {
    format!("Download Craft backup {}.dcbackup", chrono::Local::now().format("%Y-%m-%d"))
}

/// Writes a backup of `parts` (keys of [`PARTS`]) from the data folder `dir`
/// into `out`. Returns the parts actually written (a part with nothing to
/// save is left out).
pub fn export(dir: &Path, out: &Path, parts: &[&str]) -> Result<Vec<String>, String> {
    let file = std::fs::File::create(out).map_err(|e| format!("Could not create the file: {e}"))?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let put = |zip: &mut zip::ZipWriter<std::fs::File>, name: &str, data: &[u8]| -> Result<(), String> {
        zip.start_file(name, opts).map_err(|e| e.to_string())?;
        zip.write_all(data).map_err(|e| e.to_string())
    };
    let mut done = Vec::new();
    let ui: Map<String, Value> = std::fs::read_to_string(dir.join("ui.json"))
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();
    for part in parts {
        match *part {
            "settings" | "secrets" => {
                let want_secret = *part == "secrets";
                let pick: Map<String, Value> = ui
                    .iter()
                    .filter(|(k, _)| !is_local(k) && is_secret(k) == want_secret)
                    .map(|(k, v)| (k.clone(), v.clone()))
                    .collect();
                if pick.is_empty() {
                    continue;
                }
                let name = if want_secret { "secrets.json" } else { "settings.json" };
                put(&mut zip, name, serde_json::to_string_pretty(&pick).unwrap_or_default().as_bytes())?;
            }
            "list" | "history" | "subs" | "stats" => {
                let name = file_of(part);
                let Ok(data) = std::fs::read(dir.join(name)) else { continue };
                put(&mut zip, name, &data)?;
            }
            "themes" => {
                let Ok(rd) = std::fs::read_dir(dir.join("themes")) else { continue };
                let mut any = false;
                for e in rd.flatten() {
                    let n = e.file_name().to_string_lossy().to_string();
                    if !e.path().is_file() || n.ends_with(".bak") {
                        continue;
                    }
                    if let Ok(data) = std::fs::read(e.path()) {
                        put(&mut zip, &format!("themes/{n}"), &data)?;
                        any = true;
                    }
                }
                if !any {
                    continue;
                }
            }
            _ => continue,
        }
        done.push(part.to_string());
    }
    let manifest = serde_json::json!({
        "app": crate::model::APP_NAME,
        "version": crate::model::APP_VERSION,
        "made": chrono::Local::now().to_rfc3339(),
        "parts": done,
    });
    put(&mut zip, "manifest.json", serde_json::to_string_pretty(&manifest).unwrap_or_default().as_bytes())?;
    zip.finish().map_err(|e| format!("Could not finish the file: {e}"))?;
    Ok(done)
}

fn file_of(part: &str) -> &'static str {
    match part {
        "list" => "queue.json",
        "history" => "history.jsonl",
        "subs" => "subscriptions.json",
        "stats" => "stats.json",
        _ => "",
    }
}

/// What a backup file holds: its parts, and the app version that made it.
pub fn inspect(file: &Path) -> Result<(Vec<String>, String), String> {
    let mut zip = open(file)?;
    let m: Value = serde_json::from_str(&entry_text(&mut zip, "manifest.json").ok_or("This is not a Download Craft backup.")?)
        .map_err(|_| "This is not a Download Craft backup.".to_string())?;
    let parts = m["parts"].as_array().map(|a| a.iter().filter_map(|p| p.as_str().map(str::to_string)).collect()).unwrap_or_default();
    Ok((parts, m["version"].as_str().unwrap_or("").to_string()))
}

fn open(file: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(file).map_err(|e| format!("Could not open the file: {e}"))?;
    zip::ZipArchive::new(f).map_err(|_| "This is not a Download Craft backup.".to_string())
}

fn entry_bytes(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<Vec<u8>> {
    let mut e = zip.by_name(name).ok()?;
    let mut v = Vec::new();
    // A backup is small; refuse an entry that claims to be huge.
    if e.size() > 512 * 1024 * 1024 {
        return None;
    }
    e.read_to_end(&mut v).ok()?;
    Some(v)
}

fn entry_text(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    entry_bytes(zip, name).and_then(|b| String::from_utf8(b).ok())
}

/// Brings `parts` of the backup `file` into the data folder `dir`. Returns a
/// line per part saying what came in.
pub fn import(dir: &Path, file: &Path, parts: &[&str]) -> Result<Vec<String>, String> {
    let mut zip = open(file)?;
    let (held, _) = inspect(file)?;
    let mut said = Vec::new();
    for part in parts {
        if !held.iter().any(|h| h == part) {
            continue;
        }
        match *part {
            "settings" | "secrets" => {
                let name = if *part == "secrets" { "secrets.json" } else { "settings.json" };
                let Some(text) = entry_text(&mut zip, name) else { continue };
                let Ok(Value::Object(new)) = serde_json::from_str::<Value>(&text) else { continue };
                let n = merge_ui(dir, &new)?;
                said.push(format!("{}: {n} options", label(part)));
            }
            "list" => {
                let Some(text) = entry_text(&mut zip, "queue.json") else { continue };
                let items: Vec<DownloadItem> =
                    serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|_| "The download list in this backup could not be read.".to_string())?;
                let n = crate::model::import_queue_items(&dir.join("queue.json"), items)?;
                said.push(format!("Download list: {n} downloads added"));
            }
            "history" => {
                let Some(text) = entry_text(&mut zip, "history.jsonl") else { continue };
                let path = dir.join("history.jsonl");
                let have = std::fs::read_to_string(&path).unwrap_or_default();
                let known: std::collections::HashSet<&str> = have.lines().map(str::trim).collect();
                let fresh: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !known.contains(l)).collect();
                if !fresh.is_empty() {
                    let mut out = have.clone();
                    if !out.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    for l in &fresh {
                        out.push_str(l);
                        out.push('\n');
                    }
                    crate::model::atomic_write(&path, out.as_bytes()).map_err(|e| e.to_string())?;
                }
                said.push(format!("History: {} entries added", fresh.len()));
            }
            "subs" => {
                let Some(text) = entry_text(&mut zip, "subscriptions.json") else { continue };
                let new: Vec<Value> = serde_json::from_str(&text).unwrap_or_default();
                let path = dir.join("subscriptions.json");
                let mut have: Vec<Value> = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
                let mut n = 0;
                for s in new {
                    if !have.iter().any(|h| h["url"] == s["url"]) {
                        have.push(s);
                        n += 1;
                    }
                }
                crate::model::atomic_write(&path, serde_json::to_string_pretty(&have).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
                said.push(format!("YouTube subscriptions: {n} added"));
            }
            "stats" => {
                let Some(data) = entry_bytes(&mut zip, "stats.json") else { continue };
                crate::model::atomic_write(&dir.join("stats.json"), &data).map_err(|e| e.to_string())?;
                said.push("Statistics: brought in".to_string());
            }
            "themes" => {
                let names: Vec<String> = zip.file_names().filter(|n| n.starts_with("themes/")).map(str::to_string).collect();
                let tdir = dir.join("themes");
                let _ = std::fs::create_dir_all(&tdir);
                let mut n = 0;
                for name in names {
                    let leaf = &name["themes/".len()..];
                    // Only plain file names: nothing outside the themes folder.
                    if leaf.is_empty() || leaf.contains(['/', '\\']) || leaf.contains("..") || leaf.contains(':') {
                        continue;
                    }
                    if let Some(data) = entry_bytes(&mut zip, &name) {
                        if std::fs::write(tdir.join(leaf), data).is_ok() {
                            n += 1;
                        }
                    }
                }
                said.push(format!("Your own themes: {n} files"));
            }
            _ => {}
        }
    }
    Ok(said)
}

fn label(part: &str) -> &'static str {
    PARTS.iter().find(|p| p.0 == part).map(|p| p.1).unwrap_or("")
}

/// Merges `new` into `<dir>/ui.json`, key by key (this computer's own keys
/// stay). Returns how many keys came in.
fn merge_ui(dir: &Path, new: &Map<String, Value>) -> Result<usize, String> {
    let _guard = crate::model::fs_lock("ui-settings");
    let path = dir.join("ui.json");
    let mut v: Value = std::fs::read_to_string(&path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_else(|| serde_json::json!({}));
    let obj = v.as_object_mut().ok_or("Settings file is damaged.")?;
    let mut n = 0;
    for (k, val) in new {
        if is_local(k) {
            continue;
        }
        obj.insert(k.clone(), val.clone());
        n += 1;
    }
    crate::model::atomic_write(&path, serde_json::to_string_pretty(&v).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(tag: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("dc-backup-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_backup_moves_the_parts_chosen() {
        let a = tmp("a");
        let b = tmp("b");
        std::fs::write(
            a.join("ui.json"),
            r#"{"theme":"dark","max_concurrent":5,"proxy_pass":"hunter2","pos_progress":[1,2],"ytdlp_custom_path":"C:\\x"}"#,
        )
        .unwrap();
        std::fs::write(a.join("history.jsonl"), "{\"url\":\"u1\"}\n{\"url\":\"u2\"}\n").unwrap();
        std::fs::write(a.join("subscriptions.json"), r#"[{"url":"c1","title":"One"}]"#).unwrap();
        std::fs::create_dir_all(a.join("themes")).unwrap();
        std::fs::write(a.join("themes").join("mine.json"), "{}").unwrap();
        let mut done = DownloadItem::new(1, "https://example.com/a.zip".into(), "a.zip".into(), "C:\\D".into(), 8);
        done.status = crate::model::Status::Completed;
        let mut half = DownloadItem::new(2, "https://example.com/b.zip".into(), "b.zip".into(), "C:\\D".into(), 8);
        half.status = crate::model::Status::Downloading;
        std::fs::write(a.join("queue.json"), serde_json::to_string(&vec![done, half]).unwrap()).unwrap();

        let out = a.join("x.dcbackup");
        let all: Vec<&str> = PARTS.iter().map(|p| p.0).collect();
        let wrote = export(&a, &out, &all).unwrap();
        assert!(wrote.contains(&"secrets".to_string()) && !wrote.contains(&"stats".to_string()));
        let (held, ver) = inspect(&out).unwrap();
        assert_eq!(held, wrote);
        assert_eq!(ver, crate::model::APP_VERSION);

        // The other computer: has its own window place and one download.
        std::fs::write(b.join("ui.json"), r#"{"theme":"light","pos_progress":[9,9]}"#).unwrap();
        let mine = DownloadItem::new(7, "https://example.com/a.zip".into(), "a.zip".into(), "C:\\D".into(), 8);
        std::fs::write(b.join("queue.json"), serde_json::to_string(&vec![mine]).unwrap()).unwrap();
        std::fs::write(b.join("history.jsonl"), "{\"url\":\"u1\"}\n").unwrap();

        // Settings, list and history only: no secrets.
        let said = import(&b, &out, &["settings", "list", "history"]).unwrap();
        assert_eq!(said.len(), 3, "{said:?}");
        let ui: Value = serde_json::from_str(&std::fs::read_to_string(b.join("ui.json")).unwrap()).unwrap();
        assert_eq!(ui["theme"], "dark");
        assert_eq!(ui["max_concurrent"], 5);
        assert_eq!(ui["pos_progress"], serde_json::json!([9, 9]), "this computer's own keys stay");
        assert!(ui.get("proxy_pass").is_none(), "secrets only when ticked");
        assert!(ui.get("ytdlp_custom_path").is_none());
        let q: Vec<DownloadItem> = serde_json::from_str(&std::fs::read_to_string(b.join("queue.json")).unwrap()).unwrap();
        assert_eq!(q.len(), 2, "the same download is not added twice");
        let b_zip = q.iter().find(|d| d.filename == "b.zip").unwrap();
        assert!(matches!(b_zip.status, crate::model::Status::Paused), "unfinished comes in paused");
        assert_ne!(b_zip.id, 7);
        assert_eq!(std::fs::read_to_string(b.join("history.jsonl")).unwrap().lines().count(), 2);
        assert!(!b.join("themes").exists());

        import(&b, &out, &["secrets", "themes", "subs"]).unwrap();
        let ui: Value = serde_json::from_str(&std::fs::read_to_string(b.join("ui.json")).unwrap()).unwrap();
        assert_eq!(ui["proxy_pass"], "hunter2");
        assert!(b.join("themes").join("mine.json").is_file());
        assert!(std::fs::read_to_string(b.join("subscriptions.json")).unwrap().contains("c1"));

        assert!(inspect(&a.join("ui.json")).is_err());
        let _ = std::fs::remove_dir_all(&a);
        let _ = std::fs::remove_dir_all(&b);
    }
}
