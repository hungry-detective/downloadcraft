//! "This site needs a login": opens when a server refuses a download with
//! 401, takes a user name and password, and tries again.
//!
//! Part of `src/app/mod.rs`; looks like "Refresh download address".

use super::*;

pub(crate) struct LoginDlg {
    pub(crate) id: u64,
    name: String,
    host: String,
    pub(crate) user: String,
    pub(crate) pass: String,
    /// Keep it for this site (Settings, Site logins).
    pub(crate) keep: bool,
    /// The login the download already had was refused.
    pub(crate) again: bool,
    pub(crate) error: Option<String>,
    /// The phone's sheet has begun to rise.
    pub(crate) shown: bool,
}

impl LoginDlg {
    pub(crate) fn why(&self) -> String {
        if self.again {
            format!("{} did not accept the user name or password.", self.host)
        } else {
            format!("{} gives this file only to people who sign in.", self.host)
        }
    }
}

/// The server asked who we are.
pub(crate) fn needs_login(reason: &str) -> bool {
    reason.contains("(401)") || reason.contains("401 Unauthorized")
}

/// `host` with `user` and `pass` in the list of saved logins.
fn with_login(mut list: Vec<crate::model::SiteLogin>, host: &str, user: &str, pass: &str) -> Vec<crate::model::SiteLogin> {
    list.retain(|l| l.host != host);
    list.push(crate::model::SiteLogin { host: host.into(), user: user.into(), pass: pass.into() });
    list
}

impl CraftApp {
    /// Ask for the login of row `id`.
    pub(crate) fn open_login(&mut self, id: u64) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
        let host = url::Url::parse(&d.url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
        let had = if d.username.is_empty() { crate::model::login_for(&d.url).map(|l| l.0).unwrap_or_default() } else { d.username.clone() };
        self.login_dlg = Some(LoginDlg {
            id,
            name: d.filename.clone(),
            host,
            again: !had.is_empty(),
            user: had,
            pass: String::new(),
            keep: false,
            error: None,
            shown: false,
        });
    }

    pub(crate) fn apply_login(&mut self) {
        let Some(dlg) = self.login_dlg.as_mut() else { return };
        if dlg.user.trim().is_empty() {
            dlg.error = Some("Type the user name first.".into());
            return;
        }
        let Some(dlg) = self.login_dlg.take() else { return };
        let Some(d) = self.downloads.iter_mut().find(|d| d.id == dlg.id) else { return };
        d.username = dlg.user.trim().to_string();
        d.password = dlg.pass.clone();
        if matches!(d.status, Status::Failed(_)) {
            d.status = Status::Paused;
        }
        if dlg.keep && !dlg.host.is_empty() {
            crate::model::save_site_logins(&with_login(crate::model::site_logins(), &dlg.host, dlg.user.trim(), &dlg.pass));
        }
        self.save_queue();
        self.resume(dlg.id);
    }

    /// "This video, or the whole playlist?", over the Add dialog, for a link
    /// to a video that was opened from a playlist.
    pub(crate) fn list_dialog(&mut self, ctx: &egui::Context) {
        let Some(download) = self.list_ask else { return };
        let Some((one, all)) = crate::engine::video_in_list(self.add_url.trim()) else {
            self.list_ask = None;
            return;
        };
        // Nothing below can be clicked meanwhile.
        self.hits.clear();
        let mut picked: Option<u8> = None;
        egui::Modal::new(egui::Id::new("list_ask"))
            .backdrop_color(egui::Color32::from_black_alpha(120))
            .frame(egui::Frame::new().fill(pl().dm_card).stroke(egui::Stroke::new(1.0_f32, pl().dm_line)).corner_radius(10.0).inner_margin(16.0))
            .show(ctx, |ui| {
                ui.set_width(330.0);
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                ui.label(egui::RichText::new("This video is part of a playlist").font(crate::fonts::semi(13.0)).color(pl().dm_txt));
                ui.label(egui::RichText::new("Download only this video, or pick from the whole playlist?").font(crate::fonts::reg(11.0)).color(pl().dm_dim));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    for (i, label) in ["This video", "Whole playlist", "Cancel"].into_iter().enumerate() {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(if i == 2 { 84.0 } else { 115.0 }, 34.0), egui::Sense::click());
                        let p = ui.painter();
                        if i == 0 {
                            dm_gradient(p, r, DM_RAD, DM_ACC(), DM_ACC2());
                        } else {
                            p.rect(r, DM_RAD, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_box_bd), egui::StrokeKind::Inside);
                        }
                        if resp.hovered() {
                            p.rect_filled(r, DM_RAD, egui::Color32::from_white_alpha(22));
                        }
                        p.stext(r.center(), egui::Align2::CENTER_CENTER, label, crate::fonts::semi(12.0), if i == 0 { egui::Color32::WHITE } else { pl().dm_txt });
                        if resp.clicked() {
                            picked = Some(i as u8);
                        }
                    }
                });
            });
        match picked {
            Some(0) => {
                self.list_ask = None;
                self.add_url = one;
                self.commit_add(download);
            }
            Some(1) => {
                self.list_ask = None;
                self.stop_add_prestart(None);
                self.list_playlist(all);
            }
            Some(_) => self.list_ask = None,
            None => {}
        }
    }

    /// List a playlist's videos; a window opens to pick them.
    pub(crate) fn list_playlist(&mut self, url: String) {
        let opts = EngineOpts { proxy_url: self.proxy_url.clone(), user_agent: self.user_agent.clone(), ..Default::default() };
        let (tx, rx) = std::sync::mpsc::channel();
        let u = url.clone();
        self.rt.spawn(async move {
            let _ = tx.send(crate::engine::playlist_entries(&u, &opts).await.map_err(|e| format!("{e:#}")));
        });
        self.playlist_rx = Some((url, rx));
        self.show_add = false;
        self.push_log("Listing the playlist with yt-dlp… a window opens to pick the videos.");
    }

    pub(crate) fn login_keep_toggle(&mut self) {
        if let Some(d) = self.login_dlg.as_mut() {
            d.keep = !d.keep;
        }
    }

    pub(crate) fn draw_login_dialog(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.login_dlg.take() else { return };
        if !self.downloads.iter().any(|d| d.id == dlg.id) || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            return;
        }
        let w = modal_width(ctx, 420.0);
        egui::Window::new("login_modal")
            .id(egui::Id::new("login_modal"))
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
                let (bar, _) = ui.allocate_exact_size(egui::vec2(w, 44.0), egui::Sense::hover());
                let p = ui.painter().clone();
                p.line_segment(
                    [egui::pos2(bar.min.x, bar.max.y - 0.5), egui::pos2(bar.max.x, bar.max.y - 0.5)],
                    egui::Stroke::new(1.0_f32, pl().modal_bd),
                );
                let tile = egui::Rect::from_center_size(egui::pos2(bar.min.x + 26.0, bar.center().y), egui::vec2(28.0, 28.0));
                p.rect_filled(tile, 8.0, mix(pl().modal_bg, pl().primary, 0.18));
                p.stext(tile.center(), egui::Align2::CENTER_CENTER, "\u{e897}", crate::fonts::icon(16.0), pl().primary);
                p.stext(
                    egui::pos2(bar.min.x + 50.0, bar.center().y),
                    egui::Align2::LEFT_CENTER,
                    crate::i18n::t("This site needs a login"),
                    crate::fonts::semi(12.5),
                    pl().txt,
                );
                let close_r = egui::Rect::from_center_size(egui::pos2(bar.max.x - 22.0, bar.center().y), egui::vec2(25.0, 25.0));
                let close_hover = self.man.hover(&close_r);
                if close_hover {
                    p.rect_filled(close_r, 6.0, pl().surface_lt);
                }
                p.stext(close_r.center(), egui::Align2::CENTER_CENTER, "\u{e5cd}", crate::fonts::icon(14.0), if close_hover { pl().txt } else { pl().dim });
                self.hits.push((HitKind::Btn(ButtonId::LoginCancel), close_r));
                egui::Frame::new().inner_margin(egui::Margin { left: 16, right: 16, top: 12, bottom: 14 }).show(ui, |ui| {
                    let row_w = w - 32.0;
                    ui.set_width(row_w);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    let shown = truncate_to_width(ui.painter(), &dlg.name, crate::fonts::semi(11.5), pl().txt, row_w);
                    let (r, _) = ui.allocate_exact_size(egui::vec2(row_w, 18.0), egui::Sense::hover());
                    crate::shaped::draw(ui.painter(), r.left_center(), egui::Align2::LEFT_CENTER, &shown, crate::fonts::semi(11.5), pl().txt);
                    ui.add_space(6.0);
                    let why = dlg.why();
                    ui.add(egui::Label::new(egui::RichText::new(why).font(crate::fonts::reg(11.0)).color(if dlg.again { pl().error } else { pl().dim })).wrap());
                    ui.add_space(10.0);
                    let r = dp_input(ui, "login_user", &mut dlg.user, "User name", row_w, false, false);
                    self.hits.push((HitKind::Field("login_user"), r));
                    ui.add_space(8.0);
                    let r = dp_input(ui, "login_pass", &mut dlg.pass, "Password", row_w, true, false);
                    self.hits.push((HitKind::Field("login_pass"), r));
                    if let Some(e) = &dlg.error {
                        ui.add_space(4.0);
                        ui.label(egui::RichText::new(e).font(crate::fonts::reg(10.5)).color(pl().error));
                    }
                    ui.add_space(8.0);
                    let r = mcheck(ui, &self.man, "Remember for this site", dlg.keep);
                    self.hits.push((HitKind::Check(CheckId::LoginKeep), r));
                    ui.add_space(12.0);
                    ui.allocate_ui_with_layout(egui::vec2(row_w, 28.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let r = dp_button(ui, &self.man, "Try again", true);
                        self.hits.push((HitKind::Btn(ButtonId::LoginGo), r));
                        let r = dp_button(ui, &self.man, "Cancel", false);
                        self.hits.push((HitKind::Btn(ButtonId::LoginCancel), r));
                    });
                });
            });
        self.login_dlg = Some(dlg);
        if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.apply_login();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_is_asked_only_for_401() {
        assert!(needs_login("server needs a login (401) — add the username/password"));
        assert!(needs_login("the server answered 401 Unauthorized"));
        assert!(!needs_login("server refused (403 Forbidden)") && !needs_login("got 401 of 900 bytes"));
        let one = |h: &str| crate::model::SiteLogin { host: h.into(), user: "a".into(), pass: "b".into() };
        let l = with_login(vec![one("x.com"), one("y.com")], "x.com", "me", "new");
        assert_eq!(l.iter().map(|l| (l.host.as_str(), l.user.as_str())).collect::<Vec<_>>(), [("y.com", "a"), ("x.com", "me")]);
    }
}
