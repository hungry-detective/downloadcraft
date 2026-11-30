//! Manifests and pages: telling a playlist from a page, and reading a generic video page.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ManifestKind {
    Hls,
    Dash,
}

/// Response types that may hide a manifest: generic text/binary/XML, or none.
pub(crate) fn opaque_manifest_type(ctype: Option<&str>) -> bool {
    let Some(t) = ctype else { return true };
    let t = t.to_ascii_lowercase();
    let base = t.split(';').next().unwrap_or("").trim();
    base.is_empty()
        || matches!(
            base,
            "text/plain"
                | "application/octet-stream"
                | "binary/octet-stream"
                | "application/binary"
                | "application/x-binary"
                | "application/xml"
                | "text/xml"
        )
}

/// What the first bytes of a body are, if a manifest (BOM-tolerant).
pub(crate) fn manifest_kind_of(head: &[u8]) -> Option<ManifestKind> {
    let text = String::from_utf8_lossy(head);
    let low = text.trim_start_matches('\u{feff}').trim_start().to_ascii_lowercase();
    if low.contains("#extm3u") {
        Some(ManifestKind::Hls)
    } else if low.contains("<mpd ") || low.contains("<mpd>") || low.contains("<mpd\n") || low.contains("<mpd\r") {
        Some(ManifestKind::Dash)
    } else {
        None
    }
}

/// Fetch at most 4 KiB of `url` and classify it as a manifest or not.
pub(crate) async fn sniff_manifest(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> Option<ManifestKind> {
    const HEAD: usize = 4096;
    let resp = opts
        .get(client, url)
        .header(reqwest::header::RANGE, format!("bytes=0-{}", HEAD - 1))
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    // A server that ignores Range streams the whole body: stop at HEAD bytes.
    let mut body = resp.bytes_stream();
    let mut head = Vec::with_capacity(HEAD);
    while head.len() < HEAD {
        match body.next().await {
            Some(Ok(chunk)) => head.extend_from_slice(&chunk[..chunk.len().min(HEAD - head.len())]),
            _ => break,
        }
    }
    manifest_kind_of(&head)
}

/// A video or audio file's container from its first bytes: "mp4" (an ISO
/// `ftyp` box), "webm" / "mkv" (EBML), or None.
pub(crate) fn media_ext_of(path: &std::path::Path) -> Option<&'static str> {
    use std::io::Read;
    let mut head = [0u8; 64];
    let n = std::fs::File::open(path).ok()?.read(&mut head).ok()?;
    let head = &head[..n];
    if head.len() >= 8 && &head[4..8] == b"ftyp" {
        let brand = &head[8..12.min(head.len())];
        return Some(if brand.starts_with(b"M4A") { "m4a" } else { "mp4" });
    }
    if head.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        return Some(if head.windows(4).any(|w| w == b"webm") { "webm" } else { "mkv" });
    }
    if head.len() >= 12 && &head[0..4] == b"RIFF" && &head[8..12] == b"AVI " {
        return Some("avi");
    }
    if head.starts_with(b"FLV") {
        return Some("flv");
    }
    None
}

/// Is `url` a web page? For a probe that came back with no Content-Type
/// (some servers answer HEAD and a 0-0 range without one): the first bytes
/// and the type of a short GET say.
pub(crate) async fn sniff_html(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> bool {
    const HEAD: usize = 2048;
    let Ok(resp) = opts
        .get(client, url)
        .header(reqwest::header::RANGE, format!("bytes=0-{}", HEAD - 1))
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
    else {
        return false;
    };
    if !resp.status().is_success() {
        return false;
    }
    if resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|t| t.to_ascii_lowercase().contains("text/html"))
    {
        return true;
    }
    let mut body = resp.bytes_stream();
    let mut head = Vec::with_capacity(HEAD);
    while head.len() < HEAD {
        match body.next().await {
            Some(Ok(chunk)) => head.extend_from_slice(&chunk[..chunk.len().min(HEAD - head.len())]),
            _ => break,
        }
    }
    let text = String::from_utf8_lossy(&head).trim_start().to_ascii_lowercase();
    text.starts_with("<!doctype html") || text.starts_with("<html") || text.contains("<head")
}

/// An HLS/DASH manifest by URL or type. Its byte length is the playlist
/// text, never the video's size, so dialogs must not show it as one.
pub fn is_stream_manifest(url: &str, ctype: Option<&str>, mime_hint: &str) -> bool {
    let is_manifest_type = |t: &str| {
        let t = t.to_ascii_lowercase();
        t.contains("mpegurl") || t.contains("dash+xml")
    };
    is_playlist_url(url) || ctype.is_some_and(is_manifest_type) || is_manifest_type(mime_hint)
}

/// True for HLS/DASH playlists: the progressive engine cannot consume these
/// as a single file (they need segment-assembly + transmux).
pub(crate) fn is_playlist_url(u: &str) -> bool {
    let low = u.to_ascii_lowercase();
    let base = low.split(['?', '#']).next().unwrap_or(&low);
    base.ends_with(".m3u8") || base.ends_with(".mpd") || low.contains("m3u8") && low.contains("playlist")
}

pub(crate) fn has_direct_ext(u: &str) -> bool {
    let low = u.to_ascii_lowercase();
    let base = low.split(['?', '#']).next().unwrap_or(&low);
    [".mp4", ".webm", ".mkv", ".mov", ".m4v", ".mp3", ".m4a", ".aac", ".flac", ".ogg", ".wav", ".avi"]
        .iter()
        .any(|e| base.ends_with(e))
}

/// True for URLs that name a media file or playlist (used to sanity-check a
/// URL pulled out of a player-wrapper query parameter).
pub(crate) fn looks_media_url(u: &str) -> bool {
    let base = u.split(['?', '#']).next().unwrap_or(u).to_ascii_lowercase();
    [
        ".m3u8", ".mpd", ".mp4", ".webm", ".mkv", ".mov", ".m4v", ".ts", ".m4s", ".mp3", ".m4a",
        ".aac", ".flac", ".ogg", ".wav", ".avi",
    ]
    .iter()
    .any(|e| base.ends_with(e))
}

/// Player wrapper pages carry the real stream in a query parameter
/// (`/jwplayer/?source=https%3A%2F%2F...`). Return the inner http(s) URL so
/// the playlist router and the download path see the media, not the shell.
/// Loops a few times to unwind double-wrapped URLs; `None` when nothing
/// changed.
pub fn unwrap_player_url(url: &str) -> Option<String> {
    let mut cur = url.to_string();
    let mut changed = false;
    for _ in 0..3 {
        // Already a media file/playlist: nothing to unwrap.
        if looks_media_url(&cur) {
            break;
        }
        let Ok(u) = url::Url::parse(&cur) else { break };
        let playerish = {
            let low = cur.to_ascii_lowercase();
            low.contains("player") || low.contains("embed") || low.contains("iframe")
        };
        let mut next: Option<String> = None;
        for key in [
            "source", "src", "file", "url", "video", "stream", "media", "link", "path",
        ] {
            let Some(v) = u
                .query_pairs()
                .find(|(k, _)| k.eq_ignore_ascii_case(key))
                .map(|(_, v)| v.into_owned())
            else {
                continue;
            };
            let mut dec = v.clone();
            if !dec.starts_with("http") {
                dec = percent_decode_owned(&dec);
            }
            if !dec.starts_with("http") || dec == cur {
                continue;
            }
            if looks_media_url(&dec) || playerish {
                next = Some(dec);
                break;
            }
        }
        match next {
            Some(n) => {
                cur = n;
                changed = true;
            }
            None => break,
        }
    }
    if changed {
        Some(cur)
    } else {
        None
    }
}

/// Name stem of a media URL: the last path segment, or the folder above it
/// when that segment is a generic playlist/segment name (`index.m3u8`,
/// `master.mpd`, `seg1.ts`) — those folders hold the release name.
pub(crate) fn url_name_stem(u: &str) -> String {
    let path = u.split(['?', '#']).next().unwrap_or(u);
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let Some(last_raw) = segs.last() else {
        return String::new();
    };
    let last = percent_decode_owned(last_raw);
    let stem = match last.rfind('.') {
        Some(p) if last.len() - p <= 6 => last[..p].to_string(),
        _ => last.clone(),
    };
    let low = stem.to_ascii_lowercase();
    let boring = matches!(
        low.as_str(),
        "index" | "master" | "playlist" | "manifest" | "chunk" | "segment" | "video" | "media"
            | "stream" | "file" | "init"
    ) || (low.starts_with("seg") && low.len() <= 6);
    if boring && segs.len() >= 2 {
        return percent_decode_owned(segs[segs.len() - 2]);
    }
    stem
}

/// Generic page scan: og:video / contentUrl / twitter stream / bare media links.
/// Covers YouTube-alternatives (Vimeo/FB/TikTok/Dailymotion-style pages expose
/// the same og:video + ld+json VideoObject tags) plus bare file links.
/// HLS (.m3u8) / DASH (.mpd) playlists in the page body are NOT returned
/// (the scan stays progressive), but a playlist wrapped in the page URL's
/// query (?source=...) is unwrapped and returned for the segment router.
/// Site names and boilerplate that must never become a filename.
pub(crate) fn is_placeholder_title(t: &str) -> bool {
    let s = t
        .trim()
        .trim_matches(|c: char| c.is_whitespace() || matches!(c, '.' | '-' | '|' | '·'))
        .to_ascii_lowercase();
    if s.is_empty() {
        return true;
    }
    if matches!(
        s.as_str(),
        "facebook"
            | "video"
            | "watch"
            | "reel"
            | "reels"
            | "instagram"
            | "login"
            | "log in"
            | "sign up"
            | "untitled"
            | "home"
    ) {
        return true;
    }
    s.starts_with("see posts, photos and more")
        || s.starts_with("log in to facebook")
        || s.starts_with("log into facebook")
}

/// Facebook/Instagram post pages ("/reel/...", "/watch/?v=...", "/videos/...")
/// carry only the site name in og:title. The caption the user sees sits in
/// og:description, and that is the name IDM saves the file as.
pub(crate) fn is_social_post_page(u: &str) -> bool {
    let low = u.to_ascii_lowercase();
    let path = low.split(['?', '#']).next().unwrap_or(&low).to_string();
    let fb = low.contains("facebook.com") || low.contains("fb.watch");
    let ig = low.contains("instagram.com");
    let in_fb = ["/reel", "/watch", "/videos", "/share/", "/r/", "/story"];
    let in_ig = ["/reel", "/p/", "/tv", "/stories"];
    (fb && in_fb.iter().any(|p| path.contains(p)))
        || (ig && in_ig.iter().any(|p| path.contains(p)))
}

/// og:description is HTML-escaped and often carries site chrome; make it a
/// plausible file name.
pub(crate) fn clean_caption_text(s: &str) -> String {
    let mut t = s
        .replace("&amp;", "&")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&quot;", "\"")
        .replace("&nbsp;", " ")
        .replace(['\r', '\n', '\t'], " ");
    // "(2) " unread badge in front of the page title
    if let Some(rest) = t.strip_prefix('(') {
        if let Some(close) = rest.find(')') {
            if !rest[..close].is_empty() && rest[..close].chars().all(|c| c.is_ascii_digit()) {
                t = rest[close + 1..].trim_start().to_string();
            }
        }
    }
    // Instagram: "12.3K likes, 45 comments - user on January 2: "the caption""
    if matches!(t.chars().next(), Some(c) if c.is_ascii_digit())
        && (t.contains(" likes,") || t.contains(" likes "))
    {
        if let Some(p) = t.rfind(": \"") {
            let rest = t[p + 3..].trim_end().trim_end_matches('"').trim();
            if rest.chars().count() >= 12 {
                t = rest.to_string();
            }
        }
    }
    let mut t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    for tail in [" | Facebook", " - Facebook", " · Facebook"] {
        if let Some(stripped) = t.strip_suffix(tail) {
            t = stripped.trim().to_string();
        }
    }
    for tail in ["See more", "See More"] {
        if let Some(stripped) = t.strip_suffix(tail) {
            t = stripped.trim().to_string();
        }
    }
    t.trim_end_matches(['.', '…', ' ']).trim().to_string()
}

/// The caption of a social post page, when it is substantive enough to name a
/// file (and is not the site's boilerplate description).
pub(crate) fn social_post_caption(html: &str, page_url: &str) -> Option<String> {
    if !is_social_post_page(page_url) {
        return None;
    }
    let d = clean_caption_text(&meta_content(html, "og:description").unwrap_or_default());
    if d.chars().count() < 12 || is_placeholder_title(&d) {
        return None;
    }
    Some(d)
}

pub(crate) fn resolve_generic(html: &str, page_url: &str) -> Option<(String, String)> {
    let title = social_post_caption(html, page_url)
        .or_else(|| meta_content(html, "og:title").filter(|t| !is_placeholder_title(t)))
        .or_else(|| tag_text(html, "title").filter(|t| !is_placeholder_title(t)))
        .unwrap_or_else(|| "video".to_string());
    // Player wrapper pages (jwplayer/?source=...): the real stream lives in
    // the query, not the body. Prefer that, and name it from the release
    // folder when the page title is the generic player shell.
    if let Some(inner) = unwrap_player_url(page_url) {
        let stem = url_name_stem(&inner);
        let name = if stem.len() >= 8 { stem } else { title.clone() };
        return Some((inner, name));
    }
    for prop in [
        "og:video:url",
        "og:video",
        "og:video:secure_url",
        "twitter:player:stream",
        "twitter:player",
    ] {
        if let Some(u) = meta_content(html, prop) {
            if u.starts_with("http") && !is_playlist_url(&u) {
                let e = guess_ext(&u);
                return Some((with_ratebypass(&u), with_ext(&title, &e)));
            }
        }
    }
    // ld+json VideoObject: {"@type":"VideoObject","contentUrl":"https://..."}
    for key in [
        "\"contentUrl\":\"",
        "\"contentURL\":\"",
        "\"embedUrl\":\"",
        "\"embedURL\":\"",
    ] {
        let mut search = html;
        while let Some(p) = search.find(key) {
            let rest = &search[p + key.len()..];
            if let Some(end) = rest.find('"') {
                let u = rest[..end].replace("\\/", "/");
                if u.starts_with("http") && !is_playlist_url(&u) {
                    let e = guess_ext(&u);
                    return Some((with_ratebypass(&u), with_ext(&title, &e)));
                }
            }
            search = &search[p + key.len()..];
        }
    }
    // Vimeo-style progressive config: "url":"https://...mp4..." + quality tag.
    // Only accepted when the URL itself carries a direct media extension.
    for key in ["\"url\":\"https://", "\"url\":\"http://"] {
        let mut search = html;
        let mut best: Option<String> = None;
        for _ in 0..8 {
            let Some(p) = search.find(key) else { break };
            let rest = &search[p + 7..];
            let Some(end) = rest.find('"') else { break };
            let u = rest[..end].replace("\\/", "/");
            if u.starts_with("http") && has_direct_ext(&u) && !is_playlist_url(&u) {
                best = Some(u);
            }
            search = &search[p + key.len()..];
        }
        if let Some(u) = best {
            let e = guess_ext(&u);
            return Some((with_ratebypass(&u), with_ext(&title, &e)));
        }
    }
    // bare https://....mp4/.webm/.mkv/.mp3 links
    for ext in [".mp4", ".webm", ".mkv", ".mov", ".mp3", ".m4a"] {
        let mut search = html;
        while let Some(p) = search.find(ext) {
            let before = &search[..p];
            if let Some(s) = before.rfind("https://").or_else(|| before.rfind("http://")) {
                let mut end = p + ext.len();
                let bytes = search.as_bytes();
                while end < bytes.len()
                    && !matches!(bytes[end], b'"' | b'\'' | b' ' | b'<' | b')')
                {
                    // stop before query strings getting out of hand; keep them actually
                    if end - p > 300 {
                        break;
                    }
                    end += 1;
                }
                // char-boundary safe: hostile pages may embed multibyte text
                let Some(slice) = search.get(s..end.min(search.len())) else {
                    search = &search[p + ext.len()..];
                    continue;
                };
                let u = slice
                    .trim_end_matches(['"', '\'', ')', '<'])
                    .to_string();
                if u.len() < 3000 {
                    let name = u
                        .rsplit('/')
                        .next()
                        .and_then(|seg| seg.split('?').next())
                        .filter(|s| !s.is_empty())
                        .map(percent_decode_owned)
                        .unwrap_or_else(|| with_ext(&title, ext));
                    return Some((u, name));
                }
            }
            search = &search[p + ext.len()..];
        }
    }
    let _ = page_url;
    None
}

pub(crate) fn meta_content(html: &str, prop: &str) -> Option<String> {
    // <meta property="og:video" content="..."> (either attribute order)
    let mut search = html;
    while let Some(p) = search.find(prop) {
        // bound to the enclosing <meta ...> tag so we don't grab a neighbour
        let tag_start = search[..p].rfind("<meta").unwrap_or(0);
        let rest = &search[tag_start..];
        let tag_end = rest.find('>').map(|e| tag_start + e).unwrap_or(search.len());
        let tag = &search[tag_start..tag_end.min(search.len())];
        if let Some(c) = tag.find("content=\"") {
            let after = &tag[c + 9..];
            if let Some(end) = after.find('"') {
                let u = after[..end].replace("&amp;", "&");
                if !u.is_empty() {
                    return Some(u);
                }
            }
        }
        search = &search[p + prop.len()..];
    }
    None
}

pub(crate) fn tag_text(html: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let s = html.find(&open)?;
    let body_start = html[s..].find('>')? + s + 1;
    let e = html[body_start..].find(&close)? + body_start;
    let t = html[body_start..e].trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

pub(crate) fn guess_ext(u: &str) -> String {
    let low = u.to_ascii_lowercase();
    for ext in [".mp4", ".webm", ".mkv", ".mov", ".mp3", ".m4a", ".avi"] {
        if low.contains(ext) {
            return ext.to_string();
        }
    }
    ".mp4".to_string()
}

pub(crate) fn with_ext(title: &str, ext: &str) -> String {
    let t = title.trim();
    if t.to_ascii_lowercase().ends_with(ext) {
        t.to_string()
    } else {
        format!("{t}{ext}")
    }
}
