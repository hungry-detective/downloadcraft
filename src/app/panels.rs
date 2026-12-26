//! The Craft layout's panels (title bar, status bar, side bar, workspace),
//! drawn from the main window's `update()`. The other layouts have theirs
//! in `petal.rs`, `pelican.rs` and `queue.rs` (Classic).

use super::*;

impl CraftApp {
    /// The title bar of the Craft layout: brand, menus, search, update chip, window buttons.
    pub(super) fn craft_titlebar(&mut self, ctx: &egui::Context, maximized: bool, title_fill: egui::Color32) {
    egui::TopBottomPanel::top("titlebar")
        .exact_height(TB_H)
        .frame(egui::Frame::new().fill(title_fill).inner_margin(egui::Margin {
            left: 12,
            right: 8,
            top: 0,
            bottom: 0,
        }))
        .show(ctx, |ui| {
            let (bar, _) = ui.allocate_exact_size(
                egui::vec2(ui.available_width(), TB_H),
                egui::Sense::hover(),
            );
            let p = ui.painter().clone();
            let cy = bar.center().y;
            // Interactive children: a press on one of these must never
            // turn into a window drag.
            let mut live: Vec<egui::Rect> = Vec::new();

            // Where the window buttons start: the brand and the menus
            // stop before it, so a narrow window (one squeezed by a
            // work-area change) never draws its name over Close.
            let room = if self.os_caption { bar.right() } else { bar.right() - (WIN_BTN_W * 3.0 + 4.0) } - 4.0;

            // ---- brand: the dialog mark + the product name ----
            let mark = egui::Rect::from_center_size(
                egui::pos2(bar.left() + 9.0, cy),
                egui::Vec2::splat(18.0),
            );
            let name = p.layout_no_wrap(
                crate::model::APP_NAME.to_owned(),
                crate::fonts::semi(13.0),
                pl().txt,
            );
            let mut x = mark.right() + 6.0 + name.size().x + 11.0;
            if mark.right() <= room {
                crate::dm::dm_mark(&p, mark);
            }
            if x <= room {
                p.galley(
                    egui::pos2(mark.right() + 6.0, cy - name.size().y / 2.0),
                    name.clone(),
                    pl().txt,
                );
                p.vline(x, (cy - 9.0)..=(cy + 9.0), egui::Stroke::new(1.0_f32, pl().card_bd));
            }
            x += 9.0;

            // ---- menus (`.menu-item`): the same dropdowns, now up here ----
            for (m, label) in ["File", "Tasks", "Tools", "Theme", "Help"].iter().enumerate() {
                let label = crate::i18n::t(label);
                let gsz = crate::shaped::measure(&p, label, &crate::fonts::reg(11.0), None);
                let r = egui::Rect::from_min_size(
                    egui::pos2(x, cy - 12.0),
                    egui::vec2(gsz.x + 12.0, 24.0),
                );
                if r.right() > room {
                    break;
                }
                let hov = self.man.hover(&r);
                // With a menu open, pointing at another menu opens that
                // one, as in every Windows menu bar (issue #39).
                if hov && self.drop_menu.is_some_and(|d| d < 5 && d != m as u8) {
                    self.drop_menu = Some(m as u8);
                    ctx.request_repaint();
                }
                let open = self.drop_menu == Some(m as u8);
                if hov || open {
                    p.rect_filled(r, 5.0, pl().surface_lt);
                }
                crate::shaped::paint(
                    &p,
                    egui::pos2(r.center().x - gsz.x / 2.0, cy - gsz.y / 2.0),
                    label,
                    &crate::fonts::reg(11.0),
                    if hov || open { pl().txt } else { pl().dim },
                    None,
                );
                self.hits.push((HitKind::MenuBtn(m as u8), r));
                live.push(r);
                x = r.right() + 1.0;
            }

            // ---- right edge, built inwards from the window buttons:
            // controls · update chip · search (`.win-controls` order) ----
            let ctrl_l = if self.os_caption {
                bar.right()
            } else {
                bar.right() - (WIN_BTN_W * 3.0 + 4.0)
            };
            let buttons: &[(DmIcon, u8)] = if self.os_caption {
                &[]
            } else {
                &[
                    (DmIcon::Minimize, 0u8),
                    (
                        if maximized { DmIcon::Restore } else { DmIcon::Maximize },
                        1,
                    ),
                    (DmIcon::Close, 2),
                ]
            };
            for (i, (icon, kind)) in buttons.iter().enumerate() {
                let r = egui::Rect::from_min_size(
                    egui::pos2(ctrl_l + i as f32 * (WIN_BTN_W + 1.0), cy - 15.0),
                    egui::vec2(WIN_BTN_W, 30.0),
                );
                let hov = self.man.hover(&r);
                let close = *kind == 2;
                if hov {
                    p.rect_filled(r, 4.0, if close { pl().error } else { pl().surface_lt });
                }
                dm_icon(
                    &p,
                    egui::Rect::from_center_size(r.center(), egui::Vec2::splat(16.0)),
                    *icon,
                    if hov {
                        if close { egui::Color32::WHITE } else { pl().txt }
                    } else {
                        pl().dim
                    },
                    1.6,
                );
                if self.man.clicked(&r) {
                    match kind {
                        0 => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                        1 => {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized))
                        }
                        _ => {
                            if self.close_to_tray && self.tray.is_some() {
                                self.park_to_tray();
                            } else {
                                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                            }
                        }
                    }
                }
                live.push(r);
            }
            let mut right = ctrl_l - 8.0;

            // ---- update chip: only when a newer release was found on
            // launch (`.update-btn`). A circle at rest; the word "Update"
            // grows out of it on hover. The glyph is the concept's arrow
            // *without* its baseline (the line under it read as a second,
            // unrelated icon).
            // Every stage of an update shows here: found ("Update", opens
            // the About & Updates window), downloading and installing in
            // the background ("Updating 45%"), and installed while
            // downloads were running ("Restart": swaps in the new version
            // now; the running downloads resume after it).
            let installing = self.selfupd_rx.is_some();
            let stage: Option<(String, &str, egui::Color32, bool)> = if self.update_restart_ready {
                Some(("Restart to update".to_owned(), MI_REFRESH, pl().success, true))
            } else if installing {
                let pct: String = self.update_status.chars().filter(|c| c.is_ascii_digit()).collect();
                let label = if self.update_status.contains('%') && !pct.is_empty() {
                    format!("Updating {pct}%")
                } else {
                    "Updating…".to_owned()
                };
                Some((label, MI_ARROW_DOWN, pl().primary, false))
            } else if self.update_found && !self.update_busy {
                Some(("Update".to_owned(), MI_ARROW_DOWN, pl().primary, true))
            } else {
                None
            };
            if let Some((word, glyph, accent, clickable)) = stage {
                // The first stage rests as a circle; the later ones keep
                // their word showing, since they report something.
                let always = self.update_restart_ready || installing;
                let rest = egui::Rect::from_min_size(
                    egui::pos2(right - 28.0, cy - 14.0),
                    egui::vec2(28.0, 28.0),
                );
                let hov = self.man.hover(&rest);
                let t = if always { 1.0 } else { ctx.animate_bool_with_time(egui::Id::new("update_chip"), hov, 0.22) };
                if installing {
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                // Blink for the first seconds after an update is found,
                // so it is noticed; then it rests.
                let now = ui.input(|i| i.time);
                let since = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("update_chip_since"), || now));
                // A slow, smooth breath (one every 2.4 s, four of them):
                // the quick blink looked nervous.
                let blink = if now - since < 9.6 && !hov {
                    ctx.request_repaint_after(std::time::Duration::from_millis(33));
                    breath(now - since)
                } else {
                    0.0
                };
                let label = p.layout_no_wrap(
                    word.clone(),
                    crate::fonts::semi(10.5),
                    accent,
                );
                let w = 28.0 + t * (label.size().x + 10.0);
                let chip = egui::Rect::from_min_size(
                    egui::pos2(right - w, cy - 14.0),
                    egui::vec2(w, 28.0),
                );
                let chip_hov = self.man.hover(&chip);
                p.rect_filled(chip, 14.0, wash(pl().txt, if chip_hov && clickable { 20 } else { 12 }));
                if always {
                    p.rect_stroke(chip, 14.0, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.6)), egui::StrokeKind::Inside);
                }
                if blink > 0.0 {
                    p.rect_filled(chip, 14.0, accent.gamma_multiply(0.30 * blink));
                    p.rect_stroke(chip, 14.0, egui::Stroke::new(1.0_f32, accent.gamma_multiply(0.7 * blink)), egui::StrokeKind::Inside);
                }
                // The whole arrow (head included) from the icon font: the
                // hand-drawn strokes lost their head at this size.
                let ib = egui::Rect::from_min_size(
                    egui::pos2(chip.left() + 7.0, cy - 7.0),
                    egui::Vec2::splat(14.0),
                );
                p.stext(
                    egui::pos2(chip.left() + 14.0, cy),
                    egui::Align2::CENTER_CENTER,
                    glyph,
                    crate::fonts::icon(16.0),
                    accent,
                );
                if t > 0.01 {
                    p.galley(
                        egui::pos2(ib.right() + 5.0, cy - label.size().y / 2.0),
                        p.layout_no_wrap(
                            word.clone(),
                            crate::fonts::semi(10.5),
                            accent.gamma_multiply(t),
                        ),
                        accent,
                    );
                }
                if clickable && self.man.clicked(&chip) {
                    if self.update_restart_ready {
                        // Handled after the frame: restarting closes it.
                        ctx.data_mut(|d| d.insert_temp(egui::Id::new("update_restart_now"), true));
                    } else {
                        // The About & Updates window: details, Update now.
                        crate::about::spawn();
                    }
                }
                live.push(chip);
                right = chip.left() - 8.0;
            }

            // ---- search: a round magnifier at rest; clicking it opens
            // the box with the cursor in it. It stays open while it has
            // the cursor or holds a search, and closes when you click
            // elsewhere with it empty. ----
            // As wide as the free stretch of the bar allows (issue #8),
            // between 150 px and 230 px: a search box, not a bar.
            let search_full = (right - x - 24.0).clamp(150.0, 230.0);
            let search_id = egui::Id::new("search");
            let focused = ui.memory(|m| m.has_focus(search_id));
            let open_w = ctx.data(|d| d.get_temp::<f32>(egui::Id::new("search_w"))).unwrap_or(28.0);
            let hot = egui::Rect::from_min_size(egui::pos2(right - open_w, cy - 14.0), egui::vec2(open_w, 28.0));
            let hov = self.man.hover(&hot);
            // Clicked and waiting for the cursor to land in the box.
            let req_id = egui::Id::new("search_req");
            let mut requested = ctx.data(|d| d.get_temp::<bool>(req_id)).unwrap_or(false);
            if !focused && self.search.is_empty() && self.man.clicked(&hot) {
                requested = true;
            }
            if requested && focused {
                requested = false;
            }
            ctx.data_mut(|d| d.insert_temp(req_id, requested));
            let open = requested || focused || !self.search.is_empty();
            let t = ctx.animate_bool_with_time(egui::Id::new("search_open"), open, 0.18);
            let w = 28.0 + t * (search_full - 28.0);
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("search_w"), w));
            if requested && !focused && t > 0.6 {
                ui.memory_mut(|m| m.request_focus(search_id));
            }
            let pill = egui::Rect::from_min_size(
                egui::pos2(right - w, cy - 14.0),
                egui::vec2(w, 28.0),
            );
            // Focused: a hairline in the border colour, no accent glow.
            p.rect(
                pill,
                14.0,
                wash(pl().txt, if focused { 16 } else if hov { 16 } else { 10 }),
                egui::Stroke::new(
                    1.0_f32,
                    if focused { pl().card_bd } else { egui::Color32::TRANSPARENT },
                ),
                egui::StrokeKind::Inside,
            );
            p.stext(
                egui::pos2(pill.left() + 14.0 + 3.5 * t, cy),
                egui::Align2::CENTER_CENTER,
                MI_SEARCH.to_string(),
                crate::fonts::icon(if t > 0.5 { 15.0 } else { 17.0 }),
                if hov { pl().txt } else { pl().dim },
            );
            if t > 0.35 {
                let inner = egui::Rect::from_min_max(
                    egui::pos2(pill.left() + 32.0, pill.top() + 4.0),
                    egui::pos2(pill.right() - 10.0, pill.bottom() - 4.0),
                );
                let mut fui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                fui.set_clip_rect(inner);
                mtext_bare(
                    &mut fui,
                    "search",
                    &mut self.search,
                    "Search in the List",
                    inner.width(),
                    crate::fonts::reg(10.5),
                );
            }
            self.hits.push((HitKind::Field("search"), pill));
            live.push(pill);

            // ---- the strip itself moves the window, through the OS: a
            // custom drag hook would lose Aero snap. A second press
            // inside the double-click window toggles maximize instead
            // (there is no OS caption left to do that for us). ----
            let over_live = self
                .man
                .pos()
                .map_or(false, |q| live.iter().any(|r| r.contains(q)));
            if !over_live && !self.os_caption {
                if let Some(q) = self.man.pos() {
                    if self.man.press_started_in(&bar) {
                        let now = std::time::Instant::now();
                        let again = matches!(
                            self.tb_press,
                            Some((t, p))
                                if now.duration_since(t).as_millis() <= 420
                                    && p.distance(q) <= 24.0
                        );
                        if again {
                            self.tb_press = None;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
                        } else {
                            self.tb_press = Some((now, q));
                            crate::platform::start_drag(&ctx);
                        }
                    }
                }
            }
        });
    }

    /// The status bar: totals on the left, the queue's state on the right.
    pub(super) fn status_bar(&mut self, ctx: &egui::Context) {
    egui::TopBottomPanel::bottom("statusbar")
        .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin {
            left: 14,
            right: 14,
            top: 3,
            bottom: 3,
        }))
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let active = self.tasks.len();
                let total = self.downloads.len();
                let total_speed: f64 = self.downloads.iter().map(|d| d.speed_bps).sum();
                let mut left = crate::i18n::t("{active} downloading · {total} in list")
                    .replace("{active}", &active.to_string())
                    .replace("{total}", &total.to_string());
                if total_speed > 0.0 {
                    left.push_str(&format!("   ↓ {}", format_speed(total_speed)));
                }
                if !self.net_line.is_empty() {
                    left.push_str(&format!("   ·   {}", self.net_line));
                }
                crate::shaped::label(ui, &left, egui::FontId::proportional(10.5), pl().dim, false);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let q = crate::i18n::t(if self.queue_running { "Queue: running" } else { "Queue: idle" });
                    crate::shaped::label(ui, q, egui::FontId::proportional(10.5), pl().dim, false);
                });
            });
        });
    }

    /// The side bar of the Craft layout: states, categories, queues.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn craft_sidebar(&mut self, ctx: &egui::Context, n_all: usize, n_active: usize, n_queued: usize, n_paused: usize, n_done: usize, n_failed: usize, n_incomplete: usize, cat_n: &std::collections::HashMap<&str, usize>) {
    egui::SidePanel::left("cats")
        .resizable(false)
        .exact_width(198.0)
        .frame(
            egui::Frame::new()
                .fill(pl().bg)
                .inner_margin(egui::Margin {
                    left: 12,
                    right: 6,
                    top: 12,
                    bottom: 12,
                }),
        )
        .show(ctx, |ui| {
            // The card is built from explicit heights below, so the
            // style's 10px item spacing must not creep in between the
            // scroll area and the pinned footer — that made the sidebar
            // card 12px taller than the download-list card.
            ui.spacing_mut().item_spacing.y = 0.0;
            let card_h = ui.available_height();
            let foot_h = 24.0;
            let pad = 8.0;
            let list_h = (card_h - pad * 2.0 - foot_h).max(80.0);
            egui::Frame::new()
                .fill(pl().central_bg)
                .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                .corner_radius(radius())
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    let cur = self.filter.clone();
                    let cats: [(&str, &str, &str); 6] = [
                        ("Image", MI_IMAGE, crate::i18n::t("Pictures")),
                        ("Video", MI_SLIDESHOW, crate::i18n::t("Videos")),
                        ("Music", MI_MUSIC, crate::i18n::t("Music")),
                        ("Document", MI_DOC, crate::i18n::t("Documents")),
                        ("Compressed", MI_ARCHIVE, crate::i18n::t("Compressed")),
                        ("Apps", MI_GRID, crate::i18n::t("Apps")),
                    ];
                    let statuses: [(&str, &str, &str, usize, bool); 5] = [
                        ("Downloading", MI_GET_APP, crate::i18n::t("Downloading"), n_active, n_active > 0),
                        ("Queued", MI_FILTER, crate::i18n::t("Queued"), n_queued, false),
                        ("Paused", MI_PAUSE, crate::i18n::t("Paused"), n_paused, false),
                        ("Completed", MI_CHECK_CIRCLE, crate::i18n::t("Finished"), n_done, false),
                        ("Failed", MI_CANCEL, crate::i18n::t("Failed"), n_failed, false),
                    ];
                    egui::ScrollArea::vertical()
                        .id_salt("side_nav")
                        .max_height(list_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            // Flush rows: the 1px-in highlight inset gives
                            // the concept's 2px gap without paying for it in
                            // layout, so the whole tree fits in the card.
                            ui.spacing_mut().item_spacing.y = 0.0;
                            // Manual rows: paint (+record hit); process_hits
                            // applies selection. `cur` snapshot avoids
                            // borrow issues.
                            let nav = |ui: &mut egui::Ui,
                                       hits: &mut Vec<(HitKind, egui::Rect)>,
                                       man: &ManState,
                                       cur: &str,
                                       key: &str,
                                       icon: &str,
                                       label: &str,
                                       n: Option<usize>,
                                       dot: bool| {
                                let r = side_nav_row(
                                    ui,
                                    man,
                                    cur == key,
                                    icon,
                                    label,
                                    n,
                                    dot,
                                    key,
                                );
                                hits.push((HitKind::SideRow(key.to_string()), r));
                            };
                            nav(
                                ui,
                                &mut self.hits,
                                &self.man,
                                &cur,
                                "All",
                                MI_APPS_DOTS,
                                crate::i18n::t("All"),
                                Some(n_all),
                                false,
                            );
                            ui.add_space(4.0);
                            let hdr =
                                side_section(ui, &self.man, "Categories", self.cats_open);
                            self.hits.push((HitKind::SideToggle(0), hdr));
                            if self.cats_open {
                                for (key, icon, label) in cats {
                                    let n = cat_n.get(key).copied().unwrap_or(0);
                                    nav(
                                        ui,
                                        &mut self.hits,
                                        &self.man,
                                        &cur,
                                        key,
                                        icon,
                                        label,
                                        Some(n),
                                        false,
                                    );
                                }
                            }
                            ui.add_space(4.0);
                            let hdr =
                                side_section(ui, &self.man, "Status", self.status_open);
                            self.hits.push((HitKind::SideToggle(1), hdr));
                            if self.status_open {
                                for (key, icon, label, n, dot) in statuses {
                                    nav(
                                        ui,
                                        &mut self.hits,
                                        &self.man,
                                        &cur,
                                        key,
                                        icon,
                                        label,
                                        Some(n),
                                        dot,
                                    );
                                }
                                // Legacy "Unfinished" view kept reachable
                                // (same as Incomplete).
                                let r = side_nav_row(
                                    ui,
                                    &self.man,
                                    cur == "Unfinished" || cur == "Incomplete",
                                    MI_SCHEDULE,
                                    crate::i18n::t("Unfinished"),
                                    Some(n_incomplete),
                                    false,
                                    "Unfinished",
                                );
                                self.hits
                                    .push((HitKind::SideRow("Unfinished".to_string()), r));
                            }
                        });
                    // ---- pinned footer (`.sidebar-footer`) ----
                    let (fr, _) = ui.allocate_exact_size(
                        egui::vec2(ui.available_width(), foot_h),
                        egui::Sense::hover(),
                    );
                    ui.painter().hline(
                        fr.x_range(),
                        fr.top() + 0.5,
                        egui::Stroke::new(1.0_f32, pl().card_bd),
                    );
                    ui.painter().stext(
                        egui::pos2(fr.min.x, fr.center().y + 3.0),
                        egui::Align2::LEFT_CENTER,
                        if self.stats_line.is_empty() {
                            crate::i18n::t("{active} active · {total} total").replace("{active}", &n_active.to_string()).replace("{total}", &n_all.to_string())
                        } else {
                            format!("{} · {}", crate::i18n::t("{active} active · {total} total").replace("{active}", &n_active.to_string()).replace("{total}", &n_all.to_string()), self.stats_line)
                        },
                        egui::FontId::proportional(10.0),
                        pl().dim,
                    );
                });
        });
    }

    /// The workspace of the Craft and Petal layouts: toolbar and list.
    pub(super) fn craft_main(&mut self, ctx: &egui::Context, petal: bool) {
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pl().bg).inner_margin(if petal {
            egui::Margin::ZERO
        } else {
            egui::Margin {
                left: 6,
                right: 12,
                top: 12,
                bottom: 12,
            }
        }))
        .show(ctx, |ui| {
            if petal {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width(ui.available_width() - 12.0);
                        self.petal_tiles(ui);
                    });
                });
                if self.petal_table {
                    ui.add_space(4.0);
                }
                let ids = self.visible_ids();
                if self.petal_table {
                    // fall through to the table below, inset like the cards
                } else if ids.is_empty() {
                    ui.add_space(60.0);
                    ui.vertical_centered(|ui| {
                        ui.label(egui::RichText::new(MI_CLOUD_DL).font(crate::fonts::icon(48.0)).color(pl().dim));
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new("No downloads here").size(14.0).color(pl().dim));
                    });
                } else {
                    self.petal_cards(ui, &ids);
                }
                if !self.petal_table {
                    return;
                }
            }
            let avail = ui.available_size();
            let (outer, _) = ui.allocate_exact_size(avail, egui::Sense::hover());
            // Petal's table sits in the page's gutter like its cards.
            let outer = if petal {
                egui::Rect::from_min_max(outer.min + egui::vec2(24.0, 4.0), outer.max - egui::vec2(12.0, 12.0))
            } else {
                outer
            };
            // One card for the toolbar and the list, a hairline between
            // them (the toolbar's height is known once it has laid out).
            // Classic's panes are rounded like the other looks' cards.
            let card_r = if crate::skins::active() == "classic" { 10.0 } else { radius() };
            ui.painter().rect(
                outer,
                card_r,
                pl().central_bg,
                egui::Stroke::new(1.0_f32, pl().card_bd),
                egui::StrokeKind::Inside,
            );
            // Everything below lives inside the cards' 1px border.
            let mut card = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(outer.shrink(1.0))
                    .layout(egui::Layout::top_down(egui::Align::Min)),
            );
            let ui = &mut card;
            // The card's vertical rhythm is entirely explicit (the toolbar,
            // the header band and the rows each place themselves), so the
            // style's 10px item spacing is switched off here — it used to
            // add a phantom gap around the column header.
            ui.spacing_mut().item_spacing.y = 0.0;
            // ---- toolbar card: Add URL, the actions, Settings ----
            // (Petal has its own strip at the top: none here.)
            if !petal {
            // Manual routing: paint (+record hit); process_hits acts.
            let n_checked = self.selected_ids().len();
            let mut tools: Vec<(ToolId, &str, &str, bool, &str)> = Vec::new();
            let classic = crate::skins::active() == "classic";
            let has_done = self.downloads.iter().any(|d| matches!(d.status, Status::Completed) && !d.prefetch);
            if classic {
                // The classic download manager's toolbar, in its order.
                let t = |s: &'static str| crate::i18n::t(s);
                tools.push((ToolId::AddTorrent, MI_MAGNET, t("Add torrent"), true, t("Add a torrent: a magnet link on the clipboard, or pick .torrent files")));
                tools.push((ToolId::ResumeSel, MI_PLAY_CIRCLE, t("Resume"), true, t("Resume the selected downloads (all paused when none is selected)")));
                tools.push((ToolId::StopSel, MI_PAUSE_CIRCLE, t("Stop"), true, t("Stop the selected downloads (all active when none is selected)")));
                tools.push((ToolId::StopAll, MI_STOP_CIRCLE, t("Stop All"), true, t("Stop every active download now")));
                tools.push((ToolId::Delete, MI_DELETE, t("Delete"), n_checked > 0, t("Remove the selected downloads from the list")));
                tools.push((ToolId::ClearDone, MI_DELETE_SWEEP, t("Delete Completed"), has_done, t("Take every finished download off the list (the files stay)")));
                // Batch and Scheduler before Options (the owner's order).
                tools.push((ToolId::Batch, MI_PLAYLIST_ADD, t("Batch"), true, t("Add many links at once from a list file (.txt, IDM .ef2)")));
                tools.push((ToolId::Queues, MI_ALARM, t("Scheduler"), true, t("Queues and their schedules")));
                tools.push((ToolId::Settings, MI_TUNE, t("Options"), true, t("Open Settings")));
                tools.push((ToolId::StartQueue, MI_QUEUE_PLAY, t("Start Queue"), true, t("Start the main queue")));
                tools.push((ToolId::StopQueue, MI_STOP, t("Stop Queue"), !self.tasks.is_empty(), t("Stop the main queue")));
                tools.push((ToolId::Grabber, MI_PUBLIC, t("Grabber"), true, t("Collect file links from a web page")));
            }
            if !classic {
            // First after Add URL, so a narrow window drops it last.
            tools.push((ToolId::AddTorrent, MI_MAGNET, crate::i18n::t("Add torrent"), true, crate::i18n::t("Add a torrent: a magnet link on the clipboard, or pick .torrent files")));
            tools.push((ToolId::Batch, MI_PLAYLIST_ADD, crate::i18n::t("Batch"), true, crate::i18n::t("Add many links at once from a list file (.txt, IDM .ef2)")));
            tools.push((ToolId::ResumeSel, MI_PLAY_CIRCLE, crate::i18n::t("Resume"), true, crate::i18n::t("Resume the selected downloads (all paused when none is checked)")));
            tools.push((ToolId::StopSel, MI_PAUSE_CIRCLE, crate::i18n::t("Stop"), true, crate::i18n::t("Pause the selected downloads (all active when none is checked)")));
            tools.push((ToolId::StopAll, MI_STOP_CIRCLE, crate::i18n::t("Stop All"), true, crate::i18n::t("Pause every active download now")));
            tools.push((ToolId::Delete, MI_DELETE, crate::i18n::t("Delete"), n_checked > 0, crate::i18n::t("Remove the checked rows from the list")));
            tools.push((ToolId::Queues, MI_REORDER, crate::i18n::t("Queues"), true, crate::i18n::t("Queues: start, stop, schedule (also in Tasks)")));
            tools.push((ToolId::Grabber, MI_PUBLIC, crate::i18n::t("Grabber"), true, crate::i18n::t("Collect file links from a web page")));
            if crate::skins::active() == "ledger" {
                tools.push((ToolId::StartQueue, MI_QUEUE_PLAY, crate::i18n::t("Start Queue"), true, crate::i18n::t("Start the main queue")));
                tools.push((ToolId::StopQueue, MI_STOP, crate::i18n::t("Stop Queue"), !self.tasks.is_empty(), crate::i18n::t("Stop the main queue")));
            }
            }
            ui.add_space(7.0);
            ui.horizontal(|ui| {
                ui.add_space(7.0);
                ui.spacing_mut().item_spacing = egui::vec2(TOOL_GAP, 2.0);
                // A narrow window: the buttons drop their labels, then
                // the last ones go (Queues and Grabber are also in the
                // Tasks / Tools menus), so nothing runs into Settings.
                let sq = if crate::skins::ledger_like() { LEDGER_TOOL_H } else { TOOL_H };
                // Classic has no Settings square at the end (Options is a tool).
                let room = ui.available_width() - if classic { 0.0 } else { sq + 8.0 + TOOL_GAP } - 6.0;
                let font = egui::FontId::proportional(12.0);
                let label_w = |l: &str| ui.painter().layout_no_wrap(l.to_owned(), font.clone(), pl().txt).size().x;
                let _ = label_w;
                let add_w = tool_w(ui, crate::i18n::t("Add URL"));
                let sep_w = 13.0 + TOOL_GAP;
                // Measured with labels beside the glyphs first.
                let was_stacked = CRAFT_LAST.load(std::sync::atomic::Ordering::Relaxed);
                CRAFT_STACKED.store(false, std::sync::atomic::Ordering::Relaxed);
                CRAFT_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                let slack = if was_stacked { 6.0 } else { 0.0 };
                let mut icons_only = add_w + TOOL_GAP + sep_w + full + slack > room;
                let craft = crate::skins::active() == "craft";
                if craft && icons_only {
                    // Labels still beside their icons, on tighter padding.
                    CRAFT_TIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
                    let add = tool_w(ui, crate::i18n::t("Add URL"));
                    let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                    icons_only = add + TOOL_GAP + sep_w + full + slack > room;
                    if icons_only {
                        CRAFT_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                if craft && icons_only {
                    // Labels under small glyphs take far less width.
                    CRAFT_STACKED.store(true, std::sync::atomic::Ordering::Relaxed);
                    let add = tool_w(ui, crate::i18n::t("Add URL"));
                    let full: f32 = tools.iter().map(|t| tool_w(ui, t.2) + TOOL_GAP).sum();
                    icons_only = add + TOOL_GAP + sep_w + full > room;
                    if icons_only {
                        CRAFT_STACKED.store(false, std::sync::atomic::Ordering::Relaxed);
                    }
                }
                CRAFT_LAST.store(craft_stacked(), std::sync::atomic::Ordering::Relaxed);
                let mut fit = tools.len();
                if classic {
                    // Classic keeps every label: first at its normal
                    // width, then on a tighter fit (narrower buttons) so
                    // the default window shows every tool; only a
                    // narrower one drops the last tools (all are in the
                    // menus too).
                    icons_only = false;
                    let count = |ui: &egui::Ui| {
                        let add = tool_w(ui, crate::i18n::t("Add URL"));
                        let mut used = add + TOOL_GAP + sep_w;
                        let mut n = 0;
                        for t in &tools {
                            let w = tool_w(ui, t.2) + TOOL_GAP;
                            if used + w > room {
                                break;
                            }
                            used += w;
                            n += 1;
                        }
                        n
                    };
                    CLASSIC_TIGHT.store(false, std::sync::atomic::Ordering::Relaxed);
                    fit = count(ui);
                    if fit < tools.len() {
                        CLASSIC_TIGHT.store(true, std::sync::atomic::Ordering::Relaxed);
                        fit = count(ui);
                    }
                } else if icons_only {
                    while fit > 0 && add_w + TOOL_GAP + sep_w + fit as f32 * (sq + TOOL_GAP) > room {
                        fit -= 1;
                    }
                }
                // Classic: the room left over is shared out between the
                // gaps, so the last tool ends as far from the card's
                // right edge as Add URL starts from its left (7 px).
                if classic && fit > 0 {
                    let tools_w: f32 = tools.iter().take(fit).map(|t| tool_w(ui, t.2)).sum();
                    let avail = ui.available_width();
                    let add_now = tool_w(ui, crate::i18n::t("Add URL"));
                    let gap = (avail - 7.0 - add_now - 13.0 - tools_w) / (fit as f32 + 1.0);
                    ui.spacing_mut().item_spacing.x = gap.clamp(TOOL_GAP, TOOL_GAP + 48.0);
                }
                // Craft: the room left at the end is shared out between
                // the buttons, so every gap (Settings' too) is the same.
                if craft && !icons_only {
                    let used: f32 = add_w + TOOL_GAP + sep_w + tools.iter().take(fit).map(|t| tool_w(ui, t.2) + TOOL_GAP).sum::<f32>();
                    let share = ((room - used) / (fit as f32 + 1.0)).clamp(0.0, 48.0);
                    ui.spacing_mut().item_spacing.x = TOOL_GAP + share;
                }
                let r = add_url_button(ui, &self.man, self.clipboard_url.is_some());
                self.hits.push((HitKind::Tool(ToolId::AddUrl), r));
                // A hairline between the primary action and the rest.
                let (sep, _) = ui.allocate_exact_size(egui::vec2(13.0, TOOL_H), egui::Sense::hover());
                ui.painter().vline(sep.center().x, (sep.min.y + 6.0)..=(sep.max.y - 6.0), egui::Stroke::new(1.0_f32, pl().card_bd));
                for (id, icon, label, enabled, tip) in tools.into_iter().take(fit) {
                    // Icon only: the label moves into the tooltip.
                    let (label, tip) = if icons_only { ("", label) } else { (label, tip) };
                    let r = tool_button(ui, &self.man, icon, label, enabled, tip);
                    self.hits.push((HitKind::Tool(id), r));
                }
                // Settings: an icon at the far end (Classic has Options in
                // the row itself).
                if !classic {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(8.0);
                        let r = tool_button(ui, &self.man, MI_TUNE, "", true, crate::i18n::t("Open Settings in its own window"));
                        self.hits.push((HitKind::Tool(ToolId::Settings), r));
                    });
                }
            });
            ui.add_space(7.0);
            // The toolbar ends here: a hairline, then the list.
            let split = ui.cursor().min.y;
            ui.painter().hline(
                (outer.min.x + 1.0)..=(outer.max.x - 1.0),
                split + 0.5,
                egui::Stroke::new(1.0_f32, pl().card_bd),
            );
            ui.add_space(1.0);
            }
            // A link found on the clipboard is surfaced on the toolbar's
            // Add URL button (see `add_url_button`), not as a banner here:
            // the banner pushed the whole list down by a row.
            // Bulk actions for the checked rows live in the toolbar itself
            // (Delete sits next to Stop All): a bar that appeared only while
            // something was checked pushed the whole list down by a row's
            // worth of height, so it is gone.
            let ids = self.visible_ids();
            if ids.is_empty() {
                ui.centered_and_justified(|ui| {
                    ui.vertical_centered(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.add_space(40.0);
                        ui.label(
                            egui::RichText::new(MI_CLOUD_DL)
                                .font(crate::fonts::icon(48.0))
                                .color(pl().surface_lt),
                        );
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new("No downloads yet").size(14.0).color(pl().dim),
                        );
                        ui.label(
                            egui::RichText::new("Click Add URL to start downloading.")
                                .size(12.0)
                                .color(pl().dim),
                        );
                    });
                });
            } else if crate::skins::active() == "petal" && !self.petal_table {
                // (Petal's grid returns before this card; its List view
                // is the table below.)
                self.petal_cards(ui, &ids);
            } else {
                // ---- fully manual table: explicit geometry for header
                // and rows + manual pointer routing (no egui hit-test) ----
                // Column metrics follow `main_window.html`: contiguous
                // columns (no gutters), Name left-aligned, every numeric
                // column right-aligned, and one rule under the header.
                // Ledger: a compact list with grid lines, as desktop
                // download managers have it.
                let ledger = crate::skins::ledger_like();
                let classic_list = crate::skins::active() == "classic";
                let row_h: f32 = if ledger { 26.0 } else { 34.0 };
                let hdr_h: f32 = if ledger { 26.0 } else { 30.0 };
                let cols: Vec<SortCol> = self.col_order.iter().copied().filter(|c| !self.col_hidden.contains(c)).collect();
                // The always-visible vertical bar keeps its own strip.
                let avail_w = ui.available_width() - SB_SPACE;
                // Every column keeps its own width (IDM): widening one moves
                // the ones to its right, and the list scrolls sideways when
                // they no longer fit. Name fills the free room until the
                // user gives it a width of its own.
                let fixed: Vec<(SortCol, f32)> = cols
                    .iter()
                    .filter(|c| **c != SortCol::Name)
                    .map(|c| (*c, col_w_of(&self.col_w, *c)))
                    .collect();
                let fixed_sum: f32 = fixed.iter().map(|(_, w)| *w).sum();
                // Name also takes any room left over, so a wide window has
                // no empty band at the right of the list.
                let fill = avail_w - CHECK_W - fixed_sum;
                let name_w = match self.col_w.get(&SortCol::Name) {
                    Some(w) => w.max(fill),
                    None => fill.max(col_min(SortCol::Name)),
                };
                let col_ws: Vec<f32> = cols
                    .iter()
                    .map(|c| {
                        if *c == SortCol::Name {
                            name_w
                        } else {
                            fixed
                                .iter()
                                .find(|(fc, _)| fc == c)
                                .map(|(_, w)| *w)
                                .unwrap_or_else(|| col_w_of(&self.col_w, *c))
                        }
                    })
                    .collect();
                let total_w: f32 = CHECK_W + col_ws.iter().sum::<f32>();
                self.col_shown = cols.iter().copied().zip(col_ws.iter().copied()).collect();
                // Select-all state, snapshotted before the header.
                let all_sel = !ids.is_empty()
                    && ids.iter().all(|id| {
                        self.downloads
                            .iter()
                            .find(|d| d.id == *id)
                            .map(|d| d.selected)
                            .unwrap_or(false)
                    });
                // ---- header row: sticky above the rows, and moved
                // sideways with them when the list scrolls horizontally ----
                let hdr_top = ui.cursor().min;
                let hdr_clip = egui::Rect::from_min_size(
                    hdr_top,
                    egui::vec2(ui.available_width(), hdr_h),
                )
                .intersect(ui.clip_rect());
                ui.allocate_exact_size(egui::vec2(ui.available_width(), hdr_h), egui::Sense::hover());
                let mut hdr_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(egui::Rect::from_min_size(
                            egui::pos2(hdr_top.x - self.list_hoff, hdr_top.y),
                            egui::vec2(total_w + 40.0, hdr_h),
                        ))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                hdr_ui.set_clip_rect(hdr_clip);
                if ledger {
                    // One filled band behind every title, the check
                    // column and the strip past the last column too.
                    ui.painter().rect_filled(hdr_clip, 0.0, pl().central_bg);
                }
                hdr_ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 0.0;
                    let (cr, _) = ui.allocate_exact_size(
                        egui::vec2(CHECK_W, hdr_h),
                        egui::Sense::hover(),
                    );
                    // The row layout can push cells below the band's top;
                    // every cell is put on the band so its title sits in
                    // the middle.
                    let _ = (cr, all_sel);
                    for (ci, col) in cols.iter().enumerate() {
                        let w = col_ws[ci];
                        let (r, _) = ui.allocate_exact_size(
                            egui::vec2(w, hdr_h),
                            egui::Sense::hover(),
                        );
                        let r = egui::Rect::from_min_size(egui::pos2(r.min.x, hdr_top.y), egui::vec2(w, hdr_h));
                        let sorted = self.sort_col == *col;
                        let arrow = if sorted {
                            if self.sort_asc { " ▲" } else { " ▼" }
                        } else {
                            ""
                        };
                        let txt = if ledger {
                            format!("{}{}", col.title(), arrow)
                        } else {
                            format!("{}{}", col.title().to_uppercase(), arrow)
                        };
                        if ledger {
                            // A filled header band with a divider per column.
                            ui.painter().rect_filled(r, 0.0, pl().central_bg);
                            ui.painter().vline(r.max.x - 0.5, r.y_range(), egui::Stroke::new(1.0_f32, pl().card_bd));
                        }
                        let color = if self.man.hover(&r) || sorted {
                            pl().txt
                        } else {
                            pl().dim
                        };
                        // Size, Status, Speed, Time Left and Date: an icon and the
                        // title, centred over values that are centred too. Name
                        // reads from the left.
                        let icon = if self.hide_col_icons { None } else { col.icon() };
                        match icon {
                            // Name: its icon over the rows' file marks, its
                            // title over the file names (read from the left).
                            Some(icon) if matches!(*col, SortCol::Name) => {
                                let p = ui.painter();
                                p.stext(egui::pos2(r.min.x + 17.0, r.center().y), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(12.5), color);
                                let shown = truncate_to_width(p, &txt, egui::FontId::proportional(9.5), color, (r.width() - 40.0).max(12.0));
                                crate::shaped::draw(p, egui::pos2(r.min.x + 32.0, r.center().y), egui::Align2::LEFT_CENTER, &shown, egui::FontId::proportional(9.5), color);
                            }
                            Some(icon) => header_icon_text(ui.painter(), r, icon, &txt, color),
                            None if matches!(*col, SortCol::Name) => cell_text(ui.painter(), r, &txt, 9.5, color, false),
                            // Icons hidden: the title alone, still centred
                            // over its centred values.
                            None => {
                                let p = ui.painter();
                                let f = egui::FontId::proportional(9.5);
                                let shown = truncate_to_width(p, &txt, f.clone(), color, (r.width() - 12.0).max(12.0));
                                crate::shaped::draw(p, r.center(), egui::Align2::CENTER_CENTER, &shown, f, color);
                            }
                        }
                        self.hits.push((HitKind::HdrCol(*col), r.intersect(hdr_clip)));
                        {
                            // Divider grab strip on the column's right edge
                            // (`.resizer`): a faint line always, so it can
                            // be found, and an accent bar while hovered or
                            // dragged.
                            let zr = egui::Rect::from_min_size(
                                egui::pos2(r.max.x - 4.0, r.min.y),
                                egui::vec2(8.0, hdr_h),
                            );
                            let dragging = matches!(self.resize_cap,
                                Some(ResizeCap::Col { col: c, .. }) if c == *col);
                            if self.man.hover(&zr) || dragging {
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(
                                        egui::pos2(r.max.x - 1.5, r.min.y + 5.0),
                                        egui::vec2(3.0, hdr_h - 10.0),
                                    ),
                                    1.5,
                                    pl().primary,
                                );
                            } else {
                                ui.painter().rect_filled(
                                    egui::Rect::from_min_size(
                                        egui::pos2(r.max.x - 0.5, r.min.y + 8.0),
                                        egui::vec2(1.0, hdr_h - 16.0),
                                    ),
                                    0.0,
                                    pl().card_bd,
                                );
                            }
                            self.hits.push((HitKind::ResizeCol(*col), zr.intersect(hdr_clip)));
                        }
                    }
                });
                let (hr, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width(), 1.0),
                    egui::Sense::hover(),
                );
                ui.painter().rect_filled(hr, 0.0, pl().card_bd);
                // ---- body rows: manual geometry inside scroll content.
                // Row screen rects come straight from layout, so manual
                // hit-testing stays exact under scrolling ----
                // Both bars always shown, below and beside the rows.
                modern_scrollbars(ui);
                let body_top = ui.cursor().min.y;
                let body_h = (ui.available_height() - 4.0).max(80.0);
                ui.scope(|ui| {
                        egui::ScrollArea::both()
                            .id_salt("dl_v")
                            .scroll_source(marquee::scroll_by(ui))
                            .max_height(body_h)
                            .auto_shrink([false, false])
                            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                            .show(ui, |ui| {
                                // Rows are flush: the list's rhythm comes
                                // from row_h plus the faint row rule, not
                                // from the style's 10px item spacing.
                                ui.spacing_mut().item_spacing.y = 0.0;
                                // A row that is scrolled out of sight still
                                // has a rect (egui only clips the paint),
                                // so its hit would reach over the toolbar
                                // and swallow the buttons there. Every hit
                                // is therefore clipped to the viewport.
                                // Rows never paint above the line under the
                                // column titles.
                                let c = ui.clip_rect();
                                ui.set_clip_rect(egui::Rect::from_min_max(
                                    egui::pos2(c.min.x, c.min.y.max(body_top)),
                                    c.max,
                                ));
                                let view = ui.clip_rect();
                                // How far the rows are scrolled sideways:
                                // the header follows it.
                                let hoff = (view.min.x - ui.max_rect().min.x).max(0.0);
                                if (hoff - self.list_hoff).abs() > 0.5 {
                                    self.list_hoff = hoff;
                                    ui.ctx().request_repaint();
                                }
                                for id in &ids {
                                    let id = *id;
                                    let fixing = self.fixing(id);
                                    let (can_fix, again) = self.downloads.iter().find(|d| d.id == id).map_or((false, None), |d| (self.can_fix(d), repair::again_short(d)));
                                    let (sel, fname, cat, size_s, prog, spd, eta, date, st, preparing, sized) = {
                                        let d = self
                                            .downloads
                                            .iter()
                                            .find(|d| d.id == id)
                                            .unwrap();
                                        // Nothing has arrived yet: the row is in a
                                        // phase that moves no bytes (YouTube's player
                                        // challenge, a merge), where a motionless 0%
                                        // reads as a hang. Say what is happening
                                        // instead. A known size does not rule this
                                        // out — the browser probe often measured it
                                        // before the transfer even started.
                                        let preparing = match self.phases.get(&id) {
                                            // A live capture has no percentage to
                                            // show, so the pill names the state.
                                            Some(p) if p == "Recording live" => {
                                                "LIVE".to_string()
                                            }
                                            Some(p)
                                                if (d.downloaded_bytes == 0
                                                    && !crate::engine::phase_is_downloading(p))
                                                    || crate::engine::phase_is_finishing(p) =>
                                            {
                                                p.clone()
                                            }
                                            _ => String::new(),
                                        };
                                        (
                                            d.selected,
                                            d.filename.clone(),
                                            d.category().to_string(),
                                            // Size unknown (no length from the
                                            // server, or a 0 it sent): what has
                                            // arrived so far, as IDM shows it.
                                            d.total_bytes
                                                .filter(|t| *t > 0 || d.downloaded_bytes == 0)
                                                .map(format_bytes)
                                                .or_else(|| d.est_total.map(|t| format!("~{}", format_bytes(t))))
                                                .or_else(|| (d.downloaded_bytes > 0).then(|| format_bytes(d.downloaded_bytes)))
                                                .unwrap_or_else(|| "--".into()),
                                            d.progress(),
                                            d.speed_bps,
                                            format_eta(d),
                                            relative_time(&d.created_at),
                                            d.status.clone(),
                                            preparing,
                                            d.total_bytes.or(d.est_total).is_some_and(|t| t > 0),
                                        )
                                    };
                                    // Row spacer = hit + paint rect.
                                    let (rrect, rresp) = ui.allocate_exact_size(
                                        egui::vec2(total_w, row_h),
                                        egui::Sense::hover(),
                                    );
                                    // What a screen reader says for the row.
                                    let spoken = format!("{fname}, {}, {}%", st.label(), (prog * 100.0) as u32);
                                    rresp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &spoken));
                                    let hl = if ledger { rrect } else { rrect.shrink2(egui::vec2(2.0, 1.0)) };
                                    let hr_ = if ledger { 0.0 } else { 6.0 };
                                    if sel {
                                        // The tint alone marks the selection (no outline).
                                        ui.painter().rect_filled(hl, hr_, pl().sel_bg);
                                    } else if self.man.hover(&rrect) {
                                        ui.painter().rect_filled(hl, hr_, pl().hover_bg);
                                    }
                                    if ledger {
                                        // Grid lines between the columns.
                                        let mut gx = rrect.min.x + CHECK_W;
                                        for w in &col_ws {
                                            gx += *w;
                                            ui.painter().vline(gx - 0.5, rrect.y_range(), egui::Stroke::new(1.0_f32, pl().card_bd.gamma_multiply(0.6)));
                                        }
                                    }
                                    // `.downloads td { border-bottom: 1px
                                    // solid rgba(30,41,59,.5) }` — with the
                                    // rows flush, this faint rule is what
                                    // keeps them readable.
                                    ui.painter().hline(
                                        rrect.x_range(),
                                        rrect.max.y,
                                        egui::Stroke::new(
                                            1.0_f32,
                                            pl().card_bd.gamma_multiply(if ledger { 0.8 } else { 0.55 }),
                                        ),
                                    );
                                    self.list_view = Some(view);
                                    self.hits.push((HitKind::Row(id), rrect.intersect(view)));
                            // Cells painted at explicit sub-rects: pure
                            // paint, no widgets, no cursor use — the row
                            // spacer above already advanced the cursor.
                            let p = ui.painter();
                            let mut x = rrect.min.x + CHECK_W;
                            for (ci, col) in cols.iter().enumerate() {
                                let w = col_ws[ci];
                                let crect = egui::Rect::from_min_size(
                                    egui::pos2(x, rrect.min.y),
                                    egui::vec2(w, row_h),
                                );
                                match col {
                                    SortCol::Name => {
                                        self.name_cells.push((id, crect.intersect(view)));
                                        name_cell(
                                            &p,
                                            crect,
                                            file_icon(&cat),
                                            &fname,
                                            &cat,
                                        );
                                    }
                                    SortCol::Size => {
                                        cell_text_center(&p, crect, &size_s, 11.0, pl().dim);
                                    }
                                    // Classic: the status as plain words (a
                                    // percentage while unfinished).
                                    SortCol::Status if fixing || again.is_some() => {
                                        let text = again.clone().unwrap_or_else(|| format!("{}…", crate::i18n::t("Fixing")));
                                        status_dot_at(&p, crect, &text, pl().primary);
                                    }
                                    SortCol::Status if can_fix => {
                                        let word = if classic_list { "Error" } else { "Failed" };
                                        if let Some(r) = failed_cell(&p, crect, crate::i18n::t(word), pl().fail, &self.man) {
                                            self.hits.push((HitKind::CtxItem(RowAct::FixIt, id), r.intersect(view)));
                                        }
                                    }
                                    SortCol::Status if classic_list => {
                                        let (text, col) = match &st {
                                            Status::Completed => ("Complete".to_string(), pl().txt),
                                            Status::Failed(_) => ("Error".to_string(), pl().fail),
                                            Status::Queued if prog <= 0.0 => (String::new(), pl().dim),
                                            Status::Downloading if !preparing.is_empty() => (preparing.clone(), pl().txt),
                                            // No size known: a percentage would only ever read 0.
                                            Status::Paused if !sized => (crate::i18n::t("Paused").to_string(), pl().txt),
                                            _ => (format!("{:.2}%", prog * 100.0), pl().txt),
                                        };
                                        cell_text_center(&p, crect, &text, 11.0, col);
                                    }
                                    SortCol::Status => match &st {
                                        Status::Downloading => {
                                            // While a phase that moves no bytes is
                                            // running, the text names it instead of
                                            // sitting on a motionless 0%.
                                            let text = if preparing.is_empty() {
                                                format!("{}% {}", (prog * 100.0) as u32, crate::i18n::t("Downloading"))
                                            } else {
                                                preparing.clone()
                                            };
                                            status_bar_at(&p, crect, &text, smooth_frac(ui.ctx(), id, prog), pl().primary);
                                        }
                                        Status::Queued => {
                                            cell_text_center(&p, crect, "Added", 10.5, pl().dim);
                                        }
                                        Status::Paused => {
                                            status_bar_at(
                                                &p,
                                                crect,
                                                &if sized {
                                                    format!("{}% {}", (prog * 100.0) as u32, crate::i18n::t("Paused"))
                                                } else {
                                                    crate::i18n::t("Paused").to_string()
                                                },
                                                smooth_frac(ui.ctx(), id, prog),
                                                egui::Color32::from_rgb(0xf5, 0x9e, 0x0b),
                                            );
                                        }
                                        Status::Completed if self.missing.contains(&id) => {
                                            // Moved or deleted since it finished.
                                            status_dot_at(&p, crect, crate::i18n::t("Missing"), egui::Color32::from_rgb(0xf5, 0x9e, 0x0b));
                                        }
                                        Status::Completed => {
                                            status_dot_at(&p, crect, crate::i18n::t("Finished"), pl().done);
                                        }
                                        Status::Failed(_) => {
                                            status_dot_at(&p, crect, crate::i18n::t("Failed"), pl().fail);
                                        }
                                    },
                                    SortCol::Speed => {
                                        let spd_s = if spd > 0.0 {
                                            format_speed(spd)
                                        } else {
                                            "-".to_string()
                                        };
                                        cell_text_center(&p, crect, &spd_s, 10.0, pl().dim);
                                    }
                                    SortCol::Eta => {
                                        let eta_s: &str =
                                            if eta == "-" { "-" } else { &eta };
                                        cell_text_center(&p, crect, eta_s, 10.0, pl().dim);
                                    }
                                    SortCol::Date => {
                                        cell_text_center(&p, crect, &date, 10.0, pl().dim);
                                    }
                                    SortCol::Folder => {
                                        let dir = self.downloads.iter().find(|d| d.id == id).map(|d| d.save_dir.clone()).unwrap_or_default();
                                        cell_text_center(&p, crect, &elide_left(&dir, ((crect.width() - 12.0) / 6.0).max(6.0) as usize), 10.0, pl().dim);
                                    }
                                    SortCol::AvgSpeed => {
                                        let v = self.downloads.iter().find(|d| d.id == id).map(|d| d.avg_bps).unwrap_or(0.0);
                                        cell_text_center(&p, crect, &format_speed(v), 10.0, pl().dim);
                                    }
                                    SortCol::Took => {
                                        let v = self.downloads.iter().find(|d| d.id == id).map(|d| d.took_secs).unwrap_or(0);
                                        cell_text_center(&p, crect, &took_text(v), 10.0, pl().dim);
                                    }
                                }
                                x += w;
                            }
                        }
                    });
                });
            }
        });
    }
}
