// Download Craft's user-script API (what Tampermonkey gives a script).
// Runs inside each script's own wrapper, where these are already set:
//   T    a secret the app's native side checks (pages never see it)
//   SN   the script's id (its file name)
//   INFO GM_info
//   B    the app's native bridge (taken at document start, before the page runs)
// Values are kept by the app (shared across every site, like Tampermonkey);
// GM_xmlhttpRequest goes through the app, so other sites answer too.
var unsafeWindow = window;
var GM_info = INFO;
function __dcAbs(u) { try { return new URL(String(u), location.href).href; } catch (e) { return String(u); } }
function GM_addStyle(css) {
  var e = document.createElement('style');
  e.textContent = css;
  (document.head || document.documentElement).appendChild(e);
  return e;
}
function GM_addElement(a, b, c) {
  var parent = typeof a === 'string' ? (document.head || document.documentElement) : a;
  var tag = typeof a === 'string' ? a : b;
  var attrs = (typeof a === 'string' ? b : c) || {};
  var e = document.createElement(tag);
  for (var k in attrs) { if (k === 'textContent') e.textContent = attrs[k]; else e.setAttribute(k, attrs[k]); }
  parent.appendChild(e);
  return e;
}
var __dcListeners = {}, __dcListenId = 0;
function GM_setValue(k, v) {
  var old = GM_getValue(k);
  B.setValue(T, SN, String(k), JSON.stringify(v === undefined ? null : v));
  var ls = __dcListeners[k];
  if (ls) for (var i in ls) { try { ls[i](k, old, v, false); } catch (e) {} }
}
function GM_getValue(k, d) {
  var v = B.getValue(T, SN, String(k));
  if (v === null || v === undefined) return d;
  try { return JSON.parse(v); } catch (e) { return d; }
}
function GM_deleteValue(k) { B.deleteValue(T, SN, String(k)); }
function GM_listValues() { try { return JSON.parse(B.listValues(T, SN)); } catch (e) { return []; } }
function GM_getValues(keys) { var o = {}; (keys || []).forEach(function (k) { o[k] = GM_getValue(k); }); return o; }
function GM_setValues(o) { for (var k in o) GM_setValue(k, o[k]); }
function GM_deleteValues(keys) { (keys || []).forEach(GM_deleteValue); }
function GM_addValueChangeListener(k, f) { var id = ++__dcListenId; (__dcListeners[k] = __dcListeners[k] || {})[id] = f; return id; }
function GM_removeValueChangeListener(id) { for (var k in __dcListeners) delete __dcListeners[k][id]; }
function GM_log() { console.log.apply(console, arguments); }
function GM_openInTab(url, opt) {
  var bg = typeof opt === 'boolean' ? opt : !!(opt && (opt.active === false || opt.loadInBackground));
  B.openTab(T, __dcAbs(url), bg);
  return { close: function () {}, closed: false };
}
function GM_setClipboard(text) { B.clipboard(T, String(text)); }
function GM_notification(d, title, image, onclick) {
  var text = typeof d === 'string' ? d : (d && d.text) || '';
  var head = typeof d === 'string' ? (title || INFO.script.name) : (d && d.title) || INFO.script.name;
  B.notify(T, String(head), String(text));
}
function GM_download(a, name) {
  var url = typeof a === 'string' ? a : a.url;
  var n = typeof a === 'string' ? name : a.name;
  B.download(T, __dcAbs(url), n ? String(n) : '');
  if (typeof a === 'object' && a.onload) setTimeout(function () { a.onload({}); }, 0);
  return { abort: function () {} };
}
function GM_getResourceText(name) { var r = B.resource(T, SN, String(name), false); return r === null ? null : r; }
function GM_getResourceURL(name) { var r = B.resource(T, SN, String(name), true); return r === null ? null : r; }
var __dcMenus = window.top === window.self ? (window.__dcgmMenus = window.__dcgmMenus || {}) : {};
if (window.top === window.self && !window.__dcgmRun) {
  window.__dcgmRun = function (id) { var f = window.__dcgmMenus[id]; if (f) f(); };
}
function GM_registerMenuCommand(caption, fn) {
  var id = SN + ':' + Math.random().toString(36).slice(2);
  if (window.top !== window.self) return id; // only the page's own commands show in the menu
  __dcMenus[id] = fn;
  B.menuAdd(T, SN, id, String(caption));
  return id;
}
function GM_unregisterMenuCommand(id) { delete __dcMenus[id]; B.menuRemove(T, String(id)); }
function GM_xmlhttpRequest(o) {
  var id = B.xhrStart(T, SN, JSON.stringify({
    url: __dcAbs(o.url), method: (o.method || 'GET').toUpperCase(), headers: o.headers || {},
    data: o.data == null ? null : (typeof o.data === 'string' ? o.data : (o.data instanceof URLSearchParams ? o.data.toString() : JSON.stringify(o.data))),
    anonymous: !!o.anonymous, timeout: o.timeout || 0,
    binary: o.responseType === 'arraybuffer' || o.responseType === 'blob', page: location.href
  }));
  var done = false;
  function finish(r) {
    if (r.error) {
      var e = { error: r.error, status: 0, readyState: 4, finalUrl: o.url, responseText: '' };
      if (r.timeout && o.ontimeout) o.ontimeout(e); else if (o.onerror) o.onerror(e);
      if (o.onloadend) o.onloadend(e);
      return;
    }
    var x = { status: r.status, statusText: r.statusText, responseHeaders: r.headers, finalUrl: r.finalUrl, readyState: 4,
      responseText: r.text || '', response: r.text || '', context: o.context };
    if (r.b64 != null) {
      var bin = atob(r.b64), u = new Uint8Array(bin.length);
      for (var i = 0; i < bin.length; i++) u[i] = bin.charCodeAt(i);
      x.response = o.responseType === 'blob' ? new Blob([u], { type: r.type || '' }) : u.buffer;
      x.responseText = '';
    } else if (o.responseType === 'json') {
      try { x.response = JSON.parse(x.responseText); } catch (e) { x.response = null; }
    } else if (o.responseType === 'document') {
      try { x.response = new DOMParser().parseFromString(x.responseText, 'text/html'); } catch (e) {}
    }
    if (o.onreadystatechange) o.onreadystatechange(x);
    if (o.onprogress) o.onprogress({ loaded: x.responseText.length, total: x.responseText.length, lengthComputable: true });
    if (o.onload) o.onload(x);
    if (o.onloadend) o.onloadend(x);
  }
  function poll() {
    if (done) return;
    var r = B.xhrPoll(T, id);
    if (!r) { setTimeout(poll, 40); return; }
    done = true;
    try { finish(JSON.parse(r)); } catch (e) { console.error(e); }
  }
  if (o.onloadstart) o.onloadstart({});
  setTimeout(poll, 20);
  return { abort: function () { if (done) return; done = true; B.xhrAbort(T, id); if (o.onabort) o.onabort({}); } };
}
var GM = {
  info: GM_info,
  addStyle: function (c) { return Promise.resolve(GM_addStyle(c)); },
  addElement: function (a, b, c) { return Promise.resolve(GM_addElement(a, b, c)); },
  setValue: function (k, v) { return Promise.resolve(GM_setValue(k, v)); },
  getValue: function (k, d) { return Promise.resolve(GM_getValue(k, d)); },
  deleteValue: function (k) { return Promise.resolve(GM_deleteValue(k)); },
  listValues: function () { return Promise.resolve(GM_listValues()); },
  getValues: function (k) { return Promise.resolve(GM_getValues(k)); },
  setValues: function (o) { return Promise.resolve(GM_setValues(o)); },
  deleteValues: function (k) { return Promise.resolve(GM_deleteValues(k)); },
  addValueChangeListener: function (k, f) { return Promise.resolve(GM_addValueChangeListener(k, f)); },
  removeValueChangeListener: function (id) { return Promise.resolve(GM_removeValueChangeListener(id)); },
  openInTab: GM_openInTab, setClipboard: function (t) { return Promise.resolve(GM_setClipboard(t)); },
  notification: function (d, t) { return Promise.resolve(GM_notification(d, t)); },
  download: function (a, n) { return new Promise(function (res) { GM_download(a, n); res(); }); },
  getResourceText: function (n) { return Promise.resolve(GM_getResourceText(n)); },
  getResourceUrl: function (n) { return Promise.resolve(GM_getResourceURL(n)); },
  registerMenuCommand: function (c, f) { return Promise.resolve(GM_registerMenuCommand(c, f)); },
  unregisterMenuCommand: function (id) { return Promise.resolve(GM_unregisterMenuCommand(id)); },
  log: GM_log,
  xmlHttpRequest: function (o) {
    return new Promise(function (res, rej) {
      var a = Object.assign({}, o);
      a.onload = function (x) { if (o.onload) o.onload(x); res(x); };
      a.onerror = function (e) { if (o.onerror) o.onerror(e); rej(e); };
      a.ontimeout = function (e) { if (o.ontimeout) o.ontimeout(e); rej(e); };
      GM_xmlhttpRequest(a);
    });
  }
};
