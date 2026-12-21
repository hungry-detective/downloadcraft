//! HLS: playlists, keys, segments, live recording and stream facts.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// Resolve a possibly-relative HLS URI against its playlist URL.
pub(crate) fn hls_abs(base: &str, uri: &str) -> String {
    if uri.starts_with("http://") || uri.starts_with("https://") {
        return uri.to_string();
    }
    if let Ok(b) = url::Url::parse(base) {
        if let Ok(u) = b.join(uri) {
            return u.to_string();
        }
    }
    uri.to_string()
}

/// Pick the highest-BANDWIDTH variant from a master playlist.
/// Returns None when this is already a media playlist.
pub(crate) fn hls_pick_variant(text: &str, base: &str) -> Option<String> {
    let mut best: Option<(u64, String)> = None;
    let mut lines = text.lines().peekable();
    while let Some(line) = lines.next() {
        let t = line.trim();
        if t.starts_with("#EXT-X-STREAM-INF") {
            // Tag form: #EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=...
            // (the first kv carries the tag prefix before the colon).
            let bw = t
                .split([':', ',', ' '])
                .find_map(|kv| {
                    let kv = kv.trim();
                    kv.strip_prefix("BANDWIDTH=")
                        .or_else(|| kv.strip_prefix("bandwidth="))
                        .and_then(|v| v.parse::<u64>().ok())
                })
                .unwrap_or(0);
            // Next non-empty, non-comment line is the variant URI.
            let mut uri: Option<String> = None;
            while let Some(n) = lines.next() {
                let n = n.trim();
                if n.is_empty() || n.starts_with('#') {
                    continue;
                }
                uri = Some(n.to_string());
                break;
            }
            if let Some(u) = uri {
                let abs = hls_abs(base, &u);
                if best.as_ref().map(|(b, _)| bw > *b).unwrap_or(true) {
                    best = Some((bw, abs));
                }
            }
        }
    }
    best.map(|(_, u)| u)
}

pub(crate) fn hls_segments(text: &str, base: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        out.push(hls_abs(base, t));
    }
    out
}

/// Split an EXT-X-KEY attribute list on commas outside quotes.
pub(crate) fn hls_key_attrs(line: &str) -> Vec<(String, String)> {
    let body = line.split_once(':').map(|(_, r)| r).unwrap_or("").trim();
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    for c in body.chars() {
        match c {
            '"' => {
                in_q = !in_q;
                cur.push(c);
            }
            ',' if !in_q => {
                if let Some((k, v)) = cur.split_once('=') {
                    out.push((k.trim().to_string(), v.trim().trim_matches('"').to_string()));
                }
                cur.clear();
            }
            _ => cur.push(c),
        }
    }
    if let Some((k, v)) = cur.split_once('=') {
        out.push((k.trim().to_string(), v.trim().trim_matches('"').to_string()));
    }
    out
}

pub(crate) fn hls_attr(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs
        .iter()
        .find(|(k, _)| k.eq_ignore_ascii_case(key))
        .map(|(_, v)| v.clone())
}

/// One segment's encryption: absolute key URI + optional explicit IV hex.
/// A segment with no entry is plain. Rotation (P3) is just a schedule with
/// more than one distinct URI — supported, not rejected.
#[derive(Debug, Clone)]
pub(crate) struct HlsSegKey {
    pub(crate) uri: String,
    pub(crate) iv_hex: Option<String>,
}

/// Per-segment key schedule from a media playlist: walk lines in order,
/// each `#EXT-X-KEY` sets the key for subsequent segments until the next
/// one (`METHOD=NONE` clears back to plain). URIs are resolved against the
/// playlist URL. Errors on SAMPLE-AES (DRM-ish, never attempted) and
/// unknown methods — but NOT on rotation.
pub(crate) fn hls_key_schedule(text: &str, base: &str) -> Result<Vec<Option<HlsSegKey>>> {
    let mut out: Vec<Option<HlsSegKey>> = Vec::new();
    let mut current: Option<HlsSegKey> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("#EXT-X-KEY") {
            let attrs = hls_key_attrs(t);
            let method = hls_attr(&attrs, "METHOD").unwrap_or_default().to_uppercase();
            if method == "NONE" || method.is_empty() {
                current = None;
                continue;
            }
            if method == "SAMPLE-AES" {
                return Err(anyhow!(
                    "this HLS stream uses SAMPLE-AES encryption — not supported (DRM-adjacent). Use the extension MP4 qualities when the site offers them"
                ));
            }
            if method != "AES-128" {
                return Err(anyhow!("unsupported HLS key method {method}"));
            }
            let uri = hls_attr(&attrs, "URI").unwrap_or_default();
            if uri.is_empty() {
                return Err(anyhow!("HLS AES-128 key has no URI"));
            }
            current = Some(HlsSegKey { uri: hls_abs(base, &uri), iv_hex: hls_attr(&attrs, "IV") });
            continue;
        }
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        out.push(current.clone());
    }
    Ok(out)
}

/// First `#EXT-X-MAP:URI="…"` init section (fragmented MP4 headers that
/// must lead the assembled stream). `BYTERANGE` sub-ranges are not
/// supported — the whole object is fetched; playlists needing a byte slice
/// of the map are rejected loudly at download time.
pub(crate) fn hls_map_init(text: &str, base: &str) -> Result<Option<String>> {
    for line in text.lines() {
        let t = line.trim();
        if !t.starts_with("#EXT-X-MAP:") {
            continue;
        }
        let attrs = hls_key_attrs(t);
        let uri = hls_attr(&attrs, "URI").unwrap_or_default();
        if uri.is_empty() {
            return Err(anyhow!("HLS EXT-X-MAP has no URI — not supported"));
        }
        if hls_attr(&attrs, "BYTERANGE").is_some_and(|b| !b.trim().is_empty()) {
            return Err(anyhow!(
                "this HLS stream needs a byte-range of its init section (EXT-X-MAP BYTERANGE) — not supported yet"
            ));
        }
        return Ok(Some(hls_abs(base, &uri)));
    }
    Ok(None)
}

pub(crate) fn hls_media_sequence(text: &str) -> u64 {
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            return rest.trim().parse::<u64>().unwrap_or(0);
        }
    }
    0
}

/// `#EXT-X-TARGETDURATION` — how often a live playlist gains a segment.
pub(crate) fn hls_target_duration(text: &str) -> u64 {
    for line in text.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("#EXT-X-TARGETDURATION:") {
            let raw = rest.trim();
            return raw
                .split(['.', ',', ' '])
                .next()
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(6);
        }
    }
    6
}

pub(crate) fn parse_hex_iv(s: &str) -> Option<[u8; 16]> {
    let t = s.trim().strip_prefix("0x").or_else(|| s.trim().strip_prefix("0X")).unwrap_or(s.trim());
    if t.len() != 32 || !t.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 16];
    for i in 0..16 {
        out[i] = u8::from_str_radix(&t[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// AES-128-CBC decrypt (raw blocks, no padding — HLS segments are
/// block-aligned by the packager). Backed by the vendored FIPS-197
/// implementation (`crate::aes128`, zero new dependencies).
pub(crate) fn aes128_cbc_decrypt(data: &[u8], key: &[u8; 16], iv: &[u8; 16]) -> Result<Vec<u8>> {
    let mut out = crate::aes128::cbc_decrypt(key, iv, data).map_err(|e| anyhow!("AES: {e}"))?;
    // RFC 8216 §4.3.2.4: AES-128 segments carry PKCS7 padding. Leaving it
    // put 1–16 junk bytes after every segment (breaking TS packet sync and
    // fMP4 box chains in the merged file).
    if let Some(&n) = out.last() {
        let n = n as usize;
        if (1..=16).contains(&n) && n <= out.len() && out[out.len() - n..].iter().all(|b| *b as usize == n) {
            out.truncate(out.len() - n);
        }
    }
    Ok(out)
}

/// HLS VOD download (clean-room, no IDM code): fetch playlist, follow the
/// best variant, fetch segments in parallel (4–8), decrypt AES-128 when
/// present (incl. key rotation, one fetch per distinct key URI), prepend
/// the EXT-X-MAP init section when present, resume via a sidecar map,
/// concat in order. Live playlists (no ENDLIST) are recorded by
/// [`record_live_hls`] until the stream ends or the user stops it; oversize and
/// SAMPLE-AES playlists are rejected with guidance — and DRM
/// (Widevine/FairPlay) is never bypassed.
/// The folder a stream's segments wait in until they are joined: one per
/// download, named after the file ("Movie.parts"), next to it. It goes away
/// after the merge, and with the download when it is removed.
pub fn hls_dir(dest: &std::path::Path) -> std::path::PathBuf {
    let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "download".into());
    dest.with_file_name(format!("{stem}.parts"))
}

/// Segment `i` inside [`hls_dir`].
pub(crate) fn hls_seg(dest: &std::path::Path, i: usize) -> std::path::PathBuf {
    hls_dir(dest).join(format!("{i:05}.seg"))
}

/// Segment files older versions left beside the download ("Movie.hls12"),
/// with their numbers.
pub(crate) fn hls_loose_parts(dest: &std::path::Path) -> Vec<(usize, std::path::PathBuf)> {
    let (Some(dir), Some(stem)) = (dest.parent(), dest.file_stem().map(|s| s.to_string_lossy().to_string())) else {
        return Vec::new();
    };
    let prefix = format!("{stem}.hls");
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    rd.flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let rest = name.strip_prefix(&prefix)?;
            let n = rest.strip_suffix("tmp").unwrap_or(rest);
            if n.is_empty() || !n.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((if rest.ends_with("tmp") { usize::MAX } else { n.parse().ok()? }, e.path()))
        })
        .collect()
}

/// Remove a stream's waiting segments: its folder and any loose ones.
pub fn remove_hls_parts(dest: &std::path::Path) {
    let _ = std::fs::remove_dir_all(hls_dir(dest));
    for (_, f) in hls_loose_parts(dest) {
        let _ = std::fs::remove_file(f);
    }
    let _ = std::fs::remove_file(dest.with_extension("hlsmap"));
}

pub(crate) async fn download_hls(
    playlist_url: &str,
    dest: &PathBuf,
    connections: usize,
    opts: &EngineOpts,
    shared: &Arc<SharedState>,
) -> Result<()> {
    const MAX_SEGS: usize = 2000;
    // An existing file is kept (numbered copy) unless overwrite was chosen,
    // as on the progressive path; the final rename used to replace it
    // silently. A resumable job (segment map or parts at this name) stays.
    let renamed;
    let dest: &PathBuf = if opts.allow_rename
        && dest.exists()
        && !opts.overwrite_existing
        && !dest.with_extension("hlsmap").exists()
        && !dest.with_extension("hls0").exists()
    {
        renamed = crate::model::conflict_free_dest(dest);
        if let Some(name) = renamed.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
        &renamed
    } else {
        dest
    };
    let _job = claim_dest_job(dest).ok_or_else(|| {
        anyhow!("this destination is already downloading elsewhere — wait for it or remove the duplicate queue entry")
    })?;
    let client = opts.build_client()?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    // 1. Master playlist? A server that refuses the player page's full
    // address as Referer (vidsrc's stream hosts answer 400) gets what a
    // browser sends another site: only the page's origin ("https://site/").
    // Every later request of this download then uses that.
    let origin_opts;
    let mut opts = opts;
    let mut pl_url = playlist_url.to_string();
    let mut text = match fetch_playlist_text(&client, opts, &pl_url).await {
        Ok(t) => t,
        Err(e) => match cross_origin_referer(&opts.referer, &pl_url) {
            Some(r) if refused_status(&e) => {
                let mut o = opts.clone();
                o.referer = r;
                origin_opts = o;
                let t = fetch_playlist_text(&client, &origin_opts, &pl_url).await.map_err(|_| e)?;
                opts = &origin_opts;
                t
            }
            _ => return Err(e),
        },
    };
    let external_audio = hls_external_audio(&text);
    if external_audio || text.contains("#EXT-X-BYTERANGE") || text.contains("BYTERANGE=") {
        if external_audio { shared.expects_audio.store(true, Ordering::SeqCst); }
        let mut helper_opts = opts.clone();
        helper_opts.require_audio |= external_audio;
        let exe = ensure_ytdlp(&client).await?;
        return download_with_ytdlp(&exe, playlist_url, dest, connections, &helper_opts, shared).await;
    }
    if text.contains("#EXT-X-STREAM-INF") {
        pl_url = hls_pick_variant(&text, &pl_url).ok_or_else(|| {
            anyhow!("could not pick a variant from this master playlist — use the extension MP4 qualities")
        })?;
        text = opts
            .get(&client, &pl_url)
            .send()
            .await
            .map_err(|e| anyhow!("variant fetch: {e}"))?
            .error_for_status()
            .map_err(|e| anyhow!("variant HTTP: {e}"))?
            .text()
            .await
            .map_err(|e| anyhow!("variant read: {e}"))?;
    }
    if text.contains("#EXT-X-ENDLIST") {
        let seconds: f64 = text.lines().filter_map(|l| l.trim().strip_prefix("#EXTINF:")
            .and_then(|v| v.split(',').next()).and_then(|v| v.parse::<f64>().ok())).sum();
        if seconds.is_finite() && seconds > 0.0 {
            let _ = shared.expected_duration.compare_exchange(0, seconds.round().max(1.0) as u64, Ordering::SeqCst, Ordering::SeqCst);
        }
    }
    let schedule = hls_key_schedule(&text, &pl_url)?;
    let seq0 = hls_media_sequence(&text);
    let segs = hls_segments(&text, &pl_url);
    // Live first: its window is short, sometimes empty right at the start, and
    // it grows instead of carrying a total.
    let is_live = !text.contains("#EXT-X-ENDLIST") && text.contains("#EXT-X-MEDIA-SEQUENCE");
    if is_live {
        return record_live_hls(&client, opts, &pl_url, dest, shared, &text).await;
    }
    if segs.is_empty() {
        return Err(anyhow!("playlist has no media segments — it may have expired"));
    }
    if segs.len() > MAX_SEGS {
        return Err(anyhow!(
            "playlist has too many segments ({} for a finished stream)",
            segs.len()
        ));
    }
    // 2. Key bytes for AES-128, including rotations (P3): every distinct
    // key URI is fetched once up front (bounded — a playlist cycling
    // endless keys is live-ish and refused below).
    let mut distinct: Vec<String> = Vec::new();
    for slot in schedule.iter().flatten() {
        if !distinct.contains(&slot.uri) {
            distinct.push(slot.uri.clone());
        }
    }
    const MAX_KEYS: usize = 8;
    if distinct.len() > MAX_KEYS {
        return Err(anyhow!(
            "this HLS stream cycles through {} encryption keys — not supported",
            distinct.len()
        ));
    }
    let mut key_map: std::collections::HashMap<String, [u8; 16]> =
        std::collections::HashMap::new();
    for uri in &distinct {
        let kb = opts
            .get(&client, uri)
            .send()
            .await
            .map_err(|e| anyhow!("key fetch: {e}"))?
            .error_for_status()
            .map_err(|e| anyhow!("key HTTP: {e}"))?
            .bytes()
            .await
            .map_err(|e| anyhow!("key read: {e}"))?;
        if kb.len() != 16 {
            return Err(anyhow!("HLS key is not 16 bytes — refusing"));
        }
        let mut k = [0u8; 16];
        k.copy_from_slice(&kb);
        key_map.insert(uri.clone(), k);
    }
    let key_map = std::sync::Arc::new(key_map);
    let schedule = std::sync::Arc::new(schedule);
    // 2b. Init section (EXT-X-MAP, P3): fetched once up front (fail fast —
    // without track headers the merge would be unplayable) and prepended
    // at merge time. Re-fetched on resume (tiny); counted in progress.
    let init_bytes: Option<Vec<u8>> = match hls_map_init(&text, &pl_url)? {
        Some(u) => {
            let blob = opts
                .get(&client, &u)
                .send()
                .await
                .map_err(|e| anyhow!("init fetch: {e}"))?
                .error_for_status()
                .map_err(|e| anyhow!("init HTTP: {e}"))?
                .bytes()
                .await
                .map_err(|e| anyhow!("init read: {e}"))?;
            if blob.is_empty() {
                return Err(anyhow!("HLS init section is empty — refusing"));
            }
            Some(blob.to_vec())
        }
        None => None,
    };
    // 3. Resume map: {playlist, count, done:[idx]}. Entries only count
    // when their part file is still on disk (cleanups must not brick
    // the merge into "segment missing").
    let seg_dir = hls_dir(dest);
    std::fs::create_dir_all(&seg_dir).map_err(|e| anyhow!(io_message(&e)))?;
    // The init section on disk too: preview plays the pieces while they
    // arrive (`preview::live_read`), init first.
    if let Some(b) = &init_bytes {
        let _ = std::fs::write(seg_dir.join("init.seg"), b);
    }
    let map_path = seg_dir.join("map.json");
    // Segments an older version left beside the file move into the folder.
    let old_map = dest.with_extension("hlsmap");
    if old_map.exists() && !map_path.exists() {
        let _ = std::fs::rename(&old_map, &map_path);
    }
    for (i, f) in hls_loose_parts(dest) {
        if i == usize::MAX {
            let _ = std::fs::remove_file(&f);
        } else {
            let _ = std::fs::rename(&f, hls_seg(dest, i));
        }
    }
    let _ = std::fs::remove_file(&old_map);
    let mut done: std::collections::HashSet<usize> = std::collections::HashSet::new();
    if let Ok(raw) = std::fs::read_to_string(&map_path) {
        if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
            let same = v.get("playlist").and_then(|x| x.as_str()) == Some(pl_url.as_str())
                && v.get("count").and_then(|x| x.as_u64()) == Some(segs.len() as u64);
            if same {
                // Segment files are written via rename, so one that exists
                // is complete: every one of them counts, not only those the
                // map listed (it is only rewritten at the end, so a stopped
                // run listed none and resume re-fetched everything).
                for i in 0..segs.len() {
                    if hls_seg(dest, i).exists() {
                        done.insert(i);
                    }
                }
            }
        }
    }
    // Finished segments survive a stop and are skipped on restart (the map
    // above), so a VOD stream download does resume.
    shared.resumable.store(true, Ordering::SeqCst);
    let save_map = |done: &std::collections::HashSet<usize>| {
        let mut v: Vec<u64> = done.iter().map(|i| *i as u64).collect();
        v.sort_unstable();
        let j = serde_json::json!({ "playlist": pl_url, "count": segs.len(), "done": v });
        std::fs::write(&map_path, serde_json::to_string_pretty(&j).unwrap_or_default()).ok();
    };
    // The map names this playlist before any segment arrives, so a run that
    // stops midway resumes from the segment files it already finished.
    save_map(&done);
    // 4. Byte total, estimated quickly: a few segments spread over the stream
    // are sized at once (all of them took ~10 s on long films before the
    // first byte came), the rest are assumed alike. The real size replaces
    // it as segments arrive and when they are joined.
    let parallel = connections.clamp(4, 8);
    let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(parallel));
    {
        const SAMPLE: usize = 12;
        let picks: Vec<usize> = if segs.len() <= SAMPLE {
            (0..segs.len()).collect()
        } else {
            (0..SAMPLE).map(|k| k * (segs.len() - 1) / (SAMPLE - 1)).collect()
        };
        let probe_sem = std::sync::Arc::new(tokio::sync::Semaphore::new(SAMPLE));
        let mut total_known: u64 = 0;
        let mut any_known = 0usize;
        let mut probes = Vec::new();
        for s in picks.iter().map(|&i| &segs[i]) {
            let sem = probe_sem.clone();
            let client = client.clone();
            let opts = opts.clone();
            let u = s.clone();
            probes.push(tokio::spawn(async move {
                let _p = sem.acquire_owned().await;
                let r = opts
                    .get(&client, &u)
                    .header(reqwest::header::RANGE, "bytes=0-0")
                    .send()
                    .await
                    .ok()?
                    .error_for_status()
                    .ok()?;
                let cr = r.headers().get(reqwest::header::CONTENT_RANGE).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                cr.split('/').next_back()?.parse::<u64>().ok()
            }));
        }
        // At most 4 s for the estimate: a slow server must not hold the start.
        let gathered = tokio::time::timeout(std::time::Duration::from_secs(4), async {
            for h in probes {
                if let Ok(Some(n)) = h.await {
                    total_known = total_known.saturating_add(n);
                    any_known += 1;
                }
            }
        })
        .await;
        let _ = gathered;
        if any_known > 0 {
            let total_known = (total_known as f64 / any_known as f64 * segs.len() as f64) as u64;
            shared.total.store(total_known, Ordering::SeqCst);
            shared.has_total.store(true, Ordering::SeqCst);
        }
    }
    // Progress: one slot per segment, sized by the stream estimate until the
    // segment's real length is known (Part Info showed "1 B" per segment).
    {
        let est = if shared.has_total.load(Ordering::SeqCst) && !segs.is_empty() {
            (shared.total.load(Ordering::SeqCst) / segs.len() as u64).max(1)
        } else {
            1
        };
        let mut totals = mutex_guard(&shared.part_total);
        let mut dones = mutex_guard(&shared.part_done);
        totals.clear();
        dones.clear();
        for i in 0..segs.len() {
            totals.push((0, est - 1));
            dones.push(if done.contains(&i) { est } else { 0 });
        }
    }
    shared.downloaded.store(0, Ordering::SeqCst);
    // Seed progress from already-resumed segments so the bar doesn't
    // restart at zero (their bytes are on disk, never re-fetched).
    {
        let mut seeded = 0u64;
        for i in done.iter() {
            seeded = seeded.saturating_add(
                std::fs::metadata(hls_seg(dest, *i))
                    .map(|m| m.len())
                    .unwrap_or(0),
            );
        }
        shared.downloaded.store(seeded, Ordering::SeqCst);
    }
    let limiter = std::sync::Arc::new(
        RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
    );
    let abort = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let max_retries = opts.max_retries.max(1);
    let mut handles = Vec::new();
    for (idx, seg_url) in segs.iter().enumerate() {
        if done.contains(&idx) {
            continue;
        }
        let client = client.clone();
        let opts = opts.clone();
        let url = seg_url.clone();
        let part = hls_seg(dest, idx);
        let shared = shared.clone();
        let limiter = limiter.clone();
        let abort = abort.clone();
        let sem = sem.clone();
        let seg_key = schedule.get(idx).cloned().flatten();
        let key_map = key_map.clone();
        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await.map_err(|e| anyhow!("semaphore: {e}"))?;
            let _host_slot = host_slot(&url, opts.per_host_conns).await;
            // Per-segment key from the schedule (P3 rotation): explicit IV
            // when the playlist gives one, else the sequence number.
            let kb: Option<[u8; 16]> = match &seg_key {
                Some(k) => Some(key_map.get(&k.uri).copied().ok_or_else(|| {
                    anyhow!("HLS key for segment {idx} was not fetched")
                })?),
                None => None,
            };
            let iv: Option<[u8; 16]> = match (&kb, seg_key) {
                (Some(_), Some(k)) => match k.iv_hex {
                    Some(ref hex) => Some(parse_hex_iv(hex).ok_or_else(|| anyhow!("bad EXT-X-IV"))?),
                    None => {
                        let seq = (seq0.saturating_add(idx as u64)) as u128;
                        Some(seq.to_be_bytes())
                    }
                },
                _ => None,
            };
            let mut attempt = 0u32;
            loop {
                attempt += 1;
                if abort.load(Ordering::SeqCst) {
                    return Err(anyhow!("cancelled"));
                }
                wait_if_paused(&shared).await?;
                if shared.cancelled.load(Ordering::SeqCst) {
                    return Err(anyhow!("cancelled"));
                }
                // Bytes added below belong to THIS attempt; a mid-stream
                // failure rolls them back so progress never overcounts.
                let mut attempt_bytes: u64 = 0;
                let got = opts.get(&client, &url).send().await;
                let data: Vec<u8> = match got {
                    Ok(resp) => {
                        let resp = match resp.error_for_status() {
                            Ok(r) => r,
                            Err(e) => {
                                let m = http_status_err(&url, e);
                                if is_final_http_error(&m) {
                                    abort.store(true, Ordering::SeqCst);
                                    return Err(m);
                                }
                                if attempt >= max_retries {
                                    abort.store(true, Ordering::SeqCst);
                                    return Err(m);
                                }
                                tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
                                continue;
                            }
                        };
                        use futures_util::StreamExt;
                        let expect_len = resp.content_length();
                        let mut buf = Vec::new();
                        let mut stream = resp.bytes_stream();
                        let mut bad: Option<anyhow::Error> = None;
                        while let Some(chunk) = stream.next().await {
                            if abort.load(Ordering::SeqCst) {
                                sub_saturating(&shared.downloaded, attempt_bytes);
                                return Err(anyhow!("cancelled"));
                            }
                            // Pause holds in-flight segments too (finishing a
                            // dozen parallel segments kept tens of MB arriving
                            // after Pause). Reading stops, so TCP stops the
                            // server; nothing received is lost. A connection
                            // the server drops meanwhile takes the retry path.
                            if shared.paused.load(Ordering::SeqCst) {
                                if let Err(e) = wait_if_paused(&shared).await {
                                    sub_saturating(&shared.downloaded, attempt_bytes);
                                    set_segment_progress(&shared, idx, 0, None);
                                    return Err(e);
                                }
                            }
                            match chunk {
                                Ok(bytes) => {
                                    buf.extend_from_slice(&bytes);
                                    attempt_bytes += bytes.len() as u64;
                                    shared.downloaded.fetch_add(bytes.len() as u64, Ordering::SeqCst);
                                    set_segment_progress(&shared, idx, attempt_bytes, None);
                                    limiter.consume(bytes.len() as u64).await;
                                }
                                Err(e) => {
                                    bad = Some(anyhow!("segment network: {e}"));
                                    break;
                                }
                            }
                        }
                        if let Some(e) = bad {
                            sub_saturating(&shared.downloaded, attempt_bytes);
                            set_segment_progress(&shared, idx, 0, None);
                            if attempt >= max_retries {
                                abort.store(true, Ordering::SeqCst);
                                return Err(e);
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
                            continue;
                        }
                        // A clean-but-short socket close yields no error —
                        // enforce the advertised length when the server gave one.
                        if let Some(n) = expect_len {
                            if buf.len() as u64 != n {
                                sub_saturating(&shared.downloaded, attempt_bytes);
                                set_segment_progress(&shared, idx, 0, None);
                                if attempt >= max_retries {
                                    abort.store(true, Ordering::SeqCst);
                                    return Err(anyhow!(
                                        "segment short: got {} of {n} bytes", buf.len()
                                    ));
                                }
                                tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
                                continue;
                            }
                        }
                        buf
                    }
                    Err(e) => {
                        if attempt >= max_retries {
                            abort.store(true, Ordering::SeqCst);
                            return Err(anyhow!("segment fetch: {e}"));
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
                        continue;
                    }
                };
                // Decrypt (AES-128) then store the segment file. A bad key
                // fails EVERY segment, so stop the siblings immediately.
                let plain = match (&kb, iv) {
                    (Some(k), Some(v)) => match aes128_cbc_decrypt(&data, k, &v) {
                        Ok(p) => p,
                        Err(e) => {
                            abort.store(true, Ordering::SeqCst);
                            return Err(e);
                        }
                    },
                    _ => data,
                };
                // Temp file + rename: a segment file exists only when whole,
                // so resume can trust any it finds (an abort mid-write used to
                // leave a short file behind).
                let staging = part.with_extension("tmp");
                tokio::fs::write(&staging, &plain).await.map_err(|e| anyhow!(io_message(&e)))?;
                tokio::fs::rename(&staging, &part).await.map_err(|e| anyhow!(io_message(&e)))?;
                let got = attempt_bytes.max(1);
                set_segment_progress(&shared, idx, got, Some(got));
                return Ok::<(), anyhow::Error>(());
            }
        }));
    }
    let mut first_err: Option<anyhow::Error> = None;
    for h in handles {
        match h.await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(anyhow!("segment task: {e}"));
                }
            }
        }
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    // Rebuild the full done set, merge in order, clean up.
    for i in 0..segs.len() {
        done.insert(i);
    }
    save_map(&done);
    let tmp = dest.with_extension("dcpart");
    let mut out = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&tmp)
        .await?;
    {
        use tokio::io::AsyncWriteExt;
        // EXT-X-MAP init section leads the stream (P3); counted in
        // progress so the bar stays honest.
        if let Some(init) = &init_bytes {
            out.write_all(init).await.map_err(|e| anyhow!(io_message(&e)))?;
            shared.downloaded.fetch_add(init.len() as u64, Ordering::SeqCst);
            shared.total.fetch_add(init.len() as u64, Ordering::SeqCst);
            limiter.consume(init.len() as u64).await;
        }
        for i in 0..segs.len() {
            let part = hls_seg(dest, i);
            let mut f = tokio::fs::File::open(&part)
                .await
                .map_err(|_| anyhow!("segment {i} missing after download — retry the download"))?;
            tokio::io::copy(&mut f, &mut out).await?;
            let _ = tokio::fs::remove_file(&part).await;
        }
        out.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
    }
    drop(out);
    let _ = std::fs::remove_file(&map_path);
    let _ = std::fs::remove_dir_all(&seg_dir);
    let final_len = tokio::fs::metadata(&tmp).await.map(|m| m.len()).unwrap_or(0);
    shared.total.store(final_len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    tokio::fs::rename(&tmp, dest)
        .await
        .map_err(|e| anyhow!(io_message(&e)))?;
    if !opts.expected_sha256.trim().is_empty() {
        if let Err(e) = verify_checksum(dest, &opts.expected_sha256).await {
            let _ = tokio::fs::remove_file(dest).await;
            return Err(e);
        }
    }
    Ok(())
}

/// Live HLS capture (clean-room, no IDM code): refresh the media playlist,
/// append every new segment to the destination the moment it appears, and keep
/// going until the stream ends (`EXT-X-ENDLIST`) or the user presses Stop.
///
/// Written incrementally on purpose: a stopped capture is still a playable
/// file. No total is known, so the row shows a growing size instead of a
/// percentage. MPEG-TS playlists land as `.ts` (the bytes really are TS; naming
/// them `.mp4` would make Windows players refuse the file); fragmented-MP4
/// playlists (`EXT-X-MAP`) keep their `.mp4` name.
pub(crate) async fn record_live_hls(
    client: &reqwest::Client,
    opts: &EngineOpts,
    pl_url: &str,
    dest: &PathBuf,
    shared: &Arc<SharedState>,
    initial_text: &str,
) -> Result<()> {
    shared.live.store(true, Ordering::SeqCst);
    shared.set_phase("Recording live");
    shared.has_total.store(false, Ordering::SeqCst);
    shared.total.store(0, Ordering::SeqCst);
    let mut text = initial_text.to_string();
    let has_map = hls_map_init(&text, pl_url)?.is_some();
    let mut target = dest.clone();
    if !has_map && opts.allow_rename && !dest.exists() {
        target = dest.with_extension("ts");
        if let Some(name) = target.file_name().map(|s| s.to_string_lossy().to_string()) {
            mutex_guard(&shared.resolved_name).replace(name);
        }
    }
    if let Some(parent) = target.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    shared.set_note(if has_map {
        "Live stream: recording until you press Stop (or the stream ends). Saved as fragmented MP4."
    } else {
        "Live stream: recording until you press Stop (or the stream ends). Saved as MPEG-TS (.ts) — playable in VLC/MPC."
    });
    let existing = tokio::fs::metadata(&target).await.map(|m| m.len()).unwrap_or(0);
    {
        // Resume a stopped capture by appending, never by truncating what the
        // user already recorded.
        let cur = shared.downloaded.load(Ordering::SeqCst);
        shared.downloaded.store(cur.max(existing), Ordering::SeqCst);
    }
    let mut out = tokio::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&target)
        .await
        .map_err(|e| anyhow!(io_message(&e)))?;
    let limiter = std::sync::Arc::new(
        RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
    );
    let mut keys: std::collections::HashMap<String, [u8; 16]> =
        std::collections::HashMap::new();
    let mut last_seq: Option<u64> = None;
    let mut init_done: Option<String> = None;
    let mut refresh_fails = 0u32;
    let mut written: u64 = 0;
    let mut missed: u64 = 0;

    loop {
        wait_if_paused(shared).await?;
        let segs = hls_segments(&text, pl_url);
        let seq0 = hls_media_sequence(&text);
        // A restarted encoder rewinds the sequence; start following it again.
        if let Some(last) = last_seq {
            let max_seq = seq0.saturating_add(segs.len().saturating_sub(1) as u64);
            if segs.is_empty() || max_seq < last {
                last_seq = None;
            }
        }
        let schedule = hls_key_schedule(&text, pl_url)?;
        // Fragmented MP4: the init section leads the stream (and again after a
        // map change).
        if let Some(uri) = hls_map_init(&text, pl_url)? {
            if init_done.as_deref() != Some(uri.as_str()) {
                let Some(blob) = fetch_live_segment(client, opts, &uri, opts.max_retries).await?
                else {
                    return Err(anyhow!(
                        "the stream's init section (EXT-X-MAP) is gone from the server — cannot continue this fragmented-MP4 capture"
                    ));
                };
                out.write_all(&blob)
                    .await
                    .map_err(|e| anyhow!(io_message(&e)))?;
                shared.downloaded.fetch_add(blob.len() as u64, Ordering::SeqCst);
                written = written.saturating_add(blob.len() as u64);
                limiter.consume(blob.len() as u64).await;
                init_done = Some(uri);
            }
        }
        for (i, seg_url) in segs.iter().enumerate() {
            wait_if_paused(shared).await?;
            let seq = seq0.saturating_add(i as u64);
            if let Some(last) = last_seq {
                if seq <= last {
                    continue;
                }
            }
            let slot = schedule.get(i).cloned().flatten();
            let kb = match &slot {
                Some(k) => Some(hls_key_bytes(client, opts, &k.uri, &mut keys).await?),
                None => None,
            };
            let iv = match (&kb, &slot) {
                (Some(_), Some(k)) => match k.iv_hex.as_deref() {
                    Some(hex) => Some(parse_hex_iv(hex).ok_or_else(|| anyhow!("bad EXT-X-IV"))?),
                    None => Some((seq as u128).to_be_bytes()),
                },
                _ => None,
            };
            match fetch_live_segment(client, opts, seg_url, opts.max_retries).await? {
                Some(data) => {
                    let plain = match (&kb, iv) {
                        (Some(k), Some(v)) => aes128_cbc_decrypt(&data, k, &v)?,
                        _ => data,
                    };
                    out.write_all(&plain)
                        .await
                        .map_err(|e| anyhow!(io_message(&e)))?;
                    // Flush per segment: an aborted capture must leave every
                    // complete segment on disk.
                    out.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
                    shared.downloaded.fetch_add(plain.len() as u64, Ordering::SeqCst);
                    written = written.saturating_add(plain.len() as u64);
                    limiter.consume(plain.len() as u64).await;
                }
                None => {
                    // The live window moved past this one; skip it instead of
                    // killing a long recording.
                    missed = missed.saturating_add(1);
                }
            }
            last_seq = Some(seq);
        }
        if text.contains("#EXT-X-ENDLIST") {
            break;
        }
        let wait = (hls_target_duration(&text) / 2).clamp(1, 5);
        sleep_live(shared, wait).await?;
        match fetch_playlist_text(client, opts, pl_url).await {
            Ok(t) => {
                text = t;
                refresh_fails = 0;
            }
            Err(e) => {
                refresh_fails += 1;
                if refresh_fails > 4 {
                    return Err(anyhow!(
                        "live playlist refresh failed after {refresh_fails} tries: {e:#} — {} already recorded stays on disk",
                        crate::model::format_bytes(written)
                    ));
                }
                sleep_live(shared, 1u64 << refresh_fails.min(3)).await?;
            }
        }
    }
    out.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
    drop(out);
    let final_len = tokio::fs::metadata(&target).await.map(|m| m.len()).unwrap_or(0);
    shared.total.store(final_len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    if final_len == 0 {
        return Err(anyhow!(
            "the live stream ended before any media was recorded — nothing to save"
        ));
    }
    if missed > 0 {
        eprintln!("[dbg] live capture skipped {missed} expired segment(s)");
    }
    if !opts.expected_sha256.trim().is_empty() {
        if let Err(e) = verify_checksum(&target, &opts.expected_sha256).await {
            let _ = tokio::fs::remove_file(&target).await;
            return Err(e);
        }
    }
    Ok(())
}

/// A stream's length in seconds and its estimated size (the best quality's
/// bitrate × length), read from its playlist(s) the way a download would,
/// for the Add dialog to show before anything is saved (as IDM does).
pub async fn stream_facts(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> Option<(u64, Option<u64>)> {
    let fetch = |o: EngineOpts, u: String| {
        let c = client.clone();
        async move { fetch_playlist_text(&c, &o, &u).await }
    };
    let mut o = opts.clone();
    let mut text = match fetch(o.clone(), url.to_string()).await {
        Ok(t) => t,
        Err(e) => {
            let r = cross_origin_referer(&o.referer, url).filter(|_| refused_status(&e))?;
            o.referer = r;
            fetch(o.clone(), url.to_string()).await.ok()?
        }
    };
    let mut bandwidth = 0u64;
    if let Some(variant) = hls_pick_variant(&text, url) {
        bandwidth = hls_best_bandwidth(&text);
        text = fetch(o, variant).await.ok()?;
    }
    let secs: f64 = text
        .lines()
        .filter_map(|l| l.trim().strip_prefix("#EXTINF:"))
        .filter_map(|r| r.split(',').next().and_then(|n| n.trim().parse::<f64>().ok()))
        .sum();
    // A live stream has no end: no length to show.
    if secs < 1.0 || !text.contains("#EXT-X-ENDLIST") {
        return None;
    }
    let est = (bandwidth > 0).then(|| (bandwidth as f64 / 8.0 * secs) as u64);
    Some((secs.round() as u64, est))
}

/// The highest BANDWIDTH a master playlist lists (bits per second).
pub(crate) fn hls_best_bandwidth(text: &str) -> u64 {
    text.lines()
        .filter(|l| l.trim_start().starts_with("#EXT-X-STREAM-INF"))
        .filter_map(|l| {
            l.split([':', ',', ' '])
                .find_map(|kv| kv.trim().strip_prefix("BANDWIDTH=").and_then(|v| v.parse::<u64>().ok()))
        })
        .max()
        .unwrap_or(0)
}

/// The origin a browser sends as Referer to another site ("https://site/"),
/// when `referer` is a full page address on a different host than `url`.
pub(crate) fn cross_origin_referer(referer: &str, url: &str) -> Option<String> {
    let r = reqwest::Url::parse(referer.trim()).ok()?;
    let u = reqwest::Url::parse(url).ok()?;
    if r.host_str()? == u.host_str()? || (r.path() == "/" && r.query().is_none()) {
        return None;
    }
    Some(format!("{}/", r.origin().ascii_serialization()))
}

/// The server refused the request itself (400/401/403), as some do for a
/// Referer they don't accept.
pub(crate) fn refused_status(e: &anyhow::Error) -> bool {
    let s = e.to_string();
    ["(400 ", "(401 ", "(403 "].iter().any(|c| s.contains(c))
}

/// One playlist GET with the row's headers (cookies/referer/proxy).
pub(crate) async fn fetch_playlist_text(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
) -> Result<String> {
    opts.get(client, url)
        .send()
        .await
        .map_err(|e| anyhow!("playlist fetch: {e}"))?
        .error_for_status()
        .map_err(|e| anyhow!("playlist HTTP: {e}"))?
        .text()
        .await
        .map_err(|e| anyhow!("playlist read: {e}"))
}

/// AES-128 key for a live segment, fetched once per distinct URI.
pub(crate) async fn hls_key_bytes(
    client: &reqwest::Client,
    opts: &EngineOpts,
    uri: &str,
    cache: &mut std::collections::HashMap<String, [u8; 16]>,
) -> Result<[u8; 16]> {
    if let Some(k) = cache.get(uri) {
        return Ok(*k);
    }
    let kb = opts
        .get(client, uri)
        .send()
        .await
        .map_err(|e| anyhow!("key fetch: {e}"))?
        .error_for_status()
        .map_err(|e| anyhow!("key HTTP: {e}"))?
        .bytes()
        .await
        .map_err(|e| anyhow!("key read: {e}"))?;
    if kb.len() != 16 {
        return Err(anyhow!("HLS key is not 16 bytes — refusing"));
    }
    let mut k = [0u8; 16];
    k.copy_from_slice(&kb);
    cache.insert(uri.to_string(), k);
    Ok(k)
}

/// One live segment. `Ok(None)` = the segment is gone (expired from the live
/// window) and should be skipped; `Err` = retries exhausted on a real error.
pub(crate) async fn fetch_live_segment(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: &str,
    max_retries: u32,
) -> Result<Option<Vec<u8>>> {
    let _host_slot = host_slot(url, opts.per_host_conns).await;
    let max = max_retries.max(1);
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        match opts.get(client, url).send().await {
            Ok(resp) => {
                let status = resp.status();
                if status == reqwest::StatusCode::NOT_FOUND
                    || status == reqwest::StatusCode::GONE
                {
                    return Ok(None);
                }
                match resp.error_for_status() {
                    Ok(r) => {
                        let expect = r.content_length();
                        match r.bytes().await {
                            Ok(body) => {
                                if let Some(n) = expect {
                                    if body.len() as u64 != n && attempt < max {
                                        tokio::time::sleep(std::time::Duration::from_secs(
                                            1 << attempt.min(3),
                                        ))
                                        .await;
                                        continue;
                                    }
                                }
                                return Ok(Some(body.to_vec()));
                            }
                            Err(e) => {
                                if attempt >= max {
                                    return Err(anyhow!("segment network: {e}"));
                                }
                            }
                        }
                    }
                    Err(e) => {
                        let m = http_status_err(url, e);
                        if is_final_http_error(&m) || attempt >= max {
                            return Err(m);
                        }
                    }
                }
            }
            Err(e) => {
                if attempt >= max {
                    return Err(anyhow!("segment fetch: {e}"));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(3))).await;
    }
}

/// Sleep in short slices so Pause/Stop react immediately during a live wait.
pub(crate) async fn sleep_live(shared: &Arc<SharedState>, secs: u64) -> Result<()> {
    let end = std::time::Instant::now() + std::time::Duration::from_secs(secs.max(1));
    loop {
        wait_if_paused(shared).await?;
        let now = std::time::Instant::now();
        if now >= end {
            return Ok(());
        }
        let left = end.saturating_duration_since(now);
        tokio::time::sleep(left.min(std::time::Duration::from_millis(200))).await;
    }
}
