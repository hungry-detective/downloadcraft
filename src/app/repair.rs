//! Downloads that repair themselves: "Fix it" on a failed download does what
//! its error asks for (a new link from its page, the browser's sign-in, a
//! newer yt-dlp, another folder, fewer connections) and goes on from where
//! it stopped; a download the network cut is tried again by itself.
//!
//! Part of `src/app/mod.rs`.

use super::*;

/// One way to repair a failed download.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Fix {
    /// Just once more.
    Again,
    /// Once more with 2 connections.
    Slower,
    /// Find the file's new link on the page it came from.
    NewLink,
    /// The browser's own sign-in for that site.
    Cookies,
    /// Ask for a user name and password.
    Login,
    /// Another folder (disk full, not allowed to write).
    Folder,
    /// The newest yt-dlp.
    Helper,
    /// From the start: the bytes on disk are wrong.
    Fresh,
}

/// What can repair a download that failed with `reason`, best first. Empty:
/// nothing can (a protected or removed video).
pub(crate) fn fixes_for(reason: &str, has_page: bool) -> Vec<Fix> {
    use Fix::*;
    // The engine's own tally ("[5 tries: 0 cut …]") is not the reason.
    let r = reason.split(" [").next().unwrap_or(reason).to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|w| r.contains(w));
    let gone = r.contains("the site says") && has(&["unavailable", "deleted", "not found", "does not exist", "no video could"]);
    let mut v = if gone || has(&["drm", "widevine", "copy-protected", "video unavailable", "has been removed", "no longer available"]) {
        Vec::new()
    } else if has(&["not enough space", "no space", "disk full", "os error 112", "access is denied", "permission denied", "os error 5)"]) {
        vec![Folder, Again]
    } else if has(&["checksum", "sha-256", "mismatch", "archive is damaged"]) {
        vec![Fresh, NewLink]
    } else if has(&["download limit for this file"]) {
        // Google Drive's own limit: only time helps, or the user's account.
        vec![Again, Cookies]
    } else if has(&["only small pictures"]) {
        vec![NewLink]
    } else if login_dlg::needs_login(reason) {
        vec![Login, Cookies]
    } else if has(&["not a bot", "sign in", "web page instead", "members-only", "private video", "login"]) {
        vec![Cookies, NewLink, Again]
    } else if passing(reason) {
        vec![Again, Slower, NewLink]
    } else if dead_link_reason(reason).is_some() {
        vec![NewLink, Cookies, Again]
    } else if has(&["yt-dlp"]) {
        vec![Helper, Cookies, Again]
    } else {
        vec![Again, Slower, NewLink]
    };
    if !has_page {
        v.retain(|f| !matches!(f, Cookies));
    }
    v
}

/// A failure that passes by itself: the line, or a server that is busy.
pub(crate) fn passing(reason: &str) -> bool {
    let r = reason.split(" [").next().unwrap_or(reason).to_ascii_lowercase();
    let has = |k: &[&str]| k.iter().any(|w| r.contains(w));
    if has(&["not enough space", "certificate", "checksum", "web page instead", crate::netlock::NOT_CONNECTED, "copy-protected", "drm"]) {
        return false;
    }
    has(&[
        "timed out", "timeout", "did not answer", "stopped answering", "stalled", "connection", "error sending request", "network", "unreachable",
        "dns", "no such host", "failed to lookup", "name or service not known", "no address associated", "peer closed", "reset", "http 429", "too many requests", "http 500", "http 502",
        "http 503", "http 504", "(500", "(502", "(503", "(504", "(429", "service unavailable", "bad gateway", "gateway timeout",
    ])
}

/// Seconds before the n-th automatic try (0-based); `None`: enough tries.
pub(crate) fn wait_before(n: u32) -> Option<i64> {
    [15, 30, 60, 120, 300, 600, 900, 1800].get(n as usize).copied()
}

/// Settings, Downloads: failed downloads are tried again by themselves.
pub(crate) fn auto_on() -> bool {
    crate::model::ui_pref_bool("auto_retry", true)
}

/// The bytes a run brought past everything had before. A server that cannot
/// go on from the middle starts at zero each time: what it sends again is no
/// progress, and the tries must come to an end.
pub(crate) fn gained(id: u64, began: u64, now: u64) -> u64 {
    static MOST: std::sync::Mutex<std::collections::BTreeMap<u64, u64>> = std::sync::Mutex::new(std::collections::BTreeMap::new());
    let Ok(mut most) = MOST.lock() else { return 0 };
    let had = most.entry(id).or_insert(began);
    *had = (*had).max(began);
    let more = now.saturating_sub(*had);
    *had = (*had).max(now);
    more
}

/// Sets the time of the next automatic try. Whether there will be one.
/// `gained`: bytes this run brought; a run that moved starts the count anew.
pub(crate) fn arm(d: &mut DownloadItem, reason: &str, gained: u64) -> bool {
    if d.prefetch || !auto_on() || !passing(reason) {
        d.retry_at = 0;
        return false;
    }
    if gained >= 1 << 20 {
        d.retry_n = 0;
    }
    let Some(mut wait) = wait_before(d.retry_n) else {
        d.retry_at = 0;
        return false;
    };
    // "Too many requests" wants to be left alone for a while.
    if reason.contains("429") {
        wait = wait.max(120);
    }
    d.retry_at = chrono::Local::now().timestamp() + wait;
    true
}

/// "Trying again in 0:42" for a failed download that waits for its next try.
pub(crate) fn again_in(d: &DownloadItem) -> Option<String> {
    let left = seconds_left(d)?;
    Some(format!("{} {}:{:02}", crate::i18n::t("Trying again in"), left / 60, left % 60))
}

/// The same, for a narrow cell: "Again in 0:42".
pub(crate) fn again_short(d: &DownloadItem) -> Option<String> {
    let left = seconds_left(d)?;
    Some(format!("{} {}:{:02}", crate::i18n::t("Again in"), left / 60, left % 60))
}

/// Only the time, for the narrowest cell: "0:42".
pub(crate) fn again_time(d: &DownloadItem) -> Option<String> {
    let left = seconds_left(d)?;
    Some(format!("{}:{:02}", left / 60, left % 60))
}

fn seconds_left(d: &DownloadItem) -> Option<i64> {
    (matches!(d.status, Status::Failed(_)) && d.retry_at > 0).then(|| (d.retry_at - chrono::Local::now().timestamp()).max(0))
}

/// The last part of a link's path, as a file name; empty for names every
/// player uses ("index.m3u8"), which say nothing about the file.
fn link_name(url: &str) -> String {
    let n = crate::model::filename_from_url(url).to_lowercase();
    let stem = n.rsplit_once('.').map_or(n.as_str(), |(s, _)| s);
    let common = ["index", "master", "playlist", "manifest", "video", "file", "download", "stream", "videoplayback", "main", "play", "media"];
    if common.contains(&stem) || crate::model::is_fallback_filename(&n) { String::new() } else { n }
}

/// The new link of a file among the links its page has now: the same
/// address with a new signature, else the only one with the same name.
pub(crate) fn pick_link(old: &str, name: &str, links: &[String]) -> Option<String> {
    let others: Vec<&String> = links.iter().filter(|l| l.as_str() != old && crate::model::is_download_url(l)).collect();
    if let Some(l) = others.iter().find(|l| crate::model::same_file_link(old, l)) {
        return Some((*l).clone());
    }
    for want in [link_name(old), name.trim().to_lowercase()] {
        if want.is_empty() || !want.contains('.') {
            continue;
        }
        let mut same: Vec<&String> = others.iter().copied().filter(|l| link_name(l) == want).collect();
        same.dedup();
        if same.len() == 1 {
            return Some(same[0].clone());
        }
    }
    None
}

/// What a repair running in the background found.
pub(crate) enum FixDone {
    /// A new link (and the browser's cookies for it).
    Link(String, String),
    /// The page has no such link now: the user has to click it.
    NoLink,
    Cookies(String),
    /// yt-dlp is ready; what was done, for the log.
    Helper(String),
    /// The internet is there (and the server): try now.
    Online,
    /// No internet yet: look again soon.
    Offline,
    /// The internet works but this server's name is gone.
    NoSuchServer,
}

async fn find_link(url: String, name: String, page: String, opts: EngineOpts, may_open: bool) -> FixDone {
    use crate::grabber::BrowserAnswer;
    let texts = |v: Vec<crate::grabber::GrabLink>| v.into_iter().map(|l| l.url).collect::<Vec<_>>();
    // The app's own look at the page first: quick, and nothing opens.
    if let Ok(client) = opts.build_client() {
        if let Some(html) = crate::grabber::fetch_html(&client, &opts, &page).await {
            // The file's own kind too ("movie.bin"), known to the app or not.
            let own: Vec<String> = [link_name(&url), name.to_lowercase()].iter().filter_map(|n| n.rsplit_once('.')).map(|(_, e)| e.to_string()).filter(|e| (1..6).contains(&e.len())).collect();
            let exts = crate::grabber::all_exts(&own);
            if let Some(l) = pick_link(&url, &name, &texts(crate::grabber::extract_file_links(&html, &page, &exts))) {
                return FixDone::Link(l, String::new());
            }
        }
    }
    // Then the browser's, signed in as the user is.
    let links = match crate::grabber::browser_links(&page).await {
        BrowserAnswer::Files(v) => texts(v),
        BrowserAnswer::NotOpen if may_open => {
            crate::platform::open_url(&page);
            tokio::time::sleep(std::time::Duration::from_secs(7)).await;
            match crate::grabber::browser_links(&page).await {
                BrowserAnswer::Files(v) => texts(v),
                _ => Vec::new(),
            }
        }
        _ => Vec::new(),
    };
    match pick_link(&url, &name, &links) {
        Some(l) => {
            let cookie = crate::grabber::browser_cookies(&l).await.map(|(c, _)| c).unwrap_or_default();
            FixDone::Link(l, cookie)
        }
        None => FixDone::NoLink,
    }
}

/// Is the line up again? Asks for the server's name only (what the download
/// does first); when that fails, whether any name is answered at all.
async fn look(url: String) -> FixDone {
    let Some(host) = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_string)) else { return FixDone::Online };
    let found = |h: String| async move {
        let ask = tokio::net::lookup_host((h, 443));
        tokio::time::timeout(std::time::Duration::from_secs(8), ask).await.is_ok_and(|r| r.is_ok_and(|mut a| a.next().is_some()))
    };
    if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') || found(host).await {
        FixDone::Online
    } else if found("github.com".into()).await {
        FixDone::NoSuchServer
    } else {
        FixDone::Offline
    }
}

impl CraftApp {
    /// "Fix it" is worth showing on this row.
    pub(crate) fn can_fix(&self, d: &DownloadItem) -> bool {
        matches!(&d.status, Status::Failed(e) if !fixes_for(e, true).is_empty())
    }

    /// A repair of this row is running.
    pub(crate) fn fixing(&self, id: u64) -> bool {
        self.fix_jobs.iter().any(|(i, quiet, _)| *i == id && !quiet)
    }

    /// "Fix it": the best repair for the row's error that was not tried yet.
    pub(crate) fn fix_row(&mut self, id: u64) {
        if self.fixing(id) || self.tasks.contains_key(&id) {
            return;
        }
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        let Status::Failed(reason) = d.status.clone() else {
            self.resume(id);
            return;
        };
        d.retry_at = 0;
        let (url, name, page) = (d.url.clone(), d.filename.clone(), d.page());
        let list = fixes_for(&reason, !page.is_empty());
        let tried = self.fix_tried.entry(id).or_default();
        if list.iter().all(|f| tried.contains(f)) {
            tried.clear();
        }
        let Some(fix) = list.iter().copied().find(|f| !tried.contains(f)) else { return };
        tried.push(fix);
        // A site's own page (YouTube, a post) is read anew by every start.
        let whole_page = page.is_empty() || page == url || crate::engine::is_youtube_page(&url) || crate::social::site_of(&url).is_some();
        let opts = EngineOpts { proxy_url: self.proxy_url.clone(), user_agent: self.user_agent.clone(), ..Default::default() };
        match fix {
            Fix::Again => self.resume(id),
            Fix::Slower => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.connections = d.connections.min(2);
                }
                self.push_log(format!("Fix: {name} once more, with 2 connections."));
                self.resume(id);
            }
            Fix::Fresh => self.redownload(id),
            Fix::Login => self.open_login(id),
            Fix::Folder => self.fix_folder = Some((id, true)),
            Fix::NewLink if whole_page => self.resume(id),
            Fix::NewLink => {
                self.push_log(format!("Fix: looking for a new link for {name} on its page…"));
                self.fix_job(id, false, find_link(url, name, page, opts, !cfg!(target_os = "android")));
            }
            Fix::Cookies => {
                self.push_log(format!("Fix: asking the browser for its sign-in for {name}…"));
                let at = if whole_page { url } else { page };
                self.fix_job(id, false, async move { FixDone::Cookies(site_cookies(&at).await) });
            }
            Fix::Helper => {
                self.push_log(format!("Fix: getting the newest yt-dlp for {name}…"));
                self.fix_job(id, false, async move {
                    let said = tokio::task::spawn_blocking(crate::engine::ytdlp_update_check_blocking).await.unwrap_or_default();
                    FixDone::Helper(said)
                });
            }
        }
    }

    fn fix_job(&mut self, id: u64, quiet: bool, work: impl std::future::Future<Output = FixDone> + Send + 'static) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.rt.spawn(async move {
            let _ = tx.send(work.await);
        });
        self.fix_jobs.push((id, quiet, rx));
    }

    /// A dead link: look for the new one quietly (nothing opens), and only
    /// then show "Refresh download address". Whether that look began.
    pub(crate) fn heal_link(&mut self, id: u64) -> bool {
        let tried = self.fix_tried.entry(id).or_default();
        if tried.contains(&Fix::NewLink) {
            return false;
        }
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return false };
        let page = d.page();
        if page.is_empty() || page == d.url || cfg!(target_os = "android") {
            return false;
        }
        tried.push(Fix::NewLink);
        let opts = EngineOpts { proxy_url: self.proxy_url.clone(), user_agent: self.user_agent.clone(), ..Default::default() };
        let work = find_link(d.url.clone(), d.filename.clone(), page, opts, false);
        self.fix_job(id, false, work);
        true
    }

    /// Every 2 seconds: what the repairs found, and the tries that are due.
    pub(crate) fn repair_tick(&mut self) {
        let mut done = Vec::new();
        self.fix_jobs.retain(|(id, _, rx)| match rx.try_recv() {
            Ok(v) => {
                done.push((*id, v));
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        for (id, v) in done {
            // Removed or started meanwhile: nothing to repair.
            let Some(d) = self.downloads.iter_mut().find(|d| d.id == id && matches!(d.status, Status::Failed(_))) else { continue };
            let name = d.filename.clone();
            match v {
                FixDone::Link(url, cookie) => {
                    let dest = d.dest_path();
                    d.url = url.clone();
                    if !cookie.is_empty() {
                        d.cookie = cookie;
                    }
                    crate::model::rebind_resume(&dest, &url);
                    self.push_log(format!("Fix: found a new link for {name}, going on from where it stopped."));
                    self.resume(id);
                }
                FixDone::NoLink => {
                    let Status::Failed(e) = d.status.clone() else { continue };
                    let why = dead_link_reason(&e);
                    self.push_log(format!("Fix: the page has no new link for {name} by itself."));
                    if self.refresh_dlg.is_none() {
                        self.open_refresh(id, why);
                    }
                }
                FixDone::Cookies(c) => {
                    if !c.is_empty() {
                        d.cookie = c;
                        self.push_log(format!("Fix: trying {name} with the browser's sign-in."));
                    }
                    self.resume(id);
                }
                FixDone::Helper(said) => {
                    if !said.is_empty() {
                        self.push_log(format!("Fix: {said}"));
                    }
                    self.resume(id);
                }
                FixDone::Online => self.try_again(id),
                // Not a try: nothing was asked of the server.
                FixDone::Offline => d.retry_at = chrono::Local::now().timestamp() + 15,
                FixDone::NoSuchServer => {
                    if d.retry_n >= 2 {
                        d.retry_at = 0;
                        self.push_log(format!("{name}: the internet works, but its server's address no longer exists."));
                        self.save_queue();
                    } else {
                        self.try_again(id);
                    }
                }
            }
        }
        let now = chrono::Local::now().timestamp();
        let due: Vec<(u64, String)> = self
            .downloads
            .iter()
            .filter(|d| d.retry_at > 0 && d.retry_at <= now && matches!(d.status, Status::Failed(_)))
            .filter(|d| !self.fix_jobs.iter().any(|(i, ..)| *i == d.id))
            .map(|d| (d.id, d.url.clone()))
            .collect();
        for (id, url) in due {
            if !auto_on() {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.retry_at = 0;
                }
            } else if url.starts_with("http") && self.proxy_url.trim().is_empty() {
                self.fix_job(id, true, look(url));
            } else {
                self.try_again(id);
            }
        }
    }

    /// The next automatic try, without opening windows.
    fn try_again(&mut self, id: u64) {
        let Some(n) = self.downloads.iter().find(|d| d.id == id).map(|d| d.retry_n) else { return };
        self.quiet_start = true;
        self.resume(id);
        self.quiet_start = false;
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.retry_n = n + 1;
            let line = format!("Trying {} again by itself ({} of 8).", d.filename, n + 1);
            self.push_log(line);
        }
        self.save_queue();
    }

    /// "Fix it" for a full disk or a folder that cannot be written: ask for
    /// another one and take what arrived along. Called every frame.
    pub(crate) fn fix_folder_tick(&mut self, ctx: &egui::Context) {
        let Some((id, pressed)) = self.fix_folder else { return };
        self.fix_folder = Some((id, false));
        let picked = crate::platform::ask_path(ctx, "fix_folder", pressed, || rfd::FileDialog::new().pick_folder());
        let Some(dir) = picked else {
            // The PC's picker answers at once; the phone's later.
            if !cfg!(target_os = "android") {
                self.fix_folder = None;
            }
            return;
        };
        self.fix_folder = None;
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        let old = d.dest_path();
        d.save_dir = dir.to_string_lossy().to_string();
        let new = d.dest_path();
        self.save_queue();
        // Another disk: a copy, not on the window's thread.
        crate::threads::go(move || {
            crate::engine::move_partial(&old, &new);
            crate::confirm::request_start(&[id]);
        });
    }
}

/// The browser's cookies for `at`: the extension's answer, or the phone
/// browser's own.
async fn site_cookies(at: &str) -> String {
    #[cfg(target_os = "android")]
    {
        crate::android::cookies_for(at)
    }
    #[cfg(not(target_os = "android"))]
    {
        crate::grabber::browser_cookies(at).await.map(|(c, _)| c).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_same_bytes_again_are_no_progress() {
        let id = u64::MAX - 7;
        assert_eq!(gained(id, 0, 30), 30);
        assert_eq!(gained(id, 0, 20), 0);
        assert_eq!(gained(id, 0, 30), 0);
        assert_eq!(gained(id, 20, 50), 20);
        assert_eq!(gained(id, 50, 60), 10);
    }

    #[test]
    fn each_failure_gets_its_own_repair() {
        let first = |r: &str| fixes_for(r, true).first().copied();
        assert_eq!(first("connection ended early (got 1 MB of 2 MB) — resume to retry"), Some(Fix::Again));
        assert_eq!(first("the server refused it (HTTP 403 Forbidden)"), Some(Fix::NewLink));
        assert_eq!(first("this link expired; press Resume with a fresh link"), Some(Fix::NewLink));
        assert_eq!(first("HTTP 404 Not Found"), Some(Fix::NewLink));
        assert_eq!(first("Google Drive's download limit for this file is reached: too many people downloaded it lately. Try again later"), Some(Fix::Again));
        assert_eq!(first("not enough space on D: (needs 4 GB)"), Some(Fix::Folder));
        assert_eq!(first("checksum mismatch: expected a, got b"), Some(Fix::Fresh));
        assert_eq!(first("yt-dlp: ERROR: Unable to extract uploader id"), Some(Fix::Helper));
        assert_eq!(first("the server sent a web page instead of the file"), Some(Fix::Cookies));
        assert_eq!(first("This video is DRM protected"), None);
        assert!(!fixes_for("web page instead of the file", false).contains(&Fix::Cookies));
    }

    #[test]
    fn only_the_network_is_tried_again_by_itself() {
        for r in ["operation timed out", "connection reset by peer", "HTTP 503 Service Unavailable", "dns error: No such host is known", "YouTube did not answer in time: the internet connection is very busy", "HTTP 429 Too Many Requests"] {
            assert!(passing(r), "{r}");
        }
        for r in ["HTTP 404 Not Found", "HTTP 403 Forbidden", "not enough space on C:", "checksum mismatch", "yt-dlp: ERROR: Private video", "invalid peer certificate: connection refused"] {
            assert!(!passing(r), "{r}");
        }
        let waits: Vec<i64> = (0..).map_while(wait_before).collect();
        assert_eq!(waits.len(), 8);
        assert!(waits.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_new_link_of_the_same_file_is_picked() {
        let old = "https://cdn.x.com/f/Movie%20One.zip?sig=old";
        let v = |l: &[&str]| l.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        // The same address, newly signed.
        assert_eq!(pick_link(old, "a.zip", &v(&["https://cdn.x.com/f/Movie%20One.zip?sig=new", "https://cdn.x.com/f/Two.zip"])).as_deref(), Some("https://cdn.x.com/f/Movie%20One.zip?sig=new"));
        // Another server, the same name.
        assert_eq!(pick_link(old, "a.zip", &v(&["https://m2.x.com/k9/Movie%20One.zip", "https://cdn.x.com/f/Two.zip"])).as_deref(), Some("https://m2.x.com/k9/Movie%20One.zip"));
        // Two that fit, or only the dead one: nobody guesses.
        assert_eq!(pick_link(old, "a.zip", &v(&["https://m2.x.com/1/Movie%20One.zip", "https://m3.x.com/2/Movie%20One.zip"])), None);
        assert_eq!(pick_link(old, "a.zip", &v(&[old])), None);
        // A player's "index.m3u8" is not a name.
        assert_eq!(pick_link("https://a.x/1/index.m3u8", "Film.mp4", &v(&["https://a.x/2/index.m3u8"])), None);
    }

    #[test]
    fn a_run_that_moved_starts_the_count_anew() {
        let mut d = DownloadItem::new(1, "https://x.com/a.zip".into(), "a.zip".into(), "C:/".into(), 8);
        d.retry_n = 8;
        assert!(!arm(&mut d, "timed out", 0));
        assert!(arm(&mut d, "timed out", 5 << 20) && d.retry_n == 0 && d.retry_at > 0);
        d.status = Status::Failed("timed out".into());
        assert!(again_in(&d).is_some());
        assert!(!arm(&mut d, "HTTP 404 Not Found", 5 << 20) && d.retry_at == 0);
        assert!(again_in(&d).is_none());
    }
}
