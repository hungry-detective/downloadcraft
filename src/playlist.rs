//! A whole playlist or season at once: numbered names (or S01E03 where the
//! titles say so), a folder of its own, and what is already there is left
//! out. Used by the "pick links" window and the phone's list sheet.

use crate::engine::sanitize_filename;
use std::path::Path;

/// "S01E03", "1x03", "Episode 3", "Ep. 3", "E03" -> (season, episode).
pub fn episode(title: &str) -> Option<(Option<u32>, u32)> {
    let t = title.to_lowercase();
    let b = t.as_bytes();
    let num = |at: usize| -> Option<(u32, usize)> {
        let end = (at..b.len()).find(|&i| !b[i].is_ascii_digit()).unwrap_or(b.len());
        (end > at && end - at <= 4).then(|| (t[at..end].parse().unwrap_or(0), end))
    };
    let skip = |mut at: usize| {
        while at < b.len() && matches!(b[at], b' ' | b'.' | b'-' | b'_' | b'#' | b':') {
            at += 1;
        }
        at
    };
    let starts = |i: usize| i == 0 || !b[i - 1].is_ascii_alphanumeric();
    let season = (0..b.len()).filter(|&i| starts(i)).find_map(|i| {
        let rest = &t.get(i..)?;
        if rest.starts_with("season") {
            return num(skip(i + 6));
        }
        (b[i] == b's').then(|| num(i + 1)).flatten()
    });
    // "s01e03", "s01 e03", "season 1 episode 3"
    for i in (0..b.len()).filter(|&i| t.is_char_boundary(i)) {
        let after_season = season.is_some_and(|(_, end)| end == i);
        if !starts(i) && !after_season {
            continue;
        }
        let rest = &t[i..];
        let word = ["episode", "ep", "e"].into_iter().find(|w| rest.starts_with(w));
        if let Some((n, end)) = word.and_then(|w| num(if w == "e" { i + 1 } else { skip(i + w.len()) })) {
            if end == b.len() || !b[end].is_ascii_alphabetic() {
                return Some((season.map(|s| s.0), n));
            }
        }
        // "1x03"
        if let Some((s, end)) = num(i).filter(|(s, _)| *s < 100) {
            if b.get(end) == Some(&b'x') {
                if let Some((n, stop)) = num(end + 1) {
                    if stop - end >= 3 && n < 500 && (stop == b.len() || !b[stop].is_ascii_alphanumeric()) {
                        return Some((Some(s), n));
                    }
                }
            }
        }
    }
    None
}

/// The files' names, without their extension: "S01E03 - Title" when most of
/// the titles carry an episode number, else "03 - Title" in the list's order.
pub fn names(list: &str, titles: &[String]) -> Vec<String> {
    let found: Vec<_> = titles.iter().map(|t| episode(t)).collect();
    let known = found.iter().flatten().count();
    let mut seen = std::collections::HashSet::new();
    let apart = found.iter().flatten().all(|e| seen.insert(*e));
    let season = episode(&format!("{list} e1")).and_then(|e| e.0);
    let wide = titles.len().to_string().len().max(2);
    titles
        .iter()
        .zip(&found)
        .enumerate()
        .map(|(i, (t, ep))| {
            let t = t.trim();
            let t = if t.is_empty() { "Video" } else { t };
            let tag = match ep {
                Some((s, e)) if apart && known * 10 >= titles.len() * 6 => format!("S{:02}E{:02}", s.or(season).unwrap_or(1), e),
                _ => format!("{:0wide$}", i + 1),
            };
            let named = t.to_uppercase().starts_with(&tag) && tag.starts_with('S');
            let name = sanitize_filename(&if named { t.to_string() } else { format!("{tag} - {t}") });
            // Room for the folder and the extension.
            name.chars().take(150).collect::<String>().trim().to_string()
        })
        .collect()
}

/// Is this file there already, whatever its extension?
fn on_disk(dir: &Path, stem: &str) -> bool {
    const EXT: [&str; 6] = ["mp4", "mkv", "webm", "mp3", "m4a", "aac"];
    !stem.is_empty() && EXT.iter().any(|e| dir.join(format!("{stem}.{e}")).is_file())
}

/// Which of the videos are here already: in this folder, or downloaded
/// before to a file that is still there, or in the list now.
pub fn have(dir: &Path, entries: &[(String, String)], stems: &[String]) -> Vec<bool> {
    let mut ids = std::collections::HashSet::new();
    let key = |u: &str| crate::engine::youtube_id(u).unwrap_or_else(|| u.trim_end_matches('/').to_string());
    for e in crate::history::load() {
        if Path::new(&e.path).is_file() {
            ids.insert(key(&e.url));
        }
    }
    let queue = crate::model::config_dir().map(|d| d.join("queue.json"));
    for d in queue.and_then(|p| crate::model::read_queue_items(&p).ok()).unwrap_or_default() {
        if !matches!(d.status, crate::model::Status::Completed | crate::model::Status::Failed(_)) || crate::model::is_there(&d.dest_path()) {
            ids.insert(key(&d.url));
        }
    }
    entries
        .iter()
        .zip(stems)
        .map(|((url, title), stem)| ids.contains(&key(url)) || on_disk(dir, stem) || on_disk(dir, &sanitize_filename(title)))
        .collect()
}

/// `--playlist <link>`: lists it and opens the window to pick from (the
/// browser's "Playlist" button; the program ends once that window is up).
pub fn run(url: &str) {
    if !crate::model::is_download_url(url) {
        return;
    }
    let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() else { return };
    let prefs = crate::confirm::load_prefs();
    let opts = crate::engine::EngineOpts { proxy_url: prefs.proxy_url, user_agent: prefs.user_agent, ..Default::default() };
    let got = rt.block_on(crate::engine::playlist_entries(url, &opts)).map_err(|e| format!("{e:#}"));
    let done = got.and_then(|(title, items)| open_window(url, &title, items));
    if let Err(e) = done {
        if crate::platform::notify_ready() {
            let _ = notify_rust::Notification::new().summary(crate::i18n::t("The playlist could not be read")).body(&e).show();
        }
        eprintln!("--playlist: {e}");
    }
}

/// The "pick links" window for a playlist.
pub fn open_window(url: &str, title: &str, items: Vec<(String, String)>) -> Result<(), String> {
    let links: Vec<_> = items.into_iter().map(|(url, text)| crate::native_host::PageLink { url, text }).collect();
    let mut batch = crate::native_host::links_batch(url, title, "", &links);
    batch.package = title.to_string();
    batch.list = true;
    crate::native_host::open_links_batch(&batch)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn episodes_are_read_from_titles() {
        assert_eq!(episode("Show.S01E03.1080p"), Some((Some(1), 3)));
        assert_eq!(episode("Show season 2 episode 11: Home"), Some((Some(2), 11)));
        assert_eq!(episode("Show 1x07 The End"), Some((Some(1), 7)));
        assert_eq!(episode("Ep. 5 - Start"), Some((None, 5)));
        assert_eq!(episode("Episode 12"), Some((None, 12)));
        for no in ["The best 10 songs", "1920x1080 test", "Learning 3 things", "Apple e2e testing", "বাংলা গান", ""] {
            assert_eq!(episode(no), None, "{no}");
        }
    }

    #[test]
    fn names_are_numbered_or_by_episode() {
        let v = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(names("Songs", &v(&["One", "Two: b", ""])), ["01 - One", "02 - Two - b", "03 - Video"]);
        assert_eq!(names("Show Season 2", &v(&["Episode 1", "Episode 2 | Home"])), ["S02E01 - Episode 1", "S02E02 - Episode 2 _ Home"]);
        assert_eq!(names("Show", &v(&["S01E01 Pilot", "S01E02 Next"])), ["S01E01 Pilot", "S01E02 Next"]);
        // The same number twice: the order counts, not the titles.
        assert_eq!(names("x", &v(&["Ep 1", "Ep 1"])), ["01 - Ep 1", "02 - Ep 1"]);
        assert!(names("x", &vec!["a".to_string(); 120])[4].starts_with("005 - "));
    }

    #[test]
    fn a_file_that_is_there_is_left_out() {
        let dir = std::env::temp_dir().join(format!("dce-list-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("01 - One.mkv"), b"x").unwrap();
        let e = [("https://nowhere.example/1".to_string(), "One".to_string()), ("https://nowhere.example/2".into(), "Two".into())];
        assert_eq!(have(&dir, &e, &["01 - One".into(), "02 - Two".into()]), [true, false]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
