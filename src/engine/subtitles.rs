//! Subtitles saved next to a video ("Film.mp4" gets "Film.en.srt"), off
//! until Settings asks for them. The readers note the subtitle tracks they
//! see (`SharedState.subs`): YouTube's own list, a stream's `EXT-X-MEDIA`
//! lines or text sets, and the files a page's player loaded, which the
//! browser sends along. When the video is done the wanted languages are
//! fetched and written as `.srt`, which every player opens.
//! (Videos yt-dlp downloads get theirs from yt-dlp.)

use super::*;

/// The captured header the browser sends a player's subtitle files in:
/// `[["https://…/en.vtt", "English"], …]`. Never sent to a server.
pub const SENT_AS: &str = "x-dc-subtitles";
/// Most subtitle files saved with one video.
const MOST: usize = 12;

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Track {
    /// "en", "pt-BR"; empty when nobody said.
    pub lang: String,
    pub url: String,
    /// Made by a machine (YouTube's automatic captions).
    pub made: bool,
}

/// The languages asked for (`en.*,bn`), when subtitles are wanted at all.
pub(crate) fn wanted() -> Option<String> {
    if !crate::model::ui_pref_bool("subtitles", false) {
        return None;
    }
    let l: String = crate::model::ui_pref_str("subtitle_langs", "en.*").chars().filter(|c| c.is_ascii_alphanumeric() || ",.*-_".contains(*c)).collect();
    Some(if l.trim_matches(',').is_empty() { "en.*".into() } else { l })
}

/// The tracks to save: one for each language asked for, a person's before a
/// machine's, "en" before "en-GB". "all" takes every one people made. A
/// track nobody named is taken when it is the only one.
pub(crate) fn pick(tracks: &[Track], langs: &str) -> Vec<Track> {
    let mut out: Vec<Track> = Vec::new();
    let mut add = |t: &Track| {
        if out.len() < MOST && !out.iter().any(|o| o.url == t.url) {
            out.push(t.clone());
        }
    };
    let not: Vec<String> = langs.split(',').filter_map(|l| l.trim().strip_prefix('-')).map(str::to_lowercase).collect();
    for want in langs.split(',').map(|l| l.trim().to_lowercase()).filter(|l| !l.is_empty() && !l.starts_with('-')) {
        if want == "all" {
            tracks.iter().filter(|t| !t.made && !not.contains(&t.lang.to_lowercase())).for_each(&mut add);
            continue;
        }
        let base = want.trim_end_matches(".*").trim_end_matches('*').trim_end_matches('-').to_string();
        let open = want.ends_with('*');
        let fits = |t: &&Track| {
            let l = t.lang.to_lowercase().replace('_', "-");
            l == base || (open && l.starts_with(&format!("{base}-"))) || (!open && base.len() == 2 && l.starts_with(&format!("{base}-")))
        };
        let best = tracks.iter().filter(fits).min_by_key(|t| (t.made, t.lang.len()));
        if let Some(t) = best {
            add(t);
        }
    }
    if out.is_empty() && tracks.len() == 1 && tracks[0].lang.is_empty() {
        out.push(tracks[0].clone());
    }
    out
}

/// A language from what a player calls its track ("English", "en-US",
/// "movie_eng.vtt").
pub(crate) fn lang_of(label: &str, url: &str) -> String {
    const NAMES: &[(&str, &[&str])] = &[
        ("en", &["english", "eng"]), ("bn", &["bengali", "bangla", "ben", "বাংলা"]), ("hi", &["hindi", "hin", "हिन्दी"]), ("ar", &["arabic", "ara", "العربية"]),
        ("es", &["spanish", "spa", "español", "castellano"]), ("fr", &["french", "fre", "fra", "français"]), ("de", &["german", "ger", "deu", "deutsch"]),
        ("pt", &["portuguese", "por", "português"]), ("ru", &["russian", "rus", "русский"]), ("zh", &["chinese", "chi", "zho", "中文"]), ("ja", &["japanese", "jpn", "日本語"]),
        ("ko", &["korean", "kor", "한국어"]), ("it", &["italian", "ita", "italiano"]), ("tr", &["turkish", "tur", "türkçe"]), ("id", &["indonesian", "ind"]), ("ur", &["urdu", "urd"]),
        ("ta", &["tamil", "tam"]), ("te", &["telugu", "tel"]), ("pl", &["polish", "pol", "polski"]), ("nl", &["dutch", "nld", "dut", "nederlands"]), ("vi", &["vietnamese", "vie"]),
        ("fa", &["persian", "farsi", "per", "fas"]), ("th", &["thai", "tha"]), ("sv", &["swedish", "swe"]), ("ro", &["romanian", "ron", "rum"]), ("ms", &["malay", "msa", "may"]),
    ];
    let known = |w: &str| NAMES.iter().find(|(c, n)| *c == w || n.contains(&w)).map(|(c, _)| c.to_string());
    let l = label.trim().to_lowercase();
    // "en-US" as it is; "English (US)" by its first word.
    if let Some((a, b)) = l.split_once(['-', '_']) {
        if a.len() == 2 && (2..=4).contains(&b.len()) && b.chars().all(|c| c.is_ascii_alphanumeric()) && known(a).is_some() {
            return label.trim().replace('_', "-");
        }
    }
    for w in l.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()) {
        if let Some(c) = known(w) {
            return c;
        }
    }
    // The file's own name, from its end: "film.s01.eng.vtt".
    let file = url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").to_lowercase();
    file.split(|c: char| !c.is_alphanumeric()).rev().skip(1).filter(|w| w.len() >= 2).find_map(known).unwrap_or_default()
}

/// The tracks the browser sent along (`SENT_AS`).
pub(crate) fn sent(value: &str) -> Vec<Track> {
    let list: Vec<(String, String)> = serde_json::from_str(value).unwrap_or_default();
    list.into_iter()
        .filter(|(u, _)| u.starts_with("https://") || u.starts_with("http://"))
        .take(60)
        .map(|(url, label)| Track { lang: lang_of(&label, &url), url, made: false })
        .collect()
}

/// One attribute of a playlist line (`LANGUAGE="en"`).
fn line_attr(line: &str, name: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = line[from..].find(&format!("{name}=")) {
        let at = from + i;
        // Not the end of a longer name ("ASSOC-LANGUAGE").
        let whole = line[..at].chars().last().is_none_or(|c| c == ':' || c == ',' || c == ' ');
        let rest = &line[at + name.len() + 1..];
        if whole {
            return Some(match rest.strip_prefix('"') {
                Some(q) => q.split('"').next().unwrap_or("").to_string(),
                None => rest.split(',').next().unwrap_or("").trim().to_string(),
            });
        }
        from = at + name.len();
    }
    None
}

/// The subtitle tracks a master playlist lists.
pub(crate) fn in_master(text: &str, base: &str) -> Vec<Track> {
    text.lines()
        .filter(|l| l.starts_with("#EXT-X-MEDIA") && line_attr(l, "TYPE").as_deref() == Some("SUBTITLES"))
        .filter(|l| line_attr(l, "FORCED").as_deref() != Some("YES"))
        .filter_map(|l| {
            let url = hls_abs(base, &line_attr(l, "URI")?);
            let lang = line_attr(l, "LANGUAGE").filter(|v| !v.is_empty());
            let lang = match lang {
                // "eng" is written "en" everywhere else.
                Some(v) if v.len() == 3 => Some(lang_of(&v, "")).filter(|c| !c.is_empty()).unwrap_or(v),
                Some(v) => v,
                None => lang_of(&line_attr(l, "NAME").unwrap_or_default(), &url),
            };
            Some(Track { lang, url, made: false })
        })
        .collect()
}

/// The subtitle files a DASH manifest lists (one file per language).
pub(crate) fn in_mpd(xml: &str, mpd_url: &str) -> Vec<Track> {
    let mut out = Vec::new();
    let base = xml_child(&xml[..xml.find("<Period").unwrap_or(0)], "BaseURL").map_or(mpd_url.to_string(), |b| hls_abs(mpd_url, &b));
    for set in xml.split("<AdaptationSet").skip(1) {
        let set = set.split("</AdaptationSet>").next().unwrap_or(set);
        let head = set.split('>').next().unwrap_or("");
        let text = ["text/vtt", "application/ttml+xml"].iter().any(|m| set.contains(m));
        if !text || set.contains("<SegmentTemplate") {
            continue;
        }
        if let Some(b) = xml_child(set, "BaseURL") {
            out.push(Track { lang: xml_attr(head, "lang").unwrap_or_default(), url: hls_abs(&base, &b), made: false });
        }
    }
    out
}

/// YouTube's caption list in the player's answer.
pub(crate) fn in_youtube(player: &serde_json::Value) -> Vec<Track> {
    player
        .pointer("/captions/playerCaptionsTracklistRenderer/captionTracks")
        .and_then(|v| v.as_array())
        .into_iter()
        .flatten()
        .filter_map(|t| {
            let url = t.get("baseUrl")?.as_str()?;
            let url = if url.starts_with('/') { format!("https://www.youtube.com{url}") } else { url.to_string() };
            Some(Track {
                lang: t.get("languageCode")?.as_str()?.to_string(),
                url: format!("{url}{}fmt=json3", if url.contains('?') { "&" } else { "?" }),
                made: t.get("kind").and_then(|k| k.as_str()) == Some("asr"),
            })
        })
        .collect()
}

type Cue = (u64, u64, String);

/// "01:02:03.450", "02:03,450", "12.5s" -> milliseconds.
fn clock(s: &str) -> Option<u64> {
    let s = s.trim().trim_end_matches('s').replace(',', ".");
    let mut ms = 0f64;
    for part in s.split(':') {
        ms = ms * 60.0 + part.trim().parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0)?;
    }
    Some((ms * 1000.0).round() as u64)
}

fn clean(text: &str) -> String {
    let mut out = String::new();
    let mut tag = false;
    let text = text.replace("<br/>", "\n").replace("<br />", "\n").replace("<br>", "\n");
    for c in text.chars() {
        match c {
            '<' => tag = true,
            '>' if tag => tag = false,
            _ if !tag => out.push(c),
            _ => {}
        }
    }
    let out = out.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">").replace("&nbsp;", " ").replace("&#39;", "'").replace("&quot;", "\"").replace("&lrm;", "").replace("&rlm;", "").replace('\u{200b}', "");
    out.lines().map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("\n")
}

/// WebVTT and SubRip cues. `first`: the MPEG clock of the stream's first
/// piece, for pieces that each count from 0 on their own.
fn vtt_cues(text: &str, first: &mut Option<i64>) -> Vec<Cue> {
    let mut shift = 0i64;
    if let Some(map) = text.lines().find_map(|l| l.strip_prefix("X-TIMESTAMP-MAP=")) {
        let part = |k: &str| map.split(',').find_map(|p| p.trim().strip_prefix(k).map(str::to_string));
        if let (Some(at), Some(local)) = (part("MPEGTS:").and_then(|v| v.trim().parse::<i64>().ok()), part("LOCAL:").and_then(|v| clock(&v))) {
            let zero = *first.get_or_insert(at);
            shift = (at - zero) / 90 - if at == zero { 0 } else { local as i64 };
        }
    }
    let mut out = Vec::new();
    let mut lines = text.lines().peekable();
    while let Some(l) = lines.next() {
        let Some((a, b)) = l.split_once("-->") else { continue };
        let b = b.split_whitespace().next().unwrap_or("");
        let (Some(a), Some(b)) = (clock(a), clock(b)) else { continue };
        let mut body = String::new();
        while let Some(t) = lines.peek().filter(|t| !t.trim().is_empty()) {
            body.push_str(t);
            body.push('\n');
            lines.next();
        }
        let moved = |v: u64| (v as i64 + shift).max(0) as u64;
        out.push((moved(a), moved(b), clean(&body)));
    }
    out
}

fn json3_cues(v: &serde_json::Value) -> Vec<Cue> {
    let mut out: Vec<Cue> = Vec::new();
    for e in v.get("events").and_then(|e| e.as_array()).into_iter().flatten() {
        // "aAppend" only starts a new line of the rolling display.
        if e.get("aAppend").is_some() {
            continue;
        }
        let words: String = e.get("segs").and_then(|s| s.as_array()).into_iter().flatten().filter_map(|s| s.get("utf8").and_then(|t| t.as_str())).collect();
        let at = e.get("tStartMs").and_then(|t| t.as_u64()).unwrap_or(0);
        let text = clean(&words.replace('<', "&lt;"));
        out.push((at, at + e.get("dDurationMs").and_then(|t| t.as_u64()).unwrap_or(2000), text));
    }
    out
}

fn ttml_cues(xml: &str) -> Vec<Cue> {
    let mut out = Vec::new();
    for p in xml.split("<p ").skip(1) {
        let Some((head, rest)) = p.split_once('>') else { continue };
        let head = format!(" {head}");
        let at = |k: &str| xml_attr(&head, k).and_then(|v| clock(&v));
        if let (Some(a), Some(b)) = (at("begin"), at("end")) {
            out.push((a, b, clean(rest.split("</p>").next().unwrap_or(""))));
        }
    }
    out
}

fn cues_of(text: &str, first: &mut Option<i64>) -> Vec<Cue> {
    let t = text.trim_start_matches('\u{feff}').trim_start();
    if t.starts_with('{') {
        serde_json::from_str(t).map(|v| json3_cues(&v)).unwrap_or_default()
    } else if t.starts_with('<') {
        ttml_cues(t)
    } else {
        vtt_cues(&t.replace("\r\n", "\n"), first)
    }
}

/// The cues as a `.srt` file; `None` when there is no text in them. A cue
/// never runs into the next one, and pieces that repeat a cue give it once.
fn srt(mut cues: Vec<Cue>) -> Option<String> {
    cues.retain(|(a, b, t)| b > a && !t.is_empty());
    cues.sort_by_key(|c| c.0);
    cues.dedup_by(|b, a| a.2 == b.2 && b.0 <= a.1 + 50 && {
        a.1 = a.1.max(b.1);
        true
    });
    for i in 1..cues.len() {
        if cues[i - 1].1 > cues[i].0 && cues[i].0 > cues[i - 1].0 {
            cues[i - 1].1 = cues[i].0;
        }
    }
    let at = |ms: u64| format!("{:02}:{:02}:{:02},{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000);
    let mut out = String::new();
    for (i, (a, b, t)) in cues.iter().enumerate() {
        out.push_str(&format!("{}\n{} --> {}\n{t}\n\n", i + 1, at(*a), at(*b)));
    }
    (!out.is_empty()).then_some(out)
}

async fn text_at(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> Result<String> {
    let r = opts.get(client, url).timeout(std::time::Duration::from_secs(20)).send().await?.error_for_status()?;
    if r.content_length().is_some_and(|n| n > 20 << 20) {
        return Err(anyhow!("too long for subtitles"));
    }
    Ok(plain_text(r).await?)
}

/// One track as `.srt` text: a file, or a stream's list of pieces.
async fn fetch(client: &reqwest::Client, opts: &EngineOpts, url: &str) -> Result<String> {
    use futures_util::StreamExt;
    let text = text_at(client, opts, url).await?;
    let mut first = None;
    let mut cues = Vec::new();
    if text.trim_start().starts_with("#EXTM3U") {
        let mut pieces: Vec<String> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(|l| hls_abs(url, l)).collect();
        // The whole file cut by byte ranges is one address again and again.
        pieces.dedup();
        pieces.truncate(5000);
        let got: Vec<Result<String>> = futures_util::stream::iter(pieces.into_iter().map(|u| async move { text_at(client, opts, &u).await })).buffered(8).collect().await;
        for piece in got {
            cues.extend(cues_of(&piece?, &mut first));
        }
    } else {
        cues = cues_of(&text, &mut first);
    }
    srt(cues).ok_or_else(|| anyhow!("the server sent no subtitle text"))
}

/// "Film.mp4" + "en" -> "Film.en.srt".
fn path_for(video: &std::path::Path, lang: &str) -> PathBuf {
    let lang: String = lang.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let stem = video.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| "subtitles".into());
    video.with_file_name(if lang.is_empty() { format!("{stem}.srt") } else { format!("{stem}.{lang}.srt") })
}

/// The video is on disk: its subtitles go beside it. Never fails the
/// download; what happened is in its log.
pub(crate) async fn save_beside(url: &str, dest: &std::path::Path, opts: &EngineOpts, shared: &SharedState) {
    let Some(langs) = wanted() else { return };
    // A part cut out of a video: the times would not fit.
    if split_part(&opts.quality_pref).1.is_some() || opts.part.is_some() {
        return;
    }
    let named = mutex_guard(&shared.resolved_name).clone();
    let video = named.map_or_else(|| dest.to_path_buf(), |n| dest.with_file_name(n));
    let ext = video.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "mp4" | "mkv" | "webm" | "mov" | "m4v" | "ts") || !video.is_file() {
        return;
    }
    let mut tracks = mutex_guard(&shared.subs).clone();
    tracks.extend(opts.captured_headers.subs.iter().cloned());
    let take = pick(&tracks, &langs);
    let log = &opts.log_key;
    if take.is_empty() {
        if !tracks.is_empty() {
            let have: Vec<&str> = tracks.iter().map(|t| if t.lang.is_empty() { "?" } else { t.lang.as_str() }).collect();
            job_log(log, format!("subtitles: none in {langs} (there are: {})", have.join(", ")));
        }
        return;
    }
    let Ok(client) = opts.build_client() else { return };
    shared.set_phase("Getting subtitles");
    let mut refused = Vec::new();
    for t in &take {
        let to = path_for(&video, &t.lang);
        // yt-dlp brought it already.
        if to.exists() || to.with_extension("vtt").exists() {
            continue;
        }
        let got = tokio::time::timeout(std::time::Duration::from_secs(90), fetch(&client, opts, &t.url)).await.unwrap_or_else(|_| Err(anyhow!("no answer")));
        match got {
            Ok(text) => match std::fs::write(&to, text) {
                Ok(()) => job_log(log, format!("subtitles saved: {}", to.display())),
                Err(e) => job_log(log, format!("subtitles not saved: {e}")),
            },
            Err(e) => {
                job_log(log, format!("subtitles in {} not read: {e:#}", if t.lang.is_empty() { "?" } else { &t.lang }));
                refused.push(t.clone());
            }
        }
    }
    // YouTube gives its captions to some readers only: yt-dlp knows how.
    if !refused.is_empty() && is_youtube_page(url) {
        if let Err(e) = through_ytdlp(&client, url, &video, &refused, opts).await {
            job_log(log, format!("subtitles through yt-dlp: {e:#}"));
        }
    }
    shared.set_phase("");
}

async fn through_ytdlp(client: &reqwest::Client, url: &str, video: &std::path::Path, tracks: &[Track], opts: &EngineOpts) -> Result<()> {
    let exe = ensure_ytdlp(client).await?;
    let dir = video.with_file_name(format!("{}.dcwork-subs", video.file_stem().unwrap_or_default().to_string_lossy()));
    std::fs::create_dir_all(&dir)?;
    let mut cmd = tokio::process::Command::from(ytdlp_command(&exe));
    cmd.kill_on_drop(true).stdin(std::process::Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    if let Some((name, path)) = js_runtime_path() {
        cmd.arg("--js-runtimes").arg(format!("{name}:{}", path.display()));
    }
    if let Some(p) = opts.effective_proxy(url) {
        cmd.arg("--proxy").arg(p);
    }
    let langs: Vec<&str> = tracks.iter().map(|t| t.lang.as_str()).collect();
    cmd.args(["--no-playlist", "--skip-download", "--write-subs", "--write-auto-subs", "--sub-format", "json3/vtt/best", "--sub-langs"]).arg(langs.join(","));
    cmd.arg("-o").arg(dir.join("s.%(ext)s")).arg(url);
    let out = tokio::time::timeout(std::time::Duration::from_secs(90), cmd.output()).await;
    let mut saved = 0;
    for f in std::fs::read_dir(&dir)?.flatten() {
        let name = f.file_name().to_string_lossy().to_string();
        let lang = name.split('.').nth(1).unwrap_or("").to_string();
        let text = std::fs::read_to_string(f.path()).ok().and_then(|t| srt(cues_of(&t, &mut None)));
        if let Some(t) = text {
            let to = path_for(video, &lang);
            std::fs::write(&to, t)?;
            job_log(&opts.log_key, format!("subtitles saved (yt-dlp): {}", to.display()));
            saved += 1;
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    if saved == 0 {
        let said = out.ok().and_then(|o| o.ok()).map(|o| String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or("").to_string()).unwrap_or_default();
        return Err(anyhow!("nothing saved {said}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(lang: &str, made: bool) -> Track {
        Track { lang: lang.into(), url: format!("https://x/{lang}/{made}"), made }
    }

    #[test]
    fn a_language_is_taken_once_and_people_before_machines() {
        let all = [t("en", true), t("en-GB", false), t("bn", true), t("fr", false)];
        let got = |l: &str| pick(&all, l).iter().map(|t| format!("{}{}", t.lang, if t.made { "*" } else { "" })).collect::<Vec<_>>();
        assert_eq!(got("en.*"), ["en-GB"]);
        assert_eq!(got("en,bn"), ["en-GB", "bn*"]);
        assert_eq!(got("all,-fr"), ["en-GB"]);
        assert!(got("de").is_empty());
        // One file nobody named, as many film sites have it.
        assert_eq!(pick(&[t("", false)], "en.*").len(), 1);
        assert!(pick(&[t("", false), t("fr", false)], "en.*").is_empty());
    }

    #[test]
    fn a_players_label_or_file_name_tells_the_language() {
        assert_eq!(lang_of("English (US)", ""), "en");
        assert_eq!(lang_of("pt-BR", ""), "pt-BR");
        assert_eq!(lang_of("", "https://a.b/subs/film.s01.eng.vtt?x=1"), "en");
        assert_eq!(lang_of("বাংলা", ""), "bn");
        assert_eq!(lang_of("", "https://a.b/subs/f83kd0.vtt"), "");
        let s = sent(r#"[["https://a.b/x-en.vtt",""],["javascript:1","French"],["https://a.b/2.vtt","French"]]"#);
        assert_eq!(s.iter().map(|t| t.lang.as_str()).collect::<Vec<_>>(), ["en", "fr"]);
    }

    #[test]
    fn a_streams_own_subtitles_are_found() {
        let m = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"a\",URI=\"a.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"s\",ASSOC-LANGUAGE=\"xx\",NAME=\"English\",LANGUAGE=\"eng\",URI=\"en/s.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,NAME=\"Forced\",FORCED=YES,LANGUAGE=\"en\",URI=\"f.m3u8\"\n";
        assert_eq!(in_master(m, "https://x.y/v/m.m3u8"), [Track { lang: "en".into(), url: "https://x.y/v/en/s.m3u8".into(), made: false }]);
        let mpd = r#"<MPD><Period><AdaptationSet lang="de" mimeType="text/vtt"><Representation id="1"><BaseURL>de.vtt</BaseURL></Representation></AdaptationSet><AdaptationSet mimeType="video/mp4"><BaseURL>v.mp4</BaseURL></AdaptationSet></Period></MPD>"#;
        assert_eq!(in_mpd(mpd, "https://x.y/v/m.mpd"), [Track { lang: "de".into(), url: "https://x.y/v/de.vtt".into(), made: false }]);
    }

    #[test]
    fn every_kind_becomes_srt() {
        let one = |s: &str| srt(cues_of(s, &mut None)).unwrap_or_default();
        let vtt = "WEBVTT\r\n\r\n1\r\n00:01.000 --> 00:02.500 align:start\r\n<c.yellow>Hello &amp; welcome</c>\r\nto it\r\n\r\n00:02.400 --> 00:03.000\r\nNext\r\n";
        assert_eq!(one(vtt), "1\n00:00:01,000 --> 00:00:02,400\nHello & welcome\nto it\n\n2\n00:00:02,400 --> 00:00:03,000\nNext\n\n");
        let j = r#"{"events":[{"tStartMs":0,"dDurationMs":5000},{"tStartMs":1000,"dDurationMs":4000,"segs":[{"utf8":"a"},{"utf8":" b"}]},{"tStartMs":3000,"aAppend":1,"segs":[{"utf8":"\n"}]},{"tStartMs":3000,"dDurationMs":1000,"segs":[{"utf8":"c"}]}]}"#;
        assert_eq!(one(j), "1\n00:00:01,000 --> 00:00:03,000\na b\n\n2\n00:00:03,000 --> 00:00:04,000\nc\n\n");
        assert_eq!(one(r#"<tt><body><p begin="00:00:01.0" end="2.5s">x<br/>y</p></body></tt>"#), "1\n00:00:01,000 --> 00:00:02,500\nx\ny\n\n");
        assert_eq!(srt(cues_of("<html>no</html>", &mut None)), None);
    }

    #[test]
    fn pieces_that_count_from_zero_are_put_in_order() {
        let mut first = None;
        let mut c = vtt_cues("WEBVTT\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:900000\n\n00:01.000 --> 00:02.000\na\n", &mut first);
        c.extend(vtt_cues("WEBVTT\nX-TIMESTAMP-MAP=MPEGTS:1440000,LOCAL:00:00:00.000\n\n00:01.000 --> 00:02.000\nb\n", &mut first));
        assert_eq!(c, [(1000, 2000, "a".into()), (7000, 8000, "b".into())]);
        // The same cue at the edge of two pieces is one cue.
        assert_eq!(srt(vec![(0, 1000, "x".into()), (1000, 2000, "x".into())]).unwrap().matches("-->").count(), 1);
    }
}
