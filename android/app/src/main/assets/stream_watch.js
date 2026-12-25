// Runs in every frame of the phone's browser before the page: tells the app
// which videos the page's players use. A stream's list is known by what the
// server calls it or by its first letters (many have no ".m3u8" in the
// address), a plain video by the <video> it plays in. The page gets its
// answers untouched.
(function () {
  'use strict';
  var P = window.dcStream;
  if (!P) return;
  try { delete window.dcStream; } catch (e) {}
  var seen = {}, count = 0;
  function tell(o) {
    try { o.r = location.origin; P.postMessage(JSON.stringify(o)); } catch (e) {}
  }
  function say(u, k, more) {
    try {
      u = new URL(u, document.baseURI).href;
      if (!/^https?:/.test(u) || u.length > 8000 || seen[k + u] || count > 400) return;
      seen[k + u] = 1;
      count++;
      var o = more || {};
      o.u = u;
      o.k = k;
      tell(o);
    } catch (e) {}
  }
  function byType(c) {
    return /mpegurl/i.test(c) ? 'hls' : /dash\+xml/i.test(c) ? 'dash' : '';
  }
  function byText(t) {
    t = String(t).slice(0, 2000).replace(/^[\uFEFF\s]+/, '');
    return t.indexOf('#EXTM3U') === 0 ? 'hls'
      : /^(<\?xml[^>]*>\s*)?(<!--[^]*?-->\s*)*<MPD[\s>]/.test(t) ? 'dash' : '';
  }
  function byBytes(b) {
    return byText(new TextDecoder().decode(b.subarray(0, 2000)));
  }
  var KNOWN = /json|javascript|css|html|^(image|font)\//i, MEDIA = /^(video|audio)\//i;

  // The answer's first bytes, from a copy; the rest of the copy is let go.
  function look(a) {
    var c = a.headers.get('content-type') || '', k = byType(c);
    if (k) return say(a.url, k);
    if (!a.ok || KNOWN.test(c)) return;
    if (MEDIA.test(c)) return say(a.url, 'part', { m: c });
    if (!a.body) return;
    var rd = a.clone().body.getReader();
    rd.read().then(function (r) {
      if (r.value) { k = byBytes(r.value); if (k) say(a.url, k); }
      rd.cancel().catch(function () {});
    }, function () {});
  }
  if (window.fetch) {
    window.fetch = new Proxy(window.fetch, {
      apply: function (f, self, args) {
        var p = Reflect.apply(f, self, args);
        p.then(function (a) { try { look(a); } catch (e) {} }, function () {});
        return p;
      }
    });
  }
  XMLHttpRequest.prototype.send = new Proxy(XMLHttpRequest.prototype.send, {
    apply: function (f, x, args) {
      try {
        x.addEventListener('load', function () {
          try {
            var u = x.responseURL, c = x.getResponseHeader('content-type') || '', k = byType(c);
            if (k) return say(u, k);
            if (x.status < 200 || x.status > 299 || KNOWN.test(c)) return;
            if (MEDIA.test(c)) return say(u, 'part', { m: c });
            var y = x.responseType, b = x.response;
            if (y === '' || y === 'text') k = byText(b);
            else if (y === 'arraybuffer' && b) k = byBytes(new Uint8Array(b));
            else if (y === 'blob' && b) {
              b.slice(0, 2000).text().then(function (t) { k = byText(t); if (k) say(u, k); }, function () {});
              return;
            }
            if (k) say(u, k);
          } catch (e) {}
        });
      } catch (e) {}
      return Reflect.apply(f, x, args);
    }
  });

  // Every player with a length: its file, or (a stream put together by the
  // page) only how long it is, to know the video from its previews.
  function player(e) {
    var v = e.target;
    try {
      if (!v || !(v instanceof HTMLMediaElement)) return;
      // Asked to play, its length not known yet (or never: the phone's own
      // player asks some servers without the page's name and is refused).
      if (e.type === 'play') {
        if (/^https?:/.test(v.currentSrc || '')) say(v.currentSrc, 'src', { a: v instanceof HTMLVideoElement ? 0 : 1 });
        return;
      }
      if (!(v.duration > 0) || !isFinite(v.duration)) return;
      var u = v.currentSrc || '', big = v.videoWidth || 0;
      if (/^https?:/.test(u)) say(u, 'file', { d: v.duration, h: v.videoHeight || 0, a: big ? 0 : 1 });
      if (e.type === 'playing' || e.type === 'durationchange' && !v.paused) tell({ k: 'len', d: v.duration, h: v.videoHeight || 0 });
    } catch (x) {}
  }
  ['play', 'loadedmetadata', 'durationchange', 'playing'].forEach(function (n) { document.addEventListener(n, player, true); });
})();
