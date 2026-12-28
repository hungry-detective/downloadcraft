package com.downloadcraft.app;

import android.content.Context;
import android.content.Intent;
import android.net.Uri;
import android.os.Bundle;
import android.os.Environment;

import org.json.JSONObject;

import java.io.File;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.Map;

/**
 * A link another app gave us, with everything it said about it: the Referer,
 * cookies, user agent and other request headers, a file name, a title and a
 * folder. The names are ours and the usual ones of other download managers
 * and players, so apps that already support those work here too. They are
 * listed in docs/ANDROID-INTENTS.md: keep that page the same as this file.
 */
final class SharedLink {
    String url = "", name = "", title = "", folder = "", referer = "", cookie = "", agent = "";
    final JSONObject headers = new JSONObject();

    private static final String[] REFERER = {"referer", "Referer", "referrer", "extra_referer"};
    private static final String[] AGENT = {"user_agent", "User-Agent", "useragent", "userAgent", "extra_useragent"};
    private static final String[] COOKIE = {"cookie", "Cookie", "cookies", "Cookies", "extra_cookies"};
    private static final String[] NAME = {"filename", "file_name", "fileName", "extra_filename"};
    private static final String[] TITLE = {"title", Intent.EXTRA_TITLE};
    private static final String[] FOLDER = {"folder", "directory", "path", "com.dv.get.ACTION_LIST_PATH"};
    private static final String[] HEADERS = {"headers", "extra_headers", "android.media.intent.extra.HTTP_HEADERS", "com.android.browser.headers"};

    /** The one link in {@code intent}, or null: none, several, or a file. */
    static SharedLink of(Intent intent) {
        if (intent == null) return null;
        SharedLink s = new SharedLink();
        Bundle x = extras(intent);
        // ADM's way: "link<info>name".
        String list = text(x, "com.dv.get.ACTION_LIST_ADD");
        if (Intent.ACTION_VIEW.equals(intent.getAction()) && intent.getData() != null) {
            s.url = intent.getData().toString();
        } else if (Intent.ACTION_SEND.equals(intent.getAction())) {
            List<String> links = Platform.links(text(x, Intent.EXTRA_TEXT));
            if (links.size() == 1) s.url = links.get(0);
        }
        int info = list.indexOf("<info>");
        if (s.url.isEmpty()) s.url = info >= 0 ? list.substring(0, info) : list;
        if (info >= 0) s.name = list.substring(info + 6);
        s.url = one(s.url);
        String low = s.url.toLowerCase(Locale.ROOT);
        if (!low.startsWith("http://") && !low.startsWith("https://")) return null;

        for (String k : HEADERS) s.headers(x == null ? null : get(x, k));
        String r = first(x, REFERER), a = first(x, AGENT), c = first(x, COOKIE), n = first(x, NAME);
        if (r.isEmpty()) {
            Object from = x == null ? null : get(x, Intent.EXTRA_REFERRER);
            r = one(from == null ? text(x, Intent.EXTRA_REFERRER_NAME) : from.toString());
        }
        // Android's own referrer often names the app, which no website wants.
        if (r.startsWith("http://") || r.startsWith("https://")) s.referer = r;
        if (!a.isEmpty()) s.agent = a;
        if (!c.isEmpty()) s.cookie = c;
        if (!n.isEmpty()) s.name = n;
        s.name = fileName(s.name);
        s.title = first(x, TITLE);
        s.folder = folder(first(x, FOLDER));
        return s;
    }

    /** Whether the app named more than the link. */
    boolean says() {
        return !(name.isEmpty() && folder.isEmpty() && referer.isEmpty() && cookie.isEmpty() && agent.isEmpty() && headers.length() == 0);
    }

    /** For Rust: the app opens with this link in its Add sheet. */
    String forTheApp() {
        return "url\t" + url + "\t" + name + "\t" + folder + "\t" + referer + "\t" + cookie + "\t" + agent + "\t" + headers;
    }

    /** For Rust: what is this link ("facts" answers)? */
    String question(String id) {
        return "link\t" + id + "\t" + url + "\t" + referer + "\t" + cookie + "\t" + agent + "\t" + headers;
    }

    /** For Rust: download it now. */
    String download(String file, String thumb, String quality) {
        return "dl\t" + url + "\t" + one(file) + "\t" + referer + "\t" + cookie + "\t" + agent + "\t" + referer + "\t" + one(thumb) + "\t" + one(quality) + "\t\t" + headers + "\t" + folder;
    }

    // ---- reading ----

    /** The extras, or null when they cannot be read (another app's own classes). */
    private static Bundle extras(Intent i) {
        try {
            Bundle x = i.getExtras();
            if (x != null) x.size();
            return x;
        } catch (RuntimeException e) {
            return null;
        }
    }

    @SuppressWarnings("deprecation")
    private static Object get(Bundle x, String key) {
        try {
            return x.get(key);
        } catch (RuntimeException e) {
            return null;
        }
    }

    private static String text(Bundle x, String key) {
        Object o = x == null ? null : get(x, key);
        return o instanceof CharSequence ? o.toString() : "";
    }

    private static String first(Bundle x, String[] keys) {
        for (String k : keys) {
            String v = one(text(x, k));
            if (!v.isEmpty()) return v;
        }
        return "";
    }

    /** On one line, without tabs: a header value can never start another header. */
    static String one(String s) {
        if (s == null) return "";
        StringBuilder b = new StringBuilder(s.length());
        for (int i = 0; i < s.length(); i++) b.append(s.charAt(i) < 0x20 || s.charAt(i) == 0x7F ? ' ' : s.charAt(i));
        return b.toString().trim();
    }

    /** Headers as a Bundle, a Map, {"Name", "value", ...}, {"Name: value", ...}, or a text of such lines or JSON. */
    private void headers(Object o) {
        if (o instanceof Bundle) {
            for (String k : ((Bundle) o).keySet()) {
                Object v = get((Bundle) o, k);
                if (v != null) header(k, v.toString());
            }
        } else if (o instanceof Map) {
            for (Map.Entry<?, ?> e : ((Map<?, ?>) o).entrySet()) header(String.valueOf(e.getKey()), String.valueOf(e.getValue()));
        } else if (o instanceof String[] || o instanceof List) {
            Object[] a = o instanceof List ? ((List<?>) o).toArray() : (String[]) o;
            boolean lines = a.length > 0;
            for (Object l : a) lines &= String.valueOf(l).matches("[!#$%&'*+.^_`|~0-9A-Za-z-]+:.*");
            if (lines) for (Object l : a) line(String.valueOf(l));
            else for (int i = 0; i + 1 < a.length; i += 2) header(String.valueOf(a[i]), String.valueOf(a[i + 1]));
        } else if (o instanceof CharSequence) {
            String t = o.toString().trim();
            if (t.startsWith("{")) {
                try {
                    JSONObject j = new JSONObject(t);
                    for (Iterator<String> i = j.keys(); i.hasNext(); ) {
                        String k = i.next();
                        header(k, j.optString(k));
                    }
                } catch (org.json.JSONException ignored) {
                }
            } else {
                for (String l : t.split("\\r?\\n")) line(l);
            }
        }
    }

    private void line(String l) {
        int at = l.indexOf(':');
        if (at > 0) header(l.substring(0, at), l.substring(at + 1));
    }

    private void header(String name, String value) {
        name = name.trim();
        value = one(value);
        if (value.isEmpty() || !name.matches("[!#$%&'*+.^_`|~0-9A-Za-z-]+") || headers.length() > 40) return;
        switch (name.toLowerCase(Locale.ROOT)) {
            case "referer": referer = value; return;
            case "cookie": cookie = value; return;
            case "user-agent": agent = value; return;
            // The download's own business: which bytes, how, from where.
            case "host": case "range": case "if-range": case "content-length": case "connection":
            case "accept-encoding": case "transfer-encoding": case "te": case "upgrade": return;
            default:
        }
        // "!": this one is asked for, whatever its name (see CapturedHeaders in the engine).
        String low = name.toLowerCase(Locale.ROOT);
        boolean usual = low.equals("origin") || low.equals("authorization") || low.startsWith("x-");
        try {
            headers.put(usual ? name : "!" + name, value);
        } catch (org.json.JSONException ignored) {
        }
    }

    /** A plain name: it never leaves its folder and is never hidden. */
    static String fileName(String s) {
        s = one(s).replaceAll("[\\\\/:*?\"<>|]", " ").replaceAll("\\s+", " ").replaceAll("^[. ]+", "").trim();
        if (s.length() <= 180) return s;
        int dot = s.lastIndexOf('.');
        String ext = dot > 0 && s.length() - dot <= 8 ? s.substring(dot) : "";
        return s.substring(0, 180 - ext.length()).trim() + ext;
    }

    /**
     * The folder asked for: a full path on the phone's shared storage or a
     * card, or a name inside the usual download folder. Never the app's own
     * files, and "" when it may not be written.
     */
    private static String folder(String s) {
        if (s.startsWith("file://")) s = String.valueOf(Uri.parse(s).getPath());
        if (s.isEmpty()) return "";
        try {
            File shared = Environment.getExternalStorageDirectory();
            File f = s.startsWith("/") ? new File(s) : new File(new File(Environment.getExternalStoragePublicDirectory(Environment.DIRECTORY_DOWNLOADS), "Download Craft"), s);
            String p = f.getCanonicalPath();
            boolean ok = p.startsWith(shared.getCanonicalPath() + "/") || (p.startsWith("/storage/") && !p.startsWith("/storage/self/") && !p.startsWith("/storage/emulated"));
            // Another app's folder, or ours, is not the user's.
            if (!ok || p.contains("/Android/data/") || p.contains("/Android/obb/")) return "";
            return Platform.writable(new File(p)) ? p : "";
        } catch (Exception e) {
            return "";
        }
    }

    /** The app opens with {@code intent}'s link, file or list. */
    static void openApp(Context ctx) {
        ctx.startActivity(new Intent(ctx, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
    }
}
