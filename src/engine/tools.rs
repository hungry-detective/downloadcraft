//! The helpers: FFmpeg, yt-dlp and Deno (finding, fetching, updating, versions).
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Include common Unix tool locations when launched from a Dock or desktop.
pub(crate) fn tool_dirs() -> Vec<std::path::PathBuf> {
    // Changed only on macOS/Linux (the extra folders below).
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut paths: Vec<_> = std::env::var_os("PATH").map(|v| std::env::split_paths(&v).collect()).unwrap_or_default();
    #[cfg(unix)]
    {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/bin"] {
            let p = std::path::PathBuf::from(dir);
            if !paths.contains(&p) { paths.push(p); }
        }
        if let Some(h) = dirs::home_dir() { paths.push(h.join(".local/bin")); }
    }
    paths
}

/// Locate `ffmpeg` (with `.exe` on Windows). `None` = not installed.
///
/// Source preference comes from Settings → Plugins → ffmpeg: the app's own
/// copy, PATH, or a file the user picked.
pub fn ffmpeg_path() -> Option<std::path::PathBuf> {
    let managed = || ffmpeg_local_path().filter(|p| p.is_file());
    // The chosen source first; when it is gone (a custom file moved or
    // deleted, PATH changed) any other working ffmpeg beats none at all,
    // which failed every merged 1080p+ download. yt-dlp falls back the same.
    match FfmpegSource::from_settings() {
        FfmpegSource::Custom => ffmpeg_custom_path().or_else(ffmpeg_on_path).or_else(managed),
        FfmpegSource::Path => ffmpeg_on_path().or_else(managed),
        FfmpegSource::Managed => managed().or_else(ffmpeg_on_path),
    }
}

/// `ffmpeg` found on PATH only (the app never touches that copy).
pub fn ffmpeg_on_path() -> Option<std::path::PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["ffmpeg.exe", "ffmpeg"]
    } else {
        &["ffmpeg"]
    };
    for dir in tool_dirs() {
        for n in names {
            let cand = dir.join(n);
            if crate::platform::executable_file(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Locate `ffprobe` (the sibling of the ffmpeg on PATH, or one on PATH
/// itself). `None` = not available, so the frame size is simply not read back.
pub fn ffprobe_path() -> Option<std::path::PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["ffprobe.exe", "ffprobe"]
    } else {
        &["ffprobe"]
    };
    // Winget/Gyan keep ffmpeg and ffprobe together: prefer the sibling of the
    // ffmpeg the app already located, then fall back to a PATH search.
    if let Some(dir) = ffmpeg_path().and_then(|p| p.parent().map(|d| d.to_path_buf())) {
        for n in names {
            let cand = dir.join(n);
            if crate::platform::executable_file(&cand) {
                return Some(cand);
            }
        }
    }
    for dir in tool_dirs() {
        for n in names {
            let cand = dir.join(n);
            if crate::platform::executable_file(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Codecs ffprobe reports for a *still* picture: a photo, a screenshot, the
/// cover art in an audio file. A stream with one of these has a frame size but
/// is not a video, whatever the file is called.
pub(crate) fn is_still_image_codec(codec: &str) -> bool {
    matches!(
        codec.trim().to_ascii_lowercase().as_str(),
        "mjpeg"
            | "jpeg"
            | "jpegls"
            | "ljpeg"
            | "png"
            | "apng"
            | "gif"
            | "bmp"
            | "webp"
            | "tiff"
            | "tif"
            | "jpeg2000"
            | "jp2"
            | "ico"
            | "targa"
            | "dpx"
            | "exr"
            | "psd"
            | "ppm"
            | "pgm"
            | "pbm"
            | "pam"
            | "xbm"
            | "xpm"
            | "hdr"
    )
}

/// Whether a codec name from a media format means "this leg carries video".
/// `none` is what yt-dlp prints for an audio-only or image format, and `NA` is
/// what it prints when it cannot tell: neither is a video. A codec that *is* a
/// still-image one is not a video either, even though ffprobe will happily
/// decode it.
pub(crate) fn is_video_codec(codec: &str) -> bool {
    let c = codec.trim().to_ascii_lowercase();
    !c.is_empty() && c != "na" && c != "none" && c != "unknown" && !is_still_image_codec(&c)
}

/// The finished file's own frame size, read back with ffprobe ("1280×720").
/// This is the ground truth: it covers the paths yt-dlp's info fields cannot
/// (a direct adaptive capture merged locally) and confirms the merged result.
///
/// `None` means "no frames to measure", which is not the same as "unknown".
/// ffprobe decodes pictures as streams too, so a downloaded photo used to come
/// back as its pixel size ("558×296") and the row announced a resolution for a
/// file that has no video in it. The same happens for the cover art embedded in
/// an MP3 (a stream flagged `attached_pic`). The probe therefore reads the
/// codec and the frame count as well, and only a stream that is not an attached
/// picture, not a still-image codec and not a single frame counts as video.
pub async fn ffprobe_resolution(video: &std::path::Path) -> Option<String> {
    // The app's own header reader answers for MP4/MOV/MKV/WebM; ffprobe
    // (when installed) and then ffmpeg cover every other file.
    match own_facts(video).await {
        Some(f) => return f.moving_video().and_then(|v| resolution_label(Some(v.width as f64), Some(v.height as f64))),
        None if ffprobe_path().is_none() => return ffmpeg_facts(video).await.and_then(|f| f.resolution()),
        None => {}
    }
    let exe = ffprobe_path()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        // No console flash for the helper process.
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.args([
        "-v",
        "error",
        "-select_streams",
        "v:0",
        "-show_entries",
        "stream=codec_name,width,height,nb_frames:stream_disposition=attached_pic",
        "-of",
        "json",
    ])
    .arg(video)
    .stdin(std::process::Stdio::null())
    .stdout(std::process::Stdio::piped())
    .stderr(std::process::Stdio::null());
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    resolution_from_ffprobe(&String::from_utf8_lossy(&out.stdout))
}

/// The decision half of [`ffprobe_resolution`]: read one ffprobe JSON answer
/// (`-of json`) and return the frame size only when the stream really is video.
/// Split out so the rule can be tested without an ffprobe on the machine.
pub(crate) fn resolution_from_ffprobe(json: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let s = v.get("streams")?.as_array()?.first()?;
    // Cover art: a picture riding along in an audio file.
    if s.get("disposition")
        .and_then(|d| d.get("attached_pic"))
        .and_then(|x| x.as_u64())
        == Some(1)
    {
        return None;
    }
    if let Some(codec) = s.get("codec_name").and_then(|x| x.as_str()) {
        if is_still_image_codec(codec) {
            return None;
        }
    }
    // One frame is a picture. (ffprobe omits `nb_frames` for many image
    // codecs — the codec check above is what catches those.)
    if s.get("nb_frames")
        .and_then(|x| x.as_str())
        .and_then(|x| x.trim().parse::<u64>().ok())
        == Some(1)
    {
        return None;
    }
    let num = |k: &str| s.get(k).and_then(|x| x.as_f64());
    resolution_label(num("width"), num("height"))
}

/// Mux downloaded video (+ optional audio) streams into one file without
/// re-encoding (`-c copy`). Used for adaptive video-only + audio pairs and
/// DASH representations — the same job IDM's merger does.
pub(crate) async fn place_joined(part: &std::path::Path, dest: &std::path::Path) -> Result<()> {
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    if dest.exists() {
        tokio::fs::remove_file(dest).await?;
    }
    tokio::fs::rename(part, dest).await?;
    Ok(())
}

pub async fn ffmpeg_mux(
    video: &std::path::Path,
    audio: Option<&std::path::Path>,
    dest: &PathBuf,
) -> Result<()> {
    // An MP4 pair needs no FFmpeg (nor Android's muxer): the app joins it.
    // So does a WebM pair (VP9 or AV1 with Opus), into .webm or .mkv.
    let kind = dest.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if let Some(a) = audio.filter(|_| ["mp4", "webm", "mkv"].contains(&kind.as_str())) {
        let part = video.with_extension("joined");
        let (v, a, p) = (video.to_path_buf(), a.to_path_buf(), part.clone());
        let done = tokio::task::spawn_blocking(move || match kind.as_str() {
            "mp4" => mp4join::join_finished(&v, &a, &p),
            k => webmjoin::join_finished(&v, &a, &p, k == "webm"),
        })
        .await;
        match done.unwrap_or_else(|e| Err(anyhow!("{e}"))) {
            Ok(()) => match place_joined(&part, dest).await {
                Ok(()) => return Ok(()),
                Err(e) => eprintln!("[join] {e:#}"),
            },
            Err(e) => eprintln!("[join] by the helper instead: {e:#}"),
        }
        let _ = tokio::fs::remove_file(&part).await;
    }
    // Android: its own muxer joins the picture and sound (no FFmpeg there).
    #[cfg(target_os = "android")]
    {
        if let Some(parent) = dest.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let (v, a, d) = (video.to_path_buf(), audio.map(|a| a.to_path_buf()), dest.clone());
        return tokio::task::spawn_blocking(move || crate::android::mux(&v, a.as_deref(), &d))
            .await
            .map_err(|e| anyhow!("joining the video and sound stopped: {e}"))?;
    }
    #[allow(unreachable_code)]
    let ff = ensure_ffmpeg(&reqwest::Client::new())
        .await
        .map_err(|e| anyhow!("cannot merge video + audio: {e:#}"))?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let mut cmd = tokio::process::Command::new(ff);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        // No console flash for the helper process.
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("-y").arg("-i").arg(video);
    if let Some(a) = audio {
        cmd.arg("-i").arg(a);
    }
    cmd.arg("-c").arg("copy");
    // Fast-start for MP4 so playback begins before the full index loads.
    if dest.extension().map(|e| e == "mp4").unwrap_or(false) {
        cmd.args(["-movflags", "+faststart"]);
    }
    cmd.arg(dest);
    let out = cmd.output().await.map_err(|e| anyhow!("ffmpeg launch: {e}"))?;
    if !out.status.success() {
        let tail = String::from_utf8_lossy(&out.stderr);
        let tail: String = tail.chars().rev().take(400).collect::<String>().chars().rev().collect();
        return Err(anyhow!("ffmpeg merge failed: {}", tail.trim()));
    }
    Ok(())
}

/// What the proxy field asks for. Settings → Proxy writes one value that
/// every window passes along: empty = the system's settings, `direct`, a PAC
/// script as `pac:<url>`, or a proxy URL (http://, https://, socks5://,
/// socks5h://, with user:password@ when it needs a login).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ProxyChoice {
    System,
    Direct,
    Pac(String),
    Manual(String),
}

pub(crate) fn proxy_choice(field: &str) -> ProxyChoice {
    let f = field.trim();
    if f.is_empty() {
        ProxyChoice::System
    } else if f.eq_ignore_ascii_case("direct") {
        ProxyChoice::Direct
    } else if let Some(script) = f.strip_prefix("pac:") {
        ProxyChoice::Pac(script.trim().to_string())
    } else if f.contains("://") {
        ProxyChoice::Manual(f.to_string())
    } else {
        // "host:port" as typed in older versions.
        ProxyChoice::Manual(format!("http://{f}"))
    }
}

/// yt-dlp release asset, fetched only when a YouTube download needs one and
/// no copy is on PATH.
pub(crate) const YTDLP_URL: &str = if cfg!(target_os = "android") {
    // The Python program itself (src/engine/phone_ytdlp.rs).
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp"
} else if cfg!(all(windows, target_arch = "x86")) {
    // 32-bit Windows cannot run the x64 build.
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_x86.exe"
} else if cfg!(all(windows, target_arch = "aarch64")) {
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_arm64.exe"
} else if cfg!(windows) {
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe"
} else if cfg!(target_os="macos") {
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_macos"
} else if cfg!(target_arch="aarch64") {
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux_aarch64"
} else {
    "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux"
};
pub(crate) const YTDLP_BIN: &str = if cfg!(windows) {
    "yt-dlp.exe"
} else {
    "yt-dlp"
};

/// `yt-dlp` on PATH. A copy the user installed is theirs to keep up to date.
pub(crate) fn ytdlp_on_path() -> Option<std::path::PathBuf> {
    let names: &[&str] = if cfg!(windows) {
        &["yt-dlp.exe", "yt-dlp"]
    } else {
        &["yt-dlp"]
    };
    for dir in tool_dirs() {
        for n in names {
            let cand = dir.join(n);
            if crate::platform::executable_file(&cand) {
                return Some(cand);
            }
        }
    }
    None
}

/// Where a self-fetched yt-dlp lives.
pub(crate) fn ytdlp_local_path() -> Option<std::path::PathBuf> {
    Some(crate::platform::helper_dir()?.join(YTDLP_BIN))
}

/// How the user wants yt-dlp sourced: a copy they picked, whatever is on
/// PATH, or the copy this app fetches and keeps current.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum YtdlpSource {
    Managed,
    Path,
    Custom,
}

impl Default for YtdlpSource {
    fn default() -> Self {
        // Matches `Settings::default()`: the app's own managed copy.
        YtdlpSource::Managed
    }
}

impl YtdlpSource {
    pub(crate) fn from_settings() -> Self {
        match crate::model::ui_pref_str("ytdlp_source", "").as_str() {
            "managed" => YtdlpSource::Managed,
            "path" => YtdlpSource::Path,
            "custom" => YtdlpSource::Custom,
            // Installs that predate the three-way choice only had the
            // "Prefer PATH yt-dlp" checkbox. Without that flag written, the
            // app's own copy is the default.
            _ => {
                if crate::model::ui_pref_bool("ytdlp_prefer_path", false) {
                    YtdlpSource::Path
                } else {
                    YtdlpSource::Managed
                }
            }
        }
    }
}

pub(crate) fn select_ytdlp(source:YtdlpSource, on_path:Option<PathBuf>, custom:Option<PathBuf>, local:Option<PathBuf>) -> (Option<PathBuf>,bool) {
    let external=match source {YtdlpSource::Custom=>custom,YtdlpSource::Path=>on_path,YtdlpSource::Managed=>None};
    if external.is_some(){(external,false)}else{let managed=local.is_some();(local,managed)}
}

/// The user's own yt-dlp, when they picked one *and* it is still on disk.
pub(crate) fn ytdlp_custom_path() -> Option<std::path::PathBuf> {
    let raw = crate::model::ui_pref_str("ytdlp_custom_path", "");
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let p = std::path::PathBuf::from(raw);
    crate::platform::executable_file(&p).then_some(p)
}

/// The JS runtime yt-dlp needs to solve YouTube's player challenges. Only
/// deno is enabled by default, while node is far more commonly installed —
/// without one, extraction fails outright on many videos with yt-dlp's
/// "The page needs to be reloaded" (verified live here: same URL and cookies,
/// same release, works with `--js-runtimes node` and fails without it).
pub(crate) fn js_runtime_path() -> Option<(&'static str, std::path::PathBuf)> {
    // The app's own Deno (Settings → Plugins → Install) comes first.
    if let Some(p) = deno_local_path().filter(|p| crate::platform::executable_file(p)) {
        return Some(("deno", p));
    }
    for name in ["deno", "node"] {
        let file = if cfg!(windows) { format!("{name}.exe") } else { name.to_string() };
        for dir in tool_dirs() {
            let path=dir.join(&file);
            if crate::platform::executable_file(&path) {
                let mut command=std::process::Command::new(&path);command.arg("--version");
                let valid=crate::platform::version_output(command).map(|out|runtime_version_supported(name,&String::from_utf8_lossy(&out.stdout))).unwrap_or(false);
                if valid {return Some((name,path));}
            }
        }
    }
    None
}
pub(crate) fn runtime_version_supported(name:&str,version:&str)->bool {
    let word=version.split_whitespace().find(|w|w.chars().next().map(|c|c.is_ascii_digit()||c=='v').unwrap_or(false)).unwrap_or("");
    let parts:Vec<u32>=word.trim_start_matches('v').split('.').map(|s|s.parse().unwrap_or(0)).collect();
    let major=parts.first().copied().unwrap_or(0);let minor=parts.get(1).copied().unwrap_or(0);
    match name {"node"=>major>=22,"deno"=>major>2||(major==2&&minor>=3),_=>false}
}
pub(crate) fn js_runtime() -> Option<&'static str> { js_runtime_path().map(|(name,_)| name) }

/// The runtime the app's own YouTube reader runs the player challenge in.
pub(crate) fn js_runtime_for_solver() -> Option<(&'static str, std::path::PathBuf)> { js_runtime_path() }

/// The JavaScript runtime yt-dlp will use ("deno", "node"…), if any.
pub fn js_runtime_name() -> Option<&'static str> { js_runtime() }

/// yt-dlp, ffmpeg and a JavaScript runtime are all there (file checks only,
/// no version probes: cheap enough for start-up).
pub fn helpers_present() -> bool {
    let local = ytdlp_local_path().filter(|p| crate::platform::executable_file(p));
    let ytdlp = ytdlp_on_path().is_some() || ytdlp_custom_path().is_some() || local.is_some();
    ytdlp && ffmpeg_path().is_some() && js_runtime().is_some()
}

/// Where the app keeps its own Deno (next to its yt-dlp).
pub fn deno_local_path() -> Option<std::path::PathBuf> {
    Some(crate::platform::helper_dir()?.join(if cfg!(windows) { "deno.exe" } else { "deno" }))
}

/// Deno's portable build for this machine (one executable in a zip).
pub(crate) fn deno_zip_url() -> Option<String> {
    const BASE: &str = "https://github.com/denoland/deno/releases/latest/download/";
    let file = if cfg!(all(windows, target_arch = "x86_64")) {
        "deno-x86_64-pc-windows-msvc.zip"
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        "deno-aarch64-pc-windows-msvc.zip"
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "deno-aarch64-apple-darwin.zip"
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        "deno-x86_64-apple-darwin.zip"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "deno-x86_64-unknown-linux-gnu.zip"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "deno-aarch64-unknown-linux-gnu.zip"
    } else {
        return None;
    };
    Some(format!("{BASE}{file}"))
}

/// One file out of a zip held in memory (stored or deflated, no zip64): what
/// a single-executable release archive needs, with no system tools.
pub(crate) fn zip_entry(zip: &[u8], name: &str) -> Result<Vec<u8>> {
    use std::io::Read;
    let u16_at = |i: usize| -> Result<usize> {
        zip.get(i..i + 2).map(|b| u16::from_le_bytes([b[0], b[1]]) as usize).ok_or_else(|| anyhow!("zip: truncated"))
    };
    let u32_at = |i: usize| -> Result<usize> {
        zip.get(i..i + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize).ok_or_else(|| anyhow!("zip: truncated"))
    };
    // End of central directory: the last "PK\x05\x06" (comment can follow).
    let eocd = (0..zip.len().saturating_sub(21))
        .rev()
        .take(70_000)
        .find(|&i| zip[i..].starts_with(b"PK\x05\x06"))
        .ok_or_else(|| anyhow!("zip: no directory"))?;
    let count = u16_at(eocd + 10)?;
    let mut at = u32_at(eocd + 16)?;
    for _ in 0..count {
        if !zip.get(at..).map(|b| b.starts_with(b"PK\x01\x02")).unwrap_or(false) {
            return Err(anyhow!("zip: bad directory"));
        }
        let method = u16_at(at + 10)?;
        let csize = u32_at(at + 20)?;
        let usize_ = u32_at(at + 24)?;
        let nlen = u16_at(at + 28)?;
        let xlen = u16_at(at + 30)?;
        let clen = u16_at(at + 32)?;
        let local = u32_at(at + 42)?;
        let entry = zip.get(at + 46..at + 46 + nlen).ok_or_else(|| anyhow!("zip: truncated"))?;
        let entry = String::from_utf8_lossy(entry);
        if entry.rsplit('/').next() == Some(name) {
            if !zip.get(local..).map(|b| b.starts_with(b"PK\x03\x04")).unwrap_or(false) {
                return Err(anyhow!("zip: bad entry"));
            }
            let data_at = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;
            let data = zip.get(data_at..data_at + csize).ok_or_else(|| anyhow!("zip: truncated entry"))?;
            let out = match method {
                0 => data.to_vec(),
                8 => {
                    let mut out = Vec::with_capacity(usize_);
                    flate2::read::DeflateDecoder::new(data).read_to_end(&mut out)?;
                    out
                }
                m => return Err(anyhow!("zip: unsupported method {m}")),
            };
            if out.len() != usize_ {
                return Err(anyhow!("zip: {name} unpacked to {} bytes, expected {usize_}", out.len()));
            }
            return Ok(out);
        }
        at += 46 + nlen + xlen + clen;
    }
    Err(anyhow!("zip: {name} not found"))
}

/// Install (or refresh) the app's own Deno, so yt-dlp can solve YouTube's
/// player challenges without the user installing anything. Blocking: call it
/// from a worker thread.
pub fn deno_install_blocking() -> Result<std::path::PathBuf> {
    let url = deno_zip_url().ok_or_else(|| anyhow!("no Deno build for this system"))?;
    let dst = deno_local_path().ok_or_else(|| anyhow!("no folder to keep Deno in"))?;
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let zip = rt.block_on(async {
        let client = EngineOpts::default().build_client()?;
        let resp = client.get(&url).send().await.map_err(|e| anyhow!("Deno download: {e}"))?;
        if !resp.status().is_success() {
            return Err(anyhow!("Deno download: HTTP {}", resp.status()));
        }
        let bytes = resp.bytes().await.map_err(|e| anyhow!("Deno download: {e}"))?;
        Ok::<_, anyhow::Error>(bytes)
    })?;
    if zip.len() < 5_000_000 {
        return Err(anyhow!("Deno download: suspicious payload ({} bytes)", zip.len()));
    }
    let exe = zip_entry(&zip, if cfg!(windows) { "deno.exe" } else { "deno" })?;
    let magic_ok = if cfg!(windows) { exe.starts_with(b"MZ") } else { exe.starts_with(b"\x7fELF") || exe.starts_with(&[0xcf, 0xfa]) };
    if !magic_ok {
        return Err(anyhow!("Deno download: not an executable"));
    }
    if let Some(dir) = dst.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = dst.with_extension("part");
    std::fs::write(&tmp, &exe)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
    }
    crate::platform::unquarantine(&tmp);
    std::fs::rename(&tmp, &dst)?;
    // Must answer like a supported Deno, or it is not kept.
    let mut cmd = std::process::Command::new(&dst);
    cmd.arg("--version");
    let ok = crate::platform::first_run_output(cmd)
        .map(|o| runtime_version_supported("deno", &String::from_utf8_lossy(&o.stdout)))
        .unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&dst);
        return Err(anyhow!("the downloaded Deno did not run"));
    }
    Ok(dst)
}

/// Whether a helper we fetched is old enough that YouTube has probably moved
/// on (extractors break within weeks).
pub(crate) async fn ytdlp_stale(path: &std::path::Path) -> bool {
    let Ok(meta) = tokio::fs::metadata(path).await else {
        return true;
    };
    match meta.modified().ok().and_then(|t| t.elapsed().ok()) {
        Some(age) => age.as_secs() > 30 * 24 * 3600,
        None => false,
    }
}

/// Whether a YouTube link should try yt-dlp first. The progressive file the
/// built-in engine can complete on its own tops out at 360p, so anything
/// above that — or an open "best" request — goes to the helper when one is
/// installed. Its failures fall straight back to the built-in path.
pub(crate) fn ytdlp_preferred(opts: &EngineOpts) -> bool {
    quality_cap(&opts.quality_pref).map(|h| h > 360).unwrap_or(true)
}

/// A YouTube playlist or channel page (not one video): its videos are listed
/// for picking instead of being downloaded as one file.
pub fn is_youtube_list(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("").trim_start_matches("www.").trim_start_matches("m.");
    if host != "youtube.com" {
        return false;
    }
    let path = u.path().trim_end_matches('/');
    (path == "/playlist" && u.query_pairs().any(|(k, _)| k == "list"))
        || path.starts_with("/@")
        || path.starts_with("/channel/")
        || path.starts_with("/c/")
        || path.starts_with("/user/")
}

/// A link to one video opened from a playlist: (the video alone, the whole
/// playlist). Not for lists only the signed-in user can open.
pub fn video_in_list(url: &str) -> Option<(String, String)> {
    let u = reqwest::Url::parse(url).ok()?;
    let host = u.host_str()?.trim_start_matches("www.").trim_start_matches("m.");
    if !["youtube.com", "youtu.be", "music.youtube.com"].contains(&host) || u.path() == "/playlist" {
        return None;
    }
    let list = u.query_pairs().find(|(k, _)| k == "list").map(|(_, v)| v.into_owned())?;
    let plain = list.len() > 4 && list.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    let id = youtube_id(url)?;
    // "RD…" is a mix: made for the viewer, it has no page of its own.
    plain.then(|| {
        let whole = if list.starts_with("RD") {
            format!("https://www.youtube.com/watch?v={id}&list={list}")
        } else {
            format!("https://www.youtube.com/playlist?list={list}")
        };
        (format!("https://www.youtube.com/watch?v={id}"), whole)
    })
}

#[cfg(test)]
#[test]
fn a_video_opened_from_a_playlist_is_both() {
    let (one, all) = video_in_list("https://www.youtube.com/watch?v=abcdefghijk&list=PL12345&index=3").unwrap();
    assert_eq!((one.as_str(), all.as_str()), ("https://www.youtube.com/watch?v=abcdefghijk", "https://www.youtube.com/playlist?list=PL12345"));
    assert!(video_in_list("https://youtu.be/abcdefghijk?list=PL12345").is_some());
    for no in ["https://www.youtube.com/watch?v=abcdefghijk", "https://www.youtube.com/watch?v=abcdefghijk&list=WL", "https://www.youtube.com/playlist?list=PL12345", "https://x.com/watch?v=abcdefghijk&list=PL12345"] {
        assert!(video_in_list(no).is_none(), "{no}");
    }
}

/// The videos of a playlist / channel: (watch URL, title), via yt-dlp's
/// flat listing (no video is downloaded). The list's own title comes first.
pub async fn playlist_entries(url: &str, opts: &EngineOpts) -> Result<(String, Vec<(String, String)>)> {
    let client = opts.build_client()?;
    let exe = ensure_ytdlp(&client).await?;
    let mut cmd = tokio::process::Command::from(ytdlp_command(&exe));
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("--flat-playlist").arg("--yes-playlist").arg("-J").arg("--no-warnings");
    if let Some((name, path)) = js_runtime_path() {
        cmd.arg("--js-runtimes").arg(format!("{name}:{}", path.display()));
    }
    if let Some(p) = opts.effective_proxy(url) {
        cmd.arg("--proxy").arg(p);
    }
    if crate::engine::ignore_cert_errors() || opts.ignore_certs {
        cmd.arg("--no-check-certificates");
    }
    cmd.arg(url).stdin(std::process::Stdio::null());
    let out = tokio::time::timeout(std::time::Duration::from_secs(120), cmd.output())
        .await
        .map_err(|_| anyhow!("listing the playlist took too long"))??;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("yt-dlp could not list it: {}", err.lines().last().unwrap_or("unknown error")));
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout)?;
    let title = v.get("title").and_then(|t| t.as_str()).unwrap_or("Playlist").to_string();
    let mut list = Vec::new();
    // Channels nest their tabs (Videos, Shorts) one level down.
    let mut stack: Vec<&serde_json::Value> = vec![&v];
    while let Some(node) = stack.pop() {
        for e in node.get("entries").and_then(|e| e.as_array()).into_iter().flatten().rev() {
            if e.get("entries").is_some() {
                stack.push(e);
                continue;
            }
            let id = e.get("id").and_then(|x| x.as_str()).unwrap_or("");
            let link = e
                .get("url")
                .and_then(|x| x.as_str())
                .filter(|u| u.starts_with("http"))
                .map(str::to_string)
                .or_else(|| (!id.is_empty()).then(|| format!("https://www.youtube.com/watch?v={id}")));
            if let Some(link) = link {
                let t = e.get("title").and_then(|x| x.as_str()).unwrap_or(id).to_string();
                list.push((link, t));
            }
        }
    }
    list.truncate(5000);
    Ok((title, list))
}

/// Which YouTube engine runs first (Settings -> Plugins -> YouTube):
/// "native" = the app's own engine, then yt-dlp; "ytdlp" = yt-dlp, then the
/// app's engine; "auto" (default) = whichever can deliver the requested
/// quality (YouTube serves the app's engine only its progressive streams in
/// full), with the other one as the fallback.
/// Whether the app's own YouTube reader runs for this download: not when
/// Settings put yt-dlp first, and not for "audio only" (yt-dlp makes the
/// MP3).
pub(crate) fn youtube_own_reader_allowed(opts: &EngineOpts) -> bool {
    // HDR is yt-dlp's (it picks the HDR stream and keeps it in an MKV).
    !wants_hdr(&opts.quality_pref)
        && opts.extras.at_most_lang()
        && crate::model::ui_pref_str("youtube_engine", "auto") != "ytdlp"
        && std::env::var("DOWNLOAD_CRAFT_NO_OWN_YOUTUBE").is_err()
}

pub(crate) fn youtube_ytdlp_first(opts: &EngineOpts) -> bool {
    // The app's other ways to read YouTube know no sound language.
    if wants_hdr(&opts.quality_pref) || !opts.extras.lang.is_empty() {
        return true;
    }
    match crate::model::ui_pref_str("youtube_engine", "auto").as_str() {
        "native" => false,
        "ytdlp" => true,
        _ => ytdlp_preferred(opts),
    }
}

/// Path to a usable yt-dlp: the user's if they have one, else the copy this
/// app fetched (refreshed when it has gone stale, since YouTube moves on).
/// `Err` means nothing is available and the caller should stay with the
/// built-in engine.
/// First-run readiness, run in the background when the app starts: fetch
/// every helper that is missing (yt-dlp, ffmpeg, and Deno — the JavaScript
/// runtime yt-dlp needs for YouTube), so the first video download does not
/// stop to fetch them. Sources the user set to their own copy or PATH are
/// left alone; a present helper costs one file check (yt-dlp is also
/// refreshed when it is over a month old). Returns lines for the app's log.
pub async fn prepare_helpers() -> Vec<String> {
    let mut log = Vec::new();
    let client = match EngineOpts::default().build_client() {
        Ok(c) => c,
        Err(e) => return vec![format!("Helpers: could not start a download client ({e:#})")],
    };
    let had_ytdlp = ytdlp_info().path.is_some();
    match ensure_ytdlp(&client).await {
        Ok(_) if !had_ytdlp => log.push("yt-dlp installed (video sites).".to_string()),
        Ok(_) => {}
        Err(e) => log.push(format!("yt-dlp could not be fetched yet ({e:#}) — it is tried again when a video needs it.")),
    }
    if ffmpeg_path().is_none() && FfmpegSource::from_settings() == FfmpegSource::Managed {
        match ensure_ffmpeg(&client).await {
            Ok(_) => log.push("ffmpeg installed (joins video and audio).".to_string()),
            Err(e) => log.push(format!("ffmpeg could not be fetched yet ({e:#}) — it is tried again when a video needs it.")),
        }
    }
    if js_runtime().is_none() {
        match tokio::task::spawn_blocking(deno_install_blocking).await {
            Ok(Ok(_)) => log.push("Deno installed (YouTube's player check).".to_string()),
            Ok(Err(e)) => log.push(format!("Deno could not be fetched yet ({e:#}) — install it from Settings → Download Engine.")),
            Err(_) => {}
        }
    }
    log
}

pub(crate) async fn ensure_ytdlp(client: &reqwest::Client) -> Result<std::path::PathBuf> {
    // On a phone it runs in the app's own Python.
    #[cfg(target_os = "android")]
    tokio::task::spawn_blocking(prepare).await.map_err(|e| anyhow!("{e}"))??;
    let source=YtdlpSource::from_settings();
    let local=ytdlp_local_path().filter(|p|crate::platform::executable_file(p));
    let (existing,managed)=select_ytdlp(source,ytdlp_on_path(),ytdlp_custom_path(),local);
    if !managed { if let Some(path)=existing{return Ok(path);} }
    let dst = ytdlp_local_path().ok_or_else(|| anyhow!("No writable application data folder for yt-dlp"))?;
    if crate::platform::executable_file(&dst) && !ytdlp_stale(&dst).await {
        return Ok(dst);
    }
    match fetch_ytdlp(client, &dst).await {
        Ok(()) => Ok(dst),
        // A failed refresh must not cost us a working older copy.
        Err(_) if crate::platform::executable_file(&dst) => Ok(dst),
        Err(e) => Err(e),
    }
}

/// Download the helper over `dst` (fetch to a sidecar, then rename, so a
/// half-written executable can never be launched).
pub(crate) async fn fetch_ytdlp(client: &reqwest::Client, dst: &std::path::Path) -> Result<()> {
    static FETCH:tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _guard=FETCH.lock().await;
    if let Some(dir) = dst.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let resp = client
        .get(YTDLP_URL)
        .send()
        .await
        .map_err(|e| anyhow!("yt-dlp fetch: {e:#}"))?;
    if !resp.status().is_success() {
        return Err(anyhow!("yt-dlp fetch: HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| anyhow!("yt-dlp fetch: {e:#}"))?;
    if bytes.len() < 1_000_000 {
        return Err(anyhow!(
            "yt-dlp fetch: suspicious payload ({} bytes)",
            bytes.len()
        ));
    }
    // Its checksum, from the list the release carries. (No list: the file came
    // over HTTPS from the same place, and it still has to start below.)
    if let Some(want) = ytdlp_sum(client).await {
        if want != sha256_hex(&bytes) {
            return Err(anyhow!("yt-dlp fetch: the file does not match its checksum; previous copy retained"));
        }
    }
    let tmp = dst.with_file_name(format!("yt-dlp.{}.part{}",std::process::id(),if cfg!(windows){".exe"}else{""}));
    tokio::fs::write(&tmp, &bytes).await?;
    #[cfg(unix)]
    {use std::os::unix::fs::PermissionsExt;tokio::fs::set_permissions(&tmp,std::fs::Permissions::from_mode(0o700)).await?;}
    crate::platform::unquarantine(&tmp);
    let probe = tmp.clone();
    let answered = tokio::task::spawn_blocking(move || ytdlp_first_version(&probe)).await.unwrap_or(None);
    if answered.is_none() {
        let _=tokio::fs::remove_file(&tmp).await;
        return Err(anyhow!("Downloaded yt-dlp did not start (blocked by antivirus, or this Windows is too old for it); previous copy retained"));
    }
    if let Err(e) = tokio::fs::rename(&tmp, dst).await {
        // Windows will not replace an executable that is running (a video
        // download using the old copy): move that one aside first.
        let old = dst.with_extension("old");
        let _ = tokio::fs::remove_file(&old).await;
        if tokio::fs::rename(dst, &old).await.is_err() || tokio::fs::rename(&tmp, dst).await.is_err() {
            let _ = tokio::fs::remove_file(&tmp).await;
            return Err(anyhow!("could not replace {} ({e}); close running downloads and try again", dst.display()));
        }
        let _ = tokio::fs::remove_file(&old).await;
    }
    Ok(())
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    format!("{:x}", sha2::Sha256::digest(data))
}

/// The checksum the latest yt-dlp release lists for this system's file.
async fn ytdlp_sum(client: &reqwest::Client) -> Option<String> {
    let (base, file) = YTDLP_URL.rsplit_once('/')?;
    let r = client.get(format!("{base}/SHA2-256SUMS")).send().await.ok()?;
    if !r.status().is_success() {
        return None;
    }
    sum_for(&r.text().await.ok()?, file)
}

/// The line "<sha256>  <file>" for exactly this file.
pub(crate) fn sum_for(list: &str, file: &str) -> Option<String> {
    list.lines().filter_map(|l| l.split_once("  ")).find(|(_, f)| f.trim() == file).map(|(s, _)| s.trim().to_ascii_lowercase())
}

/// `--version` of a copy that was just downloaded, with the long first-run
/// allowance (`platform::first_run_output`).
pub(crate) fn ytdlp_first_version(exe: &std::path::Path) -> Option<String> {
    let mut cmd = ytdlp_command(exe);
    cmd.arg("--version");
    let out = crate::platform::first_run_output(cmd)?;
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !v.is_empty()).then_some(v)
}

/// What Settings shows about the YouTube helper, and the copy it would run.
#[derive(Debug, Clone, Default)]
pub struct YtdlpInfo {
    /// The executable YouTube downloads would use right now.
    pub path: Option<std::path::PathBuf>,
    /// True when `path` is the copy this app fetched and keeps current.
    pub managed: bool,
    /// `yt-dlp --version`, when the executable answered.
    pub version: Option<String>,
    pub size: Option<u64>,
    /// The managed copy is past its 30-day refresh window.
    pub stale: bool,
    /// A copy found on PATH (the app never touches that one).
    pub on_path: Option<std::path::PathBuf>,
    /// JS runtime yt-dlp will be told about, if any.
    pub js_runtime: Option<String>,
    /// The picked custom executable is set *and* still on disk.
    pub custom_ok: bool,
}

/// What Settings shows about ffmpeg: yt-dlp needs it to merge separate video
/// and audio streams, which is every YouTube quality above 360p.
#[derive(Debug, Clone, Default)]
pub struct FfmpegInfo {
    pub path: Option<std::path::PathBuf>,
    pub version: Option<String>,
    pub size: Option<u64>,
    pub probe_path: Option<std::path::PathBuf>,
    /// `path` is the copy this app fetched and keeps in its own folder.
    pub managed: bool,
    /// A copy found on PATH (the app never touches that one).
    pub on_path: Option<std::path::PathBuf>,
}

impl FfmpegInfo {
    /// A short line for the card's identity row.
    pub fn meta(&self) -> String {
        if self.path.is_none() {
            return "not installed".to_string();
        }
        let mut bits = vec![if self.managed {
            "own copy".to_string()
        } else {
            "on PATH".to_string()
        }];
        if let Some(sz) = self.size {
            bits.push(crate::model::format_bytes(sz));
        }
        bits.join(" · ")
    }
}

/// Where the app keeps its own yt-dlp (the folder Settings can open).
pub fn ytdlp_bin_dir() -> Option<std::path::PathBuf> {
    ytdlp_local_path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// Ask the helper for its version. This *runs* it (about a second for the
/// frozen build), so never call it from a UI thread.
pub(crate) fn ytdlp_version(exe: &std::path::Path) -> Option<String> {
    let mut cmd = ytdlp_command(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("--version");
    let out = crate::platform::version_output(cmd)?;
    if !out.status.success() {
        return None;
    }
    let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if v.is_empty() {
        None
    } else {
        Some(v)
    }
}

/// Snapshot for the Settings window. Blocking (it runs the helper to ask its
/// version): call it from a worker thread.
pub fn ytdlp_info() -> YtdlpInfo {
    let source = YtdlpSource::from_settings();
    let on_path = ytdlp_on_path();
    let local = ytdlp_local_path();
    let custom = ytdlp_custom_path();
    let managed_present = local.as_deref().map(crate::platform::executable_file).unwrap_or(false);
    // Same order `ensure_ytdlp` uses, so what Settings shows is what a
    // YouTube download would really run.
    let (path, managed) = select_ytdlp(source,on_path.clone(),custom.clone(),local.clone().filter(|_|managed_present));
    let meta = path.as_deref().and_then(|p| std::fs::metadata(p).ok());
    let stale = match (managed, local.as_deref()) {
        (true, Some(p)) => std::fs::metadata(p)
            .and_then(|m| m.modified())
            .map(|t| t.elapsed().map(|e| e.as_secs() > 30 * 24 * 3600).unwrap_or(false))
            .unwrap_or(true),
        _ => false,
    };
    YtdlpInfo {
        version: path.as_deref().and_then(ytdlp_version),
        size: meta.as_ref().map(|m| m.len()),
        path,
        managed,
        stale,
        on_path,
        js_runtime: js_runtime().map(str::to_string),
        custom_ok: custom.is_some(),
    }
}

/// Where the app's own copy lives, for the "App's own copy" line in Settings.
pub fn ytdlp_managed_path() -> Option<std::path::PathBuf> {
    ytdlp_local_path()
}

/// ffmpeg, as resolved by the Settings source choice. Blocking (it runs
/// `ffmpeg -version` to learn the version): call it from a worker thread.
pub fn ffmpeg_info() -> FfmpegInfo {
    let path = ffmpeg_path();
    let version = path.as_deref().and_then(ffmpeg_version);
    let size = path
        .as_deref()
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len());
    let managed = match (&path, ffmpeg_local_path()) {
        (Some(p), Some(local)) => *p == local,
        _ => false,
    };
    FfmpegInfo {
        path,
        version,
        size,
        probe_path: ffprobe_path(),
        managed,
        on_path: ffmpeg_on_path(),
    }
}

/// `ffmpeg -version` opens with "ffmpeg version 7.1-full_build-www.gyan.dev
/// Copyright (c) …": the release build around the word "version".
pub(crate) fn ffmpeg_version(exe: &std::path::Path) -> Option<String> {
    let mut cmd = std::process::Command::new(exe);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("-version");
    let out = crate::platform::version_output(cmd)?;
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?.trim();
    let mut words = first.split_whitespace();
    if words.next()? != "ffmpeg" {
        return None;
    }
    if words.next()? != "version" {
        return None;
    }
    let v = words.next()?.to_string();
    // Gyan/BtbN builds append their own build id ("9.0.2-full_build-www…");
    // the card only needs the version proper.
    let short = v.split('-').next().unwrap_or(&v);
    let v = if short.starts_with(|c: char| c.is_ascii_digit()) && short.contains('.') {
        short.to_string()
    } else {
        v
    };
    (!v.is_empty()).then_some(v)
}

// ---------------------------------------------------------------- ffmpeg ----
//
// Merging separate video + audio legs is the one thing the built-in engine
// cannot do itself. Like yt-dlp, ffmpeg can now be the app's own copy: fetched
// once (static build, ~30 MB gzip → ~80 MB exe), then reused. A copy the user
// installed keeps winning when they choose PATH or pick one themselves.

/// Static builds the app fetches. They are single-file executables (gzip
/// compressed), so no archive extraction and no DLLs next to them. Windows
/// on ARM runs the x64 one; there is none for 32-bit Windows.
pub(crate) const FFMPEG_GZ_URL: &str = if cfg!(windows) {
    "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffmpeg-win32-x64.gz"
} else if cfg!(target_os = "macos") {
    "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffmpeg-darwin-arm64.gz"
} else {
    "https://github.com/eugeneware/ffmpeg-static/releases/latest/download/ffmpeg-linux-x64.gz"
};

pub(crate) const FFMPEG_BIN: &str = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };

/// How the user wants ffmpeg sourced — same three-way choice as yt-dlp.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FfmpegSource {
    Managed,
    Path,
    Custom,
}

impl Default for FfmpegSource {
    fn default() -> Self {
        // Matches `Settings::default()`.
        FfmpegSource::Managed
    }
}

impl FfmpegSource {
    pub(crate) fn from_settings() -> Self {
        match crate::model::ui_pref_str("ffmpeg_source", "").as_str() {
            "path" => FfmpegSource::Path,
            "custom" => FfmpegSource::Custom,
            "managed" => FfmpegSource::Managed,
            // Installs that predate the three-way choice: keep using the
            // ffmpeg they already have on PATH instead of fetching 60 MB.
            _ => {
                if ffmpeg_on_path().is_some() {
                    FfmpegSource::Path
                } else {
                    FfmpegSource::Managed
                }
            }
        }
    }
}

/// The user's own ffmpeg, when they picked one *and* it is still on disk.
pub(crate) fn ffmpeg_custom_path() -> Option<std::path::PathBuf> {
    let raw = crate::model::ui_pref_str("ffmpeg_custom_path", "");
    let raw = raw.trim();
    if raw.is_empty() {
        return None;
    }
    let p = std::path::PathBuf::from(raw);
    p.is_file().then_some(p)
}

/// Where a self-fetched ffmpeg lives (same `bin` folder as yt-dlp).
pub(crate) fn ffmpeg_local_path() -> Option<std::path::PathBuf> {
    #[cfg(unix)]
    { return crate::helpers::managed_ffmpeg_path(); }
    #[cfg(windows)]
    {
    let usual = std::env::var_os("LOCALAPPDATA").map(|b| std::path::PathBuf::from(b).join("download_craft").join("bin").join(FFMPEG_BIN));
    crate::model::beside_program(&std::path::Path::new("bin").join(FFMPEG_BIN), usual)
    }
}

/// Where the app's own ffmpeg lives, for Settings.
pub fn ffmpeg_bin_dir() -> Option<std::path::PathBuf> {
    ffmpeg_local_path().and_then(|p| p.parent().map(|d| d.to_path_buf()))
}

/// A usable ffmpeg, fetching the app's own copy when the source allows it and
/// nothing else is present. Called right before a merge, so a first 1080p
/// download sets itself up instead of failing with "install ffmpeg".
pub async fn ensure_ffmpeg(client: &reqwest::Client) -> Result<std::path::PathBuf> {
    if let Some(p) = ffmpeg_path() {
        return Ok(p);
    }
    // No FFmpeg on a phone: joining picture and sound uses Android's own
    // muxer (`ffmpeg_mux`); converting (MP3, AAC) is not possible there.
    #[cfg(target_os = "android")]
    {
        let _ = client;
        return Err(anyhow!("FFmpeg is not in the Android app: pick M4A for the sound"));
    }
    #[allow(unreachable_code)]
    match FfmpegSource::from_settings() {
        FfmpegSource::Custom => Err(anyhow!(
            "the custom ffmpeg path in Settings no longer exists — pick it again under Settings → Download Engine"
        )),
        FfmpegSource::Path => Err(anyhow!(
            "no ffmpeg on PATH — install it, or switch Settings → Download Engine to \u{201c}App's own copy\u{201d} and the app fetches one"
        )),
        FfmpegSource::Managed => {
            // Unit tests never reach the network: the managed fetch belongs to
            // the app, and a test box without ffmpeg must not download 60 MB.
            #[cfg(test)]
            {
                let _ = client;
                return Err(anyhow!(
                    "managed ffmpeg is not fetched in tests"
                ));
            }
            #[cfg(not(test))]
            {
                #[cfg(unix)]
                { let _ = client; crate::helpers::install_ffmpeg() }
                #[cfg(windows)]
                { fetch_ffmpeg(client, false).await }
            }
        }
    }
}

/// Fetch (or refresh) the app's own ffmpeg.
pub(crate) async fn fetch_ffmpeg(client: &reqwest::Client, force: bool) -> Result<std::path::PathBuf> {
    let dst = ffmpeg_local_path().ok_or_else(|| anyhow!("no LOCALAPPDATA to keep ffmpeg in"))?;
    if cfg!(target_arch = "x86") {
        return Err(anyhow!(
            "the app has no 32-bit FFmpeg to fetch: put a 32-bit ffmpeg.exe on this PC and pick it in Settings → Download Engine"
        ));
    }
    fetch_gz_binary(client, FFMPEG_GZ_URL, &dst, "ffmpeg").await.map_err(|e| {
        anyhow!("{e:#} — check the connection, or pick a copy in Settings → Download Engine")
    })?;
    // ffprobe is no longer fetched (about 79 MB): the app reads finished
    // files itself (`mediainfo`) and asks ffmpeg for anything else. A copy
    // already there is still used.
    let _ = force;
    Ok(dst)
}

/// Download a gzip-compressed static executable and unpack it next to `dst`.
/// The payload lands in a sidecar first and is only renamed into place after
/// the decompressed file is verified, so a half-written binary is never run.
pub(crate) async fn fetch_gz_binary(
    client: &reqwest::Client,
    url: &str,
    dst: &std::path::Path,
    label: &str,
) -> Result<()> {
    if let Some(dir) = dst.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| anyhow!("{label} fetch: {e}"))?;
    if !resp.status().is_success() {
        return Err(anyhow!("{label} fetch: HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| anyhow!("{label} fetch: {e}"))?;
    // Compressed builds are tens of MB; anything tiny is an error page.
    if bytes.len() < 5_000_000 {
        return Err(anyhow!(
            "{label} fetch: suspicious payload ({} bytes)",
            bytes.len()
        ));
    }
    let dst = dst.to_path_buf();
    let label_owned = label.to_string();
    tokio::task::spawn_blocking(move || -> Result<()> {
        use std::io::{Read, Write};
        let tmp = dst.with_extension("part");
        let mut dec = flate2::read::GzDecoder::new(&bytes[..]);
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut dec, &mut out)?;
        out.flush()?;
        drop(out);
        let mut head = [0u8; 2];
        let mut f = std::fs::File::open(&tmp)?;
        let n = f.read(&mut head)?;
        let ok_magic = if cfg!(windows) {
            n == 2 && &head == b"MZ"
        } else {
            n == 2 && &head == b"\x7fE"
        };
        if !ok_magic || std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0) < 10_000_000 {
            let _ = std::fs::remove_file(&tmp);
            return Err(anyhow!(
                "{label_owned} unpack: payload is not a static executable"
            ));
        }
        std::fs::rename(&tmp, &dst)?;
        Ok(())
    })
    .await
    .map_err(|e| anyhow!("{label} unpack: {e}"))??;
    Ok(())
}

/// Re-fetch the app's own ffmpeg now (the Settings "Re-download" button).
/// Blocking: call it from a worker thread.
pub fn ffmpeg_refresh_blocking() -> Result<std::path::PathBuf> {
    #[cfg(unix)]
    { return crate::helpers::install_ffmpeg(); }
    #[cfg(windows)]
    {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let client = EngineOpts::default().build_client()?;
        fetch_ffmpeg(&client, true).await
    })
    }
}

/// Dotted numbers of a version or release tag ("2026.08.19" → [2026, 8, 19],
/// "b6.1.1" → [6, 1, 1], "9.0.2-full_build" → [9, 0, 2]).
pub(crate) fn version_parts(v: &str) -> Vec<u64> {
    let start = v.find(|c: char| c.is_ascii_digit()).unwrap_or(v.len());
    let core = v[start..].split(|c: char| !(c.is_ascii_digit() || c == '.')).next().unwrap_or("");
    core.split('.').filter_map(|p| p.parse().ok()).collect()
}

/// True when `have` is an older release than `latest` (missing parts count
/// as 0, so "2026.08.19" < "2026.08.19.1"). Unparseable input is never
/// called older: no update is better than a wrong one.
pub fn version_older(have: &str, latest: &str) -> bool {
    let (a, b) = (version_parts(have), version_parts(latest));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let n = a.len().max(b.len());
    let at = |v: &[u64], i: usize| v.get(i).copied().unwrap_or(0);
    (0..n).map(|i| (at(&a, i), at(&b, i))).find(|(x, y)| x != y).is_some_and(|(x, y)| x < y)
}

/// Newest release tag of a GitHub repo ("yt-dlp/yt-dlp"), or `None` offline.
///
/// GitHub's API answers 60 questions an hour per address, and a phone on
/// mobile data shares its address with many others: refused there, the tag is
/// read from where the release page leads (".../releases/tag/<tag>").
pub(crate) async fn latest_release_tag(client: &reqwest::Client, repo: &str) -> Option<String> {
    if let Some(tag) = release_tag_from_api(client, repo).await {
        return Some(tag);
    }
    let page = client
        .head(format!("https://github.com/{repo}/releases/latest"))
        .header(reqwest::header::USER_AGENT, format!("download_craft/{}", crate::model::APP_VERSION))
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    tag_in_link(page.url().as_str())
}

/// The tag a GitHub release page's address names.
fn tag_in_link(link: &str) -> Option<String> {
    let tag = link.split_once("/releases/tag/")?.1.split(['?', '#', '/']).next()?;
    (!tag.is_empty()).then(|| tag.to_string())
}

#[cfg(test)]
mod release_tag_tests {
    use super::tag_in_link;

    #[test]
    fn a_release_page_names_its_tag() {
        assert_eq!(tag_in_link("https://github.com/yt-dlp/yt-dlp/releases/tag/2026.12.12").as_deref(), Some("2026.12.12"));
        assert_eq!(tag_in_link("https://github.com/a/b/releases/tag/b6.1?x=1").as_deref(), Some("b6.1"));
        assert_eq!(tag_in_link("https://github.com/yt-dlp/yt-dlp/releases/latest"), None);
        assert_eq!(tag_in_link("https://github.com/yt-dlp/yt-dlp/releases"), None);
    }
}

async fn release_tag_from_api(client: &reqwest::Client, repo: &str) -> Option<String> {
    let v: serde_json::Value = client
        .get(format!("https://api.github.com/repos/{repo}/releases/latest"))
        // GitHub's API rejects requests without a User-Agent.
        .header(reqwest::header::USER_AGENT, format!("download_craft/{}", crate::model::APP_VERSION))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .json()
        .await
        .ok()?;
    v.get("tag_name").and_then(|t| t.as_str()).map(str::to_string)
}

/// Settings → Plugins on open: compare yt-dlp with its latest release and
/// replace the app's own copy when it is older. A copy the user chose (PATH
/// or custom) is theirs: it is reported, never overwritten. Returns the line
/// the card shows ("" when nothing could be checked).
pub fn ytdlp_update_check_blocking() -> String {
    let info = ytdlp_info();
    let Some(have) = info.version.clone() else { return String::new() };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(_) => return String::new(),
    };
    rt.block_on(async {
        let Ok(client) = EngineOpts::default().build_client() else { return String::new() };
        let Some(latest) = latest_release_tag(&client, "yt-dlp/yt-dlp").await else {
            return "Could not check for a newer yt-dlp (offline?).".to_string();
        };
        if !version_older(&have, &latest) {
            return format!("yt-dlp {have} is the latest release.");
        }
        if !info.managed {
            return format!(
                "yt-dlp {latest} is available; this copy is {have}. Pick \"App-managed\" to have it kept up to date, or update your own copy."
            );
        }
        let Some(dst) = ytdlp_local_path() else { return String::new() };
        match fetch_ytdlp(&client, &dst).await {
            Ok(()) => format!("Updated yt-dlp {have} → {latest}."),
            Err(e) => format!("yt-dlp {latest} is available, but the update failed: {e:#}"),
        }
    })
}

/// Same for the app's own ffmpeg. Only a managed copy is compared: its
/// releases come from the static-build project the app fetches from, which
/// says nothing about a build the user installed (Gyan, BtbN, a package
/// manager), so those are left alone.
pub fn ffmpeg_update_check_blocking() -> String {
    let info = ffmpeg_info();
    if !info.managed {
        return String::new();
    }
    let Some(have) = info.version.clone() else { return String::new() };
    let rt = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
        Ok(rt) => rt,
        Err(_) => return String::new(),
    };
    let latest = rt.block_on(async {
        let client = EngineOpts::default().build_client().ok()?;
        latest_release_tag(&client, "eugeneware/ffmpeg-static").await
    });
    let Some(latest) = latest else {
        return "Could not check for a newer ffmpeg (offline?).".to_string();
    };
    if !version_older(&have, &latest) {
        return format!("ffmpeg {have} is the latest build.");
    }
    match ffmpeg_refresh_blocking() {
        Ok(_) => format!("Updated ffmpeg {have} → {}.", latest.trim_start_matches('b')),
        Err(e) => format!("A newer ffmpeg is available, but the update failed: {e:#}"),
    }
}

/// Replace the app's own copy of yt-dlp now — the Settings "Re-download"
/// button. Works whether or not a copy is on PATH, and whether or not the
/// existing one looks stale; the fetched file is parsed-checked by size only
/// (yt-dlp ships as one executable).
pub fn ytdlp_refresh_blocking() -> Result<std::path::PathBuf> {
    let dst = ytdlp_local_path().ok_or_else(|| anyhow!("No writable application data folder for yt-dlp"))?;
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    rt.block_on(async {
        let client = EngineOpts::default().build_client()?;
        fetch_ytdlp(&client, &dst).await?;
        Ok(dst)
    })
}
