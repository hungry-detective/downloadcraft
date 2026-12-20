//! Folder downloads: links that name a whole folder of files rather than
//! one file. The Site Grabber lists them (ticks, types, queues) and each
//! file keeps its place: `<save folder>/<listed folder>/<sub-folder>/<file>`.
//!
//! - FTP folders (`ftp://host/pub/`): MLSD / LIST, sub-folders included
//!   (`ftp::list_folder`).
//! - A web server's own folder listing ("Index of /files", nginx, Apache,
//!   lighttpd, Python's http.server), followed into its sub-folders.
//! - Google Drive shared folders (`drive.google.com/drive/folders/<id>`),
//!   read from Drive's public folder view; files download through the
//!   app's Drive reader.
//! - GitHub releases (`github.com/o/r/releases`, `/latest`, `/tag/<t>`):
//!   every asset plus the source code zip.

use crate::engine::EngineOpts;
use crate::grabber::{kind_of_url, GrabLink};

const MAX_FILES: usize = 5000;
const MAX_PAGES: usize = 300;

/// A link known to be a folder without reading it (a web server's listing
/// is only known once read).
pub fn is_folder_link(url: &str) -> bool {
    let url = url.trim();
    crate::ftp::looks_like_folder(url) || github_release(url).is_some() || drive_folder_id(url).is_some()
}

/// The file list when `url` names a folder; None when it is an ordinary
/// page (the grabber then reads it as a page).
pub async fn list(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> Option<Result<Vec<GrabLink>, String>> {
    let url = url.trim();
    if crate::ftp::looks_like_folder(url) {
        return Some(ftp_folder(url).await);
    }
    if let Some((owner, repo, tag)) = github_release(url) {
        return Some(github(client, opts, &owner, &repo, tag.as_deref()).await);
    }
    if let Some(id) = drive_folder_id(url) {
        return Some(drive(client, opts, &id).await);
    }
    if url.starts_with("http://") || url.starts_with("https://") {
        let html = crate::grabber::fetch_html(client, opts, url).await?;
        if is_index(&html) {
            return Some(web_index(client, opts, url, html).await);
        }
    }
    None
}

fn link(url: String, name: String, sub: String, size: Option<u64>, page: &str) -> GrabLink {
    let kind = match kind_of_url(&format!("https://x/{}", name.replace(' ', "_"))) {
        "" => "other",
        k => k,
    }
    .to_string();
    GrabLink {
        url,
        name,
        kind,
        note: size.map(crate::model::format_bytes).unwrap_or_default(),
        page: page.to_string(),
        sub,
        ..Default::default()
    }
}

fn joined(root: &str, sub: &str) -> String {
    match (root.is_empty(), sub.is_empty()) {
        (_, true) => root.to_string(),
        (true, false) => sub.to_string(),
        _ => format!("{root}/{sub}"),
    }
}

/// The last part of a path, percent-decoded ("/pub/My%20Files/" -> "My Files").
fn last_part(path: &str) -> String {
    let p = path.trim_end_matches('/');
    let last = p.rsplit('/').next().unwrap_or("");
    url::form_urlencoded::parse(format!("x={}", last.replace('+', "%2B")).as_bytes())
        .next()
        .map(|(_, v)| v.into_owned())
        .unwrap_or_else(|| last.to_string())
}

// ---- FTP ----

async fn ftp_folder(url: &str) -> Result<Vec<GrabLink>, String> {
    let root = url::Url::parse(url).map(|u| last_part(u.path())).unwrap_or_default();
    let root = if root.is_empty() { url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default() } else { root };
    let files = crate::ftp::list_folder(url, MAX_FILES).await.map_err(|e| format!("Could not list the FTP folder: {e:#}"))?;
    Ok(files.into_iter().map(|f| link(f.url, f.name, joined(&root, &f.sub), f.size, url)).collect())
}

// ---- a web server's folder listing ----

/// Whether a page is a server's own folder listing.
pub fn is_index(html: &str) -> bool {
    let head: String = html.chars().take(4000).collect::<String>().to_ascii_lowercase();
    head.contains("<title>index of ") || head.contains("<h1>index of ") || head.contains("<title>directory listing for ")
}

/// The links of a listing page under `base` (a folder URL ending in "/"):
/// (url, is a folder). Sort links, the parent and other sites are left out.
pub fn index_links(html: &str, base: &str) -> Vec<(String, bool)> {
    let Ok(b) = url::Url::parse(base) else { return Vec::new() };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let lower = html.to_ascii_lowercase();
    let mut at = 0;
    while let Some(i) = lower[at..].find("href=") {
        let start = at + i + 5;
        at = start;
        let rest = &html[start..];
        let (quote, rest) = match rest.chars().next() {
            Some(q @ ('"' | '\'')) => (q, &rest[1..]),
            _ => (' ', rest),
        };
        let end = rest.find(|c: char| c == quote || (quote == ' ' && (c == '>' || c.is_whitespace()))).unwrap_or(rest.len());
        let href = rest[..end].replace("&amp;", "&");
        if href.is_empty() || href.starts_with('?') || href.starts_with('#') || href.contains("://") && !href.starts_with(base) {
            continue;
        }
        let Ok(u) = b.join(&href) else { continue };
        let mut u = u;
        u.set_fragment(None);
        if u.query().is_some() {
            continue;
        }
        let s = u.to_string();
        // Only below this folder: not the parent, not the folder itself.
        if !s.starts_with(base) || s.len() <= base.len() {
            continue;
        }
        if seen.insert(s.clone()) {
            let dir = s.ends_with('/');
            out.push((s, dir));
        }
    }
    out
}

async fn web_index(client: &reqwest::Client, opts: &EngineOpts, url: &str, first: String) -> Result<Vec<GrabLink>, String> {
    let base = if url.ends_with('/') { url.to_string() } else { format!("{url}/") };
    let root = url::Url::parse(&base).map(|u| last_part(u.path())).unwrap_or_default();
    let mut out = Vec::new();
    let mut todo = std::collections::VecDeque::from([(base.clone(), String::new(), Some(first), 0usize)]);
    let mut pages = 0;
    while let Some((folder, sub, html, depth)) = todo.pop_front() {
        pages += 1;
        if pages > MAX_PAGES || out.len() >= MAX_FILES {
            break;
        }
        let html = match html {
            Some(h) => h,
            None => match crate::grabber::fetch_html(client, opts, &folder).await {
                Some(h) if is_index(&h) => h,
                _ => continue,
            },
        };
        for (u, dir) in index_links(&html, &folder) {
            let name = last_part(&u[folder.len()..]);
            if dir {
                if depth < 8 {
                    todo.push_back((u, joined(&sub, &name), None, depth + 1));
                }
            } else {
                out.push(link(u, name, joined(&root, &sub), None, &folder));
            }
        }
    }
    if out.is_empty() {
        return Err("That folder listing has no files.".into());
    }
    Ok(out)
}

// ---- Google Drive shared folders ----

pub fn drive_folder_id(url: &str) -> Option<String> {
    let u = url::Url::parse(url).ok()?;
    if u.host_str()? != "drive.google.com" {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    let i = segs.iter().position(|s| *s == "folders")?;
    let id = segs.get(i + 1)?;
    (id.len() >= 10 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')).then(|| id.to_string())
}

fn unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&#39;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">")
}

/// Drive's public folder view: (id, name, is a folder) per entry, and the
/// folder's own name.
pub fn parse_drive_view(html: &str) -> (String, Vec<(String, String, bool)>) {
    let title = html
        .split_once("<title>")
        .and_then(|(_, r)| r.split_once("</title>"))
        .map(|(t, _)| unescape(t.trim()))
        .unwrap_or_default();
    let mut out = Vec::new();
    for chunk in html.split("class=\"flip-entry\"").skip(1) {
        let id_of = |key: &str| {
            chunk.find(key).map(|i| {
                chunk[i + key.len()..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').collect::<String>()
            })
        };
        let name = chunk
            .split_once("flip-entry-title\">")
            .and_then(|(_, r)| r.split_once('<'))
            .map(|(n, _)| unescape(n.trim()))
            .unwrap_or_default();
        if let Some(id) = id_of("/drive/folders/").filter(|i| i.len() >= 10) {
            out.push((id, name, true));
        } else if let Some(id) = id_of("/file/d/").filter(|i| i.len() >= 10) {
            out.push((id, name, false));
        }
    }
    (title, out)
}

async fn drive(client: &reqwest::Client, opts: &EngineOpts, id: &str) -> Result<Vec<GrabLink>, String> {
    let view = |id: &str| format!("https://drive.google.com/embeddedfolderview?id={id}#list");
    let first = crate::grabber::fetch_html(client, opts, &view(id))
        .await
        .ok_or("Could not open that Drive folder. Is it shared with \"Anyone with the link\"?")?;
    let (title, _) = parse_drive_view(&first);
    let root = crate::engine::sanitize_filename(&title);
    let mut out = Vec::new();
    let mut todo = std::collections::VecDeque::from([(id.to_string(), String::new(), Some(first), 0usize)]);
    let mut pages = 0;
    while let Some((fid, sub, html, depth)) = todo.pop_front() {
        pages += 1;
        if pages > MAX_PAGES || out.len() >= MAX_FILES {
            break;
        }
        let html = match html {
            Some(h) => h,
            None => match crate::grabber::fetch_html(client, opts, &view(&fid)).await {
                Some(h) => h,
                None => continue,
            },
        };
        for (eid, name, dir) in parse_drive_view(&html).1 {
            if dir {
                if depth < 8 {
                    todo.push_back((eid, joined(&sub, &crate::engine::sanitize_filename(&name)), None, depth + 1));
                }
            } else {
                out.push(link(format!("https://drive.google.com/file/d/{eid}/view"), name, joined(&root, &sub), None, "https://drive.google.com/"));
            }
        }
    }
    if out.is_empty() {
        return Err("No files in that Drive folder (or it is not shared with \"Anyone with the link\").".into());
    }
    Ok(out)
}

// ---- GitHub releases ----

/// (owner, repo, tag) for a releases link; tag None = the latest release.
pub fn github_release(url: &str) -> Option<(String, String, Option<String>)> {
    let u = url::Url::parse(url).ok()?;
    if u.host_str()? != "github.com" {
        return None;
    }
    let segs: Vec<&str> = u.path_segments()?.filter(|s| !s.is_empty()).collect();
    if segs.len() < 3 || segs[2] != "releases" {
        return None;
    }
    let (o, r) = (segs[0].to_string(), segs[1].to_string());
    match segs.get(3) {
        None => Some((o, r, None)),
        Some(&"latest") if segs.len() == 4 => Some((o, r, None)),
        Some(&"tag") => segs.get(4).map(|t| (o, r, Some(t.to_string()))),
        _ => None,
    }
}

async fn github(client: &reqwest::Client, opts: &EngineOpts, owner: &str, repo: &str, tag: Option<&str>) -> Result<Vec<GrabLink>, String> {
    let api = match tag {
        Some(t) => format!("https://api.github.com/repos/{owner}/{repo}/releases/tags/{t}"),
        None => format!("https://api.github.com/repos/{owner}/{repo}/releases/latest"),
    };
    let resp = opts
        .get(client, &api)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Could not reach GitHub: {e}"))?;
    if !resp.status().is_success() {
        return Err(match resp.status().as_u16() {
            404 => "GitHub has no such release.".to_string(),
            403 | 429 => "GitHub asks to wait a while (too many requests). Try again later.".to_string(),
            s => format!("GitHub answered {s}."),
        });
    }
    let v: serde_json::Value = resp.json().await.map_err(|e| format!("GitHub's answer could not be read: {e}"))?;
    let tag = v["tag_name"].as_str().unwrap_or("release").to_string();
    let page = v["html_url"].as_str().unwrap_or("https://github.com/").to_string();
    let root = crate::engine::sanitize_filename(&format!("{repo} {tag}"));
    let mut out: Vec<GrabLink> = v["assets"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|x| {
                    let u = x["browser_download_url"].as_str()?.to_string();
                    let n = x["name"].as_str()?.to_string();
                    Some(link(u, n, root.clone(), x["size"].as_u64(), &page))
                })
                .collect()
        })
        .unwrap_or_default();
    out.push(link(
        format!("https://github.com/{owner}/{repo}/archive/refs/tags/{tag}.zip"),
        format!("{repo}-{tag} (source code).zip"),
        root,
        None,
        &page,
    ));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_links_are_known() {
        assert_eq!(github_release("https://github.com/o/r/releases"), Some(("o".into(), "r".into(), None)));
        assert_eq!(github_release("https://github.com/o/r/releases/latest"), Some(("o".into(), "r".into(), None)));
        assert_eq!(github_release("https://github.com/o/r/releases/tag/v1.2"), Some(("o".into(), "r".into(), Some("v1.2".into()))));
        assert_eq!(github_release("https://github.com/o/r/releases/download/v1/a.zip"), None);
        assert_eq!(drive_folder_id("https://drive.google.com/drive/folders/1AbCdEfGhIjKlMn?usp=sharing"), Some("1AbCdEfGhIjKlMn".into()));
        assert_eq!(drive_folder_id("https://drive.google.com/file/d/1AbCdEfGhIjKlMn/view"), None);
    }

    #[test]
    fn index_pages_are_read() {
        let html = r#"<html><head><title>Index of /files/</title></head><body><h1>Index of /files/</h1>
<a href="?C=N;O=D">Name</a> <a href="/">Parent Directory</a> <a href="../">Up</a>
<a href="sub%20dir/">sub dir/</a> <a href="a%20b.zip">a b.zip</a> <a href="https://other.example/x.zip">x</a>
<a href="/files/c.iso">c.iso</a></body></html>"#;
        assert!(is_index(html));
        let got = index_links(html, "https://h.example/files/");
        assert_eq!(
            got,
            vec![
                ("https://h.example/files/sub%20dir/".to_string(), true),
                ("https://h.example/files/a%20b.zip".to_string(), false),
                ("https://h.example/files/c.iso".to_string(), false),
            ]
        );
        assert_eq!(last_part("/files/sub%20dir/"), "sub dir");
        assert!(!is_index("<html><title>My blog</title>"));
    }

    /// Live: `DC_FOLDER_URLS="url1 url2" cargo test --release live_folders -- --ignored --nocapture`
    #[tokio::test]
    #[ignore]
    async fn live_folders() {
        let opts = EngineOpts { user_agent: crate::engine::effective_user_agent(""), ..Default::default() };
        let client = opts.build_client().unwrap();
        for u in std::env::var("DC_FOLDER_URLS").unwrap_or_default().split_whitespace() {
            match list(&client, &opts, u).await {
                None => println!("{u}: not a folder"),
                Some(Err(e)) => println!("{u}: error {e}"),
                Some(Ok(v)) => {
                    println!("{u}: {} files", v.len());
                    for l in v.iter().take(8) {
                        println!("   [{}] {} ({}) {} -> {}", l.sub, l.name, l.kind, l.note, l.url);
                    }
                }
            }
        }
    }

    #[test]
    fn drive_view_is_read() {
        let html = r#"<title>Holiday &amp; Stuff</title><div class="flip-entries">
<div class="flip-entry" id="entry-1FOLDERidxxxxx"><a href="https://drive.google.com/drive/folders/1FOLDERidxxxxx" target="_blank"><div class="flip-entry-title">Day 1</div></a></div>
<div class="flip-entry" id="entry-1FILEidxxxxxxx"><a href="https://drive.google.com/file/d/1FILEidxxxxxxx/view?usp=drive_web" target="_blank"><div class="flip-entry-title">beach.jpg</div></a></div>"#;
        let (title, v) = parse_drive_view(html);
        assert_eq!(title, "Holiday & Stuff");
        assert_eq!(v, vec![("1FOLDERidxxxxx".into(), "Day 1".into(), true), ("1FILEidxxxxxxx".into(), "beach.jpg".into(), false)]);
    }
}
