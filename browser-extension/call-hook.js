// Call recorder's helper, in the page's own JS world (MAIN) from
// document_start, only on call sites (Meet, Teams, Zoom web, Discord,
// Messenger, WhatsApp Web, Facebook calls). It notes every live track the
// call uses:
//   - "remote": what the others send (RTCPeerConnection's "track" event);
//   - "mic" / "cam": your microphone and camera (getUserMedia);
//   - "share": your own screen share (getDisplayMedia).
// Each track goes into a muted element that never plays, inside an open
// shadow root (<dc-call-streams>), so the page's own queries never see it
// and content.js (the extension's world) can read the tracks from it. The
// recorder then records the call's own pictures and voices, not the tab's
// pixels: a shared screen fills the video, and switching tabs or Meet's
// picture-in-picture changes nothing. Nothing is sent anywhere.
(() => {
  "use strict";
  if (window.__dcCallHook) return;
  window.__dcCallHook = true;

  const seen = new WeakSet();
  const waiting = [];
  let box = null;

  function root() {
    if (box && box.isConnected) return box.shadowRoot;
    const parent = document.documentElement;
    if (!parent) return null;
    box = document.createElement("dc-call-streams");
    box.style.display = "none";
    box.attachShadow({ mode: "open" });
    parent.appendChild(box);
    return box.shadowRoot;
  }

  function place(el) {
    const r = root();
    if (r) r.appendChild(el);
    else waiting.push(el);
  }

  function note(track, kind) {
    try {
      if (!track || seen.has(track) || track.readyState !== "live") return;
      seen.add(track);
      const el = document.createElement(track.kind === "video" ? "video" : "audio");
      el.muted = true;
      el.setAttribute("data-kind", kind);
      el.setAttribute("data-at", String(Date.now()));
      el.srcObject = new MediaStream([track]);
      place(el);
      track.addEventListener("ended", () => { try { el.remove(); } catch (e) { /* gone */ } });
    } catch (e) { /* never break the call */ }
  }

  // Tracks noted before the page had an <html> element wait for it.
  document.addEventListener("readystatechange", () => {
    const r = root();
    while (r && waiting.length) r.appendChild(waiting.shift());
  });

  // Your microphone, camera and screen share.
  try {
    const MD = window.MediaDevices && window.MediaDevices.prototype;
    if (MD && typeof MD.getUserMedia === "function") {
      const gum = MD.getUserMedia;
      MD.getUserMedia = function getUserMedia(c) {
        return gum.call(this, c).then((s) => {
          try { s.getTracks().forEach((t) => note(t, t.kind === "audio" ? "mic" : "cam")); } catch (e) { /* keep the stream */ }
          return s;
        });
      };
    }
    if (MD && typeof MD.getDisplayMedia === "function") {
      const gdm = MD.getDisplayMedia;
      MD.getDisplayMedia = function getDisplayMedia(c) {
        return gdm.call(this, c).then((s) => {
          try { s.getTracks().forEach((t) => note(t, "share")); } catch (e) { /* keep the stream */ }
          return s;
        });
      };
    }
  } catch (e) { /* not available here */ }

  // What the others send.
  try {
    const PC = window.RTCPeerConnection;
    if (typeof PC === "function") {
      const listen = EventTarget.prototype.addEventListener;
      const Wrapped = new Proxy(PC, {
        construct(target, args, newTarget) {
          const pc = Reflect.construct(target, args, newTarget);
          try { listen.call(pc, "track", (e) => note(e.track, "remote")); } catch (e) { /* keep the call */ }
          return pc;
        },
      });
      window.RTCPeerConnection = Wrapped;
      if (window.webkitRTCPeerConnection === PC) window.webkitRTCPeerConnection = Wrapped;
    }
  } catch (e) { /* not available here */ }
})();
