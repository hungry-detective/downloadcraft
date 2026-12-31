//! The app's log, orders from other windows (progress, browser) and the window state saved between runs.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    pub(crate) fn push_log(&mut self, s: impl Into<String>) {
        self.log.push(format!(
            "[{}] {}",
            chrono::Local::now().format("%H:%M:%S"),
            s.into()
        ));
        if self.log.len() > 300 {
            self.log.drain(..self.log.len() - 300);
        }
    }

    pub(crate) fn queue_path() -> Option<std::path::PathBuf> {
        crate::model::config_dir().map(|p| p.join("queue.json"))
    }

    /// Publish live per-download numbers for standalone progress windows
    /// (`progress.json`, several times a second while anything is active;
    /// removed when idle).
    pub(crate) fn write_progress_snapshot(&mut self) {
        let Some(path) = crate::model::config_dir().map(|p| p.join("progress.json")) else {
            return;
        };
        if self.tasks.is_empty() {
            // Once: an idle window in the tray must not touch the disk every
            // frame (a stalled disk then stalled the window, #57).
            if !self.progress_file_cleared {
                self.progress_file_cleared = true;
                crate::pulse::write_soon(path, None);
            }
            return;
        }
        self.progress_file_cleared = false;
        if self.last_prog_write.elapsed().as_millis() < 100 {
            return;
        }
        self.last_prog_write = Instant::now();
        let mut items = serde_json::Map::new();
        for (id, task) in self.tasks.iter() {
            let row = self.downloads.iter().find(|d| d.id == *id);
            let speed = row.map(|d| d.speed_bps).unwrap_or(0.0);
            let totals = task.shared.part_total.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let dones = task.shared.part_done.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let parts: Vec<[u64; 3]> = totals
                .iter()
                .zip(dones.iter())
                .map(|((s, e), d)| [*s, *e, *d])
                .collect();
            // Standalone progress windows read this file, so it must never
            // claim more was downloaded than the size: a retried range can
            // push the raw engine counter past its own total, and one leg of a
            // merged transfer can leave the helper reporting no size at all
            // (then the row's size is still the right answer).
            let mut total = if task.shared.has_total.load(Ordering::SeqCst) {
                Some(task.shared.total.load(Ordering::SeqCst))
            } else {
                None
            };
            // A fragmented stream has no size until it is done; the row may
            // still hold an estimate from before, which must not come back.
            let fragmented = task.shared.frag_count.load(Ordering::SeqCst) > 0;
            if total.unwrap_or(0) == 0 && !fragmented {
                total = row.and_then(|d| d.total_bytes);
            }
            let mut downloaded = task.shared.downloaded.load(Ordering::SeqCst);
            if let Some(t) = total {
                downloaded = downloaded.min(t);
            }
            let resolution = {
                let live = task.shared.resolution_now();
                if live.is_empty() {
                    row.map(|d| d.resolution.clone()).unwrap_or_default()
                } else {
                    live
                }
            };
            items.insert(
                id.to_string(),
                serde_json::json!({
                    "downloaded": downloaded,
                    "total": total,
                    "speed": speed,
                    "resumable": task.shared.resumable.load(Ordering::SeqCst),
                    "phase": self.phases.get(id).cloned().unwrap_or_default(),
                    "resolution": resolution,
                    "server": task.shared.server.lock().map(|g| g.clone()).unwrap_or_default(),
                    "parts": parts,
                    "fragments": [
                        task.shared.frag_index.load(Ordering::SeqCst),
                        task.shared.frag_count.load(Ordering::SeqCst),
                    ],
                    // A torrent's swarm (seeds, peers, files) for Part Info.
                    "torrent": task.shared.torrent.lock().ok().and_then(|g| g.clone()),
                }),
            );
        }
        // Compact: a stream lists every piece, and pretty-printed this was
        // about 100 KB written ten times a second.
        if let Ok(json) = serde_json::to_string(&serde_json::json!({
            "items": serde_json::Value::Object(items)
        })) {
            // Ten times a second: not on the window's thread.
            crate::pulse::write_soon(path, Some(json.into_bytes()));
        }
    }

    /// What the Queues window shows that only the running app knows: which
    /// queues run, how many at once, the finish action and the start order.
    /// Written to `queues-state.json` when it changes.
    pub(crate) fn publish_queue_state(&mut self) {
        let state = serde_json::json!({
            "main_running": self.queue_running,
            "max": self.max_concurrent,
            "finish": self.finish_action,
            "active": self.tasks.keys().collect::<Vec<_>>(),
            "order": self.queued_order(),
            "queues": self.queues.iter().map(|q| serde_json::json!({
                "name": q.name, "running": q.running, "max": q.max,
                "start_at": q.start_at, "stop_at": q.stop_at,
            })).collect::<Vec<_>>(),
        })
        .to_string();
        if state == self.queue_state_last {
            return;
        }
        if let Some(p) = crate::model::config_dir().map(|d| d.join("queues-state.json")) {
            Self::atomic_write(&p, state.as_bytes());
        }
        self.queue_state_last = state;
    }

    /// Run pause/resume/cancel orders left by standalone progress windows.
    pub(crate) fn check_cmd(&mut self) {
        if !crate::pulse::there("cmd.json") {
            return;
        }
        crate::pulse::taken("cmd.json");
        let path = match crate::model::config_dir() {
            Some(p) => p.join("cmd.json"),
            None => return,
        };
        let _guard = crate::model::fs_lock("cmd");
        if !_guard.owned() { return; }
        let data = match std::fs::read_to_string(&path) {
            Ok(d) => d,
            Err(_) => return,
        };
        let _ = std::fs::remove_file(&path); // claim first: at-most-once
        let cmds: Vec<serde_json::Value> = serde_json::from_str(&data).unwrap_or_default();
        for c in cmds {
            let id = c.get("id").and_then(|x| x.as_u64()).unwrap_or(u64::MAX);
            let act = c.get("action").and_then(|x| x.as_str()).unwrap_or("");
            match act {
                "pause" => self.pause_by_hand(id),
                "resume" => self.resume(id),
                "fix" => self.fix_row(id),
                // Three downloads of one site in one folder: offer a rule.
                "place" => {
                    let site = c.get("site").and_then(|x| x.as_str()).unwrap_or("");
                    if let Some(o) = crate::places::offers().into_iter().find(|o| o.site == site) {
                        notify_place(&o);
                    }
                }
                // A Download window's background download: Start / Cancel.
                "adopt" => {
                    let text = |k: &str| c.get(k).and_then(|x| x.as_str()).map(str::to_string);
                    let start = c.get("start").and_then(|x| x.as_bool()).unwrap_or(true);
                    self.adopt_prefetch(id, text("filename"), text("dir"), text("description"), start);
                }
                "discard" => self.discard_prefetch(id),
                "cancel" => self.cancel_task(id),
                // The phone remote's Remove (the file stays).
                "remove" => self.remove(id),
                // With its file, as the row menu does (used by the tests).
                "remove_file" => self.remove_file(id),
                "preview" => {
                    self.save_queue();
                    if let Err(e) = crate::preview::open(id) {
                        self.push_log(format!("Preview: {e}"));
                    }
                }
                // Send to a paired computer: "value" is its place in the list.
                "send_to" => {
                    let i = c.get("value").and_then(|x| x.as_u64()).unwrap_or(0) as usize;
                    self.send_row_to(id, i);
                }
                // Download it again from the start (the row's Redownload).
                "redownload" => self.redownload(id),
                // Tests only: hold the window for 20 s (a freeze report).
                "hang" if std::env::var_os("DOWNLOADCRAFT_TEST_HANG").is_some() => {
                    crate::crash::step("a test hang");
                    std::thread::sleep(std::time::Duration::from_secs(20));
                }
                // A torrent's new choice of files: start it again with it.
                "restart" => {
                    if self.tasks.contains_key(&id) {
                        self.cancel_task(id);
                        self.start(id);
                    } else if self.downloads.iter().any(|d| d.id == id && crate::torrent::is_torrent(&d.url)) {
                        // A finished or stopped torrent with a new choice of
                        // files: it starts again, keeping what is on disk.
                        self.start(id);
                    }
                }
                "pause_all" => self.stop_all(),
                "self_update" => {
                    self.update_auto = false;
                    self.start_self_update();
                }
                "check_update" => self.start_update_check(),
                // Settings, Updates: an older version ("tag").
                "go_back" => self.go_back_to(c.get("tag").and_then(|x| x.as_str()).unwrap_or("")),
                // Restart by itself once the running downloads are done.
                "restart_when_idle" => self.update_auto = true,
                "restart_update" => {
                    if self.update_restart_ready {
                        self.restart_for_update();
                    }
                }
                "resume_all" => self.resume_all(),
                // The Queues window (its own process): "" is the main queue.
                "queue_start" | "queue_stop" | "queue_max" | "queue_times" | "queue_add" | "queue_delete" => {
                    let name = c.get("name").and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                    let named = self.queues.iter().position(|q| q.name == name);
                    match (act, named) {
                        ("queue_start", None) if name.is_empty() => self.start_queue(),
                        ("queue_stop", None) if name.is_empty() => self.stop_queue(),
                        ("queue_start", Some(i)) => {
                            self.queues[i].running = true;
                            self.fill_next();
                        }
                        ("queue_stop", Some(i)) => self.stop_named_queue(i),
                        ("queue_max", q) => {
                            let v = c.get("value").and_then(|x| x.as_u64()).unwrap_or(3).clamp(1, 16) as usize;
                            match q {
                                Some(i) => self.queues[i].max = v,
                                None => self.max_concurrent = v,
                            }
                            self.fill_next();
                            self.save_ui_state();
                        }
                        ("queue_times", Some(i)) => {
                            let t = |k: &str| c.get(k).and_then(|x| x.as_str()).unwrap_or("").trim().to_string();
                            let ok = |s: &str| s.is_empty() || crate::model::parse_hhmm(s).is_some();
                            let (a, b) = (t("start_at"), t("stop_at"));
                            if ok(&a) && ok(&b) {
                                self.queues[i].start_at = a;
                                self.queues[i].stop_at = b;
                                self.save_ui_state();
                            }
                        }
                        ("queue_add", None) if !name.is_empty() && name != "Main" => {
                            self.queues.push(crate::model::QueueDef { name, max: 2, ..Default::default() });
                            self.save_ui_state();
                        }
                        ("queue_delete", Some(i)) => {
                            let qn = self.queues[i].name.clone();
                            self.stop_named_queue(i);
                            for d in self.downloads.iter_mut().filter(|d| d.queue == qn) {
                                d.queue.clear();
                            }
                            self.queues.remove(i);
                            self.save_queue();
                            self.save_ui_state();
                        }
                        _ => {}
                    }
                }
                "queue_move" => {
                    let dir = c.get("dir").and_then(|x| x.as_i64()).unwrap_or(0).clamp(-1, 1) as i32;
                    if let Some(before) = c.get("before").and_then(|x| x.as_u64()) {
                        // Dragged in the Queues window: in front of that row (0: last).
                        self.move_in_queue_before(id, (before != 0).then_some(before));
                    } else if dir != 0 {
                        self.move_in_queue(id, dir);
                    }
                }
                // Take a row out of its named queue (back to Main).
                "queue_unassign" => {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                        d.queue.clear();
                    }
                    self.save_queue();
                }
                // A progress window's limit for its own download.
                // A progress window's − / +: this download's connections, now.
                "conns" => {
                    if let Some(n) = c.get("value").and_then(|x| x.as_u64()) {
                        let n = n.clamp(1, 32);
                        if let Some(t) = self.tasks.get(&id) {
                            t.shared.want_conns.store(n, Ordering::SeqCst);
                        }
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                            d.connections = n as usize;
                        }
                        self.save_queue();
                        self.push_log(format!("#{id}: {n} connections."));
                    }
                }
                "limit_one" => {
                    if let Some(k) = c.get("kbps").and_then(|x| x.as_u64()) {
                        if let Some(t) = self.tasks.get(&id) {
                            t.shared.limit_bps.store(k * 1024, Ordering::SeqCst);
                        }
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                            d.limit_kbps = k;
                        }
                        self.save_queue();
                        self.push_log(if k == 0 { format!("#{id}: no speed limit of its own.") } else { format!("#{id}: limited to {k} KB/s.") });
                    }
                }
                "limit" => {
                    if let Some(k) = c.get("kbps").and_then(|x| x.as_u64()) {
                        self.speed_limit_kbps = k;
                        self.refresh_speed_limit();
                        self.save_ui_state();
                        self.push_log(format!("Speed limit set to {k} KB/s from a progress window."));
                    }
                }
                "finish" => {
                    if let Some(v) = c.get("value").and_then(|x| x.as_str()) {
                        if ["nothing", "exit", "shutdown", "sleep", "hibernate"].contains(&v) {
                            self.finish_action = v.to_string();
                            self.save_ui_state();
                            self.push_log(format!("Finish action set to {v} from a progress window."));
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// Pop a standalone IDM-style progress window for one download. It is
    /// this program started again; when that fails (the executable was moved
    /// or replaced while running) the reason goes to the log instead of the
    /// window silently never appearing.
    /// Open download `id`'s progress window when per-download windows are
    /// on, never for an open Download window's background download (its
    /// window comes when Start is pressed: `confirm::open_progress_now`).
    pub(crate) fn show_progress(&mut self, id: u64) {
        if !self.progress_windows || self.downloads.iter().any(|d| d.id == id && d.prefetch) {
            return;
        }
        if let Err(e) = Self::spawn_progress(id) {
            self.push_log(format!("Could not open the progress window for #{id}: {e}"));
        }
    }

    pub(crate) fn spawn_progress(id: u64) -> std::io::Result<()> {
        let mut cmd = std::process::Command::new(crate::platform::launch_path()?);
        cmd.arg("--progress").arg(id.to_string());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00000008);
        }
        crate::platform::start_program(cmd, &format!("the progress window for #{id}"));
        Ok(())
    }

    /// Pop the standalone "Download complete" dialog for one finished download.
    pub(crate) fn spawn_complete(id: u64) {
        let Ok(exe) = crate::platform::launch_path() else {
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--complete").arg(id.to_string());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00000008);
        }
        crate::platform::start_program(cmd, "the Download complete window");
    }
    pub(crate) fn ui_state_path() -> Option<std::path::PathBuf> {
        crate::model::config_dir().map(|p| p.join("ui.json"))
    }

    /// Launch the standalone Settings window (separate OS process).
    /// Site Grabber → Save project: the current page, types and depth
    /// under a name (the page's host when none is given).
    pub(crate) fn grab_save_project(&mut self) {
        let name = if self.grab_project_name.trim().is_empty() {
            url::Url::parse(self.grab_url.trim()).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_else(|| "Project".into())
        } else {
            self.grab_project_name.trim().to_string()
        };
        let p = crate::model::GrabProject {
            name: name.clone(),
            url: self.grab_url.trim().to_string(),
            exts: self.grab_exts.clone(),
            follow: self.grab_depth,
            levels: self.grab_levels,
            stay: self.grab_stay,
        };
        self.grab_projects.retain(|x| x.name != name);
        self.grab_projects.push(p);
        self.grab_notice = if crate::model::save_grab_projects(&self.grab_projects) {
            format!("Saved project \"{name}\".")
        } else {
            "Could not save the project.".into()
        };
    }

    pub(crate) fn open_settings_window() {
        #[cfg(target_os = "android")]
        {
            crate::android::open_screen(crate::settings::android_screen());
            return;
        }
        let Ok(exe) = crate::platform::launch_path() else {
            return;
        };
        let mut cmd = std::process::Command::new(exe);
        cmd.arg("--settings");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x00000008);
        }
        crate::platform::start_program(cmd, "Settings");
    }

    /// The phone's Settings on its About page (version, updates).
    pub(crate) fn open_phone_about() {
        #[cfg(target_os = "android")]
        crate::android::open_screen(crate::settings::android_about());
        #[cfg(not(target_os = "android"))]
        if let Ok(exe) = crate::platform::launch_path() {
            let _ = std::process::Command::new(exe).args(["--settings", "--pane", "9"]).spawn();
        }
    }

    /// Reload ui.json when the standalone Settings window rewrote it.
    /// Skipped while the Add dialog is open (never clobber typing).
    pub(crate) fn watch_ui_state(&mut self) {
        let Some((mtime, _)) = crate::pulse::stamp("ui.json") else {
            return;
        };
        let changed = self.last_ui_mtime.get().map(|t| mtime > t).unwrap_or(true);
        if changed && !self.show_add {
            self.last_ui_mtime.set(Some(mtime));
            let was = self.start_with_windows;
            self.load_ui_state();
            // A language picked in Settings: this window switches with it.
            crate::i18n::set_language(&crate::model::ui_pref_str("language", "en"));
            self.refresh_speed_limit();
            if self.start_with_windows != was {
                crate::autostart::sync(self.start_with_windows);
            }
            self.push_log("Settings reloaded from disk.");
        }
    }

    pub(crate) fn save_ui_state(&self) {
        if let Some(path) = Self::ui_state_path() {
            let _guard=crate::model::fs_lock("ui-settings");
            if !_guard.owned() { return; }
            if let Some(parent) = path.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let order: Vec<&str> = self.col_order.iter().map(|c| c.key()).collect();
            let widths: std::collections::HashMap<&str, f32> = self
                .col_w
                .iter()
                .map(|(c, w)| (c.key(), *w))
                .collect();
            let mine = serde_json::json!({
                "columns": order,
                "widths": widths,
                // 2 = Name keeps a width of its own (columns push each
                // other, as in IDM); before that a saved Name width was
                // ignored and must not be applied now.
                "widths_v": 2,
                "max_concurrent": self.max_concurrent,
                "per_host_conns": self.per_host_conns,
                "show_complete": self.show_complete,
                "progress_windows": self.progress_windows,
                "progress_windows_default_v": 1,
                "timeout_secs": self.timeout_secs,
                "max_retries": self.max_retries,
                "user_agent": self.user_agent,
                "proxy_url": self.proxy_url,
                "antivirus_cmd": self.antivirus_cmd,
                "finish_action": self.finish_action,
                "extract_auto": self.extract_auto,
                "extract_types": self.extract_types,
                "extract_into_folder": self.extract_into_folder,
                "extract_delete": self.extract_delete,
                "queues": self.queues,
                "category_folders": self.category_folders,
                "close_to_tray": self.close_to_tray,
                "start_with_windows": self.start_with_windows,
                "theme": self.theme,
                "connections_default": self.connections_default,
                "speed_limit_kbps": self.speed_limit_kbps,
                "save_dir": self.add_dir,
                "folder_rules": self.folder_rules,
                "rename_template": self.rename_template,
                "speed_windows": self.speed_windows,
                "speed_windows_on": self.speed_windows_on,
                "update_check_on": self.update_check_on,
            });
            // Overlay our keys, never replace the whole file: the Settings
            // window keeps its own keys here too (helper paths and their
            // "app's own copy / PATH / custom" source choices) and a full
            // rewrite would silently drop them.
            let mut v: serde_json::Value = std::fs::read_to_string(&path)
                .ok()
                .and_then(|d| serde_json::from_str(&d).ok())
                .filter(serde_json::Value::is_object)
                .unwrap_or_else(|| serde_json::json!({}));
            if let (Some(dst), Some(src)) = (v.as_object_mut(), mine.as_object()) {
                for (k, val) in src {
                    dst.insert(k.clone(), val.clone());
                }
            }
            if let Ok(json) = serde_json::to_string_pretty(&v) {
                Self::atomic_write(&path, json.as_bytes());
                if let Ok(mtime) =
                    std::fs::metadata(&path).and_then(|m| m.modified())
                {
                    self.last_ui_mtime.set(Some(mtime));
                }
            }
        }
    }

    pub(crate) fn load_ui_state(&mut self) {
        if let Some(path) = Self::ui_state_path() {
            if let Ok(data) = std::fs::read_to_string(path) {
                if let Ok(v) = serde_json::from_str::<serde_json::Value>(&data) {
                    self.ui_scale_auto = crate::model::picked_zoom(&v).is_none();
                    self.ui_scale = crate::model::zoom_in(&v);
                    if let Some(arr) = v.get("columns").and_then(|c| c.as_array()) {
                        let mut order = Vec::new();
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                if let Some(c) = SortCol::from_key(s) {
                                    if !order.contains(&c) {
                                        order.push(c);
                                    }
                                }
                            }
                        }
                        for c in SortCol::ALL {
                            if !order.contains(&c) {
                                order.push(c);
                            }
                        }
                        self.col_order = order;
                    }
                    if let Some(w) = v.get("widths").and_then(|x| x.as_object()) {
                        for (k, val) in w {
                            if let (Some(c), Some(f)) =
                                (SortCol::from_key(k), val.as_f64())
                            {
                                self.col_w.insert(c, (f as f32).clamp(col_min(c), 900.0));
                            }
                        }
                        if v.get("widths_v").and_then(|x| x.as_u64()) != Some(2) {
                            self.col_w.remove(&SortCol::Name);
                        }
                    }
                    let g = |k: &str| v.get(k);
                    if let Some(n) = g("max_concurrent").and_then(|x| x.as_u64()) {
                        self.max_concurrent = (n as usize).clamp(1, 16);
                    }
                    if let Some(n) = g("per_host_conns").and_then(|x| x.as_u64()) {
                        self.per_host_conns = (n as usize).clamp(0, 64);
                    }
                    if let Some(b) = g("sounds").and_then(|x| x.as_bool()) {
                        self.sounds = b;
                    }
                    if let Some(n) = g("quota_mb").and_then(|x| x.as_u64()) {
                        self.quota_mb = n;
                    }
                    if let Some(n) = g("quota_hours").and_then(|x| x.as_u64()) {
                        self.quota_hours = n.clamp(1, 24 * 30);
                    }
                    if let Some(b) = g("show_complete").and_then(|x| x.as_bool()) {
                        self.show_complete = b;
                    }
                    if g("progress_windows_default_v").and_then(|x| x.as_u64()).unwrap_or(0) < 1 {
                        // 0.9.14 shipped with progress windows disabled by
                        // default. Re-enable them once on upgrade, then keep
                        // honoring the user's choice saved by the new UI.
                        self.progress_windows = true;
                    } else if let Some(b) = g("progress_windows").and_then(|x| x.as_bool()) {
                        self.progress_windows = b;
                    }
                    if let Some(n) = g("timeout_secs").and_then(|x| x.as_u64()) {
                        self.timeout_secs = n.clamp(5, 600);
                    }
                    if let Some(n) = g("max_retries").and_then(|x| x.as_u64()) {
                        self.max_retries = (n as u32).clamp(1, 20);
                    }
                    if let Some(s) = g("user_agent").and_then(|x| x.as_str()) {
                        if !s.is_empty() {
                            self.user_agent = s.to_string();
                        }
                    }
                    if let Some(s) = g("proxy_url").and_then(|x| x.as_str()) {
                        self.proxy_url = s.to_string();
                    }
                    if let Some(s) = g("antivirus_cmd").and_then(|x| x.as_str()) {
                        self.antivirus_cmd = s.to_string();
                    }
                    if let Some(s) = g("finish_action").and_then(|x| x.as_str()) {
                        self.finish_action = s.to_string();
                    }
                    if let Some(q) = g("queues").and_then(|x| serde_json::from_value::<Vec<crate::model::QueueDef>>(x.clone()).ok()) {
                        // Keep what only lives in memory (running, fired times).
                        let old = std::mem::take(&mut self.queues);
                        self.queues = q
                            .into_iter()
                            .map(|mut n| {
                                if let Some(o) = old.iter().find(|o| o.name == n.name) {
                                    n.running = o.running;
                                    n.fired_start = o.fired_start.clone();
                                    n.fired_stop = o.fired_stop.clone();
                                    n.last_sync = o.last_sync;
                                }
                                n
                            })
                            .collect();
                    }
                    if let Some(b) = g("category_folders").and_then(|x| x.as_bool()) {
                        self.category_folders = b;
                    }
                    if let Some(b) = g("extract_auto").and_then(|x| x.as_bool()) {
                        self.extract_auto = b;
                    }
                    if let Some(s) = g("extract_types").and_then(|x| x.as_str()) {
                        self.extract_types = s.to_string();
                    }
                    if let Some(b) = g("extract_into_folder").and_then(|x| x.as_bool()) {
                        self.extract_into_folder = b;
                    }
                    if let Some(b) = g("extract_delete").and_then(|x| x.as_bool()) {
                        self.extract_delete = b;
                    }
                    if let Some(b) = g("close_to_tray").and_then(|x| x.as_bool()) {
                        self.close_to_tray = cfg!(any(windows, target_os = "linux")) && b;
                    }
                    if let Some(b) = g("start_with_windows").and_then(|x| x.as_bool()) {
                        self.start_with_windows = cfg!(any(windows, target_os = "linux")) && b;
                    }
                    if let Some(s) = g("theme").and_then(|x| x.as_str()) {
                        self.theme = s.to_string();
                    }
                    if let Some(n) = g("connections_default").and_then(|x| x.as_u64()) {
                        self.connections_default = (n as usize).clamp(1, 32);
                    }
                    if let Some(n) = g("speed_limit_kbps").and_then(|x| x.as_u64()) {
                        self.speed_limit_kbps = n;
                    }
                    if let Some(s) = g("save_dir").and_then(|x| x.as_str()) {
                        if !s.is_empty() {
                            self.add_dir = s.to_string();
                            self.dir_at_open = s.to_string();
                        }
                    }
                    if let Some(arr) = g("folder_rules").and_then(|x| x.as_array()) {
                        let rules: Vec<crate::model::FolderRule> = arr
                            .iter()
                            .filter_map(|r| {
                                Some(crate::model::FolderRule {
                                    exts: r.get("exts")?.as_str()?.to_string(),
                                    folder: r.get("folder")?.as_str()?.to_string(),
                                })
                            })
                            .take(8)
                            .collect();
                        if !rules.is_empty() {
                            self.folder_rules = rules;
                        }
                    }
                    if let Some(s) = g("rename_template").and_then(|x| x.as_str()) {
                        if !s.trim().is_empty() {
                            self.rename_template = s.to_string();
                        }
                    }
                    if let Some(arr) = g("speed_windows").and_then(|x| x.as_array()) {
                        let wins: Vec<crate::model::SpeedWindow> = arr
                            .iter()
                            .filter_map(|r| {
                                Some(crate::model::SpeedWindow {
                                    start: r.get("start")?.as_str()?.to_string(),
                                    end: r.get("end")?.as_str()?.to_string(),
                                    limit_kbps: r.get("limit_kbps")?.as_u64()?,
                                })
                            })
                            .take(6)
                            .collect();
                        if !wins.is_empty() {
                            self.speed_windows = wins;
                        }
                    }
                    if let Some(b) = g("speed_windows_on").and_then(|x| x.as_bool()) {
                        self.speed_windows_on = b;
                    }
                    if let Some(b) = g("update_check_on").and_then(|x| x.as_bool()) {
                        self.update_check_on = b;
                    }
                    // Settings → Appearance → Hide column icons.
                    self.hide_col_icons = g("hide_col_icons").and_then(|x| x.as_bool()).unwrap_or(false);
                }
            }
        }
    }
}
