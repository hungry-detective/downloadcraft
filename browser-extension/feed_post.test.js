// The phone browser's feed_post.js: the post of the video on the screen.
const { test } = require("node:test");
const assert = require("node:assert");
const fs = require("fs");
const vm = require("vm");
const file = __dirname + "/../android/app/src/main/assets/feed_post.js";
const el = (o) => ({ attrs: {}, links: [], videos: 1, paused: true, box: { top: 0, bottom: 0, width: 0, height: 0 }, parentElement: null,
  getAttribute(n) { return this.attrs[n] || null; },
  getBoundingClientRect() { return this.box; },
  querySelectorAll(q) { return q.startsWith("a[") ? this.links.map((href) => ({ href })) : Array(this.videos).fill(0); }, ...o });
const run = (videos) => vm.runInNewContext(fs.readFileSync(file, "utf8"), { document: { querySelectorAll: () => videos }, window: { innerHeight: 800 } });
const at = (top) => ({ top, bottom: top + 300, width: 360, height: 300 });

test("the video in the middle is taken, by its post's link", () => {
  const a = el({ box: at(-250), parentElement: el({ links: ["https://m.facebook.com/reel/111111111/"] }) });
  const b = el({ box: at(260), parentElement: el({ links: ["https://m.facebook.com/user", "https://m.facebook.com/x/videos/title/222222222/?a=1"] }) });
  assert.strictEqual(run([a, b]), "https://www.facebook.com/watch/?v=222222222");
});
test("a number the page keeps on the video is enough", () => {
  assert.strictEqual(run([el({ box: at(200), parentElement: el({ attrs: { "data-store": '{"videoID":"333333333"}' } }) })]), "https://www.facebook.com/watch/?v=333333333");
});
test("never another video's link", () => {
  assert.strictEqual(run([el({ box: at(200), parentElement: el({ videos: 3, links: ["https://m.facebook.com/reel/444444444/"] }) })]), "");
  assert.strictEqual(run([]), "");
});
