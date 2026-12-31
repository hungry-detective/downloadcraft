//! Download history: every finished download, kept when its row is removed
//! from the list, searchable in its own window (Tools → Download history),
//! and the warning "you downloaded this before" (the same link, or a file
//! of the same name and size, or the same contents).
//!
//! Stored as one JSON line per download in `history.jsonl` in the settings
//! folder, newest last, the newest `KEEP` kept.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "history.jsonl";
const KEEP: usize = 5000;
/// Files up to this size get a checksum (in the background) for "the same
/// contents under another name".
const HASH_UP_TO: u64 = 2 << 30;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct Entry {
    pub url: String,
    pub name: String,
    /// Where the file was saved (its full path).
    pub path: String,
    pub size: u64,
    /// When it finished (RFC 3339).
    pub at: String,
    /// SHA-256 of the contents, for files up to 2 GB.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub sha256: String,
}

impl Entry {
    /// "22 Nov 2026, 14:05", in local time.
    pub fn when(&self) -> String {
        chrono::DateTime::parse_from_rfc3339(&self.at)
            .map(|t| t.with_timezone(&chrono::Local).format("%d %b %Y, %H:%M").to_string())
            .unwrap_or_else(|_| self.at.clone())
    }
}

fn file() -> Option<PathBuf> {
    crate::model::config_dir().map(|d| d.join(FILE))
}

/// Every entry, newest first.
pub fn load() -> Vec<Entry> {
    let Some(p) = file() else { return Vec::new() };
    let text = std::fs::read_to_string(p).unwrap_or_default();
    let mut v: Vec<Entry> = text.lines().filter_map(|l| serde_json::from_str(l).ok()).collect();
    v.reverse();
    v
}

fn save_all(newest_first: &[Entry]) {
    let Some(p) = file() else { return };
    let mut text = String::new();
    for e in newest_first.iter().take(KEEP).rev() {
        if let Ok(l) = serde_json::to_string(e) {
            text.push_str(&l);
            text.push('\n');
        }
    }
    let _ = crate::model::atomic_write(&p, text.as_bytes());
}

/// Note a finished download (the checksum is worked out in the background
/// first, for files up to 2 GB). Returns at once.
pub fn record(url: &str, path: &Path, size: u64) {
    let e = Entry {
        url: url.to_string(),
        name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        path: path.to_string_lossy().into_owned(),
        size,
        at: chrono::Local::now().to_rfc3339(),
        sha256: String::new(),
    };
    let path = path.to_path_buf();
    let _ = std::thread::Builder::new().name("history".into()).spawn(move || {
        let mut e = e;
        if size > 0 && size <= HASH_UP_TO {
            e.sha256 = sha256_of(&path).unwrap_or_default();
        }
        // The same contents as a file downloaded earlier, under another
        // name or in another folder: say so (both are kept).
        if let Some(old) = same_contents_in(&load(), &e).filter(|_| crate::platform::notify_ready()) {
            let _ = notify_rust::Notification::new()
                .summary("Download Craft — the same file again")
                .body(&format!("{} has the same contents as {} ({}).", e.name, old.name, old.path))
                .show();
        }
        append(e);
    });
}

fn append(e: Entry) {
    let _guard = crate::model::fs_lock("history");
    let mut all = load();
    // The same file again (a redownload, a re-check): one entry, the newest.
    all.retain(|x| x.path != e.path);
    all.insert(0, e);
    save_all(&all);
}

fn sha256_of(path: &Path) -> Option<String> {
    use sha2::{Digest, Sha256};
    let mut f = std::fs::File::open(path).ok()?;
    let mut h = Sha256::new();
    std::io::copy(&mut f, &mut h).ok()?;
    Some(format!("{:x}", h.finalize()))
}

/// The link without what does not name the file (`#…`).
fn same_link(a: &str, b: &str) -> bool {
    let cut = |s: &str| s.split('#').next().unwrap_or(s).trim().trim_end_matches('/').to_string();
    !a.trim().is_empty() && cut(a) == cut(b)
}

/// Was this downloaded before? The same link, or a file of the same name
/// and size (when the size is known). The newest match.
pub fn find_in(all: &[Entry], url: &str, name: &str, size: Option<u64>) -> Option<Entry> {
    all.iter()
        .find(|e| {
            same_link(&e.url, url)
                || (!name.trim().is_empty()
                    && e.name.eq_ignore_ascii_case(name.trim())
                    && size.is_some_and(|s| s > 0 && s == e.size))
        })
        .cloned()
}

pub fn find(url: &str, name: &str, size: Option<u64>) -> Option<Entry> {
    find_in(&load(), url, name, size)
}

/// A finished file with the same contents as an earlier one still on disk
/// (another name or folder): that earlier one.
pub fn same_contents_in(all: &[Entry], e: &Entry) -> Option<Entry> {
    if e.sha256.is_empty() {
        return None;
    }
    all.iter().find(|x| x.sha256 == e.sha256 && x.path != e.path && Path::new(&x.path).exists()).cloned()
}

/// The words for "downloaded before" in a dialog.
pub fn before_note(e: &Entry) -> String {
    let there = if Path::new(&e.path).exists() { "" } else { " (the file is no longer there)" };
    // Its name is the file this window already shows: the date is the news
    // (with the name the line ran past the window's edge).
    format!("Downloaded before on {}{there}", e.when())
}

pub fn clear() {
    if let Some(p) = file() {
        let _ = std::fs::remove_file(p);
    }
}

/// Open the history window (a process of its own).
pub fn spawn() {
    // Android: a screen over the list (no second program there).
    #[cfg(target_os = "android")]
    {
        crate::android::open_screen(Box::new(HistoryApp { all: load(), filter: String::new(), note: String::new(), confirm_clear: false, placed: false, done: false }));
        return;
    }
    #[allow(unreachable_code)]
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--history");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }
    crate::platform::start_program(cmd, "the History window");
}

// ---------------- the window ----------------
//
// Drawn like the app's other windows (Download File Info, Torrent files):
// its own title bar, the app's fields and buttons, rows as cards whose text
// is cut to fit before the row's buttons (it ran under them).

use crate::app::pl;
use crate::dm::*;
use crate::shaped::ShapeText;

const W: f32 = 680.0;
const H: f32 = 480.0;
const ROW_H: f32 = 54.0;

struct HistoryApp {
    all: Vec<Entry>,
    filter: String,
    note: String,
    confirm_clear: bool,
    placed: bool,
    done: bool,
}

impl HistoryApp {
    fn shown(&self) -> Vec<&Entry> {
        let f = self.filter.trim().to_lowercase();
        self.all
            .iter()
            .filter(|e| f.is_empty() || e.name.to_lowercase().contains(&f) || e.url.to_lowercase().contains(&f) || e.path.to_lowercase().contains(&f))
            .collect()
    }

    fn download_again(&mut self, e: &Entry) {
        let path = Path::new(&e.path);
        let dir = path.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let mut item = crate::model::DownloadItem::new(0, e.url.clone(), e.name.clone(), dir, crate::confirm::load_prefs().connections);
        self.note = match crate::model::append_to_queue(&mut item) {
            crate::model::AppendResult::Added(id) => {
                crate::confirm::wake_ids(&[id]);
                format!("Downloading {} again.", e.name)
            }
            crate::model::AppendResult::AlreadyQueued(_) => format!("{} is already in the list.", e.name),
            crate::model::AppendResult::Error(err) => format!("Could not add it: {err}"),
        };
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

/// A small text button in the app's flat style; true when clicked.
fn text_btn(ui: &egui::Ui, p: &egui::Painter, r: egui::Rect, id: &str, label: &str, danger: bool) -> bool {
    let b = ui.interact(r, egui::Id::new(("hist-btn", id)), egui::Sense::click());
    if b.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if danger {
        let red = egui::Color32::from_rgb(0xef, 0x44, 0x44);
        p.rect_filled(r, DM_RAD, if b.hovered() { red } else { red.gamma_multiply(0.85) });
        p.stext(r.center(), egui::Align2::CENTER_CENTER, label, semi(12.0), egui::Color32::WHITE);
    } else {
        btn_flat(p, r, b.hovered(), label);
    }
    b.clicked()
}

impl eframe::App for HistoryApp {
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
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
            self.close(ctx);
            return;
        }
        for e in &self.all {
            crate::fonts::ensure_text(ctx, &e.name);
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl HistoryApp {
    fn draw(&mut self, ui: &mut egui::Ui, own: bool) {
        let ctx = ui.ctx().clone();
        let card = ui.max_rect();
        let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
        let p = ui.painter().clone();
        let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h));
        p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
        let x0 = DM_X;
        let wi = W - 2.0 * DM_X;

        // ---- title bar ----
        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(egui::pos2(o.x + 41.0, o.y + 20.0), egui::Align2::LEFT_CENTER, "Download history", semi(13.0), pl().dm_txt);
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + W - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, W - 80.0, 39.0), egui::Id::new("hist-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            match title_buttons(ui, o.x + W - 4.0, o.y + 20.0, &[WinBtn::Minimize, WinBtn::Close], "hist") {
                Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                Some(WinBtn::Close) => {
                    self.close(&ctx);
                    return;
                }
                _ => {}
            }
        }

        // ---- search, and clearing the history ----
        let row_y = 52.0;
        if self.confirm_clear {
            let keep = at(x0 + wi - 230.0, row_y, 110.0, DM_BOX_H);
            let yes = at(x0 + wi - 112.0, row_y, 112.0, DM_BOX_H);
            p.stext(egui::pos2(o.x + x0, o.y + row_y + DM_BOX_H / 2.0), egui::Align2::LEFT_CENTER, "Clear the whole history? The files themselves stay where they are.", reg(12.0), pl().dm_txt);
            if text_btn(ui, &p, keep, "keep", "Keep it", false) {
                self.confirm_clear = false;
            }
            if text_btn(ui, &p, yes, "clear", "Clear it", true) {
                clear();
                self.all.clear();
                self.confirm_clear = false;
                self.note = "History cleared (the files themselves are kept).".into();
            }
        } else {
            let search = at(x0, row_y, wi - 150.0, DM_BOX_H);
            dm_field(ui, "hist-search", search, search.max.x - 13.0, &mut self.filter, "Search by name, link or folder", false);
            let clear_r = at(x0 + wi - 140.0, row_y, 140.0, DM_BOX_H);
            if text_btn(ui, &p, clear_r, "ask-clear", "Clear history", false) {
                self.confirm_clear = true;
            }
        }

        // ---- how many, and the last thing done ----
        let rows = self.shown().into_iter().cloned().collect::<Vec<_>>();
        let total: u64 = rows.iter().map(|e| e.size).sum();
        let head_y = row_y + DM_BOX_H + 12.0;
        let count = if self.filter.trim().is_empty() {
            format!("{} finished download{} · {}", rows.len(), if rows.len() == 1 { "" } else { "s" }, crate::model::format_bytes(total))
        } else {
            format!("{} of {} match · {}", rows.len(), self.all.len(), crate::model::format_bytes(total))
        };
        p.stext(egui::pos2(o.x + x0, o.y + head_y + 8.0), egui::Align2::LEFT_CENTER, count, reg(11.0), pl().dm_dim);
        if !self.note.is_empty() {
            p.stext(egui::pos2(o.x + x0 + wi, o.y + head_y + 8.0), egui::Align2::RIGHT_CENTER, self.note.clone(), reg(11.0), DM_OK);
        }

        // ---- the list ----
        let list = at(x0, head_y + 24.0, wi, H - head_y - 24.0 - 16.0);
        dm_box(&p, list);
        if rows.is_empty() {
            let text = if self.all.is_empty() {
                "Nothing yet: finished downloads appear here, and stay when you remove them from the list."
            } else {
                "Nothing matches the search."
            };
            p.stext(list.center(), egui::Align2::CENTER_CENTER, text, reg(11.5), pl().dm_dim);
            return;
        }
        let mut again: Option<Entry> = None;
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(list.shrink2(egui::vec2(2.0, 3.0))));
        egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(&mut child, ROW_H, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let w = ui.available_width();
            for (k, e) in rows[range.clone()].iter().enumerate() {
                let (r, resp) = ui.allocate_exact_size(egui::vec2(w, ROW_H), egui::Sense::hover());
                let pp = ui.painter().clone();
                if resp.hovered() {
                    pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 5.0, pl().dm_hover);
                }
                let exists = Path::new(&e.path).exists();
                // The buttons first: the text gets what is left of the row.
                let mut bx = r.max.x - 10.0;
                let mut buttons: Vec<(DmIcon, &str, u8)> = vec![(DmIcon::Refresh, "Download again", 3), (DmIcon::Clipboard, "Copy link", 2), (DmIcon::Folder, "Open folder", 1)];
                if exists {
                    buttons.push((DmIcon::Doc, "Open the file", 0));
                }
                for (icon, tip, act) in buttons {
                    let br = egui::Rect::from_min_size(egui::pos2(bx - 30.0, r.center().y - 15.0), egui::vec2(30.0, 30.0));
                    let b = ui.interact(br, egui::Id::new(("hist-row", range.start + k, act)), egui::Sense::click()).on_hover_text(tip);
                    icon_btn(&pp, br, b.hovered(), icon, 15.0, 1.8, if b.hovered() { pl().dm_txt } else { pl().dm_dim });
                    if b.hovered() {
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if b.clicked() {
                        match act {
                            0 => crate::app::open_path(Path::new(&e.path), false),
                            1 => crate::app::open_path(Path::new(&e.path), true),
                            2 => {
                                ctx.copy_text(e.url.clone());
                                self.note = "Link copied.".into();
                            }
                            _ => again = Some(e.clone()),
                        }
                    }
                    bx -= 34.0;
                }
                let text_w = (bx - 8.0) - (r.min.x + 44.0);
                let icon_r = egui::Rect::from_center_size(egui::pos2(r.min.x + 22.0, r.center().y), egui::Vec2::splat(18.0));
                dm_icon(&pp, icon_r, DmIcon::Doc, if exists { DM_ACC() } else { pl().dm_dim }, 1.8);
                let name = elide_mid(&pp, &e.name, semi(12.5), text_w);
                pp.stext(egui::pos2(r.min.x + 44.0, r.min.y + 17.0), egui::Align2::LEFT_CENTER, name, semi(12.5), if exists { pl().dm_txt } else { pl().dm_dim });
                let folder = Path::new(&e.path).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                let meta = format!("{} · {} · {}{}", e.when(), crate::model::format_bytes(e.size), folder, if exists { "" } else { " · file removed" });
                let meta = elide_mid(&pp, &meta, reg(11.0), text_w);
                pp.stext(egui::pos2(r.min.x + 44.0, r.min.y + 36.0), egui::Align2::LEFT_CENTER, meta, reg(11.0), pl().dm_dim);
                pp.line_segment([egui::pos2(r.min.x + 10.0, r.max.y - 0.5), egui::pos2(r.max.x - 10.0, r.max.y - 0.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            }
        });
        if let Some(e) = again {
            self.download_again(&e);
        }
    }
}

/// `--history`: the history window.
pub fn run() -> eframe::Result<()> {
    let Some(_slot) = crate::model::claim_window("history") else { return Ok(()) };
    let app = HistoryApp { all: load(), filter: String::new(), note: String::new(), confirm_clear: false, placed: false, done: false };
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Download history — Download Craft")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([W, if own { H } else { H - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        "Download history",
        crate::platform::native_options_drawn_first(viewport),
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

    fn e(url: &str, name: &str, size: u64, sha: &str, path: &str) -> Entry {
        Entry { url: url.into(), name: name.into(), path: path.into(), size, at: "2026-11-22T10:00:00+06:00".into(), sha256: sha.into() }
    }

    #[test]
    fn a_download_seen_before_is_found() {
        let all = vec![e("https://a.example/film.mp4", "film.mp4", 100, "", "C:/d/film.mp4")];
        assert!(find_in(&all, "https://a.example/film.mp4#t=10", "other.mp4", None).is_some(), "same link");
        assert!(find_in(&all, "https://mirror.example/x", "FILM.mp4", Some(100)).is_some(), "same name and size");
        assert!(find_in(&all, "https://mirror.example/x", "film.mp4", Some(99)).is_none(), "another size");
        assert!(find_in(&all, "https://mirror.example/x", "film.mp4", None).is_none(), "size unknown: name alone is not enough");
        assert!(find_in(&all, "", "", None).is_none());
    }

    #[test]
    fn same_contents_under_another_name() {
        let dir = std::env::temp_dir().join(format!("dc-hist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let old = dir.join("a.bin");
        std::fs::write(&old, b"x").unwrap();
        let all = vec![e("u1", "a.bin", 1, "abc", old.to_str().unwrap())];
        let new = e("u2", "b.bin", 1, "abc", dir.join("b.bin").to_str().unwrap());
        assert_eq!(same_contents_in(&all, &new).map(|x| x.name), Some("a.bin".into()));
        let other = e("u3", "c.bin", 1, "def", dir.join("c.bin").to_str().unwrap());
        assert!(same_contents_in(&all, &other).is_none());
        let _ = std::fs::remove_dir_all(dir);
    }
}
