# Roadmap

What is known to be unfinished, in no particular order. Remove an entry when it ships.

## Layouts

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
  video; export/import clicked through in the app; statistics counting a
  real download; chapters and sound language on a real video; torrent
  trackers/peers on a real swarm; site rules' proxy and certificate
  options; aria2 RPC inside AriaNg or a browser add-on; Google Drive
  folders live; debrid with a real account; a real Cloudflare challenge.
- **Archives:** test them in server mode too (`--server` has its own
  finish code); "pick files from a ZIP" as one row per file (written and
  set aside: scratchpad `zip-pick-v2`).
- **Torrents:** priorities, protocol encryption, web seeds, banning peers,
  renaming files inside: not possible with librqbit 9.1.
- **aria2 RPC:** WebSocket (`ws://`) and its notifications.
- **Send to another computer:** HLS / yt-dlp / torrent progress does not
  travel (they go as links); the menu is not shown for torrents.
- **Preview:** the engine fills parts evenly, not the start first, so a
  player may pause; HLS / yt-dlp downloads preview only when finished.
- **Shielded sites:** a file behind a shield downloads on one connection
  (yt-dlp's).
- **Windows 7 build:** the `windows7` CI job (artifact `Windows7-untested`)
  needs a try on real Windows 7 and a software OpenGL (Mesa) for PCs
  without GL 2.
- **Signed Windows builds** (SignPath for open source). Ready, waiting on
  the owner: apply at signpath.org/apply, set up the project, save the
  secret `SIGNPATH_API_TOKEN` and variable `SIGNPATH_ORGANIZATION_ID`; then
  one release to try it (`CODE-SIGNING.md`).

## Later

- **Android app** (the engine on a phone, with its own browser).
  **Started, not released yet:** built like MDM's: the desktop program
  itself (`src/main.rs`, engine and egui interface) as
  `libdownloadcraft.so` in a GameActivity (`android/`, `src/android.rs`;
  build with `android\build.ps1`, see `android/README.md`). Tested on an
  Android 14 emulator: the list and Settings draw, typing works (the
  keyboard's text is passed to egui by hand), and a real download saved
  to `Android/data/com.downloadcraft.app/files/Download`. Phone layout
  done (`src/app/phone.rs`; try it on the PC with `DOWNLOAD_CRAFT_PHONE=1`):
  top bar with a live summary, search, Settings; filter chips (All /
  Active / Done, Paused / Failed and file types when they have items);
  cards with type tile, progress, speed, time left and one round
  pause/resume/retry button; tap a card for its sheet (Pause, Resume,
  Try again, Download again, Remove, delete the file too); "Add link"
  opens the add sheet; failures in plain words. To do:
  - moving the cursor inside a text box (only typing and Backspace at the
    end reach egui), paste from the phone's clipboard;
  - downloads in the background with a notification (a foreground
    service), clipboard, file pickers, Open file;
  - yt-dlp and FFmpeg on the phone; RAR (UnRAR does not cross-build);
  - other windows (progress, Download complete...) as screens;
  - a release signing key, then the APK in releases (and CI).

## Issues still open from reports

- **#24: text misalignment on the Proxy / Socks page.** Waiting for a screenshot.
- **#24: the Download window stutters while a download is captured from the
  browser.** Not reproduced yet; needs the site it happens on.

## Browser stores

- **Chrome Web Store** (one-time USD 5 registration) if wanted.

## Speed

- **Benchmark against MDM** on the same files and servers, and record the numbers.
- Keep a connection's TCP/TLS session when its part is split, instead of
  opening a new one for the next piece. (Connections now grow 8 → 12 → 16
  within about 4 s: `tools/bench/grow.py` measures it.)
- `app/mod.rs` still holds `update()`, one 3,400-line function that draws
  the whole main window: split it into parts (toolbar, list, side bar,
  dialogs) one at a time, checking the window after each.

## Smaller items

- **Not yet checked in the running app:** the four layout thumbnails in
  Settings → Appearance at small widths, the torrent peer table's Client column,
  the restore icon of a maximized window, and the search box when focused.
