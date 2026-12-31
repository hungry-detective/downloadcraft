//! The Add download dialog: its body, credentials, the background start and recent folders.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// The Add download dialog: in the main window's canvas, or (the
    /// default) drawn into its own window, `in_window`.
    pub(crate) fn add_dialog_body(&mut self, ctx: &egui::Context, in_window: bool) {
        let psize = self.probe_size;
        let pbusy = self.probing;
        let mut open = self.show_add;
        // In-canvas centered modal (a separate OS window proved unstable
        // here, so the dialog lives in the main canvas like before).
        // The concept is a fixed-size dialog; only the advanced panel makes
        // it taller (the concept draws that collapsed).
        let extra_h = self.add_extra_h();
        let card_h = if in_window { DM_H + extra_h } else { (DM_H + extra_h).min((ctx.screen_rect().height() * 0.94).max(300.0)) };
        // A click on an open list is the list's, not of what is under it.
        if let (Some(list), Some(q)) = (self.add_choice_at.take(), self.man.pos()) {
            if list.contains(q) {
                self.man.consume();
            }
        }
        // In its own window the card fills the window; in the main canvas it
        // floats centred over the list.
        let mut body = |ui: &mut egui::Ui| {
                // Everything is painted from the card origin: the concept is
                // a pixel layout, not a flow layout.
                let card = ui.max_rect();
                let o = card.min;
                let p = ui.painter().clone();
                let at = |x: f32, y: f32, w: f32, h: f32| {
                    egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h))
                };
                // ---- card ----
                p.rect(
                    card,
                    8.0,
                    pl().dm_card,
                    egui::Stroke::new(1.0_f32, pl().dm_line),
                    egui::StrokeKind::Inside,
                );
                // ---- header: mark + title + window controls ----
                dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
                p.stext(
                    egui::pos2(o.x + 41.0, o.y + 20.0),
                    egui::Align2::LEFT_CENTER,
                    "Add download",
                    crate::fonts::semi(13.0),
                    pl().dm_txt,
                );
                p.line_segment(
                    [
                        egui::pos2(o.x + 1.0, o.y + 39.5),
                        egui::pos2(o.x + DM_W - 1.0, o.y + 39.5),
                    ],
                    egui::Stroke::new(1.0_f32, pl().dm_line),
                );
                // The dialog lives in the main canvas, so minimise/restore
                // drive the real OS window and the X closes the dialog.
                // The window buttons, as the main window draws them.
                let btns: Vec<(crate::dm::WinBtn, u8)> = if in_window {
                    vec![(crate::dm::WinBtn::Minimize, 0), (crate::dm::WinBtn::Close, 2)]
                } else {
                    let max = ui.ctx().input(|i| i.viewport().maximized.unwrap_or(false));
                    vec![(crate::dm::WinBtn::Minimize, 0), (crate::dm::WinBtn::Maximize(max), 1), (crate::dm::WinBtn::Close, 2)]
                };
                let rects = crate::dm::title_button_rects(o.x + DM_W - 4.0, o.y + 20.0, btns.len());
                for (r, (btn, ctl)) in rects.into_iter().zip(btns) {
                    crate::dm::draw_title_button(&p, r, btn, self.man.hover(&r));
                    if self.man.clicked(&r) {
                        match ctl {
                            0 => ui
                                .ctx()
                                .send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                            1 => {
                                let max = ui
                                    .ctx()
                                    .input(|i| i.viewport().maximized.unwrap_or(false));
                                ui.ctx()
                                    .send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                            }
                            _ => {
                                self.show_add = false;
                                self.add_focus_req = false;
                                self.add_recent_open = false;
                            }
                        }
                    }
                }
                // Its own window moves by its header, as a title bar does.
                if in_window {
                    let head = at(0.0, 0.0, 470.0, 39.0);
                    let press = ui.ctx().input(|i| i.pointer.primary_pressed().then(|| i.pointer.interact_pos()).flatten());
                    if press.is_some_and(|q| head.contains(q)) {
                        crate::platform::start_drag(ui.ctx());
                    }
                }
                // ---- row 1: URL + clipboard ----
                let url_box = at(DM_X, DM_ROW1, DM_W_IN, DM_BOX_H);
                let url_btn = egui::Rect::from_min_size(
                    egui::pos2(url_box.max.x - 33.0, url_box.min.y + 5.0),
                    egui::Vec2::splat(28.0),
                );
                crate::dm::dm_field_after(
                    ui,
                    "add_url",
                    url_box,
                    38.0,
                    url_btn.min.x - 6.0,
                    &mut self.add_url,
                    "https://…",
                    false,
                );
                crate::dm::field_icon(&p, url_box, IC_LINK);
                self.hits.push((HitKind::Field("add_url"), url_box));
                dm_icon_btn(&p, &self.man, url_btn, DmIcon::Clipboard, 14.0, 1.5, pl().dm_dim);
                self.hits.push((HitKind::Btn(ButtonId::AddPaste), url_btn));
                // ---- row 2: save folder | quality and size ----
                let url = self.add_url.trim().to_string();
                let video = has_qualities(&url);
                let bounds = egui::Rect::from_min_max(egui::pos2(card.min.x + 6.0, card.min.y + 42.0), egui::pos2(card.max.x - DM_X, card.max.y - 6.0));
                let offered = if video { qualities_of(&url, &self.add_yt_sides) } else { Vec::new() };
                let now = offered.iter().position(|(k, _)| k.eq_ignore_ascii_case(self.add_quality.trim())).unwrap_or(0);
                let choices = quality_rows(&url, &offered);
                // The list knows a quality's size before the check of the
                // link is through.
                let listed = choices.get(now).map(|c| c.small.clone()).filter(|s| !s.is_empty() && (pbusy || psize.is_none_or(|s| s == 0)));
                let known = listed.is_some() || !pbusy && psize.filter(|s| *s > 0).is_some();
                let size = if let Some(s) = listed { s } else if pbusy { "\u{2026}".to_string() } else { psize.filter(|s| *s > 0).map(format_bytes).unwrap_or_else(|| "\u{2014}".to_string()) };
                let text = match choices.get(now) {
                    Some(c) => format!("{} \u{b7} {size}", c.name),
                    None => size,
                };
                // A plain file's icon says what it is (archive, program...).
                let icon = choices.get(now).map(|c| c.icon).unwrap_or_else(|| file_icon(category_of(self.add_file.trim())));
                let [open_q, open_s] = &mut self.add_choice_open;
                let shown = crate::dm::Chip { icon, text: &text, many: choices.len() > 1, busy: pbusy && !known, known };
                let chip = crate::dm::choice_chip(ui, "add_quality", egui::pos2(o.x + DM_X + DM_W_IN, o.y + DM_ROW2), DM_BOX_H, DM_SIZE_W, &shown, open_q);
                let (pick, at_q) = crate::dm::choice_list(ui, "add_quality", chip, &choices, [quality_head(&url), "Sound only"], now, open_q, bounds);
                let path_box = egui::Rect::from_min_max(egui::pos2(o.x + DM_X, chip.min.y), egui::pos2(chip.min.x - 8.0, chip.max.y));
                let caret_btn = egui::Rect::from_min_size(
                    egui::pos2(path_box.max.x - 33.0, path_box.min.y + 5.0),
                    egui::Vec2::splat(28.0),
                );
                let folder_btn = egui::Rect::from_min_size(
                    egui::pos2(path_box.min.x + 6.0, caret_btn.min.y),
                    egui::Vec2::splat(28.0),
                );
                crate::dm::dm_field_after(
                    ui,
                    "add_dir",
                    path_box,
                    38.0,
                    caret_btn.min.x - 6.0,
                    &mut self.add_dir,
                    "Save folder",
                    false,
                );
                self.hits.push((HitKind::Field("add_dir"), path_box));
                dm_icon_btn(&p, &self.man, folder_btn, DmIcon::Folder, 14.0, 1.5, pl().dm_dim);
                self.hits.push((HitKind::Btn(ButtonId::AddFolder), folder_btn));
                dm_icon_btn(&p, &self.man, caret_btn, DmIcon::Chevron, 10.0, 2.0, pl().dm_dim);
                self.add_caret = Some(caret_btn);
                if self.man.clicked(&caret_btn) {
                    self.add_recent_open = !self.add_recent_open;
                }
                // ---- row 3: filename + refresh + advanced ----
                let gear_btn = at(DM_X + DM_W_IN - 38.0, DM_ROW3, 38.0, 38.0);
                let refr_btn = gear_btn.translate(egui::vec2(-46.0, 0.0));
                // The language of a video's sound, when it has several.
                let tracks = if video { crate::youtube::sound_tracks(&url) } else { Vec::new() };
                // The first is the original: nothing to ask for.
                let on = tracks.iter().position(|t| !self.add_lang.is_empty() && t.0 == self.add_lang).unwrap_or(0);
                let sounds = sound_rows(&tracks);
                let mut file_r = refr_btn.min.x - 8.0;
                let (mut pick_s, mut at_s) = (None, None);
                if sounds.len() > 1 {
                    let shown = crate::dm::Chip { icon: IC_SOUND, text: &sounds[on].name, many: true, busy: false, known: false };
                    let chip = crate::dm::choice_chip(ui, "add_sound", egui::pos2(file_r, refr_btn.min.y), DM_BOX_H, 0.0, &shown, open_s);
                    (pick_s, at_s) = crate::dm::choice_list(ui, "add_sound", chip, &sounds, ["", ""], on, open_s, bounds);
                    file_r = chip.min.x - 8.0;
                }
                self.add_choice_at = at_q.or(at_s);
                let mut changed = false;
                if let Some(i) = pick.filter(|i| *i != now) {
                    self.add_quality = offered[i].0.clone();
                    changed = true;
                }
                if let Some(i) = pick_s.filter(|i| *i != on) {
                    self.add_lang = if i == 0 { String::new() } else { tracks[i].0.clone() };
                    changed = true;
                }
                if changed {
                    // The size follows them: measure again.
                    self.stop_add_prestart(None);
                    self.probe_done_for.clear();
                }
                let file_box = egui::Rect::from_min_max(egui::pos2(o.x + DM_X, refr_btn.min.y), egui::pos2(file_r, refr_btn.max.y));
                // The video's picture before its name, or what kind of file it is.
                let sound = choices.get(now).is_some_and(|c| c.col == 1);
                let tile = name_tile(file_box, video);
                // The turning circle at the right keeps its own place.
                let naming = pbusy && (self.add_file.trim().is_empty() || self.add_file == self.add_file_auto);
                let name_r = file_box.max.x - if naming { 36.0 } else { 13.0 };
                crate::dm::dm_field_after(ui, "add_file", file_box, tile.max.x - file_box.min.x + 9.0, name_r, &mut self.add_file, "Filename", false);
                let picture = if video { self.picture_of(&url) } else { None };
                if !picture.is_some_and(|u| self.paint_picture(ui.ctx(), &p, u, url.clone(), tile)) {
                    name_icon(&p, tile, if sound { "Music" } else if video { "Video" } else { category_of(self.add_file.trim()) });
                }
                self.hits.push((HitKind::Field("add_file"), file_box));
                if naming {
                    // The real name is on its way (a video's title).
                    let a = (ui.input(|i| i.time) as f32 * 300.0) % 360.0;
                    dm_arc(&p, egui::pos2(file_box.max.x - 22.0, file_box.center().y), 6.0, a, a + 270.0, egui::Stroke::new(1.8_f32, DM_ACC()));
                    ui.ctx().request_repaint();
                }
                dm_icon_btn_box(&p, &self.man, refr_btn, DmIcon::Refresh, 14.0, 1.5, pl().dm_dim);
                self.hits.push((HitKind::Btn(ButtonId::AddRefresh), refr_btn));
                dm_icon_btn_box(&p, &self.man, gear_btn, DmIcon::Settings, 15.0, 1.5, pl().dm_dim);
                self.hits.push((HitKind::Btn(ButtonId::AddAdv), gear_btn));
                // ---- advanced panel (gear): same tokens, placeholders
                // instead of labels, per the concept's field style ----
                if self.add_adv {
                    let panel = at(DM_X, DM_ACT, DM_W_IN, DM_PANEL_H);
                    dm_box(&p, panel);
                    let cx = panel.min.x + 13.0;
                    let cw = panel.width() - 26.0;
                    let mut cy = panel.min.y + 13.0;
                    let row = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cw, 30.0));
                    p.stext(
                        egui::pos2(row.min.x, row.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Connections",
                        crate::fonts::reg(11.0),
                        pl().dm_dim,
                    );
                    let srect = egui::Rect::from_min_size(
                        egui::pos2(row.min.x + 92.0, row.min.y + 5.0),
                        egui::vec2(row.width() - 144.0, 20.0),
                    );
                    let frac =
                        (((self.add_conns as f64) - 1.0) / 15.0).clamp(0.0, 1.0) as f32;
                    dm_slider(&p, &self.man, srect, frac);
                    self.hits.push((
                        HitKind::Slider(SliderId::AddConns, 1.0, 32.0, false),
                        srect,
                    ));
                    p.stext(
                        egui::pos2(row.max.x, row.center().y),
                        egui::Align2::RIGHT_CENTER,
                        format!("{}", self.add_conns),
                        crate::fonts::reg(11.0),
                        pl().dm_txt,
                    );
                    cy += 38.0;
                    let half = (cw - 8.0) / 2.0;
                    let r_ref = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(half, DM_BOX_H));
                    let r_cok = egui::Rect::from_min_size(
                        egui::pos2(cx + half + 8.0, cy),
                        egui::vec2(half, DM_BOX_H),
                    );
                    dm_field(ui, "add_ref", r_ref, r_ref.max.x - 13.0, &mut self.add_referer, "Referer (optional)", false);
                    self.hits.push((HitKind::Field("add_ref"), r_ref));
                    dm_field(ui, "add_cookie", r_cok, r_cok.max.x - 13.0, &mut self.add_cookie, "Cookie (optional)", false);
                    self.hits.push((HitKind::Field("add_cookie"), r_cok));
                    cy += DM_BOX_H + 8.0;
                    let r_usr = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(half, DM_BOX_H));
                    let r_pwd = egui::Rect::from_min_size(
                        egui::pos2(cx + half + 8.0, cy),
                        egui::vec2(half, DM_BOX_H),
                    );
                    dm_field(ui, "add_user", r_usr, r_usr.max.x - 13.0, &mut self.add_user, "User (optional)", false);
                    self.hits.push((HitKind::Field("add_user"), r_usr));
                    dm_field(ui, "add_pass", r_pwd, r_pwd.max.x - 13.0, &mut self.add_pass, "Password", true);
                    self.hits.push((HitKind::Field("add_pass"), r_pwd));
                    cy += DM_BOX_H + 8.0;
                    // Checksum, then only a part of a video (From / To).
                    let r_sum = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(half, DM_BOX_H));
                    dm_field(ui, "add_sum", r_sum, r_sum.max.x - 13.0, &mut self.add_checksum, "SHA-256 (optional)", false);
                    self.hits.push((HitKind::Field("add_sum"), r_sum));
                    let quarter = (half - 8.0) / 2.0;
                    let r_pf = egui::Rect::from_min_size(egui::pos2(cx + half + 8.0, cy), egui::vec2(quarter, DM_BOX_H));
                    let r_pt = egui::Rect::from_min_size(egui::pos2(r_pf.max.x + 8.0, cy), egui::vec2(quarter, DM_BOX_H));
                    dm_field(ui, "add_pfrom", r_pf, r_pf.max.x - 13.0, &mut self.add_part_from, "Part from", false);
                    self.hits.push((HitKind::Field("add_pfrom"), r_pf));
                    dm_field(ui, "add_pto", r_pt, r_pt.max.x - 13.0, &mut self.add_part_to, "to (2:10)", false);
                    self.hits.push((HitKind::Field("add_pto"), r_pt));
                    cy += DM_BOX_H + 8.0;
                    let r_px = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cw, DM_BOX_H));
                    dm_field(ui, "add_proxy", r_px, r_px.max.x - 13.0, &mut self.add_proxy, "Proxy for this download (host:port, socks5://…, or direct for none)", false);
                    self.hits.push((HitKind::Field("add_proxy"), r_px));
                    cy += DM_BOX_H + 8.0;
                    let ow = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cw, 22.0));
                    let cbx = egui::Rect::from_min_size(
                        egui::pos2(ow.min.x, ow.center().y - 8.0),
                        egui::Vec2::splat(16.0),
                    );
                    if self.add_overwrite {
                        p.rect_filled(cbx, 4.0, DM_ACC());
                        dm_icon(
                            &p,
                            egui::Rect::from_center_size(cbx.center(), egui::Vec2::splat(12.0)),
                            DmIcon::Check,
                            egui::Color32::WHITE,
                            2.5,
                        );
                    } else {
                        p.rect(
                            cbx,
                            4.0,
                            pl().dm_card,
                            egui::Stroke::new(1.0_f32, pl().dm_box_bd),
                            egui::StrokeKind::Inside,
                        );
                    }
                    p.stext(
                        egui::pos2(cbx.max.x + 8.0, ow.center().y),
                        egui::Align2::LEFT_CENTER,
                        "Overwrite file if it already exists",
                        crate::fonts::reg(11.0),
                        pl().dm_dim,
                    );
                    self.hits.push((HitKind::Check(CheckId::AddOverwrite), ow));
                }
                // ---- actions (manual hit table, as before) ----
                let act_y = DM_ACT + extra_h;
                let add_btn = at(DM_X, act_y, 100.0, 36.0);
                dm_btn_icon(&p, &self.man, add_btn, IC_ADD, "Add");
                self.hits.push((HitKind::Btn(ButtonId::AddAdd), add_btn));
                // Send to a paired phone or computer instead of downloading
                // here; Download after it.
                let devices = crate::sendto::computers();
                let sends = !devices.is_empty() && !self.add_url.trim().is_empty();
                let dl_btn = egui::Rect::from_min_size(
                    egui::pos2(add_btn.max.x + if sends { 146.0 } else { 8.0 }, add_btn.min.y),
                    egui::vec2(140.0, 36.0),
                );
                dm_gradient(&p, dl_btn, DM_RAD, DM_ACC(), DM_ACC2());
                if self.man.hover(&dl_btn) {
                    p.rect_filled(dl_btn, DM_RAD, egui::Color32::from_white_alpha(22));
                }
                crate::dm::icon_label(&p, dl_btn, IC_DOWNLOAD, "Download", crate::fonts::semi(13.0), egui::Color32::WHITE);
                self.hits.push((HitKind::Btn(ButtonId::AddDownload), dl_btn));
                if sends {
                    let send_btn = egui::Rect::from_min_size(egui::pos2(add_btn.max.x + 8.0, add_btn.min.y), egui::vec2(130.0, 36.0));
                    let label = if devices.len() == 1 { "Send to phone" } else { "Send to\u{2026}" };
                    dm_btn_icon(&p, &self.man, send_btn, IC_PHONE, label);
                    let resp = ui.interact(send_btn, egui::Id::new("add_send_to"), egui::Sense::click())
                        .on_hover_text(if devices.len() == 1 { format!("Download it on {} instead", devices[0].name) } else { "Download it on a paired device instead".into() });
                    let mut chosen: Option<crate::sendto::Computer> = None;
                    if devices.len() == 1 {
                        if resp.clicked() {
                            chosen = Some(devices[0].clone());
                        }
                    } else {
                        egui::Popup::menu(&resp).show(|ui| {
                            for d in &devices {
                                if ui.button(&d.name).clicked() {
                                    chosen = Some(d.clone());
                                }
                            }
                        });
                    }
                    if let Some(to) = chosen {
                        let name = to.name.clone();
                        crate::sendto::send_link_in_background(self.add_url.trim().to_string(), self.add_file.trim().to_string(), self.add_quality_full(), to);
                        self.push_log(format!("Sent to {name}: {}", self.add_url.trim()));
                        self.show_add = false;
                    }
                }
                let cancel_btn = egui::Rect::from_min_size(
                    egui::pos2(o.x + DM_W - 17.0 - 100.0, add_btn.min.y),
                    egui::vec2(100.0, 36.0),
                );
                dm_btn_icon(&p, &self.man, cancel_btn, IC_CLOSE, "Cancel");
                self.hits.push((HitKind::Btn(ButtonId::AddCancel), cancel_btn));
        };
        if in_window {
            egui::CentralPanel::default().frame(egui::Frame::new()).show(ctx, |ui| {
                let card = egui::Rect::from_min_size(ui.max_rect().min, egui::vec2(DM_W, card_h));
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(card));
                body(&mut child);
            });
        } else {
            egui::Window::new("Add download")
                .id(egui::Id::new("add_download_modal"))
                .order(egui::Order::Foreground)
                .open(&mut open)
                .title_bar(false)
                .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
                .pivot(egui::Align2::CENTER_CENTER)
                .collapsible(false)
                .resizable(false)
                .fixed_size(egui::vec2(DM_W, card_h))
                .frame(egui::Frame::new())
                .show(ctx, |ui| body(ui));
        }
        self.list_dialog(ctx);
        // The egui X button can't be relied on: keep the flag unless
        // our own Cancel/Add/Download closed it.
        self.show_add = open && self.show_add;
        if self.add_dir.trim().is_empty() {
            self.add_dir = dirs::download_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
        }
        // ---- recent-folders menu (the path field's caret) ----
        // A click outside the caret and outside the menu closes it. The
        // caret rect is this frame's; the menu rect is derived, never
        // stored, so the two can't drift apart.
        if self.add_recent_open && ctx.input(|i| i.pointer.any_click()) {
            let pos = ctx.input(|i| i.pointer.interact_pos());
            let rows = self.add_recent_dirs().len();
            let menu = self.add_caret.map(|c| dm_menu_rect(c, rows));
            let inside = |r: Option<egui::Rect>| match (r, pos) {
                (Some(r), Some(q)) => r.contains(q),
                _ => false,
            };
            if !inside(self.add_caret) && !inside(menu) {
                self.add_recent_open = false;
            }
        }
        if self.add_recent_open {
            match self.add_caret {
                None => self.add_recent_open = false,
                Some(caret) => {
                    let anchors = self.add_recent_dirs();
                    let mut pick: Option<String> = None;
                    egui::Area::new(egui::Id::new("add_recent_menu"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(dm_menu_rect(caret, anchors.len()).min)
                        .show(ctx, |ui| {
                            egui::Frame::new()
                                .fill(pl().dm_card)
                                .stroke(egui::Stroke::new(1.0_f32, pl().dm_line))
                                .corner_radius(DM_RAD)
                                .inner_margin(egui::Margin::same(6))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 0.0;
                                    for d in &anchors {
                                        let resp = ui
                                            .add_sized(
                                                egui::vec2(308.0, 24.0),
                                                egui::Button::new(
                                                    egui::RichText::new(elide_left(d, 46))
                                                        .size(11.0)
                                                        .color(pl().dm_txt),
                                                )
                                                .fill(egui::Color32::TRANSPARENT)
                                                .stroke(egui::Stroke::NONE),
                                            )
                                            .on_hover_text(d);
                                        if resp.clicked() {
                                            pick = Some(d.clone());
                                        }
                                    }
                                });
                        });
                    if let Some(d) = pick {
                        self.add_dir = d;
                        self.add_recent_open = false;
                    }
                }
            }
        }
    }
    /// Menubar dropdown items for `render_popup`. (label, MenuItem act.)
    /// The Theme menu marks the active theme (19 system, 20 dark, 22 light).
    pub(crate) fn drop_rows(&self, menu: u8) -> Vec<(String, Option<HitKind>)> {
        let mut out = Vec::new();
        for (label, act) in Self::menu_items(menu) {
            if label.is_empty() {
                out.push((String::new(), None));
                continue;
            }
            // Menu text in the interface language.
            let label = crate::i18n::t(&label).to_string();
            // A section heading: drawn small and dim, not clickable.
            if act == 0 {
                out.push((format!("{POPUP_HEAD}{label}"), None));
                continue;
            }
            let mut text = label.clone();
            if menu == 3 {
                let (look, mode) = crate::skins::split(&self.theme);
                let (key, cur) = match act {
                    19 => ("system", mode),
                    20 => ("dark", mode),
                    21 => ("black", mode),
                    22 => ("light", mode),
                    26 => ("craft", look),
                    27 => ("pelican", look),
                    28 => ("petal", look),
                    29 => ("classic", look),
                    40..=59 => {
                        let files = crate::theme_files::list();
                        match files.get((act - 40) as usize) {
                            Some(e) if e.key == look => (look, look),
                            Some(_) => ("x", "y"),
                            None => ("", ""),
                        }
                    }
                    _ => ("", ""),
                };
                // Marked here, drawn as a tick icon by `render_popup` (the
                // text font has no check mark glyph: it showed as a box).
                if !key.is_empty() && cur == key {
                    text = format!("{POPUP_CHECK}{text}");
                } else if !key.is_empty() {
                    text = format!("{POPUP_INDENT}{text}");
                }
            }
            out.push((text, Some(HitKind::MenuItem(act))));
        }
        out
    }

    /// Row context-menu rows for `render_popup`.
    pub(crate) fn frac_to_val(frac: f64, min: f64, max: f64, log: bool) -> f64 {
        let f = frac.clamp(0.0, 1.0);
        if log {
            (min.ln() + f * (max.ln() - min.ln())).exp()
        } else {
            min + f * (max - min)
        }
    }

    pub(crate) fn slider_get(&self, id: SliderId) -> f64 {
        match id {
            SliderId::AddConns => self.add_conns as f64,
            SliderId::LimitKB => self.speed_limit_kbps.max(50) as f64,
            SliderId::Timeout => self.timeout_secs as f64,
            SliderId::Retries => self.max_retries as f64,
            SliderId::DefConns => self.connections_default as f64,
            SliderId::QMax => self.max_concurrent as f64,
        }
    }

    pub(crate) fn slider_set(&mut self, id: SliderId, v: f64) {
        match id {
            SliderId::AddConns => self.add_conns = (v as usize).clamp(1, 32),
            SliderId::LimitKB => self.speed_limit_kbps = (v as u64).clamp(50, 20000),
            SliderId::Timeout => self.timeout_secs = (v as u64).clamp(5, 600),
            SliderId::Retries => self.max_retries = (v as u32).clamp(1, 20),
            SliderId::DefConns => self.connections_default = (v as usize).clamp(1, 32),
            SliderId::QMax => {
                self.max_concurrent = (v as usize).clamp(1, 16);
                self.fill_next();
            }
        }
    }

    /// A manually opened Add dialog starts without the last browser
    /// capture's session: its cookie, referer, captured headers and login
    /// would otherwise be sent to whatever URL is typed next.
    pub(crate) fn clear_add_credentials(&mut self) {
        self.add_referer.clear();
        self.add_cookie.clear();
        self.add_headers.clear();
        self.add_browser = None;
        self.add_page.clear();
        self.add_thumb.clear();
        self.add_user.clear();
        self.add_proxy.clear();
        self.add_pass.clear();
    }

    /// Manual dialog/toast button dispatcher (driven by process_hits).
    /// Validate + queue the Add dialog contents (shared by Add/Download).
    pub(crate) fn commit_add(&mut self, download: bool) {
        // A batch pattern (img[001-120].jpg): every URL it names goes to the
        // pick-and-queue window instead of becoming one row.
        if let Some(urls) = crate::model::expand_batch(self.add_url.trim()) {
            let links: Vec<crate::native_host::PageLink> = urls
                .into_iter()
                .map(|url| crate::native_host::PageLink { url, text: String::new() })
                .collect();
            let n = links.len();
            match crate::native_host::open_links_window(self.add_url.trim(), "Batch download", &self.add_cookie, &links) {
                Ok(()) => self.push_log(format!("Batch pattern: {n} links - pick them in the window that opened.")),
                Err(e) => self.push_log(format!("Batch pattern: {e}")),
            }
            self.show_add = false;
            return;
        }
        // A Thunder / FlashGet / QQ link: the address inside it.
        if let Some(inner) = crate::model::decode_vendor_link(&self.add_url) {
            if self.add_file.trim().is_empty() || self.add_file == filename_from_url(self.add_url.trim()) {
                self.add_file = filename_from_url(&inner);
            }
            self.add_url = inner;
        }
        // A whole folder (FTP folder, Drive folder, GitHub release): its
        // files are listed in the Site Grabber to tick and queue.
        if crate::folders::is_folder_link(self.add_url.trim()) {
            crate::grab_window::spawn(self.add_url.trim());
            self.push_log("Folder link: pick its files in the Site Grabber window.".to_string());
            self.show_add = false;
            return;
        }
        // "url | mirror | mirror": one download, several sources.
        if self.add_url.contains('|') {
            let (main, mirrors) = crate::model::split_mirrors(&self.add_url);
            self.add_url = main;
            self.add_mirrors = mirrors;
        }
        if !is_download_url(self.add_url.trim()) {
            self.show_add = true;
            self.push_log("Add download: invalid URL (need http/https).");
            return;
        }
        // A video started before its title was read: a video's name at least
        // (its folder goes by that); the download names it after the title.
        let link_name = filename_from_url(self.add_url.trim());
        if has_qualities(self.add_url.trim()) && (self.add_file.trim().is_empty() || self.add_file == link_name || crate::model::is_fallback_filename(&self.add_file)) {
            let ext = match crate::engine::split_extras(&self.add_quality).0.to_ascii_lowercase().as_str() {
                "mp3" | "audio" => "mp3",
                "m4a" | "audio-m4a" => "m4a",
                "aac" | "audio-aac" => "aac",
                _ => "mp4",
            };
            self.add_file = format!("{}.{ext}", link_name.trim_end_matches(".bin"));
        }
        // A Hugging Face model's page: its files open in the model window
        // (one version picked, checked by SHA-256) instead of the page.
        if crate::hf::is_model_page(self.add_url.trim()) {
            crate::hf::spawn(self.add_url.trim());
            self.push_log("Hugging Face model: pick its files in the window that opened.".to_string());
            self.show_add = false;
            return;
        }
        // A folder on Google Drive, Pixeldrain or Mediafire: its files open
        // in Download all links to pick from (src/hosts.rs).
        if crate::hosts::is_folder(self.add_url.trim()) {
            let url = self.add_url.trim().to_string();
            let opts = EngineOpts { proxy_url: self.proxy_url.clone(), user_agent: self.user_agent.clone(), ..Default::default() };
            let (tx, rx) = std::sync::mpsc::channel();
            self.rt.spawn(async move {
                let msg = match opts.build_client() {
                    Ok(client) => match crate::hosts::list(&client, &url).await {
                        Ok(files) if !files.is_empty() => {
                            let n = files.len();
                            let links: Vec<crate::native_host::PageLink> = files
                                .into_iter()
                                .map(|(u, name)| crate::native_host::PageLink { url: u, text: name })
                                .collect();
                            match tokio::task::spawn_blocking(move || crate::native_host::open_links_window(&url, "Folder", "", &links)).await {
                                Ok(Ok(())) => format!("Folder: {n} files - pick them in the window that opened."),
                                Ok(Err(e)) => format!("Folder: {e}"),
                                Err(e) => format!("Folder: {e}"),
                            }
                        }
                        Ok(_) => "Folder: it has no files.".to_string(),
                        Err(e) => format!("Folder: {e:#}"),
                    },
                    Err(e) => format!("Folder: {e:#}"),
                };
                let _ = tx.send(msg);
            });
            self.host_folder_rx = Some(rx);
            self.show_add = false;
            self.push_log("Listing the folder… a window opens to pick the files.");
            return;
        }
        // One video of a playlist: which of the two was meant?
        if !phone::phone_mode() && crate::engine::video_in_list(self.add_url.trim()).is_some() {
            self.show_add = true;
            self.list_ask = Some(download);
            return;
        }
        // A YouTube playlist or channel: list its videos to pick from.
        if crate::engine::is_youtube_list(self.add_url.trim()) {
            self.list_playlist(self.add_url.trim().to_string());
            return;
        }
        let csum = crate::model::normalize_sha256(&self.add_checksum);
        if !csum.is_empty() && !crate::model::is_valid_sha256(&csum) {
            self.show_add = true;
            self.push_log("Add download: invalid SHA-256 (want 64 hex chars).");
            return;
        }
        // Only a part of the video: From (empty = the start) to To.
        let part = match part_range(&self.add_part_from, &self.add_part_to) {
            Ok(p) => p,
            Err(why) => {
                self.show_add = true;
                self.push_log(format!("Add download: {why}"));
                return;
            }
        };
        let quality_full = match part {
            Some((a, b)) => format!("{}@part={a:.3}-{b:.3}", self.add_quality_full()),
            None => self.add_quality_full(),
        };
        // Same URL already tracked: a live row (queued/downloading/paused, or
        // finished with its file present) blocks a duplicate, but a DEAD row —
        // failed, or "Completed" with the file gone — is refreshed in place
        // below so a stale entry never dead-ends the user.
        let mut existing = self
            .downloads
            .iter()
            // Same download = same URL at the same quality (one page at
            // 1080p and 720p is two files), as everywhere else.
            .position(|d| {
                d.url == self.add_url.trim() && crate::model::same_quality(&d.quality_pref, &quality_full)
            });
        // Options -> Downloads: "If a duplicate download link is added".
        let mut dup_numbered = false;
        if let Some(pos) = existing {
            let dead = match &self.downloads[pos].status {
                Status::Failed(_) => true,
                Status::Completed => !crate::model::is_there(&self.downloads[pos].dest_path()) || crate::model::picture_only(&self.downloads[pos], &self.add_file),
                _ => false,
            };
            if !dead {
                match crate::model::ui_pref_str("duplicate_action", "ask").as_str() {
                    "number" => {
                        existing = None;
                        dup_numbered = true;
                    }
                    "overwrite" => {
                        existing = None;
                        self.add_overwrite = true;
                    }
                    "complete" => {
                        let (id, done) = (self.downloads[pos].id, matches!(self.downloads[pos].status, Status::Completed));
                        self.show_add = false;
                        self.stop_add_prestart(None);
                        if done {
                            Self::spawn_complete(id);
                        } else {
                            self.resume(id);
                        }
                        self.push_log(format!("Add download: already in the list as #{id} — {}.", if done { "showing it" } else { "resuming it" }));
                        return;
                    }
                    _ => {
                        self.show_add = true;
                        self.push_log("Add download: that URL is already queued.");
                        return;
                    }
                }
            }
        }
        if self.add_file.trim().is_empty() {
            self.add_file = filename_from_url(&self.add_url);
        }
        if self.add_dir.trim().is_empty() {
            self.add_dir = dirs::download_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
        }
        // The site's own folder (Settings → Site rules), unless another one
        // was picked here; three picks of one folder offer such a rule.
        let own_dir = !crate::model::same_folder(&self.add_dir, &self.dir_at_open);
        self.dir_at_open = self.add_dir.clone();
        let usual = crate::model::ui_pref_str("save_dir", "");
        let elsewhere = !usual.is_empty() && !crate::model::same_folder(&self.add_dir, &usual);
        let mut final_dir = self.save_dir_for(&self.add_file);
        match crate::places::rule(self.add_url.trim(), &self.add_page).map(|r| r.folder).filter(|f| !f.trim().is_empty() && !own_dir) {
            Some(f) => final_dir = f.trim().to_string(),
            None => {
                if let Some(o) = crate::places::chose(self.add_url.trim(), &self.add_page, &self.add_dir, own_dir || elsewhere, &quality_full) {
                    notify_place(&o);
                }
            }
        }
        let mut id = match existing {
            Some(pos) => {
                // Refresh the dead row in place (same id): drop any stale
                // resume state so a mixed-URL resume can't corrupt the file.
                // A failed row added again into the same file continues from
                // what it already has.
                let id = self.downloads[pos].id;
                let dp = self.downloads[pos].dest_path();
                let same_file = std::path::Path::new(&final_dir).join(self.add_file.trim()) == dp;
                if !(matches!(self.downloads[pos].status, Status::Failed(_)) && same_file && crate::engine::has_partial(&dp)) {
                    crate::model::drop_resume_state(&dp);
                }
                id
            }
            None => 0,
        };
        // A name never leaves its folder ("C:evil.dll", "a.exe:stream").
        let mut item = DownloadItem::new(
            id,
            self.add_url.trim().to_string(),
            crate::engine::sanitize_filename(self.add_file.trim()),
            final_dir,
            self.add_conns,
        );
        item.own_dir = true;
        item.referer = self.add_referer.clone();
        item.page_url = std::mem::take(&mut self.add_page);
        item.thumb = std::mem::take(&mut self.add_thumb);
        if item.thumb.is_empty() && !is_youtube_video_link(&item.url) {
            item.thumb = self.picture_of(&item.url).unwrap_or_default();
        }
        item.cookie = self.add_cookie.clone();
        // Captured headers belong to that one capture: never reuse them for
        // a later manual add.
        item.extra_headers = std::mem::take(&mut self.add_headers);
        item.browser = self.add_browser.take();
        item.mirrors = std::mem::take(&mut self.add_mirrors);
        item.username = self.add_user.clone();
        item.password = self.add_pass.clone();
        item.proxy = self.add_proxy.trim().to_string();
        item.checksum_sha256 = csum;
        item.overwrite_existing = self.add_overwrite;
        item.quality_pref = quality_full.clone();
        // A part is its own file: "<name> [part 2-10 to 5-40].mp4".
        if let Some((a, b)) = part {
            let path = std::path::Path::new(&item.filename);
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
            let ext = path.extension().map(|e| e.to_string_lossy().to_string()).filter(|e| !e.is_empty()).unwrap_or_else(|| "mp4".into());
            let tag = |x: f64| crate::engine::fmt_clock(x).replace(':', "-");
            item.filename = format!("{stem} [part {} to {}].{ext}", tag(a), tag(b));
            item.duration_secs = (b - a).max(1.0).round() as u64;
        }
        if dup_numbered {
            // A numbered copy: a name no file and no other row uses yet.
            let dir = std::path::PathBuf::from(&item.save_dir);
            let path = std::path::Path::new(&item.filename);
            let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
            let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
            for i in 1..10000 {
                let name = format!("{stem} ({i}){ext}");
                let cand = dir.join(&name);
                if !cand.exists() && !crate::engine::has_partial(&cand) && !self.downloads.iter().any(|d| d.dest_path() == cand) {
                    item.filename = name;
                    break;
                }
            }
        }
        if item.downloaded_bytes == 0 && crate::engine::has_partial(&item.dest_path()) {
            item.downloaded_bytes = crate::model::partial_bytes(&item.dest_path());
        }
        // Probed (or browser-measured) size survives queueing so the engine
        // and progress UI know the total even if a re-probe would 403.
        item.total_bytes = self.probe_size.filter(|s| *s > 0);
        if !self.add_overwrite {
            let dest = item.dest_path();
            if dest.exists() {
                self.push_log(format!(
                    "Note: {} exists — will save as a numbered copy unless overwritten.",
                    item.filename
                ));
            }
        }
        // What the dialog already downloaded continues as this file, so the
        // progress window opens at those bytes instead of starting over.
        let mut finished_early = false;
        let dest = item.dest_path();
        if self.add_pre.as_ref().is_some_and(|p| p.url == item.url)
            && !dest.exists()
            && !crate::engine::has_partial(&dest)
        {
            let got = self.add_pre.as_ref().map_or(0, |p| p.shared.downloaded.load(Ordering::SeqCst));
            if self.stop_add_prestart(Some(&dest)) {
                let len = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                item.total_bytes = Some(len);
                item.downloaded_bytes = len;
                item.status = Status::Completed;
                finished_early = true;
            } else {
                item.downloaded_bytes = got;
            }
        } else {
            self.stop_add_prestart(None);
        }
        match existing {
            Some(pos) => {
                self.downloads[pos] = item;
                self.push_log(format!("Re-queued #{id}"));
            }
            None => {
                if !self.persist_new_item(&mut item) { self.show_add=true; return; }
                id=item.id;
                self.downloads.retain(|d|d.id!=id);
                self.downloads.push(item);
                self.push_log(format!("Queued #{id}"));
            }
        }
        self.save_queue();
        self.show_add = false;
        self.add_focus_req = false;
        self.add_url.clear();
        self.add_file.clear();
        self.add_file_auto.clear();
        self.add_checksum.clear();
                self.add_part_from.clear();
                self.add_part_to.clear();
        self.add_quality.clear();
        self.add_lang.clear();
        self.clear_add_credentials();
        if finished_early {
            self.push_log(format!("#{id} finished while the dialog was open."));
        } else if download {
            self.queue_running = true;
            self.start(id);
        }
    }

    /// Start downloading in the background while the Add dialog is open: a
    /// plain file whose size is known (not a page, a stream or a quality
    /// choice: those the engine resolves itself). Once per link.
    pub(crate) fn maybe_add_prestart(&mut self) {
        let url = self.add_url.trim().to_string();
        if self.add_pre.is_some() || self.probe_size.unwrap_or(0) == 0 || !is_download_url(&url) {
            return;
        }
        let plain = self.add_quality.trim().is_empty()
            && self.add_mirrors.is_empty()
            && !crate::engine::is_post_link(&url)
            && !crate::engine::is_stream_manifest(&url, None, "")
            && !crate::engine::is_youtube_page(&url)
            && self.add_browser.as_ref().map_or(true, |b| !b.is_post());
        if !plain {
            return;
        }
        let name = crate::engine::sanitize_filename(if self.add_file.trim().is_empty() { "download" } else { self.add_file.trim() });
        let dir = std::env::temp_dir().join("download-craft-pre").join(format!(
            "main-{}-{}",
            std::process::id(),
            chrono::Local::now().timestamp_millis()
        ));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let dest = dir.join(name);
        let opts = EngineOpts {
            user_agent: if self.user_agent.trim().is_empty() {
                format!("download_craft/{}", crate::model::APP_VERSION)
            } else {
                self.user_agent.clone()
            },
            timeout_secs: self.timeout_secs,
            proxy_url: if self.add_proxy.trim().is_empty() { self.proxy_url.clone() } else { self.add_proxy.trim().to_string() },
            referer: self.add_referer.clone(),
            cookie: self.add_cookie.clone(),
            username: self.add_user.clone(),
            password: self.add_pass.clone(),
            browser: self.add_browser.clone(),
            allow_rename: false,
            ..Default::default()
        };
        let shared = Arc::new(SharedState::new());
        if let Some(t) = self.probe_size {
            shared.total.store(t, Ordering::SeqCst);
            shared.has_total.store(true, Ordering::SeqCst);
        }
        let (s2, d2, u2) = (shared.clone(), dest.clone(), url.clone());
        let conns = self.add_conns.max(1);
        let handle = self.rt.spawn(async move { crate::engine::download(u2, d2, conns, opts, s2).await });
        self.add_pre = Some(AddPreStart { url, shared, handle, dest });
    }

    /// Stop the Add dialog's background download. `keep_as`: continue it as
    /// this file (data moved there; a file that already finished is moved
    /// whole, and the return says so). Without it everything is deleted.
    pub(crate) fn stop_add_prestart(&mut self, keep_as: Option<&std::path::Path>) -> bool {
        let Some(pre) = self.add_pre.take() else { return false };
        // Continuing it: let it write its journal and let go of the files
        // first, so the download resumes at the same byte, not from 0.
        // (Finished means a whole file and no unfinished data, also when it
        // completed during this wait.)
        let wait = if keep_as.is_some() { 3000 } else { 250 };
        let ended = crate::engine::stop_for_handover(&pre.shared, &pre.handle, std::time::Duration::from_millis(wait));
        let finished = ended && !crate::engine::has_partial(&pre.dest) && pre.dest.is_file();
        let mut whole = false;
        if let Some(to) = keep_as {
            if let Some(dir) = to.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            if finished && !to.exists() {
                whole = std::fs::rename(&pre.dest, to).is_ok()
                    || (std::fs::copy(&pre.dest, to).is_ok() && std::fs::remove_file(&pre.dest).is_ok());
            } else if !finished {
                crate::engine::move_partial(&pre.dest, to);
            }
        }
        crate::engine::remove_partial(&pre.dest);
        if let Some(dir) = pre.dest.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        whole
    }

    /// Candidate save folders for the path field's caret menu: the standard
    /// user folders first, then whatever the dialog is currently pointed at.
    pub(crate) fn add_recent_dirs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for d in [
            dirs::download_dir(),
            dirs::desktop_dir(),
            dirs::document_dir(),
            dirs::picture_dir(),
            dirs::video_dir(),
            dirs::audio_dir(),
        ]
        .into_iter()
        .flatten()
        {
            let s = d.to_string_lossy().to_string();
            if !out.contains(&s) {
                out.push(s);
            }
        }
        for s in [self.add_dir.trim().to_string()] {
            if !s.is_empty() && !out.contains(&s) {
                out.push(s);
            }
        }
        out
    }
}
