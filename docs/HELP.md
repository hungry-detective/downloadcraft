# Help

## A download failed

Press **Fix it** on it. Download Craft looks at the reason and does what helps:
finds a fresh link, uses your browser's sign-in, gets the newest yt-dlp, uses
fewer connections, or asks for another folder. What has arrived is kept.

A download cut off by the internet or a busy server is tried again by itself,
up to 8 times. Turn that off in Settings → Downloads.

**Protected videos** (Netflix, Prime Video and others with DRM) cannot be
downloaded.

## Videos

- **In the browser:** open the page, play the video, press *Download this
  video*. Get the extension for
  [Firefox](https://addons.mozilla.org/firefox/addon/download-craft/); for
  Chrome and Edge see [Install](../README.md#-install).
- **By link:** Add URL, paste the page's address, choose the quality.
- **Only a part:** set *From* and *To* before you add it.
- **Subtitles:** Settings → Downloads → *Save subtitles with videos*. It is off
  until you turn it on.
- **A whole playlist or season:** press *Playlist* in the extension's YouTube
  panel. Tick what you want, choose one quality, and add them all. Those you
  already have are not ticked.

## Folders

After three downloads from one site into the same folder, Download Craft asks
whether that site should always go there. Change it in Settings → Site rules.

## The phone

Pair it once: Settings → Remote control on the PC shows a code to scan. Then
either one can send downloads to the other.

## The app stopped answering

It writes a report and offers it at the next start. Sending it as an issue
helps: it holds no links or names.

**Never run a command that someone posts under an issue**, whatever it says it
fixes. Fixes come only through the app's own update and the
[releases page](https://github.com/hungry-detective/downloadcraft/releases).

## Where are my settings?

Windows: `%APPDATA%\download_craft`. Linux: `~/.config/download_craft`.
macOS: `~/Library/Application Support/download_craft`. Each download's log is in
`logs` there.
