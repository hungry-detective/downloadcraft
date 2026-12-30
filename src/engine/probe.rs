//! Probing a link (size, range support, file name) and naming files from titles.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Probe total size + range support with HEAD, falling back to a 0-0 range GET.
/// Returns (total, supports_range, content_type, disposition_filename).
pub async fn probe(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
) -> (Option<u64>, bool, Option<String>, Option<String>) {
    // Mediafire, Pixeldrain, Mega: the site names the file (and Mega its
    // size; its address serves encrypted bytes of the same length).
    if crate::hosts::is_file_page(url) {
        return match crate::hosts::resolve(client, url).await {
            Ok(r) if r.mega_key.is_some() => (r.size, true, None, r.name),
            Ok(r) => {
                let (total, ranges, ctype, disp) = Box::pin(probe_inner(client, opts, &r.url)).await;
                (total.or(r.size), ranges, ctype, r.name.or(disp))
            }
            Err(_) => (None, false, None, None),
        };
    }
    probe_inner(client, opts, url).await
}

pub(crate) async fn probe_inner(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
) -> (Option<u64>, bool, Option<String>, Option<String>) {
    let dbg = std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok();
    // A torrent's size and name come from its metadata (src/torrent.rs),
    // not from an HTTP probe of a magnet link.
    if crate::torrent::is_torrent(url) || crate::gallery::is_gallery(url) {
        return (None, false, None, None);
    }
    // A form (POST) download only exists as that POST: a GET/HEAD probe
    // would ask for something else (often the form page itself).
    if opts.browser.as_ref().is_some_and(|b| b.is_post()) {
        return (None, false, None, None);
    }
    // A Drive / Docs link: probe the file it serves, not its web page.
    let drive_target;
    let url = if crate::gdrive::is_drive_url(url) {
        match crate::gdrive::resolve(client, opts, url, &mut None).await {
            Ok(u) => {
                drive_target = u;
                drive_target.as_str()
            }
            Err(_) => return (None, false, None, None),
        }
    } else {
        url
    };
    // Try HEAD first — but ONLY trust success responses. Error pages
    // (403/404 with `Content-Length: 0`) must fall through to the Range
    // fallback: treating 0 as a real total poisons everything downstream
    // (grand totals of 0, single streams that can never satisfy).
    if let Ok(resp) = opts.head(client, url).send().await {
        if dbg {
            eprintln!("[dbg] probe HEAD status={}", resp.status());
        }
        if resp.status().is_success() {
            let h = resp.headers();
            let total = h
                .get(reqwest::header::CONTENT_LENGTH)
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.parse::<u64>().ok());
            let accept = h
                .get(reqwest::header::ACCEPT_RANGES)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.contains("bytes"))
                .unwrap_or(false);
            let ctype = h
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());
            let disp = disposition_filename(h);
            if total.is_some() || disp.is_some() {
                return (total, accept, ctype, disp);
            }
        }
    }
    // Fallback: GET bytes=0-0, parse Content-Range: bytes 0-0/12345
    if let Ok(resp) = opts
        .get(client, url)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .send()
        .await
    {
        let status = resp.status();
        if dbg {
            eprintln!("[dbg] probe GET 0-0 status={status}");
        }
        if status == reqwest::StatusCode::PARTIAL_CONTENT {
            if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
                if let Ok(s) = cr.to_str() {
                    if let Some(total) = s.split('/').next_back().and_then(|t| t.parse::<u64>().ok()) {
                        return (Some(total), true, None, None);
                    }
                }
            }
        }
        let total = resp
            .headers()
            .get(reqwest::header::CONTENT_LENGTH)
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.parse::<u64>().ok());
        let disp = disposition_filename(resp.headers());
        // Error statuses teach nothing: a 403 page's `Content-Length: 0` is
        // not a total (see the HEAD gate above).
        if status.is_success() {
            return (total, false, None, disp);
        }
        return (None, false, None, disp);
    }
    (None, false, None, None)
}

/// One-shot Range check for expiring signed CDN links: a single
/// `GET bytes=0-0` decides the whole strategy. Returns:
/// - `Ok(Some(total))` on 206 (ranges honored; total from Content-Range or
///   the caller-kept seed) → caller uses chunked sequential ranges.
/// - `Ok(None)` on 200/unknown (ranges ignored) → caller uses one plain
///   stream (resuming is impossible there anyway).
/// - `Err` on 401/403/410 or network failure → the link is dead/refused;
///   callers fail fast with the expiry hint instead of burning 100 futile
///   chunks that each return zero bytes (`got 0 of …`).
pub(crate) async fn probe_range_once(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    seed_total: Option<u64>,
) -> Result<Option<u64>, anyhow::Error> {
    let resp = opts
        .get(client, url)
        .header(reqwest::header::RANGE, "bytes=0-0")
        .send()
        .await
        .map_err(|e| anyhow!("network: {e}"))?;
    let status = resp.status();
    if status == reqwest::StatusCode::PARTIAL_CONTENT {
        if let Some(cr) = resp.headers().get(reqwest::header::CONTENT_RANGE) {
            if let Ok(s) = cr.to_str() {
                if let Some(total) = s.split('/').next_back().and_then(|t| t.parse::<u64>().ok()) {
                    return Ok(Some(total));
                }
            }
        }
        return Ok(seed_total);
    }
    // Consume the one byte so the connection can be reused.
    let _ = resp.bytes().await;
    match status {
        reqwest::StatusCode::UNAUTHORIZED
        | reqwest::StatusCode::FORBIDDEN
        | reqwest::StatusCode::GONE => Err(final_err(
            "link refused (expired or session-locked) — replay the reel and click the download button again for a fresh link".to_string(),
        )),
        _ => Ok(None),
    }
}

/// Extract `filename` / `filename*` from a Content-Disposition header.
/// Splits on `;` outside quotes (a quoted `"a;b.mp4"` must survive), matches
/// parameter names case-insensitively, and prefers RFC 5987 `filename*`.
pub(crate) fn disposition_filename(h: &reqwest::header::HeaderMap) -> Option<String> {
    let v = h
        .get(reqwest::header::CONTENT_DISPOSITION)?
        .to_str()
        .ok()?;
    // Split on semicolons that are NOT inside double quotes.
    let mut parts: Vec<&str> = Vec::new();
    let mut start = 0usize;
    let mut in_q = false;
    // Byte walk is safe here: we only look for ASCII `;` and `"`.
    let bytes = v.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                in_q = !in_q;
                i += 1;
            }
            b';' if !in_q => {
                parts.push(v[start..i].trim());
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    parts.push(v[start..].trim());
    let param = |name: &str| -> Option<&str> {
        parts.iter().find_map(|p| {
            let (k, val) = p.split_once('=')?;
            if k.trim().eq_ignore_ascii_case(name) {
                Some(val.trim())
            } else {
                None
            }
        })
    };
    if let Some(rest) = param("filename*") {
        // RFC 5987: charset'lang'percent-encoded (value may be quoted).
        let rest = rest.trim().trim_matches('"');
        if let Some(enc) = rest.split('\'').nth(2) {
            let name = percent_decode_owned(enc);
            if !name.trim().is_empty() {
                return Some(sanitize_filename(&name));
            }
        }
    }
    if let Some(rest) = param("filename") {
        let s = rest.trim().trim_matches('"').trim();
        if !s.is_empty() {
            return Some(sanitize_filename(s));
        }
    }
    None
}

pub(crate) fn percent_decode_owned(s: &str) -> String {
    let mut raw: Vec<u8> = Vec::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(hex) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                raw.push(hex);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            raw.push(b' ');
        } else {
            raw.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&raw).into_owned()
}

/// A capture-supplied name that carries no real title: the CDN's opaque stem
/// (`50k`, `6.6k`, `videoplayback`), a generic word, or a bare URL hash.
/// Such a name must yield to a resolved page title even when the caller asked
/// to keep the destination exactly — otherwise a YouTube capture is saved as
/// `50k.mp4` although its title was resolved perfectly well.
pub fn weak_capture_name(name: &str) -> bool {
    let stem = name
        .rsplit_once('.')
        .map(|(s, _)| s)
        .unwrap_or(name)
        .trim()
        .to_ascii_lowercase();
    if stem.is_empty() {
        return true;
    }
    // Our own placeholders are always weaker than a real title.
    if stem.starts_with("youtube_") || stem.starts_with("download_") {
        return true;
    }
    // A bare counter ("50k", "6.6k") or a bare resolution ("1080p").
    let digits = stem.trim_end_matches(['k', 'm', 'b', 'p']);
    if !digits.is_empty()
        && digits.chars().any(|c| c.is_ascii_digit())
        && digits
            .chars()
            .all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | '-' | '_'))
    {
        return true;
    }
    // A bare hash, as googlevideo path segments often are.
    if stem.len() >= 8 && stem.chars().all(|c| c.is_ascii_hexdigit()) {
        return true;
    }
    matches!(
        stem.as_str(),
        "videoplayback"
            | "index"
            | "file"
            | "media"
            | "stream"
            | "video"
            | "play"
            | "master"
            | "playlist"
            | "manifest"
            | "chunk"
            | "segment"
            | "init"
            | "download"
            | "untitled"
    )
}

/// Media extensions a resolved title may legitimately carry itself.
pub(crate) const TITLE_EXTS: &[&str] = &[
    "mp4", "mkv", "webm", "mov", "avi", "m4v", "mp3", "m4a", "aac", "ogg", "wav", "flac",
    "m3u8", "mpd", "ts", "m4s",
];

/// The file name for a resolved media title: the title itself, keeping the
/// extension the captured name already has (a page title never carries one).
/// `captured` is the destination as it stood before the title was known; when
/// it is `None` the caller fixes the extension from the MIME type later.
pub fn title_filename(title: &str, captured: Option<&std::path::Path>) -> String {
    let mut name = sanitize_filename(title);
    if let Some(tag) = captured.and_then(list_number).filter(|t| !name.starts_with(t.as_str())) {
        name = format!("{tag} - {name}");
    }
    let lower = name.to_ascii_lowercase();
    if TITLE_EXTS.iter().any(|e| lower.ends_with(&format!(".{e}"))) {
        return name;
    }
    let ext = captured
        .and_then(|p| p.extension().and_then(|e| e.to_str()))
        .map(str::to_ascii_lowercase);
    match ext {
        Some(ext) if TITLE_EXTS.contains(&ext.as_str()) => format!("{name}.{ext}"),
        _ => name,
    }
}

/// "07" of "07 - Title.mp4", "S02E05" of "S02E05 - Title.mp4": a video taken
/// from a list keeps its place there when it is named after its title.
fn list_number(p: &std::path::Path) -> Option<String> {
    let name = p.file_name()?.to_str()?;
    let (tag, _) = name.split_once(" - ")?;
    let digits = |s: &str, n: std::ops::RangeInclusive<usize>| n.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit());
    let episode = tag.strip_prefix('S').and_then(|t| t.split_once('E')).is_some_and(|(s, e)| digits(s, 2..=2) && digits(e, 2..=3));
    (episode || digits(tag, 2..=3)).then(|| tag.to_string())
}

/// Make a server/title string safe as a Windows filename.
pub fn sanitize_filename(s: &str) -> String {
    // "Title: Subtitle" reads as "Title - Subtitle" (no colons in names).
    let s = s.replace(" : ", " - ").replace(": ", " - ");
    let mut out: String = s
        .chars()
        .map(|c| {
            if "<>:\"/\\|?*".contains(c) || (c as u32) < 32 {
                '_'
            } else {
                c
            }
        })
        .collect();
    out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    out = out.trim().trim_matches('.').to_string();
    if out.is_empty() {
        out = "download.bin".to_string();
    }
    // Windows' device names (CON, NUL, COM1…) are not files, with or
    // without an extension.
    {
        let stem = out.split('.').next().unwrap_or("").trim().to_ascii_uppercase();
        let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || ((stem.starts_with("COM") || stem.starts_with("LPT")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit());
        if device {
            out.insert(0, '_');
        }
    }
    if out.len() > 120 {
        // Keep the extension, and a closing quality tag (" [1080p]") with it:
        // a long title in a 3-byte script (Bengali) used to cut the tag to
        // " [1" and the 1080p and 720p copies of a reel then shared a name.
        // A sentence's full stop is no extension ("… games begin. Let the …").
        if let Some(dot) = out.rfind('.').filter(|d| out.len() - d <= 12 && !out[*d..].contains(' ')) {
            let (stem, ext) = out.split_at(dot);
            let tag_at = stem
                .rfind(" [")
                .filter(|&i| stem.ends_with(']') && stem.len() - i <= 24);
            let (stem, tag) = match tag_at {
                Some(i) => stem.split_at(i),
                None => (stem, ""),
            };
            let keep = 120usize.saturating_sub(ext.len() + tag.len());
            let cut = stem
                .char_indices()
                .take_while(|(i, c)| i + c.len_utf8() <= keep)
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            out = format!("{}{}{}", stem[..cut].trim_end(), tag, ext);
        } else {
            let cut = out
                .char_indices()
                .take_while(|(i, _)| *i < 120)
                .last()
                .map(|(i, c)| i + c.len_utf8())
                .unwrap_or(0);
            out.truncate(cut);
        }
    }
    out
}
