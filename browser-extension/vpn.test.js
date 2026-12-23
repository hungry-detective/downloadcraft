"use strict";
// A VPN add-on's proxy that turns the app away (issue #60).
const test = require("node:test");
const assert = require("node:assert");
const fs = require("fs");
const path = require("path");
const vm = require("vm");
const source = fs.readFileSync(path.join(__dirname, "background.js"), "utf8");
const from = source.indexOf("// ---- a proxy only the browser may use");
const to = source.indexOf("// ---- end: a proxy only the browser may use");

test("a proxy that asked for a sign-in keeps later downloads in the browser", () => {
  assert.ok(from > 0 && to > from);
  const ctx = { Date, Map, String };
  vm.createContext(ctx);
  vm.runInContext(source.slice(from, to) + "\nthis.t = { proxySignIn, onlyBrowserProxy, signInProxies };", ctx);
  const { proxySignIn, onlyBrowserProxy, signInProxies } = ctx.t;
  assert.ok(proxySignIn("the proxy asks for a sign-in that the app does not have. A VPN add-on..."));
  assert.ok(proxySignIn("client error (Connect): tunnel error: proxy authorization required"));
  assert.ok(!proxySignIn("server refused (403 Forbidden)"));
  assert.ok(!proxySignIn(undefined));
  assert.ok(!onlyBrowserProxy("https://vpn.example:89"));
  signInProxies.set("https://vpn.example:89", Date.now());
  assert.ok(onlyBrowserProxy("https://vpn.example:89"));
  assert.ok(!onlyBrowserProxy("https://other.example:89"));
  assert.ok(!onlyBrowserProxy(""));
  signInProxies.set("https://vpn.example:89", Date.now() - 7 * 3600 * 1000);
  assert.ok(!onlyBrowserProxy("https://vpn.example:89"));
});

test("both ways of taking a download ask first", () => {
  assert.match(source, /if \(onlyBrowserProxy\(ctx\.proxy\)\) return;/);
  assert.match(source, /onlyBrowserProxy\(DCBridge\.browserContext\(details\.url\)\.proxy\)\) return \{\};/);
});
