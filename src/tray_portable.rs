//! Portable alternative to Windows' off-screen tray parking. The normal
//! taskbar/Dock window remains the primary surface on Linux and macOS.
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
static CONTEXT: Mutex<Option<egui::Context>> = Mutex::new(None);
static SHOW: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
static QUITTING: AtomicBool = AtomicBool::new(false);
static STARTED: AtomicBool = AtomicBool::new(false);
/// Linux with X11: the window is hidden and lives in the tray.
static PARKED: AtomicBool = AtomicBool::new(false);
/// Tray menu entries waiting for the frame loop.
static ACTIONS: Mutex<Vec<String>> = Mutex::new(Vec::new());
fn show_file() -> Option<std::path::PathBuf> {
    crate::model::config_dir().map(|d| d.join("show.request"))
}
pub fn set_context(ctx: &egui::Context) {
    if let Ok(mut c) = CONTEXT.lock() {
        *c = Some(ctx.clone());
    }
}
fn context() -> Option<egui::Context> {
    CONTEXT.lock().ok().and_then(|c| c.clone())
}
pub fn claim_main_instance() -> Option<std::fs::File> {
    match crate::model::claim_window("main") {
        Some(f) => {
            start_keepalive();
            Some(f)
        }
        None => {
            if let Some(p) = show_file() {
                let _ = std::fs::write(p, b"show");
            }
            None
        }
    }
}
pub fn request_show() {
    SHOW.store(true, Ordering::SeqCst);
    nudge_paint();
}
pub fn take_show_request() -> bool {
    SHOW.swap(false, Ordering::SeqCst)
}
pub fn set_hwnd(_: isize) {}
pub fn hwnd() -> isize {
    0
}
pub fn is_parked() -> bool {
    PARKED.load(Ordering::SeqCst)
}
pub fn quitting() -> bool {
    QUITTING.load(Ordering::SeqCst)
}
pub fn take_quit() -> bool {
    QUIT.swap(false, Ordering::SeqCst)
}
pub fn frame_tick() {}
pub fn nudge_paint() {
    if let Some(c) = context() {
        c.request_repaint();
    }
}
pub fn start_keepalive() {
    if STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    crate::threads::go(|| {
        while !quitting() {
            if let Some(p) = show_file() {
                if p.exists() {
                    let _ = std::fs::remove_file(p);
                    request_show();
                }
            }
            nudge_paint();
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    });
}
/// Out of the way: into the tray where there is one, else minimized.
/// Wayland lets no program hide its window, so it is minimized there (the
/// tray icon still brings it back).
pub fn park() {
    #[cfg(target_os = "linux")]
    if crate::tray_menu::online() && !wayland() {
        if let Some(c) = context() {
            PARKED.store(true, Ordering::SeqCst);
            c.send_viewport_cmd(egui::ViewportCommand::Visible(false));
        }
        return;
    }
    if let Some(c) = context() {
        c.send_viewport_cmd(egui::ViewportCommand::Minimized(true));
    }
}
/// The window system winit picks: Wayland when the session has it.
#[cfg(target_os = "linux")]
fn wayland() -> bool {
    ["WAYLAND_DISPLAY", "WAYLAND_SOCKET"].iter().any(|k| std::env::var_os(k).is_some_and(|v| !v.is_empty()))
}
pub fn show() {
    PARKED.store(false, Ordering::SeqCst);
    if let Some(c) = context() {
        c.send_viewport_cmd(egui::ViewportCommand::Visible(true));
        c.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
        c.send_viewport_cmd(egui::ViewportCommand::Focus);
        c.request_repaint();
    }
}
/// The tray is off or gone: a hidden window comes back. Called every frame.
pub fn restore() {
    if is_parked() {
        show();
    }
}
/// Do what a tray menu row says (`id`: "tray-show", "tray-exit", ...).
#[cfg(target_os = "linux")]
pub fn act(id: &str) {
    if id == "tray-show" {
        request_show();
    } else if id == "tray-exit" {
        request_quit();
    } else {
        if let Ok(mut q) = ACTIONS.lock() {
            q.push(id.to_string());
        }
        nudge_paint();
    }
}
/// The tray menu entries clicked since the last frame (their ids).
pub fn take_actions() -> Vec<String> {
    ACTIONS.lock().map(|mut q| std::mem::take(&mut *q)).unwrap_or_default()
}
pub fn request_quit() {
    QUITTING.store(true, Ordering::SeqCst);
    QUIT.store(true, Ordering::SeqCst);
    nudge_paint();
}
pub fn install_menu_handler() {}
pub fn tooltip() -> &'static str {
    "Download Craft"
}
pub fn set_titlebar_dark(_: bool) {}
pub fn set_titlebar_color(_: (u8, u8, u8)) {}
pub fn theme_caption(_: bool) {}
pub fn refresh_titlebar() {}
