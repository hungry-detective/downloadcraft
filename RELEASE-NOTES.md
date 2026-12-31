# Download Craft 0.15.5

Facebook stories, photo posts with a song as one video, no more freezes while
an antivirus program looks at a window that opens, and phone updates you can
follow.

## What's new

- **Facebook: a picture with a song is one video now.** You get an MP4 with the
  picture and its whole song, on the PC and on the phone. Several pictures
  follow one another. The song alone (M4A or MP3) is still there to choose, and
  a post without a song is saved as its picture.
- **Facebook stories.** Paste or share a story's link (`facebook.com/share/...`
  or `facebook.com/stories/...`) and get its video. Facebook shows stories only
  to people who are signed in: on the PC, be signed in to Facebook in the
  browser that has the Download Craft extension, and leave it open; on the
  phone, sign in once in the app's own Browser. The app uses that sign-in for
  facebook.com only and does not store it. A story is gone after a day.
- **Android: a notification when a new version is out,** also while the app is
  closed. Tap it to update. "Check by itself" in About turns it off.

## Fixes

- **Windows: the window froze when you opened Settings (#80),** a progress
  window, Download complete, a file or a folder. Some antivirus programs check
  each program before it starts, for 15 seconds and more, and the window waited
  for that. It no longer waits.
- **Windows: Bitdefender removed Download Craft (#81).** At every start the app
  used the command line tool `reg.exe` to set "Start with Windows", magnet links
  and the browser connection. That looks like what malware does. It now asks
  Windows directly. After an update, the old program that is still running also
  keeps a normal name (`download_craft.old.exe`, not `.exe.dcold`). If your
  antivirus still complains, please tell us what it says.
- **Windows, portable copy: FFmpeg and the extension's folder also stay beside
  the program (#82)** when "Keep everything next to the program" is on
  (Settings → Appearance → Portable).
- **Android: the update showed no percent and no filling bar.** It stayed at
  "Connecting to GitHub" on many mobile networks, while it was downloading. You
  see this from the next update on.

## Install

**Windows 10/11.** Run `DownloadCraft-0.15.5-windows-x64-setup.exe` (installs
for your user, no administrator rights), or extract
`DownloadCraft-0.15.5-windows-x64-portable.zip` and run `download_craft.exe`.
Windows on ARM: `DownloadCraft-0.15.5-windows-arm64-setup.exe`; 32-bit
Windows: `DownloadCraft-0.15.5-windows-x86-setup.exe`. Windows 7/8.1
(64-bit): extract `DownloadCraft-0.15.5-windows-x64-win7.zip`. Already
installed: About → Check again.

**macOS 12+.** Unzip `DownloadCraft-0.15.5-macos-Universal.zip` and move
`Download Craft.app` into Applications. This build is not notarized: right-click
→ Open the first time.

**Linux (glibc 2.28+).** x86-64: `downloadcraft_0.15.5_amd64.deb` (Ubuntu,
Debian, Mint), `downloadcraft-0.15.5-1.x86_64.rpm` (Fedora, openSUSE),
`downloadcraft-0.15.5-1-x86_64.pkg.tar.zst` (Arch) or
`DownloadCraft-0.15.5-x86_64.AppImage`. ARM64:
`downloadcraft_0.15.5_arm64.deb`, `downloadcraft-arm64-0.15.5-1.aarch64.rpm`
or `DownloadCraft-arm64-0.15.5.AppImage`.

**Android 8+ (preview).** Open `DownloadCraft-0.15.5-android.apk` on your
phone and allow installing it.

**Browser extensions.** Firefox: install
[Download Craft from addons.mozilla.org](https://addons.mozilla.org/firefox/addon/download-craft/),
or load `DownloadCraft-Firefox-0.11.59.xpi` from
`about:debugging#/runtime/this-firefox`. Edge: install
[Download Craft from Edge Add-ons](https://microsoftedge.microsoft.com/addons/detail/download-craft/bmjjepniglflidaclilkibodbkdogoio).
Chrome and Brave: extract `DownloadCraft-Chrome-0.11.59.zip` and load the
extracted folder in `chrome://extensions`. With the app running, the
extension updates itself.

# Earlier: Download Craft 0.15.4

Facebook posts of a picture with a song, a tray on Linux that works on
Wayland too, and a full Polish translation.

## What's new

- **Facebook: posts of a picture with a song.** A link such as
  `facebook.com/share/p/...` was saved as a web page, or failed. Now you get the
  picture and its whole song (M4A) beside it, or the song alone as M4A or MP3.
  The post's picture, name and size show before you download, in Add download
  and in the phone's share sheet. Facebook gives the largest picture only to
  people who are signed in; without that it is 600 pixels wide.
- **Square corners for the progress window (#77).** Settings → Progress bar →
  Progress window corners. Rounded stays the default. It changes at once.
- **Polish translation,** complete now. Thank you, @dawid9707 (#78, #79)!

## Fixes

- **Linux: closing the window did nothing with the tray icon on (#76).** On
  Wayland, the way most new desktops draw windows, a program may not hide its
  own window. With the tray on, Download Craft now runs in a way that can.
  After you turn the tray on, restart Download Craft once.
- **Linux: FFmpeg was not installed by itself** when it was missing.
- **Android: pulling the list down (#76).** The list did not move unless a
  download had failed, and a quick pull was missed or opened a download. It now
  always follows your finger, quick pulls count, and it says so when there is
  nothing to try again.

# Earlier: Download Craft 0.15.3

A small release for Windows: less processor and graphics card use (#77).

## Fixes

- **Windows: high CPU and GPU use with no downloads running (#77).** Every
  movement of the mouse over the window made Download Craft draw the whole
  window again, up to 60 times a second. On a slower PC that could take most of
  the processor. Now it draws only when the mouse reaches a button, a row or
  something else that changes. Measured on our PC while moving the mouse over
  the window: 1-3% of one processor core instead of 14-20%, and 0.3% of the
  graphics card instead of 8%. Nothing looks different.

## Good to know

- If Download Craft still uses a lot of processor or graphics card while you do
  nothing, please tell us on GitHub. When its window keeps drawing by itself,
  the reason is now written to `%APPDATA%\download_craft\logs\idle.log`: attach
  that file if it is there.

# Earlier: Download Craft 0.15.2

A small release for Android and Linux (#76).

## What's new

- **Linux: an icon in the notification area.** A click brings the window up; a
  right click shows the running downloads, Pause all, Resume all, Settings and
  Exit. The icon has a white face, so it is clear on light, dark and coloured
  panels.
- **Linux: two switches in Settings → Appearance → Window.** "Minimize to
  system tray instead of quitting" shows the icon and keeps downloads running
  when the window is closed. "Start when you sign in" starts Download Craft
  with your desktop. If you already use Download Craft on Linux, turn the first
  one on yourself: it was saved as off.
- **Android: pull the list down to try again.** Every failed download starts
  again at once. Settings → Layout has a switch for it.

## Fixes

- **Android: files from SourceForge.** In the app's own browser an .iso was
  saved with the ending .bin, and SourceForge could refuse the download. The
  file keeps its real name now, and a refused download is asked for once more
  the way SourceForge accepts. This helps with other sites too.

## Good to know

- The Linux icon is new and has not been tried on many desktops yet: please
  tell us if it does not show up. GNOME needs its AppIndicator extension for
  such icons (Ubuntu has it). On Wayland a program cannot hide its own window,
  so it is minimized instead.

# Earlier: Download Craft 0.15.1

A release with fixes, for the computer and for Android.

## What's new

- **A new progress bar style: "Big percent and speed" (#73).** The percent in
  large numbers on the left, the speed on the right, a thin bar below. Pick it
  in Settings → Progress bar.
- **"Part Info" opens with a click on the words too (#73)**, not only on the
  small arrow.

## Fixes

- **A download could fail at 100% with "cannot find the file".** This happened
  when two downloads in the list had the same file name and the older one was
  removed together with its file: the unfinished data of the new one went with
  it. Removing a row now leaves the other one's file alone, two running
  downloads never write to one file, and a file that disappears is noticed
  within seconds, not after the last byte.
- **Google Drive: the real reason (#72).** When too many people have downloaded
  a file, Drive blocks it for up to 24 hours. Download Craft said "page has no
  downloadable video link"; now it says what Drive says. The file also gets its
  real name instead of "view".
- **Less work while idle (#73).** Every movement of the mouse, also far outside
  the window, made the window draw itself again. In the Petal layout the Add URL
  button also went on glowing for as long as a link was on the clipboard.
- **Black corners on the progress window (#74).** The corners outside its
  rounded shape came out black instead of see-through. If a graphics driver
  cannot draw see-through windows at all, Download Craft notices that now and
  fills the corners.
- **A window closed with an error when the graphics driver was reset (#75)**,
  with OpenGL. It opens again by itself now and downloads go on. If that
  happens twice within a minute, it draws with Direct3D instead.

# Earlier: Download Craft 0.15.0

Sharing a link on Android no longer takes you out of the app you are in, and on
a computer every window follows the interface size.

## What's new

- **Android: a small sheet over the other app (#71).** Share a video from
  YouTube, TikTok or any app to Download Craft: its picture, title, qualities
  with sizes, sound only and subtitles show right there. One tap, and it
  downloads in the background while you go on watching. Download Craft need not
  be open. If you like the whole app better, turn the sheet off in Settings →
  Layout.
- **Android: other apps can send more than a link (#69).** Referer, user agent,
  cookies and other headers, a file name and a folder. The names that other
  download managers use work too. Everything is written down in
  [docs/ANDROID-INTENTS.md](https://github.com/hungry-detective/downloadcraft/blob/master/docs/ANDROID-INTENTS.md).

## Fixes

- **Small windows on a 4K screen (#70).** Only the main window, Add download and
  Settings followed the interface size. Now all of them do: Download File Info,
  the progress window, Download complete, Queues, History and the rest. Saving
  the settings also no longer turns off the automatic size of a 4K screen. The
  size is in Settings → Appearance → Interface size, or Ctrl + and Ctrl -.
- **The window could freeze while the disk was busy (#67).** It read small files
  itself, and waited when the disk had to wake up or a virus scanner held a
  file. A thread of its own does that now.
- **Android: the browser opened from another app** starts its downloads at once,
  also when Download Craft itself was not open.
- **Android: a new link could end up in a failed download.** After a site had
  refused one file, the next link was saved under that file's name. Only a new
  link for the same file is taken now.
- **Android: several links shared at once** are all added, not only the last.
- **Android: a video could be named "- YouTube"** when YouTube did not show its
  page. The real title is used.
- **Pause and Resume in the progress window** act at once. They could take up to
  two seconds.

# Earlier: Download Craft 0.14.2

A small release with fixes for Android. On a computer there is one change: a
clear message for a link that holds no video.

## Fixes

- **Android: the browser could download the wrong thing on film pages.** Some
  players also load a list of small pictures for their time line, as long as
  the film itself, and Download Craft took that list for the film (2 hours 36
  minutes in only 25 MB). It now looks inside the list and picks the video.
- **Android: Settings flickered** when you tapped a box low on the page, such as
  the last rules in Categories & Rules (#66). The keyboard opened and closed
  without end. It now stays open, and the box moves above it.
- **Android: arrows in Settings** were shown as empty squares.
- **All systems:** a link that holds only such small pictures now stops with a
  message that says so, in place of a file that does not play.

# Earlier: Download Craft 0.14.1

A small release: one crash fixed on Windows, and a much quicker video finder on
Android.

## Fixes

- **A crash on Windows** ("Failed to create staging buffer") when Windows took
  the graphics card away for a moment, as it does for a driver update or after
  sleep (#65). Download Craft now comes back by itself in about a second, and
  running downloads go on. If it happens again within a minute, it draws with
  OpenGL.
- **Android: "Download a video" was slow on streams**, and could show only the
  length. It now reads the stream while the video plays, so the list opens
  much sooner, with every quality and its size.

# Earlier: Download Craft 0.14.0

## What's new

- **Fix it.** A failed download has a button that repairs it: it looks for a
  fresh link, uses your browser's sign-in, gets the newest yt-dlp, uses fewer
  connections, or asks for another folder. What has arrived is kept.
- **Failed downloads try again by themselves** when the internet or a busy
  server cut them off: after 15 seconds, then later and later, up to 8 times.
  They wait while the internet is off. (Settings, Downloads, to turn it off.)
- **Subtitles with your videos.** Turn on "Save subtitles with videos" in
  Settings and choose the languages. Works for YouTube, streams, and players
  that load their own. Off until you turn it on.
- **A whole playlist or season at once.** Tick what you want, one quality for
  all, numbered names or S01E03, in a folder of its own. What you already
  have is not ticked. The extension has a "Playlist" button on YouTube.
- **Folders that learn.** After three downloads from one site into the same
  folder, Download Craft asks whether that site should always go there. Site
  rules can also set a quality.
- **Android catches up:** subtitles, only a part of a video, whole playlists,
  "Refresh download address", and the browser finds more videos (Facebook and
  Instagram feeds, and players that hide their stream).
- **Recovers faster from trouble.** Connections that go silent are replaced
  within about a second, a cut download goes on at once, and after an outage
  all connections come back. In our seven tests with servers that fail it finished every time, and
  before MDM 0.6.1.

## Fixes

- **After an outage** a download went on with one connection only.
- **A removed YouTube video** now says it is unavailable, not "no link".
- **A freeze on Windows 11** when Windows made its taskbar again (#62, #64).
- **A crash** when Windows had no memory left for a new thread (#63).
- **Links that ran out** (itch.io and others) say so and keep what arrived.
- **YouTube on a very busy connection** is asked again before giving up.
- **DASH videos** with pieces of uneven length are whole now.
- **Download complete** shows the file's type in its icon, and its size once.

# Earlier: Download Craft 0.13.0

## What's new

- **Add download and Download File Info, redesigned.** The video's picture and
  title, the real size and every quality are there before you download, with
  buttons to add it, download it or send it to your phone.
- **Choose the sound language.** When a video has dubs, pick the one you want,
  on the PC and on the phone. Without a choice you get the original sound.
- **A much better recorder.** Recording a playing video or a call in Chrome and
  Edge now keeps the picture smooth and the sound whole.
- **Android: yt-dlp is built in** and updates itself, so the phone reaches the
  same 1,000+ sites as the PC (64-bit phones). The app also updates itself.
- **Android: folders on an SD card or a USB drive.** Finished downloads are
  copied there.
- **Posts from Facebook, Instagram, TikTok and X** show their title, picture,
  qualities and size when you paste the link.
- **Select rows by dragging the mouse** over the list, drag rows into order in
  the Queues window, and right-click several to download them one by one (#61).
- **A sign-in box** opens when a server asks for a name and password.
- **Several networks at once:** with two connections to the internet, a download
  can use both.
- **4K WebM videos** are joined with their sound without FFmpeg.

## Fixes

- **Call recorder:** Stop and Pause did nothing with the mouse, and the sound
  could be doubled, with a second "(1)" file.
- **YouTube with dubs:** a dubbed voice could be downloaded in place of the
  original.
- **Android: black screen** when choosing a folder or a file.
- **Android: Wi-Fi only** did nothing while the Home page was open.
- A faded notice of the extension kept taking clicks at the bottom of pages.
- A download started before its title was read is now named after the video.
- With a bigger interface size, the Add download window could open too small.

# Earlier: Download Craft 0.12.4

## What's new

- **New home page on Android.** Four buttons that change with what is going
  on: Pause all or Resume all, Select, Limit, and Remote (Clear when a PC is
  connected). The bar at the bottom has a name under every icon, and the add
  button moves when you have copied a link.
- **Every connection on the phone.** A running download shows its
  connections in the list; tap it for a window like the PC's, with Info,
  Speed, Settings and Log. Settings, Layout has two other looks.
- **SD cards on Android.** The folder button offers phone storage, the SD
  card (with the free space of each) or a folder of your own.
- **Faster finish for big videos.** Picture and sound are joined while they
  download when the site's files allow it, so there is no long wait at the end.
- **Much less memory.** Each window uses far less memory than before, with
  OpenGL and with Direct3D.
- **Not enough space.** A download that cannot fit is stopped at once, with
  how much is missing, not when the disk is full.
- **Streams:** more kinds of protected-key and compressed playlists, up to
  20,000 pieces, and a few missing pieces no longer fail the whole video.
- **Start queue leaves alone what you paused by hand.** Resume all still
  starts everything.

## Fixes

- **Freezes with Direct3D:** a busy or stuck graphics card could hold a
  window up for a long time. The window now waits a moment and carries on.
- **Black corners:** with Direct3D, the small windows had black corners.
- **Android: black screen** after changing the text size, or after closing
  the app during a download and opening it again.
- **Downloads through a VPN extension** (#60) failed with "proxy
  authorization required". Browser extension 0.11.51 passes on the proxy's
  sign-in for the download.
- The progress window opens at its right size, and no longer shows a
  download as running when the app has closed.
- Pairing between phone and PC keeps a second copy, so it is not lost if a
  file is damaged.
- File type icons on the phone; "Pause" and the size no longer touch.
- TikTok short links open directly.
- A stream that failed could be shown as "cancelled" and was then not tried
  again; it now gives the real reason.

# Earlier: Download Craft 0.12.3

**Android users of 0.12.2:** the update card stayed on Home even when you
were up to date. Update to this version and it goes away.

## What's new

- **See what is being sent.** Sending between phone and PC now shows a
  progress bar on both sides. Sending the same thing twice by accident is
  no longer possible.
- **Send to phone from the browser.** The Download File Info window has a
  **Send to phone** button.
- **Try it on your PC.** When a download fails on the phone and a PC is
  paired, the phone offers to hand it over.
- **Remote control is simpler on the PC:** a switch, Add a device and My
  devices. The Classic layout's Options has a Remote control tab too.
- **Faster audio on Android.** Converting to MP3 is several times faster,
  and shows the percent, a filling bar and the time left.
- **Android list tabs:** four whole tabs across the screen; swipe the list
  to move between them.
- **Android browser, videos:** the video sheet lists the page's qualities
  with a picture and size. With a paired PC reachable, you choose whether
  to download on the phone or on the PC.
- **Android browser, scripts:** a new install sheet, a simpler editor with
  copy, paste and clear, more details in the script list, and a badge in
  the address bar with the number of scripts running on the page.
- **Sheets follow your finger** when you pull them down, everywhere in the
  Android app.
- **Drop a user script on the PC window** (a `.js` file) to install it in
  your paired phone's browser.

## Fixes

- An unfinished download sent from the phone to the PC started again from
  zero; it now carries on. Only the parts that have arrived are sent.
- The Android app thought it was still 0.12.1 after updating to 0.12.2.
- Received downloads no longer open the Add download sheet.
- Android showed a download speed while converting or joining a file.
- Sending keeps going when the phone's app is in the background.
- Windows: dragging a finished download into Explorer works, the picture
  under the mouse stays whole, and the list no longer scrolls by itself
  afterwards.
- A slow window that is still working is no longer reported as frozen.
- Browser extension 0.11.50: after an update, one sleeping tab no longer
  holds up all the others.

# Earlier: Download Craft 0.12.2

## What's new

- **Pair your phone and PC with a QR code.** On the PC open Settings →
  Remote control: it shows a QR code. On the phone open Settings → Remote
  control → Scan QR code. One scan pairs both ways, nothing to type.
  You can also find devices on the same Wi-Fi by name.
- **Devices have names.** Each phone and PC shows its own name (you can
  rename it) instead of an IP address, also when you send something.
- **Send between phone and PC.** From a download's menu: a link, a
  finished file, or an unfinished download, which carries on from where it
  was. A link you copy on one device can pop up on the other. The PC's Add
  download window has a **Send to phone** button. A download that fails on
  the phone offers "Try it on your PC instead" (the PC has yt-dlp, FFmpeg
  and your browser's cookies).
- **Remote control has its own Settings page** on the PC and on Android,
  with paired devices in tidy rows.
- **Android browser, user scripts:** `@require` libraries, `@resource`
  files, requests to other sites (within the script's `@connect`), values
  shared across sites, menu commands (Menu → Script commands), downloads
  handed to Download Craft, and scripts update themselves once a day.
  Scripts now also run inside frames, so players embedded in a page (for
  example on IMDb) work. Each script shows its own icon.
- **Android browser, screens:** a script editor with line numbers, undo and
  redo, find & replace, go to line, a syntax check that names the broken
  line, text size, wrap, and a row of code keys; History and Bookmarks with
  site icons, days, search and an × on every row; a tabs grid with page
  pictures; a new settings sheet; swipe down to close any sheet.
- **The Android app updates itself.** When a new version is out, a card on
  Home offers it: tap Update and Android's installer opens. From this
  version on, the Android app is signed with the project's own key.

## Fixes

- Files sent from another device now go into their category folder
  (Video, Music, ...), like normal downloads.
- "Open folder" on the PC opened the Desktop for files whose folder was
  written with forward slashes.
- A link sent without a name was saved as `download.bin`; it keeps its
  real name now.
- Phone layout: Settings cards that ran off the right edge (Back up and
  move, pairing), filter chips running to the screen's edge, radio buttons
  not level with their text, boxes shown as squares instead of arrows.
- The Add download window keeps itself on screen when the advanced options
  open or close.

**Android users of 0.12.1:** that preview was signed with a temporary key,
so uninstall it once and install this APK. Updates after this one install
in place from inside the app.

# Earlier: Download Craft 0.12.1

## What's new

- **Windows 7 and 8.1 (64-bit).** A build for older Windows:
  `DownloadCraft-0.12.1-windows-x64-win7.zip`. It draws with OpenGL and
  shows no desktop notifications. It has not been tried on a real Windows 7
  PC yet, so please tell us how it works for you. If it says
  `vcruntime140.dll` is missing, install Microsoft's "Visual C++
  Redistributable" (x64) and start it again.
- **Arch Linux package** (also Manjaro, EndeavourOS):
  `sudo pacman -U ./downloadcraft-0.12.1-1-x86_64.pkg.tar.zst`. Updates
  pick it on Arch.
- **Android preview** (Android 8+): `DownloadCraft-0.12.1-android.apk`.
  Early days: downloads run while the app is open, and there is no
  yt-dlp/FFmpeg on the phone yet. A newer preview may need you to
  uninstall the old one first.
- **Faster than MDM** in all four speed tests (1 GB file, speed-capped
  server, dropped connections, small file), and faster to start: speeds
  are checked every 0.2 s in the first second and a half, so a slow
  connection gets help sooner, and finishing a file no longer waits for
  the disk to flush.
- **Pick files inside a ZIP:** tick the files you want and each downloads
  on its own, without the rest of the archive.
- **Preview while downloading** now also plays stream (HLS) pieces and
  yt-dlp downloads as they arrive, and the picture of adaptive videos; free
  connections move to where the player is reading.
- **Better freeze reports:** a freeze report now shows where the app was
  stuck (its call stack), how long the step took, slow steps before it,
  your drives and antivirus. The issue title names the step.
- **More from the command line and server mode:** site rules apply to
  `get` and `--server`; server mode checks and unpacks archives; aria2 RPC
  works over WebSocket with live updates (AriaNg).
- **Send to another computer** also moves stream, yt-dlp and torrent
  downloads (with a local .torrent file).
- Sites behind shields: up to 6 connections when yt-dlp has to do the
  download.

## Fixes

- Freezes while in the tray on Windows 11 (#57, #58, #59): the app no longer
  writes a test file beside itself every 2 seconds, and skips reading an
  unchanged download list.
- A progress window opened before you pressed Start in Download File Info.
  Now it opens the moment you press Start.
- The progress window showed "Open file / Open folder" for a moment before
  Download complete appeared. Now it stays at 100% until Download complete
  is up. Progress windows also open sooner.
- "Remove + delete file to Recycle Bin" left the file when another program
  had it open. Now it tries again for 10 seconds and tells you if it still
  can't.
- `get` with a YouTube page link saved the file as `download_N.bin` and
  failed "finished without writing a file". Now it is named after the
  video.
- Maximized windows on Windows 11 have square corners and no border.

# Earlier: Download Craft 0.12.0

## What's new

- **Pelican layout.** A new clean look (Theme → Pelican): a side list with
  your file types and queues, a row of tools, the list in a rounded card,
  the address box under it, and a details pane for the selected download
  on wide windows. All / Not done / Done and Search sit in the title bar.
- **Preview while downloading.** Right-click a video or song → "Preview
  (play while downloading)" plays it in VLC, mpv or your browser while it
  is still coming in. View → "Show preview pane" shows a picture of the
  selected video beside the list.
- **Whole folders.** Paste an FTP folder, a web-server folder listing, a
  Google Drive shared folder or a GitHub releases page: the Grabber lists
  every file and keeps the sub-folders when it saves them.
- **Video extras** (gear in Download File Info): save as MKV, "Most
  compatible" (H.264 + AAC), split into chapters, subtitles only, and the
  sound's language. The extension shows each YouTube quality's codec.
- **Site rules** (Settings → Proxy / Socks): per site, its own user agent,
  referer, headers, connections, speed limit, proxy, certificate check and
  save folder.
- **Change connections while it runs:** − and + on the progress window's
  Speed tab.
- **Show / hide key** (Ctrl+Alt+D by default), new list columns (Save To,
  Avg Speed, Took: right-click the list header), speeds in bits (Mbps),
  "Exit Download Craft" when all downloads finish, and Thunder, FlashGet
  and QQ links.
- **Statistics** (Tools → Statistics): today, this month and all time,
  average and fastest speed, failures, the last 30 days and top sites.
- **Back up and move** (Settings → Appearance): save your settings,
  download list, history, subscriptions and themes to one file, and choose
  what to bring back on another PC.
- **Delete to the Recycle Bin** instead of for good (you can switch it
  back in Settings → Storage).
- **Quiet while you game or present:** pop-ups and Download complete wait
  while a full-screen app runs; Snooze on Download complete.
- **Archives are checked** when they finish (ZIP, 7z, RAR): a damaged one
  shows as failed instead of done.
- **Torrents:** an Options tab (more trackers, peers to try, share until a
  ratio or for some minutes), "Find a file", leave out files by name, a
  watched folder for .torrent files, and "Save .torrent as".
- **aria2 RPC** (Settings → Browser Integration, off by default): AriaNg
  and aria2 browser add-ons can send downloads to Download Craft.
- **Debrid:** TorBox and Mega-Debrid, and torrents through Real-Debrid,
  AllDebrid, Premiumize or TorBox.
- **Send to another computer:** move an unfinished download to another PC
  running Download Craft; it carries on from where it stopped.
- **Sites behind Cloudflare and similar shields:** when a site still
  refuses, the app uses your browser's cookies for it (extension 0.11.49).
- **New builds:** Windows on ARM (arm64), 32-bit Windows (x86) and Linux
  ARM64 (.deb, .rpm, AppImage). Updates pick the right file for your PC.
  The 32-bit Windows build cannot open RAR archives yet (ZIP and 7z work).

## Fixes

- A site that answers "412" now gets the browser-like retry at once,
  instead of five slow retries first.

# Earlier: Download Craft 0.11.30

## What's new

- **YouTube as AAC.** A new "Audio (AAC)" choice (Add download, the
  extension's YouTube panel and popup, Subscriptions) saves YouTube's own
  AAC sound track as a plain .aac file: copied as it is, so it is quick
  and keeps the original quality. A video with only Opus sound is
  converted to AAC.
- **Big screens.** The interface size (Settings → Appearance, or Ctrl +
  and Ctrl - in the main window) now goes up to 300%, and the window grows
  with it, so the content keeps its room. A 4K screen at Windows' 100%
  scaling starts at 150-200% until you pick a size.
- **Classic layout: categorized Settings** (#54). The tabbed Options window
  has a "Categories" button that opens the categorized Settings pages
  (Remote control is under Appearance); "Classic view" goes back.

## Fixes

- **"The window stopped responding" while in the tray** (#50, #51, #52,
  #53, #55, #56). When another program changes the screen's work area or
  display many times a second (a shelf or app bar re-placing itself, a
  game starting), the app redid its window frame for each change. It now
  waits for the changes to settle and handles them once, and never
  redraws its frame for a work-area change.
- **The main window could become a tiny strip** at the bottom of the
  screen, with its name over the Close button. A window in the tray now
  stays there (it can't be minimized or moved on screen by other
  programs), comes back at its last normal size, inside the screen, and
  the title never runs under the window buttons.
- **Zoomed windows opened off-centre** (to the right and down, sometimes
  partly off the screen) at an interface size above 100%.
- Freeze reports now name what Windows asked the window to do, so any
  freeze left is easier to find.

# Earlier: Download Craft 0.11.29

## What's new

- **"Ignore SSL certificate errors"** (#48): some file hosts (uploadrar,
  for one) send files from servers whose security certificate is expired,
  self-signed or made for another name. Turn this on in Settings (Proxy /
  Socks → Certificates; Downloads in the Classic layout) to download from
  them anyway. It is off by default: use it only for sites you trust, and
  turn it off again.
- **Clearer reasons when a video cannot be downloaded:** a removed,
  private or region-locked video now says what the site said ("This clip
  is no longer available") instead of "no downloadable video link".

## Fixes

- **YouTube: "the challenge solver could not solve n"** (#49). YouTube
  gives some viewers a new kind of player that the app could not read, so
  yt-dlp took over (slower). The app reads it now.
- **SourceForge links failed** with "server refused (403)". Some sites
  (SourceForge, Wikimedia) refuse a program that calls itself a browser;
  the app now tries once more under its own name.
- **A refused link took 30 seconds to fail** (and to move on to the next
  way of getting it). Long retries are now kept for YouTube's and
  Facebook's servers, which need them.
- **arXiv PDFs failed** with "the file on the server changed". The site's
  caches hold two builds of each PDF; after such a change the app now
  downloads it over one connection, so the parts always match.
- **SoundCloud (and other sites through yt-dlp) failed at 100%** when the
  link gave the file no extension. The file now gets its real one (.m4a,
  .mp3, …).
- **A download of unknown size** showed "0 B" and "0% Paused" in the list;
  it now shows what has arrived and "Paused".
- **Command line:** `get <link> -o <folder>` saves into the folder (it
  failed at 100% with "Access is denied").

# Earlier: Download Craft 0.11.28

## What's new

- **Download complete pictures, day and night.** Night delivery, Paper boat
  and Rocket landing now follow the app's light or dark theme. The file sits
  on a glass label with a mark for its kind (video, music, archive,
  document, program, picture). The paper boat's lighthouse beam now turns
  to the spot where the boat stops.
- **Download File Info in the picture look.** With a picture look chosen,
  the window that asks where to save gets the same picture behind a frosted
  panel, with rounded buttons.
- **A folder bar like Explorer's.** The save folder shows as parts
  ("Local Disk (C:) › Users › Downloads"): click a part to go there, or
  click the free space to type a path.

## Fixes

- **The progress window flickered all the time with Direct3D on
  Windows 10** (#45).
- **The app froze for a while when a download finished** and had to be
  moved to a folder on another drive (#46). The move now runs in the
  background.
- **"not a YouTube video link"** for some YouTube downloads (#47).
- **The close and minimize buttons' highlight** could not be seen on the
  pictures.
- **Thousands of small leftover files** piled up in the app's data folder
  (one per download). The app now clears old ones when it starts.
- **A possible crash** reading Facebook pages in Bangla and other
  non-Latin scripts.
- **A download you cancelled** was written in its log as "failed"; it now
  says "stopped by you".

# Earlier: Download Craft 0.11.27

## What's new

- **Record a meeting, the call itself.** The recorder no longer copies the
  tab's picture. When someone shares a screen (you included), that screen
  fills the whole video; otherwise everyone's camera is shown in a grid
  with their names; with no camera on, the meeting's name. Every voice and
  your microphone are mixed in (on Meet only while you are unmuted), with a
  limiter so it never clips. There is no "share this tab" window any more,
  the REC control is never in the video, and switching tabs or Meet's
  picture-in-picture changes nothing. 1920×1080 at 30 fps, sharp enough
  for text. It stops by itself when the call ends. For the best result,
  reload the call page once after updating. Zoom's web client, and pages
  open before the update, still record the tab, now in the same sharp
  fixed frame.
- **A smaller recording control:** a solid chip with a red dot and the
  time; point at it for Pause and Stop. It says "Saving…" until the file
  is saved.
- **Download complete window, your pick.** Settings has a new page,
  Complete window, with a live preview of each look: Classic (the
  default, as before) or a looping picture that fills the window, Night
  delivery, Paper boat or Rocket landing, with the file's name and one
  "▶ Open | folder" button.
- **Extension: a Design tab.** The popup designs moved there, together with
  six looks for the small download button on videos (ring, bubble, tray,
  progress, dot, quality). After you send a download, the button shows a
  tick.
- **Finished downloads in the extension** have Open file and Show in folder.
- **Progress bars:** the wavy line shows the whole way in grey with the blue
  filling along it; the rocket stays inside the window at 100%; the
  satellite and cloud styles no longer touch the text above them.

## Fixes

- **Saving a recording took long after Stop:** the app now answers at once
  and tidies the file in the background.
- **The progress window opened stretched for a moment**, and appeared a
  second or two after pressing Download. It now opens at once, at its
  final size.
- **"100% · 0 s left · Downloading" with a falling speed** at the end of a
  video download: it now says "Joining video and sound" and "Almost done".
- **Two windows after a download finished:** the progress window now
  closes the moment Download complete appears (also for very fast
  downloads, where it used to stay).
- **The size in Download File Info** now includes the video's separate
  sound, and the "Downloaded before" note no longer runs past the window.
- **The download button on videos hid under Chrome's Google Lens button.**
- **The extension's Done label** was off-centre, the list showed the app's
  internal number ("#516") instead of 1, 2, 3, and a popup error appeared
  when pointing at a finished download twice.
- **Settings:** some cards (Extension folder, Connection, Sounds → Events)
  could not be collapsed.
- **After an update, windows could open from the old program** until the
  browser restarted its helper.

# Earlier: Download Craft 0.11.26

## What's new

- **Queues, simpler.** The chosen queue's name, how many download at once,
  what to do when all are done (or a queue's start and stop times) and
  Start sit in one row of cards of the same height. Delete queue moved to
  the bottom, next to Close.
- **Smaller windows.** Queues, Download history, YouTube subscriptions
  and Hugging Face open smaller.

## Fixes

- **A black band at the top of the window, and clicks landing above the
  buttons** (#43). On some Windows 11 PCs, mostly with themes or theme
  tools, Windows kept room for its own title bar inside the app's window:
  the app was drawn one title bar lower than where clicks were read. The
  app now notices the band and takes that hidden frame off (as it already
  did on Windows 10), and remembers it for the next start.
- **On a Mac, Update downloaded the Windows version** (#41). Updates now
  fetch the file for your system: the Mac zip on a Mac, the AppImage,
  .deb or .rpm on Linux.
- **On a Mac, a "Where is use_default?" window opened** (#42), for
  example after choosing a torrent's files. It came with the first
  notification; notifications now say they come from Download Craft.
- **Settings: Extension folder, From the browser, Connection and Sounds →
  Events could not be collapsed.** They now close and stay closed.
- **Hugging Face:** the access token box sits on the line of its label.


# Earlier: Download Craft 0.11.24

## What's new

- **Site Grabber in its own window.** It opens as a window of its own
  (toolbar → Grabber). Every picture and video shows a thumbnail, videos
  found through your browser show their length, and the type filters
  count what was found. Of several sizes of one picture only the largest
  is listed, and small icons and pages that only look like files are left
  out (a Wikipedia article: 91 files instead of 181). With no browser
  running, it no longer waits for one.
- **Queues in their own window.** Your queues are listed on the left (a
  green dot when running). For the chosen one, one row holds Start / Stop,
  how many download at once (− 3 +) and what to do when all are done (or
  the start and stop times of your own queues); below it are the downloads
  waiting and running in it, in the order they start, with ↑ ↓ to change
  the order.
- **Progress bar styles:** the satellite now flies 10% behind the bar.
- **Browser extension 0.11.41:** sends the grabber each file's thumbnail
  and a video's length.

## Fixes

- **The window froze or drew badly while the mouse was over its title bar
  or border** (#40). Windows 11 tools that read whatever is under the
  mouse asked the window about its contents, and those questions were
  answered on the window's own thread, which could stall it. Download
  Craft paints its own controls, so that layer gave screen readers little;
  it is now off. Checked on Windows 11 with the Windows 10 window code
  forced on; please tell us how it behaves on your PC.
- **Windows flashed a black box before their first frame** (History,
  Subscriptions, Drop Basket, About and others). They now appear once
  drawn.


# Earlier: Download Craft 0.11.23

## What's new

- **A stronger Site Grabber.** Paste a page and press Find files. When the
  page needs a sign-in or loads as you scroll (Google Photos, galleries,
  Instagram), the grabber reads it through your browser: as you see it,
  signed in, scrolling a few screens to bring in more pictures and then
  back. It opens the page in your browser first if it is not open. Google
  Photos pictures come as the original files. Every file is typed (Videos,
  Pictures, Music, Documents, Archives, Programs, with counts), icons,
  logos, avatars and tiny pictures are left out, and size copies of one
  picture show once. Tick the ones you want and press Download selected.
  The old choices (other file types, linked pages, saved pages) are under
  More options.
- **Downloads remember the page they came from.** A reel or a film playing
  in another site's player kept only the site (or the player) as its
  referer; the page itself is now kept too. The file window shows it as
  "From page", and a link that expires is refreshed from that page.
- **A simpler file window.** A finished download shows where it is saved
  (with Move), its address, the page it came from, Open folder and Open;
  the note, referer, checksum and login are under More details. Open and
  Open folder close the window.
- **Settings:** Save sits beside Close and is blue; Find a setting finds
  short and partial words ("te", "fol"), one letter off ("connction"),
  other words for a setting ("dark" finds Theme), and words in hints and
  choices; more room between text and buttons (AI assistants, Proxy).
- **Right-click in text boxes:** Cut, Copy, Paste, Delete and Select all,
  and selected text shows clearly.
- **Pick how your progress bars move.** Settings → Progress bar has 27
  styles, each previewed live: racing stripes, a light sweep, IDM-style
  parts, a speed graph, waves and bubbles, and characters that travel with
  your download (a rocket, a train, a battery charging, a truck, a paper
  plane, a fish, a satellite, a snail that turns into a rabbit when it is
  fast…). A click applies it at once; right-click a progress bar to get
  there.
- **Drop Basket** is in the Tools menu, takes links dragged from a web
  page, and lists only what is still to download.
- **Moved or deleted files show as "Missing"** in the list, with "Find the
  file…" to point the download at where it went.
- Every window's minimize, maximize and close buttons are the main
  window's size.
- **Browser extension 0.11.40:** reads pages for the Site Grabber.

## Fixes

- **The window froze for seconds, drew with glitches, or lagged when
  dragged** on some PCs (#39), with OpenGL and Direct3D alike. Each frame
  waited for the screen's refresh before it was shown, and on some
  graphics drivers that wait stalled. Frames are now shown without waiting
  (at most 60 a second, as before). Checked on Windows 11 with the
  Windows 10 window code forced on; please tell us how it behaves on
  Windows 10.
- **The menu bar** now switches menus when you point at another one while
  a menu is open, as in other Windows programs (#39).
- The Pause and Resume icons in the progress window line up with their
  words.
- A browser without the page no longer ends a request another browser
  could answer (two browsers with the extension open at once).


# Earlier: Download Craft 0.11.22

## What's new

0.11.21 was tagged but never published (a timing test failed on the Mac build); 0.11.22 is that release, with that test made steadier.

- **X, TikTok and Facebook videos, read by the app itself.** A post's video
  now starts in a second or two and downloads on the app's own connections,
  as YouTube already did: X's posts in every quality with sound, TikTok's
  videos (after the "Please wait" check TikTok gives every visitor), and
  public Facebook videos up to 1080p, the picture and the sound merged.
  Anything the app cannot read (a private post, a sign-in) goes to yt-dlp as
  before, and Instagram stays with yt-dlp. Settings → Plugins → "X, TikTok
  and Facebook" can put yt-dlp first.
- **When the app's own reader needs a fix, you can say so in one click.**
  If YouTube, X, TikTok or Facebook change and the app cannot read a video,
  yt-dlp downloads it as usual, and the problem report window opens (at
  most once a day per site) with a ready GitHub issue.
- **Record a meeting or a call.** On Google Meet, Zoom's web client,
  Microsoft Teams, Messenger, WhatsApp Web and Discord, a "Record meeting"
  bar records the call as you see and hear it: everyone's voices and your
  microphone (on Meet only while you are unmuted). Pause and Resume any
  time; Stop saves it in the Recordings folder. It is written to disk as
  you record, so long meetings take no memory, and closing the call's
  window or the call ending still saves it. Chrome asks to share the tab:
  keep "Also share tab audio" on. Please tell the others you are recording.
- **Torrents start in their own window.** The usual Download File Info
  window no longer opens for a torrent: its file list opens in front, in
  the middle of the screen, to tick the files and press Start download.
  Double-click a torrent to see its files; files you moved or deleted show
  as missing, with "Download missing files".
- **Magnet links open in Download Craft.** It is listed in Windows' "Open
  with" and Default apps for magnet links, and takes them only when no
  other program has.
- **Hugging Face models.** Tools → Hugging Face model… (or paste a model's
  link into Add URL): type a name like Qwen/Qwen3-8B, its link, or words to
  search. The files you need are ticked (one GGUF version, or the weights
  in one format with their config files), downloaded on many connections
  and checked by SHA-256. Gated models work with an access token.
- **Your own accent colour** (Settings → Appearance), and **Draw with:
  OpenGL or Direct3D** for PCs whose graphics driver freezes or flickers
  with one of them.
- **Clearer download logs.** Each log starts with the file, the folder, the
  settings used and what the server answered, shows sizes in MB, a progress
  line every 30 seconds, and ends with the time and average speed (or what
  to try). The progress window's Log tab shows all of it, with Copy log and
  Open file. Links' private parts (after "?") are never written.
- **Faster on servers that limit each connection:** connections grow from
  8 to 16 in about 4 seconds instead of 13 (300 MB: 8.7 s → 6.6 s).
- **Browser extension 0.11.39:** the video button sits outside YouTube's
  player and is blue, drags by itself (no grip), and no longer shows on
  search-page previews or live calls; Facebook's menu follows the reel you
  scroll to and closes on a second click; the Now playing card shows the
  whole picture beside every quality.
- **History, YouTube subscriptions, Drop Basket and Mini** look like the
  rest of the app and open in the middle of the screen; the Download
  complete window comes to the front with its sound.

## Fixes

- **The window stuck to the mouse** (#38): a quick click on the title bar
  of a busy window started a move after the button was already up, and
  Windows glued the window to the mouse until the next click. A move now
  starts only while the button is held.
- **Torrents: the progress bar ran ahead of the download** and the speed
  sat at 0: while checking its files, the torrent reported the bytes it had
  checked, not the bytes it had.
- **Google Sheets and Docs "Download as PDF"** sometimes failed with HTTP
  400: Google's export answers 400 to a request for part of a file; such a
  file now comes in one request.
- **Signed links that expire within minutes** (Amazon S3, Google Cloud,
  itch.io) are read in one request, before they expire; a resumed file is
  checked to be the same file on the server (If-Range).
- The command line can download a torrent while the app runs; the macOS
  icon is sharp in the Dock.


# Earlier: Download Craft 0.11.20

## What's new

- **Faster downloads from Pixeldrain and its mirrors.** Some servers only
  split a file into parts for a web browser, so Download Craft got the
  whole file over one slow connection and could sit on "Getting info…".
  It now introduces itself the way a browser does (as IDM does), unless
  you set your own user agent in Settings. A server that allows only a few
  connections per person (a Pixeldrain mirror allows about 4) no longer
  makes the download fail: Download Craft uses fewer, and remembers that
  server's number for the next download from it.
- **Choose a torrent's files before it starts.** A torrent with several
  files shows its file list as soon as it is known: how many files, their
  sizes, and tick boxes for the ones to download. Closing the list keeps
  all of them.
- **Get back files deleted from a finished torrent.** Right-click a
  finished torrent → **Download missing files**: it checks what is on disk
  and downloads only what is missing. "Choose torrent files…" marks the
  missing files, and its **Missing** button ticks just those.
- **Smoother progress.** The progress bar glides to each new value instead
  of jumping. The speed and the time left update twice a second, smoothed,
  and the download window keeps moving while the main window is minimized
  or in the tray (it moved only every 2 seconds there).
- **Firefox: Download Craft catches the file first.** A file Firefox cannot
  show (a .7z or .zip sent "inline", or a file with no download marking)
  opened Firefox's own save window before Download Craft took it over. It
  is now caught before that window (browser extension 0.11.32).

## Fixes

- **Arabic and Hebrew file names** (#32): drawn with joined letters and
  right to left. They were drawn letter by letter, spaced apart and in the
  wrong order. Numbers inside them keep their order, and the extension
  stays on the right.
- **Other Chromium browsers on Mac and Linux** (#34): the extension said it
  could not connect to the app in browsers other than Chrome, Chromium,
  Edge, Brave, Opera and Vivaldi. Download Craft now finds every
  Chromium-based browser (Arc, Thorium, Yandex, Opera GX and others) and
  connects to it.
- **Freezes while idle** (#33, #35, #36, #37): the window could stop
  responding for 15-60 seconds with nothing downloading, while the graphics
  driver showed a frame (OpenGL). After such a freeze, Download Craft draws
  with Direct3D from the next start, and freeze reports now say exactly
  where it stopped and whether the window was on screen, minimized or in
  the tray.

# Earlier: Download Craft 0.11.19

## What's new

(0.11.18 was tagged but never published: its Linux and macOS builds failed. This is that release, fixed.)

- **Record this video.** The player button's menu (⏺ Record) and the
  right-click menu record the video as it plays: only the player's own
  picture and sound, so your mouse, the play button and anything over the
  player are never in the file. Choose the whole video or From–To; pauses
  are left out, it stops on its own at the end time, and it saves an MP4
  that the app then tidies so its length and seeking work everywhere.
  Protected (DRM) videos cannot be recorded.
- **Download only a part.** ✂ Part in the player button's menu, or Part
  from / to in Add download (gear), fetches only that part of the video,
  starting and ending on the second you chose, with nothing re-encoded.
  Works for YouTube, other video pages, direct video links and streams.
- **A new look for the extension.** Settings → Design: Now playing (the
  default: the video on screen as a big card), Classic, Compact and Chips.
  A slimmer header with the Download Craft icon, underlined tabs, a quieter
  toolbar, and the quality and Download joined into one clean button. The
  quality list now shows each file's size.
- **Progress windows use half the memory.** All of them now run in one
  program instead of one program each (about 200 MB per extra window
  saved, more on Windows 10).
- **Slow, smooth highlights.** The update arrow and Add URL (a link on the
  clipboard) glow gently instead of blinking fast; Add URL lights its
  background instead of its border.
- **Browser extension 0.11.31**, with the fixes below.

## Fixes

- **Video details from yt-dlp were ignored** for most videos (it marks
  missing values in a way that was not read), so the checks that the
  finished file has its sound, and on YouTube its full length, did not run.
  They do now.
- **The ⋮ menu was cut off** at the bottom of the list (and inside the big
  card): it now opens upward when there is no room below.
- **The extension worked harder than needed on every page**: frames inside
  pages (ads, embeds) no longer ask for updates, and nothing runs while a
  tab is in the background.
- **The progress file** is written much smaller during downloads (it was
  rewritten in full ten times a second).

# Earlier: Download Craft 0.11.17

## What's new

- **MP3 conversion shows its progress.** After the download, the list and
  the progress window say "Converting to MP3 · 43%" instead of a full bar
  saying "Downloading". A long recording (two hours or more) takes a couple
  of minutes to convert; a song takes seconds.
- **Pause, Cancel and Resume while converting.** Pause or Cancel stops the
  conversion at once; Resume converts again without downloading the sound
  again. Nothing half-made is left in your folder.
- **M4A is marked as the fastest audio choice** (Add download, the YouTube
  player button, the popup): YouTube's own sound, ready at once and in its
  original quality.
- **MP3s are a little faster to make and smaller**, with no difference you
  can hear (YouTube's sound is not better than the new setting).
- **ffprobe is no longer downloaded** (about 79 MB). The app reads a
  finished video's length, sound and frame size itself (MP4, MOV, MKV,
  WebM) and asks FFmpeg for anything else. A copy you already have is still
  used.
- **Browser extension 0.11.22**, with the fixes below.

## Fixes

- **An MP3 was saved with "(1)" added to its name**: it now takes its own name.
- **Facebook home feed**: the popup listed the post's title with another
  video's length and picture. It now finds the video in front of you and
  only that card takes its title, length and picture. It refreshes at once
  when a video starts playing or its details arrive.
- **The popup stopped responding for a while on the Facebook feed**: each
  refresh copied the whole page; refreshes now take turns and never wait
  long on a busy page.
- **"Unchecked runtime.lastError: Invalid downloadId"** in the extension:
  Show in folder and dragging no longer ask about a download the browser
  has already cleared.

# Earlier: Download Craft 0.11.16

## What's new

- **Browser extension 0.11.20**, with the fix below.

## Fixes

- **A freeze of 15 s or more** (#30): the desktop notification for a new
  version, a failed download or new subscription videos was shown from the
  window itself, and on some Windows 10 PCs showing one takes many seconds.
  They are now shown in the background, so the window keeps answering.
- **Add download no longer flashes white** when it opens (#29): its window
  stays hidden until its first picture is drawn.
- **"Small download button"** (#31): after a page loads or reloads, the full
  "Download" button no longer shows for a moment before turning small. The
  button now waits until the extension has read that setting.

# Earlier: Download Craft 0.11.15

## What's new

- **Browser extension 0.11.19.** The app is the same as 0.11.14; this
  release brings the extension fixes below to everyone (the extension
  updates itself once the app is updated).

## Fixes

- **Streams from embedded players** (a movie playing in a player inside
  IMDb or another site): the popup's Download now gets the whole movie, as
  the player's own button does. It used to send the stream without saying
  it was one, and when its link did not end in ".m3u8" the app saved the
  playlist text instead.
- **Stream cards show the video's length**, not the playlist file's size
  ("24 B" for a 1 h 35 min movie made it look broken).
- **Clear and Refresh**: Clear hides the cards and Refresh shows them again
  and looks for new videos. Clear used to forget what was caught, so Refresh
  found nothing until the page was reloaded.

# Earlier: Download Craft 0.11.14

## What's new

- **Add download opens in its own window**, like Settings. The main window
  stays usable and is no longer dimmed while it is open.
- **Settings has its own title bar** instead of Windows' frame, like the
  rest of the app ("Use the Windows title bar" brings Windows' frame back).
- **Batch is back** in the Craft and Classic toolbars. In Classic the order
  is now Delete Completed, Batch, Scheduler, Options.
- **YouTube titles in Add download**: a pasted YouTube link (youtu.be too)
  is named after the video. The refresh button beside the name reads it
  again.
- **Edge Add-ons**: Settings → Browser Integration and Get ready open the
  extension's page on Microsoft Edge Add-ons, as they do for Firefox.
- **Browser extension 0.11.15**:
  - **Instagram, TikTok, X and Reddit**: one card for the post on screen,
    named after its caption, with Best, 1080p, 720p, 480p, 360p and MP3.
    The app downloads the whole video with its sound.
  - **Facebook Reels**: only the reel you are watching, with its own title.
  - The list **follows the page while the popup is open** (the next reel
    you scroll to appears).
  - **Download in browser** is always there, folded until you open it, and
    it remembers whether you did.
  - It **remembers the quality you last downloaded** and picks it next time.
  - Cards without a picture get one from the video on screen; MP4 cards
    show the video's length; the toolbar badge counts YouTube videos too.

## Fixes

- **Windows 10 (#29)**: Settings no longer shows Windows' old pale title bar
  with boxed buttons, nor a white flash as it opens. The other windows that
  keep Windows' title bar draw in a way that keeps it from appearing too.
- **Add download**: the quality list is no longer cut off, and its arrow no
  longer shows as a square.
- **Extension**:
  - Previews, GIF clips and 10-second pieces of the playing video are no
    longer listed: only the full video, as a file or a stream.
  - Page items that are not videos (a `.php` player script) are left out.
  - "Download in browser" no longer saves a short preview instead of the
    full video.
  - Instagram no longer lists dozens of "MP4" pieces of one reel, nor names
    every reel "Instagram".
  - The quality list on a card is no longer squeezed into an arrow.
  - The "Failed to fetch" error on the extension's Errors page is gone (it
    came from the page's own blocked ad requests).
  - The popup shows its list at once instead of waiting for a picture.

# Earlier: Download Craft 0.11.13

## What's new

- **Full episodes from embedded players**: a series that plays in a player
  inside another site (VidSrc on IMDb, for example) downloads in full. The
  extension used to pick the site's own 11-second trailer preview, and the
  player's server refused the download (it checks that requests come from
  the player's site, which is now sent).
- **One card per video** in the extension (0.11.8): the video playing now,
  with its length and a list of its qualities. Trailer previews, short
  clips, earlier episodes and copies from other servers are left out, and
  the "Download in browser" list shows only when the app is not running
  (each card's ⋮ menu still offers it).
- **The player's download button picks the playing video**: the one as
  long as the player's, from the player's own frame.
- **Stream length and size before it starts**: Download File Info reads a
  stream's length and estimates its size from its best quality
  ("49:27 • ~1.5 GB"), with a turning ring while it reads.
- **Part Info for streams, like IDM**: a stream arrives in hundreds of
  pieces; Part Info now lists the pieces arriving now and says how many are
  done ("212 of 600 pieces done"), not every piece.
- **Classic and Petal in Craft's colors**: Petal's title bar and toolbar
  are one band with tools that fill the row; Classic's tools have even
  spacing, lighter strokes, and all fit the default window.

## Fixes

- **Add download**: the name is caught for links pasted one after another
  (it kept the previous link's), and the name and size boxes show a
  loading ring while they are read.

# Earlier: Download Craft 0.11.12

## What's new

- **Download history**: Tools → Download history lists every finished
  download, also after it is removed from the list, with search, Open,
  Open folder, Copy link and Download again. Download File Info says when
  the same link (or a file of the same name and size) was downloaded
  before, and a notification says when a new file has the same contents
  as an earlier one.
- **YouTube subscriptions**: Tools → YouTube subscriptions follows a
  channel or playlist; its new videos download by themselves into a
  folder named after it (checked at start and every 6 hours).
- **More file hosts**: Mediafire, Pixeldrain and Mega links download the
  real file (Mega's is decrypted with the key in the link). Google Drive
  folders, Pixeldrain lists and Mediafire folders open in Download all
  links to pick from.
- **Faster downloads**: 16 connections a file by default. A download
  opens 8 and adds more only while they raise the speed (a server that
  shares one speed among all its connections is not crowded).
- **Torrents find peers sooner**: public torrents also ask well-known
  public trackers, and the router opens the port by UPnP (not with a
  network lock or in server mode). Private torrents are left as they are.
- **Send links from your phone**: open `…/?url=<link>` on a paired phone,
  or make a key in Settings → Remote control for a Share-menu shortcut
  (iPhone Shortcuts, Android's HTTP Shortcuts).
- **Series episodes get their names** (browser extension 0.11.3): a video
  played on a page with an episode player is named like
  "Stranger Things S01E02 - Chapter Two - The Weirdo on Maple Street",
  from the player's address (VidSrc, 2Embed, VidFast, MultiEmbed and the
  others) and the page's episode list.

## Fixes

- **Windows 10: no Windows title bar over the app's** (#29): while a file
  dialog was open (Add torrent, Batch, Add a theme file) Windows painted
  its own old-style title bar over the main window, and Open folder made
  it flicker. That painting is now blocked, and Settings and other framed
  windows keep a themed frame.
- **Add download with a YouTube link**: the video's title shows at once
  (it waited for the size, or kept a name left from an earlier link), the
  quality list offers only the sizes the video has, and the box shows
  what is being downloaded (video, music, archive…) with the left
  panel's icons.
- **Stream videos keep their name** instead of "index.m3u8", and a file
  link that only says "Download" shows the page's title and picture in
  the extension.
- **Colons in titles** become " - " in file names ("Spider-Man - Brand
  New Day", not "Spider-Man_ Brand New Day").

# Earlier: Download Craft 0.11.11

## What's new

- **Everyone hears of a new version**: when a release comes out, a desktop
  notification says so once (clicking it opens About & Updates), besides
  the chip in the title bar. The app looks at start and every six hours.
- **Updates download faster**: the update now comes over 16 connections
  (GitHub limits each one), about twice as fast, with the same checksum
  check; the progress moves smoothly.
- **Firefox extension from Firefox Add-ons**: Settings → Browser
  Integration → Firefox and the Get ready window now have a button to
  install it from addons.mozilla.org, where it stays installed and updates
  itself. The folder for an offline install is still there.

## Fixes

- **Videos from a stream keep their name**: a video the extension found as
  a stream (HLS) was saved as "index.m3u8". It is now named after the page
  (for example "Spider-Man: Brand New Day.mp4"), and the app itself never
  names a stream "index.m3u8" (browser extension 0.11.2).


# Earlier: Download Craft 0.11.10

## Fixes

- **Windows 10: no more Windows title bar over the app's** (#29): while
  Add a theme file, Add torrent or Batch had a file dialog open, the main
  window showed Windows' own title bar and frame, and Open folder made it
  flicker. The frame is now kept off before Windows draws it.
- **Windows 10: Settings opens with a dark frame** when the app is dark
  (it sometimes came up with a light frame and a white border), and the
  frame follows a theme change.
