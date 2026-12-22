//! Android: the entry point of `libdownloadcraft.so`, which the Android
//! project's GameActivity (android/app) loads. The same app as the desktop,
//! in one window that fills the screen.
//!
//! Where things are kept:
//! - settings, the list and logs: the app's private storage
//!   (`/data/data/<package>/files`), through `DOWNLOAD_CRAFT_DATA`;
//! - downloads: `Download/Download Craft` on the phone's storage when the app
//!   may write there (Android 11+, or 8-10 with the storage permission),
//!   otherwise the app's own folder (`Android/data/<package>/files/Download`),
//!   through `DOWNLOAD_CRAFT_DOWNLOADS`.
//!
//! What only Android has (clipboard, notifications, pickers, the browser,
//! links shared with the app) goes through the Java side's `Platform.call`
//! (`call` below, android/rust/stubs/dcjni).
//!
//! In the background Android stops drawing the window, so `update` stops
//! running. A thread of ours (`background`) keeps the app going then: it
//! reads what came in (the browser's downloads, Share, notification
//! buttons), moves the downloads on (`droid_tick`: finished downloads, the
//! queue's next one, the scheduler) and keeps the notification current.
//! The window and that thread share the app behind one lock.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use winit::platform::android::activity::input::{TextInputState, TextSpan};
use winit::platform::android::activity::AndroidApp;

/// The activity, for what winit does not pass on (the soft keyboard's text).
static ANDROID_APP: OnceLock<AndroidApp> = OnceLock::new();
/// The app, shared by the window and the background thread.
static APP: OnceLock<Arc<Mutex<AppCell>>> = OnceLock::new();
/// egui's context, for repaints asked from the background thread.
static CTX: OnceLock<egui::Context> = OnceLock::new();
/// When the window last drew (ms since START).
static LAST_FRAME: AtomicU64 = AtomicU64::new(0);
static START: OnceLock<Instant> = OnceLock::new();

/// The app behind the lock. Only ever used under the Mutex, one thread at a
/// time, so moving it between the window's thread and ours is sound even
/// though some of its parts are not `Send` by type.
struct AppCell(crate::app::CraftApp);
unsafe impl Send for AppCell {}

fn now_ms() -> u64 {
    START.get_or_init(Instant::now).elapsed().as_millis() as u64
}

fn app_lock() -> Option<std::sync::MutexGuard<'static, AppCell>> {
    APP.get().map(|a| a.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Ask the Java side (`Platform.call(name, args)`); `None` = no, or not possible.
pub fn call(name: &str, args: &[&str]) -> Option<String> {
    dcjni::call(name, args)
}

/// Open a file with the app Android picks for its type.
pub fn open_file(path: &std::path::Path) -> bool {
    call("open_file", &[&path.to_string_lossy()]).is_some()
}

/// Android's share sheet for a file.
pub fn share_file(path: &std::path::Path) -> bool {
    call("share_file", &[&path.to_string_lossy()]).is_some()
}

/// A folder in the phone's file manager.
pub fn open_folder(path: &std::path::Path) -> bool {
    call("open_folder", &[&path.to_string_lossy()]).is_some()
}

/// The built-in browser (at `url`, or where it was).
pub fn open_browser(url: &str) {
    let _ = call("browser", &[url]);
}

/// Free and total bytes where `path` is.
pub fn free_space(path: &std::path::Path) -> Option<(u64, u64)> {
    let s = call("free_space", &[&path.to_string_lossy()])?;
    let (a, b) = s.split_once('/')?;
    Some((a.parse().ok()?, b.parse().ok()?))
}

/// "wifi", "mobile", "ethernet", "other" or "none", with ",metered".
pub fn network() -> String {
    call("network", &[]).unwrap_or_default()
}

/// A video's picture and sound joined with Android's own muxer (no FFmpeg
/// on the phone): MP4 for H.264/AV1 + AAC, WebM for VP9 + Opus.
pub fn mux(video: &std::path::Path, audio: Option<&std::path::Path>, out: &std::path::Path) -> anyhow::Result<()> {
    let a = audio.map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    match call("mux", &[&video.to_string_lossy(), &a, &out.to_string_lossy()]) {
        Some(r) if r.is_empty() => Ok(()),
        Some(r) => Err(anyhow::anyhow!("joining the video and sound failed: {}", r.trim_start_matches("error: "))),
        None => Err(anyhow::anyhow!("joining the video and sound failed")),
    }
}

/// The sound of `src` as an MP3 at `out`, without FFmpeg: Android's own
/// decoder makes raw PCM (`to_pcm` in Platform.java), LAME encodes it at
/// VBR V2 like the desktop. `progress` gets 0-99 as it goes.
#[cfg(target_arch = "x86_64")]
pub fn to_mp3(_src: &std::path::Path, _out: &std::path::Path, _progress: &dyn Fn(u32)) -> anyhow::Result<()> {
    anyhow::bail!("MP3 is not in the emulator build: pick M4A")
}

#[cfg(not(target_arch = "x86_64"))]
pub fn to_mp3(src: &std::path::Path, out: &std::path::Path, progress: &dyn Fn(u32)) -> anyhow::Result<()> {
    use mp3lame_encoder::{Builder, FlushNoGap, InterleavedPcm, MonoPcm, Quality, VbrMode};
    use std::io::{Read, Write};
    let pcm = out.with_extension("pcm");
    let facts = call("to_pcm", &[&src.to_string_lossy(), &pcm.to_string_lossy()]).unwrap_or_else(|| "error: the decoder did not answer".into());
    if let Some(e) = facts.strip_prefix("error: ") {
        anyhow::bail!("reading the sound failed: {e}");
    }
    let mut it = facts.split_whitespace().map(|v| v.parse::<u64>().unwrap_or(0));
    let (rate, ch) = (it.next().unwrap_or(44100) as u32, it.next().unwrap_or(2).clamp(1, 2) as u8);
    let result = (|| -> anyhow::Result<()> {
        let mut b = Builder::new().ok_or_else(|| anyhow::anyhow!("LAME would not start"))?;
        b.set_num_channels(ch).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        b.set_sample_rate(rate).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        b.set_vbr_mode(VbrMode::Mtrh).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        b.set_vbr_quality(Quality::NearBest).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        b.set_quality(Quality::NearBest).map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let mut enc = b.build().map_err(|e| anyhow::anyhow!("LAME: {e:?}"))?;
        let total = std::fs::metadata(&pcm)?.len().max(1);
        let mut input = std::io::BufReader::new(std::fs::File::open(&pcm)?);
        let mut output = std::io::BufWriter::new(std::fs::File::create(out)?);
        let mut raw = vec![0u8; 1 << 20];
        let mut mp3 = Vec::with_capacity(1 << 20);
        let (mut done, mut shown) = (0u64, u32::MAX);
        loop {
            // Whole frames only (2 bytes a sample, `ch` samples a frame).
            let mut n = 0;
            while n < raw.len() {
                let k = input.read(&mut raw[n..])?;
                if k == 0 {
                    break;
                }
                n += k;
            }
            let n = n - n % (2 * ch as usize);
            if n == 0 {
                break;
            }
            let samples: Vec<i16> = raw[..n].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]])).collect();
            mp3.clear();
            mp3.reserve(mp3lame_encoder::max_required_buffer_size(samples.len()));
            if ch == 1 {
                enc.encode_to_vec(MonoPcm(&samples), &mut mp3)
            } else {
                enc.encode_to_vec(InterleavedPcm(&samples), &mut mp3)
            }
            .map_err(|e| anyhow::anyhow!("LAME: {e:?}"))?;
            output.write_all(&mp3)?;
            done += n as u64;
            let pct = (done * 100 / total).min(99) as u32;
            if pct != shown {
                shown = pct;
                progress(pct);
            }
        }
        mp3.clear();
        mp3.reserve(7200);
        enc.flush_to_vec::<FlushNoGap>(&mut mp3).map_err(|e| anyhow::anyhow!("LAME: {e:?}"))?;
        output.write_all(&mp3)?;
        output.flush()?;
        Ok(())
    })();
    let _ = std::fs::remove_file(&pcm);
    if result.is_err() {
        let _ = std::fs::remove_file(out);
    }
    result
}

/// The sound of `src` as a plain AAC file at `out` (copied when it is AAC,
/// else encoded by Android's AAC encoder).
pub fn to_aac(src: &std::path::Path, out: &std::path::Path) -> anyhow::Result<()> {
    match call("to_aac", &[&src.to_string_lossy(), &out.to_string_lossy()]) {
        Some(r) if r.is_empty() => Ok(()),
        Some(r) => Err(anyhow::anyhow!("making the AAC failed: {}", r.trim_start_matches("error: "))),
        None => Err(anyhow::anyhow!("making the AAC failed")),
    }
}

/// Runs a JavaScript program (YouTube's player challenge) in the system's
/// WebView engine and returns what it logged with `console.log`.
pub fn run_js(program: &str) -> anyhow::Result<String> {
    match call("run_js", &[program]) {
        Some(r) if r.starts_with("error: ") => Err(anyhow::anyhow!("the challenge solver stopped: {}", &r[7..])),
        Some(r) => Ok(r),
        None => Err(anyhow::anyhow!("the challenge solver would not start (WebView)")),
    }
}

#[no_mangle]
fn android_main(app: AndroidApp) {
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Info)
            .with_tag("DownloadCraft"),
    );
    // A panic's message in logcat, not only "process ended".
    std::panic::set_hook(Box::new(|info| {
        log::error!("panic: {info}");
    }));
    START.get_or_init(Instant::now);

    if let Some(data) = app.internal_data_path() {
        std::env::set_var("DOWNLOAD_CRAFT_DATA", &data);
        // Tools and their caches go there too.
        std::env::set_var("HOME", &data);
    }
    // Notifications (Android 13+) and, on Android 8-10, the storage.
    let _ = call("ask_permissions", &[]);
    let public = call("downloads_dir", &[]).filter(|d| !d.is_empty());
    match public {
        Some(d) => std::env::set_var("DOWNLOAD_CRAFT_DOWNLOADS", d),
        None => {
            if let Some(ext) = app.external_data_path() {
                let downloads = ext.join("Download");
                let _ = std::fs::create_dir_all(&downloads);
                std::env::set_var("DOWNLOAD_CRAFT_DOWNLOADS", &downloads);
            }
        }
    }
    log::info!("Download Craft {} starting", crate::model::APP_VERSION);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );

    let _ = ANDROID_APP.set(app.clone());
    let options = eframe::NativeOptions {
        android_app: Some(app),
        ..Default::default()
    };
    let result = eframe::run_native(
        crate::model::APP_NAME,
        options,
        Box::new(move |cc| {
            crate::app::setup_fonts(cc);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            let _ = CTX.set(cc.egui_ctx.clone());
            // A second start of the window (Android made the screen again)
            // keeps the app that is already running.
            let shared = APP
                .get_or_init(|| Arc::new(Mutex::new(AppCell(crate::app::CraftApp::new(rt)))))
                .clone();
            static BG: std::sync::Once = std::sync::Once::new();
            BG.call_once(|| {
                let _ = std::thread::Builder::new().name("background".into()).spawn(background);
            });
            Ok(Box::new(Root { app: shared, kb: Keyboard::default() }))
        }),
    );
    if let Err(e) = result {
        log::error!("the window could not start: {e}");
    }
}

/// The background thread: what came in, the downloads moving on while the
/// window is not drawn, and the notification.
fn background() {
    let mut last_tick = Instant::now();
    let mut last_notice = Instant::now() - Duration::from_secs(5);
    let mut notice_sig = String::new();
    loop {
        std::thread::sleep(Duration::from_millis(400));
        let incoming = call("take_incoming", &[]);
        let idle = now_ms().saturating_sub(LAST_FRAME.load(Ordering::Relaxed)) > 1500;
        let Some(mut g) = app_lock() else { continue };
        if let Some(lines) = incoming {
            for line in lines.lines() {
                g.0.droid_incoming(line);
            }
            if let Some(ctx) = CTX.get() {
                ctx.request_repaint();
            }
        }
        if idle && last_tick.elapsed() >= Duration::from_millis(900) {
            last_tick = Instant::now();
            if let Some(ctx) = CTX.get() {
                g.0.droid_tick(ctx);
            }
        }
        if last_notice.elapsed() < Duration::from_millis(950) {
            continue;
        }
        last_notice = Instant::now();
        let notice = g.0.droid_notice();
        let done = g.0.droid_finished();
        drop(g);
        let sig = format!("{notice:?}");
        if sig != notice_sig {
            notice_sig = sig;
            let (count, title, text, pct, lines) = notice;
            let _ = call("transfers", &[&count.to_string(), &title, &text, &pct.to_string(), &lines]);
        }
        for (id, name, path) in done {
            let _ = call("finished", &[&id.to_string(), &name, &path]);
        }
    }
}

// Windows that are their own program on the desktop (Settings...) are
// screens here: one at a time, drawn instead of the list until closed.
thread_local! {
    static SCREEN: std::cell::RefCell<Option<Box<dyn eframe::App>>> = const { std::cell::RefCell::new(None) };
    static CLOSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Show `screen` over the list (it replaces one already open).
/// A screen used Android's Back itself (Settings going from a page back to
/// its list): the screen stays open this frame.
static BACK_USED: AtomicBool = AtomicBool::new(false);

pub fn back_used() {
    BACK_USED.store(true, Ordering::Relaxed);
}

pub fn open_screen(screen: Box<dyn eframe::App>) {
    SCREEN.with(|s| *s.borrow_mut() = Some(screen));
}

/// Close the open screen at the end of this frame (back to the list).
pub fn close_screen() {
    CLOSE.with(|c| c.set(true));
}

/// A screen is open over the list.
pub fn screen_open() -> bool {
    SCREEN.with(|s| s.borrow().is_some())
}

struct Root {
    app: Arc<Mutex<AppCell>>,
    kb: Keyboard,
}

/// The soft keyboard and the text box egui has in focus, kept in step.
///
/// winit 0.30 drops GameActivity's text events, so the keyboard's text is
/// read each frame and handed to egui as key presses and text: the cursor
/// moved with arrows to where the keyboard edited, Backspace for what it
/// removed, then what it typed. The other way round, the box's own text and
/// cursor (a tap in the middle of the text, a Paste button) are given to the
/// keyboard, so it edits where the cursor really is.
#[derive(Default)]
struct Keyboard {
    /// A text box had the keyboard last frame.
    typing: bool,
    /// The text and cursor (chars) both sides agreed on last.
    text: String,
    cursor: usize,
    /// What egui's box said last frame (text, cursor), when it told.
    field: Option<(String, usize)>,
}

/// UTF-16 index (Java's) to a char index in `s`.
fn utf16_to_char(s: &str, idx: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.chars().enumerate() {
        if units >= idx {
            return i;
        }
        units += c.len_utf16();
    }
    s.chars().count()
}

fn char_to_utf16(s: &str, idx: usize) -> usize {
    s.chars().take(idx).map(char::len_utf16).sum()
}

/// What turns `old` into `new`: (where the change starts, how many chars it
/// removes there, what it puts in), all in chars.
fn text_edit(old: &str, new: &str) -> (usize, usize, String) {
    let o: Vec<char> = old.chars().collect();
    let n: Vec<char> = new.chars().collect();
    let mut p = 0;
    while p < o.len() && p < n.len() && o[p] == n[p] {
        p += 1;
    }
    let mut s = 0;
    while s < o.len() - p && s < n.len() - p && o[o.len() - 1 - s] == n[n.len() - 1 - s] {
        s += 1;
    }
    (p, o.len() - p - s, n[p..n.len() - s].iter().collect())
}

fn key(raw: &mut egui::RawInput, k: egui::Key, times: usize) {
    for _ in 0..times {
        for pressed in [true, false] {
            raw.events.push(egui::Event::Key { key: k, physical_key: None, pressed, repeat: false, modifiers: Default::default() });
        }
    }
}

impl Keyboard {
    fn give_keyboard(&mut self, app: &AndroidApp, text: String, cursor: usize) {
        let at = char_to_utf16(&text, cursor);
        app.set_text_input_state(TextInputState { text: text.clone(), selection: TextSpan { start: at, end: at }, compose_region: None });
        self.text = text;
        self.cursor = cursor;
    }

    fn hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(app) = ANDROID_APP.get() else { return };
        let typing = ctx.wants_keyboard_input();
        if typing != self.typing {
            // A new text box (or none): the keyboard starts from its text.
            self.typing = typing;
            match self.field.take().filter(|_| typing) {
                Some((t, c)) => self.give_keyboard(app, t, c),
                None => self.give_keyboard(app, String::new(), 0),
            }
            return;
        }
        if !typing {
            return;
        }
        let state = app.text_input_state();
        let now = state.text;
        let cur = utf16_to_char(&now, state.selection.start.min(state.selection.end));
        if now == self.text && cur == self.cursor {
            // The box changed by itself (a tap moved the cursor, Paste or ×
            // changed the text): the keyboard follows it.
            if let Some((t, c)) = self.field.take() {
                if t != self.text || c != self.cursor {
                    self.give_keyboard(app, t, c);
                }
            }
            // Keep looking while the keyboard is up: its text arrives
            // without waking the window.
            ctx.request_repaint_after(Duration::from_millis(60));
            return;
        }
        self.field = None;
        let (at, remove, add) = text_edit(&self.text, &now);
        let mut pos = self.cursor;
        if now != self.text {
            // To the end of the changed part, erase it, type the new part.
            let end = at + remove;
            if end > pos {
                key(raw, egui::Key::ArrowRight, end - pos);
            } else {
                key(raw, egui::Key::ArrowLeft, pos - end);
            }
            key(raw, egui::Key::Backspace, remove);
            let enter = add.contains('\n');
            let add = add.replace('\n', "");
            pos = at + add.chars().count();
            if !add.is_empty() {
                raw.events.push(egui::Event::Text(add));
            }
            if enter {
                key(raw, egui::Key::Enter, 1);
            }
        }
        // Then the cursor where the keyboard has it.
        if cur > pos {
            key(raw, egui::Key::ArrowRight, cur - pos);
        } else if cur < pos {
            key(raw, egui::Key::ArrowLeft, pos - cur);
        }
        self.text = now;
        self.cursor = cur;
        ctx.request_repaint();
    }

    /// After drawing: what the focused box says now (its text and cursor).
    fn after_frame(&mut self, ctx: &egui::Context) {
        let events = ctx.output(|o| o.events.clone());
        for e in events {
            let (info, sel) = match &e {
                egui::output::OutputEvent::TextSelectionChanged(i) => (i, i.text_selection.clone()),
                egui::output::OutputEvent::FocusGained(i) | egui::output::OutputEvent::ValueChanged(i) => (i, None),
                _ => continue,
            };
            if info.typ != egui::WidgetType::TextEdit {
                continue;
            }
            let Some(text) = info.current_text_value.clone() else { continue };
            let len = text.chars().count();
            let cursor = match sel {
                Some(r) => (*r.start()).max(*r.end()).min(len),
                // Typed or focused: the cursor is where typing left it.
                None => match &self.field {
                    Some((_, c)) if !matches!(e, egui::output::OutputEvent::FocusGained(_)) => (*c).min(len),
                    _ => {
                        if text == self.text { self.cursor.min(len) } else { len }
                    }
                },
            };
            self.field = Some((text, cursor));
        }
    }
}

impl eframe::App for Root {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.kb.hook(ctx, raw);
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        LAST_FRAME.store(now_ms(), Ordering::Relaxed);
        let mut g = self.app.lock().unwrap_or_else(|e| e.into_inner());
        // Android's Back closes the open screen.
        let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack));
        let mut screen = SCREEN.with(|s| s.borrow_mut().take());
        match screen.as_mut() {
            Some(open) => {
                open.update(ctx, frame);
                // The app's own work goes on under the screen.
                g.0.droid_tick(ctx);
                if back && !BACK_USED.swap(false, Ordering::Relaxed) {
                    close_screen();
                }
            }
            None => g.0.update(ctx, frame),
        }
        drop(g);
        if CLOSE.with(|c| c.replace(false)) {
            if let Some(mut closed) = screen.take() {
                closed.on_exit(frame.gl().map(|g| &**g));
            }
            ctx.request_repaint();
        }
        // A screen opened while this one drew (open_screen) wins.
        SCREEN.with(|s| {
            let mut slot = s.borrow_mut();
            if slot.is_none() {
                *slot = screen;
            }
        });
        self.kb.after_frame(ctx);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.app.lock().unwrap_or_else(|e| e.into_inner()).0.save(storage);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.app.lock().unwrap_or_else(|e| e.into_inner()).0.on_exit(gl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keyboard_edits() {
        assert_eq!(text_edit("", "http"), (0, 0, "http".into()));
        assert_eq!(text_edit("http", "https"), (4, 0, "s".into()));
        assert_eq!(text_edit("https", "http"), (4, 1, String::new()));
        assert_eq!(text_edit("helo", "hello"), (3, 0, "l".into()));
        assert_eq!(text_edit("a.com/x", "a.org/x"), (2, 3, "org".into()));
        assert_eq!(text_edit("আমি", "আমরা"), (2, 1, "রা".into()));
        assert_eq!(utf16_to_char("a😀b", 3), 2);
        assert_eq!(char_to_utf16("a😀b", 2), 3);
    }
}
