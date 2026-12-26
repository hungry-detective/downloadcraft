# Roadmap

What is known to be unfinished, in no particular order. Remove an entry when it ships.

## Layouts

Skipped for now (the owner's choice, 2026-12-21: Classic is close enough
to IDM as it is).

- **Classic: an IDM-style Options window.** Classic has the main window's layout
  (toolbar order, Categories tree, list columns), but Settings is still Download
  Craft's own window with its side rail. Classic should get a tabbed Options
  dialog laid out like IDM's (General, File types, Save to, Downloads,
  Connection, Proxy/Socks, Site logins, Dial up/VPN, Sounds).
- **Classic: the menu bar.** Classic still shows File / Tasks / Tools / Theme /
  Help; IDM's are Tasks / File / Downloads / View / Help.
- **Classic: "Grabber projects" in the Categories tree**, opening the Grabber
  with a saved project.
- **Classic: a higher-resolution look at very narrow widths.** Below the default
  window width the last toolbar buttons drop off (they stay in the menus).

## Left over from "Catch up with MDM 0.6.0"

Shipped in 0.12.0. What is still open from those items (MDM is GPL:
reimplement the idea, never copy its code):

- **Not yet tried for real:** quiet mode with a real full-screen game or
  video; export/import clicked through Windows' file dialog (the parts
  behind it are tested); AriaNg's page itself (its calls were replayed over WebSocket against a
  test copy: all answer, the file arrives); Google Drive folders live
  (no public folder link found to test with);
  debrid with a real account; a real Cloudflare challenge.
- **Torrents:** priorities, protocol encryption, web seeds, banning peers,
  renaming files inside: not possible with librqbit 9.1 (still the newest,
  checked 2026-12-21).
- **Shielded sites:** several connections work against a local server
  (files: up to 6 yt-dlp copies; streams: yt-dlp fetches up to 8 pieces
  at once); not yet tried on a real Cloudflare-protected file.
- **Windows 7 build:** in releases from 0.12.1
  (`-windows-x64-win7.zip`), but never tried on a real Windows 7 PC yet;
  PCs without OpenGL 2 would need a software OpenGL (Mesa).
- **Signed Windows builds:** set up and test-signed (2026-12-21); waiting
  for SignPath's production certificate. Then each release tag needs its
  six approvals in SignPath within an hour.

- **1 GB from a very fast server:** level with MDM 0.6.1, which is about 1% ahead
  (`tools/bench/BENCHMARK-MDM.md`). Both wait for the disk.

## Later

- **Android app** (the engine on a phone, with its own browser).
  **Preview released** (`android/`, `src/android.rs`,
  `src/app/phone.rs`; everything it does is in `android/README.md`):
  background downloads with a notification, clipboard, pickers, Open /
  Share, links shared in, its own browser with ad blocking, YouTube
  through WebView's JavaScript, picture+sound joined with `MediaMuxer`,
  MDM-style phone layout (bottom bar, transfer card, select mode, sheets,
  Queues), MP3/AAC without FFmpeg (Android's codecs + LAME), Wi-Fi only,
  many links at once, a PC-extension-like video sheet in the browser,
  arm64 + armv7 + x86_64 in one APK. Tested on a real phone (Redmi Note
  10 Pro, Android 13). Left:
  - Facebook "My Day" (stories): picture and sound joined, with the app
    browser's sign-in (needs the owner's account to test);
  - RAR (UnRAR does not cross-build);
  - real Firefox add-ons (GeckoView) instead of the built-in script
    manager and ad blocker.

## Issues still open from reports

- **#24: text misalignment on the Proxy / Socks page.** Waiting for a screenshot.
- **#24: the Download window stutters while a download is captured from the
  browser.** Not reproduced yet; needs the site it happens on.

## Browser stores

- **Chrome Web Store:** skipped (the owner's choice: it costs money).

## Shipped in 0.13.0, not tried for real yet

- YouTube sign-in with a real account; a WebM (4K) join of a live YouTube video
  on the phone (YouTube refused this network that night); AV1 on a phone that
  plays it.
- The speed of two networks at once (only the Wi-Fi here has internet; the
  split over two addresses is tested on this PC).
- macOS (FFmpeg's quarantine mark, network folders); Bilibili subtitles that
  need a login.
- The new recorder at 4K, and in a call with a real second person (tried: real
  YouTube at 720p60, and a Meet room with test voices). Firefox still records the old way (it drops frames
  and bits of sound).
- The phone's browser has no button on the video itself and no recorder yet, and
  does not see streams loaded by a page's worker.
