# Download Craft for Android

The Android app is the desktop program itself: `src/main.rs` and everything
under it (engine, torrents, queues, the egui interface) built as a library,
`libdownloadcraft.so`, that a small Android activity loads. Android's
GameActivity gives it the screen, touches and the soft keyboard.

| Part | What it is |
|---|---|
| `rust/Cargo.toml` | The library build: same source as the desktop, its own dependency list. Libraries with no Android version are replaced by Android versions in `rust/stubs/`: `arboard` (clipboard), `rfd` (Android's folder and file pickers), `notify-rust` (notifications), `trash`. They and the app call the Java side through `rust/stubs/dcjni` (raw JNI, one method). |
| `../src/android.rs` | The entry point (`android_main`): logging to logcat, data and download folders, the app shared by the window and a background thread (downloads go on and the notification moves while the app is in the background), links coming in, the keyboard kept in step with egui's text boxes. |
| `../src/app/phone.rs` | The phone layout (bottom bar, transfer card, cards, sheets, select mode, Queues) and the app's side of the Android hooks (`droid_*`). |
| `app/` | The Android package. `MainActivity.java` (a GameActivity); `Platform.java`, everything Rust asks of Android (`Platform.call(name, args)`: clipboard, notifications, Open / Share / folder, pickers, joining a video's picture and sound with `MediaMuxer`, free space, network); `TransferService.java`, the foreground service that keeps downloads going with a notification (Pause all) and a wake and Wi-Fi lock; `BrowserActivity.java` + `AdHosts.java`, the built-in browser. `ShareActivity.java` + `SharedLink.java`, the sheet over another app for a shared link and what that app may send along (`docs/ANDROID-INTENTS.md`); it starts the app without its window (`Platform.begin`). |

## Build

Needs the Android SDK with NDK 28 (`sdkmanager "ndk;28.2.13676358"`), Java 17,
Rust's Android targets and cargo-ndk:

```powershell
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
cargo install cargo-ndk
```

Then, from this folder:

```powershell
.\build.ps1          # release APK: app\build\outputs\apk\release\
.\build.ps1 -Debug   # debug APK
```

The APK holds 64-bit phones (arm64-v8a), older 32-bit phones (armeabi-v7a)
and emulators (x86_64). The first build takes 10+ minutes. Install on a phone or emulator with
`adb install -r <apk>`; the log is `adb logcat -s DownloadCraft`.

## Where things are on the phone

- Settings, the list and logs: the app's private storage
  (`DOWNLOAD_CRAFT_DATA`).
- Downloads: `Download/Download Craft` (Android 11+ lets an app save
  there without asking; Android 8-10 ask for the storage permission at the
  first start). When it is not writable: the app's own
  `Android/data/com.downloadcraft.app/files/Download`.
- Settings → the download folder and the add sheet's Change use Android's
  folder picker; a folder Android does not let apps write into is refused
  with a note (pick Download or a folder inside it).

## What the app does on a phone

- Bottom bar: Downloads, Browser, Queues, Settings.
- Downloads: transfer card (speed of everything, Pause all / Resume all,
  one bar, counts, time left, free space, Wi-Fi or mobile data), filter
  chips, cards (open a finished file from its button), long press to
  select (Resume / Pause / Delete), ⋮ for sort, Pause all, Resume all,
  Clear finished, history, the folder.
- A download's sheet: its figures, the bar of its connections, its
  address (a tap copies it), Open / Share / Folder, move to a queue,
  choose a torrent's files.
- Add sheet: Paste, a link already copied goes in by itself, a YouTube
  video's qualities as chips (MP3, M4A and AAC for the sound too), the
  folder with Change, a .torrent file from the phone. Several links pasted
  at once become one download each.
- Home's top bar: the download folder in one tap, search, the ⋮ menu (sort,
  pause/resume all, "Wi-Fi only": downloads pause on mobile data or a
  metered hotspot and go on when Wi-Fi is back).
- Links in: Share a link (or a message holding one) with the app, magnet
  links, .torrent files, and a browser's "open with" for files.
- In the background: a notification with every download, a bar, the time
  left and Pause all; "Download complete" with Open and Share.
- Video pictures and sounds (YouTube's 1080p and up, DASH) are joined with
  Android's own `MediaMuxer`: MP4 for H.264 + AAC, WebM for VP9 + Opus. The
  YouTube reader picks H.264 or VP9 with sound in the same container on a
  phone (`choose_for`; Android 13 cannot put AV1 in MP4). When the muxer
  still refuses the sound, it is made AAC first (`muxOrConvert`).
- MP3 / AAC without FFmpeg: Android's decoder makes raw PCM (`toPcm`), LAME
  (`mp3lame-encoder`, built from its C source) makes the MP3 at V2 like the
  desktop; AAC is copied out of the M4A, or encoded by Android's AAC encoder
  (`toAac`).
- Browser: address bar (search with Google, DuckDuckGo, Bing, Brave or
  Startpage), back, forward, reload, home; ad and tracker blocking with a
  per-site switch; "Video found" button for a playing video or stream (or a
  YouTube / X / TikTok / Facebook page, opened in the add sheet to pick the
  quality). Its sheet works like the PC extension's popup: one card per
  video with the page's title as the name, the page's picture, the length
  and size, and quality chips read from the HLS master playlist (its
  variant playlists get no cards; init pieces, segments and files under
  512 KB are left out). Streams go to the app with the Referer the player
  used (an embedded player's own site); every file download and a long-pressed link go to the app with
  the page's cookies, agent and Referer; desktop site; full-screen video;
  uploads; offered as a browser for web links.

## Not done yet

- yt-dlp is not on the phone (it needs Python): a site only yt-dlp knows
  fails with "open it in Browser, play the video, then tap Download", and
  its sheet has "Find the video in Browser". YouTube, X, TikTok and
  Facebook have the app's own readers.
- RAR archives (UnRAR's build fails when cross-built from Windows).
- The browser has one tab, and its blocker is a short built-in host list
  (not EasyList).
- Android 15 limits a data-sync foreground service to 6 hours a day.
- Some desktop windows (Download complete, About, the setup window) have
  no phone screen; the notification and the item sheet stand in.
- Release signing key: CI signs with the `ANDROID_KEYSTORE_BASE64`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`
  secrets (locally: `DC_KEYSTORE`, `DC_KEYSTORE_PASSWORD`, `DC_KEY_ALIAS`,
  `DC_KEY_PASSWORD`). Until they are set, the APK is signed with a debug
  key, and a newer APK will not install over an older one (uninstall first).
