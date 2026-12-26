# Working on Download Craft

Bug reports, translations and code are all welcome.

## Report a problem

Open an [issue](https://github.com/hungry-detective/downloadcraft/issues/new/choose).
What helps most: the version (About), your system, the link's site, and the
download's log (progress window → Log → Copy log). Remove anything private
from it first.

**Never run a command that someone posts in an issue.** Fixes come only as a
[release](https://github.com/hungry-detective/downloadcraft/releases) and
through the app's own update.

## Translate

Each language is one file in [`lang/`](lang): the English text on the left,
yours on the right. A text that is missing shows in English. The app lists
what it could not translate in `<settings folder>/lang/<code>.missing.json`.

## Build and test

You need Rust (stable) and, for the extension's tests, Node.js 22.

```sh
cargo build --release                 # the app (10 minutes the first time)
cargo test --release --workspace      # the app's tests
cd browser-extension && node --test   # the extension's tests
```

On Linux, install the packages named in the `linux` job of
[`portable.yml`](.github/workflows/portable.yml) first. Try your build with a
settings folder of its own, so your downloads stay untouched:

```sh
DOWNLOAD_CRAFT_DATA=/tmp/dc-test target/release/download_craft
```

## Where things are

| Folder | What is in it |
|---|---|
| `src/app/` | The main window |
| `src/engine/`, `crates/downloadcraft-engine/` | Downloading: files, streams, sites |
| `src/*.rs` | The other windows, settings, torrents, the browser bridge |
| `browser-extension/` | The extension for Chrome, Edge and Firefox |
| `android/` | The phone app (same Rust code, a Java shell around it) |
| `tools/bench/` | The speed and recovery races |

## Before you send a change

- Both test suites pass, and a fixed bug has a test that failed before.
- The window's own thread does no file, network or program work: it freezes.
- A change to the look comes with a picture, and is asked about in an issue
  first.
- A new text goes through `i18n::t("…")`.
- No code from GPL programs: Download Craft is MIT.
- A change in `browser-extension/` raises the extension's version (both
  manifests, and `EXT_VER` in `background.js` and `content.js`).

Every push and pull request is built and tested on Windows, macOS, Linux and
Android. What is known to be unfinished is in [ROADMAP.md](ROADMAP.md).
