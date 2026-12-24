//! Joining a picture-only MP4 and its sound into one MP4 without FFmpeg.
//!
//! Part of the download engine (`src/engine/mod.rs`).
//!
//! Nothing is re-encoded: the frames are copied as they are, picture and
//! sound in turns, and one new index (`moov`) is written in front of them.
//! FFmpeg does the same in two passes over the whole file, after the
//! download; here it takes one, and for fragmented files with a `sidx`
//! (YouTube's) that one runs *while the download does* ([`follow`]): the
//! `sidx` names every fragment's place and size from the start, so each
//! fragment's place in the joined file is known before it arrives.
//!
//! The rule is "never guess": anything unusual (encryption, several tracks,
//! edit lists it does not know, odd timing) is an error, the inputs are
//! left untouched, and the caller lets FFmpeg do it.

use anyhow::{anyhow, bail, Context as _, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// One frame or sound block: where it is in its source file, and its timing.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Sample {
    off: u64,
    size: u32,
    dur: u32,
    cts: i32,
    sync: bool,
}

/// The one track of a source file.
struct Track {
    handler: [u8; 4],
    timescale: u32,
    movie_timescale: u32,
    tkhd: Vec<u8>,
    lang: [u8; 2],
    hdlr: Vec<u8>,
    /// `minf`'s other boxes (`vmhd`/`smhd`, `dinf`), copied as they are.
    minf: Vec<([u8; 4], Vec<u8>)>,
    stsd: Vec<u8>,
    /// Edit list: (length in the movie's timescale, start in the track's).
    edits: Vec<(u64, i64)>,
    /// `trex` defaults for fragments: duration, size, flags.
    trex: (u32, u32, u32),
    samples: Vec<Sample>,
}

/// A run of bytes copied from one source (0 = picture, 1 = sound).
#[derive(Debug, Clone, Copy, PartialEq)]
struct Piece {
    src: usize,
    off: u64,
    len: u64,
    out: u64,
}

// ------------------------------------------------------------------ reading

fn be16(b: &[u8], i: usize) -> Result<u16> {
    b.get(i..i + 2).map(|s| u16::from_be_bytes([s[0], s[1]])).ok_or_else(|| anyhow!("cut-off box"))
}
fn be32(b: &[u8], i: usize) -> Result<u32> {
    b.get(i..i + 4).map(|s| u32::from_be_bytes([s[0], s[1], s[2], s[3]])).ok_or_else(|| anyhow!("cut-off box"))
}
fn be64(b: &[u8], i: usize) -> Result<u64> {
    Ok(((be32(b, i)? as u64) << 32) | be32(b, i + 4)? as u64)
}

type Boxes<'a> = Vec<([u8; 4], &'a [u8])>;

fn children(data: &[u8]) -> Result<Boxes<'_>> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i + 8 <= data.len() {
        let kind = [data[i + 4], data[i + 5], data[i + 6], data[i + 7]];
        let (size, head) = match be32(data, i)? {
            0 => (data.len() - i, 8),
            1 => (usize::try_from(be64(data, i + 8)?)?, 16),
            n => (n as usize, 8),
        };
        let end = i.checked_add(size).filter(|e| size >= head && *e <= data.len());
        let end = end.ok_or_else(|| anyhow!("broken box size"))?;
        out.push((kind, &data[i + head..end]));
        i = end;
    }
    Ok(out)
}

fn find<'a>(boxes: &Boxes<'a>, kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes.iter().find(|(k, _)| k == kind).map(|(_, b)| *b)
}
fn need<'a>(boxes: &Boxes<'a>, kind: &[u8; 4]) -> Result<&'a [u8]> {
    find(boxes, kind).ok_or_else(|| anyhow!("no {} box", String::from_utf8_lossy(kind)))
}

/// A top-level box: its type, where it starts, its whole size and its head's.
#[derive(Debug, Clone, Copy)]
struct Top {
    kind: [u8; 4],
    at: u64,
    size: u64,
    head: u64,
}

fn read_at(f: &mut File, at: u64, len: usize) -> Result<Vec<u8>> {
    f.seek(SeekFrom::Start(at))?;
    let mut b = vec![0u8; len];
    f.read_exact(&mut b)?;
    Ok(b)
}

fn top_at(f: &mut File, at: u64, len: u64) -> Result<Top> {
    if at + 8 > len {
        bail!("cut-off file");
    }
    let h = read_at(f, at, 8)?;
    let (size, head) = match be32(&h, 0)? {
        0 => (len - at, 8),
        1 => (be64(&read_at(f, at + 8, 8)?, 0)?, 16),
        n => (n as u64, 8),
    };
    if size < head || at.checked_add(size).is_none_or(|e| e > len) {
        bail!("broken top-level box");
    }
    Ok(Top { kind: [h[4], h[5], h[6], h[7]], at, size, head })
}

fn body(f: &mut File, t: &Top) -> Result<Vec<u8>> {
    if t.size > 128 << 20 {
        bail!("index too big");
    }
    read_at(f, t.at + t.head, (t.size - t.head) as usize)
}

/// The track of a `moov` (exactly one is asked for), with the samples its
/// own tables list (none in a fragmented file).
fn track(moov: &[u8], want: &[u8; 4]) -> Result<Track> {
    let top = children(moov)?;
    if find(&top, b"pssh").is_some() {
        bail!("encrypted");
    }
    let mvhd = need(&top, b"mvhd")?;
    let movie_timescale = be32(mvhd, if mvhd.first() == Some(&1) { 20 } else { 12 })?;
    let traks: Vec<&[u8]> = top.iter().filter(|(k, _)| k == b"trak").map(|(_, b)| *b).collect();
    let [trak] = traks[..] else { bail!("{} tracks, not one", traks.len()) };
    let t = children(trak)?;
    let mdia = children(need(&t, b"mdia")?)?;
    let mdhd = need(&mdia, b"mdhd")?;
    let v1 = mdhd.first() == Some(&1);
    let timescale = be32(mdhd, if v1 { 20 } else { 12 })?;
    let lang = be16(mdhd, if v1 { 32 } else { 20 })?.to_be_bytes();
    if timescale == 0 || movie_timescale == 0 {
        bail!("no timescale");
    }
    let hdlr = need(&mdia, b"hdlr")?;
    let handler: [u8; 4] = hdlr.get(8..12).ok_or_else(|| anyhow!("cut-off hdlr"))?.try_into()?;
    if &handler != want {
        bail!("a {} track, not {}", String::from_utf8_lossy(&handler), String::from_utf8_lossy(want));
    }
    let minf = children(need(&mdia, b"minf")?)?;
    let stbl = children(need(&minf, b"stbl")?)?;
    let stsd = need(&stbl, b"stsd")?;
    if be32(stsd, 4)? != 1 {
        bail!("several sample descriptions");
    }
    if matches!(stsd.get(12..16), Some(b"encv" | b"enca") | None) {
        bail!("encrypted");
    }
    let mut edits = Vec::new();
    if let Some(edts) = find(&t, b"edts") {
        let elst = children(edts)?;
        let e = need(&elst, b"elst")?;
        let long = e.first() == Some(&1);
        for i in 0..be32(e, 4)? as usize {
            let (dur, start, rate) = if long {
                (be64(e, 8 + i * 20)?, be64(e, 16 + i * 20)? as i64, be32(e, 24 + i * 20)?)
            } else {
                (be32(e, 8 + i * 12)? as u64, be32(e, 12 + i * 12)? as i32 as i64, be32(e, 16 + i * 12)?)
            };
            if rate != 0x1_0000 {
                bail!("an edit list with a speed");
            }
            edits.push((dur, start));
        }
        // One cut at the start, or a wait and then the track: no more.
        let ok = match edits[..] {
            [] => true,
            [(_, s)] => s >= 0,
            [(_, a), (_, b)] => a == -1 && b >= 0,
            _ => false,
        };
        if !ok {
            bail!("an edit list with cuts");
        }
    }
    let mut trex = (0, 0, 0);
    if let Some(mvex) = find(&top, b"mvex") {
        let x = children(mvex)?;
        let x = need(&x, b"trex")?;
        trex = (be32(x, 12)?, be32(x, 16)?, be32(x, 20)?);
    }
    Ok(Track {
        handler,
        timescale,
        movie_timescale,
        tkhd: need(&t, b"tkhd")?.to_vec(),
        lang,
        hdlr: hdlr.to_vec(),
        minf: minf.iter().filter(|(k, _)| k != b"stbl").map(|(k, b)| (*k, b.to_vec())).collect(),
        stsd: stsd.to_vec(),
        edits,
        trex,
        samples: table_samples(&stbl)?,
    })
}

/// The samples a plain (not fragmented) file's tables list.
fn table_samples(stbl: &Boxes) -> Result<Vec<Sample>> {
    let Some(stsz) = find(stbl, b"stsz") else { return Ok(Vec::new()) };
    let (same, count) = (be32(stsz, 4)?, be32(stsz, 8)? as usize);
    if count == 0 {
        return Ok(Vec::new());
    }
    if count > 20_000_000 {
        bail!("too many samples");
    }
    let mut out = Vec::with_capacity(count);
    for i in 0..count {
        let size = if same != 0 { same } else { be32(stsz, 12 + i * 4)? };
        out.push(Sample { off: 0, size, dur: 0, cts: 0, sync: true });
    }
    // Durations and display shifts: (count, value) runs.
    let runs = |b: &[u8], set: &mut dyn FnMut(usize, u32)| -> Result<usize> {
        let mut at = 0usize;
        for i in 0..be32(b, 4)? as usize {
            let (n, v) = (be32(b, 8 + i * 8)? as usize, be32(b, 12 + i * 8)?);
            for k in at..(at.saturating_add(n)).min(count) {
                set(k, v);
            }
            at = at.saturating_add(n);
        }
        Ok(at)
    };
    if runs(need(stbl, b"stts")?, &mut |k, v| out[k].dur = v)? < count {
        bail!("times missing");
    }
    if let Some(b) = find(stbl, b"ctts") {
        runs(b, &mut |k, v| out[k].cts = v as i32)?;
    }
    if let Some(b) = find(stbl, b"stss") {
        out.iter_mut().for_each(|s| s.sync = false);
        for i in 0..be32(b, 4)? as usize {
            let n = be32(b, 8 + i * 4)? as usize;
            out.get_mut(n.wrapping_sub(1)).ok_or_else(|| anyhow!("broken stss"))?.sync = true;
        }
    }
    // Places: chunks and how many samples each holds.
    let (chunks, wide) = match find(stbl, b"stco") {
        Some(b) => (b, false),
        None => (need(stbl, b"co64")?, true),
    };
    let stsc = need(stbl, b"stsc")?;
    let (n_chunks, n_runs) = (be32(chunks, 4)? as usize, be32(stsc, 4)? as usize);
    let mut k = 0usize;
    for r in 0..n_runs {
        let first = be32(stsc, 8 + r * 12)? as usize;
        let per = be32(stsc, 12 + r * 12)? as usize;
        let next = if r + 1 < n_runs { be32(stsc, 20 + r * 12)? as usize } else { n_chunks + 1 };
        if first == 0 || next < first || next > n_chunks + 1 {
            bail!("broken stsc");
        }
        for c in first..next {
            let mut off = if wide { be64(chunks, 8 + (c - 1) * 8)? } else { be32(chunks, 8 + (c - 1) * 4)? as u64 };
            for _ in 0..per {
                let Some(s) = out.get_mut(k) else { bail!("broken sample table") };
                s.off = off;
                off += s.size as u64;
                k += 1;
            }
        }
    }
    if k != count {
        bail!("places missing");
    }
    Ok(out)
}

/// Add the samples of one fragment (`moof` at `at`). `time` is where the
/// track has got to; a gap before the fragment lengthens the last sample.
fn fragment(moof: &[u8], at: u64, t: &mut Track, time: &mut u64) -> Result<()> {
    let boxes = children(moof)?;
    let trafs: Vec<&[u8]> = boxes.iter().filter(|(k, _)| k == b"traf").map(|(_, b)| *b).collect();
    let [traf] = trafs[..] else { bail!("{} tracks in a fragment", trafs.len()) };
    let traf = children(traf)?;
    if find(&traf, b"senc").is_some() {
        bail!("encrypted");
    }
    let tfhd = need(&traf, b"tfhd")?;
    let flags = be32(tfhd, 0)? & 0xFF_FFFF;
    let mut i = 8usize;
    let mut base = at;
    let (mut dur, mut size, mut sflags) = t.trex;
    if flags & 0x1 != 0 {
        base = be64(tfhd, i)?;
        i += 8;
    }
    if flags & 0x2 != 0 {
        i += 4;
    }
    for (bit, slot) in [(0x8, &mut dur), (0x10, &mut size), (0x20, &mut sflags)] {
        if flags & bit != 0 {
            *slot = be32(tfhd, i)?;
            i += 4;
        }
    }
    if let Some(b) = find(&traf, b"tfdt") {
        let start = if b.first() == Some(&1) { be64(b, 4)? } else { be32(b, 4)? as u64 };
        match t.samples.last_mut() {
            None if start != 0 => bail!("does not start at zero"),
            _ if start < *time => bail!("fragments overlap in time"),
            Some(last) => last.dur = u32::try_from(last.dur as u64 + (start - *time))?,
            None => {}
        }
        *time = start;
    }
    let mut next: Option<u64> = None;
    for (_, b) in traf.iter().filter(|(k, _)| k == b"trun") {
        let head = be32(b, 0)?;
        let v1 = head >> 24 != 0;
        let f = head & 0xFF_FFFF;
        let count = be32(b, 4)?;
        let mut i = 8usize;
        let mut off = next;
        if f & 0x1 != 0 {
            off = Some(base.checked_add_signed(be32(b, i)? as i32 as i64).ok_or_else(|| anyhow!("broken trun"))?);
            i += 4;
        }
        let mut off = off.ok_or_else(|| anyhow!("a fragment without its place"))?;
        let mut first = None;
        if f & 0x4 != 0 {
            first = Some(be32(b, i)?);
            i += 4;
        }
        for n in 0..count {
            let mut s = Sample { off, size, dur, cts: 0, sync: true };
            let mut fl = if n == 0 { first.unwrap_or(sflags) } else { sflags };
            if f & 0x100 != 0 {
                s.dur = be32(b, i)?;
                i += 4;
            }
            if f & 0x200 != 0 {
                s.size = be32(b, i)?;
                i += 4;
            }
            if f & 0x400 != 0 {
                fl = be32(b, i)?;
                i += 4;
            }
            if f & 0x800 != 0 {
                let c = be32(b, i)?;
                if !v1 && c > i32::MAX as u32 {
                    bail!("odd display time");
                }
                s.cts = c as i32;
                i += 4;
            }
            s.sync = t.handler == *b"soun" || fl & 0x1_0000 == 0;
            off += s.size as u64;
            *time += s.dur as u64;
            t.samples.push(s);
        }
        next = Some(off);
    }
    Ok(())
}

/// Read a whole source file: its track with every sample.
fn read_source(f: &mut File, len: u64, want: &[u8; 4]) -> Result<Track> {
    let mut at = 0u64;
    let mut t: Option<Track> = None;
    let mut time = 0u64;
    while at < len {
        let b = top_at(f, at, len)?;
        match &b.kind {
            b"moov" if t.is_some() => bail!("two indexes"),
            b"moov" => t = Some(track(&body(f, &b)?, want)?),
            b"moof" => {
                let t = t.as_mut().ok_or_else(|| anyhow!("a fragment before the index"))?;
                fragment(&body(f, &b)?, b.at, t, &mut time)?;
            }
            _ => {}
        }
        at += b.size;
    }
    let t = t.ok_or_else(|| anyhow!("no index"))?;
    if t.samples.is_empty() {
        bail!("no samples");
    }
    if t.samples.iter().any(|s| s.off.checked_add(s.size as u64).is_none_or(|e| e > len)) {
        bail!("samples past the end of the file");
    }
    Ok(t)
}

// ------------------------------------------------------------------ writing

fn mk(kind: &[u8; 4], parts: &[&[u8]]) -> Vec<u8> {
    let len = 8 + parts.iter().map(|p| p.len()).sum::<usize>();
    let mut v = Vec::with_capacity(len);
    v.extend_from_slice(&(len as u32).to_be_bytes());
    v.extend_from_slice(kind);
    parts.iter().for_each(|p| v.extend_from_slice(p));
    v
}

/// A table box: version/flags, the number of rows, the rows.
fn table(kind: &[u8; 4], version: u8, rows: usize, data: Vec<u8>) -> Vec<u8> {
    mk(kind, &[&[version, 0, 0, 0], &(rows as u32).to_be_bytes(), &data])
}

/// (value, how many in a row) for a run-length table.
fn run_table(kind: &[u8; 4], version: u8, values: impl Iterator<Item = u32>) -> Vec<u8> {
    let mut rows: Vec<(u32, u32)> = Vec::new();
    for v in values {
        match rows.last_mut() {
            Some((n, x)) if *x == v => *n += 1,
            _ => rows.push((1, v)),
        }
    }
    let data = rows.iter().flat_map(|(n, v)| [n.to_be_bytes(), v.to_be_bytes()].concat()).collect();
    table(kind, version, rows.len(), data)
}

const MOVIE_TS: u64 = 1000;

fn rescale(v: u64, from: u32) -> u64 {
    ((v as u128 * MOVIE_TS as u128).div_ceil(from as u128)) as u64
}

/// One track's box, its samples at their places in the joined file, and its
/// length in the movie's timescale.
fn trak(t: &Track, id: u32, samples: &[Sample]) -> Result<(Vec<u8>, u64)> {
    let media: u64 = samples.iter().map(|s| s.dur as u64).sum();
    let mut shown = rescale(media, t.timescale);
    let mut edts = Vec::new();
    if !t.edits.is_empty() {
        let mut rows = Vec::new();
        shown = 0;
        for &(dur, start) in &t.edits {
            let left = rescale(media.saturating_sub(start.max(0) as u64), t.timescale);
            // A fragmented file leaves the length out (0 = all of it).
            let d = match rescale(dur, t.movie_timescale) {
                0 if start >= 0 => left,
                d if start >= 0 => d.min(left),
                d => d,
            };
            shown += d;
            rows.extend_from_slice(&d.to_be_bytes());
            rows.extend_from_slice(&start.to_be_bytes());
            rows.extend_from_slice(&0x1_0000u32.to_be_bytes());
        }
        edts = mk(b"edts", &[&table(b"elst", 1, t.edits.len(), rows)]);
    }
    let mut tkhd = t.tkhd.clone();
    let shown32 = u32::try_from(shown)?;
    let (at_id, at_dur) = if tkhd.first() == Some(&1) { (20, 28) } else { (12, 20) };
    if tkhd.len() < at_dur + 8 {
        bail!("cut-off tkhd");
    }
    tkhd[3] |= 3; // enabled, part of the movie
    tkhd[at_id..at_id + 4].copy_from_slice(&id.to_be_bytes());
    if at_dur == 28 {
        tkhd[28..36].copy_from_slice(&shown.to_be_bytes());
    } else {
        tkhd[20..24].copy_from_slice(&shown32.to_be_bytes());
    }
    let mdhd = mk(
        b"mdhd",
        &[&[1, 0, 0, 0], &[0; 16], &t.timescale.to_be_bytes(), &media.to_be_bytes(), &t.lang, &[0, 0]],
    );
    let mut stbl = mk(b"stsd", &[&t.stsd]);
    stbl.extend(run_table(b"stts", 0, samples.iter().map(|s| s.dur)));
    if samples.iter().any(|s| s.cts != 0) {
        let v = samples.iter().any(|s| s.cts < 0) as u8;
        stbl.extend(run_table(b"ctts", v, samples.iter().map(|s| s.cts as u32)));
    }
    if samples.iter().any(|s| !s.sync) {
        let keys: Vec<u32> = samples.iter().enumerate().filter(|(_, s)| s.sync).map(|(i, _)| i as u32 + 1).collect();
        stbl.extend(table(b"stss", 0, keys.len(), keys.iter().flat_map(|k| k.to_be_bytes()).collect()));
    }
    // A chunk: samples that lie one after the other.
    let mut chunks: Vec<(u64, u32)> = Vec::new();
    let mut end = u64::MAX;
    for s in samples {
        match chunks.last_mut() {
            Some((_, n)) if s.off == end => *n += 1,
            _ => chunks.push((s.off, 1)),
        }
        end = s.off + s.size as u64;
    }
    let mut stsc = Vec::new();
    let mut rows = 0;
    for (i, (_, n)) in chunks.iter().enumerate() {
        if i == 0 || chunks[i - 1].1 != *n {
            stsc.extend([i as u32 + 1, *n, 1].iter().flat_map(|v| v.to_be_bytes()));
            rows += 1;
        }
    }
    stbl.extend(table(b"stsc", 0, rows, stsc));
    let same = samples.iter().all(|s| s.size == samples[0].size) && samples[0].size > 0;
    let sizes: Vec<u8> = if same { Vec::new() } else { samples.iter().flat_map(|s| s.size.to_be_bytes()).collect() };
    let one = if same { samples[0].size } else { 0 };
    stbl.extend(mk(b"stsz", &[&[0; 4], &one.to_be_bytes(), &(samples.len() as u32).to_be_bytes(), &sizes]));
    if chunks.iter().all(|(o, _)| *o <= u32::MAX as u64) {
        stbl.extend(table(b"stco", 0, chunks.len(), chunks.iter().flat_map(|(o, _)| (*o as u32).to_be_bytes()).collect()));
    } else {
        stbl.extend(table(b"co64", 0, chunks.len(), chunks.iter().flat_map(|(o, _)| o.to_be_bytes()).collect()));
    }
    let mut minf: Vec<u8> = t.minf.iter().flat_map(|(k, b)| mk(k, &[b])).collect();
    minf.extend(mk(b"stbl", &[&stbl]));
    let mdia = mk(b"mdia", &[&mdhd, &mk(b"hdlr", &[&t.hdlr]), &mk(b"minf", &[&minf])]);
    Ok((mk(b"trak", &[&mk(b"tkhd", &[&tkhd]), &edts, &mdia]), shown))
}

/// The joined file's index. `pieces` (sorted by source, then place) say where
/// each source byte went.
/// The cover picture waiting beside the parts ([`COVER`]), when it is a JPEG
/// or PNG of a sane size.
pub(crate) fn cover_beside(part: &Path) -> Option<Vec<u8>> {
    let b = std::fs::read(part.with_file_name(COVER)).ok()?;
    let ok = b.starts_with(&[0xFF, 0xD8, 0xFF]) || b.starts_with(b"\x89PNG");
    (ok && b.len() > 100 && b.len() < 2 << 20).then_some(b)
}

pub(crate) const COVER: &str = "dc-cover.img";

/// iTunes-style `udta` with the picture, where Explorer, phones and players
/// look for it.
fn cover_box(picture: &[u8]) -> Vec<u8> {
    let kind: u32 = if picture.starts_with(b"\x89PNG") { 14 } else { 13 };
    let data = mk(b"data", &[&kind.to_be_bytes(), &[0; 4], picture]);
    let hdlr = mk(b"hdlr", &[&[0; 8], b"mdirappl", &[0; 9]]);
    mk(b"udta", &[&mk(b"meta", &[&[0; 4], &hdlr, &mk(b"ilst", &[&mk(b"covr", &[&data])])])])
}

fn moov(tracks: [&Track; 2], pieces: &[Piece], cover: &[u8]) -> Result<Vec<u8>> {
    let mut by_src: [Vec<Piece>; 2] = [Vec::new(), Vec::new()];
    pieces.iter().for_each(|p| by_src[p.src].push(*p));
    by_src.iter_mut().for_each(|v| v.sort_by_key(|p| p.off));
    let mut traks = Vec::new();
    let mut longest = 0;
    for (i, t) in tracks.iter().enumerate() {
        let mut moved = t.samples.clone();
        for s in &mut moved {
            let k = by_src[i].partition_point(|p| p.off <= s.off);
            let p = k.checked_sub(1).map(|k| by_src[i][k]);
            let p = p.filter(|p| s.off + s.size as u64 <= p.off + p.len);
            // An empty sample may sit past the last piece.
            s.off = match p {
                Some(p) => p.out + (s.off - p.off),
                None if s.size == 0 => 0,
                None => bail!("a sample was not copied"),
            };
        }
        let (b, d) = trak(t, i as u32 + 1, &moved)?;
        traks.extend(b);
        longest = longest.max(d);
    }
    let mut mvhd = vec![0u8; 100];
    mvhd[12..16].copy_from_slice(&(MOVIE_TS as u32).to_be_bytes());
    mvhd[16..20].copy_from_slice(&u32::try_from(longest)?.to_be_bytes());
    mvhd[20..24].copy_from_slice(&0x1_0000u32.to_be_bytes());
    mvhd[24..26].copy_from_slice(&0x100u16.to_be_bytes());
    for (at, v) in [(36, 0x1_0000u32), (52, 0x1_0000), (68, 0x4000_0000), (96, 3)] {
        mvhd[at..at + 4].copy_from_slice(&v.to_be_bytes());
    }
    Ok(mk(b"moov", &[&mk(b"mvhd", &[&mvhd]), &traks, cover]))
}

fn ftyp() -> Vec<u8> {
    mk(b"ftyp", &[b"isom", &[0, 0, 2, 0], b"isom", b"iso2", b"mp41"])
}

/// Give the pieces their places: `mdat`'s data starts at `at`.
fn place(pieces: &mut [Piece], mut at: u64) {
    for p in pieces {
        p.out = at;
        at += p.len;
    }
}

fn copy(from: &mut File, to: &mut File, p: &Piece, buf: &mut Vec<u8>) -> Result<()> {
    from.seek(SeekFrom::Start(p.off))?;
    to.seek(SeekFrom::Start(p.out))?;
    let mut left = p.len;
    buf.resize(1 << 20, 0);
    while left > 0 {
        let n = left.min(buf.len() as u64) as usize;
        from.read_exact(&mut buf[..n])?;
        to.write_all(&buf[..n])?;
        left -= n as u64;
    }
    Ok(())
}

/// The picture's and the sound's runs by time, in turns.
fn in_turns(mut runs: Vec<(f64, Piece)>) -> Vec<Piece> {
    runs.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.src.cmp(&b.1.src)));
    runs.into_iter().map(|(_, p)| p).collect()
}

/// Join two finished files into `out` (made new). The index goes in front, as
/// FFmpeg's `+faststart` does, in one pass over the data.
pub(crate) fn join_finished(video: &Path, audio: &Path, out: &Path) -> Result<()> {
    let mut src = [File::open(video)?, File::open(audio)?];
    let lens = [src[0].metadata()?.len(), src[1].metadata()?.len()];
    let v = read_source(&mut src[0], lens[0], b"vide").context("the picture")?;
    let a = read_source(&mut src[1], lens[1], b"soun").context("the sound")?;
    // Runs of about a second, so a player finds both side by side.
    let mut runs: Vec<(f64, Piece)> = Vec::new();
    for (i, t) in [&v, &a].into_iter().enumerate() {
        let (mut time, mut began) = (0u64, 0u64);
        let mut cur: Option<Piece> = None;
        for s in &t.samples {
            match cur.as_mut() {
                Some(p) if p.off + p.len == s.off && time - began < t.timescale as u64 => p.len += s.size as u64,
                _ => {
                    if let Some(p) = cur.take() {
                        runs.push((began as f64 / t.timescale as f64, p));
                    }
                    began = time;
                    cur = Some(Piece { src: i, off: s.off, len: s.size as u64, out: 0 });
                }
            }
            time += s.dur as u64;
        }
        if let Some(p) = cur {
            runs.push((began as f64 / t.timescale as f64, p));
        }
    }
    let mut pieces = in_turns(runs);
    let total: u64 = pieces.iter().map(|p| p.len).sum();
    let head = ftyp();
    let cover = cover_beside(video).map(|c| cover_box(&c)).unwrap_or_default();
    // The index's size does not depend on the places, unless they pass 4 GB:
    // made once to learn its size, then again with the right places.
    let mut index = Vec::new();
    for _ in 0..3 {
        let before = index.len();
        place(&mut pieces, (head.len() + before + 16) as u64);
        index = moov([&v, &a], &pieces, &cover)?;
        if index.len() == before {
            break;
        }
    }
    let data_at = (head.len() + index.len() + 16) as u64;
    if pieces.first().is_none_or(|p| p.out != data_at) {
        bail!("the index would not settle");
    }
    let mut f = File::create(out)?;
    f.set_len(data_at + total)?;
    f.write_all(&head)?;
    f.write_all(&index)?;
    f.write_all(&mdat_head(total))?;
    let mut buf = Vec::new();
    for p in &pieces {
        copy(&mut src[p.src], &mut f, p, &mut buf)?;
    }
    f.flush()?;
    Ok(())
}

fn mdat_head(data: u64) -> Vec<u8> {
    let mut h = 1u32.to_be_bytes().to_vec();
    h.extend_from_slice(b"mdat");
    h.extend_from_slice(&(data + 16).to_be_bytes());
    h
}

// ------------------------------------------------------ while downloading

/// What a running leg says about its file.
pub(crate) struct Arrived {
    /// Written byte ranges `[from, to)`.
    pub ranges: Vec<(u64, u64)>,
    /// Goes up when the leg began again: what was copied is dropped.
    pub epoch: u64,
}

impl Arrived {
    fn has(&self, from: u64, to: u64) -> bool {
        let mut at = from;
        // The ranges are in file order; neighbours join up.
        for &(a, b) in &self.ranges {
            if a <= at && b > at {
                at = b;
            }
            if at >= to {
                return true;
            }
        }
        at >= to
    }
}

/// One leg as [`follow`] sees it.
pub(crate) struct Leg {
    /// Where its data may be: while it runs, and when it is done.
    pub places: [PathBuf; 2],
    pub total: u64,
    pub arrived: Box<dyn Fn() -> Arrived + Send + Sync>,
}

/// What the head of a fragmented file tells: its fragments (time, place,
/// size) and how many index bytes a second of it will need.
struct Head {
    frags: Vec<(f64, u64, u64)>,
    index_rate: f64,
    secs: f64,
}

/// `None` = its start has not all arrived yet.
fn read_head(f: &mut File, leg: &Leg, arr: &Arrived, want: &[u8; 4]) -> Result<Option<Head>> {
    let mut at = 0u64;
    let mut t: Option<Track> = None;
    let sidx = loop {
        if !arr.has(at, (at + 16).min(leg.total)) {
            return Ok(None);
        }
        let b = top_at(f, at, leg.total)?;
        match &b.kind {
            b"moof" | b"mdat" => bail!("no fragment list"),
            b"moov" | b"sidx" => {
                if !arr.has(b.at, b.at + b.size) {
                    return Ok(None);
                }
                let data = body(f, &b)?;
                if &b.kind == b"sidx" {
                    break (b, data);
                }
                t = Some(track(&data, want)?);
            }
            _ => {}
        }
        at += b.size;
    };
    let mut t = t.ok_or_else(|| anyhow!("no index before the fragment list"))?;
    if !t.samples.is_empty() {
        bail!("not only fragments");
    }
    let (b, s) = sidx;
    let ts = be32(&s, 8)?;
    if ts == 0 {
        bail!("no timescale");
    }
    let (first, mut i) = if s.first() == Some(&1) { (be64(&s, 20)?, 28) } else { (be32(&s, 16)? as u64, 20) };
    let mut place = b.at + b.size + first;
    let mut time = 0u64;
    let mut frags = Vec::new();
    for _ in 0..be16(&s, i + 2)? {
        i += 4;
        let (size, dur) = (be32(&s, i)?, be32(&s, i + 4)?);
        if size >> 31 != 0 {
            bail!("a list of lists");
        }
        frags.push((time as f64 / ts as f64, place, size as u64));
        place += size as u64;
        time += dur as u64;
        i += 8;
    }
    if place > leg.total || frags.is_empty() {
        bail!("the fragment list does not fit the file");
    }
    // The first fragment tells how dense the index will be.
    let (_, at, size) = frags[0];
    if !arr.has(at, at + size.min(1 << 20)) {
        return Ok(None);
    }
    let m = top_at(f, at, leg.total)?;
    if &m.kind != b"moof" {
        bail!("no fragment where the list says");
    }
    let mut len = 0u64;
    fragment(&body(f, &m)?, m.at, &mut t, &mut len)?;
    let secs0 = (len as f64 / t.timescale as f64).max(0.01);
    let per = if t.samples.iter().any(|s| s.cts != 0) { 12.0 } else { 4.0 } + 1.0;
    let secs = time as f64 / ts as f64;
    let index_rate = t.samples.len() as f64 * per / secs0 + frags.len() as f64 * 24.0 / secs.max(1.0);
    Ok(Some(Head { frags, index_rate, secs }))
}

fn open_leg(leg: &Leg) -> Option<File> {
    leg.places.iter().find_map(|p| File::open(p).ok())
}

/// Whether a read failed because the leg just began again.
fn began_again(leg: &Leg, epoch: u64) -> bool {
    std::thread::sleep(std::time::Duration::from_millis(300));
    (leg.arrived)().epoch != epoch
}

/// Join the two legs into `out` while they download: every fragment is
/// copied to its place once it is on disk. Returns when both legs are whole
/// and joined; an error means "join them afterwards". `stop` is asked often.
pub(crate) fn follow(legs: &[Leg; 2], out: &Path, stop: &dyn Fn() -> bool) -> Result<()> {
    let cover = cover_beside(out).map(|c| cover_box(&c)).unwrap_or_default();
    let nap = || std::thread::sleep(std::time::Duration::from_millis(120));
    'again: loop {
        // 1. Both files' heads.
        let mut heads: [Option<Head>; 2] = [None, None];
        let mut src: [Option<File>; 2] = [None, None];
        let mut epochs = [0u64; 2];
        while heads.iter().any(|h| h.is_none()) {
            if stop() {
                bail!("stopped");
            }
            for i in 0..2 {
                let arr = (legs[i].arrived)();
                if src[i].is_none() {
                    src[i] = open_leg(&legs[i]);
                    epochs[i] = arr.epoch;
                }
                if arr.epoch != epochs[i] {
                    continue 'again;
                }
                if let (None, Some(f)) = (&heads[i], src[i].as_mut()) {
                    heads[i] = match read_head(f, &legs[i], &arr, if i == 0 { b"vide" } else { b"soun" }) {
                        Ok(h) => h,
                        Err(_) if began_again(&legs[i], epochs[i]) => continue 'again,
                        Err(e) => return Err(e),
                    };
                }
            }
            if heads.iter().any(|h| h.is_none()) {
                nap();
            }
        }
        let [Some(hv), Some(ha)] = &heads else { bail!("no heads") };
        let [Some(mut fv), Some(mut fa)] = src else { bail!("no files") };
        // 2. Every fragment's place, behind room for the index.
        let mut runs = Vec::new();
        for (i, h) in [hv, ha].into_iter().enumerate() {
            runs.extend(h.frags.iter().map(|&(t, off, len)| (t, Piece { src: i, off, len, out: 0 })));
        }
        let mut pieces = in_turns(runs);
        let room = ((hv.index_rate * hv.secs + ha.index_rate * ha.secs) * 1.1) as u64 + 16 * 1024 + cover.len() as u64;
        let head = ftyp();
        let data_at = head.len() as u64 + room + 16;
        place(&mut pieces, data_at);
        let total: u64 = pieces.iter().map(|p| p.len).sum();
        let mut f = File::create(out)?;
        f.write_all(&head)?;
        // 3. Copy what arrives.
        let mut buf = Vec::new();
        let mut left: Vec<usize> = (0..pieces.len()).collect();
        while !left.is_empty() {
            if stop() {
                bail!("stopped");
            }
            let arr = [(legs[0].arrived)(), (legs[1].arrived)()];
            if arr[0].epoch != epochs[0] || arr[1].epoch != epochs[1] {
                continue 'again;
            }
            let before = left.len();
            let mut err = None;
            left.retain(|&k| {
                let p = &pieces[k];
                if err.is_some() || stop() || !arr[p.src].has(p.off, p.off + p.len) {
                    return true;
                }
                match copy(if p.src == 0 { &mut fv } else { &mut fa }, &mut f, p, &mut buf) {
                    Ok(()) => false,
                    Err(e) => {
                        err = Some(e);
                        true
                    }
                }
            });
            if let Some(e) = err {
                if (0..2).any(|i| began_again(&legs[i], epochs[i])) {
                    continue 'again;
                }
                return Err(e);
            }
            if left.len() == before {
                nap();
            }
        }
        if (0..2).any(|i| (legs[i].arrived)().epoch != epochs[i]) {
            continue 'again;
        }
        // 4. The copies are what the finished files hold: the ends of every
        // piece are compared (a leg that began again unseen would differ).
        drop((fv, fa));
        let mut src = [open_leg(&legs[0]).context("no picture")?, open_leg(&legs[1]).context("no sound")?];
        drop(f);
        let mut f = std::fs::OpenOptions::new().read(true).write(true).open(out)?;
        for p in &pieces {
            let n = p.len.min(4096);
            for d in [0, p.len - n] {
                if read_at(&mut src[p.src], p.off + d, n as usize)? != read_at(&mut f, p.out + d, n as usize)? {
                    bail!("a piece changed after it was copied");
                }
            }
        }
        // 5. The index, in the room kept for it (or behind the data).
        let v = read_source(&mut src[0], legs[0].total, b"vide").context("the picture")?;
        let a = read_source(&mut src[1], legs[1].total, b"soun").context("the sound")?;
        let index = moov([&v, &a], &pieces, &cover)?;
        let spare = room.checked_sub(index.len() as u64).filter(|s| *s == 0 || *s >= 8);
        f.seek(SeekFrom::Start(head.len() as u64))?;
        if let Some(spare) = spare {
            f.write_all(&index)?;
            if spare > 0 {
                f.write_all(&(spare as u32).to_be_bytes())?;
                f.write_all(b"free")?;
            }
        } else {
            f.write_all(&(room as u32).to_be_bytes())?;
            f.write_all(b"free")?;
        }
        f.seek(SeekFrom::Start(data_at - 16))?;
        f.write_all(&mdat_head(total))?;
        if spare.is_none() {
            f.seek(SeekFrom::Start(data_at + total))?;
            f.write_all(&index)?;
        }
        f.flush()?;
        return Ok(());
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn ranges_join_up() {
        let a = Arrived { ranges: vec![(0, 10), (10, 20), (30, 40)], epoch: 0 };
        assert!(a.has(0, 20) && a.has(5, 12) && a.has(30, 40));
        assert!(!a.has(0, 21) && !a.has(20, 30) && !a.has(39, 41));
    }

    fn ff(args: &[&str]) -> Vec<u8> {
        let ff = crate::engine::ffmpeg_path().expect("ffmpeg");
        let mut c = std::process::Command::new(ff);
        crate::app::quiet(&mut c); // no console window
        let o = c.args(["-v", "error", "-y"]).args(args).output().unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        assert!(o.stderr.is_empty(), "{}", String::from_utf8_lossy(&o.stderr));
        o.stdout
    }

    /// Every packet of a file (times, lengths, sizes, contents) as FFmpeg
    /// reads it. Each track's last length is left out: FFmpeg 6 rounds a
    /// short last sound block up to a whole one when it joins, FFmpeg 9 and
    /// the app keep the length the source gives.
    fn packets(p: &Path) -> Vec<Vec<String>> {
        let text = String::from_utf8(ff(&["-i", p.to_str().unwrap(), "-map", "0", "-c", "copy", "-f", "framemd5", "-"])).unwrap();
        packet_rows(&text)
    }

    pub(crate) fn packet_rows(text: &str) -> Vec<Vec<String>> {
        let mut rows: Vec<Vec<String>> = text
            .lines()
            .filter(|l| !l.starts_with('#'))
            .map(|l| l.split(',').take(6).map(|c| c.trim().to_string()).collect())
            .collect();
        for track in ["0", "1"] {
            if let Some(r) = rows.iter_mut().rev().find(|r| r[0] == track) {
                r[3].clear();
            }
        }
        assert!(rows.len() > 100);
        rows
    }

    /// Joined by us (after, and while "downloading") and by FFmpeg: the same
    /// frames at the same times, decodable, the index in front.
    #[test]
    fn joins_as_ffmpeg_does() {
        if crate::engine::ffmpeg_path().is_none() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("dc_mp4join_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = |n: &str| dir.join(n).to_str().unwrap().to_string();
        ff(&["-f", "lavfi", "-i", "testsrc2=s=320x180:r=30:d=20", "-c:v", "libx264", "-preset", "ultrafast", "-bf", "2", "-g", "60", "-pix_fmt", "yuv420p", &p("v0.mp4")]);
        ff(&["-f", "lavfi", "-i", "sine=d=20", "-c:a", "aac", &p("a0.m4a")]);
        // As YouTube serves them: fragments after a list of them.
        let frag = "+frag_keyframe+empty_moov+default_base_moof+global_sidx+negative_cts_offsets";
        ff(&["-i", &p("v0.mp4"), "-c", "copy", "-movflags", frag, &p("v1.mp4")]);
        ff(&["-i", &p("a0.m4a"), "-c", "copy", "-movflags", "+empty_moov+default_base_moof+global_sidx", "-frag_duration", "3000000", "-f", "mp4", &p("a1.m4a")]);
        for (v, a) in [("v0.mp4", "a0.m4a"), ("v1.mp4", "a1.m4a"), ("v0.mp4", "a1.m4a")] {
            let (v, a, ours, theirs) = (p(v), p(a), dir.join("ours.mp4"), dir.join("theirs.mp4"));
            ff(&["-i", &v, "-i", &a, "-c", "copy", "-movflags", "+faststart", theirs.to_str().unwrap()]);
            join_finished(Path::new(&v), Path::new(&a), &ours).unwrap();
            assert_eq!(packets(&ours), packets(&theirs), "{v} + {a}");
            // With the video's picture inside: the same film, and a cover.
            ff(&["-f", "lavfi", "-i", "testsrc2=s=640x360", "-frames:v", "1", "-f", "mjpeg", &p(COVER)]);
            join_finished(Path::new(&v), Path::new(&a), &ours).unwrap();
            std::fs::remove_file(p(COVER)).unwrap();
            let seen = std::process::Command::new(crate::engine::ffmpeg_path().unwrap()).args(["-i", ours.to_str().unwrap()]).output().unwrap();
            let seen = String::from_utf8_lossy(&seen.stderr).to_string();
            assert!(seen.contains("attached pic") && seen.contains("640x360"), "{seen}");
            let film = |f: &Path| packet_rows(&String::from_utf8(ff(&["-i", f.to_str().unwrap(), "-map", "0:0", "-map", "0:1", "-c", "copy", "-f", "framemd5", "-"])).unwrap());
            assert_eq!(film(&ours), film(&theirs));
            ff(&["-i", ours.to_str().unwrap(), "-f", "null", "-"]);
            let mut f = File::open(&ours).unwrap();
            let len = f.metadata().unwrap().len();
            let second = top_at(&mut f, ftyp().len() as u64, len).unwrap();
            assert_eq!(&second.kind, b"moov");
            let facts = crate::mediainfo::read(&ours).unwrap();
            assert!(facts.has_audio && (facts.duration.unwrap() - 20.0).abs() < 0.2, "{facts:?}");
        }
        // While it downloads: pieces of both files turn up out of order, and
        // the picture begins again once half-way.
        let (vb, ab) = (std::fs::read(p("v1.mp4")).unwrap(), std::fs::read(p("a1.m4a")).unwrap());
        type State = std::sync::Arc<std::sync::Mutex<(Vec<(u64, u64)>, u64)>>;
        let states: [State; 2] = Default::default();
        let leg = |i: usize, name: &str, total: usize| {
            let s = states[i].clone();
            Leg {
                places: [dir.join(format!("{name}.part")), dir.join(name)],
                total: total as u64,
                arrived: Box::new(move || {
                    let s = s.lock().unwrap();
                    Arrived { ranges: s.0.clone(), epoch: s.1 }
                }),
            }
        };
        let legs = [leg(0, "v", vb.len()), leg(1, "a", ab.len())];
        let out = dir.join("live.mp4");
        std::thread::scope(|sc| {
            let run = sc.spawn(|| follow(&legs, &out, &|| false));
            for (i, data, name) in [(0usize, &vb, "v"), (1, &ab, "a")] {
                for round in 0..(2 - i) {
                    let f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).open(dir.join(format!("{name}.part"))).unwrap();
                    let mut f = f;
                    f.set_len(data.len() as u64).unwrap();
                    *states[i].lock().unwrap() = (Vec::new(), round as u64);
                    let step = data.len().div_ceil(8);
                    for k in [0usize, 5, 2, 7, 1, 6, 3, 4] {
                        if round == 0 && i == 0 && k == 1 {
                            break;
                        }
                        let (from, to) = ((k * step).min(data.len()), ((k + 1) * step).min(data.len()));
                        f.seek(SeekFrom::Start(from as u64)).unwrap();
                        // The first try holds other bytes past the head.
                        if round == 0 && i == 0 && k > 0 {
                            f.write_all(&vec![7u8; to - from]).unwrap();
                        } else {
                            f.write_all(&data[from..to]).unwrap();
                        }
                        let mut s = states[i].lock().unwrap();
                        s.0.push((from as u64, to as u64));
                        s.0.sort();
                        drop(s);
                        std::thread::sleep(std::time::Duration::from_millis(60));
                    }
                }
                std::fs::rename(dir.join(format!("{name}.part")), dir.join(name)).unwrap();
            }
            run.join().unwrap().unwrap();
        });
        let theirs = dir.join("theirs.mp4");
        ff(&["-i", &p("v1.mp4"), "-i", &p("a1.m4a"), "-c", "copy", theirs.to_str().unwrap()]);
        assert_eq!(packets(&out), packets(&theirs));
        ff(&["-i", out.to_str().unwrap(), "-f", "null", "-"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
