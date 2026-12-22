//! A video and its sound downloaded apart and merged (adaptive pairs).
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// One adaptive leg (P-speed): segmented parallel first when the server
/// honors ranges (sized to the strict window on googlevideo), halving on
/// throttled splits, then sequential chunked 1 MiB windows on
/// cut-happy/throttling hosts, then a plain stream. `label` ("video" /
/// "audio") names the leg in errors, since two concurrent transfers would
/// otherwise hide which one refused.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn adaptive_leg(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    leg_dest: &PathBuf,
    total: Option<u64>,
    range: bool,
    conns: usize,
    sub: Arc<SharedState>,
    limiter: std::sync::Arc<RateLimiter>,
    label: &str,
) -> Result<()> {
    // A leg an earlier attempt finished (the other one failed) is kept.
    if let Some(t) = total.filter(|t| *t > 0) {
        if tokio::fs::metadata(leg_dest).await.map(|m| m.len() == t).unwrap_or(false) {
            sub.downloaded.store(t, Ordering::SeqCst);
            return Ok(());
        }
    }
    let strict = is_fragile_cdn(url) || is_googlevideo_url(url);
    let can_chunk = strict && matches!(total, Some(t) if t > 0);
    let parts = conns.clamp(1, 32);
    let can_segment = range && matches!(total, Some(t) if t >= 1024 * 1024) && parts > 1;
    if can_segment {
        // Legs start at zero (fresh work dir), so the counter holds only
        // this attempt's bytes — safe to retry the split downward.
        let mut n = parts;
        // A refusal from YouTube or Facebook is often for a moment only (a
        // stream held for its ad, a burst of connections): the split is
        // tried again before its saved progress is given up for one stream.
        let mut refusals = 0u32;
        loop {
            match segmented(client, opts, url, leg_dest, total.unwrap(), n, sub.clone(), limiter.clone()).await
            {
                Ok(()) => return Ok(()),
                Err(e) => {
                    job_log(&opts.log_key, format!("{label} part: split download stopped ({e:#})"));
                    if sub.cancelled.load(Ordering::SeqCst) {
                        return Err(e);
                    }
                    if !is_final_http_error(&e) {
                        if let Some(h) = halve_conns(n) {
                            n = h;
                            continue;
                        }
                    }
                    // Worth waiting for only when there is progress to keep.
                    if strict && refusals < 3 && sub.downloaded.load(Ordering::SeqCst) > 0 {
                        refusals += 1;
                        let wait = [3u64, 6, 10][refusals as usize - 1];
                        job_log(&opts.log_key, format!("{label} part: trying again in {wait}s, keeping what is downloaded"));
                        tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                        continue;
                    }
                    if can_chunk {
                        job_log(&opts.log_key, format!("{label} part: continuing as one stream"));
                        // Stale parts belong to the failed split; the
                        // chunked round rebinds its own offset, and the
                        // counter restarts with it (never double-counts).
                        remove_partial(leg_dest);
                        for i in 0..16 {
                            let _ = tokio::fs::remove_file(
                                leg_dest.with_extension(format!("dcpart{i}")),
                            )
                            .await;
                        }
                        sub.downloaded.store(0, Ordering::SeqCst);
                        return chunked_stream(
                            client,
                            opts,
                            url,
                            leg_dest,
                            total.unwrap(),
                            sub,
                            limiter,
                        )
                        .await
                        .map_err(|e| anyhow!("{label} leg: {e:#}"));
                    }
                    return Err(anyhow!("{label} leg: {e:#}"));
                }
            }
        }
    }
    if can_chunk {
        return chunked_stream(client, opts, url, leg_dest, total.unwrap(), sub, limiter)
            .await
            .map_err(|e| anyhow!("{label} leg: {e:#}"));
    }
    single_stream(client, opts, url, leg_dest, sub, limiter)
        .await
        .map_err(|e| anyhow!("{label} leg: {e:#}"))
}

/// Download an adaptive pair (video-only + audio) concurrently, then mux to
/// one file. Container follows the codecs: MP4/M4A pairs stay `.mp4`,
/// anything WebM/Opus becomes `.mkv` (same convention download managers use).
/// Without `audio` this is a plain direct download through the same path.
pub async fn download_adaptive(
    video_url: String, audio_url: Option<String>, dest: PathBuf, connections: usize,
    opts: EngineOpts, shared: Arc<SharedState>,
) -> Result<()> {
    download_adaptive_as(video_url, audio_url, dest, connections, opts, shared, false).await
}

/// [`download_adaptive`] for a download that already holds its
/// destination (`claim_dest_job`): taking it again would refuse itself
/// ("already downloading elsewhere").
pub(crate) async fn download_adaptive_as(
    video_url: String, audio_url: Option<String>, dest: PathBuf, connections: usize,
    opts: EngineOpts, shared: Arc<SharedState>, claimed: bool,
) -> Result<()> {
    if opts.expected_duration_secs > 0 { shared.expected_duration.store(opts.expected_duration_secs, Ordering::SeqCst); }
    shared.expects_audio.store(opts.require_audio || audio_url.is_some(), Ordering::SeqCst);
    shared.merged.store(audio_url.is_some(), Ordering::SeqCst);
    download_adaptive_inner(video_url, audio_url, dest.clone(), connections, opts, shared.clone(), claimed).await?;
    verify_completed_media(&dest, &shared).await?;
    cleanup_completed_job(&dest, &shared);
    Ok(())
}

/// A YouTube stream (`googlevideo.com`) names its exact size (`clen`) and
/// type (`mime`) in its own address, and always serves byte ranges. While
/// YouTube holds a stream for the length of its pre-roll ad, the size probe
/// is refused (403): without these facts the leg fell back to one plain
/// stream of the whole file, which YouTube throttles to 1-2 MB/s, and which
/// keeps no resume journal, so Resume started again from 0.
pub(crate) fn with_stream_facts(
    probed: (Option<u64>, bool, Option<String>, Option<String>),
    url: &str,
) -> (Option<u64>, bool, Option<String>, Option<String>) {
    let (total, range, ctype, disp) = probed;
    if total.is_some() || !is_googlevideo_url(url) {
        return (total, range, ctype, disp);
    }
    let Some(q) = url::Url::parse(url).ok() else { return (total, range, ctype, disp) };
    let param = |k: &str| q.query_pairs().find(|(n, _)| n == k).map(|(_, v)| v.into_owned());
    match param("clen").and_then(|c| c.parse::<u64>().ok()).filter(|c| *c > 0) {
        Some(clen) => (Some(clen), true, ctype.or_else(|| param("mime")), disp),
        None => (total, range, ctype, disp),
    }
}

pub(crate) async fn download_adaptive_inner(
    video_url: String,
    audio_url: Option<String>,
    mut dest: PathBuf,
    connections: usize,
    opts: EngineOpts,
    shared: Arc<SharedState>,
    claimed: bool,
) -> Result<()> {
    let video_url = normalize_media_url(&video_url);
    let audio_url = audio_url.map(|u| normalize_media_url(&u));
    let _job = if claimed {
        None
    } else {
        Some(claim_dest_job(&dest).ok_or_else(|| {
            anyhow!("this destination is already downloading elsewhere — wait for it or remove the duplicate queue entry")
        })?)
    };
    let client = opts.build_client()?;
    // Merging needs ffmpeg: resolve (and, for the app's own copy, fetch it)
    // BEFORE any bytes move, not after two quarter-gigabyte legs finish.
    // Progressive (single-file) qualities never reach this path.
    if audio_url.as_deref().map(|u| u.starts_with("http")).unwrap_or(false)
        && ffmpeg_path().is_none()
        // Android joins them with its own muxer.
        && !cfg!(target_os = "android")
    {
        shared.set_phase("Fetching ffmpeg");
        ensure_ffmpeg(&client).await.map_err(|e| {
            anyhow!(
                "this quality needs merging (video-only + audio), and {e:#}; 720p and below download as single files without it"
            )
        })?;
    }
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // Probe both legs (referer/cookies apply — media servers expect them).
    let (v_total, v_range, vtype, v_disp) = with_stream_facts(probe(&client, &opts, &video_url).await, &video_url);
    shared.resumable.store(v_range, Ordering::SeqCst);
    if opts.allow_rename {
        if let Some(n) = v_disp {
            dest.set_file_name(&n);
            mutex_guard(&shared.resolved_name).replace(n);
        }
    }
    let (a_total, a_range, atype, _) = match &audio_url {
        Some(a) => {
            let (t, r, c, _) = with_stream_facts(probe(&client, &opts, a).await, a);
            (t, r, c, ())
        }
        None => (None, false, None, ()),
    };
    // Container: WebM/Opus legs mux to MKV, MP4/M4A legs stay MP4.
    let webmish = vtype
        .as_deref()
        .map(|c| c.contains("webm") || c.contains("vp9") || c.contains("av01"))
        .unwrap_or(false)
        || atype
            .as_deref()
            .map(|c| c.contains("webm") || c.contains("opus"))
            .unwrap_or(false)
        || video_url.to_ascii_lowercase().contains(".webm")
        || audio_url
            .as_deref()
            .map(|u| u.to_ascii_lowercase().contains(".webm"))
            .unwrap_or(false);
    if audio_url.is_some() && webmish && opts.allow_rename {
        // Android's muxer writes WebM, not MKV.
        dest.set_extension(if cfg!(target_os = "android") { "webm" } else { "mkv" });
        if let Some(name) = dest.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
    }
    if opts.allow_rename && dest.exists() && !opts.overwrite_existing {
        dest = crate::model::conflict_free_dest(&dest);
        if let Some(name) = dest.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
    } else if opts.overwrite_existing && dest.exists() {
        let _ = tokio::fs::remove_file(&dest).await;
    }
    let grand_total = v_total.unwrap_or(0).saturating_add(a_total.unwrap_or(0));
    if grand_total > 0 {
        shared.total.store(grand_total, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
    }
    shared.downloaded.store(0, Ordering::SeqCst);
    {
        let mut totals = mutex_guard(&shared.part_total);
        let mut dones = mutex_guard(&shared.part_done);
        totals.clear();
        dones.clear();
        totals.push((0, grand_total));
        dones.push(0);
    }
    // Work files live in the destination's own work folder, kept across
    // attempts so a resume continues both legs.
    let work = adaptive_work_dir(&dest);
    tokio::fs::create_dir_all(&work).await?;
    let v_dest = work.join("v");
    let a_dest = work.join("a");
    let conns = connections.clamp(1, 32);
    let limiter = std::sync::Arc::new(
        RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
    );
    let sv = Arc::new(SharedState::new());
    let sa = Arc::new(SharedState::new());
    // The legs have their own state, so the job's Pause/Cancel must reach
    // them: Pause is mirrored by the aggregator below, and this guard
    // cancels both legs when the job ends or is aborted (the app's Cancel
    // aborts this future, which used to leave the legs' detached range
    // tasks downloading the whole stream).
    struct CancelLegs(Arc<SharedState>, Arc<SharedState>);
    impl Drop for CancelLegs {
        fn drop(&mut self) {
            self.0.cancelled.store(true, Ordering::SeqCst);
            self.1.cancelled.store(true, Ordering::SeqCst);
        }
    }
    let _cancel_legs = CancelLegs(sv.clone(), sa.clone());
    let v_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let a_done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let has_audio = audio_url.is_some();
    let fut_v = {
        let client = client.clone();
        let opts = opts.clone();
        let limiter = limiter.clone();
        let sub = sv.clone();
        let done_flag = v_done.clone();
        let vd = v_dest.clone();
        async move {
            let r = adaptive_leg(
                &client, &opts, &video_url, &vd, v_total, v_range, conns, sub, limiter, "video",
            )
            .await;
            done_flag.store(true, Ordering::SeqCst);
            r
        }
    };
    let fut_a = {
        let client = client.clone();
        let opts = opts.clone();
        let limiter = limiter.clone();
        let sub = sa.clone();
        let done_flag = a_done.clone();
        let ad = a_dest.clone();
        let au = audio_url.clone();
        async move {
            let r = match au {
                Some(a) => {
                    adaptive_leg(&client, &opts, &a, &ad, a_total, a_range, conns, sub, limiter, "audio").await
                }
                None => Ok(()),
            };
            done_flag.store(true, Ordering::SeqCst);
            r
        }
    };
    let agg = async {
        loop {
            let paused = shared.paused.load(Ordering::SeqCst);
            let cancelled = shared.cancelled.load(Ordering::SeqCst);
            for leg in [&sv, &sa] {
                leg.paused.store(paused, Ordering::SeqCst);
                if cancelled {
                    leg.cancelled.store(true, Ordering::SeqCst);
                }
            }
            let sum = sv.downloaded.load(Ordering::SeqCst)
                .saturating_add(sa.downloaded.load(Ordering::SeqCst));
            shared.downloaded.store(sum, Ordering::SeqCst);
            // Part Info lists every connection of both legs, as IDM does:
            // the picture's first, then the sound's, placed after it.
            {
                let mut totals = Vec::new();
                let mut dones = Vec::new();
                for (leg, base) in [(&sv, 0u64), (&sa, v_total.unwrap_or(0))] {
                    let t = mutex_guard(&leg.part_total).clone();
                    let d = mutex_guard(&leg.part_done).clone();
                    for (i, (a, b)) in t.into_iter().enumerate() {
                        totals.push((a + base, b + base));
                        dones.push(d.get(i).copied().unwrap_or(0));
                    }
                }
                if !totals.is_empty() {
                    *mutex_guard(&shared.part_total) = totals;
                    *mutex_guard(&shared.part_done) = dones;
                }
            }
            if v_done.load(Ordering::SeqCst) && a_done.load(Ordering::SeqCst) {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(150)).await;
        }
        let sum = sv.downloaded.load(Ordering::SeqCst)
            .saturating_add(sa.downloaded.load(Ordering::SeqCst));
        shared.downloaded.store(sum, Ordering::SeqCst);
    };
    let (rv, ra, _) = tokio::join!(fut_v, fut_a, agg);
    // Leg failures must also drop the work dir (unique per job, but litter
    // accumulates across retries otherwise). The aggregated byte counter is
    // reset too: those leg bytes were deleted with the work dir, so keeping
    // them would persist phantom progress (bar jumps backwards on retry,
    // e.g. 31% -> 20%).
    // A failed leg keeps its bytes in the work folder: Resume (or the same
    // quality clicked again in the browser) continues from them.
    if let Err(e) = rv {
        return Err(e);
    }
    if let Err(e) = ra {
        return Err(e);
    }
    // Mux (or plain move when audio-less). The unique work dir is removed on
    // every exit so failed merges never poison the next attempt.
    let finish: Result<()> = if has_audio {
        // Every byte is in: the windows say "Joining video and sound"
        // instead of "100% · 0 s left · Downloading" with a falling speed.
        shared.set_phase("Merging");
        ffmpeg_mux(&v_dest, Some(&a_dest), &dest).await
    } else {
        tokio::fs::rename(&v_dest, &dest)
            .await
            .map_err(|e| anyhow!(io_message(&e)))
    };
    let _ = tokio::fs::remove_dir_all(&work).await;
    if finish.is_err() {
        shared.downloaded.store(0, Ordering::SeqCst);
    }
    finish?;
    let final_len = tokio::fs::metadata(&dest).await.map(|m| m.len()).unwrap_or(0);
    shared.total.store(final_len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    // Ground truth for the merged result (the captured leg may have been
    // video-only, so nothing else names the frame size on this path).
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
    if !opts.expected_sha256.trim().is_empty() {
        if let Err(e) = verify_checksum(&dest, &opts.expected_sha256).await {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(e);
        }
    }
    Ok(())
}
