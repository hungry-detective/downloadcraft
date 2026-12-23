//! DASH: MPD parsing, timelines and representation downloads.
//!
//! Part of the download engine (`src/engine/mod.rs`), which re-exports
//! everything here.

use super::*;

/// One DASH Representation (video or audio track option).
#[derive(Debug, Clone, Default)]
pub(crate) struct DashRep {
    pub(crate) id: String,
    pub(crate) bandwidth: u64,
    pub(crate) width: u64,
    pub(crate) height: u64,
    pub(crate) codecs: String,
    pub(crate) mime: String,
    pub(crate) base_url: Option<String>,
    pub(crate) seg_media: Option<String>,
    pub(crate) seg_init: Option<String>,
    pub(crate) start_number: u64,
    /// Segment duration in seconds (duration ÷ timescale), when templated.
    pub(crate) seg_dur_secs: Option<f64>,
    /// Exact segment count from a uniform SegmentTimeline (P3), preferred
    /// over duration math when present.
    pub(crate) timeline_count: Option<usize>,
    /// (t0, d) of that timeline, for `$Time$` media templates.
    pub(crate) timeline_origin: Option<(u64, u64)>,
}

pub(crate) fn xml_attr(tag: &str, name: &str) -> Option<String> {
    // Find name="value" with exact attribute-name match (avoids
    // `bandwidth` matching inside other names by checking the prefix char).
    let mut search = tag;
    while let Some(p) = search.find(name) {
        let before = search[..p].chars().next_back();
        let ok_before = before.map(|c| c.is_whitespace() || c == '<').unwrap_or(false);
        let after = search[p + name.len()..].chars().next();
        if ok_before && after == Some('=') {
            let rest = search[p + name.len() + 1..].trim_start();
            let q = rest.chars().next()?;
            if q == '"' || q == '\'' {
                let end = rest[1..].find(q)?;
                // Attribute values are XML-escaped: a tokenized template
                // "?a=1&amp;b=2" must be requested as "?a=1&b=2".
                return Some(xml_unescape(&rest[1..1 + end]));
            }
        }
        search = &search[p + name.len()..];
    }
    None
}

/// The five predefined XML entities (`&amp;` last, so "&amp;lt;" stays "&lt;").
pub(crate) fn xml_unescape(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(crate) fn xml_child(block: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let s = block.find(&open)?;
    let body = block[s..].find('>')? + s + 1;
    let e = block[body..].find(&close)? + body;
    let t = xml_unescape(block[body..e].trim());
    if t.is_empty() {
        None
    } else {
        Some(t)
    }
}

/// Seconds from a SegmentTemplate tag's duration/timescale pair.
pub(crate) fn tpl_secs(tag: &str) -> Option<f64> {
    let d: f64 = xml_attr(tag, "duration")?.parse().ok()?;
    let ts: f64 = xml_attr(tag, "timescale")
        .and_then(|v| v.parse().ok())
        .unwrap_or(1.0);
    if d <= 0.0 || ts <= 0.0 {
        None
    } else {
        Some(d / ts)
    }
}

/// Parse an ISO-8601 MPD duration subset (PT1H2M3.5S) to seconds.
pub(crate) fn parse_pt_duration(s: &str) -> Option<f64> {
    // ISO-8601 subset used by MPDs: PT1H2M3.5S
    let t = s.trim().strip_prefix("PT")?;
    let mut secs = 0.0;
    let mut num = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
        } else {
            let v: f64 = num.parse().ok()?;
            num.clear();
            match c {
                'H' => secs += v * 3600.0,
                'M' => secs += v * 60.0,
                'S' => secs += v,
                _ => return None,
            }
        }
    }
    Some(secs)
}

pub(crate) fn dash_seg_count(mpd_duration: Option<f64>, seg_dur: f64) -> Option<usize> {
    if seg_dur <= 0.0 {
        return None;
    }
    let total = mpd_duration?;
    if total <= 0.0 {
        return None;
    }
    let n = (total / seg_dur).ceil() as usize;
    if n == 0 || n > 2000 {
        None
    } else {
        Some(n)
    }
}

/// Count segments from a `SegmentTimeline` element's `<S>` entries (P3).
/// Only uniform timelines are countable: every entry must share one
/// duration `d` and be contiguous (explicit `t` must match the running
/// time). `r` repeats extend the count; `r="-1"` (repeat to period end)
/// needs a known period duration. `timescale` converts timeline units to
/// seconds. Returns:
/// - `Ok(None)` — no timeline present (caller falls back to
///   duration/timescale math).
/// - `Ok(Some(n))` — exact segment count (capped like `dash_seg_count`).
/// - `Err` — gaps, varying durations, or unbounded repeats: kept loud
///   instead of assembling garbage out of order.
pub(crate) fn timeline_count(block: &str, timescale: f64, period_dur_secs: Option<f64>) -> Result<Option<usize>> {
    // Collect `<S …>` tags only (`<S `, `<S/>`, `<S>` — never
    // `<SegmentTemplate…` / `<SegmentTimeline…` / `<Supplemental…`).
    let mut tags: Vec<&str> = Vec::new();
    let mut search = 0usize;
    while let Some(p) = block[search..].find("<S") {
        let abs = search + p;
        let after = block[abs + 2..].chars().next();
        match after {
            Some(' ') | Some('/') | Some('>') => {
                let end = block[abs..].find('>').map(|e| abs + e).unwrap_or(block.len());
                tags.push(&block[abs..end.min(block.len())]);
                search = abs + 2;
            }
            _ => search = abs + 2,
        }
    }
    if tags.is_empty() {
        return Ok(None);
    }
    let mut unit_d: Option<u64> = None;
    let mut pos: Option<u64> = None; // running time in timeline units
    let mut total: usize = 0;
    for tag in &tags {
        let d: u64 = xml_attr(tag, "d")
            .and_then(|v| v.parse().ok())
            .filter(|d| *d > 0)
            .ok_or_else(|| {
                anyhow!("DASH SegmentTimeline entry without a positive duration is not supported")
            })?;
        if let Some(u) = unit_d {
            if u != d {
                return Err(anyhow!(
                    "this DASH manifest uses a varying-duration SegmentTimeline — not supported yet. Use the browser extension qualities (MP4) when the site offers them"
                ));
            }
        } else {
            unit_d = Some(d);
        }
        if let Some(t) = xml_attr(tag, "t").and_then(|v| v.parse::<u64>().ok()) {
            if let Some(p) = pos {
                if t != p {
                    return Err(anyhow!(
                        "this DASH manifest has gaps in its SegmentTimeline — not supported yet"
                    ));
                }
            }
            pos = Some(t);
        }
        let r_raw = xml_attr(tag, "r").unwrap_or_else(|| "0".to_string());
        let r: i64 = r_raw.parse().unwrap_or(0);
        let reps: u64 = if r < 0 {
            // Repeat to period end (DASH-IF `r="-1"`).
            let period = period_dur_secs.ok_or_else(|| {
                anyhow!("this DASH manifest repeats segments to an unknown period end — not supported yet")
            })?;
            let ts = if timescale > 0.0 { timescale } else { 1.0 };
            let seg_secs = d as f64 / ts;
            if seg_secs <= 0.0 {
                return Err(anyhow!("DASH SegmentTimeline entry without a positive duration is not supported"));
            }
            let elapsed = pos.unwrap_or(0) as f64 / ts;
            let n = ((period - elapsed) / seg_secs).ceil().max(1.0) as u64;
            pos = None; // nothing verifiable follows an open repeat
            n
        } else {
            let n = (r as u64).saturating_add(1);
            pos = Some(pos.unwrap_or(0).saturating_add(d.saturating_mul(n)));
            n
        };
        total = total.saturating_add(reps as usize);
        if total > 2000 {
            return Ok(None); // oversize/live-ish: caller reports it cleanly
        }
    }
    if total == 0 {
        return Ok(None);
    }
    Ok(Some(total))
}

/// Start time and duration (timeline units) of a uniform SegmentTimeline's
/// first entry: segment `i` starts at `t0 + i·d`, which is what `$Time$`
/// templates name. `timeline_count` has already rejected gaps and varying
/// durations, so the first entry describes them all.
pub(crate) fn timeline_origin(block: &str) -> Option<(u64, u64)> {
    let p = block.find("<S ").or_else(|| block.find("<S/"))?;
    let end = block[p..].find('>').map(|e| p + e).unwrap_or(block.len());
    let tag = &block[p..end];
    let d = xml_attr(tag, "d")?.parse::<u64>().ok().filter(|d| *d > 0)?;
    let t0 = xml_attr(tag, "t").and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
    Some((t0, d))
}

pub(crate) fn dash_expand(tpl: &str, number: u64, rep_id: &str, bw: u64) -> String {
    dash_expand_at(tpl, number, rep_id, bw, None)
}

/// `dash_expand` plus `$Time$` (and `$Time%0Nd$`) for timeline templates.
pub(crate) fn dash_expand_at(tpl: &str, number: u64, rep_id: &str, bw: u64, time: Option<u64>) -> String {
    // $Number$, $Number%0Nd$, $RepresentationID$, $Bandwidth$, $Time$.
    // Byte-walk would corrupt multibyte template text, so iterate chars.
    let mut out = String::new();
    let chars: Vec<char> = tpl.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '$' {
            let mut j = i + 1;
            while j < chars.len() && chars[j] != '$' {
                j += 1;
            }
            if j < chars.len() {
                let tok: String = chars[i + 1..j].iter().collect();
                if tok == "Number" {
                    out.push_str(&number.to_string());
                } else if let Some(fmt) = tok.strip_prefix("Number%0") {
                    if let Some(w) = fmt.strip_suffix('d').and_then(|x| x.parse::<usize>().ok()) {
                        out.push_str(&format!("{number:0>w$}"));
                    } else {
                        out.push_str(&number.to_string());
                    }
                } else if let (Some(t), true) = (time, tok == "Time" || tok.starts_with("Time%0")) {
                    match tok.strip_prefix("Time%0").and_then(|f| f.strip_suffix('d')).and_then(|w| w.parse::<usize>().ok()) {
                        Some(w) => out.push_str(&format!("{t:0>w$}")),
                        None => out.push_str(&t.to_string()),
                    }
                } else if tok == "RepresentationID" {
                    out.push_str(rep_id);
                } else if tok == "Bandwidth" {
                    out.push_str(&bw.to_string());
                } else if tok == "$" {
                    out.push('$');
                } else {
                    out.push('$');
                    out.push_str(&tok);
                    out.push('$');
                }
                i = j + 1;
                continue;
            }
        }
        out.push(chars[i]);
        i += 1;
    }
    out
}

/// Parse an MPD manifest into (video, audio) representation lists.
/// Handles AdaptationSet mimeType + Representation bandwidth/width/height +
/// BaseURL and SegmentTemplate (number-based). Uniform SegmentTimelines are
/// counted exactly (`timeline_count`); varying/gapped timelines and dynamic
/// (live) manifests are rejected by the caller.
pub(crate) fn parse_mpd(xml: &str) -> Result<(Vec<DashRep>, Vec<DashRep>)> {
    // Period duration for open-ended (`r="-1"`) timelines.
    let mpd_dur = xml
        .find("<MPD")
        .and_then(|p| {
            let q = xml[p..].find('>').map(|x| x + p).unwrap_or(xml.len());
            xml_attr(&xml[p..q.min(xml.len())], "mediaPresentationDuration")
        })
        .and_then(|d| parse_pt_duration(&d));
    let mut videos = Vec::new();
    let mut audios = Vec::new();
    let mut rest = xml;
    let mut found_set = false;
    while let Some(s) = rest.find("<AdaptationSet") {
        found_set = true;
        let body_start = rest[s..].find('>').map(|x| x + s + 1).unwrap_or(rest.len());
        let e = rest[body_start..].find("</AdaptationSet>").map(|x| x + body_start).unwrap_or(rest.len());
        let block = &rest[body_start..e.min(rest.len())];
        let open_tag = &rest[s..body_start.min(rest.len())];
        let mime = xml_attr(open_tag, "mimeType").unwrap_or_default();
        let set_tpl_media;
        let set_tpl_init;
        let set_start;
        let set_dur;
        let set_timescale: f64;
        if let Some(st) = block.find("<SegmentTemplate") {
            let st_end = block[st..].find('>').map(|x| x + st).unwrap_or(block.len());
            let st_tag_full = &block[st..st_end.min(block.len())];
            // SegmentTemplate may be self-closed or wrap an explicit
            // Initialization element; sniff both.
            set_tpl_media = xml_attr(st_tag_full, "media");
            set_tpl_init = xml_attr(st_tag_full, "initialization").or_else(|| {
                let r = &block[st..];
                r.find("<Initialization").and_then(|p| {
                    let q = r[p..].find('>').map(|x| x + p).unwrap_or(r.len());
                    xml_attr(&r[p..q.min(r.len())], "sourceURL")
                })
            });
            set_start = block[st..]
                .find("startNumber")
                .and_then(|_| xml_attr(st_tag_full, "startNumber"))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(1);
            set_dur = tpl_secs(st_tag_full);
            set_timescale = xml_attr(st_tag_full, "timescale")
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|t| *t > 0.0)
                .unwrap_or(1.0);
        } else {
            set_tpl_media = None;
            set_tpl_init = None;
            set_start = 1;
            set_dur = None;
            set_timescale = 1.0;
        }
        // Set-level timeline scan, excluding Representation sub-blocks
        // (their own timelines are evaluated per-rep below).
        let mut set_scan = String::with_capacity(block.len());
        {
            let mut pos = 0usize;
            let mut rsearch = 0usize;
            while let Some(r) = block[rsearch..].find("<Representation") {
                let rs = rsearch + r;
                let r_body = block[rs..].find('>').map(|x| x + rs + 1).unwrap_or(block.len());
                let r_end = block[r_body..]
                    .find("</Representation>")
                    .map(|x| x + r_body + "</Representation>".len())
                    .unwrap_or(block.len());
                set_scan.push_str(&block[pos..rs.min(block.len())]);
                pos = r_end.min(block.len());
                rsearch = pos;
            }
            set_scan.push_str(&block[pos..]);
        }
        // A malformed timeline is a loud error, not a silent miscount —
        // but only when a timeline actually exists here.
        let set_tl = if set_scan.contains("<SegmentTimeline") {
            timeline_count(&set_scan, set_timescale, mpd_dur)?
        } else {
            None
        };
        let mut rrest = block;
        while let Some(r) = rrest.find("<Representation") {
            let r_body = rrest[r..].find('>').map(|x| x + r + 1).unwrap_or(rrest.len());
            let r_end = rrest[r_body..].find("</Representation>").map(|x| x + r_body).unwrap_or(rrest.len());
            let rblock = &rrest[r_body..r_end.min(rrest.len())];
            let rtag = &rrest[r..r_body.min(rrest.len())];
            let rep_tpl_tag = rblock.find("<SegmentTemplate").map(|p| {
                let q = rblock[p..].find('>').map(|x| x + p).unwrap_or(rblock.len());
                rblock[p..q.min(rblock.len())].to_string()
            });
            let rep_start = rep_tpl_tag
                .as_ref()
                .and_then(|t| xml_attr(t, "startNumber"))
                .and_then(|v| v.parse::<u64>().ok())
                .unwrap_or(set_start);
            let rep_timescale = rep_tpl_tag
                .as_ref()
                .and_then(|t| xml_attr(t, "timescale"))
                .and_then(|v| v.parse::<f64>().ok())
                .filter(|t| *t > 0.0)
                .unwrap_or(set_timescale);
            // Rep-level timeline wins; otherwise the set-level one applies.
            let rep_tl = if rblock.contains("<SegmentTimeline") {
                timeline_count(rblock, rep_timescale, mpd_dur)?
            } else {
                None
            };
            let rep = DashRep {
                id: xml_attr(rtag, "id").unwrap_or_default(),
                bandwidth: xml_attr(rtag, "bandwidth").and_then(|v| v.parse().ok()).unwrap_or(0),
                width: xml_attr(rtag, "width").and_then(|v| v.parse().ok()).unwrap_or(0),
                height: xml_attr(rtag, "height").and_then(|v| v.parse().ok()).unwrap_or(0),
                codecs: xml_attr(rtag, "codecs").unwrap_or_default(),
                mime: xml_attr(rtag, "mimeType").unwrap_or_else(|| mime.clone()),
                base_url: xml_child(rblock, "BaseURL").or_else(|| xml_child(block, "BaseURL")),
                seg_media: rep_tpl_tag
                    .as_ref()
                    .and_then(|t| xml_attr(t, "media"))
                    .or_else(|| set_tpl_media.clone()),
                seg_init: rep_tpl_tag
                    .as_ref()
                    .and_then(|t| xml_attr(t, "initialization"))
                    .or_else(|| set_tpl_init.clone()),
                start_number: rep_start,
                seg_dur_secs: rep_tpl_tag
                    .as_ref()
                    .and_then(|t| tpl_secs(t))
                    .or(set_dur),
                timeline_count: rep_tl.or(set_tl),
                timeline_origin: if rep_tl.is_some() {
                    timeline_origin(rblock)
                } else if set_tl.is_some() {
                    timeline_origin(&set_scan)
                } else {
                    None
                },
            };
            if rep.mime.starts_with("video/") {
                videos.push(rep);
            } else if rep.mime.starts_with("audio/") {
                audios.push(rep);
            }
            rrest = &rrest[r + "<Representation".len()..];
        }
        rest = &rest[s + "<AdaptationSet".len()..];
    }
    if !found_set {
        return Err(anyhow!("no DASH adaptation sets found in this manifest"));
    }
    if videos.is_empty() && audios.is_empty() {
        return Err(anyhow!("DASH manifest has no video/audio tracks"));
    }
    Ok((videos, audios))
}

/// One DASH blob fetch with retries (init or media segment). Standalone so
/// media segments can be fetched from spawned tasks (P2 parallelism).
pub(crate) async fn dash_fetch_blob(
    client: &reqwest::Client,
    opts: &EngineOpts,
    url: String,
    shared: &Arc<SharedState>,
    max_retries: u32,
    missing: Option<&Missing>,
) -> Result<Vec<u8>> {
    let _host_slot = host_slot(&url, opts.per_host_conns).await;
    let mut attempt = 0u32;
    loop {
        attempt += 1;
        wait_if_paused(shared).await?;
        if shared.cancelled.load(Ordering::SeqCst) {
            return Err(anyhow!("cancelled"));
        }
        match opts.get(client, &url).send().await {
            // Gone from the server: asked once more, then left out.
            Ok(resp) if missing.is_some() && is_gone(resp.status()) && attempt < 2 => {}
            Ok(resp) if is_gone(resp.status()) && missing.is_some_and(|m| m.skip()) => {
                job_log(&opts.log_key, format!("a piece is not on the server ({}): left out", resp.status()));
                return Ok(Vec::new());
            }
            Ok(resp) => match resp.error_for_status() {
                Ok(r) => {
                    let expect = r.content_length();
                    let body = r.bytes().await.map_err(|e| anyhow!("segment network: {e}"))?;
                    // Same clean-but-short guard as HLS segments.
                    if let Some(n) = expect {
                        if body.len() as u64 != n {
                            if attempt >= max_retries {
                                return Err(anyhow!(
                                    "segment short: got {} of {n} bytes", body.len()
                                ));
                            }
                            tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
                            continue;
                        }
                    }
                    return Ok(body.to_vec());
                }
                Err(e) => {
                    let m = http_status_err(&url, e);
                    if is_final_http_error(&m) || attempt >= max_retries {
                        return Err(m);
                    }
                }
            },
            Err(e) => {
                if attempt >= max_retries {
                    return Err(anyhow!("segment fetch: {e}"));
                }
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(1 << attempt.min(4))).await;
    }
}

/// Download one DASH representation to a file: init segment + N media
/// segments concatenated (fragmented MP4 chains this way for VOD). Media
/// segments fetch in bounded parallel (P2, like HLS) into indexed part
/// files and concatenate in order; the init segment stays sequential
/// (headers must lead the stream).
#[allow(clippy::too_many_arguments)]
pub(crate) async fn dash_rep_download(
    client: &reqwest::Client,
    opts: &EngineOpts,
    mpd_url: &str,
    rep: &DashRep,
    rep_id: &str,
    count: Option<usize>,
    dest: &PathBuf,
    shared: &Arc<SharedState>,
    limiter: &std::sync::Arc<RateLimiter>,
    parallel: usize,
) -> Result<()> {
    let max_retries = opts.max_retries.max(1);
    let mut out = tokio::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(dest)
        .await?;
    use tokio::io::AsyncWriteExt;
    if rep.seg_media.is_some() {
        // Templated representation: initialization segment (track headers)
        // first; the numbered media segments follow below.
        if let Some(init_tpl) = rep.seg_init.clone() {
            // Init templates use the same tokens ("$RepresentationID$/init.mp4");
            // requesting them literally 404'd.
            let init = dash_expand(&init_tpl, rep.start_number, rep_id, rep.bandwidth);
            let u = if init.starts_with("http") {
                init
            } else {
                hls_abs(mpd_url, &init)
            };
            let blob = dash_fetch_blob(client, opts, u, shared, max_retries, None).await?;
            out.write_all(&blob).await.map_err(|e| anyhow!(io_message(&e)))?;
            shared.downloaded.fetch_add(blob.len() as u64, Ordering::SeqCst);
            limiter.consume(blob.len() as u64).await;
        }
    }
    if let Some(media_tpl) = rep.seg_media.clone() {
        let n = count.ok_or_else(|| {
            anyhow!("DASH live/dynamic manifests without a known segment count are not supported")
        })?;
        // Bounded parallel fetch (P2): each segment lands in its indexed
        // part file; concatenation below stays strictly ordered.
        let slots = parallel.clamp(2, 8);
        let sem = std::sync::Arc::new(tokio::sync::Semaphore::new(slots));
        let mut handles = Vec::with_capacity(n);
        let missing = Missing::of(n);
        let told = missing.clone();
        for i in 0..n {
            let num = rep.start_number.saturating_add(i as u64);
            let time = rep.timeline_origin.map(|(t0, d)| t0.saturating_add(d.saturating_mul(i as u64)));
            let seg = dash_expand_at(&media_tpl, num, rep_id, rep.bandwidth, time);
            let u = if seg.starts_with("http") { seg } else { hls_abs(mpd_url, &seg) };
            let part = dest.with_extension(format!("dashpart{i}"));
            let client = client.clone();
            let opts = opts.clone();
            let shared = shared.clone();
            let limiter = limiter.clone();
            let sem = sem.clone();
            let missing = missing.clone();
            handles.push(tokio::spawn(async move {
                let _permit = sem.acquire_owned().await.map_err(|e| anyhow!("semaphore: {e}"))?;
                if shared.cancelled.load(Ordering::SeqCst) {
                    return Err(anyhow!("cancelled"));
                }
                let blob = dash_fetch_blob(&client, &opts, u, &shared, max_retries, Some(&missing)).await?;
                tokio::fs::write(&part, &blob).await.map_err(|e| anyhow!(io_message(&e)))?;
                shared.downloaded.fetch_add(blob.len() as u64, Ordering::SeqCst);
                limiter.consume(blob.len() as u64).await;
                Ok::<(), anyhow::Error>(())
            }));
        }
        let mut first_err: Option<anyhow::Error> = None;
        for h in handles {
            match h.await {
                Ok(Ok(())) => {}
                Ok(Err(e)) => {
                    if only_stopped(&first_err) {
                        first_err = Some(e);
                    }
                }
                Err(e) => {
                    if only_stopped(&first_err) {
                        first_err = Some(anyhow!("segment task: {e}"));
                    }
                }
            }
        }
        if let Some(e) = first_err {
            for i in 0..n {
                let _ = tokio::fs::remove_file(dest.with_extension(format!("dashpart{i}"))).await;
            }
            return Err(e);
        }
        told.tell(shared, &opts.log_key);
        for i in 0..n {
            let part = dest.with_extension(format!("dashpart{i}"));
            let mut f = tokio::fs::File::open(&part).await.map_err(|_| {
                anyhow!("segment {i} missing after download — retry the download")
            })?;
            tokio::io::copy(&mut f, &mut out).await?;
            let _ = tokio::fs::remove_file(&part).await;
        }
    } else if let Some(b) = rep.base_url.clone() {
        // Single-file representation.
        let u = if b.starts_with("http") { b } else { hls_abs(mpd_url, &b) };
        let blob = dash_fetch_blob(client, opts, u, shared, max_retries, None).await?;
        out.write_all(&blob).await.map_err(|e| anyhow!(io_message(&e)))?;
        shared.downloaded.fetch_add(blob.len() as u64, Ordering::SeqCst);
        limiter.consume(blob.len() as u64).await;
    } else {
        return Err(anyhow!("DASH representation has neither BaseURL nor SegmentTemplate"));
    }
    out.flush().await.map_err(|e| anyhow!(io_message(&e)))?;
    Ok(())
}

/// DASH VOD download (clean-room): best video + best audio representations,
/// muxed with ffmpeg (or delivered video-only when ffmpeg is absent and no
/// audio track was needed). DRM (`ContentProtection`) manifests are refused.
pub async fn download_dash(
    manifest_url: &str,
    mut dest: PathBuf,
    connections: usize,
    opts: EngineOpts,
    shared: Arc<SharedState>,
) -> Result<()> {
    // Segment fetch parallelism (P2): bounded like HLS legs.
    let parallel = connections.clamp(2, 8);
    let client = opts.build_client()?;
    if let Some(parent) = dest.parent() {
        tokio::fs::create_dir_all(parent).await?;
    }
    let xml = opts
        .get(&client, manifest_url)
        .send()
        .await
        .map_err(|e| anyhow!("manifest fetch: {e}"))?
        .error_for_status()
        .map_err(|e| http_status_err(manifest_url, e))?;
    let xml = plain_text(xml).await.map_err(|e| anyhow!("manifest read: {e}"))?;
    if xml.contains("<ContentProtection") {
        return Err(anyhow!(
            "this DASH stream is DRM-protected (ContentProtection) — protected streams are never downloaded"
        ));
    }
    if xml.contains("type=\"dynamic\"") || xml.contains("type='dynamic'") {
        return Err(anyhow!(
            "this is a live/dynamic DASH manifest — live capture is not supported; only finished VOD"
        ));
    }
    let mpd_dur = xml
        .find("<MPD")
        .and_then(|p| {
            let q = xml[p..].find('>').map(|x| x + p).unwrap_or(xml.len());
            xml_attr(&xml[p..q.min(xml.len())], "mediaPresentationDuration")
        })
        .and_then(|d| parse_pt_duration(&d));
    let (videos, audios) = parse_mpd(&xml)?;
    if let Some(seconds) = mpd_dur.filter(|d| d.is_finite() && *d > 0.0) {
        let _ = shared.expected_duration.compare_exchange(0, seconds.round().max(1.0) as u64, Ordering::SeqCst, Ordering::SeqCst);
    }
    if !audios.is_empty() { shared.expects_audio.store(true, Ordering::SeqCst); }

    // Best video = most pixels (fallback: bandwidth); best audio = bandwidth.
    let v = videos
        .iter()
        .max_by_key(|r| ((r.width as u64).saturating_mul(r.height as u64), r.bandwidth))
        .ok_or_else(|| anyhow!("DASH manifest has no video track"))?
        .clone();
    let a = audios.iter().max_by_key(|r| r.bandwidth).cloned();
    // Two representations mean a mux: make sure a merger exists before
    // spending the bandwidth (the app's own copy is fetched on demand).
    if a.is_some() && ffmpeg_path().is_none() && !cfg!(target_os = "android") {
        shared.set_phase("Fetching ffmpeg");
        ensure_ffmpeg(&client).await.map_err(|e| {
            anyhow!("this DASH stream has separate video + audio, and {e:#}")
        })?;
    }
    // Container follows codecs (mp4 unless VP9/AV1/Opus → mkv), like pairs.
    let webmish = v.codecs.to_ascii_lowercase().contains("vp09")
        || v.codecs.to_ascii_lowercase().contains("av01")
        || a.as_ref()
            .map(|r| {
                r.codecs.to_ascii_lowercase().contains("opus")
                    || r.mime.contains("webm")
            })
            .unwrap_or(false);
    if a.is_some() && webmish && opts.allow_rename {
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
    shared.downloaded.store(0, Ordering::SeqCst);
    {
        let mut totals = mutex_guard(&shared.part_total);
        let mut dones = mutex_guard(&shared.part_done);
        totals.clear();
        dones.clear();
        totals.push((0, 0));
        dones.push(0);
    }
    let work = unique_work_dir(&dest);
    tokio::fs::create_dir_all(&work).await?;
    let v_dest = work.join("v");
    let a_dest = work.join("a");
    let limiter = std::sync::Arc::new(
        RateLimiter::new(opts.speed_limit_bps).with_global(opts.global_limit.clone()).with_own(opts.own_limit.clone()),
    );
    let count_v = v
        .timeline_count
        .or_else(|| v.seg_dur_secs.and_then(|d| dash_seg_count(mpd_dur, d)));
    let rep_id_v = if v.id.is_empty() { v.bandwidth.to_string() } else { v.id.clone() };
    let res: Result<()> = async {
        dash_rep_download(&client, &opts, manifest_url, &v, &rep_id_v, count_v, &v_dest, &shared, &limiter, parallel).await?;
        if let Some(rep) = a {
            let count_a = rep
                .timeline_count
                .or_else(|| rep.seg_dur_secs.and_then(|d| dash_seg_count(mpd_dur, d)));
            let rep_id_a = if rep.id.is_empty() { rep.bandwidth.to_string() } else { rep.id.clone() };
            dash_rep_download(&client, &opts, manifest_url, &rep, &rep_id_a, count_a, &a_dest, &shared, &limiter, parallel).await?;
            // All bytes are in: the windows say "Joining video and sound".
            shared.set_phase("Merging");
            ffmpeg_mux(&v_dest, Some(&a_dest), &dest).await
        } else {
            // Video-only manifest: deliver the assembled track as-is.
            tokio::fs::rename(&v_dest, &dest)
                .await
                .map_err(|e| anyhow!(io_message(&e)))
        }
    }
    .await;
    let _ = tokio::fs::remove_dir_all(&work).await;
    res?;
    let final_len = tokio::fs::metadata(&dest).await.map(|m| m.len()).unwrap_or(0);
    shared.total.store(final_len, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    if !opts.expected_sha256.trim().is_empty() {
        if let Err(e) = verify_checksum(&dest, &opts.expected_sha256).await {
            let _ = tokio::fs::remove_file(&dest).await;
            return Err(e);
        }
    }
    Ok(())
}
