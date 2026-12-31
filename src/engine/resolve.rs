//! Reading a video page: the app's own readers (YouTube, X, TikTok, Facebook), YouTube's player and signatures.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// A resolved playable stream: the video URL plus an optional companion
/// audio URL (adaptive video-only qualities, merged with ffmpeg on
/// completion — the only way to deliver 1080p+).
pub struct ResolvedMedia {
    pub url: String,
    pub title: String,
    pub pair_url: Option<String>,
}

impl ResolvedMedia {
    pub(crate) fn single(url: String, title: String) -> Self {
        Self { url, title, pair_url: None }
    }
}

/// Read a post with the app's own reader for its site and download its
/// video (and sound) on the app's engine. `Ok(false)`: it could not be read
/// or fetched before any data came, and yt-dlp takes over.
pub(crate) async fn own_social(
    url: &str,
    site: crate::social::Site,
    dest: &mut PathBuf,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
) -> Result<bool> {
    shared.set_phase("Reading the post");
    let sound = wants_audio_only(&opts.quality_pref);
    let mut found = match crate::social::read(url, if sound { "" } else { &opts.quality_pref }, &opts.cookie).await {
        Ok(f) => f,
        // Nobody else can read it either: say why.
        Err(e) if e.is::<crate::social::OnlySignedIn>() => return Err(e),
        Err(e) => {
            shared.set_phase("");
            job_log(&opts.log_key, format!("the app's {} reader could not read the post ({e:#}): yt-dlp takes over", site.name()));
            // A post may as well be text alone: no news about the reader.
            if !crate::social::facebook_only_here(url) {
                crate::crash::reader_failed(site.name(), &format!("{e:#}"));
            }
            return Ok(false);
        }
    };
    // A story's sound alone: yt-dlp does not know stories.
    if sound && found.photos.is_empty() && crate::social::facebook_only_here(url) {
        found.song = found.audio.take();
    }
    if !found.photos.is_empty() || (sound && found.song.is_some()) {
        own_photos(found, dest, opts, shared).await?;
        return Ok(true);
    }
    // A video's sound alone is yt-dlp's work.
    if sound {
        shared.set_phase("");
        return Ok(false);
    }
    job_log(
        &opts.log_key,
        format!(
            "read by the app's own {} reader: {}p{}",
            site.name(),
            found.height,
            if found.audio.is_some() { ", picture and sound apart" } else { "" }
        ),
    );
    if found.thumb.starts_with("http") {
        mutex_guard(&shared.thumb).replace(found.thumb.clone());
    }
    // Named after the post (a page's address is no name), as an MP4.
    let weak = dest.file_name().and_then(|n| n.to_str()).map_or(true, weak_capture_name);
    if opts.allow_rename || weak {
        let mut name = title_filename(&found.title, Some(&dest.with_extension("mp4")));
        if !name.to_ascii_lowercase().ends_with(".mp4") {
            name.push_str(".mp4");
        }
        dest.set_file_name(&name);
        if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
            *dest = crate::model::conflict_free_dest(dest);
        }
        if let Some(n) = dest.file_name() {
            mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().to_string());
        }
    }
    let mut o = opts.clone();
    o.referer = found.referer.clone();
    // Only the cookies the reader says the video's server wants: the
    // browser's are for the site, not its CDN.
    o.cookie = found.cookie.clone();
    shared.set_phase(PHASE_APP_ENGINE);
    match download_adaptive(found.video, found.audio, dest.clone(), connections, o, shared.clone()).await {
        Ok(()) => Ok(true),
        Err(e) if shared.cancelled.load(Ordering::SeqCst) => Err(e),
        Err(e) if shared.downloaded.load(Ordering::SeqCst) > 0 => Err(e),
        Err(e) => {
            job_log(&opts.log_key, format!("the {} video could not be fetched ({e:#}): yt-dlp takes over", site.name()));
            crate::crash::reader_failed(site.name(), &format!("the video's link failed: {e:#}"));
            shared.set_phase("");
            shared.total.store(0, Ordering::SeqCst);
            shared.has_total.store(false, Ordering::SeqCst);
            Ok(false)
        }
    }
}

/// "Holiday" of "Holiday.mp4"; "Version 1.2" stays whole.
fn without_media_ext(name: &str) -> &str {
    match name.rsplit_once('.') {
        Some((s, e)) if !s.is_empty() && ["mp4", "mkv", "webm", "jpg", "jpeg", "png", "webp", "mp3", "m4a", "aac", "bin", "html", "htm"].contains(&e.to_ascii_lowercase().as_str()) => s,
        _ => name,
    }
}

/// Save a post of pictures: with a song, one video of them (an MP4); without
/// one, each picture. With a sound quality chosen: the song alone.
async fn own_photos(found: crate::social::Found, dest: &mut PathBuf, opts: &EngineOpts, shared: &Arc<SharedState>) -> Result<()> {
    let sound = wants_audio_only(&opts.quality_pref);
    if sound && found.song.is_none() {
        return Err(anyhow!("no song plays with this post: choose its picture"));
    }
    job_log(&opts.log_key, format!("a post of {} picture(s){}", found.photos.len(), if found.song.is_some() { " with a song" } else { "" }));
    mutex_guard(&shared.thumb).replace(found.thumb.clone());
    let client = opts.build_client()?;
    let get = async |link: &str, kind: &str| -> Result<(Vec<u8>, String)> {
        if shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        let mut o = opts.clone();
        o.referer = found.referer.clone();
        o.cookie = String::new();
        let r = o.get(&client, link).timeout(std::time::Duration::from_secs(120)).send().await?.error_for_status()?;
        let mime = r.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("").to_ascii_lowercase();
        if mime.starts_with("text/") {
            return Err(anyhow!("the site sent a page in place of the {kind}"));
        }
        let b = r.bytes().await?.to_vec();
        if b.is_empty() {
            return Err(anyhow!("the site sent an empty {kind}"));
        }
        if shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        shared.downloaded.fetch_add(b.len() as u64, Ordering::SeqCst);
        Ok((b, mime))
    };
    if let Some(dir) = dest.parent() {
        tokio::fs::create_dir_all(dir).await?;
    }
    let now = dest.file_name().and_then(|n| n.to_str()).unwrap_or("").to_string();
    let stem = if opts.allow_rename || weak_capture_name(&now) { sanitize_filename(&found.title) } else { now };
    let stem = without_media_ext(&stem).to_string();
    let folder = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
    let place = |ext: &str, overwrite: bool| {
        let p = folder.join(format!("{stem}.{ext}"));
        if p.exists() && !overwrite { crate::model::conflict_free_dest(&p) } else { p }
    };
    // Written under a working name first: a stop leaves no half file.
    let save = async |to: &std::path::Path, bytes: &[u8]| -> Result<()> {
        let work = to.with_file_name(format!("{}.dcpart", to.file_name().unwrap_or_default().to_string_lossy()));
        tokio::fs::write(&work, bytes).await?;
        if let Err(e) = tokio::fs::rename(&work, to).await {
            let _ = tokio::fs::remove_file(&work).await;
            return Err(anyhow!("could not name the file: {e}"));
        }
        #[cfg(target_os = "android")]
        let _ = crate::android::call("scan", &[&to.to_string_lossy()]);
        Ok(())
    };
    shared.downloaded.store(0, Ordering::SeqCst);
    let done = if sound {
        shared.set_phase("Getting the song");
        let (bytes, _) = get(found.song.as_deref().unwrap_or(""), "song").await?;
        let (ext, label) = if wants_m4a(&opts.quality_pref) { ("m4a", "") } else if wants_aac(&opts.quality_pref) { ("aac", "AAC") } else { ("mp3", "MP3") };
        let to = place(ext, opts.overwrite_existing);
        if label.is_empty() {
            save(&to, &bytes).await?;
        } else {
            if ffmpeg_path().is_none() && !cfg!(target_os = "android") {
                shared.set_phase("Fetching ffmpeg");
                ensure_ffmpeg(&client).await.map_err(|e| anyhow!("{label} needs FFmpeg, and {e:#}; pick M4A to save the sound as it is"))?;
            }
            shared.set_phase(format!("Converting to {label}"));
            let work = unique_work_dir(&to);
            tokio::fs::create_dir_all(&work).await?;
            hide_dir(&work);
            let (from, made) = (work.join("sound.m4a"), work.join(format!("converting.{ext}")));
            let made_it = async {
                tokio::fs::write(&from, &bytes).await?;
                if ext == "aac" { ffmpeg_to_aac(&from, &made, Some(shared)).await? } else { ffmpeg_to_mp3(&from, &made, Some(shared)).await? }
                tokio::fs::rename(&made, &to).await?;
                Ok::<(), anyhow::Error>(())
            }
            .await;
            let _ = tokio::fs::remove_dir_all(&work).await;
            made_it?;
        }
        to
    } else if let Some(video) = match &found.song {
        Some(song) => {
            shared.set_phase("Getting the picture");
            let mut photos = Vec::new();
            for link in &found.photos {
                photos.push(get(link, "picture").await?.0);
            }
            shared.set_phase("Getting the song");
            let song = get(song, "song").await?.0;
            as_video(photos, song, place("mp4", opts.overwrite_existing), opts, shared).await?
        }
        None => None,
    } {
        video
    } else {
        shared.set_phase("Getting the picture");
        let mut first = None;
        for link in &found.photos {
            let (bytes, mime) = get(link, "picture").await?;
            let ext = if mime.contains("png") { "png" } else if mime.contains("webp") { "webp" } else { "jpg" };
            // Only the first may take an old file's place: the others are
            // numbered after it.
            let to = place(ext, opts.overwrite_existing && first.is_none());
            save(&to, &bytes).await?;
            first.get_or_insert(to);
        }
        if let Some(link) = &found.song {
            shared.set_phase("Getting the song");
            let song = async { save(&place("m4a", false), &get(link, "song").await?.0).await };
            // The pictures are here: a song that fails does not undo them.
            if let Err(e) = song.await {
                if shared.cancelled.load(Ordering::SeqCst) {
                    return Err(e);
                }
                job_log(&opts.log_key, format!("the song could not be saved: {e:#}"));
                shared.set_note("the post's song could not be saved".to_string());
            }
        }
        first.ok_or_else(|| anyhow!("this post has no picture"))?
    };
    if let Some(n) = done.file_name() {
        mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().into_owned());
    }
    // The row is about this file; what came in may be several.
    let len = tokio::fs::metadata(&done).await.map(|m| m.len()).unwrap_or(0);
    shared.merged.store(true, Ordering::SeqCst);
    shared.total.store(len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    shared.downloaded.store(len, Ordering::SeqCst);
    shared.set_phase("");
    *dest = done;
    Ok(())
}

/// The post's pictures and song as one video at `to`. None: it could not be
/// made (the row says so), and they are saved as they are.
async fn as_video(photos: Vec<Vec<u8>>, song: Vec<u8>, to: PathBuf, opts: &EngineOpts, shared: &Arc<SharedState>) -> Result<Option<PathBuf>> {
    let work = unique_work_dir(&to);
    tokio::fs::create_dir_all(&work).await?;
    hide_dir(&work);
    if ffmpeg_path().is_none() && !cfg!(target_os = "android") {
        shared.set_phase("Fetching ffmpeg");
    } else {
        shared.set_phase("Making the video");
    }
    let made = async {
        let (sound, video) = (work.join("song.m4a"), work.join("video.mp4"));
        tokio::fs::write(&sound, &song).await?;
        tokio::select! {
            r = super::slides::photo_video(photos, &sound, &work, &video) => r?,
            _ = stopped(shared) => return Err(anyhow!("cancelled")),
        }
        place_joined(&video, &to).await?;
        #[cfg(target_os = "android")]
        let _ = crate::android::call("scan", &[&to.to_string_lossy()]);
        Ok::<(), anyhow::Error>(())
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&work).await;
    match made {
        Ok(()) => Ok(Some(to)),
        Err(e) if shared.cancelled.load(Ordering::SeqCst) => Err(e),
        Err(e) => {
            job_log(&opts.log_key, format!("the video could not be made: {e:#}"));
            shared.set_note("the video could not be made: the picture and the song were saved apart".to_string());
            Ok(None)
        }
    }
}

/// Comes back once the download is paused or removed.
async fn stopped(shared: &Arc<SharedState>) {
    while !shared.cancelled.load(Ordering::SeqCst) {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Try to extract a direct media URL + title from an HTML video page.
/// Handles YouTube watch pages (progressive MP4 streams, else an adaptive
/// video+audio pair for high qualities) plus generic pages via og:video /
/// contentUrl / bare .mp4 links.
pub async fn resolve_media(
    client: &reqwest::Client,
    opts: &EngineOpts,
    page_url: &str,
    shared: &Arc<SharedState>,
) -> Option<ResolvedMedia> {
    // A failed page fetch must not rule out the player API (it only needs
    // the video id), so default to empty HTML instead of bailing.
    let html = opts
        .get(client, page_url)
        .send()
        .await
        .ok()
        .map(|r| async move { r.text().await.ok() });
    let mut html = match html {
        Some(f) => f.await.unwrap_or_default(),
        None => String::new(),
    };
    if html.len() > 8 * 1024 * 1024 {
        html.clear();
    }
    // YouTube bot-check wall: flag it, but keep trying the player API —
    // the wall covers the watch page, not necessarily the API.
    let walled = html.contains("sorry/index") || html.contains("unusual traffic");
    if walled {
        shared.rate_limited.store(true, Ordering::SeqCst);
    }
    if is_youtube_page(page_url) {
        // The app's own reader (TV client + challenge solver): every
        // quality, served whole. Skipped once it failed for this download.
        if youtube_own_reader_allowed(opts) && !shared.youtube_own_failed.load(Ordering::SeqCst) {
            match crate::youtube::resolve(client, opts, page_url, shared).await {
                Ok(hit) => {
                    dbg_resolve("youtube-own", &hit.url);
                    return Some(hit);
                }
                Err(e) => {
                    shared.youtube_own_failed.store(true, Ordering::SeqCst);
                    job_log(&opts.log_key, &format!("the app's YouTube reader could not read the page: {e:#}"));
                }
            }
        }
        // The ways below take whatever sound comes: never in place of the
        // language that was asked for.
        if !opts.extras.lang.is_empty() {
            return None;
        }
        // Player API first: works off the video id alone, even behind the
        // page wall (verified live: ANDROID client returns direct URLs).
        if let Some(vid) = youtube_id(page_url) {
            if let Some(hit) = resolve_youtube_api(client, opts, page_url, &html, &vid).await
            {
                // API success clears the wall flag: this network CAN do it.
                shared.rate_limited.store(false, Ordering::SeqCst);
                return Some(hit);
            }
        }
        if !walled {
            if let Some(hit) = resolve_youtube_full(client, opts, page_url, &html).await {
                dbg_resolve("page-formats", &hit.url);
                return Some(hit);
            }
        }
        return None;
    }
    if walled {
        // Never scrape bot-wall pages for "media links" (they match junk
        // like the sorry-page URL itself, which then fails loudly later).
        return None;
    }
    let hit = resolve_generic(&html, page_url);
    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
        match &hit {
            Some((u, _)) => dbg_resolve("generic", u),
            None => eprintln!("[dbg] resolve: none"),
        }
    }
    hit.map(|(u, t)| ResolvedMedia::single(u, t))
}

pub(crate) fn dbg_resolve(via: &str, url: &str) {
    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
        let host = url::Url::parse(url)
            .map(|u| u.host_str().unwrap_or("?").to_string())
            .unwrap_or_else(|_| "?".to_string());
        eprintln!("[dbg] resolve via={via} host={host} len={}", url.len());
    }
}

/// Extract a YouTube video id from watch/shorts/embed/live/youtu.be URLs.
pub(crate) fn youtube_id(page_url: &str) -> Option<String> {
    let u = url::Url::parse(page_url).ok()?;
    if let Some(id) = u
        .query_pairs()
        .find(|(k, _)| k == "v")
        .map(|(_, v)| v.to_string())
    {
        if !id.is_empty() {
            return Some(id);
        }
    }
    let segs: Vec<&str> = u
        .path_segments()
        .map(|s| s.filter(|x| !x.is_empty()).collect())
        .unwrap_or_default();
    for w in segs.windows(2) {
        if ["shorts", "embed", "live", "v"].contains(&w[0]) && w[1].len() >= 6 {
            return Some(w[1].to_string());
        }
    }
    if segs.len() == 1 && segs[0].len() >= 6 {
        // youtu.be/ID
        return Some(segs[0].to_string());
    }
    None
}

/// youtubei player API: stream URLs even when the watch page embeds none
/// (same endpoint third-party clients use). Verified live against the API:
/// the WEB client is playability-gated on flagged networks while the
/// ANDROID client still returns direct progressive URLs — so ANDROID is
/// tried first, WEB kept as fallback.
pub(crate) async fn resolve_youtube_api(
    client: &reqwest::Client,
    opts: &EngineOpts,
    page_url: &str,
    html: &str,
    video_id: &str,
) -> Option<ResolvedMedia> {
    fn grab(html: &str, key: &str) -> Option<String> {
        let m = format!("\"{key}\":\"");
        let p = html.find(&m)? + m.len();
        let rest = &html[p..];
        let end = rest.find('"')?;
        let s = rest[..end].to_string();
        if s.is_empty() {
            None
        } else {
            Some(s)
        }
    }
    let visitor = grab(html, "visitorData").unwrap_or_default();
    let ver =
        grab(html, "INNERTUBE_CLIENT_VERSION").unwrap_or_else(|| "2.20241201".to_string());
    // ANDROID first (works behind the WEB client's bot wall), then WEB.
    // NOTE: visitorData is only sent when non-empty — an empty value (e.g.
    // from a bot-wall page) makes ANDROID return no streams at all.
    const ANDROID_UA: &str =
        "com.google.android.youtube/20.10.38 (Linux; U; Android 14) gzip";
    let mut android_ctx = serde_json::json!({
        "clientName": "ANDROID",
        "clientVersion": "20.10.38",
        "hl": "en",
        "androidSdkVersion": 34,
    });
    if !visitor.is_empty() {
        android_ctx["visitorData"] = serde_json::Value::String(visitor.clone());
    }
    if let Some(hit) = player_api(client, opts, page_url, video_id, &android_ctx, Some(ANDROID_UA)).await
    {
        dbg_resolve("player-api-android", &hit.url);
        return Some(hit);
    }
    let mut web_ctx = serde_json::json!({
        "clientName": "WEB",
        "clientVersion": ver,
        "hl": "en",
    });
    if !visitor.is_empty() {
        web_ctx["visitorData"] = serde_json::Value::String(visitor);
    }
    if let Some(hit) = player_api(client, opts, page_url, video_id, &web_ctx, None).await {
        dbg_resolve("player-api", &hit.url);
        return Some(hit);
    }
    dbg_resolve("player-api", "<no-stream>");
    None
}

/// Best adaptive pair (video-only + audio, both direct URLs) from an
/// `adaptiveFormats` array: highest video at/below `cap` (closest above
/// when everything exceeds it) plus highest-bitrate audio.
/// Returns (video_score, video_url, audio_url).
pub(crate) fn pick_adaptive_pair(
    arr: &[serde_json::Value],
    cap: Option<u64>,
) -> Option<(u64, String, String)> {
    let mut bv: Option<(u64, String)> = None;
    let mut ba: Option<(u64, String)> = None;
    for f in arr {
        let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
        let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
        if url.is_empty() {
            continue;
        }
        if mime.starts_with("video/") {
            let score = stream_score(f);
            if better_stream(&bv, score, cap) {
                bv = Some((score, url.to_string()));
            }
        } else if mime.starts_with("audio/") {
            let br = f.get("bitrate").and_then(|b| b.as_u64()).unwrap_or(0);
            if ba.as_ref().map(|(b, _)| br > *b).unwrap_or(true) {
                ba = Some((br, url.to_string()));
            }
        }
    }
    let (vs, vu) = bv?;
    let (_, au) = ba?;
    Some((vs, vu, au))
}

/// One player-API call with the given client identity. Only `OK`
/// playability with a direct (non-ciphered) progressive MP4 URL counts —
/// ciphered entries would need a JS decipher challenge we don't run.
pub(crate) async fn player_api(
    client: &reqwest::Client,
    opts: &EngineOpts,
    page_url: &str,
    video_id: &str,
    ctx_client: &serde_json::Value,
    ua_override: Option<&str>,
) -> Option<ResolvedMedia> {
    // Standard UA + referer via our options.
    let mut req = opts
        .post(client, "https://www.youtube.com/youtubei/v1/player?key=AIzaSyAO_FJ2SlqU8Q4STEHLGCilw_Y9_11qcW8&prettyPrint=false");
    if let Some(ua) = ua_override {
        req = req.header(reqwest::header::USER_AGENT, ua);
    }
    let body = serde_json::json!({
        "videoId": video_id,
        "contentCheckOk": true,
        "racyCheckOk": true,
        "context": { "client": ctx_client },
    });
    let resp = req
        .header(reqwest::header::CONTENT_TYPE, "application/json")
        .header(reqwest::header::REFERER, page_url)
        .header(reqwest::header::ORIGIN, "https://www.youtube.com")
        .json(&body)
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let v: serde_json::Value = resp.json().await.ok()?;
    if v
        .pointer("/playabilityStatus/status")
        .and_then(|s| s.as_str())
        != Some("OK")
    {
        return None;
    }
    let title = v
        .pointer("/videoDetails/title")
        .and_then(|t| t.as_str())
        .unwrap_or("youtube_video")
        .to_string();
    let cap = quality_cap(&opts.quality_pref);
    let mut best: Option<(u64, String)> = None;
    if let Some(formats) = v.pointer("/streamingData/formats").and_then(|f| f.as_array()) {
        for f in formats {
            let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            if url.is_empty() || !mime.contains("video/mp4") {
                continue;
            }
            let score = stream_score(f);
            if better_stream(&best, score, cap) {
                best = Some((score, url.to_string()));
            }
        }
    }
    // Adaptive pair (1080p+ live here, never in progressive): use it when
    // the menu asked for quality and it beats progressive, or when there is
    // no progressive stream at all (ciphered-only videos). Default path
    // (no preference) keeps the single progressive file — no ffmpeg needed.
    let pair = v
        .pointer("/streamingData/adaptiveFormats")
        .and_then(|f| f.as_array())
        .and_then(|a| pick_adaptive_pair(a, cap));
    match (best, pair) {
        (Some((ps, _)), Some((vs, vu, au)))
            if cap.is_some() && vs > ps =>
        {
            Some(ResolvedMedia {
                url: with_ratebypass(&vu),
                title: format!("{title}.mp4"),
                pair_url: Some(with_ratebypass(&au)),
            })
        }
        (None, Some((_, vu, au))) => Some(ResolvedMedia {
            url: with_ratebypass(&vu),
            title: format!("{title}.mp4"),
            pair_url: Some(with_ratebypass(&au)),
        }),
        (Some((_, u)), _) => Some(ResolvedMedia::single(
            with_ratebypass(&u),
            format!("{title}.mp4"),
        )),
        (None, None) => None,
    }
}

/// YouTube hands adaptive (DASH) legs out as `gir=yes`: to any non-browser
/// client they expose only roughly their first minute and then 403 — verified
/// live from this machine (varying headers, cookies, a signed-in page fetch
/// and repeated fresh resolves all hit the same wall, while the same URL
/// serves the prefix fine). A gated quality is therefore retried as the muxed
/// progressive file, which YouTube does serve whole. That file tops out at
/// 360p (720p on older uploads), so the saved name records the downgrade
/// instead of quietly handing back a much smaller file as if it were the
/// requested quality.
pub(crate) fn note_youtube_downgrade(
    hit: &ResolvedMedia,
    dest: &mut std::path::PathBuf,
    shared: &SharedState,
) {
    if hit.pair_url.is_some() {
        return; // no progressive stream exists: nothing was downgraded to
    }
    let label = if hit.url.contains("itag=22") {
        "720p"
    } else if hit.url.contains("itag=18") {
        "360p"
    } else {
        return;
    };
    let stem = dest
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    if stem.is_empty() {
        return;
    }
    let ext = dest
        .extension()
        .map(|e| e.to_string_lossy().to_string())
        .unwrap_or_else(|| "mp4".to_string());
    let name = format!("{stem} ({label} - YouTube limit).{ext}");
    dest.set_file_name(&name);
    mutex_guard(&shared.resolved_name).replace(name);
}

/// Direct-URL-only page resolve (legacy behavior, kept for fixtures).
/// Production path is [`resolve_youtube_full`] (adds cipher + `n` handling).
#[allow(dead_code)]
pub(crate) fn resolve_youtube(html: &str) -> Option<(String, String)> {
    let v = yt_player_value(html)?;
    let title = v
        .pointer("/videoDetails/title")
        .and_then(|t| t.as_str())
        .unwrap_or("youtube_video")
        .to_string();
    // Prefer the highest-quality progressive MP4 with a direct URL.
    let mut best: Option<(u64, String)> = None;
    if let Some(formats) = v.pointer("/streamingData/formats").and_then(|f| f.as_array()) {
        for f in formats {
            let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            if url.is_empty() || !mime.contains("video/mp4") {
                continue;
            }
            let score = stream_score(f);
            if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                best = Some((score, url.to_string()));
            }
        }
    }
    best.map(|(_, u)| (with_ratebypass(&u), format!("{title}.mp4")))
}

/// Comparable quality score for a stream entry: the height the *label*
/// promises ("1080p60" → 1080), falling back to dimensions. This matches
/// `quality_cap` exactly (both parse the same labels), so a "1080p" menu
/// pick compares equal to a "1080p60" stream — unlike max(width, height),
/// which scores landscape 1080p as 1920 and would reject it under a 1080
/// cap (downgrading the user to 360p).
pub(crate) fn stream_score(f: &serde_json::Value) -> u64 {
    if let Some(q) = f.get("qualityLabel").and_then(|q| q.as_str()) {
        let digits: String = q.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u64>() {
            if (144..=4320).contains(&n) {
                return n;
            }
        }
    }
    let h = f.get("height").and_then(|h| h.as_u64()).unwrap_or(0);
    if (144..=4320).contains(&h) {
        return h;
    }
    f.get("width")
        .and_then(|w| w.as_u64())
        .unwrap_or(0)
        .max(h)
}

/// Parse a menu quality ("720p", "1080p60") into a height cap. None =
/// no preference (best available).
pub(crate) fn quality_cap(pref: &str) -> Option<u64> {
    let digits: String = pref.trim().chars().take_while(|c| c.is_ascii_digit()).collect();
    let n: u64 = digits.parse().ok()?;
    if (144..=4320).contains(&n) {
        Some(n)
    } else {
        None
    }
}

/// Whether `score` beats the current best under an optional height cap:
/// highest stream at or below the cap wins; when everything exceeds it,
/// the closest (lowest) wins instead of the biggest.
pub(crate) fn better_stream(best: &Option<(u64, String)>, score: u64, cap: Option<u64>) -> bool {
    let Some((b, _)) = best else {
        return true;
    };
    let Some(c) = cap else {
        return score > *b;
    };
    match (score <= c, *b <= c) {
        (true, false) => true,
        (true, true) => score > *b,
        (false, true) => false,
        (false, false) => score < *b,
    }
}

/// YouTube throttles googlevideo streams unless `ratebypass=yes` is set
/// (same trick every downloader uses).
pub(crate) fn with_ratebypass(u: &str) -> String {
    if u.contains("googlevideo.com") && !u.contains("ratebypass=") {
        format!("{u}&ratebypass=yes")
    } else {
        u.to_string()
    }
}

// ---------------------------------------------------------------------------
// YouTube signature decipher (P2.1) + throttle-param fix (P2.2), clean-room.
//
// Page-embedded and some API formats carry `signatureCipher` (a ciphered `s`
// plus the stream `url`) instead of a direct URL, and googlevideo links carry
// a session `n` throttle parameter. The running browser player deciphers both
// with functions from YouTube's PUBLIC player JS (base.js) — the same source
// tools like yt-dlp read. We fetch that JS, extract the classic
// reverse/splice/swap operation chains, and apply them. No IDM code, no
// copied decipher tables: shapes are detected, never hardcoded per version.
// Anything that doesn't match the classic shape is left alone (safe fallback
// to direct URLs + `ratebypass`).

/// One decipher operation: full reverse, drop-first-N, or swap-with-N.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SigOp {
    Reverse,
    Splice(usize),
    Swap(usize),
}

pub(crate) fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

pub(crate) fn player_ops_cache(
) -> &'static std::sync::Mutex<std::collections::HashMap<String, Vec<SigOp>>> {
    static CACHE: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Vec<SigOp>>>,
    > = std::sync::OnceLock::new();
    CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

/// Parse ONE `=function(a){a=a.split("");...return ...join("")}` body at
/// byte offset `p` (start of the `=`). Returns (helper_obj, ops).
pub(crate) fn try_decipher_at(js: &str, p: usize) -> Option<(String, Vec<SigOp>)> {
    let after = js.get(p..)?;
    // Body ends at the `}` closing the function: find `join("")` then `}`.
    let j = after.find("join(\"\")")?;
    let close = after[j..].find('}')? + j;
    let body = after.get(..close)?;
    // Calls live between the split and the return.
    let split_end = body.find(".split(\"\");")? + ".split(\"\");".len();
    let ret_at = body.find("return")?;
    if split_end >= ret_at {
        return None;
    }
    let calls = body.get(split_end..ret_at)?;
    // First call fixes the helper object; every call must share it.
    let mut obj: Option<String> = None;
    let mut methods: Vec<(String, Option<usize>)> = Vec::new();
    for stmt in calls.split(';') {
        let stmt = stmt.trim();
        if stmt.is_empty() {
            continue;
        }
        let paren = stmt.find('(')?;
        let head = stmt[..paren].trim();
        let dot = head.rfind('.')?;
        let (o, m) = (head[..dot].trim(), head[dot + 1..].trim());
        if o.is_empty() || m.is_empty() || !m.chars().all(is_ident_char) {
            return None;
        }
        match &obj {
            Some(known) if known != o => return None,
            _ => obj = Some(o.to_string()),
        }
        let args_raw = stmt[paren + 1..].strip_suffix(')')?;
        let args: Vec<&str> = args_raw.split(',').map(|a| a.trim()).collect();
        if args.is_empty() || args[0] != "a" {
            return None;
        }
        let num = if args.len() >= 2 {
            Some(args[1].parse::<usize>().ok()?)
        } else {
            None
        };
        methods.push((m.to_string(), num));
    }
    let obj = obj?;
    if methods.is_empty() {
        return None;
    }
    // Helper object definition: `OBJ={` (identifier-boundary checked).
    let mut def_at = None;
    let mut search = 0;
    let needle = format!("{obj}={{");
    while let Some(rel) = js[search..].find(needle.as_str()) {
        let abs = search + rel;
        let ok_before = abs
            .checked_sub(1)
            .and_then(|i| js[i..].chars().next())
            .map(|c| !is_ident_char(c))
            .unwrap_or(true);
        if ok_before {
            // Body starts past the full `OBJ={` match (needle includes `=`).
            def_at = Some(abs + needle.len());
            break;
        }
        search = abs + 1;
    }
    let mut d = def_at?;
    // We start INSIDE the object's braces, so the depth starts at 1; the
    // scan ends at the matching close.
    let bytes = js.as_bytes();
    let mut depth = 1usize;
    let mut in_str = false;
    let mut str_q = 0u8;
    let mut esc = false;
    let mut end = None;
    while d < bytes.len() {
        let c = bytes[d];
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == str_q {
                in_str = false;
            }
        } else if c == b'"' || c == b'\'' {
            in_str = true;
            str_q = c;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                end = Some(d);
                break;
            }
        }
        d += 1;
    }
    let obj_body = js.get(def_at?..end?)?;
    // Method kinds from definition bodies.
    let mut kinds: std::collections::HashMap<String, &str> = std::collections::HashMap::new();
    let mut msearch = 0;
    while msearch < obj_body.len() {
        // Skip inter-method separators so `,MB:` parses as `MB`.
        while msearch < obj_body.len()
            && (obj_body[msearch..].starts_with(',') || obj_body[msearch..].starts_with(' '))
        {
            msearch += 1;
        }
        if msearch >= obj_body.len() {
            break;
        }
        // top-level `name:function(` entries
        let rest = &obj_body[msearch..];
        let colon = match rest.find(':') {
            Some(c) => c,
            None => break,
        };
        let name = rest[..colon].trim();
        if name.is_empty() || !name.chars().all(is_ident_char) {
            msearch += colon + 1;
            continue;
        }
        let after_colon = rest[colon + 1..].trim_start();
        if !after_colon.starts_with("function") {
            msearch += colon + 1;
            continue;
        }
        let brace = match after_colon.find('{') {
            Some(b) => b,
            None => break,
        };
        // balanced body
        let bb = after_colon.as_bytes();
        let mut dd = brace;
        let mut dep = 0usize;
        let mut istr = false;
        let mut iq = 0u8;
        let mut iesc = false;
        let mut mend = None;
        while dd < bb.len() {
            let c = bb[dd];
            if istr {
                if iesc {
                    iesc = false;
                } else if c == b'\\' {
                    iesc = true;
                } else if c == iq {
                    istr = false;
                }
            } else if c == b'"' || c == b'\'' {
                istr = true;
                iq = c;
            } else if c == b'{' {
                dep += 1;
            } else if c == b'}' {
                dep -= 1;
                if dep == 0 {
                    mend = Some(dd);
                    break;
                }
            }
            dd += 1;
        }
        let mbody = after_colon.get(brace..mend? + 1).unwrap_or("");
        let mend_abs = mend?;
        let kind = if mbody.contains(".reverse(") {
            "rev"
        } else if mbody.contains(".splice(") {
            "spl"
        } else if mbody.contains("a[0]") && mbody.contains("%a.length") {
            "swp"
        } else {
            msearch += colon + 1 + mend_abs + 1;
            continue;
        };
        kinds.insert(name.to_string(), kind);
        msearch += colon + 1 + mend_abs + 1;
    }
    // Map calls to ops.
    let mut ops = Vec::new();
    for (m, num) in methods {
        match kinds.get(m.as_str()).copied() {
            Some("rev") => ops.push(SigOp::Reverse),
            Some("spl") => ops.push(SigOp::Splice(num?)),
            Some("swp") => ops.push(SigOp::Swap(num?)),
            _ => return None,
        }
    }
    Some((obj, ops))
}

/// All classic-shape decipher candidates in a player JS bundle.
pub(crate) fn decipher_candidates(js: &str) -> Vec<(String, Vec<SigOp>)> {
    let marker = "=function(a){a=a.split(\"\")";
    let mut out = Vec::new();
    let mut base = 0;
    while let Some(rel) = js[base..].find(marker) {
        let p = base + rel;
        if let Some(hit) = try_decipher_at(js, p) {
            out.push(hit);
        }
        base = p + marker.len();
    }
    out
}

/// The signature-decipher operations (first classic candidate).
pub(crate) fn parse_sig_ops(js: &str) -> Option<Vec<SigOp>> {
    decipher_candidates(js).into_iter().next().map(|(_, ops)| ops)
}

/// Best-effort throttle-param fix: a SECOND classic-shape function (not the
/// signature decipher) is the `n` transform on classic players — apply it.
/// Anything else (single candidate, exotic shapes) returns None and the URL
/// keeps its original `n` + `ratebypass`.
pub(crate) fn try_simple_n(js: &str, sig_ops: &[SigOp], n: &str) -> Option<String> {
    let mut cands = decipher_candidates(js).into_iter();
    let _first = cands.next()?;
    for (_, ops) in cands {
        if &ops != sig_ops {
            return Some(apply_sig_ops(n, &ops));
        }
    }
    None
}

pub(crate) fn apply_sig_ops(s: &str, ops: &[SigOp]) -> String {
    let mut v: Vec<char> = s.chars().collect();
    for op in ops {
        match *op {
            SigOp::Reverse => v.reverse(),
            SigOp::Splice(n) => {
                let cut = n.min(v.len());
                v.drain(..cut);
            }
            SigOp::Swap(n) => {
                if v.len() > 1 {
                    let b = n % v.len();
                    if b != 0 {
                        v.swap(0, b);
                    }
                }
            }
        }
    }
    v.into_iter().collect()
}

/// Assemble a usable stream URL from a `signatureCipher` value:
/// `url=<..>&sp=<sig-param>&s=<ciphered>` → deciphered direct URL.
pub(crate) fn decipher_signature_cipher(cipher: &str, ops: &[SigOp]) -> Option<String> {
    let mut url = None;
    let mut sp = String::from("sig");
    let mut sig = None;
    for kv in cipher.split('&') {
        let (k, v) = kv.split_once('=')?;
        match k {
            "url" => url = Some(percent_decode_owned(v)),
            "sp" => {
                let d = percent_decode_owned(v);
                if !d.trim().is_empty() {
                    sp = d;
                }
            }
            "s" => sig = Some(percent_decode_owned(v)),
            _ => {}
        }
    }
    let (u, s) = (url?, sig?);
    if u.is_empty() || s.is_empty() {
        return None;
    }
    let sep = if u.contains('?') { "&" } else { "?" };
    Some(format!("{u}{sep}{sp}={}", apply_sig_ops(&s, ops)))
}

/// `base.js` URL from watch-page HTML (`"jsUrl":"/s/player/…/base.js"`).
pub(crate) fn youtube_player_js_url(html: &str) -> Option<String> {
    for key in ["\"jsUrl\":\"", "\"PLAYER_JS_URL\":\""] {
        if let Some(p) = html.find(key) {
            let rest = &html[p + key.len()..];
            if let Some(end) = rest.find('"') {
                let u = &rest[..end];
                if u.is_empty() {
                    continue;
                }
                if u.starts_with("http") {
                    return Some(u.to_string());
                }
                if u.starts_with('/') {
                    return Some(format!("https://www.youtube.com{u}"));
                }
            }
        }
    }
    None
}

pub(crate) async fn sig_ops_for(
    client: &reqwest::Client,
    opts: &EngineOpts,
    player_url: &str,
) -> Option<Vec<SigOp>> {
    if let Some(hit) = player_ops_cache()
        .lock()
        .ok()
        .and_then(|g| g.get(player_url).cloned())
    {
        return Some(hit);
    }
    let js = opts
        .get(client, player_url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    if js.len() > 4 * 1024 * 1024 {
        return None;
    }
    let ops = parse_sig_ops(&js)?;
    if let Ok(mut g) = player_ops_cache().lock() {
        g.insert(player_url.to_string(), ops.clone());
    }
    Some(ops)
}

/// Fetch player JS text (uncached; callers needing both text + ops fetch
/// once and reuse — the ops cache makes repeat resolves cheap).
pub(crate) async fn player_js_for(
    client: &reqwest::Client,
    opts: &EngineOpts,
    player_url: &str,
) -> Option<String> {
    let js = opts
        .get(client, player_url)
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?
        .text()
        .await
        .ok()?;
    if js.len() > 4 * 1024 * 1024 || js.len() < 1024 {
        return None;
    }
    Some(js)
}

/// Replace a googlevideo `n` throttle value using a simple-shape `n`
/// function from the same player bundle. Returns the URL unchanged when
/// no confident transform exists (never worse than the original).
pub(crate) fn fix_n_param(url: &str, js_text: &str, sig_ops: &[SigOp]) -> String {
    let nval: String = url
        .split(['?', '&'])
        .filter_map(|kv| kv.strip_prefix("n="))
        .next()
        .unwrap_or("")
        .to_string();
    if nval.is_empty() {
        return url.to_string();
    }
    match try_simple_n(js_text, sig_ops, &nval) {
        Some(fixed) if fixed != nval => {
            url.replacen(&format!("n={nval}"), &format!("n={fixed}"), 1)
        }
        _ => url.to_string(),
    }
}

/// Extract the player-response JSON value from watch-page HTML.
pub(crate) fn yt_player_value(html: &str) -> Option<serde_json::Value> {
    let marker = "ytInitialPlayerResponse = ";
    let start = html.find(marker)? + marker.len();
    let bytes = html.as_bytes();
    let mut i = start;
    while i < bytes.len() && bytes[i] != b'{' {
        i += 1;
    }
    if i >= bytes.len() {
        return None;
    }
    let obj_start = i;
    let mut depth = 0usize;
    let mut in_str = false;
    let mut esc = false;
    while i < bytes.len() {
        let c = bytes[i];
        if in_str {
            if esc {
                esc = false;
            } else if c == b'\\' {
                esc = true;
            } else if c == b'"' {
                in_str = false;
            }
        } else if c == b'"' {
            in_str = true;
        } else if c == b'{' {
            depth += 1;
        } else if c == b'}' {
            depth -= 1;
            if depth == 0 {
                break;
            }
        }
        i += 1;
    }
    if depth != 0 {
        return None;
    }
    serde_json::from_str(&html[obj_start..=i]).ok()
}

/// Full page-path resolve: direct progressive MP4 first, then ciphered
/// formats via player-JS decipher (P2.1), with throttle-param fix (P2.2).
pub(crate) async fn resolve_youtube_full(
    client: &reqwest::Client,
    opts: &EngineOpts,
    _page_url: &str,
    html: &str,
) -> Option<ResolvedMedia> {
    let v = yt_player_value(html)?;
    let title = v
        .pointer("/videoDetails/title")
        .and_then(|t| t.as_str())
        .unwrap_or("youtube_video")
        .to_string();
    // Direct progressive MP4 (highest at/below the menu quality when set).
    let cap = quality_cap(&opts.quality_pref);
    let mut best: Option<(u64, String)> = None;
    if let Some(formats) = v.pointer("/streamingData/formats").and_then(|f| f.as_array()) {
        for f in formats {
            let url = f.get("url").and_then(|u| u.as_str()).unwrap_or("");
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            if url.is_empty() || !mime.contains("video/mp4") {
                continue;
            }
            let score = stream_score(f);
            if better_stream(&best, score, cap) {
                best = Some((score, url.to_string()));
            }
        }
    }
    // Player JS (once) for cipher + n handling.
    let player_url = youtube_player_js_url(html);
    let mut js_text: Option<String> = None;
    let mut ops: Option<Vec<SigOp>> = None;
    if player_url.is_some() {
        let pu = player_url.as_deref().unwrap();
        ops = sig_ops_for(client, opts, pu).await;
        if ops.is_some() {
            js_text = player_js_for(client, opts, pu).await;
        }
    }
    if let Some((_, u)) = &best {
        let u = match (&js_text, &ops) {
            (Some(t), Some(o)) => fix_n_param(u, t, o),
            _ => u.clone(),
        };
        // A requested high quality may still live in adaptive-only: pair it
        // (same rule as the player-API path) instead of silently dropping to
        // a small progressive file.
        if cap.is_some() {
            if let Some(adaptive) = v.pointer("/streamingData/adaptiveFormats").and_then(|f| f.as_array()) {
                if let Some((vs, vu, au)) = pick_adaptive_pair(adaptive, cap) {
                    if vs > best.map(|(s, _)| s).unwrap_or(0) {
                        let vu = match (&js_text, &ops) {
                            (Some(t), Some(o)) => fix_n_param(&vu, t, o),
                            _ => vu,
                        };
                        return Some(ResolvedMedia {
                            url: with_ratebypass(&vu),
                            title: format!("{title}.mp4"),
                            pair_url: Some(with_ratebypass(&au)),
                        });
                    }
                }
            }
        }
        return Some(ResolvedMedia::single(
            with_ratebypass(&u),
            format!("{title}.mp4"),
        ));
    }
    // Ciphered progressive MP4: decipher via player ops.
    let (ops, js_text) = match (ops, js_text) {
        (Some(o), Some(t)) => (o, t),
        _ => return None,
    };
    let mut cbest: Option<(u64, String)> = None;
    if let Some(formats) = v.pointer("/streamingData/formats").and_then(|f| f.as_array()) {
        for f in formats {
            let cipher = f.get("signatureCipher").and_then(|u| u.as_str()).unwrap_or("");
            let mime = f.get("mimeType").and_then(|m| m.as_str()).unwrap_or("");
            if cipher.is_empty() || !mime.contains("video/mp4") {
                continue;
            }
            let Some(u) = decipher_signature_cipher(cipher, &ops) else {
                continue;
            };
            let score = stream_score(f);
            if better_stream(&cbest, score, cap) {
                cbest = Some((score, u));
            }
        }
    }
    cbest.map(|(_, u)| {
        let u = fix_n_param(&u, &js_text, &ops);
        ResolvedMedia::single(with_ratebypass(&u), format!("{title}.mp4"))
    })
}

/// Display-only progress of one HLS segment for Part Info: bytes so far, and
/// its real size once complete (`total`).
pub(crate) fn set_segment_progress(shared: &SharedState, idx: usize, done: u64, total: Option<u64>) {
    if let Ok(mut g) = shared.part_total.lock() {
        if let Some(slot) = g.get_mut(idx) {
            match total {
                Some(t) => *slot = (0, t.max(1) - 1),
                // Still arriving: an estimate the segment has outgrown would
                // read as "Finished", so keep the total just past the bytes.
                None if done > 0 && done >= slot.1 + 1 => *slot = (0, done),
                None => {}
            }
        }
    }
    if let Ok(mut g) = shared.part_done.lock() {
        if let Some(slot) = g.get_mut(idx) {
            *slot = done;
        }
    }
}
