//! Start with Windows (Settings → Appearance → Window, on by default).
//!
//! A value under the user's `…\CurrentVersion\Run` key starts this program
//! with `--startup` at sign-in; it then opens straight into the tray. The
//! value is rewritten on every launch, so a portable copy that was moved to
//! another folder (or updated in place) keeps starting from where it is now.
//! On Linux it is a file in `~/.config/autostart` (off by default), which
//! every desktop reads at sign-in.
//! No admin rights are needed, and Windows' own Startup apps switch (Task
//! Manager / Settings) still wins: that lives in a separate key we never touch.

/// The argument a sign-in launch carries.
pub const STARTUP_ARG: &str = "--startup";

#[cfg(windows)]
const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
#[cfg(windows)]
const VALUE: &str = "Download Craft";

/// What the Run value should say for this program.
fn command_for(exe: &std::path::Path) -> String {
    format!("\"{}\" {STARTUP_ARG}", exe.display())
}

/// Make the Run entry match the setting: present and pointing at this
/// program when `enabled`, gone otherwise. Best effort, silent.
pub fn sync(enabled: bool) {
    #[cfg(windows)]
    {
        let Ok(exe) = crate::platform::launch_path() else { return };
        let want = command_for(&exe);
        let current = read_value();
        if enabled {
            if current.as_deref() != Some(want.as_str()) {
                let _ = reg(&["add", RUN_KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &want, "/f"]);
            }
        } else if current.is_some() {
            let _ = reg(&["delete", RUN_KEY, "/v", VALUE, "/f"]);
        }
    }
    #[cfg(target_os = "linux")]
    {
        let (Ok(exe), Some(dir)) = (crate::platform::launch_path(), dirs::config_dir()) else { return };
        sync_entry(&dir.join("autostart"), enabled, &desktop_entry(&exe));
    }
    #[cfg(not(any(windows, target_os = "linux")))]
    {
        let _ = enabled;
    }
}

/// The sign-in entry of a Linux desktop.
#[cfg(any(target_os = "linux", test))]
fn desktop_entry(exe: &std::path::Path) -> String {
    // Quoted as the Desktop Entry rules ask: \ before " ` $ \ in the quotes,
    // each \ doubled again as in any value, and % as %%.
    let mut path = String::new();
    for c in exe.display().to_string().chars() {
        match c {
            '\\' => path.push_str("\\\\\\\\"),
            '"' | '`' | '$' => {
                path.push_str("\\\\");
                path.push(c);
            }
            '%' => path.push_str("%%"),
            c => path.push(c),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=Download Craft\nComment=Download manager with browser capture\nExec=\"{path}\" {STARTUP_ARG}\nIcon=com.downloadcraft.app\nTerminal=false\nStartupNotify=false\nX-GNOME-Autostart-enabled=true\n")
}

/// Our file in `dir` as `text` when `enabled`, gone otherwise.
#[cfg(any(target_os = "linux", test))]
fn sync_entry(dir: &std::path::Path, enabled: bool, text: &str) {
    let file = dir.join("com.downloadcraft.app.desktop");
    if !enabled {
        let _ = std::fs::remove_file(file);
    } else if std::fs::read_to_string(&file).ok().as_deref() != Some(text) {
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(file, text);
    }
}

/// Magnet links open in Download Craft. It is listed in Windows' "Select an
/// app to open this 'magnet' link" and in Settings → Default apps (as a
/// registered application with a magnet capability), and it takes magnet
/// links itself only while no other program has them: a torrent client the
/// user set up keeps them. A click on a magnet link runs `exe /d <link>`
/// (the IDM-style command line), which opens the torrent's start window.
/// Rewritten on every launch, so a moved portable copy keeps working.
pub fn register_magnet() {
    #[cfg(windows)]
    {
        let Ok(exe) = crate::platform::launch_path() else { return };
        let open = format!("\"{}\" /d \"%1\"", exe.display());
        let icon = format!("\"{}\",0", exe.display());
        const PROG: &str = r"HKCU\Software\Classes\DownloadCraft.Magnet";
        const CAPS: &str = r"HKCU\Software\DownloadCraft\Capabilities";
        let current = reg(&["query", &format!(r"{PROG}\shell\open\command"), "/ve"])
            .filter(|o| o.status.success())
            .and_then(|o| parse_query(&String::from_utf8_lossy(&o.stdout)));
        if current.as_deref() != Some(open.as_str()) {
            let _ = reg(&["add", PROG, "/ve", "/d", "Magnet link", "/f"]);
            let _ = reg(&["add", PROG, "/v", "URL Protocol", "/d", "", "/f"]);
            let _ = reg(&["add", &format!(r"{PROG}\DefaultIcon"), "/ve", "/d", &icon, "/f"]);
            let _ = reg(&["add", &format!(r"{PROG}\shell\open\command"), "/ve", "/d", &open, "/f"]);
            let _ = reg(&["add", CAPS, "/v", "ApplicationName", "/d", "Download Craft", "/f"]);
            let _ = reg(&["add", CAPS, "/v", "ApplicationDescription", "/d", "Download manager: files, videos and torrents", "/f"]);
            let _ = reg(&["add", &format!(r"{CAPS}\URLAssociations"), "/v", "magnet", "/d", "DownloadCraft.Magnet", "/f"]);
            let _ = reg(&["add", r"HKCU\Software\RegisteredApplications", "/v", "Download Craft", "/d", r"Software\DownloadCraft\Capabilities", "/f"]);
        }
        // Nobody opens magnet links yet (no client for this user or the
        // PC): take them, so a click on one just works.
        let taken = |root: &str| reg(&["query", &format!(r"{root}\magnet\shell\open\command"), "/ve"]).is_some_and(|o| o.status.success());
        let ours = reg(&["query", r"HKCU\Software\Classes\magnet\shell\open\command", "/ve"])
            .filter(|o| o.status.success())
            .and_then(|o| parse_query(&String::from_utf8_lossy(&o.stdout)))
            .is_some_and(|v| v.to_ascii_lowercase().contains("download_craft"));
        if ours || (!taken(r"HKCU\Software\Classes") && !taken(r"HKLM\Software\Classes")) {
            const M: &str = r"HKCU\Software\Classes\magnet";
            let _ = reg(&["add", M, "/ve", "/d", "URL:Magnet link", "/f"]);
            let _ = reg(&["add", M, "/v", "URL Protocol", "/d", "", "/f"]);
            let _ = reg(&["add", &format!(r"{M}\DefaultIcon"), "/ve", "/d", &icon, "/f"]);
            let _ = reg(&["add", &format!(r"{M}\shell\open\command"), "/ve", "/d", &open, "/f"]);
        }
    }
}

/// Whether this launch came from sign-in.
pub fn is_startup_launch(args: &[String]) -> bool {
    args.iter().any(|a| a == STARTUP_ARG)
}

#[cfg(windows)]
fn reg(args: &[&str]) -> Option<std::process::Output> {
    use std::os::windows::process::CommandExt;
    std::process::Command::new("reg")
        .args(args)
        .creation_flags(0x0800_0000) // CREATE_NO_WINDOW
        .output()
        .ok()
}

/// The Run value's data, if the value exists.
#[cfg(windows)]
fn read_value() -> Option<String> {
    let out = reg(&["query", RUN_KEY, "/v", VALUE])?;
    if !out.status.success() {
        return None;
    }
    parse_query(&String::from_utf8_lossy(&out.stdout))
}

/// `reg query` prints `    Download Craft    REG_SZ    "C:\…\download_craft.exe" --startup`.
fn parse_query(text: &str) -> Option<String> {
    text.lines().find_map(|l| {
        let (_, rest) = l.split_once("REG_SZ")?;
        Some(rest.trim().to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_run_value_quotes_the_path_and_marks_the_launch() {
        let c = command_for(std::path::Path::new(r"D:\Apps\Download Craft\download_craft.exe"));
        assert_eq!(c, r#""D:\Apps\Download Craft\download_craft.exe" --startup"#);
        assert!(is_startup_launch(&["x".into(), "--startup".into()]));
        assert!(!is_startup_launch(&["x".into()]));
    }

    #[test]
    fn a_linux_sign_in_entry_comes_and_goes() {
        let e = desktop_entry(std::path::Path::new("/opt/My $Apps/100%/download_craft"));
        assert!(e.contains("\nExec=\"/opt/My \\\\$Apps/100%%/download_craft\" --startup\n"), "{e}");
        let dir = std::env::temp_dir().join(format!("dc-autostart-{}", std::process::id())).join("autostart");
        let file = dir.join("com.downloadcraft.app.desktop");
        sync_entry(&dir, true, &e);
        assert_eq!(std::fs::read_to_string(&file).unwrap(), e);
        sync_entry(&dir, false, &e);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(dir.parent().unwrap());
    }

    #[test]
    fn reg_query_output_is_read() {
        let out = "\r\nHKEY_CURRENT_USER\\Software\\Microsoft\\Windows\\CurrentVersion\\Run\r\n    Download Craft    REG_SZ    \"C:\\x y\\download_craft.exe\" --startup\r\n\r\n";
        assert_eq!(parse_query(out).as_deref(), Some("\"C:\\x y\\download_craft.exe\" --startup"));
        assert_eq!(parse_query("ERROR: nothing"), None);
    }
}
