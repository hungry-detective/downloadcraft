//! Only a part of a video, on the phone. The PC lets yt-dlp and FFmpeg cut
//! it; the phone has no FFmpeg, so Android's own reader copies the part out:
//! straight from the server where the video is one file (or a picture and a
//! sound), else out of the pieces a stream needs for it.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use super::*;

/// The playlist with only the pieces that touch `from`..`to`. Keys stay, and
/// the first piece keeps its number (it may be its key's start value).
/// Also when the first piece kept begins, in seconds.
pub(crate) fn only_pieces(text: &str, from: f64, to: f64) -> (String, f64) {
    let first = hls_media_sequence(text);
    let (mut out, mut waiting) = (Vec::new(), Vec::new());
    let mut begins = 0f64;
    let (mut at, mut len, mut n, mut skipped, mut kept) = (0f64, 0f64, 0u64, 0u64, 0u64);
    for line in text.lines() {
        let t = line.trim();
        if let Some(v) = t.strip_prefix("#EXTINF:") {
            len = v.split(',').next().and_then(|v| v.trim().parse().ok()).unwrap_or(0.0);
            waiting.push(line.to_string());
        } else if !t.is_empty() && !t.starts_with('#') {
            if at + len > from && at < to {
                if kept == 0 {
                    begins = at;
                }
                out.append(&mut waiting);
                out.push(line.to_string());
                kept += 1;
            } else {
                waiting.clear();
                if kept == 0 {
                    skipped = n + 1;
                }
            }
            at += len;
            n += 1;
        } else if t.starts_with("#EXT-X-MEDIA-SEQUENCE") {
        } else {
            out.push(line.to_string());
        }
    }
    let at = usize::from(out.first().is_some_and(|l| l.trim_start().starts_with("#EXTM3U")));
    out.insert(at, format!("#EXT-X-MEDIA-SEQUENCE:{}", first + skipped));
    (out.join("\n") + "\n", begins)
}

#[cfg(target_os = "android")]
pub(crate) async fn download(url: String, dest: PathBuf, connections: usize, mut opts: EngineOpts, shared: Arc<SharedState>, part: (f64, f64)) -> Result<()> {
    let log = opts.log_key.clone();
    if wants_audio_only(&opts.quality_pref) {
        return Err(anyhow!("a part of the sound alone cannot be cut on the phone: choose a video quality"));
    }
    if let Some(d) = dest.parent() {
        tokio::fs::create_dir_all(d).await?;
    }
    let dest = if dest.exists() && !opts.overwrite_existing { crate::model::conflict_free_dest(&dest) } else { dest };
    if let Some(n) = dest.file_name() {
        mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().to_string());
    }
    // 1. Straight from the server.
    let client = opts.build_client()?;
    let direct = if is_youtube_page(&url) {
        crate::youtube::resolve_within(&client, &opts, &url, &shared, std::time::Duration::from_secs(60)).await.map(|m| (m.url, m.pair_url, String::new()))
    } else if is_post_link(&url) || is_stream_manifest(&url, None, "") {
        Err(anyhow!("not one file"))
    } else {
        Ok((url.clone(), None, headers_json(&opts, &url)))
    };
    match direct {
        Ok((v, a, headers)) => match cut(v, a.unwrap_or_default(), &dest, headers, part, &shared).await {
            Ok(()) => return Ok(()),
            Err(e) => job_log(&log, format!("the part straight from the server: {e:#}")),
        },
        Err(e) => job_log(&log, format!("the part straight from the server: {e:#}")),
    }
    if shared.cancelled.load(Ordering::SeqCst) {
        return Err(anyhow!("cancelled"));
    }
    // 2. The video (of a stream: only the pieces needed), then cut it here.
    let whole = dest.with_file_name(format!("{}.whole.mp4", dest.file_stem().unwrap_or_default().to_string_lossy()));
    opts.part = Some(part);
    opts.expected_duration_secs = 0;
    opts.overwrite_existing = true;
    shared.expected_duration.store(0, Ordering::SeqCst);
    Box::pin(download_job(url, whole.clone(), connections, opts, shared.clone())).await?;
    let got = mutex_guard(&shared.resolved_name).clone().map(|n| whole.with_file_name(n)).filter(|p| p.is_file() && *p != dest).unwrap_or(whole);
    if let Some(n) = dest.file_name() {
        mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().to_string());
    }
    let begins = shared.part_from.load(Ordering::SeqCst) as f64 / 1000.0;
    let part = ((part.0 - begins).max(0.0), part.1 - begins);
    cut(got.to_string_lossy().to_string(), String::new(), &dest, String::new(), part, &shared).await?;
    let _ = std::fs::remove_file(&got);
    Ok(())
}

/// The headers the server wants, as JSON for Android's reader.
#[cfg(target_os = "android")]
fn headers_json(opts: &EngineOpts, url: &str) -> String {
    let mut m = serde_json::Map::new();
    if let Ok(r) = opts.build_client().and_then(|c| Ok(opts.get(&c, url).build()?)) {
        for (k, v) in r.headers() {
            if let Ok(v) = v.to_str().map(str::to_string) {
                if !matches!(k.as_str(), "range" | "accept-encoding" | "host" | "connection") {
                    m.insert(k.to_string(), v.into());
                }
            }
        }
    }
    m.entry("user-agent").or_insert_with(|| effective_user_agent(&opts.user_agent).into());
    serde_json::Value::Object(m).to_string()
}

#[cfg(target_os = "android")]
async fn cut(video: String, audio: String, dest: &std::path::Path, headers: String, part: (f64, f64), shared: &Arc<SharedState>) -> Result<()> {
    let tmp = dest.with_file_name(format!("{}.dcpart.mp4", dest.file_stem().unwrap_or_default().to_string_lossy()));
    let out = tmp.to_string_lossy().to_string();
    shared.set_phase("Downloading the part");
    let o = out.clone();
    let mut work = tokio::task::spawn_blocking(move || crate::android::call("cut", &[&video, &audio, &o, &headers, &part.0.to_string(), &part.1.to_string()]));
    let said = loop {
        tokio::select! {
            r = &mut work => break r.ok().flatten().unwrap_or_else(|| "error: Android could not read it".into()),
            _ = tokio::time::sleep(std::time::Duration::from_millis(300)) => {
                if shared.cancelled.load(Ordering::SeqCst) || shared.paused.load(Ordering::SeqCst) {
                    let _ = crate::android::call("cut_stop", &[&out]);
                }
                let len = std::fs::metadata(&tmp).map(|m| m.len()).unwrap_or(0);
                shared.downloaded.store(len, Ordering::SeqCst);
            }
        }
    };
    shared.set_phase("");
    if !said.is_empty() {
        let _ = std::fs::remove_file(&tmp);
        return Err(anyhow!("{}", said.trim_start_matches("error: ")));
    }
    std::fs::rename(&tmp, dest)?;
    let len = std::fs::metadata(dest)?.len();
    shared.downloaded.store(len, Ordering::SeqCst);
    shared.total.store(len, Ordering::SeqCst);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_keeps_the_pieces_of_the_part_and_their_numbers() {
        let p = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:5\n#EXT-X-KEY:METHOD=AES-128,URI=\"k\"\n#EXTINF:4,\na.ts\n#EXTINF:4,\nb.ts\n#EXTINF:4,\nc.ts\n#EXTINF:4,\nd.ts\n#EXT-X-ENDLIST\n";
        let (t, begins) = only_pieces(p, 5.0, 9.0);
        assert_eq!(begins, 4.0);
        assert_eq!(hls_media_sequence(&t), 6);
        assert_eq!(hls_segments(&t, "https://x/p.m3u8"), ["https://x/b.ts", "https://x/c.ts"]);
        assert!(t.contains("#EXT-X-KEY") && t.contains("#EXT-X-ENDLIST"));
        assert_eq!(hls_segments(&only_pieces(p, 0.0, 99.0).0, "https://x/p.m3u8").len(), 4);
        // Exactly on the edges: nothing more than asked.
        assert_eq!(hls_segments(&only_pieces(p, 4.0, 8.0).0, "https://x/p.m3u8"), ["https://x/b.ts"]);
    }
}
