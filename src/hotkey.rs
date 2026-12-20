//! A global show/hide key for the main window (Settings: "Show / hide key",
//! `hotkey` in ui.json; "" = off). A thread registers it with Windows and
//! re-registers when the setting changes; a press either brings the window
//! forward or, when it is already in front, sends it to the tray. The frame
//! loop does the work (`take_hide_request`, `tray::request_show`).

use std::sync::atomic::{AtomicBool, Ordering};

/// The keys offered in Settings (the first is the default).
pub const CHOICES: &[&str] = &["Ctrl+Alt+D", "Ctrl+Shift+D", "Ctrl+Alt+J", "Alt+Shift+D", "Win+Alt+D", ""];

static HIDE: AtomicBool = AtomicBool::new(false);

/// True once, when the key asked to hide the window.
pub fn take_hide_request() -> bool {
    HIDE.swap(false, Ordering::SeqCst)
}

/// The key set in Settings ("" = off).
pub fn current() -> String {
    crate::model::ui_pref_str("hotkey", CHOICES[0])
}

/// "Ctrl+Alt+D" → (modifiers, virtual key), for RegisterHotKey.
#[cfg_attr(not(windows), allow(dead_code))]
fn parse(s: &str) -> Option<(u32, u32)> {
    let (mut mods, mut key) = (0u32, None);
    for part in s.split('+').map(|p| p.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "CTRL" | "CONTROL" => mods |= 0x0002,
            "ALT" => mods |= 0x0001,
            "SHIFT" => mods |= 0x0004,
            "WIN" => mods |= 0x0008,
            k if k.len() == 1 && k.as_bytes()[0].is_ascii_alphanumeric() => key = Some(k.as_bytes()[0] as u32),
            k if k.starts_with('F') && k[1..].parse::<u32>().is_ok_and(|n| (1..=12).contains(&n)) => {
                key = Some(0x70 + k[1..].parse::<u32>().ok()? - 1)
            }
            _ => return None,
        }
    }
    // MOD_NOREPEAT: holding the keys down is one press.
    key.filter(|_| mods != 0).map(|k| (mods | 0x4000, k))
}

/// Start the key's thread (main app only, once).
#[cfg(windows)]
pub fn start() {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY};
    std::thread::spawn(|| {
        const ID: i32 = 0x4443; // "DC"
        let mut registered: Option<String> = None;
        let mut checked = std::time::Instant::now() - std::time::Duration::from_secs(10);
        loop {
            if checked.elapsed() >= std::time::Duration::from_secs(2) {
                checked = std::time::Instant::now();
                let want = current();
                if registered.as_deref() != Some(want.as_str()) {
                    // SAFETY: a hotkey of this thread (no window), by id.
                    unsafe {
                        UnregisterHotKey(std::ptr::null_mut(), ID);
                    }
                    if let Some((mods, vk)) = parse(&want) {
                        // SAFETY: as above; fails when another program has the key.
                        let ok = unsafe { RegisterHotKey(std::ptr::null_mut(), ID, mods, vk) } != 0;
                        if !ok {
                            eprintln!("Show/hide key {want} is taken by another program.");
                        }
                    }
                    registered = Some(want);
                }
            }
            // SAFETY: reads this thread's own message queue into a local MSG.
            let mut msg: MSG = unsafe { std::mem::zeroed() };
            while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                if msg.message == WM_HOTKEY && msg.wParam as i32 == ID {
                    let main = crate::tray::hwnd();
                    // SAFETY: plain query of the foreground window.
                    let front = unsafe { GetForegroundWindow() } as isize;
                    if main != 0 && front == main && !crate::tray::is_parked() {
                        HIDE.store(true, Ordering::SeqCst);
                        crate::tray::nudge_paint();
                    } else {
                        crate::tray::request_show();
                    }
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    });
}

#[cfg(not(windows))]
pub fn start() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_read() {
        assert_eq!(parse("Ctrl+Alt+D"), Some((0x4003, b'D' as u32)));
        assert_eq!(parse("win + shift + f5"), Some((0x400C, 0x74)));
        assert_eq!(parse("D"), None, "a modifier is needed");
        assert_eq!(parse(""), None);
        assert!(CHOICES.iter().filter(|c| !c.is_empty()).all(|c| parse(c).is_some()));
    }
}
