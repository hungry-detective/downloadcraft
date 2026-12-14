// Static popup text in the browser's language (_locales); English stays
// when a language has no entry.
try {
  document.querySelectorAll("[data-i18n]").forEach((el) => {
    const m = chrome.i18n && chrome.i18n.getMessage(el.getAttribute("data-i18n"));
    if (!m) return;
    // Replace only the text: elements inside (the Videos tab's counter)
    // must stay, the list code fills them.
    const text = [...el.childNodes].find((n) => n.nodeType === 3 && n.nodeValue.trim());
    if (text) text.nodeValue = m;
    else if (!el.children.length) el.textContent = m;
  });
} catch (e) { /* keep English */ }

const $ = (id) => document.getElementById(id);

// Promise-style calls (`await api.*` below) work in both engines: Firefox
// exposes the promise-returning `browser` namespace, Chrome only `chrome`
// (promise-capable under MV3). Callback-style calls keep using `chrome`.
const api = (typeof browser !== "undefined" && browser.runtime) ? browser : chrome;
const R = (typeof DCRank !== "undefined") ? DCRank : null;

// ---------- theme: the app's Light / Dark / System choice ----------
function applyTheme(appTheme) {
  let mode = appTheme;
  if (mode !== "light" && mode !== "dark") {
    mode = window.matchMedia && window.matchMedia("(prefers-color-scheme: light)").matches ? "light" : "dark";
  }
  const T = R ? R.panelTokens(mode) : null;
  if (!T) return;
  const css = document.documentElement.style;
  css.setProperty("--bg", T.bg);
  css.setProperty("--card", T.card);
  css.setProperty("--hover", T.hover);
  css.setProperty("--line", T.border);
  css.setProperty("--text", T.text);
  css.setProperty("--dim", T.dim);
  css.setProperty("--muted", T.muted);
  css.setProperty("--accent", T.accent);
  css.setProperty("--accent-soft", T.accentLight);
  css.setProperty("--thumb", T.thumbBg);
  css.setProperty("--ok", mode === "light" ? "#15803d" : "#22c55e");
  css.setProperty("--bad", mode === "light" ? "#b91c1c" : "#ef4444");
  css.setProperty("--warn", mode === "light" ? "#b45309" : "#f59e0b");
  document.documentElement.style.colorScheme = mode;
}
chrome.storage.local.get({ appTheme: "system" }, (r) => applyTheme(r && r.appTheme));
chrome.storage.onChanged.addListener((ch, area) => {
  if (area === "local" && ch.appTheme) applyTheme(ch.appTheme.newValue);
});

function status(text, kind) {
  const el = $("status");
  el.textContent = text || "";
  el.className = kind || "";
}

// Per-viewer conveniences (which tab, which sections are folded).
const prefs = (() => {
  try { return JSON.parse(localStorage.getItem("dcPopup") || "{}"); } catch (e) { return {}; }
})();
const savePrefs = () => { try { localStorage.setItem("dcPopup", JSON.stringify(prefs)); } catch (e) { /* private window */ } };

let hostOk = false;
// Re-renders the Videos tab with what was last found (filters, state changes).
let lastRender = null;
let filterKind = prefs.filter || "all";
// 🗑 Clear: cards hidden for this tab and page until ⟳ Rescan (or the page
// changes). Kept in session storage, so reopening the popup keeps them gone.
let hidden = { key: "", keys: new Set() };
let shownKeys = [];
async function loadHidden(tab) {
  hidden = { key: tab && tab.id !== undefined ? `hidden:${tab.id}` : "", keys: new Set(), url: (tab && tab.url) || "" };
  if (!hidden.key || !chrome.storage.session) return;
  try {
    const got = (await chrome.storage.session.get(hidden.key))[hidden.key];
    if (got && got.url === hidden.url) hidden.keys = new Set(got.keys || []);
  } catch (e) { /* session storage unavailable */ }
}
async function saveHidden() {
  if (!hidden.key || !chrome.storage.session) return;
  try {
    if (hidden.keys.size) await chrome.storage.session.set({ [hidden.key]: { url: hidden.url, keys: [...hidden.keys] } });
    else await chrome.storage.session.remove(hidden.key);
  } catch (e) { /* ignore */ }
}

// ---------- tabs ----------
let pollTimer = 0;
function showTab(which) {
  for (const [t, v] of [["Videos", "viewVideos"], ["Downloads", "viewDownloads"], ["Design", "viewDesign"], ["Settings", "viewSettings"]]) {
    $("tab" + t).classList.toggle("on", which === t.toLowerCase());
    $(v).hidden = which !== t.toLowerCase();
  }
  clearInterval(pollTimer);
  if (which === "downloads") {
    renderDownloads();
    pollTimer = setInterval(renderDownloads, 1000);
  }
  prefs.tab = which;
  savePrefs();
}
$("tabVideos").onclick = () => showTab("videos");
$("tabDownloads").onclick = () => showTab("downloads");
$("tabDesign").onclick = () => showTab("design");
$("tabSettings").onclick = () => showTab("settings");

// ---------- settings + toolbar state ----------
function setToolState(auto, detect) {
  $("autoBtn").classList.toggle("on", !!auto);
  $("autoBtn").title = auto ? "Browser downloads go to the app automatically (on)" : "Send the browser's downloads to the app automatically (off)";
  $("detectBtn").classList.toggle("off", detect === false);
  $("detectBtn").title = detect === false ? "Video detection is off — click to turn it on" : "Video detection is on — click to turn it off";
}
chrome.runtime.sendMessage({ type: "getState" }, (res) => {
  if (chrome.runtime.lastError || !res) {
    $("conn").textContent = "Extension error";
    $("conn").className = "conn bad";
    status("Extension background unreachable — reload the extension.", "bad");
    return;
  }
  hostOk = !!res.hostOk;
  $("conn").textContent = res.hostOk ? "App connected" : "Browser only";
  $("conn").className = res.hostOk ? "conn ok" : "conn bad";
  $("conn").title = res.hostOk ? "Download Craft is ready" : (res.hostError || "Download Craft is not running — videos can still be downloaded in the browser.");
  $("auto").checked = !!res.autoCapture;
  $("detect").checked = res.detection !== false;
  $("deep").checked = res.deepDetect !== false;
  $("hideUI").checked = !!res.hideBrowserUI;
  $("hideUI").disabled = !(res.downloadUI && res.downloadUI.supported);
  if (res.minSizeKB !== undefined) $("minSize").value = String(res.minSizeKB);
  if (typeof res.blockHosts === "string") $("block").value = res.blockHosts;
  setToolState(res.autoCapture, res.detection);
  if (res.fallbackError) status("Browser re-download failed: " + res.fallbackError, "bad");
  if (lastRender) lastRender();
});

const setAuto = (v) => { $("auto").checked = v; setToolState(v, $("detect").checked); chrome.runtime.sendMessage({ type: "setAuto", value: v }); };
const setDetect = (v) => { $("detect").checked = v; setToolState($("auto").checked, v); chrome.runtime.sendMessage({ type: "setDetection", value: v }); };
$("auto").onchange = () => setAuto($("auto").checked);
$("detect").onchange = () => setDetect($("detect").checked);
$("autoBtn").onclick = () => setAuto(!$("auto").checked);
$("detectBtn").onclick = () => setDetect(!$("detect").checked);
$("deep").onchange = () => chrome.runtime.sendMessage({ type: "setDeepDetect", value: $("deep").checked });
// One click in the last-picked quality (the page's video buttons read it).
try {
  chrome.storage.local.get({ oneClickQuality: true }, (r) => { if (!chrome.runtime.lastError) $("oneClick").checked = !r || r.oneClickQuality !== false; });
} catch (e) { /* stays unchecked */ }
$("oneClick").onchange = () => { try { chrome.storage.local.set({ oneClickQuality: $("oneClick").checked }); } catch (e) {} };
try {
  chrome.storage.local.get({ smallButton: false }, (r) => { if (!chrome.runtime.lastError) $("small").checked = !!(r && r.smallButton === true); });
} catch (e) { /* ignore */ }
$("small").onchange = () => { try { chrome.storage.local.set({ smallButton: $("small").checked }); } catch (e) {} };

// ---- Design: the small download button's look (smallStyle), one tile
// per look with a moving preview. Picking one turns the small button on. ----
const ARROW = '<svg class="a" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="3" stroke-linecap="round" stroke-linejoin="round"><path d="M12 6v12M7 13l5 5 5-5"/></svg>';
const SMALL_LOOKS = [
  ["ring", "Ring", `<span class="pv ring">${ARROW}</span>`],
  ["bubble", "Bubble", `<span class="pv bubble">${ARROW}</span>`],
  ["tray", "Tray", `<span class="pv tray">${ARROW}<i></i></span>`],
  ["progress", "Progress", `<span class="pv progress"><svg class="pr" width="28" height="28" viewBox="0 0 28 28"><circle cx="14" cy="14" r="11.5" fill="none" stroke="#2b3340" stroke-width="2.5"/><circle cx="14" cy="14" r="11.5" fill="none" stroke="#3b82f6" stroke-width="2.5" stroke-linecap="round" stroke-dasharray="72.3" stroke-dashoffset="54" transform="rotate(-90 14 14)"/></svg>${ARROW}</span>`],
  ["dot", "Dot", `<span class="pv dot">${ARROW}</span>`],
  ["badge", "Quality", `<span class="pv badge">${ARROW}<span>1080p</span></span>`],
];
(() => {
  const wrap = $("smallStyles");
  if (!wrap) return;
  const mark = (k) => [...wrap.children].forEach((t) => t.classList.toggle("on", t.dataset.k === k));
  for (const [k, label, html] of SMALL_LOOKS) {
    const t = document.createElement("button");
    t.type = "button"; t.className = "sl"; t.dataset.k = k; t.title = label;
    t.innerHTML = `<span class="stage">${html}</span><span class="nm">${label}</span>`;
    t.onclick = () => {
      mark(k);
      $("small").checked = true;
      try { chrome.storage.local.set({ smallStyle: k, smallButton: true }); } catch (e) { /* this popup only */ }
    };
    wrap.appendChild(t);
  }
  try {
    chrome.storage.local.get({ smallStyle: "ring" }, (r) => { mark((r && r.smallStyle) || "ring"); });
  } catch (e) { mark("ring"); }
})();

// ---- Design: how the video list looks (one class on <body>), with a live
// sample card under the choices. Saved as popupDesign. ----
const DESIGNS = [
  ["classic", "Classic", '<rect x="1" y="3" width="12" height="8" rx="1.5"/><path d="M16 4h17M16 8h12M1 15h12M16 15h17M16 19h12"/>'],
  ["compact", "Compact", '<rect x="1" y="2" width="7" height="4" rx="1"/><path d="M11 4h22"/><rect x="1" y="9" width="7" height="4" rx="1"/><path d="M11 11h22"/><rect x="1" y="16" width="7" height="4" rx="1"/><path d="M11 18h22"/>'],
  ["hero", "Now playing", '<rect x="1" y="1" width="32" height="12" rx="1.5"/><path d="M1 17h32M1 21h20"/>'],
  ["chips", "Chips", '<rect x="1" y="3" width="10" height="6" rx="3"/><rect x="13" y="3" width="10" height="6" rx="3"/><rect x="25" y="3" width="8" height="6" rx="3"/><path d="M1 15h32M1 19h22"/>'],
];
function applyDesign(name) {
  const known = DESIGNS.some(([k]) => k === name) ? name : "hero";
  DESIGNS.forEach(([k]) => document.body.classList.toggle("d-" + k, k === known && k !== "classic"));
  [...document.querySelectorAll(".design")].forEach((b) => b.classList.toggle("on", b.dataset.d === known));
  return known;
}
function designSample() {
  const box = $("designPreview");
  if (!box) return;
  box.textContent = "";
  const sample = {
    title: "Sample video: how a card looks in this design", thumb: "", dur: 754, tag: "YOUTUBE", page: "", link: "",
    options: [
      { label: "1080p · MP4 + audio", size: 0, h: 1080, msg: null, browser: null },
      { label: "720p · MP4 + audio", size: 0, h: 720, msg: null, browser: null },
      { label: "Audio · M4A", size: 0, h: -1, msg: null, browser: null },
    ],
  };
  const a = card({ ...sample }, "app");
  const b = card({ ...sample, title: "Another video on the page", dur: 95, tag: "STREAM" }, "app");
  if (a) { a.classList.add("first"); box.appendChild(a); }
  if (b) box.appendChild(b);
}
(() => {
  const wrap = $("designs");
  if (!wrap) return;
  for (const [k, label, icon] of DESIGNS) {
    const b = document.createElement("button");
    b.className = "design"; b.dataset.d = k; b.type = "button";
    b.innerHTML = `<svg viewBox="0 0 34 22" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round">${icon}</svg>`;
    b.appendChild(document.createTextNode(label));
    b.onclick = () => {
      const d = applyDesign(k);
      try { chrome.storage.local.set({ popupDesign: d }); } catch (e) { /* this popup only */ }
    };
    wrap.appendChild(b);
  }
  // "Now playing" unless the user picked another design.
  chrome.storage.local.get({ popupDesign: "hero" }, (r) => { applyDesign((r && r.popupDesign) || "hero"); designSample(); });
})();
$("hideUI").onchange = () => {
  chrome.runtime.sendMessage({ type: "setBrowserUI", value: $("hideUI").checked }, (res) => {
    status(res && res.ok ? "Browser download UI preference saved" : "This browser could not change its download UI.", res && res.ok ? "ok" : "bad");
  });
};
$("saveFilters").onclick = () => {
  chrome.runtime.sendMessage({ type: "setFilters", minSizeKB: $("minSize").value.trim(), blockHosts: $("block").value.trim() }, (res) => {
    if (chrome.runtime.lastError || !res) status("Extension background unreachable.", "bad");
    else status(res.ok ? "Filters saved ✓" : ("Could not save filters. " + (res.error || "")), res.ok ? "ok" : "bad");
  });
};
$("restoreVideoButtons").onclick = async () => {
  try {
    const [tab] = await api.tabs.query({ active: true, currentWindow: true });
    if (!tab || !tab.id) throw new Error("No active page");
    // Omit frameId so embedded Vimeo and other players receive it too.
    await api.tabs.sendMessage(tab.id, { type: "restoreVideoButtons" });
    status("Video download buttons restored.", "ok");
  } catch (e) { status("Reload this page, then try again.", "bad"); }
};
$("pauseBtn").onclick = () => {
  chrome.runtime.sendMessage({ type: "appControl", action: "pause_all" }, (res) => {
    status(res && res.ok ? "Paused every download in the app" : "The app is not running.", res && res.ok ? "ok" : "bad");
  });
};

// ---------- sending ----------
function send(msg) {
  chrome.runtime.sendMessage(msg, (res) => {
    if (chrome.runtime.lastError || !res) status("App not reachable — open Download Craft, or use Download in browser.", "bad");
    else status(res.ok ? "Sent to Download Craft ✓" : ("Not sent. " + (res.error || "")), res.ok ? "ok" : "bad");
  });
}
function sendBrowser(job) {
  chrome.runtime.sendMessage({ type: "browserDownload", ...job }, (res) => {
    if (chrome.runtime.lastError || !res) status("Extension background unreachable.", "bad");
    else if (res.ok) { status("Downloading in the browser — see the Downloads tab", "ok"); updateDlCount(); }
    else status("Could not start: " + (res.error || "unknown error"), "bad");
  });
}
$("send").onclick = () => {
  const url = $("url").value.trim();
  if (!url) return;
  if (!/^https?:\/\//i.test(url) || url.length > 4000) {
    status("Only http(s) links up to 4000 chars can be sent.", "bad");
    return;
  }
  if (hostOk) send({ type: "download", url });
  else sendBrowser({ url, filename: "" });
};

// ---------- building cards ----------
function fmtSize(n) {
  if (!n || n <= 0) return "";
  const u = ["B", "KB", "MB", "GB"];
  let v = n, i = 0;
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++; }
  return i === 0 ? `${n} ${u[i]}` : `${v.toFixed(v >= 100 ? 0 : 1)} ${u[i]}`;
}
const fmtDur = (s) => (R ? R.fmtDur(s) : "");
const safeName = (s, ext = ".mp4") => {
  // "Title: Subtitle" reads as "Title - Subtitle" (no colons in file names).
  const base = String(s || "video").replace(/\s*:\s+/g, " - ").replace(/[<>:"/\\|?*]/g, "_").trim().slice(0, 120) || "video";
  return base.toLowerCase().endsWith(ext) ? base : base + ext;
};
// `v.title` comes from content.js, which already prefers authoritative
// player metadata over page chrome, so trust it here: only a missing title
// falls back to the video id.
const youtubeStem = (title, id) => {
  const t = String(title || "").replace(/\s+/g, " ").trim();
  const clean = t || (id ? `youtube_${id}` : "youtube_video");
  return safeName(clean).replace(/\.mp4$/i, "");
};
const contOf = (mime) => String(mime || "").split(";")[0].split("/")[1] || "mp4";
const tagOf = (url, mime) => {
  const m = String(mime || "").toLowerCase();
  if (/dash/.test(m) || /\.mpd(\?|$)/i.test(url)) return "DASH";
  if (/mpegurl/.test(m) || /\.m3u8(\?|$)/i.test(url)) return "HLS";
  if (m.startsWith("audio/")) return "AUDIO";
  const ext = (R ? R.extOf(url) : "") || contOf(m);
  return (ext || "file").toUpperCase().slice(0, 5);
};

const SVG = {
  down: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4v11M7 10l5 5 5-5M5 20h14"/></svg>',
  dots: '<svg viewBox="0 0 24 24" width="16" height="16" fill="currentColor"><circle cx="12" cy="5" r="1.8"/><circle cx="12" cy="12" r="1.8"/><circle cx="12" cy="19" r="1.8"/></svg>',
  play: '<svg viewBox="0 0 24 24" width="22" height="22" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>',
  chev: '<svg viewBox="0 0 24 24" width="14" height="14" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"><path d="M6 9l6 6 6-6"/></svg>',
  x: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round"><path d="M6 6l12 12M18 6L6 18"/></svg>',
  folder: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linejoin="round"><path d="M3 7h6l2 2h10v10H3z"/></svg>',
  open: '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M8 5v14l11-7z"/></svg>',
  pause: '<svg viewBox="0 0 24 24" fill="currentColor"><rect x="6" y="5" width="4" height="14" rx="1"/><rect x="14" y="5" width="4" height="14" rx="1"/></svg>',
  trash: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2.2" stroke-linecap="round"><path d="M4 7h16M6 7l1 13h10l1-13M9 7V4h6v3"/></svg>',
};

let openMenu = null;
// The quality last downloaded ("720p"), shared with the page's button.
let prefQ = "";
document.addEventListener("click", () => { if (openMenu) { openMenu.remove(); openMenu = null; } });

// item: { title, thumb, dur, tag, link, page, kind, options: [opt] }
// opt: { label, size, approx, url, pairUrl, msg (to the app), browser (job) }
// mode "app": every option, sent to the app; "browser": only options the
// browser can fetch itself (a page link only the app can resolve is left out).
function card(item, mode) {
  // In the browser section a quality the browser cannot fetch itself stays
  // listed (greyed, "needs app") so it is clear why it cannot be saved here.
  const options = item.options;
  // YouTube cannot be saved by the browser itself: its card stays in the
  // browser section, but hands the video to the app.
  const viaApp = mode === "browser" && (item.tag === "YOUTUBE" || item.viaApp);
  if (mode === "browser" && !viaApp && !options.some((o) => o.browser)) return null;
  const el = document.createElement("div");
  el.className = "card";
  const th = document.createElement("div");
  th.className = "thumb";
  if (item.thumb && /^(https?:\/\/|data:image\/)/i.test(item.thumb)) {
    const im = document.createElement("img");
    im.src = item.thumb; im.loading = "lazy"; im.alt = "";
    // A blurred copy fills the space around a picture that does not fill
    // the frame (the Now playing card shows the whole picture).
    const bg = document.createElement("img");
    bg.className = "bgblur"; bg.src = item.thumb; bg.loading = "lazy"; bg.alt = ""; bg.setAttribute("aria-hidden", "true");
    im.onerror = () => { im.remove(); bg.remove(); };
    th.append(bg, im);
  } else {
    const ph = document.createElement("div");
    ph.className = "ph"; ph.innerHTML = SVG.play;
    th.appendChild(ph);
  }
  const d = fmtDur(item.dur);
  if (d) { const s = document.createElement("span"); s.className = "dur"; s.textContent = d; th.appendChild(s); }

  const body = document.createElement("div");
  body.className = "body";
  const title = document.createElement("div");
  title.className = "title"; title.textContent = item.title || "Video"; title.title = item.title || "";
  const meta = document.createElement("div");
  meta.className = "meta";
  const tag = document.createElement("span");
  tag.className = "tag"; tag.textContent = item.tag || "VIDEO";
  const size = document.createElement("span");
  const queued = document.createElement("span");
  queued.className = "queued";
  meta.append(tag, size, queued);

  const row = document.createElement("div");
  row.className = "row";
  const sel = document.createElement("select");
  // Each choice with its resolution (when the name has none) and size, so
  // the list says what each file is ("720p · MP4 · 12.3 MB").
  const optText = (o) => {
    let t = String(o.label || "");
    if (o.h > 0 && !/\d{3,4}p/i.test(t)) t = `${o.h}p · ${t}`;
    if (o.size > 0) t += ` · ${o.approx ? "~" : ""}${fmtSize(o.size)}`;
    if (mode === "browser" && !viaApp && !o.browser) t += " — needs app";
    return t;
  };
  options.forEach((o, i) => {
    const op = document.createElement("option");
    op.value = String(i);
    op.textContent = optText(o);
    if (mode === "browser" && !viaApp && !o.browser) op.disabled = true;
    sel.appendChild(op);
  });
  if (mode === "browser" && !viaApp) sel.value = String(options.findIndex((o) => o.browser));
  // The quality downloaded last time (720p, 1080p…), the same choice the
  // page's own button remembers: the nearest one at or under it.
  const hOf = (o) => o.h || parseInt((String(o.label).match(/(\d{3,4})p\b/) || [])[1], 10) || 0;
  if (prefQ && R && R.pickHeight) {
    const ok = (o) => !(mode === "browser" && !viaApp && !o.browser);
    const i = R.pickHeight(options.map((o) => (ok(o) ? hOf(o) : 0)), prefQ);
    if (i >= 0) sel.value = String(i);
  }
  if (options.length < 2) sel.disabled = true;
  const showSize = () => {
    const o = options[Number(sel.value)] || {};
    // Sizes measured after the card was drawn reach the list too.
    [...sel.options].forEach((op, i) => { const t = options[i] ? optText(options[i]) : op.textContent; if (op.textContent !== t) op.textContent = t; });
    // A stream (HLS/DASH) has no size until it is downloaded: say how long
    // it is instead, as IDM does.
    size.textContent = o.size > 0 ? (o.approx ? "~" : "") + fmtSize(o.size) : (d ? `⏱ ${d}` : "");
    size.title = o.size > 0 ? "" : (d ? "Length — streams have no size until downloaded" : "");
    queued.textContent = mode === "app" && o.queued ? "✓ Queued" : "";
  };
  sel.onchange = showSize;
  (item.refresh = item.refresh || []).push(showSize);
  const dl = document.createElement("button");
  const inBrowser = mode === "browser" && !viaApp;
  dl.className = inBrowser ? "dl br" : "dl";
  dl.innerHTML = SVG.down + `<span>${inBrowser ? "Save" : viaApp ? "Use app" : "Download"}</span>`;
  dl.title = inBrowser ? "Download in this browser — no app needed"
    : viaApp ? "YouTube only lets the app download it — hands this quality to Download Craft"
    : "Download with Download Craft";
  // DRM files are listed (so it is clear why) but never downloaded: their
  // bytes are encrypted and a saved copy has no picture or sound.
  const drmBlock = () => {
    const o = options[Number(sel.value)] || {};
    dl.disabled = !!o.drm;
    dl.style.opacity = o.drm ? ".45" : "";
    dl.style.cursor = o.drm ? "not-allowed" : "";
    if (o.drm) dl.title = "DRM-protected — this video can't be downloaded (a saved copy would have no picture or sound)";
    tag.textContent = o.drm ? "DRM" : (item.tag || "VIDEO");
  };
  sel.addEventListener("change", drmBlock);
  dl.onclick = () => {
    const o = options[Number(sel.value)];
    if (!o || o.drm) return;
    const h = hOf(o);
    if (h > 0) { prefQ = `${h}p`; try { chrome.storage.local.set({ dcQuality: prefQ }); } catch (e) { /* this popup only */ } }
    if (inBrowser) sendBrowser({ ...o.browser, title: item.title, pageUrl: item.page });
    else send(o.msg);
  };
  const more = document.createElement("button");
  more.className = "more"; more.innerHTML = SVG.dots; more.title = "More";
  more.onclick = (ev) => {
    ev.stopPropagation();
    if (openMenu) { openMenu.remove(); openMenu = null; return; }
    const o = options[Number(sel.value)] || {};
    const link = o.url || item.link;
    const m = document.createElement("div");
    m.className = "menu";
    const add = (label, fn) => { const b = document.createElement("button"); b.textContent = label; b.onclick = (e) => { e.stopPropagation(); fn(); m.remove(); openMenu = null; }; m.appendChild(b); };
    if (link) add("Copy link", async () => { try { await navigator.clipboard.writeText(link); status("Link copied", "ok"); } catch (e) { status("Could not copy", "bad"); } });
    if (link) add("Open link in new tab", () => api.tabs.create({ url: link }));
    if (mode === "app" && o.browser) add("Download in browser instead", () => sendBrowser({ ...o.browser, title: item.title, pageUrl: item.page }));
    if (inBrowser) add("Send to Download Craft instead", () => send(o.msg));
    if (item.page && mode === "app") add("Send page link instead", () => send({ type: "download", url: item.page, pageUrl: item.page }));
    more.appendChild(m);
    openMenu = m;
    // No room below inside the scrolling list (the last card, or the big
    // "Now playing" card): open upward instead of being cut off.
    try {
      const box = (more.closest(".view") || document.body).getBoundingClientRect();
      const r = m.getBoundingClientRect();
      if (r.bottom > box.bottom - 4 && r.height + 36 < more.getBoundingClientRect().top - box.top) m.classList.add("up");
    } catch (e) { /* stays below */ }
  };
  row.append(sel, dl, more);
  // "Quality chips" design: the same choices as buttons (the list stays,
  // hidden, and stays the one source of the choice).
  const chips = document.createElement("div");
  chips.className = "chips";
  const syncChips = () => { [...chips.children].forEach((c) => c.classList.toggle("on", c.dataset.i === sel.value)); };
  options.forEach((o, i) => {
    const c = document.createElement("button");
    c.className = "chip"; c.dataset.i = String(i);
    // "1080p · 89.7 MB": the quality and its size (the format is the same
    // for every choice, and the label is shown whole on hover).
    c.textContent = String(o.label).replace(/ · (MP4|WEBM|M4A)( \+ audio)?(?= · |$)/gi, "");
    c.title = o.label;
    if (sel.options[i] && sel.options[i].disabled) c.disabled = true;
    c.onclick = (e) => { e.stopPropagation(); if (c.disabled) return; sel.value = String(i); sel.dispatchEvent(new Event("change")); };
    chips.appendChild(c);
  });
  sel.addEventListener("change", syncChips);
  syncChips();
  chips.classList.toggle("short", [...chips.children].every((c) => c.textContent.length <= 8));
  body.append(title, meta, chips, row);
  if (viaApp) {
    const hint = document.createElement("div");
    hint.className = "meta";
    hint.textContent = item.tag === "YOUTUBE"
      ? "YouTube refuses downloads made by the browser itself (its links only work inside YouTube's player). The app downloads it — it starts on its own."
      : "This site sends its videos in pieces the browser cannot join. The app downloads the whole video with its sound — it starts on its own.";
    body.appendChild(hint);
  }
  el.append(th, body);
  showSize();
  drmBlock();
  return el;
}

// The browser job for a direct URL (plain file, pair or stream).
const browserJob = (url, filename, extra) => (url && /^https?:\/\//i.test(url) ? { url, filename, ...(extra || {}) } : null);

// A YouTube video from the page's player data: every quality in one select.
function youtubeItem(v, pageUrl) {
  const page = v.pageUrl || pageUrl;
  const stem = youtubeStem(v.title, v.videoId);
  const best = (arr) => (arr || []).slice().sort((a, b) => {
    // By bitrate (`br`): YouTube's audio labels are "MEDIUM"/"LOW".
    const bn = (x) => Number(x.br) > 0 ? Number(x.br) : (parseInt((String(x.label || "").match(/(\d+)k/) || [0, 0])[1], 10) * 1000 || 0);
    return bn(b) - bn(a);
  })[0] || null;
  const bestA = best(v.audio);
  const opts = [];
  const height = (l) => parseInt(String(l || "").match(/^(\d+)/) ? String(l).match(/^(\d+)/)[1] : "0", 10) || 0;
  const pushStream = (st, kind) => {
    const pair = kind === "v" && bestA && bestA.url && bestA.url !== st.url ? { url: bestA.url, mime: bestA.mime } : null;
    const ext = /webm/i.test(st.mime || "") ? ".webm" : (kind === "a" ? ".m4a" : ".mp4");
    const name = kind === "a" ? `${stem} [audio]${ext}` : kind === "v" || st.ciphered ? `${stem} [${st.label}]${ext}` : `${stem}${ext}`;
    const label = kind === "a"
      ? `Audio · ${contOf(st.mime)}${st.br ? ` · ${Math.round(st.br / 1000)}k` : ""}`
      : `${st.label} · ${(st.disp || contOf(st.mime)).toUpperCase()}${kind === "v" ? " + audio" : ""}`;
    const exact = st._size > 0 ? st._size + (pair && bestA._size > 0 ? bestA._size : 0) : 0;
    // No browser job: YouTube's links are refused (403) outside its own
    // player, even in the user's session - they need the player's "n"
    // transform and a proof-of-origin token, which is what yt-dlp in the app
    // provides. Checked live: the page's own 360p link answers 403.
    const browser = null;
    opts.push({
      h: kind === "a" ? -1 : height(st.label),
      label,
      size: exact || st._est || 0,
      approx: !exact && st._est > 0,
      url: st.url || null,
      browser,
      msg: st.ciphered && !st.url
        ? { type: "download", url: page, filename: name, pageUrl: page, quality: st.label, size: st._size || null, dur: st._dur || null, pairUrl: pair && pair.url, pairMime: pair && pair.mime }
        : { type: "download", url: st.url, filename: name, pageUrl: page, quality: st.label, size: st._size || null, dur: st._dur || null, pairUrl: pair && pair.url, pairMime: pair && pair.mime },
    });
  };
  (v.streams || []).forEach((st) => pushStream(st, "av"));
  (v.videoOnly || []).forEach((st) => pushStream(st, "v"));
  // The app resolves every standard quality itself (sizes from page JSON).
  const have = new Set(opts.map((o) => o.h));
  const sizes = v.sizes || {};
  const dur = Math.max(0, ...Object.values(sizes).map((m) => (m && m.dur) || 0));
  for (const q of [2160, 1440, 1080, 720, 480, 360, 240, 144]) {
    if (have.has(q)) continue;
    const key = Object.keys(sizes).find((k) => k.startsWith(`${q}p`));
    if (!key && q > 1080) continue;
    const sz = key ? sizes[key].size || 0 : 0;
    opts.push({ h: q, label: `${q}p · MP4`, size: sz, url: null, browser: null,
      msg: { type: "download", url: page, filename: `${stem} [${q}p].mp4`, pageUrl: page, quality: `${q}p`, size: sz || null, dur: dur || null } });
  }
  (v.audio || []).forEach((st) => pushStream(st, "a"));
  opts.sort((a, b) => b.h - a.h);
  const firstDur = (v.streams || []).concat(v.videoOnly || []).map((s) => s._dur).find((x) => x > 0) || dur;
  return { key: `yt:${v.videoId}`, kind: "videos", title: v.title || v.videoId, thumb: v.thumb, dur: firstDur, tag: "YOUTUBE", link: page, page, options: opts };
}

// A Facebook video from its own JSON (content.js fbStoredVideos): every
// quality as one file with the audio track paired in, then the single-file
// SD/HD encodes. Sizes start as bitrate x duration ("~") and are measured.
function facebookItem(e, pageUrl) {
  const stem = safeName(e.title || `facebook_${e.id}`).replace(/\.mp4$/i, "");
  const dur = e.dur || 0;
  const a = (e.audio || [])[0] || null;
  const est = (bw) => (bw > 0 && dur > 0 ? Math.round((bw * dur) / 8) : 0);
  const opts = [];
  const seen = new Set();
  for (const v of (e.video || [])) {
    const q = Math.min(v.w || 0, v.h || 0) || v.h || 0;
    if (!q || seen.has(q)) continue;
    seen.add(q);
    const filename = `${stem} [${q}p].mp4`;
    opts.push({
      label: `${q}p${a ? " (+audio)" : ""}`,
      size: est(v.bw + (a ? a.bw : 0)), approx: true, url: v.url, pairUrl: a && a.url,
      browser: browserJob(v.url, filename, a ? { pairUrl: a.url, quality: `${q}p` } : { quality: `${q}p` }),
      msg: { type: "download", url: v.url, filename, pageUrl, quality: `${q}p`,
        dur: dur || null, pairUrl: a ? a.url : undefined, pairMime: a ? (a.mime || "audio/mp4") : undefined },
    });
  }
  for (const p of (e.progressive || [])) {
    opts.push({
      label: `${p.quality === "HD" ? "HD" : "SD"} · MP4 (single file)`,
      size: est(p.bw), approx: true, url: p.url,
      browser: browserJob(p.url, `${stem}.mp4`),
      msg: { type: "download", url: p.url, filename: `${stem}.mp4`, pageUrl, dur: dur || null },
    });
  }
  if (a) {
    opts.push({
      label: "Audio · M4A", size: est(a.bw), approx: true, url: a.url,
      browser: browserJob(a.url, `${stem} [audio].m4a`),
      msg: { type: "download", url: a.url, filename: `${stem} [audio].m4a`, pageUrl, dur: dur || null },
    });
  }
  return { key: `fb:${e.id}`, kind: "videos", title: e.title || "Facebook video", thumb: e.thumb, dur, tag: "FACEBOOK", link: pageUrl, page: pageUrl, options: opts };
}

// Which streams to show: `drop` (variant playlists of a master that is
// listed, and short clips when a full-length video exists), `earlier`
// (videos the player played before the newest one), `durOf` (a master's
// length, from its variants).
function planStreams(netItems) {
  const isPl = (n) => (typeof R !== "undefined" && R ? R.kindOf(n) : "") === "playlist";
  const streams = netItems.filter(isPl);
  const byUrl = new Map(streams.map((n) => [n.url, n]));
  const drop = new Set(), earlier = new Set(), short = new Set(), durOf = new Map();
  const masters = streams.filter((n) => n.master && (n.variants || []).length);
  for (const m of masters) {
    let d = 0;
    for (const v of m.variants) {
      const child = byUrl.get(v.url);
      if (child) { drop.add(child.url); d = Math.max(d, child.dur || 0); }
    }
    if (d) durOf.set(m.url, d);
  }
  const length = (n) => durOf.get(n.url) || n.dur || 0;
  const shown = streams.filter((n) => !drop.has(n.url));
  // A clip under 45 s (a site's trailer preview, an ad; IMDb plays a 10 s
  // one above the embedded episode) is left out whenever another stream is
  // there that is long or of unknown length: the list is the video only.
  if (shown.some((n) => length(n) >= 120 || !length(n))) {
    for (const n of shown) if (length(n) > 0 && length(n) < 45) drop.add(n.url);
  }
  // Several full videos: the one seen last is what plays now; the rest
  // (the episode before, the same video from a second server) are left
  // out, as they would carry this video's name.
  const full = shown.filter((n) => !drop.has(n.url) && (length(n) >= 120 || (!length(n) && n.master)));
  if (full.length > 1) {
    // A stream known to be full length beats one whose length is unknown.
    const known = full.filter((n) => length(n) >= 120);
    const newest = (known.length ? known : full).reduce((a, b) => ((b.seenAt || 0) > (a.seenAt || 0) ? b : a));
    for (const n of full) if (n !== newest) drop.add(n.url);
  }
  // Media playlists of unknown length beside a full video are its parts
  // or another server's copy: one card is enough.
  if (full.length) {
    for (const n of shown) if (!drop.has(n.url) && !full.includes(n) && !length(n)) drop.add(n.url);
  }
  return { drop, earlier, short, durOf };
}

// A link text that names nothing: "Download", "Download now", "Click here",
// "Direct link", a number or a size.
function linkTextIsWeak(text) {
  const t = String(text || "").trim().toLowerCase();
  if (t.length < 3) return true;
  if (/^[\d\s.,:|()-]*(kb|mb|gb|tb)?$/i.test(t)) return true;
  return /^(download( (now|here|file|link|movie|video|it))?|click here|here|link|direct( download)?( link)?|mirror( \d+)?|server( \d+)?|get( it)?|watch( now)?|play( now)?|open|save|stream)[\s!.:]*$/i.test(t);
}

// Everything the page offers, as cards: [{kind: "videos"|"streams"|"other", ...}].
// The post on screen (Instagram, TikTok, X, Reddit): one card, every
// quality and MP3, sent to the app as the post's link (as the page's own
// button does); the app fetches it whole, with its sound.
function socialItem(v, pageUrl) {
  const stem = safeName(v.title || "video", "").replace(/[.]+$/, "") || "video";
  const opts = [["best", "Best quality"], ["1080p", "1080p"], ["720p", "720p"], ["480p", "480p"], ["360p", "360p"], ["audio-m4a", "Audio (M4A) · fastest"], ["audio", "Audio (MP3)"], ["audio-aac", "Audio (AAC)"]].map(([q, label]) => ({
    h: parseInt(q, 10) || 0, label, size: 0, url: v.post, browser: null,
    msg: { type: "download", url: v.post, pageUrl: pageUrl || v.post, dur: v.dur || undefined,
      filename: q === "audio" ? `${stem}.mp3` : q === "audio-m4a" ? `${stem}.m4a` : q === "audio-aac" ? `${stem}.aac` : q === "best" ? `${stem}.mp4` : `${stem} [${q}].mp4`,
      mime: q === "audio" ? "audio/mpeg" : q === "audio-m4a" ? "audio/mp4" : q === "audio-aac" ? "audio/aac" : "video/mp4", quality: q === "best" ? null : q },
  }));
  const tag = String(v.site || "post").replace(/[.].*$/, "").toUpperCase();
  return { key: `social:${v.post}`, kind: "videos", title: v.title || "Video", thumb: v.thumb, dur: v.dur, tag, link: v.post, page: pageUrl, options: opts, viaApp: true };
}

function collectItems(peek, pageUrl) {
  const items = [];
  if (peek.social && peek.social.post) items.push(socialItem(peek.social, pageUrl));
  for (const v of (peek.videos || [])) items.push(youtubeItem(v, pageUrl));
  for (const e of (peek.fb || [])) {
    const it = facebookItem(e, pageUrl);
    if (it.options.length) items.push(it);
  }
  const net = peek.net || [];
  const have = new Set((peek.links || []).map((l) => l.url));
  const hasPlaylist = net.some((n) => n && R && R.kindOf(n) === "playlist");
  const seen = new Set();
  const pageTitle = peek.title || "";
  const netItems = net
    .filter((n) => n && /^https?:\/\//i.test(n.url || "") && !have.has(n.url))
    .filter((n) => { const k = R ? R.canonicalUrl(n.url) : n.url; if (seen.has(k)) return false; seen.add(k); return true; })
    .map((n) => ({ ...n, _score: R ? R.scoreMedia(n, { hasPlaylist }) : 0 }))
    .filter((n) => n._score >= 0)
    .sort((a, b) => b._score - a._score);
  // Streams: one card per video. A master playlist's qualities go in its
  // card's list (its variant playlists get no cards of their own); a clip
  // under 45 s (a site's trailer preview, an ad) is left out when a
  // full-length video is there; and when the player moved on to another
  // video (the next episode), the earlier ones go under Other.
  const streamPlan = planStreams(netItems);
  // A stream's type goes with it: its link may name no ".m3u8"
  // (vercetti.org/seg/…), and without the type the app saved the 24-byte
  // playlist text as the "video". The player's own button sends it.
  const streamMime = (n) => n.mime || (/mpd|dash/i.test(n.url) ? "application/dash+xml" : "application/vnd.apple.mpegurl");
  const qualityCards = new Map();
  // An MP4 under 45 s while a long video plays (the player on screen, or
  // another file) is a site's hover preview: "Download in browser" saved a
  // 5 MB preview of a 14-minute video. It goes under Other files.
  const playerDur = (peek.shot && peek.shot.dur) || 0;
  const longThere = playerDur >= 120 || netItems.some((n) => (n.dur || 0) >= 120);
  // Also: a file under a preview/GIF path (a site's hover clip:
  // /pics/gifs/…mp4, 3 MB for a 12-minute video), one far too small for the
  // video playing (under ~320 kbit/s of its length), or one whose own
  // length is not the player's.
  const isPreview = (n) => {
    if (/\/(gifs?|previews?|thumbs?|teasers?|webm_?previews?)\//i.test(String(n.url || "").split("?")[0])) return true;
    if (!longThere) return false;
    if (n.dur > 0 && n.dur < 45) return true;
    if (playerDur >= 120 && n.dur > 0 && Math.abs(n.dur - playerDur) > playerDur * 0.25) return true;
    return playerDur >= 120 && n.size > 0 && n.size / playerDur < 40000;
  };
  for (const n of netItems) {
    if (streamPlan.drop.has(n.url)) continue;
    const kind = R ? R.kindOf(n) : "file";
    const isStream = kind === "playlist";
    const isSub = kind === "subtitle";
    const tag = isSub ? "SUBS" : kind === "segment" ? "PART" : tagOf(n.url, n.mime);
    const name = isStream || isSub ? undefined : safeName(pageTitle || "video", /^audio\//i.test(n.mime || "") ? ".m4a" : ".mp4");
    const streamName = safeName(pageTitle || "video", ".mp4");
    // A hover preview or a piece of the playing video (10 s of a 12-minute
    // one) is not listed: the full video is there as a file or a stream.
    if (kind === "file" && isPreview(n)) continue;
    if (kind === "file" && tag !== "AUDIO" && !/^audio\//i.test(n.mime || "")) {
      const key = `${pageUrl}|${pageTitle}`;
      let card = qualityCards.get(key);
      if (!card) {
        // Its length: the file's own, else the player's (it is the video
        // playing: previews and other lengths were set aside above).
        card = { key: `net:${n.url}`, kind: "videos", title: pageTitle || "Video", thumb: n.thumb, dur: n.dur || playerDur || undefined, tag, link: n.url, page: pageUrl, options: [] };
        qualityCards.set(key, card);
        items.push(card);
      }
      if (!card.thumb && n.thumb) card.thumb = n.thumb;
      if (!card.dur && n.dur) card.dur = n.dur;
      if (n.drm) card.drm = true;
      const res = n.h > 0 ? `${n.h}p` : "";
      card.options.push({
        h: n.h || 0,
        label: [res, tag].filter(Boolean).join(" · ") + (n.pairUrl ? " + audio" : "") + (n.drm ? " · DRM" : ""),
        size: n.size || 0, url: n.url, pairUrl: n.pairUrl || undefined, drm: !!n.drm,
        browser: browserJob(n.url, res ? name.replace(/\.mp4$/i, ` [${res}].mp4`) : name, { mime: n.mime || "", pairUrl: n.pairUrl || undefined }),
        msg: { type: "download", url: n.url, filename: res ? name.replace(/\.mp4$/i, ` [${res}].mp4`) : name, pageUrl: pageUrl || undefined, pairUrl: n.pairUrl || undefined, pairMime: n.pairMime || undefined, dur: n.dur || undefined },
      });
      card.options.sort((a, b) => (b.h - a.h) || (b.size - a.size));
      continue;
    }
    const master = isStream && n.master && (n.variants || []).length ? n.variants : null;
    const aside = isStream && (streamPlan.earlier.has(n.url) || streamPlan.short.has(n.url));
    const asideTitle = `${pageTitle || "Video"} (${streamPlan.short.has(n.url) ? "short clip" : "played earlier"})`;
    if (master) {
      const best = { label: "Best quality", size: 0, url: n.url,
        browser: browserJob(n.url, streamName, { mime: streamMime(n) }),
        msg: { type: "download", url: n.url, filename: streamName, pageUrl: pageUrl || undefined, mime: streamMime(n), dur: streamPlan.durOf.get(n.url) || n.dur || undefined } };
      const each = master.map((v) => ({
        label: v.h ? `${v.h}p` : "Stream", size: 0, url: v.url,
        browser: browserJob(v.url, streamName, { mime: streamMime(n) }),
        msg: { type: "download", url: v.url, filename: streamName, pageUrl: pageUrl || undefined, mime: streamMime(n), dur: streamPlan.durOf.get(n.url) || undefined },
      }));
      items.push({
        key: `net:${n.url}`, kind: aside ? "other" : "streams",
        title: aside ? asideTitle : (pageTitle || "Video"),
        thumb: n.thumb, dur: streamPlan.durOf.get(n.url) || n.dur, tag, link: n.url, page: pageUrl,
        options: [best, ...each],
      });
      continue;
    }
    items.push({
      key: `net:${n.url}`,
      kind: aside ? "other" : isStream ? "streams" : isSub || kind === "segment" ? "other" : "videos",
      fold: aside || kind === "segment",
      title: aside ? asideTitle : (pageTitle || "Video"),
      thumb: n.thumb, dur: n.dur, tag, link: n.url, page: pageUrl,
      options: [{
        label: isStream ? (n.master ? "Best quality" : "Stream") : isSub ? "Subtitles" : `${tag}${n.pairUrl ? " + audio" : ""}`,
        // A playlist's own size (24 B) is not the video's: none for streams.
        size: isStream ? 0 : (n.size || 0), url: n.url, pairUrl: n.pairUrl || undefined,
        browser: browserJob(n.url, isStream ? streamName : (name || ""), { mime: isStream ? streamMime(n) : (n.mime || ""), pairUrl: n.pairUrl || undefined }),
        // A stream is saved as one video named after the page (it was
        // sent without a name, so the app called it "index.m3u8").
        msg: { type: "download", url: n.url, filename: isStream ? streamName : name, pageUrl: pageUrl || undefined, mime: isStream ? streamMime(n) : (n.mime || undefined), pairUrl: n.pairUrl || undefined, pairMime: n.pairMime || undefined, dur: n.dur || undefined },
      }],
    });
  }
  for (const l of (peek.links || [])) {
    if (!/^https?:\/\//i.test(l.url)) continue; // defense-in-depth: never offer odd schemes
    // A <video>/<source> address that is no media file (a .php player
    // script) is not a download.
    if (/^Page media\b/.test(l.text || "") && !/^(MP4|MKV|WEBM|MOV|AVI|M4V|TS|FLV|WMV|MP3|M4A|FLAC|OGG|WAV|OPUS|AAC|M3U8|MPD)$/i.test(tagOf(l.url, ""))) continue;
    // A file link whose text names nothing ("Download", "Click here") is
    // shown under the page's title, with the page's picture when it is a
    // video or sound file (a movie page's 3 GB MP4 showed as "Download").
    const tag = tagOf(l.url, "");
    const media = /^(MP4|MKV|WEBM|MOV|AVI|M4V|TS|FLV|WMV|MP3|M4A|FLAC|OGG|WAV|OPUS|AAC)$/i.test(tag);
    const weak = linkTextIsWeak(l.text);
    items.push({
      key: `link:${l.url}`,
      kind: "other",
      // A <video>/<source> the page holds but nobody asked to download.
      fold: /^Page media\b/.test(l.text || ""),
      title: weak && pageTitle ? pageTitle : (l.text || l.url),
      thumb: l.thumb || (media ? peek.thumb : undefined), tag, link: l.url, page: pageUrl,
      options: [{ label: "File", url: l.url, browser: browserJob(l.url, ""), msg: { type: "download", url: l.url, pageUrl: pageUrl || undefined } }],
    });
  }
  return items;
}


function group(id, label, sub, count, cls, build) {
  const g = document.createElement("div");
  // The browser section starts folded; each section keeps how it was left.
  const closed = (prefs.closed || {})[id];
  g.className = "group" + ((closed === undefined ? id === "browser" : closed) ? " closed" : "");
  const h = document.createElement("div");
  h.className = "ghead";
  h.innerHTML = `<span class="chev">${SVG.chev}</span><span class="pillsrc ${cls}"></span><b></b><span class="n"></span><span class="sub"></span>`;
  h.querySelector(".pillsrc").textContent = cls === "br" ? "BROWSER" : "APP";
  h.querySelector("b").textContent = label;
  h.querySelector(".n").textContent = String(count);
  h.querySelector(".sub").textContent = sub;
  h.onclick = () => {
    g.classList.toggle("closed");
    prefs.closed = { ...(prefs.closed || {}), [id]: g.classList.contains("closed") };
    savePrefs();
  };
  const b = document.createElement("div");
  b.className = "gbody";
  build(b);
  g.append(h, b);
  return g;
}

// What the list shows, to skip a live refresh that would change nothing.
let lastSig = "";
function render(peek, pageUrl, quiet) {
  const found = collectItems(peek, pageUrl);
  const all = found.filter((it) => !hidden.keys.has(it.key));
  const sig = JSON.stringify([hostOk, all.map((it) => [it.key, it.title, it.thumb, it.options.map((o) => o.label)])]);
  // A live refresh: only when something changed, and never under an open
  // menu or quality list (rebuilding the cards would close it).
  if (quiet && (sig === lastSig || openMenu || (document.activeElement && document.activeElement.tagName === "SELECT"))) return;
  lastSig = sig;
  lastRender = () => render(peek, pageUrl);
  const box = $("videos");
  box.textContent = "";
  shownKeys = found.map((it) => it.key);
  const q = $("q").value.trim().toLowerCase();
  const items = all.filter((it) => (filterKind === "all" || it.kind === filterKind)
    && (!q || String(it.title || "").toLowerCase().includes(q) || String(it.tag || "").toLowerCase().includes(q)));
  $("count").textContent = all.filter((it) => it.kind !== "other").length ? String(all.filter((it) => it.kind !== "other").length) : "";
  if (!items.length) {
    const e = document.createElement("div");
    e.className = "empty";
    e.innerHTML = all.length
      ? "<b>Nothing matches</b>Clear the filter or the search to see everything."
      : hidden.keys.size
        ? "<b>List cleared</b>Press ⟳ to look for videos on this page again."
        : "<b>No videos found yet</b>Play the video on this page, then open this again.";
    box.appendChild(e);
    return;
  }
  const order = { videos: 0, streams: 1, other: 2 };
  items.sort((a, b) => order[a.kind] - order[b.kind]);
  // Files the page only mentions (its sources, previews, clips played
  // earlier) are not what plays: with a video listed they stay folded
  // under one "Other files" line until asked for.
  const others = items.filter((it) => it.fold);
  const foldOthers = filterKind === "all" && !q && others.length && others.length < items.length && !prefs.showOther;
  const listed = foldOthers ? items.filter((it) => !it.fold) : items;
  const otherRow = () => {
    if (!others.length || filterKind !== "all" || q || others.length === items.length) return null;
    const r = document.createElement("button");
    r.className = "morefiles";
    r.textContent = foldOthers ? `Show ${others.length} other file${others.length > 1 ? "s" : ""} on this page` : "Hide other files";
    r.onclick = () => { prefs.showOther = !prefs.showOther; savePrefs(); if (lastRender) lastRender(); };
    return r;
  };
  const browserCount = listed.filter((it) => it.options.some((o) => o.browser)).length;
  // 1) With the app: every quality, the app resolves and merges.
  box.appendChild(group("app", "Download with Download Craft", hostOk ? "" : "app not running", items.length, "", (b) => {
    if (!hostOk) {
      const n = document.createElement("div");
      n.className = "notice";
      n.textContent = "Download Craft is not running. Open it to download here, or use “Download in browser” below — it works without the app.";
      b.appendChild(n);
    }
    for (const it of listed) { const c = card(it, "app"); if (c) b.appendChild(c); }
    const r = otherRow(); if (r) b.appendChild(r);
  }));
  // 2) In the browser: no app needed (pairs and streams are joined here).
  // Always there, folded or open as the user left it (the owner missed it
  // while the app was running).
  box.appendChild(group("browser", "Download in browser", "no app needed", browserCount, "br", (b) => {
    if (!browserCount) {
      const n = document.createElement("div");
      n.className = "empty";
      n.textContent = "These need the app (the page only names them; the app resolves them).";
      b.appendChild(n);
    }
    for (const it of listed) { const c = card(it, "browser"); if (c) b.appendChild(c); }
  }));
  enrich(items, pageUrl);
}

$("q").oninput = () => { if (lastRender) lastRender(); };
$("filterBtn").onclick = (ev) => {
  ev.stopPropagation();
  if (openMenu) { openMenu.remove(); openMenu = null; return; }
  const m = document.createElement("div");
  m.className = "menu";
  m.style.left = "0"; m.style.right = "auto";
  for (const [k, label] of [["all", "Everything"], ["videos", "Videos"], ["streams", "Streams (HLS / DASH)"], ["other", "Other files"]]) {
    const b = document.createElement("button");
    b.textContent = label;
    if (k === filterKind) b.className = "sel";
    b.onclick = (e) => {
      e.stopPropagation();
      filterKind = k; prefs.filter = k; savePrefs();
      $("filterBtn").classList.toggle("on", k !== "all");
      m.remove(); openMenu = null;
      if (lastRender) lastRender();
    };
    m.appendChild(b);
  }
  $("filterBtn").appendChild(m);
  openMenu = m;
};
$("filterBtn").classList.toggle("on", filterKind !== "all");

// Sizes for rows that have none (measured in the browser session) and
// "✓ Queued" for rows already in the app.
function enrich(items, pageUrl) {
  const opts = items.flatMap((it) => it.options.map((o) => ({ it, o })));
  const refresh = (it) => (it.refresh || []).forEach((f) => f());
  const urls = [...new Set(opts.map(({ o }) => o.url).filter(Boolean))];
  if (urls.length && hostOk) {
    chrome.runtime.sendMessage({ type: "isQueued", urls: urls.slice(0, 25) }, (res) => {
      if (chrome.runtime.lastError) return;
      const hit = new Set((res && res.queued) || []);
      for (const { it, o } of opts) if (o.url && hit.has(o.url)) { o.queued = true; refresh(it); }
    });
  }
  // Rows without a size, or with only an estimate, get measured; a row that
  // carries its audio track (`pairUrl`) is both files together.
  // Never a stream's (its link answers with the playlist: "24 B" for a
  // 1:35:07 movie, whatever the link looks like) nor a post's (a web page).
  const isStream = (it, o) => it.kind === "streams" || it.viaApp || /^(HLS|DASH|M3U8|MPD)$/i.test(it.tag || "") || /\.(m3u8|mpd)(\?|$)/i.test(o.url);
  const want = opts.filter(({ it, o }) => o.url && (!(o.size > 0) || o.approx) && !isStream(it, o)).slice(0, 10);
  const need = [...new Set(want.flatMap(({ o }) => [o.url, o.pairUrl].filter(Boolean)))].slice(0, 16);
  if (need.length) {
    chrome.runtime.sendMessage({ type: "getSizes", urls: need, referer: pageUrl }, (res) => {
      if (chrome.runtime.lastError) return;
      const sizes = (res && res.sizes) || {};
      for (const { it, o } of want) {
        const v = sizes[o.url] || 0;
        const a = o.pairUrl ? sizes[o.pairUrl] || 0 : 0;
        if (v > 0 && (!o.pairUrl || a > 0)) { o.size = v + a; o.approx = false; refresh(it); }
      }
    });
  }
}

// ---------- downloads tab ----------
const ago = (t) => {
  const d = new Date(t);
  return isNaN(d) ? "" : d.toLocaleString(undefined, { month: "short", day: "numeric", hour: "2-digit", minute: "2-digit" });
};
function jobCard({ src, name, state, chipText, chipCls, frac, indeterminate, line, error, actions }) {
  const el = document.createElement("div");
  el.className = "job " + state;
  const top = document.createElement("div");
  top.className = "jt";
  const s = document.createElement("span"); s.className = "src"; s.textContent = src;
  const chip = document.createElement("span"); chip.className = "jchip " + (chipCls || ""); chip.textContent = chipText;
  top.append(s, chip);
  for (const [svg, title, fn] of actions || []) {
    const b = document.createElement("button");
    b.className = "ja"; b.innerHTML = svg; b.title = title; b.onclick = fn;
    top.appendChild(b);
  }
  const n = document.createElement("div"); n.className = "jn"; n.textContent = name; n.title = name;
  el.append(top, n);
  if (frac !== null && frac !== undefined) {
    const bar = document.createElement("div");
    bar.className = "bar" + (indeterminate ? " ind" : "");
    const i = document.createElement("i"); i.style.width = Math.round(Math.max(0, Math.min(1, frac)) * 100) + "%";
    bar.appendChild(i);
    el.appendChild(bar);
  }
  const b = document.createElement("div"); b.className = "jb"; b.textContent = line; el.appendChild(b);
  if (error) { const e = document.createElement("div"); e.className = "err"; e.textContent = error; el.appendChild(e); }
  return el;
}

// ---- drag a finished download onto a page (issue #15) ----
// Chrome's own download bubble lets a file be dragged into an upload box;
// so does this list. A file the browser downloaded uses Chrome's drag; one
// the app downloaded is read from it (finished files up to 100 MB) while the
// pointer is over its row, so the drag can carry it as a real file.
const dragFiles = new Map(); // app id -> File | Promise
// Always a promise: the cache holds the read in progress, then the File
// itself, and `.catch` on a File threw "loadAppFile(...).catch is not a
// function" each time the pointer came back over a finished download.
function loadAppFile(id) {
  if (dragFiles.has(id)) return Promise.resolve(dragFiles.get(id));
  const p = (async () => {
    const parts = [];
    let offset = 0, name = "", mime = "";
    for (;;) {
      const r = await new Promise((res) => chrome.runtime.sendMessage({ type: "appReadFile", id, offset }, (x) => res(chrome.runtime.lastError ? null : x)));
      if (!r || !r.ok) throw new Error((r && r.error) || "the app did not answer");
      const bin = atob(r.data || "");
      const bytes = new Uint8Array(bin.length);
      for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i);
      parts.push(bytes);
      name = r.name; mime = r.mime;
      offset = r.offset + bytes.length;
      if (r.done || !bytes.length) break;
    }
    return new File(parts, name, { type: mime });
  })();
  dragFiles.set(id, p);
  p.then((f) => dragFiles.set(id, f), () => dragFiles.delete(id));
  return p;
}
function makeDraggable(el, opts) {
  el.draggable = true;
  el.classList.add("dragme");
  el.title = "Drag onto a page's upload box";
  if (opts.appId !== undefined) el.addEventListener("mouseenter", () => { loadAppFile(opts.appId).catch(() => {}); });
  // A browser download can be dragged only while the browser still lists
  // it (drag() on a cleared one raised "Invalid downloadId"): checked on
  // the way in, since a drag must start at once.
  let dlKnown = false;
  if (opts.downloadId !== undefined && chrome.downloads && chrome.downloads.search) {
    el.addEventListener("mouseenter", () => {
      try {
        chrome.downloads.search({ id: opts.downloadId }, (r) => {
          void chrome.runtime.lastError;
          // Only a finished file can be dragged out.
          dlKnown = !!(r && r[0] && r[0].exists !== false && r[0].state === "complete");
        });
      } catch (e) { dlKnown = false; }
    });
  }
  el.addEventListener("dragstart", (e) => {
    if (opts.downloadId !== undefined && chrome.downloads && chrome.downloads.drag) {
      if (!dlKnown) { e.preventDefault(); return; }
      e.preventDefault();
      chrome.downloads.drag(opts.downloadId);
      return;
    }
    const f = dragFiles.get(opts.appId);
    if (f instanceof File) {
      e.dataTransfer.effectAllowed = "copy";
      e.dataTransfer.items.add(f);
    } else {
      e.preventDefault();
      status(f ? "Getting the file ready — drag again in a moment." : "This file cannot be dragged.", f ? "" : "bad");
      if (opts.appId !== undefined) loadAppFile(opts.appId).catch((err) => status(`Cannot drag it: ${err.message}`, "bad"));
    }
  });
}

function updateDlCount() {
  chrome.runtime.sendMessage({ type: "bdlList" }, (res) => {
    if (chrome.runtime.lastError || !res) return;
    const n = (res.jobs || []).length;
    $("dlCount").textContent = n ? String(n) : "";
  });
}

let renderingDownloads = false;
async function renderDownloads() {
  if (renderingDownloads) return;
  renderingDownloads = true;
  try {
    const [b, app] = await Promise.all([
      new Promise((r) => chrome.runtime.sendMessage({ type: "bdlList" }, (x) => r(chrome.runtime.lastError ? null : x))),
      new Promise((r) => chrome.runtime.sendMessage({ type: "appList" }, (x) => r(chrome.runtime.lastError ? null : x))),
    ]);
    const box = $("downloads");
    const keepScroll = $("viewDownloads").scrollTop;
    box.textContent = "";
    const jobs = (b && b.jobs) || [];
    const hist = (b && b.history) || [];
    $("dlCount").textContent = jobs.length ? String(jobs.length) : "";
    // In the browser.
    const sec = (label) => { const h = document.createElement("div"); h.className = "sec"; h.textContent = label; box.appendChild(h); };
    sec(`In browser · active (${jobs.length})`);
    if (!jobs.length) { const e = document.createElement("div"); e.className = "empty"; e.textContent = "No browser downloads running."; box.appendChild(e); }
    for (const j of jobs) {
      const pieces = j.total > 0 ? `${j.done}/${j.total} pieces · ` : "";
      const frac = j.kind === "file" ? (j.size > 0 ? j.bytes / j.size : 0) : (j.total > 0 ? j.done / j.total : 0);
      box.appendChild(jobCard({
        src: j.page ? new URL(j.page).hostname : "browser", name: j.filename, state: "running",
        chipText: j.phase || "Downloading", frac, indeterminate: !(frac > 0) && j.phase !== "Saving",
        line: `${pieces}${fmtSize(j.bytes) || "0 B"}${j.size > 0 && j.kind === "file" ? " of " + fmtSize(j.size) : ""}`,
        actions: [[SVG.x, "Cancel", () => chrome.runtime.sendMessage({ type: "bdlCancel", id: j.id }, () => renderDownloads())]],
      }));
    }
    if (hist.length) sec(`In browser · history (${hist.length})`);
    for (const h of hist.slice(0, 20)) {
      const ok = h.state === "done";
      const acts = [];
      if (ok && Number.isInteger(h.downloadId)) {
        acts.push([SVG.open, "Open file", () => chrome.runtime.sendMessage({ type: "bdlOpen", downloadId: h.downloadId }, (r) => { if (!r || !r.ok) status("The file was moved or deleted.", "bad"); })]);
        acts.push([SVG.folder, "Show in folder", () => chrome.runtime.sendMessage({ type: "bdlShow", downloadId: h.downloadId }, (r) => { void chrome.runtime.lastError; if (!r || !r.ok) status("The file was moved or deleted.", "bad"); })]);
      }
      acts.push([SVG.trash, "Remove from history", () => chrome.runtime.sendMessage({ type: "bdlForget", id: h.id }, () => renderDownloads())]);
      const card = jobCard({
        src: `${ago(h.endedAt || h.startedAt)} · ${h.page ? new URL(h.page).hostname : "browser"}`, name: h.filename,
        state: h.state, chipText: ok ? "Done" : h.state === "cancelled" ? "Cancelled" : "Failed", chipCls: ok ? "ok" : "bad",
        line: `${(h.kind || "file").toUpperCase()}${h.size > 0 ? " · " + fmtSize(h.size) : ""}${h.note ? " · " + h.note : ""}`,
        error: ok ? "" : h.error, actions: acts,
      });
      if (ok && Number.isInteger(h.downloadId)) makeDraggable(card, { downloadId: h.downloadId });
      box.appendChild(card);
    }
    // In the app.
    const items = (app && app.items) || [];
    sec(`In Download Craft (${app && app.ok ? items.length : "app not running"})`);
    if (!(app && app.ok)) {
      const e = document.createElement("div"); e.className = "empty"; e.textContent = "Open Download Craft to see its downloads here.";
      box.appendChild(e);
    }
    items.forEach((it, at) => {
      const live = it.state === "downloading";
      const frac = it.total > 0 ? it.done / it.total : (live ? 0 : null);
      const acts = [];
      if (it.state === "downloading" || it.state === "queued") acts.push([SVG.pause, "Pause", () => chrome.runtime.sendMessage({ type: "appControl", action: "pause", id: it.id }, () => renderDownloads())]);
      if (it.state === "paused" || it.state === "failed") acts.push([SVG.open, "Resume", () => chrome.runtime.sendMessage({ type: "appControl", action: "resume", id: it.id }, () => renderDownloads())]);
      if (it.state !== "done") acts.push([SVG.x, "Cancel", () => chrome.runtime.sendMessage({ type: "appControl", action: "cancel", id: it.id }, () => renderDownloads())]);
      // Finished (a meeting recording too): open it, or show it in its folder.
      const fileAct = (action) => () => chrome.runtime.sendMessage({ type: "appControl", action, id: it.id }, (r) => {
        void chrome.runtime.lastError;
        if (!r || !r.ok) status((r && r.error) || "The app could not open it.", "bad");
      });
      if (it.state === "done") {
        acts.push([SVG.open, "Open file", fileAct("open")]);
        acts.push([SVG.folder, "Show in folder", fileAct("folder")]);
      }
      let host = "";
      try { host = new URL(it.url).hostname; } catch (e) { host = ""; }
      const card = jobCard({
        // Its place in this list (1, 2, 3…): the app's own download number
        // only ever grows ("#516" with 8 downloads looked like a count).
        src: `${at + 1} · ${host || "this computer"}`, name: it.name, state: it.state === "downloading" ? "running" : it.state,
        chipText: { downloading: "Downloading", queued: "Queued", paused: "Paused", done: "Done", failed: "Failed" }[it.state] || it.state,
        chipCls: { done: "ok", failed: "bad", paused: "warn", queued: "warn" }[it.state] || "",
        frac: it.state === "done" ? null : frac, indeterminate: live && !(it.total > 0),
        line: `${fmtSize(it.done) || "0 B"}${it.total > 0 ? " of " + fmtSize(it.total) : ""}${live && it.speed > 0 ? " · " + fmtSize(it.speed) + "/s" : ""}`,
        error: it.state === "failed" ? it.error : "", actions: acts,
      });
      if (it.state === "done") makeDraggable(card, { appId: it.id });
      box.appendChild(card);
    });
    $("viewDownloads").scrollTop = keepScroll;
  } finally {
    renderingDownloads = false;
  }
}

// ---------- videos: ask the page ----------
async function activeTab() {
  try {
    const tabs = await api.tabs.query({ active: true, currentWindow: true });
    return (tabs && tabs[0]) || null;
  } catch (e) {
    return null;
  }
}

// A picture for cards the page gave none (Instagram reels): the video on
// screen, cut out of a screenshot of the tab. Taken again when another video
// is on screen (a feed keeps one address while it scrolls, and kept showing
// the first video's picture), at most once a second.
let shot = { page: "", url: "", at: 0 };
async function shotThumb(peek, tab) {
  const s = peek.shot;
  const bare = (peek.net || []).some((n) => !n.thumb) || (peek.fb || []).some((e) => !e.thumb);
  if (!s || !bare || !tab || !api.tabs.captureVisibleTab) return;
  const top = (peek.fb && peek.fb[0] && peek.fb[0].id) || (peek.social && peek.social.post) || "";
  const page = String(peek.page || "").split("#")[0] + "|" + top + "|" + Math.round(s.x) + "," + Math.round(s.y) + "," + Math.round(s.w) + "," + Math.round(s.h);
  if (shot.page !== page && Date.now() - shot.at >= 1000) {
    shot = { page, url: "", at: Date.now() };
    try {
      const full = await api.tabs.captureVisibleTab(tab.windowId, { format: "jpeg", quality: 70 });
      const img = await createImageBitmap(await (await fetch(full)).blob());
      const k = img.width / (s.vw || img.width);
      const w = Math.round(s.w * k), h = Math.round(s.h * k);
      const scale = Math.min(1, 320 / w);
      const c = document.createElement("canvas");
      c.width = Math.max(1, Math.round(w * scale)); c.height = Math.max(1, Math.round(h * scale));
      c.getContext("2d").drawImage(img, Math.round(s.x * k), Math.round(s.y * k), w, h, 0, 0, c.width, c.height);
      shot.url = c.toDataURL("image/jpeg", 0.75);
    } catch (e) { shot.url = ""; }
  }
  // Never another video's picture: none until this one's is taken.
  if (shot.page !== page || !shot.url) return;
  for (const n of (peek.net || [])) if (!n.thumb) n.thumb = shot.url;
  for (const e of (peek.fb || [])) if (!e.thumb) e.thumb = shot.url;
}

async function loadVideos(quiet) {
  const tab = await activeTab();
  if (!quiet) await loadHidden(tab);
  const tabUrl = (tab && tab.url && /^https?:\/\//i.test(tab.url)) ? tab.url : null;
  if (tab && tab.id !== undefined) {
    try {
      // The top frame only: every iframe also answers (ad/account frames
      // replied first with an empty or foreign video list).
      // A busy page (the Facebook feed) can be slow to answer: never wait
      // on it for long. The first look falls back to the stored snapshot.
      const peek = await Promise.race([
        api.tabs.sendMessage(tab.id, { type: "peekState" }, { frameId: 0 }),
        new Promise((resolve) => setTimeout(() => resolve(null), quiet ? 4000 : 6000)),
      ]);
      if (peek && (peek.videos || peek.links || peek.net || peek.fb || peek.social)) {
        // The list at once; a picture cut from the tab follows (taking it
        // held the popup back, so it opened late).
        const page = peek.page || tabUrl;
        const had = shot.url;
        if (had) await shotThumb(peek, tab);
        render(peek, page, quiet);
        if (!had) shotThumb(peek, tab).then(() => { if (shot.url) render(peek, page, true); }, () => {});
        return;
      }
    } catch (e) {
      /* content unreachable (no script on this page): fall through */
    }
  }
  if (quiet) return;
  // Fallback: last stored snapshot, filtered to this tab's page when known.
  chrome.storage.local.get(
    ["downloadCraftVideos", "downloadCraftLinks", "downloadCraftNet", "downloadCraftPage"],
    ({ downloadCraftVideos, downloadCraftLinks, downloadCraftNet, downloadCraftPage }) => {
      const samePage = (p) => !tabUrl || !p || p.split("#")[0] === tabUrl.split("#")[0];
      const ok = samePage(downloadCraftPage);
      render({
        videos: (downloadCraftVideos || []).filter((v) => samePage(v.pageUrl || downloadCraftPage)),
        links: ok ? (downloadCraftLinks || []) : [],
        net: ok ? (downloadCraftNet || []) : [],
        title: tab && tab.title,
      }, downloadCraftPage || tabUrl);
    }
  );
}
// ⟳ Rescan: show everything again, freshly read from the page.
$("refreshBtn").onclick = async () => {
  status("Looking again…");
  hidden.keys.clear();
  await saveHidden();
  await loadVideos();
  status("");
};
// 🗑 Clear: hide what was found until ⟳ Rescan, which shows it again. What
// the sniffer caught is kept: it was wiped before, and a player that had
// already fetched its stream never asks for it again, so ⟳ found nothing.
$("clearBtn").onclick = async () => {
  const tab = await activeTab();
  for (const k of shownKeys) hidden.keys.add(k);
  await saveHidden();
  try { if (tab && tab.id !== undefined) api.action.setBadgeText({ text: "", tabId: tab.id }); } catch (e) { /* badge only */ }
  lastSig = "";
  if (lastRender) lastRender();
  status("Cleared — press ⟳ to show them again", "ok");
};

chrome.storage.local.get({ dcQuality: "" }, (v) => {
  prefQ = /^\d{3,4}p$/.test((v && v.dcQuality) || "") ? v.dcQuality : "";
  loadVideos();
});
// While the popup stays open, the list follows the page: the next reel
// scrolled to, a video that starts playing (it was missed until the popup
// was opened again).
// One refresh at a time, and a slow page is asked less often (three times
// as long as its last answer took): overlapping refreshes piled up on the
// Facebook feed and the popup stopped responding for a while.
let liveBusy = false;
let liveNext = 0;
// The page says it learned something (see pageNews in content.js): look now.
chrome.runtime.onMessage.addListener((msg, sender) => {
  if (!msg || msg.type !== "dcPageNews" || !sender || !sender.tab) return false;
  activeTab().then((t) => { if (t && t.id === sender.tab.id) { liveNext = 0; liveTick(); } }, () => {});
  return false;
});
setInterval(() => liveTick(), 1500);
async function liveTick() {
  if (document.hidden || $("viewVideos").hidden || liveBusy || Date.now() < liveNext) return;
  liveBusy = true;
  const t0 = Date.now();
  try { await loadVideos(true); } catch (e) { /* next round */ } finally {
    liveBusy = false;
    liveNext = Date.now() + Math.min(10000, (Date.now() - t0) * 3);
  }
}
updateDlCount();
showTab(["downloads", "design", "settings"].includes(prefs.tab) ? prefs.tab : "videos");

// "Now playing" design: the first video in the list gets the big card.
(() => {
  const list = document.getElementById("viewVideos");
  if (!list || typeof MutationObserver === "undefined") return;
  const mark = () => {
    const cards = list.querySelectorAll(".card");
    cards.forEach((c, i) => c.classList.toggle("first", i === 0));
  };
  new MutationObserver(mark).observe(list, { childList: true, subtree: true });
  mark();
})();
