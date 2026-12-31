//! Video posts read by the app itself: X (Twitter), TikTok and Facebook.
//!
//! Each reader turns a post's address into the stream links its player
//! uses, so the video downloads on the app's own multi-connection engine
//! (the picture and the sound merged when they come apart) instead of
//! starting yt-dlp. Anything a reader cannot read (a sign-in, a private or
//! removed post, a changed page) is an error, and yt-dlp reads the post as
//! before: it stays the fallback that knows every site. Instagram is left
//! to yt-dlp: it answers logged-out readers only when they look exactly
//! like a browser at the connection level.
//!
//! - X: the public tweet API behind embedded tweets (`cdn.syndication.
//!   twimg.com/tweet-result`) lists every MP4 quality, with sound.
//! - TikTok: the video's page, after the "Please wait" check it sets every
//!   visitor (a small proof of work: a number whose SHA-256 is given),
//!   holds every quality's MP4 with its size and codec.
//! - Facebook: a public video's page holds its DASH list (the picture up to
//!   1080p and the sound apart) and an HD file with sound.

use anyhow::{anyhow, Result};
use serde_json::Value;

const UA: &str = crate::engine::BROWSER_USER_AGENT;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Site {
    X,
    TikTok,
    Facebook,
}

impl Site {
    pub fn name(self) -> &'static str {
        match self {
            Site::X => "X",
            Site::TikTok => "TikTok",
            Site::Facebook => "Facebook",
        }
    }
}

/// What a reader found: the video (with its sound, or with `audio` apart),
/// the post's title, the picture's height, and the page to name as Referer.
#[derive(Clone, Debug)]
pub struct Found {
    pub title: String,
    pub video: String,
    pub audio: Option<String>,
    pub height: u32,
    /// Every height it comes in, best first.
    pub heights: Vec<u32>,
    /// The video's size, when the page names it.
    pub size: Option<u64>,
    pub referer: String,
    /// Cookies the video's server wants (TikTok's CDN wants the page's).
    pub cookie: String,
    /// The post's picture (its og:image), for the list; may be empty.
    pub thumb: String,
    /// A post without a video: its pictures' addresses (`video` is empty).
    pub photos: Vec<String>,
    /// The song that plays with those pictures.
    pub song: Option<String>,
}

/// The photo posts read so far, and whether a song plays with each: the
/// quality lists offer a picture there, not 1080p.
static PHOTO_POSTS: std::sync::Mutex<Vec<(String, bool, String)>> = std::sync::Mutex::new(Vec::new());

fn note_photo_post(url: &str, song: bool, thumb: &str) {
    let mut l = PHOTO_POSTS.lock().unwrap_or_else(|e| e.into_inner());
    l.retain(|p| p.0 != url.trim());
    if l.len() >= 200 {
        l.remove(0);
    }
    l.push((url.trim().to_string(), song, thumb.to_string()));
}

/// Some for a post known to be pictures: whether a song plays with them, and
/// the picture to show.
pub fn known_photo_post(url: &str) -> Option<(bool, String)> {
    let l = PHOTO_POSTS.lock().unwrap_or_else(|e| e.into_inner());
    l.iter().find(|p| p.0 == url.trim()).map(|p| (p.1, p.2.clone()))
}

/// A Facebook post that may be pictures with a song: its share link
/// (/share/p/<code>) or its own page (/<name>/posts/<id>).
pub fn is_facebook_post(url: &str) -> bool {
    let Ok(u) = url::Url::parse(url.trim()) else { return false };
    let host = u.host_str().unwrap_or("").to_ascii_lowercase();
    if !matches!(u.scheme(), "http" | "https") || !matches!(host.as_str(), "facebook.com" | "www.facebook.com" | "m.facebook.com" | "web.facebook.com") {
        return false;
    }
    let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
    (parts.len() >= 3 && parts[0] == "share" && parts[1] == "p")
        || (parts.len() >= 3 && parts[1..].windows(2).any(|w| w[0] == "posts"))
        || (matches!(parts.first(), Some(&"permalink.php" | &"story.php")) && u.query_pairs().any(|(k, _)| k == "story_fbid"))
}

/// A Facebook story (/stories/<whose>/<card>), its card's id; or
/// None. `/share/<code>` may also lead to one: seen only where it lands.
fn story_card(url: &str) -> Option<String> {
    let u = url::Url::parse(url.trim()).ok()?;
    let host = u.host_str()?.to_ascii_lowercase();
    if host != "facebook.com" && !host.ends_with(".facebook.com") {
        return None;
    }
    let parts: Vec<&str> = u.path_segments()?.filter(|p| !p.is_empty()).collect();
    (parts.first() == Some(&"stories") && parts.len() >= 3).then(|| crate::engine::percent_decode_owned(parts[2]))
}

/// A Facebook link yt-dlp makes nothing of: a post of pictures, a story, or
/// a share link that does not say what it is (/share/<code>).
pub fn facebook_only_here(url: &str) -> bool {
    let shared = || {
        let u = url::Url::parse(url.trim()).ok()?;
        let host = u.host_str()?.to_ascii_lowercase();
        let parts: Vec<&str> = u.path_segments()?.filter(|p| !p.is_empty()).collect();
        let code = |c: &str| c.len() >= 6 && c.bytes().all(|b| b.is_ascii_alphanumeric());
        Some((host == "facebook.com" || host.ends_with(".facebook.com")) && parts.len() == 2 && parts[0] == "share" && code(parts[1]))
    };
    is_facebook_post(url) || story_card(url).is_some() || shared().unwrap_or(false)
}

/// The site whose post `url` is, when the app reads that site itself.
pub fn site_of(url: &str) -> Option<Site> {
    let u = url::Url::parse(url.trim()).ok()?;
    if !matches!(u.scheme(), "http" | "https") {
        return None;
    }
    let host = u.host_str()?.to_ascii_lowercase();
    let host = host.strip_prefix("www.").or_else(|| host.strip_prefix("m.")).or_else(|| host.strip_prefix("mobile.")).unwrap_or(&host).to_string();
    let parts: Vec<&str> = u.path().split('/').filter(|p| !p.is_empty()).collect();
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    match host.as_str() {
        "x.com" | "twitter.com" => (parts.len() >= 3 && parts[1] == "status" && digits(parts[2])).then_some(Site::X),
        "tiktok.com" => (parts.windows(2).any(|w| w[0] == "video" && digits(w[1])) || (parts.len() >= 2 && parts[0] == "t")).then_some(Site::TikTok),
        // The app's Share links: a code that redirects to the video.
        "vm.tiktok.com" | "vt.tiktok.com" => (!parts.is_empty()).then_some(Site::TikTok),
        "facebook.com" | "web.facebook.com" => {
            let one = parts.windows(2).any(|w| matches!(w[0], "videos" | "reel") && digits(w[1]))
                || (parts.first() == Some(&"watch") && u.query_pairs().any(|(k, v)| k == "v" && digits(&v)))
                || (parts.first() == Some(&"video.php") && u.query_pairs().any(|(k, v)| k == "v" && digits(&v)))
                // Share links (the app's Share / Copy link): /share/r/<code>
                // for a reel, /share/v/<code> for a video; they redirect.
                || (parts.len() >= 3 && parts[0] == "share" && matches!(parts[1], "r" | "v"))
                || facebook_only_here(url);
            one.then_some(Site::Facebook)
        }
        "fb.watch" => (!parts.is_empty()).then_some(Site::Facebook),
        _ => None,
    }
}

/// Whether the app's readers may run: not when Settings put yt-dlp first
/// for videos, not for the sound alone (yt-dlp makes the MP3).
pub fn allowed(quality_pref: &str) -> bool {
    !crate::engine::wants_audio_only(quality_pref)
        && crate::model::ui_pref_str("social_engine", "auto") != "ytdlp"
        && std::env::var("DOWNLOAD_CRAFT_NO_OWN_SOCIAL").is_err()
}

/// "1080p" (or "1080p60", "720") as a height; 0 = the best there is.
fn wanted_height(pref: &str) -> u32 {
    let p = pref.trim().to_ascii_lowercase();
    let digits: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
    digits.parse().unwrap_or(0)
}

/// The best of `heights` for the wish: the highest at or under it, else
/// the lowest there is; the highest when nothing was asked.
fn pick_height(heights: &[u32], want: u32) -> Option<usize> {
    if heights.is_empty() {
        return None;
    }
    let idx: Vec<usize> = (0..heights.len()).collect();
    if want == 0 {
        return idx.into_iter().max_by_key(|i| heights[*i]);
    }
    idx.iter().copied().filter(|i| heights[*i] <= want).max_by_key(|i| heights[*i]).or_else(|| idx.into_iter().min_by_key(|i| heights[*i]))
}

/// The heights a post comes in, best first, each once.
fn ladder(heights: &[u32]) -> Vec<u32> {
    let mut v: Vec<u32> = heights.iter().copied().filter(|h| *h > 0).collect();
    v.sort_by(|a, b| b.cmp(a));
    v.dedup();
    v
}

fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder().user_agent(UA).timeout(std::time::Duration::from_secs(25)).build()?)
}

/// Read the post at `url` (`cookie`: the browser's cookies for the site,
/// for posts only its visitors see).
pub async fn read(url: &str, quality_pref: &str, cookie: &str) -> Result<Found> {
    let site = site_of(url).ok_or_else(|| anyhow!("not a post the app reads itself"))?;
    let want = wanted_height(quality_pref);
    match site {
        Site::X => read_x(url, want).await,
        Site::TikTok => read_tiktok(url, want).await,
        Site::Facebook => {
            let f = read_facebook(url, want, cookie).await?;
            if !f.photos.is_empty() {
                note_photo_post(url, f.song.is_some(), &f.thumb);
            }
            Ok(f)
        }
    }
}

// ---------------------------------------------------------------- X ----

/// The token embedded tweets send: the id / 10^15 × π in base 36, without
/// its zeros and point (the API wants one; it has not checked its value).
fn x_token(id: &str) -> String {
    let n = id.parse::<f64>().unwrap_or(0.0) / 1e15 * std::f64::consts::PI;
    let digits = b"0123456789abcdefghijklmnopqrstuvwxyz";
    let mut int = n.trunc() as u64;
    let mut frac = n.fract();
    let mut s = Vec::new();
    loop {
        s.push(digits[(int % 36) as usize]);
        int /= 36;
        if int == 0 {
            break;
        }
    }
    s.reverse();
    for _ in 0..11 {
        frac *= 36.0;
        let d = frac.trunc() as usize;
        s.push(digits[d.min(35)]);
        frac -= d as f64;
    }
    String::from_utf8(s).unwrap_or_default().replace('0', "")
}

async fn read_x(url: &str, want: u32) -> Result<Found> {
    let u = url::Url::parse(url)?;
    let id = u.path_segments().and_then(|mut s| s.nth(2)).unwrap_or("").to_string();
    let c = client()?;
    let r = c
        .get("https://cdn.syndication.twimg.com/tweet-result")
        .query(&[("id", id.as_str()), ("lang", "en"), ("token", &x_token(&id))])
        .send()
        .await?;
    if !r.status().is_success() {
        return Err(anyhow!("X answered HTTP {}", r.status().as_u16()));
    }
    let v: Value = r.json().await.map_err(|_| anyhow!("X did not answer with the post (it may be private, removed or for adults only)"))?;
    if v.get("__typename").and_then(|t| t.as_str()) == Some("TweetTombstone") || v.as_object().is_some_and(|o| o.is_empty()) {
        return Err(anyhow!("X does not show this post without signing in"));
    }
    // ".../status/<id>/video/2": that one of the post's pictures and videos.
    let nth = u
        .path_segments()
        .and_then(|s| {
            let s: Vec<&str> = s.collect();
            s.windows(2).find(|w| w[0] == "video").and_then(|w| w[1].parse::<usize>().ok())
        })
        .unwrap_or(0);
    let (v, video) = x_video(&v, nth).ok_or_else(|| anyhow!("this post has no video"))?;
    let variants: Vec<(String, u32)> = video
        .pointer("/video_info/variants")
        .and_then(|a| a.as_array())
        .into_iter()
        .flatten()
        .filter(|x| x.get("content_type").and_then(|t| t.as_str()) == Some("video/mp4"))
        .filter_map(|x| {
            let link = x.get("url")?.as_str()?.to_string();
            Some((link.clone(), x_height(&link)))
        })
        .collect();
    let heights: Vec<u32> = variants.iter().map(|v| v.1).collect();
    let i = pick_height(&heights, want).ok_or_else(|| anyhow!("this post's video has no MP4"))?;
    let user = v.pointer("/user/screen_name").and_then(|s| s.as_str()).unwrap_or("");
    let text = v.get("text").and_then(|t| t.as_str()).unwrap_or("");
    Ok(Found {
        title: post_title(text, user, "X video"),
        video: variants[i].0.clone(),
        audio: None,
        height: variants[i].1,
        heights: ladder(&heights),
        size: None,
        referer: "https://x.com/".into(),
        cookie: String::new(),
        // The video's poster.
        thumb: video.get("media_url_https").and_then(|s| s.as_str()).unwrap_or("").to_string(),
        photos: Vec::new(),
        song: None,
    })
}

/// The post's video (its `nth` picture or video when that is one, else its
/// first), or the video of the post it quotes; with the post it is in.
fn x_video(post: &Value, nth: usize) -> Option<(&Value, &Value)> {
    let is_video = |m: &&Value| matches!(m.get("type").and_then(|t| t.as_str()), Some("video") | Some("animated_gif"));
    [Some(post), post.get("quoted_tweet")].into_iter().flatten().find_map(|p| {
        let media = p.get("mediaDetails")?.as_array()?;
        let video = nth.checked_sub(1).and_then(|i| media.get(i)).filter(is_video).or_else(|| media.iter().find(is_video))?;
        Some((p, video))
    })
}

/// ".../vid/720x900/..." → 900 (the taller side, as players name it).
fn x_height(link: &str) -> u32 {
    link.split('/')
        .find_map(|p| {
            let (w, h) = p.split_once('x')?;
            let (w, h) = (w.parse::<u32>().ok()?, h.parse::<u32>().ok()?);
            Some(w.min(h))
        })
        .unwrap_or(0)
}

/// A title from a post's text: its first line without links, else who
/// posted it, else `fallback`.
pub(crate) fn post_title(text: &str, user: &str, fallback: &str) -> String {
    let line: String = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .collect::<Vec<_>>()
        .join(" ");
    let line: String = line.chars().take(100).collect();
    if !line.trim().is_empty() {
        line.trim().to_string()
    } else if !user.is_empty() {
        format!("{fallback} by {user}")
    } else {
        fallback.to_string()
    }
}

// ----------------------------------------------------------- TikTok ----

/// The `class` of the element with `id` (the challenge page keeps its data
/// there).
fn class_of(html: &str, id: &str) -> Option<String> {
    let at = html.find(&format!("id=\"{id}\""))?;
    let rest = &html[at..];
    let end = rest.find('>')?;
    let tag = &rest[..end];
    let c = tag.find("class=\"")? + 7;
    let len = tag[c..].find('"')?;
    Some(tag[c..c + len].to_string())
}

/// TikTok's "Please wait" check: find the number whose SHA-256 (after the
/// given prefix) is the expected digest; the answer goes back as a cookie.
fn solve_tiktok_check(html: &str) -> Option<Vec<(String, String)>> {
    use sha2::{Digest, Sha256};
    use crate::model::{base64_decode, base64_encode};
    let cs = class_of(html, "cs")?;
    let padded = format!("{cs}{}", "=".repeat((4 - cs.len() % 4) % 4));
    let mut data: Value = serde_json::from_slice(&base64_decode(&padded)?).ok()?;
    let want = base64_decode(data.pointer("/v/c")?.as_str()?)?;
    let prefix = base64_decode(data.pointer("/v/a")?.as_str()?)?;
    let base = Sha256::new_with_prefix(&prefix);
    let n = (0..=1_000_000u32).find(|i| base.clone().chain_update(i.to_string().as_bytes()).finalize().as_slice() == want.as_slice())?;
    data["d"] = Value::String(base64_encode(n.to_string().as_bytes()));
    let mut out = vec![(class_of(html, "wci")?, base64_encode(serde_json::to_string(&data).ok()?.as_bytes()))];
    if let (Some(k), Some(v)) = (class_of(html, "rci"), class_of(html, "rs")) {
        if !k.is_empty() && !v.is_empty() {
            out.push((k, v));
        }
    }
    Some(out)
}

fn tiktok_data(html: &str) -> Option<Value> {
    let tag = "id=\"__UNIVERSAL_DATA_FOR_REHYDRATION__\"";
    let at = html.find(tag)?;
    let start = at + html[at..].find('>')? + 1;
    let end = start + html[start..].find("</script>")?;
    serde_json::from_str(&html[start..end]).ok()
}

async fn read_tiktok(url: &str, want: u32) -> Result<Found> {
    let c = client()?;
    let page = |link: &str, cookie: Option<String>| {
        let mut req = c.get(link).header("Accept-Language", "en-US,en;q=0.9").header("Accept", "text/html,application/xhtml+xml");
        if let Some(ck) = cookie {
            req = req.header(reqwest::header::COOKIE, ck);
        }
        req.send()
    };
    // The cookies the page sets: TikTok's video servers want them.
    let mut jar: Vec<(String, String)> = Vec::new();
    let keep = |r: &reqwest::Response, jar: &mut Vec<(String, String)>| {
        for v in r.headers().get_all(reqwest::header::SET_COOKIE) {
            let Some((k, v)) = v.to_str().ok().and_then(|s| s.split(';').next()).and_then(|kv| kv.split_once('=')) else { continue };
            jar.retain(|(n, _)| n != k);
            jar.push((k.trim().to_string(), v.trim().to_string()));
        }
    };
    let r = page(url, None).await?;
    // A short link names the video only where it lands.
    let landed = r.url().clone();
    if !landed.path().contains("/video/") && !landed.path().starts_with("/login") {
        return Err(anyhow!("not a video link (it leads to {})", landed.path()));
    }
    if r.url().path().starts_with("/login") {
        return Err(anyhow!("TikTok wants a sign-in for this video"));
    }
    keep(&r, &mut jar);
    let mut html = r.text().await?;
    let mut data = tiktok_data(&html);
    if data.is_none() {
        let answer = solve_tiktok_check(&html).ok_or_else(|| anyhow!("TikTok's check could not be answered"))?;
        for (k, v) in &answer {
            jar.retain(|(n, _)| n != k);
            jar.push((k.clone(), v.clone()));
        }
        let cookie = jar.iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ");
        let r = page(landed.as_str(), Some(cookie)).await?;
        keep(&r, &mut jar);
        html = r.text().await?;
        data = tiktok_data(&html);
    }
    let data = data.ok_or_else(|| anyhow!("TikTok did not send the video's details"))?;
    let detail = data.pointer("/__DEFAULT_SCOPE__/webapp.video-detail").ok_or_else(|| anyhow!("TikTok did not send the video's details"))?;
    let item = detail.pointer("/itemInfo/itemStruct").ok_or_else(|| {
        let code = detail.get("statusCode").and_then(|s| s.as_i64()).unwrap_or(0);
        anyhow!("TikTok does not show this video (status {code}: private, removed or for signed-in viewers)")
    })?;
    let video = item.get("video").ok_or_else(|| anyhow!("this post has no video"))?;
    // Every quality: (link, height, H.264?, size). H.264 plays everywhere;
    // H.265 ("bytevc1") is taken only when there is nothing else.
    let mut q: Vec<(String, u32, bool, u64)> = video
        .get("bitrateInfo")
        .and_then(|b| b.as_array())
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let play = b.get("PlayAddr")?;
            // The www.tiktok.com link plays without cookies; the CDN's
            // (v16-…, v19-…) only with the page's.
            let links: Vec<&str> = play.get("UrlList")?.as_array()?.iter().filter_map(|u| u.as_str()).filter(|u| u.starts_with("https://")).collect();
            let link = links.iter().find(|u| u.starts_with("https://www.tiktok.com/")).or(links.first())?.to_string();
            let w = play.get("Width").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let h = play.get("Height").and_then(|x| x.as_u64()).unwrap_or(0) as u32;
            let codec = b.get("CodecType").and_then(|c| c.as_str()).unwrap_or("h264").to_ascii_lowercase();
            let size = play.get("DataSize").and_then(|s| s.as_u64().or_else(|| s.as_str()?.parse().ok())).unwrap_or(0);
            let height = if w > 0 && h > 0 { w.min(h) } else { w.max(h) };
            Some((link, height, codec.contains("264"), size))
        })
        .collect();
    if q.iter().any(|x| x.2) {
        q.retain(|x| x.2);
    }
    let all = ladder(&q.iter().map(|x| x.1).collect::<Vec<_>>());
    let (link, height, size) = if q.is_empty() {
        let l = video.get("playAddr").and_then(|p| p.as_str()).filter(|p| p.starts_with("http")).ok_or_else(|| anyhow!("this video has no link"))?;
        (l.to_string(), video.get("height").and_then(|h| h.as_u64()).unwrap_or(0) as u32, 0)
    } else {
        let heights: Vec<u32> = q.iter().map(|x| x.1).collect();
        let best = pick_height(&heights, want).unwrap_or(0);
        // Of the qualities at that height, the biggest file (the best bitrate).
        let h = q[best].1;
        let x = q.iter().filter(|x| x.1 == h).max_by_key(|x| x.3).unwrap_or(&q[best]);
        (x.0.clone(), x.1, x.3)
    };
    let thumb = ["cover", "originCover", "dynamicCover"]
        .iter()
        .filter_map(|k| video.get(*k)?.as_str())
        .find(|u| u.starts_with("https://"))
        .unwrap_or("")
        .to_string();
    let user = item.pointer("/author/uniqueId").and_then(|s| s.as_str()).unwrap_or("");
    let desc = item.get("desc").and_then(|s| s.as_str()).unwrap_or("");
    let cookie = if link.starts_with("https://www.tiktok.com/") {
        String::new()
    } else {
        jar.iter().filter(|(k, _)| !k.starts_with("_waf")).map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join("; ")
    };
    Ok(Found { title: post_title(desc, user, "TikTok video"), video: link, audio: None, height, heights: all, size: (size > 0).then_some(size), referer: "https://www.tiktok.com/".into(), cookie, thumb, photos: Vec::new(), song: None })
}

// --------------------------------------------------------- Facebook ----

/// `&amp;` and the like in a page's title.
fn html_unescape(s: &str) -> String {
    // Numbered characters first (&#x9ac; &#2476;): Facebook writes every
    // non-Latin letter that way.
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find("&#") {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 2..];
        let end = tail.find(';').filter(|e| *e <= 8);
        let ch = end.and_then(|e| {
            let n = &tail[..e];
            let code = if let Some(h) = n.strip_prefix('x').or_else(|| n.strip_prefix('X')) { u32::from_str_radix(h, 16).ok() } else { n.parse().ok() };
            code.and_then(char::from_u32)
        });
        match (ch, end) {
            (Some(c), Some(e)) => {
                out.push(c);
                rest = &tail[e + 1..];
            }
            _ => {
                out.push_str("&#");
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// The first `"key":"value"` string in a page's JSON, unescaped.
fn json_str(html: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\":\"");
    let mut from = 0;
    while let Some(at) = html[from..].find(&pat) {
        let start = from + at + pat.len();
        let bytes = html.as_bytes();
        let mut i = start;
        while i < bytes.len() {
            match bytes[i] {
                b'\\' => i += 2,
                b'"' => break,
                _ => i += 1,
            }
        }
        if i >= bytes.len() {
            return None;
        }
        if let Ok(s) = serde_json::from_str::<String>(&format!("\"{}\"", &html[start..i])) {
            if !s.is_empty() {
                return Some(s);
            }
        }
        from = i;
    }
    None
}

/// The DASH list's qualities: (link, height, bandwidth, is the sound,
/// H.264).
fn dash_reps(xml: &str) -> Vec<(String, u32, u64, bool, bool)> {
    let attr = |tag: &str, name: &str| -> Option<String> {
        // The space keeps "width" out of "bandwidth".
        let p = format!(" {name}=\"");
        let at = tag.find(&p)? + p.len();
        let len = tag[at..].find('"')?;
        Some(tag[at..at + len].to_string())
    };
    xml.split("<Representation")
        .skip(1)
        .filter_map(|piece| {
            let head = &piece[..piece.find('>').unwrap_or(piece.len())];
            let body = &piece[..piece.find("</Representation>").unwrap_or(piece.len())];
            let s = body.find("<BaseURL>")? + 9;
            let link = body[s..s + body[s..].find("</BaseURL>")?].replace("&amp;", "&");
            if !link.starts_with("https://") {
                return None;
            }
            let mime = attr(head, "mimeType").unwrap_or_default();
            Some((
                link,
                // A reel stands upright (1080 x 1920): its shorter side is
                // the quality, as for every other video.
                {
                    let side = |n: &str| attr(head, n).and_then(|h| h.parse::<u32>().ok()).filter(|n| *n > 0);
                    side("height").map(|h| h.min(side("width").unwrap_or(h))).unwrap_or(0)
                },
                attr(head, "bandwidth").and_then(|b| b.parse().ok()).unwrap_or(0),
                mime.starts_with("audio"),
                attr(head, "codecs").is_some_and(|c| c.starts_with("avc")),
            ))
        })
        .collect()
}

/// A `<meta property="NAME" content="...">` value, entities undone.
fn meta_content(html: &str, name: &str) -> String {
    let key = format!("property=\"{name}\"");
    let Some(at) = html.find(&key) else { return String::new() };
    let tag_start = html[..at].rfind('<').unwrap_or(at);
    let tag_end = html[at..].find('>').map(|e| at + e).unwrap_or(html.len());
    let tag = &html[tag_start..tag_end];
    let Some(c) = tag.find("content=\"") else { return String::new() };
    let rest = &tag[c + 9..];
    let v = &rest[..rest.find('"').unwrap_or(rest.len())];
    v.replace("&amp;", "&")
}

/// The post's own page, from the sign-in page a share link was sent to: that
/// one names the post, and a public post's own page opens for everybody.
fn post_behind_login(landed: &str) -> Option<String> {
    let u = url::Url::parse(landed).ok()?;
    let next = u.query_pairs().find(|(k, _)| k == "next")?.1.into_owned();
    let next = url::Url::parse(&next).ok()?;
    let get = |key: &str| next.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned()).filter(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_alphanumeric()));
    Some(format!("https://www.facebook.com/{}/posts/{}", get("id")?, get("story_fbid")?))
}

/// The post a Facebook page is about (never one of the others it lists).
fn facebook_story(html: &str) -> Option<Value> {
    fn find(v: &mut Value) -> Option<Value> {
        match v {
            Value::Object(o) => {
                if let Some(n) = o.get_mut("node_v2").filter(|n| n.get("post_id").is_some()) {
                    return Some(n.take());
                }
                o.values_mut().find_map(find)
            }
            Value::Array(a) => a.iter_mut().find_map(find),
            _ => None,
        }
    }
    html.split("<script type=\"application/json\"").skip(1).find_map(|s| {
        let s = &s[s.find('>')? + 1..];
        let s = &s[..s.find("</script>")?];
        if !s.contains("\"node_v2\"") {
            return None;
        }
        find(&mut serde_json::from_str(s).ok()?)
    })
}

/// A post's pictures (each once, in order), and the song played with them.
fn photos_and_song(story: &Value) -> (Vec<String>, Option<String>) {
    fn song(v: &Value) -> Option<String> {
        match v {
            Value::Object(o) => o
                .get("story_media_metadata")
                .and_then(|m| m.get("audio_url")?.as_str())
                .filter(|u| u.starts_with("https://"))
                .map(str::to_string)
                .or_else(|| o.values().find_map(song)),
            Value::Array(a) => a.iter().find_map(song),
            _ => None,
        }
    }
    let mut photos: Vec<String> = Vec::new();
    for a in story.get("attachments").and_then(Value::as_array).into_iter().flatten() {
        let Some(a) = a.pointer("/styles/attachment") else { continue };
        let more = a.pointer("/all_subattachments/nodes").and_then(Value::as_array).into_iter().flatten().filter_map(|n| n.get("media"));
        for m in a.get("media").into_iter().chain(more) {
            if m.get("__typename").and_then(Value::as_str).is_some_and(|t| t != "Photo") {
                continue;
            }
            let link = ["viewer_image", "photo_image", "image"].iter().find_map(|k| m.get(*k)?.get("uri")?.as_str()).filter(|u| u.starts_with("https://"));
            if let Some(l) = link.filter(|l| !photos.iter().any(|p| p == l)) {
                photos.push(l.to_string());
            }
        }
    }
    (photos, song(story))
}

/// "984500808_122123848161543301_139515232897353291_n.jpg": one picture has
/// this name at every size.
fn picture_name(link: &str) -> &str {
    link.split('?').next().unwrap_or("").rsplit('/').next().unwrap_or("")
}

async fn read_facebook(url: &str, want: u32, cookie: &str) -> Result<Found> {
    let first = match read_facebook_page(url, want, cookie, "").await {
        Err(e) => match e.downcast_ref::<SignIn>().and_then(|s| post_behind_login(&s.0)).filter(|p| p != url) {
            Some(page) => read_facebook_page(&page, want, cookie, "").await.map_err(|_| e),
            None => Err(e),
        },
        ok => ok,
    };
    let Err(e) = first else { return first };
    let story = e.downcast_ref::<SignIn>().map(|s| story_behind_login(&s.0) || story_card(url).is_some());
    // Only for signed-in people: read as the owner of this browser, who is
    // one. (`cookie` was already one of theirs? Then it is no use again.)
    let Some(story) = story.filter(|_| !signed_in(cookie)) else { return Err(e) };
    match browser_session().await {
        Some((cookie, ua)) => read_facebook_page(url, want, &cookie, &ua).await,
        None if story => Err(OnlySignedIn(if cfg!(target_os = "android") {
            "Facebook shows stories only to people who are signed in. Open Browser in this app, sign in to facebook.com once, then try again."
        } else {
            "Facebook shows stories only to people who are signed in. Sign in to facebook.com in your browser (with the Download Craft extension in it), leave it open, then try again."
        })
        .into()),
        None => Err(e),
    }
}

/// These cookies are of somebody signed in to Facebook.
fn signed_in(cookie: &str) -> bool {
    cookie.split(';').any(|c| c.trim().strip_prefix("c_user=").is_some_and(|v| !v.is_empty()))
}

/// The user's own sign-in to Facebook: the app's Browser on a phone, the
/// browser with the extension on a computer. Used for facebook.com only and
/// kept nowhere.
async fn browser_session() -> Option<(String, String)> {
    const HOME: &str = "https://www.facebook.com/";
    #[cfg(target_os = "android")]
    let found = Some((crate::android::cookies_for(HOME), String::new()));
    #[cfg(not(target_os = "android"))]
    let found = crate::grabber::browser_cookies(HOME).await;
    found.filter(|f| signed_in(&f.0))
}

/// A story nobody signed in can be found for (or one that is over): no other
/// way to get it, so this is what the row says.
#[derive(Debug)]
pub struct OnlySignedIn(&'static str);

impl OnlySignedIn {
    /// The same for a small sheet, two lines on a phone.
    pub fn short(&self) -> &'static str {
        if self.0.contains("is over") {
            "This story is over, or it is not shown to your account"
        } else {
            "Stories need a Facebook sign-in: open the browser, sign in once, share again"
        }
    }
}

impl std::fmt::Display for OnlySignedIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for OnlySignedIn {}

/// The sign-in page came in place of a story.
fn story_behind_login(landed: &str) -> bool {
    url::Url::parse(landed).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "next").map(|(_, v)| v.into_owned())).is_some_and(|n| story_card(&n).is_some())
}

/// What a story's page holds of the card `card`: its video (Facebook makes
/// one of a photo with music), or its photo.
fn story_media(html: &str, card: &str, want: u32) -> Option<Found> {
    fn node<'a>(v: &'a Value, card: &str) -> Option<&'a Value> {
        match v {
            Value::Object(o) => {
                if o.get("id").and_then(Value::as_str) == Some(card) && v.pointer("/attachments/0/media").is_some_and(|m| m.as_object().is_some_and(|m| m.len() > 4)) {
                    return Some(v);
                }
                o.values().find_map(|v| node(v, card))
            }
            Value::Array(a) => a.iter().find_map(|v| node(v, card)),
            _ => None,
        }
    }
    fn name_of(v: &Value, id: &str) -> Option<String> {
        match v {
            Value::Object(o) => {
                if o.get("id").and_then(Value::as_str) == Some(id) {
                    if let Some(n) = o.get("name").and_then(Value::as_str).filter(|n| !n.trim().is_empty()) {
                        return Some(n.trim().to_string());
                    }
                }
                o.values().find_map(|v| name_of(v, id))
            }
            Value::Array(a) => a.iter().find_map(|v| name_of(v, id)),
            _ => None,
        }
    }
    fn texts<'a>(v: &'a Value, key: &str, out: &mut Vec<&'a str>) {
        match v {
            Value::Object(o) => {
                for (k, x) in o {
                    match x.as_str() {
                        Some(t) if k == key => out.push(t),
                        _ => texts(x, key, out),
                    }
                }
            }
            Value::Array(a) => a.iter().for_each(|x| texts(x, key, out)),
            _ => {}
        }
    }
    let blocks: Vec<Value> = html
        .split("<script type=\"application/json\"")
        .skip(1)
        .filter_map(|s| {
            let s = &s[s.find('>')? + 1..];
            let s = &s[..s.find("</script>")?];
            s.contains(card).then(|| serde_json::from_str(s).ok())?
        })
        .collect();
    let story = blocks.iter().find_map(|b| node(b, card))?;
    let media = story.pointer("/attachments/0/media")?;
    let who = story.pointer("/actors/0/id").and_then(Value::as_str).and_then(|id| blocks.iter().find_map(|b| name_of(b, id)));
    let title = who.map(|w| format!("{w}'s story")).unwrap_or_else(|| "Facebook story".to_string());
    let link = |at: &str| media.pointer(at).and_then(Value::as_str).filter(|u| u.starts_with("https://")).map(str::to_string);
    let thumb = link("/image/uri").or_else(|| link("/previewImage/uri")).or_else(|| link("/preferred_thumbnail/image/uri")).unwrap_or_default();
    let mut found = Found { title, video: String::new(), audio: None, height: 0, heights: Vec::new(), size: None, referer: "https://www.facebook.com/".into(), cookie: String::new(), thumb: thumb.clone(), photos: Vec::new(), song: None };
    if media.get("__typename").and_then(Value::as_str) == Some("Video") {
        let mut lists = Vec::new();
        texts(media, "manifest_xml", &mut lists);
        texts(media, "dash_manifest_xml_string", &mut lists);
        if let Some((video, audio, height, heights)) = lists.iter().find_map(|x| best_of_dash(x, want)) {
            return Some(Found { video, audio: Some(audio), height, heights, ..found });
        }
        // Whole files with their sound: the best one named.
        let mut hd = None;
        let mut sd = None;
        for f in media.pointer("/videoDeliveryResponseFragment/videoDeliveryResponseResult/progressive_urls").and_then(Value::as_array).into_iter().flatten() {
            let Some(u) = f.get("progressive_url").and_then(Value::as_str) else { continue };
            *(if f.pointer("/metadata/quality").and_then(Value::as_str) == Some("HD") { &mut hd } else { &mut sd }) = Some(u.to_string());
        }
        let sd = sd.or_else(|| link("/browser_native_sd_url")).or_else(|| link("/playable_url"));
        let hd = hd.or_else(|| link("/browser_native_hd_url")).or_else(|| link("/playable_url_quality_hd"));
        found.heights = [hd.as_ref().map(|_| 720), sd.as_ref().map(|_| 360)].into_iter().flatten().collect();
        (found.video, found.height) = match (hd, sd) {
            (Some(_), Some(s)) if want > 0 && want < 720 => (s, 360),
            (Some(h), _) => (h, 720),
            (None, s) => (s?, 360),
        };
        return Some(found);
    }
    if thumb.is_empty() {
        return None;
    }
    found.photos.push(thumb);
    let mut songs = Vec::new();
    for key in ["audio_url", "progressive_download_url", "audio_playable_url"] {
        texts(story, key, &mut songs);
    }
    found.song = songs.into_iter().find(|u| u.starts_with("https://")).map(str::to_string);
    Some(found)
}

/// The picture at the wanted height and the best sound of a DASH list:
/// (picture, sound, height, all heights).
fn best_of_dash(xml: &str, want: u32) -> Option<(String, String, u32, Vec<u32>)> {
    let reps = dash_reps(xml);
    let mut videos: Vec<&(String, u32, u64, bool, bool)> = reps.iter().filter(|r| !r.3 && r.1 > 0).collect();
    // A phone joins with Android's own MediaMuxer, which takes no AV1
    // in MP4 before Android 14 (Facebook's reels are often AV1 only):
    // H.264 only there, else the file with sound below.
    if cfg!(target_os = "android") || std::env::var("DC_H264_ONLY").is_ok() {
        videos.retain(|r| r.4);
    }
    let audio = reps.iter().filter(|r| r.3).max_by_key(|r| r.2)?;
    let heights: Vec<u32> = videos.iter().map(|r| r.1).collect();
    let i = pick_height(&heights, want)?;
    let h = videos[i].1;
    // H.264 plays everywhere (Windows' own player needs an add-on
    // for VP9): it wins at the same height.
    let v = videos.iter().filter(|r| r.1 == h).max_by_key(|r| (r.4, r.2)).unwrap_or(&videos[i]);
    Some((v.0.clone(), audio.0.clone(), h, ladder(&heights)))
}

/// Facebook sent us to its sign-in page (its address).
#[derive(Debug)]
struct SignIn(String);

impl std::fmt::Display for SignIn {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Facebook wants a sign-in for this post")
    }
}

impl std::error::Error for SignIn {}

async fn read_facebook_page(url: &str, want: u32, cookie: &str, ua: &str) -> Result<Found> {
    let c = client()?;
    let mut req = c
        .get(url)
        .header("Accept", "text/html,application/xhtml+xml")
        .header("Accept-Language", "en-US,en;q=0.9")
        .header("Sec-Fetch-Mode", "navigate")
        .header("Sec-Fetch-Dest", "document");
    if !cookie.trim().is_empty() {
        req = req.header(reqwest::header::COOKIE, cookie.trim());
    }
    // A sign-in belongs to the browser it was made in.
    if !ua.is_empty() {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    let r = req.send().await?;
    let landed = r.url().to_string();
    if landed.contains("/login") || landed.contains("checkpoint") {
        return Err(SignIn(landed).into());
    }
    let html = r.text().await?;
    if let Some(card) = story_card(&landed) {
        return story_media(&html, &card, want).ok_or_else(|| {
            if signed_in(cookie) {
                OnlySignedIn("this story is over (they last a day), or it is not shown to your account").into()
            } else {
                SignIn(landed.clone()).into()
            }
        });
    }
    let thumb = meta_content(&html, "og:image");
    // A share link names the video only where it lands.
    let id = url::Url::parse(&landed).ok().and_then(|u| {
        u.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.into_owned()).or_else(|| {
            let segs: Vec<String> = u.path_segments()?.map(str::to_string).collect();
            segs.windows(2).find(|w| matches!(w[0].as_str(), "videos" | "reel")).map(|w| w[1].clone())
        })
    });
    // The page lists several videos (suggestions): use the part of it that
    // describes this one when its id is known.
    let scope = id
        .as_deref()
        .and_then(|id| html.find(&format!("\"videoId\":\"{id}\"")).or_else(|| html.find(&format!("\"video_id\":\"{id}\""))))
        // On character edges: a Bangla (any non-Latin) page cut mid-letter
        // panicked the whole download (as YouTube's title did once).
        .map(|at| {
            let mut a = at.saturating_sub(60_000);
            while !html.is_char_boundary(a) {
                a -= 1;
            }
            let mut b = (at + 60_000).min(html.len());
            while !html.is_char_boundary(b) {
                b += 1;
            }
            &html[a..b]
        })
        .unwrap_or(&html);
    let title = html
        .find("<title>")
        .and_then(|a| html[a + 7..].find("</title>").map(|b| html[a + 7..a + 7 + b].to_string()))
        .map(|t| html_unescape(&t))
        .map(|t| t.trim_end_matches(" | Facebook").trim().to_string())
        .filter(|t| !t.is_empty() && t != "Facebook")
        // A reel's page title is just "Facebook": its caption, else its
        // og:title without the "943K views · 24K reactions | " front.
        .or_else(|| Some(html_unescape(&meta_content(&html, "og:description"))).map(|t| t.split('\n').next().unwrap_or("").trim().to_string()).filter(|t| !t.is_empty()))
        .or_else(|| {
            let t = html_unescape(&meta_content(&html, "og:title"));
            let t = t.rsplit(" | ").next().unwrap_or("").trim().to_string();
            (!t.is_empty() && t != "Facebook").then_some(t)
        })
        .unwrap_or_else(|| "Facebook video".to_string());
    let title: String = title.chars().take(120).collect();
    // A post: only what is its own counts, the page lists others under it.
    if is_facebook_post(&landed) || (id.is_none() && facebook_only_here(url)) {
        let story = facebook_story(&html).ok_or_else(|| anyhow!("this Facebook post does not show what is in it"))?;
        let (mut photos, song) = photos_and_song(&story);
        if !photos.is_empty() {
            // The picture named for link previews is often the bigger one.
            let shown = html_unescape(&thumb);
            if photos.len() == 1 && picture_name(&photos[0]) == picture_name(&shown) && story.pointer("/attachments/0/styles/attachment/media/viewer_image/uri").is_none() {
                photos[0] = shown;
            }
            let title = if title == "Facebook video" { "Facebook photo".to_string() } else { title };
            let thumb = photos[0].clone();
            return Ok(Found { title, video: String::new(), audio: None, height: 0, heights: Vec::new(), size: None, referer: "https://www.facebook.com/".into(), cookie: String::new(), thumb, photos, song });
        }
        let video = story.pointer("/attachments/0/styles/attachment/media").filter(|m| m.get("__typename").and_then(Value::as_str) == Some("Video"));
        let id = video.and_then(|m| m.get("id")?.as_str()).ok_or_else(|| anyhow!("this Facebook post has no picture or video of its own"))?;
        // Its video has a page of its own, read as any other.
        let page = format!("https://www.facebook.com/watch/?v={id}");
        return Box::pin(read_facebook_page(&page, want, cookie, ua)).await;
    }
    // The DASH list: the picture at the wanted height and the best sound.
    if let Some(xml) = json_str(scope, "dash_manifest_xml_string").or_else(|| json_str(&html, "dash_manifest_xml_string")) {
        if let Some((video, audio, height, heights)) = best_of_dash(&xml, want) {
            return Ok(Found { title, video, audio: Some(audio), height, heights, size: None, referer: "https://www.facebook.com/".into(), cookie: String::new(), thumb: thumb.clone(), photos: Vec::new(), song: None });
        }
    }
    // The file with sound: HD, else SD.
    // Near this video's id first (a page lists suggestions too), else
    // anywhere in the page (a reel's links sit far from its id).
    let find = |key: &str| json_str(scope, key).or_else(|| json_str(&html, key));
    let hd = find("browser_native_hd_url").or_else(|| find("playable_url_quality_hd"));
    let sd = find("browser_native_sd_url").or_else(|| find("playable_url"));
    let all: Vec<u32> = [hd.as_ref().map(|_| 720), sd.as_ref().map(|_| 360)].into_iter().flatten().collect();
    let (link, height) = match (hd, sd) {
        (Some(_), Some(s)) if want > 0 && want < 720 => (s, 360),
        (Some(h), _) => (h, 720),
        (None, Some(s)) => (s, 360),
        (None, None) => return Err(anyhow!("Facebook did not show this video (private, or for signed-in viewers)")),
    };
    Ok(Found { title, video: link, audio: None, height, heights: all, size: None, referer: "https://www.facebook.com/".into(), cookie: String::new(), thumb: thumb.clone(), photos: Vec::new(), song: None })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_storys_video_or_photo_is_found_by_its_card() {
        let link = "https://www.facebook.com/stories/12/QUJD/?view_single=1";
        assert_eq!(story_card(link).as_deref(), Some("QUJD"));
        assert_eq!(story_card("https://www.facebook.com/stories/12/QUI%3D/").as_deref(), Some("QUI="));
        assert_eq!(story_card("https://www.facebook.com/stories/"), None);
        assert!(story_behind_login("https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fstories%2F12%2FQUJD%2F"));
        assert!(!story_behind_login("https://www.facebook.com/login.php?next=https%3A%2F%2Fwww.facebook.com%2Fx"));
        for l in [link, "https://www.facebook.com/share/1AbCdEfGhi/"] {
            assert_eq!(site_of(l), Some(Site::Facebook));
        }
        assert_eq!(site_of("https://www.facebook.com/share/"), None);
        assert!(signed_in("datr=1; c_user=5; xs=2") && !signed_in("datr=1; c_user="));
        let page = |media: &str| format!(r#"<script type="application/json" data-x>{{"o":{{"id":"7","name":"Ana"}},"b":[{{"id":"QUJD","story_card_info":{{}}}},
            {{"id":"ZZZ","attachments":[{{"media":{{"__typename":"Photo","a":1,"b":1,"c":1,"image":{{"uri":"https://a/other.jpg"}}}}}}]}},
            {{"id":"QUJD","actors":[{{"id":"7"}}],"attachments":[{{"media":{media}}}],"m":{{"audio_asset":{{"audio_url":"https://a/song"}}}}}}]}}</script>"#);
        let files = r#""videoDeliveryResponseFragment":{"videoDeliveryResponseResult":{"progressive_urls":[{"progressive_url":"https://a/sd","metadata":{"quality":"SD"}},{"progressive_url":"https://a/hd","metadata":{"quality":"HD"}}]}}"#;
        let video = page(&format!(r#"{{"__typename":"Video","id":"1","width":1,"image":{{"height":5}},"previewImage":{{"uri":"https://a/p.jpg"}},{files}}}"#));
        let f = story_media(&video, "QUJD", 0).unwrap();
        assert_eq!((f.title.as_str(), f.video.as_str(), f.height, f.thumb.as_str()), ("Ana's story", "https://a/hd", 720, "https://a/p.jpg"));
        assert_eq!(story_media(&video, "QUJD", 480).unwrap().video, "https://a/sd");
        let f = story_media(&page(r#"{"__typename":"Photo","id":"1","w":1,"h":1,"image":{"uri":"https://a/own.jpg"}}"#), "QUJD", 0).unwrap();
        assert_eq!((f.photos, f.song.as_deref()), (vec!["https://a/own.jpg".to_string()], Some("https://a/song")));
        assert!(story_media(&video, "NONE", 0).is_none());
    }

    #[test]
    fn a_photo_posts_pictures_and_song_are_its_own() {
        let html = r#"<script type="application/json" data-x>{"a":[{"recent":{"post_id":"9","attachments":[]}},{"node_v2":{"post_id":"1",
            "attachments":[{"styles":{"attachment":{"media":{"__typename":"Photo","viewer_image":{"height":9},"photo_image":{"uri":"https://a/1_n.jpg?s=5"}},
            "all_subattachments":{"nodes":[{"media":{"__typename":"Photo","viewer_image":{"uri":"https://a/2_n.jpg"}}},{"media":{"__typename":"Video","image":{"uri":"https://a/v.jpg"}}}]}}}}],
            "deep":[{"story":{"story_media_metadata":{"song_title":"x"}}},{"story":{"story_media_metadata":{"audio_url":"https://a/song"}}}]}}]}</script>"#;
        let s = facebook_story(html).unwrap();
        assert_eq!(photos_and_song(&s), (vec!["https://a/1_n.jpg?s=5".to_string(), "https://a/2_n.jpg".to_string()], Some("https://a/song".to_string())));
        assert_eq!(picture_name("https://a/b/1_n.jpg?s=5"), "1_n.jpg");
        assert!(facebook_story("<script type=\"application/json\">{\"a\":1}</script>").is_none());
        let login = "https://www.facebook.com/login/?next=https%3A%2F%2Fwww.facebook.com%2Fstory.php%3Fstory_fbid%3D12%26id%3D34%26rdid%3Dx";
        assert_eq!(post_behind_login(login).as_deref(), Some("https://www.facebook.com/34/posts/12"));
        assert_eq!(post_behind_login("https://www.facebook.com/login/"), None);
        note_photo_post("https://f/p", true, "t");
        assert_eq!((known_photo_post("https://f/p"), known_photo_post("https://f/q")), (Some((true, "t".to_string())), None));
    }

    #[test]
    fn posts_of_the_sites_read_here() {
        assert_eq!(site_of("https://x.com/oshtru/status/1577855540407197696"), Some(Site::X));
        assert_eq!(site_of("https://twitter.com/a/status/15/video/1"), Some(Site::X));
        assert_eq!(site_of("https://www.tiktok.com/@scout2015/video/6718335390845095173"), Some(Site::TikTok));
        assert_eq!(site_of("https://vm.tiktok.com/ZSe4FqkKd/"), Some(Site::TikTok));
        assert_eq!(site_of("https://vt.tiktok.com/ZSe4FqkKd"), Some(Site::TikTok));
        assert_eq!(site_of("https://www.tiktok.com/t/ZTRC5xgJp"), Some(Site::TikTok));
        assert_eq!(site_of("https://vm.tiktok.com/"), None);
        assert_eq!(site_of("https://www.tiktok.com/tag/cats"), None);
        assert_eq!(site_of("https://www.facebook.com/cnn/videos/10155529876156509/"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/watch/?v=10155529876156509"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/reel/123456"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/share/r/1AHjURHKNH/"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/share/v/1AbCdEf/"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/share/p/1AbCdEf/"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/61557569443676/posts/122293731818252314"), Some(Site::Facebook));
        assert_eq!(site_of("https://www.facebook.com/cnn/posts/"), None);
        assert_eq!(site_of("https://www.facebook.com/posts/"), None);
        assert_eq!(site_of("https://www.instagram.com/reel/CDUMkliABpa/"), None);
        assert_eq!(site_of("https://x.com/home"), None);
        assert_eq!(site_of("https://www.facebook.com/cnn"), None);
    }

    #[test]
    fn the_wanted_height_or_the_nearest_below() {
        assert_eq!(pick_height(&[360, 720, 1080], 0), Some(2));
        assert_eq!(pick_height(&[360, 720, 1080], 720), Some(1));
        assert_eq!(pick_height(&[360, 720, 1080], 900), Some(1));
        assert_eq!(pick_height(&[720, 1080], 240), Some(0));
        assert_eq!(wanted_height("1080p60"), 1080);
        assert_eq!(wanted_height(""), 0);
    }

    #[test]
    fn page_details_are_read() {
        assert_eq!(x_height("https://video.twimg.com/ext_tw_video/1/pu/vid/720x900/a.mp4"), 720);
        assert!(!x_token("1577855540407197696").contains('0'));
        assert_eq!(post_title("gm ✨ now https://t.co/x\nmore", "oshtru", "X video"), "gm ✨ now");
        assert_eq!(post_title("https://t.co/x", "oshtru", "X video"), "X video by oshtru");
        let page = r#"x "browser_native_hd_url":"https:\/\/video.fbcdn.net\/a.mp4?x=1&2" y"#;
        assert_eq!(json_str(page, "browser_native_hd_url").as_deref(), Some("https://video.fbcdn.net/a.mp4?x=1&2"));
        let xml = r#"<MPD><Representation mimeType="video/mp4" height="1080" bandwidth="9"><BaseURL>https://v/1080.mp4?a=1&amp;b=2</BaseURL></Representation><Representation mimeType="audio/mp4" bandwidth="1"><BaseURL>https://v/a.mp4</BaseURL></Representation></MPD>"#;
        let reps = dash_reps(xml);
        assert_eq!(reps.len(), 2);
        assert_eq!(reps[0], ("https://v/1080.mp4?a=1&b=2".into(), 1080, 9, false, false));
        assert!(reps[1].3);
        // An upright reel: its shorter side, never its "bandwidth".
        let reel = r#"<Representation id="1" bandwidth="300" mimeType="video/mp4" codecs="avc1" width="576" height="1024"><BaseURL>https://v/r.mp4</BaseURL></Representation>"#;
        assert_eq!(dash_reps(reel), [("https://v/r.mp4".to_string(), 576, 300, false, true)]);
        let challenge = r#"<p id="wci" class="_wafchallengeid"></p><p id="cs" class="abc"></p>"#;
        assert_eq!(class_of(challenge, "wci").as_deref(), Some("_wafchallengeid"));
        assert_eq!(class_of(challenge, "cs").as_deref(), Some("abc"));
    }

    /// Live: read DC_POST (an X, TikTok or Facebook post) and check the
    /// video link answers.
    #[test]
    #[ignore]
    fn live_read() {
        let url = std::env::var("DC_POST").expect("DC_POST");
        let rt = tokio::runtime::Runtime::new().unwrap();
        let found = rt.block_on(read(&url, &std::env::var("DC_Q").unwrap_or_default(), "")).unwrap();
        eprintln!("{found:#?}");
        let c = client().unwrap();
        let st = rt
            .block_on(async {
                let mut req = c.get(&found.video).header("Range", "bytes=0-99").header("Referer", &found.referer);
                if !found.cookie.is_empty() {
                    req = req.header("Cookie", &found.cookie);
                }
                req.send().await
            })
            .unwrap()
            .status();
        eprintln!("video: {st}");
        assert!(st.is_success());
    }
}

#[cfg(test)]
mod live_share {
    /// Live: DC_STORY, a story only signed-in people see (a browser with the
    /// extension must be open).
    #[tokio::test]
    #[ignore]
    async fn live_story() {
        let f = super::read(&std::env::var("DC_STORY").unwrap(), "", "").await.unwrap();
        println!("{} | {}p {:?} | sound apart {} | {} photos, song {}", f.title, f.height, f.heights, f.audio.is_some(), f.photos.len(), f.song.is_some());
        assert!(!f.video.is_empty() || !f.photos.is_empty());
    }

    /// `cargo test --release live_facebook_share -- --ignored`
    #[tokio::test]
    #[ignore]
    async fn live_facebook_share() {
        for link in ["https://www.facebook.com/share/r/1AHjURHKNH/", "https://www.facebook.com/share/v/1DN5qGpYgh/"] {
            let f = super::read(link, "", "").await.expect("read");
            println!("title={} height={} audio={} video={}", f.title, f.height, f.audio.is_some(), &f.video[..60.min(f.video.len())]);
            assert!(f.video.starts_with("http"));
        }
    }

    #[tokio::test]
    #[ignore = "asks TikTok"]
    async fn live_tiktok_short_link() {
        for link in ["https://vm.tiktok.com/ZSe4FqkKd/", "https://www.tiktok.com/t/ZTRC5xgJp"] {
            match super::read(link, "", "").await {
                Ok(f) => println!("{link}: {} {}p", f.title, f.height),
                Err(e) => println!("{link}: {e:#}"),
            }
        }
    }
}

#[test]
fn a_quoted_posts_video_is_found() {
    let clip = |n: u32| serde_json::json!({"type": "video", "media_url_https": format!("https://p/{n}.jpg")});
    let photo = serde_json::json!({"type": "photo"});
    let quoting = serde_json::json!({"text": "look", "mediaDetails": [photo], "quoted_tweet": {"text": "inner", "mediaDetails": [clip(7)]}});
    let (post, video) = x_video(&quoting, 0).unwrap();
    assert_eq!(post["text"], "inner");
    assert_eq!(video["media_url_https"], "https://p/7.jpg");
    // The second of two, and one asked for that is a picture.
    let two = serde_json::json!({"mediaDetails": [clip(1), clip(2), photo]});
    assert_eq!(x_video(&two, 2).unwrap().1["media_url_https"], "https://p/2.jpg");
    assert_eq!(x_video(&two, 3).unwrap().1["media_url_https"], "https://p/1.jpg");
    assert!(x_video(&serde_json::json!({"text": "words"}), 0).is_none());
}
