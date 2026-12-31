//! IDM-style standalone "Download File Info" dialog.
//!
//! Launched as a separate OS window (always on top) when the browser
//! extension captures a download:
//!   `download_craft.exe --confirm-download --url <url> [--filename ..]
//!    [--referer ..] [--cookie ..] [--mime ..]`
//!
//! Unlike the in-canvas Add modal in the main window, this pops in front of
//! whatever the user is doing — one window per captured download, like IDM.
//! It writes straight to the shared `queue.json` (+ `wake.json` for
//! Start Download), so it works even when the main app is closed.

use crate::shaped::ShapeText;
use crate::app::pl;
use crate::dm::*;
use crate::engine::{self, EngineOpts};
use crate::model::{
    atomic_write, category_of, config_dir, filename_from_url, format_bytes, is_download_url,
    DownloadItem,
};
use std::sync::mpsc::Receiver;

/// Seconds → "3:26" badge for browser-known media durations.
fn format_dur(secs: u64) -> String {
    if secs == 0 || secs >= 86400 {
        return String::new();
    }
    format!("{}:{:02}", secs / 60, secs % 60)
}

fn wake_path() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("wake.json"))
}

fn ui_path() -> Option<std::path::PathBuf> {
    config_dir().map(|p| p.join("ui.json"))
}

/// Claim (remove) our URL from the native inbox so the main window does not
/// prompt for it too. Runs at dialog open; Cancel therefore discards.
fn claim_inbox(url: &str) -> Option<crate::native_host::InboxItem> {
    let path=crate::native_host::inbox_path()?;
    let guard=crate::model::fs_lock("inbox");
    if !guard.owned() {return None;}
    claim_inbox_at(&path,url)
}
fn claim_inbox_at(path:&std::path::Path,url:&str) -> Option<crate::native_host::InboxItem> {
    let data=std::fs::read_to_string(path).ok()?;
    // Retain unreadable pending captures for recovery.
    let items:Vec<crate::native_host::InboxItem>=serde_json::from_str(&data).ok()?;
    let claimed=items.iter().find(|i|i.url==url)?.clone();
    let rest:Vec<_>=items.into_iter().filter(|i|i.url!=url).collect();
    if rest.is_empty() {std::fs::remove_file(path).ok()?;}
    else {atomic_write(path,serde_json::to_string_pretty(&rest).ok()?.as_bytes()).ok()?;}
    Some(claimed)
}

#[derive(Debug, Default)]
pub(crate) struct UiPrefs {
    pub(crate) save_dir: String,
    pub(crate) connections: usize,
    pub(crate) category_folders: bool,
    pub(crate) user_agent: String,
    pub(crate) proxy_url: String,
    pub(crate) timeout_secs: u64,
    pub(crate) rename_template: String,
    pub(crate) folder_rules: Vec<crate::model::FolderRule>,
    /// Settings -> "Remember the last folders used".
    pub(crate) remember_folders: bool,
    /// Folders used before, newest first (only kept while that is on).
    pub(crate) recent_folders: Vec<String>,
}

pub(crate) fn load_prefs() -> UiPrefs {
    let mut p = UiPrefs {
        connections: 16,
        category_folders: true,
        timeout_secs: 60,
        ..Default::default()
    };
    let v: serde_json::Value = ui_path()
        .and_then(|x| std::fs::read_to_string(x).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    if let Some(s) = v.get("save_dir").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            p.save_dir = s.to_string();
        }
    }
    if p.save_dir.is_empty() && std::env::var_os("DOWNLOAD_CRAFT_DOWNLOADS").is_some_and(|v| !v.is_empty()) {
        p.save_dir = crate::model::default_download_dir().to_string_lossy().into_owned();
    }
    if p.save_dir.is_empty() {
        p.save_dir = dirs::download_dir()
            .map(|x| x.to_string_lossy().to_string())
            .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned());
    }
    if let Some(n) = v.get("connections_default").and_then(|x| x.as_u64()) {
        p.connections = (n as usize).clamp(1, 32);
    }
    if let Some(b) = v.get("category_folders").and_then(|x| x.as_bool()) {
        p.category_folders = b;
    }
    if let Some(s) = v.get("user_agent").and_then(|x| x.as_str()) {
        p.user_agent = s.to_string();
    }
    if let Some(s) = v.get("proxy_url").and_then(|x| x.as_str()) {
        p.proxy_url = s.to_string();
    }
    if let Some(n) = v.get("timeout_secs").and_then(|x| x.as_u64()) {
        p.timeout_secs = n.clamp(5, 600);
    }
    if let Some(s) = v.get("rename_template").and_then(|x| x.as_str()) {
        if !s.trim().is_empty() {
            p.rename_template = s.to_string();
        }
    }
    if p.rename_template.trim().is_empty() {
        p.rename_template = "{name}".to_string();
    }
    if let Some(arr) = v.get("folder_rules").and_then(|x| x.as_array()) {
        let rules: Vec<crate::model::FolderRule> = arr
            .iter()
            .filter_map(|r| {
                Some(crate::model::FolderRule {
                    exts: r.get("exts")?.as_str()?.to_string(),
                    folder: r.get("folder")?.as_str()?.to_string(),
                })
            })
            .take(8)
            .collect();
        if !rules.is_empty() {
            p.folder_rules = rules;
        }
    }
    if p.folder_rules.is_empty() {
        p.folder_rules = crate::model::default_folder_rules();
    }
    p.remember_folders = v.get("remember_folders").and_then(|x| x.as_bool()).unwrap_or(false);
    if p.remember_folders {
        p.recent_folders = v
            .get("recent_folders")
            .and_then(|x| x.as_array())
            .map(|a| a.iter().filter_map(|s| s.as_str()).map(str::to_string).collect())
            .unwrap_or_default();
        // FDM-style: start where the last download went.
        if let Some(last) = p.recent_folders.iter().find(|d| std::path::Path::new(d).is_dir()) {
            p.save_dir = last.clone();
        }
    }
    p
}

/// How many folders "Remember the last folders used" keeps.
const RECENT_FOLDERS: usize = 8;

/// `dir` moved to the front of `list`, kept to RECENT_FOLDERS entries.
fn push_recent(list: &[String], dir: &str) -> Vec<String> {
    let dir = dir.trim().trim_end_matches(['\\', '/']).to_string();
    let mut out = vec![dir.clone()];
    out.extend(
        list.iter()
            .filter(|d| !d.trim_end_matches(['\\', '/']).eq_ignore_ascii_case(&dir))
            .cloned(),
    );
    out.truncate(RECENT_FOLDERS);
    out
}

/// Record the folder a download went to (only while the setting is on).
fn save_recent_folder(dir: &str) {
    if dir.trim().is_empty() {
        return;
    }
    let _guard = crate::model::fs_lock("ui-settings");
    if !_guard.owned() {
        return;
    }
    let Some(path) = ui_path() else { return };
    let mut v: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = v.as_object_mut() else { return };
    if !obj.get("remember_folders").and_then(|x| x.as_bool()).unwrap_or(false) {
        return;
    }
    let old: Vec<String> = obj
        .get("recent_folders")
        .and_then(|x| x.as_array())
        .map(|a| a.iter().filter_map(|s| s.as_str()).map(str::to_string).collect())
        .unwrap_or_default();
    obj.insert("recent_folders".to_string(), serde_json::json!(push_recent(&old, dir)));
    if let Ok(json) = serde_json::to_string_pretty(&v) {
        let _ = atomic_write(&path, json.as_bytes());
    }
}

#[cfg(test)]
mod recent_folder_tests {
    use super::push_recent;

    #[test]
    fn newest_first_without_duplicates() {
        let l = push_recent(&[], r"D:\Movies");
        let l = push_recent(&l, r"E:\Music");
        let l = push_recent(&l, r"d:\movies\");
        assert_eq!(l, vec![r"d:\movies".to_string(), r"E:\Music".to_string()]);
    }

    #[test]
    fn keeps_eight() {
        let mut l = Vec::new();
        for i in 0..12 {
            l = push_recent(&l, &format!(r"C:\f{i}"));
        }
        assert_eq!(l.len(), 8);
        assert_eq!(l[0], r"C:\f11");
    }
}

fn save_remember_category(value: bool) {
    let Some(path) = ui_path() else { return };
    let mut v: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    if let Some(obj) = v.as_object_mut() {
        obj.insert(
            "category_folders".to_string(),
            serde_json::Value::Bool(value),
        );
        if let Ok(json) = serde_json::to_string_pretty(&v) {
            let _ = atomic_write(&path, json.as_bytes());
        }
    }
}

const NOT_RUNNING: &str = "Download Craft isn't running — open it, then click Download again.";
const STARTING: &str = "Starting Download Craft…";
/// How long Download waits for the app it started before giving up.
const START_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// How long the background download waits for an app started quietly.
const APP_WARM_WAIT: std::time::Duration = std::time::Duration::from_secs(8);

/// True when the main window is already running (fresh heartbeat).
/// Replaces process-name counting (two dialogs used to look "live").
fn main_app_running() -> bool {
    crate::model::is_main_live()
}

/// Launch the main window detached (fire-and-forget).
fn launch_main_app() {
    launch_main_app_as(false);
}

/// Launch the main app straight into the tray (minimized when the tray is
/// off), as at sign-in: started when a capture opens with the app closed,
/// so the download begins inside it while this window is still up.
fn launch_main_app_quietly() {
    launch_main_app_as(true);
}

fn launch_main_app_as(quiet: bool) {
    let Ok(exe) = crate::platform::launch_path() else {
        return;
    };
    let mut cmd = std::process::Command::new(exe);
    if quiet {
        cmd.arg(crate::autostart::STARTUP_ARG);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // DETACHED_PROCESS so the GUI outlives this dialog.
        cmd.creation_flags(0x00000008);
    }
    // Its own process group on Linux/macOS: the browser tears down the
    // native host's group, which must not take the app with it.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    let _ = cmd.spawn();
}

/// The download the dialog starts while it is still open (IDM's way): by
/// the time Download is pressed, part of the file is already there.
struct PreStart {
    shared: std::sync::Arc<engine::SharedState>,
    handle: tokio::task::JoinHandle<anyhow::Result<()>>,
    /// The temporary file it downloads to.
    dest: std::path::PathBuf,
}

struct ConfirmApp {
    /// Paired devices ("Send to phone"), and the answer of one being asked.
    devices: Vec<crate::sendto::Computer>,
    send_rx: Option<Receiver<Result<String, String>>>,
    pre: Option<PreStart>,
    pre_tried: bool,
    /// The row the main app is downloading in the background for this
    /// dialog (see `prefetch_in_app`): Download shows it, Cancel drops it.
    prefetch_id: Option<u64>,
    /// The quality that background download was started with.
    prefetch_quality: String,
    /// The Quality and Audio lists are open.
    sound_open: [bool; 2],
    /// The video's picture: (its address, being fetched, ready).
    picture: Option<(String, std::sync::mpsc::Receiver<Option<egui::ColorImage>>, Option<egui::TextureHandle>)>,
    /// A YouTube video's sound languages are being read.
    sounds_reading: std::sync::Arc<std::sync::atomic::AtomicBool>,
    url: String,
    filename: String,
    category: String,
    remember_path: bool,
    save_base: String,
    description: String,
    referer: String,
    /// The page the file came from (`--page`), kept with the download.
    page_url: String,
    cookie: String,
    /// Captured request headers of this browser capture (from the inbox).
    headers: std::collections::BTreeMap<String, String>,
    /// The browser's side of the capture (method/body, headers, IP, proxy).
    browser: Option<crate::model::BrowserContext>,
    pair_url: String,
    pair_mime: String,
    /// Page/media MIME from the extension (first hint for naming when the
    /// URL carries no usable name and no probe has run yet).
    page_mime: String,
    /// Media duration in seconds from the extension (best-effort badge).
    duration_secs: u64,
    expects_audio: bool,
    quality_pref: String,
    connections: usize,
    user_agent: String,
    proxy_url: String,
    timeout_secs: u64,
    rename_template: String,
    /// Remembered folders for the path menu (empty when the setting is off).
    recent_folders: Vec<String>,
    folder_rules: Vec<crate::model::FolderRule>,
    probing: bool,
    probe_size: Option<u64>,
    /// A stream's size estimated from its bitrate and length (shown "~").
    est_size: Option<u64>,
    /// Size the browser measured in its own session (`--size`): what a
    /// refused off-session re-probe falls back to instead of "—".
    browser_size: Option<u64>,
    /// The name the dialog made up itself (no `--filename`), while the user
    /// has not changed it: a server/title name may replace exactly that.
    auto_name: Option<String>,
    /// "Download Later" queue picker, open at this point.
    queue_pick: Option<egui::Pos2>,
    /// The queue the download joins ("" = Main).
    target_queue: String,
    /// Folder and category switch as the window opened.
    dir_at_open: (String, bool),
    probe_rx: Option<Receiver<(Option<u64>, Option<String>, Option<(u64, Option<u64>)>)>>,
    rt: Option<std::sync::Arc<tokio::runtime::Runtime>>,
    /// Where the window opens: where the user last left it (issue #27).
    spot: crate::model::WindowSpot,
    show_adv: bool,
    /// The look picked in Settings → Complete window: "classic" keeps this
    /// window plain; a picture fills it (`complete_scene::paint_start`).
    look: String,
    /// The folder bar is a text box (typing or pasting a path): frames since
    /// it was clicked, 0 while it shows the path's parts.
    path_edit: u8,
    done: bool,
    /// Download was pressed while the app was closed: it was started at this
    /// moment and the download is handed over once it is live (issue #7).
    waiting_app: Option<std::time::Instant>,
    /// The app was closed when this window opened and was started quietly
    /// then: the download waits for it (briefly) instead of starting here.
    app_warming: Option<std::time::Instant>,
    exited: bool,
    notice: String,
    /// State for controls the concept does not show (dropdown + extras).
    cat_open: bool,
    /// Path field's recent-folders menu (same pattern as the category combo).
    recent_open: bool,
    win_h: f32,
    adding_cat: bool,
    new_cat: String,
    custom_cats: Vec<String>,
}

/// A quality with these choices on it, before any "@part=".
fn put_extras(base: &str, x: &engine::VideoExtras) -> String {
    let at = base.find("@part=").unwrap_or(base.len());
    format!("{}{}{}", base[..at].trim_end(), x.tokens(), &base[at..]).trim().to_string()
}

/// The name of a quality in the Quality list: "1080p60 +mkv@part=1-9" is
/// "1080p", the browser's "audio-m4a" is "m4a".
fn quality_key(pref: &str) -> String {
    let q = engine::split_part(&engine::split_extras(pref.trim()).0).0.trim().to_ascii_lowercase();
    match q.as_str() {
        "audio" | "audio-mp3" => "mp3".into(),
        "audio-m4a" => "m4a".into(),
        "audio-aac" => "aac".into(),
        "best" => String::new(),
        _ => match q.split_once('p') {
            Some((n, rest)) if n.parse::<u64>().is_ok() && rest.chars().all(|c| c.is_ascii_digit()) => format!("{n}p"),
            _ => q,
        },
    }
}

/// `pref` with another quality; its other choices and its part stay.
fn with_key(pref: &str, key: &str) -> String {
    let x = engine::split_extras(pref.trim()).1;
    let part = pref.find("@part=").map(|i| &pref[i..]).unwrap_or("");
    put_extras(&format!("{key}{part}"), &x)
}

/// The file's name for another quality: "Clip [1080p].mp4" is
/// "Clip [720p].mp4", or "Clip.mp3" when only the sound is taken.
fn name_for_quality(name: &str, key: &str) -> String {
    let (stem, ext) = match name.rsplit_once('.') {
        Some((s, e)) if (2..=4).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()) => (s, e),
        _ => (name, ""),
    };
    let sound = matches!(key, "mp3" | "m4a" | "aac");
    let was_sound = matches!(ext.to_ascii_lowercase().as_str(), "mp3" | "m4a" | "aac");
    let ext = if sound { key } else if was_sound || ext.is_empty() { "mp4" } else { ext };
    let tag = stem.strip_suffix(']').and_then(|s| s.rsplit_once(" [")).filter(|(_, q)| q.starts_with(|c: char| c.is_ascii_digit()) && q.contains('p'));
    match tag {
        Some((s, _)) if sound || key.is_empty() => format!("{s}.{ext}"),
        Some((s, _)) => format!("{s} [{key}].{ext}"),
        None => format!("{stem}.{ext}"),
    }
}

#[cfg(test)]
mod choice_tests {
    use super::*;

    #[test]
    fn another_quality_keeps_the_rest() {
        assert_eq!(quality_key("1080p60 +mkv +lang=es@part=1-9"), "1080p");
        assert_eq!(quality_key("audio-m4a"), "m4a");
        assert_eq!(quality_key(""), "");
        let q = with_key("1080p +lang=es@part=1-9", "720p");
        assert!(q.starts_with("720p") && q.contains("+lang=es") && q.ends_with("@part=1-9"), "{q}");
        assert_eq!(with_key("1080p", ""), "");
        assert_eq!(name_for_quality("Clip [1080p].mp4", "720p"), "Clip [720p].mp4");
        assert_eq!(name_for_quality("Clip [1080p60].mp4", "mp3"), "Clip.mp3");
        assert_eq!(name_for_quality("Clip.m4a", "1080p"), "Clip.mp4");
        assert_eq!(name_for_quality("Mr. Bean [HD].mp4", ""), "Mr. Bean [HD].mp4");
    }
}

/// The languages this link's sound comes in (see `youtube::sound_tracks`).
fn engine_sounds(url: &str) -> Vec<(String, String)> {
    crate::youtube::sound_tracks(url.trim())
}

const CATEGORIES: &[&str] = &[
    "Video",
    "Music",
    "Image",
    "Document",
    "Compressed",
    "Apps",
    "Other",
];

// ---------- concept geometry (tokens live in `crate::dm`) ----------
// The capture popup is the same "Add download" card as the in-canvas modal,
// so it reuses `dm`'s tokens and row offsets verbatim: 562x253 at rest, with
// the header's window controls, the size chip and the gear panel in the same
// places.
/// Advanced (gear) panel height: category + description, referer + cookie,
/// connections, remember-path. The concept draws this collapsed.
const PANEL_H: f32 = 178.0;
/// The picture look's rows (the same window size as the classic one: the
/// sky and the waiting file above, the form on glass below): boxes 28 high,
/// buttons 32.
const PIC_ROW1: f32 = 106.0;
const PIC_ROW2: f32 = 140.0;
const PIC_ROW3: f32 = 174.0;
const PIC_ACT: f32 = 211.0;
const PIC_BOX_H: f32 = 28.0;
/// The gear panel's video rows (MKV / H.264 + AAC / chapters / subtitles
/// only, then the sound's language), shown for videos.
const VIDEO_ROWS_H: f32 = 22.0 + 8.0 + 28.0 + 8.0;
/// Height of one dim note line inside the panel.
const NOTE_H: f32 = 12.0;

/// Loads Segoe UI — the family the concept asks for — plus a semibold cut for
/// its 600-weight title and primary button. Missing system fonts fall back to
/// the bundled defaults, so this is safe on any machine.
fn setup_popup_fonts(cc: &eframe::CreationContext<'_>) {
    // `true`: this whole window is the concept, so Segoe UI also becomes its
    // default proportional face.
    crate::fonts::install(cc, true);
}

/// Concept "+" square: accent fill, white plus (adds a custom category).
fn plus_square(ui: &mut egui::Ui, rect: egui::Rect, salt: u64) -> egui::Response {
    let r = ui.interact(rect, egui::Id::new(("popup-plus", salt)), egui::Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    p.rect(
        rect,
        DM_RAD,
        if r.hovered() { DM_ACC2() } else { DM_ACC() },
        egui::Stroke::NONE,
        egui::StrokeKind::Inside,
    );
    let c = rect.center();
    let st = egui::Stroke::new(2.0_f32, egui::Color32::WHITE);
    p.line_segment([egui::pos2(c.x - 6.0, c.y), egui::pos2(c.x + 6.0, c.y)], st);
    p.line_segment([egui::pos2(c.x, c.y - 6.0), egui::pos2(c.x, c.y + 6.0)], st);
    r
}

/// Floating option list anchored under `resp` — the concept's dropdown body,
/// shared by the category combo and the path field's recent folders, so both
/// menus look and behave identically.
fn options_menu(
    resp: &egui::Response,
    options: &[String],
    open: &mut bool,
    selected: &str,
) -> Option<String> {
    if options.is_empty() {
        *open = false;
        return None;
    }
    let mut picked = None;
    egui::Popup::from_response(resp)
        .open_bool(&mut *open)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(6.0)
        .frame(
            egui::Frame::new()
                .fill(pl().dm_card)
                .stroke(egui::Stroke::new(1.0_f32, pl().dm_line))
                .corner_radius(DM_RAD)
                .inner_margin(egui::Margin::symmetric(4, 4)),
        )
        .show(|ui| {
            ui.set_min_width(280.0);
            egui::ScrollArea::vertical()
                .max_height(220.0)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(0.0, 2.0);
                    let w = ui.available_width().max(272.0);
                    for o in options {
                        let (r, ir) =
                            ui.allocate_exact_size(egui::vec2(w, 24.0), egui::Sense::click());
                        if ir.hovered() {
                            ui.painter().rect_filled(r, 4.0, pl().dm_hover);
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        ui.painter().stext(
                            egui::pos2(r.left() + 8.0, r.center().y),
                            egui::Align2::LEFT_CENTER,
                            elide_left(o, 52),
                            reg(11.0),
                            if o.as_str() == selected { DM_ACC() } else { pl().dm_txt },
                        );
                        if ir.clicked() {
                            picked = Some(o.clone());
                        }
                    }
                });
        });
    if picked.is_some() {
        *open = false;
    }
    picked
}

/// The save folder as Explorer shows it, "This PC › Software (D:) › Office
/// Tools": each part goes to that folder; a click on the free space after
/// the parts (or on "This PC") turns the bar into a text box with the path
/// selected, to type or paste one (`D:\Office Tools`). Enter or a click
/// elsewhere shows the parts again. `text_r`: where the bar's buttons start.
fn path_bar(ui: &mut egui::Ui, rect: egui::Rect, text_r: f32, base: &mut String, edit: &mut u8) {
    let id = egui::Id::new("popup_dir");
    if *edit > 0 || base.trim().is_empty() {
        crate::dm::dm_field_after(ui, "popup_dir", rect, 38.0, text_r, base, "Save folder", false);
        if *edit > 0 {
            if *edit <= 2 {
                ui.memory_mut(|m| m.request_focus(id));
                if let Some(mut st) = egui::TextEdit::load_state(ui.ctx(), id) {
                    let n = base.chars().count();
                    st.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), egui::text::CCursor::new(n))));
                    st.store(ui.ctx(), id);
                }
                *edit += 1;
                ui.ctx().request_repaint();
            } else if !ui.memory(|m| m.has_focus(id)) {
                *edit = 0;
            }
        }
        return;
    }
    let p = ui.painter().clone();
    dm_box(&p, rect);
    let inner = egui::Rect::from_min_max(egui::pos2(rect.min.x + 34.0, rect.min.y), egui::pos2(text_r, rect.max.y));
    let free = ui.interact(inner, egui::Id::new("popup-dir-free"), egui::Sense::click());
    if free.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    }
    let mut go_edit = free.clicked();
    let font = reg(11.0);
    let parts = path_parts(base);
    let sep_w = 14.0;
    let pad = 5.0;
    let widths: Vec<f32> = parts.iter().map(|(l, _)| crate::shaped::width(&p, l, &font) + 2.0 * pad).collect();
    // Too long: leave out parts from the front, "…" in their place.
    let avail = inner.width() - 4.0;
    let mut first = 0;
    // "This PC" goes first, quietly (as in Explorer); past it, "…" stands
    // for what was left out.
    let total = |from: usize| -> f32 {
        let lead = if from > 1 { 18.0 + sep_w } else { 0.0 };
        lead + widths[from..].iter().sum::<f32>() + sep_w * (parts.len() - from).saturating_sub(1) as f32
    };
    while first + 1 < parts.len() && total(first) > avail {
        first += 1;
    }
    let h = rect.height() - 10.0;
    let mut x = inner.min.x;
    let cy = rect.center().y;
    let sep = |x: f32| {
        let m = egui::pos2(x + sep_w / 2.0 + 1.5, cy);
        let st = egui::Stroke::new(1.3_f32, pl().dm_dim);
        p.line_segment([m + egui::vec2(-3.0, -3.5), m], st);
        p.line_segment([m + egui::vec2(-3.0, 3.5), m], st);
    };
    if first > 1 {
        let r = egui::Rect::from_min_size(egui::pos2(x, cy - h / 2.0), egui::vec2(18.0, h));
        let b = ui.interact(r, egui::Id::new("popup-dir-more"), egui::Sense::click()).on_hover_text(base.clone());
        if b.hovered() {
            p.rect_filled(r, 4.0, pl().dm_hover2);
        }
        p.stext(r.center(), egui::Align2::CENTER_CENTER, "\u{2026}".to_string(), font.clone(), pl().dm_dim);
        go_edit |= b.clicked();
        x = r.max.x;
        sep(x);
        x += sep_w;
    }
    let last = parts.len().saturating_sub(1);
    for (i, (label, target)) in parts.iter().enumerate().skip(first) {
        let w = widths[i].min(inner.max.x - x).max(0.0);
        if w < 12.0 {
            break;
        }
        let r = egui::Rect::from_min_size(egui::pos2(x, cy - h / 2.0), egui::vec2(w, h));
        let b = ui.interact(r, egui::Id::new(("popup-dir-part", i)), egui::Sense::click());
        if b.hovered() {
            p.rect_filled(r, 4.0, pl().dm_hover2);
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let shown = if w < widths[i] { elide_mid(&p, label, font.clone(), w - 2.0 * pad) } else { label.clone() };
        crate::shaped::draw(&p, egui::pos2(r.min.x + pad, cy), egui::Align2::LEFT_CENTER, &shown, font.clone(), pl().dm_txt);
        if b.clicked() {
            if target.is_empty() {
                go_edit = true;
            } else {
                *base = target.clone();
            }
        }
        x = r.max.x;
        if i < last {
            sep(x);
            x += sep_w;
        }
    }
    if go_edit {
        *edit = 1;
        ui.ctx().request_repaint();
    }
}

/// A folder's parts for the path bar: (label, the folder it goes to). The
/// first, "This PC" (or "Computer"), has no folder: it opens typing.
fn path_parts(path: &str) -> Vec<(String, String)> {
    let path = path.trim();
    let mut out = Vec::new();
    #[cfg(windows)]
    {
        out.push(("This PC".to_string(), String::new()));
        let unc = path.starts_with("\\\\") || path.starts_with("//");
        let comps: Vec<&str> = path.split(['\\', '/']).filter(|s| !s.is_empty()).collect();
        let mut acc;
        let rest: &[&str];
        if unc && comps.len() >= 2 {
            acc = format!("\\\\{}\\{}", comps[0], comps[1]);
            out.push((format!("{} (\\\\{})", comps[1], comps[0]), acc.clone()));
            rest = &comps[2..];
        } else if let Some(d) = comps.first().filter(|d| d.len() == 2 && d.ends_with(':')) {
            acc = format!("{}\\", d.to_ascii_uppercase());
            out.push((drive_label(&acc), acc.clone()));
            rest = &comps[1..];
        } else {
            acc = String::new();
            rest = &comps[..];
        }
        for c in rest {
            if !acc.is_empty() && !acc.ends_with('\\') {
                acc.push('\\');
            }
            acc.push_str(c);
            out.push((c.to_string(), acc.clone()));
        }
    }
    #[cfg(not(windows))]
    {
        out.push(("Computer".to_string(), String::new()));
        out.push(("/".to_string(), "/".to_string()));
        let mut acc = String::new();
        for c in path.split('/').filter(|s| !s.is_empty()) {
            acc.push('/');
            acc.push_str(c);
            out.push((c.to_string(), acc.clone()));
        }
    }
    out
}

/// "Software (D:)" for `D:\`, as Explorer names a drive ("Local Disk (C:)"
/// without a label). Asked once per drive.
#[cfg(windows)]
fn drive_label(root: &str) -> String {
    use std::collections::HashMap;
    thread_local! {
        static SEEN: std::cell::RefCell<HashMap<String, String>> = std::cell::RefCell::new(HashMap::new());
    }
    if let Some(l) = SEEN.with(|m| m.borrow().get(root).cloned()) {
        return l;
    }
    let letter = root.trim_end_matches('\\');
    let wide: Vec<u16> = root.encode_utf16().chain(std::iter::once(0)).collect();
    let mut name = [0u16; 261];
    let ok = unsafe {
        windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW(
            wide.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    } != 0;
    let label = if ok {
        let n = name.iter().position(|&c| c == 0).unwrap_or(0);
        String::from_utf16_lossy(&name[..n])
    } else {
        String::new()
    };
    let shown = if label.trim().is_empty() { format!("Local Disk ({letter})") } else { format!("{} ({letter})", label.trim()) };
    SEEN.with(|m| m.borrow_mut().insert(root.to_string(), shown.clone()));
    shown
}

/// Concept dropdown: field box, current value, trailing caret, option list.
fn combo(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: &str,
    current: &str,
    options: &[String],
    open: &mut bool,
) -> Option<String> {
    let resp = ui.interact(rect, egui::Id::new(("popup-combo", id)), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let p = ui.painter();
    dm_box(p, rect);
    p.stext(
        egui::pos2(rect.left() + 13.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        elide_left(current, 26),
        reg(11.0),
        pl().dm_txt,
    );
    dm_icon(
        p,
        egui::Rect::from_center_size(
            egui::pos2(rect.right() - 16.0, rect.center().y),
            egui::Vec2::splat(11.0),
        ),
        DmIcon::Chevron,
        pl().dm_dim,
        2.0,
    );
    if resp.clicked() {
        *open = !*open;
    }
    options_menu(&resp, options, open, current)
}

/// Concept checkbox row: 16px box plus label.
fn check_row(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    id: &str,
    checked: bool,
    label: &str,
) -> egui::Response {
    let label = crate::i18n::t(label);
    let r = ui.interact(rect, egui::Id::new(("popup-check", id)), egui::Sense::click());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let box_r = egui::Rect::from_min_size(
        egui::pos2(rect.left(), rect.center().y - 8.0),
        egui::Vec2::splat(16.0),
    );
    dm_check(ui.painter(), box_r, checked);
    ui.painter().stext(
        egui::pos2(box_r.right() + 8.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        reg(11.0),
        if r.hovered() { pl().dm_txt } else { pl().dm_dim },
    );
    r
}

/// Concept slider with its drag handling on the same rect, so painting and
/// input can never disagree. Returns the new fraction when it changed.
fn slider_row(ui: &mut egui::Ui, rect: egui::Rect, id: &str, frac: f32) -> Option<f32> {
    let r = ui.interact(rect, egui::Id::new(("popup-slider", id)), egui::Sense::click_and_drag());
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let mut out = None;
    if r.dragged() || r.clicked() {
        if let Some(pos) = ui.ctx().pointer_interact_pos() {
            let f = ((pos.x - rect.left()) / rect.width().max(1.0)).clamp(0.0, 1.0);
            if (f - frac).abs() > 0.001 {
                out = Some(f);
            }
        }
    }
    let shown = out.unwrap_or(frac);
    slider(ui.painter(), rect, r.hovered(), shown, rect.left(), rect.width());
    out
}

impl ConfirmApp {
    fn effective_dir(&self) -> String {
        if self.remember_path {
            // Ordered user rules first, category fallback second (mirrors app).
            if let Some(rule) = self
                .folder_rules
                .iter()
                .find(|r| r.matches(&self.filename))
            {
                if !rule.folder.trim().is_empty() {
                    let mut p = std::path::PathBuf::from(&self.save_base);
                    p.push(rule.folder.trim());
                    return p.to_string_lossy().to_string();
                }
            }
            let mut p = std::path::PathBuf::from(&self.save_base);
            p.push(self.category.clone());
            p.to_string_lossy().to_string()
        } else {
            self.save_base.clone()
        }
    }

    /// Recent folders for the path field's caret: the shell folders first,
    /// then whatever the field currently holds (mirrors the main window).
    fn recent_dirs(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        // "Remember the last folders used": those come first, newest on top.
        for d in &self.recent_folders {
            if std::path::Path::new(d).is_dir() && !out.contains(d) {
                out.push(d.clone());
            }
        }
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
        let cur = self.save_base.trim().to_string();
        if !cur.is_empty() && !out.contains(&cur) {
            out.push(cur);
        }
        out
    }

    /// A video page or stream: the gear panel offers the video choices.
    fn video_like(&self) -> bool {
        let u = self.url.to_ascii_lowercase();
        !self.quality_pref.trim().is_empty()
            || u.contains("youtube.com/")
            || u.contains("youtu.be/")
            || engine::is_stream_manifest(&self.url, None, &self.page_mime)
            || self.pair_url.starts_with("http")
    }

    /// The gear panel's video rows; they rewrite the quality's " +word"
    /// tokens (see `engine::split_extras`).
    fn video_rows(&mut self, ui: &mut egui::Ui, cx: f32, cw: f32, cy: f32) {
        let (base, mut x) = engine::split_extras(self.quality_pref.trim());
        let before = x.clone();
        let quarter = cw / 4.0;
        for (i, (label, on)) in [
            ("MKV", &mut x.mkv),
            ("H.264 + AAC", &mut x.compat),
            ("Chapters", &mut x.chapters),
            ("Subtitles only", &mut x.subs_only),
        ]
        .into_iter()
        .enumerate()
        {
            let r = egui::Rect::from_min_size(egui::pos2(cx + i as f32 * quarter, cy), egui::vec2(quarter - 6.0, 22.0));
            let tip = match i {
                0 => "Save as MKV: keeps every codec and track",
                1 => "Most compatible: H.264 video and AAC sound, plays on every TV and phone",
                2 => "Also one file per chapter",
                _ => "Only the subtitles (.srt), no video",
            };
            if check_row(ui, r, &format!("vx{i}"), *on, label).on_hover_text(tip).clicked() {
                *on = !*on;
            }
        }
        let lrow = cy + 22.0 + 8.0;
        let p = ui.painter().clone();
        p.stext(egui::pos2(cx, lrow + 14.0), egui::Align2::LEFT_CENTER, "Sound language", reg(11.0), pl().dm_dim);
        let field = egui::Rect::from_min_size(egui::pos2(cx + 110.0, lrow), egui::vec2(120.0, 28.0));
        let tracks = engine_sounds(&self.url);
        if self.has_choices() && !tracks.is_empty() {
            // Picked in the window's own Audio box.
            p.stext(egui::pos2(field.min.x, lrow + 14.0), egui::Align2::LEFT_CENTER, "Pick it beside the file name", reg(11.0), pl().dm_dim);
            if x != before {
                self.quality_pref = put_extras(&base, &x);
            }
            return;
        }
        let mut lang = x.lang.clone();
        dm_field(ui, "popup_lang", field, field.max.x - 10.0, &mut lang, "default", false);
        x.lang = lang.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').take(12).collect();
        p.stext(
            egui::pos2(field.max.x + 10.0, lrow + 14.0),
            egui::Align2::LEFT_CENTER,
            "en, es, fr… (when the video has several)",
            reg(10.5),
            pl().dm_dim,
        );
        if x != before {
            self.quality_pref = put_extras(&base, &x);
        }
    }

    /// The row with a video's quality and sound: a YouTube video the app
    /// fetches itself.
    fn has_choices(&self) -> bool {
        !self.pair_url.starts_with("http") && engine::youtube_id(&self.url).is_some() && engine::is_youtube_page(&self.url)
    }

    /// Another quality or sound was picked: what was started and measured
    /// for the old one is dropped.
    fn choose(&mut self, quality: String) {
        self.quality_pref = quality;
        self.discard_prefetch();
        self.pre_tried = false;
        self.start_probe();
    }

    /// The quality and size, one box, in the row of the folder; where it is.
    fn quality_chip(&mut self, ui: &mut egui::Ui, corner: egui::Pos2, h: f32, bounds: egui::Rect) -> egui::Rect {
        let url = self.url.trim().to_string();
        let choices = self.has_choices();
        let known = !self.probing && self.probe_size.filter(|s| *s > 0).is_some();
        let size = self.probe_size.filter(|s| *s > 0).map(format_bytes);
        let long = (self.duration_secs > 0).then(|| format_dur(self.duration_secs));
        let offered = if choices { crate::app::qualities_of(&url, &crate::youtube::known_sides(&url)) } else { Vec::new() };
        let rows = crate::app::quality_rows(&url, &offered);
        let key = quality_key(&self.quality_pref);
        let now = offered.iter().position(|(k, _)| *k == key).unwrap_or(usize::MAX);
        let text = if choices {
            // One the browser asked for that is not in the list keeps its name.
            let name = rows.get(now).map(|r| r.name.clone()).unwrap_or_else(|| engine::quality_label(&key));
            format!("{name} \u{b7} {}", if self.probing { "\u{2026}".into() } else { size.unwrap_or_else(|| "\u{2014}".into()) })
        } else if self.probing {
            "\u{2026}".to_string()
        } else {
            match (long, size) {
                (Some(l), Some(s)) => format!("{l} \u{2022} {s}"),
                (None, Some(s)) => s,
                // Streams (HLS/DASH) have no size until assembled; the
                // duration is the useful fact, as IDM shows it.
                (Some(l), None) => match self.est_size {
                    Some(e) => format!("{l} \u{2022} ~{}", format_bytes(e)),
                    None => l,
                },
                (None, None) => "\u{2014}".to_string(),
            }
        };
        let icon = if let Some(r) = rows.get(now) { r.icon } else if self.video_like() { IC_VIDEO } else { crate::app::file_icon(crate::model::category_of(self.filename.trim())) };
        let shown = crate::dm::Chip { icon, text: &text, many: rows.len() > 1, busy: self.probing, known };
        let open = &mut self.sound_open[0];
        let chip = crate::dm::choice_chip(ui, "popup_quality", corner, h, DM_SIZE_W, &shown, open);
        let (pick, _) = crate::dm::choice_list(ui, "popup_quality", chip, &rows, [crate::app::quality_head(&url), "Sound only"], now, open, bounds);
        if let Some(i) = pick.filter(|i| *i != now) {
            let key = &offered[i].0;
            self.filename = name_for_quality(&self.filename, key);
            self.choose(with_key(&self.quality_pref, key));
        }
        chip
    }

    /// Paints the picture of a YouTube video in `tile`; false until it is
    /// here (it is fetched once).
    fn paint_picture(&mut self, ctx: &egui::Context, p: &egui::Painter, tile: egui::Rect) -> bool {
        let page = if engine::youtube_id(&self.url).is_some() { &self.url } else { &self.page_url };
        let url = match engine::youtube_id(page) {
            Some(id) => format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg"),
            None => match crate::social::known_photo_post(&self.url) {
                Some((_, thumb)) if thumb.starts_with("http") => thumb,
                _ => return false,
            },
        };
        if self.picture.as_ref().is_none_or(|x| x.0 != url) {
            let Some(rt) = self.rt.clone() else { return false };
            let (tx, rx) = std::sync::mpsc::channel();
            let (ask, page, ctx) = (url.clone(), page.clone(), ctx.clone());
            rt.spawn(async move {
                let _ = tx.send(crate::app::phone::fetch_thumb(ask, page).await);
                ctx.request_repaint();
            });
            self.picture = Some((url, rx, None));
        }
        let Some((_, rx, tex)) = self.picture.as_mut() else { return false };
        if let Ok(Some(img)) = rx.try_recv() {
            *tex = Some(ctx.load_texture("popup_picture", img, egui::TextureOptions::LINEAR));
        }
        if let Some(t) = tex {
            crate::app::phone::cover(p, t, tile);
        }
        tex.is_some()
    }

    /// The language of the sound, in the row of the file name, when the video
    /// has several; where the name's box ends.
    fn sound_chip(&mut self, ui: &mut egui::Ui, corner: egui::Pos2, h: f32, bounds: egui::Rect) -> f32 {
        let tracks = if self.has_choices() { engine_sounds(&self.url) } else { Vec::new() };
        let rows = crate::app::sound_rows(&tracks);
        if rows.len() < 2 {
            return corner.x;
        }
        let lang = engine::split_extras(self.quality_pref.trim()).1.lang;
        let on = tracks.iter().position(|t| !lang.is_empty() && t.0.eq_ignore_ascii_case(&lang)).unwrap_or(0);
        let shown = crate::dm::Chip { icon: IC_SOUND, text: &rows[on].name, many: true, busy: false, known: false };
        let open = &mut self.sound_open[1];
        let chip = crate::dm::choice_chip(ui, "popup_sound", corner, h, 0.0, &shown, open);
        let (pick, _) = crate::dm::choice_list(ui, "popup_sound", chip, &rows, ["", ""], on, open, bounds);
        if let Some(i) = pick.filter(|i| *i != on) {
            // The first is the original: nothing to ask for.
            self.choose(engine::with_sound(&self.quality_pref, if i == 0 { "" } else { &tracks[i].0 }));
        }
        chip.min.x - 8.0
    }

    /// Extra one-line facts the concept has no place for; shown under the
    /// hidden extras panel only.
    fn extra_notes(&self) -> Vec<String> {
        let mut v = Vec::new();
        if self.pair_url.starts_with("http") {
            v.push("video-only + audio — merged on completion (needs ffmpeg)".to_string());
        }
        if !self.quality_pref.trim().is_empty() {
            v.push(format!("Quality: {}", crate::engine::quality_label(self.quality_pref.trim())));
        }
        v
    }

    /// Start downloading in the background while the dialog is open, for a
    /// plain file whose size is known (not a video page, a stream or an
    /// audio/video pair: those the app assembles itself). Once only.
    fn maybe_prestart(&mut self) {
        if self.pre_tried || self.probing || self.done {
            return;
        }
        // Options → Downloads: "Start downloading immediately while
        // displaying the Download File Info dialog" turned off.
        if !crate::model::ui_pref_bool("prefetch_on", true) {
            self.pre_tried = true;
            return;
        }
        // The main app runs: the download starts there, out of sight, so
        // Download simply shows it - same connections, same progress, never
        // a second start from "Connecting...".
        if main_app_running() {
            self.prefetch_in_app();
            return;
        }
        // Started a moment ago: give it a few seconds to come up, then
        // download here as before.
        if self.app_warming.is_some_and(|t| t.elapsed() < APP_WARM_WAIT) {
            return;
        }
        let url = self.url.trim().to_string();
        let plain = is_download_url(&url)
            && self.pair_url.is_empty()
            && self.quality_pref.trim().is_empty()
            && !self.page_mime.contains("text/html")
            && !engine::is_stream_manifest(&url, None, &self.page_mime)
            && !url.contains("youtube.com")
            && !url.contains("youtu.be");
        if !plain || self.probe_size.unwrap_or(0) == 0 {
            return;
        }
        self.pre_tried = true;
        let Some(rt) = self.rt.clone() else { return };
        let name = engine::sanitize_filename(if self.filename.trim().is_empty() { "download" } else { self.filename.trim() });
        let dir = std::env::temp_dir().join("download-craft-pre").join(format!(
            "{}-{}",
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
            proxy_url: self.proxy_url.clone(),
            referer: self.referer.clone(),
            cookie: self.cookie.clone(),
            captured_headers: engine::CapturedHeaders::for_url(&url, &self.headers),
            browser: self.browser.clone(),
            allow_rename: false,
            ..Default::default()
        };
        let shared = std::sync::Arc::new(engine::SharedState::new());
        let s2 = shared.clone();
        let d2 = dest.clone();
        let conns = self.connections.max(1);
        let handle = rt.spawn(async move { engine::download(url, d2, conns, opts, s2).await });
        self.pre = Some(PreStart { shared, handle, dest });
    }

    /// Start this dialog's download in the main app as a hidden row: a plain
    /// file whose size is known, or a YouTube video (the app reads it
    /// itself). Not a web page, a stream manifest or an audio/video pair
    /// before their details are known, and not a link already in the list.
    fn prefetch_in_app(&mut self) {
        let url = self.url.trim().to_string();
        let youtube = url.contains("youtube.com") || url.contains("youtu.be");
        // A magnet or .torrent link: no HTTP probe can size it, the torrent's
        // metadata (from its peers) does, so it starts in the app at once and
        // the size shows here as soon as that metadata arrives.
        let torrent = crate::torrent::is_torrent(&url);
        let plain = is_download_url(&url)
            && self.pair_url.is_empty()
            && !self.page_mime.contains("text/html")
            && !engine::is_stream_manifest(&url, None, &self.page_mime)
            && self.probe_size.unwrap_or(0) > 0;
        if !(plain || torrent || (youtube && is_download_url(&url))) {
            return;
        }
        self.pre_tried = true;
        let mut item = self.build_item();
        item.prefetch = true;
        if let crate::model::AppendResult::Added(id) = crate::model::append_to_queue(&mut item) {
            request_start(&[id]);
            self.prefetch_quality = item.quality_pref.clone();
            self.prefetch_id = Some(id);
        }
    }

    /// The dialog closed without Download: the background download goes,
    /// with whatever it wrote.
    fn discard_prefetch(&mut self) {
        if let Some(id) = self.prefetch_id.take() {
            crate::model::send_app_cmd(serde_json::json!({ "id": id, "action": "discard" }));
        }
    }

    /// The name the file will really get when one of its name is already
    /// in the folder (checked when the name or folder changes, not every
    /// frame).
    fn name_taken_as(&self) -> Option<String> {
        thread_local! {
            static LAST: std::cell::RefCell<(String, Option<String>)> = const { std::cell::RefCell::new((String::new(), None)) };
        }
        let name = engine::sanitize_filename(self.filename.trim());
        if self.filename.trim().is_empty() {
            return None;
        }
        let dest = std::path::Path::new(&self.effective_dir()).join(&name);
        let key = dest.to_string_lossy().to_string();
        LAST.with(|l| {
            let mut l = l.borrow_mut();
            if l.0 != key {
                let free = crate::model::conflict_free_dest(&dest);
                l.1 = (free != dest).then(|| free.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                l.0 = key;
            }
            l.1.clone()
        })
    }

    /// Download it on a paired device instead: the window closes once that
    /// device has it, or says why it could not.
    fn send_to(&mut self, to: crate::sendto::Computer) {
        if self.send_rx.is_some() {
            return;
        }
        let item = self.build_item();
        self.notice = format!("Sending to {}…", to.name);
        let (tx, rx) = std::sync::mpsc::channel();
        self.send_rx = Some(rx);
        crate::threads::go(move || {
            let r = crate::sendto::send_captured(&item, &to);
            let _ = tx.send(r.map(|_| to.name.clone()).map_err(|e| format!("Could not send to {}: {e:#}", to.name)));
        });
    }

    /// What was picked here is kept: the category switch (when it was turned),
    /// and the folder, which becomes an offer after three times.
    fn keep_choice(&self) {
        let (dir, by_category) = &self.dir_at_open;
        if self.remember_path != *by_category {
            save_remember_category(self.remember_path);
        }
        let own = !self.remember_path && !crate::model::same_folder(dir, &self.save_base);
        let page = if self.page_url.is_empty() { &self.referer } else { &self.page_url };
        if let Some(o) = crate::places::chose(&self.url, page, &self.save_base, own, &self.quality_pref) {
            crate::model::send_app_cmd(serde_json::json!({ "id": 0, "action": "place", "site": o.site }));
        }
    }

    /// The row this dialog describes (name, folder, links and session).
    fn build_item(&self) -> DownloadItem {
        let filename = if self.filename.trim().is_empty() { filename_from_url(&self.url) } else { self.filename.clone() };
        let mut item = DownloadItem::new(
            0, // id assigned atomically under the queue lock
            self.url.trim().to_string(),
            engine::sanitize_filename(filename.trim()),
            self.effective_dir(),
            self.connections,
        );
        item.referer = self.referer.clone();
        item.page_url = self.page_url.clone();
        item.cookie = self.cookie.clone();
        item.extra_headers = self.headers.clone();
        item.browser = self.browser.clone();
        item.description = self.description.trim().to_string();
        item.total_bytes = self.probe_size.filter(|s| *s > 0);
        if self.pair_url.starts_with("http") {
            item.pair_url = self.pair_url.clone();
            item.pair_mime = self.pair_mime.clone();
        }
        item.quality_pref = self.quality_pref.trim().to_string();
        item.queue = self.target_queue.clone();
        item.duration_secs = self.duration_secs;
        item.expects_audio = self.expects_audio;
        item
    }

    /// Stop the background download. `keep_as`: continue it as this file
    /// (its data is moved there; a file that already finished is moved
    /// whole and the return says so). Without it everything is deleted.
    fn stop_prestart(&mut self, keep_as: Option<&std::path::Path>) -> bool {
        let Some(pre) = self.pre.take() else { return false };
        // Continuing it: let it write its journal first (returns as soon as
        // it ends, usually well under a second), so the app resumes at the
        // same byte instead of from 0. Discarding it: no need to wait long.
        let wait = if keep_as.is_some() { 3000 } else { 250 };
        engine::stop_for_handover(&pre.shared, &pre.handle, std::time::Duration::from_millis(wait));
        let finished =
            pre.handle.is_finished() && !engine::has_partial(&pre.dest) && pre.dest.is_file();
        let mut whole = false;
        if let Some(to) = keep_as {
            if finished && !to.exists() {
                if let Some(dir) = to.parent() {
                    let _ = std::fs::create_dir_all(dir);
                }
                whole = std::fs::rename(&pre.dest, to).is_ok()
                    || (std::fs::copy(&pre.dest, to).is_ok() && std::fs::remove_file(&pre.dest).is_ok());
            } else if !finished {
                engine::move_partial(&pre.dest, to);
            }
        }
        engine::remove_partial(&pre.dest);
        if let Some(dir) = pre.dest.parent() {
            let _ = std::fs::remove_dir_all(dir);
        }
        whole
    }

    fn start_probe(&mut self) {
        if !is_download_url(&self.url) {
            return;
        }
        let Some(rt) = self.rt.clone() else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.probe_rx = Some(rx);
        self.probing = true;
        self.probe_size = None;
        self.est_size = None;
        let url = self.url.clone();
        let referer = self.referer.clone();
        // Quality choice feeds the page resolve so the dialog measures the
        // chosen stream's size, not just the page's (IDM shows size upfront).
        let quality_pref = self.quality_pref.trim().to_string();
        // Bare URL guess to correct with the MIME type when the server
        // sends no disposition (P1: `download_123.bin` + video/mp4).
        let guess_name = self.filename.clone();
        let page_mime = self.page_mime.clone();
        // The browser handed over the picture and, apart, its sound (a
        // Facebook 1080p video): the size shown is both, as the file will be
        // (the picture alone read 166.74 MB for a 173.58 MB file).
        let pair_url = Some(self.pair_url.clone()).filter(|p| p.starts_with("http"));
        let opts = EngineOpts {
            user_agent: if self.user_agent.trim().is_empty() {
                format!("download_craft/{}", crate::model::APP_VERSION)
            } else {
                self.user_agent.clone()
            },
            timeout_secs: self.timeout_secs,
            proxy_url: self.proxy_url.clone(),
            referer,
            // The browser session claimed from the inbox: without it a
            // login-gated file probes as 403 or as the login page's size.
            cookie: self.cookie.clone(),
            quality_pref,
            captured_headers: engine::CapturedHeaders::for_url(&url, &self.headers),
            browser: self.browser.clone(),
            ..Default::default()
        };
        rt.spawn(async move {
            let out = match opts.build_client() {
                Ok(client) => {
                    let (mut total, _, ctype, mut disp) =
                        engine::probe(&client, &opts, &url).await;
                    // A playlist's length is its text, not the video: show
                    // the duration instead (as IDM does for streams).
                    let mut facts = None;
                    if let (Some(v), Some(pair)) = (total, pair_url.as_deref()) {
                        let (ta, _, _, _) = engine::probe(&client, &opts, pair).await;
                        total = ta.map(|a| v + a).or(Some(v));
                    }
                    if engine::is_stream_manifest(&url, ctype.as_deref(), &page_mime) {
                        total = None;
                        // Its length (and a size estimate) from the playlist.
                        facts = engine::stream_facts(&client, &opts, &url).await;
                    }
                    // A YouTube video: the app's own reader names the size
                    // (from the links themselves) and the title, without
                    // the pre-roll wait a download needs. The watch page's
                    // own length is never the video's: a link pasted by hand
                    // (no title from the browser) kept `download_….bin`
                    // because that page size stopped the reader from running.
                    let on_youtube = url::Url::parse(&url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).is_some_and(|h| {
                        h == "youtu.be" || h == "youtube.com" || h.ends_with(".youtube.com")
                    });
                    if on_youtube
                        && crate::engine::youtube_id(&url).is_some()
                        && !ctype.as_deref().is_some_and(|c| c.starts_with("video/") || c.starts_with("audio/"))
                    {
                        total = None;
                    }
                    if total.is_none() && crate::engine::youtube_id(&url).is_some()
                        && crate::youtube::own_reader_allowed(&opts)
                    {
                        if let Ok((size, title)) = crate::youtube::peek(&client, &opts, &url).await {
                            total = size;
                            if disp.as_deref().map_or(true, engine::weak_capture_name) {
                                disp = Some(engine::title_filename(
                                    &title,
                                    Some(std::path::Path::new(&guess_name)),
                                ));
                            }
                        }
                    }
                    // A post on Facebook, Instagram, TikTok or X pasted or sent
                    // as its page: its own title and size.
                    let post = engine::is_post_link(&url) && !ctype.as_deref().is_some_and(|c| c.starts_with("video/") || c.starts_with("audio/"));
                    if post {
                        total = None;
                        if let Some(f) = engine::post_facts(&client, &opts, &url, |_| {}).await {
                            total = f.size;
                            let name = f.file_name(&opts.quality_pref);
                            if !name.is_empty() && disp.as_deref().map_or(true, engine::weak_capture_name) {
                                disp = Some(name);
                            }
                        }
                    }
                    let is_page = ctype
                        .as_deref()
                        .map(|c| c.contains("text/html"))
                        .unwrap_or(false)
                        || url.contains("youtube.com")
                        || url.contains("youtu.be");
                    if total.is_none() && is_page && !post {
                        let shared =
                            std::sync::Arc::new(engine::SharedState::new());
                        if let Some(hit) =
                            engine::resolve_media(&client, &opts, &url, &shared).await
                        {
                            let (t2, _, _, _) =
                                engine::probe(&client, &opts, &hit.url).await;
                            if total.is_none() {
                                total = t2;
                            }
                            if let Some(pair) = hit.pair_url.filter(|p| p.starts_with("http")) {
                                let (ta, _, _, _) =
                                    engine::probe(&client, &opts, &pair).await;
                                if let (Some(a), Some(b)) = (total, ta) {
                                    total = Some(a.saturating_add(b));
                                } else {
                                    total = total.or(ta);
                                }
                            }
                            if !hit.title.trim().is_empty()
                                && disp.as_deref().map_or(true, engine::weak_capture_name)
                            {
                                disp = Some(engine::title_filename(
                                    &hit.title,
                                    Some(std::path::Path::new(&guess_name)),
                                ));
                            }
                        }
                    }
                    if disp.is_none()
                        && crate::model::is_fallback_filename(&guess_name)
                    {
                        // No disposition and no media title: at least fix the
                        // extension — probed MIME first, extension hint when
                        // the probe itself was refused off-session.
                        let ext = ctype
                            .as_deref()
                            .and_then(crate::model::ext_for_mime)
                            .or_else(|| crate::model::ext_for_mime(&page_mime));
                        if let Some(ext) = ext {
                            disp = Some(guess_name.trim_end_matches(".bin").to_string() + ext);
                        }
                    }
                    (total, disp, facts)
                }
                Err(_) => (None, None, None),
            };
            let _ = tx.send(out);
        });
    }

    /// Queue the download. `start` = also wake the main app to begin it now
    /// (IDM "Start Download") vs merely queueing ("Download Later").
    fn commit(&mut self, start: bool) {
        // Download needs the main app, which owns the engine. When it is not
        // running, start it and queue nothing until it answers: a
        // queued-and-woken row used to sit silently and then start, with
        // every other one like it, the next time the app opened. `update`
        // commits once the app's heartbeat is live, or says it did not come.
        if start && !main_app_running() {
            if self.waiting_app.is_none() {
                self.waiting_app = Some(std::time::Instant::now());
                self.notice = crate::i18n::t(STARTING).to_string();
                // Already on its way (started quietly at open): a second
                // launch would only bring its window up.
                if !self.app_warming.is_some_and(|t| t.elapsed() < START_WAIT) {
                    crate::threads::go(launch_main_app);
                }
            }
            return;
        }
        self.waiting_app = None;
        if self.filename.trim().is_empty() {
            self.filename = filename_from_url(&self.url);
        }
        // Another quality or sound was picked since it started: begin anew.
        if self.prefetch_id.is_some() && self.prefetch_quality != self.quality_pref.trim() {
            self.discard_prefetch();
        }
        if let Some(id) = self.prefetch_id {
            let sent = crate::model::send_app_cmd(serde_json::json!({
                "id": id,
                "action": "adopt",
                "start": start,
                "filename": engine::sanitize_filename(self.filename.trim()),
                "dir": self.effective_dir(),
                "description": self.description.trim(),
            }));
            if sent {
                self.prefetch_id = None;
                self.keep_choice();
                save_recent_folder(&self.save_base);
                if start {
                    open_progress_now(id);
                }
                self.done = true;
                return;
            }
            // Could not reach the app: drop it and queue the usual way.
            self.discard_prefetch();
        }
        let mut item = DownloadItem::new(
            0, // id assigned atomically under the queue lock below
            self.url.trim().to_string(),
            engine::sanitize_filename(self.filename.trim()),
            self.effective_dir(),
            self.connections,
        );
        item.own_dir = true;
        item.referer = self.referer.clone();
        item.page_url = self.page_url.clone();
        item.cookie = self.cookie.clone();
        item.extra_headers = self.headers.clone();
        item.browser = self.browser.clone();
        item.description = self.description.trim().to_string();
        // Browser-measured size (extension HEAD/Range in the real session):
        // keep it so the engine and progress UI know the total even when a
        // server-side re-probe would 403 off-session.
        item.total_bytes = self.probe_size.filter(|s| *s > 0);
        if self.pair_url.starts_with("http") {
            item.pair_url = self.pair_url.clone();
            item.pair_mime = self.pair_mime.clone();
        }
        item.quality_pref = self.quality_pref.trim().to_string();
        item.duration_secs = self.duration_secs;
        item.expects_audio = self.expects_audio;
        // What the dialog already downloaded continues as this file. If it
        // finished meanwhile, the file is listed as finished.
        if self.pre.is_some() && !item.dest_path().exists() && !engine::has_partial(&item.dest_path()) {
            let dest = item.dest_path();
            // The progress window opens at what is already here, not at 0.
            item.downloaded_bytes = self.pre.as_ref().map_or(0, |p| p.shared.downloaded.load(std::sync::atomic::Ordering::SeqCst));
            if self.stop_prestart(Some(&dest)) {
                let len = std::fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                item.total_bytes = Some(len);
                item.downloaded_bytes = len;
                let _ = crate::model::record_finished(&mut item);
                self.keep_choice();
                save_recent_folder(&self.save_base);
                self.done = true;
                return;
            }
        } else {
            self.stop_prestart(None);
        }
        let id = match crate::model::append_to_queue(&mut item) {
            crate::model::AppendResult::Added(id) => {
                self.keep_choice();
                save_recent_folder(&self.save_base);
                id
            }
            crate::model::AppendResult::AlreadyQueued(id) => {
                // Not an error. The URL is already in the list; if the user
                // asked to start it we wake that row, so this is never a dead
                // end. Stay open so the notice is actually read. The notice
                // names what really happens to the row.
                use crate::model::Status;
                self.notice = match crate::model::queued_status(id) {
                    Some(Status::Completed) => format!("Already downloaded (#{id}) — see Finished."),
                    Some(Status::Downloading) => format!("Already downloading (#{id})."),
                    // Download on a row that is waiting: start it and get out of
                    // the way, like any other Download (the progress window
                    // takes over). Only the cases with nothing to start stay
                    // open to explain themselves.
                    _ if start => {
                        self.wake_targets(&[id]);
                        open_progress_now(id);
                        self.done = true;
                        return;
                    }
                    _ => format!("Already in the queue (#{id})."),
                };
                return;
            }
            crate::model::AppendResult::Error(e) => {
                // Never close on a failed write: closing with a stale message
                // is exactly what made this look like "already in queue".
                self.notice = format!("Could not update the queue: {e}");
                return;
            }
        };
        save_remember_category(self.remember_path);
                save_recent_folder(&self.save_base);
        if start {
            self.wake_targets(&[id]);
            open_progress_now(id);
        }
        self.done = true;
    }

    fn wake_targets(&self, targets: &[u64]) {
        wake_ids(targets);
    }
}

/// Open download `id`'s progress window now, as Download is pressed: the
/// main app opens it only after it has picked up the request, and a new
/// window process needs about a second to start, so nothing was on screen
/// for 1.5-2 s. The app's own open later finds it open (one window per
/// download). Not when progress windows are switched off in Settings.
fn open_progress_now(id: u64) {
    if !crate::model::ui_pref_bool("progress_windows", true) {
        return;
    }
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--progress").arg(id.to_string());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x00000008);
    }
    let _ = cmd.spawn();
}

/// The total the main app has for a running download (`progress.json`).
fn prefetch_total(id: u64) -> Option<u64> {
    let p = crate::model::config_dir()?.join("progress.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
    v.get("items")?.get(id.to_string())?.get("total")?.as_u64().filter(|t| *t > 0)
}

/// Ask the main app to start these ids (consumed on its next poll, or at
/// startup when we launch it below).
pub(crate) fn wake_ids(targets: &[u64]) {
    request_start(targets);
    // tasklist + cold-start spawn can take seconds (debug builds
    // especially) — never block the dialog on it; close at once.
    crate::threads::go(|| {
        if !main_app_running() {
            launch_main_app();
        }
    });
}

/// Write the start request only (`wake.json`), without starting the main
/// window: for the remote control, whose server is the running window's or
/// the window-less server mode's, and either reads the request itself.
pub(crate) fn request_start(targets: &[u64]) {
    if let Some(p) = wake_path() {
        let _guard = crate::model::fs_lock("wake");
        if !_guard.owned() { return; }
        let mut ids: Vec<u64> = std::fs::read_to_string(&p)
            .ok()
            .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
            .and_then(|v| v.get("start").cloned())
            .and_then(|v| serde_json::from_value::<Vec<u64>>(v).ok())
            .unwrap_or_default();
        for id in targets {
            if !ids.contains(id) {
                ids.push(*id);
            }
        }
        if let Ok(json) =
            serde_json::to_string_pretty(&serde_json::json!({ "start": ids }))
        {
            let _ = atomic_write(&p, json.as_bytes());
        }
    }
}

/// Entry point for `--confirm-download`. Never returns normally
/// (runs the dialog window until it closes).
/// The header height hidden under Windows' own caption (see `want_h`).
fn os_hdr() -> f32 {
    if crate::platform::system_title_bar() { 40.0 } else { 0.0 }
}

pub fn run() -> eframe::Result<()> {
    // Index-iterated flag parsing: a VALUE that looks like a flag (e.g. a
    // `Content-Disposition` filename of `--referer`) must not shift parsing.
    // Only the token immediately following a known flag is consumed.
    const KNOWN: &[&str] = &[
        "--url",
        "--filename",
        "--referer",
        "--page",
        "--cookie",
        "--mime",
        "--size",
        "--pair-url",
        "--pair-mime",
        "--quality",
        "--dur",
    ];
    let args: Vec<String> = std::env::args().collect();
    let mut map: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
    let mut i = 0;
    while i < args.len() {
        if let Some(flag) = KNOWN.iter().find(|k| **k == args[i].as_str()) {
            if i + 1 < args.len() {
                map.insert(*flag, args[i + 1].clone());
                i += 2;
                continue;
            }
        }
        i += 1;
    }
    let mut get = |name: &str| -> Option<String> { map.remove(name) };
    let url = get("--url").unwrap_or_default();
    if !is_download_url(&url) {
        eprintln!("--confirm-download needs --url <http(s)://...>");
        std::process::exit(2);
    }
    let page_mime = get("--mime").filter(|s| !s.trim().is_empty()).unwrap_or_default();
    // `get` consumes the flag, so read it once.
    let caller_name = get("--filename").filter(|f| !f.trim().is_empty());
    let named_by_caller = caller_name.is_some();
    let filename = caller_name.unwrap_or_else(|| {
        crate::model::filename_from_url_with_mime(&url, Some(page_mime.as_str()))
    });
    let referer = get("--referer").unwrap_or_default();
    let page_url = get("--page").filter(|p| p.starts_with("http")).unwrap_or_default();
    let mut cookie = get("--cookie").unwrap_or_default();
    let pair_url = get("--pair-url").filter(|s| s.starts_with("http")).unwrap_or_default();
    let pair_mime = get("--pair-mime").unwrap_or_default();
    let quality_pref = get("--quality").filter(|s| !s.trim().is_empty()).unwrap_or_default();
    // Browser-measured size (menu HEAD/Range): trust it, skip probing.
    let known_size: Option<u64> = get("--size")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|s| *s > 0)
        // An older extension sends a playlist's text length as its size.
        .filter(|_| !engine::is_stream_manifest(&url, None, &page_mime));
    // Browser-known media duration in seconds (best-effort badge).
    let duration_secs: u64 = get("--dur")
        .and_then(|s| s.parse::<u64>().ok())
        .filter(|s| *s > 0 && *s < 86400)
        // A page of stories gives the length of another one: the link knows.
        .map(|s| engine::link_duration(&url).unwrap_or(s))
        .unwrap_or(0);

    // Claim the inbox entry first so the main window won't prompt too.
    let mut headers = std::collections::BTreeMap::new();
    let mut browser = None;
    if let Some(item)=claim_inbox(url.trim()) {
        browser = item.browser.clone();
        // The native host leaves credentials in the private inbox, not the
        // process command line where other local users can inspect them.
        if cookie.is_empty() {cookie=item.cookie.unwrap_or_default();}
        headers = item.headers.unwrap_or_default();
    }

    let prefs = load_prefs();
    let category = category_of(&filename).to_string();
    // A row that is still usable (queued/downloading/paused, or finished with
    // its file present) is reported up front. A dead row (failed, or finished
    // with the file gone) is refreshed by the capture instead, so the buttons
    // never dead-end on a stale "already in queue".
    let initial_notice = match crate::model::queued_entry(url.trim(), &quality_pref) {
        Some((id, false)) => format!("Already in the queue (#{id})."),
        // Downloaded before (the history keeps it after the row is gone).
        _ => crate::history::find(url.trim(), &engine::sanitize_filename(&filename), known_size)
            .map(|e| crate::history::before_note(&e))
            .unwrap_or_default(),
    };

    let rt = std::sync::Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let start_name = crate::model::apply_rename_template(&prefs.rename_template, &engine::sanitize_filename(&filename), url.trim());
    let mut app = ConfirmApp {
        devices: crate::sendto::computers(),
        send_rx: None,
        auto_name: (!named_by_caller).then(|| start_name.clone()),
        browser_size: known_size,
        url: url.trim().to_string(),
        filename: start_name,
        category,
        remember_path: prefs.category_folders,
        save_base: prefs.save_dir,
        description: String::new(),
        referer,
        page_url,
        cookie,
        headers,
        browser,
        pair_url,
        pair_mime,
        page_mime,
        duration_secs,
        expects_audio: args.iter().any(|s| s == "--expect-audio"),
        quality_pref,
        connections: prefs.connections,
        user_agent: prefs.user_agent,
        proxy_url: prefs.proxy_url,
        timeout_secs: prefs.timeout_secs,
        rename_template: prefs.rename_template,
        folder_rules: prefs.folder_rules,
        recent_folders: if prefs.remember_folders { prefs.recent_folders } else { Vec::new() },
        pre: None,
        pre_tried: false,
        prefetch_id: None,
        prefetch_quality: String::new(),
        // For checks: DOWNLOAD_CRAFT_OPEN_ALL=1 or 2 opens one.
        picture: None,
        sound_open: [1, 2].map(|n| std::env::var("DOWNLOAD_CRAFT_OPEN_ALL").is_ok_and(|v| v == n.to_string())),
        sounds_reading: Default::default(),
        probing: false,
        probe_size: known_size,
        est_size: None,
        probe_rx: None,
        rt: Some(rt.clone()),
        spot: crate::model::WindowSpot::new("pos_file_info"),
        show_adv: false,
        look: crate::complete_scene::current(),
        path_edit: 0,
        done: false,
        waiting_app: None,
        app_warming: None,
        exited: false,
        notice: initial_notice,
        cat_open: false,
        recent_open: false,
        win_h: 0.0,
        adding_cat: false,
        new_cat: String::new(),
        custom_cats: Vec::new(),
        queue_pick: None,
        target_queue: String::new(),
        dir_at_open: Default::default(),
    };
    // The site's own folder and quality (Settings → Site rules).
    if let Some(r) = crate::places::rule(&app.url, if app.page_url.is_empty() { &app.referer } else { &app.page_url }) {
        if !r.folder.trim().is_empty() {
            app.save_base = r.folder.trim().to_string();
            app.remember_path = false;
        }
        if app.quality_pref.is_empty() && !r.quality.is_empty() && crate::app::has_qualities(&app.url) {
            app.quality_pref = r.quality;
        }
    }
    app.dir_at_open = (app.save_base.clone(), app.remember_path);
    // Prefill filename from server when the extension sent none useful.
    // A browser-known size skips probing entirely (server re-probes of
    // media URLs often 403 off-session).
    if known_size.is_none() {
        app.start_probe();
    } else if engine::youtube_id(&app.url).is_some() && engine::is_youtube_page(&app.url) {
        // Only the languages its sound comes in are left to read.
        let (url, reading) = (app.url.clone(), app.sounds_reading.clone());
        reading.store(true, std::sync::atomic::Ordering::SeqCst);
        let opts = EngineOpts { proxy_url: app.proxy_url.clone(), timeout_secs: app.timeout_secs, ..Default::default() };
        rt.spawn(async move {
            if let Ok(client) = opts.build_client() {
                let _ = tokio::time::timeout(std::time::Duration::from_secs(20), crate::youtube::video_facts(&client, &url)).await;
            }
            reading.store(false, std::sync::atomic::Ordering::SeqCst);
        });
    }
    let _rt_keepalive = rt;

    // Options -> Downloads: "Show start download dialog" off. The capture
    // is added without this window: the server's name is waited for a few
    // seconds, then it starts (or only joins the queue when "Do not start
    // downloading, only add files to the queue" is ticked). Whatever cannot
    // be done that way (the app does not come up, the queue cannot be
    // written) still opens the window to say so.
    if !crate::model::ui_pref_bool("show_start_dialog", true) {
        if let Some(rx) = app.probe_rx.take() {
            if let Ok((sz, nm, _)) = rx.recv_timeout(std::time::Duration::from_secs(6)) {
                app.probe_size = sz.or(app.browser_size);
                if let Some(n) = nm {
                    if app.auto_name.as_deref() == Some(app.filename.as_str()) || crate::model::is_fallback_filename(&app.filename) {
                        app.filename = crate::model::apply_rename_template(&app.rename_template, &n, &app.url);
                    }
                }
            }
        }
        let start = !crate::model::ui_pref_bool("start_dialog_queue_only", false);
        if start && !main_app_running() {
            crate::threads::go(launch_main_app);
            let t0 = std::time::Instant::now();
            while !main_app_running() && t0.elapsed() < START_WAIT {
                std::thread::sleep(std::time::Duration::from_millis(300));
            }
        }
        app.commit(start);
        if app.done {
            std::process::exit(0);
        }
    }

    // The app is closed: start it now, into the tray, so the download runs
    // in it from the start and Download only shows it (no second start from
    // "Connecting..." after the click). IDM's app is simply always running.
    if !main_app_running() {
        app.app_warming = Some(std::time::Instant::now());
        app.notice = crate::i18n::t(STARTING).to_string();
        crate::threads::go(launch_main_app_quietly);
    }

    // A torrent has its own start window (its files, Start download), which
    // opens as it starts: this one is skipped. It goes to the app at once,
    // into the usual folder; only when the app does not come up, or the
    // link is already in the list, does this window show after all.
    if crate::torrent::is_torrent(app.url.trim()) {
        let until = std::time::Instant::now() + START_WAIT;
        while !main_app_running() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(300));
        }
        if main_app_running() {
            app.app_warming = None;
            app.notice.clear();
            app.commit(true);
            if app.done {
                return Ok(());
            }
        }
    }

    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Add download")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([DM_W, DM_H - os_hdr()])
        .with_resizable(false)
        .with_decorations(crate::platform::system_title_bar())
        .with_transparent(!crate::platform::system_title_bar())
        .with_always_on_top();
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        "Add download",
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            setup_popup_fonts(cc);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for ConfirmApp {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        crate::platform::test_mouse(ctx, raw);
    }

    /// The window is transparent and frameless: the concept's rounded card is
    /// painted by hand, so the surface behind it must stay clear.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    /// Same bulletproofing as the progress window: Close can no-op, so back
    /// it with a delayed exit once the dialog is done.
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        if let Some(at) = self.queue_pick {
            match crate::links::queue_picker(ctx, "confirm", at, &crate::model::queue_names()) {
                crate::links::QueuePick::Picked(q) => {
                    self.queue_pick = None;
                    self.target_queue = q;
                    self.commit(false);
                }
                crate::links::QueuePick::Closed => self.queue_pick = None,
                crate::links::QueuePick::Open => {}
            }
        }
        // The size the app's background download has found (a torrent's,
        // from its metadata): shown here once known.
        if let Some(id) = self.prefetch_id.filter(|_| self.probe_size.unwrap_or(0) == 0) {
            let now = ctx.input(|i| i.time);
            let last = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("prefetch-size"), || -10.0f64));
            if now - last >= 0.5 {
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("prefetch-size"), now));
                if let Some(total) = prefetch_total(id) {
                    self.probe_size = Some(total);
                }
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        if let Some(text) = crate::i18n::take_font_text() {
            crate::fonts::ensure_text(ctx, &text);
        }
        crate::fonts::ensure_text(ctx, &self.filename);
        crate::fonts::ensure_text(ctx, &self.description);
        // Say up front when the app is not running (Download needs it), and
        // drop the note by itself once the app is started.
        let now = ctx.input(|i| i.time);
        let last = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("run-check"), || -10.0f64));
        if now - last >= 2.0 {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("run-check"), now));
            let note = crate::i18n::t(NOT_RUNNING).to_string();
            let running = main_app_running();
            let warming = self.app_warming.is_some_and(|t| t.elapsed() < START_WAIT);
            if !running && (self.notice.is_empty() || (!warming && self.notice == crate::i18n::t(STARTING))) && self.waiting_app.is_none() && !warming {
                self.notice = note;
            } else if running && (self.notice == note || (self.waiting_app.is_none() && self.notice == crate::i18n::t(STARTING))) {
                self.notice.clear();
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
        if let Some(since) = self.waiting_app {
            if main_app_running() {
                self.notice.clear();
                self.commit(true);
            } else if since.elapsed() > START_WAIT {
                self.waiting_app = None;
                self.notice = crate::i18n::t(NOT_RUNNING).to_string();
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(300));
            }
        }
        if let Some(rx) = &self.send_rx {
            match rx.try_recv() {
                Ok(Ok(_)) => self.done = true,
                Ok(Err(e)) => {
                    self.send_rx = None;
                    self.notice = e;
                }
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(100)),
            }
        }
        if self.done || ctx.input(|i| i.viewport().close_requested()) {
            self.stop_prestart(None);
            self.discard_prefetch();
            self.done = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            if !self.exited {
                self.exited = true;
                crate::threads::go(|| {
                    std::thread::sleep(std::time::Duration::from_millis(400));
                    std::process::exit(0);
                });
            }
            return;
        }
        self.maybe_prestart();
        // Where the user last left it, else the middle of the work area
        // (taskbar excluded); Windows would otherwise cascade the window.
        let placed = self.spot.tick(ctx, egui::vec2(DM_W, DM_H));
        // Once placed: in front of the app the user is in (it opens from the
        // browser, which keeps the focus otherwise).
        if placed && !ctx.data(|d| d.get_temp::<bool>(egui::Id::new("dc-front")).unwrap_or(false)) {
            ctx.data_mut(|d| d.insert_temp(egui::Id::new("dc-front"), true));
            crate::platform::bring_to_front();
        }
        // Collect probe result.
        if let Some(rx) = self.probe_rx.as_ref() {
            while let Ok((sz, nm, facts)) = rx.try_recv() {
                self.probing = false;
                if let Some((secs, est)) = facts {
                    if self.duration_secs == 0 {
                        self.duration_secs = secs;
                    }
                    self.est_size = est;
                }
                // A refused re-probe (off-session 403) must not erase the
                // size the browser measured in its own session.
                self.probe_size = sz.or(self.browser_size);
                if let Some(n) = nm {
                    // Prefer the server/video title while our name is still a
                    // guess we made (or a last-resort fallback whose timestamp
                    // drifted since dialog open) — never over a name the
                    // extension chose or the user typed.
                    let untouched_guess = self.auto_name.as_deref() == Some(self.filename.as_str());
                    if untouched_guess
                        || self.filename == filename_from_url(&self.url)
                        || crate::model::is_fallback_filename(&self.filename)
                    {
                        self.filename = crate::model::apply_rename_template(
                            &self.rename_template,
                            &n,
                            &self.url,
                        );
                        self.category = category_of(&self.filename).to_string();
                        if untouched_guess {
                            self.auto_name = Some(self.filename.clone());
                        }
                    }
                }
            }
        }
        // Start the background download in the frame the probe answers: the
        // check above ran before the answer was read, and once probing ends
        // the window only redraws every 2 s (the ~3 s wait before it began).
        self.maybe_prestart();
        if self.probing {
            ctx.request_repaint();
        }
        // Waiting for the app started at open: look again soon, so the
        // download starts in it the moment it is up.
        if !self.pre_tried && self.app_warming.is_some_and(|t| t.elapsed() < APP_WARM_WAIT + std::time::Duration::from_secs(1)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
        // Grow the window when the gear panel (or a notice) needs room, so the
        // concept surface itself never changes size or position.
        let notes = self.extra_notes();
        let panel_h = if self.show_adv {
            PANEL_H
                + if self.video_like() { VIDEO_ROWS_H } else { 0.0 }
                + if notes.is_empty() { 0.0 } else { 4.0 + NOTE_H * notes.len() as f32 }
        } else {
            0.0
        };
        let adv_h = if self.show_adv { panel_h + 14.0 } else { 0.0 };
        // With Windows' own frame its caption has the title and buttons:
        // the window's own header moves out of view (40 px shorter).
        let mut want_h = DM_H + adv_h - os_hdr();
        if !self.notice.is_empty() {
            want_h += 16.0;
        }
        if (self.win_h - want_h).abs() > 0.5 {
            self.win_h = want_h;
            crate::platform::resize_to(ctx, egui::vec2(DM_W, want_h));
        }
        // Esc closes, unless a menu is open (those close on the same key).
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !self.cat_open && !self.recent_open {
            self.done = true;
        }

        let panel = egui::CentralPanel::default().frame(egui::Frame::NONE);
        panel.show(ctx, |ui| {
            // The concept card IS the window: 562x253, 1px #1e293b border,
            // 8px radius, painted edge to edge over the clear surface.
            let card = ui.max_rect();
            let o = card.min - egui::vec2(0.0, os_hdr());
            let p = ui.painter().clone();
            let at = |x: f32, y: f32, w: f32, h: f32| {
                egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h))
            };
            let pic = self.look != "classic";
            let dark = ui.visuals().dark_mode;
            let (row1, row2, row3, act0, bh, btn_h) = if pic {
                (PIC_ROW1, PIC_ROW2, PIC_ROW3, PIC_ACT, PIC_BOX_H, 32.0)
            } else {
                (DM_ROW1, DM_ROW2, DM_ROW3, DM_ACT, DM_BOX_H, 36.0)
            };
            // The small buttons inside a box, and their inset.
            let ib = if pic { 22.0 } else { 28.0 };
            let inset = (bh - ib) / 2.0;
            if pic {
                // The picture is the window: the sky, the horizon and the file
                // waiting for Download; the form sits on frosted glass.
                let whole = egui::Rect::from_min_max(o, card.max);
                let t = ui.input(|i| i.time) as f32;
                crate::complete_scene::paint_start(&p, whole, &self.look, t, dark, crate::complete_scene::kind_of(&self.filename));
                ctx.request_repaint_after(std::time::Duration::from_millis(16));
                let (gf, ge) = crate::complete_scene::glass(dark);
                let frost = egui::Rect::from_min_max(egui::pos2(o.x + DM_X - 8.0, o.y + row1 - 9.0), egui::pos2(o.x + DM_W - DM_X + 8.0, card.max.y - 6.0));
                p.rect(frost, 16.0, gf.gamma_multiply(0.45), egui::Stroke::new(1.0_f32, ge), egui::StrokeKind::Inside);
                p.rect_stroke(card, 0.0, egui::Stroke::new(1.0_f32, ge), egui::StrokeKind::Inside);
                crate::dm::set_glass(Some((gf, ge)));
            } else {
                crate::dm::set_glass(None);
                p.rect(
                    card,
                    8.0,
                    pl().dm_card,
                    egui::Stroke::new(1.0_f32, pl().dm_line),
                    egui::StrokeKind::Inside,
                );
            }
            // ---- header: mark + title + window controls (drag to move) ----
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(
                egui::pos2(o.x + 41.0, o.y + 20.0),
                egui::Align2::LEFT_CENTER,
                "Download File Info",
                semi(13.0),
                pl().dm_txt,
            );
            if !pic {
                p.line_segment(
                    [
                        egui::pos2(o.x + 1.0, o.y + 39.5),
                        egui::pos2(o.x + DM_W - 1.0, o.y + 39.5),
                    ],
                    egui::Stroke::new(1.0_f32, pl().dm_line),
                );
            }
            if ui
                .interact(
                    at(0.0, 0.0, DM_W - 100.0, 39.0),
                    egui::Id::new("popup-header"),
                    egui::Sense::click_and_drag(),
                )
                .drag_started()
            {
                crate::platform::start_drag(&ctx);
            }
            match title_buttons(ui, o.x + DM_W - 4.0, o.y + 20.0, &[WinBtn::Minimize, WinBtn::Close], "confirm") {
                Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                Some(WinBtn::Close) => self.done = true,
                _ => {}
            }
            // ---- row 1: URL + clipboard (copies the captured link) ----
            let url_box = at(DM_X, row1, DM_W_IN, bh);
            let clip_btn = egui::Rect::from_min_size(
                egui::pos2(url_box.max.x - ib - 5.0, url_box.min.y + inset),
                egui::Vec2::splat(ib),
            );
            crate::dm::dm_field_after(
                ui,
                "popup_url",
                url_box,
                38.0,
                clip_btn.min.x - 6.0,
                &mut self.url,
                "https://…",
                false,
            );
            crate::dm::field_icon(&p, url_box, IC_LINK);
            let clip_b = ui.interact(clip_btn, egui::Id::new("popup-clip"), egui::Sense::click());
            if clip_b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            icon_btn(&p, clip_btn, clip_b.hovered(), DmIcon::Clipboard, 14.0, 1.5, pl().dm_dim);
            if clip_b.clicked() {
                if let Ok(mut cb) = arboard::Clipboard::new() {
                    let _ = cb.set_text(self.url.clone());
                }
            }
            // ---- row 2: save folder | quality and size ----
            let bounds = egui::Rect::from_min_max(egui::pos2(card.min.x + 6.0, o.y + 42.0), egui::pos2(card.max.x - DM_X, card.max.y - 6.0));
            if self.sounds_reading.load(std::sync::atomic::Ordering::SeqCst) {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
            let chip = self.quality_chip(ui, egui::pos2(o.x + DM_X + DM_W_IN, o.y + row2), bh, bounds);
            let path_box = egui::Rect::from_min_max(egui::pos2(o.x + DM_X, chip.min.y), egui::pos2(chip.min.x - 8.0, chip.max.y));
            let caret_btn = egui::Rect::from_min_size(
                egui::pos2(path_box.max.x - ib - 4.0, path_box.min.y + inset),
                egui::Vec2::splat(ib),
            );
            let folder_btn = egui::Rect::from_min_size(
                egui::pos2(path_box.min.x + 6.0, caret_btn.min.y),
                egui::Vec2::splat(ib),
            );
            path_bar(ui, path_box, caret_btn.min.x - 6.0, &mut self.save_base, &mut self.path_edit);
            if self.remember_path {
                // The field holds the base folder; say where the rule sends it.
                ui.interact(
                    path_box,
                    egui::Id::new("popup_dir_tip"),
                    egui::Sense::hover(),
                )
                .on_hover_text(format!("→ {}", self.effective_dir()));
            }
            let f_b = ui.interact(folder_btn, egui::Id::new("popup-folder"), egui::Sense::click());
            icon_btn(&p, folder_btn, f_b.hovered(), DmIcon::Folder, 14.0, 1.5, pl().dm_dim);
            let c_b = ui.interact(caret_btn, egui::Id::new("popup-caret"), egui::Sense::click());
            icon_btn(&p, caret_btn, c_b.hovered(), DmIcon::Chevron, 10.0, 2.0, pl().dm_dim);
            if f_b.hovered() || c_b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if c_b.clicked() {
                self.recent_open = !self.recent_open;
            }
            let recents = self.recent_dirs();
            if let Some(dir) = options_menu(
                &c_b,
                &recents,
                &mut self.recent_open,
                &self.save_base,
            ) {
                self.save_base = dir;
            }
            if f_b.clicked() {
                let mut dlg = rfd::FileDialog::new();
                if !self.save_base.trim().is_empty() {
                    dlg = dlg.set_directory(&self.save_base);
                }
                if let Some(d) = dlg.pick_folder() {
                    self.save_base = d.to_string_lossy().to_string();
                }
            }
            // ---- row 3: filename + refresh + advanced ----
            let gear_btn = at(DM_X + DM_W_IN - bh, row3, bh, bh);
            let refr_btn = gear_btn.translate(egui::vec2(-bh - 8.0, 0.0));
            let file_r = self.sound_chip(ui, egui::pos2(refr_btn.min.x - 8.0, refr_btn.min.y), bh, bounds);
            let file_box = egui::Rect::from_min_max(egui::pos2(o.x + DM_X, refr_btn.min.y), egui::pos2(file_r, refr_btn.max.y));
            let video = self.video_like();
            let tile = crate::app::name_tile(file_box, video);
            // The "name is taken" mark at the right keeps its own place.
            let taken = self.name_taken_as();
            let name_r = file_box.max.x - if taken.is_some() { 41.0 } else { 13.0 };
            crate::dm::dm_field_after(ui, "popup_file", file_box, tile.max.x - file_box.min.x + 9.0, name_r, &mut self.filename, "Filename", false);
            if !((video || crate::social::known_photo_post(&self.url).is_some()) && self.paint_picture(&ctx, &p, tile)) {
                crate::app::name_icon(&p, tile, crate::model::category_of(self.filename.trim()));
            }
            // A file of this name is already in the folder: say so (it is
            // saved as "name (1)", never over the old one) instead of
            // renaming without a word.
            if let Some(taken_as) = taken {
                let mark = egui::Rect::from_center_size(egui::pos2(file_box.max.x - 26.0, file_box.center().y), egui::Vec2::splat(18.0));
                let warn = egui::Color32::from_rgb(0xE0, 0x9A, 0x2B);
                p.circle_filled(mark.center(), 8.0, warn.gamma_multiply(0.18));
                p.text(mark.center(), egui::Align2::CENTER_CENTER, "!", crate::fonts::semi(12.0), warn);
                ui.interact(mark, egui::Id::new("popup-name-taken"), egui::Sense::hover()).on_hover_text(format!(
                    "A file with this name is already in this folder. It will be saved as \"{taken_as}\" and the old one is kept. Change the name to choose another."
                ));
            }
            let r_b = ui
                .interact(refr_btn, egui::Id::new("popup-refresh"), egui::Sense::click())
                .on_hover_text("Check the size and file name again");
            let g_b = ui
                .interact(gear_btn, egui::Id::new("popup-gear"), egui::Sense::click())
                .on_hover_text(if self.show_adv {
                    "Hide more options"
                } else {
                    "More options: category, description, referer, cookie"
                });
            // Square field-surface buttons, so they read as part of the
            // filename row (bare glyphs looked like stray icons).
            icon_btn_box(&p, refr_btn, r_b.hovered(), DmIcon::Refresh, 14.0, 1.5, pl().dm_dim);
            icon_btn_box(
                &p,
                gear_btn,
                g_b.hovered(),
                DmIcon::Settings,
                14.0,
                1.5,
                if self.show_adv { DM_ACC() } else { pl().dm_dim },
            );
            if r_b.hovered() || g_b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if r_b.clicked() {
                self.start_probe();
            }
            if g_b.clicked() {
                self.show_adv = !self.show_adv;
            }
            // ---- gear panel: the rows the concept has no place for ----
            if self.show_adv {
                let panel = at(DM_X, act0, DM_W_IN, panel_h);
                dm_box(&p, panel);
                let cx = panel.min.x + 13.0;
                let cw = panel.width() - 26.0;
                let half = (cw - 8.0) / 2.0;
                let mut cy = panel.min.y + 13.0;
                let cat_r = egui::Rect::from_min_size(
                    egui::pos2(cx, cy),
                    egui::vec2(half - 34.0, DM_BOX_H),
                );
                let plus_r = egui::Rect::from_min_size(
                    egui::pos2(cx + half - 30.0, cy),
                    egui::vec2(30.0, DM_BOX_H),
                );
                let desc_r = egui::Rect::from_min_size(
                    egui::pos2(cx + half + 8.0, cy),
                    egui::vec2(half, DM_BOX_H),
                );
                let mut cats: Vec<String> = CATEGORIES.iter().map(|c| c.to_string()).collect();
                cats.extend(self.custom_cats.iter().cloned());
                if self.adding_cat {
                    let name_r = egui::Rect::from_min_size(
                        cat_r.min,
                        egui::vec2(cat_r.width() - 48.0, DM_BOX_H),
                    );
                    let add_r = egui::Rect::from_min_size(
                        egui::pos2(cat_r.max.x - 44.0, cy),
                        egui::vec2(44.0, DM_BOX_H),
                    );
                    dm_field(
                        ui,
                        "popup_newcat",
                        name_r,
                        name_r.max.x - 10.0,
                        &mut self.new_cat,
                        "New category",
                        false,
                    );
                    let a_b = ui.interact(add_r, egui::Id::new("popup-catadd"), egui::Sense::click());
                    btn_flat(&p, add_r, a_b.hovered(), "Add");
                    let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
                    if a_b.clicked() || enter {
                        let name = self.new_cat.trim().to_string();
                        if !name.is_empty() {
                            if !self
                                .custom_cats
                                .iter()
                                .any(|c| c.eq_ignore_ascii_case(&name))
                            {
                                self.custom_cats.push(name.clone());
                            }
                            self.category = name;
                            self.new_cat.clear();
                            self.adding_cat = false;
                        }
                    }
                } else if let Some(pick) =
                    combo(ui, cat_r, "cat", &self.category, &cats, &mut self.cat_open)
                {
                    self.category = pick;
                }
                let p_b = plus_square(ui, plus_r, 1);
                if p_b.clicked() {
                    self.adding_cat = !self.adding_cat;
                }
                dm_field(
                    ui,
                    "popup_desc",
                    desc_r,
                    desc_r.max.x - 13.0,
                    &mut self.description,
                    "Description (optional)",
                    false,
                );
                cy += DM_BOX_H + 8.0;
                let ref_r = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(half, DM_BOX_H));
                let cok_r = egui::Rect::from_min_size(
                    egui::pos2(cx + half + 8.0, cy),
                    egui::vec2(half, DM_BOX_H),
                );
                dm_field(
                    ui,
                    "popup_ref",
                    ref_r,
                    ref_r.max.x - 13.0,
                    &mut self.referer,
                    "Referer (optional)",
                    false,
                );
                dm_field(
                    ui,
                    "popup_cookie",
                    cok_r,
                    cok_r.max.x - 13.0,
                    &mut self.cookie,
                    "Cookie (optional)",
                    false,
                );
                cy += DM_BOX_H + 8.0;
                let row = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cw, 30.0));
                p.stext(
                    egui::pos2(row.min.x, row.center().y),
                    egui::Align2::LEFT_CENTER,
                    "Connections",
                    reg(11.0),
                    pl().dm_dim,
                );
                let srect = egui::Rect::from_min_size(
                    egui::pos2(row.min.x + 92.0, row.min.y + 5.0),
                    egui::vec2(row.width() - 144.0, 20.0),
                );
                let frac = ((self.connections as f32 - 1.0) / 31.0).clamp(0.0, 1.0);
                if let Some(nf) = slider_row(ui, srect, "conns", frac) {
                    self.connections = ((nf * 31.0).round() as usize + 1).clamp(1, 32);
                }
                p.stext(
                    egui::pos2(row.max.x, row.center().y),
                    egui::Align2::RIGHT_CENTER,
                    format!("{}", self.connections),
                    reg(11.0),
                    pl().dm_txt,
                );
                cy += 30.0 + 8.0;
                let rem = egui::Rect::from_min_size(egui::pos2(cx, cy), egui::vec2(cw, 22.0));
                if check_row(
                    ui,
                    rem,
                    "remember",
                    self.remember_path,
                    "Remember this path (category subfolder)",
                )
                .clicked()
                {
                    self.remember_path = !self.remember_path;
                }
                cy += 22.0;
                if self.video_like() {
                    cy += 8.0;
                    self.video_rows(ui, cx, cw, cy);
                    cy += VIDEO_ROWS_H - 8.0;
                }
                for n in &notes {
                    p.stext(
                        egui::pos2(cx, cy + 6.0),
                        egui::Align2::LEFT_CENTER,
                        n,
                        reg(11.0),
                        pl().dm_dim,
                    );
                    cy += NOTE_H;
                }
            }
            // ---- actions: Add (queue only) | Download (start) | Cancel ----
            let act_y = act0 + adv_h;
            let add_r = at(DM_X, act_y, 100.0, btn_h);
            // Send to a paired phone or computer instead of downloading here
            // (a form download needs this browser's session: not offered);
            // Download after it.
            let form = self.browser.as_ref().is_some_and(|b| b.method.eq_ignore_ascii_case("POST"));
            let sends = !self.devices.is_empty() && !form;
            let dl_r = egui::Rect::from_min_size(
                egui::pos2(add_r.max.x + if sends { 146.0 } else { 8.0 }, add_r.min.y),
                egui::vec2(140.0, btn_h),
            );
            let cancel_r = egui::Rect::from_min_size(
                egui::pos2(o.x + DM_W - 17.0 - 100.0, add_r.min.y),
                egui::vec2(100.0, btn_h),
            );
            let a_b = ui.interact(add_r, egui::Id::new("popup-add"), egui::Sense::click());
            let d_b = ui.interact(dl_r, egui::Id::new("popup-start"), egui::Sense::click());
            let x_b = ui.interact(cancel_r, egui::Id::new("popup-cancel"), egui::Sense::click());
            // Picture look: round glass pills, Download blue with a soft ring.
            let rad = if pic { btn_h / 2.0 } else { DM_RAD };
            if pic {
                let (gf, ge) = crate::complete_scene::glass(dark);
                for (r, hov, icon, label) in [(add_r, a_b.hovered(), IC_ADD, "Add"), (cancel_r, x_b.hovered(), IC_CLOSE, "Cancel")] {
                    p.rect(r, rad, gf, egui::Stroke::new(1.0_f32, ge), egui::StrokeKind::Inside);
                    if hov {
                        p.rect_filled(r, rad, pl().dm_hover2.gamma_multiply(0.7));
                    }
                    crate::dm::icon_label(&p, r, icon, label, semi(12.5), pl().dm_txt);
                }
                p.rect_stroke(dl_r.expand(4.0), rad + 4.0, egui::Stroke::new(4.0_f32, egui::Color32::from_rgba_unmultiplied(59, 130, 246, 60)), egui::StrokeKind::Inside);
            } else {
                crate::dm::btn_icon(&p, add_r, a_b.hovered(), IC_ADD, "Add");
            }
            dm_gradient(&p, dl_r, rad, DM_ACC(), DM_ACC2());
            if d_b.hovered() {
                p.rect_filled(dl_r, rad, egui::Color32::from_white_alpha(22));
            }
            crate::dm::icon_label(&p, dl_r, IC_DOWNLOAD, "Download", semi(13.0), egui::Color32::WHITE);
            if !pic {
                crate::dm::btn_icon(&p, cancel_r, x_b.hovered(), IC_CLOSE, "Cancel");
            }
            if a_b.hovered() || d_b.hovered() || x_b.hovered() {
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if sends {
                let send_r = egui::Rect::from_min_size(egui::pos2(add_r.max.x + 8.0, add_r.min.y), egui::vec2(130.0, btn_h));
                let one = self.devices.len() == 1;
                let label = if self.send_rx.is_some() { "Sending…" } else if one { "Send to phone" } else { "Send to…" };
                let s_b = ui.interact(send_r, egui::Id::new("popup-send"), egui::Sense::click());
                if pic {
                    let (gf, ge) = crate::complete_scene::glass(dark);
                    p.rect(send_r, rad, gf, egui::Stroke::new(1.0_f32, ge), egui::StrokeKind::Inside);
                    if s_b.hovered() {
                        p.rect_filled(send_r, rad, pl().dm_hover2.gamma_multiply(0.7));
                    }
                    crate::dm::icon_label(&p, send_r, IC_PHONE, label, semi(12.5), pl().dm_txt);
                } else {
                    crate::dm::btn_icon(&p, send_r, s_b.hovered(), IC_PHONE, label);
                }
                if s_b.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                let mut chosen = None;
                if one {
                    if s_b.clicked() {
                        chosen = Some(self.devices[0].clone());
                    }
                    s_b.on_hover_text(format!("Download it on {} instead", self.devices[0].name));
                } else {
                    egui::Popup::menu(&s_b).show(|ui| {
                        for d in &self.devices {
                            if ui.button(&d.name).clicked() {
                                chosen = Some(d.clone());
                            }
                        }
                    });
                }
                if let Some(to) = chosen {
                    self.send_to(to);
                }
            }
            if a_b.clicked() {
                // Options -> Downloads: "Show queue selection panel on
                // pressing Download Later" (when there is a queue to pick).
                let names = crate::model::queue_names();
                if crate::model::ui_pref_bool("queue_panel_later", true) && !names.is_empty() {
                    self.queue_pick = Some(egui::pos2(add_r.min.x, add_r.min.y - 8.0 - 26.0 * (names.len() as f32 + 2.0)));
                } else {
                    self.commit(false);
                }
            }
            if d_b.clicked() {
                self.commit(true);
            }
            if x_b.clicked() {
                self.stop_prestart(None);
                self.discard_prefetch();
                self.done = true;
            }
            // ---- notice (the window grew 16px for it) ----
            if !self.notice.is_empty() {
                // Fitted to the window with "…" in the middle (a long file
                // name was cut off mid-word), the whole text on hover.
                let max_w = DM_W - 2.0 * DM_X;
                let shown = elide_mid(&p, &self.notice, reg(11.0), max_w);
                let at = egui::pos2(o.x + DM_X, act_y + btn_h + 10.0);
                if shown != self.notice {
                    let r = egui::Rect::from_min_size(egui::pos2(at.x, at.y - 8.0), egui::vec2(max_w, 16.0));
                    ui.interact(r, egui::Id::new("dfi-notice"), egui::Sense::hover()).on_hover_text(self.notice.clone());
                }
                p.stext(at, egui::Align2::LEFT_CENTER, shown, reg(11.0), pl().dm_warn);
            }
            crate::dm::set_glass(None);
        });
    }
}

#[cfg(test)]
mod audit_inbox_tests {
    #[test]
    fn claiming_a_capture_returns_private_cookies_and_preserves_other_entries() {
        let dir=std::env::temp_dir().join(format!("dc-inbox-audit-{}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();let path=dir.join("inbox.json");
        let data=serde_json::json!([
            {"url":"https://example.com/a","received_at":"2026-10-20","cookie":"session=secret"},
            {"url":"https://example.com/b","received_at":"2026-10-20"}
        ]);
        super::atomic_write(&path,serde_json::to_string(&data).unwrap().as_bytes()).unwrap();
        let capture=super::claim_inbox_at(&path,"https://example.com/a").unwrap();
        assert_eq!(capture.cookie.as_deref(),Some("session=secret"));
        let left:Vec<crate::native_host::InboxItem>=serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(left.len(),1);assert_eq!(left[0].url,"https://example.com/b");
        std::fs::write(&path,b"{broken").unwrap();
        assert!(super::claim_inbox_at(&path,"https://example.com/b").is_none());
        assert_eq!(std::fs::read(&path).unwrap(),b"{broken");
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(test)]
mod path_bar_tests {
    #[test]
    #[cfg(windows)]
    fn parts_of_a_folder() {
        let p = super::path_parts(r"d:\Office Tools\Setup");
        let targets: Vec<&str> = p.iter().map(|(_, t)| t.as_str()).collect();
        assert_eq!(targets, ["", r"D:\", r"D:\Office Tools", r"D:\Office Tools\Setup"]);
        assert!(p[1].0.ends_with("(D:)"));
        assert_eq!(p[2].0, "Office Tools");
        let u = super::path_parts(r"\\nas\share\films");
        assert_eq!(u[1].1, r"\\nas\share");
        assert_eq!(u[2].1, r"\\nas\share\films");
    }
}
