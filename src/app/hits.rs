//! Buttons, pop-up and right-click menus, and what each click does.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    pub(crate) fn do_button(&mut self, b: ButtonId) {
        self.diag_acts += 1;
        match b {
            ButtonId::RfOpen => {
                if let Some(page) = self.refresh_dlg.as_ref().map(|d| d.page.clone()) {
                    if let Ok(u) = url::Url::parse(&page) {
                        crate::platform::open_url(u.as_str());
                    }
                }
            }
            ButtonId::LoginGo => self.apply_login(),
            ButtonId::LoginCancel => self.login_dlg = None,
            ButtonId::RfApply => self.apply_typed_link(),
            ButtonId::RfCancel => {
                crate::model::set_refresh_wait(None);
                self.refresh_dlg = None;
            }
            ButtonId::AddPaste => {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    if let Ok(t) = cb.get_text() {
                        let t = t.trim().to_string();
                        if is_download_url(&t) {
                            self.add_url = t;
                        }
                    }
                }
            }
            ButtonId::AddFolder => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.add_dir = p.to_string_lossy().to_string();
                }
            }
            ButtonId::AddRefresh => {
                if !self.add_url.trim().is_empty() {
                    // Refresh (beside the name) asks for the name again: the
                    // answer replaces what the field holds.
                    self.add_file_auto = self.add_file.clone();
                    self.probe_done_for = self.add_url.trim().to_string();
                    self.start_probe(self.add_url.trim().to_string());
                }
            }
            ButtonId::AddAdv => self.add_adv = !self.add_adv,
            ButtonId::AddAdd => self.commit_add(false),
            ButtonId::AddDownload => self.commit_add(true),
            ButtonId::AddCancel => {
                self.show_add = false;
                self.add_focus_req = false;
            }
            ButtonId::GrabStart => self.start_grab(),
            ButtonId::GrabQueue => self.queue_grab_results(),
            ButtonId::GrabClose => {
                self.show_grabber = false;
            }
            // The type filter of the results (0 = all).
            ButtonId::GrabPresetPick(i) => {
                self.grab_preset = (i as usize).min(crate::grabber::KINDS.len());
            }
            ButtonId::GrabRow(i) => {
                if let Some(on) = self.grab_sel.get_mut(i as usize) {
                    *on = !*on;
                }
            }
            ButtonId::GrabAll => {
                let shown = self.grab_shown();
                let all_on = shown.iter().all(|&i| self.grab_sel.get(i).copied().unwrap_or(false));
                for i in shown {
                    if let Some(on) = self.grab_sel.get_mut(i) {
                        *on = !all_on;
                    }
                }
            }
            ButtonId::GrabMore => self.grab_more = !self.grab_more,
            ButtonId::GrabLevelsDown => self.grab_levels = self.grab_levels.saturating_sub(1).max(1),
            ButtonId::GrabLevelsUp => self.grab_levels = (self.grab_levels + 1).min(5),
            ButtonId::GrabSave => self.grab_save_project(),
            ButtonId::GrabPreset => {
                self.grab_preset = (self.grab_preset + 1) % 6;
                const PRESETS: &[&str] =
                    &["Mixed", "Video", "Audio", "Images", "Documents", "Archives"];
                self.grab_exts = crate::grabber::preset_exts(PRESETS[self.grab_preset]);
            }
            ButtonId::RuleAdd => {
                if self.folder_rules.len() < 8 {
                    self.folder_rules.push(crate::model::FolderRule {
                        exts: String::new(),
                        folder: String::new(),
                    });
                    self.save_ui_state();
                }
            }
            ButtonId::RuleReset => {
                self.folder_rules = crate::model::default_folder_rules();
                self.save_ui_state();
            }
            ButtonId::RuleDel(i) => {
                if i < self.folder_rules.len() {
                    self.folder_rules.remove(i);
                    self.save_ui_state();
                }
            }
            ButtonId::RuleUp(i) => {
                if i > 0 && i < self.folder_rules.len() {
                    self.folder_rules.swap(i - 1, i);
                    self.save_ui_state();
                }
            }
            ButtonId::RuleDown(i) => {
                if i + 1 < self.folder_rules.len() {
                    self.folder_rules.swap(i, i + 1);
                    self.save_ui_state();
                }
            }
            ButtonId::WinAdd => {
                if self.speed_windows.len() < 6 {
                    self.speed_windows.push(crate::model::SpeedWindow {
                        start: "02:00".to_string(),
                        end: "06:00".to_string(),
                        limit_kbps: 0,
                    });
                    self.save_ui_state();
                }
            }
            ButtonId::WinDel(i) => {
                if i < self.speed_windows.len() {
                    self.speed_windows.remove(i);
                    self.save_ui_state();
                }
            }
            ButtonId::UpdCheck => self.start_update_check(),
            ButtonId::UpdDownload => {
                self.update_auto = false;
                self.start_self_update();
            }
            ButtonId::UpdRestart => self.restart_for_update(),
            ButtonId::QStart => self.start_queue(),
            ButtonId::QStop => self.stop_queue(),
            ButtonId::QSchedReset => self.scheduler_started = false,
            ButtonId::QClose => {
                self.show_queues = false;
                self.save_ui_state();
            }
            ButtonId::SFolder => {
                if let Some(p) = rfd::FileDialog::new().pick_folder() {
                    self.add_dir = p.to_string_lossy().to_string();
                    self.save_ui_state();
                }
            }
            ButtonId::SChrome => self.pending_browser_install = Some("chrome".to_string()),
            ButtonId::SEdge => self.pending_browser_install = Some("edge".to_string()),
            ButtonId::SFirefox => self.pending_browser_install = Some("firefox".to_string()),
            ButtonId::SBrave => self.pending_browser_install = Some("brave".to_string()),
            ButtonId::SOpera => self.pending_browser_install = Some("opera".to_string()),
            ButtonId::SClose => {
                // Legacy in-app Settings close (Settings now lives in its own
                // window; kept so the match stays exhaustive).
                if self.add_dir.trim().is_empty() {
                    self.add_dir = dirs::download_dir()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
                }
                self.save_ui_state();
            }
            ButtonId::ThemeSystem => {
                self.theme = "system".to_string();
                self.save_ui_state();
            }
            ButtonId::ThemeDark => {
                self.theme = "dark".to_string();
                self.save_ui_state();
            }
            ButtonId::ThemeLight => {
                self.theme = "light".to_string();
                self.save_ui_state();
            }
            ButtonId::DResume => {
                if let Some(did) = self.details_id {
                    let paused = matches!(
                        self.downloads.iter().find(|d| d.id == did).map(|d| &d.status),
                        Some(Status::Paused)
                    );
                    if paused {
                        self.resume(did);
                    } else {
                        self.pause_by_hand(did);
                    }
                }
            }
            ButtonId::DClose => {
                self.save_queue();
                self.details_id = None;
                self.det_for = None;
            }
            ButtonId::DOpen => {
                if let Some(did) = self.details_id {
                    if let Some(d) = self.downloads.iter().find(|d| d.id == did) {
                        let path = d.dest_path();
                        // Finished file -> open it; gone/partial -> show the
                        // folder it lives (or will live) in.
                        open_path(&path, !path.exists());
                    }
                }
                // The file is open: the window has done its job.
                self.details_id = None;
                self.det_for = None;
            }
            ButtonId::DCopyAddr => {
                let url = self
                    .details_id
                    .and_then(|id| self.downloads.iter().find(|d| d.id == id))
                    .map(|d| d.url.clone());
                if let Some(url) = url {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(url);
                    }
                    self.push_log("Address copied to clipboard.");
                }
            }
            ButtonId::DCopyPage => {
                let url = self
                    .details_id
                    .and_then(|id| self.downloads.iter().find(|d| d.id == id))
                    .map(|d| page_url_of(&d.page()))
                    .filter(|u| !u.is_empty());
                if let Some(url) = url {
                    if let Ok(mut cb) = arboard::Clipboard::new() {
                        let _ = cb.set_text(url);
                    }
                    self.push_log("Web page copied to clipboard.");
                }
            }
            ButtonId::DMove => {
                if let Some(did) = self.details_id {
                    let info = self.downloads.iter().find(|d| d.id == did).map(|d| {
                        (
                            d.dest_path(),
                            d.filename.clone(),
                            d.save_dir.clone(),
                            matches!(d.status, Status::Completed),
                        )
                    });
                    if let Some((src, name, old_dir, finished)) = info {
                        if !finished {
                            self.push_log("Move: only finished files can be moved.");
                        } else if !src.exists() {
                            self.push_log("Move: the file is no longer at its saved location.");
                        } else {
                            let mut dlg = rfd::FileDialog::new().set_title("Move file to folder");
                            if !old_dir.is_empty() {
                                dlg = dlg.set_directory(&old_dir);
                            }
                            if let Some(dir) = dlg.pick_folder() {
                                let dst = dir.join(&name);
                                if dst == src {
                                    // Same folder: nothing to move.
                                } else if dst.exists() {
                                    self.push_log("Move: a file with that name already exists there.");
                                } else {
                                    let moved = std::fs::rename(&src, &dst).or_else(|_| {
                                        std::fs::copy(&src, &dst)
                                            .and_then(|_| std::fs::remove_file(&src))
                                    });
                                    match moved {
                                        Ok(_) => {
                                            if let Some(d) =
                                                self.downloads.iter_mut().find(|d| d.id == did)
                                            {
                                                d.save_dir = dir.to_string_lossy().to_string();
                                            }
                                            self.save_queue();
                                            self.push_log(format!(
                                                "Moved {name} to {}.",
                                                dir.to_string_lossy()
                                            ));
                                        }
                                        Err(e) => self.push_log(format!("Move failed: {e}")),
                                    }
                                }
                            }
                        }
                    }
                }
            }
            ButtonId::DOpenFolder => {
                if let Some(did) = self.details_id {
                    if let Some(d) = self.downloads.iter().find(|d| d.id == did) {
                        open_path(&d.dest_path(), true);
                    }
                }
                self.details_id = None;
                self.det_for = None;
            }
            ButtonId::DMore => self.det_more = !self.det_more,
            ButtonId::DVerify => {
                if let Some(did) = self.details_id {
                    self.verify_checksum(did);
                }
            }
            ButtonId::AbClose => self.show_about = false,
        }
    }

    /// Generic manual popup list. Records item hits; clicks dispatch from
    /// process_hits. Empty labels render as separators.
    #[allow(clippy::too_many_lines)]
    pub(crate) fn render_popup(
        &mut self,
        ctx: &egui::Context,
        area_id: &str,
        pos: egui::Pos2,
        width: f32,
        rows: Vec<(String, Option<HitKind>)>,
    ) {
        const H: f32 = 28.0;
        let h: f32 = rows
            .iter()
            .map(|(l, _)| if l.is_empty() { 9.0 } else { H })
            .sum::<f32>()
            + 12.0;
        let scr = ctx.screen_rect();
        let pos = egui::pos2(
            pos.x.min(scr.max.x - width - 8.0).max(8.0),
            pos.y.min(scr.max.y - h - 8.0).max(8.0),
        );
        egui::Area::new(egui::Id::new(area_id))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(pl().modal_bg)
                    .stroke(egui::Stroke::new(
                        1.0_f32,
                        pl().modal_bd,
                    ))
                    .corner_radius(radius())
                    .inner_margin(egui::Margin::same(6))
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        for (label, hit) in rows {
                            if label.is_empty() {
                                ui.add_space(3.0);
                                ui.separator();
                                ui.add_space(3.0);
                                continue;
                            }
                            if let Some(head) = label.strip_prefix(POPUP_HEAD) {
                                let (r, _) = ui.allocate_exact_size(egui::vec2(width - 12.0, 22.0), egui::Sense::hover());
                                ui.painter().stext(
                                    egui::pos2(r.min.x + 10.0, r.center().y + 2.0),
                                    egui::Align2::LEFT_CENTER,
                                    head,
                                    egui::FontId::proportional(10.5),
                                    pl().dim,
                                );
                                continue;
                            }
                            let (r, _) = ui.allocate_exact_size(
                                egui::vec2(width - 12.0, H),
                                egui::Sense::hover(),
                            );
                            if self.man.hover(&r) {
                                ui.painter().rect_filled(r, 4.0, pl().surface_lt);
                                // The Theme menu shows each look and mode
                                // live while the pointer is on it.
                                if area_id == "drop_menu" {
                                    if let Some(HitKind::MenuItem(a @ (19..=22 | 26..=29 | 40..=59))) = hit {
                                        self.theme_preview = Some(Self::theme_for_act(&self.theme, a));
                                    }
                                }
                            }
                            let (checked, label) = match label.strip_prefix(POPUP_CHECK) {
                                Some(rest) => (Some(true), rest.to_string()),
                                None => match label.strip_prefix(POPUP_INDENT) {
                                    Some(rest) => (Some(false), rest.to_string()),
                                    None => (None, label),
                                },
                            };
                            let mut tx = r.min.x + 10.0;
                            if let Some(on) = checked {
                                if on {
                                    ui.painter().stext(
                                        egui::pos2(r.min.x + 17.0, r.center().y),
                                        egui::Align2::CENTER_CENTER,
                                        MI_CHECK,
                                        crate::fonts::icon(15.0),
                                        pl().primary,
                                    );
                                }
                                tx = r.min.x + 30.0;
                            }
                            ui.painter().stext(
                                egui::pos2(tx, r.center().y),
                                egui::Align2::LEFT_CENTER,
                                label,
                                egui::FontId::proportional(12.5),
                                pl().txt,
                            );
                            if let Some(h) = hit {
                                self.hits.push((h, r));
                            }
                        }
                    });
            });
    }

    pub(crate) fn render_drop_menu(&mut self, ctx: &egui::Context, menu: u8) {
        // Position below the menubar button (recorded this frame).
        // Placed once when it opens, then kept: a Theme-menu preview of
        // another layout moves (or hides) the button it hangs from.
        let pos = match self.drop_anchor {
            Some((m, p)) if m == menu => p,
            _ => {
                let p = self
                    .hits
                    .iter()
                    .find(|(k, _)| matches!(k, HitKind::MenuBtn(m) if *m == menu))
                    .map(|(_, r)| egui::pos2(r.min.x, r.max.y + 4.0))
                    .unwrap_or(egui::pos2(100.0, 100.0));
                self.drop_anchor = Some((menu, p));
                p
            }
        };
        let rows = self.drop_rows(menu);
        // As wide as its longest entry needs (a theme file's name such as
        // "Gruvbox dark, medium" was cut off at a fixed width).
        let longest = ctx.fonts(|f| {
            rows.iter()
                .map(|(l, _)| f.layout_no_wrap(l.clone(), egui::FontId::proportional(13.0), egui::Color32::WHITE).size().x)
                .fold(0.0_f32, f32::max)
        });
        let width = (longest + 96.0).clamp(240.0, 420.0);
        self.render_popup(ctx, "drop_menu", pos, width, rows);
    }

    /// What the right-click menu offers for row `id`, grouped, with icons,
    /// the shortcuts the list really has, and two submenus.
    pub(crate) fn ctx_entries(&self, id: u64, shift: bool) -> Vec<CtxEntry> {
        use RowAct::*;
        let t = |s: &str| crate::i18n::t(s).to_string();
        let item = |label: &str, icon: &'static str, hint: &'static str, act: RowAct| CtxEntry::Item {
            label: t(label),
            icon,
            hint,
            act,
            danger: false,
        };
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return Vec::new() };
        let ext = std::path::Path::new(&d.filename)
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        let mut v = Vec::new();
        if self.tasks.contains_key(&id) {
            v.push(item("Show download window", MI_SPEED, "", ShowProgress));
            v.push(CtxEntry::Sep);
        }
        if self.can_fix(d) {
            v.push(item("Fix it", MI_BUILD, "", FixIt));
            v.push(CtxEntry::Sep);
        }
        // A video or song not finished yet: play what has arrived.
        if !matches!(d.status, Status::Completed) && crate::preview::can_preview(&d.filename) && !crate::torrent::is_torrent(&d.url) {
            v.push(item("Preview (play while downloading)", MI_PLAY, "", Preview));
        }
        v.extend([
            item("Open", MI_OPEN, "Enter", OpenFile),
            item("Open folder", MI_FOLDER_OPEN, "", OpenFolder),
            item("Details", MI_INFO, "", Details),
            CtxEntry::Sep,
            item("Resume / Retry", MI_PLAY, "Space", Resume),
            item("Pause", MI_PAUSE, "", Pause),
            item("Redownload", MI_REPLAY, "", Redownload),
        ]);
        // A finished file moved or deleted since: find it again (or
        // Redownload above).
        if self.missing.contains(&d.id) && !crate::torrent::is_torrent(&d.url) {
            v.push(item("Find the file…", MI_FOLDER_OPEN, "", LocateFile));
        }
        if crate::torrent::is_torrent(&d.url) {
            v.push(item("Choose torrent files…", MI_PLAYLIST_ADD, "", TorrentFiles));
            if crate::torrent_pick::meta_path(&d.id.to_string()).is_some_and(|p| p.is_file()) {
                v.push(item("Save .torrent as…", MI_FOLDER_OPEN, "", SaveTorrent));
            }
            // A finished torrent whose files were deleted (or some of them):
            // started again, it checks what is on disk and fetches the rest.
            if !self.tasks.contains_key(&d.id) && crate::torrent_pick::missing_count(&d.id.to_string()) > 0 {
                v.push(item("Download missing files", MI_REPLAY, "", TorrentMissing));
            }
        }
        const MEDIA: &[&str] = &["mp4", "mkv", "webm", "mov", "avi", "flv", "wmv", "m4v", "ts", "3gp", "mp3", "m4a", "aac", "opus", "ogg", "wav", "flac", "wma"];
        const AUDIO: &[&str] = &["mp3", "m4a", "aac", "opus", "ogg", "wav", "flac", "wma"];
        if matches!(d.status, Status::Completed) && MEDIA.contains(&ext.as_str()) {
            let mut sub = Vec::new();
            if ext != "mp3" {
                sub.push((t("Audio only"), "MP3", Convert(0)));
            }
            if !AUDIO.contains(&ext.as_str()) {
                if ext != "mp4" {
                    sub.push((t("Same quality"), "MP4", Convert(1)));
                }
                sub.push((t("Smaller file"), "720p", Convert(2)));
            }
            if !sub.is_empty() {
                v.push(CtxEntry::Sub { label: t("Convert"), icon: MI_TRANSFORM, key: 0, items: sub });
            }
        }
        if matches!(d.status, Status::Completed) && crate::archive::volume_of(&d.filename).is_some() {
            v.push(item("Extract", MI_UNARCHIVE, "", Extract));
        }
        if ext == "zip" && d.url.starts_with("http") {
            v.push(item("ZIP: pick files…", MI_UNARCHIVE, "", ZipPick));
        }
        if !self.queues.is_empty() {
            let mut sub = vec![(t("Main"), "", MoveToQueue(0))];
            for (i, q) in self.queues.iter().enumerate().take(20) {
                sub.push((q.name.clone(), "", MoveToQueue(i as u8 + 1)));
            }
            v.push(CtxEntry::Sub { label: t("Move to queue"), icon: MI_PLAYLIST_ADD, key: 1, items: sub });
        }
        // Several waiting ones selected: one after another, in this order.
        if d.selected && self.one_by_one_ids().len() > 1 {
            v.push(item("Download one by one", MI_REORDER, "", OneByOne));
        }
        // Paired computers (Settings → Send to another computer).
        let pcs = crate::sendto::computers();
        // A torrent from a local .torrent file takes the file along.
        if !pcs.is_empty() {
            let sub: Vec<_> = pcs.iter().enumerate().take(20).map(|(i, c)| (c.name.clone(), "", SendTo(i as u8))).collect();
            v.push(CtxEntry::Sub { label: t("Send to"), icon: MI_LINK, key: 2, items: sub });
        }
        v.push(CtxEntry::Sep);
        v.push(item("Copy URL", MI_LINK, "", CopyUrl));
        v.push(item("Refresh download address", MI_REFRESH, "", RefreshAddress));
        v.push(item("Verify checksum", MI_VERIFIED, "", VerifyChecksum));
        v.push(CtxEntry::Sep);
        let _ = shift;
        v.push(CtxEntry::Item { label: t("Remove"), icon: MI_DELETE, hint: "Del", act: Remove, danger: true });
        // Where the file goes follows Settings → Storage ("Delete files for
        // good, without the Recycle Bin").
        let del = if crate::model::ui_pref_bool("delete_for_good", false) {
            "Remove + delete file for good"
        } else if cfg!(windows) {
            "Remove + file to Recycle Bin"
        } else {
            "Remove + file to Trash"
        };
        v.push(CtxEntry::Item { label: t(del), icon: MI_DELETE_FOREVER, hint: "", act: RemoveFile, danger: true });
        // A finished file that is gone: what needs it is grey.
        if self.missing.contains(&d.id) {
            for e in &mut v {
                let off = match e {
                    CtxEntry::Item { label, icon, act: OpenFile | Extract | VerifyChecksum, .. } => Some((label.clone(), *icon)),
                    CtxEntry::Sub { label, icon, key: 0, .. } => Some((label.clone(), *icon)),
                    _ => None,
                };
                if let Some((label, icon)) = off {
                    *e = CtxEntry::Off { label, icon };
                }
            }
        }
        v
    }

    pub(crate) fn render_ctx_menu(&mut self, ctx: &egui::Context, id: u64, pos: egui::Pos2) {
        const W: f32 = 214.0;
        const ROW: f32 = 26.0;
        const SEP: f32 = 9.0;
        const PAD: f32 = 5.0;
        let shift = ctx.input(|i| i.modifiers.shift);
        let entries = self.ctx_entries(id, shift);
        let h: f32 = entries.iter().map(|e| if matches!(e, CtxEntry::Sep) { SEP } else { ROW }).sum::<f32>() + PAD * 2.0 + 2.0;
        let scr = ctx.screen_rect();
        let pos = egui::pos2(pos.x.min(scr.max.x - W - 8.0).max(8.0), pos.y.min(scr.max.y - h - 8.0).max(8.0));
        let mut sub_at: Option<(egui::Rect, Vec<(String, &'static str, RowAct)>)> = None;
        let open_sub = self.ctx_sub;
        egui::Area::new(egui::Id::new("ctx_menu"))
            .order(egui::Order::Foreground)
            .fixed_pos(pos)
            .show(ctx, |ui| {
                let (rect, _) = ui.allocate_exact_size(egui::vec2(W, h), egui::Sense::hover());
                let p = ui.painter();
                p.rect(rect, 10.0, pl().modal_bg, egui::Stroke::new(1.0_f32, pl().modal_bd), egui::StrokeKind::Inside);
                let mut y = rect.min.y + PAD + 1.0;
                for e in entries {
                    match e {
                        CtxEntry::Sep => {
                            p.hline(
                                (rect.min.x + PAD + 6.0)..=(rect.max.x - PAD - 6.0),
                                y + SEP / 2.0,
                                egui::Stroke::new(1.0_f32, pl().card_bd),
                            );
                            y += SEP;
                        }
                        CtxEntry::Item { label, icon, hint, act, danger } => {
                            let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + PAD, y), egui::vec2(W - PAD * 2.0, ROW));
                            let hov = self.man.hover(&r);
                            if hov {
                                p.rect_filled(r, 6.0, pl().surface_lt);
                                self.ctx_sub = None;
                            }
                            let col = if danger { pl().error } else if hov { pl().txt } else { pl().txt.gamma_multiply(0.85) };
                            ctx_row(p, r, icon, &label, hint, col, false);
                            self.hits.push((HitKind::CtxItem(act, id), r));
                            y += ROW;
                        }
                        CtxEntry::Off { label, icon } => {
                            let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + PAD, y), egui::vec2(W - PAD * 2.0, ROW));
                            if self.man.hover(&r) {
                                self.ctx_sub = None;
                            }
                            ctx_row(p, r, icon, &label, "", pl().dim.gamma_multiply(0.6), false);
                            y += ROW;
                        }
                        CtxEntry::Sub { label, icon, key, items } => {
                            let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + PAD, y), egui::vec2(W - PAD * 2.0, ROW));
                            let on = self.man.hover(&r) || open_sub == Some(key);
                            if on {
                                p.rect_filled(r, 6.0, pl().surface_lt);
                            }
                            ctx_row(p, r, icon, &label, "", pl().txt, true);
                            self.hits.push((HitKind::CtxSub(key), r));
                            if open_sub == Some(key) {
                                sub_at = Some((r, items));
                            }
                            y += ROW;
                        }
                    }
                }
            });
        // The open submenu, beside its row (to the left when there is no
        // room on the right).
        if let Some((row, items)) = sub_at {
            const SW: f32 = 196.0;
            let sh = items.len() as f32 * ROW + PAD * 2.0 + 2.0;
            let mut x = row.max.x + PAD + 2.0;
            if x + SW > scr.max.x - 8.0 {
                x = (pos.x - SW - 2.0).max(8.0);
            }
            let y = (row.min.y - PAD - 1.0).min(scr.max.y - sh - 8.0).max(8.0);
            egui::Area::new(egui::Id::new("ctx_sub_menu"))
                .order(egui::Order::Foreground)
                .fixed_pos(egui::pos2(x, y))
                .show(ctx, |ui| {
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(SW, sh), egui::Sense::hover());
                    let p = ui.painter();
                    p.rect(rect, 10.0, pl().modal_bg, egui::Stroke::new(1.0_f32, pl().modal_bd), egui::StrokeKind::Inside);
                    let mut y = rect.min.y + PAD + 1.0;
                    for (label, tag, act) in items {
                        let r = egui::Rect::from_min_size(egui::pos2(rect.min.x + PAD, y), egui::vec2(SW - PAD * 2.0, ROW));
                        let hov = self.man.hover(&r);
                        if hov {
                            p.rect_filled(r, 6.0, pl().surface_lt);
                        }
                        let mut tx = r.min.x + 10.0;
                        if !tag.is_empty() {
                            p.stext(egui::pos2(tx, r.center().y), egui::Align2::LEFT_CENTER, tag, egui::FontId::proportional(10.0), pl().primary);
                            tx += 36.0;
                        }
                        let name = truncate_to_width(p, &label, egui::FontId::proportional(12.0), pl().txt, r.max.x - tx - 8.0);
                        crate::shaped::draw(p, egui::pos2(tx, r.center().y), egui::Align2::LEFT_CENTER, &name, egui::FontId::proportional(12.0), if hov { pl().txt } else { pl().txt.gamma_multiply(0.85) });
                        self.hits.push((HitKind::CtxItem(act, id), r));
                        y += ROW;
                    }
                });
        }
    }

    /// Match recorded hit rects (reverse = topmost first) against manual
    /// pointer state and dispatch. The single place anything "clicks".
    pub(crate) fn process_hits(&mut self, ctx: &egui::Context) {
        // A divider drag is over once the button is up and its release frame
        // (which still holds the capture) has passed.
        if self.resize_cap.is_none() && !self.man.down_left() {
            self.col_drag_used = false;
        }
        // Active divider drag continues here (movement, not clicks).
        if let Some(cap) = self.resize_cap.take() {
            match cap {
                ResizeCap::Col { col, start_x, start_w } => {
                    if self.man.down_left() {
                        if let Some(p) = self.man.pos() {
                            self.col_w.insert(col, dragged_width(col, start_w, p.x - start_x));
                        }
                        self.resize_cap = Some(cap);
                    } else {
                        self.save_ui_state();
                    }
                }
            }
        }
        // A drag over the list selects the rows it touches (`marquee.rs`).
        if self.marquee_step(ctx) {
            return;
        }
        // Drag finished downloads out of the list, as from Explorer: onto
        // a folder, the desktop, a chat. A press that began on a finished
        // row and moved a little starts it; a selected row takes every
        // selected finished file along.
        if !self.man.down_left() {
            self.drag_out_done = false;
        }
        if self.man.down_left() && !self.drag_out_done && self.resize_cap.is_none() && !(self.show_add && !add_in_window()) && self.details_id.is_none() {
            if let (Some(o), Some(p)) = (self.man.press_origin(), self.man.pos()) {
                if o.distance(p) > 8.0 {
                    let row = self.hits.iter().rev().find_map(|(k, r)| match k {
                        HitKind::Row(id) if r.contains(o) => Some(*id),
                        _ => None,
                    });
                    if let Some(id) = row {
                        self.drag_out_done = true;
                        let selected = self.downloads.iter().find(|d| d.id == id).map(|d| d.selected).unwrap_or(false);
                        let files: Vec<std::path::PathBuf> = self
                            .downloads
                            .iter()
                            .filter(|d| if selected { d.selected } else { d.id == id })
                            .filter(|d| matches!(d.status, Status::Completed))
                            .map(|d| d.dest_path())
                            .filter(|p| p.is_file())
                            .collect();
                        if !files.is_empty() {
                            crate::platform::drag_files_out(&files);
                            // Windows kept the button's release for itself.
                            self.lost_release = true;
                            ctx.request_repaint();
                        }
                    }
                }
            }
        }
        // Modal dialogs block main-UI hits beneath them; popups stay live.
        let modal_open = (self.show_add && !add_in_window())
            || self.show_queues
            || self.show_about
            || self.details_id.is_some();
        let mut hover_dbg = "-".to_string();
        let mut fired_any = false;
        let mut fired_menu = false;
        let mut fired_ctx = false;
        let mut open_ctx: Option<(u64, egui::Pos2)> = None;
        let mut open_drop: Option<u8> = None;
        let mut close_drop = false;
        // Snapshot hover for cursor icons (resize zones).
        let mut zone_cursor: Option<egui::CursorIcon> = None;
        for (_, rect) in &self.hits {
            self.man.note(rect);
        }
        for (kind, rect) in self.hits.clone().into_iter().rev() {
            // When a modal dialog is open, main-list hits beneath it are
            // blocked — but the dialog's OWN controls must stay live.
            // Otherwise every Close/Pause/slider inside Queues/Details/About
            // is skipped and the buttons look dead. Block only the main
            // window surface; allow popups and all dialog kinds.
            let dialog_kind = matches!(
                kind,
                HitKind::MenuItem(_)
                    | HitKind::CtxItem(_, _)
                    | HitKind::CtxSub(_)
                    | HitKind::Btn(_)
                    | HitKind::Check(_)
                    | HitKind::Slider(..)
                    | HitKind::Field(_)
                    | HitKind::ComboAnchor
                    | HitKind::QMove(_, _)
            );
            if modal_open && !dialog_kind && !matches!(kind, HitKind::Tool(ToolId::Settings)) {
                continue;
            }
            let hov = self.man.hover(&rect);
            let clk = self.man.clicked(&rect);
            let sec = self.man.secondary(&rect);
            if hov && hover_dbg == "-" {
                hover_dbg = match &kind {
                    HitKind::Tool(t) => format!("tool:{t:?}"),
                    HitKind::SideRow(k) => format!("side:{k}"),
                    HitKind::SideToggle(n) => format!("sidetoggle:{n}"),
                    HitKind::Row(id) => format!("row:#{id}"),
                    HitKind::RowCheck(id) => format!("check:#{id}"),
                    HitKind::HdrCol(c) => format!("hdr:{}", c.key()),
                    HitKind::HdrCheck => "hdrcheck".to_string(),
                    HitKind::ResizeCol(c) => format!("rz:{}", c.key()),
                    HitKind::MenuBtn(m) => format!("menu:{m}"),
                    HitKind::MenuItem(a) => format!("menuitem:{a}"),
                    HitKind::CtxItem(_, id) => format!("ctx:#{id}"),
                    HitKind::CtxSub(n) => format!("ctxsub:{n}"),
                    HitKind::Btn(_) => "btn".to_string(),
                    HitKind::Check(_) => "check".to_string(),
                    HitKind::Slider(..) => "slider".to_string(),
                    HitKind::Field(f) => format!("field:{f}"),
                    HitKind::ComboAnchor => "combo".to_string(),
                    HitKind::QMove(id, d) => format!("qmove:#{id}:{d}"),
                    HitKind::Pel(c) => format!("pel:{c}"),
                };
            }
            if clk || sec {
                fired_any = true;
            }
            match kind {
                HitKind::Tool(t) => {
                    if clk {
                        self.diag_acts += 1;
                        // Dimmed actions are inert (a disabled button must
                        // never act, even if its rect is clicked).
                        let idle = self.tasks.is_empty();
                        match t {
                            ToolId::AddUrl => {
                                self.add_url.clear();
                                self.add_file.clear();
                                self.add_checksum.clear();
                self.add_part_from.clear();
                self.add_part_to.clear();
                                self.add_quality.clear();
                                self.clear_add_credentials();
                                // A link picked up from the clipboard is
                                // pre-filled here: the lit Add URL button is
                                // the only affordance (no banner row).
                                // The watcher only reports a link it saw arrive;
                                // one copied earlier is read here, on the click.
                                let url = self.clipboard_url.take().or_else(|| {
                                    arboard::Clipboard::new()
                                        .ok()
                                        .and_then(|mut c| c.get_text().ok())
                                        .map(|t| t.trim().to_string())
                                        .filter(|t| is_download_url(t))
                                });
                                if let Some(url) = url {
                                    self.add_file = filename_from_url(&url);
                                    self.add_url = url;
                                    self.add_focus_req = true;
                                }
                                self.show_add = true;
                            }
                            ToolId::AddTorrent => self.add_torrent(),
                            ToolId::StartQueue => self.start_queue(),
                            ToolId::StopQueue if !idle => self.stop_queue(),
                            ToolId::StopAll if !idle => self.stop_all(),
                            ToolId::StopQueue | ToolId::StopAll => {}
                            ToolId::Queues => crate::queues_window::spawn(),
                            ToolId::Settings => Self::open_settings_window(),
                            ToolId::ViewCards => {
                                self.petal_table = false;
                                crate::model::ui_pref_set_bool("petal_table", false);
                            }
                            ToolId::ViewTable => {
                                self.petal_table = true;
                                crate::model::ui_pref_set_bool("petal_table", true);
                            }
                            ToolId::Batch => self.do_menu_act(ctx, 11),
                            ToolId::ClearDone => self.do_menu_act(ctx, 7),
                            // Its own window (process), like History.
                            ToolId::Grabber => crate::grab_window::spawn(""),
                            ToolId::ResumeSel => {
                                // Resume what is checked; with nothing checked,
                                // every paused row (so the button never sits
                                // inert on a fresh window).
                                let mut ids = self.selected_ids();
                                if ids.is_empty() {
                                    ids = self
                                        .downloads
                                        .iter()
                                        .filter(|d| matches!(d.status, Status::Paused))
                                        .map(|d| d.id)
                                        .collect();
                                }
                                let n = ids.len();
                                for id in ids {
                                    self.resume(id);
                                }
                                if n > 0 {
                                    self.push_log(format!("Resumed {n} download(s)."));
                                }
                            }
                            ToolId::StopSel => {
                                // Pause what is checked; with nothing checked,
                                // every live transfer.
                                let mut ids = self.selected_ids();
                                if ids.is_empty() {
                                    ids = self.tasks.keys().copied().collect();
                                }
                                let n = ids.len();
                                for id in ids {
                                    self.pause_by_hand(id);
                                }
                                if n > 0 {
                                    self.push_log(format!("Paused {n} download(s)."));
                                }
                            }
                            ToolId::Delete => {
                                let ids = self.selected_ids();
                                let n = ids.len();
                                for id in ids {
                                    self.remove(id);
                                }
                                self.push_log(format!("Removed {n} selected download(s)."));
                            }
                        }
                    }
                }
                HitKind::MenuBtn(m) => {
                    if clk {
                        fired_menu = true;
                        if self.drop_menu == Some(m) {
                            close_drop = true;
                        } else {
                            open_drop = Some(m);
                        }
                        self.ctx_menu = None;
                    }
                }
                HitKind::MenuItem(a) => {
                    if clk {
                        fired_menu = true;
                        self.drop_menu = None;
                        self.hdr_menu = None;
                        self.do_menu_act(ctx, a);
                    }
                }
                HitKind::Pel(c) => {
                    if clk {
                        self.diag_acts += 1;
                        self.pelican_act(ctx, c);
                    }
                }
                HitKind::SideRow(key) => {
                    if clk {
                        if key == "Queues" {
                            crate::queues_window::spawn();
                        } else {
                            self.filter = key.clone();
                        }
                    }
                }
                HitKind::SideToggle(20) => {
                    if clk {
                        self.petal_side_mini = !self.petal_side_mini;
                        crate::model::ui_pref_set_bool("petal_side_mini", self.petal_side_mini);
                    }
                }
                HitKind::SideToggle(n @ 10..=12) => {
                    if clk {
                        let i = (n - 10) as usize;
                        self.classic_open[i] = !self.classic_open[i];
                    }
                }
                HitKind::SideToggle(n) => {
                    if clk {
                        if n == 0 {
                            self.cats_open = !self.cats_open;
                        } else {
                            self.status_open = !self.status_open;
                        }
                    }
                }
                HitKind::RowCheck(id) => {
                    if clk {
                        if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                            d.selected = !d.selected;
                        }
                    }
                }
                HitKind::QMove(id, dir) => {
                    if clk {
                        self.move_in_queue(id, dir);
                    }
                }
                HitKind::Row(id) => {
                    if sec {
                        fired_ctx = true;
                        // Keep a multi-selection intact when right-clicking a
                        // row that is already checked; otherwise select just
                        // the clicked row.
                        let already = self
                            .downloads
                            .iter()
                            .find(|d| d.id == id)
                            .map(|d| d.selected)
                            .unwrap_or(false);
                        if !already {
                            for d in self.downloads.iter_mut() {
                                d.selected = d.id == id;
                            }
                        }
                        if let Some(p) = self.man.pos() {
                            open_ctx = Some((id, p));
                        }
                    } else if clk {
                        // Click picks one row; Ctrl+click adds or removes
                        // it; Shift+click picks every row from the last
                        // clicked one to this one, in the list's order.
                        let m = ctx.input(|i| i.modifiers);
                        if m.command {
                            if let Some(d) = self.downloads.iter_mut().find(|d| d.id == id) {
                                d.selected = !d.selected;
                            }
                            self.sel_anchor = Some(id);
                        } else if m.shift {
                            let order = self.visible_ids();
                            let anchor = self.sel_anchor.filter(|a| order.contains(a)).unwrap_or(id);
                            let (a, b) = (
                                order.iter().position(|x| *x == anchor).unwrap_or(0),
                                order.iter().position(|x| *x == id).unwrap_or(0),
                            );
                            let span: std::collections::HashSet<u64> = order[a.min(b)..=a.max(b)].iter().copied().collect();
                            for d in self.downloads.iter_mut() {
                                d.selected = span.contains(&d.id);
                            }
                        } else {
                            for d in self.downloads.iter_mut() {
                                d.selected = d.id == id;
                            }
                            self.sel_anchor = Some(id);
                            self.sel_anchor_cursor = Some(id);
                        }
                    }
                    if clk && self.man.take_double() {
                        // A running download opens its progress window (as
                        // IDM does); anything else its details, or the file
                        // itself when Settings says so (issue #12).
                        let finished = self.downloads.iter().any(|d| {
                            d.id == id && d.status == crate::model::Status::Completed && d.dest_path().is_file()
                        });
                        let torrent = self.downloads.iter().any(|d| d.id == id && crate::torrent::is_torrent(&d.url));
                        let act = if self.tasks.contains_key(&id) {
                            RowAct::ShowProgress
                        } else if torrent {
                            // A torrent shows its files: which are there,
                            // which went missing, and what to fetch again.
                            RowAct::TorrentFiles
                        } else if finished && crate::model::ui_pref_bool("double_click_opens", false) {
                            RowAct::OpenFile
                        } else {
                            RowAct::Details
                        };
                        self.do_row_act(act, id);
                    }
                }
                HitKind::HdrCol(c) => {
                    // Right-click on the titles: show or hide their icons.
                    if sec {
                        fired_ctx = true;
                        self.hdr_menu = self.man.pos();
                        self.ctx_menu = None;
                        self.drop_menu = None;
                    }
                    if clk && !self.col_drag_used {
                        if self.sort_col == c {
                            self.sort_asc = !self.sort_asc;
                        } else {
                            self.sort_col = c;
                            self.sort_asc = true;
                        }
                    }
                }
                HitKind::HdrCheck => {
                    if clk {
                        let ids = self.visible_ids();
                        let all = !ids.is_empty()
                            && ids.iter().all(|id| {
                                self.downloads
                                    .iter()
                                    .find(|d| d.id == *id)
                                    .map(|d| d.selected)
                                    .unwrap_or(false)
                            });
                        for id in &ids {
                            if let Some(d) =
                                self.downloads.iter_mut().find(|d| d.id == *id)
                            {
                                d.selected = !all;
                            }
                        }
                    }
                }
                HitKind::ResizeCol(c) => {
                    if hov {
                        zone_cursor = Some(egui::CursorIcon::ResizeColumn);
                    }
                    if self.man.press_started_in(&rect) {
                        if let Some(p) = self.man.pos() {
                            self.col_drag_used = true;
                            // From the width on screen: Name may still be
                            // filling the window, with no stored width yet.
                            let shown = self.col_shown.iter().find(|(k, _)| *k == c).map(|(_, w)| *w);
                            self.resize_cap = Some(ResizeCap::Col {
                                col: c,
                                start_x: p.x,
                                start_w: shown.unwrap_or_else(|| col_w_of(&self.col_w, c)),
                            });
                        }
                    }
                }
                HitKind::CtxItem(a, id) => {
                    if clk {
                        fired_ctx = true;
                        self.ctx_menu = None;
                        self.ctx_sub = None;
                        self.do_row_act(a, id);
                    }
                }
                HitKind::CtxSub(n) => {
                    if hov {
                        self.ctx_sub = Some(n);
                    }
                    if clk {
                        fired_ctx = true;
                        self.ctx_sub = Some(n);
                    }
                }
                HitKind::Btn(b) => {
                    if clk {
                        self.do_button(b);
                    }
                }
                HitKind::Check(c) => {
                    if clk {
                        self.diag_acts += 1;
                        match c {
                            CheckId::CatFold => {
                                self.category_folders = !self.category_folders
                            }
                            CheckId::Tray => self.close_to_tray = !self.close_to_tray,
                            CheckId::Unlimited => {
                                self.speed_limit_kbps =
                                    if self.speed_limit_kbps == 0 { 1024 } else { 0 }
                            }
                            CheckId::SchedOn => {
                                self.scheduler_enabled = !self.scheduler_enabled;
                                crate::model::ui_pref_set_bool("scheduler_enabled", self.scheduler_enabled);
                            }
                            CheckId::LoginKeep => self.login_keep_toggle(),
                            CheckId::SchedWake => {
                                self.scheduler_wake = !self.scheduler_wake;
                                crate::model::ui_pref_set_bool("scheduler_wake", self.scheduler_wake);
                            }
                            CheckId::AddOverwrite => {
                                self.add_overwrite = !self.add_overwrite
                            }
                            CheckId::GrabDepth => self.grab_depth = !self.grab_depth,
                            CheckId::GrabStay => self.grab_stay = !self.grab_stay,
                            CheckId::WinOn => {
                                self.speed_windows_on = !self.speed_windows_on;
                                self.refresh_speed_limit();
                            }
                            CheckId::UpdOn => self.update_check_on = !self.update_check_on,
                        }
                        self.save_ui_state();
                    }
                }
                HitKind::Slider(id, min, max, log) => {
                    if self.man.press_started_in(&rect) {
                        if let Some(p) = self.man.pos() {
                            let (tx0, tw) = slider_track(&rect);
                            let frac = ((p.x - tx0) / tw).clamp(0.0, 1.0) as f64;
                            self.slider_set(id, Self::frac_to_val(frac, min, max, log));
                            self.slider_cap = Some(SliderCap {
                                id,
                                min,
                                max,
                                log,
                                x0: tx0,
                                tw,
                            });
                        }
                    }
                }
                HitKind::Field(fid) => {
                    if clk {
                        focus_field(ctx, fid);
                    }
                }
                HitKind::ComboAnchor => {
                    if clk {
                        fired_menu = true;
                        self.finish_open = !self.finish_open;
                    }
                }
            }
        }
        if let Some(cur) = zone_cursor {
            ctx.set_cursor_icon(cur);
        }
        if let Some((id, pos)) = open_ctx {
            self.ctx_menu = Some((id, pos));
        }
        if let Some(m) = open_drop {
            self.drop_menu = Some(m);
            self.ctx_menu = None;
        }
        if close_drop {
            self.drop_menu = None;
        }
        // Clicks elsewhere dismiss open popups (standard behavior).
        if fired_any && !fired_menu && !fired_ctx {
            self.drop_menu = None;
            self.ctx_menu = None;
        }
        // Issue #21: a click on empty space (no control under it), Escape,
        // or the window losing focus (a click in another app or on the
        // desktop) closes menus too, as everywhere else on Windows. A click
        // inside a menu's own frame (its padding, a heading) keeps it.
        // The click that opened a menu this frame (a right-click on a row,
        // a menu title) never closes it: counting it made every right-click
        // menu close the moment it opened. Focus loss is the moment it is
        // lost (the event), not the window's focus flag, which can stay
        // "unfocused" after the tray brings the window back and then closed
        // every menu as it opened (issue #24).
        let opened_now = open_ctx.is_some() || open_drop.is_some() || (fired_ctx && self.hdr_menu.is_some());
        if !opened_now && (self.drop_menu.is_some() || self.ctx_menu.is_some() || self.hdr_menu.is_some() || self.add_recent_open) {
            let (click, pos, esc, unfocused) = ctx.input(|i| {
                (
                    i.pointer.any_click(),
                    i.pointer.interact_pos(),
                    i.key_pressed(egui::Key::Escape),
                    i.events.iter().any(|e| matches!(e, egui::Event::WindowFocused(false))),
                )
            });
            let on_menu = pos.and_then(|p| ctx.layer_id_at(p)).is_some_and(|l| {
                ["drop_menu", "ctx_menu", "ctx_sub_menu", "add_recent_menu", "hdr_menu"]
                    .iter()
                    .any(|n| l.id == egui::Id::new(*n))
            });
            let outside_click = click && !fired_menu && !fired_ctx && !on_menu;
            if esc || unfocused || outside_click {
                self.drop_menu = None;
                self.ctx_menu = None;
                self.hdr_menu = None;
                self.ctx_sub = None;
            }
            // (The Add dialog handles Esc for its folder menu itself.)
            if unfocused {
                self.add_recent_open = false;
            }
        }
        self.man_hover_dbg = hover_dbg;
    }
}
