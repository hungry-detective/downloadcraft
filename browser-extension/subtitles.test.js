// The subtitle files a player loaded go along with its video.
const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("fs");
const vm = require("vm");
const src = fs.readFileSync(__dirname + "/background.js", "utf8");
const from = src.indexOf("function subtitlesFor");
const box = { JSON, String };
vm.createContext(box);
vm.runInContext(src.slice(from, src.indexOf("function withSubtitles")), box);
const get = (url, lists) => JSON.parse(JSON.stringify(box.subtitlesFor(url, lists)));

test("a video gets the subtitles of its own tab, not a time line's pictures", () => {
  const tab = [
    { url: "https://c.d/m.m3u8", kind: "playlist" },
    { url: "https://c.d/subs/en.vtt", kind: "subtitle" },
    { url: "https://c.d/thumbs/a.vtt", kind: "subtitle" },
    { url: "https://c.d/s/seg-0012.vtt", kind: "subtitle" },
  ];
  const other = [{ url: "https://x.y/v.mp4", kind: "file" }, { url: "https://x.y/fr.vtt", kind: "subtitle" }];
  assert.deepStrictEqual(get("https://c.d/m.m3u8", [other, tab]), [["https://c.d/subs/en.vtt", ""]]);
  assert.deepStrictEqual(get("https://nowhere/v.mp4", [other, tab]), []);
});

test("a long list stays below what the app takes", () => {
  const tab = [{ url: "https://c.d/v.mp4", kind: "file" }];
  for (let i = 0; i < 30; i++) tab.push({ url: "https://c.d/" + "x".repeat(400) + i + "en.vtt", kind: "subtitle" });
  assert.ok(JSON.stringify(get("https://c.d/v.mp4", [tab])).length < 4096);
});
