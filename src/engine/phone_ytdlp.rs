//! yt-dlp on the phone, the backup for sites the app's own readers cannot
//! read. It is a Python program, so the phone app carries Python (python.org's
//! Android build, put in by android/phone_python.py); yt-dlp itself is one
//! file the app fetches from its GitHub releases and renews by itself.
//!
//! Android starts programs only from the app's library folder: Python is
//! `libdcpy.so` there, and it runs `assets/phone_ytdlp.py`, which starts
//! yt-dlp and lets it run YouTube's JavaScript in the phone's web view
//! through a port of ours (this phone only, and it asks for a key).
//!
//! There is no Python for 32-bit phones: those have the app's own readers.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use super::*;
use std::io::{BufRead, Read, Write};

/// The script that starts yt-dlp.
const STARTER: &str = include_str!("../../assets/phone_ytdlp.py");

/// Runs programs for the script on the other end of a local port; returns
/// "<port> <key>" for it. One request: "<key> <length>\n<program>".
pub(crate) fn serve_js(run: fn(&str) -> Result<String>) -> std::io::Result<String> {
    let listener = std::net::TcpListener::bind(("127.0.0.1", 0))?;
    let port = listener.local_addr()?.port();
    let key = format!("{:032x}", rand::random::<u128>());
    let wanted = key.clone();
    crate::threads::go(move || {
        for s in listener.incoming().flatten() {
            let wanted = wanted.clone();
            crate::threads::go(move || {
                let _ = answer_js(s, &wanted, run);
            });
        }
    });
    Ok(format!("{port} {key}"))
}

fn answer_js(mut s: std::net::TcpStream, key: &str, run: fn(&str) -> Result<String>) -> std::io::Result<()> {
    s.set_read_timeout(Some(std::time::Duration::from_secs(20)))?;
    let mut r = std::io::BufReader::new(s.try_clone()?);
    let mut head = String::new();
    r.by_ref().take(80).read_line(&mut head)?;
    let (k, n) = head.trim().split_once(' ').unwrap_or(("", ""));
    // YouTube's player and the solver together are about 3 MB.
    let Some(n) = n.parse::<usize>().ok().filter(|n| k == key && *n <= 64 << 20) else { return Ok(()) };
    let mut program = vec![0u8; n];
    r.read_exact(&mut program)?;
    match run(&String::from_utf8_lossy(&program)) {
        Ok(out) => s.write_all(format!("ok {out}").as_bytes()),
        Err(e) => s.write_all(format!("{e:#}").as_bytes()),
    }
}

/// Only the certificates of a file that may hold text around them.
fn pem_only(text: &str) -> String {
    let (mut out, mut on) = (String::new(), false);
    for line in text.lines() {
        on |= line.starts_with("-----BEGIN CERTIFICATE-----");
        if on {
            out.push_str(line);
            out.push('\n');
        }
        on &= !line.starts_with("-----END CERTIFICATE-----");
    }
    out
}

/// The version of the yt-dlp file at `path`, read out of it (starting it
/// takes seconds on a phone).
pub(crate) fn version_inside(path: &std::path::Path) -> Option<String> {
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let mut text = String::new();
    z.by_name("yt_dlp/version.py").ok()?.take(4096).read_to_string(&mut text).ok()?;
    version_line(&text)
}

fn version_line(text: &str) -> Option<String> {
    let v = text.lines().find_map(|l| l.strip_prefix("__version__ = "))?;
    Some(v.trim().trim_matches(['\'', '"']).to_string())
}

/// Unpacks Python's library (python.zip) into `to`.
fn unpack_library(zip: &[u8], to: &std::path::Path) -> Result<()> {
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(zip))?;
    for i in 0..z.len() {
        let mut f = z.by_index(i)?;
        let Some(name) = f.enclosed_name().filter(|_| f.is_file()) else { continue };
        let at = to.join(name);
        if let Some(d) = at.parent() {
            std::fs::create_dir_all(d)?;
        }
        std::io::copy(&mut f, &mut std::fs::File::create(at)?)?;
    }
    Ok(())
}

#[cfg(target_os = "android")]
mod phone {
    use super::*;

    struct Ready {
        python: PathBuf,
        libs: PathBuf,
        home: PathBuf,
        work: PathBuf,
        starter: PathBuf,
        js: String,
    }

    static READY: std::sync::Mutex<Option<Arc<Ready>>> = std::sync::Mutex::new(None);

    /// Sets Python up at its first use (about a second), then only looks.
    pub(crate) fn prepare() -> Result<()> {
        ready().map(|_| ())
    }

    fn ready() -> Result<Arc<Ready>> {
        let mut g = READY.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(r) = g.as_ref() {
            return Ok(r.clone());
        }
        let libs = PathBuf::from(crate::android::call("native_dir", &[]).unwrap_or_default());
        let python = libs.join("libdcpy.so");
        if !python.is_file() {
            return Err(anyhow!("this site needs yt-dlp, which does not run on 32-bit phones: open the page in Browser, play the video and tap Download"));
        }
        let base = crate::model::config_dir().ok_or_else(|| anyhow!("no folder for yt-dlp"))?.join("python");
        // The library is as old as the app: unpacked again after an update.
        let zip = crate::android::asset("python.zip").ok_or_else(|| anyhow!("the app has no python.zip"))?;
        let stamp = crate::engine::sha256_hex(&zip);
        let home = base.join("home");
        if std::fs::read_to_string(home.join("stamp")).ok().as_deref() != Some(stamp.as_str()) {
            let _ = std::fs::remove_dir_all(&home);
            unpack_library(&zip, &home.join("lib/python3.14")).map_err(|e| anyhow!("could not unpack Python: {e:#}"))?;
            std::fs::write(home.join("stamp"), &stamp)?;
        }
        let work = base.join("work");
        std::fs::create_dir_all(&work)?;
        let starter = base.join("phone_ytdlp.py");
        std::fs::write(&starter, STARTER)?;
        // The phone's own trusted certificates, in the one file Python reads.
        let mut certs = String::new();
        for dir in ["/apex/com.android.conscrypt/cacerts", "/system/etc/security/cacerts"] {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                certs.push_str(&pem_only(&String::from_utf8_lossy(&std::fs::read(f.path()).unwrap_or_default())));
            }
            if !certs.is_empty() {
                break;
            }
        }
        std::fs::write(home.join("certs.pem"), certs)?;
        let js = serve_js(crate::android::run_js)?;
        let r = Arc::new(Ready { python, libs, home, work, starter, js });
        *g = Some(r.clone());
        Ok(r)
    }

    pub(crate) fn command(ytdlp: &std::path::Path) -> std::process::Command {
        // `ensure_ytdlp` said why when it is not ready.
        let Ok(r) = ready() else { return std::process::Command::new(ytdlp) };
        let mut cmd = std::process::Command::new(&r.python);
        cmd.arg(&r.starter).arg(ytdlp);
        cmd.env("PYTHONHOME", &r.home)
            .env("PYTHONUTF8", "1")
            .env("PYTHONUNBUFFERED", "1")
            .env("LD_LIBRARY_PATH", &r.libs)
            .env("SSL_CERT_FILE", r.home.join("certs.pem"))
            .env("TMPDIR", &r.work)
            .env("DC_LIBS", &r.libs)
            .env("DC_WORK", &r.work)
            .env("DC_JS", &r.js);
        cmd
    }
}
#[cfg(target_os = "android")]
pub(crate) use phone::{command, prepare};

/// A yt-dlp run: the program itself, or on a phone Python with it.
pub(crate) fn ytdlp_command(exe: &std::path::Path) -> std::process::Command {
    #[cfg(target_os = "android")]
    return command(exe);
    #[allow(unreachable_code)]
    std::process::Command::new(exe)
}

/// What yt-dlp may pick on a phone: a picture and sound the app joins there
/// (both MP4, or both WebM), else one file with both. WebM first above
/// 1080p, where YouTube has no H.264.
pub(crate) fn phone_format(pref: &str) -> String {
    let cap = quality_cap(pref);
    let h = cap.map(|h| format!("[height<={h}]")).unwrap_or_default();
    let mp4 = format!("bv*{h}[ext=mp4][vcodec!^=av01]+ba[ext=m4a]");
    let webm = format!("bv*{h}[ext=webm]+ba[ext=webm]");
    let pairs = if cap.is_none_or(|h| h > 1080) { format!("{webm}/{mp4}") } else { format!("{mp4}/{webm}") };
    format!("{pairs}/b{h}/b")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn its_version_is_read_from_the_file() {
        let text = "# Autogenerated by devscripts/update-version.py\n\n__version__ = '2026.12.12'\n\nRELEASE_GIT_HEAD = 'abc'\n";
        assert_eq!(version_line(text).as_deref(), Some("2026.12.12"));
        assert_eq!(version_line("nothing"), None);
    }

    #[test]
    fn javascript_is_run_only_with_the_key() {
        let at = serve_js(|p| if p == "bad" { Err(anyhow!("it stopped")) } else { Ok(format!("<{p}>")) }).unwrap();
        let (port, key) = at.split_once(' ').unwrap();
        let ask = |key: &str, p: &str| {
            let mut s = std::net::TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap())).unwrap();
            s.write_all(format!("{key} {}\n{p}", p.len()).as_bytes()).unwrap();
            let mut out = String::new();
            let _ = s.read_to_string(&mut out);
            out
        };
        assert_eq!(ask(key, "1 + 1\n\u{9ac}"), "ok <1 + 1\n\u{9ac}>");
        assert_eq!(ask(key, "bad"), "it stopped");
        assert_eq!(ask("0123", "1 + 1"), "");
    }

    #[test]
    fn a_checksum_is_the_one_of_that_file() {
        let list = "aa  yt-dlp.exe\nBB  yt-dlp\ncc  yt-dlp_linux\n";
        assert_eq!(sum_for(list, "yt-dlp").as_deref(), Some("bb"));
        assert_eq!(sum_for(list, "yt-dlp_macos"), None);
    }

    #[test]
    fn only_certificates_are_kept() {
        let one = "-----BEGIN CERTIFICATE-----\nAAA\n-----END CERTIFICATE-----\n";
        assert_eq!(pem_only(&format!("{one}Certificate:\n  Data: x\n{one}")), format!("{one}{one}"));
    }

    #[test]
    fn a_phone_picks_pairs_it_can_join() {
        assert!(phone_format("720p").starts_with("bv*[height<=720][ext=mp4]"));
        assert!(phone_format("2160p").starts_with("bv*[height<=2160][ext=webm]+ba[ext=webm]/"));
        assert!(phone_format("best").ends_with("/b/b"));
    }
}
