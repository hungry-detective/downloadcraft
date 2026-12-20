//! Site grabber (P3.1): collect downloadable file links from a gallery/page.
//!
//! Two sources, used together:
//! - the browser: when the page is open there, the extension reads it as
//!   the user sees it (signed in, after its scripts ran, lazy pictures
//!   scrolled in), so sites such as Google Photos work;
//! - the app's own crawl of the page (and same-site pages linked from it).
//!
//! Every file is typed (video, picture, music, document, archive, program),
//! icons, logos and tiny pictures are left out, and size variants of one
//! picture collapse into one. Parsing is pure and fixture-tested; only
//! `grab_site` and `browser_links` touch the network.

use crate::engine::EngineOpts;
use crate::model::is_download_url;

pub const MAX_PAGES_DEFAULT: usize = 15;
pub const MAX_LINKS_DEFAULT: usize = 200;

/// One discovered file link.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GrabLink {
    pub url: String,
    pub name: String,
    /// "video", "image", "audio", "document", "archive", "program" or "other".
    pub kind: String,
    /// A short fact to show: a picture's size ("1920×1080").
    pub note: String,
    /// The page it was found on (sent as the referer).
    pub page: String,
    /// Found by the browser: the download may need the browser's session.
    pub from_browser: bool,
    /// A small picture to preview it by (the copy a page shows, a video's
    /// poster); empty when there is none.
    pub thumb: String,
    /// A video's or a sound's length in seconds (0: not known).
    pub dur: u64,
    /// A folder download: the file's folder under the listed one, and the
    /// listed folder's name ("Release 1.2/docs"); empty for a page's files.
    pub sub: String,
}

/// The kinds, in the order the grabber's filter shows them.
pub const KINDS: &[(&str, &str)] = &[
    ("video", "Videos"),
    ("image", "Pictures"),
    ("audio", "Music"),
    ("document", "Documents"),
    ("archive", "Archives"),
    ("program", "Programs"),
];

const KIND_EXTS: &[(&str, &[&str])] = &[
    ("video", &["mp4", "webm", "mkv", "mov", "avi", "m4v", "wmv", "flv", "mpg", "mpeg", "3gp", "ts", "m3u8"]),
    ("image", &["jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "tif", "tiff", "heic", "heif", "jfif"]),
    ("audio", &["mp3", "m4a", "flac", "ogg", "opus", "wav", "aac", "wma"]),
    ("document", &["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "ods", "epub", "mobi", "txt", "csv", "rtf"]),
    ("archive", &["zip", "rar", "7z", "tar", "gz", "tgz", "bz2", "xz", "iso", "img"]),
    ("program", &["exe", "msi", "apk", "dmg", "pkg", "deb", "rpm", "appimage", "jar"]),
];

/// The kind a file extension belongs to ("" when none).
pub fn kind_of_ext(ext: &str) -> &'static str {
    let e = ext.to_ascii_lowercase();
    KIND_EXTS
        .iter()
        .find(|(_, list)| list.contains(&e.as_str()))
        .map(|(k, _)| *k)
        .unwrap_or("")
}

/// Every extension the grabber looks for, plus the user's own.
pub fn all_exts(extra: &[String]) -> Vec<String> {
    let mut v: Vec<String> = KIND_EXTS.iter().flat_map(|(_, l)| l.iter().map(|e| e.to_string())).collect();
    for e in extra {
        if !v.contains(e) {
            v.push(e.clone());
        }
    }
    v
}

/// Icons, logos, avatars, tracking pixels and page furniture: not what
/// people grab.
pub fn is_junk(url: &str) -> bool {
    let low = url.to_ascii_lowercase();
    let path = low.split(['?', '#']).next().unwrap_or(&low);
    let name = path.rsplit('/').next().unwrap_or(path);
    const WORDS: &[&str] = &[
        "favicon", "icon", "logo", "sprite", "avatar", "emoji", "badge", "spinner", "loader",
        "pixel", "spacer", "blank.", "1x1", "placeholder", "button", "banner-ad", "tracking",
    ];
    // Small sized copies ("20px-Symbol.svg.png", Wikimedia's thumbnails
    // under 200 px) and drawings turned into pictures (".svg.png").
    let small_px = name
        .split_once("px-")
        .and_then(|(n, _)| n.parse::<u32>().ok())
        .is_some_and(|n| n < 200);
    small_px
        || name.contains(".svg.")
        || WORDS.iter().any(|w| name.contains(w))
        || path.contains("/wiki/file:")
        || path.contains("/wiki/image:")
        || path.contains("/emoji/")
        || path.contains("/icons/")
        || path.contains("/static/images/")
        || path.ends_with(".svg")
        || path.ends_with(".ico")
}

/// One key for size variants of one picture (Google's "=w300-h200",
/// "?width=", "_thumb" tails), so the grab lists it once.
pub fn same_file_key(url: &str) -> String {
    let low = url.to_ascii_lowercase();
    if low.contains("googleusercontent.com/") || low.contains("ggpht.com/") {
        return low.split('=').next().unwrap_or(&low).to_string();
    }
    let low = low.split('#').next().unwrap_or(&low).to_string();
    // Wikimedia: ".../thumb/a/ab/Cat.jpg/250px-Cat.jpg" is a size of
    // ".../a/ab/Cat.jpg".
    if px_of(&low) > 0 {
        if let Some((dir, _)) = low.rsplit_once('/') {
            return dir.replacen("/thumb/", "/", 1);
        }
    }
    low
}

/// The width a sized copy's name gives ("250px-Cat.jpg" → 250; 0: none).
pub fn px_of(url: &str) -> u32 {
    let path = url.split(['?', '#']).next().unwrap_or(url);
    let name = path.rsplit('/').next().unwrap_or(path);
    name.split_once("px-").and_then(|(n, _)| n.parse().ok()).unwrap_or(0)
}

/// One link per file: of several sizes of one picture, the largest (and
/// the original over any sized copy). First-seen order stays.
pub fn dedupe(all: Vec<GrabLink>) -> Vec<GrabLink> {
    let mut at: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut out: Vec<GrabLink> = Vec::new();
    for l in all {
        let key = same_file_key(&l.url);
        match at.get(&key) {
            Some(&i) => {
                let (old, new) = (px_of(&out[i].url), px_of(&l.url));
                let better = (old > 0 && new == 0) || (old > 0 && new > old);
                if better {
                    let thumb = std::mem::take(&mut out[i].thumb);
                    out[i] = GrabLink { thumb: if thumb.is_empty() { l.thumb.clone() } else { thumb }, ..l };
                }
            }
            None => {
                at.insert(key, out.len());
                out.push(l);
            }
        }
    }
    out
}

/// The file's kind from its address, or "" when it does not say.
pub fn kind_of_url(url: &str) -> &'static str {
    kind_of_ext(&path_ext(url))
}

/// Built-in extension presets (comma lists, matched case-insensitively).
pub fn preset_exts(preset: &str) -> String {
    match preset {
        "Video" => "mp4,webm,mkv,mov,avi,m4v".to_string(),
        "Audio" => "mp3,m4a,flac,ogg,wav,aac".to_string(),
        "Images" => "png,jpg,jpeg,gif,webp,svg,bmp".to_string(),
        "Documents" => "pdf,doc,docx,txt,epub".to_string(),
        "Archives" => "zip,rar,7z,tar,gz".to_string(),
        _ => "mp4,webm,mkv,mp3,png,jpg,pdf,zip".to_string(), // Mixed
    }
}

pub fn parse_ext_list(s: &str) -> Vec<String> {
    s.split([',', ';', ' ', '\n', '\t'])
        .map(|x| x.trim().trim_start_matches('.').to_ascii_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

fn path_ext(url: &str) -> String {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    base.rsplit('/')
        .next()
        .and_then(|seg| seg.rsplit('.').next())
        .filter(|e| *e != base.rsplit('/').next().unwrap_or(""))
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default()
}

fn file_name_of(url: &str) -> String {
    if let Ok(u) = url::Url::parse(url) {
        if let Some(seg) = u.path_segments().and_then(|mut s| s.next_back()) {
            let clean = seg.split('?').next().unwrap_or(seg);
            if !clean.is_empty() {
                return percent_decode(clean);
            }
        }
    }
    url.to_string()
}

fn percent_decode(s: &str) -> String {
    let mut raw: Vec<u8> = Vec::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                raw.push(hex);
                i += 3;
                continue;
            }
        }
        raw.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&raw).into_owned()
}

fn abs_url(base: &str, href: &str) -> Option<String> {
    let h = href.trim().replace("&amp;", "&");
    if h.is_empty() || h.starts_with('#') || h.starts_with("javascript:") || h.starts_with("mailto:") {
        return None;
    }
    if h.starts_with("http://") || h.starts_with("https://") {
        return Some(h);
    }
    url::Url::parse(base)
        .ok()
        .and_then(|b| b.join(&h).ok())
        .map(|u| u.to_string())
}

/// Extract file links of wanted extensions from one HTML page.
/// Scans `<a href>`, media `src` (`img/video/audio/source`), and
/// `og:video`-style meta content. Same-URL dupes collapse.
pub fn extract_file_links(html: &str, base_url: &str, exts: &[String]) -> Vec<GrabLink> {
    if exts.is_empty() {
        return Vec::new();
    }
    let wanted = |url: &str| {
        let e = path_ext(url);
        !e.is_empty() && exts.iter().any(|w| *w == e) && !is_junk(url)
    };
    let mut out: Vec<GrabLink> = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let push = |url: String, out: &mut Vec<GrabLink>, seen: &mut std::collections::HashSet<String>| {
        if !is_download_url(&url) || !wanted(&url) || !seen.insert(url.clone()) {
            return;
        }
        // Cap total length (proxy-safe, log-safe).
        if url.len() > 2000 {
            return;
        }
        let kind = match kind_of_url(&url) {
            "" => "other",
            k => k,
        }
        .to_string();
        let thumb = if kind == "image" { url.clone() } else { String::new() };
        out.push(GrabLink { name: file_name_of(&url), kind, page: base_url.to_string(), thumb, url, ..Default::default() });
    };
    // Tag attributes: href/src in document order.
    let mut rest = html;
    loop {
        // next href="..." or src="..." (double or single quotes)
        let mut best: Option<(usize, usize, usize)> = None; // (match pos, value_start, value_end)
        for pat in ["href=\"", "href='", "src=\"", "src='", "srcset=\"", "data-src=\"", "data-original=\"", "data-full=\"", "poster=\""] {
            if let Some(p) = rest.find(pat) {
                let q = pat.chars().last().unwrap();
                let start = p + pat.len();
                if let Some(e) = rest[start..].find(q) {
                    if best.map(|(bp, _, _)| p < bp).unwrap_or(true) {
                        best = Some((p, start, start + e));
                    }
                }
            }
        }
        let Some((_, vs, end)) = best else { break };
        let val = rest[vs..end].to_string();
        // A srcset lists sizes: the last is the largest.
        let val = if val.contains(", ") || val.contains(" 2x") || val.trim_end().ends_with('w') {
            val.rsplit(',').next().unwrap_or(&val).split_whitespace().next().unwrap_or("").to_string()
        } else {
            val
        };
        if let Some(abs) = abs_url(base_url, &val) {
            push(abs, &mut out, &mut seen);
        }
        rest = &rest[end + 1..];
        if out.len() >= MAX_LINKS_DEFAULT {
            break;
        }
    }
    // Meta content (og:video etc.) — may carry URLs the tags miss.
    let mut mrest = html;
    while let Some(p) = mrest.find("content=\"") {
        let start = p + 9;
        if let Some(e) = mrest[start..].find('"') {
            let val = mrest[start..start + e].replace("&amp;", "&");
            if let Some(abs) = abs_url(base_url, &val) {
                push(abs, &mut out, &mut seen);
            }
            mrest = &mrest[start + e + 1..];
        } else {
            break;
        }
        if out.len() >= MAX_LINKS_DEFAULT * 2 {
            break;
        }
    }
    out.truncate(MAX_LINKS_DEFAULT);
    out
}

/// Same-host page links (for depth-1 crawl): `<a href>` without a file
/// extension, http(s) only.
pub fn extract_page_links(html: &str, base_url: &str) -> Vec<String> {
    let host = url::Url::parse(base_url)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
        .unwrap_or_default();
    if host.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut rest = html;
    while let Some(p) = rest.find("href=\"") {
        let start = p + 6;
        let Some(e) = rest[start..].find('"') else { break };
        let val = rest[start..start + e].to_string();
        rest = &rest[start + e + 1..];
        let Some(abs) = abs_url(base_url, &val) else { continue };
        if !is_download_url(&abs) || !path_ext(&abs).is_empty() {
            continue;
        }
        let same = url::Url::parse(&abs)
            .ok()
            .and_then(|u| u.host_str().map(|h| h.to_ascii_lowercase()))
            .map(|h| h == host)
            .unwrap_or(false);
        if same && seen.insert(abs.clone()) {
            out.push(abs);
        }
        if out.len() >= 60 {
            break;
        }
    }
    out
}

pub(crate) async fn fetch_html(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
) -> Option<String> {
    const MAX_PAGE: usize = 4 * 1024 * 1024;
    let resp = opts.get(client, url).send().await.ok()?.error_for_status().ok()?;
    // Crawled links without an extension are often the files themselves
    // (/download?id=5): only pages are read, and never past the cap. The
    // whole body used to be loaded first, so a multi-GB file filled RAM.
    let ctype = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    if !ctype.is_empty() && !(ctype.contains("html") || ctype.contains("xml") || ctype.starts_with("text/")) {
        return None;
    }
    if resp.content_length().is_some_and(|n| n > MAX_PAGE as u64) {
        return None;
    }
    use futures_util::StreamExt;
    let mut body = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        body.extend_from_slice(&chunk.ok()?);
        if body.len() > MAX_PAGE {
            return None;
        }
    }
    Some(String::from_utf8_lossy(&body).into_owned())
}

/// Ask the browser for the files on `page` (when it is open there): the
/// extension reads the page as the user sees it and answers through the
/// page-fetch channel. None: no browser answered (not running, page not
/// open, or no extension), so the app's own crawl stands alone.
/// What the browser said about a page.
pub enum BrowserAnswer {
    Files(Vec<GrabLink>),
    /// The browser and extension are there, the page is not open.
    NotOpen,
    /// No answer (no browser running with the extension) or another error.
    Nothing,
}

pub async fn browser_links(page: &str) -> BrowserAnswer {
    match ask_browser(page).await {
        Ok(v) => BrowserAnswer::Files(v),
        Err(e) if e.contains("not open") => BrowserAnswer::NotOpen,
        Err(_) => BrowserAnswer::Nothing,
    }
}

async fn ask_browser(page: &str) -> Result<Vec<GrabLink>, String> {
    let body = ask_extension(page, page, "links").await?;
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let page_url = v.get("page").and_then(|p| p.as_str()).unwrap_or(page).to_string();
    let items = v.get("files").and_then(|f| f.as_array()).ok_or("no files")?;
    Ok(browser_files(items, &page_url))
}

/// The browser's cookies for `url` and its user agent (a bot shield's
/// clearance cookie only works with the agent it was given to). None when
/// no browser with the extension answers, or it has none for that site.
pub async fn browser_cookies(url: &str) -> Option<(String, String)> {
    let body = ask_extension(url, url, "cookies").await.ok()?;
    let v: serde_json::Value = serde_json::from_str(&body).ok()?;
    let cookie = v.get("cookie")?.as_str()?.trim().to_string();
    let ua = v.get("ua").and_then(|u| u.as_str()).unwrap_or("").trim().to_string();
    (!cookie.is_empty()).then_some((cookie, ua))
}

/// Ask the browser extension (through the browser helper's page-fetch
/// folder) and wait for its whole answer.
async fn ask_extension(url: &str, page: &str, mode: &str) -> Result<String, String> {
    let dir = crate::native_host::page_fetch_dir().ok_or("no folder")?;
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let id = format!(
        "grab-{:x}-{:x}-{}",
        std::process::id(),
        chrono::Local::now().timestamp_millis(),
        SEQ.fetch_add(1, std::sync::atomic::Ordering::SeqCst)
    );
    let req = dir.join(format!("{id}.req.json"));
    let part = dir.join(format!("{id}.part"));
    let res = dir.join(format!("{id}.res"));
    let errf = dir.join(format!("{id}.err"));
    let notopen = dir.join(format!("{id}.notopen"));
    let seen = dir.join(format!("{id}.seen"));
    tokio::fs::write(&req, serde_json::json!({ "url": url, "page": page, "mode": mode }).to_string()).await.map_err(|e| e.to_string())?;
    let cleanup = || {
        for f in [&req, &part, &res, &errf, &notopen, &seen] {
            let _ = std::fs::remove_file(f);
        }
    };
    let mut notopen_at: Option<std::time::Instant> = None;
    // The browser helper looks every 0.7 s; the page then scrolls a few
    // seconds to bring lazy pictures in.
    let start = std::time::Instant::now();
    let mut last_len = 0u64;
    let mut last_move = std::time::Instant::now();
    loop {
        if res.exists() {
            break;
        }
        if errf.exists() {
            let why = std::fs::read_to_string(&errf).unwrap_or_default();
            cleanup();
            return Err(why);
        }
        // No browser helper picked the request up: none is running.
        if !seen.exists() && start.elapsed() > std::time::Duration::from_secs(3) {
            cleanup();
            return Err("no browser".into());
        }
        // One browser does not have the page: give the others 5 s.
        if notopen.exists() && std::fs::metadata(&part).map_or(true, |m| m.len() == 0) {
            let at = *notopen_at.get_or_insert_with(std::time::Instant::now);
            if at.elapsed() > std::time::Duration::from_secs(5) {
                cleanup();
                return Err("the page is not open in the browser".into());
            }
        }
        let len = std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0);
        if len != last_len {
            last_len = len;
            last_move = std::time::Instant::now();
        }
        let waited = if len > 0 { last_move.elapsed() } else { start.elapsed() };
        if waited > std::time::Duration::from_secs(if len > 0 { 15 } else { 25 }) {
            cleanup();
            return Err("no answer".into());
        }
        tokio::time::sleep(std::time::Duration::from_millis(250)).await;
    }
    let body = std::fs::read_to_string(&res).map_err(|e| e.to_string());
    cleanup();
    body
}

/// The browser's answer as grab links: typed, junk left out.
fn browser_files(items: &[serde_json::Value], page: &str) -> Vec<GrabLink> {
    let mut out = Vec::new();
    for it in items {
        let url = it.get("url").and_then(|u| u.as_str()).unwrap_or("").to_string();
        if !is_download_url(&url) || url.len() > 4000 || is_junk(&url) {
            continue;
        }
        let hint = it.get("kind").and_then(|k| k.as_str()).unwrap_or("");
        let kind = match kind_of_url(&url) {
            "" if KINDS.iter().any(|(k, _)| *k == hint) => hint.to_string(),
            "" => continue,
            k => k.to_string(),
        };
        let name = it
            .get("name")
            .and_then(|n| n.as_str())
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty() && n.len() < 200 && !n.contains('/'))
            .unwrap_or_else(|| {
                let n = file_name_of(&url);
                if n.contains('=') || n.len() > 80 { String::new() } else { n }
            });
        let note = match (it.get("w").and_then(|w| w.as_u64()), it.get("h").and_then(|h| h.as_u64())) {
            (Some(w), Some(h)) if w > 0 && h > 0 => format!("{w}\u{d7}{h}"),
            _ => String::new(),
        };
        let thumb = it
            .get("thumb")
            .and_then(|t| t.as_str())
            .filter(|t| is_download_url(t) && t.len() < 4000)
            .unwrap_or_default()
            .to_string();
        let dur = it.get("dur").and_then(|d| d.as_f64()).filter(|d| d.is_finite() && *d > 0.0).map_or(0, |d| d.round() as u64);
        out.push(GrabLink { url, name, kind, note, page: page.to_string(), from_browser: true, thumb, dur, sub: String::new() });
    }
    out
}

/// The folder part of a URL ("https://h/a/b/page.html" -> "https://h/a/b/").
fn folder_of(url: &str) -> String {
    let base = url.split(['?', '#']).next().unwrap_or(url);
    match base.rfind('/') {
        Some(i) if i > base.find("://").map_or(0, |p| p + 2) => base[..=i].to_string(),
        _ => format!("{base}/"),
    }
}

/// Crawl the start page and same-site pages up to `depth` links away (IDM's
/// Site Grabber), breadth first, at most `max_pages` pages. `stay_under` keeps
/// the crawl inside the start page's folder. Returns deduped file links.
pub async fn grab_site(
    client: &reqwest::Client,
    opts: &EngineOpts,
    start_url: &str,
    exts: &[String],
    depth: usize,
    stay_under: bool,
    max_pages: usize,
) -> Result<Vec<GrabLink>, String> {
    // A folder (FTP, a web server's "Index of", Google Drive, a GitHub
    // release): its file list, with sub-folders kept.
    if let Some(r) = crate::folders::list(client, opts, start_url).await {
        return r;
    }
    // The browser and the app's own crawl at once; the browser's list
    // (what the user sees) first.
    let (browser, crawl) = tokio::join!(browser_links(start_url), crawl_site(client, opts, start_url, exts, depth, stay_under, max_pages));
    let mut all = match browser {
        BrowserAnswer::Files(v) => v,
        // The browser is there but the page is not open: open it there
        // (signed in, as the user sees it), give it time to load, ask again.
        BrowserAnswer::NotOpen => {
            crate::platform::open_url(start_url);
            tokio::time::sleep(std::time::Duration::from_secs(7)).await;
            match browser_links(start_url).await {
                BrowserAnswer::Files(v) => v,
                _ => Vec::new(),
            }
        }
        BrowserAnswer::Nothing => Vec::new(),
    };
    let from_browser = !all.is_empty();
    match crawl {
        Ok(mut more) => all.append(&mut more),
        Err(e) if !from_browser => return Err(e),
        Err(_) => {}
    }
    let mut all = dedupe(all);
    all.truncate(MAX_LINKS_DEFAULT * 10);
    Ok(all)
}

async fn crawl_site(
    client: &reqwest::Client,
    opts: &EngineOpts,
    start_url: &str,
    exts: &[String],
    depth: usize,
    stay_under: bool,
    max_pages: usize,
) -> Result<Vec<GrabLink>, String> {
    let first = fetch_html(client, opts, start_url).await.ok_or_else(|| {
        "Could not read that page. Pages that need a sign-in are read through your browser: keep Chrome, Edge or Firefox open with the Download Craft extension, then try again.".to_string()
    })?;
    let mut all = extract_file_links(&first, start_url, exts);
    let folder = folder_of(start_url);
    let allowed = |p: &str| !stay_under || p.starts_with(&folder);
    let mut visited: std::collections::HashSet<String> = std::collections::HashSet::from([start_url.to_string()]);
    let mut frontier: Vec<String> = extract_page_links(&first, start_url).into_iter().filter(|p| allowed(p)).collect();
    let max_pages = max_pages.max(1);
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(4));
    for _level in 0..depth.min(5) {
        frontier.retain(|p| visited.insert(p.clone()));
        let room = max_pages.saturating_sub(visited.len() - frontier.len());
        frontier.truncate(room);
        if frontier.is_empty() || all.len() >= MAX_LINKS_DEFAULT * 5 {
            break;
        }
        let mut handles = Vec::new();
        for p in std::mem::take(&mut frontier) {
            let client = client.clone();
            let opts = opts.clone();
            let exts = exts.to_vec();
            let sem = sem.clone();
            handles.push(tokio::spawn(async move {
                let _g = sem.acquire_owned().await;
                let html = fetch_html(&client, &opts, &p).await?;
                Some((extract_file_links(&html, &p, &exts), extract_page_links(&html, &p)))
            }));
        }
        for h in handles {
            if let Ok(Some((mut links, pages))) = h.await {
                all.append(&mut links);
                frontier.extend(pages.into_iter().filter(|p| allowed(p) && !visited.contains(p)));
            }
        }
    }
    // Dedupe across pages, keep first-seen order.
    let mut seen = std::collections::HashSet::new();
    all.retain(|l| seen.insert(l.url.clone()));
    all.truncate(MAX_LINKS_DEFAULT * 5);
    Ok(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE: &str = r#"<html><head>
<meta property="og:video" content="https://cdn.example/v.mp4">
</head><body>
<a href="/files/a.mp4">A</a>
<a href="https://cdn.example/files/a.mp4">A dup</a>
<a href="https://other.example/x.mp3">song</a>
<a href="/gallery/2">next</a>
<a href="mailto:x@y.z">mail</a>
<img src="pic.JPG">
<video src="https://cdn.example/mov_bbb.mp4"></video>
<source src="/v/clip.webm">
</body></html>"#;

    #[test]
    fn extract_filters_and_resolves() {
        let exts = parse_ext_list("mp4, jpg");
        assert_eq!(exts, vec!["mp4".to_string(), "jpg".to_string()]);
        let links = extract_file_links(PAGE, "https://site.example/g/1", &exts);
        let urls: Vec<&str> = links.iter().map(|l| l.url.as_str()).collect();
        assert!(urls.contains(&"https://site.example/files/a.mp4"));
        assert!(urls.contains(&"https://cdn.example/v.mp4"));
        assert!(urls.contains(&"https://site.example/g/pic.JPG"));
        // same filename on two hosts = two links; exact dupes collapse
        assert_eq!(urls.iter().filter(|u| u.contains("a.mp4")).count(), 2);
        let uniq: std::collections::HashSet<&&str> = urls.iter().collect();
        assert_eq!(uniq.len(), urls.len());
        assert!(!urls.iter().any(|u| u.contains(".mp3")));
        assert!(!urls.iter().any(|u| u.contains("gallery")));
    }

    #[test]
    fn types_and_junk() {
        assert_eq!(kind_of_url("https://x.example/a/b.MKV?x=1"), "video");
        assert_eq!(kind_of_url("https://x.example/a/setup.exe"), "program");
        assert!(is_junk("https://x.example/img/site-logo.png"));
        assert!(is_junk("https://x.example/favicon.ico"));
        assert!(!is_junk("https://x.example/photos/beach.jpg"));
        assert!(is_junk("https://upload.wikimedia.org/thumb/a/b/20px-Symbol_support_vote.svg.png"));
        assert!(!is_junk("https://upload.wikimedia.org/thumb/a/b/1280px-Cat.jpg"));
        assert!(is_junk("https://en.wikipedia.org/wiki/File:Cat.jpg"));
        let l = |u: &str| GrabLink { url: u.into(), ..Default::default() };
        let got = dedupe(vec![
            l("https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Cat.jpg/250px-Cat.jpg"),
            l("https://upload.wikimedia.org/wikipedia/commons/thumb/a/ab/Cat.jpg/330px-Cat.jpg"),
        ]);
        assert_eq!(got.len(), 1);
        assert!(got[0].url.ends_with("330px-Cat.jpg"));
        assert_eq!(
            same_file_key("https://lh3.googleusercontent.com/pw/ABC=w300-h200-no"),
            same_file_key("https://lh3.googleusercontent.com/pw/ABC=d")
        );
        let page = r#"<img srcset="/s.jpg 300w, /big.jpg 1200w"><img data-src="/lazy.png">"#;
        let links = extract_file_links(page, "https://x.example/p", &all_exts(&[]));
        let urls: Vec<&str> = links.iter().map(|l| l.url.as_str()).collect();
        assert!(urls.contains(&"https://x.example/big.jpg"), "{urls:?}");
        assert!(urls.contains(&"https://x.example/lazy.png"));
        assert!(links.iter().all(|l| l.kind == "image"));
    }

    #[test]
    fn browser_answer_is_typed() {
        let v: serde_json::Value = serde_json::json!([
            {"url": "https://lh3.googleusercontent.com/pw/ABC=d", "kind": "image", "w": 4000, "h": 3000, "name": "Beach"},
            {"url": "https://x.example/logo.png", "kind": "image"},
            {"url": "https://x.example/page", "kind": "page"}
        ]);
        let got = browser_files(v.as_array().unwrap(), "https://photos.google.com/");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].kind, "image");
        assert_eq!(got[0].note, "4000\u{d7}3000");
        assert!(got[0].from_browser);
    }

    #[test]
    fn page_links_same_host_only() {
        let pages = extract_page_links(PAGE, "https://site.example/g/1");
        assert_eq!(pages, vec!["https://site.example/gallery/2".to_string()]);
    }
}
