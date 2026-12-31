//! Running downloads: progress, finishing, archives, the scheduler, the browser inbox and the tray.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// Which finished downloads' files are gone from where they were saved
    /// (moved or deleted): looked at every 5 s on a thread of its own.
    pub(crate) fn check_missing_files(&mut self) {
        if let Some(rx) = &self.missing_rx {
            match rx.try_recv() {
                Ok(set) => {
                    self.missing = set;
                    self.missing_rx = None;
                }
                // No thread was to be had: looked at again in 5 s.
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.missing_rx = None,
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.missing_rx.is_some() || self.missing_at.elapsed() < std::time::Duration::from_secs(5) {
            return;
        }
        self.missing_at = std::time::Instant::now();
        let rows: Vec<(u64, std::path::PathBuf)> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, Status::Completed) && !self.tasks.contains_key(&d.id))
            .map(|d| (d.id, d.dest_path()))
            .collect();
        let (tx, rx) = std::sync::mpsc::channel();
        self.missing_rx = Some(rx);
        crate::threads::go(move || {
            let gone = rows.into_iter().filter(|(_, p)| !crate::model::is_there(p)).map(|(id, _)| id).collect();
            let _ = tx.send(gone);
        });
    }

    /// Tray menu: act on what was clicked, and keep its list of running
    /// downloads (and the tooltip's speed) current, checked twice a second.
    #[cfg(any(windows, target_os = "linux"))]
    pub(crate) fn tray_tick(&mut self, ctx: &egui::Context) {
        // The tray menu follows the app's mode (dark, light, or Windows').
        #[cfg(windows)]
        {
            crate::tray::set_menu_mode(crate::skins::split(&self.theme).1);
            // ...in the app's own colours (AMOLED's black included).
            let p = pl();
            let hex = |c: egui::Color32| ((c.r() as u32) << 16) | ((c.g() as u32) << 8) | c.b() as u32;
            crate::tray_menu::set_colors([hex(p.bg), hex(p.surface_lt), hex(p.txt), hex(p.dim), hex(p.card_bd)]);
        }
        for id in crate::tray::take_actions() {
            match id.as_str() {
                "tray-pause-all" => self.stop_all(),
                "tray-resume-all" => {
                    let ids: Vec<u64> = self
                        .downloads
                        .iter()
                        .filter(|d| matches!(d.status, Status::Paused | Status::Queued))
                        .map(|d| d.id)
                        .collect();
                    for id in ids {
                        self.resume(id);
                    }
                }
                "tray-clip" => {
                    let text = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).unwrap_or_default();
                    crate::tray::show();
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    self.do_menu_act(ctx, 1);
                    let t = text.trim();
                    if is_download_url(t) {
                        self.add_url = t.to_string();
                    } else {
                        self.push_log("The clipboard holds no download link.");
                    }
                }
                "tray-folder" => open_path(std::path::Path::new(&self.add_dir), false),
                "tray-settings" => Self::open_settings_window(),
                "tray-update" => crate::about::spawn(),
                "tray-autostart" => {
                    self.start_with_windows = !self.start_with_windows;
                    crate::autostart::sync(self.start_with_windows);
                    self.save_ui_state();
                    self.tray_sig.clear();
                }
                other => {
                    if let Some(n) = other.strip_prefix("tray-dl-").and_then(|n| n.parse::<u64>().ok()) {
                        let _ = Self::spawn_progress(n);
                    }
                }
            }
        }
        if self.tray.is_none() || self.tray_checked.is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(500)) {
            return;
        }
        self.tray_checked = Some(Instant::now());
        let running: Vec<(u64, String)> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, Status::Downloading) && !d.prefetch)
            .map(|d| {
                let pct = d
                    .total_bytes
                    .filter(|t| *t > 0)
                    .map(|t| format!("{}%", (d.downloaded_bytes.min(t) * 100 / t)))
                    .unwrap_or_else(|| format_bytes(d.downloaded_bytes));
                let mut name: String = d.filename.chars().take(40).collect();
                if d.filename.chars().count() > 40 {
                    name.push('…');
                }
                (d.id, format!("{name}  —  {pct}"))
            })
            .collect();
        let sig = format!("{:?}{}{}", running, self.start_with_windows, crate::i18n::current());
        if sig == self.tray_sig {
            return;
        }
        self.tray_sig = sig;
        if let Some(tray) = &self.tray {
            crate::tray_menu::set_entries(tray_entries(&running, self.start_with_windows));
            let speed: f64 = self.downloads.iter().map(|d| d.speed_bps).sum();
            let tip = if running.is_empty() {
                crate::tray::tooltip().to_string()
            } else {
                format!("{} — {} {}, {}", crate::tray::tooltip(), running.len(), crate::i18n::t("downloading"), format_speed(speed))
            };
            let _ = tray.set_tooltip(Some(tip));
        }
    }

    pub(crate) fn stop_all(&mut self) {
        self.queue_running = false;
        let ids: Vec<u64> = self.tasks.keys().copied().collect();
        for id in ids {
            self.pause(id);
        }
        self.push_log("All downloads paused.");
    }

    pub(crate) fn poll_tasks(&mut self) {
        let mut finished = Vec::new();
        let mut retry_notes = Vec::new();
        for (id, task) in self.tasks.iter_mut() {
            let dl = task.shared.downloaded.load(Ordering::SeqCst);
            let resumable = task.shared.resumable.load(Ordering::SeqCst);
            // What the helper is doing while it is not moving bytes (yt-dlp's
            // "Getting info"/"Merging"). Empty for the built-in engine, which
            // is always transferring once it starts.
            let phase = task.shared.phase_now();
            // Every byte is here and a conversion or a join runs.
            let finishing = crate::engine::phase_is_finishing(&phase);
            match crate::engine::phase_percent(&phase) {
                Some(p) => {
                    let now = Instant::now();
                    let e = self.phone.conv.entry(*id).or_insert((now, p, now, p));
                    if p < e.3 {
                        *e = (now, p, now, p);
                    } else if p > e.3 {
                        (e.2, e.3) = (now, p);
                    }
                }
                None => {
                    self.phone.conv.remove(id);
                }
            }
            if phase.is_empty() {
                self.phases.remove(id);
            } else {
                self.phases.insert(*id, phase);
            }
            if let Some(t) = task.shared.thumb.lock().ok().and_then(|g| g.clone()) {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == *id && d.thumb.is_empty()) {
                    d.thumb = t;
                }
            }
            if let Ok(g) = task.shared.resolved_name.lock() {
                if let Some(name) = g.clone() {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == *id) {
                        if d.status != Status::Completed {
                            d.filename = name;
                        }
                    }
                }
            }
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == *id) {
                // Displayed progress is strictly monotonic: engine counters
                // reset on retry/fallback legs (segment drop → resume from a
                // lower offset), but the bar must never jump backwards
                // (e.g. 35% -> 20% -> 31%). A changed total means a new leg —
                // adopt both fresh values; otherwise keep the max.
                let new_total = if task.shared.has_total.load(Ordering::SeqCst) {
                    Some(task.shared.total.load(Ordering::SeqCst))
                } else {
                    None
                };
                if new_total != d.total_bytes {
                    // Fresh link / quality fallback: the old bytes belong to
                    // deleted work files, so restart the bar instead of
                    // showing phantom progress — and say so in the log.
                    if d.downloaded_bytes > 0 && dl < d.downloaded_bytes {
                        retry_notes.push(format!(
                            "Retrying {} with a fresh link — restarting progress.",
                            d.filename
                        ));
                    }
                    d.total_bytes = new_total;
                    d.downloaded_bytes = dl;
                } else if crate::torrent::is_torrent(&d.url) {
                    // A torrent counts only pieces it has and checked, so its
                    // number is the truth (it was once inflated by "checking
                    // files": the bar ran ahead and the speed sat at 0 until
                    // real data caught up). 0 is "not known yet".
                    if dl > 0 {
                        d.downloaded_bytes = dl;
                    }
                } else {
                    d.downloaded_bytes = d.downloaded_bytes.max(dl);
                }
                // Clamp to [0, total] so a stale counter can never exceed 100%.
                if let Some(t) = d.total_bytes {
                    if d.downloaded_bytes > t {
                        d.downloaded_bytes = t;
                    }
                }
                d.resumable = resumable;
                // A fragmented stream: its size guessed from the share of
                // fragments done (shown with "~"; completion ignores it).
                let (fi, fnum) = (task.shared.frag_index.load(Ordering::SeqCst), task.shared.frag_count.load(Ordering::SeqCst));
                d.est_total = if d.total_bytes.is_none() && fnum > 1 && fi >= 1 && dl > 0 && !task.shared.live.load(Ordering::SeqCst) {
                    Some((dl as f64 * fnum as f64 / fi as f64) as u64)
                } else {
                    None
                };
                // The resolution that is actually arriving, straight from the
                // helper's chosen format / the merged file. Blank once the
                // helper has not named it yet, so the row keeps the last known.
                let res = task.shared.resolution_now();
                if !res.is_empty() && d.resolution != res {
                    d.resolution = res;
                }
                let el = task.last_sample.elapsed().as_secs_f64();
                // Four readings a second, smoothed over about a second and a
                // half: ten a second flickered, and the time left (worked
                // out from the speed) jumped with it.
                if el >= 0.25 {
                    // Speed from the MONOTONIC displayed value (never the raw
                    // engine counter): a leg reset would otherwise show a
                    // negative spike followed by an inflated catch-up burst.
                    // P5: EWMA smoothing (α=0.55) so the readout and ETA stop
                    // flickering on bursty CDNs while still reacting quickly
                    // (a quarter-second cadence reads as live); raw samples
                    // feed the graph.
                    let delta = d.downloaded_bytes.saturating_sub(task.last_bytes) as f64;
                    let raw = if el > 0.0 { delta / el } else { 0.0 };
                    // A helper that measures the rate itself (yt-dlp) is more
                    // accurate than differencing a counter that spans several
                    // connections and streams - but only use it while bytes are
                    // still arriving, so a stalled transfer cannot show a rate
                    // frozen at its last value.
                    let reported = task.shared.speed_bps.load(Ordering::SeqCst) as f64;
                    // A paused transfer has no speed, whatever its last
                    // in-flight bytes did.
                    // (Nor has one that converts or joins: the last speed
                    // faded out slowly and stayed on show.)
                    d.speed_bps = if finishing || task.shared.paused.load(Ordering::SeqCst) {
                        0.0
                    } else if delta > 0.0 && reported > 0.0 {
                        reported
                    } else if d.speed_bps <= 0.0 {
                        raw
                    } else {
                        0.25 * raw + 0.75 * d.speed_bps
                    };
                    let hist = self.speed_hist.entry(*id).or_default();
                    hist.push_back(raw);
                    while hist.len() > 120 {
                        hist.pop_front();
                    }
                    task.last_sample = Instant::now();
                    task.last_bytes = d.downloaded_bytes;
                }
            }
            if task.handle.is_finished() {
                finished.push(*id);
            }
        }
        for note in retry_notes {
            self.push_log(note);
        }
        let mut repair_restart: Vec<u64> = Vec::new();
        // Rows that failed on a dead link: the refresh window opens for one.
        let mut dead_links: Vec<(u64, String)> = Vec::new();
        let mut ask_login: Option<u64> = None;
        for id in finished {
            // The helper's stage label dies with the helper.
            self.phases.remove(&id);
            self.phone.conv.remove(&id);
            if let Some(task) = self.tasks.remove(&id) {
                let cancelled = task.shared.cancelled.load(Ordering::SeqCst);
                let dl = task.shared.downloaded.load(Ordering::SeqCst);
                let was_resumable = task.shared.resumable.load(Ordering::SeqCst);
                let has_total = task.shared.has_total.load(Ordering::SeqCst);
                let total = task.shared.total.load(Ordering::SeqCst);
                let mut msg: Option<String> = None;
                let mut finished_info: Option<(String, std::path::PathBuf)> = None;
                // Set when the checksum repair below re-queues this id.
                let mut repaired_here = false;
                // A non-fatal engine remark (e.g. a fallback that likely cost
                // the audio track) belongs in this row's log line.
                let engine_note = task
                    .shared
                    .note
                    .lock()
                    .ok()
                    .and_then(|mut g| g.take());
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.downloaded_bytes = dl;
                    d.resumable = was_resumable;
                    // Last chance to record what really landed (the final
                    // ffprobe on a merged file happens just before the engine
                    // returns, after the last live poll).
                    let res = task.shared.resolution_now();
                    if !res.is_empty() {
                        d.resolution = res;
                    }
                    if has_total {
                        d.total_bytes = Some(total);
                    }
                    d.speed_bps = 0.0;
                    // Bytes the engine *fetched* are not proof the file landed:
                    // a re-fetched/overlapping segment can push the counter to
                    // the total while the assembled file is still short, and a
                    // failed/renamed write leaves nothing behind. "Finished"
                    // must mean the bytes are actually on disk.
                    // Merged (video+audio) deliveries are exempt: muxing
                    // rewrites the container, so sizes are not comparable.
                    // A torrent of several files lands as a folder: its
                    // files together are what arrived.
                    let landed = crate::model::size_on_disk(&d.dest_path());
                    let adaptive = d.pair_url.starts_with("http")
                        || task.shared.merged.load(Ordering::SeqCst);
                    // A merge the engine finished (both legs at their servers'
                    // own lengths, file muxed) is done even when the expected
                    // total was a little off: a Facebook reel failed with
                    // "got 3.22 MB of 3.23 MB" while every byte had arrived.
                    let merged_ok = adaptive
                        && landed > 0
                        && task.shared.succeeded.load(Ordering::SeqCst);
                    let complete = match d.total_bytes {
                        Some(t) if adaptive => (t > 0 && dl >= t) || merged_ok,
                        Some(t) => t > 0 && dl >= t && landed >= t,
                        // unknown size: only a clean end WITH bytes counts
                        None => !cancelled && dl > 0,
                    };
                    // Snapshot what follow-up actions need (borrow ends at block end).
                    // A pre-existing file only counts when the size was never
                    // known AND this run actually wrote bytes (dl > 0): a
                    // shortfall against a KNOWN total must stay Failed, or a
                    // truncated retry over an old finished file masks as success.
                    // (Covers empty files too.)
                    let file_done = !cancelled
                        && !complete
                        && d.total_bytes.is_none()
                        && dl > 0
                        && d.dest_path().exists();
                    if cancelled {
                        d.status = Status::Paused;
                    } else if task_can_complete(&task.shared, complete || file_done) {
                        d.status = Status::Completed;
                        (d.retry_at, d.retry_n) = (0, 0);
                        self.fix_tried.remove(&id);
                        d.cookie.clear();
                        d.extra_headers.clear();
                        // The file on disk is the truth. A retried or merged
                        // transfer can end with a byte counter that claims more
                        // than the file holds, and a probe's size can be an
                        // estimate — showing both is what produced "Downloaded
                        // 847.65 MB" next to "Size 722.80 MB" on one row.
                        if landed > 0 {
                            d.downloaded_bytes = landed;
                            d.total_bytes = Some(landed);
                        }
                        msg = Some(format!("Finished: {}", d.filename));
                        finished_info = Some((d.filename.clone(), d.dest_path()));
                        // Kept in the history, also after the row is removed.
                        crate::history::record(&d.url, &d.dest_path(), d.total_bytes.unwrap_or(d.downloaded_bytes));
                        // Statistics: the site, and this run's own bytes and time.
                        // The list's "Time taken" and "Avg speed" columns.
                        let secs = task.began.elapsed().as_secs_f64();
                        let got = d.downloaded_bytes.saturating_sub(task.began_bytes);
                        d.took_secs = secs.round().max(1.0) as u64;
                        d.avg_bps = if secs >= 1.0 { got as f64 / secs } else { 0.0 };
                        if !d.prefetch {
                            crate::model::record_stat_done(&d.url, got, secs);
                        }
                    } else {
                        let reason = task
                            .shared
                            .error
                            .lock()
                            .map(|mut g| g.take())
                            .unwrap_or_default()
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| {
                                // Include landed vs expected bytes so a cut
                                // connection (e.g. throttled FB CDN) tells the
                                // user exactly where resume continues from.
                                match d.total_bytes {
                                    Some(t) if t > 0 && dl >= t => format!(
                                        "transfer reported {} but only {} is on disk — resume to retry",
                                        crate::model::format_bytes(dl),
                                        crate::model::format_bytes(landed)
                                    ),
                                    Some(t) if t > 0 => format!(
                                        "connection ended early (got {} of {}) — resume to retry",
                                        crate::model::format_bytes(dl),
                                        crate::model::format_bytes(t)
                                    ),
                                    _ => "connection ended early — resume to retry".to_string(),
                                }
                            });
                        // P5 checksum auto-repair: one automatic from-scratch
                        // redownload per checksum. A mismatch means the bytes
                        // on disk are wrong, so resume state is dropped and
                        // progress restarts; a second mismatch fails loudly
                        // instead of looping forever.
                        let mut repaired = false;
                        if reason.contains("checksum mismatch")
                            && !d.checksum_sha256.trim().is_empty()
                            && !d.checksum_repaired
                        {
                            d.checksum_repaired = true;
                            let dp = d.dest_path();
                            crate::model::drop_resume_state(&dp);
                            d.downloaded_bytes = 0;
                            d.total_bytes = None;
                            d.speed_bps = 0.0;
                            d.status = Status::Queued;
                            msg = Some(format!(
                                "Checksum mismatch on {} — re-downloading once to repair.",
                                d.filename
                            ));
                            repaired = true;
                        }
                        let mut again = false;
                        if !repaired {
                            d.status = Status::Failed(reason.clone());
                            again = repair::arm(d, &reason, repair::gained(id, task.began_bytes, dl));
                            msg = Some(match repair::again_in(d) {
                                Some(t) => format!("Failed #{id}: {reason}. {t}."),
                                None => format!("Failed #{id}: {reason}"),
                            });
                            if again {
                                // The next try comes by itself: no windows, no notices.
                            } else if login_dlg::needs_login(&reason) {
                                ask_login = Some(id);
                            } else if let Some(why) = dead_link_reason(&reason) {
                                // A YouTube row reads a fresh link itself.
                                if !crate::engine::is_youtube_page(&d.url) && !crate::engine::is_youtube_page(&d.referer) {
                                    dead_links.push((id, why));
                                }
                            }
                        }
                        // Never keep a phantom size: a failed transfer with no
                        // bytes (e.g. a walled video page) must not display
                        // the probe's bogus total.
                        if dl == 0 {
                            d.total_bytes = None;
                        }
                        if !repaired && !d.prefetch {
                            if !again {
                                crate::model::record_stat_failed(&d.url);
                                crate::platform::play_event("failed");
                                notify_failed(id, &d.filename, &reason, &d.page());
                            }
                        } else {
                            repaired_here = true;
                        }
                    }
                }
                if let Some(n) = engine_note {
                    msg = Some(match msg.take() {
                        Some(m) => format!("{m} — {n}"),
                        None => format!("#{id}: {n}"),
                    });
                }
                if repaired_here {
                    repair_restart.push(id);
                }
                let hidden = self.downloads.iter().any(|d| d.id == id && d.prefetch);
                if hidden {
                    finished_info = None;
                    msg = None;
                    dead_links.retain(|(i, _)| *i != id);
                    ask_login = ask_login.filter(|i| *i != id);
                }
                if let Some((name, path)) = finished_info {
                    // One notice per finished download (issue #24 counted
                    // three): the Download complete window when it is on,
                    // else the system notification.
                    self.on_download_finished_quiet(&name, &path, self.show_complete);
                    // IDM pops its "Download complete" dialog for a finished
                    // transfer (the dialog's own checkbox switches it off).
                    if self.show_complete {
                        Self::spawn_complete(id);
                    }
                }
                if let Some(m) = msg {
                    self.push_log(m);
                }
                self.save_queue();
            }
        }
        // The server wants a login: ask for it, once at a time.
        if let Some(id) = ask_login.filter(|_| self.login_dlg.is_none()) {
            self.open_login(id);
        }
        // A dead link opens "Refresh download address" (IDM does the same),
        // one at a time.
        // A new link on its page is looked for quietly first.
        dead_links.retain(|(id, _)| !self.heal_link(*id));
        if self.refresh_dlg.is_none() {
            if let Some((id, why)) = dead_links.into_iter().next() {
                self.open_refresh(id, Some(why));
            }
        }
        // Checksum repairs restart immediately (the job was already running;
        // this is an internal retry, not a queue jump).
        for id in repair_restart {
            if !self.tasks.contains_key(&id) {
                self.start(id);
            }
        }
        // P5: drop speed history for rows that no longer exist.
        if self.speed_hist.len() > self.downloads.len() + 4 {
            let live: std::collections::HashSet<u64> =
                self.downloads.iter().map(|d| d.id).collect();
            self.speed_hist.retain(|id, _| live.contains(id));
            self.phases.retain(|id, _| live.contains(id));
        }
        self.fill_next();
        self.maybe_finish_action();
    }

    /// Called with an immutable borrow-safe snapshot after a download
    /// completes. `quiet` skips the system notification (the Download
    /// complete window says it instead).
    pub(crate) fn on_download_finished_quiet(&mut self, name: &str, path: &std::path::Path, quiet: bool) {
        if !quiet {
            notify("Download Craft — download finished", name);
        }
        crate::model::record_finished_bytes(crate::model::size_on_disk(path));
        self.stats_at = Instant::now().checked_sub(std::time::Duration::from_secs(60)).unwrap_or_else(Instant::now);
        crate::platform::play_event("complete");
        if !self.antivirus_cmd.trim().is_empty() {
            match crate::platform::antivirus_command(&self.antivirus_cmd,path) {
                Ok(cmd) => {
                    self.push_log(format!("Antivirus scan: {}",path.display()));
                    crate::platform::start_program(cmd, "the antivirus scan");
                }
                Err(e) => self.push_log(e),
            }
        }
        self.extract_archive(path, false);
    }

    /// A finished archive's rows (the file, or every part of its set) turn
    /// Failed when its test found it damaged: "Download again" fetches it
    /// anew.
    pub(crate) fn take_bad_archives(&mut self) {
        let mut changed = false;
        while let Ok((path, why)) = self.bad_archive_rx.try_recv() {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let set = crate::archive::volume_of(&name).and_then(|v| v.set);
            for d in self.downloads.iter_mut() {
                let same = d.dest_path() == path
                    || (set.as_ref().is_some_and(|s| crate::archive::in_set(&d.filename, s)) && d.dest_path().parent() == path.parent());
                if same && matches!(d.status, Status::Completed) {
                    d.status = Status::Failed(format!("the archive is damaged ({why}); download it again"));
                    changed = true;
                }
            }
            self.push_log(format!("Archive test failed: {name}: {why}"));
            notify("Download Craft \u{2014} damaged archive", &format!("{name}: {why}"));
        }
        if changed {
            self.save_queue();
        }
    }

    /// After a download (`manual` false): test a finished archive (Settings →
    /// On completion, "Test archives when they finish", on by default), then
    /// unpack it when Settings says so. The row menu's Extract (`manual`)
    /// unpacks straight away. Runs on a worker thread. A multi-part RAR
    /// waits until every part of it in the list has finished.
    pub(crate) fn extract_archive(&mut self, path: &std::path::Path, manual: bool) {
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let Some(vol) = crate::archive::volume_of(&name) else {
            if manual {
                self.push_log(format!("{name} is not a ZIP, RAR or 7z file."));
            }
            return;
        };
        let mut test = false;
        let mut unpack = true;
        if !manual {
            let wanted = self.extract_types.split_whitespace().any(|k| k.eq_ignore_ascii_case(vol.kind.key()));
            test = crate::model::ui_pref_bool("test_archives", true);
            unpack = self.extract_auto && wanted;
            if !test && !unpack {
                return;
            }
            if let Some(set) = &vol.set {
                let folder = path.parent();
                let waiting = self.downloads.iter().any(|d| {
                    crate::archive::in_set(&d.filename, set)
                        && !matches!(d.status, Status::Completed)
                        && d.dest_path().parent() == folder
                });
                if waiting {
                    return;
                }
            }
        }
        let first = path.with_file_name(&vol.first);
        if !first.is_file() {
            self.push_log(format!("Extract {name}: {} is not here yet.", vol.first));
            return;
        }
        let into_folder = self.extract_into_folder;
        let dest = crate::archive::destination(&first, into_folder);
        let delete = self.extract_delete && !manual;
        let tx = self.conv_tx.clone();
        let bad = self.bad_archive_tx.clone();
        let finished = path.to_path_buf();
        self.push_log(if test { format!("Testing {}…", vol.first) } else { format!("Extracting {}…", vol.first) });
        crate::threads::go(move || {
            let shown = vol.first.clone();
            // Settings → Archives → Archive passwords: tried in order after
            // no password; the one that opens it moves to the top.
            let passwords = archive_passwords();
            if test {
                match crate::archive::test_with(&first, &passwords) {
                    Ok((out, used)) => {
                        remember_archive_password(&passwords, used);
                        let _ = tx.send(format!("Archive OK: {shown} ({} file(s), {})", out.files, crate::model::format_bytes(out.bytes)));
                    }
                    // Protected and no saved password fits: it cannot be
                    // tested (nor unpacked); the download itself stays done.
                    Err(crate::archive::Error::Password) => {
                        let _ = tx.send(format!("{shown} is password-protected; not tested."));
                        return;
                    }
                    // Too big to read through: left as it is.
                    Err(crate::archive::Error::Limit(why)) => {
                        let _ = tx.send(format!("{shown} not tested: {why}"));
                    }
                    Err(e) => {
                        let why = match e {
                            crate::archive::Error::Broken(s) | crate::archive::Error::Io(s) => s,
                            other => other.to_string(),
                        };
                        let _ = bad.send((finished, why));
                        return;
                    }
                }
                if !unpack {
                    return;
                }
                let _ = tx.send(format!("Extracting {shown}…"));
            }
            let line = match crate::archive::extract_with(&first, &dest, &passwords) {
                Ok((out, used)) => {
                    remember_archive_password(&passwords, used);
                    let mut line = format!("Extracted {} file(s) from {shown} to {}", out.files, out.dest.display());
                    if out.skipped > 0 {
                        line += &format!(" — {} already there, kept", out.skipped);
                    }
                    if out.refused > 0 {
                        line += &format!(" — {} unsafe name(s) refused", out.refused);
                    }
                    if delete && out.complete() {
                        let parent = first.parent().map(std::path::Path::to_path_buf).unwrap_or_default();
                        let mut gone = vec![first.clone()];
                        if let (Some(set), Ok(rd)) = (&vol.set, std::fs::read_dir(&parent)) {
                            gone.extend(rd.flatten().map(|e| e.path()).filter(|p| {
                                p.file_name().is_some_and(|n| crate::archive::in_set(&n.to_string_lossy(), set))
                            }));
                        }
                        gone.sort();
                        gone.dedup();
                        for f in gone {
                            let _ = std::fs::remove_file(f);
                        }
                        line += " — archive deleted";
                    }
                    notify("Download Craft — extracted", &shown);
                    line
                }
                Err(e) => {
                    if into_folder {
                        // Only an empty folder this run created goes away.
                        let _ = std::fs::remove_dir(&dest);
                    }
                    notify("Download Craft — could not extract", &format!("{shown}: {e}"));
                    format!("Could not extract {shown}: {e}")
                }
            };
            let _ = tx.send(line);
        });
    }

    /// Runs the configured end-of-queue action once everything drained.
    /// Only actively-workable items block it (Queued/Downloading). Paused
    /// or failed leftovers no longer veto silently — they get one log line
    /// so the user knows why the action still fired.
    pub(crate) fn maybe_finish_action(&mut self) {
        if !self.had_active || !self.queue_running {
            return;
        }
        if !self.tasks.is_empty() {
            return;
        }
        let pending = self.downloads.iter().any(|d| {
            matches!(d.status, Status::Queued | Status::Downloading)
        });
        if pending {
            return;
        }
        let leftovers = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, Status::Paused | Status::Failed(_)))
            .count();
        self.queue_running = false;
        self.had_active = false;
        if leftovers > 0 {
            self.push_log(format!(
                "Queue drained with {leftovers} paused/failed item(s) left — finish action still runs."
            ));
        }
        // "Exit Download Craft": quit once the last download is done (after
        // the notice below; the tray's Exit path saves and closes cleanly).
        if self.finish_action == "exit" {
            self.push_log("Queue done \u{2014} closing Download Craft.");
            notify("Download Craft \u{2014} queue finished", "All downloads completed. Download Craft closed.");
            crate::platform::play_event("queue_done");
            self.save_queue();
            crate::tray::request_quit();
            return;
        }
        #[cfg(windows)]
        match self.finish_action.as_str() {
            "shutdown" => {
                self.push_log("Queue done — shutting down.");
                let mut c = std::process::Command::new("shutdown");
                c.args(["/s", "/t", "15", "/c", "Download Craft: downloads finished"]);
                quiet(&mut c);
                crate::platform::start_program(c, "the shutdown");
            }
            "sleep" => {
                self.push_log("Queue done — sleeping.");
                let mut c = std::process::Command::new("rundll32.exe");
                c.args(["powrprof.dll,SetSuspendState", "0,1,0"]);
                crate::platform::start_program(c, "sleep");
            }
            "hibernate" => {
                self.push_log("Queue done — hibernating.");
                let mut c = std::process::Command::new("shutdown");
                c.args(["/h"]);
                quiet(&mut c);
                crate::platform::start_program(c, "the shutdown");
            }
            _ => {
                self.push_log("Queue finished.");
            }
        }
        #[cfg(not(windows))]
        if self.finish_action != "nothing" && !self.finish_action.is_empty() {
            match crate::platform::power(&self.finish_action) {
                Ok(())=>self.push_log(format!("Queue done — {} requested.",self.finish_action)),
                Err(e)=>self.push_log(format!("Queue finished; power action was not completed: {e}")),
            }
        }
        notify("Download Craft — queue finished", "All downloads completed.");
        crate::platform::play_event("queue_done");
        self.save_queue();
    }

    pub(crate) fn check_scheduler(&mut self) {
        // While anything downloads, the computer does not fall asleep (the
        // display may still turn off): a queue that woke it, or a long night
        // download, runs to the end.
        let busy = !self.tasks.is_empty();
        if busy != self.awake_on {
            crate::platform::keep_system_awake(busy);
            self.awake_on = busy;
        }
        if !self.scheduler_enabled {
            if self.sched_armed_for.take().is_some() {
                crate::platform::cancel_wake_timer();
            }
            return;
        }
        let Some((h, m)) = parse_hhmm(&self.scheduler_time) else { return };
        let now = chrono::Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let Some(at) = now
            .date_naive()
            .and_hms_opt(h, m, 0)
            .and_then(|t| t.and_local_timezone(chrono::Local).earliest())
        else {
            return;
        };
        // A new day: the scheduler may start the queue again.
        if self.scheduler_started && !self.scheduler_day.is_empty() && self.scheduler_day != today {
            self.scheduler_started = false;
        }
        // Started at its time, or up to 10 minutes after (the computer may
        // be waking up, or the app was busy that minute), once a day.
        if !self.scheduler_started && now >= at && now < at + chrono::Duration::minutes(10) && self.scheduler_day != today {
            self.scheduler_started = true;
            self.scheduler_day = today;
            self.start_queue();
            self.push_log("Scheduler: queue started.");
        }
        // Wake the computer a minute before the next start.
        if self.scheduler_wake {
            let next = if now < at { at } else { at + chrono::Duration::days(1) };
            let wake = (next - chrono::Duration::minutes(1)).timestamp();
            if self.sched_armed_for != Some(wake) {
                match crate::platform::arm_wake_timer(wake) {
                    Ok(()) => self.push_log(format!("Scheduler: the computer wakes at {} to start the queue.", (next - chrono::Duration::minutes(1)).format("%H:%M"))),
                    Err(e) => self.push_log(format!("Scheduler: could not set the wake-up ({e}).")),
                }
                self.sched_armed_for = Some(wake);
            }
        } else if self.sched_armed_for.take().is_some() {
            crate::platform::cancel_wake_timer();
        }
    }

    /// Import URLs queued by the browser extension's native host.
    /// Unlike auto-starting, the first new item opens the Add-download
    /// dialog prefilled (IDM-style), so the user confirms folder/quality.
    /// Returns true when the window should be brought to the front.
    /// Leftover items stay in the inbox for later polls.
    pub(crate) fn poll_inbox(&mut self) -> bool {
        for line in crate::platform::failed_starts() {
            self.push_log(line);
        }
        const MAX_INBOX: usize = 200;
        const CONFIRM_GRACE_SECS: i64 = 10;
        let opened_at = app_opened_at();
        let path = match crate::native_host::inbox_path() {
            Some(p) => p,
            None => return false,
        };
        if !crate::pulse::there("native_inbox.json") {
            return false;
        }
        let _guard = crate::model::fs_lock("inbox");
        if !_guard.owned() { return false; }
        let data = match std::fs::read_to_string(&path) {
            Ok(d) => d,
            Err(_) => return false,
        };
        // Never destroy the inbox on parse failure (disk-full truncation,
        // foreign bytes) — leave it for the next poll/owner.
        let items: Vec<crate::native_host::InboxItem> = match serde_json::from_str(&data) {
            Ok(v) => v,
            Err(_) => return false,
        };
        if items.is_empty() {
            let _ = std::fs::remove_file(&path);
            return false;
        }
        // Standalone Download File Info dialogs (spawned per capture, IDM
        // style) claim their inbox entry on open. Entries younger than
        // CONFIRM_GRACE_SECS are left alone so the dialog wins the race;
        // only entries it never claimed (crashed spawn, old version) fall
        // through to this in-canvas prompt.
        let now_ts = chrono::Local::now().timestamp();
        let age_secs = |rfc: &str| -> i64 {
            chrono::DateTime::parse_from_rfc3339(rfc)
                .map(|dt| now_ts - dt.timestamp())
                .unwrap_or(i64::MAX)
        };
        // A row waiting for a fresh link takes the newest capture at once.
        if let Some(w) = crate::model::refresh_wait() {
            let mut items = items;
            items.sort_by(|a, b| b.received_at.cmp(&a.received_at));
            let fresh = items.remove(0);
            if items.is_empty() {
                let _ = std::fs::remove_file(&path);
            } else if let Ok(json) = serde_json::to_string_pretty(&items) {
                Self::atomic_write(&path, json.as_bytes());
            }
            drop(_guard);
            self.apply_refreshed_link(w.id, fresh);
            return false;
        }
        // Captures sent while the app was closed are dropped, not prompted
        // one after another (or started) the moment it opens: the capture
        // dialog already told the user the app was not running.
        let before = items.len();
        let items: Vec<crate::native_host::InboxItem> = items
            .into_iter()
            .filter(|i| {
                chrono::DateTime::parse_from_rfc3339(&i.received_at)
                    .map(|dt| dt.timestamp() >= opened_at)
                    .unwrap_or(false)
            })
            .collect();
        if items.len() < before {
            self.push_log(format!(
                "Ignored {} browser capture(s) sent while Download Craft was closed.",
                before - items.len()
            ));
        }
        let mut keep: Vec<crate::native_host::InboxItem> = Vec::new();
        let mut next: Option<crate::native_host::InboxItem> = None;
        // Already queued = same URL at the same quality (another quality of
        // one page is a new download).
        let queued = |i: &crate::native_host::InboxItem, downloads: &[DownloadItem]| {
            let q = i.quality.as_deref().unwrap_or("");
            downloads.iter().any(|d| d.url == i.url && crate::model::same_quality(&d.quality_pref, q))
        };
        for i in items.into_iter() {
            if next.is_none()
                && is_download_url(&i.url)
                && !queued(&i, &self.downloads)
                && age_secs(&i.received_at) >= CONFIRM_GRACE_SECS
            {
                next = Some(i);
            } else if is_download_url(&i.url)
                && (!queued(&i, &self.downloads) || age_secs(&i.received_at) < CONFIRM_GRACE_SECS)
            {
                // Young (dialog likely opening) or a later old entry: keep.
                // A young entry for an already-queued row is kept too: it
                // carries the re-capture's fresh cookie/headers, which its
                // dialog claims to refresh a failed row.
                keep.push(i);
            }
            // Invalid URLs and old already-queued duplicates are dropped.
        }
        // Cap the inbox (newest first by received_at) so a stuck producer
        // can't grow it without bound.
        if keep.len() > MAX_INBOX {
            keep.sort_by(|a, b| b.received_at.cmp(&a.received_at));
            keep.truncate(MAX_INBOX);
        }
        let write_keep = |keep: &Vec<crate::native_host::InboxItem>| {
            if keep.is_empty() {
                let _ = std::fs::remove_file(&path);
            } else if let Ok(json) = serde_json::to_string_pretty(&keep) {
                Self::atomic_write(&path, json.as_bytes());
            }
        };
        let Some(item) = next else {
            // Nothing actionable now: keep young entries, drop the file only
            // when fully drained.
            write_keep(&keep);
            return false;
        };
        if self.show_add {
            // The user is typing in another Add dialog: keep this capture for
            // a later poll. Dropping it here lost the download outright.
            keep.insert(0, item);
            write_keep(&keep);
            return false;
        }
        write_keep(&keep);
        let url = item.url;
        self.add_page = item.page_url.clone().filter(|p| p.starts_with("http")).unwrap_or_default();
        let referer = item
            .referer
            .or_else(|| item.page_url)
            .unwrap_or_default();
        let cookie = item.cookie.unwrap_or_default();
        self.add_headers = item.headers.unwrap_or_default();
        self.add_browser = item.browser;
        if self.captured_media.len() >= 200 { self.captured_media.clear(); }
        self.captured_media.insert(url.clone(), (item.dur.unwrap_or(0), item.audio_expected));
        let size = item.size;
        let quality = item.quality;
        self.add_url = url.clone();
        self.add_file = item
            .filename
            .filter(|f| !f.trim().is_empty())
            .map(|f| crate::model::apply_rename_template(&self.rename_template, &f, &url))
            .map(|f| crate::engine::sanitize_filename(&f))
            .unwrap_or_else(|| filename_from_url(&url));
        self.add_referer = referer;
        self.add_cookie = cookie;
        self.add_checksum.clear();
                self.add_part_from.clear();
                self.add_part_to.clear();
        self.add_quality = quality.filter(|s| !s.trim().is_empty()).unwrap_or_default();
        // Browser-measured size rides along: show it without a server-side
        // re-probe (which can 403 off-session on expiring CDN links).
        match size.filter(|s| *s > 0) {
            Some(s) => {
                self.probe_size = Some(s);
                self.probe_done_for = url.clone();
            }
            None => self.probe_done_for.clear(), // force a fresh size/name probe
        }
        self.show_add = true;
        self.push_log("Browser extension sent a download — confirm in Add download.");
        true
    }

    /// Merge queue entries written by other processes (standalone Download
    /// File Info dialogs, CLI) into this window's in-memory list.
    pub(crate) fn merge_queue_from_disk(&mut self) {
        let path = match Self::queue_path() {
            Some(p) => p,
            None => return,
        };
        // Unchanged since the last merge: nothing new to take (read every
        // 2 seconds, it was the idle window's main disk work). A file as
        // old as this look is read once more later: some disks keep times
        // only to 2 seconds.
        let stamp = crate::pulse::stamp("queue.json");
        if let (Some((t, n)), Some((seen_t, seen_n, at))) = (stamp, self.queue_disk_seen) {
            let fresh = t.elapsed().map_or(true, |age| age < std::time::Duration::from_secs(60));
            if t == seen_t && n == seen_n && (!fresh || at.elapsed() < std::time::Duration::from_secs(30)) {
                return;
            }
        }
        let data = match std::fs::read_to_string(&path) {
            Ok(d) => d,
            Err(_) => return,
        };
        self.queue_disk_seen = stamp.map(|(t, n)| (t, n, Instant::now()));
        let (items, _) = Self::parse_queue_items(&data);
        for mut it in items {
            // A row we hold that another process re-queued (a dialog refreshed
            // a failed/finished row with a fresh capture, the CLI re-queued
            // it): take the disk version. Skipping it kept the stale status,
            // so its start order did nothing and our next save undid it.
            if let Some(pos) = self.downloads.iter().position(|d| d.id == it.id) {
                let local = &self.downloads[pos];
                // Only rows another process may refresh: failed, finished with
                // the file gone, or paused without a task. A row this window
                // just completed (file present) is never reverted by a disk
                // copy its own save has not overwritten yet. The file is
                // looked for only when the disk copy was re-queued: checked
                // for every finished row, a list on a sleeping or unplugged
                // drive held the window each time.
                let refreshable = || match &local.status {
                    Status::Failed(_) => true,
                    Status::Completed => !crate::model::is_there(&local.dest_path()),
                    Status::Paused => true,
                    _ => false,
                };
                let refreshed_elsewhere = matches!(it.status, Status::Queued)
                    && !self.tasks.contains_key(&it.id)
                    && refreshable();
                if refreshed_elsewhere {
                    let selected = local.selected;
                    it.speed_bps = 0.0;
                    it.selected = selected;
                    self.downloads[pos] = it;
                }
                continue;
            }
            if self.downloads.iter().any(|d| {
                d.url == it.url && crate::model::same_quality(&d.quality_pref, &it.quality_pref)
            }) {
                continue;
            }
            // Foreign entry for a file we already track (fresh capture):
            // refresh the local entry instead of a colliding duplicate — but
            // never a row with a live task (its download would be hijacked).
            if let Some(pos) =
                crate::model::find_dest_clash(&self.downloads, &it.dest_path())
                    .filter(|p| !self.tasks.contains_key(&self.downloads[*p].id))
            {
                let local = &mut self.downloads[pos];
                if local.url != it.url {
                    let old = std::mem::replace(&mut local.url, std::mem::take(&mut it.url));
                    let dp = local.dest_path();
                    local.downloaded_bytes = if crate::model::keep_or_drop_resume(&dp, &old, &local.url) {
                        crate::model::partial_bytes(&dp)
                    } else {
                        0
                    };
                }
                local.total_bytes = it.total_bytes;
                local.speed_bps = 0.0;
                local.status = Status::Queued;
                continue;
            }
            if it.status.is_active() {
                it.status = Status::Queued;
            }
            it.speed_bps = 0.0;
            it.selected = false;
            self.next_id = self.next_id.max(it.id + 1);
            self.known_ids.insert(it.id);
            self.downloads.push(it);
        }
    }

    /// Consume `%APPDATA%/download_craft/wake.json` (`{"start":[ids]}`):
    /// start IDs queued by a standalone dialog's "Start Download".
    pub(crate) fn check_wake(&mut self) {
        let path = match crate::model::config_dir() {
            Some(p) => p.join("wake.json"),
            None => return,
        };
        if !crate::pulse::there("wake.json") {
            return;
        }
        crate::pulse::taken("wake.json");
        let _guard = crate::model::fs_lock("wake");
        if !_guard.owned() { return; }
        let data = match std::fs::read_to_string(&path) {
            Ok(d) => d,
            Err(_) => return,
        };
        // A start request left from before this window opened (a dialog whose
        // app launch never came up) is dropped, not acted on now.
        let stale = std::fs::metadata(&path)
            .and_then(|m| m.modified())
            .map(|t| chrono::DateTime::<chrono::Local>::from(t).timestamp() < app_opened_at())
            .unwrap_or(false);
        let _ = std::fs::remove_file(&path); // claim first: at-most-once
        if stale {
            return;
        }
        let ids: Vec<u64> = serde_json::from_str::<serde_json::Value>(&data)
            .ok()
            .and_then(|v| v.get("start").cloned())
            .and_then(|v| serde_json::from_value(v).ok())
            .unwrap_or_default();
        if ids.is_empty() {
            return;
        }
        self.merge_queue_from_disk();
        for id in ids {
            let status = self.downloads.iter().find(|d| d.id == id).map(|d| d.status.clone());
            match status {
                Some(Status::Queued) if !self.tasks.contains_key(&id) => {
                    // A Download window's background download starts on its
                    // own; it does not set the whole queue going.
                    if !self.downloads.iter().any(|d| d.id == id && d.prefetch) {
                        self.queue_running = true;
                    }
                    self.start(id);
                }
                // A dialog that found the row Paused asks to start it: resume,
                // or its "starting it" notice promised something that never
                // happened.
                // A failed row clicked again in the browser (a YouTube link
                // that expired, a dropped connection) is retried the same way:
                // it continues from its bytes, a YouTube page re-read fresh.
                Some(Status::Paused) | Some(Status::Failed(_)) => {
                    self.queue_running = true;
                    self.resume(id);
                }
                // Already running: bring its progress window up instead of
                // nothing visibly happening — but only when per-download
                // windows are enabled. With them off the main list is the
                // only surface, and a capture must not pop a window the user
                // switched off in Settings.
                Some(Status::Downloading) => self.show_progress(id),
                _ => {}
            }
        }
    }

    pub(crate) fn matches_filter(d: &DownloadItem, filter: &str) -> bool {
        match filter {
            "All" => true,
            // Legacy names (kept for saved state compat) + FluxDown-style names.
            "Finished" | "Completed" => matches!(d.status, Status::Completed),
            "Unfinished" | "Incomplete" => !matches!(d.status, Status::Completed),
            "Failed" => matches!(d.status, Status::Failed(_)),
            "Paused" => matches!(d.status, Status::Paused),
            "Downloading" => matches!(d.status, Status::Downloading),
            "Queued" => matches!(d.status, Status::Queued),
            // Pelican's queues: "q:Main" (no queue named) or "q:<name>".
            f if f.starts_with("q:") => {
                let q = &f[2..];
                if q == "Main" { d.queue.is_empty() || d.queue == "Main" } else { d.queue == q }
            }
            // Classic's tree: a category under Unfinished or Finished (and
            // Pelican's part with a type or a queue).
            f if f.contains('/') => {
                let (st, cat) = f.split_once('/').unwrap_or((f, ""));
                Self::matches_filter(d, st) && (d.category() == cat || cat.starts_with("q:") && Self::matches_filter(d, cat))
            }
            cat => d.category() == cat,
        }
    }

    pub(crate) fn visible_ids(&self) -> Vec<u64> {
        let q = self.search.trim().to_lowercase();
        // Sorted as rows, not ids: looking each id up again in every
        // comparison made a long list cost seconds of CPU per minute.
        let mut rows: Vec<&DownloadItem> = self
            .downloads
            .iter()
            .filter(|d| !d.prefetch)
            .filter(|d| Self::matches_filter(d, &self.filter))
            .filter(|d| q.is_empty() || d.filename.to_lowercase().contains(&q))
            .collect();
        let asc = self.sort_asc;
        let col = self.sort_col;
        rows.sort_by(|da, db| {
            let ord = match col {
                SortCol::Name => da.filename.to_lowercase().cmp(&db.filename.to_lowercase()),
                SortCol::Size => da.total_bytes.cmp(&db.total_bytes),
                SortCol::Status => format!("{:?}", da.status).cmp(&format!("{:?}", db.status)),
                SortCol::Speed => da.speed_bps.partial_cmp(&db.speed_bps).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Eta => da.downloaded_bytes.cmp(&db.downloaded_bytes),
                SortCol::Date => da.created_at.cmp(&db.created_at),
                SortCol::Folder => da.save_dir.to_lowercase().cmp(&db.save_dir.to_lowercase()),
                SortCol::AvgSpeed => da.avg_bps.partial_cmp(&db.avg_bps).unwrap_or(std::cmp::Ordering::Equal),
                SortCol::Took => da.took_secs.cmp(&db.took_secs),
            };
            if asc { ord } else { ord.reverse() }
        });
        rows.into_iter().map(|d| d.id).collect()
    }
}
