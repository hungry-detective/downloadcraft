//! Android: the entry point of `libdownloadcraft.so`, which the Android
//! project's GameActivity (android/app) loads. The same app as the desktop,
//! in one window that fills the screen.
//!
//! Where things are kept:
//! - settings, the list and logs: the app's private storage
//!   (`/data/data/<package>/files`), through `DOWNLOAD_CRAFT_DATA`;
//! - downloads: the app's own folder on the shared storage
//!   (`Android/data/<package>/files/Download`), which needs no permission
//!   and which file managers show, through `DOWNLOAD_CRAFT_DOWNLOADS`.

use std::sync::Arc;

use winit::platform::android::activity::AndroidApp;

/// The activity, for what winit does not pass on (the soft keyboard's text).
static ANDROID_APP: std::sync::OnceLock<AndroidApp> = std::sync::OnceLock::new();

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

    if let Some(data) = app.internal_data_path() {
        std::env::set_var("DOWNLOAD_CRAFT_DATA", &data);
        // Tools (yt-dlp and the like) and their caches go there too.
        std::env::set_var("HOME", &data);
    }
    if let Some(ext) = app.external_data_path() {
        let downloads = ext.join("Download");
        let _ = std::fs::create_dir_all(&downloads);
        std::env::set_var("DOWNLOAD_CRAFT_DOWNLOADS", &downloads);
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
            Ok(Box::new(Root { main: crate::app::CraftApp::new(rt), typed: String::new(), typing: false }))
        }),
    );
    if let Err(e) = result {
        log::error!("the window could not start: {e}");
    }
}

// Windows that are their own program on the desktop (Settings...) are
// screens here: one at a time, drawn instead of the list until closed.
thread_local! {
    static SCREEN: std::cell::RefCell<Option<Box<dyn eframe::App>>> = const { std::cell::RefCell::new(None) };
    static CLOSE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Show `screen` over the list (it replaces one already open).
pub fn open_screen(screen: Box<dyn eframe::App>) {
    SCREEN.with(|s| *s.borrow_mut() = Some(screen));
}

/// Close the open screen at the end of this frame (back to the list).
pub fn close_screen() {
    CLOSE.with(|c| c.set(true));
}

struct Root {
    main: crate::app::CraftApp,
    /// The soft keyboard's text as last passed to egui.
    typed: String,
    /// A text box had the keyboard last frame.
    typing: bool,
}

/// What turns `old` into `new`: how many characters to erase from the end,
/// then the text to add.
fn text_change(old: &str, new: &str) -> (usize, String) {
    let same = old.chars().zip(new.chars()).take_while(|(a, b)| a == b).count();
    let erase = old.chars().count() - same;
    (erase, new.chars().skip(same).collect())
}

impl eframe::App for Root {
    /// winit 0.30 drops GameActivity's text events, so the keyboard's text
    /// is read here and handed to egui as typing (Backspace, then text).
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        let Some(app) = ANDROID_APP.get() else { return };
        let typing = ctx.wants_keyboard_input();
        if typing != self.typing {
            // A new text box (or none): the keyboard starts from empty.
            self.typing = typing;
            self.typed.clear();
            app.set_text_input_state(Default::default());
            return;
        }
        if !typing {
            return;
        }
        let now = app.text_input_state().text;
        if now == self.typed {
            // Keep looking while the keyboard is up: its text arrives
            // without waking the window.
            ctx.request_repaint_after(std::time::Duration::from_millis(60));
            return;
        }
        let (erase, add) = text_change(&self.typed, &now);
        for _ in 0..erase {
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Backspace,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
        }
        // Enter on the keyboard ends the line: a key press, not text.
        let enter = add.ends_with('\n');
        let add = add.replace('\n', "");
        if !add.is_empty() {
            raw.events.push(egui::Event::Text(add));
        }
        if enter {
            for pressed in [true, false] {
                raw.events.push(egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Default::default(),
                });
            }
        }
        self.typed = now;
        ctx.request_repaint();
    }

    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Android's Back closes the open screen.
        let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack));
        let mut screen = SCREEN.with(|s| s.borrow_mut().take());
        match screen.as_mut() {
            Some(open) => {
                open.update(ctx, frame);
                if back {
                    close_screen();
                }
            }
            None => self.main.update(ctx, frame),
        }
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
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.main.save(storage);
    }

    fn on_exit(&mut self, gl: Option<&eframe::glow::Context>) {
        self.main.on_exit(gl);
    }
}

#[cfg(test)]
mod tests {
    use super::text_change;

    #[test]
    fn keyboard_text_changes() {
        assert_eq!(text_change("", "http"), (0, "http".into()));
        assert_eq!(text_change("http", "https"), (0, "s".into()));
        assert_eq!(text_change("https", "http"), (1, String::new()));
        assert_eq!(text_change("helo", "hello"), (1, "lo".into()));
        assert_eq!(text_change("আমি", "আমরা"), (1, "রা".into()));
    }
}
