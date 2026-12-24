//! One download over several networks at once (Wi-Fi and a cable, say): its
//! connections take turns between them, each bound to its network's address.
//! What a network could not finish, the next request asks another for, as any
//! broken connection is.

use super::*;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub(crate) struct Net {
    pub(crate) name: String,
    ip: IpAddr,
    client: reqwest::Client,
}

/// Of `nets`, those over which the server gives this very file: no internet
/// there, or a link good for one address only, and that network is left out.
pub(crate) async fn answering(opts: &EngineOpts, url: &str, total: u64, nets: Vec<(String, IpAddr)>) -> Vec<Net> {
    let tries = nets.into_iter().map(|(name, ip)| async move {
        let o = EngineOpts { bind_to: Some(ip), ..opts.clone() };
        let client = o.build_client().ok()?;
        let ask = o.get(&client, url).header(reqwest::header::RANGE, "bytes=0-0").send();
        let r = tokio::time::timeout(Duration::from_secs(4), ask).await.ok()?.ok()?;
        let size = r.headers().get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?.rsplit('/').next()?.parse::<u64>().ok()?;
        (r.status().as_u16() == 206 && size == total).then_some(Net { name, ip, client })
    });
    futures_util::future::join_all(tries).await.into_iter().flatten().collect()
}

/// The engine's requests, taking turns over `nets` (over `plain`, the usual
/// way out, when there are not two of them).
pub(crate) fn requests(plain: reqwest::Client, opts: EngineOpts, nets: Vec<Net>) -> downloadcraft_engine::RequestFn {
    if nets.len() < 2 {
        return Arc::new(move |u: &str| opts.get(&plain, u));
    }
    let turn = std::sync::atomic::AtomicUsize::new(0);
    // Which of them are still connected, looked at every 2 s: a pulled cable
    // costs no tries.
    let up = Mutex::new((Instant::now(), vec![true; nets.len()]));
    let local = nets.iter().all(|n| n.ip.is_loopback());
    Arc::new(move |u: &str| {
        let n = turn.fetch_add(1, Ordering::Relaxed);
        let mut up = up.lock().unwrap_or_else(|e| e.into_inner());
        if !local && up.0.elapsed() > Duration::from_secs(2) {
            let now = crate::netlock::adapters();
            *up = (Instant::now(), nets.iter().map(|n| now.iter().any(|a| a.1 == n.ip)).collect());
        }
        let live: Vec<&Net> = nets.iter().zip(&up.1).filter(|(_, on)| **on).map(|(n, _)| n).collect();
        let client = if live.is_empty() { &plain } else { &live[n % live.len()].client };
        opts.get(client, u)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// A server that notes who asks; `refuses` gets a 403.
    async fn server(data: Arc<Vec<u8>>, refuses: Option<IpAddr>) -> (String, Arc<Mutex<Vec<IpAddr>>>) {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let at = format!("http://{}/big.bin", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let s2 = seen.clone();
        tokio::spawn(async move {
            while let Ok((mut c, from)) = l.accept().await {
                let (data, seen) = (data.clone(), s2.clone());
                tokio::spawn(async move {
                    let mut buf = Vec::new();
                    loop {
                        let mut b = [0u8; 2048];
                        match c.read(&mut b).await {
                            Ok(n) if n > 0 => buf.extend_from_slice(&b[..n]),
                            _ => return,
                        }
                        let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                        let head = String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                        buf.drain(..end + 4);
                        seen.lock().unwrap().push(from.ip());
                        if refuses == Some(from.ip()) {
                            let _ = c.write_all(b"HTTP/1.1 403 No\r\nContent-Length: 0\r\n\r\n").await;
                            continue;
                        }
                        let r = head.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap_or("0-");
                        let (a, b) = r.split_once('-').unwrap();
                        let a: usize = a.parse().unwrap();
                        let b = b.trim().parse::<usize>().unwrap_or(data.len() - 1).min(data.len() - 1);
                        let h = format!("HTTP/1.1 206 OK\r\nETag: \"x\"\r\nAccept-Ranges: bytes\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{b}/{}\r\n\r\n", b - a + 1, data.len());
                        if c.write_all(h.as_bytes()).await.is_err() || c.write_all(&data[a..=b]).await.is_err() {
                            return;
                        }
                    }
                });
            }
        });
        (at, seen)
    }

    /// Two addresses of this computer stand in for two networks (Windows and
    /// Linux answer on all of 127.x.x.x).
    #[cfg(not(target_os = "macos"))]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_download_goes_over_both_networks() {
        let data: Arc<Vec<u8>> = Arc::new((0..12_000_000u32).map(|i| (i * 7 % 251) as u8).collect());
        let (a, b): (IpAddr, IpAddr) = ("127.0.0.2".parse().unwrap(), "127.0.0.3".parse().unwrap());
        let both = vec![("A".to_string(), a), ("B".to_string(), b)];
        let opts = EngineOpts { proxy_url: "direct".into(), timeout_secs: 20, ..Default::default() };
        let (url, seen) = server(data.clone(), None).await;
        let nets = answering(&opts, &url, data.len() as u64, both.clone()).await;
        assert_eq!(nets.len(), 2);
        seen.lock().unwrap().clear();
        let dir = std::env::temp_dir().join(format!("dc_nets_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let dest = dir.join("big.bin");
        let request = requests(opts.build_client().unwrap(), opts.clone(), nets);
        downloadcraft_engine::Downloader::with_request(request)
            .download(downloadcraft_engine::Job::new(url.clone(), &dest), Default::default(), Default::default())
            .await
            .unwrap();
        assert!(std::fs::read(&dest).unwrap() == *data);
        let from = |ip| seen.lock().unwrap().iter().filter(|s| **s == ip).count();
        assert!(from(a) > 1 && from(b) > 1, "{} and {}", from(a), from(b));
        // One the server refuses, or a file of another size: left out.
        let (url, _) = server(data.clone(), Some(b)).await;
        let some = answering(&opts, &url, data.len() as u64, both.clone()).await;
        assert_eq!(some.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["A"]);
        assert!(answering(&opts, &url, 5, both).await.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
