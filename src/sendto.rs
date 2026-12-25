//! "Send to another computer": a download of this list goes to another
//! Download Craft (on the same network, its Remote control on), with its
//! link, name, cookies and headers; an unfinished one takes its data along
//! (`<file>.dcdata` and `<file>.dcjournal`, which name no paths), so the
//! other computer goes on where this one stopped.
//!
//! The other computer is paired once, like a phone: its Settings →
//! Remote control shows a 6-digit code; this computer sends it to
//! `/api/pair` and keeps the token it gets (`computers.json`). Sending is
//! `/api/upload/{stage}/data|journal` (held there), then `/api/take` (the
//! row, which places the data and starts). Once the other computer has it all, the row leaves this list
//! (a move, not a copy).
//!
//! Streams (HLS pieces), yt-dlp's part files, merge work folders and
//! unfinished torrents have no `.dcdata`: their pieces travel as one tar
//! (`/api/upload/{stage}/pack`, see [`pack_paths`]), unpacked beside the
//! file there, so those go on where they stopped too.

use crate::model::{config_dir, DownloadItem};
use anyhow::{anyhow, Context, Result};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Computer {
    pub name: String,
    /// "http://192.168.1.20:8765" (or https).
    pub address: String,
    pub token: String,
}

fn path() -> Option<std::path::PathBuf> {
    config_dir().map(|d| d.join("computers.json"))
}

pub fn computers() -> Vec<Computer> {
    path().and_then(|p| crate::model::read_kept(&p)).unwrap_or_default()
}

fn save(v: &[Computer]) {
    if let Some(p) = path() {
        crate::model::write_kept(&p, &v);
    }
}

pub fn forget(address: &str) {
    let mut v = computers();
    v.retain(|c| c.address != address);
    save(&v);
}

/// "192.168.1.20" / "pc:8765" / "https://pc:8765/" → "http(s)://host:port".
pub fn normalize(address: &str) -> String {
    let a = address.trim().trim_end_matches('/');
    let (scheme, rest) = match a.split_once("://") {
        Some((s, r)) => (s.to_ascii_lowercase(), r),
        None => ("http".to_string(), a),
    };
    let rest = rest.split('/').next().unwrap_or("");
    let has_port = rest.rsplit_once(':').is_some_and(|(_, p)| p.parse::<u16>().is_ok());
    if has_port {
        format!("{scheme}://{rest}")
    } else {
        format!("{scheme}://{rest}:{}", crate::remote::DEFAULT_PORT)
    }
}

/// The other computer's own certificate is self-made (Remote control's
/// HTTPS): it is accepted, the pairing token is what proves who asks.
fn client() -> Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(std::time::Duration::from_secs(8))
        .user_agent(format!("download_craft/{}", crate::model::APP_VERSION))
        .build()?)
}

/// This device's name as others see it: the one set in Settings (or the
/// phone's PC & phone sheet), else the system's.
pub fn this_computer() -> String {
    let own = crate::model::ui_pref_str("device_name", "");
    if !own.trim().is_empty() {
        return own.trim().to_string();
    }
    #[cfg(target_os = "android")]
    if let Some(n) = crate::android::call("device_name", &[]).filter(|n| !n.trim().is_empty()) {
        return n;
    }
    std::env::var("COMPUTERNAME").or_else(|_| std::env::var("HOSTNAME")).unwrap_or_else(|_| "Download Craft".into())
}

/// Run a future to its end from any thread (Settings, the main window).
fn block<T>(f: impl std::future::Future<Output = Result<T>>) -> Result<T> {
    tokio::runtime::Builder::new_current_thread().enable_all().build()?.block_on(f)
}

/// Pair with the computer at `address` using the code it shows.
pub fn pair(address: &str, code: &str, name: &str) -> Result<Computer> {
    let address = normalize(address);
    let token = block(async {
        // Both ways at once when this device listens too: a key for the
        // other one, and where to reach this one.
        let (back_address, back_token) = match (crate::model::ui_pref_bool("remote_enabled", false), crate::remote::lan_address()) {
            (true, Some(ip)) => {
                let port = crate::model::ui_pref_str("remote_port", "").trim().parse::<u16>().ok().filter(|p| *p >= 1024).unwrap_or(crate::remote::DEFAULT_PORT);
                let scheme = if crate::remote::https_on() { "https" } else { "http" };
                let host = address.split("://").nth(1).unwrap_or(&address).split(':').next().unwrap_or("").to_string();
                (format!("{scheme}://{ip}:{port}"), crate::remote::new_shortcut_key(if name.trim().is_empty() { &host } else { name.trim() }))
            }
            _ => (String::new(), String::new()),
        };
        let r = client()?
            .post(format!("{address}/api/pair"))
            .json(&serde_json::json!({ "code": code.trim(), "name": this_computer(), "back_address": back_address, "back_token": back_token }))
            .send()
            .await
            .with_context(|| format!("could not reach {address} (is its Remote control on?)"))?;
        let ok = r.status().is_success();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if !ok {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("pairing refused")));
        }
        let token = v["token"].as_str().map(str::to_string).ok_or_else(|| anyhow!("no token in the answer"))?;
        Ok((token, v["name"].as_str().unwrap_or("").trim().to_string()))
    })?;
    let (token, their_name) = token;
    let host = address.split("://").nth(1).unwrap_or(&address).split(':').next().unwrap_or("").to_string();
    // The name typed here, else the name the computer gives itself, else its address.
    let name = if !name.trim().is_empty() { name.trim().to_string() } else if !their_name.is_empty() { their_name } else { host };
    let again = AGAIN.lock().unwrap_or_else(|e| e.into_inner()).take().filter(|(at, _)| at.elapsed().as_secs() < 600).map(|(_, k)| k);
    let mut v = computers();
    let c = renew(&mut v, Computer { name, address, token }, again.as_deref(), |x| link_seen(x) == Link::Forgotten);
    save(&v);
    note_link(&c.token, Link::Connected);
    Ok(c)
}

/// Offers a copied link to every paired device (their Add sheet opens
/// with it). Quietly skips devices that are off or away.
pub fn offer_link(url: String) {
    let to = computers();
    if to.is_empty() {
        return;
    }
    crate::threads::go(move || {
        let to: Vec<Computer> = to.iter().map(reach).collect();
        let _ = block(async {
            let c = reqwest::Client::builder().danger_accept_invalid_certs(true).connect_timeout(std::time::Duration::from_secs(3)).timeout(std::time::Duration::from_secs(6)).build()?;
            for d in &to {
                let _ = c
                    .post(format!("{}/api/offer", d.address))
                    .header("Authorization", format!("Bearer {}", d.token))
                    .json(&serde_json::json!({ "url": url, "from": this_computer() }))
                    .send()
                    .await;
            }
            Ok(())
        });
    });
}

/// Download Craft computers and phones with Remote control on, on this
/// network: (name, address). Asks by UDP broadcast and waits ~1.5 s.
pub fn discover() -> Vec<(String, String)> {
    use std::net::UdpSocket;
    let mut found: Vec<(String, String)> = Vec::new();
    let Ok(sock) = UdpSocket::bind(("0.0.0.0", 0)) else { return found };
    let _ = sock.set_broadcast(true);
    let _ = sock.set_read_timeout(Some(std::time::Duration::from_millis(250)));
    let mut targets = vec![std::net::Ipv4Addr::BROADCAST];
    if let Some(ip) = crate::remote::lan_address().and_then(|a| a.parse::<std::net::Ipv4Addr>().ok()) {
        let o = ip.octets();
        targets.push(std::net::Ipv4Addr::new(o[0], o[1], o[2], 255));
    }
    let mine = crate::remote::lan_address();
    let until = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    let mut asked = std::time::Instant::now() - std::time::Duration::from_secs(1);
    let mut buf = [0u8; 1024];
    while std::time::Instant::now() < until {
        if asked.elapsed() >= std::time::Duration::from_millis(500) {
            for t in &targets {
                let _ = sock.send_to(crate::remote::FIND_ASK, (*t, crate::remote::FIND_PORT));
            }
            asked = std::time::Instant::now();
        }
        let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
        let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf[..n]) else { continue };
        if v["app"] != "download_craft" {
            continue;
        }
        let ip = from.ip().to_string();
        if mine.as_deref() == Some(ip.as_str()) {
            continue;
        }
        let address = format!("{}://{ip}:{}", v["scheme"].as_str().unwrap_or("http"), v["port"].as_u64().unwrap_or(crate::remote::DEFAULT_PORT as u64));
        let name = v["name"].as_str().unwrap_or(&ip).to_string();
        if !found.iter().any(|(_, a)| *a == address) {
            found.push((name, address));
        }
    }
    found
}

/// What answers at an address.
#[derive(Clone, Copy, PartialEq, Debug)]
enum There {
    /// The paired device: it proved that it knows our key.
    Ours,
    /// A Download Craft that does not know our key.
    Stranger,
    Nobody,
}

/// How a paired device stands right now.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Link {
    /// Not looked at yet.
    Unknown,
    Connected,
    /// Off, asleep, on another network, or its Remote control is off.
    Away,
    /// It is there, but forgot this one (removed there, or its app or
    /// settings were set up anew): only pairing again helps.
    Forgotten,
}

/// Who is at `address`? The key itself is not sent, except to a version
/// before 0.12.4, which cannot prove that it knows it: that one is asked for
/// its list, which it refuses to a device it does not know.
fn there(address: &str, token: &str) -> There {
    let nonce = format!("{:032x}", rand::random::<u128>());
    block(async {
        let c = reqwest::Client::builder().danger_accept_invalid_certs(true).connect_timeout(std::time::Duration::from_secs(3)).timeout(std::time::Duration::from_secs(5)).build()?;
        let Ok(r) = c.get(format!("{address}/api/who?n={nonce}")).send().await else { return Ok(There::Nobody) };
        if r.status().as_u16() == 404 {
            let Ok(r) = c.get(format!("{address}/api/list")).header("Authorization", format!("Bearer {token}")).send().await else { return Ok(There::Nobody) };
            return Ok(match r.status().as_u16() {
                200 => There::Ours,
                401 => There::Stranger,
                _ => There::Nobody,
            });
        }
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if v["app"] != "download_craft" {
            return Ok(There::Nobody);
        }
        let mine = crate::remote::proof_of(token, &nonce);
        let known = v["proofs"].as_array().is_some_and(|p| p.iter().any(|x| x.as_str() == Some(mine.as_str())));
        Ok(if known { There::Ours } else { There::Stranger })
    })
    .unwrap_or(There::Nobody)
}

/// A paired device where it is now, and how it stands: routers hand out new
/// addresses, so one that is not at its saved address is looked for on the
/// network, and the new address is saved. Takes about 2 s when it has to look.
pub fn look(to: &Computer) -> (Computer, Link) {
    let r = look_among(to, discover, there, |old, new| {
        let mut v = computers();
        if let Some(c) = v.iter_mut().find(|c| c.address == old && c.token == to.token) {
            c.address = new.to_string();
            save(&v);
        }
    });
    note_link(&to.token, r.1);
    r
}

/// [`look`], when only the address matters.
pub fn reach(to: &Computer) -> Computer {
    look(to).0
}

/// [`look`] before sending: no use trying one that would refuse it.
fn reach_to_send(to: &Computer) -> Result<Computer> {
    let (to, link) = look(to);
    if link == Link::Forgotten {
        return Err(anyhow!(pair_again_text(&to.name)));
    }
    Ok(to)
}

pub fn pair_again_text(name: &str) -> String {
    format!("{name} does not recognise this device any more. Pair the two again.")
}

fn look_among(to: &Computer, find: impl FnOnce() -> Vec<(String, String)>, there: impl Fn(&str, &str) -> There, moved: impl FnOnce(&str, &str)) -> (Computer, Link) {
    let first = there(&to.address, &to.token);
    if first == There::Ours {
        return (to.clone(), Link::Connected);
    }
    // Only one that proves it knows our key: a name can be anyone's.
    let mut stranger = first == There::Stranger;
    for (name, address) in find() {
        if address == to.address {
            continue;
        }
        match there(&address, &to.token) {
            There::Ours => {
                moved(&to.address, &address);
                return (Computer { address, ..to.clone() }, Link::Connected);
            }
            There::Stranger if name == to.name => stranger = true,
            _ => {}
        }
    }
    (to.clone(), if stranger { Link::Forgotten } else { Link::Away })
}

/// Keeps the saved addresses right: a little after the start, then now and
/// then (the phone's browser offers only a PC that answers at its address).
pub fn keep_addresses() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        crate::threads::go(|| {
            std::thread::sleep(std::time::Duration::from_secs(4));
            loop {
                for c in computers() {
                    reach(&c);
                }
                std::thread::sleep(std::time::Duration::from_secs(600));
            }
        });
    });
}

/// Each paired device (by its key): when it was looked at, and how it stood.
type Links = std::collections::HashMap<String, (std::time::Instant, Link)>;
static LINKS: std::sync::LazyLock<std::sync::Mutex<Links>> = std::sync::LazyLock::new(Default::default);
static LOOKING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn note_link(token: &str, link: Link) {
    LINKS.lock().unwrap_or_else(|e| e.into_inner()).insert(token.to_string(), (std::time::Instant::now(), link));
}

/// How it stood when last looked at.
pub fn link_seen(c: &Computer) -> Link {
    LINKS.lock().unwrap_or_else(|e| e.into_inner()).get(&c.token).map_or(Link::Unknown, |l| l.1)
}

/// How each paired device stands. Looked at in the background, and only
/// while something asks: every 20 s, less often for one that is away.
pub fn links() -> Vec<(Computer, Link)> {
    let all: Vec<(Computer, Link)> = computers().into_iter().map(|c| { let l = link_seen(&c); (c, l) }).collect();
    let due: Vec<Computer> = {
        let seen = LINKS.lock().unwrap_or_else(|e| e.into_inner());
        all.iter()
            .filter(|(c, l)| seen.get(&c.token).is_none_or(|(at, _)| at.elapsed().as_secs() >= if *l == Link::Connected { 20 } else { 45 }))
            .map(|(c, _)| c.clone())
            .collect()
    };
    use std::sync::atomic::Ordering::SeqCst;
    if !due.is_empty() && !LOOKING.swap(true, SeqCst) {
        crate::threads::go(move || {
            for c in &due {
                look(c);
            }
            LOOKING.store(false, SeqCst);
        });
    }
    all
}

/// Whether a paired device answers now; one not looked at yet counts.
pub fn connected() -> bool {
    links().iter().any(|(_, l)| matches!(l, Link::Connected | Link::Unknown))
}

/// The device being paired again (its key): the new pairing takes its place
/// and keeps the name given to it here.
static AGAIN: std::sync::Mutex<Option<(std::time::Instant, String)>> = std::sync::Mutex::new(None);

pub fn pairing_again(c: &Computer) {
    *AGAIN.lock().unwrap_or_else(|e| e.into_inner()) = Some((std::time::Instant::now(), c.token.clone()));
}

/// Puts a new pairing in the list, in place of the ones it renews: the same
/// address, a forgotten one of that name, or the one being paired again.
fn renew(v: &mut Vec<Computer>, mut c: Computer, again: Option<&str>, forgotten: impl Fn(&Computer) -> bool) -> Computer {
    if let Some(old) = again.and_then(|k| v.iter().find(|x| x.token == k)) {
        c.name = old.name.clone();
    }
    v.retain(|x| x.address != c.address && Some(x.token.as_str()) != again && !(x.name == c.name && forgotten(x)));
    v.push(c.clone());
    c
}

/// Gives a paired device another name (only here).
pub fn rename(address: &str, name: &str) {
    let mut v = computers();
    for c in v.iter_mut() {
        if c.address == address && !name.trim().is_empty() {
            c.name = name.trim().to_string();
        }
    }
    save(&v);
}

/// Adds (or replaces, by address) a paired device.
pub fn remember(c: Computer) {
    let mut v = computers();
    renew(&mut v, c, None, |x| link_seen(x) == Link::Forgotten);
    save(&v);
}

pub fn news_pub(s: String) {
    news(s);
}

/// What is being sent right now: a second click on Send does nothing.
static SENDING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

struct Sending(String);

impl Sending {
    fn start(what: &str, to: &Computer) -> Option<Sending> {
        let key = format!("{what}\n{}", to.address);
        let mut v = SENDING.lock().unwrap_or_else(|e| e.into_inner());
        if v.contains(&key) {
            return None;
        }
        v.push(key.clone());
        Some(Sending(key))
    }
}

impl Drop for Sending {
    fn drop(&mut self) {
        SENDING.lock().unwrap_or_else(|e| e.into_inner()).retain(|k| *k != self.0);
    }
}

/// Sends a link only (the other device downloads it), from the Add sheet.
pub fn send_link_in_background(url: String, filename: String, quality: String, to: Computer) {
    let mut item = DownloadItem::new(0, url, filename, String::new(), 8);
    item.quality_pref = quality;
    send_row_link_in_background(item, to);
}

/// [`send_link_in_background`] with what the browser knows of it too (its
/// page, cookies, headers).
pub fn send_row_link_in_background(mut item: DownloadItem, to: Computer) {
    let (url, filename) = (item.url.clone(), item.filename.clone());
    let Some(one) = Sending::start(&url, &to) else {
        news(format!("Already sending it to {}.", to.name));
        return;
    };
    let key = format!("link-{:x}", rand::random::<u64>());
    transfer_begin(&key, if filename.trim().is_empty() { &url } else { &filename }, &to.name, true, 0);
    crate::threads::go(move || {
        let _one = one;
        // No name typed: the link's own file name when it has one (else the
        // other side named it download.bin).
        let filename = if filename.trim().is_empty() {
            let f = crate::model::filename_from_url(&url);
            if f.contains('.') && !f.starts_with("download") { f } else { String::new() }
        } else {
            filename
        };
        item.filename = filename.clone();
        let shown = if filename.is_empty() { item.url.clone() } else { filename };
        let r = send_parts(&item, &to, None, None, "");
        transfer_end(&key, &r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default());
        match r {
            Ok(_) => news(format!("Sent {shown} to {}: it downloads there.", to.name)),
            Err(e) => news(format!("Could not send {shown} to {}: {e:#}", to.name)),
        }
    });
}

/// A file on its way to or from a paired device, for the progress bars.
#[derive(Clone, Debug)]
pub struct Transfer {
    pub key: String,
    pub name: String,
    pub peer: String,
    pub sending: bool,
    pub done: u64,
    pub total: u64,
    pub started: std::time::Instant,
    /// When it ended, and why it failed ("" = it arrived).
    pub ended: Option<(std::time::Instant, String)>,
}

static TRANSFERS: std::sync::Mutex<Vec<Transfer>> = std::sync::Mutex::new(Vec::new());

fn with_transfers<T>(f: impl FnOnce(&mut Vec<Transfer>) -> T) -> T {
    f(&mut TRANSFERS.lock().unwrap_or_else(|e| e.into_inner()))
}

pub fn transfer_begin(key: &str, name: &str, peer: &str, sending: bool, total: u64) {
    with_transfers(|v| {
        // The real upload takes the place of its "Connecting" row.
        v.retain(|t| t.key != key && !(sending && total > 0 && t.sending && t.total == 0 && t.ended.is_none() && t.name == name && t.peer == peer));
        v.push(Transfer {
            key: key.into(),
            name: name.into(),
            peer: peer.into(),
            sending,
            done: 0,
            total,
            started: std::time::Instant::now(),
            ended: None,
        });
    });
}

pub fn transfer_add(key: &str, n: u64) {
    with_transfers(|v| {
        if let Some(t) = v.iter_mut().find(|t| t.key == key) {
            t.done += n;
        }
    });
}

/// Ends it once (a later call changes nothing); `error` "" = it arrived.
pub fn transfer_end(key: &str, error: &str) {
    with_transfers(|v| {
        if let Some(t) = v.iter_mut().find(|t| t.key == key && t.ended.is_none()) {
            t.ended = Some((std::time::Instant::now(), error.to_string()));
        }
    });
}

/// Those running, and those that ended a moment ago.
pub fn transfers() -> Vec<Transfer> {
    with_transfers(|v| {
        v.retain(|t| t.ended.as_ref().is_none_or(|(at, e)| at.elapsed().as_secs() < if e.is_empty() { 4 } else { 20 }));
        v.clone()
    })
}

/// A user script dropped on the window goes to the paired phones: each
/// one's browser asks whether to install it.
pub fn send_script(name: String, text: String) {
    let to = computers();
    if to.is_empty() {
        news(format!("Pair a phone first (Settings, Remote control) to install {name} there."));
        return;
    }
    crate::threads::go(move || {
        let (mut asked, mut why) = (false, String::new());
        for d in &to {
            let key = format!("script-{:x}", rand::random::<u64>());
            transfer_begin(&key, &name, &d.name, true, 0);
            let d = &reach(d);
            let r = block(async {
                let r = client()?
                    .post(format!("{}/api/script", d.address))
                    .header("Authorization", format!("Bearer {}", d.token))
                    .timeout(std::time::Duration::from_secs(20))
                    .json(&serde_json::json!({ "text": text, "from": this_computer() }))
                    .send()
                    .await
                    .with_context(|| format!("could not reach {}", d.name))?;
                let status = r.status();
                let v: serde_json::Value = r.json().await.unwrap_or_default();
                match status.as_u16() {
                    200 => Ok(true),
                    // A computer: it has no browser of the app's own.
                    409 => Ok(false),
                    401 => Err(anyhow!(pair_again_text(&d.name))),
                    404 | 405 => Err(anyhow!("{} needs a newer Download Craft for this", d.name)),
                    _ => Err(anyhow!("{}", v["error"].as_str().unwrap_or("refused"))),
                }
            });
            match r {
                Ok(true) => {
                    asked = true;
                    transfer_end(&key, "");
                    news(format!("Sent {name} to {}: install it there.", d.name));
                }
                Ok(false) => with_transfers(|v| v.retain(|t| t.key != key)),
                Err(e) => {
                    why = format!("{e:#}");
                    transfer_end(&key, &why);
                }
            }
        }
        if !asked {
            news(format!("Could not send {name} to a phone{}", if why.is_empty() { ": none is paired.".into() } else { format!(": {why}") }));
        }
    });
}

/// Whether `text` is a user script (Tampermonkey's kind).
pub fn is_user_script(text: &str) -> bool {
    text.contains("==UserScript==") && text.contains("==/UserScript==")
}

/// A download captured from the browser goes to `to` as a link, with its
/// page, cookies and sound track. Waits for the answer.
pub fn send_captured(item: &DownloadItem, to: &Computer) -> Result<()> {
    send_parts(item, to, None, None, "").map(|_| ())
}

/// Messages for the main window's log (from the sending threads).
static NEWS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub fn take_news() -> Vec<String> {
    std::mem::take(&mut *NEWS.lock().unwrap_or_else(|e| e.into_inner()))
}

fn news(s: String) {
    NEWS.lock().unwrap_or_else(|e| e.into_inner()).push(s);
}

/// The unfinished data of `dest` (beside it, or in the temporary folder).
pub fn partial_files(dest: &std::path::Path) -> Option<(std::path::PathBuf, std::path::PathBuf)> {
    let mut places = vec![None];
    if let Some(w) = crate::engine::work_dir() {
        places.push(Some(w));
    }
    places.into_iter().find_map(|w| {
        let d = downloadcraft_engine::data_path_in(dest, w.as_deref());
        let j = downloadcraft_engine::journal_path_in(dest, w.as_deref());
        (d.is_file() && j.is_file()).then_some((d, j))
    })
}

/// The pieces to pack for an unfinished download with no `.dcdata`: a
/// torrent's file or folder as it is so far (BitTorrent checks what is
/// there and fetches the rest), else the stream / yt-dlp / merge pieces
/// (`engine::work_paths`).
pub fn pack_paths(item: &DownloadItem) -> Vec<std::path::PathBuf> {
    let dest = item.dest_path();
    if crate::torrent::is_torrent(&item.url) {
        return if dest.exists() { vec![dest] } else { Vec::new() };
    }
    // The joined file being made is a copy of what is sent anyway, and the
    // other device makes its own.
    let _ = std::fs::remove_file(crate::engine::adaptive_video_leg(&dest).with_file_name("joined"));
    crate::engine::work_paths(&dest)
}

/// The `.torrent` file on this computer that `url` names (not a magnet or
/// web link): it has to travel with the row.
pub fn local_torrent_file(url: &str) -> Option<std::path::PathBuf> {
    if !crate::torrent::is_torrent(url) || url.starts_with("magnet:") || url.starts_with("http://") || url.starts_with("https://") {
        return None;
    }
    let p = std::path::PathBuf::from(url.strip_prefix("file:///").unwrap_or(url));
    p.is_file().then_some(p)
}

/// Write `paths` (files and whole folders) into a tar at `out`, each named
/// relative to `base` with "/" between folders.
fn write_pack(base: &std::path::Path, paths: &[std::path::PathBuf], out: &std::path::Path) -> Result<u64> {
    let f = std::fs::File::create(out)?;
    let mut tar = tar::Builder::new(std::io::BufWriter::new(f));
    tar.follow_symlinks(false);
    for p in paths {
        let rel = p.strip_prefix(base).map_err(|_| anyhow!("{} is not beside the file", p.display()))?;
        if p.is_dir() {
            tar.append_dir_all(rel, p)?;
        } else if p.is_file() {
            tar.append_path_with_name(p, rel)?;
        }
    }
    tar.into_inner()?.into_inner().map_err(|e| anyhow!("{e}"))?.sync_all()?;
    Ok(std::fs::metadata(out)?.len())
}

/// Unpack a pack sent by [`send`] beside `dest`: names that began with the
/// sender's file name (`old_stem`) take this one's (it may have become
/// "name (1)"). Names that climb out of the folder are refused. Returns
/// the files written.
pub fn unpack(pack: &std::path::Path, dest: &std::path::Path, old_stem: &str) -> Result<usize> {
    let base = dest.parent().ok_or_else(|| anyhow!("no folder"))?;
    let new_stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let rename = |c: &str| -> String {
        if !old_stem.is_empty() && old_stem != new_stem {
            if let Some(rest) = c.strip_prefix(old_stem) {
                if rest.is_empty() || rest.starts_with('.') {
                    return format!("{new_stem}{rest}");
                }
            }
        }
        c.to_string()
    };
    let mut ar = tar::Archive::new(std::fs::File::open(pack)?);
    let mut n = 0;
    for e in ar.entries()? {
        let mut e = e?;
        let path = e.path()?.into_owned();
        let mut to = base.to_path_buf();
        for c in path.components() {
            match c {
                std::path::Component::Normal(s) => to.push(rename(&s.to_string_lossy())),
                std::path::Component::CurDir => {}
                _ => return Err(anyhow!("refused a name that leaves the folder: {}", path.display())),
            }
        }
        match e.header().entry_type() {
            tar::EntryType::Directory => std::fs::create_dir_all(&to)?,
            tar::EntryType::Regular | tar::EntryType::Continuous => {
                if let Some(p) = to.parent() {
                    std::fs::create_dir_all(p)?;
                }
                e.unpack(&to)?;
                // A resume journal names the file it belongs to: its path
                // there, or the engine takes the data for another file's
                // and starts again from 0.
                if to.extension().is_some_and(|x| x == "dcjournal") {
                    downloadcraft_engine::rekey_journal(&to, &to.with_extension("").to_string_lossy());
                }
                n += 1;
            }
            _ => {} // links and the rest: never written
        }
    }
    Ok(n)
}

/// Send `item` (stopped already) on a thread of its own; on success the row
/// leaves this list and its unfinished data here is deleted.
pub fn send_in_background(item: DownloadItem, to: Computer) {
    let Some(one) = Sending::start(&format!("{}#{}", item.id, item.url), &to) else {
        news(format!("Already sending {} to {}.", item.filename, to.name));
        return;
    };
    // Its row is there from the click on (packing and connecting come first).
    let key = format!("item-{:x}", rand::random::<u64>());
    transfer_begin(&key, &item.filename, &to.name, true, 0);
    crate::threads::go(move || {
        let _one = one;
        let name = item.filename.clone();
        let finished = matches!(item.status, crate::model::Status::Completed) && item.dest_path().is_file();
        let r = send(&item, &to);
        transfer_end(&key, &r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default());
        match r {
            // A finished file is copied: it stays here too.
            Ok(_) if finished => news(format!("Sent {name} to {} (the file itself).", to.name)),
            Ok(partial) => {
                news(format!("Sent {name} to {}{}.", to.name, if partial { " with what was downloaded so far" } else { "" }));
                let _ = crate::native_host::app_control(Some(item.id), "remove");
                if partial {
                    crate::engine::remove_partial(&item.dest_path());
                    crate::engine::remove_ytdlp_partials(&item.dest_path());
                    // A torrent's unfinished file or folder went along.
                    if crate::torrent::is_torrent(&item.url) {
                        let d = item.dest_path();
                        let _ = if d.is_dir() { std::fs::remove_dir_all(&d) } else { std::fs::remove_file(&d) };
                    }
                }
            }
            Err(e) => news(format!("Could not send {name} to {}: {e:#}", to.name)),
        }
    });
}

/// The row, then its data; returns whether data went along.
pub fn send(item: &DownloadItem, to: &Computer) -> Result<bool> {
    let done = matches!(item.status, crate::model::Status::Completed);
    // A finished file: the file itself goes.
    if done && item.dest_path().is_file() {
        return send_file(item, to).map(|_| false);
    }
    let partial = if done { None } else { partial_files(&item.dest_path()) };
    // No `.dcdata`: a stream's, yt-dlp's or a torrent's pieces, packed.
    let dest = item.dest_path();
    let packed: Option<(std::path::PathBuf, u64)> = if done || partial.is_some() {
        None
    } else {
        let paths = pack_paths(item);
        match (paths.is_empty(), dest.parent()) {
            (false, Some(base)) => {
                let out = std::env::temp_dir().join(format!("dc-send-{}-{}.tar", item.id, std::process::id()));
                Some((out.clone(), write_pack(base, &paths, &out).context("could not pack what was downloaded so far")?))
            }
            _ => None,
        }
    };
    let old_stem = dest.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let r = send_parts(item, to, partial.as_ref(), packed.as_ref(), &old_stem);
    if let Some((tar, _)) = &packed {
        let _ = std::fs::remove_file(tar);
    }
    r
}

/// The pieces of `file` that hold data, as (offset, length): an unfinished
/// download is as long as the whole file, mostly zeros where nothing has
/// arrived yet, and those need not travel.
fn data_pieces(file: &std::path::Path) -> std::io::Result<Vec<(u64, u32)>> {
    use std::io::Read;
    const BLOCK: usize = 64 * 1024;
    const MOST: u32 = 256 * 1024;
    let mut f = std::io::BufReader::with_capacity(1 << 20, std::fs::File::open(file)?);
    let mut v: Vec<(u64, u32)> = Vec::new();
    let (mut at, mut buf) = (0u64, vec![0u8; BLOCK]);
    loop {
        let mut n = 0;
        while n < BLOCK {
            match f.read(&mut buf[n..])? {
                0 => break,
                k => n += k,
            }
        }
        if n == 0 {
            return Ok(v);
        }
        if buf[..n].iter().any(|b| *b != 0) {
            match v.last_mut() {
                Some((o, l)) if *o + *l as u64 == at && *l + n as u32 <= MOST => *l += n as u32,
                _ => v.push((at, n as u32)),
            }
        }
        at += n as u64;
    }
}

/// Puts a file sent as pieces back together (upload kinds "data-s" and
/// "pack-s"): each piece is its offset (u64) and length (u32), little
/// endian, then its bytes; a piece of length 0 ends it, its offset being
/// the file's whole length. What no piece names is zeros.
#[derive(Default)]
pub struct Pieces {
    head: Vec<u8>,
    left: u64,
    pub whole: Option<u64>,
}

impl Pieces {
    pub fn feed(&mut self, mut b: &[u8], f: &mut (impl std::io::Write + std::io::Seek)) -> std::io::Result<()> {
        while !b.is_empty() {
            if self.whole.is_some() {
                return Err(std::io::Error::other("more came after its end"));
            }
            if self.left > 0 {
                let n = (self.left as usize).min(b.len());
                f.write_all(&b[..n])?;
                self.left -= n as u64;
                b = &b[n..];
                continue;
            }
            let n = (12 - self.head.len()).min(b.len());
            self.head.extend_from_slice(&b[..n]);
            b = &b[n..];
            if self.head.len() == 12 {
                let at = u64::from_le_bytes(self.head[..8].try_into().unwrap_or_default());
                self.left = u32::from_le_bytes(self.head[8..].try_into().unwrap_or_default()) as u64;
                self.head.clear();
                if self.left == 0 {
                    self.whole = Some(at);
                } else {
                    f.seek(std::io::SeekFrom::Start(at))?;
                }
            }
        }
        Ok(())
    }
}

/// Upload one file; unfinished data goes without its empty parts (a device
/// with an older version does not know that way: it gets the whole file).
async fn upload_file(c: &reqwest::Client, to: &Computer, auth: &str, stage: &str, kind: &str, file: &std::path::Path, name: &str) -> Result<()> {
    if matches!(kind, "data" | "pack") {
        let len = std::fs::metadata(file)?.len();
        let pieces = data_pieces(file)?;
        let body: u64 = pieces.iter().map(|p| p.1 as u64 + 12).sum::<u64>() + 12;
        if body < len {
            match upload_pieces(c, to, auth, stage, kind, file, name, pieces, body, len).await {
                Err(e) if !e.to_string().contains("pair it again") => {}
                r => return r,
            }
        }
    }
    upload_whole(c, to, auth, stage, kind, file, name).await
}

#[allow(clippy::too_many_arguments)]
async fn upload_pieces(c: &reqwest::Client, to: &Computer, auth: &str, stage: &str, kind: &str, file: &std::path::Path, name: &str, pieces: Vec<(u64, u32)>, body: u64, len: u64) -> Result<()> {
    transfer_begin(stage, name, &to.name, true, body);
    let f = tokio::fs::File::open(file).await?;
    let key = stage.to_string();
    let stream = futures_util::stream::unfold((f, pieces.into_iter(), key, false), move |(mut f, mut it, key, ended)| async move {
        use tokio::io::{AsyncReadExt, AsyncSeekExt};
        if ended {
            return None;
        }
        let (at, n) = it.next().unwrap_or((len, 0));
        let mut buf = vec![0u8; 12 + n as usize];
        buf[..8].copy_from_slice(&at.to_le_bytes());
        buf[8..12].copy_from_slice(&n.to_le_bytes());
        if n > 0 {
            let r = match f.seek(std::io::SeekFrom::Start(at)).await {
                Ok(_) => f.read_exact(&mut buf[12..]).await.map(|_| ()),
                Err(e) => Err(e),
            };
            if let Err(e) = r {
                return Some((Err(e), (f, it, key, true)));
            }
        }
        transfer_add(&key, buf.len() as u64);
        Some((Ok::<Vec<u8>, std::io::Error>(buf), (f, it, key, n == 0)))
    });
    put_upload(c, to, auth, stage, &format!("{kind}-s"), name, body, len, reqwest::Body::wrap_stream(stream)).await
}

/// Upload one file to `/api/upload/{stage}/{kind}`; checks that all of it
/// arrived.
async fn upload_whole(c: &reqwest::Client, to: &Computer, auth: &str, stage: &str, kind: &str, file: &std::path::Path, name: &str) -> Result<()> {
    let len = std::fs::metadata(file)?.len();
    // The big parts show a progress bar on both devices.
    let tracked = matches!(kind, "file" | "data" | "pack");
    if tracked {
        transfer_begin(stage, name, &to.name, true, len);
    }
    let key = tracked.then(|| stage.to_string());
    let f = tokio::fs::File::open(file).await?;
    let stream = futures_util::stream::unfold((f, key), |(mut f, key)| async move {
        use tokio::io::AsyncReadExt;
        let mut buf = vec![0u8; 256 * 1024];
        match f.read(&mut buf).await {
            Ok(0) => None,
            Ok(n) => {
                buf.truncate(n);
                if let Some(k) = &key {
                    transfer_add(k, n as u64);
                }
                Some((Ok::<Vec<u8>, std::io::Error>(buf), (f, key)))
            }
            Err(e) => Some((Err(e), (f, key))),
        }
    });
    put_upload(c, to, auth, stage, kind, name, len, len, reqwest::Body::wrap_stream(stream)).await
}

/// `body` bytes that make a file of `len` bytes there.
#[allow(clippy::too_many_arguments)]
async fn put_upload(c: &reqwest::Client, to: &Computer, auth: &str, stage: &str, kind: &str, name: &str, body: u64, len: u64, stream: reqwest::Body) -> Result<()> {
    let r = c
        .put(format!("{}/api/upload/{stage}/{kind}", to.address))
        .header("Authorization", auth)
        .header("Content-Length", body)
        .header("X-DC-Name", crate::remote::percent_encode(name))
        .header("X-DC-From", crate::remote::percent_encode(&this_computer()))
        .body(stream)
        .send()
        .await
        .with_context(|| format!("could not reach {}", to.name))?;
    let status = r.status();
    let v: serde_json::Value = r.json().await.unwrap_or_default();
    if status.as_u16() == 401 {
        note_link(&to.token, Link::Forgotten);
        return Err(anyhow!(pair_again_text(&to.name)));
    }
    if !status.is_success() || v["bytes"].as_u64() != Some(len) {
        return Err(anyhow!("its {kind} did not arrive whole ({})", v["error"].as_str().unwrap_or("size differs")));
    }
    Ok(())
}

/// A finished file, uploaded whole, then its row (`file: true`).
fn send_file(item: &DownloadItem, to: &Computer) -> Result<()> {
    let to = &reach_to_send(to)?;
    let path = item.dest_path();
    let stage: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
    let r = block(async {
        let c = client()?;
        let auth = format!("Bearer {}", to.token);
        upload_file(&c, to, &auth, &stage, "file", &path, &item.filename).await?;
        let r = c
            .post(format!("{}/api/take", to.address))
            .header("Authorization", &auth)
            .json(&serde_json::json!({
                "url": item.url,
                "filename": path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| item.filename.clone()),
                "referer": item.referer,
                "page_url": item.page_url,
                "stage": stage,
                "file": true,
                "from": this_computer(),
            }))
            .send()
            .await
            .with_context(|| format!("could not reach {}", to.name))?;
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if status.as_u16() == 401 {
            note_link(&to.token, Link::Forgotten);
            return Err(anyhow!(pair_again_text(&to.name)));
        }
        if !status.is_success() {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("refused")));
        }
        Ok(())
    });
    transfer_end(&stage, &r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default());
    r
}

fn send_parts(
    item: &DownloadItem,
    to: &Computer,
    partial: Option<&(std::path::PathBuf, std::path::PathBuf)>,
    packed: Option<&(std::path::PathBuf, u64)>,
    old_stem: &str,
) -> Result<bool> {
    let to = &reach_to_send(to)?;
    let carried = partial.is_some() || packed.is_some();
    // A torrent from a .torrent file on this computer: the file goes along.
    let torrent_file = local_torrent_file(&item.url);
    let stage: String = (0..16).map(|_| format!("{:02x}", rand::random::<u8>())).collect();
    let r = block(async {
        let c = client()?;
        let auth = format!("Bearer {}", to.token);
        // Its data first (held there until the row comes), then the row.
        if let Some((data, journal)) = partial {
            upload_file(&c, to, &auth, &stage, "data", data, &item.filename).await?;
            upload_file(&c, to, &auth, &stage, "journal", journal, &item.filename).await?;
        }
        if let Some((tar, _)) = packed {
            upload_file(&c, to, &auth, &stage, "pack", tar, &item.filename).await?;
        }
        if let Some(t) = &torrent_file {
            upload_file(&c, to, &auth, &stage, "torrent", t, &item.filename).await?;
        }
        let r = c
            .post(format!("{}/api/take", to.address))
            .header("Authorization", &auth)
            .json(&serde_json::json!({
                "url": item.url,
                "filename": item.filename,
                "referer": item.referer,
                "page_url": item.page_url,
                "cookie": item.cookie,
                "extra_headers": item.extra_headers,
                "quality_pref": item.quality_pref,
                "pair_url": item.pair_url,
                "pair_mime": item.pair_mime,
                "duration_secs": item.duration_secs,
                "expects_audio": item.expects_audio,
                "description": item.description,
                "total": item.total_bytes,
                "downloaded": if carried { item.downloaded_bytes } else { 0 },
                "stage": if carried || torrent_file.is_some() { stage.as_str() } else { "" },
                "torrent_file": torrent_file.is_some(),
                "pack": packed.is_some(),
                "stem": old_stem,
                "from": this_computer(),
            }))
            .send()
            .await
            .with_context(|| format!("could not reach {}", to.name))?;
        let status = r.status();
        let v: serde_json::Value = r.json().await.unwrap_or_default();
        if status.as_u16() == 401 {
            note_link(&to.token, Link::Forgotten);
            return Err(anyhow!(pair_again_text(&to.name)));
        }
        if !status.is_success() {
            return Err(anyhow!("{}", v["error"].as_str().unwrap_or("refused")));
        }
        if carried && v["resumed"].as_bool() != Some(true) {
            return Err(anyhow!("{} took the link but could not use what was downloaded so far", to.name));
        }
        Ok(carried)
    });
    transfer_end(&stage, &r.as_ref().err().map(|e| format!("{e:#}")).unwrap_or_default());
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_with_a_new_address_is_found_by_its_key() {
        let to = Computer { name: "PC".into(), address: "http://10.0.0.5:8765".into(), token: "t".repeat(64) };
        let near = || vec![("PC".to_string(), "http://10.0.0.8:8765".to_string()), ("PC".to_string(), "http://10.0.0.9:8765".to_string())];
        // It moved to .9; .8 has the same name but not our key.
        let saved = std::cell::RefCell::new(String::new());
        let at = |a: &str| if a.contains("0.9:") { There::Ours } else if a.contains("0.8:") { There::Stranger } else { There::Nobody };
        let (now, link) = look_among(&to, near, |a, _| at(a), |_, a| *saved.borrow_mut() = a.to_string());
        assert_eq!((now.address.as_str(), saved.borrow().as_str(), link), ("http://10.0.0.9:8765", "http://10.0.0.9:8765", Link::Connected));
        assert_eq!(now.token, to.token);
        // Still where it was: nothing is looked for.
        assert_eq!(look_among(&to, || unreachable!(), |_, _| There::Ours, |_, _| unreachable!()), (to.clone(), Link::Connected));
        // Not on this network: the pairing stays as it is.
        assert_eq!(look_among(&to, near, |_, _| There::Nobody, |_, _| unreachable!()), (to.clone(), Link::Away));
    }

    #[test]
    fn a_device_that_forgot_this_one_is_told_from_one_that_is_away() {
        let to = Computer { name: "PC".into(), address: "http://10.0.0.5:8765".into(), token: "t".repeat(64) };
        let state = |find: Vec<(String, String)>, stranger_at: &'static str| look_among(&to, || find, |a, _| if a.contains(stranger_at) { There::Stranger } else { There::Nobody }, |_, _| unreachable!()).1;
        assert_eq!(state(Vec::new(), "0.5:"), Link::Forgotten);
        // It has a new address and forgot this one.
        assert_eq!(state(vec![("PC".into(), "http://10.0.0.8:8765".into())], "0.8:"), Link::Forgotten);
        // Another computer that was never paired says nothing about ours.
        assert_eq!(state(vec![("Laptop".into(), "http://10.0.0.8:8765".into())], "0.8:"), Link::Away);
    }

    #[test]
    fn pairing_again_takes_the_old_ones_place() {
        let c = |n: &str, a: &str, t: &str| Computer { name: n.into(), address: a.into(), token: t.into() };
        // Renamed here, and at another address now: the button said which.
        let mut v = vec![c("Office", "http://a:1", "old"), c("Laptop", "http://b:1", "x")];
        renew(&mut v, c("DESKTOP-1", "http://c:1", "new"), Some("old"), |_| false);
        assert_eq!(v, vec![c("Laptop", "http://b:1", "x"), c("Office", "http://c:1", "new")]);
        // Paired from the list: a forgotten one of the same name goes, a
        // working one of the same name stays.
        let mut v = vec![c("PC", "http://a:1", "dead"), c("PC", "http://b:1", "alive")];
        renew(&mut v, c("PC", "http://c:1", "new"), None, |x| x.token == "dead");
        assert_eq!(v, vec![c("PC", "http://b:1", "alive"), c("PC", "http://c:1", "new")]);
    }

    #[test]
    fn a_damaged_pairing_file_comes_from_its_copy() {
        let dir = std::env::temp_dir().join(format!("dc-kept-{}", std::process::id()));
        let p = dir.join("computers.json");
        let v = vec![Computer { name: "PC".into(), address: "http://a:1".into(), token: "t".into() }];
        crate::model::write_kept(&p, &v);
        std::fs::write(&p, "[{ \"name\": ").unwrap();
        assert_eq!(crate::model::read_kept::<Vec<Computer>>(&p).unwrap(), v);
        std::fs::remove_file(&p).unwrap();
        assert_eq!(crate::model::read_kept::<Vec<Computer>>(&p).unwrap(), v);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn addresses_are_completed() {
        assert_eq!(normalize("192.168.1.20"), "http://192.168.1.20:8765");
        assert_eq!(normalize("pc:9000/"), "http://pc:9000");
        assert_eq!(normalize("https://pc:8765/x"), "https://pc:8765");
    }

    /// A stream's pieces and yt-dlp's part files travel in one tar and land
    /// beside the other computer's file, renamed when its name differs.
    #[test]
    fn packed_pieces_land_beside_the_new_name() {
        let here = std::env::temp_dir().join(format!("dc-pack-src-{}", std::process::id()));
        let there = std::env::temp_dir().join(format!("dc-pack-dst-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&here);
        let _ = std::fs::remove_dir_all(&there);
        std::fs::create_dir_all(here.join("Movie.parts")).unwrap();
        std::fs::create_dir_all(here.join(".download_craft_parts")).unwrap();
        std::fs::write(here.join("Movie.parts").join("00001.seg"), b"seg one").unwrap();
        std::fs::write(here.join(".download_craft_parts").join("Movie.f137.mp4.part"), b"video so far").unwrap();
        std::fs::write(here.join("Other.mp4.part"), b"not ours").unwrap();
        let dest = here.join("Movie.mp4");
        let paths = crate::engine::work_paths(&dest);
        assert_eq!(paths.len(), 2, "{paths:?}");
        let tar = here.join("pack.tar");
        write_pack(&here, &paths, &tar).unwrap();
        let n = unpack(&tar, &there.join("Movie (1).mp4"), "Movie").unwrap();
        assert_eq!(n, 2);
        assert_eq!(std::fs::read(there.join("Movie (1).parts").join("00001.seg")).unwrap(), b"seg one");
        assert_eq!(std::fs::read(there.join(".download_craft_parts").join("Movie (1).f137.mp4.part")).unwrap(), b"video so far");
        assert!(!there.join("Other.mp4.part").exists());
        let _ = std::fs::remove_dir_all(&here);
        let _ = std::fs::remove_dir_all(&there);
    }

    /// "Continue on the PC": only what was downloaded travels, and the
    /// engine there knows the data as its own file's.
    #[test]
    fn a_sent_video_continues_and_its_empty_parts_stay_home() {
        let root = std::env::temp_dir().join(format!("dc-send-cont-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (here, there) = (root.join("phone"), root.join("pc"));
        std::fs::create_dir_all(here.join("Clip.dcwork")).unwrap();
        std::fs::create_dir_all(&there).unwrap();
        let total = 40 * 1024 * 1024u64;
        let data = here.join("Clip.dcwork").join("v.dcdata");
        let mut bytes = vec![0u8; total as usize];
        bytes[..3_000_000].fill(7);
        bytes[30_000_000..31_000_000].fill(9);
        std::fs::write(&data, &bytes).unwrap();
        std::fs::write(
            here.join("Clip.dcwork").join("v.dcjournal"),
            format!(r#"{{"v":1,"key":"/storage/emulated/0/Clip.dcwork/v","total":{total},"etag":null,"last_modified":null,"remaining":[[3000000,30000000],[31000000,{total}]]}}"#),
        )
        .unwrap();
        let tar = here.join("p.tar");
        write_pack(&here, &crate::engine::work_paths(&here.join("Clip.mp4")), &tar).unwrap();
        let whole = std::fs::read(&tar).unwrap();
        let pieces = data_pieces(&tar).unwrap();
        let sent: u64 = pieces.iter().map(|p| p.1 as u64).sum();
        assert!(sent < 5 * 1024 * 1024, "sent {sent}");
        // The wire, fed in odd chunks.
        let mut wire = Vec::new();
        for (at, n) in pieces.iter().copied().chain([(whole.len() as u64, 0)]) {
            wire.extend_from_slice(&at.to_le_bytes());
            wire.extend_from_slice(&n.to_le_bytes());
            wire.extend_from_slice(&whole[at as usize..at as usize + n as usize]);
        }
        let got = there.join("p.tar");
        let mut f = std::fs::File::create(&got).unwrap();
        let mut p = Pieces::default();
        for c in wire.chunks(7919) {
            p.feed(c, &mut f).unwrap();
        }
        f.set_len(p.whole.unwrap()).unwrap();
        drop(f);
        assert!(std::fs::read(&got).unwrap() == whole);
        unpack(&got, &there.join("Clip (1).mp4"), "Clip").unwrap();
        let v = there.join("Clip (1).dcwork").join("v");
        let j: serde_json::Value = serde_json::from_slice(&std::fs::read(downloadcraft_engine::journal_path(&v)).unwrap()).unwrap();
        assert_eq!(j["key"].as_str().unwrap(), v.to_string_lossy());
        assert!(std::fs::read(downloadcraft_engine::data_path(&v)).unwrap() == bytes);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_pack_cannot_write_outside_the_folder() {
        let dir = std::env::temp_dir().join(format!("dc-pack-evil-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let tar_path = dir.join("evil.tar");
        {
            let mut b = tar::Builder::new(std::fs::File::create(&tar_path).unwrap());
            let mut h = tar::Header::new_gnu();
            let data = b"x";
            h.set_size(1);
            h.set_entry_type(tar::EntryType::Regular);
            // Written by hand: the tar crate refuses ".." in set_path.
            h.as_old_mut().name[..12].copy_from_slice(b"../escape.tx");
            h.set_cksum();
            b.append(&h, &data[..]).unwrap();
            b.finish().unwrap();
        }
        assert!(unpack(&tar_path, &dir.join("in").join("Movie.mp4"), "Movie").is_err());
        assert!(!dir.join("escape.tx").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
