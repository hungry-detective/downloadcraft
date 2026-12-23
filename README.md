<div align="center">

<img src="assets/icon.png" alt="Download Craft" width="96">

# Download Craft

**A fast, free download manager — with a browser extension that catches the videos other tools miss.**

Multi-connection downloads, a queue and scheduler, YouTube and 1,000+ sites through its own
yt-dlp, and an extension that works with the app — or on its own.

<a href="https://github.com/hungry-detective/downloadcraft/releases"><img src="https://img.shields.io/github/downloads/hungry-detective/downloadcraft/total?style=for-the-badge&label=downloads&color=22c55e&logo=github&logoColor=white" alt="Total downloads" height="48"></a>

[![Latest release](https://img.shields.io/github/v/release/hungry-detective/downloadcraft?label=latest&style=flat-square&color=3b82f6)](https://github.com/hungry-detective/downloadcraft/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-a78bfa?style=flat-square)](LICENSE)
[![Made with Rust](https://img.shields.io/badge/made%20with-Rust-f97316?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org)

<br>

[![Download for Windows](https://img.shields.io/badge/Download-Windows-0078D4?style=for-the-badge&logo=data:image/svg%2bxml;base64,PHN2ZyB4bWxucz0naHR0cDovL3d3dy53My5vcmcvMjAwMC9zdmcnIHZpZXdCb3g9JzAgMCAyNCAyNCc+PHBhdGggZmlsbD0nd2hpdGUnIGQ9J00yIDQuMmw4LjUtMS4ydjguNEgyek0xMS42IDIuOUwyMiAxLjV2OS45SDExLjZ6TTIgMTIuNmg4LjVWMjFMMiAxOS44ek0xMS42IDEyLjZIMjJ2OS45bC0xMC40LTEuNHonLz48L3N2Zz4=)](https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-windows-x64-setup.exe)
&nbsp;
[![Download for macOS](https://img.shields.io/badge/Download-macOS-111111?style=for-the-badge&logo=apple&logoColor=white)](https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-macos-Universal.zip)
&nbsp;
[![Download for Linux](https://img.shields.io/badge/Download-Linux-E95420?style=for-the-badge&logo=linux&logoColor=white)](https://github.com/hungry-detective/downloadcraft/releases/tag/v0.12.4)

[![Chrome / Edge extension](https://img.shields.io/badge/Extension-Chrome%20%2F%20Edge-4285F4?style=for-the-badge&logo=googlechrome&logoColor=white)](https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-Chrome-0.11.51.zip)
&nbsp;
[![Firefox extension](https://img.shields.io/badge/Extension-Firefox-FF7139?style=for-the-badge&logo=firefoxbrowser&logoColor=white)](https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-Firefox-0.11.51.xpi)

<br>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/platforms-dark.svg"><img src="docs/images/platforms-light.svg" alt="Runs on Windows 7, Windows 10, Windows 11, macOS, Ubuntu, Debian, Fedora, Linux Mint, Arch, openSUSE and Android" width="100%"></picture>

<sub><a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-windows-x64-win7.zip">Windows 7</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-windows-x64-setup.exe">Windows 10/11</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-macos-Universal.zip">macOS</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/downloadcraft_0.12.4_amd64.deb">Ubuntu / Debian / Mint</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/downloadcraft-0.12.4-1.x86_64.rpm">Fedora / openSUSE</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/downloadcraft-0.12.4-1-x86_64.pkg.tar.zst">Arch</a> · <a href="https://github.com/hungry-detective/downloadcraft/releases/download/v0.12.4/DownloadCraft-0.12.4-android.apk">Android (preview)</a> · <a href="#-install">all files</a></sub>

<br><br>

<picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/showcase-dark.png"><img src="docs/images/showcase-light.png" alt="Download Craft main window with a progress window and the Download File Info window" width="96%"></picture>

</div>

## 💡 Why switch to Download Craft

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/why-dark.svg"><img src="docs/images/why-light.svg" alt="Faster than IDM in all 4 speed tests, free forever, torrents built in, 10 languages" width="100%"></picture></p>

<p align="center"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/race-dark.svg"><img src="docs/images/race-light.svg" alt="Speed against IDM 6.43: 2.2 times faster on a 1 GB file, 3.2 times with connections cut, 1.2 times on a capped server, 14.8 times on a 1 MB file" width="100%"></picture><br>
<sub>Same PC and local test server, 8 connections each. <a href="#speed-measured">How we measured</a></sub></p>

**Faster than MDM too.** Against MDM 0.5.2, the other free download manager written in Rust,
Download Craft wins all 4 tests: 3.2× faster when connections drop, 2.2× faster on small files,
and ahead on big and speed-capped files. <a href="#faster-than-mdm">See the numbers</a>

|  | Download Craft | IDM 6.43 |
|---|---|---|
| Price | **Free forever** (MIT licence) | Paid licence after a trial |
| Torrents | **Built in**: magnet links and .torrent files, sharing up to a ratio you set | Not included |
| YouTube and 1,000+ sites | **Built in**, with its own yt-dlp kept up to date | Needs the browser extension |
| HLS / DASH streams, live recording | **Yes**, with size and time left | Through its browser extension |
| Browser extension works without the app | **Yes** | No |
| Languages | **10**, switched live | Many |
| Systems | **Windows 7 to 11, macOS, Linux (Ubuntu, Debian, Fedora, Mint, Arch, openSUSE), Android preview** | Windows only |
| Source code | **Open** | Closed |

---

## 🎬 See it in 90 seconds

https://github.com/user-attachments/assets/acd6afd0-926c-4e11-a718-3edf42c4f7c6

---

## ✨ What's new in 0.12.4

- **New home page on Android:** four buttons that change with what you are
  doing (Pause all, Select, Limit, Remote), names under every icon, and a
  link button that moves when you have copied a link.
- **See every connection on the phone too,** in the list and in a new
  download window like the PC's.
- **SD cards on Android:** choose phone storage, the card or a folder.
- **Freezes fixed:** a busy graphics card no longer holds the window up, and
  the app uses much less memory.
- **Video and sound are joined while they download,** so a big video is ready
  right after its last byte.
- **VPN extensions in the browser** (such as NordVPN's): downloads use their
  proxy with its sign-in.
- **Not enough space?** The app says so at once, not at 90%.

---

## 📸 Screenshots

Four layouts, each in dark and light (GitHub shows the one that matches your theme). Pick one in
**Theme → Layout**.

<table>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/main-craft-dark.png"><img src="docs/images/screens/main-craft-light.png" alt="Craft layout"></picture><p align="center"><b>Craft</b>: the app's own layout</p></td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/main-classic-dark.png"><img src="docs/images/screens/main-classic-light.png" alt="Classic layout"></picture><p align="center"><b>Classic</b>: a classic download manager's toolbar and sidebar</p></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/main-petal-dark.png"><img src="docs/images/screens/main-petal-light.png" alt="Petal layout"></picture><p align="center"><b>Petal</b>: summary tiles and downloads as cards</p></td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/fileinfo-craft-dark.png"><img src="docs/images/screens/fileinfo-craft-light.png" alt="Download File Info window"></picture><p align="center"><b>Download File Info</b>: the real name and size before it starts</p></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/progress-craft-dark.png"><img src="docs/images/screens/progress-craft-light.png" alt="Progress window with eight connections"></picture><p align="center"><b>Progress</b>: speed, time left and every connection</p></td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/settings-classic-dark.png"><img src="docs/images/screens/settings-classic-light.png" alt="Classic Options window"></picture><p align="center"><b>Options</b>: the Classic layout's compact settings</p></td>
  </tr>
  <tr>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/main-pelican-dark.png"><img src="docs/images/screens/main-pelican-light.png" alt="Pelican layout"></picture><p align="center"><b>Pelican</b>: a side list, details beside it and an address box below</p></td>
    <td width="50%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/settings-craft-dark.png"><img src="docs/images/screens/settings-craft-light.png" alt="Settings window"></picture><p align="center"><b>Settings</b>: looks, engine, proxy, rules, remote control</p></td>
  </tr>
</table>

### 📱 On Android

The phone app is the same program with the same engine: every connection of a download, a browser that
finds videos, and downloads sent between your phone and your PC. Install it from the
[downloads](#-install) below.

<table>
  <tr>
    <td width="33%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/phone-home-dark.png"><img src="docs/images/screens/phone-home-light.png" alt="Android home page with two running downloads"></picture><p align="center"><b>Home</b>: each download with its connections; Pause all, Select, Limit and Remote on top</p></td>
    <td width="33%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/phone-window-dark.png"><img src="docs/images/screens/phone-window-light.png" alt="A download opened on Android"></picture><p align="center"><b>A download</b>: info, speed, settings and log, like on the PC</p></td>
    <td width="33%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/phone-layout-dark.png"><img src="docs/images/screens/phone-layout-light.png" alt="Layout page in the Android settings"></picture><p align="center"><b>Layout</b>: choose how a running download looks</p></td>
  </tr>
</table>

<table>
  <tr>
    <td width="38%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/phone-remote-dark.png"><img src="docs/images/screens/phone-remote-light.png" alt="Remote control page on Android"></picture><p align="center"><b>Remote control on the phone</b>: pair with a PC once, by QR code or on the same Wi-Fi</p></td>
    <td width="62%" valign="top"><picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/screens/remote-pc-dark.png"><img src="docs/images/screens/remote-pc-light.png" alt="Remote control page on the PC"></picture><p align="center"><b>Remote control on the PC</b>: then links, unfinished downloads and files go both ways</p></td>
  </tr>
</table>

<table>
  <tr>
    <td width="50%" valign="top">
      <img src="docs/screenshot-extension-popup.png" alt="Extension popup with Download with app and Download in browser sections">
      <p><b>Extension popup</b> — every video on the page, with the app or in the browser alone.</p>
    </td>
    <td width="50%" valign="top">
      <img src="docs/screenshot-extension-downloads.png" alt="Extension Downloads tab">
      <p><b>Downloads tab</b> — browser downloads and the app's queue, side by side.</p>
    </td>
  </tr>
</table>

<p align="center">
  <picture><source media="(prefers-color-scheme: dark)" srcset="docs/images/extension-buttons-dark.png"><img src="docs/images/extension-buttons-light.png" alt="The Download button and the small round download button on a video player, and the extension's Settings tab" width="100%"></picture><br>
  <b>On every player</b>: a <b>Download</b> button by the video. Switch on <b>Small download button</b> in the
  extension's Settings and it becomes a small round icon in the corner.
</p>

---

## 🚀 Features

**Downloading**
- **Dynamic segmentation** (1–32 connections): a free connection takes over half of whatever would finish
  last, so no connection idles while another crawls. Crash-safe resume, self-healing connections and
  automatic link refresh. See [the engine](#-the-engine).
- A global speed limit, per-download connections and a per-server connection cap.
- Queue with concurrency limit, scheduler, retry-all-failed and finish actions (shutdown / sleep / hibernate).
- Smart names from the server or the video title; safe auto-rename or overwrite; optional SHA-256 check.
- HLS and DASH streams (live recording, AES-128), video + audio merged with FFmpeg.

**Video sites**
- YouTube and 1,000+ sites through the app's own **yt-dlp**, kept up to date automatically — 1080p, 4K
  and merged audio + video. A portable JavaScript runtime installs in one click.
- Facebook / Instagram reels, Vimeo, Bilibili and generic players detected from the page itself.

**Browser extension (Chrome, Edge, Brave, Firefox)**
- Catches videos from network traffic, manifests and page data — HLS, DASH, MP4/WebM, subtitles.
- *Download this video* bar on players, quality menus with sizes, right-click *Download all links*.
- Works **without the app**: downloads, joins and saves videos in the browser.
- **IDM-style hand-off.** A browser download is *paused*, handed to the app, and resumed in the browser
  if the app can't take it, so nothing is lost. Form (POST) downloads, the browser's own request headers,
  its proxy and the server it used all go along. Hold **Alt** while clicking to keep a download in the
  browser.
- **A live connection to the app.** Capture settings (file types, excluded sites, minimum size) are
  edited in the app and pushed to the browser, with notifications when downloads finish. Site rules
  update from the project without a new extension release.
- **Safety net.** YouTube runs the app's own engine or yt-dlp first (your choice in Settings), and the
  other one takes over if it fails. A file the server refuses to the app is fetched inside the open
  page instead. A video the app can't get is downloaded in the browser.

**App**
- System / Dark / Light themes, status sidebar, search, sortable and resizable columns, bulk actions.
- File names in any script (Bangla, Arabic, CJK …) with proper Indic shaping.
- Clipboard detection, notifications, tray icon, antivirus hook, and a CLI that shares the same queue.

---

## ⚡ The engine

The download engine is a separate, reusable Rust crate,
[`crates/downloadcraft-engine`](crates/downloadcraft-engine). Use it to make your own downloader fast
too (MIT).

- **Work stealing.** When a connection finishes, it splits the part that will finish last, in
  proportion to the measured speeds. A slow connection never holds the whole download back, and very
  slow ones are reopened.
- **The first request is the probe.** Downloading starts at once; more connections join as soon as the
  server shows it supports ranges.
- **One pre-allocated file.** There is no joining of parts at the end, so bytes are not copied a second
  time.
- **Crash-safe resume.** A journal of the missing ranges is flushed every few seconds. A changed server
  file (size, ETag, Last-Modified) is detected instead of being stitched onto old bytes.
- **Self-healing.** HTTP 429/503 lowers the connection count, a per-IP connection limit is detected,
  and cut or stalled connections resume where they stopped.
- **Expired links.** A refused signed link is retried through its original URL, or re-resolved from
  its page, keeping every byte already downloaded.
- **Checks every reply.** A wrong `Content-Range`, a different size, or an HTML error page instead of
  the file is caught before it can corrupt the download.
- **ZIP preview.** `download_craft peek <url>` lists what's inside a remote ZIP without downloading it.

Measured on a home connection (100 MB, 8 connections) against 0.9.8: speedtest.belwue.net went from
70.6 s to **21.4 s**, and mirror.nforce.com from 28.2 s to **19.7 s**.

```rust
let done = downloadcraft_engine::Downloader::new(reqwest::Client::new())
    .download(Job::new(url, "file.iso"), progress, control)
    .await?;
```

---

<a id="speed-measured"></a>

## ⏱️ Speed, measured

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/images/bench-dark.svg">
    <img src="docs/images/bench-light.svg" alt="Time to finish: Download Craft, IDM 6.43 and a one-connection download in four tests" width="100%">
  </picture>
</p>

Download Craft, IDM 6.43 build 18 and a one-connection download (what a browser does), on the
same PC and the same local test server, with the same files. Both download managers used 8
connections. Every program is timed the same way: from the first request it sends to the server
until the whole file is in place and the program has let go of it. Each test ran three times and
the chart shows the middle run. Every file up to 300 MB was checked byte for byte against the
original, and the 1 GB file by its size.

| Test | Download Craft | IDM 6.43 | |
|---|---|---|---|
| 1 GB file | **2.9 s** | 6.5 s | **2.2× faster** |
| 300 MB, each connection capped at 4 MB/s | **9.4 s** | 10.8 s | **1.2× faster** |
| 300 MB, connections cut every 20 MB | **0.89 s** | 2.8 s | **3.2× faster** |
| 1 MB file | **18 ms** | 266 ms | **15× faster** |

IDM was handed each download from Chrome through its extension, and our script pressed its
Start Download button the moment its window opened, so IDM's times include that window (a
person would take longer). Download Craft ran from its command line (`download_craft get`).

A local server shows what each program does, not your internet speed. On a real connection the
gain depends on the server. The test scripts and these results are in [`tools/bench`](tools/bench),
so you can run it yourself.

<a id="faster-than-mdm"></a>

### Against MDM

MDM (Mister Download Manager) 0.5.2 is free and written in Rust like Download Craft. Same PC,
same test server, same files, 8 connections each, both started from their command line. Each test
ran five times; the table shows the middle run.

| Test | Download Craft | MDM 0.5.2 | |
|---|---|---|---|
| 1 GB file | **2.99 s** | 3.09 s | **3% faster** |
| 300 MB, each connection capped at 4 MB/s | **9.45 s** | 9.52 s | **faster** (the best possible is 9.375 s) |
| 300 MB, connections cut every 20 MB | **0.32 s** | 1.01 s | **3.2× faster** |
| 1 MB file | **26 ms** | 56 ms | **2.2× faster** |

Every run and how it was measured: [`tools/bench/BENCHMARK-MDM.md`](tools/bench/BENCHMARK-MDM.md).

## 🛠️ Built our own way

Download Craft is not a copy of Internet Download Manager and was not reverse-engineered from it.
We used IDM, liked how it works, and built the same ideas again from scratch, our own
way, in Rust. It contains no IDM code.

---

## 📦 Install

| Platform | Download | How |
|---|---|---|
| **Windows 10/11** | `DownloadCraft-0.12.4-windows-x64-setup.exe` or `DownloadCraft-0.12.4-windows-x64-portable.zip` | Run the installer (no administrator rights), or extract the zip and run `download_craft.exe`. |
| **macOS 12+** | `DownloadCraft-0.12.4-macos-Universal.zip` | Move *Download Craft.app* to Applications (development build, not notarized — right-click → Open the first time). |
| **Ubuntu / Debian / Mint** | `downloadcraft_0.12.4_amd64.deb` | `sudo apt install ./downloadcraft_0.12.4_amd64.deb` |
| **Fedora** | `downloadcraft-0.12.4-1.x86_64.rpm` | `sudo dnf install ./downloadcraft-0.12.4-1.x86_64.rpm` |
| **Other Linux** | `DownloadCraft-0.12.4-x86_64.AppImage` | Make it executable and open it. |
| **Windows on ARM / 32-bit** | `DownloadCraft-0.12.4-windows-arm64-setup.exe` / `DownloadCraft-0.12.4-windows-x86-setup.exe` (or the `-windows-arm64.zip` / `-windows-x86.zip`) | Same as Windows 10/11. |
| **Linux ARM64** | `downloadcraft_0.12.4_arm64.deb`, `downloadcraft-arm64-0.12.4-1.aarch64.rpm` or `DownloadCraft-arm64-0.12.4.AppImage` | Same as the x86-64 files. |
| **Arch / Manjaro / EndeavourOS** | `downloadcraft-0.12.4-1-x86_64.pkg.tar.zst` | `sudo pacman -U ./downloadcraft-0.12.4-1-x86_64.pkg.tar.zst` |
| **openSUSE** | `downloadcraft-0.12.4-1.x86_64.rpm` | `sudo zypper install ./downloadcraft-0.12.4-1.x86_64.rpm` (or use the AppImage). |
| **Windows 7 SP1 / 8.1 (64-bit)** | `DownloadCraft-0.12.4-windows-x64-win7.zip` | Extract and run `download_craft.exe`. Draws with OpenGL, no desktop notifications. New: please tell us how it works for you. |
| **Android 8+ (preview)** | `DownloadCraft-0.12.4-android.apk` | Open the file on your phone and allow installing it. Preview: downloads keep running in the background; the app updates itself. |

**Browser extension**
1. **Chrome / Edge / Brave:** extract `DownloadCraft-Chrome-0.11.51.zip`, open `chrome://extensions`, turn on
   *Developer mode*, choose **Load unpacked** and pick the `browser-extension` folder.
2. **Firefox:** open `about:debugging#/runtime/this-firefox` → **Load Temporary Add-on…** → pick
   `DownloadCraft-Firefox-0.11.51.xpi`.
3. In the app, open **Settings → Browser Integration** and press **Install** for your browser, so the
   extension can talk to the app. (Without it, the extension still downloads in the browser.)

Your queue and settings live in `%APPDATA%\download_craft` (Windows) and carry over between versions.

**Code signing:** Windows builds are signed through SignPath once that is set up; see the
[code signing policy](CODE-SIGNING.md). Free code signing provided by
[SignPath.io](https://about.signpath.io), certificate by [SignPath Foundation](https://signpath.org).

---

## 🛠️ Build from source

Prerequisites: [Rust stable](https://www.rust-lang.org/tools/install) (MSVC build tools on Windows).

```powershell
cargo build --release   # target\release\download_craft.exe (portable)
cargo test --workspace  # app + engine crate: unit and local HTTP tests (no network needed)
node --test browser-extension/*.test.js   # extension tests
```

Packaging: `python scripts/package.py --platform windows --arch x64` (see [PORTABLE-BUILDS.md](PORTABLE-BUILDS.md)
for macOS and Linux).

**Command line:** `download_craft.exe add "https://example.com/file.zip"`,
`download_craft.exe get "https://example.com/file.zip" -o out.zip`,
`download_craft.exe peek "https://example.com/file.zip"`, `download_craft.exe --help`.

---

## 📄 License

MIT — free for open-source, closed-source and commercial use. See [`LICENSE`](LICENSE);
[`NOTICE.md`](NOTICE.md) lists the bundled third-party assets (Material Icons, fonts).

<div align="center"><sub>Screenshots use Blender Foundation open movies (CC BY) and public test streams.</sub></div>
