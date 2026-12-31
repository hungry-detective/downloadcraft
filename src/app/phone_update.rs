//! App updates on the phone: what the check, the download and the installer
//! are doing. The card on Home and Settings' About page show the same state
//! ([`now`]); the page asks for things with [`ask`], since the app itself
//! runs underneath it.

use super::*;
use std::sync::atomic::AtomicU8;
use std::sync::Mutex;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Step {
    #[default]
    NotChecked,
    Checking,
    /// The check found nothing newer.
    Newest,
    Found,
    Downloading,
    /// All of it is here: its size and checksum against the release's.
    Verifying,
    /// Android's installer was opened (and may have been closed again).
    Ready,
    Failed,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Update {
    pub(crate) step: Step,
    /// The new version, "v0.12.5".
    pub(crate) tag: String,
    pub(crate) done: u64,
    pub(crate) total: u64,
    /// Bytes a second.
    pub(crate) speed: f64,
    /// Why it failed, or what Android wants first.
    pub(crate) note: String,
}

static NOW: Mutex<Option<Update>> = Mutex::new(None);
/// 1: check, 2: download and install.
static ASKED: AtomicU8 = AtomicU8::new(0);
/// The file a finished download left, for a second "Install".
static APK: Mutex<Option<(String, std::path::PathBuf)>> = Mutex::new(None);

pub(crate) fn now() -> Update {
    NOW.lock().unwrap_or_else(|e| e.into_inner()).clone().unwrap_or_default()
}

fn change(f: impl FnOnce(&mut Update)) {
    f(NOW.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(Update::default));
}

/// From Settings' About page: `install` false checks for a new version.
pub(crate) fn ask(install: bool) {
    ASKED.store(if install { 2 } else { 1 }, Ordering::SeqCst);
}

impl Update {
    pub(crate) fn busy(&self) -> bool {
        matches!(self.step, Step::Checking | Step::Downloading | Step::Verifying)
    }

    /// How much of the file is here; `None` when there is nothing to fill.
    pub(crate) fn share(&self) -> Option<f32> {
        match self.step {
            Step::Downloading if self.total > 0 => Some((self.done as f64 / self.total as f64).min(1.0) as f32),
            Step::Verifying | Step::Ready => Some(1.0),
            _ => None,
        }
    }

    fn name(&self) -> String {
        if self.tag.is_empty() { "the new version".into() } else { self.tag.clone() }
    }

    /// What it is doing, in a few words.
    pub(crate) fn title(&self) -> String {
        match self.step {
            Step::NotChecked => "Not checked yet".into(),
            Step::Checking => "Checking for updates…".into(),
            Step::Newest => "You have the newest version".into(),
            Step::Found => format!("Download Craft {} is out", self.name()),
            Step::Downloading => match self.share() {
                Some(f) => format!("Downloading {} · {}%", self.name(), (f * 100.0) as u32),
                None => format!("Downloading {}", self.name()),
            },
            Step::Verifying => "Checking the file…".into(),
            Step::Ready => format!("{} is ready to install", if self.tag.is_empty() { "The update" } else { &self.tag }),
            Step::Failed if self.tag.is_empty() => "Could not check for updates".into(),
            Step::Failed => "The update did not finish".into(),
        }
    }

    /// The line under it: the amount, speed and time left while it downloads.
    pub(crate) fn detail(&self) -> String {
        match self.step {
            Step::NotChecked | Step::Checking => String::new(),
            Step::Newest => format!("Version {}", APP_VERSION),
            Step::Found => match self.total {
                0 => "Your downloads and settings stay.".into(),
                t => format!("{} · your downloads and settings stay.", format_bytes(t)),
            },
            Step::Downloading if self.done > 0 && self.total == 0 => format_bytes(self.done),
            Step::Downloading if self.done == 0 => "Connecting to GitHub…".into(),
            Step::Downloading => {
                let mut t = format!("{} of {}", format_bytes(self.done), format_bytes(self.total));
                if self.speed > 0.0 {
                    t.push_str(&format!(" · {}", format_speed(self.speed)));
                    let left = phone::time_left(self.total.saturating_sub(self.done) as f64 / self.speed);
                    if !left.is_empty() {
                        t.push_str(&format!(" · {left}"));
                    }
                }
                t
            }
            Step::Verifying => "Making sure it arrived whole.".into(),
            Step::Ready if !self.note.is_empty() => self.note.clone(),
            Step::Ready => "Android asks you now: tap Update, then Open.".into(),
            Step::Failed if self.tag.is_empty() => self.note.clone(),
            Step::Failed => format!("{} Nothing was changed.", self.note),
        }
    }

    /// The button's word, when there is something to tap.
    pub(crate) fn button(&self) -> Option<&'static str> {
        match self.step {
            Step::Found => Some("Update"),
            Step::Ready => Some("Install"),
            Step::Failed => Some("Try again"),
            _ => None,
        }
    }
}

/// "v0.12.5" from the release file's address.
fn tag_of(url: &str) -> String {
    url.split("/download/").nth(1).and_then(|r| r.split('/').next()).unwrap_or("").to_string()
}

/// The result of a check as the phone shows it.
fn checked(status: &str, asset: Option<&crate::selfupdate::Asset>, found: bool) -> Update {
    let mut u = Update::default();
    match asset {
        Some(a) if found => {
            u.step = Step::Found;
            u.tag = tag_of(&a.url);
            u.total = a.size;
        }
        // A release whose Android file is not up (yet).
        None if found => {
            u.step = Step::Failed;
            u.note = "A new version is out, but its Android file is not there yet. Try again later.".into();
        }
        _ if status.starts_with("Up to date") => u.step = Step::Newest,
        _ => {
            u.step = Step::Failed;
            u.note = if status.contains("(network)") { "No answer from GitHub. Check the connection.".into() } else { status.trim_start_matches("Update check failed: ").to_string() };
        }
    }
    u
}

impl CraftApp {
    /// A check twice a day (GitHub's API, or its web pages past the API's
    /// hourly limit, like the PC), and what the About page asked for.
    pub(super) fn phone_update_tick(&mut self) {
        #[cfg(target_os = "android")]
        {
            // "Check by itself" also decides for the check of a closed app.
            static TOLD: AtomicU8 = AtomicU8::new(9);
            let on = ui_pref_bool("update_check_on", true) as u8;
            if TOLD.swap(on, Ordering::SeqCst) != on {
                crate::android::call("update_check", &[if on == 1 { "1" } else { "0" }]);
            }
        }
        let asked = ASKED.swap(0, Ordering::SeqCst);
        let secs = chrono::Utc::now().timestamp();
        let last = ui_pref_str("update_checked_at", "0").parse::<i64>().unwrap_or(0);
        let due = ui_pref_bool("update_check_on", true) && secs - last > 12 * 3600;
        if (asked == 1 || due) && !now().busy() && !self.update_busy && self.update_rx.is_none() {
            ui_pref_set_str("update_checked_at", &secs.to_string());
            change(|u| *u = Update { step: Step::Checking, ..Default::default() });
            self.start_update_check();
        }
        if let Some((m, asset, found)) = self.update_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.update_rx = None;
            self.update_busy = false;
            let u = checked(&m, asset.as_ref(), found);
            #[cfg(target_os = "android")]
            if u.step == Step::Found && !u.tag.is_empty() {
                // Once for each version; UpdateJob does it while the app is closed.
                crate::android::call("update_notice", &[&u.tag]);
            }
            change(|n| *n = u);
            (self.update_status, self.update_asset, self.update_found) = (m, asset, found);
        }
        if asked == 2 {
            self.phone_install_update();
        }
    }

    /// yt-dlp keeps up with the sites by itself: once a day the phone looks
    /// for a newer one, when it has one at all (fetched at its first use).
    pub(super) fn phone_ytdlp_tick(&mut self) {
        let secs = chrono::Utc::now().timestamp();
        let last = ui_pref_str("ytdlp_checked_at", "0").parse::<i64>().unwrap_or(0);
        if secs - last < 24 * 3600 || !crate::engine::ytdlp_managed_path().is_some_and(|p| p.is_file()) {
            return;
        }
        ui_pref_set_str("ytdlp_checked_at", &secs.to_string());
        crate::threads::go(|| eprintln!("[yt-dlp] {}", crate::engine::ytdlp_update_check_blocking()));
    }

    /// Download the new version, check it, and open Android's installer. A
    /// file that is here already goes straight to the installer.
    pub(super) fn phone_install_update(&mut self) {
        if now().busy() {
            return;
        }
        let Some(asset) = self.update_asset.clone() else {
            // Nothing found yet (a failed check): look again.
            ask(false);
            return;
        };
        let tag = tag_of(&asset.url);
        change(|u| *u = Update { step: Step::Downloading, tag, total: asset.size, ..Default::default() });
        self.rt.spawn(async move {
            let ready = APK.lock().unwrap_or_else(|e| e.into_inner()).clone().filter(|(n, p)| *n == asset.name && p.is_file()).map(|(_, p)| p);
            let res: anyhow::Result<std::path::PathBuf> = async {
                if let Some(p) = ready {
                    return Ok(p);
                }
                let client = reqwest::Client::builder().user_agent(format!("download_craft/{APP_VERSION}")).build()?;
                let (mut at, mut from) = (Instant::now(), 0u64);
                crate::selfupdate::download(&client, &asset, move |done, total| {
                    let took = at.elapsed().as_secs_f64();
                    change(|u| {
                        // The size comes from the download itself: a release
                        // read from GitHub's web pages names none.
                        (u.done, u.total) = (done, total);
                        if total > 0 && done >= total {
                            u.step = Step::Verifying;
                        }
                        if took >= 0.5 {
                            let v = done.saturating_sub(from) as f64 / took;
                            u.speed = if u.speed > 0.0 { u.speed * 0.6 + v * 0.4 } else { v };
                        }
                    });
                    if took >= 0.5 {
                        (at, from) = (Instant::now(), done);
                    }
                })
                .await
            }
            .await;
            match res {
                Ok(apk) => {
                    *APK.lock().unwrap_or_else(|e| e.into_inner()) = Some((asset.name.clone(), apk.clone()));
                    change(|u| (u.step, u.done, u.note) = (Step::Ready, u.total, String::new()));
                    #[cfg(target_os = "android")]
                    {
                        let r = crate::android::call("install_apk", &[&apk.to_string_lossy()]);
                        if let Some(e) = r.as_deref().and_then(|r| r.strip_prefix("error:")) {
                            let mut e = e.to_string();
                            if let Some(c) = e.get(..1).map(str::to_uppercase) {
                                e.replace_range(..1, &c);
                            }
                            change(|u| u.note = e.replace("tap Update again", "tap Install"));
                        }
                    }
                }
                Err(e) => change(|u| {
                    let why = format!("{e:#}");
                    u.step = Step::Failed;
                    u.note = format!("{}.", why.trim_end_matches('.'));
                }),
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset() -> crate::selfupdate::Asset {
        crate::selfupdate::Asset {
            name: "DownloadCraft-9.9.9-android.apk".into(),
            url: "https://github.com/hungry-detective/downloadcraft/releases/download/v9.9.9/DownloadCraft-9.9.9-android.apk".into(),
            size: 40 << 20,
            sha256: None,
        }
    }

    #[test]
    fn a_check_ends_in_words() {
        let u = checked("Update available: v9.9.9", Some(&asset()), true);
        assert_eq!((u.step, u.tag.as_str(), u.button()), (Step::Found, "v9.9.9", Some("Update")));
        let u = checked("Up to date (v1).", None, false);
        assert_eq!((u.step, u.button()), (Step::Newest, None));
        let u = checked("Update check failed (network): dns", None, false);
        assert_eq!((u.step, u.button()), (Step::Failed, Some("Try again")));
        assert!(!u.detail().contains("dns"));
        assert_eq!(checked("Update available: v9.9.9", None, true).step, Step::Failed);
    }

    #[test]
    fn a_running_update_says_how_far_it_is() {
        let u = Update { step: Step::Downloading, tag: "v9.9.9".into(), done: 10 << 20, total: 40 << 20, speed: (2 << 20) as f64, note: String::new() };
        assert_eq!(u.title(), "Downloading v9.9.9 · 25%");
        assert_eq!(u.share(), Some(0.25));
        assert!(u.detail().contains(" of ") && u.detail().contains("/s") && u.detail().contains("left"), "{}", u.detail());
        assert!(u.busy() && u.button().is_none());
        assert_eq!(Update { step: Step::Ready, ..u }.button(), Some("Install"));
    }
}
