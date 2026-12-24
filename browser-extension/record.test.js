// record.js: the sound is counted sample by sample, and the MP4 it writes.
const test = require("node:test");
const assert = require("node:assert");
require("./rank.js");
const { Recorder, initSegment, fragment } = require("./record.js");

class FakeAudio { constructor(o) { Object.assign(this, o); } close() {} }
globalThis.AudioData = FakeAudio;

// A recorder that has only its sound side, and a clock the test moves.
function recorder() {
  const r = new Recorder({ sound: true });
  r.rate = 48000;
  r.out = [];
  r.ae = { encode: (a) => r.out.push(...a.data.subarray(0, a.numberOfFrames)) };
  let now = 0;
  const real = performance.now;
  performance.now = () => now;
  r.start();
  return {
    r,
    // n samples of `v`, made at `ms`, heard of 20 ms later.
    give(ms, n, v, rate = 48000) {
      now = ms + (n / rate) * 1000 + 20;
      r.sound({ numberOfFrames: n, sampleRate: rate, numberOfChannels: 1, timestamp: ms * 1000, copyTo: (to) => to.fill(v) });
    },
    at(ms) { now = ms; },
    end() { performance.now = real; },
  };
}

test("a hole in the sound keeps its place", () => {
  const t = recorder();
  for (let i = 0; i < 100; i++) t.give(i * 10, 480, 0.5);
  for (let i = 150; i < 200; i++) t.give(i * 10, 480, 0.5);
  t.end();
  assert.ok(Math.abs(t.r.written / 48 - 2020) < 25, String(t.r.written / 48));
  assert.equal(t.r.out.filter((x) => x === 0).length, t.r.stats.filled);
  assert.ok(Math.abs(t.r.stats.filled / 48 - 520) < 25, "half a second, and the 20 ms before the first");
});

test("clocks that run apart are brought together without a hole", () => {
  const t = recorder();
  // 10 minutes of a sound clock that is 0.02% slow: 120 ms behind at the end.
  for (let i = 0; i < 60000; i++) { t.r.out.length = 0; t.give(i * 10.002, 480, 0.5); }
  const filled = t.r.stats.filled;
  t.end();
  assert.ok(filled <= 48 * 21, "silence was put in: " + filled);
  assert.ok(Math.abs(t.r.written / 48 - (600120 + 20)) < 40, String(t.r.written / 48 - 600140));
});

test("sound that only wobbles is kept exactly as it came", () => {
  const t = recorder();
  // Its times jump about by up to 20 ms; every sample is a different number.
  let k = 0;
  const real = t.r.sound.bind(t.r);
  t.r.sound = (d) => real(Object.assign({}, d, { copyTo: (to) => { for (let i = 0; i < to.length; i++) to[i] = Math.fround(((k + i) % 4001) / 5000 + 0.1); k += to.length; } }));
  for (let i = 0; i < 1500; i++) t.give(i * 10 + (i % 7) * 3, 480, 0.5);
  t.end();
  const heard = t.r.out.slice(t.r.stats.filled);
  assert.equal(heard.length, 1500 * 480);
  assert.ok(heard.every((x, i) => x === Math.fround((i % 4001) / 5000 + 0.1)));
});

test("a pause is left out", () => {
  const t = recorder();
  for (let i = 0; i < 100; i++) t.give(i * 10, 480, 0.5);
  t.at(1000); t.r.pause();
  for (let i = 100; i < 400; i++) t.give(i * 10, 480, 0.9);
  t.at(4000); t.r.resume();
  for (let i = 400; i < 500; i++) t.give(i * 10, 480, 0.5);
  t.end();
  assert.ok(Math.abs(t.r.written / 48 - 2020) < 45, String(t.r.written / 48));
});

test("44.1 kHz sound keeps its length and level", () => {
  const t = recorder();
  for (let i = 0; i < 300; i++) t.give(i * 10, 441, 0.5, 44100);
  t.end();
  assert.ok(Math.abs(t.r.written / 48 - 3020) < 15, String(t.r.written / 48));
  assert.ok(t.r.out.slice(2000).every((x) => Math.abs(x - 0.5) < 1e-6));
});

test("the file's boxes fit together", () => {
  const boxes = (b) => {
    const v = new DataView(b.buffer, b.byteOffset, b.length), out = [];
    for (let p = 0; p < b.length;) {
      const n = v.getUint32(p);
      assert.ok(n >= 8 && p + n <= b.length, "a box runs past its end");
      out.push([String.fromCharCode(...b.subarray(p + 4, p + 8)), b.subarray(p + 8, p + n), p]);
      p += n;
    }
    return out;
  };
  const head = initSegment({ width: 1920, height: 1080, description: Uint8Array.of(1, 100, 0, 42) }, { rate: 48000, channels: 2, bitrate: 192000, description: [0x11, 0x90] });
  assert.deepEqual(boxes(head).map((b) => b[0]), ["ftyp", "moov"]);
  assert.deepEqual(boxes(boxes(head)[1][1]).map((b) => b[0]), ["mvhd", "trak", "trak", "mvex"]);
  const s = (n, v) => ({ data: new Uint8Array(n).fill(v), dur: 3000, key: true });
  const [moof, mdat] = fragment(1, [{ id: 1, base: 0, samples: [s(5, 1), s(7, 1)] }, { id: 2, base: 0, samples: [s(3, 2)] }]);
  const trafs = boxes(boxes(moof)[0][1]).filter((b) => b[0] === "traf");
  const all = new Uint8Array([...moof, ...mdat]);
  // Each track's offset points at its own first byte.
  trafs.forEach((t, i) => {
    const run = boxes(t[1]).find((b) => b[0] === "trun")[1];
    const at = new DataView(run.buffer, run.byteOffset).getUint32(8);
    assert.equal(all[at], i + 1);
    assert.equal(all[at - 1] === i + 1, false);
  });
});
