//! The icon in the notification area on Linux (issue #76).
//!
//! A StatusNotifierItem over D-Bus: KDE, Xfce, Cinnamon, MATE, LXQt and most
//! panels show it by themselves; GNOME needs its AppIndicator extension (on by
//! default in Ubuntu). No GTK and no second event loop. A left click brings
//! the window up, a right click opens the same menu as on Windows.
//!
//! Nothing here runs on the window's thread: a desktop that answers slowly
//! must not hold the window up.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::StandardItem;
use ksni::MenuItem;

/// One row of the menu.
#[derive(Clone)]
pub struct Entry {
    /// What a click does ("tray-show"...).
    pub id: String,
    pub label: String,
    pub enabled: bool,
    /// `ICON_PX` square RGBA picture (straight alpha).
    pub icon: Option<Vec<u8>>,
    /// A line between groups (id and label unused).
    pub separator: bool,
}

pub const ICON_PX: u32 = 32;

static ENTRIES: Mutex<Vec<Entry>> = Mutex::new(Vec::new());
static TIP: Mutex<String> = Mutex::new(String::new());
static HANDLE: Mutex<Option<Handle<Item>>> = Mutex::new(None);
/// The desktop has a tray, and our icon is in it.
static ONLINE: AtomicBool = AtomicBool::new(false);
/// The desktop said it has no tray (yet).
static GONE: AtomicBool = AtomicBool::new(false);
static STARTING: AtomicBool = AtomicBool::new(false);
static WANTED: AtomicBool = AtomicBool::new(false);
static TRIED: Mutex<Option<Instant>> = Mutex::new(None);

pub fn online() -> bool {
    ONLINE.load(Ordering::SeqCst)
}

/// The rows the next right click shows.
pub fn set_entries(entries: Vec<Entry>) {
    if let Ok(mut e) = ENTRIES.lock() {
        *e = entries;
    }
}

struct Item;

impl ksni::Tray for Item {
    fn id(&self) -> String {
        "com.downloadcraft.app".into()
    }
    fn title(&self) -> String {
        "Download Craft".into()
    }
    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        icons()
    }
    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: TIP.lock().map(|t| t.clone()).unwrap_or_default(), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32, token: Option<String>) {
        click("tray-show", token);
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        let entries = ENTRIES.lock().map(|e| e.clone()).unwrap_or_default();
        entries
            .into_iter()
            .map(|e| {
                if e.separator {
                    return MenuItem::Separator;
                }
                let id = e.id;
                StandardItem {
                    // One underscore marks an access key, two are a real one.
                    label: e.label.replace('_', "__"),
                    enabled: e.enabled,
                    icon_data: e.icon.and_then(png).unwrap_or_default(),
                    activate: Box::new(move |_: &mut Self, token| click(&id, token)),
                    ..Default::default()
                }
                .into()
            })
            .collect()
    }
    fn tray_available(&self) {
        GONE.store(false, Ordering::SeqCst);
        ONLINE.store(true, Ordering::SeqCst);
        crate::tray::nudge_paint();
    }
    fn tray_unavailable(&self, _: ksni::Error) -> bool {
        GONE.store(true, Ordering::SeqCst);
        ONLINE.store(false, Ordering::SeqCst);
        crate::tray::nudge_paint();
        true
    }
}

fn click(id: &str, token: Option<String>) {
    // Wayland raises a window only for a program that shows the click's token.
    if let (true, Some(token)) = (id == "tray-show", token) {
        winit::platform::wayland::set_next_activation_token(token);
    }
    crate::tray::act(id);
}

fn png(rgba: Vec<u8>) -> Option<Vec<u8>> {
    let img = image::RgbaImage::from_raw(ICON_PX, ICON_PX, rgba)?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// The app's icon with a white face behind the arrow, so that it stands out
/// on a light, a dark and a coloured panel alike. In the sizes panels use.
fn icons() -> Vec<ksni::Icon> {
    static MADE: std::sync::OnceLock<Vec<ksni::Icon>> = std::sync::OnceLock::new();
    MADE.get_or_init(|| {
        let Ok(img) = image::load_from_memory(include_bytes!("../assets/icon.png")) else { return Vec::new() };
        let mut img = img.to_rgba8();
        white_face(&mut img);
        [22u32, 24, 32, 48, 64]
            .into_iter()
            .map(|px| {
                let small = image::imageops::resize(&img, px, px, image::imageops::FilterType::Lanczos3);
                // ARGB, the highest byte first.
                let data = small.pixels().flat_map(|p| [p.0[3], p.0[0], p.0[1], p.0[2]]).collect();
                ksni::Icon { width: px as i32, height: px as i32, data }
            })
            .collect()
    })
    .clone()
}

fn white_face(img: &mut image::RgbaImage) {
    let (w, h) = (img.width() as f32, img.height() as f32);
    // Up to the middle of the ring: no gap between the face and the ring.
    let r = w * 0.40;
    for (x, y, p) in img.enumerate_pixels_mut() {
        let d = ((x as f32 + 0.5 - w / 2.0).powi(2) + (y as f32 + 0.5 - h / 2.0).powi(2)).sqrt();
        if d < r {
            let a = p.0[3] as f32 / 255.0;
            for c in &mut p.0[..3] {
                *c = (*c as f32 * a + 255.0 * (1.0 - a)).round() as u8;
            }
            p.0[3] = 255;
        }
    }
}

/// Our place in the tray; dropping it takes the icon away.
pub struct Tray;

impl Tray {
    /// The tooltip, and the menu's new rows with it.
    pub fn set_tooltip(&self, tip: Option<String>) -> Result<(), ()> {
        if let Ok(mut t) = TIP.lock() {
            *t = tip.unwrap_or_default();
        }
        crate::threads::go(|| {
            let handle = HANDLE.lock().ok().and_then(|h| h.clone());
            if let Some(h) = handle {
                h.update(|_| {});
            }
        });
        Ok(())
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        stop();
    }
}

/// The tray is not wanted (any more).
pub fn stop() {
    WANTED.store(false, Ordering::SeqCst);
    ONLINE.store(false, Ordering::SeqCst);
    if let Some(h) = HANDLE.lock().ok().and_then(|mut h| h.take()) {
        h.shutdown();
    }
}

/// The icon, once the desktop shows it. Asked every frame: the first call
/// starts it in the background. A panel that starts after the app (at sign-in)
/// is waited for.
pub fn build() -> Option<Tray> {
    WANTED.store(true, Ordering::SeqCst);
    if online() {
        return Some(Tray);
    }
    if STARTING.load(Ordering::SeqCst) || HANDLE.lock().is_ok_and(|h| h.is_some()) {
        return None;
    }
    // No D-Bus session: asked again now and then.
    if let Ok(mut t) = TRIED.lock() {
        if t.is_some_and(|t| t.elapsed() < Duration::from_secs(30)) {
            return None;
        }
        *t = Some(Instant::now());
    }
    STARTING.store(true, Ordering::SeqCst);
    crate::threads::go(|| {
        // `tray_unavailable` runs inside `spawn` when there is no tray yet.
        GONE.store(false, Ordering::SeqCst);
        match Item.assume_sni_available(true).spawn() {
            Ok(h) => {
                if let Ok(mut slot) = HANDLE.lock() {
                    *slot = Some(h);
                }
                ONLINE.store(!GONE.load(Ordering::SeqCst), Ordering::SeqCst);
                if !WANTED.load(Ordering::SeqCst) {
                    stop();
                }
            }
            Err(e) => {
                eprintln!("No tray icon: {e}");
            }
        }
        STARTING.store(false, Ordering::SeqCst);
        crate::tray::nudge_paint();
    });
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_has_a_white_face_and_a_clear_outside() {
        let mut img = image::load_from_memory(include_bytes!("../assets/icon.png")).unwrap().to_rgba8();
        white_face(&mut img);
        let (w, h) = (img.width(), img.height());
        assert_eq!(img.get_pixel(0, 0).0[3], 0);
        assert_eq!(img.get_pixel(w / 2, h / 5).0, [255, 255, 255, 255]);
        assert_eq!(icons().len(), 5);
        assert!(icons().iter().all(|i| i.data.len() == (i.width * i.height * 4) as usize));
    }
}
