package com.downloadcraft.app;

import android.Manifest;
import android.app.Activity;
import android.app.DownloadManager;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.ActivityNotFoundException;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.ContentResolver;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.media.MediaCodec;
import android.media.MediaExtractor;
import android.media.MediaFormat;
import android.media.MediaMuxer;
import android.media.MediaScannerConnection;
import android.net.ConnectivityManager;
import android.net.NetworkCapabilities;
import android.net.Uri;
import android.os.Build;
import android.os.Environment;
import android.os.Handler;
import android.os.Looper;
import android.os.StatFs;
import android.provider.DocumentsContract;
import android.provider.OpenableColumns;
import android.webkit.JavascriptInterface;
import android.webkit.MimeTypeMap;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.Toast;

import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;
import androidx.core.content.ContextCompat;
import androidx.core.content.FileProvider;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.lang.ref.WeakReference;
import java.nio.ByteBuffer;
import java.util.ArrayList;
import java.util.List;
import java.util.concurrent.ConcurrentLinkedQueue;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;

/**
 * Everything the Rust app (libdownloadcraft.so) asks of Android comes through
 * {@link #call}: one method, a name and String arguments, a String back (null
 * for "no" or "not possible"). The Rust side is android/rust/stubs/dcjni.
 *
 * Calls come from the app's own threads, never Android's main thread, so a
 * call may wait (a picker waits for the user's choice).
 */
public final class Platform {
    private Platform() {}

    static final String CHANNEL_RUNNING = "downloads";
    static final String CHANNEL_DONE = "finished";
    static final String CHANNEL_NEWS = "news";

    /** The app's screen while it is there (pickers start from it). */
    static WeakReference<Activity> activity = new WeakReference<>(null);

    /**
     * What came in for the app (links shared or opened, the browser's
     * downloads, notification buttons), one entry each, read by Rust with
     * "take_incoming". Entries: "url\t<link>", "dl\t<link>\t<name>\t<referer>\t<cookie>\t<agent>",
     * "file\t<path>", "cmd\t<what>"; with what another app said about a link: see SharedLink.
     */
    static final ConcurrentLinkedQueue<String> incoming = new ConcurrentLinkedQueue<>();

    /** The paired computers, "name\taddress" each (Rust keeps it current). */
    static volatile String[] pcs = new String[0];

    static File scriptFile(Context ctx) {
        return new File(ctx.getCacheDir(), "script-in.js");
    }

    /** A script sent from the PC: the browser's install sheet, or a notice that opens it. */
    private static String scriptIn(Context ctx, String text, String from) throws java.io.IOException {
        try (java.io.FileOutputStream o = new java.io.FileOutputStream(scriptFile(ctx))) {
            o.write(text.getBytes("UTF-8"));
        }
        Intent i = new Intent(ctx, BrowserActivity.class).putExtra("script", true).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (MainActivity.visible || BrowserActivity.visible || !canNotify(ctx)) {
            main.post(() -> ctx.startActivity(i));
            return "";
        }
        // Android keeps apps in the background from opening a screen.
        channels(ctx);
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, CHANNEL_NEWS)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle("Script from " + (from.isEmpty() ? "your PC" : from))
                .setContentText("Tap to install it in the browser")
                .setContentIntent(PendingIntent.getActivity(ctx, 77, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .setAutoCancel(true);
        NotificationManagerCompat.from(ctx).notify(1077, b.build());
        return "";
    }

    /** The browser's questions about a video page ("facts\t<id>\t<link>\t<cookie>"), by id. */
    static final java.util.concurrent.ConcurrentHashMap<String, java.util.function.Consumer<String>> factsWaiting = new java.util.concurrent.ConcurrentHashMap<>();

    private static final Handler main = new Handler(Looper.getMainLooper());

    // ---- pickers: the request waits here until onResult ----
    static final int REQ_FOLDER = 4101;
    static final int REQ_FILE = 4102;
    static final int REQ_PERMS = 4103;
    private static CountDownLatch pickWait;
    private static Intent pickResult;

    public static String call(Context ctx, String name, String[] a) {
        try {
            switch (name) {
                case "install_apk": {
                // Android's own installer for a downloaded update (the user
                // allows "Install unknown apps" for Download Craft once).
                try {
                    File f = new File(a[0]);
                    if (android.os.Build.VERSION.SDK_INT >= 26 && !ctx.getPackageManager().canRequestPackageInstalls()) {
                        Intent s = new Intent(android.provider.Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:" + ctx.getPackageName()));
                        s.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                        ctx.startActivity(s);
                        android.os.Handler h = new android.os.Handler(android.os.Looper.getMainLooper());
                        h.post(() -> android.widget.Toast.makeText(ctx, "Allow Download Craft to install the update, then tap Update again", android.widget.Toast.LENGTH_LONG).show());
                        return "error:allow \"Install unknown apps\" for Download Craft, then tap Update again";
                    }
                    Uri uri = FileProvider.getUriForFile(ctx, ctx.getPackageName() + ".files", f);
                    Intent i = new Intent(Intent.ACTION_VIEW);
                    i.setDataAndType(uri, "application/vnd.android.package-archive");
                    i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
                    ctx.startActivity(i);
                    return "ok";
                } catch (Throwable e) {
                    return "error:" + e.getMessage();
                }
            }
            case "scan_qr": {
                // Google's code scanner (Play services): no camera permission needed.
                android.os.Handler h = new android.os.Handler(android.os.Looper.getMainLooper());
                h.post(() -> {
                    try {
                        com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions o = new com.google.mlkit.vision.codescanner.GmsBarcodeScannerOptions.Builder()
                                .setBarcodeFormats(com.google.mlkit.vision.barcode.common.Barcode.FORMAT_QR_CODE).build();
                        com.google.mlkit.vision.codescanner.GmsBarcodeScanning.getClient(ctx, o).startScan()
                                .addOnSuccessListener(b -> {
                                    String raw = b.getRawValue();
                                    if (raw != null) incoming.add("qr\t" + raw.replace('\t', ' ').replace('\n', ' '));
                                })
                                .addOnFailureListener(e -> android.widget.Toast.makeText(ctx, "Couldn't open the scanner: " + e.getMessage(), android.widget.Toast.LENGTH_LONG).show());
                    } catch (Throwable e) {
                        android.widget.Toast.makeText(ctx, "This phone has no QR scanner (Google Play services)", android.widget.Toast.LENGTH_LONG).show();
                    }
                });
                return "ok";
            }
            case "device_name": {
                    String m = android.os.Build.MODEL == null ? "" : android.os.Build.MODEL;
                    String b = android.os.Build.MANUFACTURER == null ? "" : android.os.Build.MANUFACTURER;
                    return m.toLowerCase(java.util.Locale.ROOT).startsWith(b.toLowerCase(java.util.Locale.ROOT)) ? m : (b.isEmpty() ? m : Character.toUpperCase(b.charAt(0)) + b.substring(1) + " " + m);
                }
                case "clip_get": return clipGet(ctx);
                case "clip_link": return clipLink(ctx);
                case "clip_set": return clipSet(ctx, a[0]);
                case "notify": return notifyNews(ctx, a[0], a[1]);
                case "update_notice": UpdateJob.tell(ctx, a[0]); return "";
                case "update_check": prefs(ctx).edit().putString("update_check", a[0]).commit(); UpdateJob.plan(ctx); return "";
                case "open_file": return openFile(ctx, a[0], false);
                case "share_file": return openFile(ctx, a[0], true);
                case "open_folder": return openFolder(ctx, a[0]);
                case "open_url": return openUrl(ctx, a[0]);
                case "share_text": return shareText(ctx, a[0]);
                case "transfers": TransferService.update(ctx, a); return "";
                case "finished": return finished(ctx, a[0], a[1], a[2]);
                case "pcs": {
                    pcs = a[0].isEmpty() ? new String[0] : a[0].split("\n");
                    return "";
                }
                case "script": return scriptIn(ctx, a[0], a[1]);
                case "facts": {
                    java.util.function.Consumer<String> f = factsWaiting.remove(a[0]);
                    if (f != null) main.post(() -> f.accept(a[1]));
                    return "";
                }
                case "take_incoming": return takeIncoming();
                case "dir": {
                    File d = a[0].equals("data") ? ctx.getFilesDir() : ctx.getExternalFilesDir(null);
                    return d == null ? "" : d.getPath();
                }
                case "asset": return assetCopy(ctx, a[0]);
                case "pick_folder": return pickFolder(ctx, a.length > 0 ? a[0] : "", a.length > 1 ? a[1] : "");
                case "pick_file": return pickFile(ctx);
                case "save_path": return savePath(ctx, a[0]);
                case "downloads_dir": return downloadsDir(ctx);
                case "ask_permissions": return askPermissions(ctx);
                case "mux": return muxOrConvert(a[0], a[1], a[2]);
                case "cut": return cut(a[0], a[1], a[2], a[3], Double.parseDouble(a[4]), Double.parseDouble(a[5]));
                case "cut_stop": stopCuts.add(a[0]); return "";
                case "to_pcm": return toPcm(a[0], a[1]);
                case "to_aac": return toAac(a[0], a[1]);
                case "sound_secs": return soundSecs(a[0]);
                case "still_video": return stillVideo(a[0].split("\n"), Integer.parseInt(a[1]), Integer.parseInt(a[2]), Double.parseDouble(a[3]), Integer.parseInt(a[4]), a[5]);
                case "native_dir": return ctx.getApplicationInfo().nativeLibraryDir;
                case "run_js": return runJs(ctx, a[0]);
                case "cookie": return android.webkit.CookieManager.getInstance().getCookie(a[0]);
                case "plays_av1": return String.valueOf(playsAv1());
                case "browser": return openBrowser(ctx, a.length > 0 ? a[0] : "");
                case "free_space": return freeSpace(a[0]);
                case "network": return network(ctx);
                case "tree_holds": return Trees.holds(ctx, a[0]) ? "1" : "";
                case "tree_there": return Trees.find(ctx, a[0]) != null ? "1" : "";
                case "tree_put": return Trees.put(ctx, a[0], a[1]);
                case "tree_delete": return Trees.delete(ctx, a[0]) ? "1" : "";
                case "scan": MediaScannerConnection.scanFile(ctx, new String[]{a[0]}, null, null); return "";
                case "toast": main.post(() -> Toast.makeText(ctx, a[0], Toast.LENGTH_LONG).show()); return "";
                case "pref_get": return prefs(ctx).getString(a[0], null);
                case "pref_set": prefs(ctx).edit().putString(a[0], a[1]).apply(); return "";
                case "foreground": return activity.get() != null && MainActivity.visible ? "1" : "0";
                default: return null;
            }
        } catch (Throwable t) {
            android.util.Log.w("DownloadCraft", "Platform." + name + " failed", t);
            return null;
        }
    }

    static SharedPreferences prefs(Context ctx) {
        return ctx.getSharedPreferences("platform", Context.MODE_PRIVATE);
    }

    // ---- clipboard ----

    private static String clipGet(Context ctx) throws Exception {
        String[] out = {null};
        CountDownLatch done = new CountDownLatch(1);
        main.post(() -> {
            try {
                ClipboardManager cm = (ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE);
                ClipData clip = cm.getPrimaryClip();
                if (clip != null && clip.getItemCount() > 0) {
                    CharSequence t = clip.getItemAt(0).coerceToText(ctx);
                    out[0] = t == null ? "" : t.toString();
                } else {
                    out[0] = "";
                }
            } finally {
                done.countDown();
            }
        });
        done.await(2, TimeUnit.SECONDS);
        return out[0];
    }

    /**
     * Is a link copied? "id:..." (another one for every copy) where Android
     * says so without the text being read: reading shows "pasted from your
     * clipboard" on Android 12 and newer. Before that "text:" and the text.
     */
    private static String clipLink(Context ctx) throws Exception {
        String[] out = {""};
        CountDownLatch done = new CountDownLatch(1);
        main.post(() -> {
            try {
                ClipboardManager cm = (ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE);
                android.content.ClipDescription d = cm.getPrimaryClipDescription();
                // A link copied in this app is in the list already.
                if (d == null || !d.hasMimeType("text/*") || "Download Craft".contentEquals(d.getLabel() == null ? "" : d.getLabel())) return;
                if (Build.VERSION.SDK_INT >= 31) {
                    if (d.getClassificationStatus() == android.content.ClipDescription.CLASSIFICATION_COMPLETE
                            && d.getConfidenceScore(android.view.textclassifier.TextClassifier.TYPE_URL) >= 0.7f) {
                        out[0] = "id:" + d.getTimestamp();
                    }
                } else {
                    ClipData clip = cm.getPrimaryClip();
                    CharSequence t = clip == null || clip.getItemCount() == 0 ? null : clip.getItemAt(0).getText();
                    if (t != null && t.length() < 8192) out[0] = "text:" + t;
                }
            } catch (Throwable ignored) {
                // No clipboard for us now: no link.
            } finally {
                done.countDown();
            }
        });
        done.await(2, TimeUnit.SECONDS);
        return out[0];
    }

    private static String clipSet(Context ctx, String text) {
        main.post(() -> {
            ClipboardManager cm = (ClipboardManager) ctx.getSystemService(Context.CLIPBOARD_SERVICE);
            cm.setPrimaryClip(ClipData.newPlainText("Download Craft", text));
        });
        return "";
    }

    // ---- notifications ----

    static void channels(Context ctx) {
        if (Build.VERSION.SDK_INT < 26) return;
        NotificationManager nm = ctx.getSystemService(NotificationManager.class);
        NotificationChannel run = new NotificationChannel(CHANNEL_RUNNING, "Downloads running", NotificationManager.IMPORTANCE_LOW);
        run.setDescription("Shows downloads while they run, with Pause all");
        run.setShowBadge(false);
        nm.createNotificationChannel(run);
        NotificationChannel done = new NotificationChannel(CHANNEL_DONE, "Downloads finished", NotificationManager.IMPORTANCE_DEFAULT);
        done.setDescription("One notice when a download is complete");
        nm.createNotificationChannel(done);
        NotificationChannel news = new NotificationChannel(CHANNEL_NEWS, "Other notices", NotificationManager.IMPORTANCE_DEFAULT);
        nm.createNotificationChannel(news);
    }

    static boolean canNotify(Context ctx) {
        return Build.VERSION.SDK_INT < 33
                || ContextCompat.checkSelfPermission(ctx, Manifest.permission.POST_NOTIFICATIONS) == PackageManager.PERMISSION_GRANTED;
    }

    static PendingIntent openApp(Context ctx) {
        Intent i = new Intent(ctx, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        return PendingIntent.getActivity(ctx, 0, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static String notifyNews(Context ctx, String title, String body) {
        if (!canNotify(ctx)) return null;
        channels(ctx);
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, CHANNEL_NEWS)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle(title)
                .setContentText(body)
                .setStyle(new NotificationCompat.BigTextStyle().bigText(body))
                .setContentIntent(openApp(ctx))
                .setAutoCancel(true);
        NotificationManagerCompat.from(ctx).notify((int) (System.currentTimeMillis() & 0xfffffff), b.build());
        return "";
    }

    /** "Download complete": tap opens the file; Share and Folder buttons. */
    private static String finished(Context ctx, String id, String name, String path) {
        if (!canNotify(ctx)) return null;
        channels(ctx);
        File f = new File(path);
        scan(ctx, f);
        int nid = 2000 + (int) (Long.parseLong(id) % 100000);
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, CHANNEL_DONE)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle("Download complete")
                .setContentText(name)
                .setAutoCancel(true);
        Intent view = viewIntent(ctx, f, false);
        if (view != null) {
            b.setContentIntent(PendingIntent.getActivity(ctx, nid, view, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
            Intent share = viewIntent(ctx, f, true);
            if (share != null) {
                b.addAction(0, "Share", PendingIntent.getActivity(ctx, nid + 1, Intent.createChooser(share, "Share " + name),
                        PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT));
            }
        } else {
            b.setContentIntent(openApp(ctx));
        }
        NotificationManagerCompat.from(ctx).notify(nid, b.build());
        return "";
    }

    // ---- files out ----

    static String mimeOf(String path) {
        String ext = MimeTypeMap.getFileExtensionFromUrl(Uri.fromFile(new File(path)).toString());
        if (ext == null || ext.isEmpty()) {
            int dot = path.lastIndexOf('.');
            ext = dot >= 0 ? path.substring(dot + 1) : "";
        }
        String m = MimeTypeMap.getSingleton().getMimeTypeFromExtension(ext.toLowerCase());
        if (m == null && ext.equalsIgnoreCase("mkv")) m = "video/x-matroska";
        if (m == null && ext.equalsIgnoreCase("ts")) m = "video/mp2t";
        return m == null ? "*/*" : m;
    }

    static Intent viewIntent(Context ctx, File f, boolean share) {
        Uri uri = f.canRead() ? FileProvider.getUriForFile(ctx, ctx.getPackageName() + ".files", f) : Trees.find(ctx, f.getPath());
        if (uri == null) return null;
        String mime = mimeOf(f.getPath());
        Intent i;
        if (share) {
            i = new Intent(Intent.ACTION_SEND).setType(mime).putExtra(Intent.EXTRA_STREAM, uri);
        } else {
            i = new Intent(Intent.ACTION_VIEW).setDataAndType(uri, mime);
        }
        i.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
        return i;
    }

    private static String openFile(Context ctx, String path, boolean share) {
        Intent i = viewIntent(ctx, new File(path), share);
        if (i == null) return null;
        try {
            Intent go = share ? Intent.createChooser(i, "Share").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK) : i;
            ctx.startActivity(go);
            return "";
        } catch (ActivityNotFoundException e) {
            if (!share) {
                // No app opens this type: offer every app.
                i.setDataAndType(i.getData(), "*/*");
                ctx.startActivity(Intent.createChooser(i, "Open with").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                return "";
            }
            return null;
        }
    }

    private static String openFolder(Context ctx, String path) {
        String root = Environment.getExternalStorageDirectory().getPath();
        Uri doc = Trees.find(ctx, path);
        if (doc != null) {
            try {
                ctx.startActivity(new Intent(Intent.ACTION_VIEW).setDataAndType(
                        DocumentsContract.buildDocumentUri(Trees.STORAGE, DocumentsContract.getDocumentId(doc)), DocumentsContract.Document.MIME_TYPE_DIR)
                        .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION));
                return "";
            } catch (Exception ignored) {
            }
        }
        if (path.startsWith(root)) {
            String rel = path.substring(root.length()).replaceAll("^/+", "");
            Uri uri = DocumentsContract.buildDocumentUri("com.android.externalstorage.documents", "primary:" + rel);
            Intent i = new Intent(Intent.ACTION_VIEW).setDataAndType(uri, DocumentsContract.Document.MIME_TYPE_DIR)
                    .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_GRANT_READ_URI_PERMISSION);
            try {
                ctx.startActivity(i);
                return "";
            } catch (Exception ignored) {
            }
        }
        try {
            ctx.startActivity(new Intent(DownloadManager.ACTION_VIEW_DOWNLOADS).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            return "";
        } catch (Exception e) {
            return null;
        }
    }

    private static String openUrl(Context ctx, String url) {
        ctx.startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        return "";
    }

    private static String shareText(Context ctx, String text) {
        Intent i = new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text);
        ctx.startActivity(Intent.createChooser(i, "Share").addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
        return "";
    }

    static void scan(Context ctx, File f) {
        if (f.isFile()) MediaScannerConnection.scanFile(ctx, new String[]{f.getPath()}, null, null);
    }

    // ---- the app without its window ----

    /** The app (libdownloadcraft.so) runs or is starting in this process. */
    static volatile boolean running;

    private static native void beginQuiet(Context app);

    private static native void giveBack();

    /** For a screen of ours that opened first: the app runs behind it, without its window. Main thread only. */
    static void begin(Context ctx) {
        if (running) return;
        running = true;
        System.loadLibrary("downloadcraft");
        channels(ctx);
        beginQuiet(ctx.getApplicationContext());
    }

    /** The window is about to start: it takes over from {@link #begin}. Main thread only. */
    static void windowComes() {
        if (running) giveBack();
        running = true;
    }

    private static String assetCopy(Context ctx, String name) throws Exception {
        File out = File.createTempFile("asset", ".bin", ctx.getCacheDir());
        try (InputStream in = ctx.getAssets().open(name); OutputStream o = new FileOutputStream(out)) {
            byte[] buf = new byte[64 * 1024];
            int n;
            while ((n = in.read(buf)) > 0) o.write(buf, 0, n);
        }
        return out.getPath();
    }

    // ---- links in ----

    private static String takeIncoming() {
        if (incoming.isEmpty()) return null;
        StringBuilder sb = new StringBuilder();
        String s;
        while ((s = incoming.poll()) != null) {
            if (sb.length() > 0) sb.append('\n');
            sb.append(s.replace('\n', ' '));
        }
        return sb.toString();
    }

    /** An intent the app was opened with: a shared text, a link, a file. */
    static void take(Context ctx, Intent intent) {
        if (intent == null) return;
        if (intent.getBooleanExtra("update", false)) {
            // The "New update available" notice: the app looks again and
            // shows its card.
            incoming.add("cmd\tupdate");
            intent.removeExtra("update");
        }
        String action = intent.getAction();
        SharedLink one = SharedLink.of(intent);
        if (one != null) {
            incoming.add(one.forTheApp());
            intent.setAction(null).replaceExtras((android.os.Bundle) null);
            return;
        }
        if (Intent.ACTION_SEND.equals(action)) {
            String text = intent.getStringExtra(Intent.EXTRA_TEXT);
            Uri stream = intent.getParcelableExtra(Intent.EXTRA_STREAM);
            if (text != null) {
                // Several at once: the Add sheet takes them together.
                List<String> all = links(text);
                if (!all.isEmpty()) incoming.add("url\t" + android.text.TextUtils.join(" ", all));
            } else if (stream != null) {
                String p = copyIn(ctx, stream);
                if (p != null) incoming.add("file\t" + p);
            }
        } else if (Intent.ACTION_VIEW.equals(action) && intent.getData() != null) {
            Uri u = intent.getData();
            String scheme = u.getScheme() == null ? "" : u.getScheme();
            if (scheme.equals("http") || scheme.equals("https") || scheme.equals("magnet") || scheme.equals("ftp")) {
                incoming.add("url\t" + u.toString());
            } else if (scheme.equals("content") || scheme.equals("file")) {
                String p = copyIn(ctx, u);
                if (p != null) incoming.add("file\t" + p);
            }
        }
        // Handled once: a screen made again keeps its intent.
        intent.setAction(null);
    }

    static List<String> links(String text) {
        List<String> out = new ArrayList<>();
        for (String w : text.split("\\s+")) {
            String t = w.trim().replaceAll("[)\\]>\"'.,]+$", "");
            if (t.startsWith("http://") || t.startsWith("https://") || t.startsWith("magnet:") || t.startsWith("ftp://")) {
                out.add(t);
            }
        }
        return out;
    }

    /** A content:// file copied into the app's cache (a .torrent, a list). */
    static String copyIn(Context ctx, Uri uri) {
        String name = "file";
        ContentResolver cr = ctx.getContentResolver();
        try (Cursor c = cr.query(uri, new String[]{OpenableColumns.DISPLAY_NAME}, null, null, null)) {
            if (c != null && c.moveToFirst()) name = c.getString(0);
        } catch (Exception ignored) {
        }
        if (name == null || name.isEmpty()) name = "file";
        name = name.replaceAll("[/\\\\]", "_");
        File dir = new File(ctx.getCacheDir(), "picked");
        dir.mkdirs();
        File out = new File(dir, name);
        try (InputStream in = cr.openInputStream(uri); OutputStream o = new FileOutputStream(out)) {
            if (in == null) return null;
            byte[] buf = new byte[64 * 1024];
            long total = 0;
            int n;
            while ((n = in.read(buf)) > 0) {
                o.write(buf, 0, n);
                total += n;
                if (total > 64L * 1024 * 1024) return null;
            }
            return out.getPath();
        } catch (Exception e) {
            return null;
        }
    }

    // ---- pickers ----

    static void onResult(int req, int code, Intent data) {
        if (req == REQ_FOLDER || req == REQ_FILE) {
            pickResult = code == Activity.RESULT_OK ? data : null;
            if (pickWait != null) pickWait.countDown();
        }
    }

    private static Intent waitForPick(Intent ask, int req) throws InterruptedException {
        Activity a = activity.get();
        if (a == null) return null;
        pickWait = new CountDownLatch(1);
        pickResult = null;
        main.post(() -> {
            try {
                a.startActivityForResult(ask, req);
            } catch (Exception e) {
                pickWait.countDown();
            }
        });
        pickWait.await(15, TimeUnit.MINUTES);
        return pickResult;
    }

    /** A place on a memory card the app may write to without asking. */
    private static final class Card {
        final String volume, name;
        final File dir;
        final boolean own;

        Card(String volume, String name, File dir, boolean own) {
            this.volume = volume;
            this.name = name;
            this.dir = dir;
            this.own = own;
        }
    }

    /**
     * The memory cards in the phone. Android lets apps write to a card's
     * Download folder (Android 11 on); on older phones only to the app's own
     * folder there, which goes away with the app.
     */
    private static List<Card> cards(Context ctx) {
        List<Card> out = new ArrayList<>();
        for (File own : ctx.getExternalFilesDirs(null)) {
            if (own == null) continue;
            String path = own.getPath();
            int at = path.indexOf("/Android/");
            if (at < 0 || !path.startsWith("/storage/") || path.startsWith("/storage/emulated/")) continue;
            if (!Environment.MEDIA_MOUNTED.equals(Environment.getExternalStorageState(own))) continue;
            String root = path.substring(0, at), volume = root.substring("/storage/".length()), name = "SD card";
            android.os.storage.StorageVolume v = ctx.getSystemService(android.os.storage.StorageManager.class).getStorageVolume(own);
            if (v != null && v.getDescription(ctx) != null) name = v.getDescription(ctx);
            File dl = new File(root, "Download/Download Craft");
            if (writable(dl)) out.add(new Card(volume, name, dl, false));
            else if (writable(own)) out.add(new Card(volume, name, own, true));
        }
        return out;
    }

    /** Which storage: 0 the phone's, 1.. a card, the last a folder; -1 closed. {@code now}: the folder in use. */
    private static int askStorage(Context ctx, List<Card> cards, String now, String title) throws Exception {
        Activity a = activity.get();
        if (a == null) return -1;
        int[] picked = {-1};
        CountDownLatch done = new CountDownLatch(1);
        String own = downloadsDir(ctx);
        main.post(() -> {
            try {
                StorageSheet s = new StorageSheet(a, title, "1".equals(prefs(ctx).getString("light", "")), w -> picked[0] = w);
                boolean phone = !own.isEmpty() && now.equals(own), known = phone;
                s.storage(R.drawable.ic_b_phone, "Phone storage", Environment.getExternalStorageDirectory(), phone);
                for (Card c : cards) {
                    boolean on = now.equals(c.dir.getPath());
                    known |= on;
                    s.storage(R.drawable.ic_b_card, c.name, c.dir, on);
                }
                String root = Environment.getExternalStorageDirectory().getPath() + "/";
                s.folder(known || now.isEmpty() ? "" : now.startsWith(root) ? now.substring(root.length()) : now);
                s.show(done::countDown);
            } catch (Exception e) {
                done.countDown();
            }
        });
        done.await(15, TimeUnit.MINUTES);
        return picked[0];
    }

    private static String useCard(Context ctx, Card c) {
        if (c.own) {
            main.post(() -> Toast.makeText(ctx, "On this Android version, files on the card are deleted if you uninstall Download Craft.", Toast.LENGTH_LONG).show());
        }
        return c.dir.getPath();
    }

    private static String pickFolder(Context ctx, String now, String title) throws Exception {
        List<Card> cards = cards(ctx);
        int which = askStorage(ctx, cards, now, title.isEmpty() ? "Save downloads to" : title);
        if (which < 0) return null;
        if (which == 0) {
            String dir = downloadsDir(ctx);
            if (!dir.isEmpty()) return dir;
        } else if (which <= cards.size()) {
            return useCard(ctx, cards.get(which - 1));
        }
        Intent ask = new Intent(Intent.ACTION_OPEN_DOCUMENT_TREE);
        Intent got = waitForPick(ask, REQ_FOLDER);
        if (got == null || got.getData() == null) return null;
        Uri tree = got.getData();
        try {
            ctx.getContentResolver().takePersistableUriPermission(tree,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_GRANT_WRITE_URI_PERMISSION);
        } catch (Exception ignored) {
        }
        String doc = DocumentsContract.getTreeDocumentId(tree);
        int colon = doc.indexOf(':');
        if (colon < 0) return null;
        String vol = doc.substring(0, colon), rel = doc.substring(colon + 1);
        String base = vol.equals("primary") ? Environment.getExternalStorageDirectory().getPath() : "/storage/" + vol;
        File dir = rel.isEmpty() ? new File(base) : new File(base, rel);
        if (!writable(dir)) {
            // Any other folder on a card or USB drive: finished files are
            // copied there through Android's document interface.
            if (Trees.STORAGE.equals(tree.getAuthority())) {
                Trees.remember(ctx, dir.getPath(), tree);
                if (Trees.find(ctx, dir.getPath()) != null) return dir.getPath();
            }
            main.post(() -> Toast.makeText(ctx, "Android doesn't let apps save into that folder. Pick Download or a folder inside it.", Toast.LENGTH_LONG).show());
            return null;
        }
        return dir.getPath();
    }

    private static String pickFile(Context ctx) throws Exception {
        Intent ask = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
        Intent got = waitForPick(ask, REQ_FILE);
        if (got == null || got.getData() == null) return null;
        return copyIn(ctx, got.getData());
    }

    private static String savePath(Context ctx, String name) {
        String dir = downloadsDir(ctx);
        if (dir == null || dir.isEmpty()) dir = ctx.getExternalFilesDir(null).getPath();
        return new File(dir, name).getPath();
    }

    static boolean writable(File dir) {
        try {
            dir.mkdirs();
            File probe = new File(dir, ".dc-write-test");
            try (FileOutputStream o = new FileOutputStream(probe)) {
                o.write(1);
            }
            return probe.delete() || true;
        } catch (Exception e) {
            return false;
        }
    }

    /** Download/Download Craft on the phone's storage, when the app may write there. */
    private static String downloadsDir(Context ctx) {
        File dl = Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS);
        File dir = new File(dl, "Download Craft");
        return writable(dir) ? dir.getPath() : "";
    }

    private static String askPermissions(Context ctx) {
        Activity a = activity.get();
        if (a == null) return null;
        String[] want = wantsPermissions(ctx);
        if (want.length == 0) return "";
        main.post(() -> a.requestPermissions(want, REQ_PERMS));
        return "asked";
    }

    static String[] wantsPermissions(Context ctx) {
        List<String> want = new ArrayList<>();
        if (Build.VERSION.SDK_INT >= 33 && !canNotify(ctx)) want.add(Manifest.permission.POST_NOTIFICATIONS);
        if (Build.VERSION.SDK_INT <= 29 && ContextCompat.checkSelfPermission(ctx, Manifest.permission.WRITE_EXTERNAL_STORAGE) != PackageManager.PERMISSION_GRANTED) {
            want.add(Manifest.permission.WRITE_EXTERNAL_STORAGE);
        }
        return want.toArray(new String[0]);
    }

    // ---- joining a video's picture and sound (no FFmpeg on the phone) ----

    /**
     * Copies the picture of {@code video} and the sound of {@code audio} into
     * {@code out} without re-encoding, with Android's own muxer: MP4 for
     * H.264/H.265/AV1 with AAC, WebM for VP8/VP9 with Opus/Vorbis.
     */
    // ---- JavaScript (YouTube's player challenge) ----

    /** Collects console.log lines from the hidden page. */
    static final class JsOut {
        final StringBuilder text = new StringBuilder();
        @JavascriptInterface public void log(String line) {
            synchronized (text) { text.append(line).append('\n'); }
        }
    }

    /**
     * Runs a program in the system's WebView engine on a hidden blank page
     * (no network loads, no files) and returns what it logged. The desktop
     * runs the same program in Deno; a phone has none.
     */
    static String runJs(Context ctx, String program) {
        final CountDownLatch done = new CountDownLatch(1);
        final String[] err = {null};
        final JsOut out = new JsOut();
        final WebView[] view = {null};
        main.post(() -> {
            try {
                WebView w = new WebView(ctx.getApplicationContext());
                view[0] = w;
                WebSettings s = w.getSettings();
                s.setJavaScriptEnabled(true);
                s.setBlockNetworkLoads(true);
                s.setAllowFileAccess(false);
                s.setAllowContentAccess(false);
                w.addJavascriptInterface(out, "dcOut");
                w.setWebViewClient(new WebViewClient() {
                    boolean ran;
                    @Override public void onPageFinished(WebView v, String url) {
                        if (ran) return;
                        ran = true;
                        String code = "(function(){var console={log:function(){dcOut.log(Array.prototype.map.call(arguments,String).join(' '))},error:function(){},warn:function(){}};"
                                + "try{\n" + program + "\n}catch(e){dcOut.log(JSON.stringify({type:'error',error:String(e&&e.stack||e)}))}})();";
                        v.evaluateJavascript(code, r -> done.countDown());
                    }
                });
                w.loadDataWithBaseURL("https://localhost/", "<html><body></body></html>", "text/html", "utf-8", null);
            } catch (Throwable t) {
                err[0] = String.valueOf(t);
                done.countDown();
            }
        });
        boolean finished;
        try { finished = done.await(90, TimeUnit.SECONDS); } catch (InterruptedException e) { finished = false; }
        main.post(() -> { if (view[0] != null) view[0].destroy(); });
        if (err[0] != null) return "error: " + err[0];
        if (!finished) return "error: took too long";
        synchronized (out.text) { return out.text.toString(); }
    }

    private static final java.util.Set<String> stopCuts = java.util.Collections.synchronizedSet(new java.util.HashSet<>());

    /**
     * Copies {@code from}..{@code to} (seconds) of a video, with its sound in
     * a file of its own or in the same one, into {@code out}. Files or links;
     * {@code headers} (JSON) go to the server. Nothing is made anew, so it
     * starts at the last whole picture before {@code from}. "" when it worked.
     */
    static String cut(String video, String audio, String out, String headers, double from, double to) {
        MediaMuxer muxer = null;
        List<MediaExtractor> all = new ArrayList<>();
        stopCuts.remove(out);
        try {
            java.util.Map<String, String> head = new java.util.HashMap<>();
            if (!headers.isEmpty()) {
                org.json.JSONObject o = new org.json.JSONObject(headers);
                for (java.util.Iterator<String> k = o.keys(); k.hasNext(); ) {
                    String n = k.next();
                    head.put(n, o.getString(n));
                }
            }
            String[] inputs = audio.isEmpty() ? new String[]{video} : new String[]{video, audio};
            List<String> mimes = new ArrayList<>();
            // One extractor a track: each is sought and read by itself.
            for (int k = 0; k < inputs.length; k++) {
                for (String want : inputs.length == 1 ? new String[]{"video/", "audio/"} : new String[]{k == 0 ? "video/" : "audio/"}) {
                    MediaExtractor ex = new MediaExtractor();
                    all.add(ex);
                    if (inputs[k].startsWith("http")) ex.setDataSource(inputs[k], head);
                    else ex.setDataSource(inputs[k]);
                    boolean found = false;
                    for (int t = 0; t < ex.getTrackCount() && !found; t++) {
                        String mime = ex.getTrackFormat(t).getString(MediaFormat.KEY_MIME);
                        if (mime == null || !mime.startsWith(want)) continue;
                        ex.selectTrack(t);
                        mimes.add(mime);
                        found = true;
                    }
                    if (!found) {
                        all.remove(ex);
                        ex.release();
                    }
                }
            }
            if (all.isEmpty()) return "error: no picture or sound found";
            // A stream's pieces may keep the clock of the whole video.
            long first = Math.max(0, all.get(0).getSampleTime());
            long a = (long) (from * 1e6) + first, b = (long) (to * 1e6) + first;
            long start = a;
            for (int i = 0; i < all.size(); i++) {
                MediaExtractor ex = all.get(i);
                ex.seekTo(i == 0 ? a : start, i == 0 ? MediaExtractor.SEEK_TO_PREVIOUS_SYNC : MediaExtractor.SEEK_TO_CLOSEST_SYNC);
                if (i == 0) start = Math.max(0, ex.getSampleTime());
            }
            boolean webm = mimes.get(0).contains("vp8") || mimes.get(0).contains("vp9") && mimes.size() > 1 && mimes.get(1).contains("opus") && android.os.Build.VERSION.SDK_INT < 29;
            muxer = new MediaMuxer(out, webm ? MediaMuxer.OutputFormat.MUXER_OUTPUT_WEBM : MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            int[] dst = new int[all.size()];
            for (int i = 0; i < dst.length; i++) dst[i] = muxer.addTrack(all.get(i).getTrackFormat(all.get(i).getSampleTrackIndex() < 0 ? 0 : all.get(i).getSampleTrackIndex()));
            muxer.start();
            ByteBuffer buf = ByteBuffer.allocate(8 << 20);
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            boolean[] ended = new boolean[dst.length];
            long written = 0;
            while (true) {
                if (stopCuts.remove(out)) return "error: stopped by you";
                int pick = -1;
                long best = Long.MAX_VALUE;
                for (int i = 0; i < dst.length; i++) {
                    if (ended[i]) continue;
                    long t = all.get(i).getSampleTime();
                    // Pictures may come a little out of order (B-frames).
                    if (t < 0 || t > b + (i == 0 ? 200000 : 0)) ended[i] = true;
                    else if (t < best) {
                        best = t;
                        pick = i;
                    }
                }
                if (pick < 0) break;
                MediaExtractor ex = all.get(pick);
                buf.clear();
                int size = ex.readSampleData(buf, 0);
                if (size < 0) {
                    ended[pick] = true;
                    continue;
                }
                long t = ex.getSampleTime();
                if (t <= b && t >= start) {
                    info.set(0, size, t - start, (ex.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0 ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0);
                    muxer.writeSampleData(dst[pick], buf, info);
                    written++;
                }
                ex.advance();
            }
            if (written == 0) return "error: the video ends before the part starts";
            muxer.stop();
            return "";
        } catch (Throwable e) {
            return "error: " + e;
        } finally {
            for (MediaExtractor ex : all) ex.release();
            if (muxer != null) {
                try {
                    muxer.release();
                } catch (Throwable ignored) {
                }
            }
        }
    }

    static String mux(String video, String audio, String out) {
        MediaMuxer muxer = null;
        List<MediaExtractor> extractors = new ArrayList<>();
        try {
            boolean webm = out.toLowerCase().endsWith(".webm") || out.toLowerCase().endsWith(".mkv");
            muxer = new MediaMuxer(out, webm ? MediaMuxer.OutputFormat.MUXER_OUTPUT_WEBM : MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            List<int[]> tracks = new ArrayList<>(); // {extractorIndex, srcTrack, dstTrack}
            String[] inputs = audio == null || audio.isEmpty() ? new String[]{video} : new String[]{video, audio};
            for (int k = 0; k < inputs.length; k++) {
                MediaExtractor ex = new MediaExtractor();
                ex.setDataSource(inputs[k]);
                extractors.add(ex);
                String wantPrefix = k == 0 ? "video/" : "audio/";
                for (int t = 0; t < ex.getTrackCount(); t++) {
                    MediaFormat f = ex.getTrackFormat(t);
                    String mime = f.getString(MediaFormat.KEY_MIME);
                    if (mime != null && (mime.startsWith(wantPrefix) || (inputs.length == 1 && (mime.startsWith("audio/") || mime.startsWith("video/"))))) {
                        int dst = muxer.addTrack(f);
                        ex.selectTrack(t);
                        tracks.add(new int[]{k, t, dst});
                        if (inputs.length > 1) break;
                    }
                }
            }
            if (tracks.isEmpty()) return "error: no picture or sound found to join";
            muxer.start();
            ByteBuffer buf = ByteBuffer.allocate(4 * 1024 * 1024);
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            // Interleaved by time: each step writes the sample that plays first.
            boolean[] ended = new boolean[tracks.size()];
            while (true) {
                int pick = -1;
                long best = Long.MAX_VALUE;
                for (int i = 0; i < tracks.size(); i++) {
                    if (ended[i]) continue;
                    MediaExtractor ex = extractors.get(tracks.get(i)[0]);
                    long t = ex.getSampleTime();
                    if (t < 0) {
                        ended[i] = true;
                        continue;
                    }
                    if (t < best) {
                        best = t;
                        pick = i;
                    }
                }
                if (pick < 0) break;
                int[] tr = tracks.get(pick);
                MediaExtractor ex = extractors.get(tr[0]);
                buf.clear();
                int size = ex.readSampleData(buf, 0);
                if (size < 0) {
                    ended[pick] = true;
                    continue;
                }
                info.offset = 0;
                info.size = size;
                info.presentationTimeUs = ex.getSampleTime();
                info.flags = (ex.getSampleFlags() & MediaExtractor.SAMPLE_FLAG_SYNC) != 0 ? MediaCodec.BUFFER_FLAG_KEY_FRAME : 0;
                muxer.writeSampleData(tr[2], buf, info);
                ex.advance();
            }
            muxer.stop();
            return "";
        } catch (Throwable e) {
            new File(out).delete();
            return "error: " + e;
        } finally {
            for (MediaExtractor ex : extractors) ex.release();
            if (muxer != null) {
                try {
                    muxer.release();
                } catch (Throwable ignored) {
                }
            }
        }
    }

    /**
     * {@link #mux}, and when Android's muxer refuses the sound (Opus or
     * Vorbis next to an H.264 picture in an MP4), the sound made AAC first:
     * the FFmpeg-free fallback for joins.
     */
    static String muxOrConvert(String video, String audio, String out) {
        String r = mux(video, audio, out);
        if (r.isEmpty() || audio == null || audio.isEmpty() || out.toLowerCase().endsWith(".webm")) return r;
        String aac = out + ".sound.aac";
        String c = toAac(audio, aac);
        if (!c.isEmpty()) {
            new File(aac).delete();
            return r;
        }
        String again = mux(video, aac, out);
        new File(aac).delete();
        return again.isEmpty() ? "" : r;
    }

    /** The biggest AV1 picture (its shorter side) a hardware decoder here takes; 0 = none. */
    private static int playsAv1() {
        int most = 0;
        for (android.media.MediaCodecInfo c : new android.media.MediaCodecList(android.media.MediaCodecList.REGULAR_CODECS).getCodecInfos()) {
            if (c.isEncoder()) continue;
            String name = c.getName().toLowerCase();
            boolean soft = android.os.Build.VERSION.SDK_INT >= 29 ? !c.isHardwareAccelerated()
                    : name.startsWith("omx.google.") || name.startsWith("c2.android.");
            if (soft) continue;
            for (String type : c.getSupportedTypes()) {
                if (!type.equalsIgnoreCase("video/av01")) continue;
                android.media.MediaCodecInfo.VideoCapabilities v = c.getCapabilitiesForType(type).getVideoCapabilities();
                for (int side : new int[]{720, 1080, 1440, 2160, 4320}) {
                    if (side > most && v.isSizeSupported(side * 16 / 9, side)) most = side;
                }
            }
        }
        return most;
    }

    // ---- sound conversion (MP3 and AAC without FFmpeg) ----

    /** The first sound track of {@code ex}, selected; -1 when it has none. */
    private static int selectAudio(MediaExtractor ex) {
        for (int t = 0; t < ex.getTrackCount(); t++) {
            String mime = ex.getTrackFormat(t).getString(MediaFormat.KEY_MIME);
            if (mime != null && mime.startsWith("audio/")) {
                ex.selectTrack(t);
                return t;
            }
        }
        return -1;
    }

    /**
     * Decodes the sound of {@code src} to raw 16-bit interleaved PCM at
     * {@code out} with Android's own decoders. Returns "rate channels
     * durationUs", or "error: ...".
     */
    static String toPcm(String src, String out) {
        MediaExtractor ex = new MediaExtractor();
        MediaCodec dec = null;
        try (java.io.BufferedOutputStream os = new java.io.BufferedOutputStream(new java.io.FileOutputStream(out), 1 << 20)) {
            ex.setDataSource(src);
            int t = selectAudio(ex);
            if (t < 0) return "error: no sound in the file";
            MediaFormat f = ex.getTrackFormat(t);
            long dur = f.containsKey(MediaFormat.KEY_DURATION) ? f.getLong(MediaFormat.KEY_DURATION) : 0;
            int rate = f.getInteger(MediaFormat.KEY_SAMPLE_RATE);
            int ch = f.getInteger(MediaFormat.KEY_CHANNEL_COUNT);
            int enc = 2; // AudioFormat.ENCODING_PCM_16BIT
            dec = MediaCodec.createDecoderByType(f.getString(MediaFormat.KEY_MIME));
            dec.configure(f, null, null, 0);
            dec.start();
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            boolean inDone = false;
            byte[] chunk = new byte[0];
            while (true) {
                if (!inDone) {
                    int i = dec.dequeueInputBuffer(10000);
                    if (i >= 0) {
                        ByteBuffer b = dec.getInputBuffer(i);
                        int n = ex.readSampleData(b, 0);
                        if (n < 0) {
                            dec.queueInputBuffer(i, 0, 0, 0, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                            inDone = true;
                        } else {
                            dec.queueInputBuffer(i, 0, n, ex.getSampleTime(), 0);
                            ex.advance();
                        }
                    }
                }
                int o = dec.dequeueOutputBuffer(info, 10000);
                if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    MediaFormat of = dec.getOutputFormat();
                    if (of.containsKey(MediaFormat.KEY_SAMPLE_RATE)) rate = of.getInteger(MediaFormat.KEY_SAMPLE_RATE);
                    if (of.containsKey(MediaFormat.KEY_CHANNEL_COUNT)) ch = of.getInteger(MediaFormat.KEY_CHANNEL_COUNT);
                    if (Build.VERSION.SDK_INT >= 24 && of.containsKey(MediaFormat.KEY_PCM_ENCODING)) enc = of.getInteger(MediaFormat.KEY_PCM_ENCODING);
                } else if (o >= 0) {
                    ByteBuffer b = dec.getOutputBuffer(o);
                    if (info.size > 0 && b != null) {
                        b.position(info.offset);
                        b.limit(info.offset + info.size);
                        if (enc == 4) { // float: to 16-bit
                            b.order(java.nio.ByteOrder.nativeOrder());
                            int n = info.size / 4;
                            if (chunk.length < n * 2) chunk = new byte[n * 2];
                            for (int k = 0; k < n; k++) {
                                float v = Math.max(-1f, Math.min(1f, b.getFloat()));
                                short sv = (short) (v * 32767f);
                                chunk[2 * k] = (byte) sv;
                                chunk[2 * k + 1] = (byte) (sv >> 8);
                            }
                            os.write(chunk, 0, n * 2);
                        } else {
                            if (chunk.length < info.size) chunk = new byte[info.size];
                            b.get(chunk, 0, info.size);
                            os.write(chunk, 0, info.size);
                        }
                    }
                    dec.releaseOutputBuffer(o, false);
                    if ((info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break;
                }
            }
            return rate + " " + ch + " " + dur;
        } catch (Throwable e) {
            new File(out).delete();
            return "error: " + e;
        } finally {
            ex.release();
            if (dec != null) try { dec.stop(); dec.release(); } catch (Throwable ignored) {}
        }
    }

    private static final int[] AAC_RATES = {96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350};

    private static int rateIndex(int rate) {
        for (int i = 0; i < AAC_RATES.length; i++) if (AAC_RATES[i] == rate) return i;
        return 4;
    }

    /** The 7-byte ADTS header in front of one AAC frame of {@code len} bytes. */
    private static byte[] adts(int profile, int rateIdx, int ch, int len) {
        int full = len + 7;
        return new byte[]{
                (byte) 0xFF, (byte) 0xF1,
                (byte) (((profile - 1) << 6) | (rateIdx << 2) | (ch >> 2)),
                (byte) (((ch & 3) << 6) | (full >> 11)),
                (byte) ((full >> 3) & 0xFF),
                (byte) (((full & 7) << 5) | 0x1F),
                (byte) 0xFC};
    }

    /**
     * The sound of {@code src} as a plain AAC file (ADTS) at {@code out}: an
     * AAC track is copied as it is; any other sound (Opus) is decoded and
     * encoded with Android's AAC encoder at 192 kbit/s.
     */
    static String toAac(String src, String out) {
        MediaExtractor ex = new MediaExtractor();
        try {
            ex.setDataSource(src);
            int t = selectAudio(ex);
            if (t < 0) return "error: no sound in the file";
            MediaFormat f = ex.getTrackFormat(t);
            if ("audio/mp4a-latm".equals(f.getString(MediaFormat.KEY_MIME)) && f.containsKey("csd-0")) {
                ByteBuffer csd = f.getByteBuffer("csd-0");
                int b0 = csd.get(0) & 0xFF, b1 = csd.get(1) & 0xFF;
                int profile = b0 >> 3, idx = ((b0 & 7) << 1) | (b1 >> 7), ch = (b1 >> 3) & 15;
                if (profile > 4) profile = 2; // HE-AAC: LC header, the decoder finds the rest
                try (java.io.BufferedOutputStream os = new java.io.BufferedOutputStream(new java.io.FileOutputStream(out), 1 << 20)) {
                    ByteBuffer buf = ByteBuffer.allocate(1 << 20);
                    byte[] bytes = new byte[1 << 20];
                    while (true) {
                        buf.clear();
                        int n = ex.readSampleData(buf, 0);
                        if (n < 0) break;
                        buf.get(bytes, 0, n);
                        os.write(adts(profile, idx, ch, n));
                        os.write(bytes, 0, n);
                        ex.advance();
                    }
                }
                return "";
            }
        } catch (Throwable e) {
            new File(out).delete();
            return "error: " + e;
        } finally {
            ex.release();
        }
        // Not AAC: decode, then encode.
        String pcm = out + ".pcm";
        String facts = toPcm(src, pcm);
        if (facts.startsWith("error")) return facts;
        String[] p = facts.split(" ");
        try {
            return encodeAac(pcm, out, Integer.parseInt(p[0]), Integer.parseInt(p[1]));
        } finally {
            new File(pcm).delete();
        }
    }

    private static String encodeAac(String pcm, String out, int rate, int ch) {
        MediaCodec enc = null;
        try (java.io.FileInputStream in = new java.io.FileInputStream(pcm);
             java.io.BufferedOutputStream os = new java.io.BufferedOutputStream(new java.io.FileOutputStream(out), 1 << 20)) {
            MediaFormat f = MediaFormat.createAudioFormat("audio/mp4a-latm", rate, ch);
            f.setInteger(MediaFormat.KEY_AAC_PROFILE, 2);
            f.setInteger(MediaFormat.KEY_BIT_RATE, 192000);
            f.setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 1 << 16);
            enc = MediaCodec.createEncoderByType("audio/mp4a-latm");
            enc.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            enc.start();
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            byte[] chunk = new byte[1 << 16];
            long frames = 0;
            boolean inDone = false;
            int idx = rateIndex(rate);
            while (true) {
                if (!inDone) {
                    int i = enc.dequeueInputBuffer(10000);
                    if (i >= 0) {
                        ByteBuffer b = enc.getInputBuffer(i);
                        int want = Math.min(b.capacity(), chunk.length);
                        want -= want % (2 * ch);
                        int n = in.read(chunk, 0, want);
                        long pts = frames * 1_000_000L / rate;
                        if (n <= 0) {
                            enc.queueInputBuffer(i, 0, 0, pts, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                            inDone = true;
                        } else {
                            b.clear();
                            b.put(chunk, 0, n);
                            enc.queueInputBuffer(i, 0, n, pts, 0);
                            frames += n / (2 * ch);
                        }
                    }
                }
                int o = enc.dequeueOutputBuffer(info, 10000);
                if (o >= 0) {
                    ByteBuffer b = enc.getOutputBuffer(o);
                    if (info.size > 0 && b != null && (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        byte[] frame = new byte[info.size];
                        b.position(info.offset);
                        b.get(frame);
                        os.write(adts(2, idx, ch, info.size));
                        os.write(frame);
                    }
                    enc.releaseOutputBuffer(o, false);
                    if ((info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break;
                }
            }
            return "";
        } catch (Throwable e) {
            new File(out).delete();
            return "error: " + e;
        } finally {
            if (enc != null) try { enc.stop(); enc.release(); } catch (Throwable ignored) {}
        }
    }

    // ---- pictures as a video (a post of photos with a song) ----

    /** How long the sound of {@code src} plays, in seconds ("" when unknown). */
    private static String soundSecs(String src) {
        MediaExtractor ex = new MediaExtractor();
        try {
            ex.setDataSource(src);
            int t = selectAudio(ex);
            if (t < 0) return "";
            MediaFormat f = ex.getTrackFormat(t);
            long us = f.containsKey(MediaFormat.KEY_DURATION) ? f.getLong(MediaFormat.KEY_DURATION) : 0;
            // A file in pieces names no length: the last sound's time.
            if (us <= 0) do us = Math.max(us, ex.getSampleTime()); while (ex.advance());
            return us > 0 ? String.valueOf(us / 1e6) : "";
        } catch (Throwable e) {
            return "";
        } finally {
            ex.release();
        }
    }

    /**
     * An MP4 of still pictures: each of {@code frames} (raw YUV 4:2:0, planar,
     * {@code w} x {@code h}) for its share of {@code secs}. No sound in it.
     */
    private static String stillVideo(String[] frames, int w, int h, double secs, int fps, String out) {
        String first = encodeStills(frames, w, h, secs, fps, out, null);
        if (first.isEmpty()) return "";
        // The phone's own encoder refused: Android's, which every phone has.
        for (android.media.MediaCodecInfo c : new android.media.MediaCodecList(android.media.MediaCodecList.ALL_CODECS).getCodecInfos()) {
            String n = c.getName().toLowerCase();
            if (!c.isEncoder() || !(n.startsWith("omx.google.") || n.startsWith("c2.android."))) continue;
            for (String t : c.getSupportedTypes()) {
                if (t.equalsIgnoreCase("video/avc") && encodeStills(frames, w, h, secs, fps, out, c.getName()).isEmpty()) return "";
            }
        }
        return first;
    }

    private static String encodeStills(String[] frames, int w, int h, double secs, int fps, String out, String name) {
        MediaCodec enc = null;
        MediaMuxer muxer = null;
        boolean started = false;
        try {
            MediaFormat f = MediaFormat.createVideoFormat("video/avc", w, h);
            f.setInteger(MediaFormat.KEY_COLOR_FORMAT, android.media.MediaCodecInfo.CodecCapabilities.COLOR_FormatYUV420Flexible);
            f.setInteger(MediaFormat.KEY_BIT_RATE, Math.max(2_000_000, w * h * 3));
            f.setInteger(MediaFormat.KEY_FRAME_RATE, fps);
            f.setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 4);
            f.setInteger(MediaFormat.KEY_COLOR_STANDARD, MediaFormat.COLOR_STANDARD_BT709);
            f.setInteger(MediaFormat.KEY_COLOR_RANGE, MediaFormat.COLOR_RANGE_LIMITED);
            f.setInteger(MediaFormat.KEY_COLOR_TRANSFER, MediaFormat.COLOR_TRANSFER_SDR_VIDEO);
            enc = name == null ? MediaCodec.createEncoderByType("video/avc") : MediaCodec.createByCodecName(name);
            enc.configure(f, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE);
            enc.start();
            muxer = new MediaMuxer(out, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4);
            int all = Math.max(1, (int) Math.round(secs * fps)), sent = 0, track = -1, held = -1;
            byte[] yuv = null;
            boolean inDone = false;
            MediaCodec.BufferInfo info = new MediaCodec.BufferInfo();
            long moved = System.nanoTime();
            boolean busy = false;
            while (true) {
                if (!inDone) {
                    // Waits only when the last round had nothing to do.
                    int i = enc.dequeueInputBuffer(busy ? 0 : 5000);
                    busy = i >= 0;
                    if (i >= 0) {
                        moved = System.nanoTime();
                        long pts = sent * 1_000_000L / fps;
                        if (sent >= all) {
                            enc.queueInputBuffer(i, 0, 0, pts, MediaCodec.BUFFER_FLAG_END_OF_STREAM);
                            inDone = true;
                        } else {
                            int k = (int) Math.min(frames.length - 1, (long) sent * frames.length / all);
                            if (k != held) {
                                yuv = java.nio.file.Files.readAllBytes(new File(frames[k]).toPath());
                                held = k;
                            }
                            int room = enc.getInputBuffer(i).capacity();
                            android.media.Image img = enc.getInputImage(i);
                            if (img == null) return "error: the encoder takes no pictures";
                            fill(img, yuv, w, h);
                            enc.queueInputBuffer(i, 0, Math.min(room, Math.max(yuv.length, 1)), pts, 0);
                            sent++;
                        }
                    }
                }
                int o = enc.dequeueOutputBuffer(info, busy ? 0 : 5000);
                busy |= o >= 0;
                if (o == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                    track = muxer.addTrack(enc.getOutputFormat());
                    muxer.start();
                    started = true;
                } else if (o >= 0) {
                    moved = System.nanoTime();
                    ByteBuffer b = enc.getOutputBuffer(o);
                    if (info.size > 0 && b != null && started && (info.flags & MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                        muxer.writeSampleData(track, b, info);
                    }
                    enc.releaseOutputBuffer(o, false);
                    if ((info.flags & MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break;
                }
                if (System.nanoTime() - moved > 20_000_000_000L) return "error: the encoder stopped";
            }
            if (!started) return "error: the encoder gave nothing";
            muxer.stop();
            return "";
        } catch (Throwable e) {
            new File(out).delete();
            return "error: " + e;
        } finally {
            if (enc != null) try { enc.stop(); } catch (Throwable ignored) {}
            if (enc != null) try { enc.release(); } catch (Throwable ignored) {}
            if (muxer != null) try { muxer.release(); } catch (Throwable ignored) {}
        }
    }

    /** Copies a planar picture into the encoder's own layout. */
    private static void fill(android.media.Image img, byte[] yuv, int w, int h) {
        int at = 0;
        for (int p = 0; p < 3; p++) {
            android.media.Image.Plane plane = img.getPlanes()[p];
            ByteBuffer b = plane.getBuffer();
            int pw = p == 0 ? w : w / 2, ph = p == 0 ? h : h / 2, row = plane.getRowStride(), px = plane.getPixelStride();
            for (int y = 0; y < ph; y++) {
                if (px == 1) {
                    b.position(y * row);
                    b.put(yuv, at, pw);
                } else {
                    for (int x = 0; x < pw; x++) b.put(y * row + x * px, yuv[at + x]);
                }
                at += pw;
            }
        }
    }

    // ---- the browser ----

    private static String openBrowser(Context ctx, String url) {
        Intent i = new Intent(ctx, BrowserActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        if (url != null && !url.isEmpty()) i.setData(Uri.parse(url));
        ctx.startActivity(i);
        return "";
    }

    // ---- facts for the dashboard ----

    private static String freeSpace(String path) {
        File f = new File(path);
        while (f != null && !f.exists()) f = f.getParentFile();
        if (f == null) return null;
        StatFs s = new StatFs(f.getPath());
        return s.getAvailableBytes() + "/" + s.getTotalBytes();
    }

    private static String network(Context ctx) {
        ConnectivityManager cm = (ConnectivityManager) ctx.getSystemService(Context.CONNECTIVITY_SERVICE);
        NetworkCapabilities c = cm.getNetworkCapabilities(cm.getActiveNetwork());
        if (c == null) return "none";
        String kind = c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ? "wifi"
                : c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ? "mobile"
                : c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) ? "ethernet" : "other";
        boolean metered = !c.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED);
        return kind + (metered ? ",metered" : "");
    }
}
