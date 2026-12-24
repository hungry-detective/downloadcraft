//! A file behind a bot shield (Cloudflare and the like) on several
//! connections.
//!
//! The shield checks each connection's TLS handshake, so the app's own
//! connections are refused and only yt-dlp's bundled curl_cffi (Chrome's
//! handshake, `--impersonate`) gets through, and yt-dlp fetches a plain file
//! over one connection. Here several yt-dlp copies share the file: yt-dlp
//! sends a `Range` header given with `--add-header` and saves just those
//! bytes.
//!
//! 1. The first copy starts at byte 0 with no end; its progress line gives
//!    the file's size.
//! 2. The rest of the file is cut into slices, one copy each. The first copy
//!    is stopped once it has its own slice, and its file cut to it.
//! 3. A slice whose copy fails goes on from where it stopped (a new piece),
//!    a few times.
//! 4. The pieces are joined in order into the file, checked against the size.
//!
//! Small files, or a size the site does not tell, stay on the first copy.

use super::*;
use anyhow::Context;

/// Below this a file is not worth more copies (each costs a process start).
const MIN_PARALLEL: u64 = 8 << 20;
/// Most yt-dlp copies at once.
const MAX_COPIES: usize = 6;
/// Tries per slice.
const TRIES: usize = 4;

struct Piece {
    path: PathBuf,
    child: Option<tokio::process::Child>,
}

struct Slice {
    start: u64,
    /// One past the last byte.
    end: u64,
    pieces: Vec<Piece>,
    tries: usize,
}

impl Slice {
    fn have(&self) -> u64 {
        self.pieces.iter().map(|p| std::fs::metadata(&p.path).map(|m| m.len()).unwrap_or(0)).sum::<u64>().min(self.end - self.start)
    }
    fn running(&mut self) -> bool {
        self.pieces.iter_mut().any(|p| p.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None))))
    }
    fn kill(&mut self) {
        for p in &mut self.pieces {
            if let Some(c) = p.child.as_mut() {
                let _ = c.start_kill();
            }
        }
    }
}

/// yt-dlp fetching `url` into `out`, from byte `from` (to `to`, inclusive,
/// when given), as a browser (handshake, cookies, user agent, headers).
fn copy_cmd(exe: &std::path::Path, url: &str, out: &std::path::Path, from: u64, to: Option<u64>, opts: &EngineOpts, jar: Option<&std::path::Path>) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::from(ytdlp_command(exe));
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    cmd.arg("--no-playlist").arg("--no-warnings").arg("--no-part").arg("--no-continue").arg("--newline");
    cmd.arg("--progress-template").arg("download:dcprog %(progress.total_bytes)s %(progress.downloaded_bytes)s");
    cmd.arg("--impersonate").arg("chrome");
    if from > 0 || to.is_some() {
        cmd.arg("--add-header").arg(format!("Range:bytes={from}-{}", to.map(|t| t.to_string()).unwrap_or_default()));
    }
    if let Some(j) = jar {
        cmd.arg("--cookies").arg(j);
    }
    if !opts.referer.trim().is_empty() {
        cmd.arg("--referer").arg(opts.referer.trim());
    }
    if opts.captured_headers.applies_to(url) {
        for (name, value) in &opts.captured_headers.headers {
            if !name.eq_ignore_ascii_case("range") {
                cmd.arg("--add-header").arg(format!("{name}:{value}"));
            }
        }
    }
    if let Some(p) = opts.effective_proxy(url) {
        cmd.arg("--proxy").arg(p);
    }
    if crate::engine::ignore_cert_errors() || opts.ignore_certs {
        cmd.arg("--no-check-certificates");
    }
    if !opts.ytdlp_user_agent.is_empty() {
        cmd.arg("--user-agent").arg(&opts.ytdlp_user_agent);
    }
    cmd.arg("-o").arg(out).arg(url);
    cmd.stdin(std::process::Stdio::null()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::null());
    cmd
}

/// The total size from yt-dlp's progress lines ("dcprog <total> <got>"), at
/// most `wait`. None when the site does not say.
async fn read_total(child: &mut tokio::process::Child, wait: std::time::Duration) -> Option<u64> {
    use tokio::io::AsyncBufReadExt;
    let out = child.stdout.take()?;
    let mut lines = tokio::io::BufReader::new(out).lines();
    let found = tokio::time::timeout(wait, async {
        while let Ok(Some(l)) = lines.next_line().await {
            if let Some(rest) = l.trim().strip_prefix("dcprog ") {
                if let Some(t) = rest.split_whitespace().next().and_then(|t| t.parse::<u64>().ok()) {
                    return Some(t);
                }
                // "NA": the site sends no length.
                return None;
            }
        }
        None
    })
    .await
    .ok()
    .flatten();
    // Keep reading (and dropping) its output, so a full pipe never stops it.
    tokio::spawn(async move { while let Ok(Some(_)) = lines.next_line().await {} });
    found
}

/// Start a copy and drain its output.
fn start_copy(mut cmd: tokio::process::Command) -> Result<tokio::process::Child> {
    let mut child = cmd.spawn().context("could not start yt-dlp")?;
    if let Some(out) = child.stdout.take() {
        tokio::spawn(async move {
            use tokio::io::AsyncBufReadExt;
            let mut lines = tokio::io::BufReader::new(out).lines();
            while let Ok(Some(_)) = lines.next_line().await {}
        });
    }
    Ok(child)
}

/// Download `url` (a plain file behind a bot shield) into `dest` with up to
/// `connections` yt-dlp copies. `Ok(false)`: not done this way (the size is
/// not told, or the file is small and the first copy fetched it all, which
/// still counts as done: then `Ok(true)`). Errors are real failures.
pub(crate) async fn download_shielded(exe: &std::path::Path, url: &str, dest: &PathBuf, connections: usize, opts: &EngineOpts, shared: &Arc<SharedState>) -> Result<bool> {
    let log = &opts.log_key;
    let jar = write_cookie_jar(&opts.cookie, &cookie_domain(url)).await?;
    let jar_path = jar.as_ref().map(|j| j.0.clone());
    let work = {
        let stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "dl".into());
        dest.with_file_name(format!("{stem}.dcwork-shield"))
    };
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work)?;
    let piece_path = |slice: usize, n: usize| work.join(format!("{slice:02}-{n}.bin"));

    shared.set_phase("Connecting as a browser");
    let first = piece_path(0, 0);
    let mut child0 = copy_cmd(exe, url, &first, 0, None, opts, jar_path.as_deref()).spawn().context("could not start yt-dlp")?;
    let total = read_total(&mut child0, std::time::Duration::from_secs(45)).await;
    let copies = connections.clamp(1, MAX_COPIES);
    let Some(total) = total.filter(|t| *t >= MIN_PARALLEL && copies > 1) else {
        // One copy: wait for it (the size unknown or the file small).
        let _ = child0.kill().await;
        let _ = std::fs::remove_dir_all(&work);
        job_log(log, "shielded: the site does not tell the size or the file is small: one connection");
        return Ok(false);
    };
    job_log(log, format!("shielded: {} on {copies} browser connections", crate::model::format_bytes(total)));
    shared.set_phase("");
    shared.total.store(total, Ordering::SeqCst);
    shared.has_total.store(true, Ordering::SeqCst);
    let step = total / copies as u64;
    let mut slices: Vec<Slice> = (0..copies)
        .map(|i| Slice { start: i as u64 * step, end: if i + 1 == copies { total } else { (i as u64 + 1) * step }, pieces: Vec::new(), tries: 1 })
        .collect();
    slices[0].pieces.push(Piece { path: first, child: Some(child0) });
    for (i, s) in slices.iter_mut().enumerate().skip(1) {
        let p = piece_path(i, 0);
        let child = start_copy(copy_cmd(exe, url, &p, s.start, Some(s.end - 1), opts, jar_path.as_deref()))?;
        s.pieces.push(Piece { path: p, child: Some(child) });
    }
    let result: Result<()> = async {
        loop {
            if shared.cancelled.load(Ordering::SeqCst) {
                return Err(anyhow!("cancelled"));
            }
            let mut done_all = true;
            let mut got = 0u64;
            for (i, s) in slices.iter_mut().enumerate() {
                let len = s.end - s.start;
                let have = s.have();
                got += have;
                if have >= len {
                    // The first slice's copy runs to the file's end: stop it here.
                    s.kill();
                    continue;
                }
                done_all = false;
                if !s.running() {
                    if s.tries >= TRIES {
                        return Err(anyhow!("a part of the file kept failing through the site's shield"));
                    }
                    // Goes on from where it stopped, as a new piece.
                    s.tries += 1;
                    let from = s.start + have;
                    let p = piece_path(i, s.pieces.len());
                    job_log(log, format!("shielded: part {} stopped at {}: trying again", i + 1, crate::model::format_bytes(have)));
                    let child = start_copy(copy_cmd(exe, url, &p, from, Some(s.end - 1), opts, jar_path.as_deref()))?;
                    s.pieces.push(Piece { path: p, child: Some(child) });
                }
            }
            shared.downloaded.store(got, Ordering::SeqCst);
            if done_all {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        // Wait for the copies to end (the first is stopped), then join.
        for s in slices.iter_mut() {
            s.kill();
            for p in &mut s.pieces {
                if let Some(mut c) = p.child.take() {
                    let _ = c.wait().await;
                }
            }
        }
        shared.set_phase("Joining the parts");
        let tmp = dest.with_extension("dcjoin");
        {
            use std::io::{Read, Write};
            let mut out = std::io::BufWriter::new(std::fs::File::create(&tmp)?);
            for s in &slices {
                let mut left = s.end - s.start;
                for p in &s.pieces {
                    if left == 0 {
                        break;
                    }
                    let mut f = std::fs::File::open(&p.path)?.take(left);
                    left -= std::io::copy(&mut f, &mut out)?;
                }
                if left > 0 {
                    return Err(anyhow!("a part of the file is short by {left} bytes"));
                }
            }
            out.flush()?;
        }
        let len = std::fs::metadata(&tmp)?.len();
        if len != total {
            let _ = std::fs::remove_file(&tmp);
            return Err(anyhow!("the joined file is {len} bytes, the site said {total}"));
        }
        if dest.exists() {
            std::fs::remove_file(dest)?;
        }
        std::fs::rename(&tmp, dest)?;
        shared.set_phase("");
        Ok(())
    }
    .await;
    for s in slices.iter_mut() {
        s.kill();
    }
    match result {
        Ok(()) => {
            let _ = std::fs::remove_dir_all(&work);
            job_log(log, format!("shielded: done, {} in {copies} parts", crate::model::format_bytes(total)));
            Ok(true)
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&work);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A local server that honours ranges, and the real yt-dlp (when it is
    /// installed): the file arrives whole in several parts.
    /// `cargo test --release shielded_parts_join -- --ignored`
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn shielded_parts_join_into_the_file() {
        let Some(exe) = ytdlp_managed_path().or_else(ytdlp_local_path) else { return };
        let data: Vec<u8> = (0..(20u32 << 20)).map(|i| (i * 7 % 251) as u8).collect();
        let data = Arc::new(data);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let d2 = data.clone();
        let app = axum::Router::new().route(
            "/file.bin",
            axum::routing::get(move |h: axum::http::HeaderMap| {
                let d = d2.clone();
                async move {
                    use axum::response::IntoResponse;
                    let n = d.len() as u64;
                    let r = h.get("range").and_then(|v| v.to_str().ok()).and_then(|r| r.strip_prefix("bytes=")).map(|r| {
                        let (a, b) = r.split_once('-').unwrap();
                        (a.parse::<u64>().unwrap_or(0), b.parse::<u64>().ok().unwrap_or(n - 1))
                    });
                    match r {
                        Some((a, b)) => (
                            axum::http::StatusCode::PARTIAL_CONTENT,
                            [("content-range", format!("bytes {a}-{b}/{n}")), ("accept-ranges", "bytes".into())],
                            d[a as usize..=b as usize].to_vec(),
                        )
                            .into_response(),
                        None => ([("accept-ranges", "bytes")], d.to_vec()).into_response(),
                    }
                }
            }),
        );
        tokio::spawn(async move { axum::serve(l, app).await });
        let dir = std::env::temp_dir().join(format!("dc-shield-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("file.bin");
        let shared = Arc::new(SharedState::new());
        let opts = EngineOpts::default();
        let ok = download_shielded(&exe, &format!("http://127.0.0.1:{port}/file.bin"), &dest, 4, &opts, &shared).await.unwrap();
        assert!(ok);
        assert_eq!(std::fs::read(&dest).unwrap(), *data);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
