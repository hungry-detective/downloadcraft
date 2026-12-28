//! YouTube read by the app itself, with yt-dlp as the fallback.
//!
//! The same requests yt-dlp makes for a watch page, done here so a video
//! starts in seconds on the app's own multi-connection engine:
//! 1. the watch page (as a browser) for the visitor id, the player script's
//!    address and its signature timestamp;
//! 2. the player API as a smart-TV client (`TVHTML5`), which answers with
//!    plain `https` stream links for every quality, 4K included, that serve
//!    the whole file to any client (the WEB/ANDROID links stop after about a
//!    minute above 360p);
//! 3. the player script, and one run of yt-dlp's own challenge solver
//!    (`yt-dlp/ejs`, public domain, embedded at a pinned release) in Deno
//!    with no permissions, which turns each link's `n` value (and, for some
//!    videos, its ciphered signature) into the one the server accepts.
//!
//! Videos with a pre-roll ad answer 403 until the ad's length has passed,
//! as a TV would play it: the reading waits that long before handing the
//! links out (what yt-dlp calls `available_at`).
//!
//! Anything this cannot read (a sign-in, an age gate, a live stream, a
//! changed client) returns an error and yt-dlp reads the page as before.

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};
use serde_json::{json, Value};

use crate::engine::{EngineOpts, ResolvedMedia, SharedState};

/// yt-dlp's `tv_samsung` client (yt-dlp 2026.10.26).
const TV_CLIENT_NAME: &str = "TVHTML5";
const TV_CLIENT_VERSION: &str = "5.20260707";
const TV_CLIENT_ID: &str = "7";
const TV_AGENT: &str = "Mozilla/5.0 (SMART-TV; Linux; Tizen 2.4.0) AppleWebKit/538.1 (KHTML, like Gecko) Version/2.4.0 TV Safari/538.1";
const PAGE_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/147.0.0.0 Safari/537.36";
/// The solver, yt-dlp/ejs built from its main branch at 5af8de3
/// (2026-12-05; SHA-256 e6fe4b27… and 0d53402a…): 0.8.0 cannot read the
/// `tcl` player variants YouTube serves to some viewers ("no solutions",
/// #49). This build's core asks for its libraries with `require`.
const SOLVER_LIB: &str = include_str!("../assets/ejs/yt.solver.lib.min.js");
const SOLVER_CORE: &str = include_str!("../assets/ejs/yt.solver.core.min.js");
/// Between the two: hands the core its libraries (as ejs' own QuickJS
/// runner does) and a `structuredClone` for runtimes without one.
const SOLVER_SHIM: &str = r#"function require(name) {
  const found = (lib?.lib ?? lib)[name];
  if (!found) throw `Missing library: ${name}`;
  return found;
}
if (typeof structuredClone !== "function") {
  globalThis.structuredClone = (x) => JSON.parse(JSON.stringify(x));
}"#;
/// The longest pre-roll wait honoured; yt-dlp takes over past it.
const MOST_AD_WAIT: u64 = 60;
const PAGE_MOST: usize = 8 << 20;

/// Whether a stream link came from this reader (the TV client): those serve
/// bigger ranges than the browser's, so the engine asks in bigger pieces.
pub fn tv_link(url: &str) -> bool {
    url.contains("googlevideo.com") && url.contains("c=TVHTML5")
}

/// One stream of the player's answer.
#[derive(Debug, Clone)]
struct Format {
    itag: u64,
    url: Option<String>,
    cipher: Option<String>,
    container: String,
    /// The codec from the mime type's `codecs="..."` (avc1, vp9, av01, mp4a, opus).
    codec: String,
    video: bool,
    width: u64,
    height: u64,
    fps: u64,
    bitrate: u64,
    /// A dub or a loudness variant: listed, never chosen.
    secondary: bool,
    /// The sound the video was made with (named only when there are dubs).
    original: bool,
    /// A levelled or boosted-voice copy of a sound track.
    variant: bool,
    /// A sound track's language ("bn", "en-US") and YouTube's name for it;
    /// "" where the video has one sound only.
    lang: String,
    track: String,
    /// The stream's size in bytes (its `contentLength`), 0 when not given.
    bytes: u64,
}

impl Format {
    fn of(f: &Value) -> Option<Format> {
        if f.get("drmFamilies").is_some()
            || f.get("type").and_then(Value::as_str) == Some("FORMAT_STREAM_TYPE_OTF")
            || f.get("targetDurationSec").is_some()
        {
            return None;
        }
        let mime = f.get("mimeType")?.as_str()?;
        let (kind, rest) = mime.split_once('/')?;
        let container = rest.split(';').next()?.trim().to_ascii_lowercase();
        let codec = rest
            .split_once("codecs=")
            .map(|(_, c)| c.trim_matches(|ch: char| ch == '"' || ch == '\'' || ch.is_whitespace()).to_ascii_lowercase())
            .unwrap_or_default();
        let video = match kind {
            "video" => true,
            "audio" => false,
            _ => return None,
        };
        let number = |key: &str| f.get(key).and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()));
        let url = f.get("url").and_then(Value::as_str).map(str::to_string);
        let cipher = f
            .get("signatureCipher")
            .or_else(|| f.get("cipher"))
            .and_then(Value::as_str)
            .map(str::to_string);
        if url.is_none() && cipher.is_none() {
            return None;
        }
        let dubbed = f.pointer("/audioTrack/audioIsDefault").and_then(Value::as_bool) == Some(false);
        let drc = f.get("isDrc").and_then(Value::as_bool).unwrap_or(false);
        let track = |key: &str| f.pointer(key).and_then(Value::as_str).unwrap_or("").trim().to_string();
        Some(Format {
            itag: number("itag")?,
            url,
            cipher,
            container,
            codec,
            video,
            width: number("width").unwrap_or(0),
            height: number("height").unwrap_or(0),
            fps: number("fps").unwrap_or(0),
            bitrate: number("averageBitrate").or_else(|| number("bitrate")).unwrap_or(0),
            secondary: dubbed || drc,
            original: !video && !drc && is_original(f),
            variant: drc || boosted(f),
            lang: track("/audioTrack/id").split('.').next().unwrap_or("").to_string(),
            track: track("/audioTrack/displayName"),
            bytes: number("contentLength").unwrap_or_else(|| {
                // No length given: its bit rate over the video's length.
                let ms = number("approxDurationMs").unwrap_or(0);
                number("averageBitrate").or_else(|| number("bitrate")).unwrap_or(0) * ms / 8000
            }),
        })
    }

    /// The side a quality names: the shorter one (a Short's 720p is 720x1280).
    fn side(&self) -> u64 {
        if self.width > 0 && self.width < self.height {
            self.width
        } else {
            self.height
        }
    }
}

/// Is this sound track the video's own, not a dub? Its tags say
/// "acont=original"; its id ends in ".4" (".3" and ".10" are dubs). The one
/// with a boosted voice ("vb") is a variant of it.
fn is_original(f: &Value) -> bool {
    if boosted(f) {
        return false;
    }
    tagged(f, b"original") || f.pointer("/audioTrack/id").and_then(Value::as_str).is_some_and(|id| id.ends_with(".4"))
}

fn tagged(f: &Value, word: &[u8]) -> bool {
    let tags = f.get("xtags").and_then(Value::as_str).and_then(crate::model::base64_decode).unwrap_or_default();
    tags.windows(word.len()).any(|t| t == word)
}

fn boosted(f: &Value) -> bool {
    tagged(f, b"\x02vb")
}

/// Takes the sound in `lang` ("bn", "en-US") in the original's place; "" keeps
/// the original. False when the video has no sound in that language.
fn keep_sound(formats: &mut [Format], lang: &str) -> bool {
    if lang.is_empty() {
        return true;
    }
    let family = |l: &str| l.split('-').next().unwrap_or("").to_ascii_lowercase();
    let find = |fits: &dyn Fn(&str) -> bool| {
        formats
            .iter()
            .filter(|f| !f.video && !f.variant && !f.lang.is_empty() && fits(&f.lang))
            .max_by_key(|f| f.original)
            .map(|f| (f.lang.clone(), f.original))
    };
    let Some((code, original)) = find(&|l| l.eq_ignore_ascii_case(lang)).or_else(|| find(&|l| family(l) == family(lang))) else {
        return false;
    };
    for f in formats.iter_mut().filter(|f| !f.video) {
        f.secondary = f.variant || f.lang != code || f.original != original;
    }
    true
}

/// The quality and the sound language these options ask for, whether the
/// language still rides on the quality ("mp3 +lang=bn") or was taken off it.
fn asked(opts: &EngineOpts) -> (String, String) {
    let (q, x) = crate::engine::split_extras(&opts.quality_pref);
    let lang = if opts.extras.lang.is_empty() { x.lang } else { opts.extras.lang.clone() };
    (crate::engine::split_part(&q).0, lang)
}

/// The languages a video's sound comes in, (code, name), the original first;
/// empty when there is one only.
fn tracks_in(formats: &[Format]) -> Vec<(String, String)> {
    let mut found: Vec<(bool, String, String)> = Vec::new();
    for f in formats.iter().filter(|f| !f.video && !f.variant && !f.lang.is_empty()) {
        let name = if f.track.is_empty() { f.lang.clone() } else { f.track.clone() };
        match found.iter_mut().find(|t| t.2 == f.lang) {
            Some(t) if f.original && t.0 => *t = (false, name, f.lang.clone()),
            Some(_) => {}
            None => found.push((!f.original, name, f.lang.clone())),
        }
    }
    if found.len() < 2 {
        return Vec::new();
    }
    found.sort();
    let mark = |not_original: bool, name: String| {
        if not_original || name.to_lowercase().contains("original") { name } else { format!("{name} (original)") }
    };
    found.into_iter().map(|(dub, name, code)| (code, mark(dub, name))).collect()
}

/// The sound languages of the video at `page_url`, once its details were read
/// (see [`tracks_in`]).
pub fn sound_tracks(page_url: &str) -> Vec<(String, String)> {
    let Some(id) = crate::engine::youtube_id(page_url) else { return Vec::new() };
    tracks().lock().unwrap_or_else(|e| e.into_inner()).get(&id).cloned().unwrap_or_default()
}

fn tracks() -> &'static Mutex<HashMap<String, Vec<(String, String)>>> {
    static TRACKS: std::sync::OnceLock<Mutex<HashMap<String, Vec<(String, String)>>>> = std::sync::OnceLock::new();
    TRACKS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The player's streams. YouTube calls a dub into the viewer's language the
/// "default" track (a Bangla story came in English): the original is the one
/// to take whenever it is named.
fn formats_in<'a>(list: impl Iterator<Item = &'a Value>) -> Vec<Format> {
    let mut formats: Vec<Format> = list.filter_map(Format::of).collect();
    if formats.iter().any(|f| f.original) {
        for f in formats.iter_mut().filter(|f| !f.video) {
            f.secondary = !f.original;
        }
    }
    formats
}

/// The picture at or under `cap` (the closest above when every one is
/// bigger), MP4 before WebM at the same size so the result stays an .mp4,
/// and the best sound in the picture's own container.
///
/// A phone joins without FFmpeg, so no MP4 sound in WebM or WebM sound in
/// MP4: there the sound shares the picture's container. AV1 only up to the
/// size the phone's own chip plays (`plays_av1`).
fn choose(formats: &[Format], cap: Option<u64>) -> Option<(Format, Option<Format>)> {
    #[cfg(target_os = "android")]
    return choose_for(formats, cap, Some(crate::android::plays_av1()));
    #[cfg(not(target_os = "android"))]
    choose_for(formats, cap, None)
}

/// `phone`: `None` on a PC, else the biggest AV1 picture the phone plays (0 =
/// none).
fn choose_for(formats: &[Format], cap: Option<u64>, phone: Option<u64>) -> Option<(Format, Option<Format>)> {
    let plays = |f: &&Format| phone.is_none_or(|most| !f.video || !f.codec.starts_with("av01") || f.side() <= most);
    let mut usable: Vec<&Format> = formats.iter().filter(|f| !f.secondary).filter(plays).collect();
    if usable.iter().all(|f| !f.video) {
        // Only AV1 pictures: better than nothing (a player app may do it).
        usable = formats.iter().filter(|f| !f.secondary).collect();
    }
    let pictures: Vec<&&Format> = usable.iter().filter(|f| f.video && f.height > 0).collect();
    let fits = |f: &Format| cap.map(|c| f.side() <= c).unwrap_or(true);
    let side = if pictures.iter().any(|f| fits(f)) {
        pictures.iter().filter(|f| fits(f)).map(|f| f.side()).max()?
    } else {
        pictures.iter().map(|f| f.side()).min()?
    };
    let picture = pictures
        .iter()
        .filter(|f| f.side() == side)
        .max_by_key(|f| (f.container == "mp4", f.fps, f.bitrate))?;
    let sound_in = |container: &str| {
        usable
            .iter()
            .filter(|f| !f.video && f.container == container)
            .max_by_key(|f| f.bitrate)
            .map(|f| (*f).clone())
    };
    let sound = match picture.container.as_str() {
        "webm" => sound_in("webm").or_else(|| sound_in("mp4")),
        _ => sound_in("mp4").or_else(|| sound_in("webm")),
    };
    // A phone cannot join across containers: the other container's picture
    // of the same size when it has matching sound.
    if phone.is_some() {
        if let Some(sd) = &sound {
            if sd.container != picture.container {
                if let Some(other) = pictures
                    .iter()
                    .filter(|f| f.side() == side && f.container == sd.container)
                    .max_by_key(|f| (f.fps, f.bitrate))
                {
                    return Some(((**other).clone(), sound));
                }
            }
        }
    }
    Some(((**picture).clone(), sound))
}

/// The best sound track on its own: M4A first (it plays everywhere and
/// converts to MP3), the best WebM/Opus where the video has no M4A.
fn choose_sound(formats: &[Format]) -> Option<Format> {
    let best_in = |container: &str| {
        formats
            .iter()
            .filter(|f| !f.video && !f.secondary && f.container == container)
            .max_by_key(|f| f.bitrate)
            .cloned()
    };
    best_in("mp4").or_else(|| best_in("webm"))
}

/// What the watch page tells the player API.
#[derive(Debug, Default, PartialEq)]
struct PageFacts {
    visitor: Option<String>,
    player_path: Option<String>,
    sts: Option<u64>,
    title: Option<String>,
}

fn page_facts(html: &str) -> PageFacts {
    let text = |key: &str| {
        let mark = format!("\"{key}\":\"");
        let at = html.find(&mark)? + mark.len();
        let end = html[at..].find('"')?;
        Some(html[at..at + end].to_string()).filter(|s| !s.is_empty())
    };
    let sts = html.find("\"STS\":").and_then(|at| {
        let digits: String = html[at + 6..].chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    });
    let player_path = text("PLAYER_JS_URL")
        .map(|u| u.strip_prefix("https://www.youtube.com").map(str::to_string).unwrap_or(u))
        .filter(|p| player_path_ok(p));
    PageFacts {
        visitor: text("VISITOR_DATA").or_else(|| text("visitorData")),
        player_path,
        sts,
        title: page_title(html),
    }
}

/// Only YouTube's own player script is ever run: `/s/player/<id>/….js`.
fn player_path_ok(path: &str) -> bool {
    path.starts_with("/s/player/")
        && path.ends_with(".js")
        && !path.contains("..")
        && !path.contains("//")
        && path.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '.'))
}

/// Decode the JSON string literal that starts just after its opening quote
/// (`s` begins inside the literal). Done through the JSON parser so `\uXXXX`
/// escapes decode properly, surrogate pairs (emoji) included — the hand
/// rolled version turned those into nothing.
fn json_string_at(s: &str) -> Option<String> {
    let bytes = s.as_bytes();
    let mut escaped = false;
    for (i, b) in bytes.iter().enumerate() {
        if escaped {
            escaped = false;
            continue;
        }
        match b {
            b'\\' => escaped = true,
            b'"' => {
                let literal = format!("\"{}\"", &s[..i]);
                return serde_json::from_str::<String>(&literal).ok();
            }
            _ => {}
        }
    }
    None
}

/// The title from the page's player data, else its `<title>`.
fn page_title(html: &str) -> Option<String> {
    const MARK: &str = "\"videoDetails\":{";
    if let Some(at) = html.find(MARK) {
        // 4 KiB is plenty for the title, but the cut must not fall inside a
        // character: a Bangla (or any non-Latin) title there panicked the
        // whole download ("not a char boundary"), shown as "connection ended
        // early".
        let mut end = html.len().min(at + 4096);
        while !html.is_char_boundary(end) {
            end -= 1;
        }
        let rest = &html[at..end];
        if let Some(t) = rest.find("\"title\":\"") {
            if let Some(out) = json_string_at(&rest[t + 9..]) {
                if !out.trim().is_empty() {
                    return Some(out);
                }
            }
        }
    }
    let start = html.find("<title>")? + 7;
    let end = html[start..].find("</title>")? + start;
    let title = html[start..end].trim();
    // "- YouTube" alone: the page of a video it would not show us.
    let title = title.strip_suffix("- YouTube").unwrap_or(title).trim();
    let title = title
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    (!title.is_empty() && title != "YouTube").then_some(title)
}

/// A title that is only a compact counter ("50K views", "6.6K likes") is
/// page chrome, not a name. A real numeric title ("50k", "6.6k") is kept.
fn is_metric_title(t: &str) -> bool {
    let mut parts = t.split_whitespace();
    let Some(first) = parts.next() else { return false };
    let Some(unit) = parts.next() else { return false };
    if parts.next().is_some() {
        return false;
    }
    let unit = unit.to_ascii_lowercase();
    if !matches!(
        unit.as_str(),
        "view" | "views" | "like" | "likes" | "subscriber" | "subscribers"
            | "comment" | "comments" | "share" | "shares"
    ) {
        return false;
    }
    if first.eq_ignore_ascii_case("no") {
        return true;
    }
    let count = first.trim_end_matches(['K', 'k', 'M', 'm', 'B', 'b']);
    !count.is_empty()
        && count
            .chars()
            .all(|c| c.is_ascii_digit() || c == '.' || c == ',')
}

/// Player metadata is authoritative: a video really titled "50 Views" keeps
/// that name. The page-derived fallback is checked for counters, because
/// there the title can be YouTube's "50K views" chrome.
fn video_title(player: &serde_json::Value, facts: &PageFacts, id: &str) -> String {
    player
        .pointer("/videoDetails/title")
        .and_then(serde_json::Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| {
            facts
                .title
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_metric_title(s))
                .map(str::to_string)
        })
        .unwrap_or_else(|| format!("youtube_{id}"))
}

/// Seconds of pre-roll ads the player must play before the streams are
/// served: each start ad's length, or its skip offset when it has one
/// (yt-dlp's `_get_available_at_timestamp`).
fn ad_wait(player: &Value) -> u64 {
    fn ad_seconds(renderer: &Value) -> Option<u64> {
        if let Some(skip) = renderer.get("skipOffsetMilliseconds").and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok())) {
            return Some(skip.div_ceil(1000));
        }
        let vars = renderer.get("playerVars")?.as_str()?;
        url::form_urlencoded::parse(vars.as_bytes())
            .filter(|(k, _)| k == "length_seconds")
            .last()
            .and_then(|(_, v)| v.parse().ok())
    }
    let mut renderers = Vec::new();
    for p in player.get("adPlacements").and_then(Value::as_array).into_iter().flatten() {
        if p.pointer("/adPlacementRenderer/config/adPlacementConfig/kind").and_then(Value::as_str)
            == Some("AD_PLACEMENT_KIND_START")
        {
            if let Some(r) = p.pointer("/adPlacementRenderer/renderer/instreamVideoAdRenderer") {
                renderers.push(r);
            }
        }
    }
    for s in player.get("adSlots").and_then(Value::as_array).into_iter().flatten() {
        if s.pointer("/adSlotRenderer/adSlotMetadata/triggerEvent").and_then(Value::as_str)
            != Some("SLOT_TRIGGER_EVENT_BEFORE_CONTENT")
        {
            continue;
        }
        let Some(content) = s.pointer(
            "/adSlotRenderer/fulfillmentContent/fulfilledLayout/playerBytesAdLayoutRenderer/renderingContent",
        ) else {
            continue;
        };
        if let Some(r) = content.get("instreamVideoAdRenderer") {
            renderers.push(r);
        }
        for layout in content
            .pointer("/playerBytesSequentialLayoutRenderer/sequentialLayouts")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            if let Some(r) = layout.pointer("/playerBytesAdLayoutRenderer/renderingContent/instreamVideoAdRenderer") {
                renderers.push(r);
            }
        }
    }
    renderers.into_iter().filter_map(ad_seconds).sum()
}

/// The player script (2-3 MB) and the solver's answers, kept for the
/// session: a re-resolve of an expired link, or the next video on the same
/// player, costs neither the fetch nor the JavaScript run.
#[derive(Default)]
struct Cache {
    player: Option<(String, Arc<String>)>,
    solved: HashMap<(String, char, String), String>,
}

fn cache() -> &'static Mutex<Cache> {
    static CACHE: std::sync::OnceLock<Mutex<Cache>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(Cache::default()))
}

async fn text_capped(mut resp: reqwest::Response, what: &str) -> Result<String> {
    if !resp.status().is_success() {
        return Err(anyhow!("{what} answered HTTP {}", resp.status().as_u16()));
    }
    if resp.content_length().is_some_and(|n| n as usize > PAGE_MOST) {
        return Err(anyhow!("{what} is too large"));
    }
    // Stream into a capped buffer: a server that sends no Content-Length must
    // not be able to put the whole body in memory before the limit is checked.
    let mut buf: Vec<u8> = Vec::new();
    while let Some(chunk) = resp.chunk().await? {
        if buf.len() + chunk.len() > PAGE_MOST {
            return Err(anyhow!("{what} is too large"));
        }
        buf.extend_from_slice(&chunk);
    }
    String::from_utf8(buf).map_err(|_| anyhow!("{what} is not valid text"))
}

async fn player_script(client: &reqwest::Client, path: &str) -> Result<Arc<String>> {
    if let Some((p, js)) = crate::engine::mutex_guard(cache()).player.as_ref() {
        if p == path {
            return Ok(js.clone());
        }
    }
    // The script's path names its version (`/s/player/<id>/…`), so a copy
    // saved on disk is always the right one: every Download window and the
    // app (each its own process) skip the 2-3 MB download after the first.
    let saved = saved_player_path(path);
    if let Some(js) = saved.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).filter(|js| js.len() > 100_000) {
        let js = Arc::new(js);
        crate::engine::mutex_guard(cache()).player = Some((path.to_string(), js.clone()));
        return Ok(js);
    }
    let resp = client
        .get(format!("https://www.youtube.com{path}"))
        .header(reqwest::header::USER_AGENT, PAGE_AGENT)
        .send()
        .await?;
    let js = Arc::new(text_capped(resp, "the player script").await?);
    if let Some(f) = saved {
        save_player(&f, &js);
    }
    crate::engine::mutex_guard(cache()).player = Some((path.to_string(), js.clone()));
    Ok(js)
}

/// Where the player script at `path` is kept: `<config>/cache/youtube/`,
/// named after the path (its version is in it).
fn saved_player_path(path: &str) -> Option<std::path::PathBuf> {
    if !player_path_ok(path) {
        return None;
    }
    let name: String = path.chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' || c == '-' { c } else { '_' }).collect();
    Some(crate::model::config_dir()?.join("cache").join("youtube").join(name))
}

/// Save a player script (atomically), keeping only the newest few versions.
fn save_player(file: &std::path::Path, js: &str) {
    let Some(dir) = file.parent() else { return };
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = file.with_extension("part");
    if std::fs::write(&tmp, js).is_ok() && std::fs::rename(&tmp, file).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    let mut old: Vec<(std::time::SystemTime, std::path::PathBuf)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .collect();
    old.sort();
    while old.len() > 3 {
        let _ = std::fs::remove_file(old.remove(0).1);
    }
}

/// What the solver turned each challenge into: `n` values and signatures.
#[derive(Default)]
struct Solved {
    n: HashMap<String, String>,
    sig: HashMap<String, String>,
}

/// Runs the solver over the player script for the given challenges.
async fn solve(player_path: &str, js: &str, ns: Vec<String>, sigs: Vec<String>) -> Result<Solved> {
    let mut solved = Solved::default();
    let mut ask_n = Vec::new();
    let mut ask_sig = Vec::new();
    {
        let c = crate::engine::mutex_guard(cache());
        for n in ns {
            match c.solved.get(&(player_path.to_string(), 'n', n.clone())) {
                Some(v) => drop(solved.n.insert(n, v.clone())),
                None => ask_n.push(n),
            }
        }
        for s in sigs {
            match c.solved.get(&(player_path.to_string(), 's', s.clone())) {
                Some(v) => drop(solved.sig.insert(s, v.clone())),
                None => ask_sig.push(s),
            }
        }
    }
    if ask_n.is_empty() && ask_sig.is_empty() {
        return Ok(solved);
    }
    let mut requests = Vec::new();
    if !ask_n.is_empty() {
        requests.push(json!({"type": "n", "challenges": ask_n}));
    }
    if !ask_sig.is_empty() {
        requests.push(json!({"type": "sig", "challenges": ask_sig}));
    }
    let input = json!({"type": "player", "player": js, "requests": requests});
    let program = format!(
        "{SOLVER_LIB}\n{SOLVER_SHIM}\n{SOLVER_CORE}\nconsole.log(JSON.stringify((typeof jsc === \"function\" ? jsc : jsc.default)({input})));\n"
    );
    let output = run_js(program).await?;
    let answer: Value = serde_json::from_str(
        output.lines().rev().find(|l| l.trim_start().starts_with('{')).unwrap_or(""),
    )
    .map_err(|_| anyhow!("the challenge solver printed no answer ({})", output.trim().chars().take(200).collect::<String>()))?;
    if answer.get("type").and_then(Value::as_str) == Some("error") {
        return Err(anyhow!("the challenge solver failed: {}", answer.get("error").and_then(Value::as_str).unwrap_or("")));
    }
    let responses = answer
        .get("responses")
        .and_then(Value::as_array)
        .ok_or_else(|| anyhow!("the challenge solver answered nothing"))?;
    let mut c = crate::engine::mutex_guard(cache());
    if c.solved.len() > 512 {
        c.solved.clear();
    }
    for (request, response) in requests.iter().zip(responses) {
        let kind = request.get("type").and_then(Value::as_str).unwrap_or("");
        if response.get("type").and_then(Value::as_str) != Some("result") {
            let why = response.get("error").and_then(Value::as_str).unwrap_or("");
            return Err(anyhow!("the challenge solver could not solve {kind}: {why}"));
        }
        for (challenge, result) in response.get("data").and_then(Value::as_object).into_iter().flatten() {
            if let Some(result) = result.as_str() {
                let (map, tag) = if kind == "n" { (&mut solved.n, 'n') } else { (&mut solved.sig, 's') };
                map.insert(challenge.clone(), result.to_string());
                c.solved.insert((player_path.to_string(), tag, challenge.clone()), result.to_string());
            }
        }
    }
    Ok(solved)
}

/// Runs `program` (fed on stdin) in Deno with no permissions at all, so the
/// player's code can reach neither files, the network nor programs; Node
/// where that is the only runtime. The app's own Deno is fetched when there
/// is neither (yt-dlp needs it for YouTube too).
async fn run_js(program: String) -> Result<String> {
    // Android has no Deno or Node to start: the system's WebView engine runs
    // it on a hidden blank page with network loads blocked (Platform.runJs).
    #[cfg(target_os = "android")]
    return tokio::task::spawn_blocking(move || crate::android::run_js(&program)).await.map_err(|e| anyhow!("{e}"))?;
    #[allow(unreachable_code)]
    let runtime = match crate::engine::js_runtime_for_solver() {
        Some(found) => found,
        None => {
            tokio::task::spawn_blocking(crate::engine::deno_install_blocking)
                .await
                .map_err(|e| anyhow!("{e}"))??;
            crate::engine::js_runtime_for_solver()
                .ok_or_else(|| anyhow!("no JavaScript runtime for YouTube's player challenge"))?
        }
    };
    let (name, path) = runtime;
    let mut cmd = tokio::process::Command::new(&path);
    if name == "deno" {
        cmd.args([
            "run", "--ext=js", "--no-code-cache", "--no-prompt", "--no-remote", "--no-lock",
            "--node-modules-dir=none", "--no-config", "--no-npm", "-",
        ]);
    } else {
        cmd.arg("-");
    }
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| anyhow!("{name} would not start: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        stdin.write_all(program.as_bytes()).await?;
        drop(stdin);
    }
    let out = tokio::time::timeout(Duration::from_secs(45), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("the challenge solver took too long"))??;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(anyhow!("the challenge solver stopped: {}", err.lines().last().unwrap_or("").trim()));
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

/// A stream's link with its `n` solved and its signature (if ciphered) added.
fn unlocked(format: &Format, solved: &Solved) -> Result<String> {
    let (raw, signature) = match (&format.url, &format.cipher) {
        (Some(u), _) => (u.clone(), None),
        (None, Some(cipher)) => {
            let pairs: HashMap<String, String> =
                url::form_urlencoded::parse(cipher.as_bytes()).into_owned().collect();
            let u = pairs.get("url").ok_or_else(|| anyhow!("a ciphered stream with no link"))?;
            let s = pairs.get("s").ok_or_else(|| anyhow!("a ciphered stream with no signature"))?;
            let sig = solved.sig.get(s).ok_or_else(|| anyhow!("the stream's signature was not solved"))?;
            let name = pairs.get("sp").cloned().unwrap_or_else(|| "signature".into());
            (u.clone(), Some((name, sig.clone())))
        }
        (None, None) => return Err(anyhow!("a stream with no link")),
    };
    let mut url = url::Url::parse(&raw)?;
    let mut pairs: Vec<(String, String)> = url.query_pairs().into_owned().collect();
    for (k, v) in &mut pairs {
        if k == "n" {
            *v = solved.n.get(v.as_str()).cloned().ok_or_else(|| anyhow!("the stream's n value was not solved"))?;
        }
    }
    if let Some(sig) = signature {
        pairs.push(sig);
    }
    url.query_pairs_mut().clear().extend_pairs(pairs);
    Ok(url.to_string())
}

fn challenges(formats: &[Format]) -> (Vec<String>, Vec<String>) {
    let mut ns = std::collections::BTreeSet::new();
    let mut sigs = std::collections::BTreeSet::new();
    let mut n_of = |u: &str| {
        if let Ok(u) = url::Url::parse(u) {
            ns.extend(u.query_pairs().filter(|(k, _)| k == "n").map(|(_, v)| v.into_owned()));
        }
    };
    for f in formats {
        if let Some(u) = &f.url {
            n_of(u);
        }
        if let Some(cipher) = &f.cipher {
            for (k, v) in url::form_urlencoded::parse(cipher.as_bytes()) {
                match &*k {
                    "s" => drop(sigs.insert(v.into_owned())),
                    "url" => n_of(&v),
                    _ => {}
                }
            }
        }
    }
    (ns.into_iter().collect(), sigs.into_iter().collect())
}

/// Reads one YouTube video for the quality `opts` asks (`quality_pref`,
/// empty = best): the picture and its sound as an adaptive pair, or one
/// file where the video has nothing apart. Waits out a pre-roll ad before
/// returning (a Cancel ends the wait).
pub async fn resolve(
    client: &reqwest::Client,
    opts: &EngineOpts,
    page_url: &str,
    shared: &Arc<SharedState>,
) -> Result<ResolvedMedia> {
    resolve_within(client, opts, page_url, shared, Duration::from_secs(60)).await
}

/// The captions a video's page listed, from `read` to `resolve_within`.
static CAPTIONS: std::sync::Mutex<Option<HashMap<String, Vec<crate::engine::subtitles::Track>>>> = std::sync::Mutex::new(None);

/// [`resolve`] with its own limit for reading the page: on a busy network a
/// second try gets longer.
pub async fn resolve_within(
    client: &reqwest::Client,
    opts: &EngineOpts,
    page_url: &str,
    shared: &Arc<SharedState>,
    limit: Duration,
) -> Result<ResolvedMedia> {
    let id = crate::engine::youtube_id(page_url)
        .filter(|id| id.len() == 11 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .ok_or_else(|| anyhow!("not a YouTube video link"))?;
    let started = Instant::now();
    shared.set_phase("Reading YouTube");
    let read = tokio::time::timeout(limit, read(client, opts, &id))
        .await
        .map_err(|_| anyhow!("reading the page took too long"))??;
    let (hit, wait) = read;
    if let Some(list) = CAPTIONS.lock().unwrap_or_else(|e| e.into_inner()).as_mut().and_then(|m| m.remove(&id)) {
        *shared.subs.lock().unwrap_or_else(|e| e.into_inner()) = list;
    }
    if wait > MOST_AD_WAIT {
        return Err(anyhow!("the video plays a {wait}s ad first"));
    }
    let left = Duration::from_secs(wait).saturating_sub(started.elapsed());
    if !left.is_zero() {
        // Counted down second by second in the progress window.
        let until = Instant::now() + left;
        while Instant::now() < until {
            if shared.cancelled.load(Ordering::SeqCst) {
                return Err(anyhow!("cancelled"));
            }
            let secs = until.saturating_duration_since(Instant::now()).as_secs_f64().ceil().max(1.0);
            shared.set_phase(format!("Waiting {secs}s for YouTube"));
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }
    shared.set_phase("Getting info");
    Ok(hit)
}

/// The size of what [`resolve`] would fetch (the streams' own `clen`, no
/// request to them) and the file name, for the Download File Info window:
/// no ad wait.
pub async fn peek(client: &reqwest::Client, opts: &EngineOpts, page_url: &str) -> Result<(Option<u64>, String)> {
    let id = crate::engine::youtube_id(page_url).ok_or_else(|| anyhow!("not a YouTube video link"))?;
    let (hit, _) = tokio::time::timeout(Duration::from_secs(30), read(client, opts, &id))
        .await
        .map_err(|_| anyhow!("reading the page took too long"))??;
    let clen = |u: &str| {
        url::Url::parse(u).ok()?.query_pairs().find(|(k, _)| k == "clen").and_then(|(_, v)| v.parse::<u64>().ok())
    };
    let size = match (clen(&hit.url), hit.pair_url.as_deref().map(clen)) {
        (Some(v), Some(Some(a))) => Some(v + a),
        (Some(v), None) => Some(v),
        _ => None,
    };
    Ok((size, hit.title))
}

/// Whether the app's own reader runs for these options (see the engine).
pub fn own_reader_allowed(opts: &EngineOpts) -> bool {
    crate::engine::youtube_own_reader_allowed(opts)
}

/// A video's title and the picture sizes it is offered in (the shorter
/// side: 2160, 1440, 1080…), from the watch page and the player's answer,
/// without unlocking any stream: quick, and it works when unlocking does
/// not. For the Add dialog's name and its quality list (which offered 4K for
/// a 1080p video).
pub async fn video_facts(client: &reqwest::Client, page_url: &str) -> Result<(String, Vec<u64>)> {
    let id = crate::engine::youtube_id(page_url).ok_or_else(|| anyhow!("not a YouTube video link"))?;
    let watch = format!("https://www.youtube.com/watch?v={id}&bpctr=9999999999&has_verified=1");
    let page = client
        .get(&watch)
        .header(reqwest::header::USER_AGENT, PAGE_AGENT)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .header(reqwest::header::COOKIE, "PREF=hl=en&tz=UTC; SOCS=CAI")
        .send()
        .await?;
    let html = text_capped(page, "the watch page").await?;
    let facts = page_facts(&html);
    let body = json!({
        "context": {"client": {
            "clientName": TV_CLIENT_NAME, "clientVersion": TV_CLIENT_VERSION,
            "deviceMake": "Samsung", "deviceModel": "UKS9800", "userAgent": TV_AGENT,
            "osName": "Tizen", "osVersion": "2.4.0",
            "hl": "en", "timeZone": "UTC", "utcOffsetMinutes": 0,
        }},
        "videoId": id,
        "playbackContext": {"contentPlaybackContext": {
            "html5Preference": "HTML5_PREF_WANTS",
            "signatureTimestamp": facts.sts,
        }},
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let mut ask = client
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header(reqwest::header::USER_AGENT, TV_AGENT)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("X-Youtube-Client-Name", TV_CLIENT_ID)
        .header("X-Youtube-Client-Version", TV_CLIENT_VERSION)
        .header(reqwest::header::ORIGIN, "https://www.youtube.com");
    if let Some(v) = &facts.visitor {
        ask = ask.header("X-Goog-Visitor-Id", v);
    }
    let player: Value = match ask.body(body.to_string()).send().await {
        Ok(answer) => serde_json::from_str(&text_capped(answer, "the player API").await.unwrap_or_default()).unwrap_or(Value::Null),
        Err(_) => Value::Null,
    };
    let mut title = video_title(&player, &facts, &id);
    if title.starts_with("youtube_") {
        if let Some(t) = oembed_title(client, &id).await {
            title = t;
        }
    }
    remember_sizes(&id, &player);
    Ok((title, sides_of(&player)))
}

/// What each quality of a video weighs (picture + sound as this system
/// would pick them), kept from the last player answer read for it:
/// (video id, side) -> bytes; side 0 is the sound alone.
fn sizes() -> &'static Mutex<HashMap<(String, u64), u64>> {
    static SIZES: std::sync::OnceLock<Mutex<HashMap<(String, u64), u64>>> = std::sync::OnceLock::new();
    SIZES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn remember_sizes(id: &str, player: &Value) {
    let formats = formats_in(["/streamingData/adaptiveFormats", "/streamingData/formats"].iter().filter_map(|at| player.pointer(at).and_then(Value::as_array)).flatten());
    // An answer that was refused names none: what was known stays.
    if !formats.is_empty() {
        tracks().lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), tracks_in(&formats));
    }
    let mut map = sizes().lock().unwrap_or_else(|e| e.into_inner());
    if let Some(a) = choose_sound(&formats).filter(|a| a.bytes > 0) {
        map.insert((id.to_string(), 0), a.bytes);
    }
    for side in sides_of(player) {
        if let Some((v, a)) = choose(&formats, Some(side)) {
            // A single file with sound (itag 18) carries both already.
            let total = if v.bytes == 0 { 0 } else { v.bytes + a.map(|a| a.bytes).unwrap_or(0) };
            if total > 0 {
                map.insert((id.to_string(), side), total);
            }
        }
    }
}

/// [`video_facts`] from the player answer the browser's own page holds
/// (`{"id","title","formats":[…]}`): nothing is asked of YouTube, so it works
/// while YouTube refuses this network's requests. `None` when it is another
/// video's (the page moved on) or names no picture.
#[allow(dead_code)]
pub fn facts_from_page(page_url: &str, page: &str) -> Option<(String, Vec<u64>)> {
    let id = crate::engine::youtube_id(page_url)?;
    let v: Value = serde_json::from_str(page).ok()?;
    if v.get("id")?.as_str()? != id {
        return None;
    }
    let mut formats = v.get("formats")?.as_array()?.clone();
    for f in &mut formats {
        // The page plays through one address of its own and leaves the
        // formats' out; only their sizes are read here.
        if let Some(o) = f.as_object_mut() {
            o.insert("url".into(), Value::from("page"));
        }
    }
    let player = json!({ "streamingData": { "adaptiveFormats": formats } });
    let sides = sides_of(&player);
    if sides.is_empty() {
        return None;
    }
    remember_sizes(&id, &player);
    Some((v.get("title").and_then(Value::as_str).unwrap_or("").trim().to_string(), sides))
}

/// The heights the video at `page_url` comes in, largest first (empty until
/// they were read).
pub fn known_sides(page_url: &str) -> Vec<u64> {
    let Some(id) = crate::engine::youtube_id(page_url) else { return Vec::new() };
    let mut v: Vec<u64> = sizes().lock().unwrap_or_else(|e| e.into_inner()).keys().filter(|(i, s)| *i == id && *s > 0).map(|k| k.1).collect();
    v.sort_unstable_by(|a, b| b.cmp(a));
    v
}

/// The size of quality `side` (0 = sound alone) of the video at `page_url`,
/// when its qualities were read (the Add sheet's chips show it).
pub fn known_size(page_url: &str, side: u64) -> Option<u64> {
    let id = crate::engine::youtube_id(page_url)?;
    sizes().lock().unwrap_or_else(|e| e.into_inner()).get(&(id, side)).copied()
}

/// A video's title from YouTube's oEmbed answer: a small public JSON that
/// names the video even when the watch page is a consent or "confirm you
/// are not a bot" page (the Add dialog then named a youtu.be link by its
/// video id).
pub async fn oembed_title(client: &reqwest::Client, id: &str) -> Option<String> {
    let url = format!("https://www.youtube.com/oembed?format=json&url=https%3A%2F%2Fwww.youtube.com%2Fwatch%3Fv%3D{id}");
    let answer = tokio::time::timeout(std::time::Duration::from_secs(10), client.get(&url).header(reqwest::header::USER_AGENT, PAGE_AGENT).send())
        .await
        .ok()?
        .ok()?;
    if !answer.status().is_success() {
        return None;
    }
    let v: Value = serde_json::from_str(&text_capped(answer, "oEmbed").await.ok()?).ok()?;
    v.get("title").and_then(Value::as_str).map(str::trim).filter(|t| !t.is_empty()).map(str::to_string)
}

/// The picture sizes in a player answer, biggest first, without repeats.
fn sides_of(player: &Value) -> Vec<u64> {
    let mut sides: Vec<u64> = ["/streamingData/adaptiveFormats", "/streamingData/formats"]
        .iter()
        .filter_map(|at| player.pointer(at).and_then(Value::as_array))
        .flatten()
        .filter_map(Format::of)
        .filter(|f| f.video && f.height > 0 && !f.secondary)
        .map(|f| f.side())
        .collect();
    sides.sort_unstable_by(|a, b| b.cmp(a));
    sides.dedup();
    sides
}

async fn read(client: &reqwest::Client, opts: &EngineOpts, id: &str) -> Result<(ResolvedMedia, u64)> {
    let watch = format!("https://www.youtube.com/watch?v={id}&bpctr=9999999999&has_verified=1");
    // The consent answer some countries' pages ask for first.
    let page = client
        .get(&watch)
        .header(reqwest::header::USER_AGENT, PAGE_AGENT)
        .header(reqwest::header::ACCEPT_LANGUAGE, "en-US,en;q=0.9")
        .header(reqwest::header::COOKIE, "PREF=hl=en&tz=UTC; SOCS=CAI")
        .send()
        .await?;
    let html = text_capped(page, "the watch page").await?;
    crate::engine::dbg_step("youtube: watch page read");
    let facts = page_facts(&html);
    let player_path = facts.player_path.clone().ok_or_else(|| anyhow!("the page names no player script"))?;
    let mut sts = facts.sts;
    if sts.is_none() {
        let js = player_script(client, &player_path).await?;
        crate::engine::dbg_step("youtube: player script read (for sts)");
        sts = sts_in_player(&js);
    }
    let body = json!({
        "context": {"client": {
            "clientName": TV_CLIENT_NAME, "clientVersion": TV_CLIENT_VERSION,
            "deviceMake": "Samsung", "deviceModel": "UKS9800", "userAgent": TV_AGENT,
            "osName": "Tizen", "osVersion": "2.4.0",
            "hl": "en", "timeZone": "UTC", "utcOffsetMinutes": 0,
        }},
        "videoId": id,
        "playbackContext": {"contentPlaybackContext": {
            "html5Preference": "HTML5_PREF_WANTS",
            "signatureTimestamp": sts,
        }},
        "contentCheckOk": true,
        "racyCheckOk": true,
    });
    let mut ask = client
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header(reqwest::header::USER_AGENT, TV_AGENT)
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header("X-Youtube-Client-Name", TV_CLIENT_ID)
        .header("X-Youtube-Client-Version", TV_CLIENT_VERSION)
        .header(reqwest::header::ORIGIN, "https://www.youtube.com");
    if let Some(v) = &facts.visitor {
        ask = ask.header("X-Goog-Visitor-Id", v);
    }
    // The player script is almost always needed to unlock the streams: load
    // it (or its saved copy) while the player API answers, not after.
    let (answer, _) = tokio::join!(ask.body(body.to_string()).send(), player_script(client, &player_path));
    let answer = answer?;
    let player: Value = serde_json::from_str(&text_capped(answer, "the player API").await?)
        .map_err(|e| anyhow!("the player API answered no JSON ({e})"))?;
    crate::engine::dbg_step("youtube: player API answered");
    let status = player.pointer("/playabilityStatus/status").and_then(Value::as_str).unwrap_or("");
    if status != "OK" {
        let reason = player.pointer("/playabilityStatus/reason").and_then(Value::as_str).unwrap_or(status);
        return Err(anyhow!("YouTube says: {reason}"));
    }
    if player.pointer("/videoDetails/isLive").and_then(Value::as_bool).unwrap_or(false) {
        return Err(anyhow!("a live stream"));
    }
    remember_sizes(id, &player);
    let list = crate::engine::subtitles::in_youtube(&player);
    if !list.is_empty() {
        CAPTIONS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(id.to_string(), list);
    }
    let streams_at = |at: &str| -> Vec<Format> {
        formats_in(player.pointer(at).and_then(Value::as_array).into_iter().flatten())
    };
    let mut formats = streams_at("/streamingData/adaptiveFormats");
    let muxed = formats.is_empty();
    if muxed {
        formats = streams_at("/streamingData/formats");
    }
    let (quality, lang) = asked(opts);
    if !keep_sound(&mut formats, &lang) {
        return Err(anyhow!("the video has no sound in \"{lang}\" here"));
    }
    let cap = crate::engine::quality_cap(&quality);
    // The sound alone: its best M4A track (WebM/Opus where there is none),
    // fetched as one file.
    if crate::engine::wants_audio_only(&quality) {
        let sound = choose_sound(&formats).ok_or_else(|| anyhow!("the player lists no sound stream"))?;
        let (ns, sigs) = challenges(std::slice::from_ref(&sound));
        let solved = if ns.is_empty() && sigs.is_empty() {
            Solved::default()
        } else {
            let js = player_script(client, &player_path).await?;
            solve(&player_path, &js, ns, sigs).await?
        };
        let title = video_title(&player, &facts, id);
        let ext = if sound.container == "webm" { "webm" } else { "m4a" };
        if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
            eprintln!("[dbg] youtube own reader: {id} sound alone, itag {} {}, ad wait {}s", sound.itag, sound.container, ad_wait(&player));
        }
        return Ok((
            ResolvedMedia { url: unlocked(&sound, &solved)?, title: format!("{title}.{ext}"), pair_url: None },
            ad_wait(&player),
        ));
    }
    let (picture, sound) = choose(&formats, cap).ok_or_else(|| anyhow!("the player lists no stream the app can fetch"))?;
    let sound = if muxed { None } else { Some(sound.ok_or_else(|| anyhow!("the player lists no sound stream"))?) };
    let wanted: Vec<Format> = std::iter::once(picture.clone()).chain(sound.clone()).collect();
    let (ns, sigs) = challenges(&wanted);
    let solved = if ns.is_empty() && sigs.is_empty() {
        Solved::default()
    } else {
        let js = player_script(client, &player_path).await?;
        crate::engine::dbg_step("youtube: player script read");
        let solved = solve(&player_path, &js, ns, sigs).await?;
        crate::engine::dbg_step("youtube: challenges solved");
        solved
    };
    let video_url = unlocked(&picture, &solved)?;
    let audio_url = sound.as_ref().map(|s| unlocked(s, &solved)).transpose()?;
    let title = video_title(&player, &facts, id);
    let ext = match (&picture.container[..], sound.as_ref().map(|s| &s.container[..])) {
        ("mp4", None | Some("mp4")) => "mp4",
        ("webm", None) => "webm",
        _ => "mkv",
    };
    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
        eprintln!(
            "[dbg] youtube own reader: {id} itag {} {}x{} {} + {:?}, ad wait {}s",
            picture.itag,
            picture.width,
            picture.height,
            picture.container,
            sound.as_ref().map(|s| s.itag),
            ad_wait(&player)
        );
    }
    Ok((
        ResolvedMedia { url: video_url, title: format!("{title}.{ext}"), pair_url: audio_url },
        ad_wait(&player),
    ))
}

/// The signature timestamp in the player script, where the page gave none.
fn sts_in_player(js: &str) -> Option<u64> {
    for key in ["signatureTimestamp:", "sts:"] {
        let mut rest = js;
        while let Some(at) = rest.find(key) {
            let after = &rest[at + key.len()..];
            let digits: String = after.chars().take_while(char::is_ascii_digit).collect();
            if digits.len() == 5 {
                return digits.parse().ok();
            }
            rest = after;
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// YouTube's tcl player variant (network; `cargo test -- --ignored live_solves_tcl_player`).
    #[tokio::test]
    #[ignore]
    async fn live_solves_tcl_player() {
        // #49: ejs 0.8.0 answered "no solutions" for the tcl variants.
        let path = "/s/player/3661b2b3/player_es6_tcl.vflset/en_US/base.js";
        let js = reqwest::get(format!("https://www.youtube.com{path}")).await.unwrap().text().await.unwrap();
        let solved = solve(path, &js, vec!["rYKKd90cGmViBQaX".into()], vec![]).await.unwrap();
        assert_eq!(solved.n.get("rYKKd90cGmViBQaX").map(String::as_str), Some("40yTxc5suauj"));
    }

    /// A real video's title and sizes (network; `cargo test -- --ignored live_video_facts`).
    #[tokio::test]
    #[ignore]
    async fn live_video_facts() {
        let client = reqwest::Client::builder().build().unwrap();
        let (title, sides) = video_facts(&client, "https://youtu.be/OmQl-_Et78w").await.unwrap();
        eprintln!("title {title:?} sides {sides:?}");
        assert!(!title.is_empty() && !title.starts_with("youtube_"));
        assert!(!sides.is_empty());
    }

    /// Live check: `DC_PEEK_URL=<watch url> cargo test peek_live -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn peek_live() {
        let Ok(url) = std::env::var("DC_PEEK_URL") else { return };
        let rt = tokio::runtime::Runtime::new().unwrap();
        let opts = EngineOpts::default();
        let client = opts.build_client().unwrap();
        let t = std::time::Instant::now();
        let r = rt.block_on(peek(&client, &opts, &url));
        println!("peek after {:.2}s: {:?}", t.elapsed().as_secs_f64(), r.as_ref().map(|(s, t)| (s, t)));
        if let Err(e) = r {
            println!("error: {e:#}");
        }
    }

    fn fmt(itag: u64, mime: &str, w: u64, h: u64, br: u64) -> Value {
        json!({"itag": itag, "mimeType": mime, "width": w, "height": h, "bitrate": br, "url": format!("https://r.googlevideo.com/videoplayback?itag={itag}&n=abc")})
    }

    #[test]
    fn phone_takes_av1_it_plays_and_matches_sound() {
        let list: Vec<Format> = [
            fmt(398, "video/mp4; codecs=\"av01.0.05M.08\"", 1280, 720, 1_500_000),
            fmt(247, "video/webm; codecs=\"vp9\"", 1280, 720, 1_400_000),
            fmt(251, "audio/webm; codecs=\"opus\"", 0, 0, 150_000),
        ]
        .iter()
        .filter_map(Format::of)
        .collect();
        let (v, a) = choose_for(&list, Some(720), Some(0)).unwrap();
        assert_eq!((v.itag, a.unwrap().itag), (247, 251));
        // The PC keeps MP4 first.
        assert_eq!(choose_for(&list, Some(720), None).unwrap().0.itag, 398);
        // A phone that plays AV1 of this size, and one that plays only less.
        let mut with_m4a = list.clone();
        with_m4a.extend(Format::of(&fmt(140, "audio/mp4; codecs=\"mp4a.40.2\"", 0, 0, 130_000)));
        let pick = |most| choose_for(&with_m4a, Some(720), Some(most)).map(|(v, a)| (v.itag, a.unwrap().itag)).unwrap();
        assert_eq!((pick(480), pick(2160)), ((247, 251), (398, 140)));
        let mut with_avc = list.clone();
        with_avc.extend([fmt(136, "video/mp4; codecs=\"avc1.4d401f\"", 1280, 720, 2_000_000), fmt(140, "audio/mp4; codecs=\"mp4a.40.2\"", 0, 0, 130_000)].iter().filter_map(Format::of));
        let (v, a) = choose_for(&with_avc, Some(720), Some(2160)).unwrap();
        assert_eq!((v.itag, a.unwrap().itag), (136, 140));
    }

    fn formats() -> Vec<Format> {
        [
            fmt(137, "video/mp4; codecs=\"avc1\"", 1920, 1080, 4_000_000),
            fmt(248, "video/webm; codecs=\"vp9\"", 1920, 1080, 3_000_000),
            fmt(136, "video/mp4; codecs=\"avc1\"", 1280, 720, 2_000_000),
            fmt(313, "video/webm; codecs=\"vp9\"", 3840, 2160, 18_000_000),
            fmt(140, "audio/mp4; codecs=\"mp4a\"", 0, 0, 130_000),
            fmt(251, "audio/webm; codecs=\"opus\"", 0, 0, 150_000),
        ]
        .iter()
        .filter_map(Format::of)
        .collect()
    }

    #[test]
    fn picks_mp4_at_the_cap_with_m4a() {
        let (v, a) = choose(&formats(), Some(1080)).unwrap();
        assert_eq!((v.itag, a.unwrap().itag), (137, 140));
        let (v, a) = choose(&formats(), Some(720)).unwrap();
        assert_eq!((v.itag, a.unwrap().itag), (136, 140));
    }

    #[test]
    fn best_takes_webm_4k_with_opus() {
        let (v, a) = choose(&formats(), None).unwrap();
        assert_eq!((v.itag, a.unwrap().itag), (313, 251));
    }

    #[test]
    fn sound_alone_prefers_m4a() {
        assert_eq!(choose_sound(&formats()).unwrap().itag, 140);
        let only_opus: Vec<Format> = formats().into_iter().filter(|f| f.itag != 140).collect();
        assert_eq!(choose_sound(&only_opus).unwrap().itag, 251);
    }

    #[test]
    fn cap_below_everything_takes_the_smallest() {
        let (v, _) = choose(&formats(), Some(144)).unwrap();
        assert_eq!(v.itag, 136);
    }

    /// As YouTube sent it for a Bangla story (2026-12-24): the English dub
    /// made by a machine is its "default".
    #[test]
    fn the_original_sound_is_taken_not_the_dub() {
        let track = |rate: u64, id: &str, default: bool, tags: &str, drc: bool| {
            let mut f = fmt(140, "audio/mp4; codecs=\"mp4a.40.2\"", 0, 0, rate);
            f["audioTrack"] = json!({"id": id, "audioIsDefault": default});
            f["xtags"] = json!(tags);
            f["isDrc"] = json!(drc);
            f["url"] = json!(format!("https://x/{id}/{rate}"));
            f
        };
        let mut list = vec![
            fmt(137, "video/mp4; codecs=\"avc1\"", 1920, 1080, 4_000_000),
            track(140_000, "en-US.10", true, "ChQKBWFjb250EgtkdWJiZWQtYXV0bwoNCgRsYW5nEgVlbi1VUw", false),
            track(132_149, "bn.4", false, "ChEKBWFjb250EghvcmlnaW5hbAoICgNkcmMSATEKCgoEbGFuZxICYm4", true),
            track(132_135, "bn.4", false, "ChEKBWFjb250EghvcmlnaW5hbAoKCgRsYW5nEgJibg", false),
            track(132_137, "bn.4", false, "ChEKBWFjb250EghvcmlnaW5hbAoKCgRsYW5nEgJibgoHCgJ2YhIBMQ", false),
        ];
        let right = Some("https://x/bn.4/132135".to_string());
        assert_eq!(choose_sound(&formats_in(list.iter())).unwrap().url, right);
        assert_eq!(choose(&formats_in(list.iter()), None).unwrap().1.unwrap().url, right);
        // The phone's browser passes the id without the tags.
        list.truncate(2);
        list.push(json!({"itag": 140, "mimeType": "audio/mp4", "url": "https://x/own", "bitrate": 1, "audioTrack": {"id": "bn.4", "audioIsDefault": false}}));
        assert_eq!(choose_sound(&formats_in(list.iter())).unwrap().url.as_deref(), Some("https://x/own"));
        // No original named: the default, as before.
        list.truncate(2);
        assert!(choose_sound(&formats_in(list.iter())).unwrap().url.unwrap().contains("en-US.10"));
    }

    #[test]
    fn a_dub_is_taken_when_asked_for() {
        let track = |id: &str, name: &str, drc: bool| {
            let mut f = fmt(140, "audio/mp4; codecs=\"mp4a.40.2\"", 0, 0, if drc { 9 } else { 5 });
            f["audioTrack"] = json!({"id": id, "displayName": name, "audioIsDefault": id == "en-US.10"});
            f["isDrc"] = json!(drc);
            f["url"] = json!(format!("https://x/{id}/{drc}"));
            f
        };
        let list = [
            fmt(137, "video/mp4; codecs=\"avc1\"", 1920, 1080, 4_000_000),
            track("es.10", "Spanish", false),
            track("en-US.10", "English (US)", true),
            track("en-US.10", "English (US)", false),
            track("bn.4", "Bangla original", false),
        ];
        let sound = |lang: &str| {
            let mut f = formats_in(list.iter());
            keep_sound(&mut f, lang).then(|| (choose_sound(&f).unwrap().url.unwrap(), choose(&f, None).unwrap().1.unwrap().url.unwrap()))
        };
        let both = |u: &str| Some((u.to_string(), u.to_string()));
        assert_eq!(sound(""), both("https://x/bn.4/false"));
        assert_eq!(sound("bn"), both("https://x/bn.4/false"));
        assert_eq!(sound("en-US"), both("https://x/en-US.10/false"));
        assert_eq!(sound("en"), both("https://x/en-US.10/false"));
        assert_eq!(sound("fr"), None);
        let named = |v: Vec<(String, String)>| v.into_iter().map(|(a, b)| format!("{a}={b}")).collect::<Vec<_>>();
        assert_eq!(named(tracks_in(&formats_in(list.iter()))), ["bn=Bangla original", "en-US=English (US)", "es=Spanish"]);
        // One sound only: nothing to choose.
        assert!(tracks_in(&formats_in(list[..2].iter())).is_empty());
        let opts = EngineOpts { quality_pref: "mp3 +lang=en-US@part=1-9".into(), ..Default::default() };
        assert_eq!(asked(&opts), ("mp3".to_string(), "en-US".to_string()));
    }

    #[test]
    fn shorts_are_measured_by_their_width() {
        let f: Vec<Format> = [fmt(136, "video/mp4", 720, 1280, 1), fmt(137, "video/mp4", 1080, 1920, 1), fmt(140, "audio/mp4", 0, 0, 1)]
            .iter()
            .filter_map(Format::of)
            .collect();
        assert_eq!(choose(&f, Some(720)).unwrap().0.itag, 136);
    }

    #[test]
    fn ad_wait_sums_start_ads_and_honours_skip() {
        let p = json!({"adPlacements": [
            {"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": "AD_PLACEMENT_KIND_START"}},
              "renderer": {"instreamVideoAdRenderer": {"playerVars": "length_seconds=6&x=1"}}}},
            {"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": "AD_PLACEMENT_KIND_MILLISECONDS"}},
              "renderer": {"instreamVideoAdRenderer": {"playerVars": "length_seconds=30"}}}},
            {"adPlacementRenderer": {"config": {"adPlacementConfig": {"kind": "AD_PLACEMENT_KIND_START"}},
              "renderer": {"instreamVideoAdRenderer": {"playerVars": "length_seconds=30", "skipOffsetMilliseconds": 5000}}}}
        ]});
        assert_eq!(ad_wait(&p), 11);
        assert_eq!(ad_wait(&json!({})), 0);
    }

    #[test]
    fn n_and_signature_are_replaced() {
        let mut solved = Solved::default();
        solved.n.insert("abc".into(), "XYZ".into());
        solved.sig.insert("SIG".into(), "OK".into());
        let f = Format::of(&json!({"itag": 140, "mimeType": "audio/mp4",
            "signatureCipher": "s=SIG&sp=sig&url=https%3A%2F%2Fr.googlevideo.com%2Fvideoplayback%3Fitag%3D140%26n%3Dabc"})).unwrap();
        let u = unlocked(&f, &solved).unwrap();
        assert!(u.contains("n=XYZ") && u.contains("sig=OK") && !u.contains("n=abc"), "{u}");
        assert_eq!(challenges(&[f]), (vec!["abc".to_string()], vec!["SIG".to_string()]));
    }

    #[test]
    fn a_pages_own_player_names_qualities_and_sizes() {
        let page = r#"{"id":"abcdefghijk","title":" A song ","formats":[
            {"itag":137,"mimeType":"video/mp4; codecs=\"avc1.640028\"","width":1920,"height":1080,"bitrate":9,"contentLength":"9000"},
            {"itag":136,"mimeType":"video/mp4; codecs=\"avc1.4d401f\"","width":1280,"height":720,"bitrate":5,"contentLength":"5000"},
            {"itag":140,"mimeType":"audio/mp4; codecs=\"mp4a.40.2\"","bitrate":1,"contentLength":"1000"}]}"#;
        let link = "https://m.youtube.com/watch?v=abcdefghijk";
        assert_eq!(facts_from_page(link, page), Some(("A song".to_string(), vec![1080, 720])));
        assert_eq!(known_size(link, 1080), Some(10000));
        assert_eq!(known_size(link, 720), Some(6000));
        assert_eq!(known_size(link, 0), Some(1000));
        assert!(facts_from_page("https://m.youtube.com/watch?v=zzzzzzzzzzz", page).is_none());
        assert!(facts_from_page(link, "").is_none());
    }

    /// A page YouTube would not show has only its own name in the title.
    #[test]
    fn a_refused_page_has_no_title() {
        assert_eq!(page_title("<title> - YouTube</title>"), None);
        assert_eq!(page_title("<title>- YouTube</title>"), None);
        assert_eq!(page_title("<title>YouTube</title>"), None);
        assert_eq!(page_title("<title>Me at the zoo - YouTube</title>").as_deref(), Some("Me at the zoo"));
    }

    #[test]
    fn page_facts_read_ytcfg() {
        let html = r#"<title>A &amp; B - YouTube</title><script>ytcfg.set({"VISITOR_DATA":"Cgt2","PLAYER_JS_URL":"/s/player/11a45ffb/player_es6.vflset/en_US/base.js","STS":20391});</script>"#;
        let f = page_facts(html);
        assert_eq!(f.visitor.as_deref(), Some("Cgt2"));
        assert_eq!(f.player_path.as_deref(), Some("/s/player/11a45ffb/player_es6.vflset/en_US/base.js"));
        assert_eq!(f.sts, Some(20391));
        assert_eq!(f.title.as_deref(), Some("A & B"));
        assert!(page_facts(r#""PLAYER_JS_URL":"https://evil.example/x.js""#).player_path.is_none());
    }

    #[test]
    fn title_from_player_data_unescapes() {
        let html = r#"var x = {"videoDetails":{"videoId":"a","title":"Café \"Live\""}}"#;
        assert_eq!(page_title(html).as_deref(), Some("Café \"Live\""));
    }

    #[test]
    fn a_title_near_the_4k_cut_never_splits_a_character() {
        // Bangla letters are 3 bytes: whichever byte 4096 lands on, the cut
        // must back up to a whole character instead of panicking.
        for pad in 0..3 {
            let filler = "x".repeat(4096 - 40 + pad);
            let html = format!(r#"{{"videoDetails":{{"videoId":"a","author":"{filler}","title":"মাইকেল বিদ্যাসাগর সংবাদ"}}}}<title>T - YouTube</title>"#);
            let _ = page_title(&html);
        }
        let html = r#"{"videoDetails":{"videoId":"a","title":"মাইকেল বিদ্যাসাগর সংবাদ"}}"#;
        assert_eq!(page_title(html).as_deref(), Some("মাইকেল বিদ্যাসাগর সংবাদ"));
    }

    #[test]
    fn page_title_decodes_json_escapes_and_surrogates() {
        let html = r#"var x = {"videoDetails":{"videoId":"a","title":"Caf\u00e9 \ud83d\ude00 \/ live"}}"#;
        assert_eq!(page_title(html).as_deref(), Some("Café 😀 / live"));
    }

    #[test]
    fn metric_only_titles_are_page_chrome() {
        for t in ["50K views", "6.6K likes", "1,234 subscribers", "no views", "50K VIEWS"] {
            assert!(is_metric_title(t), "{t}");
        }
        for t in ["50k", "6.6k", "50K views of Tokyo", "Song 50K", ""] {
            assert!(!is_metric_title(t), "{t}");
        }
    }

    #[test]
    fn metric_player_title_is_kept_but_fallback_chrome_is_not() {
        let player = json!({"videoDetails": {"title": "50K views"}});
        let facts = PageFacts { title: Some("6.6K likes".into()), ..Default::default() };
        // Player metadata is authoritative: a real video may be titled so.
        assert_eq!(video_title(&player, &facts, "abc123"), "50K views");
        let player = json!({"videoDetails": {"title": "50k"}});
        assert_eq!(video_title(&player, &facts, "abc123"), "50k");
        // With no player title only the fallback is checked for chrome.
        let player = json!({"videoDetails": {}});
        assert_eq!(video_title(&player, &facts, "abc123"), "youtube_abc123");
        let facts = PageFacts { title: Some("A real title".into()), ..Default::default() };
        assert_eq!(video_title(&player, &facts, "abc123"), "A real title");
    }
}
