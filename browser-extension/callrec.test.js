// Call recorder: layout, screen-share detection and the page helper
// (call-hook.js). Run: `node --test callrec.test.js`
const { describe, it } = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const DCRank = require("./rank.js");

describe("screen share or camera", () => {
  it("knows cameras by their usual sizes", () => {
    for (const [w, h] of [[1280, 720], [640, 480], [320, 180], [720, 1280], [480, 480]]) {
      assert.equal(DCRank.isScreenVideo(w, h, ""), false, `${w}x${h}`);
    }
  });
  it("calls big or oddly shaped pictures screens", () => {
    assert.equal(DCRank.isScreenVideo(1920, 1080, ""), true);
    assert.equal(DCRank.isScreenVideo(1366, 586, ""), true);
    assert.equal(DCRank.isScreenVideo(1280, 800, ""), true);
  });
  it("trusts the page's own words", () => {
    assert.equal(DCRank.isScreenVideo(1280, 720, "Ana (Presentation)"), true);
    assert.equal(DCRank.isScreenVideo(1280, 720, "Ana is sharing their screen"), true);
    assert.equal(DCRank.isScreenVideo(1280, 720, "Ana"), false);
    assert.equal(DCRank.isScreenVideo(0, 0, ""), false);
  });
});

describe("frame layout", () => {
  it("fits a screen whole into the frame", () => {
    const r = DCRank.fitRect(1366, 586, { x: 0, y: 0, w: 1920, h: 1080 }, "contain");
    assert.equal(Math.round(r.w), 1920);
    assert.ok(r.h < 1080 && r.y > 0);
    assert.equal(Math.round(r.y * 2 + r.h), 1080);
  });
  it("crops a camera to fill its tile", () => {
    const r = DCRank.fitRect(640, 480, { x: 10, y: 20, w: 320, h: 180 }, "cover");
    assert.deepEqual([r.x, r.y, r.w, r.h], [10, 20, 320, 180]);
    assert.equal(r.src.w, 640);
    assert.equal(Math.round(r.src.h), 360);
    assert.equal(Math.round(r.src.y), 60);
  });
  it("lays cameras out in a grid that stays inside the frame", () => {
    for (let n = 1; n <= 16; n++) {
      const cells = DCRank.gridCells(n, 1920, 1080, 12);
      assert.equal(cells.length, n);
      for (const c of cells) {
        assert.ok(c.x >= 0 && c.y >= 0 && c.x + c.w <= 1920.01 && c.y + c.h <= 1080.01, `n=${n}`);
        assert.ok(Math.abs(c.w / c.h - 16 / 9) < 0.01);
      }
    }
    assert.equal(DCRank.gridCells(1, 1920, 1080, 12)[0].w > 1800, true);
    const four = DCRank.gridCells(4, 1920, 1080, 12);
    assert.equal(new Set(four.map((c) => Math.round(c.y))).size, 2);
    assert.deepEqual(DCRank.gridCells(0, 1920, 1080, 12), []);
  });
  it("reads a name from a tile's text, skipping icon names", () => {
    assert.equal(DCRank.tileNameFrom("mic_off\nmore_vert\nMd. Atiqul Islam\n"), "Md. Atiqul Islam");
    assert.equal(DCRank.tileNameFrom("keep_outline\n"), "");
  });
});

describe("call-hook.js", () => {
  function page() {
    const listeners = [];
    class Track {
      constructor(kind) { this.kind = kind; this.readyState = "live"; this.on = {}; }
      addEventListener(t, f) { this.on[t] = f; }
    }
    class Stream { constructor(tracks) { this.tracks = tracks || []; } getTracks() { return this.tracks; } }
    const made = [];
    const el = (tag) => {
      const e = { tag, attrs: {}, children: [], isConnected: true, style: {},
        setAttribute(k, v) { this.attrs[k] = v; }, appendChild(c) { this.children.push(c); return c; }, remove() { this.gone = true; },
        attachShadow() { this.shadowRoot = el("#shadow"); return this.shadowRoot; } };
      made.push(e);
      return e;
    };
    const html = el("html");
    class MediaDevices {
      getUserMedia(c) { return Promise.resolve(new Stream([c.audio && new Track("audio"), c.video && new Track("video")].filter(Boolean))); }
      getDisplayMedia() { return Promise.resolve(new Stream([new Track("video")])); }
    }
    class PC { constructor() { this.made = true; } addEventListener(t, f) { listeners.push([this, t, f]); } }
    const ctx = {
      MediaDevices, MediaStream: Stream, RTCPeerConnection: PC,
      EventTarget: { prototype: { addEventListener(t, f) { listeners.push([this, t, f]); } } },
      document: { documentElement: html, createElement: el, addEventListener() {} },
      Date, Promise, Reflect, Proxy, WeakSet, String,
    };
    ctx.window = ctx;
    ctx.navigator = { mediaDevices: new MediaDevices() };
    vm.createContext(ctx);
    vm.runInContext(fs.readFileSync(path.join(__dirname, "call-hook.js"), "utf8"), ctx);
    const noted = () => {
      const box = html.children.find((c) => c.tag === "dc-call-streams");
      return box ? box.shadowRoot.children.map((c) => c.attrs["data-kind"] + ":" + c.srcObject.getTracks()[0].kind) : [];
    };
    return { ctx, listeners, Track, noted };
  }
  it("notes your microphone, camera and screen share, and keeps the page's streams", async () => {
    const p = page();
    const s = await p.ctx.navigator.mediaDevices.getUserMedia({ audio: true, video: true });
    assert.equal(s.getTracks().length, 2);
    await p.ctx.navigator.mediaDevices.getDisplayMedia({ video: true });
    assert.deepEqual(p.noted(), ["mic:audio", "cam:video", "share:video"]);
  });
  it("notes what the others send, and the call keeps working", () => {
    const p = page();
    const pc = new p.ctx.RTCPeerConnection({});
    assert.equal(pc.made, true);
    assert.ok(pc instanceof p.ctx.RTCPeerConnection);
    const mine = p.listeners.find(([who, t]) => who === pc && t === "track");
    assert.ok(mine, "listens for tracks");
    mine[2]({ track: new p.Track("video") });
    mine[2]({ track: new p.Track("audio") });
    assert.deepEqual(p.noted(), ["remote:video", "remote:audio"]);
  });
});
