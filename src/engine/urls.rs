//! Links: what a URL is (a stream, a fragment, a social post, a YouTube page), HTTP errors in plain words, and per-host connection slots.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Lock a mutex even when poisoned (a panicking holder must not cascade
/// into every UI poll and engine task — take the guard anyway).
pub(crate) fn mutex_guard<'a, T>(m: &'a std::sync::Mutex<T>) -> std::sync::MutexGuard<'a, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// ---- per-host connection cap (Queue v2) ------------------------------------
//
// IDM-style "max connections per server": one process-wide semaphore per host,
// shared by every download, so a burst of jobs cannot hammer a CDN with more
// sockets than the user allows. 0 = no extra cap (opt-in in Settings).

pub(crate) type HostSlotMap = std::collections::HashMap<String, (usize, Arc<tokio::sync::Semaphore>)>;
pub(crate) static HOST_SLOTS: std::sync::OnceLock<std::sync::Mutex<HostSlotMap>> = std::sync::OnceLock::new();

pub(crate) fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_ascii_lowercase()))
        .unwrap_or_default()
}

/// Hold a connection slot for `url`'s host until the permit is dropped.
pub(crate) async fn host_slot(url: &str, cap: usize) -> Option<tokio::sync::OwnedSemaphorePermit> {
    host_gate(url, cap)?.acquire_owned().await.ok()
}

/// The process-wide semaphore for `url`'s host (None = no cap).
pub(crate) fn host_gate(url: &str, cap: usize) -> Option<Arc<tokio::sync::Semaphore>> {
    if cap == 0 {
        return None;
    }
    let host = host_of(url);
    if host.is_empty() {
        return None;
    }
    let sem = {
        let map = HOST_SLOTS.get_or_init(|| std::sync::Mutex::new(HostSlotMap::new()));
        let mut g = mutex_guard(map);
        match g.get(&host) {
            // A changed cap gets a fresh semaphore; old permits die with it.
            Some((c, s)) if *c == cap => s.clone(),
            _ => {
                let s = Arc::new(tokio::sync::Semaphore::new(cap));
                g.insert(host, (cap, s.clone()));
                s
            }
        }
    };
    Some(sem)
}

/// Marker for HTTP refusals that must NOT be retried (401/403): the same
/// request will fail the same way. Attached to the error (instead of
/// matching "403" substrings in rendered text, which false-positives on
/// byte counts and wrapped messages).
#[derive(Debug)]
pub(crate) struct FinalHttp(String);

impl std::fmt::Display for FinalHttp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for FinalHttp {}

pub(crate) fn final_err(msg: String) -> anyhow::Error {
    anyhow::Error::new(FinalHttp(msg))
}

/// Map an HTTP failure to an actionable message. A bare `403` on a
/// googlevideo link almost always means a stale/session-locked stream URL
/// (they expire and are IP/session-bound) — retrying the same URL is
/// pointless, so callers fail fast on these instead of burning retries.
pub(crate) fn http_status_err(url: &str, e: reqwest::Error) -> anyhow::Error {
    match e.status() {
        Some(s) => http_code_err(url, s.as_u16()),
        None => anyhow!("network: {e}"),
    }
}

/// [`http_status_err`] for a bare status code.
pub(crate) fn http_code_err(url: &str, code: u16) -> anyhow::Error {
    let status = reqwest::StatusCode::from_u16(code).ok();
    if status == Some(reqwest::StatusCode::FORBIDDEN) {
        if url.contains("googlevideo.com")
            || url.contains("youtube.com")
            || url.contains("youtu.be")
        {
            return final_err(
                "YouTube refused this link (403) — stream links expire and are locked to the browser session that created them: replay the video, reopen the ⬇ Download this video menu for a fresh quality row, and download that (progressive ≤720p saves as one ready file)".to_string(),
            );
        }
        return final_err(
            "server refused (403 Forbidden) — it likely needs login or cookies: open the page in your browser and capture it with the Download Craft extension".to_string(),
        );
    }
    if status == Some(reqwest::StatusCode::UNAUTHORIZED) {
        return final_err(
            "server needs a login (401) — add the username/password in the Add dialog's advanced section, or capture via the browser extension".to_string(),
        );
    }
    match status {
        Some(s) => anyhow!("HTTP {s}"),
        None => anyhow!("HTTP {code}"),
    }
}

/// Errors that mean no connection was made at all (name lookup, routing).
pub(crate) fn unreachable_host(low: &str) -> bool {
    [
        "dns error",
        "failed to lookup address",
        "no such host",
        "name or service not known",
        "network is unreachable",
        "host is unreachable",
        "address not available",
        "requested address is not valid",
        "no route to host",
    ]
    .iter()
    .any(|k| low.contains(k))
}

/// Settings → "Ignore SSL certificate errors" (off by default): downloads
/// then accept a server whose certificate is expired, self-signed or for
/// another name (#48: some file hosts' download servers).
pub(crate) fn ignore_cert_errors() -> bool {
    crate::model::ui_pref_bool("ignore_cert_errors", false)
}

/// Plain words for failures whose raw text helps nobody: a redirect loop
/// (almost always a login or cookie wall) and certificate problems
/// (bypassed only with Settings' "Ignore SSL certificate errors").
pub(crate) fn explain_failure(raw: &str) -> Option<&'static str> {
    let low = raw.to_ascii_lowercase();
    if proxy_sign_in(&low) {
        return Some(PROXY_SIGN_IN);
    }
    if low.contains("too many redirects") || low.contains("redirect loop") {
        return Some("the server keeps redirecting (usually a login or cookie wall) — open the page in the browser and capture the download with the extension");
    }
    if low.contains("certificate") || low.contains("unknownissuer") || low.contains("invalid peer certificate") {
        return Some("the site's security certificate is not valid (expired, self-signed or for another name). If you trust this site, turn on \"Ignore SSL certificate errors\" in Settings and try again");
    }
    None
}

/// The extension looks for "proxy asks for a sign-in" in it: the browser then
/// downloads the file itself (`proxySignIn` in background.js).
pub(crate) const PROXY_SIGN_IN: &str = "the proxy asks for a sign-in that the app does not have. A VPN add-on works only inside the browser, so let the browser download this file, or use the VPN's own program instead of its add-on. A proxy with a user name and password can be set in Settings, Proxy";

/// An error (in small letters) of a proxy that wants a user name and password.
pub(crate) fn proxy_sign_in(low: &str) -> bool {
    low.contains("proxy authorization required")
        || low.contains("proxy authentication required")
        || low.contains("proxy asks for a sign-in")
        || (low.contains("socks") && low.contains("auth"))
}

/// Whether the proxy in `opts` turns the app away for want of a sign-in
/// (issue #60: a VPN add-on's proxy, whose password only the add-on has).
/// Asked with a small request to the site's front page, not the download's
/// own link (some links work once). Any other trouble is left to the download.
pub(crate) async fn proxy_refuses(opts: &EngineOpts, url: &str) -> bool {
    let (Ok(client), Ok(mut u)) = (opts.build_client(), reqwest::Url::parse(url)) else { return false };
    u.set_path("/");
    u.set_query(None);
    u.set_fragment(None);
    match client.head(u).timeout(std::time::Duration::from_secs(8)).send().await {
        Ok(r) => r.status() == reqwest::StatusCode::PROXY_AUTHENTICATION_REQUIRED,
        Err(e) => proxy_sign_in(&format!("{:#}", anyhow::Error::new(e)).to_ascii_lowercase()),
    }
}

pub(crate) fn is_final_http_error(e: &anyhow::Error) -> bool {
    e.downcast_ref::<FinalHttp>().is_some()
}

/// Saturating counter decrement (plain `fetch_sub` wraps to u64::MAX on
/// underflow — which once painted a stuck-full progress bar).
pub(crate) fn sub_saturating(a: &std::sync::atomic::AtomicU64, n: u64) {
    a.try_update(Ordering::SeqCst, Ordering::SeqCst, |v| Some(v.saturating_sub(n)))
        .ok();
}

pub(crate) fn is_googlevideo_url(url: &str) -> bool {
    url.contains("googlevideo.com") || is_youtube_media_file(url)
}

/// A link to one of YouTube's file servers, not to a video's page:
/// `*.googlevideo.com`, `*.c.youtube.com` (YouTube Studio's Download hands
/// these out) or any `/videoplayback`. It is downloaded as the file it is;
/// the YouTube page reader refused it ("not a YouTube video link") and
/// that opened a problem report (#47).
pub(crate) fn is_youtube_media_file(url: &str) -> bool {
    let Ok(u) = reqwest::Url::parse(url) else { return false };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    host.ends_with(".googlevideo.com")
        || host.ends_with(".c.youtube.com")
        || ((host == "youtube.com" || host.ends_with(".youtube.com")) && u.path() == "/videoplayback")
}

/// Major Chrome version from a UA string ("... Chrome/126.0 ...") for
/// Client Hints. None when the UA isn't Chrome-based (custom UAs silently
/// skip hints rather than lie).
pub(crate) fn chrome_major(ua: &str) -> Option<u32> {
    let p = ua.find("Chrome/")? + "Chrome/".len();
    ua[p..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect::<String>()
        .parse::<u32>()
        .ok()
        .filter(|v| (50..=999).contains(v))
}

/// Signed, throttled social CDN links (Facebook/Instagram reels): parallel
/// Range requests get cut, and the URL itself expires mid-download.
pub(crate) fn is_fragile_cdn(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    low.contains("fbcdn")
        || low.contains("facebook.com")
        || low.contains("cdninstagram.com")
        || low.contains("instagram.com")
        || low.contains("fbsbx.com")
        || low.contains("scontent")
        || low.contains("lookaside.")
}

/// The media *page* a captured social CDN asset belongs to, when handing that
/// page to yt-dlp is both possible and safe. Facebook/Instagram players stream
/// adaptive representations - a video-only DASH quality plus a separate
/// audio-only one - and the browser captures whichever the player was
/// fetching, which is why such a capture downloads as a silent video. The page
/// is where both legs can be found, but only a referer naming ONE video
/// (reel/watch/video/photo page) may be used: a feed, profile or home page
/// could resolve to a different video entirely.
pub(crate) fn social_page_url(asset: &str, referer: &str) -> Option<String> {
    if !is_fragile_cdn(asset) {
        return None;
    }
    let page = referer.trim();
    if page.is_empty() || !page.starts_with("http") {
        return None;
    }
    let low = page.to_ascii_lowercase();
    let social = low.contains("facebook.com")
        || low.contains("fb.watch")
        || low.contains("fb.gg")
        || low.contains("instagram.com");
    if !social {
        return None;
    }
    let names_one_video = low.contains("/reel/")
        || low.contains("/reels/")
        || low.contains("/watch")
        || low.contains("/videos/")
        || low.contains("/video.php")
        || low.contains("/tv/")
        || low.contains("/p/")
        || low.contains("/share/")
        || low.contains("?v=");
    if !names_one_video {
        return None;
    }
    Some(page.to_string())
}

/// A URL naming an individual media fragment, rather than an ordinary
/// complete file which merely supports HTTP Range requests.
pub(crate) fn is_media_fragment(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false; };
    let path = u.path().to_ascii_lowercase();
    let leaf = path.rsplit('/').next().unwrap_or("");
    if [".m4s", ".cmfv", ".cmfa", ".mpd.seg"].iter().any(|e| path.ends_with(e)) { return true; }
    if path.ends_with(".ts") {
        let stem = leaf.trim_end_matches(".ts");
        if stem.bytes().all(|c| c.is_ascii_digit())
            || ["seg", "segment", "chunk", "fragment", "s", "filesequence", "sequence"].iter()
                .any(|p| stem.strip_prefix(p).map(|v| v.trim_start_matches(['-', '_']).starts_with(|c: char| c.is_ascii_digit())).unwrap_or(false)) {
            return true;
        }
    }
    let media = [".mp4", ".m4a", ".webm", ".mp3", ".aac", ".ts"].iter().any(|e| path.ends_with(e));
    media && u.query_pairs().any(|(k,v)| {
        k == "bytestart" || k == "byteend" || (k == "range" && v.split_once('-').map(|(a,b)|
            !a.is_empty() && !b.is_empty() && a.bytes().all(|c| c.is_ascii_digit()) && b.bytes().all(|c| c.is_ascii_digit())
        ).unwrap_or(false))
    })
}

pub(crate) fn fragment_page(raw: &str, referer: &str) -> Result<Option<String>> {
    if !is_media_fragment(raw) { return Ok(None); }
    let page = url::Url::parse(referer).ok().filter(|u| matches!(u.scheme(), "http" | "https")
        && !looks_media_url(referer) && !is_media_fragment(referer));
    page.map(|p| Some(p.to_string())).ok_or_else(|| anyhow!(
        "this URL is a playback fragment, not the complete media — capture the full playlist or the specific player page"))
}

/// Vimeo fragments are not progressive MP4 files, even when named .mp4.
pub(crate) fn is_vimeo_fragment(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false; };
    let host = u.host_str().unwrap_or("");
    (host == "vimeocdn.com" || host.ends_with(".vimeocdn.com"))
        && (u.path().contains("/v2/range/") || u.query_pairs().any(|(k, v)| {
            k == "range" && v.split_once('-').map(|(a, b)| {
                !a.is_empty() && !b.is_empty()
                    && a.bytes().all(|c| c.is_ascii_digit())
                    && b.bytes().all(|c| c.is_ascii_digit())
            }).unwrap_or(false)
        }))
}

/// Manifests and adaptive legs need audio-aware resolution, not HLS concat.
pub(crate) fn is_vimeo_adaptive(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false; };
    let host = u.host_str().unwrap_or("");
    (host == "vimeocdn.com" || host.ends_with(".vimeocdn.com"))
        && (is_playlist_url(raw) || is_vimeo_fragment(raw)
            || host.starts_with("vod-adaptive.") || host.starts_with("vod-adaptive-"))
}

pub(crate) fn vimeo_download_target(raw: &str, referer: &str) -> Result<Option<String>> {
    if is_vimeo_video_page(raw) { return Ok(Some(raw.to_string())); }
    if !is_vimeo_adaptive(raw) { return Ok(None); }
    if is_vimeo_video_page(referer) { return Ok(Some(referer.to_string())); }
    if is_playlist_url(raw) { return Ok(Some(raw.to_string())); }
    Err(anyhow!("Vimeo URL is only a playback fragment — capture the full manifest or the specific Vimeo player URL"))
}

/// The page of one video post on Instagram, TikTok, X / Twitter or Reddit
/// (never a profile or a feed): the browser extension hands these over for
/// the video under its button.
pub(crate) fn social_video_page(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false };
    if !matches!(u.scheme(), "http" | "https") {
        return false;
    }
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).or_else(|| host.strip_prefix("old.")).unwrap_or(&host).to_string();
    let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
    let id = |s: &&str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-');
    let digits = |s: &&str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match host.as_str() {
        "instagram.com" => {
            // /reel/<id>, /reels/<id>, /p/<id>, /tv/<id>, also /<user>/reel/<id>
            parts.windows(2).any(|w| matches!(w[0], "reel" | "reels" | "p" | "tv") && id(&w[1]))
        }
        // /@user/video/<digits> (the user part may be empty: /@/video/<id>)
        "tiktok.com" => parts.windows(2).any(|w| w[0] == "video" && digits(&w[1])),
        "x.com" | "twitter.com" | "mobile.twitter.com" => {
            parts.len() >= 3 && parts[1] == "status" && digits(&parts[2])
        }
        "reddit.com" => parts.len() >= 4 && parts[0] == "r" && parts[2] == "comments" && id(&parts[3]),
        "v.redd.it" => parts.len() == 1 && id(&parts[0]),
        _ => false,
    }
}

/// The extension's "Audio only" choice: yt-dlp fetches the best audio.
/// The sound alone: "audio" (saved as MP3), "audio-m4a" (YouTube's own
/// AAC track as served, no re-encoding) or "audio-aac" (that AAC track as a
/// plain .aac file, never Opus).
pub(crate) fn wants_audio_only(pref: &str) -> bool {
    let p = pref.trim().to_ascii_lowercase();
    matches!(p.as_str(), "audio" | "mp3" | "audio-m4a" | "m4a" | "audio-aac" | "aac")
}

/// The sound alone as a plain AAC file (.aac): YouTube's AAC track copied
/// out of its M4A, or Opus converted when a video has no AAC track.
pub(crate) fn wants_aac(pref: &str) -> bool {
    let p = pref.trim().to_ascii_lowercase();
    matches!(p.as_str(), "audio-aac" | "aac")
}

/// The sound alone, kept as the M4A YouTube serves (no MP3 conversion).
pub(crate) fn wants_m4a(pref: &str) -> bool {
    let p = pref.trim().to_ascii_lowercase();
    matches!(p.as_str(), "audio-m4a" | "m4a")
}

/// `dest` as an .mp3 beside it, numbered when that name is taken.
pub(crate) fn conflict_free_mp3(dest: &std::path::Path) -> std::path::PathBuf {
    conflict_free_ext(dest, "mp3")
}

/// `dest` with extension `ext` beside it, numbered when that name is taken.
pub(crate) fn conflict_free_ext(dest: &std::path::Path, ext: &str) -> std::path::PathBuf {
    let out = dest.with_extension(ext);
    if out.exists() {
        crate::model::conflict_free_dest(&out)
    } else {
        out
    }
}

/// Re-encodes `src` (an M4A/WebM sound) as an MP3 at `out`: LAME's
/// variable bit rate V2 (about 190 kbit/s). YouTube's own sound is
/// 128-160 kbit/s, so V0 only made the file bigger and the conversion
/// slower, with nothing more to hear. yt-dlp is asked for the same.
/// LAME's VBR quality for every MP3 the app makes (0 best .. 9 smallest).
pub(crate) const MP3_VBR_QUALITY: &str = "2";

pub(crate) async fn ffmpeg_to_mp3(src: &std::path::Path, out: &std::path::Path, shared: Option<&Arc<SharedState>>) -> Result<()> {
    ffmpeg_sound(src, out, shared, &["-vn", "-c:a", "libmp3lame", "-q:a", MP3_VBR_QUALITY, "-f", "mp3"], "MP3").await
}

/// `src`'s sound as a plain AAC file (ADTS, ".aac") at `out`: YouTube's
/// AAC track is copied as it is (no quality lost, a second or two); a sound
/// in another codec (Opus) is converted to AAC at 192 kbit/s.
pub(crate) async fn ffmpeg_to_aac(src: &std::path::Path, out: &std::path::Path, shared: Option<&Arc<SharedState>>) -> Result<()> {
    if ffmpeg_sound(src, out, shared, &["-vn", "-c:a", "copy", "-f", "adts"], "AAC").await.is_ok() {
        return Ok(());
    }
    ffmpeg_sound(src, out, shared, &["-vn", "-c:a", "aac", "-b:a", "192k", "-f", "adts"], "AAC").await
}

/// Runs FFmpeg on `src`'s sound with `args` into `out`, showing
/// "Converting to <label> · N%" on the row.
async fn ffmpeg_sound(src: &std::path::Path, out: &std::path::Path, shared: Option<&Arc<SharedState>>, args: &[&str], label: &str) -> Result<()> {
    // A phone: Android's own decoder and AAC encoder, LAME for MP3.
    #[cfg(target_os = "android")]
    {
        let _ = args;
        let (src, out, label, sh) = (src.to_path_buf(), out.to_path_buf(), label.to_string(), shared.cloned());
        // The length the source named: only for how far a slow decoder is.
        let secs = sh.as_ref().map(|s| s.expected_duration.load(Ordering::SeqCst)).unwrap_or(0) as f64;
        return tokio::task::spawn_blocking(move || {
            if label == "MP3" {
                crate::android::to_mp3(&src, &out, secs, &|pct| {
                    if let Some(sh) = &sh {
                        sh.set_phase(format!("Converting to MP3 · {pct}%"));
                    }
                })
            } else {
                crate::android::to_aac(&src, &out)
            }
        })
        .await
        .map_err(|e| anyhow!("converting stopped: {e}"))?;
    }
    #[allow(unreachable_code)]
    let ffmpeg = ffmpeg_path().ok_or_else(|| anyhow!("{label} needs FFmpeg (Settings -> Plugins)"))?;
    // The sound's length, so the row can say how far the conversion is: a
    // two-hour recording takes minutes, and a still "Downloading" looked hung.
    // YouTube's sound is a fragmented MP4, whose length the headers leave
    // open: then the length the source named, else ffmpeg's own reading.
    let mut total = own_facts(src).await.and_then(|f| f.duration).filter(|d| *d > 0.0);
    if total.is_none() {
        total = shared.map(|s| s.expected_duration.load(Ordering::SeqCst)).filter(|d| *d > 0).map(|d| d as f64);
    }
    if total.is_none() {
        total = ffmpeg_facts(src).await.and_then(|f| f.duration);
    }
    let mut cmd = tokio::process::Command::new(ffmpeg);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostats", "-progress", "pipe:1", "-y", "-i"])
        .arg(src)
        .args(args)
        .arg(out)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| anyhow!("FFmpeg would not start: {e}"))?;
    let stderr = child.stderr.take();
    let err_task = tokio::spawn(async move {
        let mut text = String::new();
        if let Some(mut e) = stderr {
            use tokio::io::AsyncReadExt;
            let _ = e.read_to_string(&mut text).await;
        }
        text
    });
    if let Some(stdout) = child.stdout.take() {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        let mut shown = u32::MAX;
        while let Ok(Some(line)) = lines.next_line().await {
            // "out_time_us=1234567" (microseconds converted so far).
            let Some(us) = line.strip_prefix("out_time_us=").and_then(|v| v.trim().parse::<f64>().ok()) else { continue };
            if let (Some(sh), Some(t)) = (shared, total) {
                let pct = ((us / 1e6) / t * 100.0).clamp(0.0, 99.0) as u32;
                if pct != shown {
                    shown = pct;
                    sh.set_phase(format!("Converting to {label} · {pct}%"));
                }
            }
        }
    }
    let status = child.wait().await.map_err(|e| anyhow!("FFmpeg stopped: {e}"))?;
    let err = err_task.await.unwrap_or_default();
    if !status.success() {
        let _ = tokio::fs::remove_file(out).await;
        return Err(anyhow!("making the {label} failed: {}", err.lines().last().unwrap_or("FFmpeg error")));
    }
    Ok(())
}

pub(crate) fn vimeo_needs_audio(raw: &str) -> bool {
    is_vimeo_video_page(raw) || is_vimeo_adaptive(raw)
}

/// Only a specific video, never a profile/feed. Keep unlisted hashes and query.
pub(crate) fn is_vimeo_video_page(raw: &str) -> bool {
    let Ok(u) = url::Url::parse(raw) else { return false; };
    if !matches!(u.scheme(), "http" | "https") { return false; }
    let parts: Vec<_> = u.path().trim_matches('/').split('/').collect();
    let numeric = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match u.host_str().unwrap_or("") {
        "player.vimeo.com" => parts.len() == 2 && parts[0] == "video" && numeric(parts[1]),
        "vimeo.com" | "www.vimeo.com" => (parts.len() == 1 || parts.len() == 2) && numeric(parts[0]),
        _ => false,
    }
}

/// Which site a cookie string belongs to, for the Netscape jar yt-dlp reads.
/// The wrong domain silently drops every cookie, and Facebook then answers as
/// a logged-out visitor that hides the video.
pub(crate) fn cookie_domain(url: &str) -> String {
    if vimeo_needs_audio(url) {
        return ".vimeo.com".to_string();
    }
    let low = url.to_ascii_lowercase();
    if low.contains("facebook") || low.contains("fbcdn") || low.contains("fbsbx") {
        ".facebook.com".to_string()
    } else if low.contains("instagram") || low.contains("cdninstagram") {
        ".instagram.com".to_string()
    } else if low.contains("youtube.com") || low.contains("youtu.be") || low.contains("googlevideo.com") {
        ".youtube.com".to_string()
    } else {
        url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| format!(".{h}"))).unwrap_or_default()
    }
}

/// Facebook progressive URLs sometimes carry `bytestart`/`byteend` slice
/// selectors (the player fetches previews with them). Such a URL can only
/// ever return that slice (~1 MB) — downloading it while expecting the full
/// file size loops forever at the slice length ("got 1192564 of 9495549").
/// Strip those selectors so the same signed URL serves the full file; the
/// remaining `oh`/`oe` params keep the auth. No-op for other hosts.
pub fn normalize_media_url(url: &str) -> String {
    let low = url.to_ascii_lowercase();
    let social = low.contains("fbcdn")
        || low.contains("facebook.com")
        || low.contains("scontent")
        || low.contains("fbsbx.com")
        || low.contains("lookaside.")
        || low.contains("cdninstagram.com")
        || low.contains("instagram.com");
    if !social {
        return url.to_string();
    }
    if !low.contains("bytestart") && !low.contains("byteend") {
        return url.to_string();
    }
    let Ok(mut u) = url::Url::parse(url) else {
        return url.to_string();
    };
    let kept: Vec<(String, String)> = u
        .query_pairs()
        .filter(|(k, _)| {
            let kl = k.to_ascii_lowercase();
            kl != "bytestart" && kl != "byteend"
        })
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    // `query_pairs` borrows `u`, so collect first, then rebuild.
    u.set_query(None);
    if !kept.is_empty() {
        let mut q = url::form_urlencoded::Serializer::new(String::new());
        for (k, v) in &kept {
            q.append_pair(k, v);
        }
        u.set_query(Some(&q.finish()));
    }
    u.to_string()
}

pub(crate) fn is_youtube_page(url: &str) -> bool {
    (url.contains("youtube.com") || url.contains("youtu.be")) && !is_youtube_media_file(url)
}

/// Verify a finished file against an expected SHA-256 hex digest.
/// Returns Ok(()) when no digest was requested.
pub async fn verify_checksum(path: &PathBuf, expected_hex: &str) -> Result<()> {
    let t = expected_hex.trim().to_lowercase();
    let t = t.strip_prefix("sha256:").unwrap_or(&t).trim().to_string();
    if t.is_empty() {
        return Ok(());
    }
    if t.len() != 64 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(anyhow!("invalid SHA-256 checksum (want 64 hex chars)"));
    }
    let p = path.clone();
    let actual = tokio::task::spawn_blocking(move || crate::model::sha256_of_file(&p))
        .await
        .map_err(|e| anyhow!("checksum task: {e}"))??;
    if actual != t {
        return Err(anyhow!(
            "checksum mismatch: expected {t}, got {actual}"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod youtube_link_tests {
    use super::*;

    #[test]
    fn file_server_links_are_files_not_pages() {
        for file in [
            "https://rr3---sn-h557sn66.c.youtube.com/videoplayback?expire=1&id=o-AB",
            "https://rr1---sn-4g5e6nsz.googlevideo.com/videoplayback?itag=22",
            "https://www.youtube.com/videoplayback?id=1",
        ] {
            assert!(is_youtube_media_file(file), "{file}");
            assert!(!is_youtube_page(file), "{file}");
            assert!(is_googlevideo_url(file), "{file}");
        }
        for page in ["https://www.youtube.com/watch?v=DF1d0W8ybF4", "https://youtu.be/DF1d0W8ybF4", "https://studio.youtube.com/channel/UC/videos"] {
            assert!(!is_youtube_media_file(page), "{page}");
            assert!(is_youtube_page(page), "{page}");
        }
    }
}

/// The site's own answer inside a yt-dlp error, when it is final: the
/// video was removed, is private, region-locked or needs a sign-in. Such a
/// reason beats "no downloadable link" (which sends people off to try the
/// extension on a video that is simply gone).
pub(crate) fn site_refusal(err: &str) -> Option<String> {
    let line = err.lines().find(|l| l.contains("ERROR:")).unwrap_or(err);
    let after = line.split("ERROR:").nth(1).unwrap_or(line).trim();
    // "[site] id: reason" → "reason"
    let reason = match after.strip_prefix('[') {
        Some(rest) => rest.split_once("]").map(|(_, r)| r.trim()).unwrap_or(rest),
        None => after,
    };
    let reason = match reason.split_once(": ") {
        Some((id, r)) if !id.contains(' ') => r.trim(),
        _ => reason,
    };
    let low = reason.to_ascii_lowercase();
    let final_words = [
        "not found", "no longer available", "has been removed", "been deleted", "may be deleted", "is private",
        "private video", "geo-restricted", "geo restricted", "not available in your country", "unavailable",
        "copyright", "members-only", "members only", "requires authentication", "login required", "log in",
        "sign in", "account", "no video could be found", "does not exist", "age-restricted", "age restricted",
    ];
    if !final_words.iter().any(|w| low.contains(w)) || low.contains("unable to download webpage") {
        return None;
    }
    let reason = reason.split(". You might").next().unwrap_or(reason).split(" See  http").next().unwrap_or(reason);
    let reason = reason.split(" See http").next().unwrap_or(reason).trim().trim_end_matches('.');
    Some(format!("the site says: {reason}"))
}

#[cfg(test)]
mod site_refusal_tests {
    use super::site_refusal;

    #[test]
    fn final_answers_are_kept_and_others_are_not() {
        assert_eq!(
            site_refusal("yt-dlp exited with exit code: 1: ERROR: [twitch:clips] BloodyEndearingTigerDatSheffy: This clip is no longer available").as_deref(),
            Some("the site says: This clip is no longer available")
        );
        assert_eq!(
            site_refusal("ERROR: [BiliBili] 1GJ411x7h7: This video may be deleted or geo-restricted. You might want to try a VPN or a proxy server (with --proxy)").as_deref(),
            Some("the site says: This video may be deleted or geo-restricted")
        );
        assert_eq!(site_refusal("ERROR: [dailymotion] x8j6v3m: Not found.").as_deref(), Some("the site says: Not found"));
        assert_eq!(site_refusal("ERROR: Postprocessing: Error opening output files: Invalid argument"), None);
        assert_eq!(site_refusal("ERROR: [generic] download: Unable to download webpage: HTTP Error 403: Forbidden"), None);
    }
}
