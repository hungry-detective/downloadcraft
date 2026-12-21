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
  - the release key: CI builds the APK for every release (`android`
    job), signed with a throwaway debug key until the owner runs
    `android/make-release-key.ps1` (newer APKs then install over older).

## Issues still open from reports

- **#24: text misalignment on the Proxy / Socks page.** Waiting for a screenshot.
- **#24: the Download window stutters while a download is captured from the
  browser.** Not reproduced yet; needs the site it happens on.

## Browser stores

- **Chrome Web Store:** skipped (the owner's choice: it costs money).
