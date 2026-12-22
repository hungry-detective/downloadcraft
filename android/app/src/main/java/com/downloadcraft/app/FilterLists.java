package com.downloadcraft.app;

import android.content.Context;

import java.io.BufferedReader;
import java.io.File;
import java.io.FileOutputStream;
import java.io.FileReader;
import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;
import java.util.HashSet;
import java.util.Locale;
import java.util.Set;

/**
 * The browser's filter lists: the lists uBlock Origin starts with (EasyList,
 * EasyPrivacy, uBlock's own filters and Peter Lowe's ad servers), fetched
 * once a week into the app's files and read into one set of blocked hosts.
 * A WebView cannot run browser extensions, so the lists are applied here:
 * every network rule of the form {@code ||host^} (with or without options
 * such as $third-party, $script, $popup) blocks that host and its
 * subdomains; {@code @@||host^} exceptions are honoured. Cosmetic rules
 * ({@code ##}) are left out.
 */
final class FilterLists {
    private FilterLists() {}

    static final String[][] LISTS = {
            {"EasyList", "https://easylist.to/easylist/easylist.txt"},
            {"EasyPrivacy", "https://easylist.to/easylist/easyprivacy.txt"},
            {"uBlock filters", "https://ublockorigin.github.io/uAssets/filters/filters.txt"},
            {"uBlock filters: Privacy", "https://ublockorigin.github.io/uAssets/filters/privacy.txt"},
            {"uBlock filters: Badware risks", "https://ublockorigin.github.io/uAssets/filters/badware.txt"},
            {"Peter Lowe's ad servers", "https://pgl.yoyo.org/adservers/serverlist.php?hostformat=adblockplus&showintro=0&mimetype=plaintext"},
    };

    private static final long WEEK = 7L * 24 * 3600 * 1000;

    private static volatile Set<String> blocked = new HashSet<>();
    private static volatile Set<String> allowed = new HashSet<>();
    private static volatile boolean started;

    /** How many hosts the lists block (0 until they are read). */
    static int size() {
        return blocked.size();
    }

    /** Reads the saved lists, and fetches any older than a week (in the background). */
    static synchronized void start(Context ctx) {
        if (started) return;
        started = true;
        File dir = new File(ctx.getFilesDir(), "filters");
        new Thread(() -> {
            dir.mkdirs();
            load(dir);
            boolean fetched = false;
            for (int i = 0; i < LISTS.length; i++) {
                File f = new File(dir, "list" + i + ".txt");
                if (f.isFile() && System.currentTimeMillis() - f.lastModified() < WEEK) continue;
                if (fetch(LISTS[i][1], f)) fetched = true;
            }
            if (fetched) load(dir);
        }, "filter-lists").start();
    }

    /** Fetches every list now (the menu's "Update filter lists"). */
    static void updateNow(Context ctx, Runnable done) {
        File dir = new File(ctx.getFilesDir(), "filters");
        new Thread(() -> {
            dir.mkdirs();
            for (int i = 0; i < LISTS.length; i++) fetch(LISTS[i][1], new File(dir, "list" + i + ".txt"));
            load(dir);
            if (done != null) done.run();
        }, "filter-lists-now").start();
    }

    private static boolean fetch(String url, File to) {
        HttpURLConnection c = null;
        File tmp = new File(to.getPath() + ".part");
        try {
            c = (HttpURLConnection) new URL(url).openConnection();
            c.setConnectTimeout(15000);
            c.setReadTimeout(30000);
            c.setRequestProperty("User-Agent", "DownloadCraft-Android");
            if (c.getResponseCode() != 200) return false;
            try (InputStream in = c.getInputStream(); FileOutputStream out = new FileOutputStream(tmp)) {
                byte[] buf = new byte[65536];
                int n;
                long total = 0;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                    total += n;
                    if (total > (40L << 20)) return false;
                }
            }
            return tmp.renameTo(to) || (to.delete() && tmp.renameTo(to));
        } catch (Exception e) {
            return false;
        } finally {
            tmp.delete();
            if (c != null) c.disconnect();
        }
    }

    private static void load(File dir) {
        Set<String> b = new HashSet<>(), a = new HashSet<>();
        File[] files = dir.listFiles((d, name) -> name.startsWith("list") && name.endsWith(".txt"));
        if (files == null) return;
        for (File f : files) {
            try (BufferedReader r = new BufferedReader(new FileReader(f), 1 << 16)) {
                String line;
                while ((line = r.readLine()) != null) parse(line.trim(), b, a);
            } catch (Exception ignored) {
            }
        }
        if (!b.isEmpty()) {
            blocked = b;
            allowed = a;
        }
    }

    /** One list line: {@code ||host^}, {@code ||host^$options}, {@code @@||host^}. */
    static void parse(String line, Set<String> block, Set<String> allow) {
        if (line.isEmpty() || line.charAt(0) == '!' || line.charAt(0) == '[' || line.contains("##") || line.contains("#@#") || line.contains("#?#")) return;
        boolean exception = line.startsWith("@@");
        if (exception) line = line.substring(2);
        if (!line.startsWith("||")) return;
        int caret = line.indexOf('^');
        if (caret < 0) return;
        String host = line.substring(2, caret).toLowerCase(Locale.ROOT);
        String rest = line.substring(caret + 1);
        // Only whole-host rules: no path after the host, no rules that apply
        // to some pages only ($domain=) or to the page itself ($document off).
        if (host.isEmpty() || host.contains("/") || host.contains("*") || !host.contains(".")) return;
        if (!rest.isEmpty() && !rest.startsWith("$") && !rest.equals("|")) return;
        String opts = rest.startsWith("$") ? rest.substring(1) : "";
        if (opts.contains("domain=") || opts.contains("~third-party") || opts.contains("first-party") || opts.contains("1p")
                || opts.contains("redirect") || opts.contains("removeparam") || opts.contains("csp") || opts.contains("badfilter")) return;
        (exception ? allow : block).add(host);
    }

    /** Is {@code host} (or a parent domain) on a list and not excepted? */
    static boolean blocked(String host) {
        if (host == null || host.isEmpty()) return false;
        Set<String> b = blocked, a = allowed;
        if (b.isEmpty()) return false;
        String h = host.toLowerCase(Locale.ROOT);
        while (true) {
            if (a.contains(h)) return false;
            if (b.contains(h)) return true;
            int dot = h.indexOf('.');
            if (dot < 0 || h.indexOf('.', dot + 1) < 0) return false;
            h = h.substring(dot + 1);
        }
    }
}
