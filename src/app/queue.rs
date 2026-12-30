//! The download list: adding, saving and loading it, starting, pausing and ordering downloads, and queues.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// Queue one URL programmatically (used by inbox + import).
    /// Returns true when the URL was newly queued or an existing same-file
    /// entry was refreshed (P4 grab-all counts on this).
    pub(crate) fn queue_url(&mut self, url: String, filename: Option<String>, autostart: bool, size: Option<u64>) -> bool {
        if !is_download_url(&url) {
            return false;
        }
        let media = self.captured_media.get(&url).copied().unwrap_or_default();
        // Same URL already tracked. A live row is left alone; a dead row
        // (failed, or finished with its file gone) is refreshed so a
        // re-capture is never silently dropped.
        if let Some(pos) = self.downloads.iter().position(|d| d.url == url) {
            let dead = match &self.downloads[pos].status {
                Status::Failed(_) => true,
                Status::Completed => !crate::model::is_there(&self.downloads[pos].dest_path()),
                _ => false,
            };
            if !dead {
                return false;
            }
            let id = self.downloads[pos].id;
            let fname = self.downloads[pos].filename.clone();
            if let Some(s) = size.filter(|s| *s > 0) {
                self.downloads[pos].total_bytes = Some(s);
            }
            self.downloads[pos].duration_secs = media.0;
            self.downloads[pos].expects_audio = media.1;
            // A failed download continues from what it has (same link, same
            // file); a finished one whose file is gone starts again.
            let dp = self.downloads[pos].dest_path();
            let failed = matches!(self.downloads[pos].status, Status::Failed(_));
            self.downloads[pos].downloaded_bytes =
                if failed && crate::engine::has_partial(&dp) { crate::model::partial_bytes(&dp) } else {
                    crate::model::drop_resume_state(&dp);
                    0
                };
            self.downloads[pos].speed_bps = 0.0;
            self.downloads[pos].status = Status::Queued;
            self.push_log(format!("Re-queued: {fname}"));
            if autostart {
                self.start(id);
            }
            self.save_queue();
            return true;
        }
        let fname = filename
            .filter(|f| !f.trim().is_empty())
            .unwrap_or_else(|| filename_from_url(&url));
        let mut fname = crate::model::apply_rename_template(&self.rename_template, &fname, &url);
        let dir = self.save_dir_for(&fname);
        let mut dest = std::path::Path::new(&dir).join(&fname);
        // A row that is running or paused keeps its download: a different
        // link that wants the same file name gets a numbered name instead.
        // Taking it over swapped the URL and deleted partial files mid-transfer.
        if let Some(pos) = crate::model::find_dest_clash(&self.downloads, &dest) {
            let busy = self.tasks.contains_key(&self.downloads[pos].id)
                || matches!(self.downloads[pos].status, Status::Downloading | Status::Paused);
            if busy && self.downloads[pos].url != url {
                let free = crate::model::conflict_free_dest(&dest);
                let taken = |p: &std::path::Path| self.downloads.iter().any(|d| d.dest_path() == p);
                let mut n = 1;
                let mut cand = free;
                while taken(&cand) && n < 1000 {
                    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
                    let ext = dest.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
                    cand = std::path::Path::new(&dir).join(format!("{stem} ({n}){ext}"));
                    n += 1;
                }
                if let Some(name) = cand.file_name() {
                    fname = name.to_string_lossy().to_string();
                }
                dest = cand;
            }
        }
        // Same file, fresh URL (re-capture): refresh in place instead of a
        // colliding duplicate (two tasks on one dest fail loudly and can
        // corrupt resume state across different URLs).
        if let Some(pos) = crate::model::find_dest_clash(&self.downloads, &dest) {
            let id = self.downloads[pos].id;
            if self.downloads[pos].url != url {
                let old = std::mem::replace(&mut self.downloads[pos].url, url);
                self.downloads[pos].downloaded_bytes =
                    if crate::model::keep_or_drop_resume(&dest, &old, &self.downloads[pos].url) {
                        crate::model::partial_bytes(&dest)
                    } else {
                        0
                    };
            }
            self.downloads[pos].duration_secs = media.0;
            self.downloads[pos].expects_audio = media.1;
            self.downloads[pos].total_bytes = size.filter(|s| *s > 0);
            self.downloads[pos].speed_bps = 0.0;
            self.downloads[pos].status = Status::Queued;
            self.push_log(format!("Refreshed link: {fname}"));
            if autostart {
                self.start(id);
            }
            self.save_queue();
            return true;
        }
        let mut item = DownloadItem::new(
            0,
            url,
            fname,
            dir,
            self.connections_default,
        );
        // Browser-measured size survives queueing (see confirm::commit).
        item.total_bytes = size.filter(|s| *s > 0);
        item.duration_secs = media.0;
        item.expects_audio = media.1;
        if !self.persist_new_item(&mut item) { return false; }
        let id=item.id;
        self.downloads.retain(|d|d.id!=id);
        self.downloads.push(item);
        if autostart {
            self.start(id);
        }
        self.save_queue();
        true
    }

    pub(crate) fn import_list(&mut self) {
        let file = rfd::FileDialog::new()
            .add_filter("URL lists and IDM exports", &["txt", "list", "urls", "ef2"])
            .set_title("Import URL list")
            .pick_file();
        let Some(path) = file else { return };
        let Ok(data) = std::fs::read_to_string(&path) else {
            self.push_log("Import failed: could not read that file.");
            return;
        };
        let mut n = 0;
        for l in crate::model::parse_url_list(&data) {
            if self.downloads.iter().any(|d| d.url == l.url) {
                continue;
            }
            let name = (!l.filename.is_empty()).then(|| l.filename.clone());
            if self.queue_url(l.url.clone(), name, false, None) {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.url == l.url) {
                    d.referer = l.referer.clone();
                    d.cookie = l.cookie.clone();
                }
                n += 1;
            }
        }
        if n > 0 {
            self.queue_running = true;
            self.fill_next();
        }
        self.push_log(format!("Imported {n} URL(s) from list."));    }

    pub(crate) fn export_list(&mut self) {
        let file = rfd::FileDialog::new()
            .add_filter("Text", &["txt"])
            .set_file_name("download_craft_urls.txt")
            .set_title("Export URL list")
            .save_file();
        let Some(path) = file else { return };
        let body: String = self
            .downloads
            .iter()
            .map(|d| d.url.clone())
            .collect::<Vec<_>>()
            .join("\n");
        match std::fs::write(&path, body) {
            Ok(()) => self.push_log(format!("Exported to {}.", path.display())),
            Err(e) => self.push_log(format!("Export failed: {e}")),
        }
    }

    /// Atomically write `data` to `path` (temp + rename).
    pub(crate) fn atomic_write(path: &std::path::Path, data: &[u8]) {
        let _ = crate::model::atomic_write(path, data);
    }

    pub(crate) fn save_queue(&mut self) {
        let _guard = crate::model::fs_lock("queue");
        if !_guard.owned() { return; }
        let Some(path) = Self::queue_path() else {
            return;
        };
        let mut items = self.downloads.clone();
        for it in &mut items {
            it.speed_bps = 0.0;
            if matches!(it.status, Status::Completed) {
                it.cookie.clear();
                it.extra_headers.clear();
            }
        }
        // Union with foreign additions made since our last sync (confirm /
        // basket / CLI). Our own deletions stay deleted: ids we have ever
        // seen but no longer hold are dropped, unknown ids are merged in.
        if let Ok(data) = std::fs::read_to_string(&path) {
            if let Ok(disk) = serde_json::from_str::<Vec<DownloadItem>>(data.trim_start_matches('\u{feff}')) {
                for it in disk {
                    // Same row = same id, or same URL at the same quality: one
                    // page queued at 1080p and 720p is two downloads.
                    if items.iter().any(|d| {
                        d.id == it.id
                            || (d.url == it.url
                                && crate::model::same_quality(&d.quality_pref, &it.quality_pref))
                    }) {
                        continue;
                    }
                    if self.known_ids.contains(&it.id) {
                        continue; // deleted here; do not resurrect
                    }
                    let mut it = it;
                    it.speed_bps = 0.0;
                    it.selected = false;
                    items.push(it);
                }
            }
        }
        for it in &items {
            self.known_ids.insert(it.id);
        }
        if let Some(m) = items.iter().map(|d| d.id).max() {
            self.next_id = self.next_id.max(m + 1);
        }
        if let Ok(json) = serde_json::to_string_pretty(&items) {
            Self::atomic_write(&path, json.as_bytes());
        }
    }

    /// Assign an id AND persist the row under one lock. Reserving only the id
    /// allowed a dialog to allocate the same id before our next queue save.
    pub(crate) fn persist_new_item(&mut self, item: &mut DownloadItem) -> bool {
        let mut queued=item.clone();
        match crate::model::append_to_queue(&mut queued) {
            crate::model::AppendResult::Added(id) => {
                item.id=id;
                self.next_id=self.next_id.max(id+1);
                self.known_ids.insert(id);
                true
            }
            crate::model::AppendResult::AlreadyQueued(id) => {
                self.push_log(format!("Already queued as #{id}."));false
            }
            crate::model::AppendResult::Error(e) => { self.push_log(format!("Could not queue download: {e}"));false }
        }
    }

    /// Parse queue items tolerantly: one bad entry (schema drift, partial
    /// write) must not nuke the whole queue. Returns (good, had_bad).
    pub(crate) fn parse_queue_items(data: &str) -> (Vec<DownloadItem>, bool) {
        // A BOM (Notepad/PowerShell saves) made the whole queue unreadable:
        // it loaded empty and the next save wrote "[]" over it.
        let data = data.trim_start_matches('\u{feff}');
        if data.trim().is_empty() {
            return (Vec::new(), false);
        }
        if let Ok(items) = serde_json::from_str::<Vec<DownloadItem>>(data) {
            return (items, false);
        }
        let mut good = Vec::new();
        let mut bad = false;
        if let Ok(arr) = serde_json::from_str::<Vec<serde_json::Value>>(data) {
            for v in arr {
                match serde_json::from_value::<DownloadItem>(v) {
                    Ok(it) => good.push(it),
                    Err(_) => bad = true,
                }
            }
        } else {
            bad = true;
        }
        (good, bad)
    }

    pub(crate) fn quarantine_queue_file(data: &str) {
        if let Some(dir) = crate::model::config_dir() {
            let name = format!("queue.corrupt-{}.json", chrono::Local::now().format("%Y%m%d-%H%M%S"));
            let _ = std::fs::write(dir.join(name), data);
        }
    }

    pub(crate) fn load_queue(&mut self) {
        if let Some(path) = Self::queue_path() {
            if let Ok(data) = std::fs::read_to_string(path) {
                let (items, had_bad) = Self::parse_queue_items(&data);
                if had_bad {
                    Self::quarantine_queue_file(&data);
                    self.push_log("Queue file had unreadable entries — kept the good ones, quarantined the rest.");
                }
                for mut it in items {
                        // A background download whose Download window is gone
                        // (closed with the app, or a crash): nobody asked for it.
                        if it.prefetch {
                            Self::discard_files(&it);
                            continue;
                        }
                        if it.status.is_active() {
                            it.status = Status::Queued;
                        }
                        // drop phantom sizes from failed zero-byte transfers
                        if it.downloaded_bytes == 0 {
                            it.total_bytes = None;
                        }
                        // past zero-byte "completions" with no file were phantom successes
                        if matches!(it.status, Status::Completed)
                            && it.downloaded_bytes == 0
                            && !it.dest_path().exists()
                        {
                            it.status =
                                Status::Failed("empty result — resume to retry".into());
                        }
                        it.speed_bps = 0.0;
                        it.selected = false;
                        self.next_id = self.next_id.max(it.id + 1);
                        self.known_ids.insert(it.id);
                        self.downloads.push(it);
                    }
                    self.push_log(format!("Loaded {} item(s).", self.downloads.len()));
                }
            }
        }

    /// Another download writes to this row's file right now: this one takes
    /// the next free name ("film (1).mp4"). Two writing one file spoil it.
    fn own_name(&mut self, idx: usize) {
        let row = &self.downloads[idx];
        if crate::torrent::is_torrent(&row.url) || row.filename.trim().is_empty() {
            return;
        }
        let (id, dest) = (row.id, row.dest_path());
        let key = crate::engine::path_key(&dest);
        let busy = self.downloads.iter().any(|d| d.id != id && self.tasks.contains_key(&d.id) && crate::engine::path_key(&d.dest_path()) == key);
        if !busy {
            return;
        }
        let taken: Vec<std::path::PathBuf> = self.downloads.iter().map(|d| crate::engine::path_key(&d.dest_path())).collect();
        let Some(name) = crate::model::next_free_name(&dest, |p| p.exists() || taken.contains(&crate::engine::path_key(p))) else { return };
        self.push_log(format!("{} is being downloaded already: this one is saved as {name}.", self.downloads[idx].filename));
        let row = &mut self.downloads[idx];
        row.filename = name;
        row.downloaded_bytes = 0;
        self.save_queue();
    }

    pub(crate) fn start(&mut self, id: u64) {
        let idx = match self.downloads.iter().position(|d| d.id == id) {
            Some(i) => i,
            None => return,
        };
        if self.tasks.contains_key(&id) {
            return;
        }
        // IDM-style: a download that begins gets its own progress window, no
        // matter which path started it (Add dialog, capture popup, Redownload,
        // Resume, Start Queue, retry-all). The window claims a per-download
        // slot, so a start while one is already open never stacks duplicates,
        // while a window the user closed comes straight back on Retry. Users
        // who prefer only the main list turn this off in Settings; the row's
        // Show download window still opens one by hand.
        // A background download for an open Download window gets its window
        // when Start is pressed (see `adopt_prefetch`).
        self.downloads[idx].retry_at = 0;
        if self.progress_windows && !self.downloads[idx].prefetch && !self.quiet_start {
            if let Err(e) = Self::spawn_progress(id) {
                self.push_log(format!("Could not open the progress window for #{id}: {e}"));
            }
        }
        #[cfg(target_os = "android")]
        self.keep_near(idx);
        // The live limit is the task's only cap: make it current first.
        self.refresh_speed_limit();
        self.own_name(idx);
        let item = self.downloads[idx].clone();
        crate::engine::note_started(&item.dest_path());
        let shared = Arc::new(SharedState::new());
        if let Some(t) = item.total_bytes {
            shared.total.store(t, Ordering::SeqCst);
            shared.has_total.store(true, Ordering::SeqCst);
        }
        shared
            .downloaded
            .store(item.downloaded_bytes, Ordering::SeqCst);
        // Settings → Site rules: this site's own way of downloading.
        let rule = crate::model::site_rule(&item.url).unwrap_or_default();
        let limit_kbps = if item.limit_kbps == 0 { rule.limit_kbps } else { item.limit_kbps };
        shared.limit_bps.store(limit_kbps * 1024, Ordering::SeqCst);
        let url = item.url.clone();
        let dest = item.dest_path();
        // Options -> Connection -> Exceptions: a server's own number.
        let conns = if rule.connections > 0 {
            rule.connections.clamp(1, 32)
        } else {
            crate::model::conn_exception(&url).unwrap_or(item.connections)
        };
        if !rule.host.is_empty() {
            crate::engine::job_log_pub(&item.id.to_string(), format!("site rule: {}", rule.host));
        }
        let opts = EngineOpts {
            // The global limit is applied live through `global_limit` (see
            // refresh_speed_limit), not frozen into the task at start.
            speed_limit_bps: 0,
            timeout_secs: item.eff_timeout(self.timeout_secs),
            max_retries: item.eff_retries(self.max_retries),
            user_agent: if !rule.user_agent.trim().is_empty() {
                rule.user_agent.trim().to_string()
            } else if let Some(own) = item.own_agent() {
                own.to_string()
            } else if self.user_agent.trim().is_empty() {
                format!("download_craft/{}", crate::model::APP_VERSION)
            } else {
                self.user_agent.clone()
            },
            referer: if item.referer.trim().is_empty() { rule.referer.trim().to_string() } else { item.referer.clone() },
            cookie: item.cookie.clone(),
            captured_headers: crate::engine::CapturedHeaders::for_url(&item.url, &item.extra_headers).with_rule_headers(&item.url, rule.header_pairs()),
            username: item.username.clone(),
            password: item.password.clone(),
            proxy_url: match (item.proxy.trim(), rule.proxy.trim()) {
                ("", "") => self.proxy_url.clone(),
                ("", p) | (p, _) => p.to_string(),
            },
            // A background download keeps the name its Download window shows,
            // so Start can reveal it as it is (a rename would move its file).
            allow_rename: !item.prefetch,
            expected_sha256: item.checksum_sha256.clone(),
            expected_duration_secs: item.duration_secs,
            require_audio: item.expects_audio || !item.pair_url.is_empty(),
            overwrite_existing: item.overwrite_existing,
            quality_pref: item.quality_pref.clone(),
            global_limit: Some(self.speed_limit_live.clone()),
            own_limit: Some(shared.limit_bps.clone()),
            per_host_conns: self.per_host_conns,
            browser: item.browser.clone(),
            ytdlp_visitor_data: String::new(),
            page_origin: String::new(),
            log_key: item.id.to_string(),
            mirrors: item.mirrors.clone(),
            http2: false,
            any_ip: false,
            bind_to: None,
            impersonate: false,
            ytdlp_user_agent: String::new(),
            digest: Default::default(),
            extras: Default::default(),
            video_id: String::new(),
            ignore_certs: rule.ignore_certs,
            part: None,
        };
        let shared2 = shared.clone();
        // Adaptive pairs (video-only + audio) merge via ffmpeg on completion.
        let pair = if item.pair_url.starts_with("http") {
            Some(item.pair_url.clone())
        } else {
            None
        };
        let handle = self.rt.spawn(async move {
            let r = match pair {
                Some(a) => {
                    let (d, s, log) = (dest.clone(), shared2.clone(), opts.log_key.clone());
                    let job = crate::engine::download_adaptive(url, Some(a), dest, conns, opts, shared2.clone());
                    crate::engine::space::with_room(d, s, log, job).await
                }
                None => download(url, dest, conns, opts, shared2.clone()).await,
            };
            if let Err(e) = r {
                shared2.set_error(format!("{e:#}"));
                eprintln!("download failed: {e:#}");
            } else {
                shared2.succeeded.store(true, Ordering::SeqCst);
            }
        });
        self.tasks.insert(
            id,
            ActiveTask {
                shared,
                handle,
                last_sample: Instant::now(),
                last_bytes: self.downloads[idx].downloaded_bytes,
                began: Instant::now(),
                began_bytes: self.downloads[idx].downloaded_bytes,
            },
        );
        self.downloads[idx].status = Status::Downloading;
        self.downloads[idx].speed_bps = 0.0;
        self.had_active = true;
        if item.prefetch {
            self.push_log(format!("Preparing in the background: {}", item.filename));
        } else {
            self.push_log(format!("Started: {}", item.filename));
        }
        self.save_queue();
    }

    /// Start pressed in a Download window whose download already runs here
    /// out of sight: show it, as it is (same connections, same progress). A
    /// new name or folder from the dialog moves what is already downloaded
    /// and continues under it. `start` false: Download later (paused).
    pub(crate) fn adopt_prefetch(&mut self, id: u64, filename: Option<String>, dir: Option<String>, description: Option<String>, start: bool) {
        self.merge_queue_from_disk();
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id && d.prefetch) else { return };
        d.prefetch = false;
        if let Some(t) = description {
            d.description = t;
        }
        let old = d.dest_path();
        let mut moved = d.clone();
        // A torrent names its files from its own metadata: the dialog's name
        // (a magnet's dn=) is not a rename, or the transfer would restart.
        if let Some(f) = filename.filter(|f| !f.trim().is_empty() && !crate::torrent::is_torrent(&moved.url)) {
            moved.filename = crate::engine::sanitize_filename(f.trim());
        }
        if let Some(dir) = dir.filter(|x| !x.trim().is_empty()) {
            moved.save_dir = dir;
        }
        // Never onto the file another download writes right now.
        let key = crate::engine::path_key(&moved.dest_path());
        let taken = self.downloads.iter().any(|o| o.id != id && self.tasks.contains_key(&o.id) && crate::engine::path_key(&o.dest_path()) == key);
        if taken {
            moved.filename = self.downloads.iter().find(|d| d.id == id).map(|d| d.filename.clone()).unwrap_or(moved.filename);
        }
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        let new = moved.dest_path();
        let status = d.status.clone();
        let running = self.tasks.contains_key(&id);
        if new != old {
            // Another name or folder: let the transfer save its place, move
            // its data (or the finished file), and go on from there.
            if running {
                if let Some(t) = self.tasks.remove(&id) {
                    crate::engine::stop_for_handover(&t.shared, &t.handle, std::time::Duration::from_secs(3));
                }
            }
            if let Some(dir) = new.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            // Another drive: a "move" is a copy of the whole file (a partial
            // is reserved at full size), which took this window 20 s for a
            // 2 GB file (#46). It happens on its own thread; the row waits
            // Paused and is asked to start once the data is in place.
            let far = !same_drive(&old, &new);
            if far {
                let completed = matches!(status, Status::Completed);
                let (from, to) = (old.clone(), new.clone());
                let go = running && start;
                crate::threads::go(move || {
                    if completed {
                        if std::fs::rename(&from, &to).is_err() && std::fs::copy(&from, &to).is_ok() {
                            let _ = std::fs::remove_file(&from);
                        }
                    } else {
                        crate::engine::move_partial(&from, &to);
                    }
                    if go {
                        crate::confirm::request_start(&[id]);
                    }
                });
                self.push_log(format!("Moving what was already downloaded to {} (another drive); it continues there.", moved.save_dir));
            } else if matches!(status, Status::Completed) {
                let _ = std::fs::rename(&old, &new);
            } else {
                crate::engine::move_partial(&old, &new);
            }
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.filename = moved.filename.clone();
                d.save_dir = moved.save_dir.clone();
                if running {
                    d.status = if far { Status::Paused } else { Status::Queued };
                }
            }
            if running && start && !far {
                self.start(id);
            }
            if far {
                self.save_queue();
                return;
            }
        } else if running && self.progress_windows && start {
            // The common case: nothing changes but that it is shown.
            let _ = Self::spawn_progress(id);
        }
        let name = self.downloads.iter().find(|d| d.id == id).map(|d| (d.filename.clone(), d.dest_path()));
        match self.downloads.iter().find(|d| d.id == id).map(|d| d.status.clone()) {
            // Finished while the dialog was open: it is simply done.
            Some(Status::Completed) => {
                if let Some((n, path)) = name {
                    self.on_download_finished_quiet(&n, &path, self.show_complete);
                    if self.show_complete {
                        Self::spawn_complete(id);
                    }
                    self.push_log(format!("Finished: {n}"));
                }
            }
            Some(Status::Failed(_)) | Some(Status::Paused) | Some(Status::Queued) if start && !self.tasks.contains_key(&id) => {
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                    d.status = Status::Queued;
                }
                self.start(id);
            }
            _ => {
                if let Some((n, _)) = name {
                    self.push_log(format!("Started: {n}"));
                }
            }
        }
        if !start {
            self.pause(id);
        }
        self.save_queue();
    }

    /// Cancel in a Download window whose download runs here out of sight:
    /// stop it and delete everything it wrote.
    pub(crate) fn discard_prefetch(&mut self, id: u64) {
        self.merge_queue_from_disk();
        let Some(item) = self.downloads.iter().find(|d| d.id == id && d.prefetch).cloned() else { return };
        if let Some(t) = self.tasks.remove(&id) {
            crate::engine::stop_for_handover(&t.shared, &t.handle, std::time::Duration::from_millis(1500));
        }
        if !self.file_is_anothers(id) {
            Self::discard_files(&item);
        }
        self.downloads.retain(|d| d.id != id);
        self.phases.remove(&id);
        self.save_queue();
    }

    /// The data of a background download nobody kept: its partial, and its
    /// file if it had finished (the user never asked for it).
    pub(crate) fn discard_files(item: &DownloadItem) {
        let dest = item.dest_path();
        crate::engine::remove_partial(&dest);
        crate::model::drop_resume_state(&dest);
        if dest.is_dir() {
            // A torrent of several files: its own folder, never anything wider.
            let own = crate::torrent::is_torrent(&item.url)
                && !item.filename.trim().is_empty()
                && dest.file_name().is_some_and(|n| n.to_string_lossy() == item.filename)
                && dest != std::path::Path::new(&item.save_dir);
            if own {
                let dir = dest.clone();
                crate::threads::go(move || {
                    for _ in 0..40 {
                        if std::fs::remove_dir_all(&dir).is_ok() || !dir.exists() {
                            return;
                        }
                        std::thread::sleep(std::time::Duration::from_millis(250));
                    }
                });
            }
        } else if dest.is_file() && (matches!(item.status, Status::Completed) || crate::torrent::is_torrent(&item.url)) {
            // A finished file, or what a torrent wrote in place.
            let _ = std::fs::remove_file(&dest);
        }
    }

    /// Start queued items while under the concurrent limit.
    /// Failed items are NOT picked up here: retrying them in a hot loop
    /// spams failures forever (a failed YouTube bot-check would log
    /// endlessly). The user retries explicitly via Resume/Retry or
    /// Tasks → Retry all failed.
    /// The queue a row runs in: its named queue when that still exists, else
    /// Main ("").
    pub(crate) fn queue_of(&self, d: &DownloadItem) -> String {
        if !d.queue.is_empty() && self.queues.iter().any(|q| q.name == d.queue) {
            d.queue.clone()
        } else {
            String::new()
        }
    }

    pub(crate) fn fill_next(&mut self) {
        let mut runs: Vec<(String, usize)> = Vec::new();
        if self.queue_running {
            runs.push((String::new(), self.max_concurrent.max(1)));
        }
        for q in &self.queues {
            if q.running {
                runs.push((q.name.clone(), q.max.max(1)));
            }
        }
        for (name, cap) in runs {
            self.fill_queue(&name, cap);
        }
    }

    pub(crate) fn fill_queue(&mut self, queue: &str, cap: usize) {
        loop {
            let active = self
                .tasks
                .keys()
                .filter(|id| self.downloads.iter().any(|d| d.id == **id && self.queue_of(d) == queue))
                .count();
            if active >= cap {
                return;
            }
            let next = self
                .downloads
                .iter()
                .filter(|d| matches!(d.status, Status::Queued))
                .filter(|d| self.queue_of(d) == queue)
                // A Queued row whose task still runs (a refresh re-queued it)
                // is not startable: `start` returns without changing it, and
                // picking it again looped forever and froze the window.
                .filter(|d| !self.tasks.contains_key(&d.id))
                // Queue v2: a row scheduled for later waits even when a slot
                // is free, and priority decides who goes first.
                .filter(|d| crate::model::start_at_due(&d.start_at, chrono::Local::now()))
                .max_by(|a, b| {
                    a.priority
                        .cmp(&b.priority)
                        // Same priority: oldest first (stable, predictable).
                        .then_with(|| b.created_at.cmp(&a.created_at))
                })
                .map(|d| d.id);
            match next {
                Some(id) => self.start(id),
                None => return,
            }
        }
    }

    /// Queued rows in the order the pump will start them.
    pub(crate) fn queued_order(&self) -> Vec<u64> {
        let mut rows: Vec<&DownloadItem> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, Status::Queued))
            .collect();
        rows.sort_by(|a, b| {
            b.priority
                .cmp(&a.priority)
                .then_with(|| a.created_at.cmp(&b.created_at))
        });
        rows.into_iter().map(|d| d.id).collect()
    }

    /// Move one queued row up (-1) or down (+1) among the rows of its own
    /// queue. (It used to change places with the next row of any queue, so
    /// with two queues a click could seem to do nothing.)
    pub(crate) fn move_in_queue(&mut self, id: u64, dir: i32) {
        let Some((queue, mut order)) = self.own_queue_order(id) else { return };
        let Some(pos) = order.iter().position(|x| *x == id) else { return };
        let target = pos as i32 + dir;
        if target < 0 || target as usize >= order.len() {
            return;
        }
        order.swap(pos, target as usize);
        self.set_queue_order(&queue, &order);
        self.push_log(format!("Moved #{} {} the queue.", id, if dir < 0 { "up" } else { "down" }));
    }

    /// Put a queued row in front of `before` (`None`: last) in its queue.
    pub(crate) fn move_in_queue_before(&mut self, id: u64, before: Option<u64>) {
        let Some((queue, mut order)) = self.own_queue_order(id) else { return };
        if before == Some(id) {
            return;
        }
        order.retain(|x| *x != id);
        let at = before.and_then(|b| order.iter().position(|x| *x == b)).unwrap_or(order.len());
        order.insert(at, id);
        self.set_queue_order(&queue, &order);
        self.push_log(format!("Moved #{id} to place {} in the queue.", at + 1));
    }

    /// The queue of `id` and its waiting rows, first to start first.
    fn own_queue_order(&self, id: u64) -> Option<(String, Vec<u64>)> {
        let queue = self.queue_of(self.downloads.iter().find(|d| d.id == id)?).to_string();
        let order = self.queued_order().into_iter().filter(|i| self.downloads.iter().any(|d| d.id == *i && self.queue_of(d) == queue)).collect();
        Some((queue, order))
    }

    /// Give the waiting rows of one queue this order; the other queues' keep
    /// theirs.
    fn set_queue_order(&mut self, queue: &str, order: &[u64]) {
        let all = self.queued_order();
        let mine: Vec<bool> = all.iter().map(|i| self.downloads.iter().any(|d| d.id == *i && self.queue_of(d) == queue)).collect();
        for (i, id) in in_new_order(&all, &mine, order).into_iter().enumerate() {
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.priority = (all.len() - i) as i64;
            }
        }
        self.save_queue();
    }

    /// The selected downloads that are not finished or running, for
    /// "Download one by one", in the list's order.
    pub(crate) fn one_by_one_ids(&self) -> Vec<u64> {
        let waits = |d: &DownloadItem| {
            !matches!(d.status, Status::Completed)
                && self.tasks.get(&d.id).is_none_or(|t| t.shared.paused.load(Ordering::SeqCst) && !t.shared.live.load(Ordering::SeqCst))
        };
        self.visible_ids().into_iter().filter(|id| self.downloads.iter().any(|d| d.id == *id && d.selected && waits(d))).collect()
    }

    /// Put the selected downloads in a queue that takes one at a time, and
    /// start it. The Queues window changes their order or stops it.
    pub(crate) fn download_one_by_one(&mut self) {
        const NAME: &str = "One by one";
        let ids = self.one_by_one_ids();
        if ids.is_empty() {
            return;
        }
        let q = match self.queues.iter().position(|q| q.name == NAME) {
            Some(i) => i,
            None => {
                self.queues.push(crate::model::QueueDef { name: NAME.to_string(), max: 1, ..Default::default() });
                self.queues.len() - 1
            }
        };
        for id in &ids {
            // A paused transfer would hold the queue's only place: closed,
            // it goes on from its data when its turn comes.
            if self.tasks.contains_key(id) {
                self.cancel_task(*id);
            }
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == *id) {
                d.queue = NAME.to_string();
                d.status = Status::Queued;
                d.held = false;
            }
        }
        // After what waits in it already.
        let mut order: Vec<u64> = self.own_queue_order(ids[0]).map(|o| o.1).unwrap_or_default();
        order.retain(|i| !ids.contains(i));
        order.extend(&ids);
        self.set_queue_order(NAME, &order);
        self.queues[q].running = true;
        self.save_ui_state();
        self.push_log(format!("{} download(s) go one by one (Queues → {NAME}).", ids.len()));
        self.fill_next();
    }

    /// Drag a row of the Queues panel's list to a new place: press on the
    /// row (not its buttons), move, let go; a line shows where it lands.
    pub(crate) fn queue_drag(&mut self, ui: &egui::Ui, rows: &[(u64, egui::Rect)]) {
        let (pressed, down, released, pos) = ui.input(|i| {
            (i.pointer.primary_pressed(), i.pointer.primary_down(), i.pointer.primary_released(), i.pointer.interact_pos())
        });
        let Some(pos) = pos else { return };
        if pressed && self.qdrag.is_none() {
            // Not on the Up/Down buttons at the right end.
            if let Some((id, _)) = rows.iter().find(|(_, r)| r.contains(pos) && pos.x < r.right() - 84.0) {
                self.qdrag = Some((*id, pos));
            }
        }
        let Some((id, start)) = self.qdrag else { return };
        // Where it would land: before the row whose middle is below the pointer.
        let target = rows.iter().position(|(_, r)| pos.y < r.center().y).unwrap_or(rows.len());
        let moved = (pos.y - start.y).abs() > 4.0;
        if down && moved {
            let y = rows.get(target).map(|(_, r)| r.top()).or_else(|| rows.last().map(|(_, r)| r.bottom())).unwrap_or(pos.y);
            if let Some((_, r0)) = rows.first() {
                ui.painter().hline(r0.x_range(), y, egui::Stroke::new(2.0_f32, pl().primary));
            }
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
            ui.ctx().request_repaint();
        }
        if released || !down {
            self.qdrag = None;
            if moved {
                self.move_in_queue_to(id, target);
            }
        }
    }

    /// Put one queued row at `index` of the pump's order (0 = starts first):
    /// the whole order gets fresh priorities, top one highest.
    pub(crate) fn move_in_queue_to(&mut self, id: u64, index: usize) {
        let mut order = self.queued_order();
        let Some(from) = order.iter().position(|x| *x == id) else { return };
        let item = order.remove(from);
        let to = if index > from { index - 1 } else { index }.min(order.len());
        if to == from {
            return;
        }
        order.insert(to, item);
        let n = order.len() as i32;
        for (i, oid) in order.iter().enumerate() {
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == *oid) {
                d.priority = (n - i as i32) as i64;
            }
        }
        self.save_queue();
        self.push_log(format!("Moved #{id} to place {} in the queue.", to + 1));
    }

    pub(crate) fn pause(&mut self, id: u64) {
        if self.tasks.get(&id).map(|t|t.shared.external_helper.load(Ordering::SeqCst)).unwrap_or(false) {
            // yt-dlp has no portable suspend command. Stop its process now;
            // Resume starts a fresh helper, retaining its .part/.ytdl files.
            self.cancel_task(id);
            self.push_log(format!("Paused #{id}; Resume continues the media download from available partial files."));
            return;
        }
        if let Some(t) = self.tasks.get(&id) {
            t.shared.paused.store(true, Ordering::SeqCst);
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.status = Status::Paused;
            }
            self.push_log(format!("Paused #{id}"));
            self.save_queue();
        } else if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            // Taskless (queued) items pause directly so the button never
            // looks dead; the pump skips Paused.
            if matches!(d.status, Status::Queued) {
                d.status = Status::Paused;
                self.push_log(format!("Paused #{id}"));
                self.save_queue();
            }
        }
    }

    /// Pause pressed for this download itself: it waits until Resume, also
    /// when the queue starts.
    pub(crate) fn pause_by_hand(&mut self, id: u64) {
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.held = true;
            d.retry_at = 0;
        }
        self.pause(id);
        self.save_queue();
    }

    /// Resume all: the ones paused by hand too.
    pub(crate) fn resume_all(&mut self) {
        for d in &mut self.downloads {
            d.held = false;
        }
        self.start_queue();
    }

    pub(crate) fn resume(&mut self, id: u64) {
        // A row another process just added (aria2 RPC, `add`): read it in.
        if !self.downloads.iter().any(|d| d.id == id) {
            self.merge_queue_from_disk();
        }
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.held = false;
            (d.retry_at, d.retry_n) = (0, 0);
        }
        if let Some(t) = self.tasks.get(&id) {
            t.shared.paused.store(false, Ordering::SeqCst);
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                d.status = Status::Downloading;
            }
            // The window may have been closed while the transfer sat paused:
            // reopening is cheap and a live one is left alone by its slot.
            // Only when per-download windows are on, though: with them off,
            // Resume must not pop a window the user never asked for.
            self.show_progress(id);
            self.push_log(format!("Resumed #{id}"));
            self.save_queue();
        } else if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
            if matches!(d.status, Status::Paused | Status::Queued | Status::Failed(_)) {
                let mut lost: Option<String> = None;
                if let Some(dd) = self.downloads.iter_mut().find(|d| d.id == id) {
                    if matches!(dd.status, Status::Failed(_)) {
                        dd.status = Status::Queued;
                    }
                    // The unfinished file was deleted: its bytes are gone, so
                    // the row starts again from 0 instead of showing the old
                    // amount until the new bytes overtake it.
                    if resume_file_missing(dd) {
                        crate::engine::remove_partial(&dd.dest_path());
                        dd.downloaded_bytes = 0;
                        lost = Some(dd.filename.clone());
                    }
                }
                self.start(id);
                if let Some(name) = lost {
                    if let Some(t) = self.tasks.get(&id) {
                        t.shared.downloaded.store(0, Ordering::SeqCst);
                        t.shared.set_note(crate::i18n::t("Resume file not found — starting from the beginning"));
                    }
                    self.push_log(format!("Resume file not found for {name} — starting from the beginning."));
                }
            }
        }
    }

    pub(crate) fn cancel_task(&mut self, id: u64) {
        // A live recording has no "later": Stop means finish. Whatever was
        // written is already a playable file, so the row becomes Completed
        // instead of Paused (which would imply a resumable partial).
        let live = self
            .tasks
            .get(&id)
            .map(|t| t.shared.live.load(Ordering::SeqCst))
            .unwrap_or(false);
        let mut stopped: Option<(String, String)> = None;
        if let Some(t) = self.tasks.remove(&id) {
            t.shared.cancelled.store(true, Ordering::SeqCst);
            t.handle.abort();
        }
        // The stage label belongs to the running helper, not the row.
        self.phases.remove(&id);
        // Reflect the stop immediately (the finish handler would only get
        // here on its next poll): a cancelled transfer rests Paused with
        // its partial state kept for resume.
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            // Stopped: no speed (the last one stayed on the row and in the
            // status bar, with a time left, after a torrent was cancelled).
            d.speed_bps = 0.0;
            if !matches!(d.status, Status::Completed) {
                d.status = if live && d.downloaded_bytes > 0 {
                    Status::Completed
                } else {
                    Status::Paused
                };
            }
            if live {
                stopped = Some((
                    d.filename.clone(),
                    crate::model::format_bytes(d.downloaded_bytes),
                ));
            }
        }
        if let Some((name, size)) = stopped {
            self.push_log(format!("Live capture stopped: {name} — {size} saved"));
        }
        self.save_queue();
    }

    /// Send a row to a paired computer (`sendto::computers()[i]`).
    pub(crate) fn send_row_to(&mut self, id: u64, i: usize) {
        let Some(to) = crate::sendto::computers().get(i).cloned() else { return };
        // Stopped first, so its data on disk is complete and its journal
        // written (an abort could skip that).
        if let Some(t) = self.tasks.get(&id) {
            crate::engine::stop_for_handover(&t.shared, &t.handle, std::time::Duration::from_secs(5));
        }
        self.cancel_task(id);
        self.save_queue();
        if let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() {
            self.push_log(format!("Sending {} to {}…", d.filename, to.name));
            crate::sendto::send_in_background(d, to);
        }
    }

    pub(crate) fn remove(&mut self, id: u64) {
        self.cancel_task(id);
        self.downloads.retain(|d| d.id != id);
        self.push_log(format!("Removed #{id}"));
        self.save_queue();
    }

    /// Files dropped on the window: `.url` shortcuts and text lists. One link
    /// opens the Add dialog with it; several open the pick-and-queue window.
    pub(crate) fn take_dropped_files(&mut self, ctx: &egui::Context) {
        let mut dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
        // Windows: our own handler took them, with links from a browser.
        let ours = crate::linkdrop::take().unwrap_or_default();
        dropped.extend(ours.files);
        let mut urls: Vec<String> = ours.links;
        if dropped.is_empty() && urls.is_empty() {
            return;
        }
        for p in dropped {
            {
                // A row dragged and let go over the list again.
                if self.downloads.iter().any(|d| matches!(d.status, Status::Completed) && d.dest_path() == p) {
                    return;
                }
                // A user script: to the paired phone's browser.
                if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("js")) {
                    let name = p.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                    let small = std::fs::metadata(&p).is_ok_and(|m| m.len() < 4 * 1024 * 1024);
                    match std::fs::read_to_string(&p).ok().filter(|t| small && crate::sendto::is_user_script(t)) {
                        Some(text) => {
                            self.push_log(format!("Sending {name} to your phone's browser…"));
                            crate::sendto::send_script(name, text);
                        }
                        None => self.push_log(format!("{name} is not a user script (it has no ==UserScript== part).")),
                    }
                    return;
                }
                // A .torrent file dropped on the window downloads through
                // BitTorrent, from the file itself.
                if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("torrent")) {
                    let s = p.to_string_lossy().into_owned();
                    if !urls.contains(&s) {
                        urls.push(s);
                    }
                    continue;
                }
                for u in crate::basket::urls_from_dropped(&p) {
                    if !urls.contains(&u) {
                        urls.push(u);
                    }
                }
            }
        }
        if urls.is_empty() {
            self.push_log("Nothing to download in the dropped file (drop .torrent files, .url shortcuts or text lists of links).");
            return;
        }
        self.offer_urls(urls, "Dropped links");
    }

    /// "Add torrent": a magnet link on the clipboard opens the Add
    /// dialog with it; otherwise pick .torrent files (one opens the Add
    /// dialog, several the pick-and-queue window).
    pub(crate) fn add_torrent(&mut self) {
        let clip = arboard::Clipboard::new().ok().and_then(|mut c| c.get_text().ok()).map(|t| t.trim().to_string()).unwrap_or_default();
        if clip.len() > 8 && clip.get(..8).is_some_and(|p| p.eq_ignore_ascii_case("magnet:?")) {
            self.offer_urls(vec![clip], "Torrents");
            return;
        }
        let Some(files) = rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).set_title("Add torrent").pick_files() else { return };
        let urls: Vec<String> = files.iter().map(|p| p.to_string_lossy().into_owned()).collect();
        self.offer_urls(urls, "Torrents");
    }

    /// One link opens the Add dialog with it; several open the
    /// pick-and-queue window under `title`.
    pub(crate) fn offer_urls(&mut self, urls: Vec<String>, title: &str) {
        let mut urls: Vec<String> = urls.iter().map(|u| crate::model::plain_link(u)).collect();
        match urls.len() {
            0 => {}
            1 => {
                self.add_file = filename_from_url(&urls[0]);
                self.add_url = urls.remove(0);
                self.add_focus_req = true;
                self.show_add = true;
            }
            n => {
                let links: Vec<crate::native_host::PageLink> =
                    urls.into_iter().map(|url| crate::native_host::PageLink { url, text: String::new() }).collect();
                if let Err(e) = crate::native_host::open_links_window("", title, "", &links) {
                    self.push_log(format!("{title}: {e}"));
                } else {
                    self.push_log(format!("{n} links - pick them in the window that opened."));
                }
            }
        }
    }

    /// Named queues: start/stop at their times, and sync finished files.
    /// Settings → Torrents → "Watch a folder": every .torrent dropped there
    /// is queued and started (looked at every 5 s). The file is copied into
    /// the app's own folder for the row, and the one in the watched folder
    /// renamed "….torrent.added" so it is taken once.
    pub(crate) fn watch_torrent_folder(&mut self) {
        static LAST: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);
        {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(5)) {
                return;
            }
            *last = Some(std::time::Instant::now());
        }
        let dir = crate::model::ui_pref_str("torrent_watch_dir", "");
        if dir.trim().is_empty() {
            return;
        }
        // Looked through on a thread of its own (it may be a network folder
        // or a disk that sleeps); what it found is taken the next time.
        static FOUND: std::sync::Mutex<Vec<std::path::PathBuf>> = std::sync::Mutex::new(Vec::new());
        static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        let found = std::mem::take(&mut *FOUND.lock().unwrap_or_else(|e| e.into_inner()));
        if found.is_empty() {
            if !LOOKING.swap(true, Ordering::SeqCst) {
                struct Done;
                impl Drop for Done {
                    fn drop(&mut self) {
                        LOOKING.store(false, Ordering::SeqCst);
                    }
                }
                let done = Done;
                crate::threads::go(move || {
                    let _done = done;
                    let Ok(rd) = std::fs::read_dir(dir.trim()) else { return };
                    let new: Vec<_> = rd
                        .flatten()
                        .map(|e| e.path())
                        .filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("torrent")) && p.is_file())
                        .collect();
                    *FOUND.lock().unwrap_or_else(|e| e.into_inner()) = new;
                });
            }
            return;
        }
        let Some(keep) = crate::model::config_dir().map(|d| d.join("torrent").join("watched")) else { return };
        for p in found {
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let _ = std::fs::create_dir_all(&keep);
            let copy = keep.join(format!("{}-{name}", chrono::Local::now().format("%Y%m%d%H%M%S")));
            if std::fs::copy(&p, &copy).is_err() {
                continue;
            }
            let _ = std::fs::rename(&p, p.with_file_name(format!("{name}.added")));
            let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "torrent".into());
            let mut item = DownloadItem::new(0, copy.to_string_lossy().to_string(), stem, self.add_dir.clone(), self.connections_default);
            if self.persist_new_item(&mut item) {
                let id = item.id;
                self.downloads.push(item);
                self.push_log(format!("Watched folder: {name} added."));
                self.resume(id);
            }
        }
    }

    pub(crate) fn tick_queues(&mut self) {
        let now = chrono::Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let hhmm = now.format("%H:%M").to_string();
        let mut start: Vec<usize> = Vec::new();
        let mut stop: Vec<usize> = Vec::new();
        for (i, q) in self.queues.iter_mut().enumerate() {
            if !q.start_at.is_empty() && q.start_at == hhmm && q.fired_start != today {
                q.fired_start = today.clone();
                start.push(i);
            }
            if !q.stop_at.is_empty() && q.stop_at == hhmm && q.fired_stop != today {
                q.fired_stop = today.clone();
                stop.push(i);
            }
        }
        for i in start {
            self.queues[i].running = true;
            self.push_log(format!("Queue {} started on schedule.", self.queues[i].name));
        }
        for i in stop {
            self.stop_named_queue(i);
            self.push_log(format!("Queue {} stopped on schedule.", self.queues[i].name));
        }
        if !self.queues.iter().any(|q| q.running) && self.sync_rx.is_none() && !self.queues.iter().any(|q| q.sync_hours > 0) {
            return;
        }
        self.fill_next();
        // Queue sync: ask the server for each finished file's size.
        let due: Vec<String> = self
            .queues
            .iter_mut()
            .filter(|q| q.sync_hours > 0 && q.last_sync.is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(q.sync_hours * 3600)))
            .map(|q| {
                q.last_sync = Some(Instant::now());
                q.name.clone()
            })
            .collect();
        if !due.is_empty() {
            if self.sync_tx.is_none() {
                let (tx, rx) = std::sync::mpsc::channel();
                self.sync_tx = Some(tx);
                self.sync_rx = Some(rx);
            }
            let tx = self.sync_tx.clone().unwrap();
            let rows: Vec<(u64, String, String, String)> = self
                .downloads
                .iter()
                .filter(|d| matches!(d.status, Status::Completed) && due.contains(&self.queue_of(d)))
                .map(|d| (d.id, d.url.clone(), d.referer.clone(), d.cookie.clone()))
                .collect();
            let ua = self.user_agent.clone();
            self.rt.spawn(async move {
                for (id, url, referer, cookie) in rows {
                    let opts = EngineOpts { user_agent: ua.clone(), referer, cookie, timeout_secs: 20, ..Default::default() };
                    let size = match opts.build_client() {
                        Ok(c) => crate::engine::probe(&c, &opts, &url).await.0,
                        Err(_) => None,
                    };
                    let _ = tx.send((id, size));
                }
            });
        }
        let answers: Vec<(u64, Option<u64>)> = self.sync_rx.as_ref().map(|rx| rx.try_iter().collect()).unwrap_or_default();
        for (id, size) in answers {
            let Some(d) = self.downloads.iter().find(|d| d.id == id) else { continue };
            if let (Some(now_size), Some(had)) = (size, d.total_bytes) {
                if now_size > 0 && now_size != had {
                    let name = d.filename.clone();
                    self.push_log(format!("Queue sync: {name} changed on the server ({had} -> {now_size} bytes) - downloading it again."));
                    self.redownload(id);
                }
            }
        }
    }

    pub(crate) fn stop_named_queue(&mut self, i: usize) {
        let Some(q) = self.queues.get_mut(i) else { return };
        q.running = false;
        let name = q.name.clone();
        let ids: Vec<u64> = self.downloads.iter().filter(|d| d.queue == name && self.tasks.contains_key(&d.id)).map(|d| d.id).collect();
        for id in ids {
            self.pause(id);
        }
    }

    /// Download quota: once `quota_mb` arrived within `quota_hours`, running
    /// downloads pause; they resume by themselves when the window frees up.
    pub(crate) fn enforce_quota(&mut self) {
        let now_total: u64 = self.downloads.iter().map(|d| d.downloaded_bytes).sum();
        // First look: what is already on disk is not "this window's" traffic.
        if self.quota_last == 0 {
            self.quota_last = now_total.max(1);
            return;
        }
        let delta = now_total.saturating_sub(self.quota_last);
        self.quota_last = now_total;
        if self.quota_mb == 0 {
            if !self.quota_paused.is_empty() {
                for id in std::mem::take(&mut self.quota_paused) {
                    self.resume(id);
                }
            }
            return;
        }
        let window = std::time::Duration::from_secs(self.quota_hours.max(1) * 3600);
        if delta > 0 {
            self.quota_log.push_back((Instant::now(), delta));
        }
        while self.quota_log.front().is_some_and(|(t, _)| t.elapsed() > window) {
            self.quota_log.pop_front();
        }
        let used: u64 = self.quota_log.iter().map(|(_, b)| *b).sum();
        let cap = self.quota_mb.saturating_mul(1024 * 1024);
        // Options -> Connection -> Download limits: "Show warning before
        // stopping downloads": once at 90 %, and again when they stop.
        let warn = crate::model::ui_pref_bool("quota_warn", true);
        if warn && !self.quota_warned && used >= cap / 10 * 9 && used < cap && self.tasks.len() > 0 {
            self.quota_warned = true;
            notify(
                crate::i18n::t("Download limit almost reached"),
                &format!("{} MB / {} MB · {} h — {}", used / (1024 * 1024), self.quota_mb, self.quota_hours, crate::i18n::t("downloads pause when the limit is reached")),
            );
        } else if used < cap / 10 * 8 {
            self.quota_warned = false;
        }
        if used >= cap && self.quota_paused.is_empty() {
            let running: Vec<u64> = self.downloads.iter().filter(|d| matches!(d.status, Status::Downloading)).map(|d| d.id).collect();
            for id in &running {
                self.pause(*id);
            }
            if !running.is_empty() {
                self.push_log(format!("Download quota reached ({} MB per {} h): paused until it frees up.", self.quota_mb, self.quota_hours));
                if warn {
                    notify(crate::i18n::t("Download limit reached"), crate::i18n::t("Downloads are paused and continue when the limit frees up."));
                }
            }
            self.quota_paused = running;
        } else if used < cap * 9 / 10 && !self.quota_paused.is_empty() {
            for id in std::mem::take(&mut self.quota_paused) {
                self.resume(id);
            }
            self.push_log("Download quota freed up: resuming.");
        }
    }

    /// IDM-style list keys (only while no text field has the keyboard and no
    /// dialog is open): Ctrl+A checks every visible row, Delete removes the
    /// checked rows (files stay), Space pauses or resumes them, Enter opens a
    /// finished file or the details of anything else.
    pub(crate) fn list_shortcuts(&mut self, ctx: &egui::Context) {
        if self.show_add || ctx.wants_keyboard_input() {
            return;
        }
        let (all, del, space, enter) = ctx.input(|i| {
            (
                i.modifiers.command && i.key_pressed(egui::Key::A),
                i.key_pressed(egui::Key::Delete),
                i.key_pressed(egui::Key::Space),
                i.key_pressed(egui::Key::Enter),
            )
        });
        if all {
            let ids = self.visible_ids();
            for d in self.downloads.iter_mut() {
                if ids.contains(&d.id) {
                    d.selected = true;
                }
            }
        }
        // Keyboard control: arrows move through the list (Shift extends the
        // selection), Home/End jump, Ctrl+N adds a download, and Ctrl +/-/0
        // change the interface size, as in a browser.
        let (up, down, home, end, shift, new, zin, zout, zreset) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::Home),
                i.key_pressed(egui::Key::End),
                i.modifiers.shift,
                i.modifiers.command && i.key_pressed(egui::Key::N),
                i.modifiers.command && (i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals)),
                i.modifiers.command && i.key_pressed(egui::Key::Minus),
                i.modifiers.command && i.key_pressed(egui::Key::Num0),
            )
        });
        if new {
            self.do_menu_act(ctx, 1);
            return;
        }
        if zin || zout || zreset {
            let pct = (self.ui_scale * 100.0).round() as i64;
            let pct = if zreset { 100 } else if zin { pct + 10 } else { pct - 10 }.clamp(75, 300);
            self.ui_scale = pct as f32 / 100.0;
            self.ui_scale_auto = false;
            crate::model::set_ui_scale(pct as u64);
            return;
        }
        if up || down || home || end {
            let order = self.visible_ids();
            if order.is_empty() {
                return;
            }
            let cur = self.sel_anchor_cursor.and_then(|c| order.iter().position(|x| *x == c));
            let next = match (cur, up, down, home) {
                (_, _, _, true) => 0,
                (_, _, _, _) if end => order.len() - 1,
                (Some(i), true, _, _) => i.saturating_sub(1),
                (Some(i), _, true, _) => (i + 1).min(order.len() - 1),
                (None, _, _, _) => 0,
                (Some(i), _, _, _) => i,
            };
            let target = order[next];
            if shift {
                let anchor = self.sel_anchor.filter(|a| order.contains(a)).unwrap_or(target);
                let (a, b) = (order.iter().position(|x| *x == anchor).unwrap_or(next), next);
                let span: std::collections::HashSet<u64> = order[a.min(b)..=a.max(b)].iter().copied().collect();
                for d in self.downloads.iter_mut() {
                    d.selected = span.contains(&d.id);
                }
            } else {
                for d in self.downloads.iter_mut() {
                    d.selected = d.id == target;
                }
                self.sel_anchor = Some(target);
            }
            self.sel_anchor_cursor = Some(target);
            return;
        }
        let ids = self.selected_ids();
        if ids.is_empty() {
            return;
        }
        if del {
            let n = ids.len();
            for id in ids {
                self.remove(id);
            }
            self.push_log(format!("Removed {n} selected download(s)."));
        } else if space {
            for id in ids {
                let act = match self.downloads.iter().find(|d| d.id == id).map(|d| &d.status) {
                    Some(Status::Downloading) => RowAct::Pause,
                    Some(Status::Completed) | None => continue,
                    _ => RowAct::Resume,
                };
                self.do_row_act(act, id);
            }
        } else if enter && ids.len() == 1 {
            let done = self.downloads.iter().any(|d| d.id == ids[0] && matches!(d.status, Status::Completed));
            self.do_row_act(if done { RowAct::OpenFile } else { RowAct::Details }, ids[0]);
        }
    }

    /// Checked rows the user can see. A row checked under another filter or
    /// search stays checked but is not acted on: toolbar Delete removed rows
    /// the current view was hiding.
    pub(crate) fn selected_ids(&self) -> Vec<u64> {
        let visible: std::collections::HashSet<u64> = self.visible_ids().into_iter().collect();
        self.downloads
            .iter()
            .filter(|d| d.selected && visible.contains(&d.id))
            .map(|d| d.id)
            .collect()
    }

    pub(crate) fn start_queue(&mut self) {
        self.queue_running = true;
        // Resume paused ones directly, but never above the concurrent limit:
        // paused items with live tasks count, the rest stay queued for
        // fill_next (previously ALL paused resumed at once, ignoring the cap).
        let cap = self.max_concurrent.max(1);
        let ids: Vec<u64> = self
            .downloads
            .iter()
            .filter(|d| matches!(d.status, Status::Paused) && !d.held)
            .map(|d| d.id)
            .collect();
        // A paused row whose task is alive already holds its slot: resuming
        // it costs nothing. Checking the cap first left every download that
        // Stop All paused stuck (their tasks fill the slots).
        let (live, idle): (Vec<u64>, Vec<u64>) = ids.into_iter().partition(|id| self.tasks.contains_key(id));
        for id in live {
            self.resume(id);
        }
        for id in idle {
            if self.tasks.len() >= cap {
                break;
            }
            self.resume(id);
        }
        self.fill_next();
        crate::platform::play_event("queue_start");
        self.push_log("Queue started.");
    }

    /// Stop starting new downloads; active transfers run to completion.
    pub(crate) fn stop_queue(&mut self) {
        self.queue_running = false;
        self.push_log("Queue stopped (active downloads finish).");
    }
}

/// Both paths are on one drive (a rename is instant there; across drives
/// it is a copy). Windows compares drive letters / shares, elsewhere the
/// file system's device ids of the nearest existing folders.
fn same_drive(a: &std::path::Path, b: &std::path::Path) -> bool {
    #[cfg(windows)]
    {
        let root = |p: &std::path::Path| match p.components().next() {
            Some(std::path::Component::Prefix(x)) => Some(x.as_os_str().to_string_lossy().to_ascii_lowercase()),
            _ => None,
        };
        root(a) == root(b)
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let dev = |p: &std::path::Path| p.ancestors().find_map(|x| std::fs::metadata(x).ok()).map(|m| m.dev());
        dev(a) == dev(b)
    }
}

/// `all` with the rows marked `mine` put in the order of `order`; the others
/// stay where they are.
fn in_new_order(all: &[u64], mine: &[bool], order: &[u64]) -> Vec<u64> {
    let mut next = order.iter().copied();
    all.iter().zip(mine).map(|(id, m)| if *m { next.next().unwrap_or(*id) } else { *id }).collect()
}

#[cfg(test)]
mod order_tests {
    #[test]
    fn a_queue_is_reordered_without_moving_the_others() {
        // 1, 3, 5 are one queue's; 2, 4 another's.
        let all = [1, 2, 3, 4, 5];
        let mine = [true, false, true, false, true];
        assert_eq!(super::in_new_order(&all, &mine, &[5, 1, 3]), [5, 2, 1, 4, 3]);
        assert_eq!(super::in_new_order(&all, &mine, &[1, 3, 5]), all);
    }
}

#[cfg(test)]
mod drive_tests {
    #[test]
    #[cfg(windows)]
    fn drives_are_told_apart() {
        use std::path::Path;
        assert!(super::same_drive(Path::new(r"C:\Users\a\x.bin"), Path::new(r"c:\Downloads\x.bin")));
        assert!(!super::same_drive(Path::new(r"C:\Users\a\x.bin"), Path::new(r"D:\Downloads\x.bin")));
    }
}

#[cfg(test)]
mod held_tests {
    /// Old lists have no `held`; one paused by hand keeps it in the file.
    #[test]
    fn paused_by_hand_is_kept_in_the_list() {
        let mut d = crate::model::DownloadItem::new(1, "https://x.test/a.zip".into(), "a.zip".into(), "C:/d".into(), 8);
        let old = serde_json::to_string(&d).unwrap();
        assert!(!old.contains("held"));
        assert!(!serde_json::from_str::<crate::model::DownloadItem>(&old).unwrap().held);
        d.held = true;
        let new = serde_json::to_string(&d).unwrap();
        assert!(serde_json::from_str::<crate::model::DownloadItem>(&new).unwrap().held);
    }
}
