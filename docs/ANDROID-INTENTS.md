# Send downloads to Download Craft from another Android app

Any app can hand a link to Download Craft with an ordinary Android intent.
Request headers, a file name and a folder can go with it.

| | |
|---|---|
| Package | `com.downloadcraft.app` |
| Activity | `com.downloadcraft.app.ShareActivity` |
| Actions | `android.intent.action.VIEW` (the link as data) or `android.intent.action.SEND` (the link in `android.intent.extra.TEXT`, type `text/plain`) |

A small sheet opens over the calling app. It shows the video's qualities or
the file's size; one tap starts the download in the background and the calling
app is there again. Nothing is downloaded before that tap. Several links,
magnet links and `.torrent` files open Download Craft itself, and so does
everything when *Settings → Layout → Small sheet over the other app* is off.

## Extras

All are optional. Each line lists the names that mean the same; the first is
the recommended one.

| What | Names | Type |
|---|---|---|
| Referer | `referer`, `Referer`, `referrer`, `extra_referer`, `android.intent.extra.REFERRER` | String |
| User agent | `user_agent`, `User-Agent`, `useragent`, `userAgent`, `extra_useragent` | String |
| Cookies | `cookie`, `Cookie`, `cookies`, `Cookies`, `extra_cookies` | String (`a=1; b=2`) |
| Any headers | `headers`, `extra_headers`, `android.media.intent.extra.HTTP_HEADERS`, `com.android.browser.headers` | see below |
| File name | `filename`, `file_name`, `fileName`, `extra_filename` | String |
| Title | `title`, `android.intent.extra.TITLE` | String |
| Folder | `folder`, `directory`, `path` | String |

ADM's `com.dv.get.ACTION_LIST_ADD` (`link<info>name`) and
`com.dv.get.ACTION_LIST_PATH` are understood too.

**Headers** may be a `Bundle` (name → value), a `Map<String, String>`, a
`String[]` or `ArrayList<String>` of `"Name: value"` lines or of name, value,
name, value..., or one `String` with a header on each line or as JSON.
`Referer`, `User-Agent` and `Cookie` may be in there; the extras of their own
win. Headers that belong to the transfer (`Host`, `Range`, `Content-Length`,
`Accept-Encoding`, `Connection`) are ignored. The others go to the site the
link is on, not to other sites it sends us to.

**Folder** is a full path on the phone's storage or a card
(`/storage/emulated/0/Movies/Show`), or a name inside `Download/Download Craft`
(`Show/Season 1`). The file goes
straight into it. When it cannot be written, the user's own folder is used.

## Example

```kotlin
val intent = Intent(Intent.ACTION_VIEW, Uri.parse("https://cdn.example/ep1.m3u8")).apply {
    setClassName("com.downloadcraft.app", "com.downloadcraft.app.ShareActivity")
    putExtra("filename", "Show - Episode 1.mp4")
    putExtra("folder", "Show/Season 1")
    putExtra("headers", Bundle().apply {
        putString("Referer", "https://player.example/")
        putString("User-Agent", userAgent)
        putString("Cookie", "session=...")
    })
}
startActivity(intent)
```

From a computer, to try it:

```sh
adb shell am start -n com.downloadcraft.app/.ShareActivity \
  -a android.intent.action.VIEW -d "https://cdn.example/file.mp4" \
  --es filename "file.mp4" --es referer "https://player.example/" \
  --esa headers "X-Token: 1,Accept-Language: en"
```
