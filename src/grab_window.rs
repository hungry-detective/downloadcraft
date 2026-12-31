//! Site Grabber (`--grabber [link]`): its own window that finds the files on
//! a web page (through the browser too, see `grabber.rs`), shows each with a
//! thumbnail, its length or picture size, lets the user filter by type and
//! tick what to download, and queues the ticked files.
//!
//! Thumbnails load in the background, a few at a time, only for rows that
//! are on screen: the small copy the page itself shows (or a video's
//! poster), never the full file.

use crate::app::pl;
use crate::dm::*;
use crate::grabber::{GrabLink, KINDS};
use crate::shaped::ShapeText;
use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};

const W: f32 = 780.0;
const H: f32 = 640.0;
const ROW_H: f32 = 58.0;
const TH_W: f32 = 80.0;
const TH_H: f32 = 48.0;
/// Thumbnails fetched at once.
const THUMBS_AT_ONCE: usize = 6;

/// Open the grabber window (a new process), with `url` filled in.
pub fn spawn(url: &str) {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--grabber");
    if !url.trim().is_empty() {
        cmd.arg(url.trim());
    }
    crate::platform::start_program(cmd, "the Site Grabber");
}

enum Thumb {
    Loading,
    Ready(egui::TextureHandle),
    None,
}

struct GrabWin {
    url: String,
    exts: String,
    follow: bool,
    levels: usize,
    more: bool,
    busy: bool,
    rx: Option<Receiver<Result<Vec<GrabLink>, String>>>,
    found: Vec<GrabLink>,
    on: Vec<bool>,
    /// 0 = all, k = KINDS[k - 1].
    kind: usize,
    note: String,
    thumbs: HashMap<usize, Thumb>,
    thumb_tx: Sender<(usize, Option<egui::ColorImage>)>,
    thumb_rx: Receiver<(usize, Option<egui::ColorImage>)>,
    loading: usize,
    rt: tokio::runtime::Runtime,
    client: Option<reqwest::Client>,
    placed: bool,
    done: bool,
}

pub fn run(url: &str) -> eframe::Result<()> {
    let (thumb_tx, thumb_rx) = channel();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .expect("a runtime for the grabber");
    let mut app = GrabWin {
        url: url.trim().to_string(),
        exts: String::new(),
        follow: false,
        levels: 1,
        more: false,
        busy: false,
        rx: None,
        found: Vec::new(),
        on: Vec::new(),
        kind: 0,
        note: String::new(),
        thumbs: HashMap::new(),
        thumb_tx,
        thumb_rx,
        loading: 0,
        rt,
        client: None,
        placed: false,
        done: false,
    };
    app.client = app.opts().build_client().ok();
    if !app.url.is_empty() {
        app.find();
    }
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Site Grabber")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([W, if own { H } else { H - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        crate::model::APP_NAME,
        crate::platform::native_options_drawn_first(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for GrabWin {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        if self.done {
            return;
        }
        if !self.placed {
            self.placed = crate::model::center_window(ctx, egui::vec2(W, H));
            if self.placed {
                crate::platform::bring_to_front();
            }
            ctx.request_repaint();
        }
        self.take_answers(ctx);
        if self.busy || self.loading > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
            self.close(ctx);
            return;
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl GrabWin {
    fn opts(&self) -> crate::engine::EngineOpts {
        let prefs = crate::confirm::load_prefs();
        let ua = if prefs.user_agent.trim().is_empty() {
            format!("download_craft/{}", crate::model::APP_VERSION)
        } else {
            prefs.user_agent.clone()
        };
        let (username, password) = crate::model::login_for(&self.url).unwrap_or_default();
        crate::engine::EngineOpts {
            user_agent: ua,
            timeout_secs: prefs.timeout_secs,
            proxy_url: prefs.proxy_url.clone(),
            username,
            password,
            ..Default::default()
        }
    }

    fn close(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.done = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        crate::threads::go(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }

    fn find(&mut self) {
        let mut url = self.url.trim().to_string();
        if !url.is_empty() && !url.contains("://") {
            url = format!("https://{url}");
            self.url = url.clone();
        }
        if !crate::model::is_download_url(&url) {
            self.note = "Type or paste a page's address (https://…).".to_string();
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.busy = true;
        self.note.clear();
        self.found.clear();
        self.on.clear();
        self.thumbs.clear();
        self.kind = 0;
        let exts = crate::grabber::all_exts(&crate::grabber::parse_ext_list(&self.exts));
        let depth = if self.follow { self.levels.clamp(1, 5) } else { 0 };
        let opts = self.opts();
        self.rt.spawn(async move {
            let out = match opts.build_client() {
                Ok(client) => crate::grabber::grab_site(&client, &opts, &url, &exts, depth, true, crate::grabber::MAX_PAGES_DEFAULT * (depth.max(1) * 2)).await,
                Err(e) => Err(format!("{e:#}")),
            };
            let _ = tx.send(out);
        });
    }

    fn take_answers(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.rx {
            if let Ok(r) = rx.try_recv() {
                self.rx = None;
                self.busy = false;
                match r {
                    Ok(v) if v.is_empty() => {
                        self.note = "No files found on that page. If it needs a sign-in or loads as you scroll, open it in your browser and try again.".to_string();
                    }
                    Ok(v) => {
                        self.on = vec![true; v.len()];
                        self.found = v;
                    }
                    Err(e) => self.note = e,
                }
            }
        }
        while let Ok((i, img)) = self.thumb_rx.try_recv() {
            self.loading = self.loading.saturating_sub(1);
            let t = match img {
                Some(img) => Thumb::Ready(ctx.load_texture(format!("grab-thumb-{i}"), img, egui::TextureOptions::LINEAR)),
                None => Thumb::None,
            };
            self.thumbs.insert(i, t);
        }
    }

    /// Fetch row `i`'s thumbnail in the background.
    fn load_thumb(&mut self, i: usize) {
        let Some(l) = self.found.get(i) else { return };
        if l.thumb.is_empty() || self.client.is_none() || self.loading >= THUMBS_AT_ONCE {
            if l.thumb.is_empty() {
                self.thumbs.insert(i, Thumb::None);
            }
            return;
        }
        self.thumbs.insert(i, Thumb::Loading);
        self.loading += 1;
        let (url, page) = (thumb_url(&l.thumb), l.page.clone());
        let client = self.client.clone().unwrap();
        let tx = self.thumb_tx.clone();
        self.rt.spawn(async move {
            let img = fetch_thumb(&client, &url, &page).await;
            let _ = tx.send((i, img));
        });
    }

    /// Rows the type filter shows.
    fn shown(&self) -> Vec<usize> {
        let kind = self.kind.checked_sub(1).and_then(|k| KINDS.get(k)).map(|k| k.0);
        (0..self.found.len()).filter(|&i| kind.is_none_or(|k| self.found[i].kind == k)).collect()
    }

    fn queue_ticked(&mut self) -> Result<usize, String> {
        let prefs = crate::confirm::load_prefs();
        let mut ids = Vec::new();
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for i in self.shown() {
            if !self.on[i] {
                continue;
            }
            let l = &self.found[i];
            let n = counts.entry(l.kind.as_str()).or_insert(0);
            *n += 1;
            let mut dir = std::path::PathBuf::from(&prefs.save_dir);
            // A folder download keeps its folders and its files' own names.
            let name = if l.sub.is_empty() { file_name_for(l, *n) } else { l.name.clone() };
            if !l.sub.is_empty() {
                for part in l.sub.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..") {
                    dir.push(crate::engine::sanitize_filename(part));
                }
            } else if prefs.category_folders {
                dir.push(crate::model::category_of(&name));
            }
            let mut item = crate::model::DownloadItem::new(0, l.url.clone(), crate::engine::sanitize_filename(&name), dir.to_string_lossy().to_string(), prefs.connections);
            item.referer = l.page.clone();
            item.page_url = l.page.clone();
            item.description = format!("Site Grabber: {}", host_of(&l.page));
            if l.from_browser {
                // If the server refuses the app, the browser page fetches it.
                item.browser = Some(crate::model::BrowserContext { from_extension: true, ..Default::default() });
            }
            match crate::model::append_to_queue(&mut item) {
                crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => ids.push(id),
                crate::model::AppendResult::Error(e) => return Err(e),
            }
        }
        crate::confirm::request_start(&ids);
        Ok(ids.len())
    }

    fn draw(&mut self, ui: &mut egui::Ui, own: bool) {
        let ctx = ui.ctx().clone();
        let card = ui.max_rect();
        let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
        let p = ui.painter().clone();
        let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h));
        p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
        let x0 = DM_X;
        let wi = W - 2.0 * DM_X;

        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(egui::pos2(o.x + 41.0, o.y + 20.0), egui::Align2::LEFT_CENTER, "Site Grabber", semi(13.0), pl().dm_txt);
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + W - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, W - 80.0, 39.0), egui::Id::new("gw-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            if title_buttons(ui, o.x + W - 4.0, o.y + 20.0, &[WinBtn::Close], "gw") == Some(WinBtn::Close) {
                self.close(&ctx);
                return;
            }
        }

        // ---- the page and the one button ----
        let row = at(x0, 52.0, wi - 132.0, DM_BOX_H);
        dm_field(ui, "gw-url", row, row.max.x - 13.0, &mut self.url, "A page's address, e.g. https://photos.google.com/", false);
        let go_r = at(x0 + wi - 124.0, 52.0, 124.0, DM_BOX_H);
        let go = ui.interact(go_r, egui::Id::new("gw-find"), egui::Sense::click());
        dm_gradient(&p, go_r, DM_RAD, DM_ACC(), DM_ACC2());
        if go.hovered() {
            p.rect_filled(go_r, DM_RAD, egui::Color32::from_white_alpha(22));
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        p.stext(go_r.center(), egui::Align2::CENTER_CENTER, if self.busy { "Looking…" } else { "Find files" }, semi(13.0), egui::Color32::WHITE);
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if (go.clicked() || enter) && !self.busy {
            self.find();
        }

        // ---- more options (closed by default) ----
        let mut y = 98.0;
        let more_r = at(x0, y, 120.0, 22.0);
        let mb = ui.interact(more_r, egui::Id::new("gw-more"), egui::Sense::click());
        if mb.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        p.stext(egui::pos2(more_r.min.x, more_r.center().y), egui::Align2::LEFT_CENTER, if self.more { "Fewer options" } else { "More options…" }, reg(11.0), if mb.hovered() { pl().dm_txt } else { pl().dm_dim });
        if mb.clicked() {
            self.more = !self.more;
        }
        p.stext(egui::pos2(o.x + x0 + 130.0, more_r.center().y), egui::Align2::LEFT_CENTER, "Pages that need a sign-in or load as you scroll are read through your browser.", reg(10.5), pl().dm_dim);
        y += 28.0;
        if self.more {
            p.stext(egui::pos2(o.x + x0, o.y + y + 15.0), egui::Align2::LEFT_CENTER, "Other file types", reg(11.0), pl().dm_dim);
            let ex = at(x0 + 110.0, y, 230.0, 30.0);
            dm_field(ui, "gw-exts", ex, ex.max.x - 10.0, &mut self.exts, "e.g. srt, torrent", false);
            let ck = at(x0 + 360.0, y + 5.0, 260.0, 20.0);
            let cb = ui.interact(ck, egui::Id::new("gw-follow"), egui::Sense::click());
            dm_check(&p, egui::Rect::from_min_size(ck.min, egui::Vec2::splat(16.0)), self.follow);
            p.stext(egui::pos2(ck.min.x + 24.0, ck.center().y), egui::Align2::LEFT_CENTER, "Also pages it links to, levels:", reg(11.0), pl().dm_txt);
            if cb.clicked() {
                self.follow = !self.follow;
            }
            for (k, (label, d)) in [("−", -1i32), ("+", 1)].iter().enumerate() {
                let r = at(x0 + 600.0 + k as f32 * 54.0, y + 2.0, 26.0, 26.0);
                let b = ui.interact(r, egui::Id::new(("gw-lv", k)), egui::Sense::click());
                btn_flat(&p, r, b.hovered(), label);
                if b.clicked() {
                    self.levels = (self.levels as i32 + d).clamp(1, 5) as usize;
                    self.follow = true;
                }
            }
            p.stext(at(x0 + 626.0, y + 2.0, 28.0, 26.0).center(), egui::Align2::CENTER_CENTER, self.levels.to_string(), semi(12.0), pl().dm_txt);
            y += 40.0;
        }

        // ---- type filter with counts, and Select all ----
        let shown = self.shown();
        if !self.found.is_empty() {
            let mut x = o.x + x0;
            let mut chips: Vec<(usize, String)> = vec![(0, format!("All  {}", self.found.len()))];
            for (k, (key, label)) in KINDS.iter().enumerate() {
                let n = self.found.iter().filter(|l| l.kind == *key).count();
                if n > 0 {
                    chips.push((k + 1, format!("{label}  {n}")));
                }
            }
            for (k, label) in chips {
                let w = p.layout_no_wrap(label.clone(), reg(11.5), pl().dm_txt).size().x + 22.0;
                let r = egui::Rect::from_min_size(egui::pos2(x, o.y + y), egui::vec2(w, 26.0));
                let b = ui.interact(r, egui::Id::new(("gw-kind", k)), egui::Sense::click());
                let sel = self.kind == k;
                p.rect(r, 13.0, if sel { DM_ACC().gamma_multiply(0.22) } else if b.hovered() { pl().dm_hover } else { egui::Color32::TRANSPARENT }, egui::Stroke::new(1.0_f32, if sel { DM_ACC() } else { pl().dm_line }), egui::StrokeKind::Inside);
                p.stext(r.center(), egui::Align2::CENTER_CENTER, label, reg(11.5), if sel { pl().dm_txt } else { pl().dm_dim });
                if b.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if b.clicked() {
                    self.kind = k;
                }
                x += w + 6.0;
            }
            let all_on = !shown.is_empty() && shown.iter().all(|&i| self.on[i]);
            let sa = at(W - DM_X - 110.0, y + 4.0, 110.0, 18.0);
            let sb = ui.interact(sa, egui::Id::new("gw-all"), egui::Sense::click());
            dm_check(&p, egui::Rect::from_min_size(sa.min, egui::Vec2::splat(16.0)), all_on);
            p.stext(egui::pos2(sa.min.x + 24.0, sa.center().y), egui::Align2::LEFT_CENTER, "Select all", reg(11.0), pl().dm_txt);
            if sb.clicked() {
                for &i in &shown {
                    self.on[i] = !all_on;
                }
            }
            y += 36.0;
        }

        // ---- the files ----
        let list_r = at(x0, y, wi, H - y - 70.0);
        dm_box(&p, list_r);
        let inner = list_r.shrink2(egui::vec2(2.0, 3.0));
        if self.busy || self.found.is_empty() {
            let c = list_r.center();
            if self.busy {
                let t = ctx.input(|i| i.time) as f32;
                let a = (t * 360.0) % 360.0;
                dm_arc(&p, c - egui::vec2(0.0, 14.0), 9.0, a, a + 270.0, egui::Stroke::new(2.0_f32, DM_ACC()));
                p.stext(c + egui::vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, "Reading the page (and your browser's copy of it)…", reg(11.0), pl().dm_dim);
                ctx.request_repaint();
            } else if !self.note.is_empty() {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner.shrink(20.0)));
                child.vertical_centered(|ui| {
                    ui.add_space(inner.height() / 2.0 - 40.0);
                    ui.label(egui::RichText::new(&self.note).color(pl().dm_warn));
                });
            } else {
                p.stext(c, egui::Align2::CENTER_CENTER, "Paste a page's address and press Find files.", reg(11.0), pl().dm_dim);
            }
        } else {
            let mut want: Vec<usize> = Vec::new();
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(&mut child, ROW_H, shown.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                for &i in &shown[range] {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::click());
                    let pp = ui.painter();
                    if resp.hovered() {
                        pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 6.0, pl().dm_hover);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.on[i] = !self.on[i];
                    }
                    dm_check(pp, egui::Rect::from_min_size(egui::pos2(r.min.x + 10.0, r.center().y - 8.0), egui::Vec2::splat(16.0)), self.on[i]);
                    let l = &self.found[i];
                    // The thumbnail (or the type's mark).
                    let th = egui::Rect::from_min_size(egui::pos2(r.min.x + 36.0, r.center().y - TH_H / 2.0), egui::vec2(TH_W, TH_H));
                    pp.rect_filled(th, 6.0, pl().dm_trough);
                    match self.thumbs.get(&i) {
                        Some(Thumb::Ready(tex)) => paint_cover(pp, th, tex),
                        Some(Thumb::Loading) => {}
                        Some(Thumb::None) => kind_mark(pp, th, &l.kind),
                        None => {
                            kind_mark(pp, th, &l.kind);
                            want.push(i);
                        }
                    }
                    if l.kind == "video" {
                        let tri = th.center();
                        pp.circle_filled(tri, 11.0, egui::Color32::from_black_alpha(140));
                        pp.add(egui::Shape::convex_polygon(vec![tri + egui::vec2(-3.5, -6.0), tri + egui::vec2(6.5, 0.0), tri + egui::vec2(-3.5, 6.0)], egui::Color32::WHITE, egui::Stroke::NONE));
                    }
                    if l.dur > 0 {
                        let txt = clock(l.dur);
                        let tw = pp.layout_no_wrap(txt.clone(), semi(9.5), egui::Color32::WHITE).size().x + 8.0;
                        let br = egui::Rect::from_min_size(egui::pos2(th.max.x - tw - 3.0, th.max.y - 15.0), egui::vec2(tw, 13.0));
                        pp.rect_filled(br, 3.0, egui::Color32::from_black_alpha(170));
                        pp.stext(br.center(), egui::Align2::CENTER_CENTER, txt, semi(9.5), egui::Color32::WHITE);
                    }
                    // Its name, then what it is and where from.
                    let tx = th.max.x + 12.0;
                    let name = display_name(l, i);
                    pp.stext(egui::pos2(tx, r.center().y - 9.0), egui::Align2::LEFT_CENTER, elide_left(&name, 80), reg(12.0), if self.on[i] { pl().dm_txt } else { pl().dm_dim });
                    let kind_word = KINDS.iter().find(|k| k.0 == l.kind).map_or("File", |k| k.1.trim_end_matches('s'));
                    let mut bits = vec![kind_word.to_string()];
                    if !l.sub.is_empty() {
                        bits.push(l.sub.clone());
                    }
                    if !l.note.is_empty() {
                        bits.push(l.note.clone());
                    }
                    if l.dur > 0 {
                        bits.push(clock(l.dur));
                    }
                    bits.push(host_of(&l.url));
                    pp.stext(egui::pos2(tx, r.center().y + 10.0), egui::Align2::LEFT_CENTER, bits.join("  ·  "), reg(10.5), pl().dm_dim);
                }
            });
            for i in want {
                self.load_thumb(i);
            }
        }

        // ---- actions ----
        let act_y = H - 54.0;
        let ticked = shown.iter().filter(|&&i| self.on.get(i).copied().unwrap_or(false)).count();
        let status = if !self.note.is_empty() && !self.found.is_empty() {
            self.note.clone()
        } else if !self.found.is_empty() {
            format!("{ticked} of {} ticked", shown.len())
        } else {
            String::new()
        };
        p.stext(egui::pos2(o.x + x0, o.y + act_y + 18.0), egui::Align2::LEFT_CENTER, status, reg(11.0), pl().dm_dim);
        let close_r = at(W - DM_X - 100.0, act_y, 100.0, 36.0);
        let dl_r = egui::Rect::from_min_size(egui::pos2(close_r.min.x - 8.0 - 190.0, close_r.min.y), egui::vec2(190.0, 36.0));
        let ok = ticked > 0 && !self.busy;
        let dl = ui.interact(dl_r, egui::Id::new("gw-dl"), if ok { egui::Sense::click() } else { egui::Sense::hover() });
        let x_b = ui.interact(close_r, egui::Id::new("gw-close"), egui::Sense::click());
        if ok {
            dm_gradient(&p, dl_r, DM_RAD, DM_ACC(), DM_ACC2());
            if dl.hovered() {
                p.rect_filled(dl_r, DM_RAD, egui::Color32::from_white_alpha(22));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else {
            p.rect_filled(dl_r, DM_RAD, pl().dm_box_bd);
        }
        p.stext(dl_r.center(), egui::Align2::CENTER_CENTER, format!("Download selected ({ticked})"), semi(13.0), if ok { egui::Color32::WHITE } else { pl().dm_dim });
        btn_flat(&p, close_r, x_b.hovered(), "Close");
        if x_b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if ok && dl.clicked() {
            match self.queue_ticked() {
                Ok(_) => self.close(&ctx),
                Err(e) => self.note = format!("Could not add the files: {e}"),
            }
        } else if x_b.clicked() {
            self.close(&ctx);
        }
    }
}

/// A thumbnail address asks for a small copy where the site allows it
/// (Google's "=w…-h…" picture sizes).
fn thumb_url(url: &str) -> String {
    let low = url.to_ascii_lowercase();
    if (low.contains("googleusercontent.com/") || low.contains("ggpht.com/")) && !url.contains('?') {
        return format!("{}=w240-h160-c", url.split('=').next().unwrap_or(url));
    }
    url.to_string()
}

async fn fetch_thumb(client: &reqwest::Client, url: &str, page: &str) -> Option<egui::ColorImage> {
    const MAX: usize = 8 * 1024 * 1024;
    let mut req = client.get(url);
    if page.starts_with("http") {
        req = req.header(reqwest::header::REFERER, page);
    }
    let resp = req.send().await.ok()?.error_for_status().ok()?;
    if resp.content_length().is_some_and(|n| n as usize > MAX) {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.len() > MAX {
        return None;
    }
    // Decoding is CPU work: off the async workers.
    tokio::task::spawn_blocking(move || {
        let img = image::load_from_memory(&bytes).ok()?;
        let small = img.thumbnail((TH_W * 2.0) as u32, (TH_H * 2.0) as u32).to_rgba8();
        let size = [small.width() as usize, small.height() as usize];
        Some(egui::ColorImage::from_rgba_unmultiplied(size, small.as_raw()))
    })
    .await
    .ok()
    .flatten()
}

/// Fill `r` with the picture, cropped to the box's shape.
fn paint_cover(p: &egui::Painter, r: egui::Rect, tex: &egui::TextureHandle) {
    let [w, h] = tex.size();
    if w == 0 || h == 0 {
        return;
    }
    let box_a = r.width() / r.height();
    let img_a = w as f32 / h as f32;
    let uv = if img_a > box_a {
        let cut = (1.0 - box_a / img_a) / 2.0;
        egui::Rect::from_min_max(egui::pos2(cut, 0.0), egui::pos2(1.0 - cut, 1.0))
    } else {
        let cut = (1.0 - img_a / box_a) / 2.0;
        egui::Rect::from_min_max(egui::pos2(0.0, cut), egui::pos2(1.0, 1.0 - cut))
    };
    let mut mesh = egui::Mesh::with_texture(tex.id());
    mesh.add_rect_with_uv(r, uv, egui::Color32::WHITE);
    p.add(egui::Shape::mesh(mesh));
}

/// A file without a picture: a letter for its type.
fn kind_mark(p: &egui::Painter, r: egui::Rect, kind: &str) {
    let label = match kind {
        "video" => "",
        "image" => "IMG",
        "audio" => "♪",
        "document" => "DOC",
        "archive" => "ZIP",
        "program" => "APP",
        _ => "FILE",
    };
    p.stext(r.center(), egui::Align2::CENTER_CENTER, label, semi(11.0), pl().dm_dim);
}

fn clock(secs: u64) -> String {
    let (h, m, s) = (secs / 3600, (secs / 60) % 60, secs % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}") } else { format!("{m}:{s:02}") }
}

fn host_of(url: &str) -> String {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default()
}

/// The name to show: the page's caption, the link's file name, or the type
/// and a number.
fn display_name(l: &GrabLink, i: usize) -> String {
    if !l.name.is_empty() {
        return l.name.clone();
    }
    let kind_word = KINDS.iter().find(|k| k.0 == l.kind).map_or("File", |k| k.1.trim_end_matches('s'));
    format!("{kind_word} {}", i + 1)
}

/// The file name to save as: the page's own name when it has the right
/// extension, else a caption or the type and a number, with the type's
/// usual extension.
fn file_name_for(l: &GrabLink, n: usize) -> String {
    let has_ext = |s: &str| s.rsplit_once('.').is_some_and(|(_, e)| crate::grabber::kind_of_ext(e) == l.kind);
    if has_ext(&l.name) {
        return l.name.clone();
    }
    let from_url = url::Url::parse(&l.url)
        .ok()
        .and_then(|u| u.path_segments().and_then(|mut s| s.next_back()).map(str::to_string))
        .unwrap_or_default();
    if has_ext(&from_url) {
        return from_url;
    }
    let ext = match l.kind.as_str() {
        "video" => "mp4",
        "image" => "jpg",
        "audio" => "mp3",
        "document" => "pdf",
        "archive" => "zip",
        "program" => "exe",
        _ => "bin",
    };
    let base = if l.name.is_empty() {
        let kind_word = KINDS.iter().find(|k| k.0 == l.kind).map_or("File", |k| k.1.trim_end_matches('s'));
        format!("{} {kind_word} {n}", host_of(&l.page))
    } else {
        l.name.chars().take(80).collect()
    };
    format!("{base}.{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_thumbs() {
        let l = GrabLink { url: "https://lh3.googleusercontent.com/pw/ABC=d".into(), kind: "image".into(), page: "https://photos.google.com/".into(), ..Default::default() };
        assert_eq!(file_name_for(&l, 3), "photos.google.com Picture 3.jpg");
        let l2 = GrabLink { url: "https://x.example/a/clip.mp4".into(), kind: "video".into(), ..Default::default() };
        assert_eq!(file_name_for(&l2, 1), "clip.mp4");
        assert_eq!(thumb_url("https://lh3.googleusercontent.com/pw/ABC=w300-h200-no"), "https://lh3.googleusercontent.com/pw/ABC=w240-h160-c");
        assert_eq!(clock(75), "1:15");
        assert_eq!(clock(3725), "1:02:05");
    }
}
