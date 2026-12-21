# Download Craft for Android

The Android app is the desktop program itself: `src/main.rs` and everything
under it (engine, torrents, queues, the egui interface) built as a library,
`libdownloadcraft.so`, that a small Android activity loads. Android's
GameActivity gives it the screen, touches and the soft keyboard.

| Part | What it is |
|---|---|
| `rust/Cargo.toml` | The library build: same source as the desktop, its own dependency list. Libraries with no Android version are replaced by small stand-ins in `rust/stubs/` (file dialogs, clipboard, trash, desktop notifications). |
| `../src/android.rs` | The entry point (`android_main`): logging to logcat, data and download folders, starts the app. |
| `app/` | The Android package: `MainActivity.java` (a GameActivity), the manifest, the icon. |

## Build

Needs the Android SDK with NDK 28 (`sdkmanager "ndk;28.2.13676358"`), Java 17,
Rust's Android targets and cargo-ndk:

```powershell
rustup target add aarch64-linux-android x86_64-linux-android
cargo install cargo-ndk
```

Then, from this folder:

```powershell
.\build.ps1          # release APK: app\build\outputs\apk\release\
.\build.ps1 -Debug   # debug APK
```

The first build takes 10+ minutes. Install on a phone or emulator with
`adb install -r <apk>`; the log is `adb logcat -s DownloadCraft`.

## Where things are on the phone

- Settings, the list and logs: the app's private storage
  (`DOWNLOAD_CRAFT_DATA`).
- Downloads: `Android/data/com.downloadcraft.app/files/Download` (no
  permission needed; file managers show it).

## Not done yet

- Text boxes: `adb shell input text` came out garbled on the emulator
  (2026-12-22; the keyboard's own typing worked before): check on a phone.
- Downloads keep going only while the app is open (no background service
  and no notifications yet).
- File and folder pickers, clipboard, "Open file": stand-ins that do nothing.
- RAR archives (UnRAR's build fails when cross-built from Windows).
- yt-dlp and FFmpeg are not bundled: sites that need them don't work yet.
- Windows that are their own program on the desktop (Settings, progress,
  Download complete...) don't open.
- Release signing key: CI signs with the `ANDROID_KEYSTORE_BASE64`,
  `ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_ALIAS`, `ANDROID_KEY_PASSWORD`
  secrets (locally: `DC_KEYSTORE`, `DC_KEYSTORE_PASSWORD`, `DC_KEY_ALIAS`,
  `DC_KEY_PASSWORD`). Until they are set, the APK is signed with a debug
  key, and a newer APK will not install over an older one (uninstall first).
