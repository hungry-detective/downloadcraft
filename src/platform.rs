//! OS-specific integration. Windows keeps its existing implementation;
//! these functions provide the native equivalents on macOS and Linux.
use std::path::{Path, PathBuf};
use std::process::Command;

/// The identity every window of this app reports: the main manager, About,
/// Settings, and the standalone capture/progress dialogs. All of them are
/// separate processes, so without a shared id the desktop lists each one as
/// its own application (four dock icons, four "new window" entries). This is
/// the installed desktop file's basename, which is what Wayland matches an
/// `app_id` against; X11 gets the same string as `WM_CLASS`, and the packaged
/// `.desktop` names it in `StartupWMClass`.
pub fn app_id() -> &'static str {
    "com.downloadcraft.app"
}

/// Window options every window of the app starts with: its viewport, drawn
/// with OpenGL, or (Windows) with Direct3D 12 once OpenGL failed here — see
/// [`software_renderer`].
pub fn native_options(mut viewport: egui::ViewportBuilder) -> eframe::NativeOptions {
    // The small windows follow the interface size too (issue #70: on a 4K
    // screen only the main window, Add download and Settings grew).
    if !cfg!(target_os = "android") {
        let size = viewport.inner_size.unwrap_or(egui::vec2(1.0, 1.0));
        let zoom = zoom_that_fits(crate::model::ui_zoom(), size);
        // Made before the zoom counts, so in points of the unzoomed screen.
        viewport.inner_size = viewport.inner_size.map(|s| s * zoom);
        viewport.min_inner_size = viewport.min_inner_size.map(|s| s * zoom);
        if let Ok(mut g) = SMALL_WINDOW.lock() {
            *g = Some(SmallWindow { zoom, size, looked: std::time::Instant::now() });
        }
    }
    native_options_own_size(viewport)
}

/// A window that follows the interface size through [`frame_cap`].
struct SmallWindow {
    zoom: f32,
    /// Its size when it opened, in points.
    size: egui::Vec2,
    looked: std::time::Instant,
}

static SMALL_WINDOW: std::sync::Mutex<Option<SmallWindow>> = std::sync::Mutex::new(None);

/// The interface size, but never so large that a window of `size` points
/// does not fit on the screen beside the taskbar.
pub fn zoom_that_fits(zoom: f32, size: egui::Vec2) -> f32 {
    match crate::model::work_area_unzoomed() {
        Some(area) => fit_zoom(zoom, size, area),
        None => zoom,
    }
}

fn fit_zoom(zoom: f32, size: egui::Vec2, area: egui::Vec2) -> f32 {
    if zoom <= 1.0 {
        return zoom;
    }
    let most = ((area.x - 16.0) / size.x.max(1.0)).min((area.y - 40.0) / size.y.max(1.0));
    zoom.min(most).max(1.0)
}

/// A window that fits its size to what it shows: when it grows past the
/// screen at a large interface size, it is drawn a little smaller, and it
/// moves up when its lower edge would pass the taskbar.
pub fn resize_to(ctx: &egui::Context, size: egui::Vec2) {
    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
    let k = small_size(ctx, size);
    let (Some(area), Some(at)) = (crate::model::work_area_rect(ctx), ctx.input(|i| i.viewport().outer_rect)) else { return };
    let over = at.min.y + size.y * k - area.max.y;
    if over > 0.0 && area.contains(at.min) {
        // Just opened: in the middle still. Later: where the user has it.
        let x = if ctx.input(|i| i.time) < 2.0 { (area.center().x - size.x * k / 2.0).max(area.min.x) } else { at.min.x };
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, (at.min.y - over).max(area.min.y))));
    }
}

/// The size a small window has now, in points: the interface size is kept
/// low enough for it to fit. Returns what the zoom will change by.
pub fn small_size(ctx: &egui::Context, size: egui::Vec2) -> f32 {
    let mut g = SMALL_WINDOW.lock().unwrap_or_else(|e| e.into_inner());
    let Some(w) = g.as_mut() else { return 1.0 };
    if w.size == size {
        return 1.0;
    }
    w.size = size;
    let k = zoom_that_fits(crate::model::ui_zoom(), size) / w.zoom.max(0.1);
    if (k - 1.0).abs() > 0.001 {
        // Now, not within a second (see `follow_zoom`).
        if let Some(t) = std::time::Instant::now().checked_sub(std::time::Duration::from_secs(2)) {
            w.looked = t;
        }
        ctx.request_repaint();
    }
    k
}

/// `size` cut to what the screen has room for beside the taskbar.
pub fn at_most_screen(size: [f32; 2]) -> [f32; 2] {
    match crate::model::work_area_unzoomed() {
        Some(a) => [size[0].min((a.x - 16.0).max(320.0)), size[1].min((a.y - 40.0).max(320.0))],
        None => size,
    }
}

/// The zoom of a small window, before its first frame (see `fonts::install`).
pub fn begin_zoom(ctx: &egui::Context) {
    if let Some(w) = SMALL_WINDOW.lock().ok().as_deref().and_then(|g| g.as_ref()) {
        ctx.set_zoom_factor(w.zoom);
    }
}

/// The interface size changed while a small window is open: it follows.
fn follow_zoom(ctx: &egui::Context) {
    let Ok(mut g) = SMALL_WINDOW.lock() else { return };
    let Some(w) = g.as_mut() else { return };
    if w.looked.elapsed() < std::time::Duration::from_secs(1) {
        return;
    }
    w.looked = std::time::Instant::now();
    let want = zoom_that_fits(crate::model::ui_zoom(), w.size);
    if (want - w.zoom).abs() < 0.001 {
        return;
    }
    // Commands of this frame are still in the old zoom's points.
    let k = want / w.zoom.max(0.1);
    w.zoom = want;
    ctx.set_zoom_factor(want);
    if let Some(r) = ctx.input(|i| i.viewport().inner_rect) {
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(r.size() * k));
    }
}

/// For the main window and Settings, which size themselves.
pub fn native_options_own_size(viewport: egui::ViewportBuilder) -> eframe::NativeOptions {
    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions { viewport, ..Default::default() };
    // No waiting for the screen's refresh when a frame is shown (issue
    // #39): on some PCs that wait hung the window for seconds ("showing the
    // frame (graphics driver)") and made dragging lag. `frame_cap` keeps
    // the frame rate sane instead.
    options.vsync = false;
    // Named, not left to the default: with both renderers built in, eframe's
    // default is wgpu, which took Vulkan here (and loaded Direct3D as well):
    // every window meant for OpenGL used about 160 MB more.
    options.renderer = eframe::Renderer::Glow;
    #[cfg(windows)]
    if software_renderer() || framed_direct3d() {
        use_direct3d(&mut options);
    }
    options
}

/// Like [`native_options`], for a window that opens hidden and shows once
/// its first frames are drawn (by [`frame_cap`]): no black or white box
/// before the first frame (seen in issue #40's video). Not for windows that
/// must come to the front at once (Download complete, the confirm window).
pub fn native_options_drawn_first(viewport: egui::ViewportBuilder) -> eframe::NativeOptions {
    SHOW_WHEN_DRAWN.store(true, std::sync::atomic::Ordering::Relaxed);
    native_options(viewport.with_visible(false))
}

static SHOW_WHEN_DRAWN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// For checks of a test copy (its own data folder) without the real mouse:
/// DOWNLOAD_CRAFT_MOUSE="3000:100,200,d 3200:300,400,m 3400:300,400,u" presses
/// (d, D with Ctrl, r right), moves (m), lets go (u, v right) at those points, so
/// many milliseconds after the start.
pub fn test_mouse(ctx: &egui::Context, raw: &mut egui::RawInput) {
    type Steps = std::collections::VecDeque<(u128, egui::Pos2, char)>;
    static STEPS: std::sync::OnceLock<(std::time::Instant, std::sync::Mutex<Steps>)> = std::sync::OnceLock::new();
    let (start, steps) = STEPS.get_or_init(|| {
        let script = std::env::var("DOWNLOAD_CRAFT_DATA").and_then(|_| std::env::var("DOWNLOAD_CRAFT_MOUSE")).unwrap_or_default();
        let one = |s: &str| {
            let (t, rest) = s.split_once(':')?;
            let mut f = rest.split(',');
            Some((t.parse().ok()?, egui::pos2(f.next()?.parse().ok()?, f.next()?.parse().ok()?), f.next()?.chars().next()?))
        };
        (std::time::Instant::now(), std::sync::Mutex::new(script.split_whitespace().filter_map(one).collect()))
    });
    let mut steps = steps.lock().unwrap_or_else(|e| e.into_inner());
    let Some((at, pos, what)) = steps.front().copied() else { return };
    ctx.request_repaint();
    if start.elapsed().as_millis() < at {
        return;
    }
    steps.pop_front();
    raw.events.push(egui::Event::PointerMoved(pos));
    if what != 'm' {
        let modifiers = if what == 'D' { egui::Modifiers::COMMAND } else { Default::default() };
        // r and v: the right button, pressed and released.
        let button = if "rv".contains(what) { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
        raw.modifiers = modifiers;
        raw.events.push(egui::Event::PointerButton { pos, button, pressed: !"uv".contains(what), modifiers });
    }
}

/// At most ~60 frames a second for each window process (what vsync gave):
/// called first in every window's `update`. Without vsync, a window asking
/// for a repaint every frame would otherwise draw as fast as the GPU
/// allows. It also shows a window opened by [`native_options_drawn_first`]
/// on its third frame.
pub fn frame_cap(ctx: &egui::Context) {
    let _ = DRAWING_SINCE.get_or_init(std::time::Instant::now);
    #[cfg(windows)]
    {
        if CORNER_CTX.set(ctx.clone()).is_ok() && corners_file().and_then(|p| std::fs::read_to_string(p).ok()).is_some_and(|v| v.trim() == crate::model::APP_VERSION) {
            OPAQUE.store(true, std::sync::atomic::Ordering::Relaxed);
        }
        lose_opengl_for_test();
    }
    // A window without its graphics device stays a still picture for ever.
    // (The main window looks for itself first: it saves the queue.)
    if gpu_lost() {
        restart_window();
    }
    fill_corners(ctx);
    follow_zoom(ctx);
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static FRAMES: AtomicU32 = AtomicU32::new(0);
    // Starting the graphics card can take seconds on a busy PC, and a window
    // shown right after counted as "Not Responding" (a white box with
    // Windows' own title bar). Asking for messages once clears that before
    // the first frame puts the window on the screen.
    #[cfg(windows)]
    {
        static FIRST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
        if FIRST.swap(false, Ordering::Relaxed) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_NOREMOVE};
            // SAFETY: only looks at this thread's queue.
            unsafe {
                let mut m: MSG = std::mem::zeroed();
                PeekMessageW(&mut m, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
            }
        }
    }
    if SHOW_WHEN_DRAWN.load(Ordering::Relaxed) {
        let n = FRAMES.fetch_add(1, Ordering::Relaxed);
        if n >= 2 {
            SHOW_WHEN_DRAWN.store(false, Ordering::Relaxed);
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        }
        ctx.request_repaint();
    }
    static LAST: Mutex<Option<Instant>> = Mutex::new(None);
    // Only the mouse moved, no button held: a button lights up as well at
    // half the pace, for half the work (issue #77).
    let only_moved = ctx.input(|i| !i.raw.events.is_empty() && i.raw.events.iter().all(|e| matches!(e, egui::Event::PointerMoved(_))) && !i.pointer.any_down());
    let min = Duration::from_micros(if only_moved { 33_300 } else { 16_600 });
    let Ok(mut last) = LAST.lock() else { return };
    if let Some(t) = *last {
        let gone = t.elapsed();
        if gone < min {
            std::thread::sleep(min - gone);
        }
    }
    *last = Some(Instant::now());
}

/// Set when the windows are drawn with Direct3D: they cannot be see-through.
#[cfg(windows)]
static OPAQUE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The app's small windows paint their own rounded shape and leave the
/// corners see-through. Direct3D shows see-through as black: there the
/// window's own colour goes under everything, up to the corners, and
/// Windows 11 rounds the window itself (on Windows 10 they are square).
/// Called first in each window's frame, before anything is painted.
pub fn fill_corners(ctx: &egui::Context) {
    #[cfg(windows)]
    {
        if !OPAQUE.load(std::sync::atomic::Ordering::Relaxed) {
            // To check the case below on any PC: black where see-through is.
            static BLACK: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| std::env::var_os("DOWNLOAD_CRAFT_BLACK_CORNERS").is_some());
            if *BLACK {
                ctx.layer_painter(egui::LayerId::background()).rect_filled(ctx.screen_rect(), 0.0, egui::Color32::BLACK);
            }
            return;
        }
        ctx.layer_painter(egui::LayerId::background()).rect_filled(ctx.screen_rect(), 0.0, crate::app::pl().dm_card);
        if windows_build() >= 22000 && !system_title_bar() {
            round_windows();
        }
    }
    #[cfg(not(windows))]
    let _ = ctx;
}

/// Makes this thread's windows see-through where they paint nothing. winit
/// asks Windows for that as it makes a window, but the progress windows came
/// out without it: black corners outside their rounded shape (issue #74).
/// Asked again here for each window, and once more when it is shown.
pub fn see_through() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowLongW, IsWindowVisible, GWL_STYLE, WS_SYSMENU};
        #[repr(C)]
        struct BlurBehind {
            flags: u32,
            enable: i32,
            region: *mut core::ffi::c_void,
            on_maximized: i32,
        }
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmEnableBlurBehindWindow(hwnd: HWND, bb: *const BlurBehind) -> i32;
        }
        #[link(name = "gdi32")]
        extern "system" {
            fn CreateRectRgn(x1: i32, y1: i32, x2: i32, y2: i32) -> *mut core::ffi::c_void;
            fn DeleteObject(o: *mut core::ffi::c_void) -> i32;
        }
        if OPAQUE.load(std::sync::atomic::Ordering::Relaxed) || system_title_bar() {
            return;
        }
        unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> i32 {
            // SAFETY: `list` is the Vec below, alive for the whole call.
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_SYSMENU != 0 {
                (*(list as *mut Vec<(usize, bool)>)).push((hwnd as usize, IsWindowVisible(hwnd) != 0));
            }
            1
        }
        static DONE: std::sync::Mutex<Vec<(usize, bool)>> = std::sync::Mutex::new(Vec::new());
        let mut now: Vec<(usize, bool)> = Vec::new();
        // SAFETY: plain calls on this thread's own windows; the region is
        // copied by Windows and freed here.
        unsafe {
            EnumThreadWindows(GetCurrentThreadId(), Some(each), &mut now as *mut Vec<(usize, bool)> as LPARAM);
            let Ok(mut done) = DONE.lock() else { return };
            for w in now.iter().filter(|w| !done.contains(w)) {
                // An empty region: nothing blurred, only see-through.
                let region = CreateRectRgn(0, 0, -1, -1);
                let bb = BlurBehind { flags: 1 | 2, enable: 1, region, on_maximized: 0 };
                DwmEnableBlurBehindWindow(w.0 as HWND, &bb);
                DeleteObject(region);
            }
            *done = now;
        }
    }
}

/// OpenGL windows are see-through at their corners, except where the
/// graphics driver puts OpenGL on a Direct3D swap chain: there the corners
/// come out black. Seen on the screen: all four corners of a
/// window pure black, just outside it not, and its own edge not either.
#[cfg(windows)]
unsafe fn black_corners(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
        return false;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 || r.right - r.left < 150 || r.bottom - r.top < 100 || r.left < -10000 {
        return false;
    }
    // One pixel in: outside even the smallest rounding (8 points).
    let d = 1;
    let corners = [(r.left, r.top, 1, 1), (r.right - 1, r.top, -1, 1), (r.left, r.bottom - 1, 1, -1), (r.right - 1, r.bottom - 1, -1, -1)];
    // In front at every point that is read.
    let ours = corners.iter().all(|&(x, y, sx, sy)| {
        let top = WindowFromPoint(POINT { x: x + sx * d, y: y + sy * d });
        !top.is_null() && GetAncestor(top, GA_ROOT) == hwnd
    });
    if !ours {
        return false;
    }
    let dc = GetDC(std::ptr::null_mut());
    if dc.is_null() {
        return false;
    }
    let read = |x: i32, y: i32| GetPixel(dc, x, y);
    let black = |c: u32| c != u32::MAX && (c & 0xff) + (c >> 8 & 0xff) + (c >> 16 & 0xff) <= 6;
    let lit = |c: u32| c != u32::MAX && (c & 0xff) + (c >> 8 & 0xff) + (c >> 16 & 0xff) > 24;
    let hit = corners.iter().all(|&(x, y, sx, sy)| black(read(x + sx * d, y + sy * d)) && lit(read(x - sx * 3, y - sy * 3)))
        && lit(read(r.left + 4, (r.top + r.bottom) / 2))
        && lit(read(r.right - 5, (r.top + r.bottom) / 2));
    ReleaseDC(std::ptr::null_mut(), dc);
    hit
}

/// Remembers, for this version, that OpenGL windows are not see-through
/// here; the next version looks again (the driver may be better by then).
#[cfg(windows)]
fn corners_file() -> Option<PathBuf> {
    crate::model::config_dir().map(|d| d.join("corners.txt"))
}

/// Looks at the windows' corners (at most every 2 s, in the watcher's
/// thread); two sightings in a row fill them from then on.
#[cfg(windows)]
unsafe fn watch_corners(hwnd: windows_sys::Win32::Foundation::HWND) {
    use std::sync::atomic::Ordering::SeqCst;
    static SEEN: std::sync::Mutex<Vec<(usize, std::time::Instant, u32)>> = std::sync::Mutex::new(Vec::new());
    if OPAQUE.load(SeqCst) {
        return;
    }
    let Ok(mut seen) = SEEN.lock() else { return };
    let i = match seen.iter().position(|(h, ..)| *h == hwnd as usize) {
        Some(i) => i,
        None => {
            seen.push((hwnd as usize, std::time::Instant::now(), 0));
            return;
        }
    };
    let e = &mut seen[i];
    let wait = if e.2 == 0 { 2000 } else { 400 };
    // Drawn normally for a minute: the corners are as they should be.
    if e.2 > 100 || e.1.elapsed() < std::time::Duration::from_millis(wait) {
        return;
    }
    e.1 = std::time::Instant::now();
    if !black_corners(hwnd) {
        e.2 = 0;
        return;
    }
    e.2 += 1;
    if e.2 >= 2 {
        OPAQUE.store(true, SeqCst);
        if let Some(p) = corners_file() {
            let _ = std::fs::write(p, crate::model::APP_VERSION);
        }
        if let Some(ctx) = CORNER_CTX.get() {
            ctx.request_repaint();
        }
    }
}

/// The window to draw again once its corners are known to be black.
#[cfg(windows)]
static CORNER_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

/// The main window has nothing to show that moves (`busy` false: no
/// download, no dialog) and nobody touched it for 15 s: whatever still asks
/// for frames then gets ten a second at most, not sixty (issue #73).
pub fn rest_when_idle(ctx: &egui::Context, busy: bool) {
    use std::time::{Duration, Instant};
    static STATE: std::sync::Mutex<Option<(Instant, Instant)>> = std::sync::Mutex::new(None);
    let touched = busy || ctx.input(|i| !i.raw.events.is_empty() || i.pointer.any_down());
    let Ok(mut g) = STATE.lock() else { return };
    let now = Instant::now();
    let (touch, last) = g.unwrap_or((now, now));
    let touch = if touched { now } else { touch };
    const REST: Duration = Duration::from_millis(100);
    if !touched && touch.elapsed() > Duration::from_secs(15) && last.elapsed() < REST {
        std::thread::sleep(REST - last.elapsed());
    }
    *g = Some((touch, Instant::now()));
}

/// The shape a window paints for itself, with corners of `round`. Where
/// [`fill_corners`] is at work the window's own edge is the shape: Windows
/// 11's own rounding, or square on Windows 10.
pub fn window_shape(full: egui::Rect, round: f32) -> (egui::Rect, f32) {
    #[cfg(windows)]
    if OPAQUE.load(std::sync::atomic::Ordering::Relaxed) {
        return (full, if windows_build() >= 22000 { 8.0 } else { 0.0 });
    }
    (full.shrink(0.5), round)
}

/// Asks Windows 11 to round this thread's windows (once for each).
#[cfg(windows)]
fn round_windows() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowLongW, IsZoomed, GWL_STYLE, WS_SYSMENU};
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> i32 {
        // SAFETY: `list` is the Vec below, alive for the whole call.
        if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_SYSMENU != 0 && IsZoomed(hwnd) == 0 {
            (*(list as *mut Vec<usize>)).push(hwnd as usize);
        }
        1
    }
    static DONE: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());
    let mut now: Vec<usize> = Vec::new();
    // SAFETY: plain calls on this thread's own windows.
    unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), &mut now as *mut Vec<usize> as LPARAM) };
    let Ok(mut done) = DONE.lock() else { return };
    for w in now.iter().filter(|w| !done.contains(w)) {
        // DWMWA_WINDOW_CORNER_PREFERENCE (33): DWMWCP_ROUND.
        let round = 2u32;
        // SAFETY: a value of the size told.
        unsafe { DwmSetWindowAttribute(*w as HWND, 33, &round as *const u32 as *const _, 4) };
    }
    *done = now;
}

/// Tells Windows 11 not to round this thread's windows, or to round them as
/// usual again (the progress windows: Settings, Progress bar). Told once per
/// window and change; Windows 10 rounds nothing by itself.
pub fn square_windows(square: bool) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HWND, LPARAM};
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::{EnumThreadWindows, GetWindowLongW, GWL_STYLE, WS_SYSMENU};
        #[link(name = "dwmapi")]
        extern "system" {
            fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32;
            fn DwmGetWindowAttribute(hwnd: HWND, attr: u32, value: *mut core::ffi::c_void, size: u32) -> i32;
        }
        unsafe extern "system" fn each(hwnd: HWND, list: LPARAM) -> i32 {
            // SAFETY: `list` is the Vec below, alive for the whole call.
            if GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_SYSMENU != 0 {
                (*(list as *mut Vec<usize>)).push(hwnd as usize);
            }
            1
        }
        // The windows that are square now, and how each was before.
        static SQUARE: std::sync::Mutex<Vec<(usize, u32)>> = std::sync::Mutex::new(Vec::new());
        let Ok(mut done) = SQUARE.lock() else { return };
        if (!square && done.is_empty()) || windows_build() < 22000 || system_title_bar() {
            return;
        }
        let mut now: Vec<usize> = Vec::new();
        // SAFETY: plain calls on this thread's own windows.
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(each), &mut now as *mut Vec<usize> as LPARAM) };
        // DWMWA_WINDOW_CORNER_PREFERENCE (33): DWMWCP_DONOTROUND is 1.
        let tell = |w: usize, corner: u32| {
            // SAFETY: a value of the size told.
            unsafe { DwmSetWindowAttribute(w as HWND, 33, &corner as *const u32 as *const _, 4) };
        };
        // Closed windows are forgotten: Windows gives their number out again.
        done.retain(|d| now.contains(&d.0));
        if square {
            for w in now {
                if !done.iter().any(|d| d.0 == w) {
                    let mut was = 0u32;
                    // SAFETY: room of the size told.
                    if unsafe { DwmGetWindowAttribute(w as HWND, 33, &mut was as *mut u32 as *mut _, 4) } != 0 {
                        was = 0;
                    }
                    tell(w, 1);
                    done.push((w, was));
                }
            }
        } else {
            for (w, was) in done.drain(..) {
                tell(w, was);
            }
        }
    }
    #[cfg(not(windows))]
    let _ = square;
}

/// The processes whose window keeps Windows' own title bar and frame.
#[cfg(windows)]
pub const FRAMED_ARGS: [&str; 1] = ["--links"];

/// A window with Windows' frame, on Windows 10, draws with Direct3D (issue
/// #29). With OpenGL, some Windows 10 drivers keep the compositor from
/// drawing the window's frame, so Windows painted its old "Basic" title bar
/// (pale, boxed buttons) on Settings, with "Use the Windows title bar" on or
/// off, and the window flashed white before its first frame. A Direct3D
/// swap chain is always composited. `DOWNLOAD_CRAFT_RENDERER=gl` keeps
/// OpenGL; if Direct3D cannot start, the window starts again with OpenGL.
#[cfg(windows)]
pub fn framed_direct3d() -> bool {
    let forced = std::env::var_os("DOWNLOADCRAFT_BORDERLESS_GUARD").is_some_and(|v| v != "0");
    let env = std::env::var("DOWNLOAD_CRAFT_RENDERER").unwrap_or_default().to_ascii_lowercase();
    (windows_build() < 22000 || forced)
        && !matches!(env.as_str(), "gl" | "opengl" | "glow")
        && std::env::args().any(|a| FRAMED_ARGS.contains(&a.as_str()))
}

/// The file that says OpenGL failed on this PC (issue #14: an Intel HD
/// Graphics 2000 on Windows 11 closed at once with exit code 1). Kept apart
/// from ui.json, which the main window rewrites whole.
#[cfg(windows)]
fn renderer_file() -> Option<PathBuf> {
    crate::model::config_dir().map(|d| d.join("renderer.txt"))
}

/// Whether windows draw with Direct3D 12 instead of OpenGL: after OpenGL
/// failed once here, or with `DOWNLOAD_CRAFT_RENDERER=d3d` (`=gl` forces
/// OpenGL again).
#[cfg(windows)]
pub fn software_renderer() -> bool {
    // Direct3D 12 needs Windows 10 (the Windows 7 build always draws with
    // OpenGL).
    if before_windows_10() {
        return false;
    }
    match std::env::var("DOWNLOAD_CRAFT_RENDERER").unwrap_or_default().to_ascii_lowercase().as_str() {
        "d3d" | "dx12" | "wgpu" | "software" | "warp" => return true,
        "gl" | "opengl" | "glow" => return false,
        _ => {}
    }
    renderer_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .is_some_and(|s| s.trim() == "d3d")
}

/// Settings → Appearance → Draw with: Direct3D (`true`) or OpenGL, for the
/// windows opened from the next start on.
#[cfg(windows)]
pub fn set_renderer(direct3d: bool) {
    if let Some(p) = renderer_file() {
        let _ = std::fs::write(p, if direct3d { "d3d" } else { "gl" });
    }
}

/// Remember that OpenGL failed: every later window (and launch) uses Direct3D.
#[cfg(windows)]
pub fn remember_software_renderer() {
    if let Some(p) = renderer_file() {
        let _ = std::fs::write(p, "d3d");
    }
}

/// Direct3D 12 through wgpu: the GPU's own driver when it can, else WARP,
/// the software rasterizer every Windows 10/11 has — slower, but it draws a
/// download manager's window on any PC.
#[cfg(windows)]
pub fn use_direct3d(options: &mut eframe::NativeOptions) {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    use eframe::wgpu;
    options.renderer = eframe::Renderer::Wgpu;
    OPAQUE.store(true, std::sync::atomic::Ordering::Relaxed);
    DIRECT3D.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut setup = WgpuSetupCreateNew::default();
    setup.instance_descriptor.backends = wgpu::Backends::DX12;
    // Small blocks of graphics memory: by default wgpu sets 320 MB aside in
    // every window's process, of which a window here uses about 1 MB.
    let describe = setup.device_descriptor.clone();
    setup.device_descriptor = std::sync::Arc::new(move |adapter: &wgpu::Adapter| wgpu::DeviceDescriptor {
        memory_hints: wgpu::MemoryHints::MemoryUsage,
        ..describe(adapter)
    });
    // `DOWNLOAD_CRAFT_RENDERER=warp` takes the software rasterizer even with
    // a capable GPU (to check that path on any PC).
    let warp = std::env::var("DOWNLOAD_CRAFT_RENDERER").is_ok_and(|v| v.eq_ignore_ascii_case("warp"));
    setup.native_adapter_selector = Some(std::sync::Arc::new(move |adapters: &[wgpu::Adapter], _surface: Option<&wgpu::Surface<'_>>| {
        adapters
            .iter()
            .find(|a| (a.get_info().device_type == wgpu::DeviceType::Cpu) == warp)
            .or_else(|| adapters.first())
            .cloned()
            .ok_or_else(|| "no Direct3D 12 adapter, not even WARP".to_string())
    }));
    // Show frames without waiting for the refresh, one frame queued at
    // most (issue #39: presents blocked for seconds on some PCs).
    options.wgpu_options = WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        present_mode: wgpu::PresentMode::AutoNoVsync,
        desired_maximum_frame_latency: Some(1),
        // A resize put off while the graphics card was busy (see
        // crates/wgpu-hal) is made again here, and the frame after it drawn.
        on_surface_error: std::sync::Arc::new(|e| {
            if let Some(ctx) = SURFACE_CTX.get() {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
            match e {
                wgpu::SurfaceError::Timeout => eframe::egui_wgpu::SurfaceErrorAction::SkipFrame,
                _ => eframe::egui_wgpu::SurfaceErrorAction::RecreateSurface,
            }
        }),
    };
}

/// The window to draw again after a frame the graphics card had no time for.
#[cfg(windows)]
static SURFACE_CTX: std::sync::OnceLock<egui::Context> = std::sync::OnceLock::new();

static GPU_LOST: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Direct3D windows: a lost graphics device (driver update or reset, sleep,
/// a laptop switching GPUs, Remote Desktop) no longer panics the app (issue
/// #20, "Parent device is lost"). wgpu's default handler for an error with
/// no one listening is a panic; here it is noted instead, the frame is
/// skipped, and [`gpu_lost`] tells the window to start again.
#[cfg(windows)]
pub fn guard_gpu(cc: &eframe::CreationContext<'_>) {
    let Some(rs) = cc.wgpu_render_state.as_ref() else { return };
    let _ = DRAWING_SINCE.set(std::time::Instant::now());
    let _ = SURFACE_CTX.set(cc.egui_ctx.clone());
    let ctx = cc.egui_ctx.clone();
    rs.device.on_uncaptured_error(Box::new(move |e| {
        let text = e.to_string();
        if text.to_ascii_lowercase().contains("lost") || matches!(e, eframe::wgpu::Error::OutOfMemory { .. }) {
            if !GPU_LOST.swap(true, std::sync::atomic::Ordering::SeqCst) {
                eprintln!("graphics device lost: {text}");
            }
            ctx.request_repaint();
        } else {
            eprintln!("graphics error (ignored): {text}");
        }
    }));
    let ctx = cc.egui_ctx.clone();
    rs.device.set_device_lost_callback(move |reason, msg| {
        // Dropping the device at exit reports "Destroyed": not a loss.
        if reason != eframe::wgpu::DeviceLostReason::Destroyed {
            eprintln!("graphics device lost ({reason:?}): {msg}");
            GPU_LOST.store(true, std::sync::atomic::Ordering::SeqCst);
            // At once, not at the next frame: after this call wgpu frees
            // what the device held, and waits for ever for a lock it holds
            // itself when the loss was met while a buffer was being made
            // (seen in a progress window). Saves nothing here; every change
            // to the queue is on the disk as it is made.
            restart_window();
            ctx.request_repaint();
        }
    });
}

/// OpenGL-only builds: nothing to guard.
#[cfg(not(windows))]
pub fn guard_gpu(_cc: &eframe::CreationContext<'_>) {}

/// The window's graphics device was lost (see [`guard_gpu`]): it cannot
/// draw again in this process.
pub fn gpu_lost() -> bool {
    GPU_LOST.load(std::sync::atomic::Ordering::SeqCst)
}

/// Set on the copy started after a lost graphics device: how many times in
/// a row that has happened.
const GPU_RESTARTS: &str = "DOWNLOAD_CRAFT_GPU_RESTARTS";

/// When this process started drawing (for [`gpu_restart_plan`]).
static DRAWING_SINCE: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

/// This process draws with Direct3D (else OpenGL).
static DIRECT3D: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// `DOWNLOAD_CRAFT_GPU_LOST=<file>` holding "gl": the OpenGL context is
/// really taken away, as a graphics driver does it (issue #75).
#[cfg(windows)]
fn lose_opengl_for_test() {
    static FILE: std::sync::LazyLock<Option<PathBuf>> = std::sync::LazyLock::new(|| std::env::var_os("DOWNLOAD_CRAFT_GPU_LOST").map(PathBuf::from));
    let Some(f) = FILE.as_ref().filter(|_| !DIRECT3D.load(std::sync::atomic::Ordering::Relaxed)) else { return };
    if std::fs::read_to_string(f).is_ok_and(|s| s.trim() == "gl") {
        let _ = std::fs::remove_file(f);
        #[link(name = "opengl32")]
        extern "system" {
            fn wglGetCurrentContext() -> *mut core::ffi::c_void;
            fn wglDeleteContext(c: *mut core::ffi::c_void) -> i32;
        }
        // SAFETY: this thread's own context; a test of losing it.
        unsafe { wglDeleteContext(wglGetCurrentContext()) };
    }
}

/// What to do after the graphics device was lost: `None` = give up (it keeps
/// happening), else the restart's number and whether to draw with the other
/// renderer (OpenGL after Direct3D, Direct3D after OpenGL).
/// A window that worked for a minute starts counting afresh.
fn gpu_restart_plan(before: u32, worked_for: std::time::Duration) -> Option<(u32, bool)> {
    let before = if worked_for >= std::time::Duration::from_secs(60) { 0 } else { before };
    match before {
        0 => Some((1, false)),
        // Lost twice within a minute: the other way of drawing instead.
        1 | 2 => Some((before + 1, true)),
        _ => None,
    }
}

/// Whether a panic is wgpu's answer to a lost graphics device. The device
/// can go in the middle of a frame, after [`gpu_lost`] was looked at: egui
/// then panics for want of a buffer (issue #65), and wgpu itself when the
/// frame is shown.
pub fn is_gpu_loss(file: &str, message: &str, lost: bool) -> bool {
    // OpenGL: eframe unwraps "make this context current", which fails once
    // the driver took the context away (issue #75).
    if file.contains("glow_integration") && message.contains("raw_os_message") {
        return true;
    }
    file.contains("wgpu") && (lost || message.contains("Failed to create staging buffer") || message.contains("device is lost"))
}

/// The downloads (ids with commas) that ran when the graphics device was
/// lost, for the copy started then: it goes on with them.
const GO_ON: &str = "DOWNLOAD_CRAFT_GO_ON";

/// Ask for the downloads that a lost graphics device cut off (once, as the
/// main window opens).
pub fn go_on_with_downloads() {
    let Ok(ids) = std::env::var(GO_ON) else { return };
    std::env::remove_var(GO_ON);
    let ids: Vec<u64> = ids.split(',').filter_map(|s| s.parse().ok()).collect();
    if !ids.is_empty() {
        crate::confirm::request_start(&ids);
    }
}

/// The downloads that run now, from the saved list.
fn running_downloads() -> String {
    crate::model::config_dir()
        .and_then(|d| std::fs::read_to_string(d.join("queue.json")).ok())
        .and_then(|s| serde_json::from_str::<Vec<crate::model::DownloadItem>>(s.trim_start_matches('\u{feff}')).ok())
        .map(|v| v.iter().filter(|d| d.status.is_active() && !d.prefetch).map(|d| d.id.to_string()).collect::<Vec<_>>().join(","))
        .unwrap_or_default()
}

/// Start this window again in a new process, which opens a new graphics
/// device, and end this one. Returns only when that is not possible.
pub fn restart_window() {
    let before = std::env::var(GPU_RESTARTS).ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let worked_for = DRAWING_SINCE.get().map(|t| t.elapsed()).unwrap_or_default();
    let Some((count, other)) = gpu_restart_plan(before, worked_for) else { return };
    let Ok(exe) = launch_path() else { return };
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let mut go_on = String::new();
    if args.iter().any(|a| a == "--progress") {
        // One process shows every progress window: all of them come back.
        crate::progress::ask_again(&mut args);
    } else if args.is_empty() || crate::autostart::is_startup_launch(&args) || args.iter().any(|a| a == "--wait-pid") {
        // The main window: back into the tray if it was there, and what was
        // downloading goes on (a normal start leaves it waiting).
        args.clear();
        go_on = running_downloads();
        if crate::tray::is_parked() {
            args.push(crate::autostart::STARTUP_ARG.to_string());
        }
    }
    let mut cmd = Command::new(exe);
    cmd.args(&args).env(GPU_RESTARTS, count.to_string());
    if !go_on.is_empty() {
        cmd.env(GO_ON, go_on);
    }
    if other {
        let now_d3d = DIRECT3D.load(std::sync::atomic::Ordering::Relaxed);
        #[cfg(windows)]
        let to = if now_d3d || before_windows_10() { "gl" } else { "d3d" };
        #[cfg(not(windows))]
        let to = if now_d3d { "gl" } else { "" };
        cmd.env("DOWNLOAD_CRAFT_RENDERER", to);
    }
    // The new copy waits for this one to be gone, whatever that takes.
    cmd.env(crate::RELAUNCHED, std::process::id().to_string());
    if cmd.spawn().is_ok() {
        // At once: a usual exit lets the graphics driver clean up first,
        // with its device gone and wgpu's locks held by this thread.
        // SAFETY: ends this process; nothing of it is used afterwards.
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
            TerminateProcess(GetCurrentProcess(), 0);
        }
        std::process::exit(0);
    }
}

/// The window could not be opened at all: say why, in a file and (Windows)
/// a message box, instead of closing without a word.
pub fn report_startup_failure(error: &str) {
    let text = format!(
        "Download Craft could not open its window.\n\n{error}\n\nThe graphics driver may not support what the app needs. Updating it often helps; this message is also saved in startup-error.log in the app's settings folder (%APPDATA%\\download_craft)."
    );
    if let Some(dir) = crate::model::config_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(
            dir.join("startup-error.log"),
            format!("{} {} {}\n{error}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S"), crate::model::APP_NAME, env!("CARGO_PKG_VERSION")),
        );
    }
    eprintln!("{text}");
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (body, title) = (wide(&text), wide("Download Craft"));
        unsafe {
            MessageBoxW(std::ptr::null_mut(), body.as_ptr(), title.as_ptr(), MB_OK | MB_ICONERROR);
        }
    }
}

/// AppImage mount paths disappear after exit. Relaunch the permanent image.
pub fn launch_path() -> std::io::Result<PathBuf> {
    // Android: one process, one window (the app is a library in an
    // activity); windows that are their own program elsewhere are drawn
    // inside the app instead, or not offered.
    #[cfg(target_os = "android")]
    return Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "Android opens no second program"));
    #[cfg(target_os = "linux")]
    if let Some(path) = std::env::var_os("APPIMAGE").map(PathBuf::from) {
        if path.is_absolute() && path.is_file() {
            return Ok(path);
        }
    }
    let exe = std::env::current_exe()?;
    Ok(current_program(&exe))
}

/// The program to start new windows from. A running program can be renamed
/// (an update moves it to `download_craft.old….exe` and puts the new one in
/// its place): this process then still runs the old file, and windows it
/// started (a browser helper Chrome keeps alive opening Download File
/// Info) were the old version's. The current `download_craft` beside it
/// wins.
fn current_program(exe: &Path) -> PathBuf {
    let want = if cfg!(windows) { "download_craft.exe" } else { "download_craft" };
    let name = exe.file_name().map(|n| n.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if name != want && name.starts_with("download_craft") {
        if let Some(fresh) = exe.parent().map(|d| d.join(want)).filter(|p| p.is_file()) {
            return fresh;
        }
    }
    exe.to_path_buf()
}

pub fn executable_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        return std::fs::metadata(path)
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false);
    }
    #[cfg(not(unix))]
    true
}

pub fn helper_dir() -> Option<PathBuf> {
    // Portable: the helpers travel with the program too.
    if let Some(d) = crate::model::portable_data_dir() {
        return Some(d.join("bin"));
    }
    dirs::data_local_dir().map(|d| d.join(crate::model::APP_SLUG).join("bin"))
}

/// A broken custom executable must not freeze Settings indefinitely.
pub fn version_output(command: Command) -> Option<std::process::Output> {
    version_output_timeout(command, std::time::Duration::from_secs(5))
}
/// The first run of a just-downloaded helper: a frozen build unpacks itself
/// and antivirus scans it first, which can take far longer than 5 s on a slow
/// or busy machine.
pub fn first_run_output(command: Command) -> Option<std::process::Output> {
    version_output_timeout(command, std::time::Duration::from_secs(120))
}
fn version_output_timeout(mut command: Command, timeout: std::time::Duration) -> Option<std::process::Output> {
    // A file avoids pipe deadlock and reader threads left behind by a tool's
    // descendants inheriting stdout. Keep only a bounded version prefix in RAM.
    static NEXT: std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
    struct Capture(PathBuf);
    impl Drop for Capture { fn drop(&mut self) { let _=std::fs::remove_file(&self.0); } }
    let mut capture=None;
    for _ in 0..100 {
        let id=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let path=std::env::temp_dir().join(format!("dc-version-{}-{id}",std::process::id()));
        let mut options=std::fs::OpenOptions::new();
        options.read(true).write(true).create_new(true);
        #[cfg(unix)] {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(file) => { capture=Some((Capture(path),file)); break; },
            Err(e) if e.kind()==std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    let (guard, mut file)=capture?;
    #[cfg(windows)]
    {use std::os::windows::process::CommandExt;command.creation_flags(0x08000000);}
    command.stdin(std::process::Stdio::null()).stdout(file.try_clone().ok()?)
        .stderr(std::process::Stdio::null());
    let mut child=command.spawn().ok()?;
    let deadline=std::time::Instant::now()+timeout;
    let status=loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if std::time::Instant::now()<deadline =>
                std::thread::sleep(std::time::Duration::from_millis(20)),
            _ => { let _=child.kill();let _=child.wait();return None; }
        }
    };
    use std::io::{Read,Seek};
    file.rewind().ok()?;
    let mut stdout=Vec::new();
    file.by_ref().take(65536).read_to_end(&mut stdout).ok()?;
    drop(file);drop(child);drop(command);drop(guard);
    Some(std::process::Output {status,stdout,stderr:Vec::new()})
}

/// This process starts programs from a thread of its own (the main window
/// and the progress windows, which stay). An antivirus program can hold up
/// a start for many seconds, and the window froze with it (issue #80). Small
/// windows that end right after a start do it directly.
static START_APART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Programs asked for and not started yet.
static STARTING: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
/// Starts that failed, for the log.
static NOT_STARTED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn start_programs_apart() {
    START_APART.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Start a program nobody waits for. `what` names it in the log when it
/// does not start ("the progress window").
pub fn start_program(cmd: Command, what: &str) {
    let what = what.to_string();
    start_work(move || {
        let mut cmd = cmd;
        // Tests: as slow as with an antivirus program that looks first.
        if let Some(ms) = std::env::var("DOWNLOAD_CRAFT_SLOW_START").ok().and_then(|v| v.parse().ok()) {
            std::thread::sleep(std::time::Duration::from_millis(ms));
        }
        if let Err(e) = cmd.spawn() {
            NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()).push(format!("Could not open {what}: {e}"));
        }
    });
}

/// `work` that asks Windows to open something, away from a window that stays.
pub fn start_work(work: impl FnOnce() + Send + 'static) {
    use std::sync::atomic::Ordering::SeqCst;
    if !START_APART.load(SeqCst) {
        work();
        return;
    }
    struct Counted;
    impl Drop for Counted {
        fn drop(&mut self) {
            STARTING.fetch_sub(1, SeqCst);
        }
    }
    STARTING.fetch_add(1, SeqCst);
    let counted = Counted;
    crate::threads::go(move || {
        let _counted = counted;
        work();
    });
}

/// How many programs are still being started.
pub fn starting() -> usize {
    STARTING.load(std::sync::atomic::Ordering::SeqCst)
}

/// The starts that failed since the last question.
pub fn failed_starts() -> Vec<String> {
    std::mem::take(&mut *NOT_STARTED.lock().unwrap_or_else(|e| e.into_inner()))
}

#[cfg(test)]
mod start_tests {
    #[test]
    fn a_slow_start_does_not_hold_the_window() {
        super::start_programs_apart();
        let (tx, rx) = std::sync::mpsc::channel::<()>();
        let t = std::time::Instant::now();
        super::start_work(move || { let _ = rx.recv_timeout(std::time::Duration::from_secs(5)); });
        assert!(t.elapsed().as_secs() < 2);
        assert!(super::starting() >= 1);
        tx.send(()).unwrap();
        super::start_program(std::process::Command::new("no-such-program-dc"), "the test window");
        let mut said = Vec::new();
        for _ in 0..200 {
            said.extend(super::failed_starts());
            if !said.is_empty() { break; }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(said[0].starts_with("Could not open the test window: "), "{said:?}");
    }
}

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    if !(url.starts_with("http://") || url.starts_with("https://")) {
        return;
    }
    #[cfg(windows)]
    {
        let mut c = Command::new("rundll32.exe");
        c.args(["url.dll,FileProtocolHandler", url]);
        start_program(c, "the browser");
    }
    #[cfg(target_os = "macos")]
    let _ = Command::new("open").arg(url).spawn();
    // Android: the app Android picks for web links.
    #[cfg(target_os = "android")]
    let _ = crate::android::call("open_url", &[url]);
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    let _ = Command::new("xdg-open").arg(url).spawn();
}

pub fn open(path: &Path, reveal: bool) {
    #[cfg(target_os = "macos")]
    {
        let mut c = Command::new("open");
        if reveal && !path.is_dir() {
            c.arg("-R");
        }
        c.arg(path);
        let _ = c.spawn();
    }
    // Android: the file in the app Android picks for its type; a folder (or
    // "show in folder") in the phone's file manager.
    #[cfg(target_os = "android")]
    {
        if reveal || path.is_dir() {
            let dir = if path.is_dir() { path } else { path.parent().unwrap_or(path) };
            crate::android::open_folder(dir);
        } else {
            crate::android::open_file(path);
        }
    }
    #[cfg(all(unix, not(target_os = "macos"), not(target_os = "android")))]
    {
        let target = if reveal && !path.is_dir() {
            path.parent().unwrap_or(path)
        } else {
            path
        };
        let _ = Command::new("xdg-open").arg(target).spawn();
    }
    #[cfg(windows)]
    {
        let _ = (path, reveal);
    }
}
/// A short system sound: "done" or "failed" (best effort, never blocks).
pub fn play_sound(ok: bool) {
    // Windows' own notification sounds: "Asterisk"/"Critical Stop" are
    // silent in many sound schemes, so the finished sound was often nothing.
    #[cfg(windows)]
    {
        let media = std::env::var_os("SystemRoot").map(std::path::PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Media");
        let names: &[&str] = if ok {
            &["Windows Notify System Generic.wav", "notify.wav", "tada.wav"]
        } else {
            &["Windows Critical Stop.wav", "Windows Foreground.wav", "chord.wav"]
        };
        if let Some(f) = names.iter().map(|n| media.join(n)).find(|p| p.is_file()) {
            play_wav(&f.to_string_lossy());
            return;
        }
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONASTERISK, MB_ICONHAND};
        unsafe {
            MessageBeep(if ok { MB_ICONASTERISK } else { MB_ICONHAND });
        }
    }
    #[cfg(target_os = "macos")]
    {
        let f = if ok { "/System/Library/Sounds/Glass.aiff" } else { "/System/Library/Sounds/Basso.aiff" };
        let _ = std::process::Command::new("afplay").arg(f).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let id = if ok { "complete" } else { "dialog-error" };
        let _ = std::process::Command::new("canberra-gtk-play").args(["-i", id]).spawn();
    }
}

/// One of the Sounds page's events ("complete", "failed", "queue_start",
/// "queue_done"), when it is switched on there.
pub fn play_event(event: &str) {
    // The same defaults as the Sounds page shows: finished and failed on
    // (they read as on there but played nothing until switched by hand),
    // unless the switch from before that page was turned off.
    let main = event == "complete" || event == "failed";
    let legacy = crate::model::ui_pref_bool("sounds", main) && main;
    if !crate::model::ui_pref_bool(&format!("sound_{event}"), legacy) {
        return;
    }
    play_sound_file(event, &crate::model::ui_pref_str(&format!("sound_{event}_file"), ""));
}

#[cfg(windows)]
fn play_wav(file: &str) {
    #[link(name = "winmm")]
    extern "system" {
        fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
    }
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;
    let wide: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `wide` is NUL-terminated; SND_ASYNC copies what it needs.
    unsafe { PlaySoundW(wide.as_ptr(), 0, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) };
}

/// Bring this process's window in front of whatever app the user is in.
/// A window opened by a background app (the Download complete dialog, the
/// start windows) is not allowed to take the focus, so Windows left it
/// behind the app in use. Joining the input of the app in front for a
/// moment lets it come forward; it is also raised to the top of the stack.
pub fn bring_to_front() {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
        use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        static FOUND: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
        unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
            let mut pid = 0u32;
            let thread = GetWindowThreadProcessId(hwnd, &mut pid);
            if pid != std::process::id() || thread != GetCurrentThreadId() || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut r: RECT = std::mem::zeroed();
            if GetWindowRect(hwnd, &mut r) == 0 || r.right - r.left < 40 || r.bottom - r.top < 40 {
                return 1;
            }
            FOUND.store(hwnd as isize, std::sync::atomic::Ordering::SeqCst);
            0
        }
        FOUND.store(0, std::sync::atomic::Ordering::SeqCst);
        // SAFETY: an enumeration of this thread's own windows, then plain
        // window calls on the one found.
        unsafe {
            EnumWindows(Some(each), 0);
            let hwnd = FOUND.load(std::sync::atomic::Ordering::SeqCst) as HWND;
            if hwnd.is_null() {
                return;
            }
            let fg = GetForegroundWindow();
            let me = GetCurrentThreadId();
            let other = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
            let joined = other != 0 && other != me && AttachThreadInput(me, other, 1) != 0;
            ShowWindow(hwnd, SW_SHOW);
            SetWindowPos(hwnd, HWND_TOP, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
            BringWindowToTop(hwnd);
            SetForegroundWindow(hwnd);
            if joined {
                AttachThreadInput(me, other, 0);
            }
        }
    }
}

/// Play `file` (a .wav), or the system sound for `event` when it is empty
/// or missing.
pub fn play_sound_file(event: &str, file: &str) {
    let file = file.trim();
    if file.is_empty() || !Path::new(file).is_file() {
        play_sound(event != "failed");
        return;
    }
    #[cfg(windows)]
    {
        #[link(name = "winmm")]
        extern "system" {
            fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
        }
        const SND_ASYNC: u32 = 0x0001;
        const SND_NODEFAULT: u32 = 0x0002;
        const SND_FILENAME: u32 = 0x0002_0000;
        let wide: Vec<u16> = file.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: `wide` is NUL-terminated; SND_ASYNC copies what it needs.
        unsafe { PlaySoundW(wide.as_ptr(), 0, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) };
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("afplay").arg(file).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if Command::new("paplay").arg(file).spawn().is_err() {
            let _ = Command::new("aplay").arg("-q").arg(file).spawn();
        }
    }
}

#[cfg_attr(windows, allow(unused_variables))]
pub fn power(action: &str) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    let mut command = {
        let mut c = Command::new(if action == "sleep" {
            "pmset"
        } else {
            "osascript"
        });
        if action == "sleep" {
            c.arg("sleepnow");
        } else if action == "shutdown" {
            c.args(["-e", "tell application \"System Events\" to shut down"]);
        } else {
            return Err("Hibernation is not offered by this macOS build".into());
        }
        c
    };
    #[cfg(all(unix, not(target_os = "macos")))]
    let mut command = {
        let mut c = Command::new("systemctl");
        c.arg(match action {
            "shutdown" => "poweroff",
            "sleep" => "suspend",
            "hibernate" => "hibernate",
            _ => return Err("Unknown power action".into()),
        });
        c
    };
    #[cfg(windows)]
    return Err("Windows uses the existing power integration".into());
    #[cfg(unix)]
    {
        let out = command.output().map_err(|e| e.to_string())?;
        if out.status.success() {
            Ok(())
        } else {
            Err(String::from_utf8_lossy(&out.stderr).into_owned())
        }
    }
}
/// Browsers whose native-host registration the app keeps current. Linux
/// also has Chromium as a separate browser (Fedora's default Chromium build).
#[cfg(windows)]
pub const HOST_BROWSERS: &[&str] = &["chrome", "edge", "brave", "opera", "vivaldi", "firefox"];
#[cfg(not(windows))]
pub const HOST_BROWSERS: &[&str] = &["chrome", "chromium", "edge", "brave", "opera", "vivaldi", "firefox"];

pub fn native_host_directory(browser: &str) -> Result<PathBuf, String> {
    let home = dirs::home_dir().ok_or("No home directory")?;
    #[cfg(target_os = "macos")]
    let base = home.join("Library/Application Support");
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = dirs::config_dir().ok_or("No configuration directory")?;
    #[cfg(windows)]
    let base = home.clone();
    let relative = match browser {
        "chrome" => {
            if cfg!(target_os = "macos") {
                "Google/Chrome/NativeMessagingHosts"
            } else {
                "google-chrome/NativeMessagingHosts"
            }
        }
        "chromium" => {
            if cfg!(target_os = "macos") {
                "Chromium/NativeMessagingHosts"
            } else {
                "chromium/NativeMessagingHosts"
            }
        }
        "brave" => "BraveSoftware/Brave-Browser/NativeMessagingHosts",
        "edge" => {
            if cfg!(target_os = "macos") {
                "Microsoft Edge/NativeMessagingHosts"
            } else {
                "microsoft-edge/NativeMessagingHosts"
            }
        }
        "firefox" => {
            if cfg!(target_os = "macos") {
                "Mozilla/NativeMessagingHosts"
            } else {
                return Ok(home.join(".mozilla/native-messaging-hosts"));
            }
        }
        "vivaldi" => {
            if cfg!(target_os = "macos") {
                "Vivaldi/NativeMessagingHosts"
            } else {
                "vivaldi/NativeMessagingHosts"
            }
        }
        "opera" => {
            if cfg!(target_os = "macos") {
                "com.operasoftware.Opera/NativeMessagingHosts"
            } else {
                "opera/NativeMessagingHosts"
            }
        }
        _ => return Err(format!("Unsupported browser: {browser}")),
    };
    Ok(base.join(relative))
}
pub fn install_native_host(browser: &str) -> Result<String, String> {
    let _ = extension_directory(browser == "firefox");
    let dir = native_host_directory(browser)?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let exe = launch_path().map_err(|e| e.to_string())?;
    let launcher = crate::model::config_dir()
        .ok_or("No config directory")?
        .join("native-host/download_craft_host.sh");
    std::fs::create_dir_all(launcher.parent().unwrap()).map_err(|e| e.to_string())?;
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let tools = dirs::home_dir()
        .map(|h| h.join(".local/bin"))
        .unwrap_or_default();
    let body=format!("#!/bin/sh\n# Browsers do not inherit a terminal's PATH.\nexport PATH=/opt/homebrew/bin:/usr/local/bin:{}:$PATH\nexport APPIMAGE_EXTRACT_AND_RUN=1\nexec {} --native-host \"$@\"\n",quote(&tools.to_string_lossy()),quote(&exe.to_string_lossy()));
    std::fs::write(&launcher, body).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
    }
    let mut manifest = serde_json::json!({"name":"com.download_craft","description":"Download Craft native host","path":launcher,"type":"stdio"});
    if browser == "firefox" {
        manifest["allowed_extensions"] = serde_json::json!(crate::app::FIREFOX_EXTENSION_IDS);
    } else {
        manifest["allowed_origins"] =
            serde_json::json!([format!("chrome-extension://{}/", crate::app::EXTENSION_ID)]);
    }
    let path = dir.join("com.download_craft.json");
    std::fs::write(
        &path,
        serde_json::to_vec_pretty(&manifest).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    #[cfg(all(unix, not(target_os = "macos")))]
    install_flatpak_host(browser, &exe, &manifest);
    // Chromium-based browsers not in the list (Arc, Thorium, Yandex, Opera
    // GX, ... issue #34: "cannot connect to the main app") look in their
    // own folder: the same file goes into each one found.
    if browser == "chrome" {
        if let Ok(bytes) = serde_json::to_vec_pretty(&manifest) {
            for d in other_chromium_host_dirs() {
                if std::fs::create_dir_all(&d).is_ok() {
                    let _ = std::fs::write(d.join("com.download_craft.json"), &bytes);
                }
            }
        }
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Every Chromium-based browser's own folder for native hosts, found by
/// what all of them keep: a profile folder with a "Local State" file
/// (macOS: under Application Support, Linux: under ~/.config), apart from
/// the browsers registered by name.
pub fn other_chromium_host_dirs() -> Vec<PathBuf> {
    #[cfg(target_os = "macos")]
    let base = dirs::home_dir().map(|h| h.join("Library/Application Support"));
    #[cfg(all(unix, not(target_os = "macos")))]
    let base = dirs::config_dir();
    #[cfg(windows)]
    let base: Option<PathBuf> = None;
    let Some(base) = base else { return Vec::new() };
    let known: Vec<PathBuf> = HOST_BROWSERS
        .iter()
        .filter_map(|b| native_host_directory(b).ok())
        .filter_map(|d| d.parent().map(Path::to_path_buf))
        .collect();
    let mut out = Vec::new();
    let mut stack = vec![(base, 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if dir.join("Local State").is_file() {
            if !known.contains(&dir) {
                out.push(dir.join("NativeMessagingHosts"));
            }
            continue;
        }
        if depth >= 3 {
            continue;
        }
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                stack.push((e.path(), depth + 1));
            }
        }
    }
    out
}

/// A browser installed as a Flatpak (Fedora's usual way to get Brave or
/// Chrome) reads its native hosts from its own sandbox folder under
/// `~/.var/app/<id>/`, and cannot start a program outside the sandbox. So
/// the manifest and a launcher go into that folder, and the launcher starts
/// the app on the host through `flatpak-spawn --host` (the browser needs
/// `flatpak override --user --talk-name=org.freedesktop.Flatpak <id>` once
/// for that). Nothing happens when the browser is not installed that way.
#[cfg(all(unix, not(target_os = "macos")))]
fn install_flatpak_host(browser: &str, exe: &Path, manifest: &serde_json::Value) {
    let Some(home) = dirs::home_dir() else { return };
    let (id, rel): (&str, &str) = match browser {
        "brave" => ("com.brave.Browser", "config/BraveSoftware/Brave-Browser/NativeMessagingHosts"),
        "chrome" => ("com.google.Chrome", "config/google-chrome/NativeMessagingHosts"),
        "chromium" => ("org.chromium.Chromium", "config/chromium/NativeMessagingHosts"),
        "edge" => ("com.microsoft.Edge", "config/microsoft-edge/NativeMessagingHosts"),
        "vivaldi" => ("com.vivaldi.Vivaldi", "config/vivaldi/NativeMessagingHosts"),
        "opera" => ("com.opera.Opera", "config/opera/NativeMessagingHosts"),
        "firefox" => ("org.mozilla.firefox", ".mozilla/native-messaging-hosts"),
        _ => return,
    };
    let app = home.join(".var/app").join(id);
    if !app.is_dir() {
        return;
    }
    let dir = app.join(rel);
    let launcher = dir.join("download_craft_host.sh");
    let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
    let body = format!(
        "#!/bin/sh\n# Started inside the browser's Flatpak sandbox: run the app on the host.\nexec flatpak-spawn --host env APPIMAGE_EXTRACT_AND_RUN=1 {} --native-host \"$@\"\n",
        quote(&exe.to_string_lossy())
    );
    let mut m = manifest.clone();
    m["path"] = serde_json::json!(launcher);
    let written = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&launcher, body))
        .and_then(|_| {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&launcher, std::fs::Permissions::from_mode(0o700))
        })
        .and_then(|_| std::fs::write(dir.join("com.download_craft.json"), serde_json::to_vec_pretty(&m).unwrap_or_default()));
    if let Err(e) = written {
        eprintln!("Flatpak {id}: could not register the native host: {e}");
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    /// A window is never made larger than the screen.
    #[test]
    fn a_large_interface_still_fits_the_screen() {
        let (win, uhd, laptop) = (egui::vec2(660.0, 450.0), egui::vec2(3840.0, 2100.0), egui::vec2(1366.0, 728.0));
        assert_eq!(fit_zoom(2.0, win, uhd), 2.0);
        let z = fit_zoom(2.0, win, laptop);
        assert!(z > 1.0 && win.y * z <= laptop.y && win.x * z <= laptop.x);
        assert_eq!(fit_zoom(0.75, win, laptop), 0.75);
        assert_eq!(fit_zoom(1.5, egui::vec2(1400.0, 900.0), laptop), 1.0);
    }
    #[test]
    fn native_manifests_use_vendor_directories() {
        let brave = native_host_directory("brave").unwrap();
        assert!(brave.ends_with("BraveSoftware/Brave-Browser/NativeMessagingHosts"));
        let firefox = native_host_directory("firefox").unwrap();
        assert!(firefox.ends_with(if cfg!(target_os = "macos") {
            "Mozilla/NativeMessagingHosts"
        } else {
            ".mozilla/native-messaging-hosts"
        }));
        assert!(native_host_directory("unknown").is_err());
    }
    #[test]
    fn window_lock_is_exclusive_and_released_when_closed() {
        let name = format!("portable-lock-test-{}", std::process::id());
        let first = crate::model::claim_window(&name).expect("first lock");
        assert!(crate::model::claim_window(&name).is_none());
        drop(first);
        assert!(crate::model::claim_window(&name).is_some());
        let _ = std::fs::remove_file(crate::model::config_dir().unwrap().join("win").join(name));
    }
}

#[cfg(all(test, unix))]
mod executable_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn data_files_are_not_offered_as_executables() {
        let p = std::env::temp_dir().join(format!("dc-executable-{}", std::process::id()));
        std::fs::write(&p, "#!/bin/sh\necho version\n").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o600)).unwrap();
        assert!(!executable_file(&p));
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(executable_file(&p));
        std::fs::remove_file(p).unwrap();
    }
}

#[cfg(test)]
mod gpu_tests {
    use super::*;
    /// Issue #65: egui's panic when the device goes in the middle of a frame.
    #[test]
    fn a_lost_graphics_device_is_not_a_crash() {
        let egui = r"C:\Users\r\.cargo\registry\src\index\egui-wgpu-0.32.3\src\renderer.rs";
        assert!(is_gpu_loss(egui, "Failed to create staging buffer for index data. Index count: 13944.", false));
        assert!(is_gpu_loss(egui, "Error in Surface::present: Validation Error Parent device is lost", false));
        assert!(is_gpu_loss(egui, "anything", true));
        let gl = r"C:\cargo\eframe-0.32.3\src\native\glow_integration.rs";
        assert!(is_gpu_loss(gl, "called `Result::unwrap()` on an `Err` value: Error { raw_code: Some(0), raw_os_message: Some(\"The operation completed successfully.\"), kind: Misc }", false));
        assert!(!is_gpu_loss(gl, "called `Option::unwrap()` on a `None` value", false));
        // A real fault is still reported, also one of ours after a loss.
        assert!(!is_gpu_loss(egui, "Tried to update a texture that has not been allocated yet.", false));
        assert!(!is_gpu_loss(r"src\app\mod.rs", "index out of bounds", true));
    }
    #[test]
    fn a_device_lost_again_and_again_ends_with_opengl_then_a_report() {
        let (soon, later) = (std::time::Duration::from_secs(5), std::time::Duration::from_secs(600));
        assert_eq!(gpu_restart_plan(0, soon), Some((1, false)));
        assert_eq!(gpu_restart_plan(1, soon), Some((2, true)));
        assert_eq!(gpu_restart_plan(3, soon), None);
        assert_eq!(gpu_restart_plan(3, later), Some((1, false)));
    }
}

pub fn default_user_agent() -> &'static str {
    if cfg!(windows) {
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36"
    } else if cfg!(target_os = "macos") {
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36"
    } else {
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0 Safari/537.36"
    }
}

/// Extension files in an AppImage mount are temporary. Stage browser-loadable
/// copies in user data; macOS bundles keep the source files in Resources.
pub fn extension_directory(firefox: bool) -> Result<PathBuf, String> {
    let name = if firefox {
        "browser-extension-firefox"
    } else {
        "browser-extension"
    };
    let part = std::path::Path::new("extensions").join(name);
    let usual = dirs::data_local_dir().map(|d| d.join(crate::model::APP_SLUG).join(&part));
    let target = crate::model::beside_program(&part, usual).ok_or("No application data directory")?;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let parent = exe.parent().ok_or("No application directory")?;
    let candidates = [
        parent.join(name),
        parent.join("../Resources").join(name),
        parent.join("../lib/downloadcraft").join(name),
    ];
    if let Some(source) = candidates
        .iter()
        .find(|p| p.join("manifest.json").is_file())
    {
        fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
            std::fs::create_dir_all(to)?;
            for entry in std::fs::read_dir(from)? {
                let entry = entry?;
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    copy_tree(&entry.path(), &to.join(entry.file_name()))?;
                } else if kind.is_file() {
                    let target = to.join(entry.file_name());
                    let bytes = std::fs::read(entry.path())?;
                    if std::fs::read(&target).ok().as_deref() != Some(bytes.as_slice()) {
                        std::fs::write(target, bytes)?;
                    }
                }
            }
            Ok(())
        }
        copy_tree(source, &target).map_err(|e| e.to_string())?;
    }
    if target.join("manifest.json").is_file() {
        Ok(target)
    } else {
        Err("Extension files were not included with this build; use the browser-extension folders from the download package".into())
    }
}

#[cfg(all(test, unix))]
mod audit_tests {
    use super::*;
    #[test]
    fn audit_version_probe_drains_large_output() {
        let mut c = Command::new("python3");
        c.args(["-c", "import sys;sys.stdout.write('v' * 262144)"]);
        let out = version_output(c).expect("a noisy working tool must not deadlock");
        assert!(out.status.success());
        assert!(!out.stdout.is_empty());
    }
}

/// Parse an executable and arguments before substituting an untrusted filename.
/// Downloaded names must never become shell commands.
pub fn antivirus_command(template: &str, path: &Path) -> Result<Command,String> {
    #[cfg(unix)]
    let args=shlex::split(template).ok_or("Antivirus command has unmatched quotes")?;
    #[cfg(windows)]
    let args=windows_command_args(template)?;
    let (program,args)=args.split_first().ok_or("Antivirus command is empty")?;
    if program.is_empty() {return Err("Antivirus executable is empty".into());}
    let mut cmd=Command::new(program);
    for arg in args { cmd.arg(arg.replace("{file}",&path.to_string_lossy())); }
    #[cfg(windows)]
    {use std::os::windows::process::CommandExt;cmd.creation_flags(0x08000000);}
    cmd.stdin(std::process::Stdio::null());
    Ok(cmd)
}
#[cfg(windows)]
fn windows_command_args(template:&str) -> Result<Vec<String>,String> {
    #[link(name="shell32")]
    unsafe extern "system" {fn CommandLineToArgvW(command:*const u16,count:*mut i32)->*mut *mut u16;}
    #[link(name="kernel32")]
    unsafe extern "system" {fn LocalFree(memory:*mut std::ffi::c_void)->*mut std::ffi::c_void;}
    if template.trim().is_empty() {return Ok(Vec::new());}
    if template.contains('\0') {return Err("Antivirus command contains a null character".into());}
    let text:Vec<u16>=template.encode_utf16().chain(Some(0)).collect();
    let mut count=0;
    unsafe {
        let ptr=CommandLineToArgvW(text.as_ptr(),&mut count);
        if ptr.is_null() {return Err("Could not parse antivirus command".into());}
        let result=std::slice::from_raw_parts(ptr,count as usize).iter().map(|arg|{
            let mut len=0;while *arg.add(len)!=0 {len+=1;}
            String::from_utf16_lossy(std::slice::from_raw_parts(*arg,len))
        }).collect();
        LocalFree(ptr.cast());
        Ok(result)
    }
}
#[cfg(all(test,unix))]
mod audit_antivirus_tests {
    use super::*;
    #[test]
    fn downloaded_filename_is_passed_as_one_literal_argument() {
        let path=Path::new("/tmp/a name;$(printf HACKED)&'file'");
        for template in ["printf '%s' {file}","printf '%s' \"{file}\""] {
            let out=antivirus_command(template,path).unwrap().output().unwrap();
            assert!(out.status.success());
            assert_eq!(out.stdout,path.as_os_str().as_encoded_bytes());
        }
        assert!(antivirus_command("'unterminated",path).is_err());
    }
}

/// Keep helper descendants (notably yt-dlp's FFmpeg merger) in the same
/// cancellation scope as their parent. Closing a Windows job or a Unix group
/// prevents an orphaned merger from writing after Pause/Remove.
pub struct HelperProcessTree {
    #[cfg(unix)]
    group: i32,
    #[cfg(windows)]
    job: usize,
}
impl HelperProcessTree {
    pub fn attach(child:&tokio::process::Child) -> std::io::Result<Self> {
        #[cfg(unix)]
        { Ok(Self {group:child.id().ok_or_else(||std::io::Error::other("Helper already exited"))? as i32}) }
        #[cfg(windows)]
        unsafe {
            use windows_sys::Win32::System::JobObjects::*;
            use windows_sys::Win32::Foundation::CloseHandle;
            let job=CreateJobObjectW(std::ptr::null(),std::ptr::null());
            if job.is_null() {return Err(std::io::Error::last_os_error());}
            let mut info:JOBOBJECT_EXTENDED_LIMIT_INFORMATION=std::mem::zeroed();
            info.BasicLimitInformation.LimitFlags=JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let process=child.raw_handle().ok_or_else(||std::io::Error::other("Helper already exited"));
            let result=process.and_then(|process| {
                if SetInformationJobObject(job,JobObjectExtendedLimitInformation,(&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),std::mem::size_of_val(&info) as u32)==0
                    || AssignProcessToJobObject(job,process)==0 {
                    Err(std::io::Error::last_os_error())
                } else {Ok(())}
            });
            if let Err(e)=result {CloseHandle(job);return Err(e);}
            Ok(Self {job:job as usize})
        }
    }
}
impl Drop for HelperProcessTree {
    fn drop(&mut self) {
        #[cfg(unix)]
        unsafe {
            unsafe extern "C" {fn kill(pid:i32,signal:i32)->i32;}
            kill(-self.group,9);
        }
        #[cfg(windows)]
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.job as *mut std::ffi::c_void); }
    }
}

/// Drag files out of the app, as Explorer does: dropped on Explorer, the
/// desktop, a chat or a mail, they are copied there. Blocks until the drop
/// (the system runs the drag), so call it while the mouse button is held.
#[cfg(windows)]
pub fn drag_files_out(files: &[PathBuf]) {
    use windows_sys::Win32::System::Ole::{OleInitialize, DROPEFFECT_COPY, DROPEFFECT_LINK};
    use windows_sys::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows_sys::Win32::UI::Shell::{BHID_DataObject, ILFree, SHCreateShellItemArrayFromIDLists, SHDoDragDrop, SHParseDisplayName};
    // IID_IDataObject {0000010e-0000-0000-C000-000000000046}
    const IID_IDATAOBJECT: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x0000_010e,
        data2: 0,
        data3: 0,
        data4: [0xC0, 0, 0, 0, 0, 0, 0, 0x46],
    };
    let hwnd = crate::tray::hwnd();
    if files.is_empty() || hwnd == 0 {
        return;
    }
    unsafe {
        // Already set up by the window on this thread; harmless if so.
        use std::os::windows::ffi::OsStrExt;
        let _ = OleInitialize(std::ptr::null());
        let mut pidls: Vec<*mut ITEMIDLIST> = Vec::new();
        for f in files {
            let wide: Vec<u16> = f.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
            let mut pidl: *mut ITEMIDLIST = std::ptr::null_mut();
            if SHParseDisplayName(wide.as_ptr(), std::ptr::null_mut(), &mut pidl, 0, std::ptr::null_mut()) == 0 && !pidl.is_null() {
                pidls.push(pidl);
            }
        }
        if !pidls.is_empty() {
            let list: Vec<*const ITEMIDLIST> = pidls.iter().map(|p| *p as *const ITEMIDLIST).collect();
            let mut data: *mut std::ffi::c_void = std::ptr::null_mut();
            // The shell's own object for these files. (SHCreateDataObject
            // from full paths made one without a file list, CF_HDROP, and
            // Explorer had nothing to copy.)
            let mut array: *mut std::ffi::c_void = std::ptr::null_mut();
            if SHCreateShellItemArrayFromIDLists(list.len() as u32, list.as_ptr(), &mut array) == 0 && !array.is_null() {
                // IShellItemArray: IUnknown's three, then BindToHandler.
                type Bind = unsafe extern "system" fn(
                    *mut std::ffi::c_void,
                    *mut std::ffi::c_void,
                    *const windows_sys::core::GUID,
                    *const windows_sys::core::GUID,
                    *mut *mut std::ffi::c_void,
                ) -> i32;
                let vtbl = *(array as *const *const usize);
                let bind: Bind = std::mem::transmute(*vtbl.add(3));
                if bind(array, std::ptr::null_mut(), &BHID_DataObject, &IID_IDATAOBJECT, &mut data) != 0 {
                    data = std::ptr::null_mut();
                }
                let release: extern "system" fn(*mut std::ffi::c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
                release(array);
            }
            if !data.is_null() {
                let mut effect = 0u32;
                // No drop source of our own: the shell supplies the standard one.
                crate::linkdrop::own_drag(true);
                let _ = SHDoDragDrop(hwnd as _, data, std::ptr::null_mut(), DROPEFFECT_COPY | DROPEFFECT_LINK, &mut effect);
                crate::linkdrop::own_drag(false);
                // IUnknown::Release is the third entry of the object's table.
                let vtbl = *(data as *const *const usize);
                let release: extern "system" fn(*mut std::ffi::c_void) -> u32 = std::mem::transmute(*vtbl.add(2));
                release(data);
            }
        }
        for p in pidls {
            ILFree(p);
        }
    }
}

#[cfg(not(windows))]
pub fn drag_files_out(_files: &[PathBuf]) {}

/// Call before showing a desktop notification. macOS: tells the notification
/// library which app sends it. Without that it looks for an app named
/// "use_default", and macOS asked the user "Where is use_default?" with a
/// Choose Application window (#42).
/// False when no notification can be shown: Windows 7 and 8 have none of
/// the toasts notify-rust shows (the Windows 7 build loads that part of
/// Windows only when it is called, so calling it there would end the app).
pub fn notify_ready() -> bool {
    #[cfg(target_os = "macos")]
    {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            let _ = notify_rust::set_application("com.downloadcraft.app");
        });
    }
    #[cfg(windows)]
    if before_windows_10() {
        return false;
    }
    true
}

/// Windows 7, 8 or 8.1 (build below 10240). An unknown build counts as new.
#[cfg(windows)]
pub fn before_windows_10() -> bool {
    let b = windows_build();
    b != 0 && b < 10240
}

/// Whether the user is in a full-screen game, film or presentation, by
/// Windows' own reading (`SHQueryUserNotificationState`: busy, Direct3D
/// full screen, presentation mode). A full-screen window of Download Craft
/// itself does not count. Always false on macOS and Linux.
pub fn user_busy() -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::SHQueryUserNotificationState;
        let mut st = 0;
        // SAFETY: plain out-parameter call.
        if unsafe { SHQueryUserNotificationState(&mut st) } != 0 || !matches!(st, 2..=4) {
            return false;
        }
        return !foreground_is_ours();
    }
    #[allow(unreachable_code)]
    false
}

/// The window in front belongs to a Download Craft process (this one or
/// another copy: the main window, a progress window).
#[cfg(windows)]
fn foreground_is_ours() -> bool {
    use windows_sys::Win32::System::Threading::{OpenProcess, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    // SAFETY: Win32 calls with checked handles and a sized buffer.
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return false;
        }
        if pid == std::process::id() {
            return true;
        }
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return false;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut len) != 0;
        windows_sys::Win32::Foundation::CloseHandle(h);
        if !ok {
            return false;
        }
        let path = String::from_utf16_lossy(&buf[..len as usize]).to_lowercase();
        let name = path.rsplit(['\\', '/']).next().unwrap_or("");
        name.starts_with("download_craft")
    }
}

/// Pop-ups wait now: the user is busy (see [`user_busy`]) and Settings'
/// "Wait while I play or present" is on (ui.json `quiet_when_busy`).
pub fn quiet_now() -> bool {
    crate::model::ui_pref_bool("quiet_when_busy", true) && user_busy()
}

/// Blocks until pop-ups may show (checked every 2 s). For the threads and
/// processes that open a window or a notice by themselves.
pub fn wait_while_busy() {
    while quiet_now() {
        std::thread::sleep(std::time::Duration::from_secs(2));
    }
}

/// Whether windows should keep the OS title bar instead of painting their
/// own. The borderless window relies on DWM drawing the client area over the
/// whole frame; stripped Windows builds (Themes service off, "Micro 10" and
/// similar) still reserve the caption, so the picture lands one caption lower
/// than where clicks are read and every button answers above itself. The
/// `system_title_bar` key in ui.json wins; without it this follows the theme
/// state.
pub fn system_title_bar() -> bool {
    if std::env::var_os("DOWNLOADCRAFT_SYSTEM_FRAME").is_some_and(|v| v != "0") {
        return true;
    }
    crate::model::ui_pref_bool("system_title_bar", frame_unsupported())
}

/// The OS cannot host a borderless window cleanly: visual styles or desktop
/// composition are off.
#[cfg(windows)]
pub fn frame_unsupported() -> bool {
    #[link(name = "uxtheme")]
    extern "system" {
        fn IsThemeActive() -> i32;
    }
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmIsCompositionEnabled(enabled: *mut i32) -> i32;
    }
    let mut on = 0i32;
    // SAFETY: plain queries; `on` outlives the call.
    unsafe { IsThemeActive() == 0 || DwmIsCompositionEnabled(&mut on) != 0 || on == 0 }
}

/// Windows 10: keep the app's borderless windows free of any OS frame.
///
/// winit leaves `WS_CAPTION` and the resizing frame (`WS_THICKFRAME`) on a
/// borderless window and hides them in its own frame handling. Windows 10
/// still reserves that frame inside the window: the picture is placed past
/// it while drawn at the full window size, so a dark band runs along the top
/// and the right and bottom edges are cut off (the status bar, the Download
/// File Info buttons). Taking off only the caption (0.11.1) left the frame's
/// 7-8 px. This takes both off, so what the app draws is exactly the window.
/// Resizing still works: the app starts it from its own edges
/// (`BeginResize`), which needs no frame. winit puts the styles back when the
/// window's state changes, so this keeps watching. The Windows title bar
/// setting is left alone. Windows 11 is too, unless its window is seen
/// below a black band (some themes and theme tools, issue #43; see
/// `misplaced`). `DOWNLOADCRAFT_BORDERLESS_GUARD=0` turns all of it off.
#[cfg(windows)]
pub fn guard_borderless() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use std::sync::atomic::Ordering;
    let env = std::env::var_os("DOWNLOADCRAFT_BORDERLESS_GUARD");
    let forced = env.as_ref().is_some_and(|v| v != "0");
    if env.is_some_and(|v| v == "0") || system_title_bar() {
        return;
    }
    // Windows 11 normally hosts the borderless window cleanly, so the guard
    // waits until the window is seen sitting below a black band (`misplaced`),
    // or this PC was seen doing that before.
    if windows_build() < 22000 || forced || frame_reserved_here() {
        GUARD_ON.store(true, Ordering::SeqCst);
    }
    // These windows keep Windows' own title bar and frame: leave them whole
    // (taking their caption off left them without a title bar), but keep
    // that frame themed and in the app's colours (issue #29).
    FRAMED_PROCESS.store(std::env::args().any(|a| FRAMED_ARGS.contains(&a.as_str())), Ordering::SeqCst);
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        // Never in the middle of a move or resize: a style change there ends
        // the system's move loop and leaves the window stuck (issue #28).
        let mut gui: GUITHREADINFO = std::mem::zeroed();
        gui.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        let thread = GetWindowThreadProcessId(hwnd, std::ptr::null_mut());
        if GetGUIThreadInfo(thread, &mut gui) != 0 && gui.flags & GUI_INMOVESIZE != 0 {
            return 1;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
        // Only the app's own windows: with a system menu, never popups
        // (menus, tooltips) or child windows.
        if style & (WS_POPUP | WS_CHILD) != 0 || style & WS_SYSMENU == 0 {
            return 1;
        }
        let framed = FRAMED_PROCESS.load(Ordering::SeqCst);
        if !framed {
            watch_corners(hwnd);
        }
        if framed && style & WS_CAPTION != WS_CAPTION {
            return 1;
        }
        if !GUARD_ON.load(Ordering::SeqCst) {
            // Windows 11: look, at most every 2 s; act on two sightings in a row.
            if framed || PROBE_AT.lock().map(|t| t.elapsed() < std::time::Duration::from_secs(2)).unwrap_or(true) {
                return 1;
            }
            if let Ok(mut t) = PROBE_AT.lock() {
                *t = std::time::Instant::now();
            }
            if !misplaced(hwnd) {
                SEEN.store(0, Ordering::SeqCst);
                return 1;
            }
            if SEEN.fetch_add(1, Ordering::SeqCst) < 1 {
                return 1;
            }
            GUARD_ON.store(true, Ordering::SeqCst);
            remember_frame_reserved();
        }
        hook_frame_off(hwnd);
        keep_theme(hwnd);
        let frame = WS_CAPTION | WS_THICKFRAME;
        if framed || style & frame == 0 {
            return 1;
        }
        SetWindowLongW(hwnd, GWL_STYLE, (style & !frame) as i32);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        1
    }
    let _ = std::thread::Builder::new().name("borderless".into()).spawn(|| {
        let start = std::time::Instant::now();
        let mut theme_at = std::time::Instant::now() - std::time::Duration::from_secs(10);
        loop {
            if theme_at.elapsed() >= std::time::Duration::from_secs(2) {
                theme_at = std::time::Instant::now();
                WANT_DARK.store(app_is_dark(), Ordering::SeqCst);
            }
            // SAFETY: a plain enumeration with a callback that only reads
            // and adjusts this process's own top-level windows.
            unsafe { EnumWindows(Some(each), 0) };
            // Quick while windows are first appearing, then at ease.
            let wait = if start.elapsed().as_secs() < 5 { 20 } else { 250 };
            std::thread::sleep(std::time::Duration::from_millis(wait));
        }
    });
}

/// The frame guard is on in this process (Windows 10 always; Windows 11
/// once the window was seen misplaced).
#[cfg(windows)]
static GUARD_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
#[cfg(windows)]
static SEEN: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
#[cfg(windows)]
static PROBE_AT: std::sync::LazyLock<std::sync::Mutex<std::time::Instant>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(std::time::Instant::now()));

/// The file that says this PC reserves a frame inside borderless windows.
#[cfg(windows)]
fn frame_reserved_file() -> Option<PathBuf> {
    crate::model::config_dir().map(|d| d.join("frame_guard.txt"))
}

#[cfg(windows)]
fn frame_reserved_here() -> bool {
    frame_reserved_file().is_some_and(|p| p.exists())
}

#[cfg(windows)]
fn remember_frame_reserved() {
    if let Some(p) = frame_reserved_file() {
        let _ = std::fs::write(p, "Windows reserved a title bar inside the borderless window (black band at the top, clicks above their buttons): its frame is taken off. Delete this file to stop that.\n");
    }
}

/// Looks up a user32 function by name when it runs, so the program still
/// starts on a Windows that lacks it (Windows 7 has no `GetDpiForWindow`;
/// a direct call would stop the program loading at all).
#[cfg(windows)]
fn user32_fn(name: &'static [u8], slot: &'static std::sync::OnceLock<usize>) -> usize {
    *slot.get_or_init(|| {
        use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
        let dll: Vec<u16> = "user32.dll\0".encode_utf16().collect();
        // SAFETY: user32 is always loaded in a program with windows; the name
        // ends with a NUL.
        unsafe {
            let m = GetModuleHandleW(dll.as_ptr());
            if m.is_null() {
                return 0;
            }
            GetProcAddress(m, name.as_ptr()).map_or(0, |f| f as usize)
        }
    })
}

/// `GetWindowLongPtrW` with a pointer-sized answer on 32-bit Windows too
/// (there it is `GetWindowLongW`, which answers an i32).
#[cfg(windows)]
pub unsafe fn get_wnd_long(
    hwnd: windows_sys::Win32::Foundation::HWND,
    index: windows_sys::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX,
) -> isize {
    windows_sys::Win32::UI::WindowsAndMessaging::GetWindowLongPtrW(hwnd, index) as isize
}

/// `SetWindowLongPtrW` with a pointer-sized value on 32-bit Windows too
/// (there it is `SetWindowLongW`, which takes an i32: the same size).
#[cfg(windows)]
pub unsafe fn set_wnd_long(
    hwnd: windows_sys::Win32::Foundation::HWND,
    index: windows_sys::Win32::UI::WindowsAndMessaging::WINDOW_LONG_PTR_INDEX,
    value: isize,
) -> isize {
    windows_sys::Win32::UI::WindowsAndMessaging::SetWindowLongPtrW(hwnd, index, value as _) as isize
}

/// The screen's DPI the old way (Windows 7/8: one DPI for every screen).
#[cfg(windows)]
fn screen_dpi() -> u32 {
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetDeviceCaps, ReleaseDC, LOGPIXELSY};
    // SAFETY: the screen's DC, released at once.
    unsafe {
        let dc = GetDC(std::ptr::null_mut());
        if dc.is_null() {
            return 96;
        }
        let d = GetDeviceCaps(dc, LOGPIXELSY as _);
        ReleaseDC(std::ptr::null_mut(), dc);
        (d.max(96)) as u32
    }
}

/// A window's DPI (at least 96): `GetDpiForWindow` on Windows 10 and
/// later, the screen's DPI before.
#[cfg(windows)]
pub fn window_dpi(hwnd: windows_sys::Win32::Foundation::HWND) -> u32 {
    static F: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let f = user32_fn(b"GetDpiForWindow\0", &F);
    if f == 0 {
        return screen_dpi();
    }
    // SAFETY: the address of user32's GetDpiForWindow, which has this type.
    let get: unsafe extern "system" fn(windows_sys::Win32::Foundation::HWND) -> u32 = unsafe { std::mem::transmute(f) };
    unsafe { get(hwnd) }.max(96)
}

/// The system DPI (at least 96): `GetDpiForSystem` on Windows 10 and
/// later, the screen's DPI before.
#[cfg(windows)]
pub fn system_dpi() -> u32 {
    static F: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let f = user32_fn(b"GetDpiForSystem\0", &F);
    if f == 0 {
        return screen_dpi();
    }
    // SAFETY: the address of user32's GetDpiForSystem, which has this type.
    let get: unsafe extern "system" fn() -> u32 = unsafe { std::mem::transmute(f) };
    unsafe { get() }.max(96)
}

/// Windows 11 with some themes and theme tools (issue #43): the window
/// still keeps room for a title bar, so the app's picture sits one title
/// bar lower than where clicks are read, under a black band. Seen on screen:
/// the window's top rows are pure black while, one title bar lower, its own
/// colours show. Only checked while the window is in front at those points
/// (another window over it would give a wrong answer).
#[cfg(windows)]
unsafe fn misplaced(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::Foundation::{POINT, RECT};
    use windows_sys::Win32::Graphics::Gdi::{GetDC, GetPixel, ReleaseDC};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    if IsIconic(hwnd) != 0 || IsZoomed(hwnd) != 0 {
        return false;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(hwnd, &mut r) == 0 || r.right - r.left < 300 || r.bottom - r.top < 200 || r.left < -10000 {
        return false;
    }
    let dpi = window_dpi(hwnd) as i32;
    let caption = 31 * dpi / 96;
    let w = r.right - r.left;
    let xs = [r.left + w * 3 / 10, r.left + w / 2, r.left + w * 7 / 10];
    let ours = |x: i32, y: i32| {
        let top = WindowFromPoint(POINT { x, y });
        !top.is_null() && GetAncestor(top, GA_ROOT) == hwnd
    };
    if !xs.iter().all(|&x| ours(x, r.top + 3) && ours(x, r.top + caption + 8)) {
        return false;
    }
    let dc = GetDC(std::ptr::null_mut());
    if dc.is_null() {
        return false;
    }
    let black = |c: u32| c != u32::MAX && (c & 0xff) <= 3 && (c >> 8 & 0xff) <= 3 && (c >> 16 & 0xff) <= 3;
    let band = xs.iter().all(|&x| black(GetPixel(dc, x, r.top + 3)) && black(GetPixel(dc, x, r.top + caption / 2)));
    let below = band && xs.iter().any(|&x| {
        let c = GetPixel(dc, x, r.top + caption + 8);
        c != u32::MAX && !black(c)
    });
    ReleaseDC(std::ptr::null_mut(), dc);
    band && below
}

/// The progress host's invisible root (1x1, off the screen): out of
/// Alt+Tab, where it showed as an empty "Download Craft" entry. Marks this
/// process's visible windows of at most 2x2 pixels as tool windows.
#[cfg(windows)]
pub fn hide_tiny_windows() {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn each(hwnd: HWND, _: LPARAM) -> i32 {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() || IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut r) == 0 || r.right - r.left > 2 || r.bottom - r.top > 2 {
            return 1;
        }
        let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if ex & WS_EX_TOOLWINDOW == 0 {
            SetWindowLongW(hwnd, GWL_EXSTYLE, ((ex | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW) as i32);
        }
        1
    }
    // SAFETY: enumerates and adjusts only this process's own tiny windows.
    unsafe { EnumWindows(Some(each), 0) };
}

#[cfg(not(windows))]
pub fn hide_tiny_windows() {}

/// This process shows a window that keeps Windows' frame (Settings…).
#[cfg(windows)]
static FRAMED_PROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The app is dark (its theme, or Windows' app mode for "system").
#[cfg(windows)]
static WANT_DARK: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

#[cfg(windows)]
fn app_is_dark() -> bool {
    match crate::app::stored_theme().as_str() {
        "light" => false,
        "dark" | "amoled" => true,
        _ => crate::tray_menu::windows_apps_dark(),
    }
}

#[cfg(windows)]
static FRAME_HOOKS: std::sync::Mutex<Vec<(usize, isize)>> = std::sync::Mutex::new(Vec::new());

/// The app's window procedure in front of winit's, on Windows 10:
///
/// - Borderless windows: winit puts the caption and resizing frame back
///   whenever the window's state changes (a file dialog disables it,
///   another program takes the focus); they are stripped from every style
///   change before it happens.
/// - Borderless windows: when the window gains or loses the focus, winit
///   hands `WM_NCACTIVATE` to Windows, which repainted a title bar over the
///   app (issue #29, while Add torrent, Batch or Add a theme file had a
///   dialog open, and a flicker on Open folder). It is passed on with
///   `lParam = -1`, Windows' "do not repaint the frame".
/// - All windows: after a Windows setting changes (light/dark app mode),
///   winit picks the visual style again, so the app's is put back.
#[cfg(windows)]
unsafe fn hook_frame_off(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let borderless = GUARD_ON.load(std::sync::atomic::Ordering::Relaxed) && !FRAMED_PROCESS.load(std::sync::atomic::Ordering::Relaxed);
        let main = hwnd as isize == crate::tray::hwnd();
        let parked = main && crate::tray::is_parked();
        // In the tray the window stays where it was parked, never minimized:
        // a minimized borderless tool window shows as a tiny strip at the
        // bottom of the screen and runs no frames.
        if parked && msg == WM_SYSCOMMAND && (wp & 0xFFF0) as u32 == SC_MINIMIZE {
            return 0;
        }
        if parked && msg == WM_WINDOWPOSCHANGING {
            let pos = lp as *mut WINDOWPOS;
            if !pos.is_null() && (*pos).flags & SWP_NOMOVE == 0 && (*pos).x > -32000 + 64 {
                (*pos).x = -32000;
                (*pos).y = -32000;
            }
        }
        let mut lp = lp;
        if borderless && msg == WM_STYLECHANGING && wp as i32 == GWL_STYLE {
            let ss = lp as *mut STYLESTRUCT;
            if !ss.is_null() && (*ss).styleNew & (WS_POPUP | WS_CHILD) == 0 {
                (*ss).styleNew &= !(WS_CAPTION | WS_THICKFRAME);
            }
        }
        if borderless && msg == WM_NCACTIVATE {
            lp = -1;
        }
        // Windows paints its "Basic" title bar itself when the compositor
        // does not draw the frame (a borderless window): on these messages
        // and the two undocumented ones Windows 10 sends to draw the caption
        // and the frame (WM_NCUAHDRAWCAPTION, WM_NCUAHDRAWFRAME). A
        // borderless window has no frame to paint.
        if borderless && matches!(msg, WM_NCPAINT | 0x00AE | 0x00AF) {
            return 0;
        }
        let old = FRAME_HOOKS
            .lock()
            .ok()
            .and_then(|h| h.iter().find(|(w, _)| *w == hwnd as usize).map(|(_, p)| *p))
            .unwrap_or(0);
        if msg == WM_NCDESTROY {
            if let Ok(mut h) = FRAME_HOOKS.lock() {
                h.retain(|(w, _)| *w != hwnd as usize);
            }
            if let Ok(mut t) = THEMED.lock() {
                t.retain(|(w, _)| *w != hwnd as usize);
            }
            if let Ok(mut q) = SQUARE.lock() {
                q.retain(|w| *w != hwnd as usize);
            }
        }
        if old == 0 {
            return DefWindowProcW(hwnd, msg, wp, lp);
        }
        let call = |lp: LPARAM| {
            // SAFETY: `old` is the window's previous procedure.
            CallWindowProcW(Some(std::mem::transmute::<isize, unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT>(old)), hwnd, msg, wp, lp)
        };
        // Setting the title or the icon makes Windows repaint the caption
        // at once (a Basic title bar over the app): it is done with the
        // window marked hidden for that moment, which skips the painting.
        // Only while it still has a caption: once the frame is stripped there
        // is nothing to paint, and the hidden blink showed as the whole
        // window flickering on Windows 10 with Direct3D, every time the
        // progress window's title ("38%-…") changed (issue #45).
        if borderless && (msg == WM_SETTEXT || msg == WM_SETICON) {
            let style = GetWindowLongW(hwnd, GWL_STYLE) as u32;
            if style & WS_VISIBLE != 0 && style & WS_CAPTION != 0 {
                SetWindowLongW(hwnd, GWL_STYLE, (style & !WS_VISIBLE) as i32);
                let r = call(lp);
                SetWindowLongW(hwnd, GWL_STYLE, style as i32);
                return r;
            }
        }
        // Bursts: a shelf or app bar re-placing itself sends "a setting
        // changed" (the work area) and "the display changed" ten times a
        // second, for minutes. Each one is held until 150 ms pass without
        // another, and at most one a second gets through meanwhile.
        if matches!(msg, WM_SETTINGCHANGE | WM_DISPLAYCHANGE) && !CALM_DELIVERING.get() {
            let text = if msg == WM_SETTINGCHANGE && lp != 0 { Some(wide_copy(lp as *const u16)) } else { None };
            let deliver_now = CALM_PENDING.lock().map(|mut held| {
                let at = held.iter().position(|h| h.hwnd == hwnd as usize && h.msg == msg);
                match at {
                    Some(i) if held[i].since.elapsed() >= std::time::Duration::from_secs(1) => {
                        held.remove(i);
                        true
                    }
                    Some(i) => {
                        held[i].wp = wp;
                        held[i].lp = lp;
                        held[i].text = text;
                        false
                    }
                    None => {
                        held.push(Held { hwnd: hwnd as usize, msg, wp, lp, text, since: std::time::Instant::now() });
                        false
                    }
                }
            }).unwrap_or(true);
            if !deliver_now {
                SetTimer(hwnd, CALM_TIMER + msg as usize, 150, None);
                return 0;
            }
        }
        if msg == WM_TIMER && (wp == CALM_TIMER + WM_SETTINGCHANGE as usize || wp == CALM_TIMER + WM_DISPLAYCHANGE as usize) {
            KillTimer(hwnd, wp);
            let m = (wp - CALM_TIMER) as u32;
            let held = CALM_PENDING.lock().ok().and_then(|mut held| {
                let i = held.iter().position(|h| h.hwnd == hwnd as usize && h.msg == m)?;
                Some(held.remove(i))
            });
            if let Some(h) = held {
                let lp = h.text.as_ref().map(|t| t.as_ptr() as LPARAM).unwrap_or(h.lp);
                CALM_DELIVERING.set(true);
                proc(hwnd, m, h.wp, lp);
                CALM_DELIVERING.set(false);
            }
            return 0;
        }
        // A freeze report names what the window was doing: a frame (the
        // app's own steps, then "showing the frame") or one of Windows'
        // messages; between them it waits for the next message.
        let label = match msg {
            WM_PAINT => None,
            WM_SETTINGCHANGE => Some("handling a Windows message (a setting changed)"),
            WM_DISPLAYCHANGE => Some("handling a Windows message (the display changed)"),
            WM_DPICHANGED => Some("handling a Windows message (the screen scale changed)"),
            WM_WINDOWPOSCHANGING | WM_WINDOWPOSCHANGED | WM_SIZE | WM_MOVE | WM_GETMINMAXINFO | WM_NCCALCSIZE => {
                Some("handling a Windows message (the window moved or changed size)")
            }
            WM_SYSCOMMAND => Some("handling a Windows message (a window command)"),
            WM_THEMECHANGED | WM_DWMCOLORIZATIONCOLORCHANGED | WM_STYLECHANGING | WM_STYLECHANGED => {
                Some("handling a Windows message (the window's style)")
            }
            _ => Some("handling a Windows message"),
        };
        if main {
            if let Some(l) = label {
                crate::crash::step(l);
            }
        }
        let r = call(lp);
        if main {
            crate::crash::step("waiting for Windows messages");
        }
        // Maximized: square corners and no border line. Windows 11 rounds
        // a window without a frame (ours, once stripped) even when it
        // fills the screen, which left rounded top corners and a thin
        // border on a maximized window. Restored: Windows' own again.
        if msg == WM_SIZE && (wp as u32 == SIZE_MAXIMIZED || wp as u32 == SIZE_RESTORED) {
            square_when_maximized(hwnd, wp as u32 == SIZE_MAXIMIZED);
        }
        let work_area = msg == WM_SETTINGCHANGE && wp as u32 == SPI_SETWORKAREA;
        // Re-theme after a real setting change (light/dark), never on a
        // work-area change: that redid the theme and redrew the frame
        // (SWP_FRAMECHANGED: a resize and a new frame) on every message.
        if msg == WM_SETTINGCHANGE && GUARD_ON.load(std::sync::atomic::Ordering::Relaxed) && !work_area {
            if let Ok(mut t) = THEMED.lock() {
                t.retain(|(w, _)| *w != hwnd as usize);
            }
            keep_theme(hwnd);
        }
        // The work area or the display changed: an on-screen main window
        // must still be a usable size on its monitor.
        if main && !parked && (work_area || msg == WM_DISPLAYCHANGE) {
            fit_on_screen(hwnd as isize);
        }
        r
    }
    let Ok(mut hooks) = FRAME_HOOKS.lock() else { return };
    if hooks.iter().any(|(w, _)| *w == hwnd as usize) {
        return;
    }
    let old = get_wnd_long(hwnd, GWLP_WNDPROC);
    if old == 0 || old == proc as *const () as usize as isize {
        return;
    }
    // Recorded before the swap, so the first message already finds it.
    hooks.push((hwnd as usize, old));
    drop(hooks);
    if set_wnd_long(hwnd, GWLP_WNDPROC, proc as *const () as usize as isize) == 0 {
        if let Ok(mut h) = FRAME_HOOKS.lock() {
            h.retain(|(w, _)| *w != hwnd as usize);
        }
    }
}

/// Windows whose corners are square now (maximized): a restore puts
/// Windows' rounding back once, not on every resize.
#[cfg(windows)]
static SQUARE: std::sync::Mutex<Vec<usize>> = std::sync::Mutex::new(Vec::new());

#[cfg(windows)]
unsafe fn square_when_maximized(hwnd: windows_sys::Win32::Foundation::HWND, maximized: bool) {
    use windows_sys::Win32::Foundation::HWND;
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    // Corner preferences and border colours exist from Windows 11 on.
    if windows_build() < 22000 {
        return;
    }
    let Ok(mut sq) = SQUARE.lock() else { return };
    let was = sq.contains(&(hwnd as usize));
    if was == maximized {
        return;
    }
    if maximized {
        sq.push(hwnd as usize);
    } else {
        sq.retain(|w| *w != hwnd as usize);
    }
    drop(sq);
    // DWMWA_WINDOW_CORNER_PREFERENCE (33): DWMWCP_DONOTROUND 1, ROUND 2
    // (what these windows report before any change).
    // DWMWA_BORDER_COLOR (34): DWMWA_COLOR_NONE, DWMWA_COLOR_DEFAULT.
    let (corner, border): (u32, u32) = if maximized { (1, 0xFFFF_FFFE) } else { (2, 0xFFFF_FFFF) };
    DwmSetWindowAttribute(hwnd, 33, &corner as *const u32 as *const _, 4);
    DwmSetWindowAttribute(hwnd, 34, &border as *const u32 as *const _, 4);
}

/// A setting/display change held back while more of them arrive.
#[cfg(windows)]
struct Held {
    hwnd: usize,
    msg: u32,
    wp: usize,
    lp: isize,
    /// WM_SETTINGCHANGE's text (the setting's name), copied: the sender's
    /// pointer is only good during its own call.
    text: Option<Vec<u16>>,
    since: std::time::Instant,
}

#[cfg(windows)]
static CALM_PENDING: std::sync::Mutex<Vec<Held>> = std::sync::Mutex::new(Vec::new());
#[cfg(windows)]
const CALM_TIMER: usize = 0xDC00_0000;
#[cfg(windows)]
thread_local! {
    static CALM_DELIVERING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// A copy of a zero-ended UTF-16 string (at most 1024 units), with its zero.
#[cfg(windows)]
unsafe fn wide_copy(p: *const u16) -> Vec<u16> {
    let mut v = Vec::new();
    for i in 0..1024 {
        let c = *p.add(i);
        v.push(c);
        if c == 0 {
            return v;
        }
    }
    v.push(0);
    v
}

/// The main window's message calming (see `hook_frame_off`), on every
/// Windows version. Called once the window exists.
#[cfg(windows)]
pub fn calm_messages(hwnd: isize) {
    if std::env::var_os("DOWNLOADCRAFT_BORDERLESS_GUARD").is_some_and(|v| v == "0") {
        return;
    }
    // SAFETY: this process's own window; the hook keeps the old procedure.
    unsafe { hook_frame_off(hwnd as windows_sys::Win32::Foundation::HWND) }
}

#[cfg(not(windows))]
pub fn calm_messages(_hwnd: isize) {}

/// Keep a restored main window usable on its monitor: when it is smaller
/// than the app's least size (a minimized strip, a squeeze by a work-area
/// change) or mostly off the work area, size and move it inside the
/// monitor's current work area. Leaves maximized, minimized and parked
/// windows alone, and a window that fits is not touched (no resize loop).
#[cfg(windows)]
pub fn fit_on_screen(hwnd: isize) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let h = hwnd as windows_sys::Win32::Foundation::HWND;
    // SAFETY: plain queries and one move of this process's own window.
    unsafe {
        if h.is_null() || IsIconic(h) != 0 || IsZoomed(h) != 0 {
            return;
        }
        let mut r: RECT = std::mem::zeroed();
        if GetWindowRect(h, &mut r) == 0 || r.left <= -10000 {
            return;
        }
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return;
        }
        let work = mi.rcWork;
        let (ww, wh) = (work.right - work.left, work.bottom - work.top);
        if ww < 200 || wh < 150 {
            return;
        }
        let dpi = window_dpi(h) as i32;
        let (min_w, min_h) = ((640 * dpi / 96).min(ww), (400 * dpi / 96).min(wh));
        let (w0, h0) = (r.right - r.left, r.bottom - r.top);
        let shown = r.right.min(work.right) - r.left.max(work.left);
        let tiny = w0 < min_w || h0 < min_h;
        let off = shown < 120 || r.top < work.top || r.top > work.bottom - 40;
        if !tiny && !off {
            return;
        }
        let (w, hh) = if tiny {
            // Back to the app's normal size (920x500), within the work area.
            ((920 * dpi / 96).min(ww), (500 * dpi / 96).min(wh))
        } else {
            (w0.min(ww), h0.min(wh))
        };
        let x = r.left.clamp(work.left, work.right - w);
        let y = r.top.clamp(work.top, work.bottom - hh);
        SetWindowPos(h, std::ptr::null_mut(), x, y, w, hh, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

#[cfg(not(windows))]
pub fn fit_on_screen(_hwnd: isize) {}

/// Windows whose visual style was set, and for which colour.
#[cfg(windows)]
static THEMED: std::sync::Mutex<Vec<(usize, bool)>> = std::sync::Mutex::new(Vec::new());

/// The window is drawn with visual styles (not Windows' classic look).
#[cfg(windows)]
unsafe fn has_visual_style(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    use windows_sys::Win32::UI::Controls::{CloseThemeData, OpenThemeData};
    let class: Vec<u16> = "WINDOW\0".encode_utf16().collect();
    let t = OpenThemeData(hwnd, class.as_ptr());
    if t == 0 {
        return false;
    }
    CloseThemeData(t);
    true
}

/// Keep a window themed and in the app's colours. When Windows' app mode is
/// light, winit gives its windows an empty visual style name, which is
/// Windows' classic look: Settings got a grey classic frame with boxed
/// buttons, and a borderless window's classic title bar was painted over
/// the app (issue #29). The window gets Windows' own style back ("Explorer",
/// "DarkMode_Explorer" when the app is dark) and a matching dark or light
/// frame, set once per colour and again whenever it lost its style.
#[cfg(windows)]
unsafe fn keep_theme(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::Controls::SetWindowTheme;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    #[link(name = "dwmapi")]
    extern "system" {
        fn DwmSetWindowAttribute(hwnd: HWND, attr: u32, value: *const core::ffi::c_void, size: u32) -> i32;
    }
    let dark = WANT_DARK.load(std::sync::atomic::Ordering::SeqCst);
    let current = THEMED.lock().ok().and_then(|t| t.iter().find(|(w, _)| *w == hwnd as usize).map(|(_, d)| *d));
    if current == Some(dark) && has_visual_style(hwnd) {
        return;
    }
    if let Ok(mut t) = THEMED.lock() {
        t.retain(|(w, _)| *w != hwnd as usize);
        t.push((hwnd as usize, dark));
    }
    let name: Vec<u16> = if dark { "DarkMode_Explorer\0" } else { "Explorer\0" }.encode_utf16().collect();
    SetWindowTheme(hwnd, name.as_ptr(), std::ptr::null());
    let on: u32 = dark as u32;
    // 20 since Windows 10 20H1; 19 before it.
    let attr = if windows_build() >= 18985 { 20 } else { 19 };
    DwmSetWindowAttribute(hwnd, attr, &on as *const u32 as *const _, 4);
    // Windows with Windows' frame (Settings…): the compositor always draws
    // it (DWMWA_NCRENDERING_POLICY = DWMNCRP_ENABLED), never the Basic
    // frame Windows 10 fell back to (issue #29).
    if FRAMED_PROCESS.load(std::sync::atomic::Ordering::SeqCst) {
        let enabled: u32 = 2;
        DwmSetWindowAttribute(hwnd, 2, &enabled as *const u32 as *const _, 4);
    }
    // Redraw the frame now, not at the next activation.
    SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
}

#[cfg(not(windows))]
pub fn guard_borderless() {}

/// Wake the computer from sleep at `unix_secs` (the scheduler's start).
/// Windows: a resume wake timer, kept for the life of the app. Elsewhere
/// waking needs root (rtcwake, pmset): not done.
#[cfg(windows)]
pub fn arm_wake_timer(unix_secs: i64) -> Result<(), String> {
    use windows_sys::Win32::System::Threading::{CreateWaitableTimerW, SetWaitableTimer};
    static TIMER: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    // SAFETY: a plain manual-reset timer, created once and kept open.
    let h = *TIMER.get_or_init(|| unsafe { CreateWaitableTimerW(std::ptr::null(), 1, std::ptr::null()) } as usize);
    if h == 0 {
        return Err("no timer".into());
    }
    // Absolute times are 100 ns intervals since 1601-01-01 (UTC).
    let due: i64 = (unix_secs + 11_644_473_600) * 10_000_000;
    // SAFETY: valid handle; `due` outlives the call; no completion routine.
    let ok = unsafe { SetWaitableTimer(h as _, &due, 0, None, std::ptr::null(), 1) };
    if ok == 0 {
        return Err(std::io::Error::last_os_error().to_string());
    }
    WAKE_TIMER.store(h, std::sync::atomic::Ordering::SeqCst);
    Ok(())
}

#[cfg(windows)]
static WAKE_TIMER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Stop the wake-up set by [`arm_wake_timer`].
#[cfg(windows)]
pub fn cancel_wake_timer() {
    use windows_sys::Win32::System::Threading::CancelWaitableTimer;
    let h = WAKE_TIMER.load(std::sync::atomic::Ordering::SeqCst);
    if h != 0 {
        // SAFETY: the timer handle created above.
        unsafe { CancelWaitableTimer(h as _) };
    }
}

#[cfg(not(windows))]
pub fn arm_wake_timer(_unix_secs: i64) -> Result<(), String> {
    Err("waking the computer is only available on Windows".into())
}

#[cfg(not(windows))]
pub fn cancel_wake_timer() {}

/// Keep the computer from going to sleep while `on` (the display may still
/// turn off). Called from the window's thread.
#[cfg(windows)]
pub fn keep_system_awake(on: bool) {
    use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
    // SAFETY: a plain request about this thread.
    unsafe { SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS }) };
}

#[cfg(not(windows))]
pub fn keep_system_awake(_on: bool) {}

/// Move the window under the mouse (a press on a custom title bar).
///
/// On Windows the move is started here with the system's own move command
/// (`SC_MOVE` from the caption), not through winit: winit marks a window as
/// "being dragged" and clears the mark only when Windows reports the move
/// loop ending. A request that never started a loop (a resize asked of a
/// window without a sizing frame, a style change racing the press) left the
/// mark set, and every later drag and resize was ignored: the window stayed
/// stuck where it was (issue #28). The system command has no such state.
pub fn start_drag(ctx: &egui::Context) {
    // Only while the mouse button is still held (issue #38). On a slow
    // frame a quick click on the title bar is already over when the app
    // sees it; a move started then has no button to end it, so Windows
    // glued the window to the mouse until the next click.
    if !primary_button_held(ctx) {
        return;
    }
    #[cfg(windows)]
    if let Some(hwnd) = active_window() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_SYSCOMMAND};
        const SC_DRAGMOVE: usize = 0xF012; // SC_MOVE | HTCAPTION
        // SAFETY: our own window; the message is handled on its thread.
        unsafe {
            ReleaseCapture();
            PostMessageW(hwnd, WM_SYSCOMMAND, SC_DRAGMOVE, 0);
        }
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
}

/// Resize the window from one of its edges or corners (see [`start_drag`]).
/// The system's size command works on windows without a sizing frame too.
pub fn begin_resize(ctx: &egui::Context, dir: egui::viewport::ResizeDirection) {
    #[cfg(windows)]
    if let Some(hwnd) = active_window() {
        use egui::viewport::ResizeDirection as D;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::ReleaseCapture;
        use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_SYSCOMMAND};
        // SC_SIZE plus the edge (WMSZ_LEFT = 1 … WMSZ_BOTTOMRIGHT = 8).
        let edge: usize = match dir {
            D::West => 1,
            D::East => 2,
            D::North => 3,
            D::NorthWest => 4,
            D::NorthEast => 5,
            D::South => 6,
            D::SouthWest => 7,
            D::SouthEast => 8,
        };
        // SAFETY: our own window; the message is handled on its thread.
        unsafe {
            ReleaseCapture();
            PostMessageW(hwnd, WM_SYSCOMMAND, 0xF000 + edge, 0);
        }
        return;
    }
    ctx.send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
}

/// Whether the primary mouse button is down right now: asked of Windows
/// (what the mouse is doing now, not what this frame's input said), with
/// swapped buttons honoured; elsewhere, egui's own state.
fn primary_button_held(ctx: &egui::Context) -> bool {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_SWAPBUTTON};
        let _ = ctx;
        // SAFETY: plain queries.
        unsafe {
            let key = if GetSystemMetrics(SM_SWAPBUTTON) != 0 { VK_RBUTTON } else { VK_LBUTTON };
            (GetAsyncKeyState(key as i32) as u16 & 0x8000) != 0
        }
    }
    #[cfg(not(windows))]
    {
        ctx.input(|i| i.pointer.primary_down())
    }
}

/// This thread's active window: the one the user just pressed on (each of
/// the app's windows runs on its own process's UI thread).
#[cfg(windows)]
fn active_window() -> Option<windows_sys::Win32::Foundation::HWND> {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow;
    // SAFETY: a plain query about the calling thread.
    let h = unsafe { GetActiveWindow() };
    (!h.is_null()).then_some(h)
}

/// Windows' build number (22000 and up is Windows 11); 0 if unknown.
#[cfg(windows)]
pub fn windows_build() -> u32 {
    #[repr(C)]
    struct OsVersionInfo {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        csd: [u16; 128],
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfo) -> i32;
    }
    static BUILD: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *BUILD.get_or_init(|| {
        let mut info = OsVersionInfo { size: std::mem::size_of::<OsVersionInfo>() as u32, major: 0, minor: 0, build: 0, platform: 0, csd: [0; 128] };
        // SAFETY: a correctly sized struct the call fills in. RtlGetVersion
        // reports the real version (GetVersionEx lies without a manifest).
        if unsafe { RtlGetVersion(&mut info) } == 0 { info.build } else { 0 }
    })
}

#[cfg(not(windows))]
pub fn frame_unsupported() -> bool {
    // Android: one full-screen window, no window buttons to draw.
    cfg!(target_os = "android")
}


/// Seconds since the last mouse or keyboard input (0 where unknown).
#[cfg(windows)]
pub fn idle_secs() -> u64 {
    use windows_sys::Win32::System::SystemInformation::GetTickCount;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    let mut li = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: a correctly sized struct the call fills in.
    if unsafe { GetLastInputInfo(&mut li) } == 0 {
        return 0;
    }
    let now = unsafe { GetTickCount() };
    (now.wrapping_sub(li.dwTime) / 1000) as u64
}

#[cfg(not(windows))]
pub fn idle_secs() -> u64 {
    0
}



#[cfg(test)]
mod launch_path_tests {
    #[test]
    fn a_renamed_old_copy_starts_the_current_program() {
        let dir = std::env::temp_dir().join(format!("dc_launch_{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let name = if cfg!(windows) { "download_craft.exe" } else { "download_craft" };
        let old = dir.join(if cfg!(windows) { "download_craft.old123.exe" } else { "download_craft.old123" });
        std::fs::write(&old, b"old").unwrap();
        // No current program beside it: the running file itself.
        assert_eq!(super::current_program(&old), old);
        std::fs::write(dir.join(name), b"new").unwrap();
        assert_eq!(super::current_program(&old), dir.join(name));
        // The current program, or another program entirely: itself.
        assert_eq!(super::current_program(&dir.join(name)), dir.join(name));
        let other = dir.join("cargo-test-runner.exe");
        assert_eq!(super::current_program(&other), other);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// macOS marks files a downloaded app writes, and then refuses to run them.
/// Only for helpers the app fetched and whose checksum it just checked.
pub fn unquarantine(path: &std::path::Path) {
    #[cfg(target_os = "macos")]
    let _ = std::process::Command::new("/usr/bin/xattr").args(["-d", "com.apple.quarantine"]).arg(path).stderr(std::process::Stdio::null()).status();
    #[cfg(not(target_os = "macos"))]
    let _ = path;
}

/// A file or folder picker whose button was pressed (`pressed`). A desktop's
/// waits right here. Android's picker takes the whole screen, and Android
/// waits for this thread to let go of the screen before it goes on: waiting
/// here for the picker locked both (a black screen after choosing a folder).
/// So there it is asked on its own thread, and a later frame gets the answer:
/// call this in every frame the button is drawn in, with an `id` of its own.
pub(crate) fn ask_path(
    ctx: &eframe::egui::Context,
    id: &str,
    pressed: bool,
    ask: impl FnOnce() -> Option<std::path::PathBuf> + Send + 'static,
) -> Option<std::path::PathBuf> {
    if !cfg!(target_os = "android") {
        let _ = (ctx, id);
        return if pressed { ask() } else { None };
    }
    ask_on_a_thread(ctx, id, pressed, ask)
}

/// Whose picker is open, and its answer once it is there.
static ASKED: std::sync::Mutex<Option<(String, Option<Option<std::path::PathBuf>>)>> = std::sync::Mutex::new(None);

fn ask_on_a_thread(
    ctx: &eframe::egui::Context,
    id: &str,
    pressed: bool,
    ask: impl FnOnce() -> Option<std::path::PathBuf> + Send + 'static,
) -> Option<std::path::PathBuf> {
    let mut asked = ASKED.lock().unwrap_or_else(|e| e.into_inner());
    if asked.as_ref().is_some_and(|(who, answer)| who == id && answer.is_some()) {
        return asked.take().and_then(|(_, answer)| answer.flatten());
    }
    // One at a time: a second press while a picker is open does nothing. An
    // answer nobody came for (its page was closed) makes room.
    if pressed && asked.as_ref().is_none_or(|(_, answer)| answer.is_some()) {
        *asked = Some((id.to_string(), None));
        drop(asked);
        let ctx = ctx.clone();
        crate::threads::go(move || {
            let answer = std::panic::catch_unwind(std::panic::AssertUnwindSafe(ask)).ok().flatten();
            if let Some((_, slot)) = ASKED.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
                *slot = Some(answer);
            }
            ctx.request_repaint();
        });
    }
    None
}

#[cfg(test)]
#[test]
fn a_picker_on_its_own_thread_answers_in_a_later_frame() {
    let ctx = eframe::egui::Context::default();
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let folder = || Some(std::path::PathBuf::from("chosen"));
    // Pressed: nothing yet, and the frame is not held up.
    assert_eq!(ask_on_a_thread(&ctx, "a", true, move || { let _ = rx.recv(); folder() }), None);
    // A second picker does not open over it.
    assert_eq!(ask_on_a_thread(&ctx, "b", true, || panic!("opened twice")), None);
    assert_eq!(ask_on_a_thread(&ctx, "a", false, folder), None);
    tx.send(()).unwrap();
    let mut got = None;
    for _ in 0..200 {
        assert_eq!(ask_on_a_thread(&ctx, "b", false, folder), None, "another row got the answer");
        got = ask_on_a_thread(&ctx, "a", false, folder);
        if got.is_some() { break; }
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(got, folder());
    // Given once.
    assert_eq!(ask_on_a_thread(&ctx, "a", false, folder), None);
}
