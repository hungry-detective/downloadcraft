//! ZIP picking, converting, checksums, the grabber, speed limits, window edges and the tray.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// Options for a side request (ZIP listing) made for an existing row.
    pub(crate) fn side_opts(&self, d: &DownloadItem) -> EngineOpts {
        EngineOpts {
            user_agent: if let Some(own) = d.own_agent() {
                own.to_string()
            } else if self.user_agent.trim().is_empty() {
                format!("download_craft/{}", crate::model::APP_VERSION)
            } else {
                self.user_agent.clone()
            },
            referer: d.referer.clone(),
            cookie: d.cookie.clone(),
            captured_headers: crate::engine::CapturedHeaders::for_url(&d.url, &d.extra_headers),
            username: d.username.clone(),
            password: d.password.clone(),
            proxy_url: self.proxy_url.clone(),
            timeout_secs: d.eff_timeout(self.timeout_secs),
            browser: d.browser.clone(),
            ..Default::default()
        }
    }

    /// IDM's "download part of a ZIP": read the archive's table of contents
    /// with a few Range requests and open a window to pick files from it.
    pub(crate) fn open_zip_pick(&mut self, id: u64) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
        let opts = self.side_opts(d);
        let url = d.url.clone();
        let stem = std::path::Path::new(&d.filename).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_else(|| "zip".into());
        let out_dir = std::path::PathBuf::from(&d.save_dir).join(stem);
        self.zip_pick = Some(ZipPick {
            row_id: id,
            name: d.filename.clone(),
            url: url.clone(),
            out_dir,
            opts: opts.clone(),
            entries: Vec::new(),
            status: "Reading the ZIP's table of contents…".into(),
            busy: true,
        });
        let (tx, rx) = std::sync::mpsc::channel();
        self.zip_rx = Some(rx);
        self.rt.spawn(async move {
            let r = async {
                let client = opts.build_client().map_err(|e| format!("{e:#}"))?;
                let request: downloadcraft_engine::RequestFn = Arc::new(move |u: &str| opts.get(&client, u));
                downloadcraft_engine::zip::list_remote(&request, &url).await.map_err(|e| e.to_string())
            }
            .await;
            let _ = tx.send(ZipMsg::Listed(r));
        });
    }

    /// Queue the ticked entries, each as its own row that fetches only that
    /// file out of the ZIP (quality "@zip=<name inside>", see
    /// `engine::download_zip_entry`): real progress, Pause/Resume, retries
    /// and the log, like any download. They go into a folder named after
    /// the ZIP, keeping the ZIP's own folders.
    pub(crate) fn zip_fetch_selected(&mut self) {
        let Some(p) = self.zip_pick.as_mut() else { return };
        let picked: Vec<downloadcraft_engine::zip::ZipEntry> =
            p.entries.iter().filter(|(e, on)| *on && e.can_extract()).map(|(e, _)| e.clone()).collect();
        if picked.is_empty() {
            p.status = "Tick at least one file.".into();
            return;
        }
        let (row_id, url, out_dir) = (p.row_id, p.url.clone(), p.out_dir.clone());
        let source = self.downloads.iter().find(|d| d.id == row_id).cloned();
        let (mut added, n) = (0usize, picked.len());
        for e in &picked {
            // Keep the archive's folders, never let a name climb out.
            let parts: Vec<String> = e
                .name
                .split(['/', '\\'])
                .filter(|s| !s.is_empty() && *s != "." && *s != "..")
                .map(crate::engine::sanitize_filename)
                .collect();
            let Some((file, dirs)) = parts.split_last() else { continue };
            let dir: std::path::PathBuf = dirs.iter().fold(out_dir.clone(), |d, s| d.join(s));
            let mut item = DownloadItem::new(0, url.clone(), file.clone(), dir.to_string_lossy().to_string(), 1);
            item.quality_pref = format!("{}{}", crate::engine::ZIP_ENTRY, e.name);
            item.total_bytes = Some(e.size).filter(|s| *s > 0);
            item.description = format!("From the ZIP {}", self.zip_pick.as_ref().map(|p| p.name.as_str()).unwrap_or(""));
            if let Some(src) = &source {
                item.referer = src.referer.clone();
                item.cookie = src.cookie.clone();
                item.username = src.username.clone();
                item.password = src.password.clone();
                item.proxy = src.proxy.clone();
                item.queue = src.queue.clone();
            }
            if self.persist_new_item(&mut item) {
                let id = item.id;
                self.downloads.retain(|d| d.id != id);
                self.downloads.push(item);
                self.start(id);
                added += 1;
            }
        }
        self.save_queue();
        let msg = format!("ZIP: {added} of {n} file(s) queued into {}", out_dir.display());
        self.push_log(msg.clone());
        if let Some(p) = self.zip_pick.as_mut() {
            p.status = msg;
        }
    }

    pub(crate) fn poll_zip(&mut self) {
        let Some(rx) = self.zip_rx.as_ref() else { return };
        let msgs: Vec<ZipMsg> = rx.try_iter().collect();
        for m in msgs {
            match m {
                ZipMsg::Listed(r) => {
                    let Some(p) = self.zip_pick.as_mut() else { continue };
                    p.busy = false;
                    match r {
                        Ok(entries) => {
                            let files = entries.iter().filter(|e| !e.is_dir).count();
                            p.status = format!("{files} file(s). Tick the ones you want.");
                            p.entries = entries.into_iter().filter(|e| !e.is_dir).map(|e| (e, false)).collect();
                        }
                        Err(e) => p.status = format!("Could not read the ZIP: {e}"),
                    }
                    self.zip_rx = None;
                }
                ZipMsg::Status(s) => {
                    if let Some(p) = self.zip_pick.as_mut() {
                        p.status = s;
                    }
                }
                ZipMsg::Done(s) => {
                    if let Some(p) = self.zip_pick.as_mut() {
                        p.busy = false;
                        p.status = s.clone();
                    }
                    self.push_log(s);
                    self.zip_rx = None;
                }
            }
        }
    }

    /// Convert a finished file with ffmpeg in the background; the result
    /// lands next to the original.
    pub(crate) fn convert(&mut self, id: u64, kind: u8) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
        let src = d.dest_path();
        if !src.is_file() {
            self.push_log("Convert: the file is not on disk (finish the download first).");
            return;
        }
        let Some(ffmpeg) = crate::engine::ffmpeg_path() else {
            self.push_log("Convert needs ffmpeg - get it in Settings -> Plugins.");
            return;
        };
        let stem = src.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let (suffix, args): (&str, &[&str]) = match kind {
            0 => (".mp3", &["-vn", "-c:a", "libmp3lame", "-q:a", "2"]),
            1 => (".mp4", &["-c:v", "libx264", "-preset", "veryfast", "-crf", "23", "-c:a", "aac", "-b:a", "160k", "-movflags", "+faststart"]),
            _ => (" (small).mp4", &["-vf", "scale=-2:'min(720,ih)'", "-c:v", "libx264", "-preset", "veryfast", "-crf", "28", "-c:a", "aac", "-b:a", "128k", "-movflags", "+faststart"]),
        };
        let mut out = src.with_file_name(format!("{stem}{suffix}"));
        if out == src {
            out = src.with_file_name(format!("{stem} (converted){suffix}"));
        }
        let args: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let tx = self.conv_tx.clone();
        let name = d.filename.clone();
        self.push_log(format!("Converting {name}…"));
        crate::threads::go(move || {
            let mut cmd = std::process::Command::new(ffmpeg);
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                cmd.creation_flags(0x08000000);
            }
            cmd.args(["-hide_banner", "-loglevel", "error", "-y", "-i"]).arg(&src).args(&args).arg(&out);
            let line = match cmd.output() {
                Ok(o) if o.status.success() => format!("Converted: {}", out.display()),
                Ok(o) => {
                    let _ = std::fs::remove_file(&out);
                    let err = String::from_utf8_lossy(&o.stderr);
                    format!("Convert {name} failed: {}", err.lines().last().unwrap_or("ffmpeg error"))
                }
                Err(e) => format!("Convert {name} failed: {e}"),
            };
            let _ = tx.send(line);
        });
    }

    /// On-demand integrity check for a finished file with a stored SHA-256.
    /// Hashing runs on a worker thread; the result is collected in `update()`
    /// so the GUI never blocks.
    pub(crate) fn verify_checksum(&mut self, id: u64) {
        let (dest, expected) = match self.downloads.iter().find(|d| d.id == id) {
            Some(d) => (d.dest_path(), d.checksum_sha256.clone()),
            None => return,
        };
        if expected.trim().is_empty() {
            self.push_log(format!(
                "Verify #{id}: no SHA-256 stored for this item (set one in Details → Settings)."
            ));
            return;
        }
        if !matches!(
            self.downloads.iter().find(|d| d.id == id).map(|d| &d.status),
            Some(Status::Completed)
        ) {
            self.push_log(format!("Verify #{id}: only finished files can be verified."));
            return;
        }
        if self.verify_jobs.iter().any(|(j, _)| *j == id) {
            self.push_log(format!("Verify #{id}: already running."));
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        crate::threads::go(move || {
            let _ = tx.send(crate::model::sha256_of_file(&dest));
        });
        self.verify_jobs.push((id, rx));
        self.push_log(format!("Verify #{id}: hashing…"));
    }

    /// Collect finished checksum jobs (called every frame).
    pub(crate) fn poll_verify_jobs(&mut self) {
        let mut done: Vec<(u64, anyhow::Result<String>)> = Vec::new();
        self.verify_jobs.retain(|(id, rx)| match rx.try_recv() {
            Ok(r) => {
                done.push((*id, r));
                false
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => true,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => false,
        });
        for (id, r) in done {
            let expected = self
                .downloads
                .iter()
                .find(|d| d.id == id)
                .map(|d| d.checksum_sha256.clone())
                .unwrap_or_default();
            match r {
                Ok(actual)
                    if actual.eq_ignore_ascii_case(
                        crate::model::normalize_sha256(&expected).as_str(),
                    ) =>
                {
                    self.push_log(format!("Verify #{id}: OK (SHA-256 matches)."));
                    notify("Download Craft — checksum OK", &format!("#{id} verified"));
                }
                Ok(actual) => {
                    let short = if actual.len() > 16 { &actual[..16] } else { &actual[..] };
                    self.push_log(format!("Verify #{id}: MISMATCH (file starts {short}…)."));
                    notify("Download Craft — checksum mismatch", &format!("#{id} does not match"));
                }
                Err(e) => self.push_log(format!("Verify #{id}: failed ({e:#}).")),
            }
        }
    }

    /// Whether another row uses the same file as `id`: what is on the disk
    /// under that name is then not (only) this row's.
    pub(crate) fn file_is_anothers(&self, id: u64) -> bool {
        let Some(me) = self.downloads.iter().find(|d| d.id == id) else { return false };
        let key = crate::engine::path_key(&me.dest_path());
        let done = matches!(me.status, Status::Completed);
        self.downloads.iter().any(|d| {
            d.id != id
                && !(done && matches!(d.status, Status::Completed))
                && crate::engine::path_key(&d.dest_path()) == key
        })
    }

    pub(crate) fn remove_file(&mut self, id: u64) {
        // An older download of the same name (failed, say) goes from the
        // list; the file and the unfinished data stay for the other one.
        if self.file_is_anothers(id) {
            self.push_log("Another download in the list saves to the same file: only the row was removed.");
            crate::torrent::stop_sharing(&id.to_string());
            self.remove(id);
            return;
        }
        let mut folder: Option<std::path::PathBuf> = None;
        if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
            let dest = d.dest_path();
            if dest.is_dir() {
                // A torrent of several files lands as a folder of its own
                // name: that folder is the download. Never anything wider
                // (the save folder itself, or a row with no name).
                let own = crate::torrent::is_torrent(&d.url)
                    && !d.filename.trim().is_empty()
                    && dest.file_name().is_some_and(|n| n.to_string_lossy() == d.filename)
                    && dest != std::path::Path::new(&d.save_dir);
                if own {
                    folder = Some(dest.clone());
                }
            } else if dest.exists() {
                if let Err(e) = crate::model::delete_user_file(&dest) {
                    // Held by another program (a player still showing it):
                    // try again for 10 s, and say so instead of silently
                    // leaving the file behind.
                    let name = d.filename.clone();
                    self.push_log(format!("Could not remove {name} yet ({e}); trying again for 10 s. Close any program using it."));
                    let p = dest.clone();
                    let since = std::time::Instant::now();
                    crate::threads::go(move || {
                        for _ in 0..40 {
                            std::thread::sleep(std::time::Duration::from_millis(250));
                            if crate::engine::started_after(&p, since) {
                                return;
                            }
                            if crate::model::delete_user_file(&p).is_ok() || !p.exists() {
                                return;
                            }
                        }
                        super::notify_now("Download Craft", &format!("Could not delete {name}: another program has it open."));
                    });
                }
            }
            #[cfg(target_os = "android")]
            if !dest.exists() {
                let p = dest.clone();
                crate::threads::go(move || crate::android::tree_delete(&p));
            }
            for p in Self::part_files(&dest) {
                let _ = std::fs::remove_file(p);
            }
        }
        let row = self.downloads.iter().find(|d| d.id == id);
        // A torrent stopped while it was still making its files makes them
        // once more after they were deleted: looked at again for 3 s.
        let torrent = row.filter(|d| crate::torrent::is_torrent(&d.url) && !d.filename.trim().is_empty()).map(|d| d.dest_path());
        let torrent = torrent.filter(|p| folder.is_some() || !p.is_dir());
        let dest = row.map(|d| d.dest_path());
        crate::torrent::stop_sharing(&id.to_string());
        // Stops a running transfer first: a torrent still holds its files.
        self.remove(id);
        // A video's work folders go too (issue #27): its picture and sound
        // legs ("<name>.dcwork") and a stream's segments ("<name>.parts").
        // The stopped transfer lets go of them a moment later.
        if let Some(dest) = dest {
            let since = std::time::Instant::now();
            crate::threads::go(move || {
                for _ in 0..40 {
                    // The same name was started again meanwhile.
                    if crate::engine::started_after(&dest, since) {
                        return;
                    }
                    crate::engine::remove_partial(&dest);
                    crate::engine::remove_ytdlp_partials(&dest);
                    if !crate::engine::has_work_dirs(&dest) && !crate::engine::has_ytdlp_partials(&dest) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
        }
        if let Some(p) = torrent {
            crate::threads::go(move || {
                for _ in 0..12 {
                    std::thread::sleep(std::time::Duration::from_millis(250));
                    if p.exists() {
                        let _ = crate::model::delete_user_file(&p);
                    }
                }
            });
        }
        if let Some(dir) = folder {
            // The torrent lets go of its files a moment after it stops.
            crate::threads::go(move || {
                for _ in 0..40 {
                    if crate::model::delete_user_file(&dir).is_ok() || !dir.exists() {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
            });
        }
    }

    /// Final save folder for a file (optionally into a category subfolder).
    pub(crate) fn save_dir_for(&self, filename: &str) -> String {
        let asked = !self.add_dir.is_empty() && self.add_dir == self.phone.asked_folder;
        if self.category_folders && !asked {
            // Ordered user rules first (P3.2), category fallback second.
            if let Some(rule) = self.folder_rules.iter().find(|r| r.matches(filename)) {
                if !rule.folder.trim().is_empty() {
                    let mut p = std::path::PathBuf::from(&self.add_dir);
                    p.push(rule.folder.trim());
                    return p.to_string_lossy().to_string();
                }
            }
            let cat = category_of(filename);
            let mut p = std::path::PathBuf::from(&self.add_dir);
            p.push(cat);
            p.to_string_lossy().to_string()
        } else {
            self.add_dir.clone()
        }
    }

    /// YouTube subscriptions: look for new videos every six hours (the
    /// first time a minute after start), queue them, and say so.
    pub(crate) fn check_subscriptions(&mut self) {
        if let Some(notes) = self.subs_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.subs_rx = None;
            if !notes.is_empty() {
                let text = notes.join("
");
                for n in &notes {
                    self.push_log(format!("Subscriptions: {n}"));
                }
                notify("New videos from your subscriptions", &text);
            }
        }
        if self.subs_rx.is_some() || self.subs_checked_at.is_some_and(|t| t.elapsed() < crate::subs::EVERY) {
            return;
        }
        self.subs_checked_at = Some(Instant::now());
        if crate::subs::load().is_empty() {
            return;
        }
        let opts = EngineOpts { proxy_url: self.proxy_url.clone(), user_agent: self.user_agent.clone(), ..Default::default() };
        let (tx, rx) = std::sync::mpsc::channel();
        self.rt.spawn(async move {
            let _ = tx.send(crate::subs::check_all(&opts).await);
        });
        self.subs_rx = Some(rx);
    }

    /// Probe a URL for size + server filename (used by the Add dialog).
    /// The picture of the video at `url` (pasted in Add), once it is known.
    pub(crate) fn picture_of(&self, url: &str) -> Option<String> {
        if is_youtube_video_link(url) {
            return crate::engine::youtube_id(url).map(|id| format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"));
        }
        let p = self.probe_thumb.lock().unwrap_or_else(|e| e.into_inner());
        (p.0 == url && !p.1.is_empty()).then(|| p.1.clone())
    }

    pub(crate) fn start_probe(&mut self, url: String) {
        if !is_download_url(&url) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.probe_rx = Some(rx);
        // The same link in another quality keeps its list.
        if self.add_sides_of != url {
            self.add_yt_sides.clear();
            self.add_sides_of = url.clone();
        }
        self.probing = true;
        self.probe_size = None;
        self.probe_name = None;
        let ua = if self.user_agent.trim().is_empty() {
            format!("download_craft/{}", crate::model::APP_VERSION)
        } else {
            self.user_agent.clone()
        };
        let opts = EngineOpts {
            user_agent: ua,
            timeout_secs: self.timeout_secs,
            proxy_url: self.proxy_url.clone(),
            quality_pref: self.add_quality_full(),
            ..Default::default()
        };
        let picture = self.probe_thumb.clone();
        self.rt.spawn(async move {
            let out = match opts.build_client() {
                Ok(client) => {
                    let (mut total, _, ctype, mut disp) =
                        crate::engine::probe(&client, &opts, &url).await;
                    // A playlist's length is its text, never the video size.
                    if crate::engine::is_stream_manifest(&url, ctype.as_deref(), "") {
                        total = None;
                    }
                    // A YouTube video: the watch page's own length is never
                    // the video's. Its title and qualities come first (no
                    // stream to unlock: quick and dependable), then the
                    // app's own reader names the size of the chosen quality.
                    let mut sides = Vec::new();
                    if is_youtube_video_link(&url) {
                        total = None;
                        let facts = match tokio::time::timeout(std::time::Duration::from_secs(20), crate::youtube::video_facts(&client, &url)).await {
                            Ok(Ok(f)) => Some(f),
                            // The watch page could not be read: the title
                            // alone, from oEmbed.
                            _ => match crate::engine::youtube_id(&url) {
                                Some(id) => crate::youtube::oembed_title(&client, &id).await.map(|t| (t, Vec::new())),
                                None => None,
                            },
                        };
                        if let Some((title, s)) = facts {
                            sides = s.clone();
                            // "- YouTube": the page of a video that is not there.
                            let placeholder = title.trim().trim_start_matches('-').trim().eq_ignore_ascii_case("youtube");
                            if !title.trim().is_empty() && !title.starts_with("youtube_") && !placeholder {
                                let ext = match crate::engine::split_part(&crate::engine::split_extras(&opts.quality_pref).0).0.to_ascii_lowercase().as_str() {
                                    "mp3" => "mp3",
                                    "m4a" => "m4a",
                                    "aac" => "aac",
                                    _ => "mp4",
                                };
                                disp = Some(crate::engine::sanitize_filename(&format!("{}.{ext}", title.trim())));
                            }
                            // The name and qualities show now; the size of
                            // the chosen quality follows when it is known.
                            let _ = tx.send((None, disp.clone(), s, false));
                        }
                        if crate::youtube::own_reader_allowed(&opts) {
                            if let Ok((size, title)) = crate::youtube::peek(&client, &opts, &url).await {
                                total = size;
                                if !title.trim().is_empty() {
                                    disp = Some(crate::engine::sanitize_filename(&title));
                                }
                            }
                        }
                    }
                    // A post on Facebook, Instagram, TikTok or X: read as its
                    // download reads it. The page's own length is no size.
                    let post = !is_youtube_video_link(&url) && crate::engine::is_post_link(&url);
                    if post {
                        total = None;
                        let named = |f: &crate::engine::PostFacts| Some(f.file_name(&opts.quality_pref)).filter(|n| !n.is_empty());
                        let early = |f: &crate::engine::PostFacts| {
                            if !f.thumb.is_empty() {
                                *picture.lock().unwrap_or_else(|e| e.into_inner()) = (url.clone(), f.thumb.clone());
                            }
                            let _ = tx.send((None, named(f), f.sides.clone(), false));
                        };
                        if let Some(f) = crate::engine::post_facts(&client, &opts, &url, early).await {
                            total = f.size;
                            disp = named(&f).or(disp);
                            sides = f.sides;
                        }
                    }
                    // Page URLs (YouTube watch / generic video pages) answer
                    // HEAD with HTML and no length → resolve the media stream
                    // first so the dialog shows the real size + title (IDM-style).
                    let is_page = ctype
                        .as_deref()
                        .map(|c| c.contains("text/html"))
                        .unwrap_or(false)
                        || url.contains("youtube.com")
                        || url.contains("youtu.be");
                    if total.is_none() && is_page && !post {
                        let shared =
                            std::sync::Arc::new(crate::engine::SharedState::new());
                        if let Some(hit) = crate::engine::resolve_media(&client, &opts, &url, &shared).await
                        {
                            let (t2, _, _, _) =
                                crate::engine::probe(&client, &opts, &hit.url).await;
                            if total.is_none() {
                                total = t2;
                            }
                            // Pair audio adds to the finished size when the
                            // menu choice merges (IDM shows the merged total).
                            if let Some(pair) = hit.pair_url.filter(|p| p.starts_with("http")) {
                                let (ta, _, _, _) =
                                    crate::engine::probe(&client, &opts, &pair).await;
                                if let (Some(a), Some(b)) = (total, ta) {
                                    total = Some(a.saturating_add(b));
                                } else {
                                    total = total.or(ta);
                                }
                            }
                            if !hit.title.trim().is_empty()
                                && disp
                                    .as_deref()
                                    .map_or(true, crate::engine::weak_capture_name)
                            {
                                // A resolved title beats a capture-supplied
                                // one only when that one is meaningless
                                // ("50k", "videoplayback"): a real server
                                // filename still wins.
                                disp = Some(crate::engine::title_filename(&hit.title, None));
                            }
                        }
                    }
                    (total, disp, sides, true)
                }
                Err(_) => (None, None, Vec::new(), true),
            };
            let _ = tx.send(out);
        });
    }
    /// Start a site-grabber crawl on the Tokio runtime (P3.1).
    pub(crate) fn start_grab(&mut self) {
        let url = self.grab_url.trim().to_string();
        if !is_download_url(&url) {
            self.grab_notice = "Need an http(s) page URL.".to_string();
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.grab_rx = Some(rx);
        self.grab_busy = true;
        self.grab_results.clear();
        self.grab_notice.clear();
        let exts = crate::grabber::all_exts(&crate::grabber::parse_ext_list(&self.grab_exts));
        let depth = if self.grab_depth { self.grab_levels.clamp(1, 5) } else { 0 };
        let stay = self.grab_stay;
        let ua = if self.user_agent.trim().is_empty() {
            format!("download_craft/{}", crate::model::APP_VERSION)
        } else {
            self.user_agent.clone()
        };
        // Settings -> Site logins also open pages behind a login.
        let (username, password) = crate::model::login_for(&url).unwrap_or_default();
        let opts = EngineOpts {
            user_agent: ua,
            timeout_secs: self.timeout_secs,
            proxy_url: self.proxy_url.clone(),
            username,
            password,
            ..Default::default()
        };
        self.rt.spawn(async move {
            let out = match opts.build_client() {
                Ok(client) => crate::grabber::grab_site(&client, &opts, &url, &exts, depth, stay, crate::grabber::MAX_PAGES_DEFAULT * (depth.max(1) * 2))
                    .await
                    .map_err(|e| e.to_string()),
                Err(e) => Err(format!("{e:#}")),
            };
            let _ = tx.send(out);
        });
    }

    /// Queue all grabber results through the same dedupe + dest-clash
    /// refresh path as every other capture (P4): re-grabs refresh stale
    /// links instead of colliding, and the queue starts when running.
    pub(crate) fn queue_grab_results(&mut self) {
        let picked: Vec<crate::grabber::GrabLink> = self
            .grab_shown()
            .into_iter()
            .filter(|&i| self.grab_sel.get(i).copied().unwrap_or(false))
            .filter_map(|i| self.grab_results.get(i).cloned())
            .collect();
        if picked.is_empty() {
            self.grab_notice = "Tick the files to download first.".to_string();
            return;
        }
        let mut n = 0;
        for l in picked {
            // A name the page gave (a picture's caption) is a file name only
            // with an extension; otherwise the link or the server names it.
            let has_ext = l.name.rsplit_once('.').is_some_and(|(_, e)| !crate::grabber::kind_of_ext(e).is_empty());
            let fname = has_ext.then(|| crate::model::apply_rename_template(&self.rename_template, &l.name, &l.url));
            if self.queue_url(l.url.clone(), fname, false, None) {
                n += 1;
                if let Some(d) = self.downloads.iter_mut().rev().find(|d| d.url == l.url) {
                    if d.referer.is_empty() {
                        d.referer = l.page.clone();
                    }
                    d.page_url = l.page.clone();
                    // Found in the browser: if the server refuses the app,
                    // the browser page fetches it (signed-in pages).
                    if l.from_browser && d.browser.is_none() {
                        d.browser = Some(crate::model::BrowserContext { from_extension: true, ..Default::default() });
                    }
                }
            }
        }
        self.save_queue();
        if self.queue_running {
            self.fill_next();
        }
        self.push_log(format!("Grabber queued {n} file(s)."));
        self.grab_notice = format!("{n} file{} added to the list.", if n == 1 { "" } else { "s" });
    }

    /// The results the type filter shows (indexes into `grab_results`).
    pub(crate) fn grab_shown(&self) -> Vec<usize> {
        let kind = self.grab_preset.checked_sub(1).and_then(|k| crate::grabber::KINDS.get(k)).map(|k| k.0);
        self.grab_results
            .iter()
            .enumerate()
            .filter(|(_, l)| kind.is_none_or(|k| l.kind == k))
            .map(|(i, _)| i)
            .collect()
    }

    /// Recompute the live scheduler cap from speed windows (P3.4).
    /// u64::MAX = no window active (per-download caps apply as usual).
    pub(crate) fn refresh_speed_limit(&self) {
        let window = if self.speed_windows_on {
            let now = chrono::Local::now();
            let now_min = (now.format("%H").to_string().parse::<u16>().unwrap_or(0)) * 60
                + now.format("%M").to_string().parse::<u16>().unwrap_or(0);
            self.speed_windows
                .iter()
                .find(|w| w.active_at(now_min))
                .map(|w| w.limit_kbps * 1024)
                .filter(|v| *v > 0)
        } else {
            None
        };
        // The global limit travels live too: tasks start without a frozen
        // copy of it, so changing it (progress window, slider, Unlimited)
        // reaches downloads already running instead of only the next ones.
        // "Only while I'm using the computer": after a minute without mouse
        // or keyboard, full speed.
        let away = crate::model::ui_pref_bool("limit_only_active", false) && crate::platform::idle_secs() >= 60;
        let global = Some(self.speed_limit_kbps * 1024).filter(|v| *v > 0 && !away);
        let v = match (global, window) {
            (Some(g), Some(w)) => g.min(w),
            (Some(g), None) => g,
            (None, Some(w)) => w,
            (None, None) => u64::MAX, // no cap at all
        };
        self.speed_limit_live.store(v, Ordering::SeqCst);
    }

    /// One-line status for the Speed windows section.
    pub(crate) fn speed_window_status(&self) -> String {
        if !self.speed_windows_on {
            return "Windows off — global limit applies.".to_string();
        }
        let now = chrono::Local::now();
        let now_min = now.format("%H").to_string().parse::<u16>().unwrap_or(0) * 60
            + now.format("%M").to_string().parse::<u16>().unwrap_or(0);
        match self.speed_windows.iter().find(|w| w.active_at(now_min)) {
            Some(w) if w.limit_kbps == 0 => {
                format!("Active now: {}–{} full speed.", w.start, w.end)
            }
            Some(w) => format!("Active now: {}–{} at {} KB/s.", w.start, w.end, w.limit_kbps),
            None => "No window active right now.".to_string(),
        }
    }

    /// The OS caption is off (`main.rs`), so these edge strips do what the
    /// native frame used to: a resize cursor on hover and a resize drag on
    /// press. A maximized window has no edges to grab.
    ///
    /// Corners come first, so a press in a corner is never taken by one of
    /// the straight edges, and only the first matching zone is acted on.
    pub(crate) fn handle_window_edges(&mut self, ctx: &egui::Context) {
        use egui::viewport::ResizeDirection as Dir;
        if self.os_caption || ctx.input(|i| i.viewport().maximized.unwrap_or(false)) {
            return;
        }
        let Some(q) = self.man.pos() else {
            return;
        };
        let r = ctx.screen_rect();
        let z = 5.0;
        let c = 12.0;
        let over = |a: egui::Pos2, b: egui::Pos2| egui::Rect::from_min_max(a, b);
        let zones: [(egui::Rect, Dir, egui::CursorIcon); 8] = [
            (over(r.min, egui::pos2(r.min.x + c, r.min.y + c)), Dir::NorthWest, egui::CursorIcon::ResizeNorthWest),
            (over(egui::pos2(r.max.x - c, r.min.y), egui::pos2(r.max.x, r.min.y + c)), Dir::NorthEast, egui::CursorIcon::ResizeNorthEast),
            (over(egui::pos2(r.min.x, r.max.y - c), egui::pos2(r.min.x + c, r.max.y)), Dir::SouthWest, egui::CursorIcon::ResizeSouthWest),
            (over(egui::pos2(r.max.x - c, r.max.y - c), r.max), Dir::SouthEast, egui::CursorIcon::ResizeSouthEast),
            (over(egui::pos2(r.min.x + c, r.min.y), egui::pos2(r.max.x - c, r.min.y + z)), Dir::North, egui::CursorIcon::ResizeNorth),
            (over(egui::pos2(r.min.x + c, r.max.y - z), egui::pos2(r.max.x - c, r.max.y)), Dir::South, egui::CursorIcon::ResizeSouth),
            (over(egui::pos2(r.min.x, r.min.y + c), egui::pos2(r.min.x + z, r.max.y - c)), Dir::West, egui::CursorIcon::ResizeWest),
            (over(egui::pos2(r.max.x - z, r.min.y + c), egui::pos2(r.max.x, r.max.y - c)), Dir::East, egui::CursorIcon::ResizeEast),
        ];
        for (rect, ..) in &zones {
            self.man.note(rect);
        }
        for (rect, dir, icon) in zones {
            if rect.contains(q) {
                ctx.set_cursor_icon(icon);
                if self.man.press_started_in(&rect) {
                    crate::platform::begin_resize(&ctx, dir);
                }
                return;
            }
        }
    }

    /// Send the window to the tray (the title bar's close button, or the OS
    /// close while the tray is on). Parking, not hiding: a hidden window
    /// stops painting, which freezes transfers and the browser inbox.
    /// True from the second frame on: the native window and its handle
    /// exist by then.
    pub(crate) fn frame_count_for_startup(&mut self) -> bool {
        self.startup_frames = self.startup_frames.saturating_add(1);
        self.startup_frames >= 2
    }

    /// Started at sign-in on Linux: minimized at once, and into the tray when
    /// the panel is up (it often starts after the programs). Given up when
    /// the window was opened meanwhile, or after half a minute.
    #[cfg(target_os = "linux")]
    pub(crate) fn start_hidden_on_linux(&mut self, ctx: &egui::Context) {
        static SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        if !self.start_hidden {
            return;
        }
        let first = SINCE.get().is_none();
        let since = SINCE.get_or_init(std::time::Instant::now);
        if first {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
        }
        let opened = since.elapsed().as_secs() >= 2 && ctx.input(|i| i.viewport().focused) == Some(true);
        if self.close_to_tray && self.tray.is_some() && !opened {
            self.start_hidden = false;
            crate::tray::park();
        } else if !self.close_to_tray || opened || since.elapsed().as_secs() > 30 {
            self.start_hidden = false;
        }
    }

    pub(crate) fn park_to_tray(&mut self) {
        crate::tray::park();
        // Say where the window went the first time, or a vanish reads as a
        // crash (the tray icon is easy to miss). Once per run.
        static HID_HINT: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !HID_HINT.swap(true, std::sync::atomic::Ordering::SeqCst) {
            notify(
                "Download Craft is still running",
                "In the tray — left-click its icon to reopen, right-click for Exit.",
            );
        }
    }
}
