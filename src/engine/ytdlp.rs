//! Downloading through yt-dlp: formats, cookies, progress lines and the finished-file checks.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Write the row's captured browser cookies as a Netscape cookie jar (what
/// `--cookies` reads), so yt-dlp inherits the signed-in YouTube session
/// without touching the browser's locked profile database. Removed after the
/// run, so no credentials linger on disk.
pub(crate) struct CookieJar(pub(crate) PathBuf);
impl Drop for CookieJar {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}
pub(crate) async fn write_cookie_jar(cookie: &str, domain: &str) -> Result<Option<CookieJar>> {
    if cookie.trim().is_empty() {
        return Ok(None);
    }
    let mut body = String::from("# Netscape HTTP Cookie File\n");
    for part in cookie.split(';') {
        let Some((name, value)) = part.trim().split_once('=') else {
            continue;
        };
        let name = name.trim();
        let bad = |s: &str| s.contains(['\t', '\n', '\r']);
        if name.is_empty() || bad(name) || bad(value) {
            continue;
        }
        body.push_str(&format!("{domain}\tTRUE\t/\tFALSE\t0\t{name}\t{value}\n"));
    }
    if body.lines().count() == 1 {
        return Ok(None);
    }
    static NEXT: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let tag = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "download_craft_cookies_{}_{tag}.txt",
            std::process::id()
        ));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        match options.open(&path) {
            Ok(mut f) => {
                let jar = CookieJar(path);
                std::io::Write::write_all(&mut f, body.as_bytes())?;
                return Ok(Some(jar));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(anyhow!("Could not create a private cookie file"))
}

/// yt-dlp format expression for a menu preference: the best video at or below
/// the asked height plus the best audio, merged to mp4 by
/// `--merge-output-format`.
///
/// **Quality comes before the container, deliberately.** Asking for
/// `bv*[height<=720][ext=mp4]` first meant that on an upload whose 720p exists
/// only as VP9 - which is most modern YouTube uploads - that tier had no match
/// at 720p and yt-dlp took the best *mp4* stream instead: 360p. A "720p" pick
/// quietly downloaded 360p. Remuxing VP9/AV1 into mp4 costs nothing and keeps
/// the resolution the user asked for.
///
/// `can_merge` (is there an ffmpeg?) picks the strategy: with ffmpeg the
/// adaptive video+audio legs are merged; without one, asking for a merge only
/// makes yt-dlp write two unplayable files, so the cap moves to the best
/// *muxed* format at or below it - the highest quality a single file can be.
///
/// The audio tier prefers m4a: the merge output is mp4, and Opus in mp4 is the
/// one combination players still object to.
pub(crate) fn ytdlp_format_with(pref: &str, can_merge: bool) -> String {
    // HDR asked for ("2160p60 HDR"): the HDR video at or below the height
    // first, the usual choice when the video has none.
    if wants_hdr(pref) && can_merge {
        let h = quality_cap(pref).unwrap_or(4320);
        return format!("bv*[height<={h}][dynamic_range^=HDR]+ba/{}", ytdlp_format_with(&pref.to_ascii_lowercase().replace("hdr", ""), true));
    }
    match (quality_cap(pref), can_merge) {
        (Some(h), true) => format!(
            "bv*[height<={h}]+ba[ext=m4a]/bv*[height<={h}]+ba/b[height<={h}]/bv*+ba/b"
        ),
        (Some(h), false) => format!("b[height<={h}]/b"),
        (None, true) => "bv*+ba[ext=m4a]/bv*+ba/b".to_string(),
        (None, false) => "b".to_string(),
    }
}

/// The format with the video extras applied: "most compatible" asks for
/// H.264 video and AAC sound first, a sound language asks for that track
/// first; each falls back to the plain choice when the video has none.
pub(crate) fn with_extras(format: String, pref: &str, x: &VideoExtras, can_merge: bool) -> String {
    let mut f = format;
    if x.compat && can_merge {
        let cap = quality_cap(pref).map(|h| format!("[height<={h}]")).unwrap_or_default();
        f = format!("bv*[vcodec^=avc1]{cap}+ba[acodec^=mp4a]/b[vcodec^=avc1][acodec^=mp4a]{cap}/{f}");
    }
    if x.av1 && can_merge {
        let cap = quality_cap(pref).map(|h| format!("[height<={h}]")).unwrap_or_default();
        f = format!("bv*[vcodec^=av01]{cap}+ba[acodec^=mp4a]/bv*[vcodec^=av01]{cap}+ba/{f}");
    }
    if !x.lang.is_empty() {
        f = with_lang(&f, &x.lang);
    }
    f
}

/// The format asking for the sound in language `l` first, then as it was.
pub(crate) fn with_lang(f: &str, l: &str) -> String {
    let has = format!("ba[language^={l}]");
    let tagged: Vec<String> = if f.starts_with("ba") {
        // The sound alone: each of its choices in that language.
        f.split('/').filter_map(|c| c.strip_prefix("ba").map(|rest| format!("{has}{rest}"))).collect()
    } else {
        f.split('/').filter(|c| c.contains("+ba")).map(|c| c.replace("+ba", &format!("+{has}"))).collect()
    };
    if tagged.is_empty() { f.to_string() } else { format!("{}/{f}", tagged.join("/")) }
}

/// Whether the sound yt-dlp took (`got`) is not in the language asked for.
pub(crate) fn sound_missing(asked: &str, got: Option<&str>) -> bool {
    let family = |l: &str| l.split('-').next().unwrap_or("").to_ascii_lowercase();
    !asked.is_empty() && !got.is_some_and(|g| g.split('+').any(|g| family(g) == family(asked)))
}

fn note_sound(asked: &str, info: &serde_json::Value, shared: &SharedState) {
    if sound_missing(asked, info.get("language").and_then(|v| v.as_str())) {
        shared.set_note(format!("no sound in \"{asked}\" was found: the video's usual sound was taken"));
    }
}

/// A menu quality that asks for HDR ("2160p60 HDR").
pub(crate) fn wants_hdr(pref: &str) -> bool {
    pref.to_ascii_lowercase().contains("hdr")
}

/// Vimeo can expose a video-only media playlist as an otherwise valid
/// format. Require a real audio leg or a muxed format with an audio codec.
pub(crate) fn audio_required_format(pref: &str, can_merge: bool) -> String {
    match (quality_cap(pref), can_merge) {
        (Some(h), true) => format!("bv[height<={h}]+ba[ext=m4a]/bv[height<={h}]+ba/b[height<={h}][acodec!=none]/bv+ba/b[acodec!=none]"),
        (Some(h), false) => format!("b[height<={h}][acodec!=none]/b[acodec!=none]"),
        (None, true) => "bv+ba[ext=m4a]/bv+ba/b[acodec!=none]".to_string(),
        (None, false) => "b[acodec!=none]".to_string(),
    }
}

pub(crate) fn hls_external_audio(text: &str) -> bool {
    text.lines().filter(|line| line.trim().starts_with("#EXT-X-MEDIA:")).any(|line| {
        let attrs = hls_key_attrs(line.trim());
        hls_attr(&attrs, "TYPE").map(|t| t.eq_ignore_ascii_case("AUDIO")).unwrap_or(false)
            && hls_attr(&attrs, "URI").map(|u| !u.is_empty()).unwrap_or(false)
    })
}

pub(crate) fn completed_media_check(json: &str, expected_secs: u64, require_audio: bool) -> Result<()> {
    let value: serde_json::Value = serde_json::from_str(json)?;
    let has_audio = ffprobe_has_audio(json)?;
    let number = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64());
    let duration = value.get("format").and_then(|v| v.get("duration")).and_then(number)
        .or_else(|| value.get("streams").and_then(|v| v.as_array()).and_then(|s|
            s.iter().filter_map(|v| v.get("duration").and_then(number)).filter(|d| d.is_finite()).reduce(f64::max)));
    completed_facts_check(duration, has_audio, expected_secs, require_audio)
}

/// The finished file against what the source promised: its sound, and a
/// length no shorter than the player's (3 % / at least 2 s of slack).
pub(crate) fn completed_facts_check(duration: Option<f64>, has_audio: bool, expected_secs: u64, require_audio: bool) -> Result<()> {
    if require_audio && !has_audio {
        return Err(anyhow!("downloaded media has no audio track, although the source includes audio — capture the full master playlist or player page"));
    }
    if expected_secs > 0 {
        let duration = duration
            .filter(|d| d.is_finite() && *d > 0.0)
            .ok_or_else(|| anyhow!("could not verify the finished media duration"))?;
        let expected = expected_secs as f64;
        let tolerance = (expected * 0.03).max(2.0).min(expected * 0.25);
        if duration < expected - tolerance {
            return Err(anyhow!("incomplete media: downloaded {duration:.1}s but the player/source reports {expected_secs}s — capture the full master playlist or player page"));
        }
    }
    Ok(())
}

pub(crate) async fn verify_completed_media(dest: &std::path::Path, shared: &Arc<SharedState>) -> Result<()> {
    let resolved = mutex_guard(&shared.resolved_name).clone();
    let actual = resolved.map(|name| dest.with_file_name(name)).unwrap_or_else(|| dest.to_path_buf());
    // DRM media (Widevine/PlayReady/FairPlay) arrives with its samples
    // encrypted: the file "finishes" but has no picture or sound anywhere.
    // Say so plainly instead of keeping a file that never plays. The
    // protection is never worked around.
    let probe = actual.clone();
    if tokio::task::spawn_blocking(move || mp4_encrypted(&probe)).await.unwrap_or(false) {
        let _ = std::fs::remove_file(&actual);
        return Err(anyhow!("this video is DRM-protected (encrypted), so it can't be downloaded — a saved copy has no picture or sound; the file was removed"));
    }
    let expected = shared.expected_duration.load(Ordering::SeqCst);
    let audio = shared.expects_audio.load(Ordering::SeqCst);
    if expected == 0 && !audio { return Ok(()); }
    // The app's own reader first (MP4/MOV/MKV/WebM headers), when it knows
    // everything this check needs.
    if let Some(f) = own_facts(&actual).await.filter(|f| expected == 0 || f.duration.is_some()) {
        return completed_facts_check(f.duration, f.has_audio, expected, audio);
    }
    let Some(exe) = ffprobe_path() else {
        // No ffprobe (new installs no longer fetch it): ffmpeg reads the
        // same facts. Only a certain shortfall fails the download; an
        // answer it cannot read leaves the file as it is, as before.
        match ffmpeg_facts(&actual).await {
            Some(f) if (!audio || f.audio_known) && (expected == 0 || f.duration.is_some()) => {
                return completed_facts_check(f.duration, f.has_audio, expected, audio);
            }
            _ => shared.set_note("finished media could not be checked for duration/audio".to_string()),
        }
        return Ok(());
    };
    let mut cmd = tokio::process::Command::new(exe);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.args(["-v", "error", "-show_entries", "format=duration:stream=codec_type,duration", "-of", "json"])
        .arg(actual).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await
        .map_err(|_| anyhow!("finished media verification timed out"))??;
    if !out.status.success() { return Err(anyhow!("could not inspect the finished media file")); }
    completed_media_check(&String::from_utf8_lossy(&out.stdout), expected, audio)
}

/// True when an MP4/M4A/fragmented-MP4 file's tracks are encrypted (CENC:
/// `encv`/`enca`/`encs`/`enct` sample entries in `moov`). Only the box tree is
/// walked, never the media bytes, so a chance byte pattern in `mdat` cannot
/// trip it. Anything that is not ISO-BMFF is "not encrypted".
pub(crate) fn mp4_encrypted(path: &std::path::Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let Ok(len) = f.metadata().map(|m| m.len()) else { return false };
    let mut pos = 0u64;
    let mut first = true;
    while pos + 8 <= len {
        let mut h = [0u8; 16];
        if f.seek(SeekFrom::Start(pos)).is_err() || f.read_exact(&mut h[..8]).is_err() { return false; }
        let kind = [h[4], h[5], h[6], h[7]];
        let (size, head) = match u32::from_be_bytes([h[0], h[1], h[2], h[3]]) {
            0 => (len - pos, 8u64),
            1 => {
                if f.read_exact(&mut h[8..16]).is_err() { return false; }
                (u64::from_be_bytes([h[8], h[9], h[10], h[11], h[12], h[13], h[14], h[15]]), 16)
            }
            n => (n as u64, 8),
        };
        if size < head || pos + size > len {
            return false;
        }
        if first {
            // An ISO-BMFF file opens with one of these; anything else is not one.
            if !matches!(&kind, b"ftyp" | b"styp" | b"moov" | b"free" | b"skip" | b"wide") { return false; }
            first = false;
        }
        if &kind == b"moov" {
            let n = (size - head).min(64 << 20) as usize;
            let mut body = vec![0u8; n];
            if f.read_exact(&mut body).is_err() { return false; }
            return iso_boxes_encrypted(&body, 0);
        }
        pos += size;
    }
    false
}

pub(crate) fn iso_boxes_encrypted(data: &[u8], depth: u32) -> bool {
    if depth > 8 { return false; }
    let mut i = 0usize;
    while i + 8 <= data.len() {
        let size = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        let kind = &data[i + 4..i + 8];
        if size < 8 || i + size > data.len() { return false; }
        let body = &data[i + 8..i + size];
        match kind {
            b"encv" | b"enca" | b"encs" | b"enct" => return true,
            b"trak" | b"mdia" | b"minf" | b"stbl" => {
                if iso_boxes_encrypted(body, depth + 1) { return true; }
            }
            // Sample descriptions: version/flags + entry count, then entries.
            b"stsd" if body.len() > 8 => {
                if iso_boxes_encrypted(&body[8..], depth + 1) { return true; }
            }
            _ => {}
        }
        i += size;
    }
    false
}

pub(crate) fn ffprobe_has_audio(json: &str) -> Result<bool> {
    let data: serde_json::Value = serde_json::from_str(json)?;
    let streams = data.get("streams").and_then(|v| v.as_array())
        .ok_or_else(|| anyhow!("ffprobe returned no stream list"))?;
    Ok(streams.iter().any(|s| s.get("codec_type").and_then(|v| v.as_str()) == Some("audio")))
}

/// The app's own header reader, off the async threads.
pub(crate) async fn own_facts(path: &std::path::Path) -> Option<crate::mediainfo::MediaFacts> {
    let p = path.to_path_buf();
    tokio::task::spawn_blocking(move || crate::mediainfo::read(&p)).await.ok().flatten()
}

/// What `ffmpeg -i` prints about a file (used when there is no ffprobe and
/// the app's own reader does not know the file).
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FfmpegFacts {
    pub(crate) duration: Option<f64>,
    pub(crate) has_audio: bool,
    /// The stream list was read, so `has_audio` is an answer.
    pub(crate) audio_known: bool,
    /// The first video stream: codec, size, whether it is cover art.
    pub(crate) video: Option<(String, Option<(f64, f64)>, bool)>,
}

impl FfmpegFacts {
    pub(crate) fn resolution(&self) -> Option<String> {
        let (codec, size, attached) = self.video.as_ref()?;
        if *attached || is_still_image_codec(codec) {
            return None;
        }
        let (w, h) = (*size)?;
        resolution_label(Some(w), Some(h))
    }
}

pub(crate) async fn ffmpeg_facts(path: &std::path::Path) -> Option<FfmpegFacts> {
    let exe = ffmpeg_path()?;
    let mut cmd = tokio::process::Command::new(exe);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.args(["-hide_banner", "-nostdin", "-i"]).arg(path)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    // `ffmpeg -i` alone exits with an error ("no output file"): the facts
    // are in what it printed.
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await.ok()?.ok()?;
    parse_ffmpeg_facts(&String::from_utf8_lossy(&out.stderr))
}

/// Read `ffmpeg -i`'s report: "Duration: 00:12:34.56," and the
/// "Stream #0:1...: Audio:/Video:" lines.
pub(crate) fn parse_ffmpeg_facts(text: &str) -> Option<FfmpegFacts> {
    let mut f = FfmpegFacts::default();
    let mut saw_input = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with("Input #") {
            saw_input = true;
        }
        if let Some(rest) = l.strip_prefix("Duration: ") {
            let t = rest.split(',').next().unwrap_or("").trim();
            let parts: Vec<f64> = t.split(':').filter_map(|p| p.parse::<f64>().ok()).collect();
            if parts.len() == 3 {
                let secs = parts[0] * 3600.0 + parts[1] * 60.0 + parts[2];
                if secs.is_finite() && secs > 0.0 {
                    f.duration = Some(secs);
                }
            }
        }
        if l.starts_with("Stream #") {
            f.audio_known = true;
            if l.contains(": Audio: ") {
                f.has_audio = true;
            }
            if f.video.is_none() {
                if let Some((_, rest)) = l.split_once(": Video: ") {
                    let codec = rest.split(|c: char| c == ' ' || c == ',').next().unwrap_or("").to_ascii_lowercase();
                    let size = rest.split(", ").find_map(|tok| {
                        let word = tok.split_whitespace().next()?;
                        let (w, h) = word.split_once('x')?;
                        Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))
                    });
                    f.video = Some((codec, size, l.contains("(attached pic)")));
                }
            }
        }
    }
    saw_input.then_some(f)
}

pub(crate) async fn verify_vimeo_audio(dest: &std::path::Path) -> Result<()> {
    // Strict format selection is always active; additionally inspect the
    // finished file: the app's own reader, else ffprobe, else ffmpeg.
    let no_audio = || Err(anyhow!("Vimeo download has no audio track — capture the full master manifest or Vimeo player URL instead of a video-only playlist"));
    if let Some(f) = own_facts(dest).await {
        return if f.has_audio { Ok(()) } else { no_audio() };
    }
    let Some(exe) = ffprobe_path() else {
        return match ffmpeg_facts(dest).await {
            Some(f) if f.audio_known && !f.has_audio => no_audio(),
            _ => Ok(()),
        };
    };
    let mut cmd = tokio::process::Command::new(exe);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    cmd.args(["-v", "error", "-show_entries", "stream=codec_type", "-of", "json"])
        .arg(dest).stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    let out = tokio::time::timeout(std::time::Duration::from_secs(20), cmd.output()).await
        .map_err(|_| anyhow!("Vimeo audio verification timed out"))??;
    if !out.status.success() { return Err(anyhow!("could not verify the downloaded Vimeo audio")); }
    if !ffprobe_has_audio(&String::from_utf8_lossy(&out.stdout))? {
        return Err(anyhow!("Vimeo download has no audio track — capture the full master manifest or Vimeo player URL instead of a video-only playlist"));
    }
    Ok(())
}

/// [`ytdlp_format_with`] with the merge capability of this machine.
pub(crate) fn ytdlp_format(pref: &str) -> String {
    ytdlp_format_with(pref, ffmpeg_path().is_some())
}

/// Hand a YouTube link to yt-dlp: it speaks the browser-only SABR protocol
/// that gates 1080p+ (plain HTTP sees only the stream's first ~minute, then
/// 403 forever) and merges the legs itself. Progress lines keep the row and
/// the progress window live; cancelling kills the child.
/// Marker in front of every progress line yt-dlp prints.
///
/// `--progress-template [TYPES:]TEMPLATE` keeps only the template text, so the
/// type cannot be used as the marker the reader looks for - which is exactly
/// why a yt-dlp download used to show no progress at all while the transfer
/// ran at full speed: the line `@1024/NA` never matched `download:@`.
pub(crate) const PROGRESS_MARK: &str = "dcp@";

/// The `--progress-template` value: `bytes done | size | size estimate | rate`
/// plus the chosen format's own info fields (`height | width | format id |
/// video codec`), so the app can report the resolution actually being fetched
/// instead of the browser's guess.
///
/// The codec is part of it because a frame size is not a resolution: a photo
/// post's format carries the picture's pixel size in the same fields a video
/// uses, and an audio leg carries none at all. Only a leg with a real video
/// codec has a resolution to report.
///
/// `total_bytes` is `NA` until the response headers are in, and stays `NA`
/// forever for some formats (DASH/HLS fragments), which is what the estimate
/// covers.
pub(crate) fn ytdlp_progress_template() -> String {
    format!(
        "download:{PROGRESS_MARK}%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(info.height)s|%(info.width)s|%(info.format_id)s|%(info.vcodec)s|%(progress.fragment_index)s|%(progress.fragment_count)s"
    )
}

/// Stable small id for a format id string (legs of a merged download differ).
pub(crate) fn format_key(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let s = s.trim();
    if s.is_empty() || s == "NA" {
        return 0;
    }
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish().max(1)
}

/// One progress line, parsed. A field is `None` when yt-dlp printed `NA`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct YtdlpProgress {
    pub(crate) done: Option<f64>,
    pub(crate) total: Option<f64>,
    pub(crate) estimate: Option<f64>,
    pub(crate) speed: Option<f64>,
    /// Frame height of the format being downloaded (NA for an audio-only leg).
    pub(crate) height: Option<f64>,
    /// Frame width, same caveat.
    pub(crate) width: Option<f64>,
    /// Whether this leg carries real video. False for an audio-only leg, for a
    /// photo format (which has a frame size but no video) and when yt-dlp
    /// cannot say. Only a video leg has a resolution to show.
    pub(crate) video: bool,
    /// [`format_key`] of the format being fetched (0 = unknown): a change is
    /// the only reliable sign that the next leg of a merged download began.
    pub(crate) format: u64,
    /// Fragment index/count of a fragmented (HLS/DASH) transfer.
    pub(crate) frag_index: Option<f64>,
    pub(crate) frag_count: Option<f64>,
}

/// Read a progress line, or `None` when this line is not one.
pub(crate) fn parse_progress_line(line: &str) -> Option<YtdlpProgress> {
    // Searched for rather than prefix-matched: the first line of a stream can
    // carry a stray carriage return, and yt-dlp interleaves other messages.
    let at = line.find(PROGRESS_MARK)?;
    let mut field = line[at + PROGRESS_MARK.len()..].split('|');
    let num = |v: Option<&str>| v.map(str::trim).and_then(|v| v.parse::<f64>().ok());
    let done = num(field.next());
    let total = num(field.next());
    let estimate = num(field.next());
    let speed = num(field.next());
    let height = num(field.next());
    let width = num(field.next());
    let format = field.next().map(format_key).unwrap_or(0);
    // The codec decides whether the frame size means anything.
    let video = field.next().map(is_video_codec).unwrap_or(false);
    Some(YtdlpProgress {
        done,
        total,
        estimate,
        speed,
        height,
        width,
        video,
        format,
        frag_index: num(field.next()),
        frag_count: num(field.next()).filter(|n| *n > 0.0),
    })
}

/// "1280×720" when both sides are known, else "720p" from the height alone.
/// `None` when neither is usable (audio-only leg, or `NA`).
pub(crate) fn resolution_label(width: Option<f64>, height: Option<f64>) -> Option<String> {
    let positive = |v: Option<f64>| v.filter(|n| *n >= 64.0 && *n <= 8640.0).map(|n| n as u64);
    let w = positive(width);
    let h = positive(height);
    match (w, h) {
        (Some(w), Some(h)) => Some(format!("{w}×{h}")),
        (None, Some(h)) => Some(format!("{h}p")),
        _ => None,
    }
}

/// The height inside a [`resolution_label`] string ("1280×720" → 720,
/// "720p" → 720, anything else → `None`).
pub(crate) fn resolution_height(label: &str) -> Option<u64> {
    let tail = label.rsplit_once('×').map(|(_, h)| h).unwrap_or(label);
    tail.trim_end_matches('p').trim().parse::<u64>().ok()
}

/// Folds the progress lines of a *merged* helper download into the numbers the
/// UI shows. yt-dlp transfers the legs one after another (video, then audio)
/// and each of them restarts its byte counter at 0, so both the byte count and
/// the size have to be built from the finished legs plus the current one. While
/// a new leg has not named its size yet the total is reported as unknown —
/// keeping the previous leg's total there is what showed "Downloaded 847.65 MB"
/// beside "Size 722.80 MB" on the same row.
#[derive(Default)]
pub(crate) struct MergedProgress {
    /// Finished legs: bytes and sizes.
    pub(crate) base: u64,
    pub(crate) total_base: u64,
    /// Current leg: bytes and size (0 = not named yet).
    pub(crate) last: u64,
    pub(crate) last_total: u64,
    /// Whether the current leg has named its size.
    pub(crate) known: bool,
    /// [`format_key`] of the current leg (0 = not named).
    pub(crate) format: u64,
}

impl MergedProgress {
    /// Fold one line in and return `(downloaded, total)` to publish.
    pub(crate) fn step(&mut self, p: &YtdlpProgress) -> (u64, Option<u64>) {
        if let Some(done) = p.done.map(|d| d.max(0.0) as u64) {
            // A new leg restarts its counter at 0. With several fragments in
            // flight the counter also dips a little now and then, and reading
            // every dip as a new leg added the whole count again each time:
            // the "18 GB" an HLS download claimed after a resume. So a new leg
            // is a new format id, or (ids unknown) a counter that fell back
            // to under half of where it was.
            let new_leg = if p.format != 0 && self.format != 0 {
                p.format != self.format
            } else {
                done < self.last / 2
            };
            if new_leg {
                self.base += self.last_total.max(self.last);
                self.total_base += self.last_total;
                self.last_total = 0;
                self.known = false;
            }
            self.last = if new_leg { done } else { done.max(self.last) };
        }
        if p.format != 0 {
            self.format = p.format;
        }
        // A fragmented stream has no size, only an estimate that moves with
        // every fragment (the "size keeps changing" report): leave it
        // unknown, as IDM does, and let the fragment count drive the bar.
        let size = if p.frag_count.is_some() { p.total } else { p.total.or(p.estimate) };
        if let Some(total) = size.filter(|t| *t > 0.0) {
            self.last_total = total as u64;
            self.known = true;
        }
        let total = if self.known {
            Some(self.total_base + self.last_total)
        } else {
            None
        };
        (self.base + self.last, total)
    }
}

/// The stage a yt-dlp *status* line reports, if it reports one.
///
/// Only the stages that can leave the UI looking dead matter: extraction
/// (player fetch + JS challenge, several seconds of nothing) and the merge
/// that runs after every byte has arrived.
pub(crate) fn phase_for_line(line: &str) -> Option<&'static str> {
    let l = line.trim_start_matches(['\r', ' ']);
    if l.starts_with("[ExtractAudio]") {
        return Some("Converting the sound");
    }
    if l.starts_with("[Merger]")
        || l.starts_with("[ffmpeg]")
        || l.starts_with("[Fixup")
        || l.starts_with("[Metadata]")
        || l.starts_with("[EmbedThumbnail]")
        || l.starts_with("[VideoRemuxer]")
        || l.starts_with("[VideoConvertor]")
    {
        return Some("Merging");
    }
    if l.starts_with("[download] Destination:") {
        return Some("Downloading");
    }
    if l.starts_with("[youtube]")
        || l.starts_with("[info]")
        || l.starts_with("[generic]")
        || l.starts_with("[vimeo]")
        || l.starts_with("[twitter]")
        || l.starts_with("[facebook]")
    {
        return Some("Getting info");
    }
    None
}

/// Folder name for a helper's in-progress pieces, inside the save folder.
pub(crate) const PARTS_DIR: &str = ".download_craft_parts";

/// `(home, parts)` folders for a yt-dlp run saving to `dest`.
pub(crate) fn ytdlp_dirs(dest: &std::path::Path) -> (PathBuf, PathBuf) {
    let home = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    let parts = home.join(PARTS_DIR);
    (home, parts)
}

/// The bare file name yt-dlp is told to write (relative to `home`).
/// yt-dlp's name for a file named after its video (at most 150 bytes of
/// title; yt-dlp makes it safe for Windows).
const TITLE_TEMPLATE: &str = "%(title).150B.%(ext)s";

pub(crate) fn ytdlp_out_name(dest: &std::path::Path) -> String {
    dest.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "download.mp4".to_string())
}

/// Create the parts folder and mark it hidden (Windows), best-effort.
pub(crate) fn hide_dir(dir: &std::path::Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        let wide: Vec<u16> = dir.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        unsafe {
            windows_sys::Win32::Storage::FileSystem::SetFileAttributesW(wide.as_ptr(), FILE_ATTRIBUTE_HIDDEN);
        }
    }
}

/// Drop the parts folder once nothing is left in it (other downloads in the
/// same folder may still be using it).
pub(crate) fn tidy_parts_dir(dest: &std::path::Path) {
    let (_, parts) = ytdlp_dirs(dest);
    let _ = std::fs::remove_dir(parts);
}

pub(crate) fn valid_ytdlp_output(path: &std::path::Path, dest: &std::path::Path) -> bool {
    if !path.is_file() || path.file_stem() != dest.file_stem() {
        return false;
    }
    let parent = |p: &std::path::Path| {
        p.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
            .canonicalize()
            .ok()
    };
    matches!((parent(path),parent(dest)),(Some(a),Some(b)) if a==b)
}

/// yt-dlp reads the page and names the video's file(s) (`-j`); the app's
/// engine downloads them over every connection, merging picture and sound,
/// with resume (yt-dlp itself fetches a plain file over one connection).
/// Errors when there is nothing plain to fetch (pieces of a stream, a live
/// video): yt-dlp then downloads it itself.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn ytdlp_direct(
    exe: &std::path::Path,
    url: &str,
    dest: &PathBuf,
    format: &str,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
    cookies: Option<&std::path::Path>,
    source_ip: Option<std::net::IpAddr>,
) -> Result<()> {
    let mut cmd = ytdlp_ask(exe, url, format, opts, cookies, source_ip);
    shared.set_phase("Getting info");
    let child = cmd.spawn().map_err(|e| anyhow!("yt-dlp launch: {e}"))?;
    let _tree = crate::platform::HelperProcessTree::attach(&child)
        .map_err(|e| anyhow!("Could not supervise media helper processes: {e}"))?;
    let out = tokio::time::timeout(std::time::Duration::from_secs(90), child.wait_with_output())
        .await
        .map_err(|_| anyhow!("finding the file took too long"))??;
    if shared.cancelled.load(Ordering::SeqCst) {
        return Err(anyhow!("cancelled"));
    }
    let info: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|_| {
        // Its own words, not only that it failed.
        let said = String::from_utf8_lossy(&out.stderr);
        match said.lines().rev().find(|l| l.starts_with("ERROR")) {
            Some(l) => anyhow!("yt-dlp named no file: {}", l.chars().take(300).collect::<String>()),
            None => anyhow!("yt-dlp named no file"),
        }
    })?;
    if info.get("is_live").and_then(|v| v.as_bool()).unwrap_or(false) {
        return Err(anyhow!("a live stream"));
    }
    let picked: Vec<&serde_json::Value> = match info.get("requested_formats").and_then(|v| v.as_array()) {
        Some(list) => list.iter().collect(),
        None => vec![&info],
    };
    let plain = |f: &serde_json::Value| -> Option<String> {
        let proto = f.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
        (proto == "https" || proto == "http").then(|| f.get("url").and_then(|v| v.as_str()).map(str::to_string)).flatten()
    };
    if picked.is_empty() || picked.len() > 2 {
        return Err(anyhow!("an unusual set of streams"));
    }
    let urls: Vec<String> = picked.iter().filter_map(|f| plain(f)).collect();
    if urls.len() != picked.len() {
        return Err(anyhow!("a stream made of pieces"));
    }
    // The headers yt-dlp would send (its user agent above all): some sites
    // only serve the file to the client that asked for it.
    let mut o = opts.clone();
    if let Some(h) = picked[0].get("http_headers").and_then(|v| v.as_object()) {
        if let Some(ua) = h.get("User-Agent").and_then(|v| v.as_str()) {
            o.user_agent = ua.to_string();
        }
        if let Some(r) = h.get("Referer").and_then(|v| v.as_str()) {
            o.referer = r.to_string();
        }
    }
    if let Some(d) = info.get("duration").and_then(|v| v.as_f64()) {
        o.expected_duration_secs = d.round() as u64;
    }
    // The file must answer the app as it answers yt-dlp: one byte first, so
    // a refusal (YouTube ties some links to yt-dlp's own session) hands
    // straight back to yt-dlp instead of costing retries.
    let client = o.build_client()?;
    let check = o.get(&client, &urls[0]).header(reqwest::header::RANGE, "bytes=0-0").send().await;
    match check {
        Ok(r) if r.status().is_success() => {}
        Ok(r) => return Err(anyhow!("the file refused the app (HTTP {})", r.status().as_u16())),
        Err(e) => return Err(anyhow!("the file did not answer ({e})")),
    }
    shared.external_helper.store(false, Ordering::SeqCst);
    job_log(&opts.log_key, format!("yt-dlp found the file; the app downloads it over {} connections", connections.clamp(1, 32)));
    // Started before its details were read: named after the video now, not
    // after its address ("Chunk8-jurw", with no extension).
    let (facts, _) = facts_of(&info);
    let named;
    let dest = if opts.allow_rename && named_by_link(dest, url) && !facts.title.is_empty() {
        named = crate::model::conflict_free_dest(&dest.with_file_name(facts.file_name("")));
        if let Some(n) = named.file_name() {
            mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().into_owned());
        }
        &named
    } else {
        dest
    };
    if !facts.thumb.is_empty() {
        mutex_guard(&shared.thumb).get_or_insert(facts.thumb);
    }
    note_sound(&opts.extras.lang, &info, shared);
    let mut legs = urls.into_iter();
    let video = legs.next().unwrap_or_default();
    let audio = legs.next();
    download_adaptive_as(video, audio, dest.clone(), connections, o, shared.clone(), true).await
}

/// Whether `dest` has only a placeholder's name or the last part of the
/// page's address, no title.
pub(crate) fn named_by_link(dest: &std::path::Path, url: &str) -> bool {
    let name = dest.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let link = crate::model::filename_from_url(url);
    crate::model::is_fallback_filename(&name) || name == link || name.strip_suffix(".mp4").is_some_and(|s| s == link || s.starts_with("download_"))
}

/// yt-dlp's `--print` line (`dcinfo@{...}`) as JSON. A field yt-dlp has
/// no value for prints as a bare `NA`, which is not JSON: the whole line
/// failed to parse (every video without a stream manifest), so its length,
/// sound and live facts were never used. `NA` becomes `null`.
pub(crate) fn ytdlp_info_json(text: &str) -> Option<serde_json::Value> {
    let fixed = text.replace(":NA,", ":null,").replace(":NA}", ":null}");
    serde_json::from_str(&fixed).ok()
}

pub(crate) async fn download_with_ytdlp(
    exe: &std::path::Path,
    url: &str,
    dest: &PathBuf,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
) -> Result<()> {
    shared.external_helper.store(true, Ordering::SeqCst);
    shared.ytdlp_tried.store(true, Ordering::SeqCst);
    // Copied out: the progress reader runs on its own task.
    let is_part = opts.part.is_some();
    let asked_lang = opts.extras.lang.clone();
    let trust_length = youtube_id(url).is_some();
    wait_if_paused(shared).await?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // A file already sitting at the destination makes yt-dlp report
    // "already downloaded" and exit without fetching anything. It is the
    // user's file though: unless overwrite was chosen, save a numbered copy
    // (as the progressive path does) instead of deleting it.
    let renamed;
    let dest: &PathBuf = if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
        renamed = crate::model::conflict_free_dest(dest);
        if let Some(name) = renamed.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
        &renamed
    } else {
        let _ = tokio::fs::remove_file(dest).await;
        dest
    };
    // Still under a placeholder name ("download_123.bin": a page link from
    // the command line, nothing read the title first): yt-dlp names the
    // file after the video, and the name it reports is kept.
    let titled = opts.allow_rename
        && !is_part
        && !wants_audio_only(&opts.quality_pref)
        && !split_extras(&opts.quality_pref).1.subs_only
        && named_by_link(dest, url);
    let jar = write_cookie_jar(&opts.cookie, &cookie_domain(url)).await?;
    let mut cmd = tokio::process::Command::from(ytdlp_command(exe));
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        // No console flash for the helper process.
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // One lookup decides both the selector and whether yt-dlp may ask for a
    // merge at all (no ffmpeg = only a single muxed file can be delivered).
    // The app's own copy is fetched here when nothing else exists, so a first
    // 1080p download sets itself up instead of quietly capping at 720p.
    let mut merge_ffmpeg = ffmpeg_path();
    if merge_ffmpeg.is_none() && !cfg!(target_os = "android") {
        if let Ok(c) = opts.build_client() {
            shared.set_phase("Fetching ffmpeg");
            match ensure_ffmpeg(&c).await {
                Ok(p) => merge_ffmpeg = Some(p),
                Err(e) => shared.set_note(format!(
                    "ffmpeg is unavailable ({e:#}) — downloading the best single-file quality instead"
                )),
            }
        }
    }
    // Settings → Network: yt-dlp goes out through the same adapter, and does
    // not start while it is down (the kill switch).
    let source_ip = match crate::netlock::bind_ip() {
        Err(e) => return Err(anyhow!(e)),
        Ok(ip) => ip,
    };
    if let Some(ip) = source_ip {
        cmd.arg("--source-address").arg(ip.to_string());
    }
    let format = if wants_aac(&opts.quality_pref) {
        // AAC: YouTube's AAC track first (copied, not re-encoded).
        "ba[acodec^=mp4a]/ba[ext=m4a]/ba/b".to_string()
    } else if wants_audio_only(&opts.quality_pref) {
        "ba[ext=m4a]/ba/b".to_string()
    } else if vimeo_needs_audio(url) || opts.require_audio {
        audio_required_format(&opts.quality_pref, merge_ffmpeg.is_some())
    } else {
        post_format(url, &opts.quality_pref, ytdlp_format_with(&opts.quality_pref, merge_ffmpeg.is_some()))
    };
    let format = with_extras(format, &opts.quality_pref, &opts.extras, merge_ffmpeg.is_some());
    let x = &opts.extras;
    // yt-dlp fetches a plain video file over one connection. When it only
    // has to find the file (not convert it, not gather a stream's pieces),
    // the app downloads what it found over every connection, with resume.
    // (Not for MKV, chapters or subtitles only: yt-dlp's own steps.)
    if !wants_audio_only(&opts.quality_pref) && !is_playlist_url(url) && !opts.overwrite_existing && opts.part.is_none() && !(x.mkv || x.chapters || x.subs_only) {
        // A phone has no FFmpeg for yt-dlp to join with, but the app joins
        // what it downloads itself.
        let phone = cfg!(target_os = "android").then(|| post_format(url, &opts.quality_pref, phone_format(&opts.quality_pref))).map(|f| if x.lang.is_empty() { f } else { with_lang(&f, &x.lang) });
        match ytdlp_direct(exe, url, dest, phone.as_deref().unwrap_or(&format), connections, opts, shared, jar.as_ref().map(|j| j.0.as_path()), source_ip).await {
            Ok(()) => return Ok(()),
            Err(e) if e.to_string() == "cancelled" => return Err(e),
            Err(e) => {
                job_log(&opts.log_key, format!("yt-dlp downloads it itself ({e:#})"));
                shared.external_helper.store(true, Ordering::SeqCst);
            }
        }
    }
    cmd.arg("--no-playlist")
        .arg("--no-warnings")
        .arg("--abort-on-unavailable-fragments")
        .arg("--no-simulate")
        .arg("--print")
        .arg("before_dl:dcinfo@{\"duration\":%(duration)j,\"acodec\":%(acodec)j,\"live\":%(is_live)j,\"language\":%(language)j,\"manifest\":%(manifest_url)j}")
        .arg("--print").arg("after_move:dcfile@%(filepath)j")
        .arg("--newline")
        // `--print` implies quiet mode, which hides progress: without this
        // the window sat at 0 B / "Getting info" until the file was done.
        .arg("--progress")
        .arg("--progress-template")
        .arg(ytdlp_progress_template())
        .arg("--retries")
        .arg(opts.max_retries.max(1).to_string())
        .arg("--socket-timeout")
        .arg(opts.timeout_secs.max(5).to_string())
        .arg("--concurrent-fragments")
        .arg(connections.clamp(1, 8).to_string())
        .arg("--merge-output-format")
        .arg(if wants_hdr(&opts.quality_pref) || x.mkv { "mkv" } else { "mp4" })
        .arg("-f")
        .arg(&format)
        .arg("-o")
        .arg(if titled {
            TITLE_TEMPLATE.to_string()
        } else if wants_audio_only(&opts.quality_pref) {
            // The audio arrives as m4a/webm and becomes .mp3 afterwards:
            // yt-dlp names each step's extension itself.
            let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "audio".into());
            format!("{}.%(ext)s", stem.replace('%', "%%"))
        } else if x.mkv {
            // MKV: the name without its extension, yt-dlp adds ".mkv".
            let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into());
            format!("{}.%(ext)s", stem.replace('%', "%%"))
        } else if dest.extension().is_none() {
            // No extension (a page link named after its last path part,
            // "flickermood"): FFmpeg cannot tell what to write ("Error
            // opening output files: Invalid argument" after the whole
            // download), so yt-dlp adds the right one.
            format!("{}.%(ext)s", ytdlp_out_name(dest).replace('%', "%%"))
        } else {
            ytdlp_out_name(dest).replace('%',"%%")
        });
    // Fragments and other in-progress pieces go to one hidden parts folder
    // next to the file instead of dozens of ".part-FragN" files in the
    // user's folder; only the finished file lands in it. Same drive, so the
    // final move is a rename. (`-P temp:` is ignored for an absolute `-o`,
    // hence home + a bare file name.)
    let (home, parts) = ytdlp_dirs(dest);
    cmd.arg("-P").arg(format!("home:{}", home.display()));
    cmd.arg("-P").arg(format!("temp:{}", parts.display()));
    hide_dir(&parts);
    if vimeo_needs_audio(url) || is_playlist_url(url) || opts.require_audio {
        // Missing fragments must fail rather than produce a shortened video.
        cmd.arg("--abort-on-unavailable-fragments");
    }
    if let Some(ff) = &merge_ffmpeg {
        cmd.arg("--ffmpeg-location").arg(ff);
        // Only the chosen part. Nothing is re-encoded: FFmpeg copies the
        // section and marks where playback starts, so it plays from the
        // exact second asked. ("--force-keyframes-at-cuts" re-encoded the
        // whole part: four minutes for a minute and a half of 1080p,
        // against fifteen seconds this way, with the same frames.)
        if let Some((from, to)) = opts.part {
            cmd.arg("--download-sections").arg(format!("*{from:.3}-{to:.3}"));
        }
        // Audio only: an MP3 (best VBR); without ffmpeg, or when M4A was
        // asked for, the m4a as served.
        if wants_aac(&opts.quality_pref) {
            // An AAC track is copied into the .aac; another codec converted.
            cmd.arg("-x").arg("--audio-format").arg("aac").arg("--audio-quality").arg("192K");
        } else if wants_audio_only(&opts.quality_pref) && !wants_m4a(&opts.quality_pref) {
            cmd.arg("-x").arg("--audio-format").arg("mp3").arg("--audio-quality").arg(MP3_VBR_QUALITY);
        }
    }
    // Without a JS runtime yt-dlp cannot solve YouTube's player challenges:
    // extraction fails on many videos and it reports only "The page needs to
    // be reloaded" (reproduced live against this very URL).
    if let Some((name,path)) = js_runtime_path() {
        cmd.arg("--js-runtimes").arg(format!("{name}:{}",path.display()));
    }
    if let Some(jar) = &jar {
        cmd.arg("--cookies").arg(&jar.0);
    } else if !opts.ytdlp_visitor_data.is_empty() && is_youtube_page(url) {
        // Retry after a bot check: the page's own visitor id (yt-dlp wants the
        // web page skipped with it, and no cookies).
        cmd.arg("--extractor-args").arg(format!(
            "youtube:visitor_data={};player_skip=webpage,configs",
            opts.ytdlp_visitor_data
        ));
    }
    if !opts.referer.trim().is_empty() {
        cmd.arg("--referer").arg(opts.referer.trim());
    }
    if opts.captured_headers.applies_to(url) {
        for (name, value) in &opts.captured_headers.headers {
            cmd.arg("--add-header").arg(format!("{name}:{value}"));
        }
    }
    if let Some(p) = opts.effective_proxy(url) {
        cmd.arg("--proxy").arg(p);
    }
    if crate::engine::ignore_cert_errors() || opts.ignore_certs {
        cmd.arg("--no-check-certificates");
    }
    if opts.impersonate {
        cmd.arg("--impersonate").arg("chrome");
    }
    if !opts.ytdlp_user_agent.is_empty() {
        cmd.arg("--user-agent").arg(&opts.ytdlp_user_agent);
    }
    if opts.overwrite_existing {
        cmd.arg("--force-overwrites");
    }
    // Saved videos keep their cover picture, chapters and title (and the
    // channel, date, description) inside the file. Needs ffmpeg.
    if merge_ffmpeg.is_some() && crate::model::ui_pref_bool("embed_meta", true) && !x.subs_only {
        cmd.arg("--embed-metadata").arg("--embed-chapters").arg("--embed-thumbnail").arg("--convert-thumbnails").arg("jpg");
    }
    // Subtitles only: no video, the subtitles as .srt (made ones too when
    // the video has no written ones), in the sound's language or the
    // Settings languages.
    if x.subs_only {
        // Exact codes: "en.*" also matches YouTube's machine translations
        // ("en-de", "en-fr", … dozens), which ends in HTTP 429.
        let l = if x.lang.is_empty() { "en".to_string() } else { x.lang.clone() };
        let langs = format!("{l},{l}-orig,{l}-US,{l}-GB");
        cmd.arg("--skip-download").arg("--write-subs").arg("--write-auto-subs");
        if crate::engine::is_youtube_page(url) || !x.lang.is_empty() {
            cmd.arg("--sub-langs").arg(langs);
        } else if bilibili(url) {
            // Named "zh-Hans" or "ai-zh"; "danmaku" is the viewers' comments.
            cmd.arg("--sub-langs").arg("all,-danmaku");
        }
        // Other sites: yt-dlp's own choice, English or else the first there
        // is (a site with no English ended in "no subtitles").
        if merge_ffmpeg.is_some() {
            cmd.arg("--convert-subs").arg("srt");
        }
    }
    // One file per chapter, named "<name> - 01 - <chapter>", beside the
    // whole video.
    if x.chapters && merge_ffmpeg.is_some() && !x.subs_only {
        let stem = if titled {
            "%(title).150B".to_string()
        } else {
            dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "video".into()).replace('%', "%%")
        };
        cmd.arg("--split-chapters").arg("-o").arg(format!("chapter:{stem} - %(section_number)02d - %(section_title)s.%(ext)s"));
    }
    // Settings -> Plugins -> YouTube: subtitles saved next to the video.
    if crate::model::ui_pref_bool("subtitles", false) && !x.subs_only {
        let langs = crate::model::ui_pref_str("subtitle_langs", "en.*");
        let langs: String = langs.chars().filter(|c| c.is_ascii_alphanumeric() || ",.*-_".contains(*c)).collect();
        cmd.arg("--write-subs").arg("--sub-langs").arg(site_langs(url, if langs.is_empty() { "en.*" } else { &langs }));
        if merge_ffmpeg.is_some() {
            cmd.arg("--convert-subs").arg("srt");
        }
    }
    cmd.arg(url);
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().map_err(|e| anyhow!("yt-dlp launch: {e}"))?;
    let process_tree=crate::platform::HelperProcessTree::attach(&child)
        .map_err(|e|anyhow!("Could not supervise media helper processes: {e}"))?;
    // Nothing is on the wire until the player challenge is solved, so say what
    // is happening instead of showing a motionless 0%; and when the app's own
    // YouTube reader gave up first, that yt-dlp is the fallback.
    shared.set_phase(if shared.youtube_own_failed.load(Ordering::SeqCst) {
        "yt-dlp fallback — getting info"
    } else {
        "Getting info"
    });
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| anyhow!("yt-dlp stdout unavailable"))?;
    let stderr = child.stderr.take();
    // Drain stdout for progress (both pipes must be drained, or a chatty
    // helper fills the pipe buffer and deadlocks).
    let progress = Arc::clone(shared);
    // A live stream: its manifest, recorded by the app's own live recorder
    // instead (Stop then finishes a playable file, as with any live capture).
    let live_manifest: Arc<std::sync::Mutex<Option<String>>> = Arc::new(std::sync::Mutex::new(None));
    let live_slot = live_manifest.clone();
    let out_task = tokio::spawn(async move {
        let mut lines = tokio::io::BufReader::new(stdout).lines();
        // A merged download is several transfers back to back (video, then
        // audio) and each one restarts its byte counter at 0: `MergedProgress`
        // folds the finished legs in so the bar keeps moving forward and the
        // size ends up being all legs together.
        let mut folded = MergedProgress::default();
        let mut final_path=None;
        // A part's fetch has begun: yt-dlp's later "[info]" lines must not
        // put the status back to "Getting info".
        let mut part_started = false;
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(json)=line.strip_prefix("dcfile@") {
                final_path=serde_json::from_str::<String>(json).ok().map(PathBuf::from);
                continue;
            }
            if let Some(json) = line.strip_prefix("dcinfo@") {
                // The video is read: for a part, FFmpeg now fetches the
                // section (it prints no progress of its own).
                if is_part {
                    part_started = true;
                    progress.set_phase("Downloading the part");
                }
                if let Some(info) = ytdlp_info_json(json) {
                    note_sound(&asked_lang, &info, &progress);
                    // The length is checked against the finished file only
                    // where it is exact (YouTube): other sites round it, or
                    // report the page's video rather than the one saved.
                    if trust_length {
                        if let Some(d) = info.get("duration").and_then(|v| v.as_f64()).filter(|d| d.is_finite() && *d > 0.0 && *d < 86400.0) {
                            let _ = progress.expected_duration.compare_exchange(0, d.round().max(1.0) as u64, Ordering::SeqCst, Ordering::SeqCst);
                        }
                    }
                    if info.get("acodec").and_then(|v| v.as_str()).map(|a| !matches!(a, "none" | "NA" | "unknown" | "")).unwrap_or(false) {
                        progress.expects_audio.store(true, Ordering::SeqCst);
                    }
                    if info.get("live").and_then(|v| v.as_bool()) == Some(true) {
                        if let Some(m) = info.get("manifest").and_then(|v| v.as_str()).filter(|m| m.starts_with("http")) {
                            *mutex_guard(&live_slot) = Some(m.to_string());
                            break;
                        }
                    }
                }
                continue;
            }
            let Some(p) = parse_progress_line(&line) else {
                // Not a progress line: it may still name the stage the run is
                // in ("[download] Destination:", "[Merger] …").
                if let Some(ph) = phase_for_line(&line) {
                    // A part is fetched by FFmpeg, which prints no progress:
                    // say what is happening instead of "Getting info".
                    if is_part && (ph == "Downloading" || part_started) {
                        progress.set_phase("Downloading the part");
                    } else {
                        progress.set_phase(ph);
                    }
                }
                continue;
            };
            if p.done.is_some() || p.speed.is_some() {
                progress.set_phase(PHASE_YTDLP);
            }
            // The format yt-dlp picked names its own frame size, so the row can
            // report the resolution that really arrived rather than the menu
            // pick (a cap the video cannot meet, e.g. 720p on a 360p upload,
            // would otherwise look like the choice was honoured). A frame size
            // is not a resolution though: a photo post's format has one too,
            // which is how a downloaded picture ended up claiming a resolution.
            if p.video {
                if let Some(r) = resolution_label(p.width, p.height) {
                    progress.set_resolution(r);
                }
            }
            if let (Some(i), Some(n)) = (p.frag_index, p.frag_count) {
                progress.frag_count.store(n as u64, Ordering::SeqCst);
                progress.frag_index.store((i.max(0.0) as u64).min(n as u64), Ordering::SeqCst);
            }
            let (downloaded, total) = folded.step(&p);
            progress.downloaded.store(downloaded, Ordering::SeqCst);
            match total {
                Some(t) => {
                    progress.total.store(t, Ordering::SeqCst);
                    progress.has_total.store(true, Ordering::SeqCst);
                }
                // No size yet (extraction, or a new leg that has not named one).
                None => progress.has_total.store(false, Ordering::SeqCst),
            }
            if let Some(speed) = p.speed.filter(|s| *s > 0.0) {
                progress.speed_bps.store(speed as u64, Ordering::SeqCst);
            }
        }
        final_path
    });
    let err_task = tokio::spawn(async move {
        let mut kept: std::collections::VecDeque<String> = std::collections::VecDeque::new();
        if let Some(err) = stderr {
            let mut lines = tokio::io::BufReader::new(err).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                if kept.len() == 8 {
                    kept.pop_front();
                }
                kept.push_back(line);
            }
        }
        kept.into_iter().collect::<Vec<_>>().join(" | ")
    });
    let finish = loop {
        if shared.cancelled.load(Ordering::SeqCst) {
            let _ = child.kill().await;
            let _ = child.wait().await;
            break Err(anyhow!("cancelled"));
        }
        if mutex_guard(&live_manifest).is_some() {
            let _ = child.kill().await;
            let _ = child.wait().await;
            break Err(anyhow!("live"));
        }
        match tokio::time::timeout(std::time::Duration::from_millis(200), child.wait()).await {
            Ok(Ok(status)) => break Ok(status),
            Ok(Err(e)) => break Err(anyhow!("yt-dlp wait: {e}")),
            Err(_) => continue,
        }
    };
    drop(process_tree);
    let final_path = out_task.await.unwrap_or(None);
    let err_tail = err_task.await.unwrap_or_default();
    drop(jar);
    let live = mutex_guard(&live_manifest).take();
    if let Some(manifest) = live {
        shared.set_note("live stream — recording until you press Stop (Stop saves what was recorded)");
        tidy_parts_dir(dest);
        return Box::pin(download_hls(&manifest, dest, connections, opts, shared)).await;
    }
    let status = finish?;
    if !status.success() {
        // yt-dlp's own words are far more useful than an exit code.
        let mut msg = if err_tail.trim().is_empty() {
            format!("yt-dlp exited with {status}")
        } else {
            format!("yt-dlp exited with {status}: {}", err_tail.trim())
        };
        // Without ffmpeg the selector is restricted to a single muxed file, and
        // many videos no longer publish one above 360p at all - yt-dlp then
        // says only "Requested format is not available", which reads like a
        // broken link. Say what actually helps.
        if merge_ffmpeg.is_none() && !cfg!(target_os = "android") {
            msg.push_str(
                " (this video has no single-file format at the quality you asked for - ffmpeg merges video+audio; pick \u{201c}App's own copy\u{201d} under Settings \u{25b8} Plugins \u{25b8} ffmpeg and the app fetches one)",
            );
        }
        return Err(anyhow!(msg));
    }
    // Subtitles only: the row becomes the subtitle file yt-dlp wrote.
    if opts.extras.subs_only {
        let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let dir = dest.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        let mut subs: Vec<PathBuf> = std::fs::read_dir(&dir)
            .map(|r| r.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        subs.retain(|p| {
            let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let ext = p.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
            name.starts_with(&stem) && matches!(ext.as_str(), "srt" | "vtt" | "ass" | "ttml" | "srv3" | "json3")
        });
        subs.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok());
        let Some(sub) = subs.pop() else {
            return Err(anyhow!("this video has no subtitles in the language asked for"));
        };
        if let Some(name) = sub.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
        let len = std::fs::metadata(&sub).map(|m| m.len()).unwrap_or(0);
        shared.downloaded.store(len, Ordering::SeqCst);
        shared.total.store(len, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
        tidy_parts_dir(dest);
        job_log(&opts.log_key, format!("subtitles saved: {}", sub.display()));
        return Ok(());
    }
    // Postprocessing can change the extension. Only the exact file reported
    // by this run, with the expected stem and directory, may be promoted.
    let mut kept = dest.clone();
    // Named after the video: the file yt-dlp reports, in the same folder.
    if titled && !dest.is_file() {
        let same_folder = |p: &std::path::Path| p.parent().and_then(|a| a.canonicalize().ok()) == dest.parent().and_then(|b| b.canonicalize().ok());
        if let Some(path) = final_path.as_ref().filter(|p| p.is_file() && same_folder(p)) {
            if let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) {
                mutex_guard(&shared.resolved_name).replace(name);
            }
            kept = path.clone();
        }
    }
    if !kept.is_file() {
        if let Some(path)=final_path.filter(|p| valid_ytdlp_output(p,dest)) {
            if dest.extension().is_none() && path.extension().is_some() && opts.allow_rename {
                // Keep the extension yt-dlp gave the file nameless of one.
                if let Some(name) = path.file_name().map(|s| s.to_string_lossy().to_string()) {
                    mutex_guard(&shared.resolved_name).replace(name);
                }
                kept = path;
            } else if opts.extras.mkv
                && opts.allow_rename
                && path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv"))
                && !dest.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv"))
            {
                // MKV asked for: the file keeps its .mkv name (an MKV named
                // .mp4 confuses players and Windows).
                let to = dest.with_extension("mkv");
                tokio::fs::rename(&path, &to).await?;
                if let Some(name) = to.file_name().map(|s| s.to_string_lossy().to_string()) {
                    mutex_guard(&shared.resolved_name).replace(name);
                }
                kept = to;
            } else {
                tokio::fs::rename(path,dest).await?;
            }
        }
    }
    let dest = &kept;
    let len = tokio::fs::metadata(dest).await.map(|m| m.len()).unwrap_or(0);
    if len == 0 {
        return Err(anyhow!("yt-dlp finished without writing a file"));
    }
    if vimeo_needs_audio(url) {
        verify_vimeo_audio(dest).await?;
    }
    shared.downloaded.store(len, Ordering::SeqCst);
    shared.total.store(len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    shared.frag_count.store(0, Ordering::SeqCst);
    tidy_parts_dir(dest);
    // The file on disk is the ground truth: read its frame size back and, when
    // the video could not meet the menu cap, say so instead of letting a
    // 360p result pass for the 720p the user asked for.
    if let Some(r) = ffprobe_resolution(&dest).await {
        if let Some(asked) = quality_cap(&opts.quality_pref) {
            if let Some(got) = resolution_height(&r) {
                if got < asked {
                    shared.set_note(format!(
                        "the source tops out at {got}p here — {asked}p was requested but is not available for this video"
                    ));
                }
            }
        }
        shared.set_resolution(r);
    }
    Ok(())
}

fn bilibili(url: &str) -> bool {
    url::Url::parse(url).ok().and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string())).is_some_and(|h| {
        ["bilibili.com", "bilibili.tv", "b23.tv"].iter().any(|s| h == *s || h.ends_with(&format!(".{s}")))
    })
}

/// The subtitle languages asked for, as this site names them: Bilibili's made
/// ones are "ai-en", and its "danmaku" (viewers' comments) is no subtitle.
fn site_langs(url: &str, langs: &str) -> String {
    if !bilibili(url) {
        return langs.to_string();
    }
    let mut v: Vec<String> = Vec::new();
    for l in langs.split(',').map(str::trim).filter(|l| !l.is_empty()) {
        v.push(l.to_string());
        if !l.starts_with('-') && l != "all" && !l.starts_with("ai-") {
            v.push(format!("ai-{l}"));
        }
    }
    v.push("-danmaku".into());
    v.join(",")
}

#[test]
fn bilibili_subtitles_have_their_own_names() {
    assert_eq!(site_langs("https://www.bilibili.com/video/BV1", "en.*,zh"), "en.*,ai-en.*,zh,ai-zh,-danmaku");
    assert_eq!(site_langs("https://vimeo.com/1", "en.*"), "en.*");
    assert!(!bilibili("https://notbilibili.com/x"));
}

/// yt-dlp asked what it would download (`-j`: one line of JSON), as the
/// download itself would ask.
pub(crate) fn ytdlp_ask(
    exe: &std::path::Path,
    url: &str,
    format: &str,
    opts: &EngineOpts,
    cookies: Option<&std::path::Path>,
    source_ip: Option<std::net::IpAddr>,
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::from(ytdlp_command(exe));
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.arg("--no-playlist").arg("--no-warnings").arg("-j").arg("-f").arg(format);
    if let Some(ip) = source_ip {
        cmd.arg("--source-address").arg(ip.to_string());
    }
    if let Some((name, path)) = js_runtime_path() {
        cmd.arg("--js-runtimes").arg(format!("{name}:{}", path.display()));
    }
    if let Some(jar) = cookies {
        cmd.arg("--cookies").arg(jar);
    }
    if !opts.referer.trim().is_empty() {
        cmd.arg("--referer").arg(opts.referer.trim());
    }
    if opts.captured_headers.applies_to(url) {
        for (name, value) in &opts.captured_headers.headers {
            cmd.arg("--add-header").arg(format!("{name}:{value}"));
        }
    }
    if let Some(p) = opts.effective_proxy(url) {
        cmd.arg("--proxy").arg(p);
    }
    if crate::engine::ignore_cert_errors() || opts.ignore_certs {
        cmd.arg("--no-check-certificates");
    }
    if opts.impersonate {
        cmd.arg("--impersonate").arg("chrome");
    }
    if !opts.ytdlp_user_agent.is_empty() {
        cmd.arg("--user-agent").arg(&opts.ytdlp_user_agent);
    }
    cmd.arg(url).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    // Its own process group / job, like the download itself: stopping the
    // download stops yt-dlp and everything it started (JS runtime, merger).
    #[cfg(unix)]
    cmd.process_group(0);
    cmd
}

#[cfg(test)]
#[test]
fn a_name_from_the_address_gives_way_to_the_title() {
    let link = "https://www.instagram.com/reel/Chunk8-jurw/";
    for n in ["Chunk8-jurw", "Chunk8-jurw.mp4", "download_1798053731.bin", "download_1798053731.mp4"] {
        assert!(named_by_link(std::path::Path::new(n), link), "{n}");
    }
    for n in ["Gingerton.mp4", "My Chunk8-jurw.mp4"] {
        assert!(!named_by_link(std::path::Path::new(n), link), "{n}");
    }
}
