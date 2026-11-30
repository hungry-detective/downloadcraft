//! YouTube subscriptions: a channel or playlist whose new videos download
//! by themselves. Subscribing counts everything already there as seen; the
//! app then looks at start and every six hours, queues what is new (into a
//! folder named after the channel) and says so.
//!
//! Kept in `subscriptions.json` in the settings folder. Listing goes
//! through yt-dlp (`--flat-playlist`), as the Add dialog's playlist picker.

use serde::{Deserialize, Serialize};

const FILE: &str = "subscriptions.json";
/// How often the main window looks for new videos.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(6 * 3600);
/// Seen links kept per subscription (newest channels list thousands).
const SEEN_MAX: usize = 20000;

#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
pub struct Sub {
    pub url: String,
    pub title: String,
    /// Video links already there or already queued.
    #[serde(default)]
    pub seen: Vec<String>,
    /// Quality for its videos ("" = best, "1080p", "mp3"…).
    #[serde(default)]
    pub quality: String,
    #[serde(default)]
    pub last_check: String,
    /// Videos queued by the last check.
    #[serde(default)]
    pub last_new: usize,
    #[serde(default)]
    pub last_error: String,
}

fn file() -> Option<std::path::PathBuf> {
    crate::model::config_dir().map(|d| d.join(FILE))
}

pub fn load() -> Vec<Sub> {
    file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

pub fn save(all: &[Sub]) {
    if let (Some(p), Ok(t)) = (file(), serde_json::to_string_pretty(all)) {
        let _ = crate::model::atomic_write(&p, t.as_bytes());
    }
}

/// "Qabas Anime - Videos" -> "Qabas Anime": yt-dlp names a channel's tab.
pub fn clean_title(t: &str) -> String {
    let t = t.trim();
    for tab in [" - Videos", " - Shorts", " - Live", " - Streams", " - Home", " - Playlists"] {
        if let Some(x) = t.strip_suffix(tab) {
            return x.trim().to_string();
        }
    }
    t.to_string()
}

/// A link that can be followed: a channel or a playlist on YouTube.
pub fn followable(url: &str) -> bool {
    crate::engine::is_youtube_list(url)
}

/// The videos in `listed` not seen before, oldest first (so they queue in
/// the order they came out).
pub fn new_videos(sub: &Sub, listed: &[(String, String)]) -> Vec<(String, String)> {
    let seen: std::collections::HashSet<&str> = sub.seen.iter().map(String::as_str).collect();
    let mut v: Vec<(String, String)> = listed.iter().filter(|(u, _)| !seen.contains(u.as_str())).cloned().collect();
    v.reverse();
    v
}

/// Subscribe: list it, and count what is there as seen.
pub async fn subscribe(url: &str, quality: &str, opts: &crate::engine::EngineOpts) -> Result<Sub, String> {
    if !followable(url) {
        return Err("Paste a YouTube channel or playlist link.".into());
    }
    let (title, listed) = crate::engine::playlist_entries(url, opts).await.map_err(|e| format!("{e:#}"))?;
    Ok(Sub {
        url: url.trim().to_string(),
        title: clean_title(&title),
        seen: listed.into_iter().map(|(u, _)| u).collect(),
        quality: quality.to_string(),
        last_check: chrono::Local::now().to_rfc3339(),
        last_new: 0,
        last_error: String::new(),
    })
}

/// Look at every subscription: queue new videos and start them. Returns
/// one line per subscription that had something to say.
pub async fn check_all(opts: &crate::engine::EngineOpts) -> Vec<String> {
    let mut all = load();
    let mut notes = Vec::new();
    for sub in all.iter_mut() {
        match crate::engine::playlist_entries(&sub.url, opts).await {
            Ok((title, listed)) => {
                if !title.trim().is_empty() {
                    sub.title = clean_title(&title);
                }
                let fresh = new_videos(sub, &listed);
                let queued = queue(sub, &fresh);
                sub.seen.extend(fresh.into_iter().map(|(u, _)| u));
                if sub.seen.len() > SEEN_MAX {
                    let cut = sub.seen.len() - SEEN_MAX;
                    sub.seen.drain(..cut);
                }
                sub.last_new = queued;
                sub.last_error.clear();
                if queued > 0 {
                    notes.push(format!("{}: {queued} new video{}", sub.title, if queued == 1 { "" } else { "s" }));
                }
            }
            Err(e) => sub.last_error = format!("{e:#}"),
        }
        sub.last_check = chrono::Local::now().to_rfc3339();
    }
    // A window may have changed the list meanwhile: merge by link.
    let mut now = load();
    for s in all {
        if let Some(n) = now.iter_mut().find(|n| n.url == s.url) {
            *n = s;
        }
    }
    save(&now);
    notes
}

/// Queue (and start) videos into the channel's own folder.
fn queue(sub: &Sub, videos: &[(String, String)]) -> usize {
    let prefs = crate::confirm::load_prefs();
    let folder = std::path::Path::new(&prefs.save_dir).join(crate::engine::sanitize_filename(sub.title.trim()));
    let dir = folder.to_string_lossy().into_owned();
    let ext = match sub.quality.as_str() {
        "mp3" => "mp3",
        "m4a" => "m4a",
        _ => "mp4",
    };
    let mut ids = Vec::new();
    for (url, title) in videos {
        let name = crate::engine::sanitize_filename(&format!("{}.{ext}", title.trim()));
        let mut item = crate::model::DownloadItem::new(0, url.clone(), name, dir.clone(), prefs.connections);
        item.quality_pref = sub.quality.clone();
        if let crate::model::AppendResult::Added(id) = crate::model::append_to_queue(&mut item) {
            ids.push(id);
        }
    }
    if !ids.is_empty() {
        crate::confirm::wake_ids(&ids);
    }
    ids.len()
}

pub fn spawn() {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--subs");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }
    let _ = cmd.spawn();
}

// ---------------- the window ----------------

enum Job {
    Subscribe(std::sync::mpsc::Receiver<Result<Sub, String>>),
    Check(std::sync::mpsc::Receiver<Vec<String>>),
}

struct SubsApp {
    all: Vec<Sub>,
    link: String,
    quality: String,
    note: String,
    job: Option<Job>,
    rt: std::sync::Arc<tokio::runtime::Runtime>,
    placed: bool,
    done: bool,
}

impl SubsApp {
    fn opts() -> crate::engine::EngineOpts {
        crate::engine::EngineOpts::default()
    }

    fn close(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.done = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }

    fn subscribe_now(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        let (url, q) = (self.link.trim().to_string(), self.quality.clone());
        self.rt.spawn(async move {
            let _ = tx.send(subscribe(&url, &q, &SubsApp::opts()).await);
        });
        self.job = Some(Job::Subscribe(rx));
        self.note = "Reading the channel…".into();
    }

    fn check_now(&mut self) {
        let (tx, rx) = std::sync::mpsc::channel();
        self.rt.spawn(async move {
            let _ = tx.send(check_all(&SubsApp::opts()).await);
        });
        self.job = Some(Job::Check(rx));
        self.note = "Looking for new videos…".into();
    }

    /// A finished subscribe or check.
    fn take_job(&mut self) {
        let mut done = false;
        match &self.job {
            Some(Job::Subscribe(rx)) => {
                if let Ok(r) = rx.try_recv() {
                    done = true;
                    match r {
                        Ok(s) => {
                            self.note = format!("Following {} ({} videos there now; new ones download by themselves).", s.title, s.seen.len());
                            self.all = load();
                            self.all.retain(|x| x.url != s.url);
                            self.all.push(s);
                            save(&self.all);
                            self.link.clear();
                        }
                        Err(e) => self.note = e,
                    }
                }
            }
            Some(Job::Check(rx)) => {
                if let Ok(notes) = rx.try_recv() {
                    done = true;
                    self.all = load();
                    self.note = if notes.is_empty() { "No new videos.".into() } else { notes.join(" · ") };
                }
            }
            None => {}
        }
        if done {
            self.job = None;
        }
    }
}

const SW: f32 = 760.0;
const SH: f32 = 540.0;

impl eframe::App for SubsApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.done {
            return;
        }
        if !self.placed {
            self.placed = crate::model::center_window(ctx, egui::vec2(SW, SH));
            if self.placed {
                crate::platform::bring_to_front();
            }
            ctx.request_repaint();
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
            self.close(ctx);
            return;
        }
        self.take_job();
        if self.job.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        for s in &self.all {
            crate::fonts::ensure_text(ctx, &s.title);
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl SubsApp {
    fn draw(&mut self, ui: &mut egui::Ui, own: bool) {
        use crate::app::pl;
        use crate::dm::*;
        use crate::shaped::ShapeText;
        let ctx = ui.ctx().clone();
        let card = ui.max_rect();
        let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
        let p = ui.painter().clone();
        let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h));
        p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
        let x0 = DM_X;
        let wi = SW - 2.0 * DM_X;
        let busy = self.job.is_some();

        // ---- title bar ----
        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(egui::pos2(o.x + 41.0, o.y + 20.0), egui::Align2::LEFT_CENTER, "YouTube subscriptions", semi(13.0), pl().dm_txt);
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + SW - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, SW - 80.0, 39.0), egui::Id::new("subs-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            for (x, icon, id) in [(SW - 49.0, DmIcon::Minimize, "min"), (SW - 21.0, DmIcon::Close, "close")] {
                let r = egui::Rect::from_center_size(egui::pos2(o.x + x, o.y + 20.0), egui::Vec2::splat(12.0));
                let b = ui.interact(r.expand(6.0), egui::Id::new(("subs-ctl", id)), egui::Sense::click());
                if b.hovered() {
                    p.rect_filled(r.expand(4.0), DM_RAD, pl().dm_hover2);
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                dm_icon(&p, r, icon, pl().dm_dim, 2.0);
                if b.clicked() {
                    if id == "min" {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
                    } else {
                        self.close(&ctx);
                        return;
                    }
                }
            }
        }

        p.stext(
            egui::pos2(o.x + x0, o.y + 60.0),
            egui::Align2::LEFT_CENTER,
            "Follow a channel or playlist: its new videos download by themselves (checked at start and every 6 hours).",
            reg(11.5),
            pl().dm_dim,
        );

        // ---- a link to follow ----
        let ry = 76.0;
        let field = at(x0, ry, wi - 252.0, DM_BOX_H);
        dm_field(ui, "subs-link", field, field.max.x - 13.0, &mut self.link, "https://www.youtube.com/@channel or a playlist link", false);
        let sub_r = at(x0 + wi - 244.0, ry, 118.0, DM_BOX_H);
        let check_r = at(x0 + wi - 118.0, ry, 118.0, DM_BOX_H);
        let can_sub = !busy && !self.link.trim().is_empty();
        let sb = ui.interact(sub_r, egui::Id::new("subs-go"), if can_sub { egui::Sense::click() } else { egui::Sense::hover() });
        if can_sub {
            dm_gradient(&p, sub_r, DM_RAD, DM_ACC(), DM_ACC2());
            if sb.hovered() {
                p.rect_filled(sub_r, DM_RAD, egui::Color32::from_white_alpha(22));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else {
            p.rect_filled(sub_r, DM_RAD, pl().dm_box_bd);
        }
        p.stext(sub_r.center(), egui::Align2::CENTER_CENTER, "Subscribe", semi(12.5), if can_sub { egui::Color32::WHITE } else { pl().dm_dim });
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
        if can_sub && (sb.clicked() || enter) {
            self.subscribe_now();
        }
        let can_check = !busy && !self.all.is_empty();
        let cb = ui.interact(check_r, egui::Id::new("subs-check"), if can_check { egui::Sense::click() } else { egui::Sense::hover() });
        btn_flat(&p, check_r, can_check && cb.hovered(), "Check now");
        if can_check && cb.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if can_check && cb.clicked() {
            self.check_now();
        }

        // ---- the quality for new videos, as chips ----
        let qy = ry + DM_BOX_H + 12.0;
        p.stext(egui::pos2(o.x + x0, o.y + qy + 12.0), egui::Align2::LEFT_CENTER, "Quality for new videos", reg(11.5), pl().dm_lbl);
        let mut cx = o.x + x0 + 150.0;
        for (k, l) in [("", "Best"), ("1080p", "1080p"), ("720p", "720p"), ("480p", "480p"), ("mp3", "MP3"), ("m4a", "M4A")] {
            let w = p.layout_no_wrap(l.to_string(), reg(11.5), pl().dm_dim).size().x + 22.0;
            let r = egui::Rect::from_min_size(egui::pos2(cx, o.y + qy), egui::vec2(w, 24.0));
            let on = self.quality == k;
            let b = ui.interact(r, egui::Id::new(("subs-q", k)), egui::Sense::click());
            p.rect(
                r,
                12.0,
                if on { DM_ACC().gamma_multiply(0.18) } else if b.hovered() { pl().dm_hover } else { egui::Color32::TRANSPARENT },
                egui::Stroke::new(1.0_f32, if on { DM_ACC() } else { pl().dm_box_bd }),
                egui::StrokeKind::Inside,
            );
            p.stext(r.center(), egui::Align2::CENTER_CENTER, l, reg(11.5), if on { DM_ACC() } else { pl().dm_txt });
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if b.clicked() {
                self.quality = k.to_string();
            }
            cx += w + 6.0;
        }

        // ---- what just happened ----
        let ny = qy + 36.0;
        if !self.note.is_empty() {
            let note = elide_mid(&p, &self.note, reg(11.0), wi);
            p.stext(egui::pos2(o.x + x0, o.y + ny + 8.0), egui::Align2::LEFT_CENTER, note, reg(11.0), if busy { pl().dm_dim } else { DM_OK });
        }

        // ---- the channels followed ----
        let list = at(x0, ny + 24.0, wi, SH - ny - 24.0 - 16.0);
        dm_box(&p, list);
        if self.all.is_empty() {
            p.stext(list.center(), egui::Align2::CENTER_CENTER, "No subscriptions yet: paste a channel or playlist link above.", reg(11.5), pl().dm_dim);
            return;
        }
        let mut remove: Option<String> = None;
        let rows = self.all.clone();
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink2(egui::vec2(2.0, 3.0))));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            for (k, s) in rows.iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 54.0), egui::Sense::hover());
                let pp = ui.painter().clone();
                if resp.hovered() {
                    pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 5.0, pl().dm_hover);
                }
                let mut bx = r.max.x - 10.0;
                for (icon, tip, act) in [(DmIcon::Close, "Unsubscribe (videos already downloaded stay)", 1u8), (DmIcon::Play, "Open the channel in the browser", 0u8)] {
                    let br = egui::Rect::from_min_size(egui::pos2(bx - 30.0, r.center().y - 15.0), egui::vec2(30.0, 30.0));
                    let b = ui.interact(br, egui::Id::new(("subs-row", k, act)), egui::Sense::click()).on_hover_text(tip);
                    icon_btn(&pp, br, b.hovered(), icon, 14.0, 1.8, if b.hovered() { pl().dm_txt } else { pl().dm_dim });
                    if b.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if b.clicked() {
                        if act == 0 {
                            crate::platform::open_url(&s.url);
                        } else if !busy {
                            remove = Some(s.url.clone());
                        }
                    }
                    bx -= 34.0;
                }
                let text_w = (bx - 8.0) - (r.min.x + 44.0);
                let icon_r = egui::Rect::from_center_size(egui::pos2(r.min.x + 22.0, r.center().y), egui::Vec2::splat(16.0));
                dm_icon(&pp, icon_r, DmIcon::Play, if s.last_error.is_empty() { DM_ACC() } else { DM_YEL }, 1.8);
                pp.stext(egui::pos2(r.min.x + 44.0, r.min.y + 17.0), egui::Align2::LEFT_CENTER, elide_mid(&pp, &s.title, semi(12.5), text_w), semi(12.5), pl().dm_txt);
                let when = chrono::DateTime::parse_from_rfc3339(&s.last_check)
                    .map(|d| d.with_timezone(&chrono::Local).format("%d %b, %H:%M").to_string())
                    .unwrap_or_else(|_| "not yet".into());
                let state = if !s.last_error.is_empty() {
                    format!("last check {when}: {}", s.last_error)
                } else {
                    format!("last check {when}: {} new · quality {}", s.last_new, if s.quality.is_empty() { "best" } else { &s.quality })
                };
                pp.stext(
                    egui::pos2(r.min.x + 44.0, r.min.y + 36.0),
                    egui::Align2::LEFT_CENTER,
                    elide_mid(&pp, &state, reg(11.0), text_w),
                    reg(11.0),
                    if s.last_error.is_empty() { pl().dm_dim } else { DM_YEL },
                );
                pp.line_segment([egui::pos2(r.min.x + 10.0, r.max.y - 0.5), egui::pos2(r.max.x - 10.0, r.max.y - 0.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            }
        });
        if let Some(u) = remove {
            self.all.retain(|s| s.url != u);
            save(&self.all);
            self.note = "Unsubscribed (videos already downloaded are kept).".into();
        }
    }
}

/// `--subs`: the subscriptions window.
pub fn run() -> eframe::Result<()> {
    let Some(_slot) = crate::model::claim_window("subs") else { return Ok(()) };
    let rt = std::sync::Arc::new(tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().expect("tokio runtime"));
    let app = SubsApp { all: load(), link: String::new(), quality: String::new(), note: String::new(), job: None, rt, placed: false, done: false };
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("YouTube subscriptions — Download Craft")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([SW, if own { SH } else { SH - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        "YouTube subscriptions",
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_videos_not_seen_are_new_and_oldest_first() {
        let sub = Sub { url: "u".into(), seen: vec!["v1".into(), "v2".into()], ..Default::default() };
        // A channel lists its newest first.
        let listed = vec![("v4".into(), "Four".into()), ("v3".into(), "Three".into()), ("v2".into(), "Two".into()), ("v1".into(), "One".into())];
        let fresh = new_videos(&sub, &listed);
        assert_eq!(fresh.iter().map(|(u, _)| u.as_str()).collect::<Vec<_>>(), vec!["v3", "v4"]);
        assert!(new_videos(&Sub { seen: vec!["v1".into(), "v2".into(), "v3".into(), "v4".into()], ..sub }, &listed).is_empty());
    }

    /// A real channel (network and yt-dlp; `cargo test -- --ignored live_subscribe`).
    #[tokio::test]
    #[ignore]
    async fn live_subscribe() {
        let s = subscribe("https://www.youtube.com/@QabasAnime/videos", "", &crate::engine::EngineOpts::default()).await.unwrap();
        eprintln!("title {:?}, {} videos seen", s.title, s.seen.len());
        assert!(!s.title.is_empty() && !s.seen.is_empty());
    }

    #[test]
    fn channels_and_playlists_can_be_followed() {
        assert!(followable("https://www.youtube.com/playlist?list=PLabc"));
        assert!(followable("https://www.youtube.com/@SomeChannel"));
        assert!(!followable("https://www.youtube.com/watch?v=4tDqtN4t2zw"));
        assert!(!followable("https://example.com/feed"));
        assert_eq!(clean_title("Qabas Anime - Videos"), "Qabas Anime");
        assert_eq!(clean_title("My Playlist"), "My Playlist");
    }
}
