//! The phone remote, and the Petal and Classic layouts' toolbar, side bar and cards.
//!
//! Part of `src/app/mod.rs`, which re-exports everything here.

use super::*;

impl CraftApp {
    /// Pause everything right now and stop the queue pump.
    /// Start, stop or move the remote control's server to follow Settings
    /// (checked every two seconds).
    pub(crate) fn remote_tick(&mut self) {
        if self.remote_checked.is_some_and(|t| t.elapsed() < std::time::Duration::from_secs(2)) {
            return;
        }
        self.remote_checked = Some(Instant::now());
        if crate::model::ui_pref_bool("limit_only_active", false) {
            self.refresh_speed_limit();
        }
        // The adapter lock: its line, and downloads its kill switch stopped
        // start again once the adapter is back.
        self.net_line = crate::netlock::status_line();
        if matches!(crate::netlock::bind_ip(), Ok(Some(_))) {
            let back: Vec<u64> = self
                .downloads
                .iter()
                .filter(|d| matches!(&d.status, Status::Failed(e) if e.contains(crate::netlock::NOT_CONNECTED)))
                .map(|d| d.id)
                .collect();
            for id in back {
                self.push_log(format!("The network adapter is back: starting #{id} again."));
                self.resume(id);
            }
        }
        self.repair_tick();
        let on = crate::model::ui_pref_bool("remote_enabled", false);
        let port = crate::model::ui_pref_str("remote_port", "")
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|p| *p >= 1024)
            .unwrap_or(crate::remote::DEFAULT_PORT);
        let https = crate::remote::https_on();
        crate::sendto::keep_addresses();
        match (&self.remote, on) {
            (Some(h), true) if h.port == port && h.https == https => {}
            (_, true) => {
                self.remote = None;
                self.remote = Some(crate::remote::Handle::start(&self.rt, port));
                self.push_log(format!("Remote control is on (port {port})."));
            }
            (Some(_), false) => {
                self.remote = None;
                self.push_log("Remote control is off.");
            }
            (None, false) => {}
        }
    }

    /// Petal's toolbar: a full-width strip under the menus, every action a
    /// glyph over its label, groups split by hairlines, and the rose
    /// "Add download" pill at the far right.
    pub(crate) fn petal_toolbar(&mut self, ctx: &egui::Context) {
        let n_checked = self.selected_ids().len();
        let idle = self.tasks.is_empty();
        let has_done = self.downloads.iter().any(|d| matches!(d.status, Status::Completed));
        let has_paused = self.downloads.iter().any(|d| matches!(d.status, Status::Paused | Status::Queued | Status::Failed(_)));
        let t = |s: &str| crate::i18n::t(s).to_string();
        let table = self.petal_table;
        egui::TopBottomPanel::top("petal_toolbar")
            .exact_height(PETAL_TOOL_H + 12.0)
            .frame(egui::Frame::new().fill(pl().header_bg).inner_margin(egui::Margin::symmetric(12, 6)))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                ui.painter().hline((full.min.x - 12.0)..=(full.max.x + 12.0), full.max.y + 5.5, egui::Stroke::new(1.0_f32, pl().card_bd));
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(2.0, 0.0);
                    let groups: [Vec<(ToolId, &str, String, bool)>; 4] = [
                        // Adding comes first, each a plain tool like the rest.
                        vec![
                            (ToolId::AddUrl, MI_ADD, t("Add URL"), true),
                            (ToolId::AddTorrent, MI_MAGNET, t("Add torrent"), true),
                            (ToolId::Batch, MI_PLAYLIST_ADD, t("Batch"), true),
                        ],
                        vec![
                            (ToolId::ResumeSel, MI_PLAY, t("Resume"), has_paused || n_checked > 0),
                            (ToolId::StopSel, MI_PAUSE, t("Pause"), !idle),
                            (ToolId::StopAll, MI_PAUSE_CIRCLE, t("Pause all"), !idle),
                        ],
                        vec![
                            (ToolId::Delete, MI_DELETE, t("Delete"), n_checked > 0),
                            (ToolId::ClearDone, MI_DELETE_SWEEP, t("Clear done"), has_done),
                        ],
                        vec![
                            (ToolId::Settings, MI_TUNE, t("Options"), true),
                            (ToolId::Queues, MI_ALARM, t("Scheduler"), true),
                            (ToolId::Grabber, MI_PUBLIC, t("Grabber"), true),
                            (ToolId::StartQueue, MI_PLAY_CIRCLE, t("Start queue"), true),
                            (ToolId::StopQueue, MI_STOP_CIRCLE, t("Stop queue"), !idle),
                        ],
                    ];
                    // The view switch and the pill keep their room; tools
                    // that do not fit drop off the end (all are in the menus).
                    let pill_w = 0.0;
                    let room = ui.available_width() - pill_w - 84.0 - 12.0;
                    // The room left over is shared out between the gaps, so
                    // the tools run up to the view switch instead of
                    // leaving an empty stretch before it.
                    {
                        let mut widths = 0.0;
                        let mut items = 0usize;
                        'plan: for (gi, group) in groups.iter().enumerate() {
                            if gi > 0 {
                                if widths + 60.0 > room {
                                    break;
                                }
                                widths += 11.0;
                                items += 1;
                            }
                            for (_, _, label, _) in group.iter() {
                                let lw = ui.painter().layout_no_wrap(label.clone(), egui::FontId::proportional(11.0), pl().txt).size().x;
                                let w = (lw + 14.0).max(46.0);
                                if widths + w + 2.0 * items as f32 > room {
                                    break 'plan;
                                }
                                widths += w;
                                items += 1;
                            }
                        }
                        if items > 1 {
                            let gap = (room - widths) / (items as f32 - 1.0);
                            ui.spacing_mut().item_spacing.x = gap.clamp(2.0, 22.0);
                        }
                    }
                    let mut used = 0.0;
                    let mut full_row = true;
                    'groups: for (gi, group) in groups.iter().enumerate() {
                        if gi > 0 {
                            if used + 60.0 > room {
                                break;
                            }
                            let (sep, _) = ui.allocate_exact_size(egui::vec2(11.0, PETAL_TOOL_H), egui::Sense::hover());
                            ui.painter().vline(sep.center().x, (sep.min.y + 8.0)..=(sep.max.y - 8.0), egui::Stroke::new(1.0_f32, pl().card_bd));
                            used += 13.0;
                        }
                        for (id, icon, label, enabled) in group.iter() {
                            let lw = ui.painter().layout_no_wrap(label.clone(), egui::FontId::proportional(11.0), pl().txt).size().x;
                            if used + (lw + 14.0).max(46.0) > room {
                                full_row = false;
                                break 'groups;
                            }
                            let tip = match id {
                                ToolId::AddUrl if self.clipboard_url.is_some() => "A download link is on the clipboard: click to add it",
                                ToolId::AddUrl => "Add a download by URL (a link on the clipboard is filled in)",
                                ToolId::AddTorrent => "Add a torrent: a magnet link on the clipboard, or pick .torrent files",
                                _ => "",
                            };
                            // A link waiting on the clipboard: Add URL breathes
                            // in a tint of the accent (bright, then normal), no
                            // border. Painted under the glyph.
                            let glow = (*id == ToolId::AddUrl && self.clipboard_url.is_some()).then(|| ui.painter().add(egui::Shape::Noop));
                            let r = tool_button(ui, &self.man, icon, label, *enabled, tip);
                            if *id == ToolId::AddUrl && glow.is_none() {
                                ui.ctx().data_mut(|d| d.remove::<f64>(egui::Id::new("petal_hot_since")));
                            }
                            if let Some(slot) = glow {
                                // Four breaths, then a still tint: breathing on
                                // for as long as the link stayed on the clipboard
                                // drew the window 30 times a second (#73).
                                let now = ui.input(|i| i.time);
                                let since = ui.ctx().data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("petal_hot_since"), || now));
                                let pulse = if now - since < 9.6 {
                                    ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
                                    breath(now - since)
                                } else {
                                    0.35
                                };
                                ui.painter().set(slot, egui::Shape::rect_filled(r, 10.0, wash(pl().acc, (26.0 + 46.0 * pulse) as u8)));
                            }
                            used += r.width() + 2.0;
                            self.hits.push((HitKind::Tool(*id), r));
                        }
                    }
                    let _ = full_row;
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        // View switch: cards | table, in a soft trough.
                        // As tall as the tools beside it, its glyphs their size.
                        let (sw, _) = ui.allocate_exact_size(egui::vec2(84.0, PETAL_TOOL_H), egui::Sense::hover());
                        let p = ui.painter();
                        p.rect_filled(sw, 10.0, pl().surface_lt);
                        let half = egui::vec2(38.0, PETAL_TOOL_H - 6.0);
                        let halves = [
                            (egui::Rect::from_min_size(sw.min + egui::vec2(3.0, 3.0), half), MI_GRID, !table, ToolId::ViewCards, "Grid view: downloads as cards"),
                            (egui::Rect::from_min_size(sw.min + egui::vec2(43.0, 3.0), half), MI_VIEW_LIST, table, ToolId::ViewTable, "List view: downloads as a table"),
                        ];
                        let mut tip = None;
                        for (r, icon, on, id, hint) in halves {
                            if self.man.hover(&r) {
                                tip = Some(hint);
                            }
                            if on {
                                p.rect_filled(r, 8.0, pl().central_bg);
                            }
                            let c = if on || self.man.hover(&r) { pl().txt } else { pl().dim };
                            p.stext(r.center(), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(19.0), c);
                            self.hits.push((HitKind::Tool(id), r));
                        }
                        if let Some(hint) = tip {
                            hover_tip(ui, hint, crate::i18n::t(hint));
                        }
                    });
                });
            });
    }

    /// Petal's sidebar: flush with the window (no card), a Library section
    /// (all, running, unfinished, finished, failed) and the categories, each
    /// with a coloured glyph and its count; the open one sits in a soft pill.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn petal_sidebar(
        &mut self,
        ctx: &egui::Context,
        n_all: usize,
        n_active: usize,
        n_incomplete: usize,
        n_done: usize,
        n_failed: usize,
        cat_n: &std::collections::HashMap<&str, usize>,
    ) {
        let t = |s: &str| crate::i18n::t(s).to_string();
        let rgb = |c: u32| egui::Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8);
        let dark = pl().txt.r() > 128;
        // One ink for every glyph, as in Craft.
        let _ = (rgb, dark);
        let tone = |_c: u32| pl().txt;
        let library: Vec<(&str, &str, String, usize, egui::Color32)> = vec![
            ("All", MI_GET_APP, t("All downloads"), n_all, pl().txt),
            ("Downloading", MI_ARROW_DOWN, t("Downloading"), n_active, tone(0x0A84FF)),
            ("Unfinished", MI_SCHEDULE, t("Unfinished"), n_incomplete, tone(0xD97706)),
            ("Completed", MI_CHECK_CIRCLE, t("Finished"), n_done, tone(0x16A34A)),
            ("Failed", MI_CANCEL, t("Failed"), n_failed, tone(0xDC2626)),
        ];
        let cats: Vec<(&str, &str, String, egui::Color32)> = vec![
            ("Compressed", MI_ARCHIVE, t("Compressed"), tone(0xEA580C)),
            ("Document", MI_DOC, t("Documents"), tone(0x2563EB)),
            ("Music", MI_MUSIC, t("Music"), tone(0xC026D3)),
            ("Apps", MI_GRID, t("Programs"), tone(0x16A34A)),
            ("Video", MI_SLIDESHOW, t("Video"), tone(0xDC2626)),
            ("Image", MI_IMAGE, t("Pictures"), tone(0x0891B2)),
        ];
        let cur = self.filter.clone();
        // Folded: icons only (the name shows on hover), so the cards get
        // the room for one more per row.
        let mini = self.petal_side_mini;
        egui::SidePanel::left("petal_side")
            .resizable(false)
            .exact_width(if mini { 60.0 } else { 200.0 })
            .show_separator_line(false)
            // One card, on the page like the tiles beside it: same top and
            // bottom gutter (12 px), its rows sharing out the card's height.
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin { left: 12, right: 0, top: 12, bottom: 12 }))
            .show(ctx, |ui| {
                let card = ui.max_rect();
                ui.painter().rect(card, radius(), pl().central_bg, egui::Stroke::new(1.0_f32, pl().card_bd), egui::StrokeKind::Inside);
                const PAD: f32 = 8.0;
                const HEAD_H: f32 = 22.0;
                const GAP: f32 = 6.0;
                const TOGGLE_H: f32 = 30.0;
                let n_rows = (library.len() + cats.len()) as f32;
                // Every row and head is followed by 1 px of item spacing.
                let spacing = n_rows + 3.0;
                // Open, the "Library" title sits beside the fold button (one
                // head less below it); folded, a short rule follows the button.
                let heads = if mini { 2.0 } else { 1.0 };
                let row_h = ((card.height() - 2.0 * PAD - TOGGLE_H - heads * HEAD_H - GAP - spacing - 1.0) / n_rows).floor().clamp(22.0, 34.0);
                let inner = card.shrink(PAD);
                let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner));
                let ui = &mut ui;
                ui.spacing_mut().item_spacing.y = 1.0;
                // The fold button: a small square at the top, as the
                // sidebar's own control.
                let (tr, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), TOGGLE_H), egui::Sense::hover());
                // Its glyph on the row icons' column (18 px in when open,
                // the middle when folded).
                let bx = if mini { tr.center().x } else { tr.min.x + 18.0 };
                let b = egui::Rect::from_center_size(egui::pos2(bx, tr.min.y + 14.0), egui::vec2(30.0, 28.0));
                let hov = self.man.hover(&b);
                ui.painter().rect_filled(b, 8.0, if hov { pl().hover_bg } else { pl().surface_lt });
                ui.painter().stext(b.center(), egui::Align2::CENTER_CENTER, if mini { "\u{e5d2}" } else { "\u{e9bd}" }, crate::fonts::icon(16.0), pl().txt);
                if hov {
                    hover_tip(ui, "petal_fold", if mini { "Show the sidebar's names" } else { "Fold the sidebar to icons" });
                }
                self.hits.push((HitKind::SideToggle(20), b));
                if !mini {
                    ui.painter().stext(egui::pos2(b.max.x + 10.0, b.center().y + 1.0), egui::Align2::LEFT_CENTER, t("Library"), egui::FontId::proportional(11.0), pl().dim);
                }
                egui::ScrollArea::vertical()
                    .id_salt("petal_side_scroll")
                    .auto_shrink([false, false])
                    .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::VisibleWhenNeeded)
                    .show(ui, |ui| {
                    let mut row = |ui: &mut egui::Ui, key: &str, icon: &str, label: &str, n: usize, col: egui::Color32| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), row_h), egui::Sense::hover());
                        let on = cur == key || (key == "Unfinished" && cur == "Incomplete");
                        let hov = self.man.hover(&r);
                        let p = ui.painter();
                        if on {
                            p.rect_filled(r, 8.0, pl().surface_lt);
                        } else if hov {
                            p.rect_filled(r, 8.0, pl().hover_bg);
                        }
                        if mini {
                            p.stext(r.center(), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(17.0), col);
                            if hov {
                                hover_tip(ui, key, &format!("{label} ({n})"));
                            }
                        } else {
                            p.stext(egui::pos2(r.min.x + 18.0, r.center().y), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(16.0), col);
                            let font = if on { crate::fonts::semi(12.5) } else { egui::FontId::proportional(12.5) };
                            p.stext(egui::pos2(r.min.x + 36.0, r.center().y), egui::Align2::LEFT_CENTER, label, font, pl().txt);
                            p.stext(egui::pos2(r.max.x - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, n.to_string(), egui::FontId::proportional(11.0), pl().dim);
                        }
                        self.hits.push((HitKind::SideRow(key.to_string()), r));
                    };
                    let head = |ui: &mut egui::Ui, title: &str| {
                        let (r, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), HEAD_H), egui::Sense::hover());
                        if mini {
                            // Folded: a short rule instead of the title.
                            ui.painter().hline((r.min.x + 8.0)..=(r.max.x - 8.0), r.center().y, egui::Stroke::new(1.0_f32, pl().card_bd));
                        } else {
                            ui.painter().stext(egui::pos2(r.min.x + 10.0, r.center().y + 1.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(11.0), pl().dim);
                        }
                    };
                    if mini {
                        head(ui, &t("Library"));
                    }
                    for (key, icon, label, n, col) in &library {
                        row(ui, key, icon, label, *n, *col);
                    }
                    ui.add_space(GAP);
                    head(ui, &t("Categories"));
                    for (key, icon, label, col) in &cats {
                        let n = cat_n.get(key).copied().unwrap_or(0);
                        row(ui, key, icon, label, n, *col);
                    }
                });
            });
    }

    /// Classic's left pane, laid out as Ledger's: All, then a CATEGORIES and
    /// a STATUS section (each folds away from its header), and the day's
    /// figures pinned at the foot. Classic keeps its own filled glyphs, in
    /// the text's ink, on a white rounded card.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn classic_sidebar(
        &mut self,
        ctx: &egui::Context,
        n_all: usize,
        n_active: usize,
        n_queued: usize,
        n_paused: usize,
        n_done: usize,
        n_failed: usize,
        n_incomplete: usize,
        cat_n: &std::collections::HashMap<&str, usize>,
    ) {
        let t = |s: &str| crate::i18n::t(s).to_string();
        let cur = self.filter.clone();
        // Glyphs in the text's ink: white on dark, black on light.
        let blue = pl().txt;
        // (key, label, glyph): Classic's own pictures.
        let cats: [(&str, String, &str); 6] = [
            ("Image", t("Pictures"), "\u{e3f4}"),     // image
            ("Video", t("Videos"), "\u{e02c}"),       // movie
            ("Music", t("Music"), "\u{e405}"),        // music_note
            ("Document", t("Documents"), "\u{e873}"), // description
            ("Compressed", t("Compressed"), "\u{e149}"), // archive
            ("Apps", t("Apps"), "\u{e069}"),          // web_asset
        ];
        let statuses: [(&str, String, &str, usize); 6] = [
            ("Downloading", t("Downloading"), "\u{f090}", n_active), // download
            ("Queued", t("Queued"), "\u{e03c}", n_queued),           // queue
            ("Paused", t("Paused"), "\u{e035}", n_paused),           // pause_circle_filled
            ("Completed", t("Finished"), "\u{e86c}", n_done),        // check_circle
            ("Failed", t("Failed"), "\u{e000}", n_failed),           // error
            ("Unfinished", t("Unfinished"), "\u{e8b5}", n_incomplete), // schedule
        ];
        let foot = {
            let s = crate::i18n::t("{active} active · {total} total").replace("{active}", &n_active.to_string()).replace("{total}", &n_all.to_string());
            if self.stats_line.is_empty() { s } else { format!("{s} · {}", self.stats_line) }
        };
        egui::SidePanel::left("classic_side")
            .resizable(false)
            .exact_width(196.0)
            .show_separator_line(false)
            // The same 12 px top and bottom gutter as the list's card beside
            // it, so both panes start and end on one line.
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin { left: 12, right: 6, top: 12, bottom: 12 }))
            .show(ctx, |ui| {
                let pane = ui.max_rect();
                let p = ui.painter().clone();
                p.rect(pane, 10.0, pl().central_bg, egui::Stroke::new(1.0_f32, pl().card_bd), egui::StrokeKind::Inside);
                // Footer: a hairline and the figures.
                const FOOT_H: f32 = 26.0;
                let fr = egui::Rect::from_min_max(egui::pos2(pane.min.x + 8.0, pane.max.y - FOOT_H), egui::pos2(pane.max.x - 8.0, pane.max.y));
                p.hline(fr.x_range(), fr.min.y, egui::Stroke::new(1.0_f32, pl().card_bd));
                let ft = truncate_to_width(&p, &foot, egui::FontId::proportional(10.0), pl().dim, fr.width());
                p.stext(egui::pos2(fr.min.x + 2.0, fr.center().y + 1.0), egui::Align2::LEFT_CENTER, ft, egui::FontId::proportional(10.0), pl().dim);
                // The rows share the room above the footer.
                const HEAD_H: f32 = 22.0;
                let (cats_open, status_open) = (self.cats_open, self.status_open);
                let n_rows = 1 + if cats_open { cats.len() } else { 0 } + if status_open { statuses.len() } else { 0 };
                let room = fr.min.y - pane.min.y - 12.0 - HEAD_H * 2.0 - 8.0;
                let row_h = (room / n_rows as f32).clamp(22.0, 30.0);
                let x0 = pane.min.x + 6.0;
                let x1 = pane.max.x - 6.0;
                let mut y = pane.min.y + 6.0;
                let row = |s: &mut Self, y: &mut f32, key: &str, label: &str, icon: &str, n: usize| {
                    let r = egui::Rect::from_min_max(egui::pos2(x0, *y), egui::pos2(x1, *y + row_h));
                    let on = cur == key || (key == "Unfinished" && cur == "Incomplete");
                    let hl = r.shrink2(egui::vec2(0.0, 1.0));
                    if on {
                        p.rect_filled(hl, 6.0, pl().sel_bg);
                    } else if s.man.hover(&r) {
                        p.rect_filled(hl, 6.0, pl().hover_bg);
                    }
                    p.stext(egui::pos2(r.min.x + 15.0, r.center().y), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(16.0), blue);
                    let lw = r.width() - 30.0 - 34.0;
                    let lt = truncate_to_width(&p, label, egui::FontId::proportional(12.0), pl().txt, lw);
                    p.stext(egui::pos2(r.min.x + 31.0, r.center().y), egui::Align2::LEFT_CENTER, lt, egui::FontId::proportional(12.0), pl().txt);
                    p.stext(egui::pos2(r.max.x - 8.0, r.center().y), egui::Align2::RIGHT_CENTER, n.to_string(), egui::FontId::proportional(11.0), if on { blue } else { pl().dim });
                    s.hits.push((HitKind::SideRow(key.to_string()), r));
                    *y += row_h;
                };
                let head = |s: &mut Self, y: &mut f32, title: &str, open: bool, which: u8| {
                    let r = egui::Rect::from_min_max(egui::pos2(x0, *y), egui::pos2(x1, *y + HEAD_H));
                    let c = if s.man.hover(&r) { pl().txt } else { pl().dim };
                    p.stext(egui::pos2(r.min.x + 9.0, r.center().y), egui::Align2::CENTER_CENTER, if open { MI_EXPAND_MORE } else { MI_CHEVRON_RIGHT }, crate::fonts::icon(13.0), c);
                    p.stext(egui::pos2(r.min.x + 20.0, r.center().y), egui::Align2::LEFT_CENTER, crate::i18n::t(title).to_uppercase(), egui::FontId::proportional(9.5), c);
                    s.hits.push((HitKind::SideToggle(which), r));
                    *y += HEAD_H;
                };
                row(self, &mut y, "All", &t("All"), "\u{e2c7}", n_all);
                y += 4.0;
                head(self, &mut y, "Categories", cats_open, 0);
                if cats_open {
                    for (key, label, icon) in &cats {
                        row(self, &mut y, key, label, icon, cat_n.get(key).copied().unwrap_or(0));
                    }
                }
                y += 4.0;
                head(self, &mut y, "Status", status_open, 1);
                if status_open {
                    for (key, label, icon, n) in &statuses {
                        row(self, &mut y, key, label, icon, *n);
                    }
                }
            });
    }

    /// Petal's summary tiles: speed, active, queued and finished, each a
    /// card with its number large and a tinted glyph.
    pub(crate) fn petal_tiles(&mut self, ui: &mut egui::Ui) {
        let speed: f64 = self.downloads.iter().map(|d| d.speed_bps).sum();
        let count = |f: fn(&Status) -> bool| self.downloads.iter().filter(|d| f(&d.status)).count();
        let active = count(|s| matches!(s, Status::Downloading));
        let queued = count(|s| matches!(s, Status::Queued | Status::Paused));
        let done = count(|s| matches!(s, Status::Completed));
        // Idle: a zero in the same unit, not a dash.
        let sp = if speed > 0.0 { format_speed(speed) } else { "0 KB/s".to_string() };
        let (sv, su) = sp.split_once(' ').map(|(a, b)| (a.to_string(), b.to_string())).unwrap_or((sp.clone(), String::new()));
        let t = |s: &str| crate::i18n::t(s).to_string();
        let tiles = [
            (t("Speed"), sv, su, MI_SPEED, pl().txt),
            (t("Active"), active.to_string(), t("downloading"), MI_ARROW_DOWN, pl().txt),
            (t("Queued"), queued.to_string(), t("waiting"), MI_SCHEDULE, pl().txt),
            (t("Finished"), done.to_string(), t("done"), MI_CHECK_CIRCLE, pl().txt),
        ];
        let gap = 16.0;
        let w = ((ui.available_width() - 12.0 - gap * 3.0) / 4.0).max(90.0);
        let h = 62.0;
        let (row, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h), egui::Sense::hover());
        let p = ui.painter();
        for (i, (title, val, unit, icon, tint)) in tiles.into_iter().enumerate() {
            let r = egui::Rect::from_min_size(egui::pos2(row.min.x + 12.0 + i as f32 * (w + gap), row.min.y), egui::vec2(w, h));
            p.rect(r, radius(), pl().central_bg, egui::Stroke::new(1.0_f32, pl().card_bd), egui::StrokeKind::Inside);
            p.stext(egui::pos2(r.min.x + 14.0, r.min.y + 15.0), egui::Align2::LEFT_CENTER, title, egui::FontId::proportional(11.0), pl().dim);
            let g = p.layout_no_wrap(val, egui::FontId::proportional(19.0), pl().txt);
            let vw = g.size().x;
            p.galley(egui::pos2(r.min.x + 14.0, r.max.y - 15.0 - g.size().y / 2.0 - 1.0), g, pl().txt);
            p.stext(egui::pos2(r.min.x + 19.0 + vw, r.max.y - 15.0), egui::Align2::LEFT_CENTER, unit, egui::FontId::proportional(10.5), pl().dim);
            let c = egui::pos2(r.max.x - 22.0, r.min.y + 21.0);
            p.circle_filled(c, 12.0, wash(tint, 22));
            p.stext(c, egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(14.0), tint);
        }
        ui.add_space(8.0);
    }

    /// Petal's list: a grid of cards (as many per row as fit, each at least
    /// [`PETAL_CARD_MIN_W`] wide): a file-type badge, name and category, a
    /// state chip, a progress bar, a line of figures and the actions. Click
    /// selects, right-click the menu, double-click as in the table: the same
    /// hits the table records. The grid's outer edges line up with the
    /// summary tiles above it.
    pub(crate) fn petal_cards(&mut self, ui: &mut egui::Ui, ids: &[u64]) {
        modern_scrollbars(ui);
        // Ends 12 px above the status bar, where the sidebar card ends.
        let body_h = (ui.available_height() - 12.0).max(80.0);
        // The tiles span 24 px .. (panel width - 12 px): the cards use the
        // same two edges, measured here, outside the scroll area (whose
        // content is narrower by the scrollbar's lane, which then sits in
        // the 12 px gutter).
        let (x0, x1) = (ui.max_rect().min.x + 24.0, ui.max_rect().max.x - 12.0);
        egui::ScrollArea::vertical()
            .id_salt("dl_cards")
            .scroll_source(marquee::scroll_by(ui))
            .max_height(body_h)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let view = ui.clip_rect();
                let full = ui.available_width();
                let left = x0 - ui.max_rect().min.x;
                let gap = PETAL_CARD_GAP;
                let inner = (x1 - x0).max(120.0);
                let cols = (((inner + gap) / (PETAL_CARD_MIN_W + gap)).floor() as usize).clamp(1, 4);
                let cw = (inner - gap * (cols as f32 - 1.0)) / cols as f32;
                // Card height: the rows that fit fill the view exactly, so
                // the grid's last visible row ends on the sidebar card's
                // bottom edge instead of a few pixels above it (a fixed
                // height left a strip that never lined up). Fewer rows than
                // fit, or a height far from the design's: the fixed one.
                const TOP: f32 = 6.0;
                let rows = ids.len().div_ceil(cols);
                let room = view.height() - TOP + gap;
                let fit = (room / (PETAL_CARD_H + gap)).round().max(1.0);
                let card_h = if rows as f32 >= fit {
                    let h = room / fit - gap;
                    if (PETAL_CARD_H * 0.85..=PETAL_CARD_H * 1.3).contains(&h) { h } else { PETAL_CARD_H }
                } else {
                    PETAL_CARD_H
                };
                ui.add_space(TOP);
                for chunk in ids.chunks(cols) {
                    let (row, _) = ui.allocate_exact_size(egui::vec2(full, card_h + gap), egui::Sense::hover());
                    if !row.intersects(view) {
                        continue;
                    }
                    for (ci, &id) in chunk.iter().enumerate() {
                        let r = egui::Rect::from_min_size(
                            egui::pos2(row.min.x + left + ci as f32 * (cw + gap), row.min.y),
                            egui::vec2(cw, card_h),
                        );
                        self.petal_card(ui, r, view, id);
                    }
                }
                ui.add_space(10.0);
            });
    }

    /// One card of [`Self::petal_cards`], drawn in `r`.
    pub(crate) fn petal_card(&mut self, ui: &mut egui::Ui, r: egui::Rect, view: egui::Rect, id: u64) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id) else { return };
        let spoken = format!("{}, {}, {}%", d.filename, d.status.label(), (d.progress() * 100.0) as u32);
        let resp = ui.interact(r, ui.id().with(("petal_card", id)), egui::Sense::hover());
        resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, d.selected, &spoken));
        let p = ui.painter().clone();
        let hov = self.man.hover(&r);
        let (chip, chip_c) = match &d.status {
            Status::Downloading => (crate::i18n::t("Downloading").to_string(), pl().acc),
            Status::Paused => (crate::i18n::t("Paused").to_string(), pl().warning),
            Status::Queued => (crate::i18n::t("Queued").to_string(), pl().dim),
            Status::Completed => (crate::i18n::t("Complete").to_string(), pl().done),
            Status::Failed(_) => (crate::i18n::t("Failed").to_string(), pl().fail),
        };
        let edge = if d.selected { pl().acc } else if hov { pl().dim.gamma_multiply(0.5) } else { pl().card_bd };
        let fill = if d.selected { mix(pl().central_bg, pl().acc, 0.06) } else { pl().central_bg };
        p.rect(r, radius() + 2.0, fill, egui::Stroke::new(if d.selected { 2.0 } else { 1.0_f32 }, edge), egui::StrokeKind::Inside);
        self.list_view = Some(view);
        self.hits.push((HitKind::Row(id), r.intersect(view)));
        // File badge: the extension (ZIP, EXE, MKV…) in the category's tint,
        // or the category glyph when the name has none.
        let cat = d.category().to_string();
        let tint = petal_category_tint(&cat);
        let badge = egui::Rect::from_min_size(r.min + egui::vec2(14.0, 14.0), egui::vec2(38.0, 38.0));
        p.rect_filled(badge, 8.0, wash(tint, 40));
        let ext = std::path::Path::new(&d.filename)
            .extension()
            .and_then(|e| e.to_str())
            .filter(|e| (1..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .map(str::to_ascii_uppercase);
        match ext {
            Some(e) => {
                p.stext(badge.center(), egui::Align2::CENTER_CENTER, e, crate::fonts::semi(10.5), tint);
            }
            None => line_icon(&p, badge.center(), 16.0, &cat, tint),
        }
        // State chip, top right.
        let chip_font = egui::FontId::proportional(10.5);
        let cw = p.layout_no_wrap(chip.clone(), chip_font.clone(), chip_c).size().x + 26.0;
        let cr = egui::Rect::from_min_size(egui::pos2(r.max.x - 14.0 - cw, badge.min.y + 2.0), egui::vec2(cw, 22.0));
        p.rect_filled(cr, 11.0, wash(chip_c, 34));
        p.circle_filled(egui::pos2(cr.min.x + 12.0, cr.center().y), 3.0, chip_c);
        p.stext(egui::pos2(cr.min.x + 20.0, cr.center().y), egui::Align2::LEFT_CENTER, chip, chip_font, chip_c);
        // Name, then the category.
        let tx = badge.max.x + 12.0;
        let name_w = (cr.min.x - 10.0 - tx).max(40.0);
        let name = truncate_to_width(&p, &d.filename, crate::fonts::semi(13.5), pl().txt, name_w);
        crate::shaped::draw(&p, egui::pos2(tx, badge.min.y + 11.0), egui::Align2::LEFT_CENTER, &name, crate::fonts::semi(13.5), pl().txt);
        p.stext(egui::pos2(tx, badge.min.y + 29.0), egui::Align2::LEFT_CENTER, crate::i18n::t(&cat), egui::FontId::proportional(11.0), pl().dim);
        // Progress bar: every card has one, so a grid row reads evenly.
        let bar = egui::Rect::from_min_size(egui::pos2(r.min.x + 14.0, badge.max.y + 14.0), egui::vec2(r.width() - 28.0, 5.0));
        p.rect_filled(bar, 2.5, pl().track);
        let f = if matches!(d.status, Status::Completed) { 1.0 } else { smooth_frac(ui.ctx(), id, d.progress().clamp(0.0, 1.0) as f32) };
        if f > 0.0 {
            p.rect_filled(egui::Rect::from_min_size(bar.min, egui::vec2((bar.width() * f).max(5.0), 5.0)), 2.5, chip_c);
        }
        // Figures (left) and actions (right) on the last line.
        let line_y = r.max.y - 24.0;
        let of_total = match d.total_bytes {
            Some(t) if t > 0 => format!("{} {} {}", format_bytes(d.downloaded_bytes.min(t)), crate::i18n::t("of"), format_bytes(t)),
            _ => format_bytes(d.downloaded_bytes),
        };
        let (figures, fig_c) = match &d.status {
            Status::Downloading => {
                let mut parts = vec![of_total];
                if d.speed_bps > 0.0 {
                    parts.push(format_speed(d.speed_bps));
                }
                let eta = format_eta(d);
                if !eta.trim().is_empty() && eta.trim() != "-" && eta.trim() != "--" {
                    parts.push(eta);
                }
                (parts.join(" · "), pl().dim)
            }
            Status::Completed => {
                let total = format_bytes(d.total_bytes.unwrap_or(d.downloaded_bytes));
                (format!("{total} · {}", relative_time(&d.created_at)), pl().dim)
            }
            Status::Failed(_) if self.fixing(id) => (format!("{}…", crate::i18n::t("Fixing")), pl().primary),
            Status::Failed(e) => (repair::again_in(d).map_or_else(|| e.clone(), |t| format!("{t} · {e}")), pl().fail),
            Status::Paused | Status::Queued => (of_total, pl().dim),
        };
        let acts: [(&str, RowAct); 3] = [
            match &d.status {
                Status::Downloading => (MI_PAUSE, RowAct::Pause),
                Status::Completed => (MI_OPEN, RowAct::OpenFile),
                Status::Failed(_) if self.can_fix(d) => (MI_BUILD, RowAct::FixIt),
                _ => (MI_PLAY, RowAct::Resume),
            },
            (MI_FOLDER_OPEN, RowAct::OpenFolder),
            (MI_DELETE, RowAct::Remove),
        ];
        let bsz = 30.0;
        let acts_w = 3.0 * bsz + 2.0 * 6.0;
        let fx = r.min.x + 14.0;
        let fw = (r.max.x - 14.0 - acts_w - 10.0 - fx).max(40.0);
        let figures = truncate_to_width(&p, &figures, egui::FontId::proportional(11.5), fig_c, fw);
        p.stext(egui::pos2(fx, line_y), egui::Align2::LEFT_CENTER, figures, egui::FontId::proportional(11.5), fig_c);
        for (k, (icon, act)) in acts.into_iter().enumerate() {
            let cx = r.max.x - 14.0 - bsz / 2.0 - (2 - k) as f32 * (bsz + 6.0);
            let b = egui::Rect::from_center_size(egui::pos2(cx, line_y), egui::vec2(bsz, bsz));
            let bh = self.man.hover(&b);
            let danger = matches!(act, RowAct::Remove);
            let base = if danger { pl().fail } else { pl().txt };
            let wash_a = if bh { 54 } else if danger { 30 } else { 0 };
            if wash_a > 0 {
                p.circle_filled(b.center(), bsz / 2.0, wash(base, wash_a));
            }
            let ic = if danger { pl().fail } else if bh { pl().txt } else { pl().dim };
            p.stext(b.center(), egui::Align2::CENTER_CENTER, icon, crate::fonts::icon(16.0), ic);
            self.hits.push((HitKind::CtxItem(act, id), b.intersect(view)));
        }
    }
}
