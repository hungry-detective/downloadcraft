//! One-click update of the portable Windows build.
//!
//! 1. Download the release's portable .zip to a temp folder and check it
//!    against the SHA-256 GitHub publishes for the asset (and its size).
//! 2. Unpack it there; the folder holding `download_craft.exe` is the new
//!    portable folder.
//! 3. Install: every file the new folder has replaces the one in the app's
//!    folder. The old file is first renamed (`old_path`; Windows lets a
//!    running program be renamed, not overwritten), then the new one is
//!    copied in. Any failure puts every old file back: the app keeps working.
//! 4. Restart: the new program starts with `--wait-pid <old pid>` and waits
//!    for this one to close before it claims the single-instance slot.
//!
//! Leftover old files (the running program cannot delete its own) are
//! removed at the next start. Settings, the list and history live in the
//! config folder, which an update never touches.

use anyhow::{anyhow, Context, Result};
use std::path::{Path, PathBuf};

/// A release asset: where it is and what it must hash to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Asset {
    pub url: String,
    pub name: String,
    /// Lower-case hex SHA-256 from the release (`digest: "sha256:…"`), when
    /// GitHub published one.
    pub sha256: Option<String>,
    pub size: u64,
}

const OLD_SUFFIX: &str = ".dcold";

/// The app's folder when it can update itself there: a portable copy in a
/// folder this user can write to. A build run from a source checkout
/// (`…\target\…`) is never overwritten by a release.
///
/// Found once per run (see [`warm_portable_dir`]): the check writes a test
/// file beside the program, and the main window asked every 2 seconds, on
/// its UI thread, even in the tray. A new file beside an .exe is scanned by
/// antivirus, and on a sleeping USB or external drive the write waits for
/// the drive: the window stopped answering for 17-29 s (#57-#59).
pub fn portable_dir() -> Option<PathBuf> {
    static DIR: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    DIR.get_or_init(find_portable_dir).clone()
}

/// Find [`portable_dir`] on a worker thread at start, so the UI thread never
/// waits for the test write.
pub fn warm_portable_dir() {
    let _ = std::thread::Builder::new().name("portable dir".into()).spawn(|| {
        let _ = portable_dir();
    });
}

fn find_portable_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let dir = exe.parent()?.to_path_buf();
    if dir.components().any(|c| c.as_os_str().eq_ignore_ascii_case("target")) {
        return None;
    }
    writable(&dir).then_some(dir)
}

fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".dc-write-test-{}", std::process::id()));
    let ok = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    ok
}

/// Where downloads and unpacking happen.
fn work_dir() -> PathBuf {
    // A phone's temp folder (/data/local/tmp) is not the app's to write.
    if cfg!(target_os = "android") {
        if let Some(d) = crate::model::config_dir() {
            return d.join("update");
        }
    }
    std::env::temp_dir().join("download-craft-update")
}

/// Download `asset` and check it. `progress` gets 0.0..=1.0.
pub async fn download(client: &reqwest::Client, asset: &Asset, mut progress: impl FnMut(u64, u64)) -> Result<PathBuf> {
    use futures_util::StreamExt;
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let dir = work_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let name = if asset.name.is_empty() { "update.zip".to_string() } else { crate::engine::sanitize_filename(&asset.name) };
    let path = dir.join(name);
    // Several connections at once: GitHub's download servers cap each one,
    // and one connection made an update take minutes on a fast line.
    match download_parallel(client, asset, &path, &mut progress).await {
        Ok(got) => return verify(&path, got, asset),
        Err(e) => {
            eprintln!("update: parallel download failed ({e}); one connection");
            let _ = std::fs::remove_file(&path);
        }
    }
    let resp = client.get(&asset.url).send().await.context("downloading the update")?;
    if !resp.status().is_success() {
        return Err(anyhow!("the update download failed (HTTP {})", resp.status()));
    }
    let total = resp.content_length().unwrap_or(asset.size);
    let mut file = std::fs::File::create(&path)?;
    let mut hasher = Sha256::new();
    let mut got = 0u64;
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let chunk = chunk.context("downloading the update")?;
        file.write_all(&chunk)?;
        hasher.update(&chunk);
        got += chunk.len() as u64;
        progress(got, total.max(got));
    }
    file.flush()?;
    drop(file);
    if asset.size > 0 && got != asset.size {
        return Err(anyhow!("the update is {got} bytes, the release says {}", asset.size));
    }
    if let Some(want) = &asset.sha256 {
        let have = format!("{:x}", hasher.finalize());
        if !have.eq_ignore_ascii_case(want) {
            return Err(anyhow!("the update's checksum does not match the release (got {have}, expected {want})"));
        }
    }
    Ok(path)
}

/// Connections used for the update download.
const UPDATE_CONNECTIONS: u64 = 16;

/// The update in `UPDATE_CONNECTIONS` byte ranges written at their place in
/// the file. Fails (for the one-connection way) when the server does not
/// serve ranges or the size is unknown.
async fn download_parallel(client: &reqwest::Client, asset: &Asset, path: &Path, progress: &mut impl FnMut(u64, u64)) -> Result<u64> {
    use futures_util::StreamExt;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;
    // The first byte: proves ranges work, names the size and the final
    // address (GitHub redirects to its download server).
    let probe = client.get(&asset.url).header("Range", "bytes=0-0").send().await?;
    if probe.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        return Err(anyhow!("no ranges (HTTP {})", probe.status()));
    }
    let total = probe
        .headers()
        .get("content-range")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.rsplit('/').next())
        .and_then(|v| v.trim().parse::<u64>().ok())
        .ok_or_else(|| anyhow!("no size"))?;
    if asset.size > 0 && total != asset.size {
        return Err(anyhow!("size {total} is not the release's {}", asset.size));
    }
    let url = probe.url().to_string();
    drop(probe);
    let file = Arc::new(std::fs::File::create(path)?);
    file.set_len(total)?;
    let got = Arc::new(AtomicU64::new(0));
    let part = total.div_ceil(UPDATE_CONNECTIONS).max(1);
    let mut tasks = tokio::task::JoinSet::new();
    let mut start = 0u64;
    while start < total {
        let end = (start + part).min(total) - 1;
        let (client, url, file, got) = (client.clone(), url.clone(), file.clone(), got.clone());
        tasks.spawn(async move {
            let mut at = start;
            let mut tries = 0;
            // A dropped connection carries on from where it stopped.
            while at <= end {
                let r = async {
                    let resp = client.get(&url).header("Range", format!("bytes={at}-{end}")).send().await?;
                    if resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
                        return Err(anyhow!("HTTP {}", resp.status()));
                    }
                    let mut body = resp.bytes_stream();
                    while let Some(chunk) = body.next().await {
                        let chunk = chunk?;
                        let n = (chunk.len() as u64).min(end + 1 - at) as usize;
                        write_at(&file, &chunk[..n], at)?;
                        at += n as u64;
                        got.fetch_add(n as u64, Ordering::Relaxed);
                        if at > end {
                            break;
                        }
                    }
                    Ok::<(), anyhow::Error>(())
                }
                .await;
                if let Err(e) = r {
                    tries += 1;
                    if tries > 5 {
                        return Err(e);
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(500 * tries)).await;
                } else if at <= end {
                    tries += 1;
                    if tries > 5 {
                        return Err(anyhow!("the connection kept ending early"));
                    }
                }
            }
            Ok(())
        });
        start = end + 1;
    }
    // Progress while the parts arrive.
    loop {
        tokio::select! {
            r = tasks.join_next() => match r {
                None => break,
                Some(Ok(Ok(()))) => {}
                Some(Ok(Err(e))) => return Err(e),
                Some(Err(e)) => return Err(anyhow!("{e}")),
            },
            _ = tokio::time::sleep(std::time::Duration::from_millis(100)) => {}
        }
        progress(got.load(Ordering::Relaxed).min(total), total);
    }
    progress(total, total);
    Ok(got.load(Ordering::Relaxed))
}

fn write_at(f: &std::fs::File, mut buf: &[u8], mut off: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(f, buf, off)?;
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(f, buf, off)?;
        if n == 0 {
            return Err(std::io::Error::new(std::io::ErrorKind::WriteZero, "wrote 0 bytes"));
        }
        buf = &buf[n..];
        off += n as u64;
    }
    Ok(())
}

/// Size and checksum of a downloaded update, against the release's.
fn verify(path: &Path, got: u64, asset: &Asset) -> Result<PathBuf> {
    use sha2::{Digest, Sha256};
    if asset.size > 0 && got != asset.size {
        return Err(anyhow!("the update is {got} bytes, the release says {}", asset.size));
    }
    if let Some(want) = &asset.sha256 {
        let mut hasher = Sha256::new();
        let mut f = std::fs::File::open(path)?;
        std::io::copy(&mut f, &mut hasher)?;
        let have = format!("{:x}", hasher.finalize());
        if !have.eq_ignore_ascii_case(want) {
            return Err(anyhow!("the update's checksum does not match the release (got {have}, expected {want})"));
        }
    }
    Ok(path.to_path_buf())
}

/// Unpack the zip next to it and return the folder that holds the program.
pub fn unpack(zip_path: &Path) -> Result<PathBuf> {
    let out = zip_path.with_extension("unpacked");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out)?;
    let file = std::fs::File::open(zip_path)?;
    let mut zip = zip::ZipArchive::new(file).context("the update is not a readable zip")?;
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i)?;
        // `enclosed_name` refuses absolute paths and `..`: nothing may land
        // outside the unpack folder.
        let Some(rel) = entry.enclosed_name() else { return Err(anyhow!("the update holds an unsafe path: {}", entry.name())) };
        let dest = out.join(rel);
        if entry.is_dir() {
            std::fs::create_dir_all(&dest)?;
            continue;
        }
        if let Some(p) = dest.parent() {
            std::fs::create_dir_all(p)?;
        }
        let mut f = std::fs::File::create(&dest)?;
        // Reading to the end checks each file's CRC.
        std::io::copy(&mut entry, &mut f).with_context(|| format!("unpacking {}", entry.name()))?;
    }
    find_program_dir(&out).ok_or_else(|| anyhow!("the update has no {}", exe_name()))
}

fn exe_name() -> &'static str {
    if cfg!(windows) { "download_craft.exe" } else { "download_craft" }
}

/// The folder (the unpack root or one level down) holding the program.
fn find_program_dir(root: &Path) -> Option<PathBuf> {
    if root.join(exe_name()).is_file() {
        return Some(root.to_path_buf());
    }
    std::fs::read_dir(root).ok()?.flatten().map(|e| e.path()).find(|p| p.join(exe_name()).is_file())
}

/// Every file under `dir`, as paths relative to it.
fn files_under(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for e in std::fs::read_dir(&d)? {
            let p = e?.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(dir) {
                out.push(rel.to_path_buf());
            }
        }
    }
    out.sort();
    Ok(out)
}

/// Where a file goes that is moved aside: `a.txt.dcold`; a program stays
/// one (`download_craft.old.exe`), as it may still be running: antivirus
/// programs took a running `….exe.dcold` for malware (issue #81).
fn old_path(p: &Path) -> PathBuf {
    numbered_old_path(p, 0)
}

fn numbered_old_path(p: &Path, n: u32) -> PathBuf {
    let number = if n == 0 { String::new() } else { n.to_string() };
    if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) {
        return p.with_extension(format!("old{number}.exe"));
    }
    let mut s = p.as_os_str().to_os_string();
    s.push(if n == 0 { OLD_SUFFIX.to_string() } else { format!(".{n}{OLD_SUFFIX}") });
    PathBuf::from(s)
}

/// A file an update moved aside, by its name (`….dcold`, or our program's
/// `download_craft.old.exe`, `download_craft.old7.exe`).
fn is_leftover(name: &str) -> bool {
    name.ends_with(OLD_SUFFIX)
        || name
            .strip_prefix("download_craft.old")
            .and_then(|r| r.strip_suffix(".exe"))
            .is_some_and(|n| n.len() <= 2 && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Where `dest` is moved aside to. A backup from an earlier update that is
/// still in use (the browser helper keeps running the old program until the
/// browser closes, sometimes for days) cannot be removed: this backup then
/// takes a numbered name of its own, so the update still goes ahead. Every
/// name is one `is_leftover` knows: `cleanup` removes it once nothing uses it.
fn free_old_path(dest: &Path) -> Result<PathBuf> {
    let first = old_path(dest);
    if !first.exists() || std::fs::remove_file(&first).is_ok() {
        return Ok(first);
    }
    for n in 1..100 {
        let p = numbered_old_path(dest, n);
        if !p.exists() || std::fs::remove_file(&p).is_ok() {
            return Ok(p);
        }
    }
    Err(anyhow!("no free name to move {} aside", dest.display()))
}

/// Copy the new folder over `target`, all or nothing.
pub fn install(new_dir: &Path, target: &Path) -> Result<usize> {
    let files = files_under(new_dir)?;
    if !files.iter().any(|f| f.as_os_str().eq_ignore_ascii_case(exe_name())) {
        return Err(anyhow!("the update has no {}", exe_name()));
    }
    // (moved aside: original → backup) and (newly created files)
    let mut moved: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut created: Vec<PathBuf> = Vec::new();
    let result: Result<()> = (|| {
        for rel in &files {
            let dest = target.join(rel);
            if let Some(p) = dest.parent() {
                std::fs::create_dir_all(p)?;
            }
            if dest.exists() {
                let bak = free_old_path(&dest)?;
                std::fs::rename(&dest, &bak).with_context(|| format!("moving {} aside", dest.display()))?;
                moved.push((dest.clone(), bak));
            }
            std::fs::copy(new_dir.join(rel), &dest).with_context(|| format!("writing {}", dest.display()))?;
            created.push(dest);
        }
        Ok(())
    })();
    if let Err(e) = result {
        // Undo: the new files go, the old ones come back.
        for c in created.iter().rev() {
            let _ = std::fs::remove_file(c);
        }
        for (orig, bak) in moved.iter().rev() {
            let _ = std::fs::rename(bak, orig);
        }
        return Err(e);
    }
    // Backups that are not in use go now; the running program's waits for
    // the next start (see `cleanup`).
    for (_, bak) in &moved {
        let _ = std::fs::remove_file(bak);
    }
    remove_dropped(target, &files);
    Ok(files.len())
}

/// The list of files the last update installed, kept in the app's folder.
const MANIFEST: &str = ".dc-files";

fn rel_key(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Files the previous version installed that this one no longer has (an old
/// `DownloadCraft-Firefox-0.9.10.xpi`, a script dropped from the extension)
/// go, and the new list is written. Without a list (a copy older than the
/// list) only what is certainly the app's own goes: release packages named
/// `DownloadCraft-…` and files inside its two extension folders. Anything
/// else in the folder is the user's and is never touched.
fn remove_dropped(target: &Path, files: &[PathBuf]) {
    let new: std::collections::HashSet<String> = files.iter().map(|f| rel_key(f)).collect();
    let old: Vec<String> = match std::fs::read_to_string(target.join(MANIFEST)) {
        Ok(text) => text.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect(),
        Err(_) => files_under(target)
            .unwrap_or_default()
            .iter()
            .map(|f| rel_key(f))
            .filter(|k| {
                let top = k.split('/').next().unwrap_or("");
                let package = !k.contains('/')
                    && top.starts_with("DownloadCraft-")
                    && (k.ends_with(".xpi") || k.ends_with(".zip"));
                package || top == "browser-extension" || top == "browser-extension-firefox"
            })
            .collect(),
    };
    for k in old {
        // Never a path that leaves the folder, the program, or the list.
        if new.contains(&k) || k.contains("..") || k.starts_with('/') || k == exe_name() || k == MANIFEST {
            continue;
        }
        let p = target.join(&k);
        if p.is_file() {
            let _ = std::fs::remove_file(&p);
            // An emptied folder of the app's goes too.
            if let Some(dir) = p.parent().filter(|d| *d != target) {
                let _ = std::fs::remove_dir(dir);
            }
        }
    }
    let mut list: Vec<&String> = new.iter().collect();
    list.sort();
    let _ = std::fs::write(target.join(MANIFEST), list.into_iter().map(|k| format!("{k}\n")).collect::<String>());
}

/// Remove what updates left behind in the app's folder (best effort, at start).
pub fn cleanup() {
    let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) else { return };
    cleanup_in(&dir);
    let _ = std::fs::remove_dir_all(work_dir());
}

/// Remove the backups in `dir` that nothing uses any more.
fn cleanup_in(dir: &Path) {
    let Ok(files) = files_under(dir) else { return };
    for rel in files {
        if is_leftover(&rel.file_name().unwrap_or_default().to_string_lossy()) {
            let _ = std::fs::remove_file(dir.join(rel));
        }
    }
}

/// Start the (new) program; it waits for this process to end first.
pub fn relaunch() -> Result<()> {
    let exe = std::env::current_exe()?;
    std::process::Command::new(&exe)
        .arg("--wait-pid")
        .arg(std::process::id().to_string())
        .spawn()
        .context("starting the new version")?;
    Ok(())
}

/// `--wait-pid <pid>`: wait (up to 20 s) for the old program to close
/// before this one starts, so it does not just wake the old window.
pub fn wait_for_previous(args: &[String]) {
    let Some(pid) = args
        .iter()
        .position(|a| a == "--wait-pid")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return;
    };
    wait_for_exit(pid);
}

/// Until process `pid` has ended, 20 seconds at most.
pub fn wait_for_exit(pid: u32) {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::Foundation::CloseHandle;
        use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 20_000);
            CloseHandle(h);
        }
    }
    #[cfg(not(windows))]
    {
        let _ = pid;
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
}

/// Which Linux package this copy came from: an AppImage runs with
/// `APPIMAGE` set; otherwise the system's package tool decides.
fn linux_kind() -> &'static str {
    if std::env::var_os("APPIMAGE").is_some() {
        "appimage"
    } else if std::path::Path::new("/usr/bin/pacman").exists() {
        // Arch, Manjaro, EndeavourOS: the .pkg.tar.zst.
        "pacman"
    } else if std::path::Path::new("/usr/bin/dpkg").exists() {
        "deb"
    } else if std::path::Path::new("/usr/bin/rpm").exists() {
        "rpm"
    } else {
        "appimage"
    }
}

/// The releases older than this app, newest first: (tag, date). At most ten,
/// and only those with a file for this system.
pub async fn older_versions() -> Result<Vec<(String, String)>> {
    let list = release_json("?per_page=40").await?;
    Ok(older_than(&list, crate::model::APP_VERSION))
}

fn older_than(list: &serde_json::Value, current: &str) -> Vec<(String, String)> {
    let word = |r: &serde_json::Value, k: &str| r.get(k).and_then(|x| x.as_str()).unwrap_or("").to_string();
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|r| r.get("draft").and_then(|d| d.as_bool()) != Some(true) && pick_asset(r).is_some())
        .map(|r| (word(r, "tag_name"), word(r, "published_at").chars().take(10).collect()))
        .filter(|(tag, _)| is_version_tag(tag) && crate::model::is_newer_version(tag.trim_start_matches('v'), current))
        .take(10)
        .collect()
}

/// "v0.12.3": what our releases are called, and nothing else goes in a link.
pub fn is_version_tag(tag: &str) -> bool {
    let n: Vec<&str> = tag.strip_prefix('v').unwrap_or("").split('.').collect();
    n.len() == 3 && n.iter().all(|p| !p.is_empty() && p.len() < 5 && p.chars().all(|c| c.is_ascii_digit()))
}

/// This system's file of the release `tag`.
pub async fn version_asset(tag: &str) -> Result<Asset> {
    if !is_version_tag(tag) {
        anyhow::bail!("not a version: {tag}");
    }
    pick_asset(&release_json(&format!("/tags/{tag}")).await?).ok_or_else(|| anyhow::anyhow!("{tag} has no file for this system"))
}

async fn release_json(rest: &str) -> Result<serde_json::Value> {
    let api = std::env::var("DOWNLOAD_CRAFT_RELEASES_API").unwrap_or_else(|_| "https://api.github.com/repos/hungry-detective/downloadcraft/releases".into());
    let client = reqwest::Client::builder()
        .user_agent(format!("download_craft/{}", crate::model::APP_VERSION))
        .timeout(std::time::Duration::from_secs(20))
        .build()?;
    let r = client.get(format!("{api}{rest}")).header("Accept", "application/vnd.github+json").send().await?;
    if r.status().as_u16() == 403 || r.status().as_u16() == 429 {
        anyhow::bail!("GitHub is busy for this connection, try again in an hour");
    }
    Ok(r.error_for_status()?.json().await?)
}

/// This system's asset of a GitHub release JSON (Windows: the portable
/// zip; Mac: the macOS zip; Linux: the AppImage, .deb or .rpm), with its
/// checksum.
pub fn pick_asset(v: &serde_json::Value) -> Option<Asset> {
    let os = std::env::consts::OS;
    pick_asset_for(v, os, if os == "linux" { linux_kind() } else { "" })
}

/// [`pick_asset`] for a given system ("windows", "macos", "linux").
pub fn pick_asset_for(v: &serde_json::Value, os: &str, kind: &str) -> Option<Asset> {
    pick_asset_for_cpu(v, os, kind, std::env::consts::ARCH)
}

/// [`pick_asset_for`] for a given processor (`std::env::consts::ARCH` names).
pub fn pick_asset_for_cpu(v: &serde_json::Value, os: &str, kind: &str, arch: &str) -> Option<Asset> {
    let url = crate::model::pick_os_asset_for(v, os, kind, arch)?;
    let a = v.get("assets")?.as_array()?.iter().find(|a| a.get("browser_download_url").and_then(|u| u.as_str()) == Some(url.as_str()))?;
    let sha256 = a
        .get("digest")
        .and_then(|d| d.as_str())
        .and_then(|d| d.strip_prefix("sha256:"))
        .filter(|h| h.len() == 64 && h.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|h| h.to_ascii_lowercase());
    Some(Asset {
        name: a.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string(),
        size: a.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
        url,
        sha256,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn older_versions_are_listed_for_this_system_only() {
        let rel = |tag: &str, file: &str| {
            serde_json::json!({"tag_name": tag, "published_at": "2026-12-01T10:00:00Z",
                "assets": [{"name": file, "size": 5, "browser_download_url": format!("https://example.com/{file}")}]})
        };
        let ours = |v: &str| match std::env::consts::OS {
            "macos" => format!("DownloadCraft-{v}-macos-Universal.zip"),
            "linux" => format!("DownloadCraft-{v}-linux-x86_64.AppImage"),
            _ if cfg!(target_arch = "x86") => format!("DownloadCraft-{v}-windows-x86.zip"),
            _ => format!("DownloadCraft-{v}-windows-x64-portable.zip"),
        };
        let list = serde_json::json!([
            rel("v0.12.5", &ours("0.12.5")),
            rel("v0.12.4", &ours("0.12.4")),
            rel("v0.12.3", &ours("0.12.3")),
            rel("v0.12.2", "notes.txt"),
            rel("nightly", &ours("0.1.0")),
        ]);
        if cfg!(windows) {
            assert_eq!(older_than(&list, "0.12.4"), vec![("v0.12.3".to_string(), "2026-12-01".to_string())]);
        }
        assert!(is_version_tag("v0.12.3"));
        assert!(!is_version_tag("v0.12.3/../x") && !is_version_tag("0.12.3") && !is_version_tag("v1.2"));
    }
    use std::io::Write;

    /// A real release from GitHub, the new way and the one-connection way
    /// (network; run with `cargo test -- --ignored real_update_download`).
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn real_update_download_is_checked_and_faster() {
        let asset = Asset {
            url: "https://github.com/hungry-detective/downloadcraft/releases/download/v0.11.10/DownloadCraft-0.11.10-windows-x64-portable.zip".into(),
            name: "DownloadCraft-0.11.10-windows-x64-portable.zip".into(),
            sha256: Some("f0eba31c8a705b88abac4d9328c0b6b9d0b1816b3953fc17944f606c789906a9".into()),
            size: 17166130,
        };
        let client = reqwest::Client::builder().user_agent("download_craft-test").build().unwrap();
        let mut last = 0.0f32;
        let mut steps = 0;
        let t = std::time::Instant::now();
        let path = download(&client, &asset, |done, total| {
            let f = done as f32 / total as f32;
            assert!(f >= last, "progress went back");
            last = f;
            steps += 1;
        })
        .await
        .unwrap();
        let parallel = t.elapsed();
        assert_eq!(std::fs::metadata(&path).unwrap().len(), asset.size);
        assert!((last - 1.0).abs() < 1e-6 && steps > 3, "{last} {steps}");
        // The old way: one connection.
        let t = std::time::Instant::now();
        let resp = client.get(&asset.url).send().await.unwrap();
        let body = resp.bytes().await.unwrap();
        let single = t.elapsed();
        assert_eq!(body.len() as u64, asset.size);
        eprintln!("parallel: {parallel:?}, one connection: {single:?}, progress steps {steps}");
        // A wrong checksum is refused.
        let bad = Asset { sha256: Some("00".repeat(32)), ..asset };
        assert!(download(&client, &bad, |_, _| {}).await.is_err());
    }

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("dc-selfupdate-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn make_zip(path: &Path, files: &[(&str, &[u8])]) {
        // A stored zip written by hand (the crate is built read-only).
        let mut out = Vec::new();
        let mut dir = Vec::new();
        for (name, data) in files {
            let crc = crc32(data);
            let at = out.len() as u32;
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&[20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(&(name.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes());
            out.extend_from_slice(name.as_bytes());
            out.extend_from_slice(data);
            dir.extend_from_slice(b"PK\x01\x02");
            dir.extend_from_slice(&[20, 0, 20, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
            dir.extend_from_slice(&crc.to_le_bytes());
            dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
            dir.extend_from_slice(&(data.len() as u32).to_le_bytes());
            dir.extend_from_slice(&(name.len() as u16).to_le_bytes());
            dir.extend_from_slice(&[0; 12]);
            dir.extend_from_slice(&at.to_le_bytes());
            dir.extend_from_slice(name.as_bytes());
        }
        let at = out.len() as u32;
        out.extend_from_slice(&dir);
        out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(files.len() as u16).to_le_bytes());
        out.extend_from_slice(&(dir.len() as u32).to_le_bytes());
        out.extend_from_slice(&at.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        std::fs::File::create(path).unwrap().write_all(&out).unwrap();
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut c = 0xFFFF_FFFFu32;
        for &b in data {
            c ^= b as u32;
            for _ in 0..8 {
                c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
            }
        }
        !c
    }

    #[test]
    fn release_json_gives_the_portable_zip_and_its_checksum() {
        let h = "a".repeat(64);
        let v = serde_json::json!({ "assets": [
            { "name": "DownloadCraft-1.0-x86_64.AppImage", "browser_download_url": "https://x/a", "size": 1 },
            { "name": "DownloadCraft-1.0-windows-x64-portable.zip", "browser_download_url": "https://x/p.zip", "size": 42, "digest": format!("sha256:{h}") },
        ]});
        let a = pick_asset_for_cpu(&v, "windows", "", "x86_64").unwrap();
        assert_eq!((a.url.as_str(), a.size, a.sha256.as_deref()), ("https://x/p.zip", 42, Some(h.as_str())));
    }

    #[test]
    fn unpack_finds_the_program_and_refuses_escaping_paths() {
        let d = tmp("unpack");
        let z = d.join("u.zip");
        let exe = format!("DC-1.0/{}", exe_name());
        make_zip(&z, &[(exe.as_str(), b"new exe"), ("DC-1.0/browser-extension/content.js", b"js")]);
        let root = unpack(&z).unwrap();
        assert!(root.ends_with("DC-1.0"));
        assert_eq!(std::fs::read(root.join("browser-extension/content.js")).unwrap(), b"js");
        let bad = d.join("bad.zip");
        make_zip(&bad, &[("../evil.txt", b"x"), (exe_name(), b"e")]);
        assert!(unpack(&bad).is_err());
        assert!(!d.join("evil.txt").exists());
    }

    #[test]
    fn install_replaces_files_and_keeps_others() {
        let d = tmp("install");
        let (new, app) = (d.join("new"), d.join("app"));
        std::fs::create_dir_all(new.join("browser-extension")).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(new.join(exe_name()), b"v2").unwrap();
        std::fs::write(new.join("browser-extension/content.js"), b"js2").unwrap();
        std::fs::write(app.join(exe_name()), b"v1").unwrap();
        std::fs::write(app.join("my-notes.txt"), b"mine").unwrap();
        assert_eq!(install(&new, &app).unwrap(), 2);
        assert_eq!(std::fs::read(app.join(exe_name())).unwrap(), b"v2");
        assert_eq!(std::fs::read(app.join("browser-extension/content.js")).unwrap(), b"js2");
        assert_eq!(std::fs::read(app.join("my-notes.txt")).unwrap(), b"mine");
        assert!(!old_path(&app.join(exe_name())).exists(), "unused backups are removed");
    }

    #[test]
    fn an_update_removes_what_the_new_version_dropped() {
        let d = tmp("dropped");
        let (new, app) = (d.join("new"), d.join("app"));
        std::fs::create_dir_all(new.join("browser-extension")).unwrap();
        std::fs::create_dir_all(app.join("browser-extension")).unwrap();
        std::fs::write(new.join(exe_name()), b"v2").unwrap();
        std::fs::write(new.join("DownloadCraft-Firefox-0.9.11.xpi"), b"x2").unwrap();
        std::fs::write(new.join("browser-extension/content.js"), b"js2").unwrap();
        std::fs::write(app.join(exe_name()), b"v1").unwrap();
        std::fs::write(app.join("DownloadCraft-Firefox-0.9.10.xpi"), b"x1").unwrap();
        std::fs::write(app.join("browser-extension/old-helper.js"), b"gone").unwrap();
        std::fs::write(app.join("my-notes.txt"), b"mine").unwrap();
        // First update: no list yet, so only the app's own leftovers go.
        install(&new, &app).unwrap();
        assert!(!app.join("DownloadCraft-Firefox-0.9.10.xpi").exists());
        assert!(!app.join("browser-extension/old-helper.js").exists());
        assert!(app.join("DownloadCraft-Firefox-0.9.11.xpi").exists());
        assert_eq!(std::fs::read(app.join("my-notes.txt")).unwrap(), b"mine");
        // Next update: the list says what the previous one installed.
        let newer = d.join("newer");
        std::fs::create_dir_all(newer.join("browser-extension")).unwrap();
        std::fs::write(newer.join(exe_name()), b"v3").unwrap();
        std::fs::write(newer.join("DownloadCraft-Firefox-0.9.12.xpi"), b"x3").unwrap();
        std::fs::write(newer.join("browser-extension/content.js"), b"js3").unwrap();
        install(&newer, &app).unwrap();
        assert!(!app.join("DownloadCraft-Firefox-0.9.11.xpi").exists());
        assert!(app.join("DownloadCraft-Firefox-0.9.12.xpi").exists());
        assert_eq!(std::fs::read(app.join("my-notes.txt")).unwrap(), b"mine");
        assert_eq!(std::fs::read(app.join(exe_name())).unwrap(), b"v3");
    }

    #[test]
    fn a_failed_install_puts_everything_back() {
        let d = tmp("rollback");
        let (new, app) = (d.join("new"), d.join("app"));
        std::fs::create_dir_all(&new).unwrap();
        std::fs::create_dir_all(&app).unwrap();
        std::fs::write(new.join("a.txt"), b"a2").unwrap();
        std::fs::write(new.join(exe_name()), b"v2").unwrap();
        std::fs::create_dir_all(new.join("sub")).unwrap();
        std::fs::write(new.join("sub/x.txt"), b"x2").unwrap();
        std::fs::write(app.join("a.txt"), b"a1").unwrap();
        std::fs::write(app.join(exe_name()), b"v1").unwrap();
        // A file where the update needs a folder: the last step fails after
        // the first two files were already replaced.
        std::fs::write(app.join("sub"), b"in the way").unwrap();
        assert!(install(&new, &app).is_err());
        assert_eq!(std::fs::read(app.join("a.txt")).unwrap(), b"a1");
        assert_eq!(std::fs::read(app.join(exe_name())).unwrap(), b"v1");
        assert!(!old_path(&app.join("a.txt")).exists());
    }

    #[tokio::test]
    async fn download_checks_the_checksum() {
        use sha2::{Digest, Sha256};
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let body = b"pretend zip bytes".to_vec();
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://127.0.0.1:{}/u.zip", l.local_addr().unwrap().port());
        let b2 = body.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut s, _)) = l.accept().await else { break };
                let b = b2.clone();
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = s.read(&mut buf).await;
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()).as_bytes()).await;
                    let _ = s.write_all(&b).await;
                });
            }
        });
        let client = reqwest::Client::new();
        let good = Asset { url: url.clone(), name: "u.zip".into(), sha256: Some(format!("{:x}", Sha256::digest(&body))), size: body.len() as u64 };
        let p = download(&client, &good, |done, total| assert!(done <= total && total > 0)).await.unwrap();
        assert_eq!(std::fs::read(p).unwrap(), body);
        let bad = Asset { sha256: Some("0".repeat(64)), ..good };
        assert!(download(&client, &bad, |_, _| {}).await.unwrap_err().to_string().contains("checksum"));
    }

    #[test]
    fn a_program_moved_aside_stays_a_program() {
        assert_eq!(old_path(Path::new("x/download_craft.exe")), Path::new("x/download_craft.old.exe"));
        assert_eq!(numbered_old_path(Path::new("x/download_craft.exe"), 3), Path::new("x/download_craft.old3.exe"));
        assert_eq!(old_path(Path::new("x/a.txt")), Path::new("x/a.txt.dcold"));
        assert_eq!(numbered_old_path(Path::new("x/a.txt"), 2), Path::new("x/a.txt.2.dcold"));
        for n in ["download_craft.old.exe", "download_craft.old12.exe", "download_craft.exe.dcold", "a.txt.2.dcold"] {
            assert!(is_leftover(n), "{n}");
        }
        for n in ["download_craft.exe", "download_craft.old12345.exe", "my.old.exe", "download_craft.older.exe"] {
            assert!(!is_leftover(n), "{n}");
        }
    }

    /// The program from two updates ago is still running (a browser helper):
    /// its backup cannot be removed, and the next update still installs.
    #[cfg(windows)]
    #[test]
    fn an_old_program_still_running_does_not_stop_an_update() {
        use std::os::windows::fs::OpenOptionsExt;
        let app = tmp("busy-app");
        let new = tmp("busy-new");
        std::fs::write(app.join(exe_name()), b"v2").unwrap();
        std::fs::write(old_path(&app.join(exe_name())), b"v1").unwrap();
        // Held open without delete sharing, as a running program's file is.
        let busy = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1 /* FILE_SHARE_READ */)
            .open(old_path(&app.join(exe_name())))
            .unwrap();
        std::fs::write(new.join(exe_name()), b"v3").unwrap();
        install(&new, &app).unwrap();
        assert_eq!(std::fs::read(app.join(exe_name())).unwrap(), b"v3");
        drop(busy);
        cleanup_in(&app);
        let left: Vec<_> = std::fs::read_dir(&app).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name()).collect();
        assert!(left.iter().all(|n| !is_leftover(&n.to_string_lossy())), "{left:?}");
    }
}

#[cfg(test)]
mod version_tests {
    /// The phone app reads its version from android/rust/Cargo.toml: 0.12.2
    /// shipped with the old number there and offered itself as an update.
    #[test]
    fn the_phone_app_has_the_same_version() {
        let Ok(t) = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/android/rust/Cargo.toml")) else { return };
        let v = t.lines().find_map(|l| l.strip_prefix("version = \"")).and_then(|r| r.split('"').next());
        assert_eq!(v, Some(env!("CARGO_PKG_VERSION")), "raise the version in android/rust/Cargo.toml too");
    }
}
