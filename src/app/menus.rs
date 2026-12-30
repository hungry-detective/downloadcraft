//! Menus and row actions, and the dialog that refreshes a dead link.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// Leftover chunk files for a destination (single + segmented parts).
    pub(crate) fn part_files(dest: &std::path::Path) -> Vec<std::path::PathBuf> {
        let mut out = vec![dest.with_extension("dcpart")];
        for i in 0..16 {
            out.push(dest.with_extension(format!("dcpart{i}")));
        }
        out.extend(crate::engine::partial_paths(dest));
        out
    }

    pub(crate) fn redownload(&mut self, id: u64) {
        // Its file belongs to another row too: a new copy beside it, so
        // nothing of the other one is deleted.
        if self.file_is_anothers(id) {
            self.cancel_task(id);
            let taken: Vec<std::path::PathBuf> = self.downloads.iter().map(|d| crate::engine::path_key(&d.dest_path())).collect();
            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                if let Some(n) = crate::model::next_free_name(&d.dest_path(), |p| p.exists() || taken.contains(&crate::engine::path_key(p))) {
                    d.filename = n;
                }
                d.downloaded_bytes = 0;
                d.total_bytes = None;
                d.status = Status::Queued;
            }
            self.save_queue();
            self.start(id);
            return;
        }
        self.cancel_task(id);
        let Some(dest) = self.downloads.iter().find(|d| d.id == id).map(|d| d.dest_path()) else { return };
        let parts = Self::part_files(&dest);
        // Starts again from nothing, under the same name: everything this
        // download left goes first (the file, the engine's parts, a video's
        // work folder, yt-dlp's unfinished files, which yt-dlp would simply
        // have continued). The stopped transfer lets go of them a moment
        // later, so this retries, then asks for the start; the row waits
        // Paused meanwhile, so the queue does not start it early (an early
        // start saw the old file and saved as `name (1)`).
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.downloaded_bytes = 0;
            d.total_bytes = None;
            d.speed_bps = 0.0;
            d.status = Status::Paused;
        }
        self.save_queue();
        self.push_log(format!("Downloading #{id} again from the start…"));
        crate::threads::go(move || {
            for _ in 0..40 {
                if dest.is_file() {
                    let _ = std::fs::remove_file(&dest);
                }
                for p in &parts {
                    let _ = std::fs::remove_file(p);
                }
                crate::engine::remove_partial(&dest);
                crate::engine::remove_ytdlp_partials(&dest);
                let left = dest.is_file()
                    || parts.iter().any(|p| p.exists())
                    || crate::engine::has_partial(&dest)
                    || crate::engine::has_work_dirs(&dest)
                    || crate::engine::has_ytdlp_partials(&dest);
                if !left {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(250));
            }
            crate::confirm::request_start(&[id]);
        });
    }

    /// Re-queue every failed item and pump the queue. Real action behind
    /// the Tasks-menu / toolbar entry (no placeholder controls).
    pub(crate) fn retry_all_failed(&mut self) {
        let mut n = 0;
        for d in self.downloads.iter_mut() {
            if matches!(d.status, Status::Failed(_)) {
                d.status = Status::Queued;
                n += 1;
            }
        }
        if n > 0 {
            self.queue_running = true;
            self.fill_next();
            self.push_log(format!("Re-queued {n} failed item(s)."));
            self.save_queue();
        } else {
            self.push_log("Nothing failed — nothing to retry.");
        }
    }

    /// Menu/dropdown action codes shared by the menubar and popups.
    /// 1 add, 2 folder, 4/5/6/7 tasks, 8 queues, 9 settings, 10 about,
    /// 11/12 import/export, 13 retry-failed, 14 exit, 19/20/22 themes.
    pub(crate) fn do_menu_act(&mut self, ctx: &egui::Context, act: u8) {
        self.diag_acts += 1;
        match act {
            71 => {
                let on = crate::model::ui_pref_bool("preview_pane", false);
                crate::model::ui_pref_set_bool("preview_pane", !on);
            }
            // Column titles: icons on / off (the same switch as Settings →
            // Appearance → Download list).
            // The header menu's column ticks: show or hide that column.
            62..=70 => {
                if let Some(c) = SortCol::ALL.get((act - 62) as usize).copied() {
                    if let Some(i) = self.col_hidden.iter().position(|h| *h == c) {
                        self.col_hidden.remove(i);
                    } else {
                        self.col_hidden.push(c);
                    }
                    let keys: Vec<&str> = self.col_hidden.iter().map(|c| c.key()).collect();
                    crate::model::ui_pref_set_str("hidden_cols", &keys.join(","));
                }
                self.hdr_menu = None;
            }
            61 => {
                self.hide_col_icons = !self.hide_col_icons;
                crate::model::ui_pref_set_bool("hide_col_icons", self.hide_col_icons);
                self.hdr_menu = None;
            }
            1 => {
                self.add_url.clear();
                self.add_file.clear();
                self.add_checksum.clear();
                self.add_part_from.clear();
                self.add_part_to.clear();
                self.add_quality.clear();
                self.clear_add_credentials();
                self.show_add = true;
            }
            2 => {
                open_path(std::path::Path::new(&self.add_dir), false);
            }
            4 => {
                for id in self.selected_ids() {
                    self.resume(id);
                }
            }
            5 => {
                for id in self.selected_ids() {
                    self.pause_by_hand(id);
                }
            }
            6 => {
                for id in self.selected_ids() {
                    self.remove(id);
                }
            }
            7 => {
                let ids: Vec<u64> = self
                    .downloads
                    .iter()
                    .filter(|d| matches!(d.status, Status::Completed))
                    .map(|d| d.id)
                    .collect();
                for id in ids {
                    self.remove(id);
                }
            }
            8 => crate::queues_window::spawn(),
            9 => Self::open_settings_window(),
            10 => crate::about::spawn(),
            30 => crate::history::spawn(),
            34 => crate::stats_window::spawn(),
            31 => crate::subs::spawn(),
            32 => crate::hf::spawn(""),
            33 => crate::basket::spawn_basket(),
            25 => crate::setup::spawn(false),
            11 => self.import_list(),
            12 => self.export_list(),
            13 => self.retry_all_failed(),
            23 => self.start_queue(),
            24 => self.stop_queue(),
            14 => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            38 => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Theme", &["json", "yaml", "yml"]).pick_file() {
                    match crate::theme_files::add(&p) {
                        Ok(key) => {
                            let (_, mode) = crate::skins::split(&self.theme);
                            self.theme = crate::skins::join(&key, mode);
                            self.save_ui_state();
                            self.push_log("Theme added.");
                        }
                        Err(e) => self.push_log(format!("Add a theme file: {e}")),
                    }
                }
            }
            39 => {
                if let Some(d) = crate::theme_files::folder() {
                    open_path(&d, false);
                }
            }
            19..=22 | 26..=29 | 40..=59 => {
                self.theme = Self::theme_for_act(&self.theme, act);
                self.theme_preview = None;
                self.save_ui_state();
            }
            _ => {}
        }
    }

    /// The theme key after Theme-menu entry `act`: a mode keeps the look,
    /// a look keeps the mode.
    pub(crate) fn theme_for_act(theme: &str, act: u8) -> String {
        let (look, mode) = crate::skins::split(theme);
        match act {
            19 => crate::skins::join(look, "system"),
            20 => crate::skins::join(look, "dark"),
            21 => crate::skins::join(look, "black"),
            22 => crate::skins::join(look, "light"),
            26 => crate::skins::join("craft", mode),
            27 => crate::skins::join("pelican", mode),
            28 => crate::skins::join("petal", mode),
            29 => crate::skins::join("classic", mode),
            40..=59 => crate::theme_files::list()
                .get((act - 40) as usize)
                .map(|e| crate::skins::join(&e.key, mode))
                .unwrap_or_else(|| theme.to_string()),
            _ => theme.to_string(),
        }
    }

    /// Dropdown items per menubar menu. `(label, act)`; `("", 0)` renders
    /// a separator row.
    pub(crate) fn menu_items(menu: u8) -> Vec<(String, u8)> {
        match menu {
            0 => vec![
                ("Add URL".into(), 1),
                ("Open download folder".into(), 2),
                (String::new(), 0),
                ("Import URL list (.txt)…".into(), 11),
                ("Export list (.txt)…".into(), 12),
                (String::new(), 0),
                ("Exit".into(), 14),
            ],
            1 => vec![
                ("Start selected".into(), 4),
                ("Pause selected".into(), 5),
                ("Retry all failed".into(), 13),
                (String::new(), 0),
                ("Start queue".into(), 23),
                ("Stop queue".into(), 24),
                ("Remove selected".into(), 6),
                ("Clear finished".into(), 7),
            ],
            2 => vec![
                ("Open Queues".into(), 8),
                ("Download history".into(), 30),
                ("Statistics".into(), 34),
                ("YouTube subscriptions".into(), 31),
                ("Hugging Face model…".into(), 32),
                ("Drop Basket".into(), 33),
                ("Settings".into(), 9),
            ],
            3 => vec![
                ("Mode".into(), 0),
                ("System".into(), 19),
                ("Dark".into(), 20),
                ("AMOLED".into(), 21),
                ("Light".into(), 22),
                (String::new(), 0),
                ("Layout".into(), 0),
                ("Craft".into(), 26),
                ("Classic".into(), 29),
                ("Petal".into(), 28),
                ("Pelican".into(), 27),
            ]
            .into_iter()
            .chain({
                // Theme files from the themes folder, then managing them.
                let files = crate::theme_files::list();
                let mut v: Vec<(String, u8)> = Vec::new();
                if !files.is_empty() {
                    v.push((String::new(), 0));
                    v.push(("Theme files".into(), 0));
                    for (i, e) in files.iter().enumerate() {
                        v.push((e.name.clone(), 40 + i as u8));
                    }
                }
                v.push((String::new(), 0));
                v.push((if crate::model::ui_pref_bool("preview_pane", false) { "Hide preview pane" } else { "Show preview pane" }.into(), 71));
                v.push((String::new(), 0));
                v.push(("Add a theme file…".into(), 38));
                v.push(("Open themes folder".into(), 39));
                v
            })
            .collect(),
            // Pelican's title bar has one "Menu": File, Tasks and Tools
            // under headings (queues, Settings and the layouts are in the
            // side list, More and Settings, so it fits a small window).
            5 => {
                let keep: [(&str, &[u8]); 3] = [("File", &[1, 2, 11, 12, 14]), ("Tasks", &[4, 5, 13, 7]), ("Tools", &[30, 31, 32, 33])];
                let mut v: Vec<(String, u8)> = Vec::new();
                for (m, (head, acts)) in keep.iter().enumerate() {
                    if m > 0 {
                        v.push((String::new(), 0));
                    }
                    v.push((head.to_string(), 0));
                    v.extend(Self::menu_items(m as u8).into_iter().filter(|(l, a)| !l.is_empty() && acts.contains(a)));
                }
                v
            }
            // Pelican's "More" tool.
            6 => vec![
                ("Start queue".into(), 23),
                ("Stop queue".into(), 24),
                ("Retry all failed".into(), 13),
                (String::new(), 0),
                ("Open download folder".into(), 2),
                ("Download history".into(), 30),
                ("Statistics".into(), 34),
                ("Import URL list (.txt)…".into(), 11),
                ("Export list (.txt)…".into(), 12),
            ],
            _ => vec![("Get ready…".into(), 25), ("About".into(), 10)],
        }
    }

    /// Row action dispatcher (driven by process_hits).
    pub(crate) fn do_row_act(&mut self, act: RowAct, id: u64) {
        self.diag_acts += 1;
        // Rows the user checked: bulk actions act on all of them when the
        // clicked row is part of the selection, so "remove several files"
        // works from the right-click menu too.
        let sel = self.selected_ids();
        let bulk = sel.len() > 1 && sel.contains(&id);
        match act {
            RowAct::Resume => {
                if bulk {
                    for i in sel {
                        self.resume(i);
                    }
                } else {
                    self.resume(id)
                }
            }
            RowAct::Pause => {
                if bulk {
                    for i in sel {
                        self.pause_by_hand(i);
                    }
                } else {
                    self.pause_by_hand(id)
                }
            }
            RowAct::Details => {
                self.details_id = Some(id);
            }
            RowAct::Redownload => self.redownload(id),
            RowAct::Remove => {
                if bulk {
                    for i in sel {
                        self.remove(i);
                    }
                } else {
                    self.remove(id)
                }
            }
            RowAct::RemoveFile => {
                if bulk {
                    for i in sel {
                        self.remove_file(i);
                    }
                } else {
                    self.remove_file(id)
                }
            }
            RowAct::OpenFolder => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    open_path(&d.dest_path(), true);
                }
            }
            RowAct::TorrentFiles => crate::torrent_pick::spawn(id),
            RowAct::SendTo(i) => self.send_row_to(id, i as usize),
            RowAct::Preview => {
                // The list's numbers must be on disk for the preview server.
                self.save_queue();
                if let Err(e) = crate::preview::open(id) {
                    self.push_log(format!("Preview: {e}"));
                }
            }
            RowAct::SaveTorrent => {
                if let Some(src) = crate::torrent_pick::meta_path(&id.to_string()).filter(|p| p.is_file()) {
                    let name = self.downloads.iter().find(|d| d.id == id).map(|d| d.filename.clone()).unwrap_or_else(|| "download".into());
                    let stem = std::path::Path::new(&name).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or(name);
                    if let Some(to) = rfd::FileDialog::new().add_filter("Torrent", &["torrent"]).set_file_name(format!("{stem}.torrent")).save_file() {
                        match std::fs::copy(&src, &to) {
                            Ok(_) => self.push_log(format!("Saved {}", to.display())),
                            Err(e) => self.push_log(format!("Could not save the .torrent: {e}")),
                        }
                    }
                }
            }
            RowAct::LocateFile => {
                let (start, name) = match self.downloads.iter().find(|d| d.id == id) {
                    Some(d) => (d.save_dir.clone(), d.filename.clone()),
                    None => return,
                };
                let mut dlg = rfd::FileDialog::new().set_title(format!("Where is {name} now?"));
                if std::path::Path::new(&start).is_dir() {
                    dlg = dlg.set_directory(&start);
                }
                if let Some(p) = dlg.pick_file() {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                        d.save_dir = p.parent().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                        d.filename = p.file_name().map(|x| x.to_string_lossy().to_string()).unwrap_or_default();
                    }
                    self.missing.remove(&id);
                    self.save_queue();
                    self.push_log(format!("#{id} now points at {}", p.display()));
                }
            }
            RowAct::TorrentMissing => {
                self.push_log(format!("Checking #{id}'s files and downloading the missing ones."));
                self.start(id);
            }
            RowAct::OpenFile => {
                if self.missing.contains(&id) {
                    self.push_log("The file is not there any more. Redownload it, or use Find the file.");
                } else if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    open_path(&d.dest_path(), false);
                }
            }
            RowAct::CopyUrl => {
                if let Some(d) = self.downloads.iter().find(|d| d.id == id) {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(d.url.clone());
                    }
                    self.push_log("URL copied to clipboard.");
                }
            }
            RowAct::VerifyChecksum => self.verify_checksum(id),
            RowAct::MoveToQueue(i) => {
                let name = if i == 0 { String::new() } else { self.queues.get(i as usize - 1).map(|q| q.name.clone()).unwrap_or_default() };
                let ids = if bulk { sel } else { vec![id] };
                for d in self.downloads.iter_mut().filter(|d| ids.contains(&d.id)) {
                    d.queue = name.clone();
                }
                self.save_queue();
                self.push_log(format!("Moved {} row(s) to queue {}.", ids.len(), if name.is_empty() { "Main" } else { &name }));
            }
            RowAct::OneByOne => self.download_one_by_one(),
            RowAct::ZipPick => self.open_zip_pick(id),
            RowAct::ShowProgress => { let _ = Self::spawn_progress(id); }
            RowAct::Extract => {
                if let Some(path) = self.downloads.iter().find(|d| d.id == id).map(|d| d.dest_path()) {
                    self.extract_archive(&path, true);
                }
            }
            RowAct::Convert(kind) => self.convert(id, kind),
            RowAct::RefreshAddress => self.open_refresh(id, None),
            RowAct::FixIt => {
                for i in if bulk { sel } else { vec![id] } {
                    self.fix_row(i);
                }
            }
        }
    }

    /// Opens the "Refresh download address" window for row `id` and starts
    /// waiting (10 minutes) for the next link the browser sends, as IDM does.
    /// `reason` says why when a resume failed on a dead link.
    pub(crate) fn open_refresh(&mut self, id: u64, reason: Option<String>) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
        crate::model::set_refresh_wait(Some(crate::model::RefreshWait {
            id,
            until: chrono::Local::now().timestamp() + 10 * 60,
        }));
        self.refresh_dlg = Some(RefreshDlg {
            id,
            name: d.filename.clone(),
            page: d.page(),
            reason,
            new_url: String::new(),
            error: None,
            opened: std::time::Instant::now(),
        });
    }

    /// The link typed or pasted into the refresh window takes the row's
    /// place; the bytes already on disk are kept and the row resumes.
    pub(crate) fn apply_typed_link(&mut self) {
        let Some(dlg) = self.refresh_dlg.as_mut() else { return };
        let url = dlg.new_url.trim().to_string();
        if !(url.starts_with("http://") || url.starts_with("https://") || url.starts_with("ftp://")) {
            dlg.error = Some("Paste a link that starts with http:// or https://".into());
            return;
        }
        let id = dlg.id;
        crate::model::set_refresh_wait(None);
        self.refresh_dlg = None;
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        let dest = d.dest_path();
        d.url = url.clone();
        if matches!(d.status, Status::Failed(_)) {
            d.status = Status::Paused;
        }
        let name = d.filename.clone();
        crate::model::rebind_resume(&dest, &url);
        self.save_queue();
        self.push_log(format!("Refresh address: new link for {name} - continuing."));
        self.resume(id);
    }

    /// The "Refresh download address" window: a card in the app's style with
    /// the refresh icon, what happened, the two ways to get a new link
    /// (click it again in the browser, or paste it) and Cancel.
    pub(crate) fn draw_refresh_dialog(&mut self, ctx: &egui::Context) {
        let Some(dlg) = self.refresh_dlg.as_ref() else { return };
        // The row went away, or the wait ran out.
        let left = (10 * 60) as i64 - dlg.opened.elapsed().as_secs() as i64;
        if left <= 0 || !self.downloads.iter().any(|d| d.id == dlg.id) {
            crate::model::set_refresh_wait(None);
            self.refresh_dlg = None;
            return;
        }
        let (name, page, reason, error) = (dlg.name.clone(), dlg.page.clone(), dlg.reason.clone(), dlg.error.clone());
        let mut new_url = dlg.new_url.clone();
        let w = modal_width(ctx, 460.0);
        egui::Window::new("refresh_modal")
            .id(egui::Id::new("refresh_modal"))
            .order(egui::Order::Foreground)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .title_bar(false)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(w, 0.0))
            .frame(
                egui::Frame::new()
                    .fill(pl().modal_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pl().modal_bd))
                    .corner_radius(12.0)
                    .inner_margin(egui::Margin::ZERO),
            )
            .show(ctx, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing.y = 0.0;
                // ---- title bar: refresh icon · title · close ----
                let (bar, _) = ui.allocate_exact_size(egui::vec2(w, 44.0), egui::Sense::hover());
                let p = ui.painter().clone();
                p.line_segment(
                    [egui::pos2(bar.min.x, bar.max.y - 0.5), egui::pos2(bar.max.x, bar.max.y - 0.5)],
                    egui::Stroke::new(1.0_f32, pl().modal_bd),
                );
                let tile = egui::Rect::from_center_size(egui::pos2(bar.min.x + 26.0, bar.center().y), egui::vec2(28.0, 28.0));
                p.rect_filled(tile, 8.0, mix(pl().modal_bg, pl().primary, 0.18));
                line_icon(&p, tile.center(), 16.0, "Updates", pl().primary);
                p.stext(
                    egui::pos2(bar.min.x + 50.0, bar.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Refresh download address",
                    crate::fonts::semi(12.5),
                    pl().txt,
                );
                let close_r = egui::Rect::from_center_size(egui::pos2(bar.max.x - 22.0, bar.center().y), egui::vec2(25.0, 25.0));
                let close_hover = self.man.hover(&close_r);
                if close_hover {
                    p.rect_filled(close_r, 6.0, pl().surface_lt);
                }
                p.stext(close_r.center(), egui::Align2::CENTER_CENTER, "\u{e5cd}", crate::fonts::icon(14.0), if close_hover { pl().txt } else { pl().dim });
                self.hits.push((HitKind::Btn(ButtonId::RfCancel), close_r));

                egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 14 }).show(ui, |ui| {
                    let row_w = w - 32.0;
                    ui.set_width(row_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    // The file, with its type icon.
                    let (file_r, _) = ui.allocate_exact_size(egui::vec2(row_w, 40.0), egui::Sense::hover());
                    let p = ui.painter().clone();
                    p.rect(file_r, 8.0, pl().surface, egui::Stroke::new(1.0_f32, mix(pl().modal_bg, pl().modal_bd, 0.45)), egui::StrokeKind::Inside);
                    let cat = crate::model::category_of(&name);
                    p.stext(egui::pos2(file_r.min.x + 20.0, file_r.center().y), egui::Align2::CENTER_CENTER, file_icon(cat), crate::fonts::icon(16.0), cat_color(cat));
                    let shown = truncate_to_width(&p, &name, crate::fonts::semi(11.5), pl().txt, row_w - 48.0);
                    crate::shaped::draw(&p, egui::pos2(file_r.min.x + 38.0, file_r.center().y), egui::Align2::LEFT_CENTER, &shown, crate::fonts::semi(11.5), pl().txt);
                    ui.add_space(10.0);
                    if let Some(r) = &reason {
                        ui.add(egui::Label::new(egui::RichText::new(format!("The link stopped working: {r}")).font(crate::fonts::reg(11.0)).color(pl().error)).wrap());
                        ui.add_space(6.0);
                    }
                    ui.add(egui::Label::new(
                        egui::RichText::new("Open the page you downloaded it from and click its download link again: the new link continues this download from where it stopped. Or paste a new link below.")
                            .font(crate::fonts::reg(11.0))
                            .color(pl().dim),
                    ).wrap());
                    ui.add_space(10.0);
                    let r = dp_input(ui, "rf_url", &mut new_url, "Paste the new download link", row_w, false, false);
                    self.hits.push((HitKind::Field("rf_url"), r));
                    if let Some(e) = &error {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(e).font(crate::fonts::reg(10.5)).color(pl().error));
                    }
                    ui.add_space(8.0);
                    // Waiting for the browser, with the time left.
                    let (wait_r, _) = ui.allocate_exact_size(egui::vec2(row_w, 18.0), egui::Sense::hover());
                    let p = ui.painter().clone();
                    let t = ui.ctx().input(|i| i.time) as f32;
                    p.circle_filled(egui::pos2(wait_r.min.x + 5.0, wait_r.center().y), 3.5, pl().success.gamma_multiply(0.55 + 0.45 * (t * 3.0).sin().abs()));
                    p.stext(
                        egui::pos2(wait_r.min.x + 16.0, wait_r.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("Waiting for the new link from your browser… {}:{:02} left", left / 60, left % 60),
                        crate::fonts::reg(10.5),
                        pl().dim,
                    );
                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(egui::vec2(row_w, 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let r = dp_button(ui, &self.man, "Use link", true);
                        self.hits.push((HitKind::Btn(ButtonId::RfApply), r));
                        let r = dp_button(ui, &self.man, "Cancel", false);
                        self.hits.push((HitKind::Btn(ButtonId::RfCancel), r));
                        if url::Url::parse(&page).is_ok() {
                            let r = dp_button(ui, &self.man, "Open page", false);
                            self.hits.push((HitKind::Btn(ButtonId::RfOpen), r));
                        }
                    });
                });
            });
        if let Some(d) = self.refresh_dlg.as_mut() {
            d.new_url = new_url;
        }
    }

    /// A capture that arrived while a row waits for a fresh link: it becomes
    /// that row's link (cookies and browser context too), the bytes already
    /// downloaded are kept, and the row resumes.
    pub(crate) fn apply_refreshed_link(&mut self, id: u64, item: crate::native_host::InboxItem) {
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        if let (Some(have), Some(got)) = (d.total_bytes, item.size) {
            if have > 0 && got > 0 && have != got {
                self.push_log(format!("Refresh address: the new link is a different size ({got} vs {have} bytes) - ignored, still waiting."));
                return;
            }
        }
        crate::model::set_refresh_wait(None);
        if self.refresh_dlg.as_ref().is_some_and(|r| r.id == id) {
            self.refresh_dlg = None;
        }
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) else { return };
        let dest = d.dest_path();
        d.url = item.url.clone();
        if let Some(c) = item.cookie.filter(|c| !c.is_empty()) {
            d.cookie = c;
        }
        if let Some(p) = item.page_url.clone().filter(|p| p.starts_with("http")) {
            d.page_url = p;
        }
        if let Some(r) = item.referer.or(item.page_url).filter(|r| !r.is_empty()) {
            d.referer = r;
        }
        d.extra_headers = item.headers.unwrap_or_default();
        d.browser = item.browser;
        if matches!(d.status, Status::Failed(_)) {
            d.status = Status::Paused;
        }
        let name = d.filename.clone();
        crate::model::rebind_resume(&dest, &item.url);
        // A paused transfer still holds its connections' old link: stop it
        // (its bytes stay on disk) so the new start uses the new link and
        // continues from those bytes.
        if self.tasks.contains_key(&id) {
            self.cancel_task(id);
        }
        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
            d.downloaded_bytes = d.downloaded_bytes.max(crate::model::partial_bytes(&dest));
        }
        self.save_queue();
        self.push_log(format!("Refresh address: new link for {name} - continuing."));
        self.resume(id);
    }
}
