//! Checking for, downloading and installing app updates.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// What the About window draws: the update state, written to
    /// `update_state.json` whenever it changes (the window is its own
    /// process; `cmd.json` carries its buttons back).
    pub(crate) fn publish_update_state(&mut self) {
        let phase = if self.update_restart_ready {
            "ready"
        } else if self.selfupd_rx.is_some() {
            "installing"
        } else if self.update_busy {
            "checking"
        } else if self.update_found && self.update_asset.is_some() {
            "available"
        } else if self.update_status.starts_with("Update failed") {
            "failed"
        } else if self.update_status.starts_with("Up to date") {
            "uptodate"
        } else {
            "idle"
        };
        let state = serde_json::json!({
            "phase": phase,
            "status": self.update_status,
            "size": self.update_asset.as_ref().map(|a| a.size).unwrap_or(0),
            "running": self.tasks.len(),
            "portable": cfg!(windows) && crate::selfupdate::portable_dir().is_some(),
            // The version actually running: an About window opened before an
            // update is the old program, and reopens itself when this changes.
            "version": crate::model::APP_VERSION,
        });
        let text = state.to_string();
        if text != self.update_state_sent {
            if let Some(p) = crate::model::config_dir().map(|d| d.join("update_state.json")) {
                if crate::model::atomic_write(&p, text.as_bytes()).is_ok() {
                    self.update_state_sent = text;
                }
            }
        }
    }

    /// One-shot opt-in update check against GitHub releases (P3.4, P5 asset).
    pub(crate) fn start_update_check(&mut self) {
        if self.update_busy {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        self.update_busy = true;
        self.update_status.clear();
        self.update_asset = None;
        self.update_found = false;
        self.rt.spawn(async move {
            let _ = tx.send(update_check_async().await);
        });
    }

    /// Install an older version: automatic updates go off (it would come
    /// straight back), and the list is kept as this version wrote it.
    pub(crate) fn go_back_to(&mut self, tag: &str) {
        if self.update_busy || self.update_restart_ready || !crate::selfupdate::is_version_tag(tag) {
            return;
        }
        crate::model::ui_pref_set_bool("update_auto", false);
        self.save_queue();
        if let Some(d) = crate::model::config_dir() {
            let _ = std::fs::copy(d.join("queue.json"), d.join(format!("queue-{}.json", crate::model::APP_VERSION)));
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.update_rx = Some(rx);
        self.update_busy = true;
        self.update_back = true;
        self.update_status.clear();
        self.update_asset = None;
        self.update_found = false;
        let tag = tag.to_string();
        self.rt.spawn(async move {
            let _ = tx.send(match crate::selfupdate::version_asset(&tag).await {
                Ok(a) => (format!("Going back to {tag}"), Some(a), true),
                Err(e) => (format!("Update failed: {tag} could not be fetched ({e:#})"), None, false),
            });
        });
    }

    /// One-click update of the portable build: download and check the zip,
    /// replace the app's files (all or nothing), restart into the new
    /// version. Anything that cannot be done that way (no portable folder,
    /// a failure on the way) falls back to downloading the zip.
    pub(crate) fn start_self_update(&mut self) {
        let Some(asset) = self.update_asset.clone() else {
            self.push_log("No update known — check for updates first.");
            return;
        };
        let target = if cfg!(windows) { crate::selfupdate::portable_dir() } else { None };
        let Some(target) = target else {
            self.update_status = if cfg!(windows) {
                "This copy cannot update itself (its folder is not writable, or it is a developer build): the update zip is downloading instead.".into()
            } else {
                format!("Downloading {} to your downloads: open it to install the new version.", asset.name)
            };
            self.download_update_asset();
            return;
        };
        if self.selfupd_rx.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.selfupd_rx = Some(rx);
        self.update_busy = true;
        self.update_status = format!("Downloading {}…", asset.name);
        let ua = format!("download_craft/{}", crate::model::APP_VERSION);
        self.rt.spawn(async move {
            let res: anyhow::Result<usize> = async {
                let client = reqwest::Client::builder().user_agent(ua).build()?;
                let txp = tx.clone();
                let mut last = -1i32;
                let zip = crate::selfupdate::download(&client, &asset, move |done, total| {
                    let pct = (done * 100 / total.max(1)) as i32;
                    if pct != last {
                        last = pct;
                        let _ = txp.send(SelfUpdMsg::Status(format!("Downloading update… {pct}%")));
                    }
                })
                .await?;
                let _ = tx.send(SelfUpdMsg::Status("Checked. Installing…".into()));
                tokio::task::spawn_blocking(move || {
                    let dir = crate::selfupdate::unpack(&zip)?;
                    crate::selfupdate::install(&dir, &target)
                })
                .await?
            }
            .await;
            let _ = tx.send(match res {
                Ok(n) => SelfUpdMsg::Installed(n),
                Err(e) => SelfUpdMsg::Failed(format!("{e:#}")),
            });
        });
    }

    pub(crate) fn poll_self_update(&mut self) {
        let Some(rx) = self.selfupd_rx.as_ref() else { return };
        let msgs: Vec<SelfUpdMsg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                SelfUpdMsg::Status(s) => self.update_status = s,
                SelfUpdMsg::Installed(n) => {
                    self.selfupd_rx = None;
                    self.update_busy = false;
                    self.update_found = false;
                    self.push_log(format!("Update installed ({n} files)."));
                    self.update_restart_ready = true;
                    if self.tasks.is_empty() {
                        self.update_auto = false;
                        notify("Download Craft updated", "Restarting into the new version…");
                        self.restart_for_update();
                    } else {
                        self.update_status = format!(
                            "Update installed. Restart to use it ({} download(s) still running resume after the restart).",
                            self.tasks.len()
                        );
                    }
                }
                SelfUpdMsg::Failed(e) => {
                    self.selfupd_rx = None;
                    self.update_busy = false;
                    self.push_log(format!("Update failed: {e}"));
                    if std::mem::take(&mut self.update_auto) {
                        // Automatic attempt: nothing changed; the Update button
                        // stays for a retry (no zip dropped in Downloads).
                        self.update_status = format!("Update failed ({e}). Nothing was changed — click Update to try again.");
                    } else {
                        self.update_status = format!("Update failed ({e}). Nothing was changed; the update zip is downloading instead.");
                        self.download_update_asset();
                    }
                }
            }
        }
    }

    /// Start the new version and close this one cleanly (the list and the
    /// settings are saved on the way out).
    pub(crate) fn restart_for_update(&mut self) {
        self.save_queue();
        self.save_ui_state();
        match crate::selfupdate::relaunch() {
            Ok(()) => {
                self.update_status = "Restarting into the new version…".into();
                #[cfg(windows)]
                crate::tray::request_quit();
                #[cfg(not(windows))]
                std::process::exit(0);
            }
            Err(e) => {
                self.update_status = format!("Update installed, but the restart failed ({e:#}): close and reopen Download Craft.");
            }
        }
    }

    /// Queue the portable update asset as a normal download (P5).
    /// Never self-replaces: the .zip lands in Downloads and the log +
    /// notification tell the user where to unzip it.
    pub(crate) fn download_update_asset(&mut self) {
        let Some(url) = self.update_asset.as_ref().map(|a| a.url.clone()) else {
            self.push_log("No update asset known — check for updates first.");
            return;
        };
        let fname = url
            .split(['?', '#'])
            .next()
            .unwrap_or(&url)
            .rsplit('/')
            .next()
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| "download_craft_update.zip".to_string());
        if self.queue_url(url, Some(fname.clone()), true, None) {
            self.push_log(format!("Downloading update: {fname}"));
            notify("Download Craft — update", &format!("Downloading {fname}"));
        } else {
            self.push_log("Update already queued.");
        }
    }
}
