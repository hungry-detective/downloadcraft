//! Standalone Settings window (`--settings`): a separate OS window.
//!
//! The layout follows `settings_window.html`: a 640-wide window with an icon
//! rail (160 px), a scrolling content pane, and a Save/Close footer. Colours
//! come from the active app palette (`app::pl`), so the window follows
//! System/Dark/Light exactly like the rest of the app; geometry, type sizes
//! and icons follow the concept.
//!
//! It edits the shared `ui.json` with read-modify-write merging (only its
//! own keys are overlaid, so concurrent main-app saves elsewhere survive).
//! The main app watches `ui.json` mtime and reloads — no restart needed.

use crate::shaped::ShapeText;
use crate::app::pl;
use crate::fonts::{reg, semi};
use crate::model::{default_folder_rules, FolderRule, SpeedWindow};
use egui::{Align2, Color32, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2};

/// Rail entries: Material Icons glyph + label. The concept's YouTube pane is
/// the helper ("plugin") page, so it is labelled Plugins.
/// The first field is the `app::line_icon` key: the same outline strokes as
/// the main window's sidebar, so both follow the theme the same way. A
/// single icon-font glyph (Appearance's ring) is drawn from the font as before.
const PANES: &[(&str, &str)] = &[
    ("\u{e3dc}", "Appearance"), // filter_center_focus
    ("\u{e9e4}", "Progress bar"), // speed
    ("\u{e86c}", "Complete window"), // check_circle: the Download complete window
    ("Engine", "Download Engine"),
    ("Plugins", "Plugins"),
    ("Browser", "Browser Integration"),
    ("Proxy", "Proxy / Socks"),
    ("Rules", "Categories & Rules"),
    ("Sounds", "Sounds"),
    ("Updates", "Updates"),
    ("\u{e328}", "Remote control"), // devices: phone pairing, sending between devices, AI assistants
];

/// Rail index of the Remote control page (its cards are drawn by the
/// Appearance page's code, which leaves them out on its own page).
const PANE_REMOTE: usize = 10;
const REMOTE_CARDS: &[&str] = &["Remote control", "Add a device", "My devices", "Send to another computer", "Port, HTTPS and shortcuts", "AI assistants"];

/// Classic (the IDM-style layout): Settings is a tabbed Options dialog with
/// group boxes, check boxes and plain buttons. Set each frame from the look.
static CLASSIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The saved theme is the Classic look and its Settings are the tabbed
/// Options dialog (the window is sized for it).
fn classic_look() -> bool {
    crate::model::ui_pref_str("theme", "").starts_with("classic") && classic_options()
}

/// Classic's Settings as the tabbed Options dialog (default) or as the
/// categorized pages every other look has (issue #54).
fn classic_options() -> bool {
    crate::model::ui_pref_bool("classic_options", true)
}

/// Switch Classic's Settings layout and size the window for it.
fn set_classic_options(ctx: &egui::Context, on: bool) {
    crate::model::ui_pref_set_bool("classic_options", on);
    let title = if crate::platform::system_title_bar() { 0.0 } else { TITLE_H };
    let size = if on { egui::vec2(452.0, CLASSIC_OPTIONS_H + title) } else { egui::vec2(640.0, 460.0 + title) } * settings_scale();
    ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(if on { egui::vec2(420.0, 420.0) } else { egui::vec2(560.0, 400.0) }));
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
}

fn classic() -> bool {
    CLASSIC.load(std::sync::atomic::Ordering::Relaxed)
}

thread_local! {
    /// While an Options page borrows cards from another page: the titles to
    /// draw (the rest, and that page's loose text, are skipped).
    static CARD_ONLY: std::cell::RefCell<Option<&'static [&'static str]>> = const { std::cell::RefCell::new(None) };
    static CARD_SKIP: std::cell::RefCell<Option<&'static [&'static str]>> = const { std::cell::RefCell::new(None) };
    /// How many cards are open around the code running now.
    static IN_CARD: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

thread_local! {
    /// While the search index is built: the page being read, the card the
    /// code is in, and every (page, card, words) seen.
    static INDEXING: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
    static INDEX_CARD: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
    /// (page, card, the setting's words, the words around it: hints,
    /// choices, buttons), searched by "Find a setting".
    static INDEX: std::cell::RefCell<Vec<(usize, String, String, String)>> = const { std::cell::RefCell::new(Vec::new()) };
    /// A card a search result points at: scrolled to once, then outlined
    /// for a moment.
    static JUMP: std::cell::RefCell<Option<(String, Option<std::time::Instant>)>> = const { std::cell::RefCell::new(None) };
}

fn indexing() -> bool {
    INDEXING.with(|c| c.get().is_some())
}

/// Note a setting's words for "Find a setting" (only while indexing).
fn index_note(text: &str) {
    if let Some(p) = INDEXING.with(|c| c.get()) {
        let card = INDEX_CARD.with(|c| c.borrow().clone());
        if !text.trim().is_empty() {
            INDEX.with(|i| i.borrow_mut().push((p, card, text.to_string(), String::new())));
        }
    }
}

/// Note words that belong to the setting just noted (its hint, its
/// choices, a button): found by search, shown under that setting.
fn index_extra(text: &str) {
    let Some(p) = INDEXING.with(|c| c.get()) else { return };
    if text.trim().is_empty() {
        return;
    }
    let card = INDEX_CARD.with(|c| c.borrow().clone());
    INDEX.with(|i| {
        let mut i = i.borrow_mut();
        match i.last_mut() {
            Some(last) if last.0 == p && last.1 == card => {
                last.3.push(' ');
                last.3.push_str(text);
            }
            _ => i.push((p, card.clone(), crate::i18n::t(&card).to_string(), text.to_string())),
        }
    });
}

/// Other words people type for a setting: (what they type, what the
/// settings say).
const FIND_ALIASES: &[(&str, &str)] = &[
    ("dark", "theme"), ("light", "theme"), ("mode", "theme"), ("skin", "look"),
    ("color", "colour"), ("colour", "accent"), ("dl", "download"), ("dir", "folder"),
    ("path", "folder"), ("location", "folder"), ("save", "folder"), ("temp", "temporary"),
    ("speed", "limit"), ("slow", "limit"), ("fast", "connections"), ("thread", "connections"),
    ("conn", "connections"), ("parallel", "connections"), ("segment", "connections"),
    ("ua", "user-agent"), ("agent", "user-agent"), ("yt", "youtube"), ("fb", "facebook"),
    ("tt", "tiktok"), ("twitter", "x"), ("mp3", "audio"), ("music", "audio"),
    ("beep", "sound"), ("noise", "sound"), ("audio", "sound"), ("boot", "start"),
    ("startup", "start"), ("login", "start"), ("lang", "language"), ("text", "font"),
    ("notify", "notification"), ("popup", "notification"), ("shutdown", "finishes"),
    ("sleep", "finishes"), ("power", "finishes"), ("hibernate", "finishes"),
    ("chrome", "browser"), ("firefox", "browser"), ("edge", "browser"), ("extension", "browser"),
    ("addon", "browser"), ("magnet", "torrent"), ("vpn", "proxy"), ("socks", "proxy"),
    ("bar", "progress"), ("animation", "progress"), ("style", "progress"), ("schedule", "windows"),
    ("time", "windows"), ("night", "windows"), ("retry", "retries"), ("unzip", "extract"),
    ("zip", "extract"), ("rar", "extract"), ("antivirus", "command"), ("scan", "command"),
    ("category", "rules"), ("filter", "rules"), ("type", "rules"), ("ext", "rules"),
    ("upgrade", "update"), ("version", "update"), ("ffmpeg", "plugins"), ("ytdlp", "yt-dlp"),
    ("gpu", "draw"), ("opengl", "draw"), ("directx", "draw"), ("d3d", "draw"), ("render", "draw"),
];

/// Lower case, every non-letter/digit a space.
fn find_norm(s: &str) -> String {
    s.chars().map(|c| if c.is_alphanumeric() { c.to_lowercase().next().unwrap_or(c) } else { ' ' }).collect()
}

/// One letter off (changed, missing or extra).
fn find_close(a: &str, b: &str) -> bool {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let (n, m) = (a.len(), b.len());
    if n.abs_diff(m) > 1 {
        return false;
    }
    let (mut i, mut j, mut miss) = (0, 0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            i += 1;
            j += 1;
            continue;
        }
        miss += 1;
        if miss > 1 {
            return false;
        }
        if n > m {
            i += 1;
        } else if m > n {
            j += 1;
        } else {
            i += 1;
            j += 1;
        }
    }
    miss + (n - i) + (m - j) <= 1
}

/// How well one typed word fits some words: a word starting with it beats
/// one holding it; one letter off counts for words of 4+ letters. None:
/// no fit.
fn find_word_score(q: &str, hay: &str) -> Option<i32> {
    let mut best: Option<i32> = None;
    let mut up = |v: i32| best = Some(best.map_or(v, |b| b.max(v)));
    for w in hay.split_whitespace() {
        if w == q {
            up(4);
        } else if w.starts_with(q) {
            up(3);
        } else if q.chars().count() >= 2 && w.contains(q) {
            up(2);
        } else if q.chars().count() >= 4 {
            let pre: String = w.chars().take(q.chars().count()).collect();
            if find_close(q, &pre) || find_close(q, w) {
                up(1);
            }
        }
    }
    best
}

/// A setting's score for what was typed: every typed word must fit
/// somewhere (its words first, then its card, page, hint and choices, or
/// another word for it). Higher is better; None leaves it out.
fn find_score(query: &str, page: &str, card: &str, text: &str, extra: &str) -> Option<i32> {
    let (page, card, text, extra) = (find_norm(page), find_norm(card), find_norm(text), find_norm(extra));
    let words: Vec<&str> = query.split_whitespace().collect();
    if words.is_empty() {
        return None;
    }
    let mut total = 0;
    for q in &words {
        let mut best = [(&text, 10), (&card, 6), (&page, 4), (&extra, 3)]
            .iter()
            .filter_map(|(hay, w)| find_word_score(q, hay).map(|s| s * w))
            .max();
        if q.chars().count() >= 2 {
            for (alias, to) in FIND_ALIASES {
                if alias.starts_with(q) || (q.chars().count() >= 4 && q.starts_with(alias)) {
                    let to = find_norm(to);
                    let hit = [(&text, 6), (&card, 4), (&page, 3), (&extra, 2)]
                        .iter()
                        .filter_map(|(hay, w)| find_word_score(to.trim(), hay).map(|s| s * w))
                        .max();
                    if let Some(h) = hit {
                        best = Some(best.map_or(h, |b| b.max(h)));
                    }
                }
            }
        }
        total += best?;
    }
    // The whole phrase in the setting's own words: on top.
    let phrase = find_norm(query);
    if words.len() > 1 && text.contains(phrase.trim()) {
        total += 40;
    }
    Some(total)
}

/// Leave `titles` out of a page's cards while `f` runs.
fn skip_cards<R>(titles: &'static [&'static str], f: impl FnOnce() -> R) -> R {
    let was = CARD_SKIP.with(|c| c.replace(Some(titles)));
    let r = f();
    CARD_SKIP.with(|c| *c.borrow_mut() = was);
    r
}

/// The folder picker, starting in `now` when that folder is there.
fn folder_dialog(now: &str, title: &str) -> rfd::FileDialog {
    let mut d = rfd::FileDialog::new();
    if !now.trim().is_empty() && std::path::Path::new(now).is_dir() {
        d = d.set_directory(now);
    }
    if !title.is_empty() {
        d = d.set_title(title);
    }
    d
}

/// Phone: whether a shared link opens the small sheet or the app.
fn shared_links_card(ui: &mut Ui) {
    let mut open = true;
    card(ui, "Shared links", None, &mut open, |ui| {
        let mut sheet = !crate::model::ui_pref_bool("share_full_app", false);
        if switch_row(ui, "share_sheet", &mut sheet, "Small sheet over the other app", "A link shared from YouTube or another app is chosen and downloaded there. Off: Download Craft opens.") {
            crate::model::ui_pref_set_bool("share_full_app", !sheet);
            // The share screen reads it before the app is up.
            #[cfg(target_os = "android")]
            crate::android::call("pref_set", &["share_full_app", if sheet { "" } else { "1" }]);
        }
    });
}

/// Phone: pulling the list down tries every failed download again.
fn failed_downloads_card(ui: &mut Ui) {
    let mut open = true;
    card(ui, "Failed downloads", None, &mut open, |ui| {
        let mut on = crate::model::ui_pref_bool("pull_to_retry", true);
        if switch_row(ui, "pull_to_retry", &mut on, "Pull down to try again", "Pull the list down on the home page: every failed download starts again. Paused ones stay paused.") {
            crate::model::ui_pref_set_bool("pull_to_retry", on);
        }
    });
}

/// The phone's download cards: each look shown with a pretend download.
fn download_cards(ui: &mut Ui) {
    use crate::app::phone_flow as flow;
    // One choice: its name, what it is, and where its sample goes.
    let choice = |ui: &mut Ui, on: bool, name: &str, what: &str, h: f32| -> (Rect, Color32, bool) {
        let tk = tok();
        let (r, resp) = ui.allocate_exact_size(egui::vec2(ui.available_width(), h + 56.0), Sense::click());
        let p = ui.painter();
        let fill = if on { blend(c_field(), tk.accent, 0.10) } else { c_field() };
        p.rect(r, 12.0, fill, Stroke::new(if on { 1.5_f32 } else { 1.0 }, if on { tk.accent } else { tk.btn_bd }), StrokeKind::Inside);
        p.stext(egui::pos2(r.left() + 14.0, r.top() + 16.0), Align2::LEFT_CENTER, crate::i18n::t(name), reg(14.5), if on { tk.accent } else { tk.text });
        p.with_clip_rect(r.shrink(8.0).intersect(p.clip_rect())).stext(egui::pos2(r.left() + 14.0, r.top() + 34.0), Align2::LEFT_CENTER, crate::i18n::t(what), reg(11.5), tk.muted);
        let c = Rect::from_min_size(egui::pos2(r.left() + 8.0, r.top() + 48.0), egui::vec2(r.width() - 16.0, h));
        p.rect_filled(c, 16.0, crate::app::pl().surface);
        (c, fill, resp.clicked())
    };
    let edge = |ui: &Ui, c: Rect| {
        ui.painter().rect_stroke(c, 16.0, Stroke::new(1.0_f32, crate::app::pl().card_bd), StrokeKind::Inside);
    };
    let mut open = true;
    card(ui, "Download cards", None, &mut open, |ui| {
        let now = flow::look();
        let t = ui.input(|i| i.time);
        // The sample needs a past: its clock starts later.
        let (sample, frac) = flow::sample(t + 30.0);
        for (key, name, what) in flow::LOOKS {
            let tk = tok();
            let on = now == *key;
            let (c, fill, picked) = choice(ui, on, name, what, flow::card_height(key, true));
            let len = 687.0;
            let face = flow::Face {
                name: "holiday-video.mp4",
                frac: Some(frac),
                amount: format!("{:.0} of {len:.0} MB", len * frac),
                speed: "20.6 MB/s".into(),
                left: format!("{:.0} s left", len * (1.0 - frac) / 20.6),
                flow: Some(&sample),
                live: true,
                paused: false,
                t: (t + 30.0) as f32,
                behind: fill,
                open: true,
            };
            let pc = flow::card_face(ui, c, key, 0.0, &face).is_some();
            edge(ui, c);
            let p = ui.painter();
            if pc {
                crate::app::file_tile(p, flow::tile_at(c), "Video");
            }
            // The pause mark, only to look at.
            let m = flow::button_at(key, c);
            for x in [-3.5, 3.5].into_iter().filter(|_| !pc) {
                p.line_segment([m + Vec2::new(x, -6.0), m + Vec2::new(x, 6.0)], Stroke::new(2.4_f32, tk.text));
            }
            if picked {
                flow::choose(key);
            }
            ui.add_space(8.0);
        }
        hint(ui, "How a running download looks in the list. Green is what each connection has. Tap a download to see them all.");
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
    });
}

/// Draw only `titles` of a page's cards while `f` runs.
fn only_cards<R>(titles: &'static [&'static str], f: impl FnOnce() -> R) -> R {
    let was = CARD_ONLY.with(|c| c.replace(Some(titles)));
    let r = f();
    CARD_ONLY.with(|c| *c.borrow_mut() = was);
    r
}

/// Cards that are about the PC (its windows, title bar, browser extension,
/// AI apps on the desktop...): not shown on a phone.
const PHONE_HIDDEN_CARDS: &[&str] = &[
    "Layout", "Download list", "Interface size", "Draw with", "Window", "Portable", "Clipboard",
    "Progress windows", "Remote control", "Send to another computer", "AI assistants", "On completion", "From the browser",
];

/// Pages a phone shows: Appearance, Layout, Download Engine, Proxy / Socks,
/// Categories & Rules. (Progress bar and Download complete style desktop
/// windows; Browser Integration and Sounds are the PC's.) Then yt-dlp and
/// FFmpeg (the phone's own Plugins page), Remote control, and About in the
/// place of the PC's Updates.
const PHONE_PANES: &[usize] = &[0, PANE_LAYOUT, 3, 6, 7, PANE_YTDLP, PANE_REMOTE, PANE_ABOUT];
const PANE_ABOUT: usize = 9;

/// The phone's settings show their list of pages (false: one page).
static PHONE_LIST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// The phone's Layout page takes the place of the PC's Progress bar page.
const PANE_LAYOUT: usize = 1;

fn phone_pane(i: usize) -> (&'static str, &'static str) {
    match i {
        PANE_LAYOUT => (PANES[i].0, "Layout"),
        PANE_ABOUT => (PANES[i].0, "About and updates"),
        PANE_YTDLP => (PANES[i].0, "yt-dlp and FFmpeg"),
        _ => PANES[i],
    }
}

/// The built-in font's name as each system knows it.
const DEFAULT_FONT_LABEL: &str = if cfg!(windows) { "Default (Segoe UI)" } else { "Default" };

/// Drawn for a phone: narrow, and without what only a PC has.
fn on_phone() -> bool {
    #[cfg(test)]
    if AS_PHONE.with(|c| c.get()) {
        return true;
    }
    crate::app::phone_mode()
}

#[cfg(test)]
thread_local! {
    static AS_PHONE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

fn card_hidden(title: &str) -> bool {
    if on_phone() && PHONE_HIDDEN_CARDS.contains(&title) {
        return true;
    }
    CARD_SKIP.with(|c| c.borrow().is_some_and(|t| t.contains(&title)))
        || CARD_ONLY.with(|c| c.borrow().is_some_and(|t| !t.contains(&title)))
}

/// Text outside any card while a page lends only some of its cards.
fn loose_hidden() -> bool {
    CARD_ONLY.with(|c| c.borrow().is_some()) && IN_CARD.with(|c| c.get()) == 0
}

/// Rail index of the Plugins pane (the helper's status is probed when it is
/// first shown, not at startup: asking a frozen build for its version costs
/// about a second).
const PANE_YTDLP: usize = 4;

#[derive(Debug, Clone)]
struct Settings {
    // Appearance
    theme: String,
    /// Interface language code ("en", or a lang/<code>.json file).
    language: String,
    close_to_tray: bool,
    /// Look at the clipboard for download links (Add URL lights up).
    watch_clipboard: bool,
    start_with_windows: bool,
    /// Keep the OS title bar (`platform::system_title_bar`).
    system_title_bar: bool,
    /// Extract finished archives, which kinds, where, and delete after.
    extract_auto: bool,
    extract_types: String,
    extract_into_folder: bool,
    extract_delete: bool,
    /// Archive passwords, one per line, tried in order.
    archive_passwords: String,
    /// Pop the standalone "Download complete" dialog when a transfer ends.
    show_complete: bool,
    /// Pop a standalone IDM-style progress window when a download starts.
    progress_windows: bool,
    /// The progress window's main bar drawn part by part (the Part Info
    /// strip always is); off = one smooth animated bar.
    segmented_progress_bar: bool,
    /// Double-clicking a finished row opens the file instead of its details.
    double_click_opens: bool,
    /// The Download dialog starts at the last folder used and lists the
    /// recent ones (issue #12); off = always the save folder above.
    remember_folders: bool,
    /// The list's column titles without their icons.
    hide_col_icons: bool,
    /// Main window zoom, in percent (`ui_scale` in ui.json).
    ui_scale: u32,
    /// Interface font: a name from `fonts::UI_FONTS`, a .ttf path, or empty
    /// for the default (`ui_font` in ui.json).
    ui_font: String,
    /// Accent colour, "#RRGGBB" ("" = the theme's own; `accent` in ui.json).
    accent: String,
    // Proxy page: "none" | "system" | "pac" | "manual". Saved as the one
    // `proxy_url` value the engine reads (see `engine::proxy_choice`).
    proxy_mode: String,
    proxy_pac: String,
    proxy_kind: String,
    proxy_host: String,
    proxy_port: String,
    proxy_user: String,
    proxy_pass: String,
    proxy_http: bool,
    proxy_https: bool,
    proxy_from_browser: bool,
    /// Sounds page: (event key, on, wav file; empty = the system sound).
    sounds_ev: Vec<(&'static str, bool, String)>,
    // Engine
    save_dir: String,
    category_folders: bool,
    connections_default: usize,
    speed_limit_kbps: u64,
    user_agent: String,
    proxy_url: String,
    timeout_secs: u64,
    max_retries: u32,
    antivirus_cmd: String,
    finish_action: String,
    speed_windows_on: bool,
    speed_windows: Vec<SpeedWindow>,
    // Rules
    rename_template: String,
    folder_rules: Vec<FolderRule>,
    /// YouTube helper: use a yt-dlp found on PATH instead of the copy this app
    /// fetches and refreshes itself.
    ytdlp_prefer_path: bool,
    /// Where the helper comes from: "managed" (this app's own copy), "path"
    /// (the first yt-dlp on PATH) or "custom" (an executable the user picked).
    ytdlp_source: String,
    /// The executable picked for "custom"; empty until one is chosen.
    ytdlp_custom_path: String,
    /// ffmpeg: "managed" (fetched on demand), "path", or "custom".
    ffmpeg_source: String,
    /// The ffmpeg executable picked for "custom"; empty until chosen.
    ffmpeg_custom_path: String,
    /// Max simultaneous connections per host across all downloads (0 = off).
    per_host_conns: usize,
    /// Where unfinished downloads are kept (empty = next to the file).
    temp_dir: String,
    /// Play a sound when a download finishes or fails.
    sounds: bool,
    /// Download quota: at most this many MB (0 = off) per `quota_hours`.
    quota_mb: String,
    quota_hours: String,
    /// yt-dlp: save subtitles next to the video, in these languages.
    subtitles: bool,
    subtitle_langs: String,
    // Browser capture (pushed to the extension over its live connection)
    capture_auto: bool,
    /// File extensions to take over from the browser ("zip exe mp4 ..");
    /// empty = every download.
    capture_types: String,
    /// Sites whose downloads stay in the browser (comma separated).
    capture_skip_sites: String,
    /// Smaller files stay in the browser (KB, as text while editing).
    capture_min_kb: String,
    /// Key held while clicking a link to leave it to the browser:
    /// "alt", "shift" or "off".
    capture_skip_key: String,
    /// Browser notification when a download sent from it finishes.
    notify_done: bool,
    /// When the app cannot download a video, the extension downloads it in
    /// the browser instead.
    browser_fallback: bool,
    /// YouTube engine order: "auto", "native" or "ytdlp".
    youtube_engine: String,
    /// X, TikTok and Facebook posts: "auto" (the app's readers first) or
    /// "ytdlp" (`social_engine` in ui.json).
    social_engine: String,
    /// Saved site logins (kept in logins.json, passwords protected).
    logins: Vec<crate::model::SiteLogin>,
    // Updates
    update_check_on: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "dark".to_string(),
            language: "en".to_string(),
            close_to_tray: cfg!(any(windows, target_os = "linux")),
            watch_clipboard: true,
            system_title_bar: crate::platform::frame_unsupported(),
            ui_scale: 100,
            ui_font: String::new(),
            accent: String::new(),
            proxy_mode: "system".into(),
            proxy_pac: String::new(),
            proxy_kind: "http".into(),
            proxy_host: String::new(),
            proxy_port: String::new(),
            proxy_user: String::new(),
            proxy_pass: String::new(),
            proxy_http: true,
            proxy_https: true,
            proxy_from_browser: true,
            sounds_ev: SOUND_EVENTS.iter().map(|(k, _, on)| (*k, *on, String::new())).collect(),
            start_with_windows: cfg!(windows),
            extract_auto: false,
            extract_types: "zip rar 7z".to_string(),
            extract_into_folder: true,
            extract_delete: false,
            archive_passwords: String::new(),
            show_complete: true,
            progress_windows: true,
            double_click_opens: false,
            segmented_progress_bar: false,
            remember_folders: false,
            hide_col_icons: false,
            save_dir: dirs::download_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| crate::model::default_download_dir().to_string_lossy().into_owned()),
            category_folders: true,
            connections_default: 16,
            speed_limit_kbps: 0,
            user_agent: String::new(),
            proxy_url: String::new(),
            timeout_secs: 60,
            max_retries: 5,
            antivirus_cmd: String::new(),
            finish_action: "nothing".to_string(),
            speed_windows_on: false,
            speed_windows: vec![SpeedWindow {
                start: "02:00".to_string(),
                end: "06:00".to_string(),
                limit_kbps: 0,
            }],
            rename_template: "{name}".to_string(),
            folder_rules: default_folder_rules(),
            ytdlp_prefer_path: false,
            ytdlp_source: "managed".to_string(),
            ytdlp_custom_path: String::new(),
            ffmpeg_source: "managed".to_string(),
            ffmpeg_custom_path: String::new(),
            per_host_conns: 0,
            temp_dir: String::new(),
            sounds: false,
            quota_mb: "0".into(),
            quota_hours: "1".into(),
            subtitles: false,
            subtitle_langs: "en.*".into(),
            capture_auto: true,
            capture_types: String::new(),
            capture_skip_sites: String::new(),
            capture_min_kb: "100".to_string(),
            capture_skip_key: "alt".to_string(),
            notify_done: true,
            browser_fallback: true,
            youtube_engine: "auto".to_string(),
            social_engine: "auto".to_string(),
            logins: Vec::new(),
            update_check_on: true,
        }
    }
}

fn ui_path() -> Option<std::path::PathBuf> {
    crate::model::config_dir().map(|p| p.join("ui.json"))
}

fn load() -> Settings {
    let mut s = Settings::default();
    let v: serde_json::Value = ui_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or(serde_json::Value::Null);
    let g = |k: &str| v.get(k);
    let str_in = |k: &str, dst: &mut String| {
        if let Some(x) = g(k).and_then(|x| x.as_str()) {
            if !x.trim().is_empty() {
                *dst = x.to_string();
            }
        }
    };
    str_in("theme", &mut s.theme);
    str_in("language", &mut s.language);
    str_in("save_dir", &mut s.save_dir);
    str_in("user_agent", &mut s.user_agent);
    str_in("proxy_url", &mut s.proxy_url);
    str_in("antivirus_cmd", &mut s.antivirus_cmd);
    str_in("finish_action", &mut s.finish_action);
    str_in("rename_template", &mut s.rename_template);
    if let Some(p) = g("ffmpeg_custom_path").and_then(|v|v.as_str()) { s.ffmpeg_custom_path=p.to_string(); }
    if let Some(b) = g("watch_clipboard").and_then(|x| x.as_bool()) {
        s.watch_clipboard = b;
    }
    if let Some(b) = g("close_to_tray").and_then(|x| x.as_bool()) {
        s.close_to_tray = cfg!(any(windows, target_os = "linux")) && b;
    }
    load_proxy(&mut s, &v);
    str_in("ui_font", &mut s.ui_font);
    str_in("accent", &mut s.accent);
    for ev in s.sounds_ev.iter_mut() {
        // Before the Sounds page one switch covered finished and failed.
        let legacy = if ev.0 == "complete" || ev.0 == "failed" { g("sounds").and_then(|x| x.as_bool()) } else { None };
        if let Some(b) = g(&format!("sound_{}", ev.0)).and_then(|x| x.as_bool()).or(legacy) {
            ev.1 = b;
        }
        if let Some(f) = g(&format!("sound_{}_file", ev.0)).and_then(|x| x.as_str()) {
            ev.2 = f.to_string();
        }
    }
    s.ui_scale = (crate::model::ui_zoom() * 100.0).round() as u32;
    if let Some(b) = g("system_title_bar").and_then(|x| x.as_bool()) {
        s.system_title_bar = b;
    }
    if let Some(b) = g("start_with_windows").and_then(|x| x.as_bool()) {
        s.start_with_windows = cfg!(any(windows, target_os = "linux")) && b;
    }
    if let Some(b) = g("extract_auto").and_then(|x| x.as_bool()) {
        s.extract_auto = b;
    }
    if let Some(x) = g("extract_types").and_then(|x| x.as_str()) {
        s.extract_types = x.to_string();
    }
    if let Some(b) = g("extract_into_folder").and_then(|x| x.as_bool()) {
        s.extract_into_folder = b;
    }
    if let Some(v) = g("archive_passwords").and_then(|x| x.as_str()) {
        s.archive_passwords = v.to_string();
    }
    if let Some(b) = g("extract_delete").and_then(|x| x.as_bool()) {
        s.extract_delete = b;
    }
    if let Some(b) = g("hide_col_icons").and_then(|x| x.as_bool()) {
        s.hide_col_icons = b;
    }
    if let Some(b) = g("show_complete").and_then(|x| x.as_bool()) {
        s.show_complete = b;
    }
    if g("progress_windows_default_v").and_then(|x| x.as_u64()).unwrap_or(0) < 1 {
        // Migrate existing 0.9.14 installs to the restored default once.
        s.progress_windows = true;
    } else if let Some(b) = g("progress_windows").and_then(|x| x.as_bool()) {
        s.progress_windows = b;
    }
    if let Some(b) = g("category_folders").and_then(|x| x.as_bool()) {
        s.category_folders = b;
    }
    if let Some(b) = g("segmented_progress_bar").and_then(|x| x.as_bool()) {
        s.segmented_progress_bar = b;
    }
    if let Some(b) = g("double_click_opens").and_then(|x| x.as_bool()) {
        s.double_click_opens = b;
    }
    if let Some(b) = g("remember_folders").and_then(|x| x.as_bool()) {
        s.remember_folders = b;
    }
    if let Some(b) = g("speed_windows_on").and_then(|x| x.as_bool()) {
        s.speed_windows_on = b;
    }
    if let Some(b) = g("update_check_on").and_then(|x| x.as_bool()) {
        s.update_check_on = b;
    }
    if let Some(b) = g("ytdlp_prefer_path").and_then(|x| x.as_bool()) {
        s.ytdlp_prefer_path = b;
    }
    // Installs from before the three-way choice only carry the checkbox.
    match g("ytdlp_source").and_then(|x| x.as_str()) {
        Some(v @ ("managed" | "path" | "custom")) => s.ytdlp_source = v.to_string(),
        _ => {
            s.ytdlp_source = if s.ytdlp_prefer_path { "path" } else { "managed" }.to_string();
        }
    }
    if let Some(x) = g("ytdlp_custom_path").and_then(|x| x.as_str()) {
        s.ytdlp_custom_path = x.to_string();
    }
    match g("ffmpeg_source").and_then(|x| x.as_str()) {
        Some(v @ ("managed" | "path" | "custom")) => s.ffmpeg_source = v.to_string(),
        // Same migration as the engine: an older install that already has
        // ffmpeg on PATH keeps using it rather than fetching a second copy.
        _ => {
            s.ffmpeg_source = if crate::engine::ffmpeg_on_path().is_some() {
                "path".to_string()
            } else {
                "managed".to_string()
            }
        }
    }
    if let Some(x) = g("ffmpeg_custom_path").and_then(|x| x.as_str()) {
        s.ffmpeg_custom_path = x.to_string();
    }
    s.logins = crate::model::site_logins();
    if let Some(x) = g("temp_dir").and_then(|x| x.as_str()) {
        s.temp_dir = x.to_string();
    }
    if let Some(b) = g("sounds").and_then(|x| x.as_bool()) {
        s.sounds = b;
    }
    if let Some(n) = g("quota_mb").and_then(|x| x.as_u64()) {
        s.quota_mb = n.to_string();
    }
    if let Some(n) = g("quota_hours").and_then(|x| x.as_u64()) {
        s.quota_hours = n.to_string();
    }
    if let Some(b) = g("subtitles").and_then(|x| x.as_bool()) {
        s.subtitles = b;
    }
    if let Some(x) = g("subtitle_langs").and_then(|x| x.as_str()) {
        s.subtitle_langs = x.to_string();
    }
    if let Some(b) = g("capture_auto").and_then(|x| x.as_bool()) {
        s.capture_auto = b;
    }
    if let Some(x) = g("capture_types").and_then(|x| x.as_str()) {
        s.capture_types = x.to_string();
    }
    if let Some(x) = g("capture_skip_sites").and_then(|x| x.as_str()) {
        s.capture_skip_sites = x.to_string();
    }
    if let Some(n) = g("capture_min_kb").and_then(|x| x.as_u64()) {
        s.capture_min_kb = n.to_string();
    }
    match g("capture_skip_key").and_then(|x| x.as_str()) {
        Some(v @ ("alt" | "shift" | "off")) => s.capture_skip_key = v.to_string(),
        _ => {}
    }
    if let Some(b) = g("notify_done").and_then(|x| x.as_bool()) {
        s.notify_done = b;
    }
    if let Some(b) = g("browser_fallback").and_then(|x| x.as_bool()) {
        s.browser_fallback = b;
    }
    if let Some(v @ ("auto" | "ytdlp")) = g("social_engine").and_then(|x| x.as_str()) {
        s.social_engine = v.to_string();
    }
    match g("youtube_engine").and_then(|x| x.as_str()) {
        Some(v @ ("auto" | "native" | "ytdlp")) => s.youtube_engine = v.to_string(),
        _ => {}
    }
    if let Some(n) = g("per_host_conns").and_then(|x| x.as_u64()) {
        s.per_host_conns = (n as usize).clamp(0, 64);
    }
    if let Some(n) = g("connections_default").and_then(|x| x.as_u64()) {
        s.connections_default = (n as usize).clamp(1, 32);
    }
    if let Some(n) = g("speed_limit_kbps").and_then(|x| x.as_u64()) {
        s.speed_limit_kbps = n;
    }
    if let Some(n) = g("timeout_secs").and_then(|x| x.as_u64()) {
        s.timeout_secs = n.clamp(5, 600);
    }
    if let Some(n) = g("max_retries").and_then(|x| x.as_u64()) {
        s.max_retries = (n as u32).clamp(1, 20);
    }
    if let Some(arr) = g("folder_rules").and_then(|x| x.as_array()) {
        let rules: Vec<FolderRule> = arr
            .iter()
            .filter_map(|r| {
                Some(FolderRule {
                    exts: r.get("exts")?.as_str()?.to_string(),
                    folder: r.get("folder")?.as_str()?.to_string(),
                })
            })
            .take(8)
            .collect();
        if !rules.is_empty() {
            s.folder_rules = rules;
        }
    }
    if let Some(arr) = g("speed_windows").and_then(|x| x.as_array()) {
        let wins: Vec<SpeedWindow> = arr
            .iter()
            .filter_map(|r| {
                Some(SpeedWindow {
                    start: r.get("start")?.as_str()?.to_string(),
                    end: r.get("end")?.as_str()?.to_string(),
                    limit_kbps: r.get("limit_kbps")?.as_u64()?,
                })
            })
            .take(6)
            .collect();
        if !wins.is_empty() {
            s.speed_windows = wins;
        }
    }
    s
}

/// "zip, .EXE  mp4" -> "zip exe mp4": lowercase extensions, one space apart.
/// Sound events: (key, label, on by default).
const SOUND_EVENTS: &[(&str, &str, bool)] = &[
    ("complete", "Download complete", true),
    ("failed", "Download failed", true),
    ("queue_start", "Queue processing started", false),
    ("queue_done", "Queue processing finished", false),
];

/// The proxy page's fields, from their own keys or, for settings written
/// before the page existed, from the single `proxy_url`.
fn load_proxy(s: &mut Settings, v: &serde_json::Value) {
    let g = |k: &str| v.get(k).and_then(|x| x.as_str()).map(str::to_string);
    if let Some(mode) = g("proxy_mode") {
        s.proxy_mode = mode;
        s.proxy_pac = g("proxy_pac").unwrap_or_default();
        s.proxy_kind = g("proxy_kind").unwrap_or_else(|| "http".into());
        s.proxy_host = g("proxy_host").unwrap_or_default();
        s.proxy_port = g("proxy_port").unwrap_or_default();
        s.proxy_user = g("proxy_user").unwrap_or_default();
        s.proxy_pass = g("proxy_pass").unwrap_or_default();
        if let Some(list) = g("proxy_protocols") {
            s.proxy_http = list.split(',').any(|p| p == "http");
            s.proxy_https = list.split(',').any(|p| p == "https");
        }
    } else {
        match crate::engine::proxy_choice(&s.proxy_url) {
            crate::engine::ProxyChoice::System => s.proxy_mode = "system".into(),
            crate::engine::ProxyChoice::Direct => s.proxy_mode = "none".into(),
            crate::engine::ProxyChoice::Pac(u) => {
                s.proxy_mode = "pac".into();
                s.proxy_pac = u;
            }
            crate::engine::ProxyChoice::Manual(u) => {
                s.proxy_mode = "manual".into();
                fill_manual(s, &u);
            }
        }
    }
    if let Some(b) = v.get("proxy_from_browser").and_then(|x| x.as_bool()) {
        s.proxy_from_browser = b;
    }
}

/// Split "socks5://user:pass@host:port" into the manual fields.
fn fill_manual(s: &mut Settings, url: &str) {
    let url = if url.contains("://") { url.to_string() } else { format!("http://{url}") };
    let Ok(u) = reqwest::Url::parse(&url) else { return };
    s.proxy_kind = if u.scheme().starts_with("socks") { "socks5".into() } else { "http".into() };
    s.proxy_host = u.host_str().unwrap_or("").to_string();
    s.proxy_port = u.port().map(|p| p.to_string()).unwrap_or_default();
    s.proxy_user = url_decode(u.username());
    s.proxy_pass = url_decode(u.password().unwrap_or(""));
}

fn url_decode(s: &str) -> String {
    url::form_urlencoded::parse(format!("x={s}").as_bytes()).next().map(|(_, v)| v.into_owned()).unwrap_or_default()
}

/// The `proxy_url` value the engine reads, built from the proxy page.
fn proxy_field(s: &Settings) -> String {
    match s.proxy_mode.as_str() {
        "none" => "direct".into(),
        "pac" if !s.proxy_pac.trim().is_empty() => format!("pac:{}", s.proxy_pac.trim()),
        "manual" if !s.proxy_host.trim().is_empty() => {
            let scheme = if s.proxy_kind == "socks5" { "socks5h" } else { "http" };
            let enc = |x: &str| url::form_urlencoded::byte_serialize(x.as_bytes()).collect::<String>();
            let login = if s.proxy_user.is_empty() {
                String::new()
            } else if s.proxy_pass.is_empty() {
                format!("{}@", enc(&s.proxy_user))
            } else {
                format!("{}:{}@", enc(&s.proxy_user), enc(&s.proxy_pass))
            };
            let port = s.proxy_port.trim();
            let port = if port.is_empty() { if s.proxy_kind == "socks5" { "1080" } else { "8080" } } else { port };
            format!("{scheme}://{login}{}:{port}", s.proxy_host.trim())
        }
        _ => String::new(),
    }
}

fn normalize_types(raw: &str) -> String {
    let mut seen = Vec::new();
    for t in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let t = t.trim().trim_start_matches('.').to_ascii_lowercase();
        if !t.is_empty() && t.len() <= 12 && t.chars().all(|c| c.is_ascii_alphanumeric()) && !seen.contains(&t) {
            seen.push(t);
        }
    }
    seen.join(" ")
}

/// Read-modify-write: overlay our keys onto whatever is on disk now.
fn save(s: &Settings) -> bool {
    let _guard=crate::model::fs_lock("ui-settings");
    if !_guard.owned() { return false; }
    let Some(path) = ui_path() else { return false };
    let mut v: serde_json::Value = std::fs::read_to_string(&path)
        .ok()
        .and_then(|d| serde_json::from_str(&d).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let obj = match v.as_object_mut() {
        Some(o) => o,
        None => return false,
    };
    let set = |o: &mut serde_json::Map<String, serde_json::Value>, k: &str, v: serde_json::Value| {
        o.insert(k.to_string(), v);
    };
    set(obj, "theme", s.theme.clone().into());
    set(obj, "language", s.language.clone().into());
    set(obj, "close_to_tray", s.close_to_tray.into());
    set(obj, "watch_clipboard", s.watch_clipboard.into());
    set(obj, "start_with_windows", s.start_with_windows.into());
    set(obj, "system_title_bar", s.system_title_bar.into());
    // Only a size picked here: Save used to write 100 % over the size a 4K
    // screen had been given (issue #70).
    if s.ui_scale != (crate::model::ui_zoom() * 100.0).round() as u32 {
        set(obj, "ui_scale", s.ui_scale.into());
        set(obj, "ui_scale_picked", true.into());
    }
    set(obj, "ui_font", s.ui_font.trim().into());
    set(obj, "accent", s.accent.trim().into());
    set(obj, "extract_auto", s.extract_auto.into());
    set(obj, "extract_types", s.extract_types.clone().into());
    set(obj, "extract_into_folder", s.extract_into_folder.into());
    set(obj, "extract_delete", s.extract_delete.into());
    set(obj, "archive_passwords", s.archive_passwords.trim().into());
    set(obj, "ffmpeg_custom_path", s.ffmpeg_custom_path.clone().into());
    set(obj, "show_complete", s.show_complete.into());
    set(obj, "progress_windows", s.progress_windows.into());
    set(obj, "progress_windows_default_v", 1.into());
    set(obj, "hide_col_icons", s.hide_col_icons.into());
    set(obj, "save_dir", s.save_dir.clone().into());
    set(obj, "category_folders", s.category_folders.into());
    set(obj, "double_click_opens", s.double_click_opens.into());
    set(obj, "segmented_progress_bar", s.segmented_progress_bar.into());
    set(obj, "remember_folders", s.remember_folders.into());
    set(obj, "connections_default", (s.connections_default as u64).into());
    set(obj, "speed_limit_kbps", s.speed_limit_kbps.into());
    set(obj, "user_agent", s.user_agent.clone().into());
    set(obj, "proxy_url", proxy_field(s).into());
    set(obj, "proxy_mode", s.proxy_mode.clone().into());
    set(obj, "proxy_pac", s.proxy_pac.trim().into());
    set(obj, "proxy_kind", s.proxy_kind.clone().into());
    set(obj, "proxy_host", s.proxy_host.trim().into());
    set(obj, "proxy_port", s.proxy_port.trim().into());
    set(obj, "proxy_user", s.proxy_user.clone().into());
    set(obj, "proxy_pass", s.proxy_pass.clone().into());
    let protocols: Vec<&str> = [("http", s.proxy_http), ("https", s.proxy_https)].iter().filter(|p| p.1).map(|p| p.0).collect();
    set(obj, "proxy_protocols", protocols.join(",").into());
    set(obj, "proxy_from_browser", s.proxy_from_browser.into());
    for (k, on, file) in &s.sounds_ev {
        set(obj, &format!("sound_{k}"), (*on).into());
        set(obj, &format!("sound_{k}_file"), file.trim().into());
    }
    set(obj, "timeout_secs", s.timeout_secs.into());
    set(obj, "max_retries", s.max_retries.into());
    set(obj, "antivirus_cmd", s.antivirus_cmd.clone().into());
    set(obj, "finish_action", s.finish_action.clone().into());
    set(obj, "speed_windows_on", s.speed_windows_on.into());
    set(obj, "rename_template", s.rename_template.clone().into());
    set(obj, "ytdlp_prefer_path", s.ytdlp_prefer_path.into());
    set(obj, "ytdlp_source", s.ytdlp_source.clone().into());
    set(obj, "ytdlp_custom_path", s.ytdlp_custom_path.clone().into());
    set(obj, "ffmpeg_source", s.ffmpeg_source.clone().into());
    set(obj, "ffmpeg_custom_path", s.ffmpeg_custom_path.clone().into());
    set(obj, "per_host_conns", (s.per_host_conns as u64).into());
    set(obj, "temp_dir", s.temp_dir.trim().to_string().into());
    if s.logins != crate::model::site_logins() {
        crate::model::save_site_logins(&s.logins);
    }
    // Kept for older builds: on when any download sound is.
    set(obj, "sounds", s.sounds_ev.iter().any(|e| e.1 && (e.0 == "complete" || e.0 == "failed")).into());
    set(obj, "quota_mb", s.quota_mb.trim().parse::<u64>().unwrap_or(0).into());
    set(obj, "quota_hours", s.quota_hours.trim().parse::<u64>().unwrap_or(1).clamp(1, 720).into());
    set(obj, "subtitles", s.subtitles.into());
    set(obj, "subtitle_langs", s.subtitle_langs.trim().to_string().into());
    set(obj, "capture_auto", s.capture_auto.into());
    set(obj, "capture_types", normalize_types(&s.capture_types).into());
    set(obj, "capture_skip_sites", s.capture_skip_sites.trim().to_string().into());
    set(obj, "capture_min_kb", s.capture_min_kb.trim().parse::<u64>().unwrap_or(0).min(10_000_000).into());
    set(obj, "capture_skip_key", s.capture_skip_key.clone().into());
    set(obj, "notify_done", s.notify_done.into());
    set(obj, "browser_fallback", s.browser_fallback.into());
    set(obj, "youtube_engine", s.youtube_engine.clone().into());
    set(obj, "social_engine", s.social_engine.clone().into());
    set(obj, "update_check_on", s.update_check_on.into());
    set(obj, "folder_rules", serde_json::to_value(&s.folder_rules).unwrap_or_default());
    set(
        obj,
        "speed_windows",
        serde_json::to_value(&s.speed_windows).unwrap_or_default(),
    );
    serde_json::to_string_pretty(&v)
        .ok()
        .and_then(|j| crate::model::atomic_write(&path, j.as_bytes()).ok())
        .is_some()
}

struct SettingsApp {
    /// Classic's Options dialog: the open page (see `IDM_PAGES`) and, from
    /// General, a page opened over it (look, helpers, updates, remote).
    idm_page: usize,
    idm_sub: Option<usize>,
    /// What turning portable mode on or off did (shown under the switch).
    portable_note: Option<String>,
    idm: IdmState,
    /// "Find a setting": what is typed, and whether the index of every
    /// page's settings has to be built (on the next frame).
    find: String,
    find_build: bool,
    pane: usize,
    s: Settings,
    centered: bool,
    notice: String,
    browser_msg: String,
    /// Last theme actually applied, so picking one in Appearance repaints
    /// this window at once (and "system" keeps tracking the OS).
    theme_applied: String,
    /// YouTube helper status. Both asking it for a version and re-fetching it
    /// run a process (or a download), so they happen on a worker thread and
    /// the pane shows the last answer.
    ytdlp: Option<crate::engine::YtdlpInfo>,
    ytdlp_msg: String,
    ytdlp_busy: bool,
    /// The app's own JavaScript runtime (Deno) being installed: the answer
    /// is the installed path or the reason it failed.
    deno_rx: Option<std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>>,
    ytdlp_rx: Option<
        std::sync::mpsc::Receiver<(
            String,
            crate::engine::YtdlpInfo,
            crate::engine::FfmpegInfo,
        )>,
    >,
    /// ffmpeg is only used to merge separate video+audio streams; its card
    /// says whether there is one, and how new it is.
    ffmpeg: Option<crate::engine::FfmpegInfo>,
    ffmpeg_msg: String,
    ffmpeg_busy: bool,
    /// The tools install (run on the yt-dlp channel) is writing ffmpeg.
    ffmpeg_installing: bool,
    ffmpeg_rx: Option<std::sync::mpsc::Receiver<(String, crate::engine::FfmpegInfo)>>,
    /// Which plugin cards are expanded (yt-dlp starts open, like the concept).
    plugins_open: [bool; 2],
    // Open/closed state of the Download-Engine cards. The pane is long, so every
    // card starts collapsed: the five heads stay readable at a glance and each
    // section opens on demand.
    open_storage: bool,
    /// Browser Integration -> Capture card expanded.
    open_capture: bool,
    /// Plugins -> YouTube card expanded.
    open_youtube: bool,
    open_social: bool,
    open_perf: bool,
    open_network: bool,
    open_complete: bool,
    open_windows: bool,
    /// Appearance cards (the concept opens both by default).
    open_theme: bool,
    open_window: bool,
    open_progress: bool,
    /// Every font family on this computer and in the app's library, read
    /// once (off this thread) when the Font card first shows.
    font_list: Option<Vec<(String, std::path::PathBuf)>>,
    font_list_rx: Option<std::sync::mpsc::Receiver<Vec<(String, std::path::PathBuf)>>>,
    /// The Font menu's search box.
    font_filter: String,
    /// "From a link…": the box is open, and what it holds.
    font_link_open: bool,
    font_link: String,
    /// A font being downloaded (a recommended one, or from a link).
    font_job: Option<std::sync::mpsc::Receiver<Result<std::path::PathBuf, String>>>,
    font_note: String,
    /// Remote control's port as typed (saved when it is a valid port).
    remote_port: String,
    /// A phone shortcut key just made (shown once).
    phone_key: Option<String>,
    /// Back up and move: the parts ticked for export (see `backup::PARTS`).
    backup_export: Vec<bool>,
    /// A backup picked for import: its file, the parts it holds, which of
    /// them are ticked, and the version that made it.
    backup_import: Option<(std::path::PathBuf, Vec<String>, Vec<bool>, String)>,
    /// What the last export or import did.
    backup_note: String,
    /// Browser Integration cards (Chromium family, Firefox) expanded.
    browser_open: [bool; 2],
    /// Native host registered per browser, asked when the pane first opens
    /// (and again after a repair).
    host_status: Option<Vec<(&'static str, bool)>>,
    /// Updates page cards expanded.
    open_updates: bool,
    open_version: bool,
    /// "Older versions": open, the list, and the one asked about.
    open_older: bool,
    older: Option<Result<Vec<(String, String)>, String>>,
    older_rx: Option<std::sync::mpsc::Receiver<Result<Vec<(String, String)>, String>>>,
    older_ask: String,
}

/// "Save subtitles with videos" and its languages (the same setting on the
/// Downloads page and under Plugins, YouTube).
fn subtitle_rows(ui: &mut Ui, s: &mut Settings, at: &str) {
    switch_row(
        ui,
        &format!("subtitles_{at}"),
        &mut s.subtitles,
        "Save subtitles with videos",
        "A video that has subtitles gets them in a file beside it (Film.en.srt), which video players show by themselves. Works for YouTube, streams and players that load their own subtitles.",
    );
    if s.subtitles {
        let mut c = field_row(ui, &format!("sub_langs_{at}"), "Languages", None, Some("Language codes, comma separated: en, bn, hi. \"all\" takes every one."));
        let w = c.available_width();
        input_box(&mut c, &format!("sub_langs_in_{at}"), &mut s.subtitle_langs, w, true, false, "en.*");
    }
}


/// Probe the helper, and optionally re-download it first, off the UI thread.
/// ffmpeg is asked in the same pass (it also runs a process).
fn ytdlp_probe(
    force: bool,
) -> std::sync::mpsc::Receiver<(String, crate::engine::YtdlpInfo, crate::engine::FfmpegInfo)> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::threads::go(move || {
        let mut msg = String::new();
        if force {
            msg = match crate::engine::ytdlp_refresh_blocking() {
                Ok(p) => format!("Fetched the newest build into {}", p.display()),
                Err(e) => format!("Re-download failed: {e:#}"),
            };
        }
        let info = crate::engine::ytdlp_info();
        let ffmpeg = crate::engine::ffmpeg_info();
        let _ = tx.send((msg, info, ffmpeg));
    });
    rx
}

/// Probe ffmpeg, and optionally re-fetch the app's own copy first, off the UI
/// thread (both run a process; the fetch downloads ~60 MB).
fn ffmpeg_probe(
    force: bool,
) -> std::sync::mpsc::Receiver<(String, crate::engine::FfmpegInfo)> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::threads::go(move || {
        let mut msg = String::new();
        if force {
            msg = match crate::engine::ffmpeg_refresh_blocking() {
                Ok(p) => format!("Fetched ffmpeg into {}", p.display()),
                Err(e) => format!("Re-download failed: {e:#}"),
            };
        }
        let info = crate::engine::ffmpeg_info();
        let _ = tx.send((msg, info));
    });
    rx
}

/// Status plus a latest-release check (and in-place update of the app's own
/// copy), off the UI thread.
fn ytdlp_update_probe(
) -> std::sync::mpsc::Receiver<(String, crate::engine::YtdlpInfo, crate::engine::FfmpegInfo)> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::threads::go(move || {
        let msg = crate::engine::ytdlp_update_check_blocking();
        let _ = tx.send((msg, crate::engine::ytdlp_info(), crate::engine::ffmpeg_info()));
    });
    rx
}

fn ffmpeg_update_probe() -> std::sync::mpsc::Receiver<(String, crate::engine::FfmpegInfo)> {
    let (tx, rx) = std::sync::mpsc::channel();
    crate::threads::go(move || {
        let msg = crate::engine::ffmpeg_update_check_blocking();
        let _ = tx.send((msg, crate::engine::ffmpeg_info()));
    });
    rx
}

/// The native "open file" dialog, for picking a yt-dlp executable.
fn pick_executable() -> Option<std::path::PathBuf> {
    pick_tool("yt-dlp")
}

fn pick_tool(name:&str) -> Option<std::path::PathBuf> {
    let dialog=rfd::FileDialog::new().set_title(format!("Pick {name}"));
    #[cfg(windows)] let dialog=dialog.add_filter("Executable", &["exe"]);
    dialog.pick_file().filter(|p|crate::platform::executable_file(p))
}
fn ffmpeg_install_probe() -> std::sync::mpsc::Receiver<(String,crate::engine::YtdlpInfo,crate::engine::FfmpegInfo)> {
    let (tx,rx)=std::sync::mpsc::channel();
    crate::threads::go(move||{
        let message=match crate::helpers::install_ffmpeg(){Ok(_)=>"FFmpeg and ffprobe installed and ready.".into(),Err(e)=>format!("FFmpeg install failed: {e:#}")};
        let _=tx.send((message,crate::engine::ytdlp_info(),crate::engine::ffmpeg_info()));
    });rx
}

/// The native "open file" dialog, for picking an ffmpeg executable.
fn pick_ffmpeg() -> Option<std::path::PathBuf> {
    let dialog = rfd::FileDialog::new().set_title("Pick an ffmpeg executable");
    #[cfg(windows)]
    let dialog = dialog.add_filter("Executable", &["exe"]);
    dialog.pick_file().filter(|p| crate::platform::executable_file(p))
}

fn install_one(browser: &str) -> String {
    match crate::app::install_native_host(browser) {
        Ok(manifest) => format!("Installed {browser} host ({manifest})"),
        Err(e) => format!("Install failed: {e}"),
    }
}

/// Open Settings at one card (`--card <title>`): scrolled to it and
/// outlined, as a search result is. A right click on a progress bar opens
/// "Progress bar" this way.
pub fn open_at(card: &str) {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.args(["--settings", "--pane", "1", "--card", card]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0000_0008);
    }
    let _ = cmd.spawn();
}

/// Entry point for `--settings`.
/// Settings' state, ready to draw: its own window on the desktop, a
/// full screen inside the app on Android (`android_screen`).
fn build_app(pane: usize) -> SettingsApp {
    // Screenshots and checks: every section open (DOWNLOAD_CRAFT_OPEN_ALL=1).
    let all_open = std::env::var_os("DOWNLOAD_CRAFT_OPEN_ALL").is_some();
    let mut app = SettingsApp {
        portable_note: None,
        pane,
        idm_page: std::env::var("DOWNLOAD_CRAFT_OPTIONS_PAGE").ok().and_then(|v| v.parse().ok()).filter(|p: &usize| *p < IDM_PAGES.len()).unwrap_or(if pane == PANE_REMOTE { IDM_PAGES.len() - 1 } else { 0 }),
        idm_sub: None,
        idm: IdmState::default(),
        find: std::env::var("DOWNLOAD_CRAFT_FIND").unwrap_or_default(),
        find_build: std::env::var("DOWNLOAD_CRAFT_FIND").is_ok(),
        s: load(),
        centered: false,
        notice: String::new(),
        browser_msg: String::new(),
        theme_applied: String::new(),
        ytdlp: None,
        ytdlp_msg: String::new(),
        ytdlp_busy: false,
        deno_rx: None,
        ytdlp_rx: None,
        ffmpeg: None,
        ffmpeg_msg: String::new(),
        ffmpeg_busy: false,
        ffmpeg_installing: false,
        ffmpeg_rx: None,
        plugins_open: [true, false],
        open_storage: false,
        open_capture: true,
        open_youtube: true,
        open_social: true,
        open_perf: false,
        open_network: false,
        open_complete: false,
        open_windows: false,
        open_theme: true,
        open_window: true,
        open_progress: true,
        font_list: None,
        font_list_rx: None,
        font_filter: String::new(),
        font_link_open: false,
        font_link: String::new(),
        font_job: None,
        font_note: String::new(),
        remote_port: crate::model::ui_pref_str("remote_port", ""),
        phone_key: None,
        backup_export: crate::backup::PARTS.iter().map(|p| p.3).collect(),
        backup_import: None,
        backup_note: String::new(),
        browser_open: [true, false],
        host_status: None,
        open_updates: true,
        open_version: true,
        open_older: false,
        older: None,
        older_rx: None,
        older_ask: String::new(),
    };    if all_open {
        app.open_storage = true;
        app.open_perf = true;
        app.open_network = true;
        app.open_complete = true;
        app.open_windows = true;
    }
    app
}

/// Android: Settings as a screen over the list (no second program there).
#[cfg(target_os = "android")]
pub fn android_screen() -> Box<dyn eframe::App> {
    Box::new(build_app(0))
}

/// Settings on Android, open on About.
#[cfg(target_os = "android")]
pub fn android_about() -> Box<dyn eframe::App> {
    let app = build_app(PANE_ABOUT);
    PHONE_LIST.store(false, std::sync::atomic::Ordering::Relaxed);
    Box::new(app)
}

/// Close Settings: its window on the desktop, its screen on Android.
fn close_settings(ctx: &egui::Context) {
    #[cfg(target_os = "android")]
    {
        let _ = ctx;
        crate::android::close_screen();
    }
    #[cfg(not(target_os = "android"))]
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
}

pub fn run() -> eframe::Result<()> {
    // `--pane <n>` opens a page directly (e.g. 2 = Plugins).
    let args: Vec<String> = std::env::args().collect();
    let pane = args
        .iter()
        .position(|a| a == "--pane")
        .and_then(|i| args.get(i + 1))
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|p| *p < PANES.len())
        .unwrap_or(0);
    // On the phone's settings a page asked for opens past the list.
    PHONE_LIST.store(!args.iter().any(|a| a == "--pane"), std::sync::atomic::Ordering::Relaxed);
    let app = build_app(pane);
    if let Some(card) = args.iter().position(|a| a == "--card").and_then(|i| args.get(i + 1)) {
        JUMP.with(|j| *j.borrow_mut() = Some((card.clone(), None)));
    }
    // Separate OS window (own process via `--settings`): never embedded in
    // the main GUI. 640 wide is the concept's window width.
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Download Craft Settings")
        .with_app_id(crate::platform::app_id())
        // A little shorter than the main window's 500 px, so it never
        // stands taller than the window it belongs to.
        .with_inner_size(if classic_look() { [452.0 * settings_scale(), CLASSIC_OPTIONS_H * settings_scale()] } else { [640.0 * settings_scale(), 460.0 * settings_scale()] })
        .with_min_inner_size(if classic_look() { [420.0, 420.0] } else { [560.0, 400.0] })
        .with_resizable(true)
        .with_decorations(crate::platform::system_title_bar());
    if !crate::platform::system_title_bar() {
        let size = if classic_look() { [452.0 * settings_scale(), CLASSIC_OPTIONS_H * settings_scale() + TITLE_H] } else { [640.0 * settings_scale(), 460.0 * settings_scale() + TITLE_H] };
        viewport = viewport.with_inner_size(crate::platform::at_most_screen(size));
    }
    if crate::app::phone_mode() {
        viewport = viewport.with_inner_size([412.0, 860.0]).with_min_inner_size([320.0, 480.0]);
    }
    // Windows 10 (Direct3D, see `framed_direct3d`): the window opens hidden
    // and shows once its first frame is drawn; it flashed white before
    // (issue #29). OpenGL draws nothing into a window started hidden.
    #[cfg(windows)]
    if crate::platform::framed_direct3d() && !crate::platform::software_renderer() {
        viewport = viewport.with_visible(false);
    }
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        "Settings",
        crate::platform::native_options_own_size(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::app::setup_fonts(cc);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

/// Settings' own title bar, like the main window's and Download File Info's:
/// on Windows 10 the frame Windows drew for it fell back to the old "Basic"
/// title bar (pale, boxed buttons) whenever the compositor skipped it (issue
/// #29). The app's borderless windows never show that frame, so Settings is
/// one of them now: drag the bar to move, double-click to maximize, the
/// edges to resize.
fn own_title_bar(ctx: &egui::Context) {
    use egui::viewport::ResizeDirection as Dir;
    let t = tok();
    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    egui::TopBottomPanel::top("settings_title")
        .exact_height(TITLE_H)
        .frame(egui::Frame::new().fill(t.bg))
        .show_separator_line(false)
        .show(ctx, |ui| {
            let bar = ui.max_rect();
            let p = ui.painter().clone();
            p.hline(bar.x_range(), bar.max.y - 0.5, Stroke::new(1.0_f32, t.border));
            crate::dm::dm_mark(&p, Rect::from_center_size(egui::pos2(bar.min.x + 20.0, bar.center().y), egui::vec2(16.0, 16.0)));
            p.stext(egui::pos2(bar.min.x + 36.0, bar.center().y), Align2::LEFT_CENTER, crate::i18n::t("Download Craft Settings"), semi(12.5), t.text);
            let drag_r = bar.with_max_x(bar.max.x - 3.0 * 37.0 - 4.0);
            let drag = ui.interact(drag_r, egui::Id::new("settings_drag"), Sense::click_and_drag());
            if drag.double_clicked() {
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
            } else if drag.drag_started() {
                crate::platform::start_drag(ctx);
            }
            use crate::dm::WinBtn;
            match crate::dm::title_buttons(ui, bar.max.x - 4.0, bar.center().y, &[WinBtn::Minimize, WinBtn::Maximize(max), WinBtn::Close], "settings") {
                Some(WinBtn::Minimize) => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
                Some(WinBtn::Maximize(_)) => ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max)),
                Some(WinBtn::Close) => close_settings(ctx),
                None => {}
            }
        });
    // The edges resize the window (no frame to grab), through Windows'
    // own size loop (issue #28).
    if max {
        return;
    }
    let Some(q) = ctx.input(|i| i.pointer.hover_pos()) else { return };
    let r = ctx.screen_rect();
    let (z, c) = (5.0, 12.0);
    let zone = |a: egui::Pos2, b: egui::Pos2| Rect::from_min_max(a, b);
    let zones = [
        (zone(r.min, egui::pos2(r.min.x + c, r.min.y + c)), Dir::NorthWest, egui::CursorIcon::ResizeNorthWest),
        (zone(egui::pos2(r.max.x - c, r.min.y), egui::pos2(r.max.x, r.min.y + c)), Dir::NorthEast, egui::CursorIcon::ResizeNorthEast),
        (zone(egui::pos2(r.min.x, r.max.y - c), egui::pos2(r.min.x + c, r.max.y)), Dir::SouthWest, egui::CursorIcon::ResizeSouthWest),
        (zone(egui::pos2(r.max.x - c, r.max.y - c), r.max), Dir::SouthEast, egui::CursorIcon::ResizeSouthEast),
        (zone(egui::pos2(r.min.x + c, r.min.y), egui::pos2(r.max.x - c, r.min.y + z)), Dir::North, egui::CursorIcon::ResizeNorth),
        (zone(egui::pos2(r.min.x + c, r.max.y - z), egui::pos2(r.max.x - c, r.max.y)), Dir::South, egui::CursorIcon::ResizeSouth),
        (zone(egui::pos2(r.min.x, r.min.y + c), egui::pos2(r.min.x + z, r.max.y - c)), Dir::West, egui::CursorIcon::ResizeWest),
        (zone(egui::pos2(r.max.x - z, r.min.y + c), egui::pos2(r.max.x, r.max.y - c)), Dir::East, egui::CursorIcon::ResizeEast),
    ];
    for (rect, dir, icon) in zones {
        if rect.contains(q) {
            ctx.set_cursor_icon(icon);
            if ctx.input(|i| i.pointer.primary_pressed()) {
                crate::platform::begin_resize(ctx, dir);
            }
            return;
        }
    }
}

/// Height of Settings' own title bar.
const TITLE_H: f32 = 36.0;

/// Classic's Options window height: every page fits in it.
const CLASSIC_OPTIONS_H: f32 = 510.0;

/// Smallest and largest interface size, in percent (Appearance → Interface size).
const UI_SCALE_MIN: u32 = 75;
const UI_SCALE_MAX: u32 = 300;

/// The saved interface size as a zoom factor: Settings follows it too
/// (issue #10), not only the main window.
fn settings_scale() -> f32 {
    // Read at most twice a second: it was read from disk on every frame.
    static LAST: std::sync::Mutex<Option<(std::time::Instant, f32)>> = std::sync::Mutex::new(None);
    if let Ok(g) = LAST.lock() {
        if let Some((at, v)) = *g {
            if at.elapsed() < std::time::Duration::from_millis(500) {
                return v;
            }
        }
    }
    let v = read_settings_scale();
    if let Ok(mut g) = LAST.lock() {
        *g = Some((std::time::Instant::now(), v));
    }
    v
}

fn read_settings_scale() -> f32 {
    // Not so large that its list and its Save button no longer fit.
    crate::platform::zoom_that_fits(crate::model::ui_zoom(), egui::vec2(560.0, 445.0))
}

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::platform::frame_cap(ctx);
        // The saved interface size (what Save stored), not the slider being
        // dragged: the window would otherwise jump under the pointer.
        let zoom = if cfg!(target_os = "android") { 1.12 } else { settings_scale() };
        if (ctx.zoom_factor() - zoom).abs() > 0.001 {
            ctx.set_zoom_factor(zoom);
        }
        if let Some(text) = crate::i18n::take_font_text() {
            crate::fonts::ensure_text(ctx, &text);
        }
        // Register the native handle once so the title bar can follow the
        // theme (this is its own process, same helper as the main window).
        {
            use raw_window_handle::HasWindowHandle;
            if let Ok(handle) = frame.window_handle() {
                if let raw_window_handle::RawWindowHandle::Win32(w) = handle.as_raw() {
                    crate::tray::set_hwnd(w.hwnd.get());
                }
            }
        }
        // Opened hidden (Windows 10): shown once its first frame is drawn.
        // On a window that is already showing this changes nothing.
        {
            static SHOWN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            let n = SHOWN.load(std::sync::atomic::Ordering::Relaxed);
            if n < 3 {
                SHOWN.store(n + 1, std::sync::atomic::Ordering::Relaxed);
                if n == 2 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                }
                ctx.request_repaint();
            }
        }
        let resolved = format!(
            "{}:{}",
            self.s.theme,
            crate::app::theme_is_dark(ctx, &self.s.theme)
        );
        if self.theme_applied != resolved {
            crate::app::apply_theme(ctx, &self.s.theme);
            crate::tray::theme_caption(crate::app::theme_is_dark(ctx, &self.s.theme));
            self.theme_applied = resolved;
        }
        // Come to the front while placing: opened from the main window, the
        // new process otherwise stayed behind it (as the complete dialog did).
        if !self.centered {
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        // Centred on the screen by the window's real size (Classic's is not
        // the concept's 640 x 520).
        let size = ctx.input(|i| i.viewport().outer_rect.map(|r| r.size())).filter(|s| s.x > 100.0).unwrap_or_else(|| {
            if classic_look() { egui::vec2(452.0, CLASSIC_OPTIONS_H + 32.0) * settings_scale() } else { egui::vec2(640.0, 492.0) * settings_scale() }
        });
        if !self.centered && crate::model::center_window(ctx, size) {
            self.centered = true;
        }
        // The helpers' status is asked for when the pane is first opened,
        // together with a check against their latest releases (the app's own
        // copies are updated in place; the user's copies are only reported).
        if self.pane == PANE_YTDLP && self.ytdlp.is_none() && self.ytdlp_rx.is_none() {
            self.ytdlp_rx = Some(ytdlp_update_probe());
            self.ytdlp_busy = true;
            if self.ffmpeg_rx.is_none() {
                self.ffmpeg_rx = Some(ffmpeg_update_probe());
                self.ffmpeg_busy = true;
            }
        }
        if let Some(rx) = &self.deno_rx {
            if let Ok(res) = rx.try_recv() {
                self.deno_rx = None;
                self.ytdlp_msg = match res {
                    Ok(_) => "JavaScript runtime installed (Deno) — YouTube's player challenges are solved now.".into(),
                    Err(e) => format!("Could not install the JavaScript runtime: {e}"),
                };
                // Re-read the status so the Runtime chip shows it.
                if self.ytdlp_rx.is_none() {
                    self.ytdlp_rx = Some(ytdlp_probe(false));
                    self.ytdlp_busy = true;
                }
            }
        }
        if let Some(rx) = &self.ytdlp_rx {
            if let Ok((msg, info, ffmpeg)) = rx.try_recv() {
                if !msg.is_empty() {
                    self.ytdlp_msg = msg;
                }
                self.ytdlp = Some(info);
                self.ffmpeg = Some(ffmpeg);
                self.ytdlp_rx = None;
                self.ytdlp_busy = false;
                self.ffmpeg_installing = false;
            }
        }
        if let Some(rx) = &self.ffmpeg_rx {
            if let Ok((msg, info)) = rx.try_recv() {
                if !msg.is_empty() {
                    self.ffmpeg_msg = msg;
                }
                self.ffmpeg = Some(info);
                self.ffmpeg_rx = None;
                self.ffmpeg_busy = false;
            }
        }

        // A phone: its own screen layout (no window title bar or side rail).
        if crate::app::phone_mode() {
            self.phone_frame(ctx);
            return;
        }
        if !crate::platform::system_title_bar() {
            own_title_bar(ctx);
        }
        let t = tok();
        CLASSIC.store(crate::skins::active() == "classic" && classic_options(), std::sync::atomic::Ordering::Relaxed);
        if classic() {
            self.classic_frame(ctx);
            if self.ytdlp_busy || self.ffmpeg_busy {
                ctx.request_repaint_after(std::time::Duration::from_millis(200));
            }
            return;
        }
        // "Find a setting": read every page once, out of sight, to learn the
        // words of its settings. That frame draws no page (the same widgets
        // twice in one frame would clash).
        let building = self.find_build;
        if building {
            self.find_build = false;
            INDEX.with(|i| i.borrow_mut().clear());
            egui::Area::new(egui::Id::new("settings_find_index"))
                .fixed_pos(egui::pos2(-30000.0, -30000.0))
                .show(ctx, |ui| {
                    ui.set_width(520.0);
                    for i in 0..PANES.len() {
                        INDEXING.with(|c| c.set(Some(i)));
                        match i {
                            0 => skip_cards(REMOTE_CARDS, || self.pane_appearance(ui)),
                            PANE_REMOTE => {
                                h2(ui, "Remote control");
                                // Up into the room Appearance's own (hidden) heading keeps.
                                ui.add_space(-26.0);
                                only_cards(REMOTE_CARDS, || self.pane_appearance(ui))
                            }
                            1 => self.pane_progress_bar(ui),
                            2 => self.pane_complete_window(ui),
                            3 => self.pane_engine(ui),
                            PANE_YTDLP => self.pane_plugins(ui),
                            5 => self.pane_browser(ui),
                            6 => self.pane_proxy(ui),
                            7 => self.pane_rules(ui),
                            8 => self.pane_sounds(ui),
                            _ => self.pane_updates(ui),
                        }
                    }
                    INDEXING.with(|c| c.set(None));
                });
            ctx.request_repaint();
        }
        // One manual composition instead of three nested panels: the concept
        // has a fixed rail border, a full-width footer rule and a 20 px content
        // inset, all of which are easier to hit exactly with rects.
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                let full = ui.max_rect();
                let foot_h = 49.0;
                let rail_w = 168.0;
                let foot = Rect::from_min_max(
                    egui::pos2(full.left(), full.bottom() - foot_h),
                    full.max,
                );
                let rail =
                    Rect::from_min_max(full.min, egui::pos2(full.left() + rail_w, foot.top()));
                let body = Rect::from_min_max(
                    egui::pos2(rail.right(), full.top()),
                    egui::pos2(full.right(), foot.top()),
                );

                let p = ui.painter();
                p.rect_filled(full, 0.0, t.bg);
                p.vline(rail.right(), rail.y_range(), Stroke::new(1.0_f32, t.border));
                p.hline(full.x_range(), foot.top(), Stroke::new(1.0_f32, t.border));

                // ---- rail ----
                let mut rail_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(rail.shrink(8.0))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                rail_ui.spacing_mut().item_spacing = Vec2::new(8.0, 2.0);
                {
                    let w = rail_ui.available_width();
                    let before = self.find.is_empty();
                    input_box(&mut rail_ui, "find_setting", &mut self.find, w, false, false, crate::i18n::t("Find a setting"));
                    if before && !self.find.is_empty() && INDEX.with(|i| i.borrow().is_empty()) {
                        self.find_build = true;
                    }
                    rail_ui.add_space(8.0);
                }
                if self.find.trim().is_empty() {
                    for (i, (glyph, name)) in PANES.iter().enumerate() {
                        if rail_item(&mut rail_ui, glyph, name, self.pane == i) {
                            self.pane = i;
                        }
                    }
                } else if let Some((pane, card)) = self.find_results(&mut rail_ui) {
                    self.pane = pane;
                    JUMP.with(|j| *j.borrow_mut() = Some((card, None)));
                    self.find.clear();
                }

                // ---- footer ----
                let mut foot_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(foot.shrink2(Vec2::new(14.0, 10.0)))
                        .layout(egui::Layout::left_to_right(egui::Align::Center)),
                );
                foot_ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                // Save (the accent, blue by default) sits right beside Close;
                // its message reads on the left.
                if !self.notice.is_empty() {
                    txt(&mut foot_ui, self.notice.as_str(), reg(10.0), t.muted);
                }
                let mut save_now = false;
                foot_ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if button(ui, "Close", false).clicked() {
                        close_settings(ctx);
                    }
                    if button(ui, "Save", true).clicked() {
                        save_now = true;
                    }
                    // Classic look: back to its tabbed Options dialog.
                    if crate::skins::active() == "classic" && button(ui, "Classic view", false).clicked() {
                        set_classic_options(ctx, true);
                    }
                });
                if save_now {
                    let saved=save(&self.s);
                    if saved && self.ytdlp_rx.is_none() {self.ytdlp_rx=Some(ytdlp_probe(false));self.ytdlp_busy=true;}
                    self.notice = if saved {
                        "Saved (the main app picks it up live)".to_string()
                    } else {
                        "Could not write settings.".to_string()
                    };
                }

                // ---- content ----
                let mut body_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(body.shrink2(Vec2::new(20.0, 16.0)))
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                body_ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                let pane = self.pane;
                if building {
                    return;
                }
                egui::ScrollArea::vertical()
                    .id_salt(("settings_scroll", pane))
                    .auto_shrink([false, false])
                    .show(&mut body_ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                        match pane {
                            0 => skip_cards(REMOTE_CARDS, || self.pane_appearance(ui)),
                            PANE_REMOTE => {
                                h2(ui, "Remote control");
                                // Up into the room Appearance's own (hidden) heading keeps.
                                ui.add_space(-26.0);
                                only_cards(REMOTE_CARDS, || self.pane_appearance(ui))
                            }
                            1 => self.pane_progress_bar(ui),
                            2 => self.pane_complete_window(ui),
                            3 => self.pane_engine(ui),
                            PANE_YTDLP => self.pane_plugins(ui),
                            5 => self.pane_browser(ui),
                            6 => self.pane_proxy(ui),
                            7 => self.pane_rules(ui),
                            8 => self.pane_sounds(ui),
                            _ => self.pane_updates(ui),
                        }
                        ui.add_space(16.0);
                    });
            });

        // The plugin probe runs on a worker thread: keep repainting while it
        // is pending so its answer appears without a mouse move.
        if self.ytdlp_busy || self.ffmpeg_busy {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}


impl SettingsApp {
    /// Settings on a phone: a top bar with Back and the page's name, the
    /// list of pages (big rows) or one page across the whole width, and
    /// Save at the bottom. Android's Back goes from a page to the list, then
    /// closes Settings.
    fn phone_frame(&mut self, ctx: &egui::Context) {
        // "Type → folder": the phone's own letters have no arrow.
        crate::fonts::ensure_text(ctx, "\u{2192}");
        use std::sync::atomic::Ordering::Relaxed;
        let t = tok();
        ctx.style_mut(|s| {
            s.spacing.interact_size.y = 36.0;
            s.spacing.button_padding = Vec2::new(12.0, 8.0);
        });
        if !PHONE_PANES.contains(&self.pane) {
            self.pane = PHONE_PANES[0];
            PHONE_LIST.store(true, Relaxed);
        }
        let mut list = PHONE_LIST.load(Relaxed);
        let back_key = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack));
        if back_key && !list {
            #[cfg(target_os = "android")]
            crate::android::back_used();
            PHONE_LIST.store(true, Relaxed);
            list = true;
        }
        let mut go_back = false;
        egui::TopBottomPanel::top("phone_settings_top")
            .exact_height(60.0)
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin::symmetric(8, 0)))
            .show_separator_line(false)
            .show(ctx, |ui| {
                let r = ui.max_rect();
                let b = Rect::from_center_size(egui::pos2(r.left() + 24.0, r.center().y), Vec2::splat(44.0));
                let resp = ui.interact(b, egui::Id::new("phone_settings_back"), Sense::click());
                let p = ui.painter();
                if resp.is_pointer_button_down_on() {
                    p.circle_filled(b.center(), 22.0, t.hover);
                }
                // A left arrow.
                let c = b.center();
                let st = Stroke::new(2.4_f32, t.text);
                p.line_segment([c + Vec2::new(8.0, 0.0), c + Vec2::new(-8.0, 0.0)], st);
                p.line_segment([c + Vec2::new(-8.0, 0.0), c + Vec2::new(-1.0, -7.0)], st);
                p.line_segment([c + Vec2::new(-8.0, 0.0), c + Vec2::new(-1.0, 7.0)], st);
                let title = if list { crate::i18n::t("Settings") } else { crate::i18n::t(phone_pane(self.pane).1) };
                p.stext(egui::pos2(b.right() + 10.0, r.center().y), Align2::LEFT_CENTER, title, semi(19.0), t.text);
                if resp.clicked() {
                    go_back = true;
                }
            });
        if go_back {
            if list {
                close_settings(ctx);
            } else {
                PHONE_LIST.store(true, Relaxed);
            }
            return;
        }
        let mut save_now = false;
        // These two have nothing to save.
        if list || !matches!(self.pane, PANE_ABOUT | PANE_YTDLP) {
        egui::TopBottomPanel::bottom("phone_settings_foot")
            .exact_height(if self.notice.is_empty() { 72.0 } else { 96.0 })
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin { left: 16, right: 16, top: 8, bottom: 12 }))
            .show_separator_line(true)
            .show(ctx, |ui| {
                if !self.notice.is_empty() {
                    ui.label(egui::RichText::new(&self.notice).size(13.0).color(t.muted));
                    ui.add_space(4.0);
                }
                let w = ui.available_width();
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 48.0), Sense::click());
                let fill = if resp.is_pointer_button_down_on() { wash(t.accent, 200) } else { t.accent };
                ui.painter().rect_filled(rect, 24.0, fill);
                ui.painter().stext(rect.center(), Align2::CENTER_CENTER, crate::i18n::t("Save"), semi(16.0), Color32::WHITE);
                if resp.clicked() {
                    save_now = true;
                }
            });
        }
        if save_now {
            let saved = save(&self.s);
            self.notice = if saved { "Saved".to_string() } else { "Could not write settings.".to_string() };
        }
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(t.bg).inner_margin(egui::Margin { left: 12, right: 12, top: 4, bottom: 0 }))
            .show(ctx, |ui| {
                if list {
                    egui::ScrollArea::vertical().id_salt("phone_settings_list").auto_shrink([false, false]).show(ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(0.0, 6.0);
                        for &i in PHONE_PANES {
                            let (glyph, name) = phone_pane(i);
                            let w = ui.available_width();
                            let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 58.0), Sense::click());
                            let p = ui.painter();
                            p.rect_filled(rect, 14.0, if resp.is_pointer_button_down_on() { t.hover } else { t.card });
                            let ic = egui::pos2(rect.left() + 28.0, rect.center().y);
                            if glyph.chars().count() == 1 {
                                p.stext(ic, Align2::CENTER_CENTER, glyph, crate::fonts::icon(20.0), t.accent);
                            } else {
                                crate::app::line_icon(p, ic, 20.0, glyph, t.accent);
                            }
                            p.stext(egui::pos2(rect.left() + 56.0, rect.center().y), Align2::LEFT_CENTER, crate::i18n::t(name), reg(16.0), t.text);
                            // A chevron.
                            let c = egui::pos2(rect.right() - 20.0, rect.center().y);
                            let st = Stroke::new(2.0_f32, t.muted);
                            p.line_segment([c + Vec2::new(-3.0, -6.0), c + Vec2::new(3.0, 0.0)], st);
                            p.line_segment([c + Vec2::new(3.0, 0.0), c + Vec2::new(-3.0, 6.0)], st);
                            if resp.clicked() {
                                self.pane = i;
                                PHONE_LIST.store(false, Relaxed);
                            }
                        }
                        ui.add_space(10.0);
                        hint(ui, "Settings that are only about the PC (its windows, the browser extension) are not shown on the phone.");
                    });
                } else {
                    let pane = self.pane;
                    egui::ScrollArea::vertical()
                        .id_salt(("phone_settings_scroll", pane))
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_max_width(ui.available_width());
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                            match pane {
                                0 => skip_cards(REMOTE_CARDS, || self.pane_appearance(ui)),
                                PANE_LAYOUT => {
                                    shared_links_card(ui);
                                    failed_downloads_card(ui);
                                    download_cards(ui);
                                }
                                3 => self.pane_engine(ui),
                                6 => self.pane_proxy(ui),
                                PANE_REMOTE => phone_remote_page(ui),
                                PANE_YTDLP => self.phone_tools_page(ui),
                                PANE_ABOUT => self.phone_about_page(ui),
                                _ => self.pane_rules(ui),
                            }
                            ui.add_space(24.0);
                            keep_typing_in_view(ui);
                        });
                }
            });
    }

    /// The phone's yt-dlp and FFmpeg page: which yt-dlp is here, how new it
    /// is and a check for a newer one; and why there is no FFmpeg to update.
    fn phone_tools_page(&mut self, ui: &mut Ui) {
        let t = tok();
        let panel = |ui: &mut Ui, f: &mut dyn FnMut(&mut Ui)| {
            egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(16.0).inner_margin(16.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                f(ui);
            });
        };
        ui.add_space(10.0);
        let mut ask = false;
        let here = self.ytdlp.as_ref().and_then(|i| i.version.clone()).or_else(|| {
            // Read out of the file: asking the program takes seconds.
            let id = egui::Id::new("phone_ytdlp_version");
            ui.data(|d| d.get_temp::<Option<String>>(id)).unwrap_or_else(|| {
                let v = crate::engine::ytdlp_managed_path().and_then(|p| crate::engine::version_inside(&p));
                ui.data_mut(|d| d.insert_temp(id, v.clone()));
                v
            })
        });
        panel(ui, &mut |ui| {
            wrapped(ui, "yt-dlp", semi(16.0), t.text);
            ui.add_space(4.0);
            if cfg!(all(target_os = "android", target_pointer_width = "32")) {
                wrapped(ui, "yt-dlp does not run on 32-bit phones. The app's own readers for YouTube, Facebook, TikTok and X work here.", reg(13.0), t.muted);
                return;
            }
            let line = match &here {
                Some(v) => format!("Version {v}"),
                None if self.ytdlp_busy => "Looking\u{2026}".to_string(),
                None if self.ytdlp.as_ref().is_some_and(|i| i.path.is_some()) => "It is here; its version could not be read.".to_string(),
                None => "Not here yet. It is fetched the first time a site needs it.".to_string(),
            };
            wrapped(ui, line, reg(14.0), t.text);
            let said = if self.ytdlp_busy {
                "Checking for a newer version\u{2026}".to_string()
            } else if self.ytdlp_msg.starts_with("Fetched") {
                "The newest version is in.".to_string()
            } else {
                self.ytdlp_msg.clone()
            };
            if !said.is_empty() {
                ui.add_space(4.0);
                wrapped(ui, said, reg(13.0), t.muted);
            }
            ui.add_space(4.0);
            wrapped(ui, "Reads the sites the app cannot read by itself. It looks for a new version once a day and updates by itself.", reg(13.0), t.muted);
            ui.add_space(14.0);
            if self.ytdlp_busy {
                ui.vertical_centered(|ui| ui.add(egui::Spinner::new().size(24.0).color(t.accent)));
            } else if phone_button(ui, if here.is_some() { "Check for a new version" } else { "Get it now" }, true) {
                ask = true;
            }
        });
        if ask && self.ytdlp_rx.is_none() {
            self.ytdlp_msg.clear();
            self.ytdlp_rx = Some(if here.is_some() { ytdlp_update_probe() } else { ytdlp_probe(true) });
            self.ytdlp_busy = true;
        }
        if self.ytdlp_busy {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        ui.add_space(10.0);
        panel(ui, &mut |ui| {
            wrapped(ui, "FFmpeg", semi(16.0), t.text);
            ui.add_space(4.0);
            wrapped(ui, "Built in: nothing to install or update", reg(14.0), t.text);
            ui.add_space(4.0);
            wrapped(
                ui,
                "On a PC the app uses the FFmpeg program. On a phone the app does that work itself: it joins picture and sound (MP4 and WebM) and makes MP3 and AAC files. These parts are renewed with the app.",
                reg(13.0),
                t.muted,
            );
            ui.add_space(4.0);
            wrapped(ui, format!("Download Craft {}", crate::model::APP_VERSION), reg(13.0), t.muted);
        });
    }

    /// The phone's About page: the version, updates (check, how far the
    /// download is, install) and the project's pages.
    fn phone_about_page(&mut self, ui: &mut Ui) {
        use crate::app::phone_update as upd;
        const REPO: &str = "https://github.com/hungry-detective/downloadcraft";
        let t = tok();
        ui.add_space(14.0);
        let tex = ui.data(|d| d.get_temp::<egui::TextureHandle>(egui::Id::new("about_icon"))).or_else(|| {
            let img = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok()?;
            let img = egui::ColorImage::from_rgba_unmultiplied([img.width as usize, img.height as usize], &img.rgba);
            let tex = ui.ctx().load_texture("about_icon", img, egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear)));
            ui.data_mut(|d| d.insert_temp(egui::Id::new("about_icon"), tex.clone()));
            Some(tex)
        });
        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 132.0), Sense::hover());
        let c = r.center().x;
        if let Some(tex) = tex {
            let at = Rect::from_center_size(egui::pos2(c, r.top() + 38.0), Vec2::splat(72.0));
            ui.painter().image(tex.id(), at, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        ui.painter().stext(egui::pos2(c, r.top() + 94.0), Align2::CENTER_CENTER, "Download Craft", semi(20.0), t.text);
        ui.painter().stext(egui::pos2(c, r.top() + 118.0), Align2::CENTER_CENTER, &format!("Version {}", crate::model::APP_VERSION), reg(13.5), t.muted);
        ui.add_space(12.0);

        let u = upd::now();
        egui::Frame::new().fill(t.card).stroke(Stroke::new(1.0_f32, t.border)).corner_radius(16.0).inner_margin(16.0).show(ui, |ui| {
            ui.set_width(ui.available_width());
            wrapped(ui, u.title(), semi(16.0), t.text);
            let detail = u.detail();
            if !detail.is_empty() {
                ui.add_space(4.0);
                wrapped(ui, detail, reg(13.0), t.muted);
            }
            if u.busy() {
                ui.add_space(12.0);
                let (bar, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
                crate::app::phone_flow::whole_bar(ui.painter(), bar, u.share(), true, true, ui.input(|i| i.time) as f32);
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
            } else {
                ui.add_space(14.0);
                // Found, ready or failed on the way: go on. Else: check.
                match u.button().filter(|_| !u.tag.is_empty()) {
                    Some(word) => {
                        if phone_button(ui, word, true) {
                            upd::ask(true);
                        }
                    }
                    None => {
                        if phone_button(ui, "Check for updates", true) {
                            upd::ask(false);
                        }
                    }
                }
                // The answer comes from the app underneath.
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(300));
            }
            ui.add_space(14.0);
            let mut on = self.s.update_check_on;
            if switch_row(ui, "phone_update_check", &mut on, "Check by itself", "Twice a day. Nothing is installed without asking you.") || on != self.s.update_check_on {
                self.s.update_check_on = on;
                crate::model::ui_pref_set_bool("update_check_on", on);
            }
        });
        // The backup reader, which renews itself apart from the app.
        if cfg!(all(target_os = "android", target_pointer_width = "64")) {
            let id = egui::Id::new("about_ytdlp");
            let line = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_else(|| {
                let v = crate::engine::ytdlp_managed_path().and_then(|p| crate::engine::version_inside(&p));
                let line = match v {
                    Some(v) => format!("yt-dlp {v}. It updates by itself, once a day."),
                    None => "yt-dlp is fetched the first time a site needs it.".to_string(),
                };
                ui.data_mut(|d| d.insert_temp(id, line.clone()));
                line
            });
            ui.add_space(10.0);
            ui.vertical_centered(|ui| hint(ui, &line));
        }
        ui.add_space(12.0);
        for (label, url) in [
            ("What's new", format!("{REPO}/releases/latest")),
            ("Report a problem", format!("{REPO}/issues")),
            ("Download Craft on GitHub", REPO.to_string()),
            ("Licenses", format!("{REPO}/blob/master/NOTICE.md")),
        ] {
            if phone_button(ui, label, false) {
                crate::platform::open_url(&url);
            }
            ui.add_space(8.0);
        }
    }

    /// "Find a setting" results in the rail: each the setting's words and,
    /// under them, its page and card. Returns the (page, card) clicked.
    fn find_results(&mut self, ui: &mut Ui) -> Option<(usize, String)> {
        let t = tok();
        let q = self.find.trim().to_lowercase();
        let all = INDEX.with(|i| i.borrow().clone());
        if all.is_empty() {
            hint(ui, "Searching…");
            return None;
        }
        let mut seen = std::collections::HashSet::new();
        let mut scored: Vec<(i32, &(usize, String, String, String))> = all
            .iter()
            .filter_map(|e| {
                let (p, card, text, extra) = e;
                let page = format!("{} {}", PANES[*p].1, crate::i18n::t(PANES[*p].1));
                let card2 = format!("{} {}", card, crate::i18n::t(card));
                find_score(&q, &page, &card2, text, extra).map(|s| (s, e))
            })
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0));
        let hits: Vec<&(usize, String, String, String)> = scored
            .into_iter()
            .map(|(_, e)| e)
            .filter(|(p, card, text, _)| seen.insert((*p, card.clone(), text.clone())))
            .take(20)
            .collect();
        if hits.is_empty() {
            hint(ui, "No setting by that name");
            return None;
        }
        let mut picked = None;
        let w = ui.available_width();
        for (pane, card, text, _) in hits {
            let where_ = format!("{} \u{203a} {}", crate::i18n::t(PANES[*pane].1), crate::i18n::t(card));
            let (tf, tc) = legible(text, reg(11.0), t.text);
            let (wf, wc) = legible(&where_, reg(9.5), t.muted);
            let tsz = crate::shaped::measure(ui.painter(), text, &tf, Some(w - 12.0));
            let wsz = crate::shaped::measure(ui.painter(), &where_, &wf, Some(w - 12.0));
            let (r, resp) = ui.allocate_exact_size(Vec2::new(w, tsz.y + wsz.y + 10.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            if resp.hovered() {
                ui.painter().rect_filled(r, 6.0, t.hover);
            }
            crate::shaped::paint(ui.painter(), egui::pos2(r.left() + 6.0, r.top() + 4.0), text, &tf, tc, Some(w - 12.0));
            crate::shaped::paint(ui.painter(), egui::pos2(r.left() + 6.0, r.top() + 5.0 + tsz.y), &where_, &wf, wc, Some(w - 12.0));
            if resp.clicked() {
                picked = Some((*pane, card.clone()));
            }
        }
        picked
    }

    /// Classic: the Options dialog of a classic download manager, laid out
    /// control for control like one: two rows of tabs (the row holding the
    /// open tab sits by the page), a picture and the page's subject at the
    /// top, small group boxes, check boxes, radio buttons, list views and
    /// push buttons, OK and Help at the bottom. Every control is a real
    /// setting; settings this app has beyond those pages open from buttons
    /// on the page they belong to.
    fn classic_frame(&mut self, ctx: &egui::Context) {
        let t = tok();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(c_field()).inner_margin(egui::Margin::ZERO))
            .show(ctx, |ui| {
                ui.spacing_mut().interact_size.y = C_H;
                let full = ui.max_rect();
                let foot_h = 38.0;
                let pad = 8.0;
                let p = ui.painter().clone();
                p.rect_filled(full, 0.0, c_field());

                // ---- the tabs: one flowing row (two when they do not fit),
                // the open one a soft tint ----
                let tab_h = 22.0;
                let tab_font = reg(C_FONT);
                let mut x = full.left() + pad;
                let mut y = full.top() + 6.0;
                let right = full.right() - pad;
                for page in 0..IDM_PAGES.len() {
                    let on = self.idm_page == page;
                    let label = crate::i18n::t(IDM_PAGES[page].0);
                    let (font, _) = legible(label, if on { crate::fonts::semi(C_FONT) } else { tab_font.clone() }, t.text);
                    let tsz = crate::shaped::measure(&p, label, &font, None);
                    let w = tsz.x + 18.0;
                    if x + w > right && x > full.left() + pad {
                        x = full.left() + pad;
                        y += tab_h + 2.0;
                    }
                    let r = Rect::from_min_size(egui::pos2(x, y), egui::vec2(w, tab_h));
                    let resp = ui.interact(r, ui.id().with(("idm_tab", page)), Sense::click());
                    let round = egui::CornerRadius { nw: 6, ne: 6, sw: 0, se: 0 };
                    if on {
                        p.rect_filled(r, round, blend(c_field(), t.accent, 0.14));
                    } else if resp.hovered() {
                        p.rect_filled(r, round, blend(c_field(), t.accent, 0.06));
                    }
                    crate::shaped::paint(&p, r.center() - tsz / 2.0, label, &font, if on { t.accent } else { t.text2 }, None);
                    if resp.clicked() {
                        self.idm_page = page;
                        self.idm_sub = None;
                        self.idm.sel = None;
                    }
                    x += w + 2.0;
                }
                let tabs_bottom = y + tab_h;
                p.hline(full.x_range(), tabs_bottom + 0.5, Stroke::new(1.0_f32, t.border));
                let foot = Rect::from_min_max(egui::pos2(full.left(), full.bottom() - foot_h), full.max);
                p.hline(full.x_range(), foot.top() + 0.5, Stroke::new(1.0_f32, t.border));

                // ---- the page ----
                let inner = Rect::from_min_max(egui::pos2(full.left() + 14.0, tabs_bottom + 8.0), egui::pos2(full.right() - 10.0, foot.top() - 2.0));
                let mut body_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(inner)
                        .layout(egui::Layout::top_down(egui::Align::Min)),
                );
                let key = (self.idm_page, self.idm_sub);
                egui::ScrollArea::vertical()
                    .id_salt(("idm_scroll", key.0, key.1))
                    .auto_shrink([false, false])
                    .show(&mut body_ui, |ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        ui.spacing_mut().interact_size.y = C_H;
                        classic_widgets(ui);
                        if let Some(sub) = self.idm_sub {
                            ui.horizontal(|ui| {
                                if c_btn(ui, "‹ Back", true, 64.0) {
                                    self.idm_sub = None;
                                }
                                let title = crate::i18n::t(IDM_SUBS[sub].0);
                                let (f, c) = legible(title, crate::fonts::semi(12.0), tok().text);
                                crate::shaped::label(ui, title, f, c, false);
                            });
                            ui.add_space(4.0);
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 0.0);
                            match sub {
                                0 => skip_cards(REMOTE_CARDS, || self.pane_appearance(ui)),
                                1 => self.pane_plugins(ui),
                                2 => self.pane_updates(ui),
                                3 => only_cards(REMOTE_CARDS, || self.pane_appearance(ui)),
                                4 => self.idm_keys(ui),
                                5 => only_cards(&["Progress windows"], || self.pane_appearance(ui)),
                                6 => only_cards(&["On completion"], || self.pane_engine(ui)),
                                8 => self.pane_browser(ui),
                                9 => self.rules_section(ui),
                                _ => {
                                    only_cards(&["Performance", "Network", "Speed windows"], || self.pane_engine(ui));
                                    only_cards(&["Torrents", "Debrid account"], || self.pane_proxy(ui));
                                }
                            }
                        } else {
                            match self.idm_page {
                                0 => self.idm_general(ui),
                                1 => self.idm_file_types(ui),
                                2 => self.idm_save_to(ui),
                                3 => self.idm_downloads(ui),
                                4 => self.idm_connection(ui),
                                5 => self.idm_proxy(ui),
                                6 => self.idm_logins(ui),
                                7 => self.idm_dialup(ui),
                                8 => self.idm_sounds(ui),
                                _ => {
                                    // Up into the room Appearance's hidden texts keep.
                                    ui.add_space(-10.0);
                                    only_cards(REMOTE_CARDS, || self.pane_appearance(ui))
                                }
                            }
                        }
                        ui.add_space(8.0);
                    });

                // ---- OK / Help (closing the window is Cancel) ----
                let mut foot_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(foot.shrink2(Vec2::new(pad + 4.0, 7.0)))
                        .layout(egui::Layout::right_to_left(egui::Align::Center)),
                );
                foot_ui.spacing_mut().item_spacing = Vec2::new(6.0, 0.0);
                if c_btn(&mut foot_ui, "Categories", true, 86.0) {
                    set_classic_options(ctx, false);
                }
                if c_btn(&mut foot_ui, "Help", true, 76.0) {
                    crate::platform::open_url("https://github.com/hungry-detective/downloadcraft#readme");
                }
                if c_btn_main(&mut foot_ui, "OK", 76.0) {
                    if save(&self.s) {
                        if self.ytdlp_rx.is_none() {
                            self.ytdlp_rx = Some(ytdlp_probe(false));
                            self.ytdlp_busy = true;
                        }
                        close_settings(ctx);
                    } else {
                        self.notice = "Could not write settings.".to_string();
                    }
                }
                if !self.notice.is_empty() {
                    foot_ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        c_text_col(ui, &self.notice.clone(), t.muted);
                    });
                }
            });
    }

    /// General: "Browser/System Integration".
    fn idm_general(&mut self, ui: &mut Ui) {
        if self.host_status.is_none() {
            self.host_status = Some(["chrome", "edge", "brave", "opera", "firefox"].iter().map(|b| (*b, crate::app::native_host_status(b))).collect());
        }
        let status = self.host_status.clone().unwrap_or_default();
        let linked = status.iter().any(|(_, ok)| *ok);
        let line = if linked { "Advanced browser integration is enabled" } else { "Advanced browser integration is not enabled" };
        if c_row_btn(ui, line, if linked { "Restart" } else { "Enable" }, true) {
            for (b, ok) in &status {
                if *ok || !linked {
                    let _ = install_one(b);
                }
            }
            self.host_status = None;
        }
        let s = &mut self.s;
        c_group(ui, "Startup and clipboard", None, |ui| {
            #[cfg(any(windows, target_os = "linux"))]
            c_check(ui, &mut s.start_with_windows, "Launch Download Craft on startup", true);
            c_check(ui, &mut s.watch_clipboard, "Automatically start downloading of URLs placed to clipboard", true);
            #[cfg(any(windows, target_os = "linux"))]
            c_check(ui, &mut s.close_to_tray, "Minimize to system tray instead of quitting", true);
        });
        let mut link: Option<&'static str> = None;
        let mut add_browser = false;
        c_group(ui, "Capture downloads from the following browsers:", None, |ui| {
            let names = [("chrome", "Google Chrome"), ("edge", "Microsoft Edge"), ("brave", "Brave"), ("opera", "Opera"), ("firefox", "Mozilla Firefox")];
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(5.0, 5.0);
                for (k, n) in names {
                    let on = status.iter().any(|(b, ok)| *b == k && *ok);
                    if c_chip(ui, n, Some(on)) && !on {
                        link = Some(k);
                    }
                }
                add_browser = c_chip(ui, "+ Add browser…", None);
            });
        });
        if let Some(b) = link {
            self.browser_msg = install_one(b);
            self.host_status = None;
        }
        if add_browser {
            self.pane = PANES.iter().position(|p| p.1 == "Browser Integration").unwrap_or(0);
            self.idm_sub = Some(8);
        }
        if !self.browser_msg.is_empty() {
            c_text_col(ui, &self.browser_msg.clone(), tok().muted);
        }
        ui.add_space(8.0);
        if c_row_btn(ui, "Customize keys to prevent or force downloading", "Keys…", true) {
            self.idm_sub = Some(4);
        }
        if c_row_btn(ui, "Customize Download Craft look, language and interface size", "Edit…", true) {
            self.idm_sub = Some(0);
        }
        if c_row_btn(ui, "Customize helper programs (yt-dlp, FFmpeg)", "Edit…", true) {
            self.idm_sub = Some(1);
        }
        if c_row_btn(ui, "Customize updates", "Edit…", true) {
            self.idm_sub = Some(2);
        }
    }

    /// The Keys dialog: what keeps a click in the browser, what takes it.
    fn idm_keys(&mut self, ui: &mut Ui) {
        let s = &mut self.s;
        c_check(ui, &mut s.capture_auto, "Take over downloads from the browser", true);
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            c_text(ui, "Key to prevent downloading with Download Craft:");
            let shown = match s.capture_skip_key.as_str() {
                "shift" => "Shift",
                "off" => "None",
                _ => "Alt",
            };
            egui::ComboBox::from_id_salt("idm_skip_key").selected_text(shown).width(90.0).show_ui(ui, |ui| {
                ui.selectable_value(&mut s.capture_skip_key, "alt".to_string(), "Alt");
                ui.selectable_value(&mut s.capture_skip_key, "shift".to_string(), "Shift");
                ui.selectable_value(&mut s.capture_skip_key, "off".to_string(), "None");
            });
        });
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            c_text(ui, "Leave files smaller than");
            c_edit(ui, "idm_min_kb", &mut s.capture_min_kb, 70.0, true, false);
            c_text(ui, "KB in the browser");
        });
        ui.add_space(4.0);
        c_check(ui, &mut s.browser_fallback, "Download in the browser when Download Craft cannot", true);
        c_check(ui, &mut s.notify_done, "Browser notification when a download finishes", true);
        ui.add_space(6.0);
        if c_row_btn(ui, "Browser extensions and their folders", "Edit…", true) {
            self.idm_sub = Some(8);
        }
    }

    /// File types: "Downloaded file types".
    fn idm_file_types(&mut self, ui: &mut Ui) {
        let s = &mut self.s;
        // Empty lists show their usual contents, as the dialog always has
        // (once: emptying a box afterwards is the user's choice).
        if !self.idm.lists_filled {
            self.idm.lists_filled = true;
            if s.capture_types.trim().is_empty() {
                s.capture_types = DEFAULT_CAPTURE_TYPES.to_string();
            }
            if s.capture_skip_sites.trim().is_empty() {
                s.capture_skip_sites = DEFAULT_SKIP_SITES.to_string();
            }
        }
        c_text(ui, "Automatically start downloading the following file types:");
        c_multi(ui, "idm_types", &mut s.capture_types, 4);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            if c_btn(ui, "Default", true, 72.0) {
                s.capture_types = DEFAULT_CAPTURE_TYPES.to_string();
            }
        });
        ui.add_space(6.0);
        c_text(ui, "Don't start downloading automatically from the following sites:");
        c_multi(ui, "idm_sites", &mut s.capture_skip_sites, 3);
        ui.horizontal(|ui| {
            c_text(ui, "(separate names by spaces)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if c_btn(ui, "Default", true, 72.0) {
                    s.capture_skip_sites = DEFAULT_SKIP_SITES.to_string();
                }
            });
        });
        ui.add_space(8.0);
        c_text(ui, "Don't start downloading automatically from the following addresses:");
        ui.add_space(2.0);
        if c_btn(ui, "Edit list …", true, 130.0) {
            self.idm.addr_open = !self.idm.addr_open;
            if self.idm.addr_open {
                self.idm.addr = crate::model::ui_pref_str("capture_skip_urls", "");
            }
        }
        if self.idm.addr_open {
            ui.add_space(4.0);
            c_text_col(ui, "One address per line; * matches anything (https://example.com/files/*).", tok().muted);
            let before = self.idm.addr.clone();
            c_multi(ui, "idm_addr", &mut self.idm.addr, 4);
            if self.idm.addr != before {
                crate::model::ui_pref_set_str("capture_skip_urls", self.idm.addr.trim());
            }
        }
    }

    /// Save to: "Categories, file types, folders".
    fn idm_save_to(&mut self, ui: &mut Ui) {
        if self.s.folder_rules.is_empty() {
            self.s.folder_rules = crate::model::default_folder_rules();
        }
        let n = self.s.folder_rules.len();
        if self.idm.cat > n {
            self.idm.cat = 0;
        }
        let cat = self.idm.cat;
        let name = if cat == 0 { "General".to_string() } else { cat_name(&self.s.folder_rules[cat - 1].folder) };
        c_group(ui, "Save To…", None, |ui| {
            c_text(ui, "Category");
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 150.0).max(120.0);
                let mut pick = cat;
                egui::ComboBox::from_id_salt("idm_cat").selected_text(crate::i18n::t(&name).to_string()).width(w).show_ui(ui, |ui| {
                    ui.selectable_value(&mut pick, 0, crate::i18n::t("General"));
                    for (i, r) in self.s.folder_rules.iter().enumerate() {
                        ui.selectable_value(&mut pick, i + 1, crate::i18n::t(&cat_name(&r.folder)).to_string());
                    }
                });
                if pick != cat {
                    self.idm.cat = pick;
                    self.idm.cat_edit = false;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if c_btn(ui, "Edit…", cat > 0, 64.0) {
                        self.idm.cat_edit = !self.idm.cat_edit;
                    }
                    if c_btn(ui, "New", true, 64.0) {
                        self.s.folder_rules.push(FolderRule { exts: String::new(), folder: crate::i18n::t("New category").to_string() });
                        self.idm.cat = self.s.folder_rules.len();
                        self.idm.cat_edit = true;
                    }
                });
            });
            let cat = self.idm.cat;
            if cat > 0 && self.idm.cat_edit {
                ui.horizontal(|ui| {
                    c_text(ui, "Name");
                    let r = &mut self.s.folder_rules[cat - 1];
                    let mut nm = cat_name(&r.folder);
                    let w = (ui.available_width() - 90.0).max(100.0);
                    c_edit(ui, "idm_cat_name", &mut nm, w, true, false);
                    if nm != cat_name(&r.folder) && !nm.trim().is_empty() {
                        r.folder = rename_last(&r.folder, nm.trim());
                    }
                    if c_btn(ui, "Delete", true, 70.0) {
                        self.s.folder_rules.remove(cat - 1);
                        self.idm.cat = 0;
                        self.idm.cat_edit = false;
                    }
                });
            }
            let cat = self.idm.cat;
            let name = if cat == 0 { "General".to_string() } else { cat_name(&self.s.folder_rules[cat - 1].folder) };
            let name_t = crate::i18n::t(&name).to_string();
            ui.add_space(2.0);
            c_text(ui, &format!("{} \"{name_t}\" {}", crate::i18n::t("Automatically put in"), crate::i18n::t("category the following file types:")));
            if cat == 0 {
                let mut fixed = crate::i18n::t("The file types that are not listed in any other category").to_string();
                c_edit(ui, "idm_cat_types0", &mut fixed, ui.available_width(), false, false);
            } else {
                let w = ui.available_width();
                c_edit(ui, "idm_cat_types", &mut self.s.folder_rules[cat - 1].exts, w, true, false);
            }
            ui.add_space(2.0);
            c_text(ui, &format!("{} \"{name_t}\" {}", crate::i18n::t("Default download directory for"), crate::i18n::t("category")));
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 84.0).max(100.0);
                if cat == 0 {
                    c_edit(ui, "idm_cat_dir0", &mut self.s.save_dir, w, true, false);
                } else {
                    let mut dir = cat_dir(&self.s.save_dir, &self.s.folder_rules[cat - 1].folder);
                    let was = dir.clone();
                    c_edit(ui, "idm_cat_dir", &mut dir, w, true, false);
                    if dir != was {
                        self.s.folder_rules[cat - 1].folder = dir;
                    }
                }
                if c_btn(ui, "Browse", true, 76.0) {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        let p = p.to_string_lossy().to_string();
                        if cat == 0 {
                            self.s.save_dir = p;
                        } else {
                            self.s.folder_rules[cat - 1].folder = p;
                        }
                    }
                }
            });
            ui.add_space(2.0);
            c_check(ui, &mut self.s.remember_folders, &format!("{} \"{name_t}\" {}", crate::i18n::t("Change folder for"), crate::i18n::t("category on last selected")), true);
            c_check(ui, &mut self.s.category_folders, "Save each category in its own folder", true);
        });
        ui.add_space(2.0);
        let mut ft = crate::model::ui_pref_bool("server_file_time", false);
        if c_check(ui, &mut ft, "Set file creation date as provided by the server", true) {
            crate::model::ui_pref_set_bool("server_file_time", ft);
        }
        c_group(ui, "Temporary directory", None, |ui| {
            ui.horizontal(|ui| {
                let w = (ui.available_width() - 84.0).max(100.0);
                c_edit(ui, "idm_temp", &mut self.s.temp_dir, w, true, false);
                if c_btn(ui, "Browse", true, 76.0) {
                    if let Some(p) = rfd::FileDialog::new().pick_folder() {
                        self.s.temp_dir = p.to_string_lossy().to_string();
                    }
                }
            });
            ui.add_space(2.0);
            c_text_col(ui, "Temporary directory is required for storing file parts during download. Empty = next to the file. If you have several physical drives on your computer, you should select different physical drives for temporary directory and \"Save To\" folders for faster assembling of downloaded files.", tok().muted);
        });
        ui.add_space(4.0);
        if c_row_btn(ui, "File name template and rules", "Edit…", true) {
            self.idm_sub = Some(9);
        }
    }

    /// Downloads: "Default download settings".
    fn idm_downloads(&mut self, ui: &mut Ui) {
        if c_row_btn(ui, "Customize \"Download progress\" dialog", "Edit…", true) {
            self.idm_sub = Some(5);
        }
        let mut start = crate::model::ui_pref_bool("show_start_dialog", true);
        if c_check(ui, &mut start, "Show start download dialog", true) {
            crate::model::ui_pref_set_bool("show_start_dialog", start);
        }
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            let mut q = crate::model::ui_pref_bool("start_dialog_queue_only", false);
            if c_check(ui, &mut q, "Do not start downloading, only add files to the queue", !start) {
                crate::model::ui_pref_set_bool("start_dialog_queue_only", q);
            }
        });
        c_check(ui, &mut self.s.show_complete, "Show download complete dialog", true);
        c_text_col(ui, "Note: These settings don't relate to queue processing", tok().muted);
        c_sep(ui);
        let mut pre = crate::model::ui_pref_bool("prefetch_on", true);
        if c_check(ui, &mut pre, "Start downloading immediately while displaying \"Download File Info\" dialog", true) {
            crate::model::ui_pref_set_bool("prefetch_on", pre);
        }
        let mut ql = crate::model::ui_pref_bool("queue_panel_later", true);
        if c_check(ui, &mut ql, "Show queue selection panel on pressing \"Download Later\" button", true) {
            crate::model::ui_pref_set_bool("queue_panel_later", ql);
        }
        let mut qb = crate::model::ui_pref_bool("queue_panel_batch", true);
        if c_check(ui, &mut qb, "Show queue selection panel on closing batch download dialogs", true) {
            crate::model::ui_pref_set_bool("queue_panel_batch", qb);
        }
        let mut im = crate::model::ui_pref_bool("ignore_mtime_change", false);
        if c_check(ui, &mut im, "Ignore file modification time changes when resuming a download", true) {
            crate::model::ui_pref_set_bool("ignore_mtime_change", im);
        }
        // Some file hosts' download servers (#48, uploadrar) carry an
        // expired, self-signed or wrong-name certificate. Off by default:
        // with it on, a forged server is not noticed either.
        let mut ic = crate::engine::ignore_cert_errors();
        if c_check(ui, &mut ic, "Ignore SSL certificate errors (risky: only for sites you trust)", true) {
            crate::model::ui_pref_set_bool("ignore_cert_errors", ic);
        }
        c_check(ui, &mut self.s.double_click_opens, "Double-click a finished download to open it", true);
        let mut good = crate::model::ui_pref_bool("delete_for_good", false);
        if c_check(ui, &mut good, DELETE_FOR_GOOD, true) {
            crate::model::ui_pref_set_bool("delete_for_good", good);
        }
        let mut quiet = crate::model::ui_pref_bool("quiet_when_busy", true);
        if c_check(ui, &mut quiet, QUIET_WHEN_BUSY, true) {
            crate::model::ui_pref_set_bool("quiet_when_busy", quiet);
        }
        let mut bits = crate::model::ui_pref_bool("speed_bits", false);
        if c_check(ui, &mut bits, SPEED_BITS, true) {
            crate::model::ui_pref_set_bool("speed_bits", bits);
        }
        hotkey_combo(ui, "c_hotkey");
        c_sep(ui);
        c_text(ui, "If a duplicate download link is added:");
        let mut dup = crate::model::ui_pref_str("duplicate_action", "ask");
        let was = dup.clone();
        let shown = DUP_CHOICES.iter().find(|(k, _)| *k == dup).map(|(_, n)| *n).unwrap_or(DUP_CHOICES[0].1);
        let w = ui.available_width() - 4.0;
        egui::ComboBox::from_id_salt("idm_dup").selected_text(crate::i18n::t(shown).to_string()).width(w).show_ui(ui, |ui| {
            for (k, n) in DUP_CHOICES {
                ui.selectable_value(&mut dup, k.to_string(), crate::i18n::t(n).to_string());
            }
        });
        if dup != was {
            crate::model::ui_pref_set_str("duplicate_action", &dup);
        }
        ui.add_space(4.0);
        c_text(ui, "User-Agent for manually added downloads:");
        let w = ui.available_width();
        c_edit(ui, "idm_ua", &mut self.s.user_agent, w, true, false);
        ui.add_space(6.0);
        if c_row_btn(ui, "Virus checking and what happens when a download finishes", "Edit…", true) {
            self.idm_sub = Some(6);
        }
    }

    /// Connection: "Connections and Limits".
    fn idm_connection(&mut self, ui: &mut Ui) {
        c_group(ui, "Max. connections number", None, |ui| {
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    egui::ComboBox::from_id_salt("idm_conns").selected_text(self.s.connections_default.to_string()).width(96.0).show_ui(ui, |ui| {
                        for n in [1usize, 2, 4, 8, 12, 16, 24, 32] {
                            ui.selectable_value(&mut self.s.connections_default, n, n.to_string());
                        }
                    });
                    c_text(ui, "Default max. conn. number");
                });
            });
            c_sep(ui);
            c_text(ui, "Exceptions:");
            let mut ex = conn_exceptions();
            let rows: Vec<Vec<String>> = ex.iter().map(|(h, n)| vec![h.clone(), n.to_string()]).collect();
            let mut new = false;
            let mut del = false;
            let mut edit = false;
            ui.horizontal(|ui| {
                let lw = (ui.available_width() - 84.0).max(140.0);
                ui.allocate_ui_with_layout(Vec2::new(lw, 92.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                    let mut sel = self.idm.sel;
                    c_list(ui, "idm_exc", &[("Server", 0.72), ("Number", 0.28)], &rows, &mut sel, 92.0, None);
                    self.idm.sel = sel;
                });
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    new = c_btn(ui, "New", true, 76.0);
                    del = c_btn(ui, "Delete", self.idm.sel.is_some(), 76.0);
                    edit = c_btn(ui, "Edit", self.idm.sel.is_some(), 76.0);
                });
            });
            if new {
                self.idm.exc = Some((None, String::new(), "2".to_string()));
            }
            if del {
                if let Some(i) = self.idm.sel.take() {
                    if i < ex.len() {
                        ex.remove(i);
                        set_conn_exceptions(&ex);
                    }
                }
            }
            if edit {
                if let Some(i) = self.idm.sel.filter(|i| *i < ex.len()) {
                    self.idm.exc = Some((Some(i), ex[i].0.clone(), ex[i].1.to_string()));
                }
            }
            let mut close = false;
            if let Some((at, host, num)) = &mut self.idm.exc {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    c_text(ui, "Server");
                    c_edit(ui, "idm_exc_host", host, 150.0, true, false);
                    c_text(ui, "Number");
                    c_edit(ui, "idm_exc_num", num, 36.0, true, false);
                    if c_btn(ui, "OK", !host.trim().is_empty(), 44.0) {
                        let n = num.trim().parse::<usize>().unwrap_or(1).clamp(1, 32);
                        let h = host.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_ascii_lowercase();
                        match at {
                            Some(i) if *i < ex.len() => ex[*i] = (h, n),
                            _ => ex.push((h, n)),
                        }
                        set_conn_exceptions(&ex);
                        close = true;
                    }
                });
            }
            if close {
                self.idm.exc = None;
            }
        });
        c_group(ui, "Site rules", None, |ui| site_rules_ui(ui));
        let mut on = self.s.quota_mb.trim().parse::<u64>().unwrap_or(0) > 0;
        let was = on;
        c_group(ui, "Download limits", Some(&mut on), |ui| {
            let en = was;
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                c_text_en(ui, "Download no more than", en);
                c_edit(ui, "idm_quota_mb", &mut self.s.quota_mb, 46.0, en, false);
                c_text_en(ui, "MBytes", en);
            });
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                c_text_en(ui, "every", en);
                c_edit(ui, "idm_quota_h", &mut self.s.quota_hours, 46.0, en, false);
                c_text_en(ui, "hours", en);
            });
            let mut warn = crate::model::ui_pref_bool("quota_warn", true);
            ui.horizontal(|ui| {
                ui.add_space(24.0);
                if c_check(ui, &mut warn, "Show warning before stopping downloads", en) {
                    crate::model::ui_pref_set_bool("quota_warn", warn);
                }
            });
        });
        if on != was {
            if on {
                let last = crate::model::ui_pref_str("quota_mb_last", "200");
                self.s.quota_mb = if last.trim().parse::<u64>().unwrap_or(0) > 0 { last } else { "200".into() };
                if self.s.quota_hours.trim().parse::<u64>().unwrap_or(0) == 0 {
                    self.s.quota_hours = "5".into();
                }
            } else {
                crate::model::ui_pref_set_str("quota_mb_last", self.s.quota_mb.trim());
                self.s.quota_mb = "0".into();
            }
        }
        ui.add_space(4.0);
        if c_row_btn(ui, "Speed limiter, timeouts, retries, torrents and debrid", "Edit…", true) {
            self.idm_sub = Some(7);
        }
    }

    /// Proxy / Socks: "Proxy / socks configuration".
    fn idm_proxy(&mut self, ui: &mut Ui) {
        if c_row_btn(ui, "Proxy / socks configuration", "Get System", true) {
            self.get_system_proxy();
        }
        let s = &mut self.s;
        c_check(ui, &mut s.proxy_from_browser, "Use proxy/socks from a browser's request if there are download errors for the downloads intercepted from the browser", true);
        c_sep(ui);
        for (mode, label) in [("none", "No proxy/socks"), ("system", "Use system settings"), ("pac", "Use automatic configuration script")] {
            if c_radio(ui, s.proxy_mode == mode, label) {
                s.proxy_mode = mode.to_string();
            }
            if mode == "pac" {
                let en = s.proxy_mode == "pac";
                ui.horizontal(|ui| {
                    ui.add_space(20.0);
                    c_text_en(ui, "Address", en);
                    let w = ui.available_width();
                    c_edit(ui, "idm_pac", &mut s.proxy_pac, w, en, false);
                });
            }
        }
        if c_radio(ui, s.proxy_mode == "manual", "Manual proxy/socks configuration") {
            s.proxy_mode = "manual".to_string();
        }
        let en = s.proxy_mode == "manual";
        // Four boxes and the gaps between them fit the page (no sideways scroll).
        let full = ui.available_width() - 20.0 - 24.0;
        let (aw, pw, uw) = (full * 0.36, full * 0.14, full * 0.24);
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            for (label, w) in [("Proxy server address", aw), ("Port", pw), ("UserName", uw), ("Password", uw)] {
                ui.allocate_ui_with_layout(Vec2::new(w, 16.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.set_min_width(w);
                    c_text_en(ui, label, en);
                });
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            c_edit(ui, "idm_ph", &mut s.proxy_host, aw - 6.0, en, false);
            c_edit(ui, "idm_pp", &mut s.proxy_port, pw - 6.0, en, false);
            c_edit(ui, "idm_pu", &mut s.proxy_user, uw - 6.0, en, false);
            c_edit(ui, "idm_pw", &mut s.proxy_pass, uw - 6.0, en, true);
        });
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            c_text_en(ui, "Use this proxy for the following protocols:", en);
        });
        let mut adv = false;
        ui.horizontal(|ui| {
            ui.add_space(20.0);
            c_check_w(ui, &mut s.proxy_http, "http", en, 60.0);
            c_check_w(ui, &mut s.proxy_https, "https", en, 70.0);
            let mut ftp = crate::model::ui_pref_bool("proxy_ftp", false);
            if c_check_w(ui, &mut ftp, "ftp", en, 56.0) {
                crate::model::ui_pref_set_bool("proxy_ftp", ftp);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                adv = c_btn(ui, "Advanced / Socks…", en, 120.0);
            });
        });
        if adv {
            self.idm.socks_open = !self.idm.socks_open;
        }
        if self.idm.socks_open && en {
            ui.horizontal(|ui| {
                ui.add_space(20.0);
                c_text(ui, "Type");
                let shown = match s.proxy_kind.as_str() {
                    "socks5" => "SOCKS 5",
                    "socks5h" => "SOCKS 5 (names resolved by the proxy)",
                    "socks4" => "SOCKS 4",
                    "https" => "HTTPS",
                    _ => "HTTP",
                };
                egui::ComboBox::from_id_salt("idm_pkind").selected_text(shown).width(230.0).show_ui(ui, |ui| {
                    for (k, n) in [("http", "HTTP"), ("https", "HTTPS"), ("socks4", "SOCKS 4"), ("socks5", "SOCKS 5"), ("socks5h", "SOCKS 5 (names resolved by the proxy)")] {
                        ui.selectable_value(&mut s.proxy_kind, k.to_string(), n);
                    }
                });
            });
        }
        c_group(ui, "FTP", None, |ui| {
            let mut pasv = crate::model::ui_pref_bool("ftp_pasv", true);
            if c_check(ui, &mut pasv, "Use FTP in PASV mode", true) {
                crate::model::ui_pref_set_bool("ftp_pasv", pasv);
            }
        });
    }

    /// Fill the manual proxy from Windows' own proxy settings.
    fn get_system_proxy(&mut self) {
        let found = system_proxy();
        match found {
            Some((host, port)) => {
                self.s.proxy_mode = "manual".into();
                self.s.proxy_host = host;
                self.s.proxy_port = port;
                self.notice = String::new();
            }
            None => self.notice = crate::i18n::t("Windows has no proxy set").to_string(),
        }
    }

    /// Sites Logins: "User names and passwords for servers/sites".
    fn idm_logins(&mut self, ui: &mut Ui) {
        let rows: Vec<Vec<String>> = self.s.logins.iter().map(|l| vec![l.host.clone(), l.user.clone(), "•".repeat(l.pass.chars().count().min(8))]).collect();
        let mut sel = self.idm.sel;
        c_group(ui, "User names and passwords for servers/sites", None, |_| {});
        let h = if self.idm.login.is_some() { 110.0 } else { 200.0 };
        let dbl = c_list(ui, "idm_logins", &[("Site/path", 0.56), ("User", 0.24), ("Password", 0.20)], &rows, &mut sel, h, None);
        self.idm.sel = sel.filter(|i| *i < self.s.logins.len());
        ui.add_space(2.0);
        let (mut new, mut edit, mut remove) = (false, false, false);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            remove = c_btn(ui, "Remove", self.idm.sel.is_some(), 70.0);
            edit = c_btn(ui, "Edit", self.idm.sel.is_some(), 70.0);
            new = c_btn(ui, "New", true, 70.0);
        });
        if new {
            self.idm.login = Some((None, crate::model::SiteLogin::default()));
        }
        if edit || dbl.is_some() {
            if let Some(i) = self.idm.sel {
                self.idm.login = Some((Some(i), self.s.logins[i].clone()));
            }
        }
        if remove {
            if let Some(i) = self.idm.sel.take() {
                self.s.logins.remove(i);
            }
        }
        let mut done: Option<bool> = None;
        if let Some((_, l)) = &mut self.idm.login {
            c_group(ui, "Site login", None, |ui| {
                for (label, id, buf, pw) in [("Site/path", "idm_lh", &mut l.host, false), ("User", "idm_lu", &mut l.user, false), ("Password", "idm_lp", &mut l.pass, true)] {
                    ui.horizontal(|ui| {
                        ui.allocate_ui_with_layout(Vec2::new(80.0, C_H), egui::Layout::left_to_right(egui::Align::Center), |ui| c_text(ui, label));
                        let w = ui.available_width();
                        c_edit(ui, id, buf, w, true, pw);
                    });
                }
                ui.add_space(2.0);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    if c_btn(ui, "Cancel", true, 74.0) {
                        done = Some(false);
                    }
                    if c_btn(ui, "OK", !l.host.trim().is_empty(), 74.0) {
                        done = Some(true);
                    }
                });
            });
        }
        if let Some(ok) = done {
            if let Some((at, mut l)) = self.idm.login.take() {
                if ok {
                    l.host = l.host.trim().trim_start_matches("https://").trim_start_matches("http://").trim_end_matches('/').to_string();
                    match at {
                        Some(i) if i < self.s.logins.len() => self.s.logins[i] = l,
                        _ => self.s.logins.push(l),
                    }
                }
            }
        }
    }

    /// Dial Up / VPN: "Dial up / VPN settings". The connection is the
    /// adapter every download is held to (kill switch); Apply dials it.
    fn idm_dialup(&mut self, ui: &mut Ui) {
        let mut adapter = crate::netlock::chosen();
        let was = adapter.clone();
        let mut on = !adapter.is_empty() || self.idm.dial_on;
        if c_check(ui, &mut on, "Use Windows Dial Up / VPN Networking", true) {
            self.idm.dial_on = on;
            if !on {
                adapter.clear();
            }
        }
        let en = on;
        c_group(ui, "Connection options", None, |ui| {
            let lw = 120.0;
            let list = crate::netlock::adapters();
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(lw, C_H), egui::Layout::right_to_left(egui::Align::Center), |ui| c_text_en(ui, "Connection:", en));
                let shown = if adapter.is_empty() { crate::i18n::t("Any (the system's choice)").to_string() } else { adapter.clone() };
                ui.add_enabled_ui(en, |ui| {
                    egui::ComboBox::from_id_salt("idm_dial_conn").selected_text(shown).width(200.0).show_ui(ui, |ui| {
                        ui.selectable_value(&mut adapter, String::new(), crate::i18n::t("Any (the system's choice)"));
                        for (name, ip) in &list {
                            ui.selectable_value(&mut adapter, name.clone(), format!("{name}  ({ip})"));
                        }
                        for name in ras_entries() {
                            if !list.iter().any(|(n, _)| *n == name) {
                                ui.selectable_value(&mut adapter, name.clone(), format!("{name}  ({})", crate::i18n::t("not connected")));
                            }
                        }
                    });
                });
            });
            let mut user = crate::model::ui_pref_str("dial_user", "");
            let mut pass = crate::model::ui_pref_str("dial_pass", "");
            let mut save_pw = crate::model::ui_pref_bool("dial_save", false);
            let (uw, pw0) = (user.clone(), pass.clone());
            for (label, id, buf, secret) in [("User name:", "idm_du", &mut user, false), ("Password:", "idm_dp", &mut pass, true)] {
                ui.horizontal(|ui| {
                    ui.allocate_ui_with_layout(Vec2::new(lw, C_H), egui::Layout::right_to_left(egui::Align::Center), |ui| c_text_en(ui, label, en));
                    c_edit(ui, id, buf, 176.0, en, secret);
                });
            }
            ui.horizontal(|ui| {
                ui.add_space(lw + 6.0);
                if c_check(ui, &mut save_pw, "Save password", en) {
                    crate::model::ui_pref_set_bool("dial_save", save_pw);
                }
            });
            if user != uw {
                crate::model::ui_pref_set_str("dial_user", &user);
            }
            if pass != pw0 {
                self.idm.dial_pass = pass.clone();
                crate::model::ui_pref_set_str("dial_pass", if save_pw { pass.as_str() } else { "" });
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if c_btn(ui, "Apply", en && !adapter.is_empty(), 86.0) {
                    let pw = if pass.is_empty() { self.idm.dial_pass.clone() } else { pass.clone() };
                    self.notice = crate::i18n::t("Dialing…").to_string();
                    dial(adapter.clone(), user.clone(), pw);
                }
            });
        });
        c_group(ui, "Redial options", None, |ui| {
            let lw = 220.0;
            let mut n = crate::model::ui_pref_str("dial_redial", "0");
            let mut w = crate::model::ui_pref_str("dial_redial_wait", "30");
            let (n0, w0) = (n.clone(), w.clone());
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(lw, C_H), egui::Layout::right_to_left(egui::Align::Center), |ui| c_text_en(ui, "Redial attempts (zero if endlessly):", en));
                c_edit(ui, "idm_rd", &mut n, 40.0, en, false);
                c_text_en(ui, "times", en);
            });
            ui.horizontal(|ui| {
                ui.allocate_ui_with_layout(Vec2::new(lw, C_H), egui::Layout::right_to_left(egui::Align::Center), |ui| c_text_en(ui, "Time between redial attempts:", en));
                c_edit(ui, "idm_rw", &mut w, 40.0, en, false);
                c_text_en(ui, "seconds", en);
            });
            if n != n0 && n.trim().parse::<u32>().is_ok() {
                crate::model::ui_pref_set_str("dial_redial", n.trim());
            }
            if w != w0 && w.trim().parse::<u32>().is_ok() {
                crate::model::ui_pref_set_str("dial_redial_wait", w.trim());
            }
        });
        c_group(ui, "DNS", None, |ui| {
            let mut dns = crate::model::ui_pref_str("dns_mode", "system");
            let dw = dns.clone();
            let shown = crate::netlock::DNS_CHOICES.iter().find(|(k, _)| *k == dns).map(|(_, n)| *n).unwrap_or("System's DNS");
            let w = ui.available_width() - 4.0;
            egui::ComboBox::from_id_salt("idm_dns").selected_text(crate::i18n::t(shown).to_string()).width(w).show_ui(ui, |ui| {
                for (k, n) in crate::netlock::DNS_CHOICES {
                    ui.selectable_value(&mut dns, k.to_string(), crate::i18n::t(n).to_string());
                }
            });
            if dns != dw {
                crate::model::ui_pref_set_str("dns_mode", &dns);
            }
        });
        if en {
            c_text_col(ui, "While the connection is chosen and down, nothing downloads; downloads stopped by it start again when it is back.", tok().muted);
        }
        if adapter != was {
            crate::model::ui_pref_set_str("net_adapter", &adapter);
        }
    }

    /// Sounds: "Sound settings".
    fn idm_sounds(&mut self, ui: &mut Ui) {
        c_group(ui, "Select sounds for Download Craft events", None, |ui| {
            let rows: Vec<Vec<String>> = self
                .s
                .sounds_ev
                .iter()
                .map(|(k, _, f)| {
                    let label = SOUND_EVENTS.iter().find(|e| e.0 == *k).map(|e| e.1).unwrap_or(k);
                    vec![crate::i18n::t(label).to_string(), std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()]
                })
                .collect();
            let mut checks: Vec<bool> = self.s.sounds_ev.iter().map(|e| e.1).collect();
            let mut sel = self.idm.sel;
            let h = 150.0;
            c_list(ui, "idm_sounds", &[("Event", 0.55), ("Sound file", 0.45)], &rows, &mut sel, h, Some(&mut checks));
            self.idm.sel = sel.filter(|i| *i < self.s.sounds_ev.len());
            for (e, c) in self.s.sounds_ev.iter_mut().zip(checks) {
                e.1 = c;
            }
            ui.add_space(2.0);
            let has = self.idm.sel.is_some();
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                if c_btn(ui, "Play", has, 70.0) {
                    if let Some(i) = self.idm.sel {
                        let (k, _, f) = &self.s.sounds_ev[i];
                        crate::platform::play_sound_file(k, f);
                    }
                }
                if c_btn(ui, "Browse…", has, 70.0) {
                    if let Some(i) = self.idm.sel {
                        if let Some(p) = rfd::FileDialog::new().add_filter("Sound", &["wav"]).pick_file() {
                            self.s.sounds_ev[i].2 = p.to_string_lossy().to_string();
                        }
                    }
                }
            });
            if let Some(i) = self.idm.sel {
                if !self.s.sounds_ev[i].2.is_empty() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        if c_btn(ui, "System sound", true, 110.0) {
                            self.s.sounds_ev[i].2.clear();
                        }
                    });
                }
            }
        });
    }
}

/// What the Options dialog keeps between frames.
#[derive(Default)]
struct IdmState {
    /// The selected row of the page's list.
    sel: Option<usize>,
    /// Save to: the category shown (0 = General) and its name being edited.
    cat: usize,
    cat_edit: bool,
    /// File types: the address list editor.
    addr_open: bool,
    addr: String,
    /// File types: the empty lists were filled with their defaults once.
    lists_filled: bool,
    /// Connection: an exception being added or edited (row, server, number).
    exc: Option<(Option<usize>, String, String)>,
    /// Proxy: the type picker under "Advanced / Socks…".
    socks_open: bool,
    /// Site logins: a login being added or edited.
    login: Option<(Option<usize>, crate::model::SiteLogin)>,
    /// Dial Up: ticked with no connection chosen yet; a password typed but
    /// not saved.
    dial_on: bool,
    dial_pass: String,
}

const DEFAULT_CAPTURE_TYPES: &str = "3gp 7z aac ace aif apk appx arj asf avi bin bz2 deb dmg doc docx epub exe flac flv gz gzip img iso jar lzh m4a m4b m4v mkv mov mp3 mp4 mpa mpe mpeg mpg msi msix msu ogg ogv opus pdf pkg plj pps ppt pptx qt r0* r1* ra rar rm rmvb rpm sea sit sitx tar tgz tif tiff torrent ts wav webm wma wmv xls xlsx xz z zip zst";
const DEFAULT_SKIP_SITES: &str = "*.update.microsoft.com download.windowsupdate.com *.download.windowsupdate.com siteseal.thawte.com ecom.cimetz.com *.voice2page.com";

/// "If a duplicate download link is added:" — key, words.
const DUP_CHOICES: &[(&str, &str)] = &[
    ("ask", "Show a dialog and ask what to do."),
    ("number", "Add the duplicate with a numbered file name"),
    ("overwrite", "Add the duplicate and overwrite the existing file"),
    ("complete", "If the file is complete, show its download complete dialog; otherwise resume it"),
];

/// Classic's Options pages: (tab, picture, subject).
const IDM_PAGES: &[(&str, &str, &str)] = &[
    ("General", "\u{e80b}", "Browser/System Integration"),
    ("File types", "\u{e873}", "Downloaded file types"),
    ("Save to", "\u{e2c7}", "Categories, file types, folders"),
    ("Downloads", "\u{f090}", "Default download settings"),
    ("Connection", "\u{e9e4}", "Connections and Limits"),
    ("Proxy / Socks", "\u{e8be}", "Proxy / socks configuration"),
    ("Sites Logins", "\u{e73c}", "User names and passwords for servers/sites"),
    ("Dial Up / VPN", "\u{e62f}", "Dial up / VPN settings"),
    ("Sounds", "\u{e050}", "Sound settings"),
    ("Remote control", "\u{e328}", "Phones, other computers, AI assistants"),
];
/// Pages opened from buttons on the others: (subject, picture).
const IDM_SUBS: &[(&str, &str)] = &[
    ("Look, language and interface size", "\u{e3b7}"),
    ("Helper programs", "\u{e869}"),
    ("Updates", "\u{f090}"),
    ("Remote control and AI assistants", "\u{e328}"),
    ("Keys", "\u{e312}"),
    ("Download progress dialog", "\u{e8b8}"),
    ("Virus checking and completion", "\u{e32a}"),
    ("Speed, retries, torrents", "\u{e9e4}"),
    ("Browser extensions", "\u{e80b}"),
    ("File name template and rules", "\u{e2c7}"),
];

/// A category's name: the last part of its folder.
fn cat_name(folder: &str) -> String {
    let f = folder.trim().trim_end_matches(['\\', '/']);
    f.rsplit(['\\', '/']).next().unwrap_or(f).to_string()
}

/// `folder` with its last part renamed (a relative folder is just its name).
fn rename_last(folder: &str, name: &str) -> String {
    let f = folder.trim().trim_end_matches(['\\', '/']);
    match f.rfind(['\\', '/']) {
        Some(i) => format!("{}{}", &f[..=i], name),
        None => name.to_string(),
    }
}

/// A category's folder as shown: relative ones under the save folder.
fn cat_dir(save_dir: &str, folder: &str) -> String {
    let p = std::path::Path::new(folder.trim());
    if p.is_absolute() {
        folder.trim().to_string()
    } else {
        std::path::Path::new(save_dir).join(p).to_string_lossy().to_string()
    }
}

/// Connection exceptions: (server, connections), kept as "host=n;host=n".
/// The phone's Remote control page: computers may send to it, its address
/// and pairing code, then pairing with computers (shared with the PC).
static PHONE_FOUND: std::sync::Mutex<Option<Vec<(String, String)>>> = std::sync::Mutex::new(None);
static PHONE_FINDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A full-width button on the phone page.
fn wide_button(ui: &mut Ui, label: &str, primary: bool) -> egui::Response {
    let t = tok();
    let text = egui::RichText::new(crate::i18n::t(label)).font(semi(13.0)).color(if primary { egui::Color32::WHITE } else { t.text });
    let mut b = egui::Button::new(text).corner_radius(22.0);
    if primary {
        b = b.fill(t.accent);
    }
    ui.add_sized([ui.available_width(), 44.0], b)
}

/// A small pill button of a fixed size (phone rows).
fn small_pill(ui: &mut Ui, label: &str, size: Vec2, danger: bool) -> egui::Response {
    let t = tok();
    let col = if danger { egui::Color32::from_rgb(0xF8, 0x71, 0x71) } else { t.text };
    ui.add_sized(size, egui::Button::new(egui::RichText::new(crate::i18n::t(label)).font(reg(12.0)).color(col)).corner_radius(14.0))
}

/// A device row: a round letter badge, the name, the address under it.
fn device_row(ui: &mut Ui, name: &str, addr: &str) -> egui::Response {
    let t = tok();
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(w, 52.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r, 12.0, ui.visuals().widgets.hovered.weak_bg_fill);
    }
    let c = egui::pos2(r.left() + 22.0, r.center().y);
    p.circle_filled(c, 18.0, t.accent.gamma_multiply(0.25));
    let letter: String = name.chars().next().map(|ch| ch.to_uppercase().collect()).unwrap_or_default();
    p.text(c, egui::Align2::CENTER_CENTER, letter, semi(15.0), t.accent);
    let x = r.left() + 50.0;
    let fit = |s: &str, max: usize| if s.chars().count() > max { format!("{}…", s.chars().take(max - 1).collect::<String>()) } else { s.to_string() };
    let max = ((w - 60.0) / 8.0).max(8.0) as usize;
    p.text(egui::pos2(x, r.center().y - 9.0), egui::Align2::LEFT_CENTER, fit(name, max), semi(14.0), t.text);
    p.text(egui::pos2(x, r.center().y + 11.0), egui::Align2::LEFT_CENTER, fit(addr, max + 6), reg(11.5), t.text2);
    resp
}

fn phone_remote_page(ui: &mut Ui) {
    let t = tok();
    let host_of = |a: &str| a.split("://").nth(1).unwrap_or(a).to_string();
    let mut open = true;
    card(ui, "This phone", None, &mut open, |ui| {
        let mut on = crate::model::ui_pref_bool("remote_enabled", false);
        switch_row(ui, "phone_remote_on", &mut on, "Computers can send to this phone", "Links, unfinished downloads and files from your paired computers (same Wi-Fi).");
        if on != crate::model::ui_pref_bool("remote_enabled", false) {
            crate::model::ui_pref_set_bool("remote_enabled", on);
        }
        if !on {
            return;
        }
        ui.add_space(6.0);
        let mut mine = crate::model::ui_pref_str("device_name", "");
        let shown = crate::sendto::this_computer();
        let mut c = field_row(ui, "phone_name", "Phone name", None, Some("Computers see this phone by this name."));
        if input_box(&mut c, "phone_name_in", &mut mine, 2000.0, false, false, &shown).changed() {
            crate::model::ui_pref_set_str("device_name", mine.trim());
        }
        if on {
            ui.add_space(8.0);
            match crate::remote::current_code() {
                Some((code, left)) => {
                    wrapped(ui, &format!("Pairing code  {code}"), semi(18.0), t.accent);
                    wrapped(ui, &format!("Type it on the computer within {} min.", (left + 59) / 60), reg(11.5), t.text2);
                }
                None => {
                    if wide_button(ui, "Show a pairing code", false).clicked() {
                        crate::remote::new_code();
                    }
                }
            }
        }
    });

    if !crate::model::ui_pref_bool("remote_enabled", false) {
        return;
    }
    let pcs = crate::sendto::links();
    if !pcs.is_empty() {
        let mut open = true;
        card(ui, "Paired computers", None, &mut open, |ui| {
            let rn_id = egui::Id::new("phone_rename");
            let mut renaming: Option<(String, String)> = ui.data(|d| d.get_temp(rn_id)).flatten();
            for (i, (c, link)) in pcs.iter().enumerate() {
                if i > 0 {
                    ui.separator();
                }
                let editing = renaming.as_ref().is_some_and(|(a, _)| *a == c.address);
                if editing {
                    if let Some((_, text)) = renaming.as_mut() {
                        let mut f = field_row(ui, "phone_rename", "New name", None, None);
                        input_box(&mut f, "phone_rename_in", text, 2000.0, false, false, "Name");
                    }
                    let typed = renaming.as_ref().map(|(_, t)| t.clone()).unwrap_or_default();
                    let mut done = false;
                    ui.columns(2, |cols| {
                        if wide_button(&mut cols[0], "Save", true).clicked() {
                            crate::sendto::rename(&c.address, typed.trim());
                            done = true;
                        }
                        if wide_button(&mut cols[1], "Cancel", false).clicked() {
                            done = true;
                        }
                    });
                    if done {
                        renaming = None;
                    }
                } else {
                    // Name and address on the left; Rename over Remove on the right.
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        let bw = 96.0;
                        let w = (ui.available_width() - bw - 8.0).max(120.0);
                        ui.allocate_ui(Vec2::new(w, 66.0), |ui| {
                            ui.add_space(7.0);
                            let host = host_of(&c.address);
                            device_row(ui, &c.name, &match link {
                                crate::sendto::Link::Connected => "Connected".to_string(),
                                crate::sendto::Link::Forgotten => "Pair it again: it forgot this phone".to_string(),
                                crate::sendto::Link::Away => "Not reachable now".to_string(),
                                crate::sendto::Link::Unknown => host,
                            });
                        });
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 6.0;
                            if small_pill(ui, "Rename", Vec2::new(bw, 30.0), false).clicked() {
                                renaming = Some((c.address.clone(), c.name.clone()));
                            }
                            if small_pill(ui, "Remove", Vec2::new(bw, 30.0), true).clicked() {
                                crate::sendto::forget(&c.address);
                            }
                        });
                    });
                }
            }
            ui.data_mut(|d| d.insert_temp(rn_id, renaming));
        });
    }

    let mut open = true;
    card(ui, "Add a computer", None, &mut open, |ui| {
        let id = egui::Id::new("phone_pair_form");
        let (mut addr, mut code, mut name, mut note, mut typing): (String, String, String, String, bool) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let finding = PHONE_FINDING.load(std::sync::atomic::Ordering::Relaxed);
        let mut find_now = false;
        ui.columns(2, |cols| {
            if wide_button(&mut cols[0], "Scan QR code", true).clicked() {
                #[cfg(target_os = "android")]
                let _ = crate::android::call("scan_qr", &[]);
            }
            if wide_button(&mut cols[1], if finding { "Looking\u{2026}" } else { "Find on Wi-Fi" }, false).clicked() && !finding {
                find_now = true;
            }
        });
        ui.add_space(8.0);
        wrapped(ui, "Scan the QR code on the PC (Settings > Remote control), or find it on the same Wi-Fi and type its code.", reg(11.5), t.text2);
        ui.add_space(10.0);
        if find_now {
            PHONE_FINDING.store(true, std::sync::atomic::Ordering::Relaxed);
            let ctx = ui.ctx().clone();
            crate::threads::go(move || {
                let v = crate::sendto::discover();
                // A paired computer still known by its address gets its own name.
                for c in crate::sendto::computers() {
                    let host = c.address.split("://").nth(1).unwrap_or(&c.address).split(':').next().unwrap_or("").to_string();
                    if c.name == host {
                        if let Some((n, _)) = v.iter().find(|(_, a)| *a == c.address) {
                            crate::sendto::rename(&c.address, n);
                        }
                    }
                }
                *PHONE_FOUND.lock().unwrap() = Some(v);
                PHONE_FINDING.store(false, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            });
        }
        if finding {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        let found = PHONE_FOUND.lock().unwrap().clone();
        if let Some(found) = found {
            let paired: Vec<String> = pcs.iter().map(|c| c.0.address.clone()).collect();
            let fresh: Vec<_> = found.iter().filter(|(_, a)| !paired.contains(a)).collect();
            if fresh.is_empty() {
                wrapped(ui, if found.is_empty() { "No computer answered. Turn on Remote control on the PC, same Wi-Fi." } else { "Every computer found is already paired." }, reg(11.5), t.text2);
            }
            for (n, a) in fresh {
                if device_row(ui, n, &host_of(a)).on_hover_text("Pair with this one").clicked() {
                    addr = host_of(a);
                    name = n.clone();
                    typing = true;
                    note = format!("Now type the pairing code {n} shows.");
                }
            }
        }
        ui.add_space(6.0);
        if !typing {
            if wide_button(ui, "Type the address instead", false).clicked() {
                typing = true;
            }
        } else {
            let mut c = field_row(ui, "phone_addr", "Address", None, None);
            input_box(&mut c, "phone_addr_in", &mut addr, 2000.0, false, false, "192.168.1.20:8765");
            let mut c = field_row(ui, "phone_code", "Pairing code", None, None);
            input_box(&mut c, "phone_code_in", &mut code, 2000.0, false, false, "6 digits from the computer");
            let mut c = field_row(ui, "phone_pname", "Name (you can leave it empty)", None, None);
            input_box(&mut c, "phone_pname_in", &mut name, 2000.0, false, false, "e.g. Living room PC");
            ui.add_space(6.0);
            let ready = !addr.trim().is_empty() && code.trim().len() >= 4;
            if ui.add_enabled_ui(ready, |ui| wide_button(ui, "Pair", true)).inner.clicked() {
                note = match crate::sendto::pair(&addr, &code, &name) {
                    Ok(c) => {
                        code.clear();
                        addr.clear();
                        name.clear();
                        typing = false;
                        format!("Paired with {}.", c.name)
                    }
                    Err(e) => format!("Could not pair: {e:#}"),
                };
            }
        }
        if !note.is_empty() {
            wrapped(ui, &note, semi(12.0), t.accent);
        }
        ui.add_space(8.0);
        let mut offer = crate::model::ui_pref_bool("offer_copied_links", true);
        switch_row(ui, "phone_offer_links", &mut offer, "Offer copied links to my computers", "A link you copy here can be downloaded on a paired computer.");
        if offer != crate::model::ui_pref_bool("offer_copied_links", true) {
            crate::model::ui_pref_set_bool("offer_copied_links", offer);
        }
        ui.data_mut(|d| d.insert_temp(id, (addr, code, name, note, typing)));
    });
}

/// A QR code drawn as squares on white (pairing).
fn qr_box(ui: &mut Ui, text: &str, side: f32) {
    let Some((w, dark)) = crate::remote::qr_squares(text) else { return };
    let side = side.min(ui.available_width());
    let (r, _) = ui.allocate_exact_size(Vec2::splat(side), Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 8.0, egui::Color32::WHITE);
    let quiet = 2.0;
    let cell = side / (w as f32 + quiet * 2.0);
    for y in 0..w {
        for x in 0..w {
            if dark[y * w + x] {
                let min = egui::pos2(r.left() + (x as f32 + quiet) * cell, r.top() + (y as f32 + quiet) * cell);
                p.rect_filled(egui::Rect::from_min_size(min, Vec2::splat(cell + 0.5)), 0.0, egui::Color32::BLACK);
            }
        }
    }
}


/// `label` in the middle of `r`: its capitals are centred, not the font's
/// line box (which sits low and made labels look off).
fn centred(p: &egui::Painter, r: Rect, label: &str, font: egui::FontId, col: Color32) {
    let sz = crate::shaped::measure(p, label, &font, None);
    let mut at = r.center() - sz / 2.0;
    if !crate::shaped::needs_shaping(label) {
        let cap = p.layout_no_wrap("H".into(), font.clone(), col);
        at.y = r.center().y - cap.mesh_bounds.center().y;
    }
    crate::shaped::paint(p, at, label, &font, col, None);
}

#[derive(PartialEq, Clone, Copy)]
enum Btn {
    Plain,
    Primary,
    Danger,
}

/// A button filling exactly `r`.
fn btn_at(ui: &mut Ui, r: Rect, salt: impl std::hash::Hash, label: &str, kind: Btn) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let resp = ui.interact(r, ui.id().with(("btn_at", salt)), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered();
    let red = Color32::from_rgb(0xEF, 0x44, 0x44);
    let (fill, bd, fg) = match kind {
        Btn::Primary => (if hov { t.accent_hi } else { t.accent }, t.accent, Color32::WHITE),
        Btn::Danger => (if hov { red.gamma_multiply(0.18) } else { t.btn }, if hov { red } else { t.btn_bd }, red),
        Btn::Plain => (if hov { t.btn_hover } else { t.btn }, t.btn_bd, t.text),
    };
    let p = ui.painter();
    p.rect(r, if classic() { 2.0 } else { 6.0 }, fill, Stroke::new(1.0_f32, bd), StrokeKind::Inside);
    centred(p, r, label, reg(11.0), fg);
    resp.clicked()
}

/// Settings → Remote control on the PC: a switch, then (while it is on)
/// one card each for adding a device, the devices, another computer, and
/// the rarely needed rest.
fn remote_page(ui: &mut Ui, port_text: &mut String, phone_key: &mut Option<String>) {
    // Not on this page (Appearance skips these cards): no gaps either.
    if card_hidden("Remote control") {
        return;
    }
    let t = tok();
    let was_on = crate::model::ui_pref_bool("remote_enabled", false);
    let mut on = was_on;
    let mut open = true;
    card(ui, "Remote control", None, &mut open, |ui| {
        switch_row(ui, "remote_enabled", &mut on, "Connect a phone or another computer", "Send downloads both ways and control this PC from your phone, on the same Wi-Fi.");
    });
    if on != was_on {
        crate::model::ui_pref_set_bool("remote_enabled", on);
        if on && crate::remote::current_code().is_none() {
            crate::remote::new_code();
        }
    }
    if !on {
        return;
    }
    ui.ctx().request_repaint_after(std::time::Duration::from_secs(5));
    let https = crate::model::ui_pref_bool("remote_https", false);
    let port = port_text.trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(crate::remote::DEFAULT_PORT);
    let host = crate::remote::lan_address().unwrap_or_else(|| "this-computer".into());
    let base = format!("{}://{host}:{port}", if https { "https" } else { "http" });

    // ---- Add a device: QR | code | New code ----
    ui.add_space(8.0);
    let mut open = true;
    card(ui, "Add a device", None, &mut open, |ui| {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(Vec2::new(w, 104.0), Sense::hover());
        let mut x = r.left();
        let code = crate::remote::current_code();
        if let Some(link) = crate::remote::pair_link().filter(|_| code.is_some()) {
            let q = Rect::from_min_size(r.min, Vec2::splat(104.0));
            qr_box(&mut ui.new_child(egui::UiBuilder::new().max_rect(q)), &link, 104.0);
            x = q.right() + 16.0;
        }
        let bw = 92.0;
        let btn = Rect::from_center_size(egui::pos2(r.right() - bw / 2.0, r.center().y), Vec2::new(bw, 30.0));
        let text_w = (btn.left() - 12.0 - x).max(60.0);
        let mut c = ui.new_child(egui::UiBuilder::new().max_rect(Rect::from_min_size(egui::pos2(x, r.top() + 8.0), Vec2::new(text_w, 90.0))).layout(egui::Layout::top_down(egui::Align::Min)));
        c.spacing_mut().item_spacing.y = 5.0;
        match &code {
            Some((code, left)) => {
                wrapped(&mut c, &format!("{} {}", &code[..code.len() / 2], &code[code.len() / 2..]), semi(24.0), t.accent);
                wrapped(&mut c, "Scan the picture with the phone app, or type this code there.", reg(10.5), t.text);
                wrapped(&mut c, &format!("Works once, for {} more min", (left + 59) / 60), reg(10.0), t.muted);
            }
            None => {
                wrapped(&mut c, "Press Show code to add a phone or computer", semi(12.0), t.text);
                wrapped(&mut c, "On the phone: Settings, Remote control, Scan QR code.", reg(10.5), t.text2);
            }
        }
        if btn_at(ui, btn, "new_code", if code.is_some() { "New code" } else { "Show code" }, if code.is_some() { Btn::Plain } else { Btn::Primary }) {
            crate::remote::new_code();
        }
    });

    // ---- My devices: one row for each, whichever way it was paired ----
    struct Dev {
        name: String,
        added: String,
        keys: Vec<String>,
        address: Option<String>,
    }
    let links = crate::sendto::links();
    let mut devs: Vec<Dev> = Vec::new();
    for d in crate::remote::load().devices {
        match devs.iter_mut().find(|x| x.name == d.name) {
            Some(x) => x.keys.push(d.token_sha),
            None => devs.push(Dev { name: d.name, added: d.added, keys: vec![d.token_sha], address: None }),
        }
    }
    for c in crate::sendto::computers() {
        match devs.iter_mut().find(|x| x.name == c.name && x.address.is_none()) {
            Some(x) => x.address = Some(c.address),
            None => devs.push(Dev { name: c.name, added: String::new(), keys: Vec::new(), address: Some(c.address) }),
        }
    }
    if !devs.is_empty() {
        ui.add_space(8.0);
        let mut open = true;
        card(ui, "My devices", None, &mut open, |ui| {
            let rn_id = egui::Id::new("remote_rename");
            let mut renaming: Option<(String, String)> = ui.data(|d| d.get_temp(rn_id)).flatten();
            for (i, d) in devs.iter().enumerate() {
                let w = ui.available_width();
                let (r, _) = ui.allocate_exact_size(Vec2::new(w, 64.0), Sense::hover());
                if i > 0 {
                    ui.painter().hline(r.x_range(), r.top(), Stroke::new(1.0_f32, t.border));
                }
                let (bw, bh) = (84.0, 26.0);
                let up = Rect::from_min_size(egui::pos2(r.right() - bw, r.center().y - bh - 2.0), Vec2::new(bw, bh));
                let down = up.translate(Vec2::new(0.0, bh + 4.0));
                let left = Rect::from_min_max(egui::pos2(r.left(), r.center().y - 26.0), egui::pos2(up.left() - 12.0, r.center().y + 26.0));
                let editing = renaming.as_ref().is_some_and(|(n, _)| *n == d.name);
                if editing {
                    let mut text = renaming.as_ref().map(|(_, x)| x.clone()).unwrap_or_default();
                    let field = Rect::from_center_size(left.center(), Vec2::new(left.width(), 30.0));
                    let mut c = ui.new_child(egui::UiBuilder::new().max_rect(field));
                    input_box(&mut c, "remote_rename_in", &mut text, field.width(), false, false, "Name");
                    let save = btn_at(ui, up, ("save", i), "Save", Btn::Primary) || ui.input(|k| k.key_pressed(egui::Key::Enter));
                    if save {
                        for k in &d.keys {
                            crate::remote::rename_device(k, &text);
                        }
                        if let Some(a) = &d.address {
                            crate::sendto::rename(a, &text);
                        }
                        renaming = None;
                    } else if btn_at(ui, down, ("cancel", i), "Cancel", Btn::Plain) {
                        renaming = None;
                    } else {
                        renaming = Some((d.name.clone(), text));
                    }
                } else {
                    let link = links.iter().find(|(c, _)| Some(&c.address) == d.address.as_ref()).map(|l| l.1);
                    let sub = match (&d.address, d.keys.is_empty()) {
                        _ if link == Some(crate::sendto::Link::Forgotten) => "Pair it again: it does not recognise this PC".to_string(),
                        _ if link == Some(crate::sendto::Link::Connected) => "Connected".to_string(),
                        (Some(_), false) => "Sends and receives".to_string(),
                        (Some(_), true) => "This PC can send to it".to_string(),
                        (None, _) => format!("Controls this PC, paired {}", d.added),
                    };
                    device_row(&mut ui.new_child(egui::UiBuilder::new().max_rect(left)), &d.name, &sub);
                    if btn_at(ui, up, ("rename", i), "Rename", Btn::Plain) {
                        renaming = Some((d.name.clone(), d.name.clone()));
                    }
                    if btn_at(ui, down, ("remove", i), "Remove", Btn::Danger) {
                        for k in &d.keys {
                            crate::remote::remove_device(k);
                        }
                        if let Some(a) = &d.address {
                            crate::sendto::forget(a);
                        }
                    }
                }
            }
            ui.data_mut(|d| d.insert_temp(rn_id, renaming));
        });
    }

    // ---- Another computer (folded) ----
    ui.add_space(8.0);
    let mut open = false;
    card(ui, "Send to another computer", None, &mut open, |ui| send_to_ui(ui));

    // ---- The rest (folded) ----
    ui.add_space(8.0);
    let mut open = false;
    card(ui, "Port, HTTPS and shortcuts", None, &mut open, |ui| {
        let mut c = field_row(ui, "remote_port", "Port", None, Some("1024 to 65535. Allow it through the firewall if Windows asks."));
        input_box(&mut c, "remote_port_in", port_text, 120.0, true, false, &crate::remote::DEFAULT_PORT.to_string());
        let mut https_on = https;
        switch_row(ui, "remote_https", &mut https_on, "Use HTTPS", "Encrypts the page with this computer's own certificate. The phone warns once: check the fingerprint matches.");
        if https_on != https {
            crate::model::ui_pref_set_bool("remote_https", https_on);
        }
        if https {
            if let Some(fp) = crate::remote::fingerprint() {
                ui.add(egui::Label::new(egui::RichText::new(format!("Fingerprint (SHA-256): {fp}")).font(reg(9.5)).color(t.muted)).selectable(true).wrap());
            }
        }
        ui.add_space(10.0);
        sec_head(ui, "Without the app");
        ui.add(egui::Label::new(egui::RichText::new(format!("Open {base}/ in any phone's browser and type the code.")).font(reg(10.5)).color(t.text2)).selectable(true).wrap());
        ui.add_space(6.0);
        wrapped(ui, "For a Share menu entry (iPhone Shortcuts, Android HTTP Shortcuts), make a key:", reg(10.5), t.text2);
        ui.add_space(6.0);
        if button(ui, "Make a shortcut key", false).clicked() {
            *phone_key = Some(crate::remote::new_shortcut_key("Phone shortcut"));
        }
        if let Some(key) = phone_key.as_ref() {
            ui.add_space(6.0);
            ui.add(egui::Label::new(egui::RichText::new(format!("Key:  {key}")).font(egui::FontId::monospace(11.0)).color(t.accent)).selectable(true));
            hint(ui, "Shown once: copy it now. It appears under My devices as \"Phone shortcut\".");
            wrapped(ui, &format!("Request: POST {base}/api/add, header Authorization = Bearer <key>, JSON body {{\"url\": \"<the shared link>\"}}."), reg(10.5), t.text);
        }
    });
    ui.add_space(8.0);
}

/// "Send to another computer": this one's name, copied links, and pairing
/// with a device that shows its code. The paired ones are under My devices.
fn send_to_ui(ui: &mut Ui) {
    let t = tok();
    let id = egui::Id::new("sendto_form");
    let (mut addr, mut code, mut name, mut note): (String, String, String, String) = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    let host_of = |a: &str| a.split("://").nth(1).unwrap_or(a).to_string();
    let mut mine = crate::model::ui_pref_str("device_name", "");
    let shown = crate::sendto::this_computer();
    let mut c = field_row(ui, "sendto_myname", "This computer's name", None, Some("Phones and other computers see it by this name."));
    if input_box(&mut c, "sendto_myname_in", &mut mine, 260.0, false, false, &shown).changed() {
        crate::model::ui_pref_set_str("device_name", mine.trim());
    }
    let mut offer = crate::model::ui_pref_bool("offer_copied_links", true);
    switch_row(ui, "sendto_offer", &mut offer, "Offer copied links to my phones", "A download link you copy here pops up on your paired phones.");
    if offer != crate::model::ui_pref_bool("offer_copied_links", true) {
        crate::model::ui_pref_set_bool("offer_copied_links", offer);
    }

    let pcs = crate::sendto::computers();
    // Pair with a device.
    ui.add_space(12.0);
    sec_head(ui, "Pair with a phone or computer");
    let finding = PHONE_FINDING.load(std::sync::atomic::Ordering::Relaxed);
    ui.horizontal(|ui| {
        if button(ui, if finding { "Looking\u{2026}" } else { "Find devices on this network" }, false).clicked() && !finding {
            PHONE_FINDING.store(true, std::sync::atomic::Ordering::Relaxed);
            let ctx = ui.ctx().clone();
            crate::threads::go(move || {
                let v = crate::sendto::discover();
                for c in crate::sendto::computers() {
                    let host = c.address.split("://").nth(1).unwrap_or(&c.address).split(':').next().unwrap_or("").to_string();
                    if c.name == host {
                        if let Some((n, _)) = v.iter().find(|(_, a)| *a == c.address) {
                            crate::sendto::rename(&c.address, n);
                        }
                    }
                }
                *PHONE_FOUND.lock().unwrap() = Some(v);
                PHONE_FINDING.store(false, std::sync::atomic::Ordering::Relaxed);
                ctx.request_repaint();
            });
        }
    });
    if finding {
        ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
    }
    let found = PHONE_FOUND.lock().unwrap().clone();
    if let Some(found) = found {
        let paired: Vec<String> = pcs.iter().map(|c| c.address.clone()).collect();
        let fresh: Vec<_> = found.iter().filter(|(_, a)| !paired.contains(a)).collect();
        if fresh.is_empty() {
            hint(ui, if found.is_empty() { "No device answered: turn on Remote control there, on the same network." } else { "Every device found is already paired." });
        }
        for (n, a) in fresh {
            if device_row(ui, n, &host_of(a)).on_hover_text("Pair with this one").clicked() {
                addr = host_of(a);
                name = n.clone();
                note = format!("Now type the pairing code {n} shows.");
            }
        }
    }
    ui.add_space(6.0);
    let mut c = field_row(ui, "sendto_addr", "Address", None, None);
    input_box(&mut c, "sendto_addr_in", &mut addr, 260.0, false, false, "192.168.1.20:8765");
    let mut c = field_row(ui, "sendto_code", "Pairing code", None, None);
    input_box(&mut c, "sendto_code_in", &mut code, 260.0, false, false, "6 digits shown there");
    let mut c = field_row(ui, "sendto_name", "Name (optional)", None, None);
    input_box(&mut c, "sendto_name_in", &mut name, 260.0, false, false, "e.g. My phone");
    let mut c = field_row(ui, "sendto_pair", "", None, None);
    let ready = !addr.trim().is_empty() && code.trim().len() >= 4;
    if c.add_enabled_ui(ready, |ui| button(ui, "Pair", true)).inner.clicked() {
        note = match crate::sendto::pair(&addr, &code, &name) {
            Ok(p) => {
                code.clear();
                addr.clear();
                name.clear();
                format!("Paired with {}.", p.name)
            }
            Err(e) => format!("Could not pair: {e:#}"),
        };
    }
    if !note.is_empty() {
        wrapped(ui, &note, semi(11.0), t.accent);
    }
    ui.data_mut(|d| d.insert_temp(id, (addr, code, name, note)));
}

/// Settings → Site rules: a list of sites, and the chosen one's fields
/// (saved as they change). Used by both Settings looks.
/// The offers, read from disk every two seconds (not each frame).
fn site_offers(ui: &mut Ui) -> Vec<crate::places::Offer> {
    let id = egui::Id::new("site_offers");
    let now = ui.input(|i| i.time);
    if let Some((at, list)) = ui.data(|d| d.get_temp::<(f64, Vec<crate::places::Offer>)>(id)) {
        if now - at < 2.0 {
            return list;
        }
    }
    let list = crate::places::offers();
    ui.data_mut(|d| d.insert_temp(id, (now, list.clone())));
    list
}

fn site_rules_ui(ui: &mut Ui) {
    let mut rules = crate::model::site_rules();
    let before = rules.clone();
    let sel_id = egui::Id::new("site_rules_sel");
    let mut sel: Option<usize> = ui.data(|d| d.get_temp(sel_id)).flatten().filter(|i: &usize| *i < rules.len());
    ui.label(egui::RichText::new("Each site's own settings, for its subdomains too. Empty fields keep the normal ones.").small().weak());
    ui.add_space(4.0);
    // Three downloads of one site in one folder: a rule on offer.
    for o in site_offers(ui) {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(format!("{}  \u{2192}  {}", o.site, o.folder)).small());
            let (yes, no) = (ui.small_button("Always").clicked(), ui.small_button("No").clicked());
            if yes || no {
                crate::places::answer(&o, yes);
                rules = crate::model::site_rules();
                ui.data_mut(|d| d.remove::<(f64, Vec<crate::places::Offer>)>(egui::Id::new("site_offers")));
            }
        });
    }
    let before = if rules == before { before } else { rules.clone() };
    ui.horizontal(|ui| {
        if ui.button("+ Add site").clicked() {
            rules.push(crate::model::SiteRule { host: "example.com".into(), ..Default::default() });
            sel = Some(rules.len() - 1);
        }
        if ui.add_enabled(sel.is_some(), egui::Button::new("Delete")).clicked() {
            if let Some(i) = sel.take() {
                rules.remove(i);
            }
        }
    });
    ui.add_space(4.0);
    egui::Frame::group(ui.style()).show(ui, |ui| {
        ui.set_min_width(ui.available_width() - 8.0);
        if rules.is_empty() {
            ui.label(egui::RichText::new("No site rules yet.").weak());
        }
        for (i, r) in rules.iter().enumerate() {
            let mut bits = Vec::new();
            if r.connections > 0 {
                bits.push(format!("{} conn.", r.connections));
            }
            if r.limit_kbps > 0 {
                bits.push(format!("{} KB/s", r.limit_kbps));
            }
            if !r.user_agent.is_empty() {
                bits.push("user agent".into());
            }
            if !r.headers.trim().is_empty() {
                bits.push("headers".into());
            }
            if !r.proxy.is_empty() {
                bits.push(if r.proxy == "direct" { "no proxy".into() } else { "proxy".into() });
            }
            if r.ignore_certs {
                bits.push("any certificate".into());
            }
            if !r.folder.is_empty() {
                bits.push("own folder".into());
            }
            if !r.quality.is_empty() {
                bits.push(r.quality.clone());
            }
            let text = if bits.is_empty() { r.host.clone() } else { format!("{}  \u{b7}  {}", r.host, bits.join(", ")) };
            if ui.selectable_label(sel == Some(i), text).clicked() {
                sel = if sel == Some(i) { None } else { Some(i) };
            }
        }
    });
    if let Some(r) = sel.and_then(|i| rules.get_mut(i)) {
        ui.add_space(6.0);
        // Beside its label; narrower where the card is (a phone).
        let w = (ui.available_width() - 150.0).clamp(120.0, 300.0);
        egui::Grid::new("site_rule_grid").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
            ui.label("Site");
            ui.add(egui::TextEdit::singleline(&mut r.host).desired_width(w).hint_text("example.com"));
            ui.end_row();
            ui.label("Connections");
            let mut c = if r.connections == 0 { String::new() } else { r.connections.to_string() };
            if ui.add(egui::TextEdit::singleline(&mut c).desired_width(60.0).hint_text("normal")).changed() {
                r.connections = c.trim().parse::<usize>().unwrap_or(0).min(32);
            }
            ui.end_row();
            ui.label("Speed limit (KB/s)");
            let mut l = if r.limit_kbps == 0 { String::new() } else { r.limit_kbps.to_string() };
            if ui.add(egui::TextEdit::singleline(&mut l).desired_width(60.0).hint_text("none")).changed() {
                r.limit_kbps = l.trim().parse::<u64>().unwrap_or(0);
            }
            ui.end_row();
            ui.label("User agent");
            ui.add(egui::TextEdit::singleline(&mut r.user_agent).desired_width(w).hint_text("normal"));
            ui.end_row();
            ui.label("Referer");
            ui.add(egui::TextEdit::singleline(&mut r.referer).desired_width(w).hint_text("when the link has none"));
            ui.end_row();
            ui.label("Headers");
            ui.add(egui::TextEdit::multiline(&mut r.headers).desired_width(w).desired_rows(2).hint_text("Name: value (one per line)"));
            ui.end_row();
            ui.label("Proxy");
            ui.add(egui::TextEdit::singleline(&mut r.proxy).desired_width(w).hint_text("normal · direct · http://host:port · socks5://host:port"));
            ui.end_row();
            ui.label("Save to");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut r.folder).desired_width(w - 80.0).hint_text("where it would go"));
                let pressed = ui.button("Choose\u{2026}").clicked();
                if let Some(f) = crate::platform::ask_path(ui.ctx(), "site_rule_dir", pressed, || rfd::FileDialog::new().pick_folder()) {
                    r.folder = f.to_string_lossy().to_string();
                }
            });
            ui.end_row();
            ui.label("Quality");
            ui.add(egui::TextEdit::singleline(&mut r.quality).desired_width(90.0).hint_text("normal"));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut r.ignore_certs, "Ignore this site's certificate errors");
            ui.end_row();
        });
    }
    ui.data_mut(|d| d.insert_temp(sel_id, sel));
    if rules != before {
        crate::model::save_site_rules(&rules);
    }
}

fn conn_exceptions() -> Vec<(String, usize)> {
    crate::model::ui_pref_str("conn_exceptions", "")
        .split(';')
        .filter_map(|e| {
            let (h, n) = e.split_once('=')?;
            Some((h.trim().to_string(), n.trim().parse().ok()?))
        })
        .filter(|(h, _)| !h.is_empty())
        .collect()
}

fn set_conn_exceptions(v: &[(String, usize)]) {
    let s: Vec<String> = v.iter().map(|(h, n)| format!("{h}={n}")).collect();
    crate::model::ui_pref_set_str("conn_exceptions", &s.join(";"));
}

/// Windows' own proxy ("host:port", or the http= part of a per-protocol list).
fn system_proxy() -> Option<(String, String)> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let out = std::process::Command::new("reg")
            .args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings", "/v", "ProxyServer"])
            .creation_flags(0x0800_0000)
            .output()
            .ok()?;
        let text = String::from_utf8_lossy(&out.stdout);
        let val = text.lines().find(|l| l.contains("ProxyServer"))?.split_whitespace().last()?.to_string();
        let one = val.split(';').find(|p| p.starts_with("http=")).map(|p| p.trim_start_matches("http=").to_string()).unwrap_or_else(|| val.split(';').next().unwrap_or("").to_string());
        let one = one.trim_start_matches("http://").to_string();
        let (h, p) = one.rsplit_once(':').unwrap_or((one.as_str(), "8080"));
        if h.is_empty() {
            return None;
        }
        Some((h.to_string(), p.to_string()))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// The Dial Up / VPN connections Windows knows (its phone book).
fn ras_entries() -> Vec<String> {
    #[cfg(windows)]
    {
        let Some(app) = std::env::var_os("APPDATA") else { return Vec::new() };
        let pbk = std::path::Path::new(&app).join(r"Microsoft\Network\Connections\Pbk\rasphone.pbk");
        std::fs::read_to_string(pbk)
            .map(|t| t.lines().filter_map(|l| l.trim().strip_prefix('[')?.strip_suffix(']').map(str::to_string)).collect())
            .unwrap_or_default()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

/// Dial `name` with Windows' rasdial, retrying as the Redial options say.
fn dial(name: String, user: String, pass: String) {
    #[cfg(windows)]
    crate::threads::go(move || {
        use std::os::windows::process::CommandExt;
        let tries = crate::model::ui_pref_str("dial_redial", "0").trim().parse::<u32>().unwrap_or(0);
        let wait = crate::model::ui_pref_str("dial_redial_wait", "30").trim().parse::<u64>().unwrap_or(30).clamp(1, 3600);
        let mut n = 0;
        loop {
            let mut c = std::process::Command::new("rasdial");
            c.arg(&name);
            if !user.is_empty() {
                c.arg(&user).arg(&pass);
            }
            if c.creation_flags(0x0800_0000).status().is_ok_and(|s| s.success()) {
                return;
            }
            n += 1;
            if tries > 0 && n > tries {
                return;
            }
            std::thread::sleep(std::time::Duration::from_secs(wait));
        }
    });
    #[cfg(not(windows))]
    let _ = (name, user, pass);
}

// ---- the dialog's own controls: small, square, Windows-like ----

/// The face of edit boxes, lists and drop-downs: white on a light dialog,
/// as Windows draws them.
fn c_field() -> Color32 {
    let t = tok();
    if t.bg.r() as u32 + t.bg.g() as u32 + t.bg.b() as u32 > 384 {
        Color32::WHITE
    } else {
        t.input
    }
}

/// Control height (edit boxes, combo boxes) and text size.
const C_H: f32 = 22.0;
const C_FONT: f32 = 11.5;

fn c_text(ui: &mut Ui, s: &str) -> Response {
    c_text_col(ui, s, tok().text)
}

fn c_text_en(ui: &mut Ui, s: &str, enabled: bool) -> Response {
    c_text_col(ui, s, if enabled { tok().text } else { tok().muted })
}

fn c_text_col(ui: &mut Ui, s: &str, col: Color32) -> Response {
    let s = crate::i18n::t(s);
    let (font, _) = legible(s, reg(C_FONT), col);
    crate::shaped::label(ui, s, font, col, true)
}

/// Drop-down lists and other stock widgets as a classic dialog draws
/// them: white, square, a thin frame, the dialog's small text.
fn classic_widgets(ui: &mut Ui) {
    let t = tok();
    let style = ui.style_mut();
    style.spacing.button_padding = Vec2::new(6.0, 2.0);
    for ts in [egui::TextStyle::Body, egui::TextStyle::Button] {
        style.text_styles.insert(ts, reg(C_FONT));
    }
    let v = &mut style.visuals;
    for (w, bd) in [(&mut v.widgets.inactive, t.btn_bd), (&mut v.widgets.hovered, t.accent), (&mut v.widgets.active, t.accent), (&mut v.widgets.open, t.accent)] {
        w.weak_bg_fill = c_field();
        w.bg_fill = c_field();
        w.corner_radius = egui::CornerRadius::same(4);
        w.bg_stroke = Stroke::new(1.0_f32, bd);
        w.fg_stroke = Stroke::new(1.0_f32, t.text);
        w.expansion = 0.0;
    }
}

/// A push button; returns whether it was clicked.
fn c_btn(ui: &mut Ui, label: &str, enabled: bool, min_w: f32) -> bool {
    c_btn_face(ui, label, enabled, min_w, false)
}

/// The window's main button (OK): the accent's tint.
fn c_btn_main(ui: &mut Ui, label: &str, min_w: f32) -> bool {
    c_btn_face(ui, label, true, min_w, true)
}

fn c_btn_face(ui: &mut Ui, label: &str, enabled: bool, min_w: f32, main: bool) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let (font, _) = legible(label, reg(C_FONT), t.text);
    let tsz = crate::shaped::measure(ui.painter(), label, &font, None);
    let w = (tsz.x + 20.0).max(min_w);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, C_H), if enabled { Sense::click() } else { Sense::hover() });
    let hov = enabled && resp.hovered();
    let p = ui.painter();
    let (fill, edge, ink) = if main {
        (blend(c_field(), t.accent, if hov { 0.24 } else { 0.14 }), t.accent, t.accent)
    } else {
        (if hov { blend(t.btn, t.accent, 0.10) } else { t.btn }, if hov { t.accent } else { t.btn_bd }, t.text)
    };
    p.rect(rect, 5.0, fill, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    if !enabled {
        p.rect_filled(rect, 5.0, c_field().gamma_multiply(0.45));
    }
    crate::shaped::paint(p, rect.center() - tsz / 2.0, label, &font, if enabled { ink } else { t.muted }, None);
    enabled && resp.clicked()
}

/// Width of the buttons at the end of a settings row ("Edit…", "Keys…"):
/// one width for all, so they line up.
const C_ROW_BTN_W: f32 = 76.0;

/// A setting's line: its words on the left, a button at the right end
/// (all such buttons one width), a hairline above.
fn c_row_btn(ui: &mut Ui, label: &str, button: &str, enabled: bool) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let w = ui.available_width();
    let (font, col) = legible(label, reg(C_FONT), t.text2);
    let room = (w - C_ROW_BTN_W - 12.0).max(60.0);
    let tsz = crate::shaped::measure(ui.painter(), label, &font, Some(room));
    let h = (tsz.y + 8.0).max(28.0);
    let first = ui.min_rect().height() < 2.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    if !first {
        ui.painter().hline(rect.x_range(), rect.top() + 0.5, Stroke::new(1.0_f32, t.border));
    }
    crate::shaped::paint(ui.painter(), egui::pos2(rect.left(), rect.center().y - tsz.y / 2.0), label, &font, col, Some(room));
    let br = Rect::from_min_size(egui::pos2(rect.right() - C_ROW_BTN_W, rect.center().y - C_H / 2.0), Vec2::new(C_ROW_BTN_W, C_H));
    let mut b = ui.new_child(egui::UiBuilder::new().max_rect(br).layout(egui::Layout::left_to_right(egui::Align::Center)));
    c_btn(&mut b, button, enabled, C_ROW_BTN_W)
}

/// A check box and its label (wrapping); returns whether it changed.
fn c_check(ui: &mut Ui, on: &mut bool, label: &str, enabled: bool) -> bool {
    let w = ui.available_width();
    c_check_w(ui, on, label, enabled, w)
}

fn c_check_w(ui: &mut Ui, on: &mut bool, label: &str, enabled: bool, w: f32) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let (font, _) = legible(label, reg(C_FONT), t.text);
    let tw = (w - 22.0).max(20.0);
    let tsz = crate::shaped::measure(ui.painter(), label, &font, Some(tw));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, tsz.y.max(16.0) + 4.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let bx = Rect::from_min_size(egui::pos2(rect.min.x + 1.0, rect.min.y + 2.0 + (tsz.y.min(17.0) - 13.0).max(0.0) / 2.0), Vec2::splat(13.0));
    let fill = if !enabled { t.bg } else if *on { t.accent } else { c_field() };
    p.rect(bx, 2.0, fill, Stroke::new(1.0_f32, if *on && enabled { t.accent } else { t.btn_bd }), StrokeKind::Inside);
    if *on {
        crate::dm::dm_icon(p, bx.shrink(2.5), crate::dm::DmIcon::Check, if enabled { Color32::WHITE } else { t.muted }, 1.8);
    }
    crate::shaped::paint(p, egui::pos2(bx.max.x + 6.0, rect.min.y + 2.0), label, &font, if enabled { t.text } else { t.muted }, Some(tw));
    if enabled && resp.clicked() {
        *on = !*on;
        return true;
    }
    false
}

/// A radio button; returns whether it was clicked.
fn c_radio(ui: &mut Ui, on: bool, label: &str) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let (font, _) = legible(label, reg(C_FONT), t.text);
    let tsz = crate::shaped::measure(ui.painter(), label, &font, None);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), tsz.y.max(16.0) + 4.0), Sense::click());
    let p = ui.painter();
    let c = egui::pos2(rect.min.x + 7.5, rect.center().y);
    p.circle(c, 6.5, c_field(), Stroke::new(1.0_f32, if on { t.accent } else { t.btn_bd }));
    if on {
        p.circle_filled(c, 3.5, t.accent);
    }
    crate::shaped::paint(p, egui::pos2(rect.min.x + 20.0, rect.center().y - tsz.y / 2.0), label, &font, t.text, None);
    resp.clicked()
}

/// A single-line edit box.
fn c_edit(ui: &mut Ui, id: &str, buf: &mut String, w: f32, enabled: bool, password: bool) -> Response {
    let t = tok();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w.max(20.0), C_H), Sense::hover());
    ui.painter().rect(rect, 4.0, if enabled { c_field() } else { t.bg }, Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("c_edit", id)).max_rect(rect.shrink2(Vec2::new(5.0, 3.0))).layout(egui::Layout::left_to_right(egui::Align::Center)));
    child.add_enabled(
        enabled,
        egui::TextEdit::singleline(buf).id_salt(("c_edit_in", id)).frame(false).password(password).desired_width(rect.width() - 10.0).font(reg(C_FONT)).margin(egui::Margin::ZERO),
    )
}

/// A multi-line edit box, `rows` lines tall.
fn c_multi(ui: &mut Ui, id: &str, buf: &mut String, rows: usize) -> Response {
    let t = tok();
    let w = ui.available_width();
    let h = rows as f32 * 15.0 + 8.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    ui.painter().rect(rect, 4.0, c_field(), Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    let inner = rect.shrink2(Vec2::new(5.0, 4.0));
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("c_multi", id)).max_rect(inner));
    // Long text scrolls inside the box, never over what follows it.
    child.set_clip_rect(inner.intersect(ui.clip_rect()));
    let mut out = None;
    egui::ScrollArea::vertical().id_salt(("c_multi_s", id)).max_height(h - 8.0).show(&mut child, |ui| {
        out = Some(ui.add(egui::TextEdit::multiline(buf).id_salt(("c_multi_in", id)).frame(false).desired_width(w - 22.0).desired_rows(rows).font(reg(C_FONT)).margin(egui::Margin::ZERO)));
    });
    out.unwrap_or_else(|| ui.allocate_response(Vec2::ZERO, Sense::hover()))
}

/// A thin line across the page.
fn c_sep(ui: &mut Ui) {
    ui.add_space(2.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, tok().border));
    ui.add_space(2.0);
}

/// A rounded chip: a check box and a name (Some), or a dashed action (None).
/// Returns whether it was clicked.
fn c_chip(ui: &mut Ui, label: &str, on: Option<bool>) -> bool {
    let t = tok();
    let label = crate::i18n::t(label);
    let (font, _) = legible(label, reg(C_FONT), t.text);
    let tsz = crate::shaped::measure(ui.painter(), label, &font, None);
    let lead = if on.is_some() { 19.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tsz.x + lead + 18.0, C_H), Sense::click());
    let p = ui.painter();
    let hov = resp.hovered();
    let edge = if hov { t.accent } else { t.btn_bd };
    p.rect(rect, C_H / 2.0, if hov { blend(c_field(), t.accent, 0.06) } else { c_field() }, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    if let Some(v) = on {
        let bx = Rect::from_min_size(egui::pos2(rect.min.x + 8.0, rect.center().y - 6.5), Vec2::splat(13.0));
        p.rect(bx, 2.0, if v { t.accent } else { c_field() }, Stroke::new(1.0_f32, if v { t.accent } else { t.btn_bd }), StrokeKind::Inside);
        if v {
            crate::dm::dm_icon(p, bx.shrink(2.5), crate::dm::DmIcon::Check, Color32::WHITE, 1.8);
        }
    }
    crate::shaped::paint(p, egui::pos2(rect.min.x + 9.0 + lead, rect.center().y - tsz.y / 2.0), label, &font, if on.is_some() { t.text } else { t.text2 }, None);
    resp.clicked()
}

/// A section: its title in small grey letters (with a check box in front
/// when it switches the section on), then its controls. No frame.
fn c_group(ui: &mut Ui, title: &str, check: Option<&mut bool>, body: impl FnOnce(&mut Ui)) {
    let t = tok();
    let title = crate::i18n::t(title).trim_end_matches(':').trim_end_matches('…').trim().to_string();
    ui.add_space(6.0);
    if !title.is_empty() {
        let (font, col) = legible(&title, crate::fonts::semi(11.0), t.text2);
        let tsz = crate::shaped::measure(ui.painter(), &title, &font, None);
        let extra = if check.is_some() { 19.0 } else { 0.0 };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(tsz.x + extra + 4.0, tsz.y.max(15.0) + 2.0), if check.is_some() { Sense::click() } else { Sense::hover() });
        let p = ui.painter();
        if let Some(on) = check {
            let bx = Rect::from_min_size(egui::pos2(rect.min.x + 1.0, rect.center().y - 6.5), Vec2::splat(13.0));
            p.rect(bx, 2.0, if *on { t.accent } else { c_field() }, Stroke::new(1.0_f32, if *on { t.accent } else { t.btn_bd }), StrokeKind::Inside);
            if *on {
                crate::dm::dm_icon(p, bx.shrink(2.5), crate::dm::DmIcon::Check, Color32::WHITE, 1.8);
            }
            if resp.clicked() {
                *on = !*on;
            }
        }
        crate::shaped::paint(ui.painter(), egui::pos2(rect.min.x + extra, rect.center().y - tsz.y / 2.0), &title, &font, col, None);
    }
    ui.vertical(|ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
        body(ui);
    });
}

/// A list view: column titles (name, share of the width; none = no title
/// row), rows of text, an optional check box per row. Returns the row
/// double-clicked.
fn c_list(ui: &mut Ui, id: &str, cols: &[(&str, f32)], rows: &[Vec<String>], sel: &mut Option<usize>, h: f32, mut checks: Option<&mut Vec<bool>>) -> Option<usize> {
    let t = tok();
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let p = ui.painter().clone();
    p.rect(rect, 4.0, c_field(), Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    let head_h = if cols.is_empty() { 0.0 } else { 20.0 };
    let inner = rect.shrink(1.0);
    let xs: Vec<f32> = {
        let mut x = inner.left();
        let mut v = vec![x];
        for (_, f) in cols {
            x += inner.width() * f;
            v.push(x);
        }
        v
    };
    if head_h > 0.0 {
        let hr = Rect::from_min_size(inner.min, Vec2::new(inner.width(), head_h));
        p.rect_filled(hr, 0.0, t.bg);
        p.hline(hr.x_range(), hr.bottom() - 0.5, Stroke::new(1.0_f32, t.border));
        for (i, (name, _)) in cols.iter().enumerate() {
            let name = crate::i18n::t(name);
            let (font, _) = legible(name, reg(C_FONT), t.text);
            let tsz = crate::shaped::measure(&p, name, &font, None);
            let cp = p.with_clip_rect(Rect::from_min_max(egui::pos2(xs[i], hr.top()), egui::pos2(xs[i + 1] - 4.0, hr.bottom())));
            crate::shaped::paint(&cp, egui::pos2(xs[i] + 6.0, hr.center().y - tsz.y / 2.0), name, &font, t.text, None);
            if i + 1 < cols.len() {
                p.vline(xs[i + 1], hr.y_range(), Stroke::new(1.0_f32, t.border));
            }
        }
    }
    let body = Rect::from_min_max(egui::pos2(inner.left(), inner.top() + head_h), inner.max);
    let mut child = ui.new_child(egui::UiBuilder::new().id_salt(("c_list", id)).max_rect(body));
    let mut dbl = None;
    egui::ScrollArea::vertical().id_salt(("c_list_s", id)).auto_shrink([false, false]).max_height(body.height()).show(&mut child, |ui| {
        ui.spacing_mut().item_spacing = Vec2::ZERO;
        for (i, row) in rows.iter().enumerate() {
            let (r, resp) = ui.allocate_exact_size(Vec2::new(body.width(), 18.0), Sense::click());
            let pp = ui.painter();
            let on = *sel == Some(i);
            if on {
                pp.rect_filled(r, 0.0, t.accent.gamma_multiply(0.22));
            } else if resp.hovered() {
                pp.rect_filled(r, 0.0, t.accent.gamma_multiply(0.08));
            }
            let mut x0 = r.left() + 5.0;
            if let Some(c) = checks.as_deref_mut() {
                let bx = Rect::from_min_size(egui::pos2(x0, r.center().y - 6.5), Vec2::splat(13.0));
                let v = c.get(i).copied().unwrap_or(false);
                pp.rect(bx, 2.0, if v { t.accent } else { c_field() }, Stroke::new(1.0_f32, if v { t.accent } else { t.btn_bd }), StrokeKind::Inside);
                if v {
                    crate::dm::dm_icon(pp, bx.shrink(2.5), crate::dm::DmIcon::Check, Color32::WHITE, 1.8);
                }
                let hit = ui.interact(bx.expand(3.0), ui.id().with(("c_list_cb", id, i)), Sense::click());
                if hit.clicked() {
                    if let Some(b) = c.get_mut(i) {
                        *b = !*b;
                    }
                }
                x0 = bx.max.x + 6.0;
            }
            let ncol = row.len().max(1);
            for (k, cell) in row.iter().enumerate() {
                let (left, right) = if cols.is_empty() { (x0, r.right() - 4.0) } else { (if k == 0 { x0 } else { xs[k] + 6.0 }, xs[(k + 1).min(ncol)] - 4.0) };
                let (font, col) = legible(cell, reg(C_FONT), t.text);
                let tsz = crate::shaped::measure(pp, cell, &font, None);
                let cp = pp.with_clip_rect(Rect::from_min_max(egui::pos2(left, r.top()), egui::pos2(right, r.bottom())));
                crate::shaped::paint(&cp, egui::pos2(left, r.center().y - tsz.y / 2.0), cell, &font, col, None);
            }
            if resp.clicked() {
                *sel = Some(i);
            }
            if resp.double_clicked() {
                dbl = Some(i);
            }
        }
    });
    dbl
}

// ===================== concept tokens + primitives =====================

/// The concept's token set, read from the live palette so the window follows
/// System/Dark/Light with every other surface. Slate/blue hex values from the
/// mockup map onto the app's nearest equivalent.
struct Tok {
    /// Window, rail and content background (`--bg`).
    bg: Color32,
    /// Cards and plain buttons (`--bg-secondary`, `--btn-bg`).
    card: Color32,
    /// Text fields and value boxes (`--bg-input`).
    input: Color32,
    /// Hover wash (`--bg-hover`).
    hover: Color32,
    /// Plain/secondary button fill (`--btn-bg`). A real step off the card, so a
    /// secondary button reads as a button instead of stray text: the mockup
    /// pairs `--btn-bg` with `--btn-border` on every non-primary `.btn`.
    btn: Color32,
    /// Plain button border (`--btn-border`).
    btn_bd: Color32,
    /// Plain button hover fill: the next step up from `btn`.
    btn_hover: Color32,
    text: Color32,
    text2: Color32,
    muted: Color32,
    border: Color32,
    accent: Color32,
    accent_hi: Color32,
    /// Toggle/slider trough when off (`--toggle-off`).
    track: Color32,
}

fn tok() -> Tok {
    let p = pl();
    let dark = p.txt.r() > 128;
    let card = if dark { p.surface_lt } else { p.bg };
    Tok {
        bg: p.surface,
        card,
        input: if dark { p.central_bg } else { p.bg },
        hover: if dark { p.dm_hover2 } else { p.surface_lt },
        btn: blend(card, p.txt, 0.08),
        btn_bd: blend(card, p.txt, 0.22),
        btn_hover: blend(card, p.txt, 0.18),
        text: p.txt,
        text2: p.dim,
        muted: if dark { p.dm_lbl } else { p.dm_head },
        border: p.card_bd,
        accent: p.primary,
        accent_hi: if dark {
            blend(p.primary, Color32::WHITE, 0.18)
        } else {
            blend(p.primary, Color32::BLACK, 0.12)
        },
        track: p.track,
    }
}

fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let f = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

/// Translucent accent wash for active rows and brand tiles.
fn wash(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Bangla (and the other shaped scripts) reads smaller and lighter than
/// Latin at the same size, and the muted ink made the hints hard to read: a
/// size up, and the secondary ink instead of the muted one. Latin unchanged.
fn legible(text: &str, font: FontId, color: Color32) -> (FontId, Color32) {
    if !crate::shaped::needs_shaping(text) {
        return (font, color);
    }
    let t = tok();
    let color = if color == t.muted { t.text2 } else { color };
    (FontId::new(font.size + 1.5, font.family), color)
}

fn txt(ui: &mut Ui, s: impl Into<String>, font: FontId, color: Color32) -> Response {
    let s: String = s.into();
    if loose_hidden() {
        return ui.allocate_response(Vec2::ZERO, Sense::hover());
    }
    // Bangla and the other scripts egui cannot shape: through the shaper.
    if crate::shaped::needs_shaping(&s) {
        let (font, color) = legible(&s, font, color);
        return crate::shaped::label(ui, &s, font, color, false);
    }
    ui.add(
        egui::Label::new(egui::RichText::new(s).font(font).color(color))
            .selectable(false)
            .wrap_mode(egui::TextWrapMode::Extend)
            .sense(Sense::hover()),
    )
}

fn wrapped(ui: &mut Ui, s: impl Into<String>, font: FontId, color: Color32) -> Response {
    let s: String = s.into();
    if loose_hidden() {
        return ui.allocate_response(Vec2::ZERO, Sense::hover());
    }
    if crate::shaped::needs_shaping(&s) {
        let (font, color) = legible(&s, font, color);
        return crate::shaped::label(ui, &s, font, color, true);
    }
    ui.add(
        egui::Label::new(egui::RichText::new(s).font(font).color(color))
            .selectable(false)
            .wrap_mode(egui::TextWrapMode::Wrap),
    )
}

/// `h2` of the concept: 16 px semibold with a 16 px gap below.
fn h2(ui: &mut Ui, s: &str) {
    if classic() {
        return;
    }
    let s = crate::i18n::t(s);
    txt(ui, s, semi(16.0), tok().text);
    ui.add_space(16.0);
}

/// Setting label: 12 px, secondary colour.
fn lbl(ui: &mut Ui, s: &str) {
    let s = crate::i18n::t(s);
    index_note(s);
    txt(ui, s, reg(12.0), tok().text2);
}

/// 10 px muted hint.
fn hint(ui: &mut Ui, s: &str) {
    let s = crate::i18n::t(s);
    index_extra(s);
    wrapped(ui, s, reg(10.0), tok().muted);
}

/// Plain button: `--btn-bg` / `--btn-border`, 5 px radius, 6×16 padding.
fn button(ui: &mut Ui, label: &str, primary: bool) -> Response {
    let label = crate::i18n::t(label);
    index_extra(label);
    let t = tok();
    let enabled = ui.is_enabled();
    let fg = if primary {
        Color32::WHITE
    } else if enabled {
        t.text2
    } else {
        t.muted
    };
    let label_size = crate::shaped::measure(ui.painter(), label, &reg(11.0), None);
    let size = Vec2::new(
        label_size.x + 32.0,
        (label_size.y + 12.0).max(28.0),
    );
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered() && enabled;
    let (bg, bd) = if primary {
        (
            if hov { t.accent_hi } else { t.accent },
            if hov { t.accent_hi } else { t.accent },
        )
    } else {
        (if hov { t.btn_hover } else { t.btn }, t.btn_bd)
    };
    // A hovered secondary button also brightens its label, so the highlight is
    // unmistakable even where the fill step is small.
    let fg = if !primary && hov { t.text } else { fg };
    let p = ui.painter();
    if classic() {
        // A Windows push button: square, light face, a 1 px frame; the
        // default one (primary) framed in the accent.
        let face = if hov { blend(t.btn, t.accent, 0.10) } else { t.btn };
        p.rect(rect, 2.0, face, Stroke::new(1.0_f32, if primary { t.accent } else { t.btn_bd }), StrokeKind::Inside);
        let fg = if enabled { t.text } else { t.muted };
        crate::shaped::paint(p, rect.center() - label_size / 2.0, label, &reg(11.0), fg, None);
        return resp;
    }
    p.rect(
        rect,
        5.0,
        bg,
        Stroke::new(1.0_f32, bd),
        StrokeKind::Inside,
    );
    crate::shaped::paint(p, rect.center() - label_size / 2.0, label, &reg(11.0), fg, None);
    resp
}

/// Square icon button (`--btn-icon`, 30×30 / `--rule-btn`, 28×28).
fn icon_sq(ui: &mut Ui, glyph: &str, size: f32, radius: f32) -> Response {
    let t = tok();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    p.rect(
        rect,
        radius,
        if resp.hovered() { t.btn_hover } else { t.btn },
        Stroke::new(1.0_f32, t.btn_bd),
        StrokeKind::Inside,
    );
    p.stext(
        rect.center(),
        Align2::CENTER_CENTER,
        glyph,
        crate::fonts::icon(size * 0.42),
        if resp.hovered() { t.text } else { t.text2 },
    );
    resp
}

/// Rule row button: bordered up/down, borderless delete with a red hover.
fn rule_btn(ui: &mut Ui, glyph: &str, danger: bool) -> Response {
    let t = tok();
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if danger {
        let red = Color32::from_rgb(0xef, 0x44, 0x44);
        if resp.hovered() {
            p.rect_filled(rect, 4.0, wash(red, 24));
        }
        p.stext(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            crate::fonts::icon(12.0),
            if resp.hovered() { red } else { t.muted },
        );
    } else {
        p.rect(
            rect,
            4.0,
            if resp.hovered() { t.btn_hover } else { t.btn },
            Stroke::new(1.0_f32, t.btn_bd),
            StrokeKind::Inside,
        );
        p.stext(
            rect.center(),
            Align2::CENTER_CENTER,
            glyph,
            crate::fonts::icon(12.0),
            if resp.hovered() { t.text } else { t.text2 },
        );
    }
    resp
}

/// Frameless editor inside a painted box (`.input`): 5 px radius, 1 px border,
/// accent border while focused.
fn field(ui: &mut Ui, buf: &mut String, width: Option<f32>, hint: &str) -> Response {
    let t = tok();
    let total = width.unwrap_or_else(|| ui.available_width()).max(60.0);
    let text_w = (total - 20.0).max(20.0);
    let out = egui::Frame::new()
        .fill(t.input)
        .stroke(Stroke::new(1.0_f32, t.border))
        .corner_radius(5.0)
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(text_w);
            ui.add(
                egui::TextEdit::singleline(buf)
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .font(reg(11.0))
                    .text_color(t.text)
                    .hint_text(egui::RichText::new(hint).font(reg(11.0)).color(t.muted))
                    .desired_width(text_w)
                    .vertical_align(egui::Align::Center),
            )
        });
    if out.inner.has_focus() {
        ui.painter().rect_stroke(
            out.response.rect,
            5.0,
            Stroke::new(1.0_f32, t.accent),
            StrokeKind::Inside,
        );
    }
    out.inner
}

/// At the end of a page that scrolls: when the page gets shorter (the phone's
/// keyboard came up), the box being typed in is scrolled back into sight.
pub(crate) fn keep_typing_in_view(ui: &Ui) {
    let (key, now, tall) = (ui.id().with("typing_in_view"), ui.input(|i| i.time), ui.clip_rect().height());
    let (was, mut until) = ui.data(|d| d.get_temp::<(f32, f64)>(key)).unwrap_or((tall, 0.0));
    if tall < was - 1.0 {
        until = now + 0.6;
    }
    ui.data_mut(|d| d.insert_temp(key, (tall, until)));
    if now >= until {
        return;
    }
    if let Some(r) = ui.memory(|m| m.focused()).and_then(|id| ui.ctx().read_response(id)) {
        ui.scroll_to_rect(r.rect.expand2(Vec2::new(0.0, 28.0)), None);
        ui.ctx().request_repaint();
    }
}

/// `.checkbox`: 14×14 box (12×12 compact), accent fill + tick when checked.
/// `full` stretches the click row to the pane width, otherwise it shrinks.
fn checkbox(
    ui: &mut Ui,
    on: &mut bool,
    label: &str,
    box_size: f32,
    font_size: f32,
    full: bool,
) -> bool {
    let label = crate::i18n::t(label);
    index_note(label);
    let t = tok();
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), reg(font_size), t.text);
    // Longer than its row (a phone's): on two lines, not past the edge.
    let room = ui.available_width() - box_size - 10.0;
    let galley = if full && galley.size().x > room {
        ui.painter().layout(label.to_owned(), reg(font_size), t.text, room.max(60.0))
    } else {
        galley
    };
    let w = if full {
        ui.available_width().max(80.0)
    } else {
        box_size + 8.0 + galley.size().x + 2.0
    };
    let h = box_size.max(galley.size().y).max(16.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let br = Rect::from_min_size(
        egui::pos2(rect.left() + 1.0, rect.center().y - box_size / 2.0),
        Vec2::splat(box_size),
    );
    let p = ui.painter();
    let border = if *on {
        t.accent
    } else if resp.hovered() {
        t.text2
    } else {
        // A bare `t.border` is a hairline tuned for the pane background; on a
        // card fill the two values are within one step of each other and the
        // box disappears, so an off box gets a real control border (the
        // concept's `--btn-border`) and the concept's input fill.
        blend(t.border, t.text2, 0.35)
    };
    p.rect(
        br,
        3.0,
        if *on { t.accent } else { t.input },
        Stroke::new(1.5_f32, border),
        StrokeKind::Inside,
    );
    if *on {
        let c = br.center();
        let s = box_size / 14.0;
        let tick = Stroke::new(1.8_f32, Color32::WHITE);
        p.line_segment(
            [c + Vec2::new(-4.5, 0.0) * s, c + Vec2::new(-1.5, 3.0) * s],
            tick,
        );
        p.line_segment(
            [c + Vec2::new(-1.5, 3.0) * s, c + Vec2::new(4.5, -3.5) * s],
            tick,
        );
    }
    p.galley(
        egui::pos2(br.right() + 8.0, rect.center().y - galley.size().y / 2.0),
        galley,
        t.text,
    );
    if resp.clicked() {
        *on = !*on;
        true
    } else {
        false
    }
}

// ---------- Appearance: theme tiles + switch row ----------

/// Which preview a theme tile shows.
#[derive(Clone, Copy)]
enum TileKind {
    System,
    Dark,
    /// True black (OLED screens).
    Amoled,
    Light,
}

/// Signed side of the directed line `a`→`b` (positive = egui's left half-plane).
fn line_side(p: egui::Pos2, a: egui::Pos2, b: egui::Pos2) -> f32 {
    let dx = b.x - a.x;
    let dy = b.y - a.y;
    dx * (p.y - a.y) - dy * (p.x - a.x)
}

/// Sutherland–Hodgman clip of the rect `r` to one half-plane of `a`→`b`. The
/// result is convex, so it goes straight into `Shape::convex_polygon`.
fn clip_half(r: Rect, a: egui::Pos2, b: egui::Pos2, keep_pos: bool) -> Vec<egui::Pos2> {
    let s = |p: egui::Pos2| {
        let v = line_side(p, a, b);
        if keep_pos {
            v
        } else {
            -v
        }
    };
    let pts = [r.left_top(), r.right_top(), r.right_bottom(), r.left_bottom()];
    let mut out = Vec::with_capacity(6);
    for i in 0..4 {
        let cur = pts[i];
        let nxt = pts[(i + 1) % 4];
        let (sc, sn) = (s(cur), s(nxt));
        if sc >= 0.0 {
            out.push(cur);
        }
        if (sc > 0.0 && sn < 0.0) || (sc < 0.0 && sn > 0.0) {
            let t = sc / (sc - sn);
            out.push(egui::pos2(
                cur.x + (nxt.x - cur.x) * t,
                cur.y + (nxt.y - cur.y) * t,
            ));
        }
    }
    out
}

/// Fill `rect` with `color`, optionally clipped to a half-plane.
fn face_rect(
    p: &egui::Painter,
    rect: Rect,
    color: Color32,
    clip: Option<(egui::Pos2, egui::Pos2, bool)>,
) {
    match clip {
        None => {
            p.rect_filled(rect, 0.0, color);
        }
        Some((a, b, kp)) => {
            let pts = clip_half(rect, a, b, kp);
            if pts.len() >= 3 {
                p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
            }
        }
    }
}

/// One mini application window (the mock's `.tp`): head bar with three dots, a
/// sidebar and four content lines, the last one accent. `clip` carves it to one
/// half of the System tile's diagonal.
fn draw_face(
    p: &egui::Painter,
    r: Rect,
    light: bool,
    clip: Option<(egui::Pos2, egui::Pos2, bool)>,
) {
    let c = |hex: u32| Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8);
    let (bg, head, hbd, side, sbd, line, dot) = if light {
        (
            0xffffff, 0xf8fafc, 0xe2e8f0, 0xeef2f7, 0xe2e8f0, 0xdbe3ec, 0xcbd5e1,
        )
    } else {
        (
            0x0f172a, 0x0b1220, 0x1b2637, 0x1e293b, 0x0b1220, 0x334155, 0x334155,
        )
    };
    let accent = c(0x3b82f6);

    face_rect(p, r, c(bg), clip);
    let head_h = (r.height() * 0.17).clamp(7.0, 12.0);
    face_rect(
        p,
        Rect::from_min_max(r.min, egui::pos2(r.max.x, r.min.y + head_h)),
        c(head),
        clip,
    );
    face_rect(
        p,
        Rect::from_min_max(
            egui::pos2(r.min.x, r.min.y + head_h - 1.0),
            egui::pos2(r.max.x, r.min.y + head_h),
        ),
        c(hbd),
        clip,
    );
    let side_w = r.width() * 0.24;
    face_rect(
        p,
        Rect::from_min_max(
            egui::pos2(r.min.x, r.min.y + head_h),
            egui::pos2(r.min.x + side_w, r.max.y),
        ),
        c(side),
        clip,
    );
    face_rect(
        p,
        Rect::from_min_max(
            egui::pos2(r.min.x + side_w, r.min.y + head_h),
            egui::pos2(r.min.x + side_w + 1.0, r.max.y),
        ),
        c(sbd),
        clip,
    );
    // Head dots are circles, so a clipped tile only keeps the ones fully inside.
    for i in 0..3 {
        let dc = egui::pos2(r.min.x + 4.0 + i as f32 * 4.0, r.min.y + head_h / 2.0);
        let keep = match clip {
            None => true,
            Some((a, b, kp)) => {
                let v = line_side(dc, a, b);
                if kp {
                    v > 1.5
                } else {
                    v < -1.5
                }
            }
        };
        if keep {
            p.circle_filled(dc, 1.7, c(dot));
        }
    }
    let main_x = r.min.x + side_w + 4.0;
    let main_w = (r.max.x - 5.0 - main_x).max(6.0);
    let top = r.min.y + head_h + 4.5;
    let step = ((r.max.y - 4.0 - top) / 4.0).max(3.0);
    for (i, wr) in [0.60_f32, 0.90, 0.75, 0.45].iter().enumerate() {
        let lr = Rect::from_min_size(
            egui::pos2(main_x, top + step * i as f32),
            Vec2::new((main_w * wr).max(4.0), 2.5),
        );
        face_rect(p, lr, if i == 3 { accent } else { c(line) }, clip);
    }
}

/// A look's tile: a mini main window in that look's own colours and corners,
/// its name under it, and the accent check badge when it is the active one.
fn look_tile(ui: &mut Ui, salt: &str, w: f32, h: f32, pal: &crate::app::Palette, name: &str, active: bool) -> Response {
    let t = tok();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let resp = ui
        .interact(rect, ui.id().with(("look_tile", salt)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let pad = 4.0;
    let edge = if active { t.accent } else if resp.hovered() { t.muted } else { t.border };
    p.rect(rect, 8.0, t.input, Stroke::new(1.0_f32, edge), StrokeKind::Inside);
    let prev = Rect::from_min_size(
        egui::pos2(rect.min.x + pad, rect.min.y + pad),
        Vec2::new(w - pad * 2.0, (h - pad * 2.0 - 19.0).max(24.0)),
    );
    let r = (pal.radius * 0.5).clamp(1.0, 7.0);
    p.rect_filled(prev, r, pal.bg);
    // Header strip, sidebar, the list panel with rows, one row selected.
    let head = Rect::from_min_size(prev.min, Vec2::new(prev.width(), 9.0));
    p.rect_filled(head, egui::CornerRadius { nw: r as u8, ne: r as u8, sw: 0, se: 0 }, pal.header_bg);
    let side = Rect::from_min_size(egui::pos2(prev.min.x + 3.0, head.max.y + 3.0), Vec2::new(prev.width() * 0.26, prev.height() - 15.0));
    p.rect_filled(side, r * 0.6, pal.surface);
    let list = Rect::from_min_max(egui::pos2(side.max.x + 3.0, side.min.y), egui::pos2(prev.max.x - 3.0, side.max.y));
    p.rect(list, r * 0.6, pal.central_bg, Stroke::new(1.0_f32, pal.card_bd), StrokeKind::Inside);
    let row_h = ((list.height() - 6.0) / 4.0).max(3.0);
    for i in 0..4 {
        let rr = Rect::from_min_size(egui::pos2(list.min.x + 3.0, list.min.y + 3.0 + row_h * i as f32), Vec2::new(list.width() - 6.0, row_h - 2.0));
        if i == 1 {
            p.rect_filled(rr, r * 0.4, pal.sel_bg);
        }
        let tw = rr.width() * [0.55, 0.7, 0.45, 0.6][i];
        p.rect_filled(Rect::from_min_size(egui::pos2(rr.min.x + 2.0, rr.center().y - 1.0), Vec2::new(tw, 2.0)), 1.0, pal.dim);
    }
    // The accent: a button in the header and a progress bar under the list.
    p.rect_filled(Rect::from_min_size(egui::pos2(head.max.x - 18.0, head.min.y + 2.0), Vec2::new(14.0, 5.0)), r * 0.5, pal.acc);
    let bar = Rect::from_min_size(egui::pos2(side.min.x + 3.0, side.min.y + 4.0), Vec2::new(side.width() - 6.0, 2.5));
    p.rect_filled(bar, 1.0, pal.primary);
    p.rect_stroke(prev, r, Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    if active {
        let bc = egui::pos2(prev.max.x - 8.0, prev.max.y - 8.0);
        p.circle_filled(bc, 7.5, t.accent);
        let s = Stroke::new(1.6_f32, Color32::WHITE);
        p.line_segment([bc + Vec2::new(-3.2, -0.2), bc + Vec2::new(-1.0, 2.2)], s);
        p.line_segment([bc + Vec2::new(-1.0, 2.2), bc + Vec2::new(3.4, -2.6)], s);
    }
    p.stext(
        egui::pos2(rect.min.x + pad + 3.0, rect.max.y - pad - 2.0),
        Align2::LEFT_BOTTOM,
        name,
        reg(10.5),
        if active { t.text } else { t.text2 },
    );
    resp
}

/// One theme tile (the mock's `.theme-tile`): a mini-window preview, the name
/// under it and an accent check badge when it is the active theme.
fn theme_tile(
    ui: &mut Ui,
    salt: &str,
    w: f32,
    h: f32,
    kind: TileKind,
    name: &str,
    active: bool,
) -> Response {
    let t = tok();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let resp = ui
        .interact(rect, ui.id().with(("theme_tile", salt)), Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    let pad = 4.0;
    p.rect(
        rect,
        8.0,
        t.input,
        Stroke::new(
            1.0_f32,
            if active {
                t.accent
            } else if resp.hovered() {
                t.muted
            } else {
                t.border
            },
        ),
        StrokeKind::Inside,
    );
    if active {
        p.rect_stroke(rect, 8.0, Stroke::new(1.0_f32, t.accent), StrokeKind::Inside);
    }
    // Preview box (`.tp`): a dark base so a clipped corner never flashes white.
    let prev = Rect::from_min_size(
        egui::pos2(rect.min.x + pad, rect.min.y + pad),
        Vec2::new(w - pad * 2.0, (h - pad * 2.0 - 19.0).max(24.0)),
    );
    p.rect_filled(prev, 5.0, Color32::from_rgb(0x0f, 0x17, 0x2a));
    let inner = prev.shrink(1.0);
    match kind {
        TileKind::System => {
            // Light left of the diagonal, dark right of it.
            let a = egui::pos2(inner.min.x + inner.width() * 0.62, inner.min.y);
            let b = egui::pos2(inner.min.x + inner.width() * 0.38, inner.max.y);
            draw_face(p, inner, true, None);
            draw_face(p, inner, false, Some((a, b, false)));
        }
        TileKind::Dark => draw_face(p, inner, false, None),
        TileKind::Amoled => {
            draw_face(p, inner, false, None);
            // The same face, its background switched off.
            p.rect_filled(inner.shrink(0.0), 4.0, Color32::from_black_alpha(150));
        }
        TileKind::Light => draw_face(p, inner, true, None),
    }
    p.rect_stroke(prev, 5.0, Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    if active {
        let bc = egui::pos2(prev.max.x - 8.0, prev.min.y + 8.0);
        p.circle_filled(bc, 7.5, t.accent);
        let s = Stroke::new(1.6_f32, Color32::WHITE);
        p.line_segment([bc + Vec2::new(-3.2, -0.2), bc + Vec2::new(-1.0, 2.2)], s);
        p.line_segment([bc + Vec2::new(-1.0, 2.2), bc + Vec2::new(3.4, -2.6)], s);
    }
    p.stext(
        egui::pos2(rect.min.x + pad + 3.0, rect.max.y - pad - 2.0),
        Align2::LEFT_BOTTOM,
        name,
        reg(10.5),
        if active { t.text } else { t.text2 },
    );
    resp
}

/// A settings row with its label + hint on the left and a toggle on the right
/// (the mock's `.opt-row`). Only the switch is clickable.
/// "Remove + delete file" sends the file to the Recycle Bin unless this is on.
const DELETE_FOR_GOOD: &str = if cfg!(windows) {
    "Delete files for good, without the Recycle Bin"
} else {
    "Delete files for good, without the Trash"
};

/// Pop-ups (Download complete, progress windows, notices) wait while a
/// full-screen game, film or presentation runs (Windows only).
const QUIET_WHEN_BUSY: &str = "Wait with pop-ups while I play or present in full screen";
/// "Show / hide key": the global key that brings the main window forward
/// or sends it to the tray (src/hotkey.rs).
fn hotkey_combo(ui: &mut Ui, salt: &str) {
    let cur = crate::hotkey::current();
    let name = |k: &str| if k.is_empty() { crate::i18n::t("Off").to_string() } else { k.to_string() };
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(crate::i18n::t("Show / hide key (anywhere in Windows):")).size(11.5));
        egui::ComboBox::from_id_salt(salt).selected_text(name(&cur)).width(130.0).show_ui(ui, |ui| {
            for k in crate::hotkey::CHOICES {
                if ui.selectable_label(cur == *k, name(k)).clicked() {
                    crate::model::ui_pref_set_str("hotkey", k);
                }
            }
        });
    });
}

/// A phone's button: across the whole width.
fn phone_button(ui: &mut Ui, label: &str, primary: bool) -> bool {
    let t = tok();
    let (r, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 46.0), Sense::click());
    let (fill, fg) = if primary { (t.accent, Color32::WHITE) } else { (t.btn, t.text) };
    let fill = if resp.is_pointer_button_down_on() { wash(fill, 200) } else { fill };
    ui.painter().rect_filled(r, 23.0, fill);
    ui.painter().stext(r.center(), Align2::CENTER_CENTER, crate::i18n::t(label), semi(15.0), fg);
    resp.clicked()
}

/// Speeds as internet plans give them (Mbps) instead of bytes (MB/s).
const SPEED_BITS: &str = "Show speeds in bits (Mbps) instead of bytes (MB/s)";

fn switch_row(ui: &mut Ui, salt: &str, on: &mut bool, label: &str, hint: &str) -> bool {
    let (label, hint) = (crate::i18n::t(label), crate::i18n::t(hint));
    index_note(label);
    index_extra(hint);
    let t = tok();
    let w = ui.available_width().max(120.0);
    let sw = 34.0;
    let text_w = (w - sw - 14.0).max(80.0);
    let (lfont, lcol) = legible(label, reg(11.5), t.text);
    let (hfont, hcol) = legible(hint, reg(9.5), t.muted);
    let lsz = crate::shaped::measure(ui.painter(), label, &lfont, None);
    let hsz = crate::shaped::measure(ui.painter(), hint, &hfont, Some(text_w));
    let h = (lsz.y + 3.0 + hsz.y).max(26.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, h), Sense::hover());
    let track = Rect::from_min_size(
        egui::pos2(rect.max.x - sw, rect.center().y - 9.5),
        Vec2::new(sw, 19.0),
    );
    let id = ui.id().with(("switch", salt));
    let resp = ui
        .interact(
            Rect::from_min_max(
                egui::pos2(track.min.x - 4.0, rect.min.y),
                egui::pos2(rect.max.x, rect.max.y),
            ),
            id,
            Sense::click(),
        )
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    let anim = ui.ctx().animate_bool_with_time(id, *on, 0.15);
    let p = ui.painter();
    let top = rect.center().y - h / 2.0;
    if classic() {
        // A check box: the square before its label, the hint under it.
        let bx = Rect::from_min_size(egui::pos2(rect.min.x, top + (lsz.y - 14.0) / 2.0), Vec2::splat(14.0));
        let click = ui.interact(rect, id.with("cb"), Sense::click()).on_hover_cursor(egui::CursorIcon::PointingHand);
        p.rect(bx, 2.0, if *on { t.accent } else { t.input }, Stroke::new(1.0_f32, if *on { t.accent } else { t.btn_bd }), StrokeKind::Inside);
        if *on {
            crate::dm::dm_icon(p, bx.shrink(2.5), crate::dm::DmIcon::Check, Color32::WHITE, 2.0);
        }
        let lx = bx.max.x + 8.0;
        crate::shaped::paint(p, egui::pos2(lx, top), label, &lfont, lcol, None);
        crate::shaped::paint(p, egui::pos2(lx, top + lsz.y + 3.0), hint, &hfont, hcol, Some(text_w));
        if click.clicked() || resp.clicked() {
            *on = !*on;
            return true;
        }
        return false;
    }
    crate::shaped::paint(p, egui::pos2(rect.min.x, top), label, &lfont, lcol, None);
    crate::shaped::paint(p, egui::pos2(rect.min.x, top + lsz.y + 3.0), hint, &hfont, hcol, Some(text_w));
    // Off: a track with enough tone and an edge that the white knob shows
    // on it (in light mode the pale track and the white knob disappeared
    // into the card).
    let off = blend(t.track, t.text2, 0.32);
    p.rect_filled(track, 9.5, blend(off, t.accent, anim));
    if anim < 0.5 {
        p.rect_stroke(track, 9.5, Stroke::new(1.0_f32, t.btn_bd), StrokeKind::Inside);
    }
    p.circle_filled(
        egui::pos2(track.left() + 9.5 + 15.0 * anim, track.center().y),
        7.0,
        Color32::WHITE,
    );
    if resp.clicked() {
        *on = !*on;
        return true;
    }
    false
}

// ---------- Download Engine: cards + field rows ----------

/// `--border-soft`: the card body's hairline, a step off the card fill.
fn soft_line(t: &Tok) -> Color32 {
    blend(t.card, t.border, 0.55)
}

/// A collapsible card (`.card`): one painted head that owns the open state and
/// carries the chevron, then the body behind a hairline.
///
/// Everything is built inside a scope salted with the card title: `Frame` hands
/// every one of its content Uis the same id salt (`Id::from("child")`), so
/// without it the implicit ids of identical widgets in two cards (the head, a
/// checkbox) would collide and a click on one card would hit its twin.
fn card(
    ui: &mut Ui,
    title: &str,
    badge: Option<&str>,
    open: &mut bool,
    body: impl FnOnce(&mut Ui),
) {
    if card_hidden(title) {
        return;
    }
    // Cards whose caller keeps no open state (`let mut open = true` each
    // frame: Extension folder, Events…) remember a collapse here; a click
    // used to flip it for one frame only.
    let open_key = egui::Id::new(("card_open", title));
    if let Some(v) = ui.data(|d| d.get_temp::<bool>(open_key)) {
        *open = v;
    }
    let jump = JUMP.with(|j| j.borrow().as_ref().map(|(c, at)| (c == title, *at))).filter(|(hit, _)| *hit).map(|(_, at)| at);
    if jump.is_some() {
        *open = true;
        ui.data_mut(|d| d.insert_temp(open_key, true));
    }
    let indexing_now = indexing();
    if indexing_now {
        INDEX_CARD.with(|c| *c.borrow_mut() = title.to_string());
        index_note(crate::i18n::t(title));
        if crate::i18n::t(title) != title {
            index_note(title);
        }
    }
    let body = |ui: &mut Ui| {
        IN_CARD.with(|c| c.set(c.get() + 1));
        body(ui);
        IN_CARD.with(|c| c.set(c.get() - 1));
    };
    let t = tok();
    let mut scope = ui.new_child(egui::UiBuilder::new().id_salt(("engine_card", title)));
    let title_en = title;
    let title = crate::i18n::t(title);
    if classic() {
        // A group box: a thin frame, its title set into the top edge. Always
        // open, as a classic dialog's groups are.
        let (tfont, tcol) = legible(title, reg(11.5), t.text);
        let tsz = crate::shaped::measure(scope.painter(), title, &tfont, None);
        let resp = egui::Frame::new()
            .stroke(Stroke::new(1.0_f32, t.border))
            .corner_radius(2.0)
            .inner_margin(egui::Margin { left: 12, right: 12, top: 14, bottom: 10 })
            .outer_margin(egui::Margin { top: 8, bottom: 8, ..Default::default() })
            .show(&mut scope, |ui| {
                ui.set_width(ui.available_width());
                body(ui);
            });
        let r = resp.response.rect;
        let label = Rect::from_min_size(egui::pos2(r.min.x + 9.0, r.min.y - tsz.y / 2.0), Vec2::new(tsz.x + 6.0, tsz.y));
        let p = scope.painter();
        p.rect_filled(label, 0.0, t.bg);
        crate::shaped::paint(p, egui::pos2(label.min.x + 3.0, label.min.y), title, &tfont, tcol, None);
        let _ = (badge, open);
        ui.advance_cursor_after_rect(scope.min_rect());
        return;
    }
    let framed = egui::Frame::new()
        .fill(t.card)
        .stroke(Stroke::new(1.0_f32, t.border))
        .corner_radius(9.0)
        .inner_margin(egui::Margin::ZERO)
        .outer_margin(egui::Margin {
            bottom: 6,
            ..Default::default()
        })
        .show(&mut scope, |ui| {
            let w = ui.available_width();
            let (head, resp) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::click());
            let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
            let p = ui.painter();
            if resp.hovered() {
                p.rect_filled(
                    head,
                    egui::CornerRadius {
                        nw: 9,
                        ne: 9,
                        sw: 0,
                        se: 0,
                    },
                    t.hover,
                );
            }
            let (tfont, tcol) = legible(title, semi(11.5), t.text);
            let tsz = crate::shaped::measure(p, title, &tfont, None);
            crate::shaped::paint(p, egui::pos2(head.left() + 11.0, head.center().y - tsz.y / 2.0), title, &tfont, tcol, None);
            if let Some(b) = badge {
                let bg = p.layout_no_wrap(b.to_owned(), reg(9.0), t.muted);
                let chip = Rect::from_min_size(
                    egui::pos2(
                        head.left() + 11.0 + tsz.x + 6.0,
                        head.center().y - 6.5,
                    ),
                    Vec2::new(bg.size().x + 12.0, 13.0),
                );
                p.rect(
                    chip,
                    6.5,
                    t.input,
                    Stroke::new(1.0_f32, t.border),
                    StrokeKind::Inside,
                );
                p.galley(chip.center() - bg.size() / 2.0, bg, t.muted);
            }
            p.stext(
                egui::pos2(head.right() - 12.0, head.center().y),
                Align2::CENTER_CENTER,
                if *open { "\u{e5ce}" } else { "\u{e5cf}" }, // expand_less / expand_more
                crate::fonts::icon(13.0),
                t.muted,
            );
            if resp.clicked() {
                *open = !*open;
                ui.data_mut(|d| d.insert_temp(open_key, *open));
            }
            if *open || indexing_now {
                let top = ui.cursor().min.y;
                ui.painter().hline(
                    ui.max_rect().x_range(),
                    top,
                    Stroke::new(1.0_f32, soft_line(&t)),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 11,
                        right: 11,
                        top: 8,
                        bottom: 9,
                    })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        body(ui);
                    });
            }
        });
    // A search result's card: scrolled into view once, outlined a moment.
    if let Some(at) = jump {
        let r = framed.response.rect;
        match at {
            None => {
                scope.scroll_to_rect(r, Some(egui::Align::TOP));
                JUMP.with(|j| *j.borrow_mut() = Some((title_en.to_string(), Some(std::time::Instant::now()))));
                scope.ctx().request_repaint();
            }
            Some(t0) if t0.elapsed().as_secs_f32() < 1.8 => {
                scope.painter().rect_stroke(r, 9.0, Stroke::new(2.0_f32, t.accent), StrokeKind::Inside);
                scope.ctx().request_repaint_after(std::time::Duration::from_millis(60));
            }
            Some(_) => JUMP.with(|j| *j.borrow_mut() = None),
        }
    }
    ui.advance_cursor_after_rect(scope.min_rect());
}

/// One `.field`: a 138 px label column, the control column beside it and an
/// optional hint under the control. Returns the Ui the control goes into.
fn field_row(
    ui: &mut Ui,
    id_salt: &str,
    label: &str,
    badge: Option<&str>,
    hint_text: Option<&str>,
) -> Ui {
    let (label, hint_text) = (crate::i18n::t(label), hint_text.map(crate::i18n::t));
    index_note(label);
    let t = tok();
    let full = ui.available_width();
    // A phone is too narrow for two columns: the label on top, the control
    // across the whole width under it, then its hint.
    if on_phone() {
        let ctrl_h: f32 = 34.0;
        let (lfont, lcol) = legible(label, reg(11.0), t.text2);
        let lsz = crate::shaped::measure(ui.painter(), label, &lfont, Some(full));
        let (lrect, _) = ui.allocate_exact_size(Vec2::new(full, lsz.y + 4.0), Sense::hover());
        crate::shaped::paint(ui.painter(), lrect.min, label, &lfont, lcol, Some(full));
        let (crect, _) = ui.allocate_exact_size(Vec2::new(full, ctrl_h), Sense::hover());
        if let Some(h) = hint_text {
            let (hfont, hcol) = legible(h, reg(9.5), t.muted);
            let hsz = crate::shaped::measure(ui.painter(), h, &hfont, Some(full));
            ui.add_space(6.0);
            let (hrect, _) = ui.allocate_exact_size(Vec2::new(full, hsz.y), Sense::hover());
            crate::shaped::paint(ui.painter(), hrect.min, h, &hfont, hcol, Some(full));
        }
        ui.add_space(12.0);
        return ui.new_child(
            egui::UiBuilder::new()
                .id_salt(("field", id_salt))
                .max_rect(crect)
                .layout(egui::Layout::left_to_right(egui::Align::Center)),
        );
    }
    let label_w = 138.0_f32.min((full * 0.42).max(92.0));
    let gap = 11.0;
    let ctrl_w = (full - label_w - gap).max(60.0);
    // Tall enough for a dropdown (taller than a text box): the hint under it
    // was drawn where the dropdown still was, and read as clipped.
    let ctrl_h: f32 = 34.0;
    let hint_h = hint_text.map_or(0.0, |h| crate::shaped::measure(ui.painter(), h, &legible(h, reg(9.5), t.muted).0, Some(ctrl_w)).y);
    // A label longer than its column wraps inside it (the control never
    // covers it); the row grows to fit it.
    let (lfont, lcol) = legible(label, reg(11.0), t.text2);
    let lsz = crate::shaped::measure(ui.painter(), label, &lfont, Some(label_w));
    let top_h = ctrl_h.max(lsz.y + 8.0);
    let (rect, _) = ui.allocate_exact_size(
        Vec2::new(full, top_h + if hint_h > 0.0 { 10.0 + hint_h } else { 0.0 }),
        Sense::hover(),
    );
    let p = ui.painter();
    let ly = rect.top() + (top_h - lsz.y) / 2.0;
    crate::shaped::paint(p, egui::pos2(rect.left(), ly), label, &lfont, lcol, Some(label_w));
    if let Some(b) = badge {
        let bg = p.layout_no_wrap(b.to_owned(), reg(9.0), t.muted);
        let chip = Rect::from_min_size(
            egui::pos2(rect.left() + lsz.x + 6.0, ly + lsz.y / 2.0 - 6.5),
            Vec2::new(bg.size().x + 12.0, 13.0),
        );
        p.rect(
            chip,
            6.5,
            t.input,
            Stroke::new(1.0_f32, t.border),
            StrokeKind::Inside,
        );
        p.galley(chip.center() - bg.size() / 2.0, bg, t.muted);
    }
    if let Some(h) = hint_text {
        let (hfont, hcol) = legible(h, reg(9.5), t.muted);
        crate::shaped::paint(p, egui::pos2(rect.left() + label_w + gap, rect.top() + top_h + 10.0), h, &hfont, hcol, Some(ctrl_w));
    }
    ui.add_space(7.0);
    ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("field", id_salt))
            .max_rect(Rect::from_min_size(
                egui::pos2(rect.left() + label_w + gap, rect.top() + (top_h - ctrl_h) / 2.0),
                Vec2::new(ctrl_w, ctrl_h),
            ))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    )
}

/// `.input`: 6 px radius, 1 px border, accent ring while focused.
fn input_box(
    ui: &mut Ui,
    id: &str,
    buf: &mut String,
    w: f32,
    mono: bool,
    center: bool,
    hint: &str,
) -> Response {
    let t = tok();
    let font = if mono {
        egui::FontId::monospace(10.0)
    } else {
        reg(11.0)
    };
    // Never wider than the room there is (a phone's narrow rows).
    let w = w.min(ui.available_width().max(60.0));
    let text_w = (w - 18.0).max(16.0);
    let out = egui::Frame::new()
        .fill(t.input)
        .stroke(Stroke::new(1.0_f32, t.border))
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(9, 5))
        .show(ui, |ui| {
            ui.set_width(text_w);
            ui.add(
                egui::TextEdit::singleline(buf)
                    .id(egui::Id::new(id))
                    .frame(false)
                    .margin(egui::Margin::ZERO)
                    .font(font.clone())
                    .text_color(t.text)
                    .horizontal_align(if center {
                        egui::Align::Center
                    } else {
                        egui::Align::Min
                    })
                    .hint_text(egui::RichText::new(hint).font(font).color(t.muted))
                    .desired_width(text_w)
                    .vertical_align(egui::Align::Center),
            )
        });
    if out.inner.has_focus() {
        ui.painter().rect_stroke(
            out.response.rect,
            6.0,
            Stroke::new(1.0_f32, t.accent),
            StrokeKind::Inside,
        );
    }
    out.inner
}

/// `.slider-row`: the 4 px slider plus its editable value box (two-way).
fn slider_row(ui: &mut Ui, salt: &str, value: &mut f64, min: f64, max: f64) -> bool {
    let t = tok();
    let w = ui.available_width().max(120.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, 26.0), Sense::hover());
    let box_rect = Rect::from_min_size(
        egui::pos2(rect.right() - 52.0, rect.top()),
        Vec2::new(52.0, 26.0),
    );
    let track_area = Rect::from_min_max(
        egui::pos2(rect.left() + 2.0, rect.top()),
        egui::pos2(box_rect.left() - 10.0, rect.bottom()),
    );
    let resp = ui.interact(
        track_area,
        ui.id().with(("srow", salt)),
        Sense::click_and_drag(),
    );
    let mut changed = false;
    if resp.dragged() || resp.clicked() {
        if let Some(ptr) = resp.interact_pointer_pos() {
            let frac =
                ((ptr.x - track_area.left()) / track_area.width().max(1.0)).clamp(0.0, 1.0) as f64;
            *value = (min + frac * (max - min)).round();
            changed = true;
        }
    }
    let frac = (((*value - min) / (max - min)).clamp(0.0, 1.0)) as f32;
    let cy = rect.center().y;
    let track = Rect::from_min_max(
        egui::pos2(track_area.left(), cy - 2.0),
        egui::pos2(track_area.right(), cy + 2.0),
    );
    let p = ui.painter();
    p.rect_filled(track, 2.0, t.track);
    if frac > 0.0 {
        p.rect_filled(
            Rect::from_min_max(
                track.min,
                egui::pos2(track.left() + track.width() * frac, track.max.y),
            ),
            2.0,
            t.accent,
        );
    }
    let knob = egui::pos2(track.left() + track.width() * frac, cy);
    if resp.hovered() || resp.dragged() {
        p.circle_filled(knob, 9.0, wash(t.accent, 36));
    }
    p.circle_filled(knob, 7.0, t.accent);
    p.circle_stroke(knob, 7.0, Stroke::new(2.0_f32, t.card));
    // An editable box, so a big jump needs no dragging.
    let mut buf = format!("{}", *value as i64);
    let mut box_ui = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("srownum", salt))
            .max_rect(box_rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let r = input_box(&mut box_ui, &format!("srownum{salt}"), &mut buf, 52.0, false, true, "");
    if r.lost_focus() || r.changed() {
        if let Ok(n) = buf.trim().parse::<f64>() {
            let n = n.clamp(min, max);
            if n != *value {
                *value = n;
                changed = true;
            }
        }
    }
    changed
}

/// `.segmented`: option group in an inset trough, accent-filled selection.
fn segmented(ui: &mut Ui, salt: &str, options: &[&str], current: &mut String) -> bool {
    let t = tok();
    index_extra(&options.join(" "));
    let pad = 2.0;
    let gap = 3.0;
    let seg_h = 24.0;
    let gals: Vec<std::sync::Arc<egui::Galley>> = options
        .iter()
        .map(|o| {
            ui.painter()
                .layout_no_wrap((*o).to_owned(), reg(10.5), t.text2)
        })
        .collect();
    // Closer together when the row is narrow: "hibernate" stood outside.
    let text: f32 = gals.iter().map(|g| g.size().x).sum();
    let n = options.len().max(1) as f32;
    let room = ((ui.available_width() - text - gap * (n - 1.0) - pad * 2.0) / n).clamp(8.0, 24.0);
    let widths: Vec<f32> = gals.iter().map(|g| g.size().x + room).collect();
    let total: f32 = widths.iter().sum::<f32>() + gap * (options.len() as f32 - 1.0) + pad * 2.0;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total, seg_h + pad * 2.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        8.0,
        t.input,
        Stroke::new(1.0_f32, t.border),
        StrokeKind::Inside,
    );
    let mut changed = false;
    let mut x = rect.left() + pad;
    for (i, o) in options.iter().enumerate() {
        let seg = Rect::from_min_size(
            egui::pos2(x, rect.top() + pad),
            Vec2::new(widths[i], seg_h),
        );
        let resp = ui
            .interact(seg, ui.id().with(("seg", salt, i)), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        let active = current == o;
        if active {
            p.rect_filled(seg, 6.0, t.accent);
        } else if resp.hovered() {
            p.rect_filled(seg, 6.0, wash(t.text, 10));
        }
        let fg = if active {
            Color32::WHITE
        } else if resp.hovered() {
            t.text
        } else {
            t.text2
        };
        let g = p.layout_no_wrap((*o).to_owned(), reg(10.5), fg);
        p.galley(seg.center() - g.size() / 2.0, g, fg);
        if resp.clicked() && !active {
            *current = (*o).to_string();
            changed = true;
        }
        x += widths[i] + gap;
    }
    changed
}

/// `.btn-dashed` with a leading icon (the "Add window" button).
fn btn_dashed(ui: &mut Ui, glyph: &str, label: &str) -> Response {
    let t = tok();
    let (iw, tw) = {
        let p = ui.painter();
        (
            p.layout_no_wrap(glyph.to_owned(), crate::fonts::icon(12.0), t.text2)
                .size()
                .x,
            p.layout_no_wrap(label.to_owned(), reg(11.0), t.text2)
                .size()
                .x,
        )
    };
    let (rect, resp) = ui.allocate_exact_size(
        Vec2::new(iw + 6.0 + tw + 22.0, 26.0),
        Sense::click(),
    );
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered();
    let fg = if hov { t.accent_hi } else { t.text2 };
    let p = ui.painter();
    dashed_rect(
        p,
        rect,
        6.0,
        Stroke::new(1.0_f32, if hov { t.accent } else { t.btn_bd }),
    );
    let ig = p.layout_no_wrap(glyph.to_owned(), crate::fonts::icon(12.0), fg);
    let tg = p.layout_no_wrap(label.to_owned(), reg(11.0), fg);
    let x = rect.center().x - (iw + 6.0 + tw) / 2.0;
    p.galley(egui::pos2(x, rect.center().y - ig.size().y / 2.0), ig, fg);
    p.galley(
        egui::pos2(x + iw + 6.0, rect.center().y - tg.size().y / 2.0),
        tg,
        fg,
    );
    resp
}

/// One `.window-row`: start — end, cap, unit, delete. Returns "delete me".
fn window_row(ui: &mut Ui, idx: usize, w: &mut SpeedWindow) -> bool {
    let t = tok();
    let full = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(full, 28.0), Sense::hover());
    let mut row = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(("swrow", idx))
            .max_rect(rect)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    row.spacing_mut().item_spacing.x = 7.0;
    input_box(&mut row, "sw_start", &mut w.start, 60.0, true, true, "02:00");
    txt(&mut row, "—", reg(11.0), t.muted);
    input_box(&mut row, "sw_end", &mut w.end, 60.0, true, true, "06:00");
    let mut cap = w.limit_kbps.to_string();
    input_box(&mut row, "sw_cap", &mut cap, 52.0, false, true, "0");
    if let Ok(n) = cap.trim().parse::<u64>() {
        w.limit_kbps = n;
    }
    txt(&mut row, "KB/s", reg(10.0), t.muted);
    let del = rule_btn(&mut row, "\u{e5cd}", true).clicked();
    ui.add_space(6.0);
    del
}

/// Sidebar entry: 14 px icon + 12 px label, 6 px radius, accent active row.
fn rail_item(ui: &mut Ui, icon: &str, label: &str, active: bool) -> bool {
    let label = crate::i18n::t(label);
    let t = tok();
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 30.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 6.0, wash(t.accent, 30));
    } else if resp.hovered() {
        p.rect_filled(rect, 6.0, t.hover);
    }
    let col = if active { t.accent } else { t.text2 };
    if icon.chars().count() == 1 {
        p.stext(egui::pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER, icon, crate::fonts::icon(14.0), col);
    } else {
        crate::app::line_icon(p, egui::pos2(rect.left() + 17.0, rect.center().y), 15.0, icon, col);
    }
    p.stext(
        egui::pos2(rect.left() + 32.0, rect.center().y),
        Align2::LEFT_CENTER,
        label,
        if active { semi(11.5) } else { reg(11.5) },
        col,
    );
    resp.clicked()
}

// ===================== Plugins card pieces =====================

/// Platform brands the helper understands. `follows_text` marks logos that
/// are black/white by design (they invert with the theme); plain ASCII glyphs
/// ("X", "in", …) are drawn as brand initials because Material Icons has no
/// such logo, and are never asked of the icon font (which would box them).
const PLATFORMS: &[(&str, &str, Color32, bool)] = &[
    ("YouTube", "\u{f06a}", Color32::from_rgb(0xff, 0x00, 0x00), false), // smart_display
    ("Facebook", "\u{f234}", Color32::from_rgb(0x18, 0x77, 0xf2), false),
    ("TikTok", "\u{e405}", Color32::from_rgb(0x00, 0x00, 0x00), true), // music_note
    ("Instagram", "\u{e412}", Color32::from_rgb(0xe1, 0x30, 0x6c), false), // photo_camera
    ("X/Twitter", "X", Color32::from_rgb(0x00, 0x00, 0x00), true),
    ("Twitch", "\u{e04b}", Color32::from_rgb(0x91, 0x46, 0xff), false), // videocam
    ("Reddit", "\u{eaa0}", Color32::from_rgb(0xff, 0x45, 0x00), false),
    ("Discord", "\u{ea28}", Color32::from_rgb(0x58, 0x65, 0xf2), false), // sports_esports
    ("Vimeo", "V", Color32::from_rgb(0x1a, 0xb7, 0xea), false),
    ("Snapchat", "\u{ea6e}", Color32::from_rgb(0xe3, 0xc4, 0x00), false),
    ("Dailymotion", "d", Color32::from_rgb(0x00, 0xb8, 0xa9), false),
    ("LinkedIn", "in", Color32::from_rgb(0x0a, 0x66, 0xc2), false),
    ("SoundCloud", "\u{e2bd}", Color32::from_rgb(0xff, 0x55, 0x00), false), // cloud
];

/// Closing tile of the platform grid: the size of the extractor list, so the
/// grid does not read as "these thirteen sites and nothing else".
const MORE_SITES: &str = "1,000+";

/// What the YouTube helper fetches (the card's tick list).
const YTDLP_CAPS: [&str; 6] = [
    "YouTube: videos, audio, playlists, channels",
    "Facebook: public videos and Reels",
    "TikTok, Instagram, Vimeo, Reddit",
    "X (Twitter), LinkedIn and 1,000+ more",
    "Up to 1080p and 4K (needs ffmpeg)",
    "Subtitles, thumbnails and metadata",
];

/// Why ffmpeg is worth having (its own card's tick list).
const FFMPEG_CAPS: [&str; 4] = [
    "Merges separate video and audio streams",
    "Required for 1080p and 4K on YouTube",
    "Remuxes and converts containers",
    "Embeds subtitles and cover art",
];

/// Platform tiles in the concept's `repeat(7, 1fr)` grid: 30 px tiles spread
/// edge to edge, 8 px names, closed by a dashed "1,000+ more" tile.
fn platform_grid(ui: &mut Ui) {
    let t = tok();
    let tiles = PLATFORMS.len() + 1; // + the closing "1,000+" tile
    let gap = 4.0; // `.platform-grid { gap: 6px 4px }`
    let avail = ui.available_width();
    let cols = 7.min(tiles).max(1);
    let col_w = ((avail - gap * (cols as f32 - 1.0)) / cols as f32).max(24.0);
    let rows = tiles.div_ceil(cols);
    // The closing tile's name is two lines ("1,000+" / "more"), so the row
    // holding it is taller. Everything else is one 8 px line.
    let tall_row = (tiles - 1) / cols;
    let row_h = |r: usize| {
        if r == tall_row {
            30.0 + 3.0 + 19.0
        } else {
            30.0 + 3.0 + 10.0
        }
    };
    let total: f32 = (0..rows).map(row_h).sum::<f32>() + 6.0 * (rows as f32 - 1.0).max(0.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, total), Sense::hover());
    let p = ui.painter();
    let mut y = rect.top();
    for r in 0..rows {
        for c in 0..cols {
            let i = r * cols + c;
            if i >= tiles {
                break;
            }
            let cx = rect.left() + c as f32 * (col_w + gap) + col_w / 2.0;
            let tile = Rect::from_center_size(egui::pos2(cx, y + 15.0), Vec2::splat(30.0));
            if i == PLATFORMS.len() {
                // Dashed outline + plus: the extractor list does not stop here.
                dashed_rect(p, tile, 8.0, Stroke::new(1.0_f32, t.btn_bd));
                p.stext(
                    tile.center(),
                    Align2::CENTER_CENTER,
                    "\u{e145}", // add
                    crate::fonts::icon(16.0),
                    t.muted,
                );
                p.stext(
                    egui::pos2(cx, tile.bottom() + 3.0),
                    Align2::CENTER_TOP,
                    MORE_SITES,
                    reg(8.0),
                    t.muted,
                );
                p.stext(
                    egui::pos2(cx, tile.bottom() + 11.5),
                    Align2::CENTER_TOP,
                    "more",
                    reg(8.0),
                    t.muted,
                );
                continue;
            }
            let (name, glyph, brand, follows_text) = PLATFORMS[i];
            let col = if follows_text { t.text } else { brand };
            p.rect_filled(tile, 8.0, wash(col, 30));
            // Brand initials are ASCII ("X", "V", "d", "in"); everything else is
            // a Material Icons codepoint. Asking the icon font for a letter
            // would paint a .notdef box, so the two are never mixed up.
            p.stext(
                tile.center(),
                Align2::CENTER_CENTER,
                glyph,
                if glyph.is_ascii() {
                    semi(if glyph.len() > 1 { 11.0 } else { 13.0 })
                } else {
                    crate::fonts::icon(16.0)
                },
                col,
            );
            p.stext(
                egui::pos2(cx, tile.bottom() + 3.0),
                Align2::CENTER_TOP,
                name,
                reg(8.0),
                t.muted,
            );
        }
        y += row_h(r) + 6.0;
    }
}

/// Dashed rounded outline (the concept's `1px dashed` "and 1,000+ more" tile).
fn dashed_rect(p: &egui::Painter, rect: Rect, radius: f32, stroke: Stroke) {
    let (dash, gap) = (3.0, 2.0);
    // Straight runs, inset so the dashes sit inside the rounded corner.
    let r = Rect::from_min_max(
        egui::pos2(rect.left() + 2.0 + radius * 0.15, rect.top() + 0.5),
        egui::pos2(rect.right() - 2.0 - radius * 0.15, rect.bottom() - 0.5),
    );
    let mut x = r.left();
    while x < r.right() {
        let x2 = (x + dash).min(r.right());
        p.line_segment([egui::pos2(x, r.top()), egui::pos2(x2, r.top())], stroke);
        p.line_segment([egui::pos2(x, r.bottom()), egui::pos2(x2, r.bottom())], stroke);
        x += dash + gap;
    }
    let mut y = r.top();
    while y < r.bottom() {
        let y2 = (y + dash).min(r.bottom());
        p.line_segment([egui::pos2(r.left(), y), egui::pos2(r.left(), y2)], stroke);
        p.line_segment([egui::pos2(r.right(), y), egui::pos2(r.right(), y2)], stroke);
        y += dash + gap;
    }
}

/// Two-column tick list (`.feat-list`): a green vector check then 10 px text.
/// Both columns are pre-wrapped so neither can push the other around.
fn capabilities(ui: &mut Ui, caps: &[&str]) {
    let t = tok();
    let green = ok_green();
    let avail = ui.available_width();
    let gap = 14.0;
    let col_w = ((avail - gap) / 2.0).max(60.0);
    let marker = 11.0; // tick + air
    let rows = caps.len().div_ceil(2);
    let galleys: Vec<std::sync::Arc<egui::Galley>> = {
        let p = ui.painter();
        caps.iter()
            .map(|c| p.layout((*c).to_owned(), reg(10.0), t.text2, (col_w - marker).max(24.0)))
            .collect()
    };
    let heights: Vec<f32> = (0..rows)
        .map(|r| {
            (0..2)
                .filter_map(|c| galleys.get(r * 2 + c))
                .map(|g| g.size().y)
                .fold(0.0, f32::max)
        })
        .collect();
    let total: f32 = heights.iter().sum::<f32>() + 4.0 * (rows as f32 - 1.0).max(0.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(avail, total), Sense::hover());
    let p = ui.painter();
    let mut y = rect.top();
    for r in 0..rows {
        for c in 0..2 {
            let Some(g) = galleys.get(r * 2 + c) else {
                continue;
            };
            let x = rect.left() + c as f32 * (col_w + gap);
            // The check is a polyline, not a glyph: nothing can go .notdef.
            let tick = Stroke::new(1.4_f32, green);
            let ty = y + 2.0;
            p.line_segment(
                [egui::pos2(x + 1.0, ty + 4.0), egui::pos2(x + 3.6, ty + 6.6)],
                tick,
            );
            p.line_segment(
                [egui::pos2(x + 3.6, ty + 6.6), egui::pos2(x + 8.6, ty + 1.0)],
                tick,
            );
            p.galley(egui::pos2(x + marker, y), g.clone(), t.text2);
        }
        y += heights[r] + 4.0;
    }
}

// ---------- pieces shared by the plugin cards ----------

/// The concept's success green (ticks, "Recommended", the active dot).
fn ok_green() -> Color32 {
    Color32::from_rgb(0x22, 0xc5, 0x5e)
}

/// Section heading (`.p-label`): 9 px semibold, uppercased, 7 px of air below.
fn sec_head(ui: &mut Ui, s: &str) {
    txt(ui, s.to_uppercase(), semi(9.0), tok().muted);
    ui.add_space(7.0);
}

/// The green "Recommended" chip (`.pill-rec`).
fn rec_pill(ui: &mut Ui, label: &str) {
    let green = ok_green();
    let g = ui
        .painter()
        .layout_no_wrap(label.to_uppercase(), semi(8.0), green);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(g.size().x + 12.0, 14.0), Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 7.0, wash(green, 40));
    p.galley(rect.center() - g.size() / 2.0, g, green);
}

/// Inline code chip (`code`): the palette's inset surface.
fn code_chip(ui: &mut Ui, s: &str) {
    let t = tok();
    let g = ui
        .painter()
        .layout_no_wrap(s.to_owned(), egui::FontId::monospace(9.0), t.text2);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(g.size().x + 10.0, 16.0), Sense::hover());
    let p = ui.painter();
    p.rect(
        rect,
        4.0,
        t.input,
        Stroke::new(1.0_f32, t.border),
        StrokeKind::Inside,
    );
    p.galley(rect.center() - g.size() / 2.0, g, t.text2);
}

/// `.btn` with a leading Material icon. Sizes are measured with the resting
/// colour (identical metrics), so hover changes ink only, never layout.
/// The extension on addons.mozilla.org.
const FIREFOX_ADDON_URL: &str = "https://addons.mozilla.org/firefox/addon/download-craft/";
/// The extension on Microsoft Edge Add-ons.
pub const EDGE_ADDON_URL: &str = "https://microsoftedge.microsoft.com/addons/detail/download-craft/bmjjepniglflidaclilkibodbkdogoio";

fn btn_icon(ui: &mut Ui, glyph: &str, label: &str, primary: bool) -> Response {
    let t = tok();
    let fg0 = if primary { Color32::WHITE } else { t.text2 };
    let gap = 6.0;
    let (iw, tw) = {
        let p = ui.painter();
        let ig = p.layout_no_wrap(glyph.to_owned(), crate::fonts::icon(12.0), fg0);
        let tg = p.layout_no_wrap(label.to_owned(), reg(11.0), fg0);
        (ig.size().x, tg.size().x)
    };
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(iw + gap + tw + 28.0, 28.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered();
    let fg = if !primary && hov { t.text } else { fg0 };
    let (bg, bd) = if primary {
        (if hov { t.accent_hi } else { t.accent }, t.accent)
    } else if hov {
        (t.btn_hover, t.btn_bd)
    } else {
        (t.btn, t.btn_bd)
    };
    let p = ui.painter();
    p.rect(rect, 6.0, bg, Stroke::new(1.0_f32, bd), StrokeKind::Inside);
    let ig = p.layout_no_wrap(glyph.to_owned(), crate::fonts::icon(12.0), fg);
    let tg = p.layout_no_wrap(label.to_owned(), reg(11.0), fg);
    let x = rect.center().x - (iw + gap + tw) / 2.0;
    p.galley(egui::pos2(x, rect.center().y - ig.size().y / 2.0), ig, fg);
    p.galley(
        egui::pos2(x + iw + gap, rect.center().y - tg.size().y / 2.0),
        tg,
        fg,
    );
    resp
}

/// `.btn-mini`: the compact button used inside the location options.
fn btn_mini(ui: &mut Ui, label: &str) -> Response {
    let t = tok();
    let w = {
        let g = ui
            .painter()
            .layout_no_wrap(label.to_owned(), reg(10.0), t.text2);
        g.size().x + 20.0
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 22.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let hov = resp.hovered();
    let fg = if hov { t.text } else { t.text2 };
    let p = ui.painter();
    p.rect(
        rect,
        5.0,
        if hov { t.btn_hover } else { t.btn },
        Stroke::new(1.0_f32, t.btn_bd),
        StrokeKind::Inside,
    );
    let g = p.layout_no_wrap(label.to_owned(), reg(10.0), fg);
    p.galley(rect.center() - g.size() / 2.0, g, fg);
    resp
}

/// The identity row every plugin card shares (`.plugin-head`): brand tile ·
/// name · version chip, then right-aligned meta and the open/closed chevron.
/// `icon` is an `app::line_icon` key: the same outline strokes as the main
/// window's sidebar, in the text colour, so it reads in dark and light alike.
fn plugin_head(
    ui: &mut Ui,
    w: f32,
    icon: &str,
    name: &str,
    version: &str,
    meta: &str,
    open: bool,
) -> Response {
    let t = tok();
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 58.0), Sense::click());
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(rect, 11.0, wash(t.text, 8));
    }
    let tile = Rect::from_min_size(
        egui::pos2(rect.left() + 13.0, rect.center().y - 17.0),
        Vec2::splat(34.0),
    );
    p.rect(tile, 9.0, wash(t.text, 10), Stroke::new(1.0_f32, t.border), StrokeKind::Inside);
    crate::app::line_icon(p, tile.center(), 18.0, icon, if open { t.accent } else { t.text });
    // name, with the version chip right after it
    let name_g = p.layout_no_wrap(name.to_owned(), semi(13.0), t.text);
    let nx = tile.right() + 11.0;
    p.galley(
        egui::pos2(nx, rect.center().y - name_g.size().y / 2.0),
        name_g.clone(),
        t.text,
    );
    let ver_g = p.layout_no_wrap(version.to_owned(), egui::FontId::monospace(9.0), t.accent);
    let chip = Rect::from_min_size(
        egui::pos2(nx + name_g.size().x + 8.0, rect.center().y - 9.0),
        Vec2::new(ver_g.size().x + 16.0, 18.0),
    );
    p.rect(
        chip,
        9.0,
        wash(t.accent, 30),
        Stroke::new(1.0_f32, t.border),
        StrokeKind::Inside,
    );
    p.galley(chip.center() - ver_g.size() / 2.0, ver_g, t.accent);
    // chevron at the far right, meta to its left
    p.stext(
        egui::pos2(rect.right() - 18.0, rect.center().y),
        Align2::CENTER_CENTER,
        if open { "\u{e5ce}" } else { "\u{e5cf}" }, // expand_less / expand_more
        crate::fonts::icon(16.0),
        t.muted,
    );
    let meta_g = p.layout_no_wrap(meta.to_owned(), reg(10.0), t.muted);
    p.galley(
        egui::pos2(
            rect.right() - 30.0 - meta_g.size().x,
            rect.center().y - meta_g.size().y / 2.0,
        ),
        meta_g,
        t.muted,
    );
    resp
}

/// One `.loc-opt` radio row: title (+ optional chip), a path/monospace sub-line
/// and an optional inline button. Returns `(row picked, button pressed)`.
#[allow(clippy::too_many_arguments)]
fn loc_option(
    ui: &mut Ui,
    selected: bool,
    title: &str,
    badge: Option<&str>,
    sub: &str,
    mono: bool,
    action: Option<&str>,
) -> (bool, bool) {
    let t = tok();
    let w = ui.available_width();
    let mut action_hit = false;
    let frame = egui::Frame::new()
        .fill(if selected { wash(t.accent, 26) } else { t.bg })
        .stroke(Stroke::new(1.0_f32, if selected { t.accent } else { t.border }))
        .corner_radius(8.0)
        .inner_margin(egui::Margin {
            left: 10,
            right: 10,
            top: 8,
            bottom: 8,
        })
        .show(ui, |ui| {
            ui.set_width(w - 22.0);
            ui.spacing_mut().item_spacing.x = 9.0;
            ui.horizontal_top(|ui| {
                // Painted radio: the filled dot is the whole "active" signal.
                // As tall as the title row beside it (a tap-sized row on a
                // phone), so the circle sits level with the title.
                let row_h = ui.spacing().interact_size.y.max(14.0);
                let (r, _) = ui.allocate_exact_size(Vec2::new(14.0, row_h), Sense::hover());
                let p = ui.painter();
                let c = r.center();
                p.circle_stroke(
                    c,
                    6.0,
                    Stroke::new(1.4_f32, if selected { t.accent } else { t.btn_bd }),
                );
                if selected {
                    p.circle_filled(c, 3.2, t.accent);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        txt(ui, title, semi(11.0), t.text);
                        if let Some(b) = badge {
                            rec_pill(ui, b);
                        }
                    });
                    if mono {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(sub)
                                    .font(egui::FontId::monospace(9.0))
                                    .color(t.muted),
                            )
                            .selectable(false),
                        );
                    } else {
                        wrapped(ui, sub, reg(9.0), t.muted);
                    }
                });
                if let Some(label) = action {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                        if btn_mini(ui, label).clicked() {
                            action_hit = true;
                        }
                    });
                }
            });
        });
    let resp = frame
        .response
        .interact(Sense::click())
        .on_hover_cursor(egui::CursorIcon::PointingHand);
    (resp.clicked(), action_hit)
}

/// Status line: a green (or amber) dot and what yt-dlp/ffmpeg will actually do.
fn loc_status(ui: &mut Ui, text: &str, warn: bool) {
    let t = tok();
    let col = if warn { pl().warning } else { ok_green() };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 7.0;
        let (r, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
        let p = ui.painter();
        let c = r.center();
        p.circle_filled(c, 5.0, wash(col, 40)); // the concept's glow ring
        p.circle_filled(c, 3.0, col);
        txt(ui, text, reg(10.0), if warn { col } else { t.text2 });
    });
}

/// `.runtime-note`: "Runtime `node` — solves YouTube's player challenge",
/// right-aligned in the action row.
fn runtime_note(ui: &mut Ui, runtime: Option<&str>) {
    let t = tok();
    let (tail, warn) = runtime_tail(runtime);
    let fg = if warn { pl().warning } else { t.muted };
    // One line high: on a line of its own it took all the page's height.
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 20.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        txt(ui, tail, reg(9.0), fg);
        if let Some(r) = runtime {
            code_chip(ui, r);
        }
        txt(ui, "Runtime", reg(9.0), fg);
    });
}

/// Trailing words of the runtime note, plus whether they need the warning ink.
fn runtime_tail(runtime: Option<&str>) -> (&'static str, bool) {
    match runtime {
        Some(_) => ("— solves YouTube's player challenge", false),
        None => ("— needs Node.js 22+ or Deno 2.3+", true),
    }
}

/// How much room the runtime note needs, so the actions row can keep it beside
/// the buttons or wrap it onto its own line instead of overlapping them.
fn runtime_note_width(ui: &Ui, runtime: Option<&str>) -> f32 {
    let (tail, _) = runtime_tail(runtime);
    let p = ui.painter();
    let word = p
        .layout_no_wrap("Runtime".to_owned(), reg(9.0), Color32::WHITE)
        .size()
        .x;
    let tail_w = p
        .layout_no_wrap(tail.to_owned(), reg(9.0), Color32::WHITE)
        .size()
        .x;
    // code_chip pads its monospace label by 10 px.
    let chip = runtime.map_or(0.0, |r| {
        p.layout_no_wrap(r.to_owned(), egui::FontId::monospace(9.0), Color32::WHITE)
            .size()
            .x
            + 10.0
    });
    word + chip + tail_w + 10.0 // the two 5 px gaps
}

impl SettingsApp {
    // ---------- Appearance ----------
    /// Its own page: the bar styles are many.
    /// The "Download complete" window's look: a live tile of each (the
    /// pictures keep moving), the picked one outlined. Saved at once.
    fn pane_complete_window(&mut self, ui: &mut Ui) {
        let mut open = true;
        card(ui, "Download complete window", None, &mut open, |ui| {
            let now = crate::complete_scene::current();
            let t = ui.input(|i| i.time) as f32;
            let gap = 10.0;
            let w = ((ui.available_width() - gap) / 2.0).floor().max(120.0);
            let h = (w * 236.0 / 460.0).round();
            for row in crate::complete_scene::LOOKS.chunks(2) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(gap, 0.0);
                    for (key, name) in row {
                        let (r, resp) = ui.allocate_exact_size(egui::vec2(w, h + 24.0), Sense::click());
                        let on = now == *key;
                        let tk = tok();
                        let pic = Rect::from_min_size(r.min, egui::vec2(w, h));
                        let p = ui.painter().with_clip_rect(pic.intersect(ui.clip_rect()));
                        crate::complete::preview(&p, pic, key, t);
                        ui.painter().rect_stroke(
                            pic.expand(if on { 2.0 } else { 0.0 }),
                            6.0,
                            Stroke::new(if on { 2.0_f32 } else { 1.0 }, if on { tk.accent } else if resp.hovered() { tk.text } else { tk.btn_bd }),
                            StrokeKind::Outside,
                        );
                        let label = if *key == "classic" { format!("{} \u{b7} {}", crate::i18n::t(name), crate::i18n::t("default")) } else { crate::i18n::t(name).to_string() };
                        ui.painter().stext(egui::pos2(r.min.x + 2.0, pic.max.y + 13.0), Align2::LEFT_CENTER, label, if on { semi(11.5) } else { reg(11.5) }, if on { tk.accent } else { tk.text });
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if resp.clicked() {
                            crate::model::ui_pref_set_str("complete_look", key);
                        }
                    }
                });
                ui.add_space(10.0);
            }
            hint(ui, "The window a finished download opens. Classic shows the address and where the file was saved; the pictures show the file's name with one Open button, and close with the window's X. It changes for the next finished download.");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        });
        ui.add_space(10.0);
    }

    fn pane_progress_bar(&mut self, ui: &mut Ui) {
        // ---- Progress bar: how every download's bar moves ----
        let mut open_bar = true;
        card(ui, "Progress bar", None, &mut open_bar, |ui| {
            let now = crate::bars::current();
            let t = ui.input(|i| i.time) as f32;
            // The previews move between 20% and 95% (from 0 there is too
            // little to see), at a speed that rises and falls (the snail and
            // the rabbit take turns). A real download runs 0 to 100%.
            let frac = 0.2 + 0.75 * (0.5 - 0.5 * (t * 0.12).cos());
            let speed = 0.5 + 0.5 * (t / 2.5).sin();
            let hist: Vec<f64> = (0..60).map(|i| 1.0 + 0.5 * ((t * 2.0 - i as f32 * 0.15).sin() as f64) + 0.3 * ((i as f64) * 0.7).sin()).collect();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                for (key, name) in crate::bars::STYLES {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(176.0, 74.0), Sense::click());
                    let p = ui.painter();
                    let on = now == *key;
                    let tk = tok();
                    p.rect(
                        r,
                        8.0,
                        if on { blend(c_field(), tk.accent, 0.10) } else if resp.hovered() { blend(c_field(), tk.accent, 0.04) } else { c_field() },
                        Stroke::new(if on { 1.5_f32 } else { 1.0 }, if on { tk.accent } else { tk.btn_bd }),
                        StrokeKind::Inside,
                    );
                    p.stext(egui::pos2(r.min.x + 10.0, r.min.y + 13.0), Align2::LEFT_CENTER, crate::i18n::t(name), reg(11.0), if on { tk.accent } else { tk.text });
                    let track = Rect::from_min_size(egui::pos2(r.min.x + 10.0, r.max.y - 17.0), egui::vec2(r.width() - 20.0, 8.0));
                    let clip = p.with_clip_rect(r.shrink(2.0).intersect(p.clip_rect()));
                    let ctx = crate::bars::Ctx { t, live: true, speed, hist: &hist, parts: None };
                    crate::bars::paint(&clip, track, frac, key, &ctx);
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        crate::bars::set(key);
                    }
                }
            });
            ui.add_space(6.0);
            hint(ui, "How every download's bar moves in its progress window. It changes at once; right-click a downloading bar to come back here.");
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(33));
        });
        ui.add_space(10.0);
        let mut open_corners = true;
        card(ui, "Progress window corners", None, &mut open_corners, |ui| {
            let mut pick = if crate::bars::square_corners() { "Square" } else { "Rounded" }.to_string();
            if segmented(ui, "progress_corners", &["Rounded", "Square"], &mut pick) {
                crate::bars::set_square_corners(pick == "Square");
            }
            ui.add_space(4.0);
            hint(ui, "The shape of the window that shows a running download. It changes at once.");
        });
        ui.add_space(10.0);

    }

    fn pane_appearance(&mut self, ui: &mut Ui) {
        h2(ui, "Appearance");

        hint(
            ui,
            "Pick a look and a mode; the window shows it as you click.",
        );
        ui.add_space(10.0);

        // ---- Theme: three mini-window tiles (the concept's visual picker) ----
        let current = self.s.theme.clone();
        let (cur_look, cur_mode) = crate::skins::split(&current);
        let (cur_look, cur_mode) = (cur_look.to_string(), cur_mode.to_string());
        let dark_now = crate::app::theme_is_dark(ui.ctx(), &current);
        let mut picked: Option<String> = None;
        let mut open_theme = self.open_theme;
        card(ui, "Layout", None, &mut open_theme, |ui| {
            // Every look on one row, sharing the width the window has (a
            // fourth look ran off the right edge when they were sized for
            // three).
            let gap = 8.0;
            let n = crate::skins::LOOKS.len() as f32;
            let tile_w = ((ui.available_width() - gap * (n - 1.0)) / n).floor().max(48.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (key, name) in crate::skins::LOOKS {
                    let pal = crate::skins::palette(key, dark_now);
                    if look_tile(ui, key, tile_w, 92.0, &pal, name, cur_look == key).clicked() {
                        picked = Some(crate::skins::join(key, &cur_mode));
                    }
                }
            });
            ui.add_space(4.0);
            hint(ui, "Craft: Download Craft's own layout. Classic: a large labelled toolbar, a Categories and Status sidebar and a list with grid lines, laid out like a classic download manager. Petal: summary tiles and downloads as cards, round corners. Pelican: laid out like Pelican Down, with a side list, the list in a rounded card, an address box under it and a details pane. The Theme menu in the main window shows each one as you point at it.");
        });
        card(ui, "Mode", None, &mut open_theme, |ui| {
            let gap = 8.0;
            let tile_w = ((ui.available_width() - gap * 3.0) / 4.0).floor().max(48.0);
            let tile_h = 92.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                for (key, name, kind) in [
                    ("system", "System", TileKind::System),
                    ("dark", "Dark", TileKind::Dark),
                    ("black", "AMOLED", TileKind::Amoled),
                    ("light", "Light", TileKind::Light),
                ] {
                    let on = cur_mode == key;
                    if theme_tile(ui, key, tile_w, tile_h, kind, name, on).clicked() {
                        picked = Some(crate::skins::join(&cur_look, key));
                    }
                }
            });
        });
        self.open_theme = open_theme;
        if let Some(k) = picked {
            self.s.theme = k;
        }

        // ---- Download list ----
        let mut open_list = true;
        let mut hide_icons = self.s.hide_col_icons;
        card(ui, "Download list", None, &mut open_list, |ui| {
            switch_row(
                ui,
                "hide_col_icons",
                &mut hide_icons,
                "Hide column icons",
                "The list's column titles show text only (Name, Size, Status, Speed, Time left, Date).",
            );
        });
        // Applies at once (no Save needed): the main window reloads it live.
        if hide_icons != self.s.hide_col_icons {
            crate::model::ui_pref_set_bool("hide_col_icons", hide_icons);
        }
        self.s.hide_col_icons = hide_icons;

        // ---- Interface size: the main window's text, icons and spacing ----
        // (Not on a phone: Android's display size scales the app there.)
        let mut open_size = true;
        let scale = &mut self.s.ui_scale;
        if !on_phone() {
        card(ui, "Interface size", None, &mut open_size, |ui| {
            let mut apply = false;
            ui.horizontal(|ui| {
                ui.spacing_mut().slider_width = (ui.available_width() - 170.0).clamp(120.0, 420.0);
                let r = ui.add(
                    egui::Slider::new(scale, UI_SCALE_MIN..=UI_SCALE_MAX)
                        .step_by(5.0)
                        .suffix("%")
                        .show_value(true),
                );
                // Live, once the slider is let go (or typed / stepped): both
                // windows resize at once, no Save needed. Not while dragging,
                // or the window would jump under the pointer.
                if r.drag_stopped() || (r.changed() && !r.dragged()) {
                    apply = true;
                }
                if button(ui, "Reset", false).on_hover_text("Back to 100%").clicked() && *scale != 100 {
                    *scale = 100;
                    apply = true;
                }
            });
            if apply {
                crate::model::set_ui_scale(*scale as u64);
            }
            ui.add_space(4.0);
            hint(ui, "Text, icons and spacing of every window, from 75% to 300% (Ctrl + and Ctrl - in the main window too). The windows grow with it. Applies as soon as you let go of the slider.");
        });
        }

        // ---- Draw with: the graphics the windows are drawn with ----
        #[cfg(windows)]
        {
            let mut open_draw = true;
            card(ui, "Draw with", None, &mut open_draw, |ui| {
                let now = crate::platform::software_renderer();
                let mut pick = if now { "Direct3D" } else { "OpenGL" }.to_string();
                if segmented(ui, "draw_with", &["OpenGL", "Direct3D"], &mut pick) {
                    crate::platform::set_renderer(pick == "Direct3D");
                }
                ui.add_space(4.0);
                wrapped(
                    ui,
                    "OpenGL uses the least memory (about 40 MB a window; Direct3D about 110 MB). Direct3D is Windows' own and steadier with some graphics drivers (older Intel ones above all): pick it if a window freezes, flickers or stays black. After a freeze while drawing, Download Craft switches to Direct3D by itself. Applies when Download Craft starts again.",
                    reg(9.5),
                    tok().muted,
                );
            });
            ui.add_space(10.0);
        }

        // ---- Accent colour: the user's own colour in every window ----
        let mut open_acc = true;
        let mut acc_pick: Option<String> = None;
        let cur = self.s.accent.trim().to_string();
        card(ui, "Accent colour", None, &mut open_acc, |ui| {
            ui.horizontal_wrapped(|ui| {
                const PRESETS: &[(&str, &str)] = &[
                    ("", "The theme's own colour"),
                    ("#2563EB", "Blue"),
                    ("#7C3AED", "Purple"),
                    ("#DB2777", "Pink"),
                    ("#DC2626", "Red"),
                    ("#EA580C", "Orange"),
                    ("#CA8A04", "Gold"),
                    ("#16A34A", "Green"),
                    ("#0D9488", "Teal"),
                ];
                for (hex, name) in PRESETS {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(28.0, 28.0), egui::Sense::click());
                    let p = ui.painter();
                    let on = cur.eq_ignore_ascii_case(hex);
                    match crate::app::parse_accent(hex) {
                        Some(c) => {
                            p.circle_filled(r.center(), 10.0, c);
                        }
                        None => {
                            // The theme's own: a ring split by a line.
                            let dim = ui.visuals().weak_text_color();
                            p.circle_stroke(r.center(), 9.0, egui::Stroke::new(1.5_f32, dim));
                            p.line_segment([r.center() + egui::vec2(-6.0, 6.0), r.center() + egui::vec2(6.0, -6.0)], egui::Stroke::new(1.5_f32, dim));
                        }
                    }
                    if on {
                        p.circle_stroke(r.center(), 13.0, egui::Stroke::new(2.0_f32, ui.visuals().strong_text_color()));
                    } else if resp.hovered() {
                        p.circle_stroke(r.center(), 13.0, egui::Stroke::new(1.0_f32, ui.visuals().weak_text_color()));
                    }
                    if resp.on_hover_text(*name).on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        acc_pick = Some(hex.to_string());
                    }
                }
                ui.add_space(8.0);
                let mut c = crate::app::parse_accent(&cur).unwrap_or(crate::app::pl().primary);
                if egui::color_picker::color_edit_button_srgba(ui, &mut c, egui::color_picker::Alpha::Opaque)
                    .on_hover_text("Any colour")
                    .changed()
                {
                    acc_pick = Some(format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b()));
                }
                ui.label("Custom");
            });
            ui.add_space(4.0);
            hint(ui, "Buttons, progress bars, selection and highlights in every window. The crossed circle keeps each theme's own colour. Applies when you press Save.");
        });
        if let Some(h) = acc_pick {
            self.s.accent = h;
        }

        // ---- Font: the interface typeface ----
        let mut open_font = true;
        // Every installed family, read off this thread the first time.
        if self.font_list.is_none() && self.font_list_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            crate::threads::go(move || {
                let _ = tx.send(crate::fonts::installed_fonts());
            });
            self.font_list_rx = Some(rx);
        }
        if let Some(list) = self.font_list_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.font_list = Some(list);
            self.font_list_rx = None;
        }
        // A download finished: that font becomes the pick.
        if let Some(res) = self.font_job.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.font_job = None;
            match res {
                Ok(p) => {
                    self.s.ui_font = p.to_string_lossy().into_owned();
                    self.font_note = "Installed. Press Save, then restart Download Craft to see it.".into();
                    self.font_list = None;
                }
                Err(e) => self.font_note = format!("Could not install the font: {e}"),
            }
        }
        if self.font_job.is_some() || self.font_list_rx.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
        }
        let shown = {
            let f = self.s.ui_font.trim();
            if f.is_empty() {
                DEFAULT_FONT_LABEL.to_string()
            } else if std::path::Path::new(f).is_file() {
                std::fs::read(f)
                    .ok()
                    .and_then(|d| crate::fonts::font_names(&d))
                    .map(|(family, _)| family)
                    .unwrap_or_else(|| std::path::Path::new(f).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default())
            } else {
                f.to_string()
            }
        };
        let mut pick: Option<String> = None;
        let mut fetch: Option<String> = None;
        let mut pick_file = false;
        let mut link_go = false;
        let busy = self.font_job.is_some();
        let font_list = self.font_list.clone();
        let filter = &mut self.font_filter;
        let link_open = &mut self.font_link_open;
        let link = &mut self.font_link;
        let note = self.font_note.clone();
        card(ui, "Font", None, &mut open_font, |ui| {
            let list_w = (ui.available_width() - 230.0).clamp(140.0, 220.0);
            ui.horizontal_wrapped(|ui| {
                egui::ComboBox::from_id_salt("ui_font")
                    .selected_text(&shown)
                    .width(list_w)
                    .height(360.0)
                    .show_ui(ui, |ui| {
                        ui.add(egui::TextEdit::singleline(filter).hint_text("Search fonts").desired_width(200.0));
                        let q = filter.trim().to_lowercase();
                        let hit = |name: &str| q.is_empty() || name.to_lowercase().contains(&q);
                        if hit("default") && ui.selectable_label(shown.starts_with("Default"), DEFAULT_FONT_LABEL).clicked() {
                            pick = Some(String::new());
                        }
                        ui.label(egui::RichText::new("Free fonts (downloaded once)").small().weak());
                        for (name, _) in crate::fonts::DOWNLOADABLE_FONTS {
                            if hit(name) && ui.selectable_label(shown == *name, *name).clicked() {
                                fetch = Some(name.to_string());
                            }
                        }
                        ui.label(egui::RichText::new("Installed on this computer").small().weak());
                        match &font_list {
                            None => {
                                ui.label("Reading the fonts…");
                            }
                            Some(list) => {
                                for (family, path) in list.iter().filter(|(f, _)| hit(f)) {
                                    if ui.selectable_label(shown == *family, family).clicked() {
                                        pick = Some(path.to_string_lossy().into_owned());
                                    }
                                }
                            }
                        }
                    });
                ui.add_space(8.0);
                if button(ui, "Font file…", false).clicked() {
                    pick_file = true;
                }
                if button(ui, "From a link…", false).clicked() {
                    *link_open = !*link_open;
                }
            });
            if *link_open {
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    let w = (ui.available_width() - 90.0).max(160.0);
                    input_box(ui, "font_link_in", link, w, false, false, "https://… a .ttf, .otf or a .zip of a font family");
                    if button(ui, if busy { "Installing…" } else { "Install" }, true).clicked() && !busy {
                        link_go = true;
                    }
                });
            }
            ui.add_space(4.0);
            if busy {
                hint(ui, "Downloading the font…");
            } else if !note.is_empty() {
                hint(ui, &note);
            }
            hint(ui, "Any installed font, a free one downloaded once, a font file, or one from a link (kept in the app's own fonts folder). Takes effect the next time Download Craft starts; scripts the font lacks (Bengali, Arabic…) still use their own fonts.");
        });
        if let Some(p) = pick {
            self.s.ui_font = p;
            self.font_note.clear();
        }
        if let Some(name) = fetch.filter(|_| !busy) {
            let (tx, rx) = std::sync::mpsc::channel();
            self.font_note = format!("Downloading {name}…");
            crate::threads::go(move || {
                let _ = tx.send(crate::fonts::downloadable_font(&name));
            });
            self.font_job = Some(rx);
        }
        {
            if let Some(p) = crate::platform::ask_path(ui.ctx(), "own_font", pick_file, || rfd::FileDialog::new().add_filter("Font", &["ttf", "otf"]).pick_file()) {
                match crate::fonts::add_to_library(&p) {
                    Ok(saved) => {
                        self.s.ui_font = saved.to_string_lossy().into_owned();
                        self.font_note = "Added to the app's fonts. Press Save, then restart Download Craft to see it.".into();
                        self.font_list = None;
                    }
                    Err(e) => self.font_note = format!("Could not use that file: {e}"),
                }
            }
        }
        if link_go {
            let url = self.font_link.trim().to_string();
            let (tx, rx) = std::sync::mpsc::channel();
            self.font_note = "Downloading the font…".into();
            crate::threads::go(move || {
                let _ = tx.send(crate::fonts::install_from_link(&url));
            });
            self.font_job = Some(rx);
        }

        // ---- Language: one lang/<code>.json per language ----
        let mut open_lang = true;
        let langs = crate::i18n::available();
        let lang = &mut self.s.language;
        card(ui, "Language", None, &mut open_lang, |ui| {
            // One chip per language, each name in its own script (drawn
            // through the shaper: egui's list widgets break Bangla).
            let t = tok();
            let mut picked: Option<String> = None;
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                for (code, name) in &langs {
                    let on = lang == code;
                    let font = reg(11.5);
                    // A name in a script with no font loaded here (Chinese)
                    // would be boxes: its English name instead. Loading that
                    // font only for this chip would slow Settings down.
                    let english = match code.as_str() {
                        "zh" => "Chinese",
                        "ja" => "Japanese",
                        "ko" => "Korean",
                        "ar" => "Arabic",
                        "fa" => "Persian",
                        "hi" => "Hindi",
                        "bn" => "Bangla",
                        _ => name.as_str(),
                    };
                    // A phone has every script's font: load it and let egui
                    // draw the name (the desktop shaper measures it short there).
                    let phone = cfg!(target_os = "android");
                    if phone {
                        crate::fonts::ensure_text(ui.ctx(), name);
                    }
                    let drawable = (!phone && crate::shaped::needs_shaping(name) && crate::shaped::has_font(ui.ctx(), name, font.size))
                        || ui.fonts(|f| f.has_glyphs(&font, name));
                    let name = if drawable { name } else { &english.to_string() };
                    let plain = phone.then(|| ui.painter().layout_no_wrap(name.to_string(), font.clone(), if on { t.text } else { t.text2 }));
                    let tsz = match &plain {
                        Some(g) => g.size(),
                        None => crate::shaped::measure(ui.painter(), name, &font, None),
                    };
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(tsz.x + 22.0, 28.0), Sense::click());
                    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
                    let p = ui.painter();
                    p.rect(
                        rect,
                        14.0,
                        if on { wash(t.accent, 46) } else if resp.hovered() { t.btn_hover } else { t.btn },
                        Stroke::new(1.0_f32, if on { t.accent } else { t.btn_bd }),
                        StrokeKind::Inside,
                    );
                    match plain {
                        Some(g) => p.galley(rect.center() - tsz / 2.0, g, t.text),
                        None => {
                            crate::shaped::paint(p, rect.center() - tsz / 2.0, name, &font, if on { t.text } else { t.text2 }, None);
                        }
                    }
                    if resp.clicked() && !on {
                        picked = Some(code.clone());
                    }
                }
            });
            // Live: this window and the main one switch at once (the main
            // window follows ui.json); Save is not needed for it.
            if let Some(code) = picked {
                *lang = code.clone();
                crate::model::ui_pref_set_str("language", &code);
                crate::i18n::set_language(&code);
                ui.ctx().request_repaint();
            }
            ui.add_space(4.0);
            hint(ui, "Changes at once in every window. To add a language, put <code>.json in the lang folder next to the program; missing texts are listed in lang/<code>.missing.json in the settings folder.");
        });

        // ---- Window behaviour ----
        #[cfg(windows)]
        {
            let mut tray = self.s.close_to_tray;
            let mut startup = self.s.start_with_windows;
            let mut os_caption = self.s.system_title_bar;
            let mut open_window = self.open_window;
            card(ui, "Window", None, &mut open_window, |ui| {
                switch_row(
                    ui,
                    "close_to_tray",
                    &mut tray,
                    "Minimize to system tray instead of quitting",
                    "Closing the window keeps downloads running in the background.",
                );
                ui.add_space(6.0);
                switch_row(
                    ui,
                    "start_with_windows",
                    &mut startup,
                    "Start with Windows",
                    "Opens in the tray when you sign in, from wherever this copy is now (a moved folder is followed).",
                );
                ui.add_space(6.0);
                switch_row(
                    ui,
                    "system_title_bar",
                    &mut os_caption,
                    "Use the Windows title bar",
                    "For systems where buttons react above where you point (custom or stripped Windows builds). Takes effect the next time Download Craft starts.",
                );
            });
            self.open_window = open_window;
            self.s.close_to_tray = tray;
            self.s.start_with_windows = startup;
            self.s.system_title_bar = os_caption;
        }

        #[cfg(target_os = "linux")]
        {
            let mut open_window = self.open_window;
            let s = &mut self.s;
            card(ui, "Window", None, &mut open_window, |ui| {
                switch_row(
                    ui,
                    "close_to_tray",
                    &mut s.close_to_tray,
                    "Minimize to system tray instead of quitting",
                    "Shows an icon in the notification area; closing the window keeps downloads running. GNOME needs its AppIndicator extension for it: without a tray, closing quits. On Wayland, restart Download Craft once after turning this on.",
                );
                ui.add_space(6.0);
                switch_row(
                    ui,
                    "start_with_windows",
                    &mut s.start_with_windows,
                    "Start when you sign in",
                    "Opens in the tray, or minimized when there is none.",
                );
            });
            self.open_window = open_window;
        }

        // ---- Portable (a USB stick) ----
        {
            let was = crate::model::is_portable() || self.portable_note.as_deref().is_some_and(|n| n.starts_with("Portable:"));
            let mut portable = was;
            let mut open_portable = true;
            card(ui, "Portable", None, &mut open_portable, |ui| {
                switch_row(
                    ui,
                    "portable",
                    &mut portable,
                    "Keep everything next to the program",
                    "Settings, the download list and the helpers live in a data folder beside download_craft.exe, so a copy on a USB stick carries its own and leaves nothing on the computer.",
                );
                if let Some(note) = &self.portable_note {
                    ui.add_space(4.0);
                    hint(ui, note);
                }
            });
            if portable != was {
                self.portable_note = Some(match crate::model::set_portable(portable) {
                    Ok(done) => done,
                    Err(e) => format!("Could not change it: {e}"),
                });
            }
        }

        // ---- Clipboard (issue #24: off for those who keep secrets there) ----
        {
            let mut watch = self.s.watch_clipboard;
            let mut open_clip = true;
            card(ui, "Clipboard", None, &mut open_clip, |ui| {
                switch_row(
                    ui,
                    "watch_clipboard",
                    &mut watch,
                    "Watch the clipboard for download links",
                    "A link you copy lights up Add URL. Off: the clipboard is only read when you click Add URL.",
                );
            });
            self.s.watch_clipboard = watch;
        }

        // ---- Progress windows ----
        let mut open_progress = self.open_progress;
        let mut progress_windows = self.s.progress_windows;
        let mut segmented = self.s.segmented_progress_bar;
        card(ui, "Progress windows", None, &mut open_progress, |ui| {
            switch_row(
                ui,
                "progress_windows",
                &mut progress_windows,
                "Open a progress window for each download",
                "IDM-style. Opens automatically when a download starts. Turn it off to keep downloads in the main window; right-click a row to open its window later.",
            );
            ui.add_space(6.0);
            switch_row(
                ui,
                "segmented_progress_bar",
                &mut segmented,
                "Show connections in the main progress bar",
                "Off: one smooth animated bar. On: the bar fills part by part, one piece per connection. The Part Info strip below always shows the connections.",
            );
        });
        self.open_progress = open_progress;
        self.s.progress_windows = progress_windows;
        self.s.segmented_progress_bar = segmented;

        // ---- Remote control (a phone on the same network) ----
        remote_page(ui, &mut self.remote_port, &mut self.phone_key);
        // ---- AI assistants (MCP) ----
        let mut open_ai = true;
        let mut ai_on = crate::model::ui_pref_bool("mcp_enabled", true);
        let mut ai_level = crate::model::ui_pref_str("mcp_level", "standard");
        let (ai_on_was, ai_level_was) = (ai_on, ai_level.clone());
        let mut copy_cfg = false;
        let mut open_log = false;
        card(ui, "AI assistants", None, &mut open_ai, |ui| {
            switch_row(
                ui,
                "mcp_enabled",
                &mut ai_on,
                "Let AI assistants manage downloads",
                "Claude, Cursor, VS Code and other MCP clients can list, add, pause and resume downloads through the program's --mcp switch. Every call is written to a log.",
            );
            if ai_on {
                ui.add_space(8.0);
                let mut c = field_row(ui, "mcp_level", "Access", None, None);
                let names = [("read", "Look only"), ("standard", "Standard: add, pause, resume"), ("full", "Full: also remove")];
                let shown = names.iter().find(|(k, _)| *k == ai_level).map(|(_, n)| *n).unwrap_or("Standard: add, pause, resume");
                // As tall as the other fields, so its label sits level with it.
                c.spacing_mut().interact_size.y = 26.0;
                c.spacing_mut().button_padding.y = 3.0;
                egui::ComboBox::from_id_salt("mcp_level_combo").selected_text(shown).width(240.0).show_ui(&mut c, |ui| {
                    for (k, n) in names {
                        ui.selectable_value(&mut ai_level, k.to_string(), n);
                    }
                });
                ui.add_space(10.0);
                hint(ui, "In the assistant's settings (for Claude Desktop: claude_desktop_config.json), add this server:");
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if button(ui, "Copy the settings", false).clicked() {
                        copy_cfg = true;
                    }
                    if button(ui, "Open the log", false).clicked() {
                        open_log = true;
                    }
                });
            }
        });
        if ai_on != ai_on_was {
            crate::model::ui_pref_set_bool("mcp_enabled", ai_on);
        }
        if ai_level != ai_level_was {
            crate::model::ui_pref_set_str("mcp_level", &ai_level);
        }
        if copy_cfg {
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(crate::mcp::config_snippet());
            }
        }
        if open_log {
            if let Some(p) = crate::model::config_dir().map(|d| d.join("mcp-audit.log")) {
                if !p.exists() {
                    let _ = std::fs::write(&p, "");
                }
                crate::platform::open_url(&p.to_string_lossy());
            }
        }
        self.backup_card(ui);
        if let Ok(p) = self.remote_port.trim().parse::<u16>() {
            if p >= 1024 && self.remote_port.trim() != crate::model::ui_pref_str("remote_port", "") {
                crate::model::ui_pref_set_str("remote_port", self.remote_port.trim());
            }
        }
    }

    /// "Back up and move": export the ticked parts to one `.dcbackup` file,
    /// or import a backup, choosing which of its parts come in.
    fn backup_card(&mut self, ui: &mut Ui) {
        let mut open = true;
        let mut do_export = false;
        let mut pick_import = false;
        let mut do_import = false;
        let mut cancel = false;
        let note = self.backup_note.clone();
        let export = &mut self.backup_export;
        let import = &mut self.backup_import;
        card(ui, "Back up and move", None, &mut open, |ui| {
            let t = tok();
            let small = |ui: &mut Ui, s: &str| {
                ui.label(egui::RichText::new(crate::i18n::t(s)).font(reg(11.0)).color(t.text2));
            };
            if let Some((file, held, ticks, ver)) = import.as_mut() {
                let name = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                small(ui, &format!("{name} (Download Craft {ver}) holds:"));
                ui.add_space(4.0);
                for (i, part) in held.iter().enumerate() {
                    let Some((_, label, what, _)) = crate::backup::PARTS.iter().find(|p| p.0 == part) else { continue };
                    checkbox(ui, &mut ticks[i], label, 14.0, 11.5, true);
                    ui.horizontal_top(|ui| {
                        ui.add_space(22.0);
                        // Wraps on a narrow (phone) screen instead of pushing the card wider.
                        ui.add(egui::Label::new(egui::RichText::new(crate::i18n::t(what)).font(reg(10.0)).color(t.muted)).wrap());
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if button(ui, "Import the ticked parts", true).clicked() {
                        do_import = true;
                    }
                    if button(ui, "Cancel", false).clicked() {
                        cancel = true;
                    }
                });
            } else {
                small(ui, "Save your settings and lists in one file, to keep or to take to another computer.");
                ui.add_space(4.0);
                for (i, (_, label, what, _)) in crate::backup::PARTS.iter().enumerate() {
                    checkbox(ui, &mut export[i], label, 14.0, 11.5, true);
                    ui.horizontal_top(|ui| {
                        ui.add_space(22.0);
                        // Wraps on a narrow (phone) screen instead of pushing the card wider.
                        ui.add(egui::Label::new(egui::RichText::new(crate::i18n::t(what)).font(reg(10.0)).color(t.muted)).wrap());
                    });
                }
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if button(ui, "Export\u{2026}", true).clicked() {
                        do_export = true;
                    }
                    if button(ui, "Import\u{2026}", false).clicked() {
                        pick_import = true;
                    }
                });
            }
            if !note.is_empty() {
                ui.add_space(4.0);
                small(ui, &note);
            }
        });
        let Some(dir) = crate::model::config_dir() else { return };
        if do_export {
            let parts: Vec<&str> = crate::backup::PARTS.iter().zip(&self.backup_export).filter(|(_, on)| **on).map(|(p, _)| p.0).collect();
            if parts.is_empty() {
                self.backup_note = "Tick at least one part to export.".into();
            } else if let Some(out) = rfd::FileDialog::new()
                .set_file_name(crate::backup::default_name())
                .add_filter("Download Craft backup", &["dcbackup"])
                .save_file()
            {
                self.backup_note = match crate::backup::export(&dir, &out, &parts) {
                    Ok(done) => format!("Saved {} part(s) to {}", done.len(), out.display()),
                    Err(e) => e,
                };
            }
        }
        {
            if let Some(file) = crate::platform::ask_path(ui.ctx(), "backup_file", pick_import, || rfd::FileDialog::new().add_filter("Download Craft backup", &["dcbackup", "zip"]).pick_file()) {
                match crate::backup::inspect(&file) {
                    Ok((held, ver)) if !held.is_empty() => {
                        let ticks = held.iter().map(|_| true).collect();
                        self.backup_import = Some((file, held, ticks, ver));
                        self.backup_note.clear();
                    }
                    Ok(_) => self.backup_note = "This backup holds nothing to import.".into(),
                    Err(e) => self.backup_note = e,
                }
            }
        }
        if cancel {
            self.backup_import = None;
        }
        if do_import {
            if let Some((file, held, ticks, _)) = self.backup_import.take() {
                let parts: Vec<&str> = held.iter().zip(&ticks).filter(|(_, on)| **on).map(|(p, _)| p.as_str()).collect();
                self.backup_note = match crate::backup::import(&dir, &file, &parts) {
                    Ok(said) if said.is_empty() => "Nothing was imported.".into(),
                    Ok(said) => {
                        // The window's own copy of the settings follows, so a
                        // later Save keeps what came in.
                        self.s = load();
                        format!("Imported. {}", said.join(" \u{b7} "))
                    }
                    Err(e) => e,
                };
            }
        }
    }

    // ---------- Download Engine ----------
    fn pane_engine(&mut self, ui: &mut Ui) {
        h2(ui, "Download Engine");
        hint(ui, "How downloads are saved, fetched, and finished.");
        ui.add_space(10.0);
        let s = &mut self.s;

        // ---- Storage ----
        card(ui, "Storage", None, &mut self.open_storage, |ui| {
            let mut c = field_row(ui, "save_dir", "Save folder", None, None);
            let iw = (c.available_width() - 44.0).max(60.0);
            input_box(
                &mut c,
                "engine_save_dir",
                &mut s.save_dir,
                iw,
                true,
                false,
                if cfg!(windows){"C:\\Downloads"}else{"~/Downloads"},
            );
            c.add_space(6.0);
            let pressed = icon_sq(&mut c, "\u{e2c7}", 28.0, 6.0)
                .on_hover_text("Browse…")
                .clicked();
            let now = if s.save_dir.trim().is_empty() { crate::model::default_download_dir().to_string_lossy().into_owned() } else { s.save_dir.clone() };
            if let Some(p) = crate::platform::ask_path(c.ctx(), "save_dir", pressed, move || folder_dialog(&now, "").pick_folder()) {
                s.save_dir = p.to_string_lossy().to_string();
            }
            let mut c = field_row(ui, "temp_dir", "Temporary folder", None, Some("Unfinished downloads wait here (a fast disk), then move to the save folder. Empty = next to the file."));
            let iw = (c.available_width() - 44.0).max(60.0);
            input_box(&mut c, "engine_temp_dir", &mut s.temp_dir, iw, true, false, "next to the file");
            c.add_space(6.0);
            let pressed = icon_sq(&mut c, "\u{e2c7}", 28.0, 6.0).on_hover_text("Browse…").clicked();
            let now = s.temp_dir.clone();
            if let Some(p) = crate::platform::ask_path(c.ctx(), "temp_dir", pressed, move || folder_dialog(&now, "Temporary folder").pick_folder()) {
                s.temp_dir = p.to_string_lossy().to_string();
            }
            ui.add_space(6.0);
            let mut c = field_row(ui, "quota", "Download quota", None, Some("For capped connections: downloads pause once this much arrived within the hours on the right, and resume by themselves. 0 = off."));
            input_box(&mut c, "quota_mb_in", &mut s.quota_mb, 80.0, true, false, "0");
            c.add_space(6.0);
            c.label(egui::RichText::new("MB per").font(reg(11.0)).color(tok().text2));
            c.add_space(6.0);
            input_box(&mut c, "quota_h_in", &mut s.quota_hours, 50.0, true, false, "1");
            c.add_space(6.0);
            c.label(egui::RichText::new("hours").font(reg(11.0)).color(tok().text2));
            ui.add_space(1.0);
            checkbox(
                ui,
                &mut s.category_folders,
                "Sort into category subfolders",
                14.0,
                11.5,
                true,
            );
            ui.add_space(1.0);
            checkbox(
                ui,
                &mut s.remember_folders,
                "Remember the last folders used",
                14.0,
                11.5,
                true,
            );
            if !on_phone() {
                ui.add_space(1.0);
                checkbox(
                    ui,
                    &mut s.double_click_opens,
                    "Double-click a finished download to open it",
                    14.0,
                    11.5,
                    true,
                );
                ui.add_space(1.0);
                checkbox(
                    ui,
                    &mut s.show_complete,
                    "Show the \u{201c}Download complete\u{201d} dialog",
                    14.0,
                    11.5,
                    true,
                );
            }
            ui.add_space(1.0);
            let mut good = crate::model::ui_pref_bool("delete_for_good", false);
            if checkbox(ui, &mut good, DELETE_FOR_GOOD, 14.0, 11.5, true) {
                crate::model::ui_pref_set_bool("delete_for_good", good);
            }
            if !on_phone() {
                ui.add_space(1.0);
                let mut quiet = crate::model::ui_pref_bool("quiet_when_busy", true);
                if checkbox(ui, &mut quiet, QUIET_WHEN_BUSY, 14.0, 11.5, true) {
                    crate::model::ui_pref_set_bool("quiet_when_busy", quiet);
                }
            }
            ui.add_space(1.0);
            let mut bits = crate::model::ui_pref_bool("speed_bits", false);
            if checkbox(ui, &mut bits, SPEED_BITS, 14.0, 11.5, true) {
                crate::model::ui_pref_set_bool("speed_bits", bits);
            }
            if !on_phone() {
                ui.add_space(4.0);
                hotkey_combo(ui, "s_hotkey");
            }
        });

        // ---- Performance ----
        card(ui, "Performance", None, &mut self.open_perf, |ui| {
            let mut c = field_row(ui, "connections", "Default connections", None, None);
            let mut conn = s.connections_default as f64;
            if slider_row(&mut c, "connections", &mut conn, 1.0, 32.0) {
                s.connections_default = conn.round() as usize;
            }
            let mut c = field_row(
                ui,
                "speed_limit",
                "Speed limit KB/s",
                None,
                Some("0 = unlimited"),
            );
            let mut lim = s.speed_limit_kbps as f64;
            if slider_row(&mut c, "speed_limit", &mut lim, 0.0, 10000.0) {
                s.speed_limit_kbps = lim.round() as u64;
            }
            if !on_phone() {
                // Applies at once: the main window re-reads it every two seconds.
                let mut only_active = crate::model::ui_pref_bool("limit_only_active", false);
                let was_active = only_active;
                checkbox(ui, &mut only_active, "Only while I'm using the computer (full speed after a minute away)", 14.0, 11.5, true);
                if only_active != was_active {
                    crate::model::ui_pref_set_bool("limit_only_active", only_active);
                }
            }
            let mut c = field_row(
                ui,
                "per_host",
                "Connections per server",
                None,
                Some("0 = no extra cap"),
            );
            let mut per_host = s.per_host_conns as f64;
            if slider_row(&mut c, "per_host", &mut per_host, 0.0, 32.0) {
                s.per_host_conns = per_host.round() as usize;
            }
        });

        // ---- Network ----
        card(ui, "Network", None, &mut self.open_network, |ui| {
            let mut c = field_row(ui, "ua", "User-Agent", None, None);
            let w = c.available_width();
            input_box(
                &mut c,
                "engine_ua",
                &mut s.user_agent,
                w,
                true,
                false,
                "default (Download Craft)",
            );
            let mut c = field_row(ui, "timeout", "Timeout", Some("sec"), None);
            let mut timeout = s.timeout_secs as f64;
            if slider_row(&mut c, "timeout", &mut timeout, 5.0, 600.0) {
                s.timeout_secs = timeout.round() as u64;
            }
            let mut c = field_row(ui, "retries", "Retries", None, None);
            let mut retries = s.max_retries as f64;
            if slider_row(&mut c, "retries", &mut retries, 1.0, 20.0) {
                s.max_retries = retries.round() as u32;
            }
            ui.add_space(6.0);
            let mut again = crate::model::ui_pref_bool("auto_retry", true);
            if switch_row(
                ui,
                "auto_retry",
                &mut again,
                "Try failed downloads again by itself",
                "A download that the internet or a busy server cut off goes on by itself, first after 15 seconds, then later and later, up to 8 times. It waits while the internet is off. Links that are gone and files that need a sign-in are not tried again: use \"Fix it\" on them.",
            ) {
                crate::model::ui_pref_set_bool("auto_retry", again);
            }
        });

        // ---- On completion ----
        card(ui, "On completion", None, &mut self.open_complete, |ui| {
            let mut c = field_row(
                ui,
                "av",
                "After-download command",
                None,
                Some("Executable and arguments; {file} is passed as the file path. Shell operators are not supported."),
            );
            let w = c.available_width();
            input_box(
                &mut c,
                "engine_av",
                &mut s.antivirus_cmd,
                w,
                true,
                false,
                if cfg!(windows) { r#""C:\Program Files\Defender\MpCmdRun.exe" -Scan -ScanType 3 -File {file}"# } else { r#"clamscan "{file}""# },
            );
            let mut c = field_row(ui, "finish", "When a download finishes", None, None);
            segmented(
                &mut c,
                "finish",
                if cfg!(target_os="macos") { &["nothing", "exit", "shutdown", "sleep"] } else { &["nothing", "exit", "shutdown", "sleep", "hibernate"] },
                &mut s.finish_action,
            );
            ui.add_space(8.0);
            subtitle_rows(ui, s, "done");
            ui.add_space(6.0);
            let mut test = crate::model::ui_pref_bool("test_archives", true);
            if switch_row(
                ui,
                "test_archives",
                &mut test,
                "Test archives when they finish",
                "Every file inside a finished ZIP, RAR, 7z or tar is read through and checked (saved archive passwords are tried). A damaged one turns Failed, so it can be downloaded again. Nothing is unpacked unless the switch below is on.",
            ) {
                crate::model::ui_pref_set_bool("test_archives", test);
            }
            ui.add_space(6.0);
            switch_row(
                ui,
                "extract_auto",
                &mut s.extract_auto,
                "Extract archives when they finish",
                "ZIP, RAR (also multi-part) and 7z. Password-protected archives are left as they are. Right-click a finished archive → Extract works either way.",
            );
            if s.extract_auto {
                ui.add_space(6.0);
                let mut c = field_row(ui, "extract_types", "Archive types", None, None);
                c.horizontal(|ui| {
                    for (kind, key) in [("ZIP", "zip"), ("RAR", "rar"), ("7z", "7z"), ("TAR", "tar")] {
                        let had = s.extract_types.split_whitespace().any(|k| k.eq_ignore_ascii_case(key));
                        let mut on = had;
                        checkbox(ui, &mut on, kind, 14.0, 11.5, true);
                        if on != had {
                            let kinds: Vec<&str> = ["zip", "rar", "7z", "tar"]
                                .into_iter()
                                .filter(|k| {
                                    if *k == key {
                                        on
                                    } else {
                                        s.extract_types.split_whitespace().any(|x| x.eq_ignore_ascii_case(k))
                                    }
                                })
                                .collect();
                            s.extract_types = kinds.join(" ");
                        }
                        ui.add_space(14.0);
                    }
                });
                let mut c = field_row(ui, "extract_where", "Put the files", None, None);
                let mut place = if s.extract_into_folder { "in a new folder".to_string() } else { "next to the archive".to_string() };
                segmented(&mut c, "extract_where", &["in a new folder", "next to the archive"], &mut place);
                s.extract_into_folder = place == "in a new folder";
                ui.add_space(6.0);
                switch_row(
                    ui,
                    "extract_delete",
                    &mut s.extract_delete,
                    "Delete the archive afterwards",
                    "Only when every file came out; an archive with files that were already there is kept.",
                );
                ui.add_space(10.0);
                ui.label(egui::RichText::new("Archive passwords").font(reg(11.5)).color(tok().text));
                ui.add_space(4.0);
                c_multi(ui, "archive_passwords", &mut s.archive_passwords, 3);
                ui.add_space(4.0);
                hint(
                    ui,
                    "One per line. A protected archive is tried with each in turn; the one that opens it moves to the top. They stay on this computer.",
                );
            }
        });

        // ---- Speed windows ----
        card(ui, "Speed windows", None, &mut self.open_windows, |ui| {
            checkbox(
                ui,
                &mut s.speed_windows_on,
                "Enable speed windows",
                14.0,
                11.5,
                true,
            );
            ui.add_space(4.0);
            hint(
                ui,
                "While a window is active its cap overrides the global limit (0 = full speed).",
            );
            ui.add_space(8.0);
            let mut del: Option<usize> = None;
            for (i, w) in s.speed_windows.iter_mut().enumerate().take(6) {
                if window_row(ui, i, w) {
                    del = Some(i);
                }
            }
            if let Some(i) = del {
                s.speed_windows.remove(i);
            }
            if btn_dashed(ui, "\u{e145}", "Add window").clicked() && s.speed_windows.len() < 6 {
                s.speed_windows.push(SpeedWindow {
                    start: "02:00".to_string(),
                    end: "06:00".to_string(),
                    limit_kbps: 0,
                });
            }
        });
    }

    // ---------- Plugins (helpers, one card each) ----------
    fn pane_plugins(&mut self, ui: &mut Ui) {
        let t = tok();
        h2(ui, "Plugins");
        hint(
            ui,
            "Each plugin is its own card. Name, version and date sit on one row.",
        );
        ui.add_space(12.0);

        self.plugin_card_ytdlp(ui);
        ui.add_space(10.0);
        self.plugin_card_ffmpeg(ui);
        ui.add_space(10.0);
        let s = &mut self.s;
        card(ui, "YouTube", None, &mut self.open_youtube, |ui| {
            let mut pick = match s.youtube_engine.as_str() {
                "native" => "App first",
                "ytdlp" => "yt-dlp first",
                _ => "Auto",
            }
            .to_string();
            ui.add_space(8.0);
            let mut embed = crate::model::ui_pref_bool("embed_meta", true);
            if checkbox(ui, &mut embed, "Keep the cover, chapters and title inside the video", 14.0, 11.5, true) {
                crate::model::ui_pref_set_bool("embed_meta", embed);
            }
            ui.add_space(4.0);
            subtitle_rows(ui, s, "yt");
            ui.add_space(10.0);
            // The heading sits with the choice it names.
            sec_head(ui, "Which engine goes first");
            if segmented(ui, "yt_engine", &["Auto", "App first", "yt-dlp first"], &mut pick) {
                s.youtube_engine = match pick.as_str() {
                    "App first" => "native",
                    "yt-dlp first" => "ytdlp",
                    _ => "auto",
                }
                .to_string();
            }
            ui.add_space(4.0);
            wrapped(
                ui,
                "Auto and App first read YouTube with the app itself, every quality up to 4K, on its own connections; yt-dlp takes over for what it cannot read (a sign-in, an age check, a live stream) and makes Audio only (MP3). yt-dlp first always asks yt-dlp. Whichever goes first, the other takes over when it fails, and a download sent from the browser falls back to the extension's own browser download last.",
                reg(9.5),
                tok().muted,
            );
        });
        ui.add_space(10.0);
        let s = &mut self.s;
        card(ui, "X, TikTok and Facebook", None, &mut self.open_social, |ui| {
            sec_head(ui, "Which engine goes first");
            let mut pick = if s.social_engine == "ytdlp" { "yt-dlp first" } else { "App first" }.to_string();
            ui.add_space(8.0);
            if segmented(ui, "social_engine", &["App first", "yt-dlp first"], &mut pick) {
                s.social_engine = if pick == "yt-dlp first" { "ytdlp" } else { "auto" }.to_string();
            }
            ui.add_space(4.0);
            wrapped(
                ui,
                "App first reads a post on X, TikTok or Facebook with the app itself and downloads it on its own connections, the picture and sound merged: it starts in a second or two. yt-dlp takes over for what the app cannot read (a private post, a sign-in) and makes Audio only (MP3). Instagram is always read by yt-dlp.",
                reg(9.5),
                tok().muted,
            );
        });
        ui.add_space(14.0);

        // `.empty-note`: what the catalogue grows into.
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            ui.add(
                egui::Label::new(
                    egui::RichText::new("\u{e88e}") // info
                        .font(crate::fonts::icon(12.0))
                        .color(t.muted),
                )
                .selectable(false),
            );
            wrapped(
                ui,
                "More plugins will appear here as they are added. Each plugin gets its own card with info, actions, and options.",
                reg(9.0),
                t.muted,
            );
        });
    }

    /// yt-dlp: the card that starts open (`plugins_open[0]`).
    fn plugin_card_ytdlp(&mut self, ui: &mut Ui) {
        let t = tok();
        let info = self.ytdlp.clone();
        let msg = self.ytdlp_msg.clone();
        let busy = self.ytdlp_busy;
        let open = self.plugins_open[0];
        let source = self.s.ytdlp_source.clone();
        let custom = self.s.ytdlp_custom_path.clone();
        let managed_dir = crate::engine::ytdlp_managed_path();

        let pill = match info.as_ref().and_then(|i| i.version.as_deref()) {
            Some(v) => format!("v{v}"),
            None if busy => "checking…".to_string(),
            None => "unknown".to_string(),
        };
        let size = info
            .as_ref()
            .and_then(|i| i.size)
            .map(crate::model::format_bytes)
            .unwrap_or_else(|| "—".to_string());
        let meta = match (&info, busy) {
            (_, true) => "checking…".to_string(),
            (None, _) => "not checked yet".to_string(),
            (Some(i), _) if i.managed => format!("own copy · {size}"),
            (Some(_), _) => format!("from PATH · {size}"),
        };
        let custom_missing = !custom.trim().is_empty()
            && !crate::platform::executable_file(std::path::Path::new(custom.trim()));

        let w = ui.available_width();
        let mut want_open = open;
        let mut set_source: Option<&'static str> = None;
        let mut set_custom: Option<String> = None;
        let mut redownload = false;

        let edge = if open {
            blend(t.border, t.accent, 0.5)
        } else {
            t.border
        };
        egui::Frame::new()
            .fill(t.card)
            .stroke(Stroke::new(1.0_f32, edge))
            .corner_radius(12.0)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let inner = ui.max_rect();
                let head = plugin_head(
                    ui,
                    inner.width(),
                    "ytdlp",
                    "yt-dlp",
                    &pill,
                    &meta,
                    open,
                );
                if head.clicked() {
                    want_open = !open;
                }
                if !open {
                    return;
                }
                // soft rule between the identity row and the body
                let y = ui.cursor().top();
                ui.painter().hline(
                    inner.left()..=inner.right(),
                    y,
                    Stroke::new(1.0_f32, blend(t.card, t.border, 0.6)),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 13,
                        right: 13,
                        top: 12,
                        bottom: 16,
                    })
                    .show(ui, |ui| {
                        ui.set_width(inner.width() - 26.0);

                        sec_head(ui, "Supported sites");
                        platform_grid(ui);
                        ui.add_space(13.0);

                        sec_head(ui, "Capabilities");
                        capabilities(ui, &YTDLP_CAPS);
                        ui.add_space(13.0);

                        sec_head(ui, "yt-dlp location");
                        let managed_sub = managed_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "your application data folder".to_string());
                        let (hit, _) = loc_option(
                            ui,
                            source == "managed",
                            "App's own copy",
                            Some("Recommended"),
                            &managed_sub,
                            true,
                            None,
                        );
                        if hit {
                            set_source = Some("managed");
                        }
                        ui.add_space(6.0);

                        let path_sub = match info.as_ref().and_then(|i| i.on_path.as_deref()) {
                            Some(p) => p.display().to_string(),
                            None => "no yt-dlp found on PATH".to_string(),
                        };
                        let (hit, _) = loc_option(
                            ui,
                            source == "path",
                            "System PATH",
                            None,
                            &path_sub,
                            true,
                            None,
                        );
                        if hit {
                            set_source = Some("path");
                        }
                        ui.add_space(6.0);

                        let custom_sub = if custom.trim().is_empty() {
                            if cfg!(windows) { "pick yt-dlp.exe on this computer" } else { "pick an executable yt-dlp file" }.to_string()
                        } else if custom_missing {
                            format!("{custom}  — not there any more")
                        } else {
                            custom.clone()
                        };
                        let (hit, browse) = loc_option(
                            ui,
                            source == "custom",
                            "Custom path",
                            None,
                            &custom_sub,
                            true,
                            Some("Browse…"),
                        );
                        if browse {
                            // Picking the file *is* the choice: select it too.
                            if let Some(p) = pick_executable() {
                                set_custom = Some(p.to_string_lossy().to_string());
                                set_source = Some("custom");
                            }
                        } else if hit {
                            set_source = Some("custom");
                        }
                        ui.add_space(9.0);

                        // What a YouTube download would really run, right now.
                        let (status, warn) = match &info {
                            None => ("Checking what you have…".to_string(), false),
                            Some(i) => {
                                let from = if i.managed {
                                    "App's own copy"
                                } else if i.path.is_some() {
                                    if !custom.trim().is_empty() && i.path.as_deref()==Some(std::path::Path::new(custom.trim())) { "Custom yt-dlp" } else { "System yt-dlp" }
                                } else {
                                    "Nothing installed yet"
                                };
                                let what = match (&i.version, i.path.is_some()) {
                                    (Some(v), true) => format!(" — yt-dlp {v} detected"),
                                    (None, true) => " — it did not answer --version".to_string(),
                                    _ => " — the first YouTube download fetches it".to_string(),
                                };
                                (
                                    format!("Active: {from}{what}"),
                                    i.path.is_none() || i.stale || custom_missing,
                                )
                            }
                        };
                        loc_status(ui, &status, warn);
                        ui.add_space(13.0);

                        // Buttons left, runtime note pushed right — and dropped
                        // onto its own line when the two stop fitting, which is
                        // what the concept's `flex-wrap` does. The note is
                        // measured first because otherwise it ran straight over
                        // the last button in a narrow window.
                        let rt = info.as_ref().and_then(|i| i.js_runtime.as_deref());
                        let mut note_beside = false;
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_enabled_ui(!busy, |ui| {
                                // e5d5 renders as a refresh arrow in this build
                                // of Material Icons — which is what re-fetching
                                // the helper means anyway.
                                if btn_icon(ui, "\u{e5d5}", if info.as_ref().and_then(|i|i.path.as_ref()).is_some(){"Update yt-dlp"}else{"Download yt-dlp"}, true).clicked() {
                                    redownload = true;
                                }
                            });
                            if btn_icon(ui, "\u{e2c7}", "Show in folder", false).clicked() {
                                if let Some(dir) = crate::engine::ytdlp_bin_dir() {
                                    let _ = std::fs::create_dir_all(&dir);
                                    crate::app::open_path(&dir, false);
                                }
                            }
                            if busy {
                                ui.add(egui::Spinner::new().size(14.0));
                            }
                            if ui.available_width() >= runtime_note_width(ui, rt) {
                                runtime_note(ui, rt);
                                note_beside = true;
                            }
                        });
                        if !note_beside {
                            ui.add_space(6.0);
                            runtime_note(ui, rt);
                        }

                        // One click installs a portable Deno into the app's own
                        // tools folder (like yt-dlp itself): no web page, no
                        // installer, no PATH changes.
                        let installing = self.deno_rx.is_some();
                        let own = crate::engine::deno_local_path().map(|p| p.is_file()).unwrap_or(false);
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            let label = if own {
                                "Update JavaScript runtime"
                            } else if rt.is_some() {
                                "Install app's own runtime"
                            } else {
                                "Install JavaScript runtime"
                            };
                            let b = ui.add_enabled_ui(!installing, |ui| btn_icon(ui, "\u{e2c4}", label, rt.is_none() && !own)).inner;
                            if b.on_hover_text("Downloads a portable Deno (about 45 MB) next to yt-dlp — nothing else to set up").clicked() {
                                let (tx, rx) = std::sync::mpsc::channel();
                                crate::threads::go(move || {
                                    let _ = tx.send(crate::engine::deno_install_blocking().map_err(|e| format!("{e:#}")));
                                });
                                self.deno_rx = Some(rx);
                                self.ytdlp_msg = "Installing the JavaScript runtime (Deno)…".into();
                            }
                            if installing {
                                ui.add(egui::Spinner::new().size(14.0));
                            } else if own {
                                txt(ui, "Installed (app's own copy)", reg(10.0), pl().success);
                            }
                        });
                        if !msg.is_empty() {
                            ui.add_space(7.0);
                            wrapped(ui, msg.as_str(), reg(10.0), t.accent);
                        }
                        if info.as_ref().map(|i| i.stale).unwrap_or(false) {
                            ui.add_space(4.0);
                            wrapped(
                                ui,
                                "This copy is past its 30-day refresh window — press Re-download.",
                                reg(9.0),
                                pl().warning,
                            );
                        }
                    });
            });

        self.plugins_open[0] = want_open;
        if let Some(src) = set_source {
            if set_custom.is_none() {
                self.s.ytdlp_source = src.to_string();
                // Keep the old switch truthful for anything still reading it,
                // then re-ask so the status line matches the new choice. The
                // probe reads ui.json, so the choice is committed first (as
                // the ffmpeg card does); otherwise it described the old one
                // until Save.
                self.s.ytdlp_prefer_path = src == "path";
                crate::model::ui_pref_set_str("ytdlp_source", src);
                self.run_ytdlp_job(|| ytdlp_probe(false));
            }
        }
        if let Some(p) = set_custom {
            self.s.ytdlp_custom_path = p;
            self.s.ytdlp_source = "custom".to_string();
            self.s.ytdlp_prefer_path = false;
            crate::model::ui_pref_set_str("ytdlp_source", "custom");
            crate::model::ui_pref_set_str("ytdlp_custom_path", &self.s.ytdlp_custom_path);
            self.run_ytdlp_job(|| ytdlp_probe(false));
        }
        if redownload {
            self.run_ytdlp_job(|| ytdlp_probe(true));
        }
    }

    /// Start a yt-dlp card job unless one still runs: replacing its receiver
    /// dropped that job's result ("Updated yt-dlp X → Y") and cleared the
    /// busy state while it was still writing the executable.
    fn run_ytdlp_job(
        &mut self,
        job: impl FnOnce() -> std::sync::mpsc::Receiver<(String, crate::engine::YtdlpInfo, crate::engine::FfmpegInfo)>,
    ) {
        if self.ytdlp_rx.is_some() {
            self.ytdlp_msg = "Still finishing the previous step — try again in a moment.".to_string();
            return;
        }
        self.ytdlp_rx = Some(job());
        self.ytdlp_busy = true;
        self.ytdlp_msg.clear();
    }

    /// Same for the ffmpeg card; the tools install (which runs on the yt-dlp
    /// channel) also writes ffmpeg, so it blocks these too.
    fn run_ffmpeg_job(
        &mut self,
        job: impl FnOnce() -> std::sync::mpsc::Receiver<(String, crate::engine::FfmpegInfo)>,
    ) {
        if self.ffmpeg_rx.is_some() || self.ffmpeg_installing {
            self.ffmpeg_msg = "Still finishing the previous step — try again in a moment.".to_string();
            return;
        }
        self.ffmpeg_rx = Some(job());
        self.ffmpeg_busy = true;
        self.ffmpeg_msg.clear();
    }

    /// ffmpeg: the concept's second card, closed by default — with real
    /// detection behind it, since yt-dlp needs it for anything above 360p.
    fn plugin_card_ffmpeg(&mut self, ui: &mut Ui) {
        let t = tok();
        let ff = self.ffmpeg.clone();
        let open = self.plugins_open[1];
        let source = self.s.ffmpeg_source.clone();
        let custom = self.s.ffmpeg_custom_path.clone();
        let busy = self.ffmpeg_busy;
        let msg = self.ffmpeg_msg.clone();
        let managed_dir = crate::engine::ffmpeg_bin_dir();
        let found = ff.as_ref().and_then(|f| f.path.clone());
        let pill = match ff.as_ref().and_then(|f| f.version.as_deref()) {
            Some(v) => format!("v{v}"),
            None => "missing".to_string(),
        };
        let meta = ff
            .as_ref()
            .map(|f| f.meta())
            .unwrap_or_else(|| "looking…".to_string());

        let w = ui.available_width();
        let mut want_open = open;
        let mut set_source: Option<&'static str> = None;
        let mut set_custom: Option<String> = None;
        let mut redownload = false;
        let mut install = false;
        let mut recheck = false;
        let mut custom_pick: Option<std::path::PathBuf> = None;
        let mut clear_custom = false;

        let edge = if open {
            blend(t.border, t.accent, 0.5)
        } else {
            t.border
        };
        egui::Frame::new()
            .fill(t.card)
            .stroke(Stroke::new(1.0_f32, edge))
            .corner_radius(12.0)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let inner = ui.max_rect();
                let head = plugin_head(
                    ui,
                    inner.width(),
                    "ffmpeg",
                    "ffmpeg",
                    &pill,
                    &meta,
                    open,
                );
                if head.clicked() {
                    want_open = !open;
                }
                if !open {
                    return;
                }
                let y = ui.cursor().top();
                ui.painter().hline(
                    inner.left()..=inner.right(),
                    y,
                    Stroke::new(1.0_f32, blend(t.card, t.border, 0.6)),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin {
                        left: 13,
                        right: 13,
                        top: 12,
                        bottom: 16,
                    })
                    .show(ui, |ui| {
                        ui.set_width(inner.width() - 26.0);

                        sec_head(ui, "Capabilities");
                        capabilities(ui, &FFMPEG_CAPS);
                        ui.add_space(13.0);

                        sec_head(ui, "ffmpeg location");
                        let managed_sub = managed_dir
                            .as_ref()
                            .map(|p| p.display().to_string())
                            .unwrap_or_else(|| "your application data folder".to_string());
                        let (hit, _) = loc_option(
                            ui,
                            source == "managed",
                            "App's own copy",
                            Some("On demand"),
                            &managed_sub,
                            true,
                            None,
                        );
                        if hit {
                            set_source = Some("managed");
                        }
                        ui.add_space(6.0);

                        let path_sub = match ff.as_ref().and_then(|f| f.on_path.as_deref()) {
                            Some(p) => p.display().to_string(),
                            None => "no ffmpeg found on PATH".to_string(),
                        };
                        let (hit, _) = loc_option(
                            ui,
                            source == "path",
                            "System PATH",
                            None,
                            &path_sub,
                            true,
                            None,
                        );
                        if hit {
                            set_source = Some("path");
                        }
                        ui.add_space(6.0);

                        let custom_missing =
                            !custom.trim().is_empty() && !std::path::Path::new(&custom).is_file();
                        let custom_sub = if custom.trim().is_empty() {
                            if cfg!(windows) { "pick an ffmpeg.exe on this computer" } else { "pick an executable ffmpeg file" }.to_string()
                        } else if custom_missing {
                            format!("{custom}  — not there any more")
                        } else {
                            custom.clone()
                        };
                        let (hit, browse) = loc_option(
                            ui,
                            source == "custom",
                            "Custom path",
                            None,
                            &custom_sub,
                            true,
                            Some("Browse…"),
                        );
                        if browse {
                            if let Some(p) = pick_ffmpeg() {
                                set_custom = Some(p.to_string_lossy().to_string());
                                set_source = Some("custom");
                            }
                        } else if hit {
                            set_source = Some("custom");
                        }
                        ui.add_space(9.0);

                        let (status, warn) = match &ff {
                            None => ("Checking what you have…".to_string(), false),
                            Some(f) => {
                                let from = if f.managed {
                                    "App's own copy"
                                } else if f.path.is_some() {
                                    "ffmpeg on PATH"
                                } else {
                                    "Nothing installed yet"
                                };
                                let what = match (&f.version, f.path.is_some()) {
                                    (Some(v), true) => format!(" — ffmpeg {v} detected"),
                                    (None, true) => " — it did not answer -version".to_string(),
                                    _ => " — the app fetches one on the next merge".to_string(),
                                };
                                (
                                    format!("Active: {from}{what}"),
                                    f.path.is_none() || custom_missing,
                                )
                            }
                        };
                        loc_status(ui, &status, warn);
                        if let Some(p) = &found {
                            ui.add_space(5.0);
                            wrapped(
                                ui,
                                p.display().to_string(),
                                egui::FontId::monospace(9.0),
                                t.muted,
                            );
                        }
                        ui.add_space(13.0);

                        ui.add_enabled_ui(!self.ytdlp_busy,|ui| {
                            ui.horizontal_wrapped(|ui| {
                                // Same gaps as the action row below (these
                                // buttons were drawn touching each other).
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                if crate::helpers::install_supported() && button(ui,"Download tools",true).clicked(){install=true;}
                                if button(ui,"Choose FFmpeg…",false).clicked(){custom_pick=pick_tool("FFmpeg");}
                                if button(ui,"Check again",false).clicked(){recheck=true;}
                                if !self.s.ffmpeg_custom_path.is_empty() && button(ui,"Use automatic detection",false).clicked(){clear_custom=true;}
                            });
                        });
                        if self.ytdlp_busy {ui.add(egui::Spinner::new().size(14.0));}
                        if !self.ytdlp_msg.is_empty(){wrapped(ui,&self.ytdlp_msg,reg(10.0),t.accent);}
                        if cfg!(target_os="macos"){hint(ui,"System alternative: brew install ffmpeg. Homebrew locations are detected automatically.");}
                        #[cfg(target_os="linux")]
                        hint(ui,"System alternatives: Ubuntu/Debian: sudo apt install ffmpeg; Fedora: sudo dnf install ffmpeg-free. Download tools needs no administrator access.");
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            ui.add_enabled_ui(!busy, |ui| {
                                if btn_icon(ui, "\u{e5d5}", "Re-download", true).clicked() {
                                    redownload = true;
                                }
                            });
                            if btn_icon(ui, "\u{e2c7}", "Show in folder", false).clicked() {
                                if let Some(dir) = crate::engine::ffmpeg_bin_dir() {
                                    let _ = std::fs::create_dir_all(&dir);
                                    crate::app::open_path(&dir, false);
                                }
                            }
                            if busy {
                                ui.add(egui::Spinner::new().size(14.0));
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    txt(
                                        ui,
                                        "merges video + audio; no re-encoding",
                                        reg(9.0),
                                        t.muted,
                                    );
                                },
                            );
                        });
                        if !msg.is_empty() {
                            ui.add_space(7.0);
                            wrapped(ui, msg.as_str(), reg(10.0), t.accent);
                        }
                    });
            });

        self.plugins_open[1] = want_open;
        if let Some(src) = set_source {
            if set_custom.is_none() {
                self.s.ffmpeg_source = src.to_string();
                crate::model::ui_pref_set_str("ffmpeg_source", src);
                self.run_ffmpeg_job(|| ffmpeg_probe(false));
            }
        }
        if let Some(p) = set_custom {
            self.s.ffmpeg_source = "custom".to_string();
            self.s.ffmpeg_custom_path = p;
            crate::model::ui_pref_set_str("ffmpeg_source", "custom");
            crate::model::ui_pref_set_str("ffmpeg_custom_path", &self.s.ffmpeg_custom_path);
            self.run_ffmpeg_job(|| ffmpeg_probe(false));
        }
        if install && self.ytdlp_rx.is_none() && self.ffmpeg_rx.is_none() {
            self.s.ffmpeg_source = "managed".to_string();
            crate::model::ui_pref_set_str("ffmpeg_source", "managed");
            self.ffmpeg_installing = true;
            self.run_ytdlp_job(ffmpeg_install_probe);
        }
        if recheck {
            self.run_ffmpeg_job(|| ffmpeg_probe(false));
        }
        if let Some(path) = custom_pick {
            let path = path.to_string_lossy().into_owned();
            self.s.ffmpeg_source = "custom".to_string();
            self.s.ffmpeg_custom_path = path.clone();
            crate::model::ui_pref_set_str("ffmpeg_source", "custom");
            crate::model::ui_pref_set_str("ffmpeg_custom_path", &path);
            self.run_ffmpeg_job(|| ffmpeg_probe(false));
        }
        if clear_custom {
            self.s.ffmpeg_source = "path".to_string();
            self.s.ffmpeg_custom_path.clear();
            crate::model::ui_pref_set_str("ffmpeg_source", "path");
            crate::model::ui_pref_set_str("ffmpeg_custom_path", "");
            self.run_ffmpeg_job(|| ffmpeg_probe(false));
        }
        if redownload {
            // Re-download means "use the copy this app keeps up to date", so
            // the choice is committed now (the probe and the engine both read
            // ui.json, not this form's unsaved state).
            self.s.ffmpeg_source = "managed".to_string();
            crate::model::ui_pref_set_str("ffmpeg_source", "managed");
            self.run_ffmpeg_job(|| ffmpeg_probe(true));
        }
    }

    // ---------- Browser Integration (one card per extension, like Plugins) ----------
    fn pane_browser(&mut self, ui: &mut Ui) {
        let t = tok();
        h2(ui, "Browser Integration");
        hint(
            ui,
            "The extension catches videos and downloads; the app's connection repairs itself on every launch.",
        );
        ui.add_space(12.0);
        if self.host_status.is_none() {
            // Loading the extension should be all anyone does: a browser
            // that is not linked yet is linked here, without a button.
            let probe = || -> Vec<(&'static str, bool)> {
                ["chrome", "edge", "brave", "opera", "firefox"]
                    .iter()
                    .map(|b| (*b, crate::app::native_host_status(b)))
                    .collect()
            };
            let mut status = probe();
            if status.iter().any(|(_, ok)| !ok) {
                for (b, _) in status.iter().filter(|(_, ok)| !ok) {
                    let _ = crate::app::install_native_host(b);
                }
                status = probe();
            }
            self.host_status = Some(status);
        }
        self.browser_card(ui, 0);
        ui.add_space(10.0);
        self.browser_card(ui, 1);
        ui.add_space(10.0);
        // The folder the extension is loaded from: the app keeps it at its
        // own version, wherever the app itself is unpacked or updated.
        if let Some(dir) = crate::extsync::stable_dir() {
            let mut open = true;
            card(ui, "Extension folder", None, &mut open, |ui| {
                wrapped(
                    ui,
                    "Load the extension from this folder (chrome://extensions → Developer mode → Load unpacked). The app copies its own version here on every start, and the extension reloads itself onto it, so updating or moving the app never breaks the browser side.",
                    reg(10.5),
                    t.muted,
                );
                ui.add_space(8.0);
                let shown = dir.display().to_string();
                let ver = crate::extsync::manifest_version(&dir).map(|v| format!("  ·  v{v}")).unwrap_or_default();
                ui.label(egui::RichText::new(format!("{shown}{ver}")).font(egui::FontId::monospace(10.5)).color(t.text));
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if button(ui, "Open folder", true).clicked() {
                        crate::app::open_path(&dir, false);
                    }
                    if button(ui, "Copy path", false).clicked() {
                        ui.ctx().copy_text(shown.clone());
                    }
                });
            });
            ui.add_space(10.0);
        }
        let s = &mut self.s;
        card(ui, "Capture", None, &mut self.open_capture, |ui| {
            switch_row(
                ui,
                "cap_auto",
                &mut s.capture_auto,
                "Take over browser downloads",
                "The browser's download is paused, handed to the app, and resumed in the browser if the app cannot take it.",
            );
            ui.add_space(6.0);
            let mut cnl = crate::model::ui_pref_bool("click_n_load", true);
            if switch_row(
                ui,
                "cap_cnl",
                &mut cnl,
                "Click'n'Load",
                "Link sites with a Click'n'Load button hand their whole package to Download Craft (port 9666, this computer only). The links open for you to check; archive passwords are saved. Takes effect at the next start.",
            ) {
                crate::model::ui_pref_set_bool("click_n_load", cnl);
            }
            ui.add_space(6.0);
            let mut rpc = crate::aria2rpc::enabled();
            if switch_row(
                ui,
                "cap_aria2",
                &mut rpc,
                "aria2 RPC",
                "Tools made for aria2 (AriaNg, Aria2 Explorer and other aria2 browser add-ons) send downloads to Download Craft and show their progress. Address http://127.0.0.1:6800/jsonrpc, this computer only. Takes effect at the next start.",
            ) {
                crate::model::ui_pref_set_bool("aria2_rpc", rpc);
            }
            if rpc {
                let secret = crate::aria2rpc::secret();
                ui.horizontal(|ui| {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Secret token:").small().weak());
                    ui.label(egui::RichText::new(&secret).monospace().small());
                    if ui.small_button("Copy").clicked() {
                        ui.ctx().copy_text(secret.clone());
                    }
                    if ui.small_button("New").on_hover_text("Make a new token (the old one stops working at the next start)").clicked() {
                        crate::model::ui_pref_set_str("aria2_secret", "");
                        let _ = crate::aria2rpc::secret();
                    }
                });
            }
            ui.add_space(6.0);
            let mut c = field_row(ui, "cap_types", "File types", None, Some("Empty = every download. Example: zip rar 7z exe msi iso mp4 mkv mp3 pdf"));
            let w = c.available_width();
            input_box(&mut c, "cap_types_in", &mut s.capture_types, w, true, false, "every type");
            let mut c = field_row(ui, "cap_skip", "Never from", None, Some("Sites whose downloads stay in the browser, comma separated."));
            let w = c.available_width();
            input_box(&mut c, "cap_skip_in", &mut s.capture_skip_sites, w, true, false, "example.com, intranet.local");
            let mut c = field_row(ui, "cap_min", "Smaller than (KB)", None, Some("Files below this stay in the browser."));
            input_box(&mut c, "cap_min_in", &mut s.capture_min_kb, 90.0, true, false, "100");
            ui.add_space(6.0);
            sec_head(ui, "Hold while clicking a link to keep it in the browser");
            let mut key = match s.capture_skip_key.as_str() {
                "shift" => "Shift",
                "off" => "Off",
                _ => "Alt",
            }
            .to_string();
            if segmented(ui, "cap_key", &["Alt", "Shift", "Off"], &mut key) {
                s.capture_skip_key = key.to_ascii_lowercase();
            }
            ui.add_space(8.0);
            switch_row(
                ui,
                "cap_notify",
                &mut s.notify_done,
                "Browser notification when done",
                "For downloads sent from the browser.",
            );
            switch_row(
                ui,
                "cap_fallback",
                &mut s.browser_fallback,
                "Fall back to downloading in the browser",
                "When the app cannot download a video the extension sent, the extension downloads it itself.",
            );
        });
        if !self.browser_msg.is_empty() {
            ui.add_space(10.0);
            wrapped(ui, self.browser_msg.as_str(), reg(10.0), t.muted);
        }
    }

    /// Card 0: Chrome, Edge, Brave and Opera (one Chromium extension).
    /// Card 1: Firefox.
    fn browser_card(&mut self, ui: &mut Ui, idx: usize) {
        let t = tok();
        let firefox = idx == 1;
        let browsers: &[(&str, &str)] = if firefox {
            &[("firefox", "Firefox")]
        } else {
            &[("chrome", "Chrome"), ("edge", "Edge"), ("brave", "Brave"), ("opera", "Opera")]
        };
        let status = self.host_status.clone().unwrap_or_default();
        let connected = browsers
            .iter()
            .filter(|(k, _)| status.iter().any(|(b, ok)| b == k && *ok))
            .count();
        let open = self.browser_open[idx];
        let (icon, name) = if firefox {
            ("Firefox", "Firefox")
        } else {
            ("Chromium", "Chrome · Edge · Brave · Opera")
        };
        let pill = if connected > 0 { "connected" } else { "not set up" };
        let meta = format!("{connected} of {} linked", browsers.len());
        let w = ui.available_width();
        let mut want_open = open;
        let mut repair: Option<&'static str> = None;
        let mut open_folder = false;
        let mut copy_id = false;
        let edge = if open { blend(t.border, t.accent, 0.5) } else { t.border };
        egui::Frame::new()
            .fill(t.card)
            .stroke(Stroke::new(1.0_f32, edge))
            .corner_radius(12.0)
            .inner_margin(egui::Margin::ZERO)
            .show(ui, |ui| {
                ui.set_width(w);
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                let inner = ui.max_rect();
                if plugin_head(ui, inner.width(), icon, name, pill, &meta, open).clicked() {
                    want_open = !open;
                }
                if !open {
                    return;
                }
                let y = ui.cursor().top();
                ui.painter().hline(
                    inner.left()..=inner.right(),
                    y,
                    Stroke::new(1.0_f32, blend(t.card, t.border, 0.6)),
                );
                egui::Frame::new()
                    .inner_margin(egui::Margin { left: 13, right: 13, top: 12, bottom: 16 })
                    .show(ui, |ui| {
                        ui.set_width(inner.width() - 26.0);
                        ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
                        sec_head(ui, "Extension");
                        wrapped(
                            ui,
                            if firefox {
                                "Install it from Firefox Add-ons (it stays installed and updates itself). Without internet: about:debugging → This Firefox → Load Temporary Add-on, then pick manifest.json in the extension folder."
                            } else {
                                "chrome://extensions → turn on Developer mode → Load unpacked, then pick this folder. The same folder works in Edge, Brave and Opera."
                            },
                            reg(10.0),
                            t.text2,
                        );
                        if !firefox {
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(format!("ID  {}", crate::app::EXTENSION_ID))
                                        .font(egui::FontId::monospace(9.0))
                                        .color(t.muted),
                                )
                                .selectable(true),
                            );
                        }
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            // Online first: the store copy stays installed and
                            // updates itself (a folder one is temporary).
                            if firefox && btn_icon(ui, "\u{e89e}", "Get it from Firefox Add-ons", true).clicked() {
                                crate::platform::open_url(FIREFOX_ADDON_URL);
                            }
                            // Edge installs from its own store, like Firefox.
                            if !firefox && btn_icon(ui, "\u{e89e}", "Get it from Edge Add-ons", false).clicked() {
                                crate::platform::open_url(EDGE_ADDON_URL);
                            }
                            if btn_icon(ui, "\u{e2c7}", "Open extension folder", !firefox).clicked() {
                                open_folder = true;
                            }
                            if !firefox && btn_icon(ui, "\u{e14d}", "Copy extension ID", false).clicked() {
                                copy_id = true;
                            }
                        });
                        ui.add_space(12.0);
                        sec_head(ui, "Connection to the app");
                        for (key, label) in browsers {
                            let ok = status.iter().any(|(b, s)| b == key && *s);
                            loc_status(
                                ui,
                                &if ok {
                                    format!("{label} — linked to Download Craft")
                                } else {
                                    format!("{label} — not linked yet")
                                },
                                !ok,
                            );
                        }
                        ui.add_space(6.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                            for (key, label) in browsers {
                                if btn_icon(ui, "\u{e869}", &format!("Repair {label}"), false).clicked() {
                                    repair = Some(*key);
                                }
                            }
                        });
                        ui.add_space(6.0);
                        hint(ui, "Repair re-registers the app for that browser; restart the browser afterwards.");
                    });
            });
        self.browser_open[idx] = want_open;
        if open_folder {
            match crate::platform::extension_directory(firefox) {
                Ok(dir) => crate::app::open_path(&dir, false),
                Err(e) => self.browser_msg = e,
            }
        }
        if copy_id {
            ui.ctx().copy_text(crate::app::EXTENSION_ID.to_string());
            self.browser_msg = "Extension ID copied.".to_string();
        }
        if let Some(b) = repair {
            self.browser_msg = install_one(b);
            self.host_status = None; // re-check on the next frame
        }
    }

    // ---------- Categories & Rules ----------
    // ---------- Proxy / Socks ----------
    fn pane_proxy(&mut self, ui: &mut Ui) {
        h2(ui, "Proxy / Socks");
        hint(ui, "How downloads reach the internet. yt-dlp and video downloads use the same choice.");
        ui.add_space(10.0);
        // ---- Network: the adapter lock (VPN only) and encrypted DNS ----
        let mut open_net = true;
        let mut adapter = crate::netlock::chosen();
        let mut dns = crate::model::ui_pref_str("dns_mode", "system");
        let (adapter_was, dns_was) = (adapter.clone(), dns.clone());
        card(ui, "Network", None, &mut open_net, |ui| {
            let t = tok();
            let list = crate::netlock::adapters();
            let mut c = field_row(ui, "net_adapter", "Network adapter", None, Some("Hold every download to one adapter, usually your VPN's. While it is not connected nothing downloads (kill switch); downloads stopped by it start again when it is back."));
            let shown = if adapter.is_empty() { "Any (the system's choice)".to_string() } else { adapter.clone() };
            egui::ComboBox::from_id_salt("net_adapter_combo").selected_text(shown).width(260.0).show_ui(&mut c, |ui| {
                ui.selectable_value(&mut adapter, String::new(), "Any (the system's choice)");
                for (name, ip) in &list {
                    ui.selectable_value(&mut adapter, name.clone(), format!("{name}  ({ip})"));
                }
                if !adapter.is_empty() && !list.iter().any(|(n, _)| *n == adapter) {
                    let cur = adapter.clone();
                    ui.selectable_value(&mut adapter, cur.clone(), format!("{cur}  (not connected)"));
                }
            });
            ui.add_space(4.0);
            let line = crate::netlock::status_line();
            if !line.is_empty() {
                wrapped(ui, &line, reg(11.0), if crate::netlock::bind_ip().ok().flatten().is_some() { t.text } else { t.accent });
            }
            if cfg!(windows) && !adapter.is_empty() {
                hint(ui, "Torrents listen on this adapter and wait while it is down; their connections to peers follow Windows' own routing, as most VPNs set it.");
            }
            // Several at once: only when there are two to choose from (or
            // one was ticked before), and nothing is held to one adapter.
            let mut share: Vec<String> = crate::model::ui_pref_str("net_share", "").split('|').filter(|s| !s.is_empty()).map(str::to_string).collect();
            let ready: Vec<&(String, std::net::IpAddr)> = list.iter().filter(|(n, ip)| crate::netlock::usable(ip) || share.contains(n)).collect();
            if adapter.is_empty() && (ready.len() > 1 || !share.is_empty()) {
                ui.add_space(8.0);
                let mut c = field_row(ui, "net_share", "Use several networks at once", None, Some("Tick two or more, such as Wi-Fi and a cable: one download's connections are spread over them, for the speed of both. Each is tried first and left out when it has no internet. Leave a VPN's network out, or tick only that: ticked ones go around it."));
                let was = share.clone();
                // Two fit beside the label; more go under it.
                let mut tick = |ui: &mut Ui, name: &String, wide: bool| {
                    let mut on = share.contains(name);
                    checkbox(ui, &mut on, name, 14.0, 11.5, wide);
                    share.retain(|n| n != name);
                    if on {
                        share.push(name.clone());
                    }
                };
                let (beside, under) = ready.split_at(ready.len().min(2));
                c.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 16.0;
                    for (name, _) in beside {
                        tick(ui, name, false);
                    }
                });
                for (name, _) in under {
                    tick(ui, name, true);
                }
                share.sort();
                let mut old = was;
                old.sort();
                if share != old {
                    crate::model::ui_pref_set_str("net_share", &share.join("|"));
                }
            }
            ui.add_space(8.0);
            let mut c = field_row(ui, "dns_mode", "DNS", None, Some("Who turns server names into addresses. An encrypted one keeps your network from reading or changing the answers."));
            let shown = crate::netlock::DNS_CHOICES.iter().find(|(k, _)| *k == dns).map(|(_, n)| *n).unwrap_or("System's DNS");
            egui::ComboBox::from_id_salt("dns_combo").selected_text(shown).width(260.0).show_ui(&mut c, |ui| {
                for (k, n) in crate::netlock::DNS_CHOICES {
                    ui.selectable_value(&mut dns, k.to_string(), n);
                }
            });
        });
        // ---- Site rules ----
        let mut open_rules = true;
        ui.add_space(10.0);
        card(ui, "Site rules", None, &mut open_rules, |ui| site_rules_ui(ui));
        // ---- Torrents: sharing after the download ----
        let mut open_seed = true;
        let mut ratio = crate::model::ui_pref_str("seed_ratio", "0");
        let ratio_was = ratio.clone();
        ui.add_space(10.0);
        card(ui, "Torrents", None, &mut open_seed, |ui| {
            let mut c = field_row(ui, "seed_ratio", "Keep sharing until ratio", None, Some("After a torrent is complete, keep uploading to others until this many times its size went out (at most a day). 0 = stop sharing as soon as it is complete. Right-click a torrent → Choose torrent files… to download only some of its files."));
            input_box(&mut c, "seed_ratio_in", &mut ratio, 70.0, true, false, "0");
            ui.add_space(6.0);
            let mut ex = crate::model::ui_pref_str("torrent_exclude", "");
            let ex_was = ex.clone();
            let mut c = field_row(ui, "torrent_exclude", "Leave out files named", None, Some("When a torrent starts, its files with these names begin unticked. Commas between names; * stands for any text. Example: *.txt, *.nfo, *sample*"));
            input_box(&mut c, "torrent_exclude_in", &mut ex, 260.0, true, false, "*.txt, *.nfo, *sample*");
            if ex != ex_was {
                crate::model::ui_pref_set_str("torrent_exclude", ex.trim());
            }
            ui.add_space(6.0);
            let mut wd = crate::model::ui_pref_str("torrent_watch_dir", "");
            let wd_was = wd.clone();
            let mut c = field_row(ui, "torrent_watch_dir", "Watch a folder", None, Some("Every .torrent file put in this folder is added and started (then renamed \u{2026}.torrent.added). Empty = off."));
            let w = (c.available_width() - 44.0).max(60.0);
            input_box(&mut c, "torrent_watch_in", &mut wd, w, true, false, "Off");
            c.add_space(6.0);
            let pressed = icon_sq(&mut c, "\u{e2c7}", 28.0, 6.0).on_hover_text("Choose\u{2026}").clicked();
            let now = wd.clone();
            if let Some(f) = crate::platform::ask_path(c.ctx(), "torrent_watch", pressed, move || folder_dialog(&now, "Folder to watch").pick_folder()) {
                wd = f.to_string_lossy().to_string();
            }
            if wd != wd_was {
                crate::model::ui_pref_set_str("torrent_watch_dir", wd.trim());
            }
            hint(ui, "Each torrent's own trackers, peers and sharing: right-click it \u{2192} Choose torrent files\u{2026} \u{2192} Options.");
        });
        if ratio != ratio_was && ratio.trim().parse::<f64>().is_ok_and(|v| (0.0..=100.0).contains(&v)) {
            crate::model::ui_pref_set_str("seed_ratio", ratio.trim());
        }
        // ---- Debrid account ----
        let mut open_debrid = true;
        let mut svc = crate::model::ui_pref_str("debrid_service", "");
        let mut key = crate::model::ui_pref_str("debrid_key", "");
        let (svc_was, key_was) = (svc.clone(), key.clone());
        ui.add_space(10.0);
        card(ui, "Debrid account", None, &mut open_debrid, |ui| {
            let mut c = field_row(ui, "debrid_service", "Service", None, Some("Links from file hosts (Rapidgator, 1fichier, Nitroflare, Turbobit, Katfile, Mega…) download through your account there, at full speed. Other links are not touched."));
            let shown = crate::debrid::SERVICES.iter().find(|(k, _)| *k == svc).map(|(_, n)| *n).unwrap_or("None");
            egui::ComboBox::from_id_salt("debrid_combo").selected_text(shown).width(200.0).show_ui(&mut c, |ui| {
                for (k, n) in crate::debrid::SERVICES {
                    ui.selectable_value(&mut svc, k.to_string(), n);
                }
            });
            if !svc.is_empty() {
                ui.add_space(6.0);
                let mega = svc == "megadebrid";
                let mut c = field_row(
                    ui,
                    "debrid_key",
                    if mega { "Account" } else { "API key" },
                    None,
                    Some(if mega {
                        "Mega-Debrid has no API key: your login and password as login:password. Kept in the settings file on this computer."
                    } else {
                        "From the service's account page (Real-Debrid: real-debrid.com/apitoken, TorBox: torbox.app/settings). Kept in the settings file on this computer."
                    }),
                );
                let w = c.available_width().min(320.0);
                input_box(&mut c, "debrid_key_in", &mut key, w, false, false, if mega { "login:password" } else { "your API key" });
                if !mega {
                    ui.add_space(6.0);
                    let mut tor = crate::model::ui_pref_bool("debrid_torrents", false);
                    if switch_row(
                        ui,
                        "debrid_torrents",
                        &mut tor,
                        "Torrents through debrid",
                        "Magnet links and .torrent files are fetched by the service, then come down as plain files at full speed (no peers, nothing shared from this computer). A torrent of several files becomes one download per file, in a folder named after it.",
                    ) {
                        crate::model::ui_pref_set_bool("debrid_torrents", tor);
                    }
                }
            }
        });
        if svc != svc_was {
            crate::model::ui_pref_set_str("debrid_service", &svc);
        }
        if key != key_was {
            crate::model::ui_pref_set_str("debrid_key", key.trim());
        }
        // Applies at once, like the other switches here.
        if adapter != adapter_was {
            crate::model::ui_pref_set_str("net_adapter", &adapter);
        }
        if dns != dns_was {
            crate::model::ui_pref_set_str("dns_mode", &dns);
        }
        ui.add_space(10.0);
        let s = &mut self.s;
        let mut open = true;
        card(ui, "From the browser", None, &mut open, |ui| {
            switch_row(
                ui,
                "proxy_from_browser",
                &mut s.proxy_from_browser,
                "Use the browser's proxy for downloads caught from it",
                "A download handed over by the extension goes out the same way the browser reached the site (when \"Use system settings\" is chosen below).",
            );
        });
        let mut open = true;
        card(ui, "Certificates", None, &mut open, |ui| {
            let mut ic = crate::engine::ignore_cert_errors();
            if switch_row(
                ui,
                "ignore_cert_errors",
                &mut ic,
                "Ignore SSL certificate errors",
                "Download even when a server's certificate is expired, self-signed or for another name (some file hosts' download servers). Risky: a forged server is not noticed either. Use it only for sites you trust, and turn it off again.",
            ) {
                crate::model::ui_pref_set_bool("ignore_cert_errors", ic);
            }
        });
        let mut open = true;
        card(ui, "Connection", None, &mut open, |ui| {
            let modes: [(&str, &str, &str); 4] = [
                ("none", "No proxy", if cfg!(windows) { "Connect directly, even when Windows has a proxy set." } else { "Connect directly, even when the system has a proxy set." }),
                ("system", "Use system settings", if cfg!(windows) { "Whatever Windows' proxy settings say, including its automatic script." } else { "Whatever the system's proxy settings say." }),
                ("pac", "Use automatic configuration script", "A PAC script picks the proxy for each site."),
                ("manual", "Manual proxy / socks configuration", "One HTTP or SOCKS5 proxy for every download."),
            ];
            for (key, title, sub) in modes {
                let (picked, _) = loc_option(ui, s.proxy_mode == key, title, None, sub, false, None);
                if picked {
                    s.proxy_mode = key.to_string();
                }
                ui.add_space(4.0);
            }
            if s.proxy_mode == "pac" {
                ui.add_space(4.0);
                let mut c = field_row(ui, "proxy_pac", "Script address", None, Some(if cfg!(windows) { "The PAC file's URL, e.g. http://intranet/proxy.pac" } else { "PAC scripts run through Windows; on this system such downloads go direct." }));
                let w = c.available_width();
                input_box(&mut c, "proxy_pac_in", &mut s.proxy_pac, w, true, false, "http://host/proxy.pac");
            }
            if s.proxy_mode == "manual" {
                ui.add_space(6.0);
                sec_head(ui, "Proxy type");
                let mut kind = if s.proxy_kind == "socks5" { "SOCKS5".to_string() } else { "HTTP".to_string() };
                if segmented(ui, "proxy_kind", &["HTTP", "SOCKS5"], &mut kind) {
                    s.proxy_kind = if kind == "SOCKS5" { "socks5".into() } else { "http".into() };
                }
                ui.add_space(8.0);
                let mut c = field_row(ui, "proxy_host", "Server address", None, None);
                let w = (c.available_width() - 96.0).max(80.0);
                input_box(&mut c, "proxy_host_in", &mut s.proxy_host, w, true, false, "proxy.example.com");
                c.add_space(6.0);
                input_box(&mut c, "proxy_port_in", &mut s.proxy_port, 90.0, true, true, if s.proxy_kind == "socks5" { "1080" } else { "8080" });
                let mut c = field_row(ui, "proxy_user", "User name", None, Some("Only when the proxy asks for a login."));
                let w = c.available_width();
                input_box(&mut c, "proxy_user_in", &mut s.proxy_user, w, true, false, "optional");
                let mut c = field_row(ui, "proxy_pass", "Password", None, None);
                let w = c.available_width();
                c.add(egui::TextEdit::singleline(&mut s.proxy_pass).password(true).desired_width(w).hint_text("optional"));
                ui.add_space(6.0);
                if s.proxy_kind == "http" {
                    sec_head(ui, "Use this proxy for");
                    ui.horizontal(|ui| {
                        checkbox(ui, &mut s.proxy_http, "http", 14.0, 11.5, false);
                        ui.add_space(14.0);
                        checkbox(ui, &mut s.proxy_https, "https", 14.0, 11.5, false);
                    });
                    ui.add_space(4.0);
                }
                if button(ui, "Get system proxy", false).clicked() {
                    let (proxy, pac) = crate::sysproxy::system_settings();
                    if let Some(list) = proxy {
                        // "host:port" or "http=a:80;https=b:443": take the https one, else the first.
                        let pick = list
                            .split(';')
                            .map(str::trim)
                            .find(|x| x.starts_with("https="))
                            .or_else(|| list.split(';').map(str::trim).next())
                            .unwrap_or("")
                            .rsplit('=')
                            .next()
                            .unwrap_or("")
                            .to_string();
                        if s.proxy_kind == "socks5" { fill_manual(s, &format!("socks5://{pick}")); } else { fill_manual(s, &pick); }
                    } else if let Some(pac) = pac {
                        s.proxy_mode = "pac".into();
                        s.proxy_pac = pac;
                    }
                }
            }
            ui.add_space(4.0);
            hint(ui, "FTP downloads always use passive (PASV) mode and connect directly.");
        });
    }

    // ---------- Sounds ----------
    fn pane_sounds(&mut self, ui: &mut Ui) {
        h2(ui, "Sounds");
        hint(ui, "A sound for each event. Leave the file empty for the system's own sound; a .wav file plays instead.");
        ui.add_space(10.0);
        let mut open = true;
        let evs = &mut self.s.sounds_ev;
        card(ui, "Events", None, &mut open, |ui| {
            // One row per event, as IDM lays it out: on/off with the event's
            // name, the sound file, then Browse and Play.
            // Every row shares one grid: a fixed label column, then the file
            // box and the two buttons, sized from the card's width (gaps
            // included) so all rows line up and none runs past the edge.
            const LABEL_W: f32 = 200.0;
            const GAP: f32 = 6.0;
            const BTN: f32 = 28.0;
            let row_w = ui.available_width();
            let w = (row_w - LABEL_W - 2.0 * BTN - 3.0 * GAP - 2.0).max(60.0);
            for (key, on, file) in evs.iter_mut() {
                let label = SOUND_EVENTS.iter().find(|e| e.0 == *key).map(|e| e.1).unwrap_or(key);
                ui.horizontal(|c| {
                    c.spacing_mut().item_spacing = Vec2::new(GAP, 0.0);
                    c.allocate_ui_with_layout(
                        Vec2::new(LABEL_W, 28.0),
                        egui::Layout::left_to_right(egui::Align::Center),
                        |c| {
                            c.set_min_width(LABEL_W);
                            c.set_max_width(LABEL_W);
                            checkbox(c, on, label, 14.0, 11.5, false);
                        },
                    );
                    input_box(c, &format!("snd_in_{key}"), file, w, true, false, "system sound");
                    if icon_sq(c, "\u{e2c7}", 28.0, 6.0).on_hover_text("Browse…").clicked() {
                        if let Some(p) = rfd::FileDialog::new().add_filter("Sound", &["wav"]).pick_file() {
                            *file = p.to_string_lossy().to_string();
                        }
                    }
                    if icon_sq(c, "\u{e037}", 28.0, 6.0).on_hover_text("Play").clicked() {
                        crate::platform::play_sound_file(key, file);
                    }
                });
                ui.add_space(6.0);
            }
        });
    }

    fn pane_rules(&mut self, ui: &mut Ui) {
        self.rules_section(ui);
        // ---- site logins (IDM "Site logins") ----
        ui.add_space(18.0);
        self.logins_section(ui);
    }

    /// Rename template and type → folder rules.
    fn rules_section(&mut self, ui: &mut Ui) {
        let t = tok();
        h2(ui, "Categories & Rules");
        lbl(ui, "Rename template:");
        ui.add_space(5.0);
        field(ui, &mut self.s.rename_template, None, "{name}");
        ui.add_space(4.0);
        hint(ui, "Tokens: {name} {ext} {date} {host}");
        ui.add_space(2.0);
        hint(
            ui,
            &format!(
                "Preview: {}",
                crate::model::apply_rename_template(
                    &self.s.rename_template,
                    "My Video.mp4",
                    "https://cdn.example/v"
                )
            ),
        );
        ui.add_space(14.0);

        lbl(ui, "Type → folder rules (first match wins, max 8):");
        ui.add_space(8.0);

        let avail = ui.available_width();
        let input_w = (avail - 230.0).max(80.0);
        let mut up: Option<usize> = None;
        let mut down: Option<usize> = None;
        let mut del: Option<usize> = None;
        for i in 0..self.s.folder_rules.len().min(8) {
            let rule = &mut self.s.folder_rules[i];
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                field(ui, &mut rule.exts, Some(input_w), "mp4,mkv");
                txt(ui, "→", reg(11.0), t.muted);
                field(ui, &mut rule.folder, Some(88.0), "Video");
                if rule_btn(ui, "\u{e5d8}", false).clicked() {
                    up = Some(i);
                }
                if rule_btn(ui, "\u{e5db}", false).clicked() {
                    down = Some(i);
                }
                if rule_btn(ui, "\u{e5cd}", true).clicked() {
                    del = Some(i);
                }
            });
            ui.add_space(8.0);
        }
        if let Some(i) = del {
            self.s.folder_rules.remove(i);
        }
        if let Some(i) = up {
            if i > 0 {
                self.s.folder_rules.swap(i - 1, i);
            }
        }
        if let Some(i) = down {
            if i + 1 < self.s.folder_rules.len() {
                self.s.folder_rules.swap(i, i + 1);
            }
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            if button(ui, "Add rule", false).clicked() && self.s.folder_rules.len() < 8 {
                self.s.folder_rules.push(FolderRule {
                    exts: String::new(),
                    folder: String::new(),
                });
            }
            if button(ui, "Reset defaults", false).clicked() {
                self.s.folder_rules = default_folder_rules();
            }
        });

    }

    /// Saved site logins (IDM's "Site Logins").
    fn logins_section(&mut self, ui: &mut Ui) {
        let phone = on_phone();
        if phone {
            wrapped(ui, "Site logins (used automatically for that site and its subdomains):", reg(12.0), tok().text2);
        } else {
            lbl(ui, "Site logins (used automatically for that site and its subdomains):");
        }
        ui.add_space(8.0);
        let avail = ui.available_width();
        let w = ((avail - 60.0) / 3.0).max(70.0);
        let mut del: Option<usize> = None;
        for i in 0..self.s.logins.len() {
            let l = &mut self.s.logins[i];
            if phone {
                // Three boxes do not fit across a phone: the site, then its
                // name and password under it.
                let half = ((avail - 32.0) / 2.0).max(70.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    field(ui, &mut l.host, Some((avail - 60.0).max(100.0)), "example.com");
                    if rule_btn(ui, "\u{e5cd}", true).clicked() {
                        del = Some(i);
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    field(ui, &mut l.user, Some(half), "user name");
                    ui.add(egui::TextEdit::singleline(&mut l.pass).password(true).desired_width(half).hint_text("password"));
                });
                ui.add_space(12.0);
                continue;
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                field(ui, &mut l.host, Some(w), "example.com");
                field(ui, &mut l.user, Some(w), "user name");
                ui.add(egui::TextEdit::singleline(&mut l.pass).password(true).desired_width(w).hint_text("password"));
                if rule_btn(ui, "\u{e5cd}", true).clicked() {
                    del = Some(i);
                }
            });
            ui.add_space(8.0);
        }
        if let Some(i) = del {
            self.s.logins.remove(i);
        }
        if button(ui, "Add login", false).clicked() {
            self.s.logins.push(crate::model::SiteLogin::default());
        }
        ui.add_space(4.0);
        hint(ui, if cfg!(windows) {
            "Passwords are encrypted for your Windows account (DPAPI)."
        } else {
            "Passwords are stored in a file only your account can read."
        });
    }

    // ---------- Updates ----------
    fn pane_updates(&mut self, ui: &mut Ui) {
        let t = tok();
        h2(ui, "Updates");
        hint(ui, "Download Craft itself, and the helpers it keeps for you.");
        ui.add_space(10.0);

        // The update itself lives here (issue #10), driven through the main
        // window as the About window does: it checks, installs, restarts.
        let state = crate::about::read_state();
        let release = crate::about::read_release();
        let mut open_updates = self.open_updates;
        let mut check = self.s.update_check_on;
        let mut auto = crate::model::ui_pref_bool("update_auto", true);
        let auto_was = auto;
        let mut action: Option<&'static str> = None;
        card(ui, "Download Craft", Some(&format!("v{}", crate::model::APP_VERSION)), &mut open_updates, |ui| {
            let next = if release.tag.is_empty() { "a new version".to_string() } else { format!("version {}", release.tag) };
            let (line, col) = match state.phase.as_str() {
                "checking" => ("Checking GitHub for a newer release…".to_string(), t.muted),
                "available" => (format!("Download Craft {next} is available."), t.accent),
                "installing" => (
                    if state.status.is_empty() { format!("Installing {next}…") } else { state.status.clone() },
                    t.accent,
                ),
                "ready" => (
                    if state.running > 0 {
                        format!("{next} is installed; {} download(s) still running. Restart now, or it restarts by itself when they finish.", state.running)
                    } else {
                        format!("{next} is installed. Restart to use it.")
                    },
                    t.text,
                ),
                "failed" => (if state.status.is_empty() { "The last check failed.".to_string() } else { state.status.clone() }, t.muted),
                _ => (
                    if release.newer || release.tag.is_empty() {
                        "Not checked yet in this session.".to_string()
                    } else {
                        format!("You have the newest version ({}).", crate::model::APP_VERSION)
                    },
                    t.muted,
                ),
            };
            wrapped(ui, &line, reg(11.0), col);
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                match state.phase.as_str() {
                    "available" => {
                        if button(ui, "Update now", true).clicked() {
                            action = Some("self_update");
                        }
                    }
                    "ready" => {
                        if button(ui, "Restart to update", true).clicked() {
                            action = Some("restart_update");
                        }
                    }
                    "installing" | "checking" => {}
                    _ => {
                        if button(ui, "Check now", false).clicked() {
                            action = Some("check_update");
                        }
                    }
                }
                if !release.url.is_empty() && button(ui, "Release notes", false).clicked() {
                    crate::platform::open_url(&release.url);
                }
            });
            ui.add_space(8.0);
            switch_row(
                ui,
                "update_check_on",
                &mut check,
                "Check for updates",
                "At launch and every six hours while the app runs.",
            );
            ui.add_space(6.0);
            switch_row(
                ui,
                "update_auto",
                &mut auto,
                "Update automatically",
                "Installs new versions in the background; restarts when no download is running.",
            );
        });
        if let Some(a) = action {
            crate::about::send(a);
        }
        if auto != auto_was {
            crate::model::ui_pref_set_bool("update_auto", auto);
        }
        if matches!(state.phase.as_str(), "checking" | "installing") || action.is_some() {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(400));
        }
        self.open_updates = open_updates;
        self.s.update_check_on = check;

        // A version somebody liked better: put it back.
        let mut open_older = self.open_older;
        if open_older && self.older.is_none() && self.older_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.older_rx = Some(rx);
            crate::threads::go(move || {
                let res = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|rt| rt.block_on(crate::selfupdate::older_versions()).map_err(|e| format!("{e:#}")));
                let _ = tx.send(res);
            });
        }
        if let Some(rx) = &self.older_rx {
            match rx.try_recv() {
                Ok(r) => {
                    self.older = Some(r);
                    self.older_rx = None;
                }
                Err(_) => ui.ctx().request_repaint_after(std::time::Duration::from_millis(200)),
            }
        }
        let busy = matches!(state.phase.as_str(), "checking" | "installing" | "ready");
        let mut ask = std::mem::take(&mut self.older_ask);
        let mut again = false;
        card(ui, "Older versions", None, &mut open_older, |ui| match &self.older {
            None => {
                wrapped(ui, "Asking GitHub for the earlier versions…", reg(11.0), t.muted);
            }
            Some(Err(e)) => {
                wrapped(ui, format!("The list did not arrive: {e}"), reg(11.0), t.muted);
                again = button(ui, "Try again", false).clicked();
            }
            Some(Ok(list)) => {
                wrapped(ui, "Go back when a new version gives you trouble. Your downloads and settings stay. Automatic updates are turned off.", reg(9.5), t.muted);
                for (tag, date) in list {
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if ask == *tag {
                            if button(ui, &format!("Install {tag}"), true).clicked() {
                                crate::model::send_app_cmd(serde_json::json!({ "action": "go_back", "tag": tag }));
                                ask.clear();
                            }
                            if button(ui, "Cancel", false).clicked() {
                                ask.clear();
                            }
                        } else if button(ui, "Go back", false).clicked() && !busy {
                            ask = tag.clone();
                        }
                        ui.label(egui::RichText::new(format!("{}  ·  {date}", tag.trim_start_matches('v'))).font(reg(11.0)).color(t.text));
                    });
                }
            }
        });
        if again {
            self.older = None;
        }
        self.older_ask = ask;
        self.open_older = open_older;

        let mut open_version = self.open_version;
        let mut go_plugins = false;
        card(ui, "Helpers", None, &mut open_version, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 6.0);
            wrapped(
                ui,
                "yt-dlp and ffmpeg are checked against their latest releases whenever Plugins opens; the copies this app keeps are updated in place, your own copies are only reported.",
                reg(9.5),
                t.muted,
            );
            ui.add_space(2.0);
            if btn_icon(ui, "\u{e9b0}", "Open Plugins", false).clicked() {
                go_plugins = true;
            }
        });
        self.open_version = open_version;
        if go_plugins {
            self.pane = PANE_YTDLP;
        }
    }
}

#[cfg(test)]
mod phone_tests {
    use super::*;

    /// Issue #66: a tap on a box low on the page brings the keyboard, which
    /// takes half of the screen. The box must still be in sight.
    #[test]
    fn the_box_typed_in_stays_above_the_keyboard() {
        AS_PHONE.with(|c| c.set(true));
        PHONE_LIST.store(false, std::sync::atomic::Ordering::Relaxed);
        let ctx = egui::Context::default();
        crate::fonts::install_in(&ctx, false);
        let rules = *PHONE_PANES.iter().find(|p| ![0, PANE_LAYOUT, 3, 6, PANE_REMOTE, PANE_YTDLP, PANE_ABOUT].contains(p)).unwrap();
        let mut app = build_app(rules);
        let mut time = 0.0;
        let mut frame = |app: &mut SettingsApp, tall: f32, events: Vec<egui::Event>| {
            time += 0.016;
            let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(321.0, tall));
            ctx.run(egui::RawInput { screen_rect: Some(screen), time: Some(time), events, ..Default::default() }, |ctx| app.phone_frame(ctx))
        };
        let mut full = frame(&mut app, 640.0, vec![]);
        for _ in 0..3 {
            full = frame(&mut app, 640.0, vec![]);
        }
        let apps = full.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Apps" => Some(s.shape.visual_bounding_rect().center()),
            _ => None,
        });
        let at = apps.expect("the Apps rule is on the page");
        assert!(at.y > 330.0 && at.y < 640.0, "low on the page: {at}");
        for pressed in [true, false] {
            let press = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
            full = frame(&mut app, 640.0, vec![egui::Event::PointerMoved(at), press]);
        }
        assert!(full.platform_output.ime.is_some(), "the box has the focus");
        for _ in 0..60 {
            full = frame(&mut app, 330.0, vec![]);
        }
        AS_PHONE.with(|c| c.set(false));
        let ime = full.platform_output.ime.expect("still in sight, so it still asks for the keyboard");
        assert!(ime.rect.bottom() < 330.0, "{:?}", ime.rect);
    }

    /// Every page the phone shows, every card open, on a small phone (360 dp
    /// at the app's 1.12 zoom): nothing stands past the right edge. One wide
    /// row in Storage pushed all its boxes out of the screen.
    #[test]
    fn phone_pages_stay_inside_the_screen() {
        const W: f32 = 321.0;
        AS_PHONE.with(|c| c.set(true));
        let ctx = egui::Context::default();
        crate::fonts::install_in(&ctx, false);
        let mut out = Vec::new();
        for (pane, proxy) in PHONE_PANES.iter().map(|p| (*p, "manual")).chain([(6, "pac")]) {
            let mut app = build_app(pane);
            (app.open_storage, app.open_perf, app.open_network, app.open_complete, app.open_windows) = (true, true, true, true, true);
            app.font_link_open = true;
            app.s.speed_windows_on = true;
            app.s.speed_windows = vec![SpeedWindow { start: "02:00".into(), end: "06:00".into(), limit_kbps: 100 }];
            app.s.logins = vec![crate::model::SiteLogin::default()];
            app.s.proxy_mode = proxy.into();
            app.s.proxy_kind = "http".into();
            PHONE_LIST.store(false, std::sync::atomic::Ordering::Relaxed);
            for frame in 0..3 {
                let screen = Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(W, 9000.0));
                let raw = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
                let full = ctx.run(raw, |ctx| app.phone_frame(ctx));
                if frame < 2 {
                    continue;
                }
                assert!(full.shapes.len() > 5, "page {pane} drew nothing");
                for s in full.shapes {
                    let mut r = s.shape.visual_bounding_rect();
                    if !r.is_finite() || r.width() <= 0.0 || r.width() > 5000.0 {
                        continue;
                    }
                    // Text cut off inside its own box is fine.
                    if s.clip_rect.right() < W - 14.0 {
                        r = r.intersect(s.clip_rect);
                    }
                    let whole = r.left() <= 1.0 && r.right() >= W - 1.0;
                    if r.right() > W - 8.0 && !whole {
                        let what = if let egui::Shape::Text(t) = &s.shape { t.galley.text().to_string() } else { "a box".into() };
                        out.push(format!("page {pane}: {what:?} at y {:.0} ends at {:.0}", r.top(), r.right()));
                    }
                }
            }
        }
        AS_PHONE.with(|c| c.set(false));
        assert!(out.is_empty(), "{} past {W}:\n{}", out.len(), out.join("\n"));
    }
}

#[cfg(test)]
mod find_tests {
    use super::find_score;

    #[test]
    fn finds_short_and_partial_words() {
        let f = |q: &str, text: &str| find_score(q, "Download Engine", "Storage", text, "");
        assert!(f("temp", "Temporary folder").is_some());
        assert!(f("te", "Temporary folder").is_some());
        assert!(f("fol", "Save folder").is_some());
        assert!(f("dark", "Theme").is_some(), "another word for it");
        assert!(f("connction", "Default connections").is_some(), "one letter off");
        assert!(f("save fold", "Save folder").is_some());
        assert!(f("zzz", "Save folder").is_none());
        assert!(f("sav", "Save folder") > f("sav", "Temporary folder"));
    }
}
