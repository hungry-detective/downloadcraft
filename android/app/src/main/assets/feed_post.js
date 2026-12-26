// The post of the video in the middle of a feed (Facebook, Instagram), so
// that the video on the screen is downloaded and not the feed's address.
// Returns its link, or "".
(function (doc, high) {
  var id = /^\d{8,20}$/;
  function linkIn(box) {
    var as = box.querySelectorAll("a[href]");
    for (var i = 0; i < as.length; i++) {
      var h = as[i].href || "";
      var m = h.match(/\/(?:reel|videos)\/(?:[^\/?#]*\/)?(\d{8,20})/) || h.match(/[?&]v=(\d{8,20})/);
      if (m) return "https://www.facebook.com/watch/?v=" + m[1];
      m = h.match(/instagram\.com\/(?:[^\/?#]+\/)?(reel|p)\/([\w-]{5,30})/);
      if (m) return "https://www.instagram.com/" + m[1] + "/" + m[2] + "/";
    }
    return "";
  }
  function idOf(el) {
    var names = ["data-video-id", "data-videoid", "data-store", "data-extra"];
    for (var i = 0; i < names.length; i++) {
      var v = (el.getAttribute && el.getAttribute(names[i])) || "";
      if (id.test(v)) return v;
      var m = v.match(/"?video_?id"?\s*[:=]\s*"?(\d{8,20})/i);
      if (m) return m[1];
    }
    return "";
  }
  var best = null, near = 1e9, vs = doc.querySelectorAll("video, [data-video-id], [data-videoid]");
  for (var i = 0; i < vs.length; i++) {
    var r = vs[i].getBoundingClientRect();
    if (r.width < 80 || r.height < 80 || r.bottom <= 0 || r.top >= high) continue;
    var far = Math.abs((r.top + r.bottom) / 2 - high / 2) - (vs[i].paused === false ? high : 0);
    if (far < near) { near = far; best = vs[i]; }
  }
  // Up from the video, but never so far that another video is inside.
  for (var el = best, n = 0; el && n < 25; el = el.parentElement, n++) {
    if (el.querySelectorAll("video").length > 1) break;
    var v = idOf(el);
    if (v) return "https://www.facebook.com/watch/?v=" + v;
    var l = linkIn(el);
    if (l) return l;
  }
  return "";
})(document, window.innerHeight)
