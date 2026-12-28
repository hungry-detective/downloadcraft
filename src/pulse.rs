//! Looks at the app's data folder from a thread of its own.
//!
//! The main window used to look for the files other processes leave for it
//! (start requests, commands, captures, changed settings) while drawing. A
//! disk that has to wake up, or a virus scanner holding a file, then froze the
//! window (issues #57 and #67: 16 s waiting for `stats.json`). Now this
//! thread waits for the disk, and the window asks what it saw last. It reads a
//! file itself only when that file is there or has changed: the disk is awake
//! then.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, SystemTime};

/// When a file was last written, and its size.
pub type Stamp = (SystemTime, u64);

/// Files other processes write for the main window. Settings come first: a
/// command that belongs to changed settings is then never seen before them.
const WATCHED: &[&str] =
    &["ui.json", "queue.json", "extension_notes.txt", "native_inbox.json", "cmd.json", "wake.json"];

/// Files whose arrival the window should act on at once.
const URGENT: &[&str] = &["wake.json", "cmd.json", "native_inbox.json"];

const EVERY: Duration = Duration::from_millis(100);
/// How often the statistics are read again (the "today" line).
const STATS_EVERY: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Seen {
    files: HashMap<&'static str, Stamp>,
    prefs: Option<Arc<serde_json::Value>>,
    today: u64,
}

static ON: AtomicBool = AtomicBool::new(false);
static SEEN: Mutex<Option<Seen>> = Mutex::new(None);

fn with<R>(f: impl FnOnce(&mut Seen) -> R) -> R {
    let mut g = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    f(g.get_or_insert_with(Seen::default))
}

fn stamp_of(path: &std::path::Path) -> Option<Stamp> {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

fn read_json(path: &std::path::Path) -> Option<Arc<serde_json::Value>> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).map(Arc::new)
}

/// Looks once at every watched file. True when an urgent one arrived.
fn look(dir: &std::path::Path) -> bool {
    let mut urgent = false;
    for name in WATCHED {
        let path = dir.join(name);
        let now = stamp_of(&path);
        let before = with(|s| s.files.get(name).copied());
        if now == before {
            continue;
        }
        // Read before the lock: the window must never wait for the disk here.
        let prefs = (*name == "ui.json").then(|| read_json(&path));
        with(|s| {
            if let Some(p) = prefs.flatten() {
                s.prefs = Some(p);
            }
            match now {
                Some(n) => s.files.insert(name, n),
                None => s.files.remove(name),
            };
        });
        urgent |= now.is_some() && URGENT.contains(name);
    }
    urgent
}

/// The window to wake (made again when the first one could not open).
static WINDOW: Mutex<Option<eframe::egui::Context>> = Mutex::new(None);

/// Starts the thread (the main window's process only) for the window `ctx`.
/// The first look is taken here, before the window is up.
pub fn start(ctx: &eframe::egui::Context) {
    *WINDOW.lock().unwrap_or_else(|e| e.into_inner()) = Some(ctx.clone());
    let Some(dir) = crate::model::config_dir() else { return };
    if ON.swap(true, Ordering::SeqCst) {
        return;
    }
    look(&dir);
    crate::threads::go(move || {
        let mut stats_at: Option<std::time::Instant> = None;
        loop {
            if stats_at.is_none_or(|t| t.elapsed() >= STATS_EVERY) {
                let today = crate::model::stats().day_bytes;
                with(|s| s.today = today);
                stats_at = Some(std::time::Instant::now());
            }
            if look(&dir) {
                let ctx = WINDOW.lock().unwrap_or_else(|e| e.into_inner()).clone();
                if let Some(c) = ctx {
                    c.request_repaint();
                }
            }
            std::thread::sleep(EVERY);
        }
    });
}

/// Whether the file is there, as last seen. Without the thread (tests, other
/// windows) the disk is asked.
pub fn there(name: &'static str) -> bool {
    stamp(name).is_some()
}

/// When the file was last written, as last seen.
pub fn stamp(name: &'static str) -> Option<Stamp> {
    if ON.load(Ordering::Relaxed) {
        with(|s| s.files.get(name).copied())
    } else {
        crate::model::config_dir().and_then(|d| stamp_of(&d.join(name)))
    }
}

/// The window took the file away: not there until it is seen again.
pub fn taken(name: &'static str) {
    if ON.load(Ordering::Relaxed) {
        with(|s| s.files.remove(name));
    }
}

/// Bytes downloaded today, for the status line.
pub fn today() -> u64 {
    if ON.load(Ordering::Relaxed) {
        with(|s| s.today)
    } else {
        crate::model::stats().day_bytes
    }
}

/// A download was just counted.
pub fn note_today(bytes: u64) {
    if ON.load(Ordering::Relaxed) {
        with(|s| s.today = bytes);
    }
}

/// The settings (ui.json) as last seen; None where the thread does not run.
pub fn prefs() -> Option<Arc<serde_json::Value>> {
    if !ON.load(Ordering::Relaxed) {
        return None;
    }
    with(|s| s.prefs.clone())
}

/// This process just wrote the settings: what follows must see them.
pub fn prefs_written(text: &[u8]) {
    if ON.load(Ordering::Relaxed) {
        if let Ok(v) = serde_json::from_slice(text) {
            with(|s| s.prefs = Some(Arc::new(v)));
        }
    }
}

/// Files written many times a second (`progress.json`): the newest contents
/// wait here for a thread that writes them. None removes the file.
struct Writer {
    waiting: Mutex<HashMap<std::path::PathBuf, Option<Vec<u8>>>>,
    news: Condvar,
}

static WRITER: std::sync::OnceLock<Arc<Writer>> = std::sync::OnceLock::new();

/// Write the file soon, off this thread. Only the newest contents count.
pub fn write_soon(path: std::path::PathBuf, data: Option<Vec<u8>>) {
    let w = WRITER.get_or_init(|| {
        let w = Arc::new(Writer { waiting: Mutex::new(HashMap::new()), news: Condvar::new() });
        let mine = w.clone();
        crate::threads::go(move || loop {
            let work = {
                let mut g = mine.waiting.lock().unwrap_or_else(|e| e.into_inner());
                while g.is_empty() {
                    g = mine.news.wait(g).unwrap_or_else(|e| e.into_inner());
                }
                std::mem::take(&mut *g)
            };
            for (path, data) in work {
                let _ = match data {
                    Some(d) => crate::model::atomic_write(&path, &d),
                    None => std::fs::remove_file(&path),
                };
            }
        });
        w
    });
    w.waiting.lock().unwrap_or_else(|e| e.into_inner()).insert(path, data);
    w.news.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_seen_when_it_comes_changes_and_goes() {
        let dir = std::env::temp_dir().join(format!("dc-pulse-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert!(!look(&dir));
        std::fs::write(dir.join("ui.json"), r#"{"theme":"light"}"#).unwrap();
        std::fs::write(dir.join("wake.json"), "{}").unwrap();
        assert!(look(&dir), "a start request asks for a frame");
        assert!(!look(&dir), "once");
        with(|s| {
            assert!(s.files.contains_key("wake.json"));
            assert_eq!(s.prefs.as_ref().unwrap()["theme"], "light");
        });
        // Half a file (being written): the last good settings stay.
        std::fs::write(dir.join("ui.json"), r#"{"theme":"#).unwrap();
        std::fs::remove_file(dir.join("wake.json")).unwrap();
        assert!(!look(&dir));
        with(|s| {
            assert!(!s.files.contains_key("wake.json"));
            assert_eq!(s.prefs.as_ref().unwrap()["theme"], "light");
        });
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_newest_contents_are_written() {
        let f = std::env::temp_dir().join(format!("dc-soon-{}.json", std::process::id()));
        for n in 0..50 {
            write_soon(f.clone(), Some(n.to_string().into_bytes()));
        }
        let wait = |ok: &dyn Fn() -> bool| (0..200).any(|_| ok() || { std::thread::sleep(Duration::from_millis(10)); false });
        assert!(wait(&|| std::fs::read_to_string(&f).is_ok_and(|t| t == "49")));
        write_soon(f.clone(), None);
        assert!(wait(&|| !f.exists()));
    }
}
