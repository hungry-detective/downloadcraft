// The recorder behind "Record this video" and "Record meeting".
//
// The browser's own MediaRecorder tops out near 30 pictures a second, stands
// still while it warms up, and lets sound drop out. This one drives the
// encoders itself (WebCodecs), as a recording program does: every picture
// goes to the graphics card's H.264 encoder with its own time, the sound is
// counted sample by sample (a hole is filled, never closed up, so sound and
// picture stay together), and both are written as a fragmented MP4 that is
// complete up to its last second at any moment.
//
// It has MediaRecorder's shape (start, pause, resume, stop, state,
// ondataavailable, onstop, onerror), so content.js uses either one:
// `DCRecord.open()` gives null where the browser cannot do this.
(function (g) {
  "use strict";

  // ---------- MP4 (ISO 14496-12), fragmented ----------
  const VT = 90000; // the picture track's clock
  const cat = (list) => {
    let n = 0;
    for (const a of list) n += a.length;
    const out = new Uint8Array(n);
    n = 0;
    for (const a of list) { out.set(a, n); n += a.length; }
    return out;
  };
  const u16 = (n) => [(n >> 8) & 255, n & 255];
  const u32 = (n) => [(n >>> 24) & 255, (n >>> 16) & 255, (n >>> 8) & 255, n & 255];
  const u64 = (n) => [...u32(Math.floor(n / 4294967296)), ...u32(n >>> 0)];
  const str = (s) => [...s].map((c) => c.charCodeAt(0));
  const box = (type, ...parts) => {
    const body = parts.map((p) => (p instanceof Uint8Array ? p : Uint8Array.from(p)));
    return cat([Uint8Array.from([...u32(8 + body.reduce((n, b) => n + b.length, 0)), ...str(type)]), ...body]);
  };
  const MATRIX = [...u32(65536), ...u32(0), ...u32(0), ...u32(0), ...u32(65536), ...u32(0), ...u32(0), ...u32(0), ...u32(0x40000000)];

  function initSegment(v, a) {
    const trak = (id, isVideo, scale, w, h, entry) => box("trak",
      box("tkhd", [0, 0, 0, 3, ...u32(0), ...u32(0), ...u32(id), ...u32(0), ...u32(0), ...u32(0), ...u32(0), 0, 0, 0, 0, ...(isVideo ? [0, 0] : [1, 0]), 0, 0, ...MATRIX, ...u32(w * 65536), ...u32(h * 65536)]),
      box("mdia",
        box("mdhd", [0, 0, 0, 0, ...u32(0), ...u32(0), ...u32(scale), ...u32(0), 0x55, 0xc4, 0, 0]),
        box("hdlr", [0, 0, 0, 0, ...u32(0), ...str(isVideo ? "vide" : "soun"), ...u32(0), ...u32(0), ...u32(0), ...str(isVideo ? "Video" : "Sound"), 0]),
        box("minf",
          isVideo ? box("vmhd", [0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]) : box("smhd", [0, 0, 0, 0, 0, 0, 0, 0]),
          box("dinf", box("dref", [0, 0, 0, 0, ...u32(1)], box("url ", [0, 0, 0, 1]))),
          box("stbl",
            box("stsd", [0, 0, 0, 0, ...u32(1)], entry),
            box("stts", [0, 0, 0, 0, ...u32(0)]),
            box("stsc", [0, 0, 0, 0, ...u32(0)]),
            box("stsz", [0, 0, 0, 0, ...u32(0), ...u32(0)]),
            box("stco", [0, 0, 0, 0, ...u32(0)])))));
    const traks = [trak(1, true, VT, v.width, v.height,
      box("avc1", [0, 0, 0, 0, 0, 0, ...u16(1), ...new Array(16).fill(0), ...u16(v.width), ...u16(v.height), ...u32(0x480000), ...u32(0x480000), ...u32(0), ...u16(1), ...new Array(32).fill(0), ...u16(24), 255, 255],
        box("avcC", v.description), box("colr", [...str("nclx"), ...u16(1), ...u16(1), ...u16(1), 0])))];
    if (a) {
      const d = a.description, len = (n) => [0x80, 0x80, 0x80, n];
      const esds = box("esds", [0, 0, 0, 0,
        3, ...len(32 + d.length), ...u16(2), 0,
        4, ...len(13 + 5 + d.length), 0x40, 0x15, 0, 0, 0, ...u32(a.bitrate), ...u32(a.bitrate),
        5, ...len(d.length), ...d,
        6, ...len(1), 2]);
      traks.push(trak(2, false, a.rate, 0, 0,
        box("mp4a", [0, 0, 0, 0, 0, 0, ...u16(1), ...u32(0), ...u32(0), ...u16(a.channels), ...u16(16), ...u32(0), ...u32(a.rate * 65536)], esds)));
    }
    const trex = (id) => box("trex", [0, 0, 0, 0, ...u32(id), ...u32(1), ...u32(0), ...u32(0), ...u32(0)]);
    return cat([
      box("ftyp", [...str("isom"), ...u32(512), ...str("isomiso6avc1mp41")]),
      box("moov",
        box("mvhd", [0, 0, 0, 0, ...u32(0), ...u32(0), ...u32(1000), ...u32(0), ...u32(65536), 1, 0, 0, 0, ...u32(0), ...u32(0), ...MATRIX, ...new Array(24).fill(0), ...u32(3)]),
        ...traks,
        box("mvex", trex(1), ...(a ? [trex(2)] : []))),
    ]);
  }

  // One fragment. `tracks`: { id, base, samples: [{ data, dur, key }] }.
  function fragment(seq, tracks) {
    const make = (offsets) => box("moof", box("mfhd", [0, 0, 0, 0, ...u32(seq)]), ...tracks.map((t, i) => {
      const rows = new Uint8Array(t.samples.length * 12), dv = new DataView(rows.buffer);
      t.samples.forEach((s, k) => {
        dv.setUint32(k * 12, s.dur);
        dv.setUint32(k * 12 + 4, s.data.length);
        dv.setUint32(k * 12 + 8, s.key ? 0x02000000 : 0x01010000);
      });
      return box("traf",
        box("tfhd", [0, 2, 0, 0, ...u32(t.id)]),
        box("tfdt", [1, 0, 0, 0, ...u64(t.base)]),
        box("trun", [0, 0, 0x07, 0x01, ...u32(t.samples.length), ...u32(offsets[i])], rows));
    }));
    const moof = make(tracks.map(() => 0)).length;
    let at = moof + 8;
    const offsets = tracks.map((t) => { const o = at; for (const s of t.samples) at += s.data.length; return o; });
    return [make(offsets), box("mdat", ...tracks.flatMap((t) => t.samples.map((s) => s.data)))];
  }

  // ---------- the encoders ----------
  const has = (...names) => names.every((n) => typeof g[n] === "function");
  const even = (n) => Math.max(2, Math.round(n) & ~1);

  // The first encoder this computer really has: the graphics card's first,
  // at a constant quality (a still picture then costs next to nothing), else
  // at a bit rate that may vary.
  async function pickVideo(width, height, fps, bitrate) {
    const level = g.DCRank.avcLevel(width, height, fps).toString(16).padStart(2, "0");
    const codecs = [`avc1.6400${level}`, `avc1.4d00${level}`, `avc1.4200${level}`];
    for (const hardwareAcceleration of ["prefer-hardware", "no-preference"]) {
      for (const codec of codecs) {
        for (const bitrateMode of ["quantizer", "variable"]) {
          const c = { codec, width, height, framerate: fps, hardwareAcceleration, bitrateMode, latencyMode: "realtime", avc: { format: "avc" } };
          if (bitrateMode === "variable") c.bitrate = bitrate;
          try { if ((await g.VideoEncoder.isConfigSupported(c)).supported) return c; } catch (e) { /* the next one */ }
        }
      }
    }
    return null;
  }

  // The same sound over n samples.
  function stretch(a, n) {
    const out = new Float32Array(n), step = (a.length - 1) / (n - 1);
    for (let i = 0; i < n; i++) {
      // A curve through the four samples around it: straight lines dull it.
      const p = i * step, k = Math.min(a.length - 2, Math.floor(p)), f = p - k;
      const b = a[k], c = a[k + 1], z = k ? a[k - 1] : 2 * b - c, d = k + 2 < a.length ? a[k + 2] : 2 * c - b;
      out[i] = b + 0.5 * f * (c - z + f * (2 * z - 5 * b + 4 * c - d + f * (3 * (b - c) + d - z)));
    }
    return out;
  }

  class Recorder {
    constructor(o) {
      this.o = o;
      this.state = "inactive";
      this.mimeType = "video/mp4;codecs=avc1.640028,mp4a.40.2";
      this.ondataavailable = this.onstop = this.onerror = null;
      this.stats = { given: 0, late: 0, encoded: 0, filled: 0 };
      this.v = []; // encoded pictures waiting for their fragment
      this.a = [];
      this.seq = 0;
      this.vBase = this.aBase = -1;
      this.lastKey = -1e9;
      this.lastTime = -1;
      this.written = 0; // samples of sound given to its encoder
      this.away = 0; // time spent paused
    }

    async open() {
      const o = this.o, w = even(o.width), h = even(o.height);
      this.vc = await pickVideo(w, h, o.fps, o.bitrate);
      if (!this.vc) return false;
      this.vc.width = w; this.vc.height = h;
      this.ve = new g.VideoEncoder({ output: (c, m) => this.gotVideo(c, m), error: (e) => this.fail(e) });
      this.ve.configure(this.vc);
      // Warmed up on a black picture: the first real one is not kept waiting.
      const cv = document.createElement("canvas");
      cv.width = w; cv.height = h;
      const x = cv.getContext("2d", { alpha: false });
      x.fillRect(0, 0, w, h);
      this.warm = true;
      const f = new g.VideoFrame(cv, { timestamp: 0 });
      this.ve.encode(f, this.how(true));
      f.close();
      await this.ve.flush();
      this.warm = false;
      if (this.dead || !this.vInfo) return false;
      if (o.sound) {
        this.rate = 48000;
        for (const bitrate of [o.audioBitrate, 192000, 128000]) {
          const c = { codec: "mp4a.40.2", sampleRate: this.rate, numberOfChannels: 2, bitrate, aac: { format: "aac" } };
          try { if ((await g.AudioEncoder.isConfigSupported(c)).supported) { this.ac = c; break; } } catch (e) { /* the next one */ }
        }
        if (!this.ac) return false;
        this.ae = new g.AudioEncoder({ output: (c, m) => this.gotAudio(c, m), error: (e) => this.fail(e) });
        this.ae.configure(this.ac);
      }
      return !this.dead;
    }

    how(key) {
      const e = { keyFrame: key };
      if (this.vc.bitrateMode === "quantizer") e.avc = { quantizer: this.o.quantizer };
      return e;
    }

    fail(e) {
      if (this.dead) return;
      this.dead = true;
      if (this.state !== "inactive" && this.onerror) this.onerror(e);
    }

    now() { return performance.now() - this.origin - this.away; }

    start() {
      this.origin = performance.now();
      this.state = "recording";
    }
    pause() {
      if (this.state !== "recording") return;
      this.state = "paused";
      this.leftAt = performance.now();
    }
    resume() {
      if (this.state !== "paused") return;
      this.away += performance.now() - this.leftAt;
      this.state = "recording";
    }

    // The player's picture by way of a canvas. Given to the encoder as it
    // is, Chrome fetches each one from the graphics card before the next
    // (about 30 a second on a laptop, whatever the encoder); a canvas's
    // picture stays on the card. Null: nothing drawn.
    painted(from) {
      if (typeof OffscreenCanvas !== "function") return new g.VideoFrame(from, { timestamp: 0 });
      if (!this.canvas) {
        this.canvas = new OffscreenCanvas(this.vc.width, this.vc.height);
        this.pen = this.canvas.getContext("2d", { alpha: false });
      }
      this.pen.drawImage(from, 0, 0, this.vc.width, this.vc.height);
      return new g.VideoFrame(this.canvas, { timestamp: 0 });
    }

    // A picture, and when it was on screen (performance.now()'s clock).
    // Always closes it.
    video(frame, at) {
      try {
        if (this.state !== "recording" || this.dead) return;
        this.stats.given++;
        const t = Math.max(0, at - this.origin - this.away);
        // Never two pictures at one time, nor back in time.
        if (t <= this.lastTime + 1) return;
        // The encoder is behind: letting pictures pile up would hold the
        // player's own ones back.
        if (this.ve.encodeQueueSize > 12) { this.stats.late++; return; }
        const key = t - this.lastKey >= 4000;
        const f = new g.VideoFrame(frame, { timestamp: Math.round((this.lastTime < 0 ? 0 : t) * 1000) });
        try { this.ve.encode(f, this.how(key)); } finally { f.close(); }
        if (key) this.lastKey = t;
        this.lastTime = this.lastTime < 0 ? 0 : t;
      } catch (e) { this.fail(e); } finally { frame.close(); }
    }

    gotVideo(chunk, meta) {
      const c = meta && meta.decoderConfig;
      if (c && c.description && !this.vInfo) {
        const d = c.description;
        this.vInfo = { width: this.vc.width, height: this.vc.height, description: d instanceof ArrayBuffer ? new Uint8Array(d.slice(0)) : new Uint8Array(d.buffer.slice(d.byteOffset, d.byteOffset + d.byteLength)) };
      }
      if (this.warm) return;
      const data = new Uint8Array(chunk.byteLength);
      chunk.copyTo(data);
      this.stats.encoded++;
      this.v.push({ data, at: Math.round(chunk.timestamp * VT / 1e6), key: chunk.type === "key", dur: 0 });
      // A fragment a second, ended by the picture after it (whose time is
      // the last one's length).
      const n = this.v.length;
      if (n > 1 && this.v[n - 1].at - this.v[0].at >= VT) this.cut(false);
    }

    // The sound, 10 ms at a time. Its own clock says when each was made;
    // the smallest delay seen between that clock and ours ties them together.
    listen(track) {
      // Room for 10 s: a page too busy to listen loses none of it.
      const reader = new g.MediaStreamTrackProcessor({ track, maxBufferSize: 1000 }).readable.getReader();
      this.tie = undefined;
      if (this.stopSound) this.stopSound();
      this.stopSound = () => { this.stopSound = null; reader.cancel().catch(() => {}); };
      (async () => {
        for (;;) {
          const { value, done } = await reader.read();
          if (done || !value) return;
          try { this.sound(value); } finally { value.close(); }
        }
      })().catch(() => {});
    }

    sound(d) {
      const n = d.numberOfFrames, rate = d.sampleRate, stamp = d.timestamp / 1000;
      const delay = performance.now() - stamp - (n / rate) * 1000;
      if (this.tie === undefined || delay < this.tie || Math.abs(delay - this.tie) > 2000) this.tie = delay;
      if (this.state !== "recording" || this.dead) return;
      let left = new Float32Array(n), right = left;
      d.copyTo(left, { planeIndex: 0, format: "f32-planar" });
      if (d.numberOfChannels > 1) { right = new Float32Array(n); d.copyTo(right, { planeIndex: 1, format: "f32-planar" }); }
      if (rate !== this.rate) { [left, right] = this.toRate(left, right, rate); }
      let at = Math.round((stamp + this.tie - this.origin - this.away) * this.rate / 1000);
      if (at + left.length <= 0) return; // from before the start
      const gap = at - this.written;
      // Up to 60 ms is only jitter: the samples follow one another. More is
      // a real hole, and silence keeps its place.
      if (gap > this.rate * 0.06 || (this.written === 0 && gap > 0)) { this.silence(gap); this.drift = 0; this.nudging = false; }
      else if (gap < -this.rate * 0.06) return; // already past this moment
      else {
        // Two clocks never run quite alike (a tenth of a second in an hour
        // or two). Once they are 30 ms apart, which only that makes, one
        // sample more or less in each 10 ms until they agree again (half
        // a minute at most, 0.1-0.2% faster or slower); all other sound is
        // left exactly as it came.
        this.drift = (this.drift || 0) * 0.98 + gap * 0.02;
        const off = Math.abs(this.drift) / this.rate;
        if (off > 0.03) this.nudging = true;
        else if (off < 0.003) this.nudging = false;
        if (this.nudging && left.length > 4) { const n2 = left.length + Math.sign(this.drift); left = stretch(left, n2); right = stretch(right, n2); }
      }
      this.feed(left, right);
    }

    // Another sample rate (44.1 kHz sites), carried on across the pieces.
    toRate(l, r, rate) {
      const step = rate / this.rate, out = Math.floor((l.length - (this.pos || 0)) / step) + 1;
      const was = this.tail || [0, 0], a = [], b = [];
      let p = this.pos === undefined ? 1 : this.pos; // 0 = the piece before's last sample
      for (let i = 0; i < out + 2 && p < l.length; i++, p += step) {
        const k = Math.floor(p), f = p - k;
        a.push((k ? l[k - 1] : was[0]) * (1 - f) + l[k] * f);
        b.push((k ? r[k - 1] : was[1]) * (1 - f) + r[k] * f);
      }
      this.pos = p - l.length;
      this.tail = [l[l.length - 1], r[r.length - 1]];
      return [Float32Array.from(a), Float32Array.from(b)];
    }

    silence(n) {
      this.stats.filled += n;
      while (n > 0) { const k = Math.min(n, this.rate); const z = new Float32Array(k); this.feed(z, z); n -= k; }
    }

    feed(l, r) {
      const data = new Float32Array(l.length * 2);
      data.set(l); data.set(r, l.length);
      const a = new g.AudioData({ format: "f32-planar", sampleRate: this.rate, numberOfFrames: l.length, numberOfChannels: 2, timestamp: Math.round(this.written * 1e6 / this.rate), data });
      this.ae.encode(a);
      a.close();
      this.written += l.length;
    }

    gotAudio(chunk, meta) {
      const c = meta && meta.decoderConfig;
      if (c && c.description && !this.aInfo) {
        const d = c.description;
        this.aInfo = { rate: this.rate, channels: 2, bitrate: this.ac.bitrate, description: [...(d instanceof ArrayBuffer ? new Uint8Array(d) : new Uint8Array(d.buffer, d.byteOffset, d.byteLength))] };
      }
      const data = new Uint8Array(chunk.byteLength);
      chunk.copyTo(data);
      this.a.push({ data, dur: 1024, key: true });
    }

    cut(last) {
      // A player with no sound (yet): silence, 3 s behind, so none is
      // written over sound that is only late.
      if (this.ae && !last) {
        const lag = Math.round((this.lastTime / 1000 - 3) * this.rate) - this.written;
        if (lag > 0) this.silence(lag);
        if (!this.aInfo) return; // the header needs it
      }
      const v = last ? this.v : this.v.slice(0, -1);
      const parts = [];
      if (!this.head) {
        if (!this.vInfo) return;
        this.head = true;
        parts.push(initSegment(this.vInfo, this.aInfo || null));
      }
      for (let i = 0; i < v.length; i++) {
        const next = this.v[i + 1];
        v[i].dur = next ? Math.max(1, next.at - v[i].at) : Math.max(1, last ? Math.min(VT, Math.round(this.endAt * VT / 1000) - v[i].at) : 3000);
      }
      const tracks = [];
      if (v.length) tracks.push({ id: 1, base: v[0].at, samples: v });
      if (this.a.length && this.aInfo) {
        this.aBase = Math.max(0, this.aBase);
        tracks.push({ id: 2, base: this.aBase, samples: this.a });
        this.aBase += this.a.length * 1024;
        this.a = [];
      }
      this.v = last ? [] : this.v.slice(-1);
      if (tracks.length) parts.push(...fragment(++this.seq, tracks));
      if (parts.length && this.ondataavailable) this.ondataavailable({ data: new Blob(parts, { type: "video/mp4" }) });
    }

    async stop() {
      if (this.state === "inactive") return;
      this.endAt = (this.state === "paused" ? this.leftAt : performance.now()) - this.origin - this.away;
      this.state = "inactive";
      if (this.stopSound) this.stopSound();
      if (this.ae && !this.dead) {
        const lag = Math.round(this.endAt * this.rate / 1000) - this.written;
        if (lag > 0) this.silence(lag);
      }
      try {
        const jobs = [];
        if (this.ve.state === "configured") jobs.push(this.ve.flush());
        if (this.ae && this.ae.state === "configured") jobs.push(this.ae.flush());
        await Promise.all(jobs);
      } catch (e) { /* what there is */ }
      try { this.cut(true); } catch (e) { /* what there is */ }
      this.close();
      if (this.onstop) this.onstop();
    }

    close() {
      if (this.stopSound) this.stopSound();
      for (const e of [this.ve, this.ae]) { try { if (e && e.state !== "closed") e.close(); } catch (x) { /* closed */ } }
    }
  }

  // The player's own pictures, each with the time it stands for in the
  // video: evenly spaced, however late the page hears of them. Gives a
  // function that stops it.
  // The page gets the sound a moment before it is heard, and players show a
  // picture when its sound is heard: that moment (about 50 ms) comes off.
  const HEARD = 50;
  function watch(video, rec, stream) {
    let live = true, shift = null, lastMedia = -1, hidden = null, id = 0;
    const each = (now, m) => {
      if (!live) return;
      id = video.requestVideoFrameCallback(each);
      const shown = m.expectedDisplayTime || now, media = (m.mediaTime * 1000) / (video.playbackRate || 1);
      if (shift === null || media < lastMedia || Math.abs(shown - media - shift) > 80) shift = shown - media;
      else shift += (shown - media - shift) * 0.02;
      lastMedia = media;
      if (rec.state !== "recording") return;
      let f = null;
      try { f = rec.painted(video); } catch (e) { return; }
      rec.video(f, media + shift - HEARD);
    };
    // A tab in the background draws nothing, but its player still gives
    // its pictures to a stream.
    const look = () => {
      if (hidden) { hidden(); hidden = null; }
      shift = null;
      if (!document.hidden || !live) return;
      try {
        // The same capture its sound comes from: a second one of a player
        // silences the first.
        const t = stream.getVideoTracks().find((x) => x.readyState === "live");
        const reader = new g.MediaStreamTrackProcessor({ track: t }).readable.getReader();
        hidden = () => { reader.cancel().catch(() => {}); };
        (async () => { for (;;) { const { value, done } = await reader.read(); if (done || !value) return; const at = performance.now() - HEARD; let f = null; try { f = rec.painted(value); } finally { value.close(); } rec.video(f, at); } })().catch(() => {});
      } catch (e) { /* only its sound then */ }
    };
    id = video.requestVideoFrameCallback(each);
    document.addEventListener("visibilitychange", look);
    look();
    return () => {
      live = false;
      document.removeEventListener("visibilitychange", look);
      if (hidden) hidden();
      try { video.cancelVideoFrameCallback(id); } catch (e) { /* done */ }
    };
  }

  // Opens a recorder: { width, height, fps, bitrate, quantizer, sound,
  // audioBitrate }, to be given its pictures (`video`, or `watch`) and its
  // sound (`listen`); null where the browser cannot (then: MediaRecorder).
  async function open(o) {
    if (!has("VideoEncoder", "VideoFrame", "AudioEncoder", "AudioData") || !has("MediaStreamTrackProcessor")) return null;
    const r = new Recorder(o);
    try { if (await r.open()) return r; } catch (e) { /* not here */ }
    r.close();
    return null;
  }

  // The first encoder after the browser starts takes 2-4 s to come up. Called
  // when a record button is near, so that the click itself does not wait.
  let warmed = null;
  function warm(width, height) {
    if (!warmed) {
      warmed = open({ width: width || 1920, height: height || 1080, fps: 60, quantizer: 23, sound: true, bitrate: 8e6, audioBitrate: 192000 })
        .then((r) => { if (r) r.close(); }, () => {});
    }
    return warmed;
  }

  g.DCRecord = { open, warm, watch, Recorder, initSegment, fragment };
  if (typeof module !== "undefined" && module.exports) module.exports = g.DCRecord;
})(typeof globalThis !== "undefined" ? globalThis : this);
