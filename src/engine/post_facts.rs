//! What a pasted post (Facebook, Instagram, TikTok, X, Reddit) is, before it
//! is downloaded: its title, its qualities and the size of the chosen one.
//! Read as the download itself reads it: the app's own readers, else yt-dlp.

use super::*;

/// A post's address whose video the app can name before the download.
pub fn is_post_link(url: &str) -> bool {
    crate::social::site_of(url).is_some() || social_video_page(url)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PostFacts {
    pub title: String,
    /// The qualities (the picture's shorter side), best first.
    pub sides: Vec<u64>,
    pub size: Option<u64>,
    /// Its picture's address ("" when none is named).
    pub thumb: String,
    /// Pictures alone (with a song they become a video).
    pub photo: bool,
}

impl PostFacts {
    /// The title as a file name for this quality choice; "" without a title.
    pub fn file_name(&self, quality_pref: &str) -> String {
        if self.title.trim().is_empty() {
            return String::new();
        }
        let ext = match split_part(quality_pref).0.trim().to_ascii_lowercase().as_str() {
            "mp3" | "audio" => "mp3",
            "m4a" | "audio-m4a" => "m4a",
            "aac" | "audio-aac" => "aac",
            _ if self.photo => "jpg",
            _ => "mp4",
        };
        let name = title_filename(&self.title, None);
        if name.to_ascii_lowercase().ends_with(&format!(".{ext}")) { name } else { format!("{name}.{ext}") }
    }
}

/// Read the post. `early` hears the title and qualities as soon as they are
/// known; the size takes one more question to the video's server.
pub async fn post_facts(client: &reqwest::Client, opts: &EngineOpts, url: &str, early: impl Fn(&PostFacts)) -> Option<PostFacts> {
    let wait = std::time::Duration::from_secs(30);
    let sound = wants_audio_only(&opts.quality_pref);
    let own = crate::social::site_of(url).is_some() && crate::social::allowed("");
    if own {
        let pref = if sound { "" } else { &opts.quality_pref };
        if let Ok(Ok(found)) = tokio::time::timeout(wait, crate::social::read(url, pref, &opts.cookie)).await {
            let mut f = PostFacts { title: found.title.clone(), sides: found.heights.iter().map(|h| *h as u64).collect(), size: found.size.filter(|_| !sound), thumb: found.thumb.clone(), photo: !found.photos.is_empty() && found.song.is_none() };
            early(&f);
            // The sound alone is made from the video: no size to name yet.
            // Nor of a picture and its song: the video is made here.
            if !sound && f.size.is_none() && found.song.is_none() {
                let mut o = opts.clone();
                o.referer = found.referer.clone();
                o.cookie = found.cookie.clone();
                let links: Vec<&str> = [Some(&found.video), found.audio.as_ref()].into_iter().flatten().chain(&found.photos).filter(|l| !l.is_empty()).map(String::as_str).collect();
                f.size = whole_size(client, &o, &links).await;
            }
            return Some(f);
        }
    }
    let exe = ensure_ytdlp(client).await.ok()?;
    let jar = write_cookie_jar(&opts.cookie, &cookie_domain(url)).await.ok()?;
    let source_ip = crate::netlock::bind_ip().ok()?;
    let format = if sound { "ba[ext=m4a]/ba/b".to_string() } else { post_format(url, &opts.quality_pref, ytdlp_format_with(&opts.quality_pref, true)) };
    let mut cmd = ytdlp_ask(&exe, url, &format, opts, jar.as_ref().map(|j| j.0.as_path()), source_ip);
    let out = tokio::time::timeout(std::time::Duration::from_secs(60), cmd.output()).await.ok()?.ok()?;
    // A post of several videos answers with a line for each: the first.
    let text = String::from_utf8_lossy(&out.stdout);
    let info: serde_json::Value = serde_json::from_str(text.lines().next()?).ok()?;
    let (mut f, links) = facts_of(&info);
    early(&f);
    if f.size.is_none() && !links.is_empty() {
        let mut o = opts.clone();
        if let Some(ua) = info.pointer("/http_headers/User-Agent").and_then(|v| v.as_str()) {
            o.user_agent = ua.to_string();
        }
        f.size = whole_size(client, &o, &links.iter().map(String::as_str).collect::<Vec<_>>()).await;
    }
    Some(f)
}

/// X's own MP4 first: one file with sound, as good as its stream of pieces,
/// with a size known beforehand and every connection to fetch it.
pub(crate) fn post_format(url: &str, pref: &str, format: String) -> String {
    if crate::social::site_of(url) != Some(crate::social::Site::X) {
        return format;
    }
    let cap = quality_cap(pref).map(|h| format!("[height<={h}]")).unwrap_or_default();
    format!("b[protocol=https][ext=mp4]{cap}/{format}")
}

/// The files' sizes together; none when one of them does not say.
async fn whole_size(client: &reqwest::Client, opts: &EngineOpts, links: &[&str]) -> Option<u64> {
    let mut sum = 0;
    for l in links {
        let p = tokio::time::timeout(std::time::Duration::from_secs(15), probe(client, opts, l)).await.ok()?;
        // A few bytes are an error's text, not a video.
        sum += p.0.filter(|s| *s > 4096)?;
    }
    (sum > 0).then_some(sum)
}

/// yt-dlp's answer: the facts, and the links of the picked files.
pub(crate) fn facts_of(info: &serde_json::Value) -> (PostFacts, Vec<String>) {
    let word = |k: &str| info.get(k).and_then(|v| v.as_str()).unwrap_or("").trim().to_string();
    // "Video by someone" is Instagram's title for everything: the post's own
    // first line says more.
    let mut title = word("title");
    if title.is_empty() || title.starts_with("Video by ") {
        let line = crate::social::post_title(&word("description"), "", "");
        if !line.is_empty() {
            title = line;
        }
    }
    let num = |f: &serde_json::Value, k: &str| f.get(k).and_then(|v| v.as_f64()).filter(|n| *n > 0.0).map(|n| n as u64);
    let mut sides: Vec<u64> = info
        .get("formats")
        .and_then(|f| f.as_array())
        .into_iter()
        .flatten()
        .filter(|f| f.get("vcodec").and_then(|v| v.as_str()) != Some("none"))
        .filter_map(|f| Some(num(f, "height")?.min(num(f, "width").unwrap_or(u64::MAX))))
        .collect();
    sides.sort_by(|a, b| b.cmp(a));
    sides.dedup();
    let picked: Vec<&serde_json::Value> = match info.get("requested_formats").and_then(|v| v.as_array()) {
        Some(l) if !l.is_empty() => l.iter().collect(),
        _ => vec![info],
    };
    let sizes: Vec<u64> = picked.iter().filter_map(|f| num(f, "filesize")).collect();
    let size = (sizes.len() == picked.len()).then(|| sizes.iter().sum());
    let links: Vec<String> = picked
        .iter()
        .filter(|f| f.get("protocol").and_then(|p| p.as_str()).is_some_and(|p| p == "https" || p == "http"))
        .filter_map(|f| f.get("url")?.as_str().map(str::to_string))
        .collect();
    let links = if links.len() == picked.len() { links } else { Vec::new() };
    let thumb = Some(word("thumbnail")).filter(|t| t.starts_with("http")).unwrap_or_default();
    (PostFacts { title, sides, size, thumb, photo: false }, links)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_posts_facts_are_read_from_ytdlp() {
        let v = serde_json::json!({
            "thumbnail": "https://a/p.jpg", "title": "Video by someone", "description": "A walk in the rain\n#rain",
            "formats": [
                {"vcodec": "none", "height": null},
                {"vcodec": "avc1", "width": 720, "height": 1280},
                {"vcodec": "vp9", "width": 1080, "height": 1920},
                {"vcodec": "vp9", "width": 1080, "height": 1920}
            ],
            "requested_formats": [
                {"filesize": 1000, "protocol": "https", "url": "https://a/v"},
                {"filesize": 50, "protocol": "https", "url": "https://a/s"}
            ]
        });
        let (f, links) = facts_of(&v);
        assert_eq!(f, PostFacts { title: "A walk in the rain".into(), sides: vec![1080, 720], size: Some(1050), thumb: "https://a/p.jpg".into(), photo: false });
        assert_eq!(links.len(), 2);
        assert_eq!(f.file_name(""), "A walk in the rain.mp4");
        assert_eq!(f.file_name("mp3"), "A walk in the rain.mp3");
        let photo = PostFacts { title: "A cat".into(), photo: true, ..Default::default() };
        assert_eq!((photo.file_name("").as_str(), photo.file_name("m4a").as_str()), ("A cat.jpg", "A cat.m4a"));
        assert_eq!(PostFacts::default().file_name(""), "");
        let long = PostFacts { title: format!("{} games begin. Let the story commence and go on for long", "word ".repeat(16).trim()), ..Default::default() };
        assert!(long.file_name("").contains("games begin. Let the") && long.file_name("").ends_with(".mp4"), "{}", long.file_name(""));
        // One size missing: no half total.
        let (f, _) = facts_of(&serde_json::json!({"title": "x", "requested_formats": [{"filesize": 5}, {}]}));
        assert_eq!(f.size, None);
    }

    #[test]
    fn posts_are_known_by_their_links() {
        for u in ["https://www.facebook.com/reel/1234567890", "https://www.facebook.com/share/r/abcDEF/", "https://www.instagram.com/reel/C9xYz_AbC12/", "https://vm.tiktok.com/ZMabc/", "https://x.com/a/status/1790000000000000000"] {
            assert!(is_post_link(u), "{u}");
        }
        for u in ["https://example.com/a.zip", "https://www.facebook.com/", "https://www.youtube.com/watch?v=abcdefghijk"] {
            assert!(!is_post_link(u), "{u}");
        }
    }

    /// Live: `DC_LINKS="<link> <link>" cargo test --release live_post_facts -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_post_facts() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let opts = EngineOpts { timeout_secs: 30, user_agent: BROWSER_USER_AGENT.into(), ..Default::default() };
        let client = opts.build_client().unwrap();
        for u in std::env::var("DC_LINKS").unwrap_or_default().split_whitespace() {
            let t = std::time::Instant::now();
            let f = rt.block_on(post_facts(&client, &opts, u, |f| println!("  {:.1}s {:?} {:?}", t.elapsed().as_secs_f32(), f.title, f.sides)));
            println!("{u}\n  {:.1}s {f:?}", t.elapsed().as_secs_f32());
        }
    }
}
