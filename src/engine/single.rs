//! Plain transfers: single stream, chunked and segmented fallbacks, and the work after a download.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Strict googlevideo-style edges 403 ranges above ~2 MiB while serving
/// small bounded ranges with 206 (verified live against the strict
/// fixture and googlevideo SABR edges).
pub(crate) const STRICT_PART_MAX: u64 = 2 * 1024 * 1024;

/// The wait before the next try. A cut after real progress reconnects almost
/// at once (a second's pause was longer than the pieces of a server that cuts
/// often); one that brings little each time is left alone for a moment.
fn wait_after(stalled: u32, gained: u64) -> std::time::Duration {
    if stalled == 0 && gained >= 1 << 20 {
        std::time::Duration::from_millis(20)
    } else {
        std::time::Duration::from_secs(1 << stalled.min(4))
    }
}

/// Classify a retryable attempt error for the end-of-download summary
/// (cuts vs stalls vs restarts), so the log tells the user what the
/// server actually kept doing instead of just the last error.
pub(crate) fn classify_attempt(msg: &str) -> &'static str {
    if msg.contains("stalled (no data") {
        "stalled"
    } else if msg.contains("bytes") {
        "cut"
    } else {
        "other"
    }
}

/// Next split when parallel ranges get throttled (P2): halve 16→8→4→2→1,
/// then give up (None) and fall back to a plain stream. Halving (not
/// abandoning) survives hosts that tolerate a few ranges but cut under a
/// many-way storm; the last step is still the engine, so its resume journal
/// keeps everything downloaded so far.
pub(crate) fn halve_conns(conns: usize) -> Option<usize> {
    match conns {
        0 | 1 => None,
        2 => Some(1),
        n => Some((n / 2).max(2)),
    }
}

/// Throttling signatures on a segmented failure that halving can survive:
/// range rejections, cut-short parts, and rate limits (429). Hard refusals
/// (401/403/410) are NOT included — parallelism didn't cause those.
pub(crate) fn segmented_throttled(msg: &str) -> bool {
    msg.contains("416")
        || msg.contains("segment short")
        || msg.contains("Range")
        || msg.contains("429")
}

/// Next step after a segmented failure (P-speed): halve the split while
/// throttling may just be a too-wide storm, else one chunked round on
/// cut-happy hosts (1 MiB windows 206 where big ranges 403), else the
/// plain single stream. Pure decision table, unit-tested below.
pub(crate) enum SegFallback {
    Halve(usize),
    Chunked,
    Single,
}

pub(crate) fn seg_fallback(is_final: bool, conns: usize, chunked_ok: bool) -> SegFallback {
    if !is_final {
        if let Some(h) = halve_conns(conns) {
            return SegFallback::Halve(h);
        }
    }
    if chunked_ok {
        SegFallback::Chunked
    } else {
        SegFallback::Single
    }
}

/// Append an attempt summary to a terminal transfer error, e.g.
/// `connection ended early (…) [34 tries: 30 cut, 0 stalled, 4 restarted]`.
/// Visible in full in Queues → Log; the row label shows the head of it.
pub(crate) fn with_attempt_summary(
    e: anyhow::Error,
    attempt: u32,
    cuts: u32,
    stalls: u32,
    restarts: u32,
) -> anyhow::Error {
    anyhow::anyhow!(
        "{e:#} [{attempt} tries: {cuts} cut, {stalls} stalled, {restarts} restarted]"
    )
}

pub(crate) async fn single_stream(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    dest: &PathBuf,
    shared: Arc<SharedState>,
    limiter: std::sync::Arc<RateLimiter>,
) -> Result<()> {
    // Retry the whole stream, resuming from the .dcpart file when the
    // server honors ranges. Throttled CDNs (FB/IG class) cut the socket
    // repeatedly MID-file: attempts that still moved bytes must NOT consume
    // the retry budget, or a big file dies after N cuts (the old bug — every
    // cut burned one retry even with 10 MB of progress). Only consecutive
    // zero-progress attempts fail the download, with an absolute cap so a
    // 1-byte trickle can't loop forever. Mirrors download_range's policy.
    let max_retries = opts.max_retries.max(1);
    let mut stalled = 0u32;
    let mut attempt = 0u32;
    // Attempt telemetry for the final summary (see with_attempt_summary).
    let mut cuts = 0u32;
    let mut stalls = 0u32;
    let mut restarts = 0u32;
    // A 416 (offset rejected — total shrank or server forgot the file) is
    // only worth one clean restart; a second 416 means the URL itself is bad.
    let mut restarted_416 = false;
    loop {
        attempt += 1;
        let len_before = tokio::fs::metadata(dest.with_extension("dcpart"))
            .await
            .map(|m| m.len())
            .unwrap_or(0);
        match single_stream_once(client, opts, url, dest, &shared, &limiter).await {
            Ok(()) => return Ok(()),
            Err(e) => {
                if shared.cancelled.load(Ordering::SeqCst)
                    || e.to_string() == "cancelled"
                {
                    return Err(e);
                }
                // Refusals (403/401/410) AFTER partial progress on a signed
                // link almost always mean expiry (fresh captures work, resume
                // doesn't). Say so plainly instead of a generic refusal —
                // the fix is a fresh capture, not another resume.
                if is_final_http_error(&e) && len_before > 0 && is_fragile_cdn(url) {
                    let got = crate::model::format_bytes(len_before);
                    return Err(final_err(format!(
                        "link expired after {got} — replay the reel and click the download button again for a fresh link, then resume"
                    )));
                }
                // A refusal on FIRST touch can be edge throttling noise (the
                // same URL 206s on immediate retry — verified live), so spend
                // retry budget on it instead of failing instantly. A truly
                // dead link fails every attempt and still reports the refusal
                // with its type intact for the fallback routing above.
                // That noise is googlevideo's; elsewhere the first refusal is
                // the site's answer (30 s of waits only delayed the fallbacks).
                if is_final_http_error(&e) {
                    let budget = if crate::engine::is_googlevideo_url(url) || is_fragile_cdn(url) { max_retries } else { max_retries.min(2) };
                    stalled = stalled.saturating_add(1);
                    if stalled >= budget || attempt >= max_retries * 20 {
                        return Err(e);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1 << stalled.min(4))).await;
                    continue;
                }
                let msg = e.to_string();
                // 412: a bot shield refusing the handshake (the app sends no
                // preconditions). Waiting changes nothing; the browser-like
                // retry in the fallbacks is what helps.
                if msg.contains("HTTP 412") || msg.contains("412 Precondition") {
                    return Err(e);
                }
                match classify_attempt(&msg) {
                    "cut" => cuts += 1,
                    "stalled" => stalls += 1,
                    _ => {}
                }
                if msg.contains("416") && len_before > 0 && !restarted_416 {
                    // Server rejected our resume offset: drop the prefix and
                    // restart from zero once (never resume a 416 twice).
                    restarted_416 = true;
                    restarts += 1;
                    let _ = tokio::fs::remove_file(dest.with_extension("dcpart")).await;
                    shared.downloaded.store(0, Ordering::SeqCst);
                    if let Ok(mut g) = shared.part_done.lock() {
                        if let Some(slot) = g.first_mut() {
                            *slot = 0;
                        }
                    }
                    stalled = 0;
                    continue;
                }
                // Attempts append, so file growth == progress. A SHRUNK file
                // means the server ignored our Range (200) and we truncated:
                // count it as a restart, not silent progress.
                let len_after = tokio::fs::metadata(dest.with_extension("dcpart"))
                    .await
                    .map(|m| m.len())
                    .unwrap_or(0);
                if len_after > len_before {
                    stalled = 0;
                } else {
                    if len_after < len_before {
                        restarts += 1;
                    }
                    stalled = stalled.saturating_add(1);
                }
                // A server that drops the connection before a single byte,
                // twice: it refuses this request (often the browser user
                // agent); the caller retries as the app at once instead of
                // after a minute of backing off.
                if stalled >= 2 && len_after == 0 && dropped_at_start(&e) {
                    return Err(with_attempt_summary(e, attempt, cuts, stalls, restarts));
                }
                if stalled >= max_retries || attempt >= max_retries * 20 {
                    return Err(with_attempt_summary(e, attempt, cuts, stalls, restarts));
                }
                tokio::time::sleep(wait_after(stalled, len_after.saturating_sub(len_before))).await;
            }
        }
    }
}

/// The connection was closed before any answer (TLS close without notice).
fn dropped_at_start(e: &anyhow::Error) -> bool {
    let t = format!("{e:#}").to_ascii_lowercase();
    t.contains("close_notify") || t.contains("unexpected eof") || t.contains("connection closed before message completed")
}

pub(crate) async fn single_stream_once(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    dest: &PathBuf,
    shared: &Arc<SharedState>,
    limiter: &std::sync::Arc<RateLimiter>,
) -> Result<()> {
    // Resume support: continue from the existing .dcpart file, but ONLY
    // when it is bound to this exact URL+total (see ResumeMeta). A stale
    // prefix from another URL is discarded, never resumed into this file.
    let tmp = dest.with_extension("dcpart");
    let known_total = if shared.has_total.load(Ordering::SeqCst) {
        Some(shared.total.load(Ordering::SeqCst))
    } else {
        None
    };
    let mut start_at: u64 = resume_offset(dest, "dcpart", url, known_total, 1);

    // Always request a range (even from 0): some media servers truncate
    // plain 200 responses but serve full content for range requests.
    // Bounded when the total is known: strict edges (googlevideo SABR
    // serving, `gir=yes`) 403 open-ended full-file ranges outright while
    // serving the identical bounded window with 206 (verified live).
    let mut req = opts.get(client, url);
    req = if shared.has_total.load(Ordering::SeqCst) {
        let total = shared.total.load(Ordering::SeqCst);
        if total > start_at {
            req.header(
                reqwest::header::RANGE,
                format!("bytes={start_at}-{}", total - 1),
            )
        } else {
            req.header(reqwest::header::RANGE, format!("bytes={start_at}-"))
        }
    } else {
        req.header(reqwest::header::RANGE, format!("bytes={start_at}-"))
    };
    let resp = match req.send().await?.error_for_status() {
        Ok(r) => r,
        Err(e) => {
            let mapped = http_status_err(url, e);
            if start_at == 0 && !is_final_http_error(&mapped) {
                // server dislikes Range (but isn't refusing us): plain GET
                opts.get(client, url)
                    .send()
                    .await?
                    .error_for_status()
                    .map_err(|e| http_status_err(url, e))?
            } else {
                return Err(mapped);
            }
        }
    };
    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
        eprintln!(
            "[dbg] media status={} len={:?} range={:?} ctype={:?}",
            resp.status(),
            resp.content_length(),
            resp.headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|v| v.to_str().ok()),
            resp.headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
        );
    }

    // If server ignored our Range, restart from 0.
    let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !is_partial && start_at > 0 {
        start_at = 0;
        shared.downloaded.store(0, Ordering::SeqCst);
    }
    // Ground the resume flag in this response (the pre-download probe may
    // have been skipped for expiring CDN links): only a 206 proves ranges.
    // A 200 to a bytes=0- request means ranges are ignored; a 200 after a
    // nonzero offset restart means the same after truncation above.
    if is_partial {
        shared.resumable.store(true, Ordering::SeqCst);
    } else if start_at > 0 || resp.status() == reqwest::StatusCode::OK {
        shared.resumable.store(false, Ordering::SeqCst);
    }
    // Adopt server-advertised total when we didn't have one.
    if !shared.has_total.load(Ordering::SeqCst) {
        if let Some(len) = resp.content_length() {
            shared.total.store(len.saturating_add(start_at), Ordering::SeqCst);
            shared.has_total.store(true, Ordering::SeqCst);
        }
    }
    // Single part view for the details dialog.
    {
        let total = shared.total.load(Ordering::SeqCst);
        let mut totals = mutex_guard(&shared.part_total);
        let mut dones = mutex_guard(&shared.part_done);
        totals.clear();
        dones.clear();
        totals.push((0, total));
        dones.push(start_at);
    }
    shared.downloaded.store(start_at, Ordering::SeqCst);

    // Open for resume: keep existing bytes (seek/append below), no truncate.
    #[allow(clippy::suspicious_open_options)]
    let mut raw = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .open(&tmp)
        .await?;
    if start_at > 0 && is_partial {
        raw.seek(std::io::SeekFrom::Start(start_at)).await?;
    } else {
        // Not resuming (fresh start, or the server ignored Range and
        // `start_at` was reset to 0 above): drop the old bytes. Testing
        // `start_at > 0` here could never be true after that reset, so a
        // restart overwrote the front of the old part file and kept its tail.
        raw.set_len(0).await?;
    }
    let mut file = tokio::io::BufWriter::with_capacity(WRITE_BUF, raw);

    let per_conn_limit = opts.speed_limit_bps; // single connection gets full budget
    let _ = per_conn_limit;
    // Stall guard: a hung socket (no bytes at all for the timeout window)
    // must fail the attempt so the retry loop resumes — otherwise a
    // throttled CDN drip-freeze hangs the download forever at 0 B/s.
    // Clamped 15–120 s so slow-but-moving trickles are never killed.
    let stall_timeout = (opts.timeout_secs.max(15)).min(120);
    let mut stream = resp.bytes_stream();
    // Any early exit still flushes what landed: the retry loop measures
    // progress by the file's length, so buffered bytes must not be lost.
    let mut failure: Option<anyhow::Error> = None;
    loop {
        let next = match tokio::time::timeout(
            std::time::Duration::from_secs(stall_timeout),
            stream.next(),
        )
        .await
        {
            Ok(n) => n,
            Err(_) => {
                failure = Some(anyhow!(
                    "stalled (no data for {stall_timeout}s) — resuming"
                ));
                break;
            }
        };
        let Some(chunk) = next else { break };
        if let Err(e) = wait_if_paused(&shared).await {
            failure = Some(e);
            break;
        }
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                failure = Some(anyhow!("network: {e}"));
                break;
            }
        };
        file.write_all(&bytes)
            .await
            .map_err(|e| anyhow!(io_message(&e)))?;
        shared.downloaded.fetch_add(bytes.len() as u64, Ordering::SeqCst);
        if let Ok(mut g) = shared.part_done.lock() {
            if let Some(slot) = g.first_mut() {
                *slot = slot.saturating_add(bytes.len() as u64);
            }
        }
        limiter.consume(bytes.len() as u64).await;
    }
    file.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
    drop(file);
    if let Some(e) = failure {
        return Err(e);
    }
    // A clean-but-early socket close yields a short stream with NO error —
    // the classic Facebook/IG CDN failure ("connection ended early" in the
    // UI). When the total is known, verify the landed bytes and fail so the
    // retry loop resumes from the .dcpart offset instead of finalizing a
    // truncated file as success (which the app would then report as a
    // generic failure with no resume happening).
    if shared.has_total.load(Ordering::SeqCst) {
        let want = shared.total.load(Ordering::SeqCst);
        let got = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
        if want > 0 && got < want {
            return Err(anyhow!(
                "connection ended early (got {got} of {want} bytes) — resuming"
            ));
        }
        // Unknown totals (chunked / lengthless responses) can end cleanly yet
        // short after a dropped socket: re-probe once, and if the server now
        // reports MORE than we received, fail so the retry loop resumes instead
        // of finalizing a truncated file as "Completed".
    } else {
        let got = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
        let (t, _, _, _) = probe(client, opts, url).await;
        if let Some(total) = t {
            shared.total.store(total, Ordering::SeqCst);
            shared.has_total.store(true, Ordering::SeqCst);
            if total > got {
                return Err(anyhow!(
                    "stream ended short ({got} of {total} bytes) — resuming"
                ));
            }
        }
    }
    tokio::fs::rename(&tmp, dest)
        .await
        .map_err(|e| anyhow!(io_message(&e)))?;
    Ok(())
}

/// Sequential chunked download for throttling signed CDNs (FB/IG reels).
///
/// Failure mode it fixes: some CDN edges cap *bytes per connection*
/// (~1 MB observed on fbcdn — every stream dies at the same offset). A
/// single long stream can then NEVER finish: each resume restarts (or
/// truncates on a 200) and dies at the same ~1 MB mark, burning all 100
/// attempts at a frozen offset. Small bounded ranges (1 MiB) each complete
/// under the cap, and any cut only loses the in-flight chunk — the file
/// offset on disk is the resume point, so progress is strictly additive.
///
/// Requires a known total (browser-measured size or a prior probe);
/// callers fall back to `single_stream` when it is unknown.
pub(crate) const FRAGILE_CHUNK: u64 = 1024 * 1024;

#[allow(clippy::too_many_arguments)]
pub(crate) async fn chunked_stream(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    dest: &PathBuf,
    mut total: u64,
    shared: Arc<SharedState>,
    limiter: std::sync::Arc<RateLimiter>,
) -> Result<()> {
    let tmp = dest.with_extension("dcpart");
    let max_retries = opts.max_retries.max(1);
    let stall_timeout = (opts.timeout_secs.max(15)).min(120);
    // Bind resume state first: a prefix from another URL is discarded here,
    // so every chunk below appends bytes of THIS file only (see ResumeMeta).
    resume_offset(dest, "dcpart", url, Some(total), 1);
    // One restart-from-zero per download (stale offset / shrunken file).
    let mut restarted = false;
    let mut stalled = 0u32;
    let mut attempt = 0u32;
    // Attempt telemetry for the final summary (see with_attempt_summary).
    let mut cuts = 0u32;
    let mut stalls = 0u32;
    let mut restarts = 0u32;
    // Consecutive refusals on a live offset: strict edges throttle bursts
    // with 403s that clear after a breather (verified live: the same range
    // 206s again). Back off hard a few times before declaring expiry —
    // instant expiry misdiagnosed throttling and killed good links.
    let mut refusals = 0u32;
    // Single part view for the dialogs (no lock held across awaits).
    let have_now = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    {
        let mut totals = mutex_guard(&shared.part_total);
        let mut dones = mutex_guard(&shared.part_done);
        totals.clear();
        dones.clear();
        totals.push((0, total));
        dones.push(have_now);
    }
    // Progress restarts from what is really on disk: after a failed parallel
    // run (its parts deleted) the counter still held those bytes and this
    // stream added its own on top (40 MB + 50 MB on a 50 MB file).
    shared.downloaded.store(have_now, Ordering::SeqCst);
    loop {
        attempt += 1;
        let offset = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
        if total > 0 && offset >= total {
            break;
        }
        if shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        wait_if_paused(&shared).await?;
        let end = if total > 0 {
            (offset.saturating_add(FRAGILE_CHUNK).saturating_sub(1)).min(total.saturating_sub(1))
        } else {
            offset.saturating_add(FRAGILE_CHUNK).saturating_sub(1)
        };
        let want = end.saturating_sub(offset).saturating_add(1);
        let len_before = offset;
        match chunked_once(client, opts, url, &tmp, offset, end, want, stall_timeout, &shared, &limiter).await {
            Ok(wrote) => {
                stalled = 0;
                refusals = 0;
                if total > 0 && offset.saturating_add(wrote) >= total {
                    break;
                }
                if wrote == 0 {
                    stalled = stalled.saturating_add(1);
                }
            }
            Err(e) => {
                if shared.cancelled.load(Ordering::SeqCst) || e.to_string() == "cancelled" {
                    return Err(e);
                }
                if is_final_http_error(&e) {
                    // Refusal on a live offset: throttle burst OR expiry.
                    // Throttle clears after a breather; expiry never does —
                    // so absorb a couple refusals with backoffs first and
                    // only call it expired when it persists (kept short so a
                    // gated YouTube quality fails fast instead of sitting at
                    // 20% with 0 B/s for minutes).
                    if len_before > 0 {
                        if refusals < 2 {
                            refusals += 1;
                            let wait = (2u64 << refusals.min(4)).min(30);
                            tokio::time::sleep(std::time::Duration::from_secs(wait)).await;
                            continue;
                        }
                        // SABR-gated streams (`gir=yes`) expose only their
                        // first ~minute to plain ranged GETs — verified live
                        // from this machine: varying headers, cookies, a fresh
                        // resolve and even a signed-in page fetch all 403 past
                        // the same offset while the same URL serves the prefix
                        // fine. That reads exactly like expiry ("progress then
                        // persistent refusal") but re-capturing cannot help, so
                        // say what is actually going on.
                        if url.contains("gir=yes") {
                            let got = crate::model::format_bytes(len_before);
                            return Err(final_err(format!(
                                "YouTube serves only the first ~1 minute of this quality outside the browser (got {got}) — its 1080p+ streams are SABR-gated for every non-browser client, so they cannot be downloaded directly"
                            )));
                        }
                        let got = crate::model::format_bytes(len_before);
                        return Err(final_err(format!(
                            "link expired after {got} ({refusals} refusals) — replay the reel and click the download button again for a fresh link, then resume"
                        )));
                    }
                    // First-touch refusal: retry within budget (edge throttle
                    // noise 206s on immediate retry — verified live).
                    // That noise is googlevideo's; elsewhere a refusal of the
                    // very first request is the site's answer, and waiting
                    // 2+4+8+16 s for it only delayed the fallbacks (a
                    // different agent, the bot-shield retry) by 30 s.
                    let budget = if crate::engine::is_googlevideo_url(url) || is_fragile_cdn(url) { max_retries } else { max_retries.min(2) };
                    stalled = stalled.saturating_add(1);
                    if stalled >= budget || attempt >= max_retries * 30 {
                        return Err(e);
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(1 << stalled.min(4))).await;
                    continue;
                }
                let msg = e.to_string();
                // 412: a bot shield refusing the handshake (the app sends no
                // preconditions). Waiting changes nothing; the browser-like
                // retry in the fallbacks is what helps.
                if msg.contains("HTTP 412") || msg.contains("412 Precondition") {
                    return Err(e);
                }
                match classify_attempt(&msg) {
                    "cut" => cuts += 1,
                    "stalled" => stalls += 1,
                    _ => {}
                }
                if msg.contains("416") && !restarted {
                    // Offset rejected (file shrank server-side?): refresh the
                    // total once and restart from zero instead of wedging.
                    restarted = true;
                    restarts += 1;
                    let _ = tokio::fs::remove_file(&tmp).await;
                    shared.downloaded.store(0, Ordering::SeqCst);
                    if let Ok(mut g) = shared.part_done.lock() {
                        if let Some(slot) = g.first_mut() {
                            *slot = 0;
                        }
                    }
                    let (t, _, _, _) = probe(client, opts, url).await;
                    {
                        if let Some(t) = t {
                            total = t;
                            shared.total.store(t, Ordering::SeqCst);
                            shared.has_total.store(true, Ordering::SeqCst);
                            // Rebind resume state to the refreshed total.
                            write_resume_meta(dest, url, Some(t), 1);
                        }
                    }
                    stalled = 0;
                    continue;
                }
                let len_after = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
                if len_after > len_before {
                    stalled = 0;
                } else {
                    if len_after < len_before {
                        restarts += 1;
                    }
                    stalled = stalled.saturating_add(1);
                }
                // A server that drops the connection before a single byte,
                // twice: it refuses this request (often the browser user
                // agent); the caller retries as the app at once instead of
                // after a minute of backing off.
                if stalled >= 2 && len_after == 0 && dropped_at_start(&e) {
                    return Err(with_attempt_summary(e, attempt, cuts, stalls, restarts));
                }
                if stalled >= max_retries || attempt >= max_retries * 30 {
                    return Err(with_attempt_summary(e, attempt, cuts, stalls, restarts));
                }
                tokio::time::sleep(wait_after(stalled, len_after.saturating_sub(len_before))).await;
            }
        }
    }
    shared.downloaded.store(
        tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0),
        Ordering::SeqCst,
    );
    let got = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    if total > 0 && got < total {
        return Err(anyhow!(
            "connection ended early (got {got} of {total} bytes) — resuming"
        ));
    }
    tokio::fs::rename(&tmp, dest)
        .await
        .map_err(|e| anyhow!(io_message(&e)))?;
    Ok(())
}

/// One chunk of [`chunked_stream`]: GET `bytes=offset-end`, append exactly
/// that window to `tmp`. Returns bytes appended. A 200 (Range ignored) is
/// sliced down to our window by discarding the prefix — works as far as the
/// connection survives; a short stream is a retryable error, never silent.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn chunked_once(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    tmp: &PathBuf,
    offset: u64,
    end: u64,
    want: u64,
    stall_timeout: u64,
    shared: &Arc<SharedState>,
    limiter: &std::sync::Arc<RateLimiter>,
) -> Result<u64> {
    let resp = opts
        .get(client, url)
        .header(reqwest::header::RANGE, format!("bytes={offset}-{end}"))
        .send()
        .await?;
    let resp = resp
        .error_for_status()
        .map_err(|e| http_status_err(url, e))?;
    if std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok() {
        eprintln!(
            "[dbg] chunk range={offset}-{end} status={} len={:?}",
            resp.status(),
            resp.content_length(),
        );
    }
    let is_partial = resp.status() == reqwest::StatusCode::PARTIAL_CONTENT;
    if !is_partial {
        shared.resumable.store(false, Ordering::SeqCst);
    } else {
        shared.resumable.store(true, Ordering::SeqCst);
    }
    // Kept for the short error below: a zero-byte range with a 200/empty
    // body vs a cut 206 mean very different things (see probe_range_once).
    let resp_status = resp.status();
    let resp_len = resp.content_length();
    let mut file = tokio::io::BufWriter::with_capacity(
        WRITE_BUF,
        tokio::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(tmp)
            .await?,
    );
    // Bytes to skip when slicing a 200 response down to our window.
    let mut to_skip = if is_partial { 0 } else { offset };
    let mut to_take = want;
    let mut wrote = 0u64;
    let mut stream = resp.bytes_stream();
    // Any early exit still flushes what landed: the retry loops measure
    // progress by the file's length, so buffered bytes must never be lost
    // (a cut would otherwise replay the same offset forever).
    let mut failure: Option<anyhow::Error> = None;
    loop {
        if to_take == 0 {
            break;
        }
        let next = match tokio::time::timeout(
            std::time::Duration::from_secs(stall_timeout),
            stream.next(),
        )
        .await
        {
            Ok(n) => n,
            Err(_) => {
                failure = Some(anyhow!(
                    "stalled (no data for {stall_timeout}s) — resuming"
                ));
                break;
            }
        };
        let Some(chunk) = next else { break };
        if let Err(e) = wait_if_paused(shared).await {
            failure = Some(e);
            break;
        }
        let bytes = match chunk {
            Ok(b) => b,
            Err(e) => {
                failure = Some(anyhow!("network: {e}"));
                break;
            }
        };
        let mut data = &bytes[..];
        if to_skip > 0 {
            let cut = (to_skip as usize).min(data.len());
            data = &data[cut..];
            to_skip -= cut as u64;
            if data.is_empty() {
                continue;
            }
        }
        let take = (to_take as usize).min(data.len());
        data = &data[..take];
        if data.is_empty() {
            break;
        }
        file.write_all(data)
            .await
            .map_err(|e| anyhow!(io_message(&e)))?;
        wrote += data.len() as u64;
        to_take -= data.len() as u64;
        shared.downloaded.fetch_add(data.len() as u64, Ordering::SeqCst);
        if let Ok(mut g) = shared.part_done.lock() {
            if let Some(slot) = g.first_mut() {
                *slot = slot.saturating_add(data.len() as u64);
            }
        }
        limiter.consume(data.len() as u64).await;
    }
    file.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
    drop(file);
    if let Some(e) = failure {
        return Err(e);
    }
    if wrote != want {
        // Zero-byte ranges name the cause: an empty/ignored range (200, no
        // body) means resume is impossible on this URL; a cut 206 means
        // throttling (resume works). The Queues log shows the full text.
        if wrote == 0 {
            return Err(anyhow!(
                "empty range {offset}-{end} (status {resp_status}, len {resp_len:?}) — resuming"
            ));
        }
        return Err(anyhow!(
            "connection ended early (got {wrote} of {want} bytes in range {offset}-{end}) — resuming"
        ));
    }
    Ok(wrote)
}

/// Multi-connection download through the reusable engine crate
/// (`crates/downloadcraft-engine`): dynamic segmentation with work stealing,
/// one pre-allocated file, a crash-safe resume journal, throttling and
/// connection-limit detection, expired-link refresh. This wrapper maps the
/// app's options, pause/stop flags, progress view and errors onto it.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn segmented(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    dest: &PathBuf,
    total: u64,
    connections: usize,
    shared: Arc<SharedState>,
    limiter: std::sync::Arc<RateLimiter>,
) -> Result<()> {
    use downloadcraft_engine as dce;
    // Strict googlevideo edges 403 ranges above ~2 MiB: ask in windows.
    let strict = is_googlevideo_url(url);
    // The TV client's links serve bigger ranges at full speed (one 60 MiB
    // request crawls at ~2 MB/s, 10 MiB pieces run at ~14 MB/s a link).
    let piece = if crate::youtube::tv_link(url) { 8 * 1024 * 1024 } else { STRICT_PART_MAX };
    let config = dce::Config {
        connections: connections.clamp(1, 32),
        max_request: strict.then_some(piece),
        min_split: if strict { piece } else { 1024 * 1024 },
        // Each fresh googlevideo link may come from another edge server with
        // its own Last-Modified for the same file (a resume threw 128 MB away
        // on "Last-Modified changed"); the link's own clen/lmt pin the file.
        size_identity: strict,
        // Options -> Downloads: "Ignore file modification time changes
        // when resuming a download".
        ignore_modified: crate::model::ui_pref_bool("ignore_mtime_change", false),
        stall_timeout: std::time::Duration::from_secs(opts.timeout_secs.clamp(15, 120)),
        max_retries: opts.max_retries.max(1),
        ..dce::Config::default()
    };
    // Settings: "Use several networks at once".
    let mut nets = Vec::new();
    if connections > 1 && total >= 8 * 1024 * 1024 {
        nets = super::networks::answering(opts, url, total, crate::netlock::shared()).await;
        if nets.len() > 1 {
            let names: Vec<&str> = nets.iter().map(|n| n.name.as_str()).collect();
            job_log(&opts.log_key, format!("over {} networks at once: {}", nets.len(), names.join(", ")));
        }
    }
    let request = super::networks::requests(client.clone(), opts.clone(), nets);
    let mut dl = dce::Downloader::with_request(request).config(config).limiter(limiter);
    if let Some(gate) = host_gate(url, opts.per_host_conns) {
        dl = dl.connection_gate(gate);
    }
    // A stream link that dies mid-file is re-resolved from its page; the
    // engine keeps every byte already on disk when the size still matches.
    if strict && is_youtube_page(&opts.referer) {
        let (c, o, s) = (client.clone(), opts.clone(), shared.clone());
        dl = dl.on_link_expired(Arc::new(move |old: String| {
            let (c, o, s) = (c.clone(), o.clone(), s.clone());
            Box::pin(async move {
                // The leg that expired: the video's or the sound's link,
                // matched by its itag (the sound leg used to get the
                // video's link, whose size never matched).
                let itag = |u: &str| {
                    url::Url::parse(u).ok().and_then(|u| u.query_pairs().find(|(k, _)| k == "itag").map(|(_, v)| v.into_owned()))
                };
                let want = itag(&old);
                resolve_media(&c, &o, &o.referer, &s)
                    .await
                    .map(|hit| match hit.pair_url {
                        Some(a) if want.is_some() && itag(&a) == want => a,
                        _ => hit.url,
                    })
                    .filter(|u| *u != old && is_googlevideo_url(u))
            })
        }));
    }
    // Part files of the old fixed-split engine (0.9.8 and earlier) cannot be
    // continued by this one.
    for i in 0..16 {
        let _ = tokio::fs::remove_file(dest.with_extension(format!("dcpart{i}"))).await;
    }
    dbg_step("engine starts");
    let job = dce::Job::new(url, dest.clone())
        .size_hint(Some(total), true)
        .work_dir(work_dir())
        .resume_key(dest.to_string_lossy())
        .mirrors(opts.mirrors.clone());
    run_dce(dl, job, url, total, &shared, &opts.log_key).await.map(|_| ())
}

/// A form (POST) download the browser handed over: repeat the POST with its
/// body and headers. The first request doubles as the probe; when the server
/// also answers ranged POSTs, more connections join, otherwise one stream
/// fetches it (the engine decides from the reply).
pub(crate) async fn post_download(
    url: &str,
    dest: &PathBuf,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
) -> Result<()> {
    use downloadcraft_engine as dce;
    let b = opts.browser.clone().unwrap_or_default();
    let body = crate::model::base64_decode(&b.body).ok_or_else(|| anyhow!("the form data could not be read"))?;
    let client = opts.build_client()?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let limiter = Arc::new(RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()));
    let config = dce::Config {
        connections: connections.clamp(1, 32),
        stall_timeout: std::time::Duration::from_secs(opts.timeout_secs.clamp(15, 120)),
        max_retries: opts.max_retries.max(1),
        ..dce::Config::default()
    };
    let (c, o) = (client.clone(), opts.clone());
    let request: dce::RequestFn = Arc::new(move |u: &str| o.apply(c.post(u), Some(u)).body(body.clone()));
    let dl = dce::Downloader::with_request(request).config(config).limiter(limiter);
    shared.resumable.store(false, Ordering::SeqCst);
    let job = dce::Job::new(url, dest.clone()).work_dir(work_dir());
    let out = run_dce(dl, job, url, 0, shared, &opts.log_key).await?;
    // Name from the server's Content-Disposition when ours is a placeholder.
    if opts.allow_rename {
        let cur = dest.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        if let Some(name) = out.filename.map(|n| sanitize_filename(&n)).filter(|n| *n != cur) {
            if crate::model::is_fallback_filename(&cur) || !cur.contains('.') {
                let target = crate::model::conflict_free_dest(&dest.with_file_name(&name));
                if tokio::fs::rename(dest, &target).await.is_ok() {
                    if let Some(n) = target.file_name() {
                        mutex_guard(&shared.resolved_name).replace(n.to_string_lossy().to_string());
                    }
                }
            }
        }
    }
    Ok(())
}

/// Run one engine-crate download with the app's pause/stop flags bridged in
/// and its progress bridged out; errors in the app's vocabulary.
pub(crate) async fn run_dce(
    mut dl: downloadcraft_engine::Downloader,
    job: downloadcraft_engine::Job,
    url: &str,
    total: u64,
    shared: &Arc<SharedState>,
    log: &str,
) -> Result<downloadcraft_engine::Outcome> {
    use downloadcraft_engine as dce;
    let dbg = std::env::var("DOWNLOAD_CRAFT_DEBUG").is_ok();
    let key = log.to_string();
    dl = dl.on_event(Arc::new(move |e: &dce::Event| {
        if dbg {
            eprintln!("[dbg] engine: {e}");
        }
        job_log(&key, e.to_string());
    }));
    let progress = Arc::new(dce::Progress::default());
    let control = Arc::new(dce::Control::default());
    let done = Arc::new(AtomicBool::new(false));
    let bridge = {
        let (progress, control, shared, done) = (progress.clone(), control.clone(), shared.clone(), done.clone());
        let key = log.to_string();
        tokio::spawn(async move {
            // Every 30 s in the log: how far, how fast, on how many
            // connections, and how long is left.
            let mut last_line = std::time::Instant::now();
            let mut last_bytes = shared.downloaded.load(Ordering::SeqCst);
            loop {
                sync_engine_progress(&progress, &control, &shared, total);
                // Preview while downloading: fill where the player reads.
                control.play_from(player_at(&key));
                if done.load(Ordering::SeqCst) {
                    break;
                }
                if last_line.elapsed() >= std::time::Duration::from_secs(30) {
                    let got = shared.downloaded.load(Ordering::SeqCst);
                    let rate = got.saturating_sub(last_bytes) as f64 / last_line.elapsed().as_secs_f64();
                    let all = shared.total.load(Ordering::SeqCst);
                    let left = if rate > 1.0 && all > got {
                        format!(" · about {} left", log_duration(std::time::Duration::from_secs_f64((all - got) as f64 / rate)))
                    } else {
                        String::new()
                    };
                    job_log(
                        &key,
                        format!(
                            "progress: {} · {}/s · {} connections{left}",
                            log_progress(&shared),
                            crate::model::format_bytes(rate as u64),
                            progress.connections()
                        ),
                    );
                    last_line = std::time::Instant::now();
                    last_bytes = got;
                }
                tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            }
        })
    };
    let result = dl.download(job, progress.clone(), control.clone()).await;
    done.store(true, Ordering::SeqCst);
    // Stopped at once (the copy just below is the final one): awaiting it
    // waited out its 100 ms sleep, which every download paid at the end.
    bridge.abort();
    let _ = bridge.await;
    sync_engine_progress(&progress, &control, shared, total);
    match result {
        Ok(out) => {
            if out.url_refreshed {
                shared.set_note("the download link expired mid-download and was refreshed automatically");
            }
            // Options -> Save to: "Set file creation date as provided by
            // the server".
            if crate::model::ui_pref_bool("server_file_time", false) {
                if let Some(lm) = out.last_modified.as_deref() {
                    set_file_date(&out.path, lm);
                }
            }
            Ok(out)
        }
        Err(e) => Err(engine_error(url, e)),
    }
}

/// Give `path` the server's date (an HTTP Last-Modified): its modified
/// time, and on Windows its created time too. Best effort.
pub(crate) fn set_file_date(path: &std::path::Path, http_date: &str) {
    let Ok(t) = chrono::DateTime::parse_from_rfc2822(http_date.trim()) else { return };
    let Ok(secs) = u64::try_from(t.timestamp()) else { return };
    let when = std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs);
    let Ok(f) = std::fs::OpenOptions::new().write(true).open(path) else { return };
    #[allow(unused_mut)]
    let mut times = std::fs::FileTimes::new().set_modified(when).set_accessed(when);
    #[cfg(windows)]
    {
        use std::os::windows::fs::FileTimesExt;
        times = times.set_created(when);
    }
    let _ = f.set_times(times);
}

/// Copy the engine's progress into the app's shared state and the app's
/// pause/stop flags into the engine.
pub(crate) fn sync_engine_progress(
    progress: &downloadcraft_engine::Progress,
    control: &downloadcraft_engine::Control,
    shared: &SharedState,
    total: u64,
) {
    if shared.cancelled.load(Ordering::SeqCst) {
        control.cancel();
    }
    if shared.paused.load(Ordering::SeqCst) {
        control.pause();
    } else {
        control.resume();
    }
    let want = shared.want_conns.swap(0, Ordering::SeqCst);
    if want > 0 {
        control.set_connections(want as usize);
    }
    let segs = progress.segments();
    if !segs.is_empty() {
        let size = progress.total().unwrap_or(total);
        *mutex_guard(&shared.part_total) = segs
            .iter()
            .map(|s| (s.start, if s.end == u64::MAX { size.saturating_sub(1) } else { s.end.saturating_sub(1) }))
            .collect();
        *mutex_guard(&shared.part_done) = segs.iter().map(|s| s.done).collect();
        let now: Vec<(u64, u64)> = segs.iter().filter(|s| s.written > 0).map(|s| (s.start, s.start + s.written)).collect();
        let sum = |v: &[(u64, u64)]| v.iter().map(|(a, b)| b - a).sum::<u64>();
        let mut w = mutex_guard(&shared.written);
        if sum(&now) < sum(&w.0) {
            w.1 += 1;
        }
        w.0 = now;
    }
    // Until the engine has its piece map (read from the resume journal, or
    // planned fresh) its counter says 0: copying that would drop a download
    // that already got 20% in the background (the Download window's early
    // start) back to 0 in the bar and the progress window.
    if !segs.is_empty() || progress.downloaded() > shared.downloaded.load(Ordering::SeqCst) {
        shared.downloaded.store(progress.downloaded(), Ordering::SeqCst);
    }
    shared.resumable.store(progress.resumable(), Ordering::SeqCst);
    if let Some(t) = progress.total().filter(|t| *t > 0) {
        shared.total.store(t, Ordering::SeqCst);
        shared.has_total.store(true, Ordering::SeqCst);
    }
}

/// Engine errors in the app's vocabulary: refusals stay final (no retry
/// storms), throttling keeps the words the fallback ladder looks for.
pub(crate) fn engine_error(url: &str, e: downloadcraft_engine::Error) -> anyhow::Error {
    use downloadcraft_engine::Error as E;
    match e {
        E::Cancelled => anyhow!("cancelled"),
        E::Http { status, .. } => http_code_err(url, status),
        E::LinkExpired { status, downloaded } => final_err(format!(
            "link expired after {} (HTTP {status}) — capture the download again for a fresh link; it resumes where it stopped",
            crate::model::format_bytes(downloaded)
        )),
        E::Throttled { status } => anyhow!("the server keeps throttling the Range requests (HTTP {status})"),
        E::FileChanged(why) => anyhow!("the file on the server changed during the download ({why})"),
        E::HtmlPage => anyhow!(
            "the server sent a web page instead of the file — it likely needs a login: capture the download with the browser extension"
        ),
        E::Network(msg) => anyhow!("{msg} (segment short after retries)"),
        E::Io(e) => anyhow!(io_message(&e)),
        other => anyhow!("{other}"),
    }
}
