//! Joining a picture-only WebM and its sound into one WebM or MKV without
//! FFmpeg: YouTube's VP9 / AV1 with Opus, above all its 4K.
//!
//! Part of the download engine (`src/engine/mod.rs`); the MP4 one is
//! `mp4join.rs`. Nothing is re-encoded: the blocks are copied as they are,
//! picture and sound in turns by time, with the list of places to jump to
//! (`Cues`) in front. One pass over the data, after the last byte.
//!
//! The rule is "never guess": anything unusual (encryption, several tracks,
//! two time scales) is an error, the inputs are left untouched, and the
//! caller lets FFmpeg (or Android's muxer) do it.

use anyhow::{anyhow, bail, Context as _, Result};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::Path;

const EBML: u32 = 0x1A45_DFA3;
const SEGMENT: u32 = 0x1853_8067;
const SEEK_HEAD: u32 = 0x114D_9B74;
const INFO: u32 = 0x1549_A966;
const TRACKS: u32 = 0x1654_AE6B;
const CUES: u32 = 0x1C53_BB6B;
const CLUSTER: u32 = 0x1F43_B675;
const TAGS: u32 = 0x1254_C367;
const CHAPTERS: u32 = 0x1043_A770;
const ATTACHMENTS: u32 = 0x1941_A469;
const SIMPLE_BLOCK: u32 = 0xA3;
const BLOCK_GROUP: u32 = 0xA0;
const BLOCK: u32 = 0xA1;
const REFERENCE: u32 = 0xFB;

/// The parts of a segment: what ends a cluster that does not say its size.
fn top_level(id: u32) -> bool {
    [SEEK_HEAD, INFO, TRACKS, CUES, CLUSTER, TAGS, CHAPTERS, ATTACHMENTS].contains(&id)
}

// ------------------------------------------------------------------ reading

/// An element's head: its id, where its data starts, its size (`None` = the
/// file does not say).
#[derive(Debug, Clone, Copy)]
struct Head {
    id: u32,
    data: u64,
    size: Option<u64>,
}

/// A buffered file that knows its place.
struct Source {
    f: BufReader<File>,
    at: u64,
    len: u64,
}

impl Source {
    fn open(p: &Path) -> Result<Self> {
        let f = File::open(p)?;
        let len = f.metadata()?.len();
        // Small: between two pictures lies more than any buffer would save.
        Ok(Self { f: BufReader::with_capacity(2048, f), at: 0, len })
    }
    fn go(&mut self, to: u64) -> Result<()> {
        if to > self.len {
            bail!("cut-off file");
        }
        self.f.seek_relative(to as i64 - self.at as i64)?;
        self.at = to;
        Ok(())
    }
    fn byte(&mut self) -> Result<u8> {
        let mut b = [0u8];
        self.f.read_exact(&mut b)?;
        self.at += 1;
        Ok(b[0])
    }
    fn bytes(&mut self, n: u64) -> Result<Vec<u8>> {
        if n > 16 << 20 || self.at + n > self.len {
            bail!("an element too big or cut off");
        }
        let mut b = vec![0u8; n as usize];
        self.f.read_exact(&mut b)?;
        self.at += n;
        Ok(b)
    }
    fn head(&mut self) -> Result<Head> {
        let first = self.byte()?;
        let more = first.leading_zeros();
        if more > 3 {
            bail!("not an element");
        }
        let mut id = first as u32;
        for _ in 0..more {
            id = id << 8 | self.byte()? as u32;
        }
        let first = self.byte()?;
        let more = first.leading_zeros();
        if more > 7 {
            bail!("a broken size");
        }
        let mut size = first as u64 & (0x7F >> more);
        for _ in 0..more {
            size = size << 8 | self.byte()? as u64;
        }
        let unknown = size == (1u64 << (7 * (more + 1))) - 1;
        if !unknown && self.at.checked_add(size).is_none_or(|e| e > self.len) {
            bail!("an element past the end of the file");
        }
        Ok(Head { id, data: self.at, size: (!unknown).then_some(size) })
    }
}

/// The elements inside a small master element already in memory.
fn children(b: &[u8]) -> Result<Vec<(u32, &[u8])>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    let cut = || anyhow!("a cut-off element");
    while i < b.len() {
        let more = b[i].leading_zeros() as usize;
        if more > 3 {
            bail!("not an element");
        }
        let id = b.get(i..=i + more).ok_or_else(cut)?.iter().fold(0u32, |a, x| a << 8 | *x as u32);
        i += more + 1;
        let first = *b.get(i).ok_or_else(cut)?;
        let more = first.leading_zeros() as usize;
        if more > 7 {
            bail!("a broken size");
        }
        let rest = b.get(i + 1..=i + more).ok_or_else(cut)?;
        let size = rest.iter().fold(first as u64 & (0x7F >> more), |a, x| a << 8 | *x as u64);
        i += more + 1;
        let end = usize::try_from(size).ok().and_then(|s| i.checked_add(s)).ok_or_else(cut)?;
        out.push((id, b.get(i..end).ok_or_else(cut)?));
        i = end;
    }
    Ok(out)
}

fn uint(b: &[u8]) -> Result<u64> {
    if b.len() > 8 {
        bail!("a number too long");
    }
    Ok(b.iter().fold(0, |a, x| a << 8 | *x as u64))
}

fn float(b: &[u8]) -> Result<f64> {
    Ok(match b.len() {
        0 => 0.0,
        4 => f32::from_be_bytes(b.try_into()?) as f64,
        8 => f64::from_be_bytes(b.try_into()?),
        _ => bail!("a broken number"),
    })
}

/// One `SimpleBlock` or `BlockGroup`, copied but for its track and its time.
#[derive(Debug, Clone, Copy)]
struct Block {
    /// `SIMPLE_BLOCK` or `BLOCK_GROUP`.
    id: u32,
    /// Where its data is, and how much.
    off: u64,
    len: u64,
    /// Where in that data the block's track number stands (its time after it).
    inner: u32,
    time: i64,
    key: bool,
}

struct Track {
    codec: String,
    /// The track's entry without its number and id.
    entry: Vec<u8>,
    scale: u64,
    /// In `scale` units.
    duration: f64,
    blocks: Vec<Block>,
}

/// `want`: 1 = picture, 2 = sound.
fn read_source(s: &mut Source, want: u64) -> Result<Track> {
    let h = s.head()?;
    if h.id != EBML {
        bail!("not a WebM file");
    }
    s.go(h.data + h.size.ok_or_else(|| anyhow!("a broken start"))?)?;
    let seg = s.head()?;
    if seg.id != SEGMENT {
        bail!("no segment");
    }
    let end = seg.size.map_or(s.len, |n| seg.data + n);
    let mut t = Track { codec: String::new(), entry: Vec::new(), scale: 1_000_000, duration: 0.0, blocks: Vec::new() };
    while s.at < end {
        let h = s.head()?;
        match (h.id, h.size) {
            (CLUSTER, size) => {
                if t.entry.is_empty() {
                    bail!("pictures before the track's description");
                }
                cluster(s, size.map(|n| h.data + n), end, &mut t.blocks)?;
                continue;
            }
            (_, None) => bail!("an element of unknown size"),
            (INFO, Some(n)) => {
                for (id, b) in children(&s.bytes(n)?)? {
                    match id {
                        0x2A_D7B1 => t.scale = uint(b)?,
                        0x4489 => t.duration = float(b)?,
                        _ => {}
                    }
                }
            }
            (TRACKS, Some(n)) => {
                let all = s.bytes(n)?;
                let entries: Vec<&[u8]> = children(&all)?.into_iter().filter(|(id, _)| *id == 0xAE).map(|(_, b)| b).collect();
                let [entry] = entries[..] else { bail!("{} tracks, not one", entries.len()) };
                let mut kind = 0;
                for (id, b) in children(entry)? {
                    match id {
                        0xD7 | 0x73C5 => continue, // its number and id: new ones
                        0x6D80 => bail!("encrypted or packed"),
                        0x83 => kind = uint(b)?,
                        0x86 => t.codec = String::from_utf8_lossy(b).trim_end_matches('\0').to_string(),
                        _ => {}
                    }
                    t.entry.extend(el(id, b));
                }
                if kind != want {
                    bail!("not the kind of track it should be");
                }
            }
            _ => {}
        }
        s.go(h.data + h.size.unwrap_or(0))?;
    }
    if t.blocks.is_empty() {
        bail!("nothing in it");
    }
    if t.scale == 0 || !t.duration.is_finite() || t.duration < 0.0 {
        bail!("a broken clock");
    }
    Ok(t)
}

/// A cluster's blocks. `end` = `None`: it goes on until the next part.
fn cluster(s: &mut Source, end: Option<u64>, file_end: u64, out: &mut Vec<Block>) -> Result<()> {
    let mut time: Option<i64> = None;
    while s.at < end.unwrap_or(file_end) {
        let start = s.at;
        let h = s.head()?;
        if end.is_none() && top_level(h.id) {
            return s.go(start);
        }
        let n = h.size.ok_or_else(|| anyhow!("a block of unknown size"))?;
        let mut add = |s: &mut Source, inner: u64, key: Option<bool>| -> Result<()> {
            // The track (one byte: 0x81 to 0xFE), two bytes of time, flags.
            let b = s.bytes(4)?;
            if b[0] & 0x80 == 0 || b[0] == 0xFF {
                bail!("a long track number");
            }
            let base = time.ok_or_else(|| anyhow!("a block before its cluster's time"))?;
            let time = base + i16::from_be_bytes([b[1], b[2]]) as i64;
            let key = key.unwrap_or(b[3] & 0x80 != 0);
            out.push(Block { id: h.id, off: h.data, len: n, inner: u32::try_from(inner)?, time, key });
            Ok(())
        };
        match h.id {
            0xE7 => time = Some(i64::try_from(uint(&s.bytes(n)?)?)?),
            SIMPLE_BLOCK => add(s, 0, None)?,
            BLOCK_GROUP => {
                let (mut at, mut refers) = (None, false);
                while s.at < h.data + n {
                    let c = s.head()?;
                    match c.id {
                        BLOCK => at = Some(c.data),
                        REFERENCE => refers = true,
                        _ => {}
                    }
                    s.go(c.data + c.size.ok_or_else(|| anyhow!("a block of unknown size"))?)?;
                }
                let at = at.ok_or_else(|| anyhow!("a group without its block"))?;
                s.go(at)?;
                add(s, at - h.data, Some(!refers))?;
            }
            _ => {}
        }
        s.go(h.data + n)?;
    }
    Ok(())
}

// ------------------------------------------------------------------ writing

fn id_bytes(id: u32) -> Vec<u8> {
    let b = id.to_be_bytes();
    b[b.iter().position(|x| *x != 0).unwrap_or(3)..].to_vec()
}

/// A size in as few bytes as it takes (all ones means "unknown", so not that).
fn size_bytes(n: u64) -> Vec<u8> {
    let len = (1..8).find(|l| n < (1u64 << (7 * l)) - 1).unwrap_or(8);
    let v = n | 1u64 << (7 * len);
    v.to_be_bytes()[8 - len..].to_vec()
}

fn el(id: u32, data: &[u8]) -> Vec<u8> {
    [&id_bytes(id)[..], &size_bytes(data.len() as u64), data].concat()
}

/// Always eight bytes long: the index keeps its size when the places change.
fn el_u64(id: u32, v: u64) -> Vec<u8> {
    el(id, &v.to_be_bytes())
}

fn head_len(id: u32, n: u64) -> u64 {
    (id_bytes(id).len() + size_bytes(n).len()) as u64
}

/// A cluster of the joined file: (source, block) in the order they are written.
struct Out {
    time: i64,
    blocks: Vec<(usize, Block)>,
    /// Bytes inside the cluster.
    size: u64,
    /// Starts with a picture that needs no other: players can jump here.
    key: bool,
}

/// Both tracks' blocks by time, in clusters as FFmpeg makes them: a new one at
/// every whole picture, after 5 seconds, and after 5 MB.
fn clusters(v: &[Block], a: &[Block]) -> Vec<Out> {
    let mut out: Vec<Out> = Vec::new();
    let (mut i, mut k) = (0, 0);
    // Pictures are stored in decoding order: their times may step back.
    let mut v_time = i64::MIN;
    while i < v.len() || k < a.len() {
        let next_v = v.get(i).map(|b| b.time.max(v_time));
        let sound = match (next_v, a.get(k)) {
            (Some(t), Some(b)) => b.time < t,
            (None, _) => true,
            _ => false,
        };
        let (src, b) = if sound {
            k += 1;
            (1, a[k - 1])
        } else {
            v_time = next_v.unwrap_or(v_time);
            i += 1;
            (0, v[i - 1])
        };
        let len = head_len(b.id, b.len) + b.len;
        let begin = match out.last() {
            None => true,
            Some(c) => {
                let d = b.time - c.time;
                (src == 0 && b.key) || !(0..5000).contains(&d) || c.size + len > 5 << 20
            }
        };
        if begin {
            // Only a cluster's own time may not be below zero.
            let time = b.time.max(0);
            out.push(Out { time, blocks: Vec::new(), size: el_u64(0xE7, 0).len() as u64, key: src == 0 && b.key });
        }
        if let Some(c) = out.last_mut() {
            c.size += len;
            c.blocks.push((src, b));
        }
    }
    out
}

/// Join two finished files into `out` (made new).
pub(crate) fn join_finished(video: &Path, audio: &Path, out: &Path, webm: bool) -> Result<()> {
    let v = read_source(&mut Source::open(video)?, 1).context("the picture")?;
    let a = read_source(&mut Source::open(audio)?, 2).context("the sound")?;
    if v.scale != 1_000_000 || a.scale != 1_000_000 {
        bail!("not timed in milliseconds");
    }
    let of_webm = ["V_VP8", "V_VP9", "V_AV1"].contains(&v.codec.as_str()) && ["A_OPUS", "A_VORBIS"].contains(&a.codec.as_str());
    if webm && !of_webm {
        bail!("{} with {} does not go into WebM", v.codec, a.codec);
    }
    let kind: &[u8] = if webm { b"webm" } else { b"matroska" };
    let start = el(
        EBML,
        &[el(0x4286, &[1]), el(0x42F7, &[1]), el(0x42F2, &[4]), el(0x42F3, &[8]), el(0x4282, kind), el(0x4287, &[4]), el(0x4285, &[2])].concat(),
    );
    let last = v.blocks.iter().chain(&a.blocks).map(|b| b.time).max().unwrap_or(0) as f64;
    let info = el(
        INFO,
        &[
            el(0x2A_D7B1, &1_000_000u32.to_be_bytes()),
            el(0x4489, &v.duration.max(a.duration).max(last).to_be_bytes()),
            el(0x4D80, b"Download Craft"),
            el(0x5741, b"Download Craft"),
        ]
        .concat(),
    );
    let entry = |n: u8, t: &Track| el(0xAE, &[el(0xD7, &[n]), el(0x73C5, &[n]), t.entry.clone()].concat());
    let tracks = el(TRACKS, &[entry(1, &v), entry(2, &a)].concat());
    let list = clusters(&v.blocks, &a.blocks);
    // Everything in front has the same size whatever the places are.
    let front = |places: &[u64], [i, t, c]: [u64; 3]| {
        let seek = |id: u32, at: u64| el(0x4DBB, &[el(0x53AB, &id_bytes(id)), el_u64(0x53AC, at)].concat());
        let seeks = el(SEEK_HEAD, &[seek(INFO, i), seek(TRACKS, t), seek(CUES, c)].concat());
        let points: Vec<u8> = list
            .iter()
            .zip(places)
            .filter(|(c, _)| c.key)
            .flat_map(|(c, at)| {
                let pos = el(0xB7, &[el(0xF7, &[1]), el_u64(0xF1, *at)].concat());
                el(0xBB, &[el_u64(0xB3, c.time as u64), pos].concat())
            })
            .collect();
        (seeks, el(CUES, &points))
    };
    let zero = vec![0u64; list.len()];
    let (seeks, cues) = front(&zero, [0; 3]);
    let at_info = seeks.len() as u64;
    let at_tracks = at_info + info.len() as u64;
    let at_cues = at_tracks + tracks.len() as u64;
    // The cover picture goes into .mkv only: WebM allows no attachments.
    let cover = super::mp4join::cover_beside(video).filter(|_| !webm).map(|c| {
        let (name, mime): (&[u8], &[u8]) = if c.starts_with(b"\x89PNG") { (b"cover.png", b"image/png") } else { (b"cover.jpg", b"image/jpeg") };
        el(ATTACHMENTS, &el(0x61A7, &[el(0x466E, name), el(0x4660, mime), el(0x46AE, &[1]), el(0x465C, &c)].concat()))
    });
    let cover = cover.unwrap_or_default();
    let mut at = at_cues + (cues.len() + cover.len()) as u64;
    let mut places = Vec::with_capacity(list.len());
    for c in &list {
        places.push(at);
        at += head_len(CLUSTER, c.size) + c.size;
    }
    let (seeks, cues) = front(&places, [at_info, at_tracks, at_cues]);
    let mut f = BufWriter::with_capacity(1 << 20, File::create(out)?);
    // The segment's size, eight bytes long.
    let size = (at | 1 << 56).to_be_bytes();
    for part in [&start, &id_bytes(SEGMENT), &size.to_vec(), &seeks, &info, &tracks, &cues, &cover] {
        f.write_all(part)?;
    }
    let mut src = [video, audio].map(File::open).into_iter().collect::<std::io::Result<Vec<_>>>()?;
    let mut src: Vec<_> = src.drain(..).map(|s| (BufReader::with_capacity(1 << 20, s), 0u64)).collect();
    let mut buf = Vec::new();
    for c in &list {
        f.write_all(&id_bytes(CLUSTER))?;
        f.write_all(&size_bytes(c.size))?;
        f.write_all(&el_u64(0xE7, c.time as u64))?;
        for (from, b) in &c.blocks {
            let (s, at) = &mut src[*from];
            s.seek_relative(b.off as i64 - *at as i64)?;
            buf.resize(usize::try_from(b.len)?, 0);
            s.read_exact(&mut buf)?;
            *at = b.off + b.len;
            let t = i16::try_from(b.time - c.time)?.to_be_bytes();
            let i = b.inner as usize;
            buf.get_mut(i..i + 3).ok_or_else(|| anyhow!("a cut-off block"))?.copy_from_slice(&[0x80 | (*from as u8 + 1), t[0], t[1]]);
            f.write_all(&id_bytes(b.id))?;
            f.write_all(&size_bytes(b.len))?;
            f.write_all(&buf)?;
        }
    }
    f.flush()?;
    let f = f.into_inner().map_err(|e| anyhow!("{e}"))?;
    // What was planned is what was written.
    let whole = (start.len() + 4 + 8) as u64 + at;
    if f.metadata()?.len() != whole {
        bail!("the file is not as long as planned");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ff(args: &[&str]) -> Option<String> {
        let mut c = std::process::Command::new(crate::engine::ffmpeg_path()?);
        crate::app::quiet(&mut c); // no console window
        let o = c.args(["-v", "error", "-y"]).args(args).output().ok()?;
        assert!(o.status.success(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        assert!(o.stderr.is_empty(), "{args:?}: {}", String::from_utf8_lossy(&o.stderr));
        Some(String::from_utf8_lossy(&o.stdout).to_string())
    }

    /// Track, time and hash of every packet.
    fn packets(file: &str) -> Vec<String> {
        let text = ff(&["-i", file, "-map", "0", "-c", "copy", "-f", "framemd5", "-"]).unwrap();
        let mut rows: Vec<String> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| {
                let c: Vec<&str> = l.split(',').map(str::trim).collect();
                [c[0], c[2], c[4], c[5]].join(",")
            })
            .collect();
        rows.sort();
        rows
    }

    /// The picture's and the sound's packets, each timed from its own first
    /// one, and how much later the picture starts.
    fn split(rows: Vec<String>) -> (Vec<(i64, String)>, Vec<(i64, String)>, i64) {
        let track = |n: &str| {
            let mut v: Vec<(i64, String)> = rows
                .iter()
                .filter_map(|r| r.strip_prefix(n)?.strip_prefix(',')?.split_once(','))
                .map(|(t, rest)| (t.parse().unwrap(), rest.to_string()))
                .collect();
            v.sort();
            let first = v[0].0;
            v.iter_mut().for_each(|r| r.0 -= first);
            (v, first)
        };
        let ((v, v0), (a, a0)) = (track("0"), track("1"));
        (v, a, v0 - a0)
    }

    #[test]
    fn sizes_are_written_and_read_back() {
        for n in [0u64, 1, 126, 127, 128, 16382, 16383, 16384, 5 << 20, 1 << 40] {
            let e = [id_bytes(0xA3), size_bytes(n)].concat();
            assert_eq!(e.len() as u64, head_len(0xA3, n));
            let more = e[1].leading_zeros() as usize;
            let v = e[2..].iter().fold(e[1] as u64 & (0x7F >> more), |a, x| a << 8 | *x as u64);
            assert_eq!((v, e.len()), (n, more + 2));
            assert_ne!(v, (1u64 << (7 * (more + 1))) - 1, "that means unknown");
        }
        let whole = el(TRACKS, &el(0xD7, &[7]));
        let top = children(&whole).unwrap();
        assert_eq!((top[0].0, children(top[0].1).unwrap()[0]), (TRACKS, (0xD7, &[7u8][..])));
        assert!(children(&whole[..whole.len() - 1]).is_err());
    }

    /// The joined file holds the very packets FFmpeg would have written, its
    /// pictures decode, and jumping into it works.
    #[test]
    fn joins_as_ffmpeg_does() {
        if crate::engine::ffmpeg_path().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("dc_webmjoin_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=12", "-c:v", "libvpx-vp9", "-deadline", "realtime", "-cpu-used", "8", "-g", "90", "-auto-alt-ref", "1", "-lag-in-frames", "10", "-cues_to_front", "1", &p("v.webm")]);
        ff(&["-f", "lavfi", "-i", "sine=440:d=12.3", "-c:a", "libopus", "-b:a", "96k", "-cluster_time_limit", "10000", &p("a.webm")]);
        for (name, webm) in [("ours.webm", true), ("ours.mkv", false)] {
            let theirs = p(&format!("theirs.{}", name.rsplit('.').next().unwrap()));
            join_finished(Path::new(&p("v.webm")), Path::new(&p("a.webm")), Path::new(&p(name)), webm).unwrap();
            ff(&["-i", &p("v.webm"), "-i", &p("a.webm"), "-c", "copy", &theirs]);
            // The same packets. FFmpeg starts the sound 7 ms late (it takes
            // Opus' lead-in off as if it were a gap); ours keeps its place.
            let (our, their) = (split(packets(&p(name))), split(packets(&theirs)));
            assert_eq!((&our.0, &our.1), (&their.0, &their.1), "{name}");
            assert!((6..=7).contains(&our.2) && their.2 == 0, "{name}: {} and {}", our.2, their.2);
            // Every picture and sound decodes, and so does a jump to 7 s.
            ff(&["-i", &p(name), "-f", "null", "-"]);
            let far = |f: &str| ff(&["-ss", "7", "-i", f, "-frames:v", "1", "-map", "0:v", "-f", "framemd5", "-"]).unwrap();
            let row = |t: String| t.lines().last().unwrap().rsplit(',').next().unwrap().to_string();
            assert_eq!(row(far(&p(name))), row(far(&theirs)));
        }
        // The wrong way round, cut off, or not WebM at all: an error, no guess.
        let out = p("no.webm");
        assert!(join_finished(Path::new(&p("a.webm")), Path::new(&p("v.webm")), Path::new(&out), true).is_err());
        let whole = std::fs::read(p("v.webm")).unwrap();
        std::fs::write(p("cut.webm"), &whole[..whole.len() * 2 / 3]).unwrap();
        assert!(join_finished(Path::new(&p("cut.webm")), Path::new(&p("a.webm")), Path::new(&out), true).is_err());
        std::fs::write(p("junk.webm"), vec![0x42u8; 5000]).unwrap();
        assert!(join_finished(Path::new(&p("junk.webm")), Path::new(&p("a.webm")), Path::new(&out), true).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn picture_and_sound_take_turns() {
        let b = |time: i64, key: bool| Block { id: SIMPLE_BLOCK, off: 0, len: 10, inner: 0, time, key };
        let v = [b(0, true), b(66, false), b(33, false), b(100, true)];
        let a = [b(-7, true), b(20, true), b(70, true), b(6000, true)];
        let c = clusters(&v, &a);
        let times: Vec<Vec<i64>> = c.iter().map(|c| c.blocks.iter().map(|(_, b)| b.time).collect()).collect();
        assert_eq!(times, [vec![-7], vec![0, 20, 66, 33, 70], vec![100], vec![6000]]);
        assert_eq!(c.iter().map(|c| (c.time, c.key)).collect::<Vec<_>>(), [(0, false), (0, true), (100, true), (6000, false)]);
    }
}
