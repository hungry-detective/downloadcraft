//! "Choose files" for a torrent: a small window (`--torrent-files <id>`)
//! listing the torrent's files with tick boxes. What is saved is read when
//! the torrent next starts; a running one starts again at once with it.
//!
//! With `--start` it is the torrent's start window (in place of Download
//! File Info): it opens as the torrent starts, fills in once the file list
//! arrives, and its Start download lets the waiting torrent go on.
//!
//! The torrent module writes the file list (`torrent/files-<id>.json`) when
//! it reads the torrent's metadata; the choice is `torrent/pick-<id>.json`.

use crate::app::pl;
use crate::dm::*;
use crate::shaped::ShapeText;
use crate::model::config_dir;

fn dir() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("torrent"))
}

/// The torrent's files: (path inside the torrent, size).
pub fn files(id: &str) -> Vec<(String, u64)> {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join(format!("files-{id}.json"))).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_files(id: &str, list: &[(String, u64)]) {
    if let (Some(d), Ok(json)) = (dir(), serde_json::to_string(list)) {
        let _ = std::fs::create_dir_all(&d);
        let _ = crate::model::atomic_write(&d.join(format!("files-{id}.json")), json.as_bytes());
    }
}

/// The files chosen (their indexes), or `None` for all of them.
pub fn picked(id: &str) -> Option<Vec<usize>> {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join(format!("pick-{id}.json"))).ok())
        .and_then(|s| serde_json::from_str::<Vec<usize>>(&s).ok())
        .filter(|v| !v.is_empty())
}

fn save_pick(id: &str, v: &[usize]) {
    if let (Some(d), Ok(json)) = (dir(), serde_json::to_string(v)) {
        let _ = std::fs::create_dir_all(&d);
        let _ = crate::model::atomic_write(&d.join(format!("pick-{id}.json")), json.as_bytes());
    }
}

/// A start window's Cancel: the waiting torrent stops instead of starting.
fn cancel_file(id: &str) -> Option<std::path::PathBuf> {
    dir().map(|d| d.join(format!("cancel-{id}")))
}

/// Whether the start window was cancelled (and forget it).
pub fn take_cancelled(id: &str) -> bool {
    cancel_file(id).is_some_and(|p| std::fs::remove_file(p).is_ok())
}

/// Forget an old file list, so a start window waits for this run's.
pub fn forget_files(id: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::remove_file(d.join(format!("files-{id}.json")));
        let _ = std::fs::remove_file(d.join(format!("cancel-{id}")));
    }
}

/// A torrent's own settings (`torrent/opts-<id>.json`), set in its files
/// window: more trackers, peers to try, and when to stop sharing.
#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TorrentOpts {
    /// Trackers asked besides the torrent's own (one URL each).
    #[serde(default)]
    pub trackers: Vec<String>,
    /// Peers to connect to at once ("1.2.3.4:6881").
    #[serde(default)]
    pub peers: Vec<String>,
    /// Keep sharing until this ratio (None: Settings' ratio).
    #[serde(default)]
    pub ratio: Option<f64>,
    /// Stop sharing after this many minutes at most (None: a day).
    #[serde(default)]
    pub seed_minutes: Option<u64>,
}

pub fn opts(id: &str) -> TorrentOpts {
    dir()
        .and_then(|d| std::fs::read_to_string(d.join(format!("opts-{id}.json"))).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_opts(id: &str, o: &TorrentOpts) {
    if let (Some(d), Ok(json)) = (dir(), serde_json::to_string_pretty(o)) {
        let _ = std::fs::create_dir_all(&d);
        let _ = crate::model::atomic_write(&d.join(format!("opts-{id}.json")), json.as_bytes());
    }
}

/// The torrent's own .torrent file, kept when it was read (for "Save
/// .torrent as…"; a magnet link's is made from what the peers sent).
pub fn meta_path(id: &str) -> Option<std::path::PathBuf> {
    dir().map(|d| d.join(format!("meta-{id}.torrent")))
}

pub fn save_meta(id: &str, bytes: &[u8]) {
    if let Some(p) = meta_path(id) {
        let _ = std::fs::create_dir_all(p.parent().unwrap_or(std::path::Path::new(".")));
        let _ = crate::model::atomic_write(&p, bytes);
    }
}

/// Settings → Torrents → "Leave out files named": patterns like
/// "*.txt, *sample*, *.nfo" (a `*` stands for any text; case ignored).
pub fn excluded(name: &str) -> bool {
    let pats = crate::model::ui_pref_str("torrent_exclude", "");
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
    pats.split([',', ';', '\n']).map(|p| p.trim().to_lowercase()).filter(|p| !p.is_empty()).any(|p| glob(&p, &base))
}

/// A `*` pattern against a name.
fn glob(pat: &str, s: &str) -> bool {
    let parts: Vec<&str> = pat.split('*').collect();
    if parts.len() == 1 {
        return pat == s;
    }
    let mut rest = s;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            continue;
        }
        if i == 0 {
            let Some(r) = rest.strip_prefix(part) else { return false };
            rest = r;
        } else if i == parts.len() - 1 {
            return rest.ends_with(part);
        } else {
            let Some(at) = rest.find(part) else { return false };
            rest = &rest[at + part.len()..];
        }
    }
    true
}

struct PickApp {
    id: String,
    list: Vec<(String, u64)>,
    on: Vec<bool>,
    /// Each file there whole on disk (None: not known yet).
    present: Vec<Option<bool>>,
    /// The torrent's start window (Start download / Cancel).
    start: bool,
    folder: Option<std::path::PathBuf>,
    placed: bool,
    last_look: f64,
    done: bool,
    /// Only files whose path holds this (case ignored).
    search: String,
    /// The Options tab (trackers, peers, sharing) instead of the files.
    show_opts: bool,
    trackers_txt: String,
    peers_txt: String,
    ratio_txt: String,
    minutes_txt: String,
}

impl PickApp {
    /// Whether file `i` is in the list as filtered by the search.
    fn shown(&self, i: usize) -> bool {
        let q = self.search.trim().to_lowercase();
        q.is_empty() || self.list[i].0.to_lowercase().contains(&q)
    }

    fn opts_from_text(&self) -> TorrentOpts {
        let lines = |s: &str| s.lines().map(|l| l.trim().to_string()).filter(|l| !l.is_empty()).collect::<Vec<_>>();
        TorrentOpts {
            trackers: lines(&self.trackers_txt),
            peers: lines(&self.peers_txt),
            ratio: self.ratio_txt.trim().parse::<f64>().ok().filter(|r| (0.0..=100.0).contains(r)),
            seed_minutes: self.minutes_txt.trim().parse::<u64>().ok(),
        }
    }

    fn load(&mut self) {
        self.list = files(&self.id);
        let chosen = picked(&self.id);
        // First choice: files named in Settings' "Leave out files named"
        // start unticked.
        let fresh = chosen.is_none() && self.start;
        self.on = (0..self.list.len())
            .map(|i| if fresh { !excluded(&self.list[i].0) } else { chosen.as_ref().is_none_or(|c| c.contains(&i)) })
            .collect();
        self.folder = folder(&self.id);
        // Which files are missing matters for a torrent that ran before.
        // Only files that were chosen can be missing.
        self.present = if self.start {
            vec![None; self.list.len()]
        } else {
            self.list
                .iter()
                .enumerate()
                .map(|(i, (n, s))| if self.on[i] { on_disk(self.folder.as_deref(), n, *s) } else { None })
                .collect()
        };
    }

    fn save(&mut self, ctx: &egui::Context) {
        let chosen: Vec<usize> = self.on.iter().enumerate().filter(|(_, o)| **o).map(|(i, _)| i).collect();
        let all = chosen.len() == self.list.len();
        save_pick(&self.id, if all { &[] } else { &chosen });
        save_opts(&self.id, &self.opts_from_text());
        mark_asked(&self.id);
        // A start window's torrent waits for this window to close and reads
        // the choice then. Otherwise the torrent starts again with the new
        // choice: a running one at once, a finished one too (its files on
        // disk are checked and kept, missing ones fetched).
        if !self.start {
            if let Ok(id) = self.id.parse::<u64>() {
                let _ = crate::native_host::app_control(Some(id), "restart");
            }
        }
        self.close(ctx);
    }

    /// Cancel: a start window's torrent is not downloaded at all (its row
    /// goes, as after Download File Info's Cancel); otherwise nothing changes.
    fn cancel(&mut self, ctx: &egui::Context) {
        if self.start {
            mark_asked(&self.id);
            if let Some(p) = cancel_file(&self.id) {
                let _ = std::fs::write(p, b"");
            }
            if let Ok(id) = self.id.parse::<u64>() {
                let _ = crate::native_host::app_control(Some(id), "remove");
            }
        }
        self.close(ctx);
    }

    fn close(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.done = true;
        // Android: only the screen closes (this is the app's own process).
        #[cfg(target_os = "android")]
        {
            let _ = ctx;
            crate::android::close_screen();
            return;
        }
        #[allow(unreachable_code)]
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        crate::threads::go(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }
}

pub fn spawn(id: u64) {
    // Android: a screen over the list (no second program there).
    #[cfg(target_os = "android")]
    {
        crate::android::open_screen(Box::new(build(&id.to_string(), false)));
        return;
    }
    #[allow(unreachable_code)]
    crate::platform::start_work(move || {
        let _ = spawn_child(&id.to_string(), false);
    });
}

/// The window as a child process, so a starting torrent can wait for it.
pub fn spawn_child(id: &str, start: bool) -> Option<std::process::Child> {
    let exe = crate::platform::launch_path().ok()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--torrent-files").arg(id);
    if start {
        cmd.arg("--start");
    }
    cmd.spawn().ok()
}

/// The torrent has asked which files to download once already (it is not
/// asked again when it restarts, or with every start after a pause).
pub fn asked(id: &str) -> bool {
    dir().is_some_and(|d| d.join(format!("asked-{id}")).exists())
}

pub fn mark_asked(id: &str) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(format!("asked-{id}")), b"");
    }
}

/// Where the torrent's files are saved, for showing which are missing.
pub fn save_folder(id: &str, folder: &std::path::Path) {
    if let Some(d) = dir() {
        let _ = std::fs::create_dir_all(&d);
        let _ = std::fs::write(d.join(format!("folder-{id}.txt")), folder.to_string_lossy().as_bytes());
    }
}

fn folder(id: &str) -> Option<std::path::PathBuf> {
    let s = std::fs::read_to_string(dir()?.join(format!("folder-{id}.txt"))).ok()?;
    Some(std::path::PathBuf::from(s.trim()))
}

/// How many of the chosen files are not on disk (moved or deleted) for a
/// torrent that has run before: 0 when none, or when that is not known.
pub fn missing_count(id: &str) -> usize {
    // Asked on every frame a row menu is open: looked at once per 2 s.
    thread_local! {
        static SEEN: std::cell::RefCell<Option<(String, std::time::Instant, usize)>> = const { std::cell::RefCell::new(None) };
    }
    if let Some(n) = SEEN.with(|s| s.borrow().as_ref().filter(|(k, t, _)| k == id && t.elapsed().as_secs() < 2).map(|x| x.2)) {
        return n;
    }
    let n = count_missing(id);
    SEEN.with(|s| *s.borrow_mut() = Some((id.to_string(), std::time::Instant::now(), n)));
    n
}

fn count_missing(id: &str) -> usize {
    let Some(base) = folder(id) else { return 0 };
    let chosen = picked(id);
    files(id)
        .iter()
        .enumerate()
        .filter(|(i, _)| chosen.as_ref().is_none_or(|c| c.contains(i)))
        .filter(|(_, (n, s))| on_disk(Some(&base), n, *s) == Some(false))
        .count()
}

/// A file's state on disk: None while unknown (no folder yet), else
/// whether it is there whole.
fn on_disk(base: Option<&std::path::Path>, name: &str, size: u64) -> Option<bool> {
    let base = base?;
    // A one-file torrent's folder is its parent: the file sits in it.
    let p = base.join(name);
    let len = std::fs::metadata(&p).map(|m| m.len()).ok();
    Some(len.is_some_and(|l| l == size))
}

const W: f32 = 560.0;
const H: f32 = 470.0;

fn build(id: &str, start: bool) -> PickApp {
    let mut app = PickApp {
        id: id.to_string(),
        list: Vec::new(),
        on: Vec::new(),
        present: Vec::new(),
        start,
        folder: None,
        placed: false,
        last_look: 0.0,
        done: false,
        search: String::new(),
        show_opts: false,
        trackers_txt: String::new(),
        peers_txt: String::new(),
        ratio_txt: String::new(),
        minutes_txt: String::new(),
    };
    app.load();
    let o = opts(id);
    app.trackers_txt = o.trackers.join("\n");
    app.peers_txt = o.peers.join("\n");
    app.ratio_txt = o.ratio.map(|r| r.to_string()).unwrap_or_default();
    app.minutes_txt = o.seed_minutes.map(|m| m.to_string()).unwrap_or_default();
    app
}

pub fn run(id: &str, start: bool) -> eframe::Result<()> {
    let app = build(id, start);
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title(if start { "Download torrent" } else { "Torrent files" })
        .with_app_id(crate::platform::app_id())
        .with_inner_size([W, if own { H } else { H - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own)
        .with_always_on_top();
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        crate::model::APP_NAME,
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

/// A long name with its middle left out.
fn short(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max {
        return s.to_string();
    }
    let keep = max.saturating_sub(1) / 2;
    let head: String = s.chars().take(keep).collect();
    let tail: String = s.chars().skip(n - keep).collect();
    format!("{head}…{tail}")
}

impl eframe::App for PickApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {

        crate::platform::frame_cap(ctx);
        if self.done {
            return;
        }
        // In front, in the middle of the screen, once its size is known.
        if !self.placed {
            self.placed = crate::model::center_window(ctx, egui::vec2(W, H));
            if self.placed {
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                crate::platform::bring_to_front();
            }
            ctx.request_repaint();
        }
        // A start window opens before the file list is read: look for it.
        let now = ctx.input(|i| i.time);
        if self.list.is_empty() || self.folder.is_none() {
            if now - self.last_look >= 0.3 {
                self.last_look = now;
                if self.list.is_empty() {
                    self.load();
                } else {
                    self.folder = folder(&self.id);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if ctx.input(|i| i.viewport().close_requested()) {
            if self.start {
                // Closing the start window is its Cancel.
                ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
                self.cancel(ctx);
            } else {
                self.done = true;
            }
            return;
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.cancel(ctx);
            return;
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl PickApp {
    /// The Options tab: more trackers, peers to try, when to stop sharing.
    fn options(&mut self, ui: &mut egui::Ui, area: egui::Rect) {
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(area).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut child;
        let w = area.width();
        let label = |ui: &mut egui::Ui, t: &str| {
            ui.label(egui::RichText::new(t).font(reg(11.0)).color(pl().dm_dim));
        };
        label(ui, "More trackers (one per line)");
        ui.add(egui::TextEdit::multiline(&mut self.trackers_txt).desired_width(w).desired_rows(3).font(reg(11.5)).hint_text("udp://tracker.example.org:1337/announce"));
        ui.add_space(6.0);
        label(ui, "Peers to connect to (address:port, one per line)");
        ui.add(egui::TextEdit::multiline(&mut self.peers_txt).desired_width(w).desired_rows(2).font(reg(11.5)).hint_text("192.168.1.20:6881"));
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            label(ui, "After it is complete, share until ratio");
            ui.add(egui::TextEdit::singleline(&mut self.ratio_txt).desired_width(50.0).font(reg(11.5)).hint_text("Settings"));
            label(ui, "for at most");
            ui.add(egui::TextEdit::singleline(&mut self.minutes_txt).desired_width(50.0).font(reg(11.5)).hint_text("1440"));
            label(ui, "minutes");
        });
        label(ui, "Empty ratio: the one in Settings. 0: stop sharing at once. Saved with Save / Start download.");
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

        // ---- header: mark, title, close (drag to move) ----
        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(
                egui::pos2(o.x + 41.0, o.y + 20.0),
                egui::Align2::LEFT_CENTER,
                if self.start { "Download torrent" } else { "Torrent files" },
                semi(13.0),
                pl().dm_txt,
            );
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + W - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, W - 50.0, 39.0), egui::Id::new("tp-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            if title_buttons(ui, o.x + W - 4.0, o.y + 20.0, &[WinBtn::Close], "tp") == Some(WinBtn::Close) {
                self.cancel(&ctx);
                return;
            }
        }

        // ---- the torrent: its name, files and size ----
        let total: u64 = self.list.iter().map(|(_, s)| *s).sum();
        let name = self
            .folder
            .as_ref()
            .and_then(|f| f.file_name().map(|n| n.to_string_lossy().to_string()))
            .filter(|_| self.list.len() > 1)
            .or_else(|| self.list.first().map(|(n, _)| n.rsplit(['/', '\\']).next().unwrap_or(n).to_string()))
            .unwrap_or_else(|| "Reading the torrent…".to_string());
        crate::fonts::ensure_text(&ctx, &name);
        let info = at(x0, 52.0, wi, 50.0);
        dm_box(&p, info);
        let ic = egui::Rect::from_center_size(egui::pos2(info.min.x + 24.0, info.center().y), egui::Vec2::splat(18.0));
        dm_icon(&p, ic, if self.list.len() > 1 { DmIcon::Folder } else { DmIcon::Doc }, DM_ACC(), 2.0);
        p.stext(egui::pos2(info.min.x + 46.0, info.min.y + 16.0), egui::Align2::LEFT_CENTER, short(&name, 60), semi(13.0), pl().dm_txt);
        let missing = self.present.iter().filter(|p| **p == Some(false)).count();
        let sub = if self.list.is_empty() {
            "Getting the file list from the peers…".to_string()
        } else {
            let mut t = format!(
                "{} file{} · {}",
                self.list.len(),
                if self.list.len() == 1 { "" } else { "s" },
                crate::model::format_bytes(total)
            );
            if missing > 0 && self.present.iter().any(|p| *p == Some(true)) {
                t.push_str(&format!(" · {missing} not on disk"));
            }
            t
        };
        p.stext(egui::pos2(info.min.x + 46.0, info.min.y + 35.0), egui::Align2::LEFT_CENTER, sub, reg(11.0), pl().dm_dim);

        // ---- where it is saved ----
        let to_r = at(x0, 110.0, wi, 30.0);
        p.stext(egui::pos2(to_r.min.x, to_r.center().y), egui::Align2::LEFT_CENTER, "Save to", reg(11.0), pl().dm_dim);
        if let Some(f) = &self.folder {
            let text = f.to_string_lossy().to_string();
            crate::fonts::ensure_text(&ctx, &text);
            p.stext(egui::pos2(to_r.min.x + 60.0, to_r.center().y), egui::Align2::LEFT_CENTER, elide_left(&text, 70), reg(11.0), pl().dm_txt);
        }

        // ---- the files: tick the ones to download ----
        let bar = at(x0, 144.0, wi, 26.0);
        // Two tabs: the files, and this torrent's options.
        let mut tab_x = bar.min.x;
        for (label, opts_tab) in [("Files", false), ("Options", true)] {
            let w = p.layout_no_wrap(label.to_string(), semi(12.0), pl().dm_txt).size().x + 16.0;
            let r = egui::Rect::from_min_size(egui::pos2(tab_x, bar.min.y), egui::vec2(w, bar.height()));
            let b = ui.interact(r, egui::Id::new(("tp-tab", label)), egui::Sense::click());
            let on = self.show_opts == opts_tab;
            if on {
                p.rect_filled(r, DM_RAD, pl().dm_line);
            } else if b.hovered() {
                p.rect_filled(r, DM_RAD, pl().dm_hover);
            }
            if b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.stext(r.center(), egui::Align2::CENTER_CENTER, label, semi(12.0), if on { pl().dm_txt } else { pl().dm_dim });
            if b.clicked() {
                self.show_opts = opts_tab;
            }
            tab_x = r.max.x + 4.0;
        }
        if !self.show_opts && self.list.len() > 1 {
            let sr = egui::Rect::from_min_size(egui::pos2(tab_x + 6.0, bar.min.y), egui::vec2(170.0, bar.height()));
            dm_field(ui, "tp_search", sr, sr.max.x - 8.0, &mut self.search, "Find a file", false);
        }
        let mut right = bar.max.x;
        let mut links: Vec<&str> = vec!["All", "None"];
        if missing > 0 {
            links.push("Missing");
        }
        if self.show_opts {
            links.clear();
        }
        for label in links.iter().rev() {
            let w = p.layout_no_wrap(label.to_string(), reg(11.0), pl().dm_dim).size().x + 16.0;
            let r = egui::Rect::from_min_max(egui::pos2(right - w, bar.min.y + 1.0), egui::pos2(right, bar.max.y - 1.0));
            let b = ui.interact(r, egui::Id::new(("tp-link", *label)), egui::Sense::click());
            if b.hovered() {
                p.rect_filled(r, DM_RAD, pl().dm_hover);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.stext(r.center(), egui::Align2::CENTER_CENTER, *label, reg(11.0), if b.hovered() { pl().dm_txt } else { pl().dm_dim });
            if b.clicked() {
                // All / None: the files the search shows.
                let shown: Vec<bool> = (0..self.list.len()).map(|i| self.shown(i)).collect();
                match *label {
                    "All" => self.on.iter_mut().zip(&shown).filter(|(_, s)| **s).for_each(|(o, _)| *o = true),
                    "None" => self.on.iter_mut().zip(&shown).filter(|(_, s)| **s).for_each(|(o, _)| *o = false),
                    _ => {
                        for (o, p) in self.on.iter_mut().zip(&self.present) {
                            *o = *p == Some(false);
                        }
                    }
                }
            }
            right -= w + 4.0;
        }
        let list_r = at(x0, 174.0, wi, H - 174.0 - 70.0);
        dm_box(&p, list_r);
        if self.show_opts {
            self.options(ui, list_r.shrink(12.0));
        } else if self.list.is_empty() {
            let t = ctx.input(|i| i.time) as f32;
            let a = (t * 360.0) % 360.0;
            let c = list_r.center() - egui::vec2(0.0, 12.0);
            dm_arc(&p, c, 9.0, a, a + 270.0, egui::Stroke::new(2.0_f32, DM_ACC()));
            p.stext(c + egui::vec2(0.0, 26.0), egui::Align2::CENTER_CENTER, "Reading the torrent's file list…", reg(11.0), pl().dm_dim);
            ctx.request_repaint();
        } else {
            let inner = list_r.shrink2(egui::vec2(2.0, 3.0));
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let row_w = ui.available_width();
                for i in 0..self.list.len() {
                    if !self.shown(i) {
                        continue;
                    }
                    let (rect, resp) = ui.allocate_exact_size(egui::vec2(row_w, 30.0), egui::Sense::click());
                    let pp = ui.painter();
                    if resp.hovered() {
                        pp.rect_filled(rect.shrink2(egui::vec2(2.0, 1.0)), 4.0, pl().dm_hover);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.on[i] = !self.on[i];
                    }
                    let (name, size) = (&self.list[i].0, self.list[i].1);
                    crate::fonts::ensure_text(&ctx, name);
                    dm_check(pp, egui::Rect::from_min_size(egui::pos2(rect.min.x + 10.0, rect.center().y - 8.0), egui::Vec2::splat(16.0)), self.on[i]);
                    let col = if self.on[i] { pl().dm_txt } else { pl().dm_dim };
                    pp.stext(egui::pos2(rect.min.x + 36.0, rect.center().y), egui::Align2::LEFT_CENTER, short(name, 58), reg(12.0), col);
                    pp.stext(
                        egui::pos2(rect.max.x - 10.0, rect.center().y),
                        egui::Align2::RIGHT_CENTER,
                        crate::model::format_bytes(size),
                        reg(11.0),
                        pl().dm_dim,
                    );
                    if self.present.get(i).copied().flatten() == Some(false) && missing < self.list.len() {
                        pp.stext(egui::pos2(rect.max.x - 90.0, rect.center().y), egui::Align2::RIGHT_CENTER, "missing", reg(11.0), DM_YEL);
                    }
                    if i + 1 < self.list.len() {
                        pp.line_segment(
                            [egui::pos2(rect.min.x + 10.0, rect.max.y - 0.5), egui::pos2(rect.max.x - 10.0, rect.max.y - 0.5)],
                            egui::Stroke::new(1.0_f32, pl().dm_line),
                        );
                    }
                }
            });
        }

        // ---- actions ----
        let chosen: Vec<usize> = self.on.iter().enumerate().filter(|(_, o)| **o).map(|(i, _)| i).collect();
        let size: u64 = chosen.iter().map(|i| self.list[*i].1).sum();
        let act_y = H - 54.0;
        if !self.list.is_empty() {
            p.stext(
                egui::pos2(o.x + x0, o.y + act_y + 18.0),
                egui::Align2::LEFT_CENTER,
                format!("{} of {} selected · {}", chosen.len(), self.list.len(), crate::model::format_bytes(size)),
                reg(11.0),
                pl().dm_dim,
            );
        }
        let cancel_r = at(W - DM_X - 100.0, act_y, 100.0, 36.0);
        let go_w = if !self.start && missing > 0 { 190.0 } else { 150.0 };
        let go_r = egui::Rect::from_min_size(egui::pos2(cancel_r.min.x - 8.0 - go_w, cancel_r.min.y), egui::vec2(go_w, 36.0));
        let ok = !chosen.is_empty();
        let go = ui.interact(go_r, egui::Id::new("tp-go"), if ok { egui::Sense::click() } else { egui::Sense::hover() });
        let x_b = ui.interact(cancel_r, egui::Id::new("tp-cancel"), egui::Sense::click());
        if ok {
            dm_gradient(&p, go_r, DM_RAD, DM_ACC(), DM_ACC2());
            if go.hovered() {
                p.rect_filled(go_r, DM_RAD, egui::Color32::from_white_alpha(22));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else {
            p.rect_filled(go_r, DM_RAD, pl().dm_box_bd);
        }
        p.stext(
            go_r.center(),
            egui::Align2::CENTER_CENTER,
            if self.start {
                "Start download"
            } else if chosen.iter().any(|i| self.present.get(*i).copied().flatten() == Some(false)) {
                "Download missing files"
            } else {
                "Save"
            },
            semi(13.0),
            if ok { egui::Color32::WHITE } else { pl().dm_dim },
        );
        btn_flat(&p, cancel_r, x_b.hovered(), "Cancel");
        if x_b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if ok && go.clicked() {
            self.save(&ctx);
        } else if x_b.clicked() {
            self.cancel(&ctx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_match_the_patterns() {
        assert!(glob("*.txt", "readme.txt"));
        assert!(glob("*sample*", "movie.sample.mkv"));
        assert!(!glob("*.txt", "movie.mkv"));
        assert!(glob("rarbg.com.txt", "rarbg.com.txt"));
        assert!(glob("a*b*c", "axxbyyc"));
        assert!(!glob("a*b*c", "axxbyy"));
    }
}
