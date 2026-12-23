// After the extension reloads, every open tab gets the new page script, also
// when one of them is asleep and never answers.
const test = require("node:test");
const assert = require("node:assert");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");

const src = fs.readFileSync(path.join(__dirname, "background.js"), "utf8");
const from = src.indexOf("async function refreshOpenTabs() {");
const to = src.indexOf("// Runs in the page (scripting.executeScript)", from);

test("a sleeping tab does not hold up the others", async () => {
  assert.ok(from > 0 && to > from);
  const asked = [], done = [];
  const api = {
    tabs: { query: async () => [{ id: 1 }, { id: 2, discarded: true }, { id: 3 }, { id: 4, active: true }] },
    scripting: {
      executeScript: ({ target, files }) => {
        if (files[0] === "rank.js") asked.push(target.tabId);
        if (target.tabId === 1) return new Promise(() => {}); // frozen
        if (files[0] === "page-hook.js") done.push(target.tabId);
        return Promise.resolve([]);
      },
    },
  };
  const ctx = vm.createContext({ api });
  vm.runInContext(src.slice(from, to), ctx);
  ctx.refreshOpenTabs();
  await new Promise((r) => setTimeout(r, 20));
  assert.deepStrictEqual(asked, [4, 1, 3]);
  assert.deepStrictEqual(done.sort(), [3, 4]);
});
