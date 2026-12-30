//! Windows and dialogs drawn from the main window's `update()`, one method
//! each (split out of `update()`, which drew everything in one function).

use super::*;

impl CraftApp {
    /// Requests other processes left in the inbox (the browser helper, the command line, the extension): new downloads, commands, show/hide.
    pub(super) fn check_inbox(&mut self, ctx: &egui::Context) {
    if self.last_inbox_check.elapsed().as_secs() >= 2 {
        self.last_inbox_check = Instant::now();
        // Notes the browser extension sent (e.g. a site changed layout).
        if crate::pulse::there("extension_notes.txt") {
            for note in crate::native_host::take_extension_notes() {
                self.push_log(format!("Browser extension: {note}"));
            }
        }
        crate::crash::step("reading the download list from disk");
        self.watch_ui_state();
        self.merge_queue_from_disk();
        self.check_wake();
        crate::crash::step("handling requests from other windows");
        self.check_cmd();
        crate::crash::step("sharing the queues' state with other windows");
        self.publish_queue_state();
        crate::crash::step("sharing the update state with other windows");
        self.publish_update_state();
        crate::crash::step("checking the speed limit");
        self.refresh_speed_limit();
        crate::crash::step("checking for updates and subscriptions");
        // Opt-in update check, once per session (silent unless newer).
        // Then again every six hours while it runs (issue #10: a release
        // went unnoticed until the next launch).
        let due = self
            .update_checked_at
            .is_none_or(|t| t.elapsed() >= std::time::Duration::from_secs(6 * 3600));
        if self.update_check_on
            && (!self.update_auto_done || due)
            && !self.update_busy
            && self.selfupd_rx.is_none()
            && !self.update_restart_ready
        {
            self.update_auto_done = true;
            self.update_checked_at = Some(Instant::now());
            self.start_update_check();
        }
        self.poll_self_update();
        self.check_subscriptions();
        // Missing helpers are fetched in the background right after the
        // first start, so a new user's first video download just works.
        if !self.helpers_started && !cfg!(target_os = "android") {
            self.helpers_started = true;
            // Something missing (a helper, the browser connection, the
            // extension): the "Get ready" window shows what, and fixes
            // what it can at once. Otherwise helpers are only refreshed.
            if crate::model::ui_pref_bool("setup_at_start", true) && crate::setup::something_missing() {
                // The window does the downloading: two processes must
                // not fetch the same helper into the same file.
                crate::setup::spawn(true);
            } else {
                let (tx, rx) = std::sync::mpsc::channel();
                self.helpers_rx = Some(rx);
                self.rt.spawn(async move {
                    let _ = tx.send(crate::engine::prepare_helpers().await);
                });
            }
        }
        if let Some(lines) = self.helpers_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.helpers_rx = None;
            for l in lines {
                self.push_log(l);
            }
        }
        // Installed while downloads were running: restart as soon as the
        // last one stops (an interrupted one resumes after the restart).
        if self.update_restart_ready
            && ctx.data_mut(|d| d.remove_temp::<bool>(egui::Id::new("update_restart_now"))).unwrap_or(false)
        {
            self.update_auto = false;
            self.restart_for_update();
        }
        if self.update_restart_ready && self.update_auto && self.tasks.is_empty() {
            self.update_auto = false;
            notify("Download Craft updated", "Restarting into the new version…");
            self.restart_for_update();
        }
        if let Some(rx) = self.update_rx.as_ref() {
            let mut got = None;
            while let Ok(m) = rx.try_recv() {
                got = Some(m);
            }
            if let Some((m, asset, found)) = got {
                self.update_busy = false;
                self.update_status = m.clone();
                self.update_asset = asset;
                self.update_found = found;
                if std::mem::take(&mut self.update_back) {
                    self.push_log(m.clone());
                    if self.update_asset.is_some() {
                        self.update_auto = true;
                        self.start_self_update();
                    }
                }
                if m.starts_with("Update available") {
                    self.push_log(m.clone());
                }
                // Everyone hears of a new release, once per version: the
                // title bar's chip alone went unnoticed (above all with
                // the window in the tray).
                if found {
                    let tag = m
                        .strip_prefix("Update available: ")
                        .and_then(|r| r.split_whitespace().next())
                        .unwrap_or("")
                        .trim_start_matches('v')
                        .to_string();
                    if !tag.is_empty() && crate::model::ui_pref_str("update_notified", "") != tag {
                        crate::model::ui_pref_set_str("update_notified", &tag);
                        notify_update(&tag);
                    }
                }
                // A portable copy updates itself: download, check, replace
                // every file in its folder, then restart into the new
                // version once no download is running.
                let portable = cfg!(windows) && crate::selfupdate::portable_dir().is_some();
                let auto = crate::model::ui_pref_bool("update_auto", true);
                if found && portable && auto && m.starts_with("Update available") && self.update_asset.is_some() && self.selfupd_rx.is_none() {
                    self.push_log("Installing the update in the background…");
                    self.update_auto = true;
                    self.start_self_update();
                }
            }
        }
        crate::crash::step("reading downloads sent by the browser");
        if self.poll_inbox() {
            // Extension sent something: pop the app up with the prefilled
            // Add dialog (out of the tray if that's where it lives).
            crate::tray::show();
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
    }
    }

    /// The Add download dialog, in the main canvas or its own window.
    pub(super) fn add_dialog_frame(&mut self, ctx: &egui::Context) {
    if self.show_add {
        if self.add_focus_req && !add_in_window() {
            // Focus lands without any click (hit-test independent).
            self.add_focus_req = false;
            focus_field(ctx, "add_url");
        }
        // Esc backs out of the menu first, then the dialog (a modal this
        // tall can otherwise be hard to dismiss).
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            if self.add_recent_open {
                self.add_recent_open = false;
            } else {
                self.show_add = false;
                self.add_focus_req = false;
            }
        }
        // auto-probe once per URL; a new link starts its own check at
        // once (it waited for the previous link's, whose late answer
        // could land on the new one).
        let settled = {
            let now_url = self.add_url.trim().to_string();
            match &self.probe_wait {
                Some((u, since)) if *u == now_url => since.elapsed() >= std::time::Duration::from_millis(350),
                _ => {
                    self.probe_wait = Some((now_url, Instant::now()));
                    ctx.request_repaint_after(std::time::Duration::from_millis(360));
                    false
                }
            }
        };
        if settled
            && !self.add_url.trim().is_empty()
            && self.add_url.trim() != self.probe_done_for
        {
            // The old link's own file name counts as chosen by the
            // dialog too (a pasted-over link left "EQaa…" as the name).
            let old_auto = (!self.probe_done_for.is_empty()).then(|| filename_from_url(&self.probe_done_for));
            self.probe_done_for = self.add_url.trim().to_string();
            // A new link: the old one's background download goes, and a
            // name the dialog chose itself follows the link.
            self.stop_add_prestart(None);
            if self.add_file.trim().is_empty()
                || self.add_file == self.add_file_auto
                || old_auto.as_deref() == Some(self.add_file.as_str())
                || crate::model::is_fallback_filename(&self.add_file)
            {
                self.add_file = filename_from_url(self.add_url.trim());
                self.add_file_auto = self.add_file.clone();
            }
            self.start_probe(self.add_url.trim().to_string());
        }
        // collect probe result
        let mut got: Vec<(Option<u64>, Option<String>, Vec<u64>, bool)> = Vec::new();
        if let Some(rx) = self.probe_rx.as_ref() {
            while let Ok(r) = rx.try_recv() {
                got.push(r);
            }
        }
        for (sz, nm, sides, last) in got {
            // An early message (a YouTube video's title and qualities)
            // leaves the size still being measured.
            if last {
                self.probing = false;
                self.probe_size = sz;
            }
            if !sides.is_empty() {
                self.add_yt_sides = sides;
            }
            if let Some(n) = nm {
                self.probe_name = Some(n.clone());
                // The link's own last part ("SyGA5e0zi8M" for a youtu.be
                // link) is a name the dialog chose itself too: a pasted
                // YouTube link kept its id instead of the video's title,
                // even after refresh.
                // So is "download_<time>.bin", for a link without a name.
                let from_link = self.add_file == filename_from_url(self.add_url.trim()) || crate::model::is_fallback_filename(&self.add_file);
                if self.add_file.trim().is_empty() || self.add_file == self.add_file_auto || from_link {
                    self.add_file = crate::model::apply_rename_template(
                        &self.rename_template,
                        &n,
                        &self.add_url,
                    );
                    self.add_file_auto = self.add_file.clone();
                }
            }
            if last {
                self.maybe_add_prestart();
            }
        }
        // Its own window (like Settings), the owner's choice; ui.json
        // "add_window": false keeps it inside the main window.
        if add_in_window() {
            static ADD_WIN_ADV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            let size = egui::vec2(DM_W, DM_H + self.add_extra_h());
            // Centred on the main window when it opens; where the user
            // moves it after that.
            let pos = {
                let mut g = ADD_WIN_POS.lock().unwrap_or_else(|e| e.into_inner());
                if g.is_none() {
                    let outer = ctx.input(|i| i.viewport().outer_rect).unwrap_or(ctx.screen_rect());
                    *g = Some(outer.center() - size / 2.0);
                }
                g.unwrap_or_default()
            };
            let mut vb = egui::ViewportBuilder::default()
                .with_title("Add download")
                .with_app_id(crate::platform::app_id())
                .with_inner_size(size)
                .with_position(pos)
                .with_resizable(false)
                .with_decorations(false)
                .with_transparent(true)
                .with_taskbar(true);
            // Opened hidden and shown once its first frames are drawn:
            // otherwise Windows shows an empty white window for a moment
            // (#29).
            let drawn = ADD_WIN_FRAMES.load(std::sync::atomic::Ordering::Relaxed);
            vb = vb.with_visible(drawn >= 2);
            if drawn < 3 {
                ADD_WIN_FRAMES.store(drawn + 1, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            }
            if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../../assets/icon.png")) {
                vb = vb.with_icon(std::sync::Arc::new(icon));
            }
            let main_hits = std::mem::take(&mut self.hits);
            ctx.show_viewport_immediate(egui::ViewportId::from_hash_of("add_download_window"), vb, |wctx, _| {
                crate::platform::fill_corners(wctx);
                crate::platform::see_through();
                // Its own pointer routing: the window's input, its hits.
                std::mem::swap(&mut self.man, &mut self.add_man);
                self.man.begin(wctx);
                self.hits.clear();
                if (wctx.zoom_factor() - self.ui_scale).abs() > 0.001 {
                    wctx.set_zoom_factor(self.ui_scale);
                }
                // The window is made at the interface size of that moment. When
                // it changes (or is only read after the window opened), the
                // window would stay small with its contents cut off.
                static MADE_AT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
                let zoom = wctx.zoom_factor();
                if drawn == 0 {
                    MADE_AT.store(zoom.to_bits(), std::sync::atomic::Ordering::Relaxed);
                } else if MADE_AT.swap(zoom.to_bits(), std::sync::atomic::Ordering::Relaxed) != zoom.to_bits() {
                    wctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
                }
                if self.add_focus_req {
                    self.add_focus_req = false;
                    focus_field(wctx, "add_url");
                }
                if wctx.input(|i| i.key_pressed(egui::Key::Escape)) {
                    if self.add_recent_open {
                        self.add_recent_open = false;
                    } else {
                        self.show_add = false;
                    }
                }
                if wctx.input(|i| i.viewport().close_requested()) {
                    self.show_add = false;
                }
                // The gear made it taller or shorter: keep its centre where it
                // was and the whole window on the screen.
                let last = ADD_WIN_ADV.swap(self.add_adv, std::sync::atomic::Ordering::Relaxed);
                if last != self.add_adv {
                    if let Some(outer) = wctx.input(|i| i.viewport().outer_rect) {
                        let mon = wctx.input(|i| i.viewport().monitor_size).unwrap_or(egui::vec2(1920.0, 1080.0));
                        let mut y = outer.center().y - size.y / 2.0;
                        y = y.min(mon.y - 48.0 - size.y).max(0.0);
                        let x = outer.min.x.min(mon.x - size.x).max(0.0);
                        wctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                    }
                }
                // The list behind it is not this window's.
                let list = self.list_view.take();
                self.add_dialog_body(wctx, true);
                self.process_hits(wctx);
                self.list_view = list;
                std::mem::swap(&mut self.man, &mut self.add_man);
            });
            self.hits = main_hits;
        } else {
            self.add_dialog_body(ctx, false);
        }
    }
    }

    /// The old in-app Site Grabber (the Grabber is its own window now).
    pub(super) fn grabber_modal(&mut self, ctx: &egui::Context) {
    if self.show_grabber {
        // Collect finished crawl without holding borrows across UI code.
        let mut got_grab: Option<Result<Vec<crate::grabber::GrabLink>, String>> = None;
        if let Some(rx) = self.grab_rx.as_ref() {
            while let Ok(r) = rx.try_recv() {
                got_grab = Some(r);
            }
        }
        if let Some(r) = got_grab {
            self.grab_busy = false;
            match r {
                Ok(links) => {
                    self.grab_sel = vec![true; links.len()];
                    self.grab_notice = if links.is_empty() {
                        "No files found on that page. If it needs a sign-in or loads as you scroll, open it in your browser and try again.".to_string()
                    } else {
                        String::new()
                    };
                    self.grab_results = links;
                }
                Err(e) => self.grab_notice = e,
            }
        }
        if self.grab_busy {
            ctx.request_repaint();
        }
        let mut open = self.show_grabber;
        let grab_w = modal_width(ctx, 560.0);
        egui::Window::new("Site Grabber")
            .id(egui::Id::new("grab_modal"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .pivot(egui::Align2::CENTER_CENTER)
            .collapsible(false)
            .resizable(false)
            .default_width(grab_w)
            .min_width(grab_w.min(320.0))
            .max_width(grab_w)
            .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
            .frame(modal_frame())
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                let full = ui.available_width();
                ui.label(egui::RichText::new("Finds the files on a web page: videos, pictures, music, documents. Pages that need a sign-in or load as you scroll (Google Photos, Instagram) work when they are open in your browser.").size(11.5).color(pl().dim));
                ui.add_space(6.0);
                // The page and the one button.
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    let fw = (full - 118.0).max(120.0);
                    let r = mfield(ui, "grab_url", &mut self.grab_url, "https://example.com/gallery", fw);
                    self.hits.push((HitKind::Field("grab_url"), r));
                    let r = mbutton(ui, &self.man, if self.grab_busy { "Looking…" } else { "Find files" }, 110.0, 34.0, self.grab_results.is_empty());
                    if !self.grab_busy {
                        self.hits.push((HitKind::Btn(ButtonId::GrabStart), r));
                    }
                });
                // Extra options, closed by default.
                let r = mcheck(ui, &self.man, "More options", self.grab_more);
                self.hits.push((HitKind::Btn(ButtonId::GrabMore), r));
                if self.grab_more {
                    egui::Frame::new()
                        .fill(pl().surface)
                        .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            let inner = ui.available_width();
                            msection(ui, "OTHER FILE TYPES");
                            let r = mfield(ui, "grab_exts", &mut self.grab_exts, "e.g. srt, torrent (the usual types are always found)", inner);
                            self.hits.push((HitKind::Field("grab_exts"), r));
                            ui.add_space(2.0);
                            let r = mcheck(ui, &self.man, "Also look in pages it links to (same site)", self.grab_depth);
                            self.hits.push((HitKind::Check(CheckId::GrabDepth), r));
                            if self.grab_depth {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.add_space(26.0);
                                    ui.label(egui::RichText::new("Levels deep").size(12.0).color(pl().txt));
                                    let r = mbutton(ui, &self.man, "−", 28.0, 26.0, false);
                                    self.hits.push((HitKind::Btn(ButtonId::GrabLevelsDown), r));
                                    ui.label(egui::RichText::new(self.grab_levels.to_string()).size(12.5).strong().color(pl().txt));
                                    let r = mbutton(ui, &self.man, "+", 28.0, 26.0, false);
                                    self.hits.push((HitKind::Btn(ButtonId::GrabLevelsUp), r));
                                });
                                ui.horizontal(|ui| {
                                    ui.add_space(26.0);
                                    let r = mcheck(ui, &self.man, "Stay inside the start page's folder", self.grab_stay);
                                    self.hits.push((HitKind::Check(CheckId::GrabStay), r));
                                });
                            }
                            ui.add_space(2.0);
                            msection(ui, "SAVED PAGES");
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let mut load: Option<crate::model::GrabProject> = None;
                                let mut delete: Option<usize> = None;
                                egui::ComboBox::from_id_salt("grab_projects")
                                    .width(150.0)
                                    .selected_text(if self.grab_projects.is_empty() { "None saved" } else { "Open a saved page…" })
                                    .show_ui(ui, |ui| {
                                        for (i, p) in self.grab_projects.iter().enumerate() {
                                            ui.horizontal(|ui| {
                                                if ui.selectable_label(false, &p.name).on_hover_text(&p.url).clicked() {
                                                    load = Some(p.clone());
                                                }
                                                if ui.small_button("✕").on_hover_text("Delete this one").clicked() {
                                                    delete = Some(i);
                                                }
                                            });
                                        }
                                    });
                                let name_w = (ui.available_width() - 90.0).max(100.0);
                                let r = mfield(ui, "grab_project_name", &mut self.grab_project_name, "Name", name_w);
                                self.hits.push((HitKind::Field("grab_project_name"), r));
                                let r = mbutton(ui, &self.man, "Save", 80.0, 32.0, false);
                                self.hits.push((HitKind::Btn(ButtonId::GrabSave), r));
                                if let Some(p) = load {
                                    self.grab_url = p.url;
                                    self.grab_exts = p.exts;
                                    self.grab_depth = p.follow;
                                    self.grab_levels = p.levels.clamp(1, 5);
                                    self.grab_stay = p.stay;
                                    self.grab_project_name = p.name.clone();
                                    self.grab_notice = format!("Loaded \"{}\" - press Find files.", p.name);
                                }
                                if let Some(i) = delete {
                                    self.grab_projects.remove(i);
                                    crate::model::save_grab_projects(&self.grab_projects);
                                }
                            });
                        });
                }
                if !self.grab_notice.is_empty() {
                    ui.add_space(2.0);
                    ui.label(egui::RichText::new(&self.grab_notice).size(11.5).color(pl().notice));
                }
                // Results: type filter with counts, a tick list.
                if self.grab_busy || !self.grab_results.is_empty() {
                    ui.add_space(4.0);
                    egui::Frame::new()
                        .fill(pl().surface)
                        .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                        .corner_radius(8.0)
                        .inner_margin(egui::Margin::symmetric(10, 8))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            if self.grab_busy {
                                ui.horizontal(|ui| {
                                    ui.spinner();
                                    ui.label(egui::RichText::new("Reading the page (and your browser's copy, if it is open there)…").size(12.0).color(pl().txt));
                                });
                                return;
                            }
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                let total = self.grab_results.len();
                                let r = mchip(ui, &self.man, &format!("All  {total}"), self.grab_preset == 0);
                                self.hits.push((HitKind::Btn(ButtonId::GrabPresetPick(0)), r));
                                for (k, (key, label)) in crate::grabber::KINDS.iter().enumerate() {
                                    let n = self.grab_results.iter().filter(|l| l.kind == *key).count();
                                    if n == 0 {
                                        continue;
                                    }
                                    let r = mchip(ui, &self.man, &format!("{label}  {n}"), self.grab_preset == k + 1);
                                    self.hits.push((HitKind::Btn(ButtonId::GrabPresetPick(k as u8 + 1)), r));
                                }
                            });
                            ui.add_space(6.0);
                            let shown = self.grab_shown();
                            let on = shown.iter().filter(|&&i| self.grab_sel.get(i).copied().unwrap_or(false)).count();
                            let r = mcheck(ui, &self.man, &format!("Select all   ({on} of {} ticked)", shown.len()), on == shown.len() && on > 0);
                            self.hits.push((HitKind::Btn(ButtonId::GrabAll), r));
                            let mut seen_kind: std::collections::HashMap<&str, usize> = Default::default();
                            egui::ScrollArea::vertical().max_height(230.0).show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                let clip = ui.clip_rect();
                                for &i in shown.iter().take(800) {
                                    let l = &self.grab_results[i];
                                    let nth = {
                                        let e = seen_kind.entry(l.kind.as_str()).or_insert(0);
                                        *e += 1;
                                        *e
                                    };
                                    let kind_word = crate::grabber::KINDS.iter().find(|k| k.0 == l.kind).map_or("File", |k| k.1.trim_end_matches('s'));
                                    let name = if l.name.is_empty() { format!("{kind_word} {nth}") } else { l.name.clone() };
                                    let host = url::Url::parse(&l.url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
                                    let tail = if l.note.is_empty() { host } else { format!("{}  ·  {host}", l.note) };
                                    let r = mcheck(ui, &self.man, &format!("{name}     {tail}"), self.grab_sel.get(i).copied().unwrap_or(false));
                                    if clip.intersects(r) {
                                        self.hits.push((HitKind::Btn(ButtonId::GrabRow(i as u16)), r.intersect(clip)));
                                    }
                                }
                                if shown.len() > 800 {
                                    ui.label(egui::RichText::new(format!("…and {} more (all are downloaded with Select all)", shown.len() - 800)).size(11.0).color(pl().dim));
                                }
                            });
                        });
                }
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if !self.grab_results.is_empty() && !self.grab_busy {
                        let shown = self.grab_shown();
                        let on = shown.iter().filter(|&&i| self.grab_sel.get(i).copied().unwrap_or(false)).count();
                        let r = mbutton(ui, &self.man, &format!("Download selected ({on})"), 190.0, 34.0, true);
                        self.hits.push((HitKind::Btn(ButtonId::GrabQueue), r));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = mbutton(ui, &self.man, "Close", 90.0, 34.0, false);
                        self.hits.push((HitKind::Btn(ButtonId::GrabClose), r));
                    });
                });
            });
        self.show_grabber = open && self.show_grabber;
    }
    }

    /// "ZIP: pick files…": the files inside a ZIP on the server.
    pub(super) fn zip_pick_window(&mut self, ctx: &egui::Context) {
    if self.zip_pick.is_some() {
        let mut open = true;
        let mut fetch = false;
        let p = self.zip_pick.as_mut().unwrap();
        egui::Window::new(format!("ZIP contents - {}", p.name))
            .open(&mut open)
            .collapsible(false)
            .default_width(560.0)
            .show(ctx, |ui| {
                ui.label(&p.status);
                if !p.entries.is_empty() {
                    ui.horizontal(|ui| {
                        if ui.button("All").clicked() {
                            p.entries.iter_mut().for_each(|(e, on)| *on = e.can_extract());
                        }
                        if ui.button("None").clicked() {
                            p.entries.iter_mut().for_each(|(_, on)| *on = false);
                        }
                        let (n, bytes) = p.entries.iter().filter(|(_, on)| *on).fold((0, 0u64), |a, (e, _)| (a.0 + 1, a.1 + e.compressed_size));
                        ui.label(format!("{n} picked, {} to fetch", format_bytes(bytes)));
                    });
                    egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                        for (e, on) in p.entries.iter_mut() {
                            ui.add_enabled_ui(e.can_extract(), |ui| {
                                ui.checkbox(on, format!("{}   ({})", e.name, format_bytes(e.size)));
                            });
                        }
                    });
                    ui.label(format!("Saved to: {}", p.out_dir.display()));
                    ui.label("Each picked file becomes its own download in the list.");
                    ui.add_enabled_ui(!p.busy, |ui| {
                        if ui.button("Download picked files").clicked() {
                            fetch = true;
                        }
                    });
                }
            });
        if fetch {
            self.zip_fetch_selected();
        }
        if !open {
            self.zip_pick = None;
        }
    }
    }

    /// The old in-app Queues window (Queues is its own window now).
    pub(super) fn queues_modal(&mut self, ctx: &egui::Context) {
    if self.show_queues {
        let mut open = true;
        let n_items = self.downloads.len();
        let n_active = self.tasks.len();
        let sched_fired = self.scheduler_started;
        let log: Vec<String> = self.log.iter().rev().take(60).cloned().collect();
        let q_w = modal_width(ctx, 540.0);
        egui::Window::new("Queues")
            .id(egui::Id::new("queues_modal"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .pivot(egui::Align2::CENTER_CENTER)
            .collapsible(false)
            .resizable(false)
            .default_width(q_w)
            .min_width(q_w.min(320.0))
            .max_width(q_w)
            .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
            .frame(modal_frame())
            .show(ctx, |ui| {
            // The Next-up list grows the body past a short window;
            // scroll the body and keep the Close button on screen.
            let body_max =
                (ctx.screen_rect().height() * 0.86 - 120.0).clamp(180.0, 760.0);
            egui::ScrollArea::vertical()
                .max_height(body_max)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                // ---- named queues (IDM: several queues) ----
                ui.horizontal_wrapped(|ui| {
                    // One height for the tabs, the name box and the button
                    // (issue #10: the box stood taller than its row).
                    const ROW_H: f32 = 26.0;
                    let tab = |ui: &mut egui::Ui, on: bool, text: String| {
                        ui.add(egui::Button::selectable(on, text).min_size(egui::vec2(0.0, ROW_H)))
                    };
                    if tab(ui, self.queue_sel == 0, "Main".to_owned()).clicked() {
                        self.queue_sel = 0;
                    }
                    for i in 0..self.queues.len() {
                        let label = format!("{}{}", self.queues[i].name, if self.queues[i].running { " ▶" } else { "" });
                        if tab(ui, self.queue_sel == i + 1, label).clicked() {
                            self.queue_sel = i + 1;
                        }
                    }
                    ui.add(
                        egui::TextEdit::singleline(&mut self.queue_new_name)
                            .hint_text("new queue name")
                            .desired_width(140.0)
                            .min_size(egui::vec2(140.0, ROW_H))
                            .vertical_align(egui::Align::Center)
                            .margin(egui::Margin::symmetric(8, 0)),
                    );
                    let name = self.queue_new_name.trim().to_string();
                    if ui.add(egui::Button::new("Add queue").min_size(egui::vec2(0.0, ROW_H))).clicked() && !name.is_empty() && name != "Main" && !self.queues.iter().any(|q| q.name == name) {
                        self.queues.push(crate::model::QueueDef { name, max: 2, ..Default::default() });
                        self.queue_sel = self.queues.len();
                        self.queue_new_name.clear();
                        self.save_ui_state();
                    }
                });
                ui.separator();
                if self.queue_sel > 0 && self.queue_sel <= self.queues.len() {
                    let i = self.queue_sel - 1;
                    let mut changed = false;
                    let mut delete = false;
                    let mut toggle: Option<bool> = None;
                    {
                        let q = &mut self.queues[i];
                        let members = self.downloads.iter().filter(|d| d.queue == q.name).count();
                        ui.label(format!("Queue {}: {members} item(s){}", q.name, if q.running { ", running" } else { "" }));
                        ui.horizontal(|ui| {
                            if ui.button(if q.running { "Stop this queue" } else { "Start this queue" }).clicked() {
                                toggle = Some(!q.running);
                            }
                            if ui.button("Delete queue").clicked() {
                                delete = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Downloads at the same time:");
                            changed |= ui.add(egui::DragValue::new(&mut q.max).range(1..=16)).changed();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Start at (HH:MM):");
                            changed |= ui.add(egui::TextEdit::singleline(&mut q.start_at).desired_width(60.0)).changed();
                            ui.label("Stop at:");
                            changed |= ui.add(egui::TextEdit::singleline(&mut q.stop_at).desired_width(60.0)).changed();
                        });
                        ui.horizontal(|ui| {
                            ui.label("Check finished files for newer versions every");
                            changed |= ui.add(egui::DragValue::new(&mut q.sync_hours).range(0..=720)).changed();
                            ui.label("hours (0 = never)");
                        });
                        ui.small("Move rows here with right-click → Move to queue.");
                    }
                    if let Some(run) = toggle {
                        if run {
                            self.queues[i].running = true;
                            self.fill_next();
                        } else {
                            self.stop_named_queue(i);
                        }
                    }
                    if delete {
                        let name = self.queues[i].name.clone();
                        self.stop_named_queue(i);
                        for d in self.downloads.iter_mut().filter(|d| d.queue == name) {
                            d.queue.clear();
                        }
                        self.queues.remove(i);
                        self.queue_sel = 0;
                        changed = true;
                        self.save_queue();
                    }
                    if changed {
                        self.save_ui_state();
                    }
                } else {
                ui.label(format!("{n_items} item(s) in queue, {n_active} active."));
                ui.horizontal(|ui| {
                    let r = mbutton(ui, &self.man, "Start Queue", 130.0, 32.0, false);
                    self.hits.push((HitKind::Btn(ButtonId::QStart), r));
                    let r = mbutton(ui, &self.man, "Stop Queue", 130.0, 32.0, false);
                    self.hits.push((HitKind::Btn(ButtonId::QStop), r));
                });
                ui.label(
                    egui::RichText::new(format!(
                        "Max simultaneous downloads: {}",
                        self.max_concurrent
                    ))
                    .color(pl().dim),
                );
                let r = mslider(
                    ui,
                    &self.man,
                    "",
                    1.0,
                    16.0,
                    self.slider_get(SliderId::QMax),
                    false,
                );
                self.hits.push((
                    HitKind::Slider(SliderId::QMax, 1.0, 16.0, false),
                    r,
                ));
                // Queue v2: live ordering. The list is exactly the pump's
                // start order (priority, then oldest first).
                ui.separator();
                ui.label(
                    egui::RichText::new("Next up — the first row starts first")
                        .color(pl().dim),
                );
                let order = self.queued_order();
                if order.is_empty() {
                    ui.small("Nothing waiting — every row is running or finished.");
                } else {
                    egui::ScrollArea::vertical()
                        .max_height(132.0)
                        .show(ui, |ui| {
                            let mut row_rects: Vec<(u64, egui::Rect)> = Vec::new();
                            for (i, id) in order.iter().take(24).enumerate() {
                                let row = self.downloads.iter().find(|d| d.id == *id);
                                let mut name = row
                                    .map(|d| d.filename.clone())
                                    .unwrap_or_else(|| format!("#{id}"));
                                if name.chars().count() > 42 {
                                    name = name.chars().take(41).collect::<String>() + "…";
                                }
                                let at = row.map(|d| d.start_at.clone()).unwrap_or_default();
                                let dragging_this = self.qdrag.is_some_and(|(d, _)| d == *id);
                                let hr = ui.horizontal(|ui| {
                                    // A grip: rows can be dragged to a new place.
                                    ui.label(egui::RichText::new("\u{e945}").font(crate::fonts::icon(14.0)).color(pl().dim));
                                    let when = if at.is_empty() {
                                        String::new()
                                    } else {
                                        format!("  (at {at})")
                                    };
                                    ui.label(
                                        egui::RichText::new(format!("{}. {name}{when}", i + 1))
                                            .size(11.0),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            let r = mbutton(ui, &self.man, "Down", 40.0, 22.0, false);
                                            self.hits.push((HitKind::QMove(*id, 1), r));
                                            let r = mbutton(ui, &self.man, "Up", 32.0, 22.0, false);
                                            self.hits.push((HitKind::QMove(*id, -1), r));
                                        },
                                    );
                                });
                                if dragging_this {
                                    ui.painter().rect_filled(hr.response.rect, 4.0, pl().sel_bg.gamma_multiply(0.6));
                                }
                                row_rects.push((*id, hr.response.rect));
                            }
                            self.queue_drag(ui, &row_rects);
                        });
                }
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("When queue finishes:");
                    let cur = match self.finish_action.as_str() {
                        "shutdown" => "Shut down",
                        "sleep" => "Sleep",
                        "hibernate" => "Hibernate",
                        "exit" => "Exit Download Craft",
                        _ => "Do nothing",
                    };
                    let g = ui.painter().layout_no_wrap(
                        cur.to_string(),
                        egui::FontId::proportional(12.5),
                        pl().txt,
                    );
                    let (r, _) = ui.allocate_exact_size(
                        egui::vec2((g.size().x + 40.0).max(140.0), 28.0),
                        egui::Sense::hover(),
                    );
                    if self.man.hover(&r) {
                        ui.painter().rect_filled(r, 6.0, pl().surface_lt);
                    }
                    ui.painter().rect_stroke(
                        r,
                        6.0,
                        egui::Stroke::new(1.0_f32, pl().modal_bd),
                        egui::StrokeKind::Inside,
                    );
                    ui.painter().galley(
                        egui::pos2(r.min.x + 10.0, r.center().y - g.size().y / 2.0),
                        g,
                        pl().txt,
                    );
                    // dropdown arrow
                    dm_icon(
                        ui.painter(),
                        egui::Rect::from_center_size(egui::pos2(r.max.x - 14.0, r.center().y), egui::Vec2::splat(10.0)),
                        DmIcon::Chevron,
                        pl().dim,
                        2.0,
                    );
                    self.hits.push((HitKind::ComboAnchor, r));
                });
                ui.separator();
                let r = mcheck(
                    ui,
                    &self.man,
                    "Start queue automatically at (HH:MM):",
                    self.scheduler_enabled,
                );
                self.hits.push((HitKind::Check(CheckId::SchedOn), r));
                let before = self.scheduler_time.clone();
                let r = mtext(ui, "sched_time", &mut self.scheduler_time, "HH:MM", 90.0, false);
                self.hits.push((HitKind::Field("sched_time"), r));
                if self.scheduler_time != before && parse_hhmm(&self.scheduler_time).is_some() {
                    crate::model::ui_pref_set_str("scheduler_time", self.scheduler_time.trim());
                }
                let r = mcheck(
                    ui,
                    &self.man,
                    "Wake the computer from sleep to start it",
                    self.scheduler_wake,
                );
                self.hits.push((HitKind::Check(CheckId::SchedWake), r));
                if !sched_fired {
                    ui.small("Waiting for scheduled time…");
                } else {
                    ui.small("Scheduler already fired this session.");
                    let r = mbutton(ui, &self.man, "Reset Scheduler", 140.0, 30.0, false);
                    self.hits.push((HitKind::Btn(ButtonId::QSchedReset), r));
                }
                }
                ui.separator();
                ui.collapsing("Log", |ui| {
                    egui::ScrollArea::vertical().max_height(140.0).show(ui, |ui| {
                        for line in &log {
                            ui.monospace(line);
                        }
                    });
                });
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let r = mbutton(ui, &self.man, "Close", 110.0, 36.0, false);
                        self.hits.push((HitKind::Btn(ButtonId::QClose), r));
                    },
                );
            });
        });
        let was_open = self.show_queues;
        self.show_queues = open;
        if was_open && !open {
            self.save_ui_state();
        }
    }
    }

    /// A download's Properties / details window.
    pub(super) fn details_window(&mut self, ctx: &egui::Context) {
    if let Some(did) = self.details_id {
        let snap = self.downloads.iter().find(|d| d.id == did).cloned();
        match snap {
            None => self.details_id = None,
            Some(item) => {
                let active = self.tasks.contains_key(&did);
                let paused = matches!(item.status, Status::Paused);
                let finished = matches!(item.status, Status::Completed);
                let pct = (item.progress() * 100.0).clamp(0.0, 100.0);
                // Editing buffers: `item` is this frame's snapshot, so the
                // inputs edit locals that are written back after the UI.
                if self.det_for != Some(did) {
                    self.det_for = Some(did);
                    self.det_sum = item.checksum_sha256.clone();
                    self.det_more = false;
                }
                // A finished file shows only what people use: where it
                // is (Move), its address, the page it came from, Open
                // and Open folder. "More details" shows the rest.
                let more = !finished || self.det_more;
                let mut desc = item.description.clone();
                let mut user = item.username.clone();
                let mut pass = item.password.clone();
                let mut proxy = item.proxy.clone();
                if self.det_start_draft.0 != item.id {
                    self.det_start_draft = (item.id, item.start_at.clone());
                }
                let mut start_at = self.det_start_draft.1.clone();
                let mut sum = self.det_sum.clone();
                let mut referer = item.referer.clone();

                let det_w = modal_width(ctx, DP_W);
                let mut open = true;

                egui::Window::new("details_modal")
                    .id(egui::Id::new("details_modal"))
                    .order(egui::Order::Foreground)
                    .open(&mut open)
                    .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                    .pivot(egui::Align2::CENTER_CENTER)
                    .title_bar(false)
                    .collapsible(false)
                    .resizable(false)
                    .default_width(det_w)
                    .min_width(det_w.min(320.0))
                    .max_width(det_w)
                    .max_height((ctx.screen_rect().height() * 0.86).clamp(300.0, 900.0))
                    .frame(
                        egui::Frame::new()
                            .fill(pl().modal_bg)
                            .stroke(egui::Stroke::new(1.0_f32, pl().modal_bd))
                            .corner_radius(12.0)
                            .inner_margin(egui::Margin::ZERO),
                    )
                    .show(ctx, |ui| {
                        ui.set_width(det_w);
                        // The dialog is a card: no window item spacing
                        // between the header, the content and the bar.
                        ui.spacing_mut().item_spacing.y = 0.0;
                        // ---- title bar: file badge · name · close ----
                        let (bar, _) = ui.allocate_exact_size(
                            egui::vec2(det_w, 40.0),
                            egui::Sense::hover(),
                        );
                        let p = ui.painter().clone();
                        p.line_segment(
                            [
                                egui::pos2(bar.min.x, bar.max.y - 0.5),
                                egui::pos2(bar.max.x, bar.max.y - 0.5),
                            ],
                            egui::Stroke::new(1.0_f32, pl().modal_bd),
                        );
                        p.stext(
                            egui::pos2(bar.min.x + 22.0, bar.center().y),
                            egui::Align2::CENTER_CENTER,
                            file_icon(crate::model::category_of(&item.filename)).to_string(),
                            crate::fonts::icon(16.0),
                            pl().warning,
                        );
                        let close_r = egui::Rect::from_center_size(
                            egui::pos2(bar.max.x - 21.5, bar.center().y),
                            egui::vec2(25.0, 25.0),
                        );
                        let close_hover = self.man.hover(&close_r);
                        if close_hover {
                            p.rect_filled(close_r, 6.0, pl().surface_lt);
                        }
                        p.stext(
                            close_r.center(),
                            egui::Align2::CENTER_CENTER,
                            "\u{e5cd}".to_string(),
                            crate::fonts::icon(14.0),
                            if close_hover { pl().txt } else { pl().dim },
                        );
                        self.hits.push((HitKind::Btn(ButtonId::DClose), close_r));
                        // Filename between icon and X, elided on overflow.
                        // Drawn through the shaper so a Bangla caption name
                        // keeps its conjuncts and matra order.
                        let title_l = bar.min.x + 40.0;
                        let title_w = (close_r.min.x - 8.0 - title_l).max(40.0);
                        let shown = truncate_to_width(
                            &p,
                            &item.filename,
                            crate::fonts::semi(12.0),
                            pl().txt,
                            title_w,
                        );
                        crate::shaped::draw(
                            &p,
                            egui::pos2(title_l, bar.center().y),
                            egui::Align2::LEFT_CENTER,
                            &shown,
                            crate::fonts::semi(12.0),
                            pl().txt,
                        );

                        // ---- content (mock `.dlg-body`) ----
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 13,
                                top: 9,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                let row_w = det_w - 26.0;
                                ui.set_width(row_w);
                                let soft = mix(pl().modal_bg, pl().modal_bd, 0.45);

                                let (status_txt, status_col) = match &item.status {
                                    Status::Queued => ("Queued".to_string(), pl().dim),
                                    Status::Downloading => (
                                        if item.downloaded_bytes == 0 {
                                            "Connecting…".to_string()
                                        } else {
                                            "Downloading".to_string()
                                        },
                                        pl().primary,
                                    ),
                                    Status::Paused => ("Paused".to_string(), pl().warning),
                                    Status::Completed => ("Complete".to_string(), pl().success),
                                    Status::Failed(_) => ("Failed".to_string(), pl().error),
                                };

                                // ---- meta strip: Type | Status | Size ----
                                let (strip, _) = ui.allocate_exact_size(
                                    egui::vec2(row_w, 48.0),
                                    egui::Sense::hover(),
                                );
                                {
                                    let p = ui.painter();
                                    p.rect(
                                        strip,
                                        8.0,
                                        pl().surface,
                                        egui::Stroke::new(1.0_f32, soft),
                                        egui::StrokeKind::Inside,
                                    );
                                    let fr = [1.5_f32, 0.95, 1.0];
                                    let sum_fr: f32 = fr.iter().sum();
                                    let mut cx = strip.min.x;
                                    for i in 0..3 {
                                        let cw = row_w * fr[i] / sum_fr;
                                        if i > 0 {
                                            p.line_segment(
                                                [
                                                    egui::pos2(cx, strip.min.y + 6.0),
                                                    egui::pos2(cx, strip.max.y - 6.0),
                                                ],
                                                egui::Stroke::new(1.0_f32, soft),
                                            );
                                        }
                                        let tx = cx + 11.0;
                                        let tw = (cw - 22.0).max(10.0);
                                        p.stext(
                                            egui::pos2(tx, strip.min.y + 5.0),
                                            egui::Align2::LEFT_TOP,
                                            ["TYPE", "STATUS", "SIZE"][i],
                                            crate::fonts::reg(8.0),
                                            pl().dim,
                                        );
                                        let vy = strip.min.y + 17.0;
                                        match i {
                                            0 => {
                                                let tv = truncate_to_width(
                                                    p,
                                                    &dp_type_label(&item.filename),
                                                    crate::fonts::reg(11.0),
                                                    pl().txt,
                                                    tw,
                                                );
                                                p.stext(
                                                    egui::pos2(tx, vy),
                                                    egui::Align2::LEFT_TOP,
                                                    tv,
                                                    crate::fonts::reg(11.0),
                                                    pl().txt,
                                                );
                                            }
                                            1 => {
                                                p.circle_filled(
                                                    egui::pos2(tx + 2.5, vy + 5.5),
                                                    2.5,
                                                    status_col,
                                                );
                                                let sv = truncate_to_width(
                                                    p,
                                                    &status_txt,
                                                    crate::fonts::reg(11.0),
                                                    status_col,
                                                    (tw - 10.0).max(10.0),
                                                );
                                                p.stext(
                                                    egui::pos2(tx + 10.0, vy),
                                                    egui::Align2::LEFT_TOP,
                                                    sv,
                                                    crate::fonts::reg(11.0),
                                                    status_col,
                                                );
                                            }
                                            _ => {
                                                let raw = match item.total_bytes {
                                                    Some(t) if t > 0 => t,
                                                    _ => item.downloaded_bytes,
                                                };
                                                p.stext(
                                                    egui::pos2(tx, vy),
                                                    egui::Align2::LEFT_TOP,
                                                    format_bytes(raw),
                                                    crate::fonts::reg(11.0),
                                                    pl().txt,
                                                );
                                                p.stext(
                                                    egui::pos2(tx, vy + 14.0),
                                                    egui::Align2::LEFT_TOP,
                                                    format!("{} bytes", thousands(raw)),
                                                    crate::fonts::reg(8.5),
                                                    pl().dim,
                                                );
                                            }
                                        }
                                        cx += cw;
                                    }
                                }

                                // Live progress for anything not finished:
                                // one slim bar plus a summary line under the
                                // meta strip (the concept has no room for a
                                // second dialog).
                                if !finished {
                                    ui.add_space(8.0);
                                    let (br, _) = ui.allocate_exact_size(
                                        egui::vec2(row_w, 4.0),
                                        egui::Sense::hover(),
                                    );
                                    let pb = ui.painter();
                                    pb.rect_filled(br, 2.0, pl().track);
                                    let fill = br.width() * smooth_frac(ui.ctx(), item.id, item.progress() as f32);
                                    if fill > 0.5 {
                                        pb.rect_filled(
                                            egui::Rect::from_min_size(
                                                br.min,
                                                egui::vec2(fill, br.height()),
                                            ),
                                            2.0,
                                            pl().primary,
                                        );
                                    }
                                    let eta = format_eta(&item);
                                    let mut bits = vec![format!("{pct}%")];
                                    if item.speed_bps > 1.0 {
                                        bits.push(format_speed(item.speed_bps));
                                    }
                                    if eta != "-" {
                                        bits.push(format!("{eta} left"));
                                    }
                                    ui.add_space(3.0);
                                    dp_value(ui, &bits.join("  ·  "), pl().dim, 10.0, row_w);
                                    ui.add_space(3.0);
                                } else {
                                    ui.add_space(8.0);
                                }

                                // ---- Save to + Move ----
                                let dest = item.dest_path();
                                let exists = dest.exists();
                                let shown = if exists {
                                    dest.to_string_lossy().to_string()
                                } else if finished {
                                    "The file has been moved.".to_string()
                                } else {
                                    item.save_dir.clone()
                                };
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, if finished { "Saved in" } else { "Save to" });
                                    if finished {
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let r = dp_small(ui, &self.man, "Move", 56.0);
                                                self.hits.push((HitKind::Btn(ButtonId::DMove), r));
                                                let w = ui.available_width();
                                                dp_value(ui, &shown, pl().dim, 9.5, w);
                                            },
                                        );
                                    } else {
                                        let w = ui.available_width();
                                        dp_value(ui, &shown, pl().dim, 9.5, w);
                                    }
                                });
                                ui.add_space(4.0);

                                // ---- Address (media URL) + copy ----
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, "Address");
                                    let text_w = (ui.available_width() - 30.0).max(40.0);
                                    dp_value(ui, &item.url, pl().primary, 9.5, text_w);
                                    let r = dp_icon(ui, &self.man, MI_COPY);
                                    self.hits.push((HitKind::Btn(ButtonId::DCopyAddr), r));
                                });
                                if more {
                                    ui.add_space(5.0);
                                    dp_rule_soft(ui, soft);
                                    ui.add_space(5.0);
                                } else {
                                    ui.add_space(4.0);
                                }

                                // ---- Description (live note) ----
                                if more {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, "Description");
                                    let w = ui.available_width();
                                    let r = dp_input(ui, "det_desc", &mut desc, "Add a note", w, false, false);
                                    self.hits.push((HitKind::Field("det_desc"), r));
                                });
                                ui.add_space(4.0);
                                }

                                // ---- Start at + clock (Queue v2: start
                                // this row no earlier than HH:MM; blank =
                                // as soon as a slot is free) ----
                                if !finished {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, "Start at");
                                    let w = (ui.available_width() - 30.0).max(40.0);
                                    let r = dp_input(
                                        ui,
                                        "det_start",
                                        &mut start_at,
                                        "HH:MM (blank = now)",
                                        w,
                                        false,
                                        false,
                                    );
                                    self.hits.push((HitKind::Field("det_start"), r));
                                    dp_icon(ui, &self.man, MI_SCHEDULE);
                                });
                                if !start_at.trim().is_empty()
                                    && crate::model::parse_hhmm(&start_at).is_none()
                                {
                                    ui.add_space(2.0);
                                    dp_value(
                                        ui,
                                        "Use HH:MM (24-hour), e.g. 23:30.",
                                        pl().error,
                                        10.0,
                                        row_w,
                                    );
                                }
                                ui.add_space(4.0);
                                }

                                // ---- Web page + Referer ----
                                let web = page_url_of(&item.page());
                                if finished && !web.is_empty() {
                                    // One row like Address: the page it
                                    // came from, copy beside it.
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "From page");
                                        let text_w = (ui.available_width() - 30.0).max(40.0);
                                        dp_value(ui, &web, pl().primary, 9.5, text_w);
                                        let r = dp_icon(ui, &self.man, MI_COPY);
                                        self.hits.push((HitKind::Btn(ButtonId::DCopyPage), r));
                                    });
                                    ui.add_space(4.0);
                                } else if !web.is_empty() {
                                    dp_value(
                                        ui,
                                        "The web page from which this file was obtained:",
                                        pl().dim,
                                        9.5,
                                        row_w,
                                    );
                                    ui.add_space(2.0);
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 6.0;
                                        let text_w = (ui.available_width() - 26.0).max(40.0);
                                        dp_value(ui, &web, pl().primary, 10.5, text_w);
                                        let r = dp_icon(ui, &self.man, MI_COPY);
                                        self.hits.push((HitKind::Btn(ButtonId::DCopyPage), r));
                                    });
                                    ui.add_space(7.0);
                                }
                                if more {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, "Referer");
                                    let w = ui.available_width();
                                    let r = dp_input(
                                        ui,
                                        "det_ref",
                                        &mut referer,
                                        "https://… (empty = none)",
                                        w,
                                        false,
                                        false,
                                    );
                                    self.hits.push((HitKind::Field("det_ref"), r));
                                });
                                ui.add_space(4.0);
                                }

                                // ---- Integrity + Verify ----
                                if more && (finished || !item.checksum_sha256.trim().is_empty()) {
                                    ui.horizontal(|ui| {
                                        ui.spacing_mut().item_spacing.x = 10.0;
                                        dp_lbl(ui, "Integrity");
                                        if finished {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let vr = dp_small(ui, &self.man, "Verify", 62.0);
                                                    self.hits.push((
                                                        HitKind::Btn(ButtonId::DVerify),
                                                        vr,
                                                    ));
                                                    let w = ui.available_width();
                                                    let r = dp_input(
                                                        ui,
                                                        "det_sum",
                                                        &mut sum,
                                                        "SHA-256 (optional)",
                                                        w,
                                                        false,
                                                        false,
                                                    );
                                                    self.hits.push((HitKind::Field("det_sum"), r));
                                                },
                                            );
                                        } else {
                                            let w = ui.available_width();
                                            let r = dp_input(
                                                ui,
                                                "det_sum",
                                                &mut sum,
                                                "SHA-256 (optional)",
                                                w,
                                                false,
                                                false,
                                            );
                                            self.hits.push((HitKind::Field("det_sum"), r));
                                        }
                                    });
                                    let norm = crate::model::normalize_sha256(&sum);
                                    if !sum.trim().is_empty()
                                        && !crate::model::is_valid_sha256(&norm)
                                    {
                                        ui.add_space(2.0);
                                        dp_value(
                                            ui,
                                            "Invalid SHA-256 — 64 hex characters expected.",
                                            pl().error,
                                            10.0,
                                            row_w,
                                        );
                                    }
                                    ui.add_space(4.0);
                                }

                                if more {
                                dp_rule_soft(ui, soft);
                                ui.add_space(5.0);

                                // ---- Login + Password side by side ----
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let half = ((row_w - 8.0) / 2.0).max(60.0);
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(half, DP_ROW_H),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            ui.add(egui::Label::new(
                                                egui::RichText::new("Login")
                                                    .font(crate::fonts::reg(10.5))
                                                    .color(pl().dim),
                                            ));
                                            let w = ui.available_width();
                                            let r = dp_input(
                                                ui, "det_user", &mut user, "", w, false, false,
                                            );
                                            self.hits.push((HitKind::Field("det_user"), r));
                                        },
                                    );
                                    ui.allocate_ui_with_layout(
                                        egui::vec2(half, DP_ROW_H),
                                        egui::Layout::left_to_right(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 7.0;
                                            ui.add(egui::Label::new(
                                                egui::RichText::new("Password")
                                                    .font(crate::fonts::reg(10.5))
                                                    .color(pl().dim),
                                            ));
                                            let w = ui.available_width();
                                            let r = dp_input(
                                                ui, "det_pass", &mut pass, "", w, true, false,
                                            );
                                            self.hits.push((HitKind::Field("det_pass"), r));
                                        },
                                    );
                                });
                                ui.add_space(4.0);
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 10.0;
                                    dp_lbl(ui, "Proxy");
                                    let w = ui.available_width();
                                    let r = dp_input(ui, "det_proxy", &mut proxy, "host:port, socks5://… or direct (empty = Settings)", w, false, false);
                                    self.hits.push((HitKind::Field("det_proxy"), r));
                                });
                                }
                            });

                        // ---- bottom bar (mock `.bottom-bar`) ----
                        let (rule, _) = ui.allocate_exact_size(
                            egui::vec2(det_w, 1.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().line_segment(
                            [rule.left_center(), rule.right_center()],
                            egui::Stroke::new(1.0_f32, pl().modal_bd),
                        );
                        egui::Frame::new()
                            .inner_margin(egui::Margin {
                                left: 13,
                                right: 13,
                                top: 9,
                                bottom: 10,
                            })
                            .show(ui, |ui| {
                                if finished {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    let r = dp_button(
                                        ui,
                                        &self.man,
                                        if self.det_more { "Less" } else { "More details" },
                                        false,
                                    );
                                    self.hits.push((HitKind::Btn(ButtonId::DMore), r));
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            let r = dp_button(ui, &self.man, "Open", true);
                                            self.hits.push((HitKind::Btn(ButtonId::DOpen), r));
                                            let r = dp_button(ui, &self.man, "Open folder", false);
                                            self.hits.push((HitKind::Btn(ButtonId::DOpenFolder), r));
                                        },
                                    );
                                });
                                } else {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 8.0;
                                    if active || paused {
                                        let r = dp_button(
                                            ui,
                                            &self.man,
                                            if paused { "Resume" } else { "Pause" },
                                            false,
                                        );
                                        self.hits.push((HitKind::Btn(ButtonId::DResume), r));
                                    }
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 8.0;
                                            let r =
                                                dp_button(ui, &self.man, "OK", true);
                                            self.hits
                                                .push((HitKind::Btn(ButtonId::DClose), r));
                                            let r =
                                                dp_button(ui, &self.man, "Open", false);
                                            self.hits
                                                .push((HitKind::Btn(ButtonId::DOpen), r));
                                        },
                                    );
                                });
                                }
                            });
                    });

                // Persist the live edits (one write per changed field).
                self.det_start_draft.1 = start_at.clone();
                let mut dirty = false;
                if let Some(d) = self.downloads.iter_mut().find(|d| d.id == did) {
                    if d.description != desc {
                        d.description = desc;
                        dirty = true;
                    }
                    if d.username != user {
                        d.username = user;
                        dirty = true;
                    }
                    if d.proxy != proxy {
                        d.proxy = proxy;
                        dirty = true;
                    }
                    if d.password != pass {
                        d.password = pass;
                        dirty = true;
                    }
                    // Bad input never sticks: the previous schedule stays.
                    let next_start = start_at.trim().to_string();
                    if crate::model::parse_hhmm(&next_start).is_some() || next_start.is_empty() {
                        if d.start_at != next_start {
                            d.start_at = next_start;
                            dirty = true;
                        }
                    }
                    let next_ref = referer.trim().to_string();
                    if d.referer != next_ref {
                        d.referer = next_ref;
                        dirty = true;
                    }
                }
                self.det_sum = sum;
                let norm = crate::model::normalize_sha256(&self.det_sum);
                if norm.is_empty() || crate::model::is_valid_sha256(&norm) {
                    if let Some(d) = self.downloads.iter_mut().find(|d| d.id == did) {
                        if d.checksum_sha256 != norm {
                            d.checksum_sha256 = norm;
                            dirty = true;
                        }
                    }
                }
                if dirty {
                    self.save_queue();
                }
                if !open {
                    self.details_id = None;
                    self.det_for = None;
                }
            }
        }
    }
    }

    /// About Download Craft.
    pub(super) fn about_window(&mut self, ctx: &egui::Context) {
    if self.show_about {
        // About concept: a fixed 480 px card — centered header, brand row,
        // copy, credit box, update buttons, and a bordered footer. The whole
        // card is painted from its origin so the concept's pixel geometry
        // survives; hits go on the manual table like every other modal.
        let p = pl();
        let ab_w = modal_width(ctx, 480.0);
        let pad = 26.0;
        let body_w = (ab_w - pad * 2.0).max(120.0);
        let soft = mix(p.modal_bg, p.modal_bd, 0.45);
        let accent = p.primary;
        let dark = p.txt.r() > 128;
        let accent_hi = if dark {
            mix(p.primary, egui::Color32::WHITE, 0.18)
        } else {
            mix(p.primary, egui::Color32::BLACK, 0.12)
        };
        let green = p.success;
        let header_h = 46.0;
        let footer_h = 58.0;
        let btn_h = 34.0;

        let f_title = egui::FontId::proportional(13.0);
        let f_name = crate::fonts::semi(18.0);
        let f_tag = crate::fonts::semi(9.0);
        let f_body = egui::FontId::proportional(12.0);
        let f_small = egui::FontId::proportional(10.5);
        let f_ver = egui::FontId::proportional(11.0);
        let f_ver_b = crate::fonts::semi(11.0);
        let mono = egui::FontId::monospace(10.0);

        // Galleys are measured before the window opens so the card's height
        // is known exactly (the concept is a pixel layout, not a flow one).
        let lay = |t: &str, f: egui::FontId, c: egui::Color32, w: f32| {
            ctx.fonts(|fo| fo.layout(t.to_owned(), f, c, w))
        };
        let para = |spans: &[(&str, egui::Color32)]| {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = body_w;
            for (t, c) in spans {
                job.append(
                    t,
                    0.0,
                    egui::text::TextFormat {
                        font_id: f_body.clone(),
                        color: *c,
                        line_height: Some(19.8),
                        ..Default::default()
                    },
                );
            }
            ctx.fonts(|fo| fo.layout_job(job))
        };
        let desc1 = para(&[
            ("A lightweight download manager written in ", p.dim),
            ("Rust + egui", p.txt),
            (
                ". MIT licensed — free for open-source, closed-source, and commercial use.",
                p.dim,
            ),
        ]);
        let desc2 = para(&[(
            "Multi-connection segmented downloads, queue, scheduler, browser extension host.",
            p.dim,
        )]);
        let desc3 = para(&[("Interface design inspired by modern download managers.", p.dim)]);
        let credit = {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = body_w - 13.0 - 14.0 - 9.0 - 13.0;
            job.append(
                "Icons: Material Icons font (Apache-2.0, © Google). See ",
                0.0,
                egui::text::TextFormat {
                    font_id: f_small.clone(),
                    color: p.dm_lbl,
                    line_height: Some(16.3),
                    ..Default::default()
                },
            );
            job.append(
                " NOTICE.md ",
                0.0,
                egui::text::TextFormat {
                    font_id: mono.clone(),
                    color: p.dm_dim,
                    background: p.dm_card,
                    line_height: Some(16.3),
                    ..Default::default()
                },
            );
            job.append(
                ".",
                0.0,
                egui::text::TextFormat {
                    font_id: f_small.clone(),
                    color: p.dm_lbl,
                    line_height: Some(16.3),
                    ..Default::default()
                },
            );
            ctx.fonts(|fo| fo.layout_job(job))
        };
        let g_name = lay("Download Craft", f_name.clone(), p.txt, body_w);
        let g_ver = {
            let mut job = egui::text::LayoutJob::default();
            job.wrap.max_width = body_w;
            for (t, f, c) in [
                ("Version ", f_ver.clone(), p.dim),
                (crate::model::APP_VERSION, f_ver_b.clone(), accent_hi),
                (" — check this to confirm your build.", f_ver.clone(), p.dim),
            ] {
                job.append(
                    t,
                    0.0,
                    egui::text::TextFormat {
                        font_id: f,
                        color: c,
                        ..Default::default()
                    },
                );
            }
            ctx.fonts(|fo| fo.layout_job(job))
        };
        let status_g = if self.update_status.trim().is_empty() {
            None
        } else {
            Some(lay(&self.update_status, f_small.clone(), p.dim, body_w))
        };
        let hint_g = if self.update_asset.is_some() && !self.update_restart_ready {
            Some(lay(
                "Update now downloads the new version, checks it, replaces this copy's files and restarts. Your list and settings stay.",
                f_small.clone(),
                p.dm_lbl,
                body_w,
            ))
        } else {
            None
        };

        let brand_h = g_name.size().y.max(46.0) + 4.0 + g_ver.size().y;
        let credit_h = credit.size().y.max(14.0) + 18.0;
        let mut body_h = 18.0 + brand_h + 16.0 + 1.0 + 14.0;
        body_h += desc1.size().y + 10.0 + desc2.size().y + 10.0 + desc3.size().y + 14.0;
        body_h += credit_h + 14.0 + btn_h;
        if let Some(g) = &status_g {
            body_h += 8.0 + g.size().y;
        }
        if let Some(g) = &hint_g {
            body_h += 8.0 + g.size().y;
        }
        body_h += 16.0;
        // Natural height: the layout is absolute, so clamping it would push
        // the footer over the copy. It is sized to fit the app's smallest
        // window (840x480) instead.
        let ab_h = header_h + body_h + footer_h;

        let mut open = true;
        egui::Window::new("About")
            .id(egui::Id::new("about_modal"))
            .order(egui::Order::Foreground)
            .open(&mut open)
            .title_bar(false)
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .pivot(egui::Align2::CENTER_CENTER)
            .collapsible(false)
            .resizable(false)
            .fixed_size(egui::vec2(ab_w, ab_h))
            .frame(egui::Frame::new().inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                // Painting alone leaves the window's used rect empty, which
                // would anchor a zero-sized area at the screen centre. Claim
                // the card so the anchor/pivot place it exactly.
                ui.set_min_size(egui::vec2(ab_w, ab_h));
                let card = ui.max_rect();
                let pf = ui.painter().clone();
                // ---- card: faint top-lit gradient, 1 px border ----
                crate::dm::dm_gradient(
                    &pf,
                    card,
                    14.0,
                    mix(p.modal_bg, p.primary, 0.05),
                    p.modal_bg,
                );
                pf.rect_stroke(
                    card,
                    14.0,
                    egui::Stroke::new(1.0_f32, p.modal_bd),
                    egui::StrokeKind::Inside,
                );
                pf.hline(
                    card.x_range(),
                    card.top() + 0.5,
                    egui::Stroke::new(1.0_f32, wash(accent, 110)),
                );

                // ---- header: centered title + close ----
                let head = egui::Rect::from_min_size(card.min, egui::vec2(ab_w, header_h));
                pf.hline(
                    card.x_range(),
                    head.bottom() - 0.5,
                    egui::Stroke::new(1.0_f32, soft),
                );
                let title_g = pf.layout_no_wrap("About".to_owned(), f_title.clone(), p.txt);
                pf.galley(
                    egui::pos2(
                        head.center().x - title_g.size().x / 2.0,
                        head.center().y - title_g.size().y / 2.0,
                    ),
                    title_g,
                    p.txt,
                );
                let xr = egui::Rect::from_center_size(
                    egui::pos2(head.right() - 24.0, head.center().y),
                    egui::vec2(28.0, 28.0),
                );
                let xh = self.man.hover(&xr);
                if xh {
                    pf.rect_filled(xr, 7.0, p.dm_hover);
                }
                pf.text(
                    xr.center(),
                    egui::Align2::CENTER_CENTER,
                    "\u{e5cd}".to_string(),
                    crate::fonts::icon(12.0),
                    if xh { p.txt } else { p.dm_lbl },
                );
                self.hits.push((HitKind::Btn(ButtonId::AbClose), xr));

                // ---- body ----
                let bx = card.left() + pad;
                let mut y = head.bottom() + 18.0;
                // brand tile
                let tile = egui::Rect::from_min_size(egui::pos2(bx, y), egui::vec2(46.0, 46.0));
                pf.rect(
                    tile,
                    12.0,
                    wash(accent, 26),
                    egui::Stroke::new(1.0_f32, wash(accent, 72)),
                    egui::StrokeKind::Inside,
                );
                pf.text(
                    tile.center(),
                    egui::Align2::CENTER_CENTER,
                    "\u{e92d}".to_string(),
                    crate::fonts::icon(26.0),
                    accent,
                );
                // name + MIT tag, version under it
                let tx = tile.right() + 14.0;
                let block_h = g_name.size().y + 4.0 + g_ver.size().y;
                let ty = tile.center().y - block_h / 2.0;
                pf.galley(egui::pos2(tx, ty), g_name.clone(), p.txt);
                let tag_g = pf.layout_no_wrap("MIT".to_owned(), f_tag.clone(), green);
                let tag = egui::Rect::from_min_size(
                    egui::pos2(
                        tx + g_name.size().x + 8.0,
                        ty + g_name.size().y / 2.0 - 8.5,
                    ),
                    egui::vec2(tag_g.size().x + 16.0, 17.0),
                );
                pf.rect(
                    tag,
                    8.5,
                    wash(green, 30),
                    egui::Stroke::new(1.0_f32, wash(green, 64)),
                    egui::StrokeKind::Inside,
                );
                pf.galley(tag.center() - tag_g.size() / 2.0, tag_g, green);
                pf.galley(
                    egui::pos2(tx, ty + g_name.size().y + 4.0),
                    g_ver.clone(),
                    p.dim,
                );
                y += brand_h + 16.0;
                // divider
                pf.hline(bx..=card.right() - pad, y, egui::Stroke::new(1.0_f32, soft));
                y += 1.0 + 14.0;
                // copy
                for g in [&desc1, &desc2, &desc3] {
                    pf.galley(egui::pos2(bx, y), g.clone(), p.dim);
                    y += g.size().y + 10.0;
                }
                y += 4.0; // the last paragraph's 14 px margin
                // credit box
                let cb = egui::Rect::from_min_size(egui::pos2(bx, y), egui::vec2(body_w, credit_h));
                pf.rect(
                    cb,
                    9.0,
                    mix(p.modal_bg, p.surface_lt, 0.30),
                    egui::Stroke::new(1.0_f32, soft),
                    egui::StrokeKind::Inside,
                );
                pf.text(
                    egui::pos2(bx + 13.0 + 7.0, y + 9.0 + 7.0),
                    egui::Align2::CENTER_CENTER,
                    "\u{e88e}".to_string(),
                    crate::fonts::icon(14.0),
                    p.dm_lbl,
                );
                pf.galley(egui::pos2(bx + 13.0 + 14.0 + 9.0, y + 9.0), credit.clone(), p.dm_lbl);
                y += credit_h + 14.0;
                // ---- update buttons (opt-in; the asset queues like any
                // other file, never a silent self-replace) ----
                let b1 = about_btn(
                    &pf,
                    &self.man,
                    bx,
                    y,
                    if self.update_busy {
                        "Checking…"
                    } else {
                        "Check for updates"
                    },
                    Some("\u{e5d5}"),
                    false,
                );
                self.hits.push((HitKind::Btn(ButtonId::UpdCheck), b1));
                if self.update_restart_ready {
                    let b2 = about_btn(&pf, &self.man, b1.right() + 8.0, y, "Restart now", Some("\u{e5d5}"), true);
                    self.hits.push((HitKind::Btn(ButtonId::UpdRestart), b2));
                } else if self.update_asset.is_some() && !self.update_busy {
                    let b2 = about_btn(
                        &pf,
                        &self.man,
                        b1.right() + 8.0,
                        y,
                        "Update now",
                        Some("\u{e171}"),
                        true,
                    );
                    self.hits.push((HitKind::Btn(ButtonId::UpdDownload), b2));
                }
                y += btn_h;
                if let Some(g) = &status_g {
                    y += 8.0;
                    pf.galley(egui::pos2(bx, y), g.clone(), p.dim);
                    y += g.size().y;
                }
                if let Some(g) = &hint_g {
                    y += 8.0;
                    pf.galley(egui::pos2(bx, y), g.clone(), p.dm_lbl);
                }

                // ---- footer ----
                let foot = egui::Rect::from_min_max(
                    egui::pos2(card.left(), card.bottom() - footer_h),
                    card.max,
                );
                pf.rect_filled(foot, 0.0, mix(p.modal_bg, egui::Color32::BLACK, 0.12));
                pf.hline(
                    card.x_range(),
                    foot.top() + 0.5,
                    egui::Stroke::new(1.0_f32, soft),
                );
                let cw = {
                    let g = pf.layout_no_wrap("Close".to_owned(), f_body.clone(), egui::Color32::WHITE);
                    30.0 + g.size().x
                };
                let close_r = egui::Rect::from_min_size(
                    egui::pos2(card.right() - pad - cw, foot.center().y - btn_h / 2.0),
                    egui::vec2(cw, btn_h),
                );
                about_btn(
                    &pf,
                    &self.man,
                    close_r.left(),
                    close_r.top(),
                    "Close",
                    None,
                    true,
                );
                self.hits.push((HitKind::Btn(ButtonId::AbClose), close_r));
            });
    }
    }
}
