package com.downloadcraft.app;

import android.content.Context;

import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.nio.file.Files;
import java.util.ArrayList;
import java.util.List;
import java.util.Locale;
import java.util.regex.Pattern;

/**
 * The browser's user scripts (what Tampermonkey or Violentmonkey do in a
 * desktop browser; a WebView cannot run those extensions). Scripts are
 * saved in {@code files/userscripts/<n>.user.js}; their
 * {@code // ==UserScript==} header gives the name and where they run
 * ({@code @match}, {@code @include}, {@code @exclude}, {@code @run-at}).
 * They run in the page with a small GM_* API: GM_addStyle, GM_setValue /
 * GM_getValue / GM_deleteValue / GM_listValues (kept in the page's
 * localStorage under the script's own prefix), GM_log, GM_openInTab,
 * GM_setClipboard, GM_xmlhttpRequest (on fetch, so the site's CORS rules
 * apply), GM_info, unsafeWindow and the GM.* promise forms.
 */
final class UserScripts {
    private UserScripts() {}

    static final class Script {
        File file;
        String name = "", version = "", description = "", runAt = "document-end";
        final List<Pattern> include = new ArrayList<>(), exclude = new ArrayList<>();
        String source = "";
        /** The @match / @include lines as written, for showing. */
        final List<String> sites = new ArrayList<>();
        boolean enabled = true;
        boolean noframes;
        String icon = "";
        String namespace = "", updateURL = "", downloadURL = "";
        final List<String> requires = new ArrayList<>(), connects = new ArrayList<>();
        final List<String[]> resources = new ArrayList<>();
        /** The script's id for its values and native calls: its file name. */
        String id() { return file == null ? name : file.getName(); }
    }

    static File dir(Context ctx) {
        File d = new File(ctx.getFilesDir(), "userscripts");
        d.mkdirs();
        return d;
    }

    /** Every saved script, in the order they were added. */
    static List<Script> all(Context ctx) {
        List<Script> out = new ArrayList<>();
        File[] files = dir(ctx).listFiles((d, n) -> n.endsWith(".user.js"));
        if (files == null) return out;
        java.util.Arrays.sort(files, (a, b) -> Long.compare(a.lastModified(), b.lastModified()));
        for (File f : files) {
            try {
                Script s = parse(new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8));
                s.file = f;
                s.enabled = !new File(f.getPath() + ".off").exists();
                out.add(s);
            } catch (Exception ignored) {
            }
        }
        return out;
    }

    /** A script's header read; null when it has none. */
    static Script parse(String source) {
        int a = source.indexOf("==UserScript==");
        int b = source.indexOf("==/UserScript==");
        if (a < 0 || b < a) return null;
        Script s = new Script();
        s.source = source;
        for (String line : source.substring(a, b).split("\n")) {
            String l = line.trim();
            if (!l.startsWith("//")) continue;
            l = l.substring(2).trim();
            if (!l.startsWith("@")) continue;
            int sp = l.indexOf(' ');
            String key = sp < 0 ? l.substring(1) : l.substring(1, sp);
            String val = sp < 0 ? "" : l.substring(sp + 1).trim();
            switch (key) {
                case "name": if (s.name.isEmpty()) s.name = val; break;
                case "version": s.version = val; break;
                case "description": if (s.description.isEmpty()) s.description = val; break;
                case "run-at": s.runAt = val; break;
                case "noframes": s.noframes = true; break;
                case "namespace": s.namespace = val; break;
                case "require": if (!val.isEmpty()) s.requires.add(val); break;
                case "connect": if (!val.isEmpty()) s.connects.add(val.toLowerCase(Locale.ROOT)); break;
                case "updateURL": s.updateURL = val; break;
                case "downloadURL": s.downloadURL = val; break;
                case "resource": {
                    String[] kv = val.split("\\s+", 2);
                    if (kv.length == 2) s.resources.add(new String[]{kv[0], kv[1].trim()});
                    break;
                }
                case "icon": case "iconURL": case "defaulticon": case "icon64": case "icon64URL": if (s.icon.isEmpty()) s.icon = val; break;
                case "match": s.include.add(matchPattern(val)); s.sites.add(val); break;
                case "include": s.include.add(globPattern(val)); s.sites.add(val); break;
                case "exclude": case "exclude-match": s.exclude.add(key.equals("exclude") ? globPattern(val) : matchPattern(val)); break;
                default: break;
            }
        }
        if (s.name.isEmpty()) s.name = "Script";
        return s;
    }

    /** Where the script runs in plain words: "imdb.com", "Every website". */
    static List<String> siteNames(Script s) {
        List<String> out = new ArrayList<>();
        for (String p : s.sites) {
            String h = p.trim();
            if (h.length() > 1 && h.startsWith("/") && h.endsWith("/")) h = "Sites that match a rule";
            else if (h.equals("<all_urls>") || h.equals("*")) h = "Every website";
            else {
                int i = h.indexOf("://");
                if (i >= 0) h = h.substring(i + 3);
                int sl = h.indexOf('/');
                if (sl >= 0) h = h.substring(0, sl);
                h = h.replaceFirst("^\\*\\.", "").replaceFirst("^www\\.", "");
                if (h.isEmpty() || h.equals("*")) h = "Every website";
            }
            if (!out.contains(h)) out.add(h);
        }
        return out;
    }

    /** A Chrome match pattern ({@code *://*.example.com/*}) as a regex. */
    static Pattern matchPattern(String p) {
        if (p.equals("<all_urls>")) return Pattern.compile("^(https?|file)://.*");
        int s = p.indexOf("://");
        if (s < 0) return globPattern(p);
        String scheme = p.substring(0, s), rest = p.substring(s + 3);
        int slash = rest.indexOf('/');
        String host = slash < 0 ? rest : rest.substring(0, slash);
        String path = slash < 0 ? "/*" : rest.substring(slash);
        StringBuilder r = new StringBuilder("^");
        r.append(scheme.equals("*") ? "https?" : Pattern.quote(scheme)).append("://");
        if (host.equals("*")) r.append("[^/]*");
        else if (host.startsWith("*.")) r.append("([^/]*\\.)?").append(Pattern.quote(host.substring(2)));
        else r.append(Pattern.quote(host));
        r.append("(:\\d+)?");
        r.append(globBody(path));
        return Pattern.compile(r.append("$").toString(), Pattern.CASE_INSENSITIVE);
    }

    /** An @include glob ({@code *} for anything), or a /regex/. */
    static Pattern globPattern(String g) {
        if (g.length() > 2 && g.startsWith("/") && g.endsWith("/")) {
            try {
                return Pattern.compile(g.substring(1, g.length() - 1), Pattern.CASE_INSENSITIVE);
            } catch (Exception ignored) {
            }
        }
        if (g.equals("*")) return Pattern.compile(".*");
        return Pattern.compile("^" + globBody(g) + "$", Pattern.CASE_INSENSITIVE);
    }

    /** A glob as regex: the literal parts quoted, each * as .* */
    private static String globBody(String g) {
        String[] parts = g.split("\\*", -1);
        StringBuilder r = new StringBuilder();
        for (int i = 0; i < parts.length; i++) {
            if (i > 0) r.append(".*");
            if (!parts[i].isEmpty()) r.append(Pattern.quote(parts[i]));
        }
        return r.toString();
    }

    private static String trustedFor = null;
    private static java.util.Set<String> trusted = java.util.Collections.emptySet();
    private static final Pattern HOST = Pattern.compile("https?://([a-z0-9.-]+\\.[a-z]{2,})", Pattern.CASE_INSENSITIVE);

    /** Sites named inside the enabled scripts that run on {@code pageUrl}: the
     *  user installed those scripts on purpose, so the ad blocker lets them load
     *  (a player script's video servers are often on ad lists). */
    static synchronized java.util.Set<String> trustedHosts(Context ctx, String pageUrl) {
        if (pageUrl == null) return java.util.Collections.emptySet();
        if (pageUrl.equals(trustedFor)) return trusted;
        java.util.Set<String> out = new java.util.HashSet<>();
        for (Script s : all(ctx)) {
            if (!s.enabled || !runsOn(s, pageUrl)) continue;
            try {
                java.util.regex.Matcher m = HOST.matcher(new String(java.nio.file.Files.readAllBytes(s.file.toPath()), java.nio.charset.StandardCharsets.UTF_8));
                while (m.find()) {
                    String h = m.group(1).toLowerCase(java.util.Locale.ROOT);
                    out.add(h.startsWith("www.") ? h.substring(4) : h);
                }
            } catch (Exception ignored) {
            }
        }
        trustedFor = pageUrl;
        trusted = out;
        return out;
    }

    static boolean trusts(Context ctx, String pageUrl, String host) {
        if (host == null) return false;
        java.util.Set<String> t = trustedHosts(ctx, pageUrl);
        if (t.isEmpty()) return false;
        String h = host.toLowerCase(java.util.Locale.ROOT);
        while (true) {
            if (t.contains(h)) return true;
            int dot = h.indexOf('.');
            if (dot < 0 || h.indexOf('.', dot + 1) < 0) return false;
            h = h.substring(dot + 1);
        }
    }

    /** Forget the cache (a script was added, removed or switched). */
    static synchronized void changed() {
        trustedFor = null;
        generation++;
    }

    static volatile int generation = 1;

    /** A Java regex as a JavaScript regex literal ({@code \\Q..\\E} quoting spelled out). */
    static String jsRegex(Pattern p) {
        String j = p.pattern();
        StringBuilder r = new StringBuilder();
        int i = 0;
        while (i < j.length()) {
            int q = j.indexOf("\\Q", i);
            if (q < 0) { r.append(j.substring(i)); break; }
            r.append(j, i, q);
            int e = j.indexOf("\\E", q + 2);
            String lit = e < 0 ? j.substring(q + 2) : j.substring(q + 2, e);
            for (char c : lit.toCharArray()) {
                if ("\\^$.|?*+()[]{}/".indexOf(c) >= 0) r.append('\\');
                r.append(c);
            }
            i = e < 0 ? j.length() : e + 2;
        }
        String body = r.toString().replace("/", "\\/").replace("\\\\/", "\\/");
        return "/" + body + "/" + ((p.flags() & Pattern.CASE_INSENSITIVE) != 0 ? "i" : "");
    }

    /** One program for every frame (like Tampermonkey): each enabled script
     *  checks the frame's address, @noframes and @run-at itself. */
    static String everyFrame(Context ctx) {
        List<Script> all = all(ctx);
        StringBuilder b = new StringBuilder("(function(){var u=location.href;if(!/^https?:/.test(u))return;var top=window.top===window.self;var __dcB=window.DCGM;");
        b.append("function at(w,f){if(w==='document-start')return f();if(document.readyState==='loading'){document.addEventListener('DOMContentLoaded',function(){w==='document-idle'?setTimeout(f,0):f();});}else f();}");
        for (int i = 0; i < all.size(); i++) {
            Script sc = all.get(i);
            if (!sc.enabled || sc.include.isEmpty()) continue;
            StringBuilder inc = new StringBuilder(), exc = new StringBuilder();
            for (Pattern p : sc.include) inc.append(inc.length() == 0 ? "" : ",").append(jsRegex(p));
            for (Pattern p : sc.exclude) exc.append(exc.length() == 0 ? "" : ",").append(jsRegex(p));
            b.append("try{if(").append(sc.noframes ? "top&&" : "")
                    .append("[").append(inc).append("].some(function(r){return r.test(u);})&&![").append(exc).append("].some(function(r){return r.test(u);}))")
                    .append("at(").append(org.json.JSONObject.quote(sc.runAt)).append(",function(){").append(program(ctx, sc, i)).append("});}catch(e){console.error(e);}\n");
        }
        return b.append("})();").toString();
    }

    static boolean runsOn(Script s, String url) {
        if (url == null || !url.startsWith("http")) return false;
        boolean in = false;
        for (Pattern p : s.include) if (p.matcher(url).find()) { in = true; break; }
        if (!in) return false;
        for (Pattern p : s.exclude) if (p.matcher(url).find()) return false;
        return true;
    }

    /** Saves a script; returns its file. */
    static File save(Context ctx, String source) throws java.io.IOException {
        Script s = parse(source);
        String base = (s == null ? "script" : s.name).replaceAll("[^A-Za-z0-9]+", "-").toLowerCase(Locale.ROOT);
        if (base.length() > 40) base = base.substring(0, 40);
        File f = new File(dir(ctx), base + ".user.js");
        // A script of the same name is replaced (an update).
        try (FileOutputStream o = new FileOutputStream(f)) {
            o.write(source.getBytes(StandardCharsets.UTF_8));
        }
        changed();
        if (s != null && (!s.requires.isEmpty() || !s.resources.isEmpty())) {
            s.file = f;
            new Thread(() -> {
                fetchDeps(ctx, s);
                changed();
                Runnable r = onDepsReady;
                if (r != null) r.run();
            }).start();
        }
        return f;
    }

    /** A secret only the app's scripts know: native calls without it are refused (pages cannot use the bridge). */
    static final String TOKEN;
    static {
        byte[] r = new byte[18];
        new java.security.SecureRandom().nextBytes(r);
        StringBuilder h = new StringBuilder();
        for (byte x : r) h.append(String.format(Locale.ROOT, "%02x", x));
        TOKEN = h.toString();
    }

    private static String api;

    /** assets/gm_api.js: the GM_* functions. */
    static synchronized String api(Context ctx) {
        if (api == null) {
            try (java.io.InputStream in = ctx.getAssets().open("gm_api.js")) {
                api = new String(readAll(in, 1_000_000), StandardCharsets.UTF_8);
            } catch (Exception e) {
                api = "";
            }
        }
        return api;
    }

    static byte[] readAll(java.io.InputStream in, int max) throws java.io.IOException {
        java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
        byte[] buf = new byte[16384];
        int n;
        while ((n = in.read(buf)) > 0) {
            o.write(buf, 0, n);
            if (o.size() > max) throw new java.io.IOException("too big");
        }
        return o.toByteArray();
    }

    /** Where @require libraries and @resource files are kept (one file per address). */
    static File cached(Context ctx, String url) {
        File d = new File(dir(ctx), "lib");
        d.mkdirs();
        try {
            byte[] h = java.security.MessageDigest.getInstance("SHA-1").digest(url.getBytes(StandardCharsets.UTF_8));
            StringBuilder b = new StringBuilder();
            for (byte x : h) b.append(String.format(Locale.ROOT, "%02x", x));
            return new File(d, b.toString());
        } catch (Exception e) {
            return new File(d, Integer.toHexString(url.hashCode()));
        }
    }

    /** Downloads the script's @require and @resource files that are not kept yet. Returns how many are missing after. */
    static int fetchDeps(Context ctx, Script s) {
        int missing = 0;
        List<String> urls = new ArrayList<>(s.requires);
        for (String[] r : s.resources) urls.add(r[1]);
        for (String u : urls) {
            File f = cached(ctx, u);
            if (f.exists() && f.length() > 0) continue;
            try {
                java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(u).openConnection();
                c.setConnectTimeout(15000);
                c.setReadTimeout(30000);
                c.setInstanceFollowRedirects(true);
                try (java.io.InputStream in = c.getInputStream()) {
                    byte[] data = readAll(in, 20_000_000);
                    File tmp = new File(f.getPath() + ".tmp");
                    try (FileOutputStream o = new FileOutputStream(tmp)) {
                        o.write(data);
                    }
                    tmp.renameTo(f);
                }
            } catch (Exception e) {
                missing++;
            }
        }
        return missing;
    }

    static boolean depsReady(Context ctx, Script s) {
        for (String u : s.requires) if (!cached(ctx, u).exists()) return false;
        return true;
    }

    /** Called (on any thread) when a script's files arrived, so pages get them. */
    static volatile Runnable onDepsReady;

    /** Fetches every script's missing files in the background. */
    static void fetchAllDeps(Context ctx) {
        new Thread(() -> {
            boolean any = false;
            for (Script s : all(ctx)) {
                if (!depsReady(ctx, s) || !s.resources.isEmpty()) {
                    fetchDeps(ctx, s);
                    any = true;
                }
            }
            if (any) {
                changed();
                Runnable r = onDepsReady;
                if (r != null) r.run();
            }
        }).start();
    }

    /** The program that runs {@code s} in the page: the GM_* API, its @require libraries, then the script. */
    static String program(Context ctx, Script s, int index) {
        StringBuilder libs = new StringBuilder();
        for (String u : s.requires) {
            File f = cached(ctx, u);
            try {
                libs.append(new String(Files.readAllBytes(f.toPath()), StandardCharsets.UTF_8)).append("\n;\n");
            } catch (Exception e) {
                libs.append("console.warn('User script ").append(s.name.replace("'", "").replace("\\", ""))
                        .append(": library not downloaded yet: ").append(u.replace("'", "").replace("\\", "")).append("');\n");
            }
        }
        String info;
        try {
            org.json.JSONArray res = new org.json.JSONArray();
            for (String[] r : s.resources) res.put(new org.json.JSONObject().put("name", r[0]).put("url", r[1]));
            info = new org.json.JSONObject()
                    .put("script", new org.json.JSONObject().put("name", s.name).put("version", s.version).put("description", s.description)
                            .put("namespace", s.namespace).put("resources", res).put("runAt", s.runAt))
                    .put("scriptHandler", "Download Craft").put("version", "1.0").put("scriptMetaStr", "").toString();
        } catch (Exception e) {
            info = "{\"script\":{\"name\":\"\"},\"scriptHandler\":\"Download Craft\"}";
        }
        String quotedName = org.json.JSONObject.quote(s.name);
        return "(function(){if(window.__dcUserScript" + index + ")return;window.__dcUserScript" + index + "=1;"
                + "var T=" + org.json.JSONObject.quote(TOKEN) + ",SN=" + org.json.JSONObject.quote(s.id()) + ",INFO=" + info + ","
                + "B=(typeof __dcB!=='undefined'&&__dcB)||window.DCGM;\n"
                + api(ctx) + "\n"
                + "try{\n" + libs + s.source + "\n}catch(e){console.error('User script '+" + quotedName + "+': '+e);"
                + "try{window.DCScriptErrors&&DCScriptErrors.error(" + quotedName + ",String(e&&e.stack||e),location.href);}catch(_){}}"
                + "})();";
    }

    /** May the script fetch {@code host}? Its @connect list when it has one (plus the page's own site). */
    static boolean mayConnect(Script s, String host, String pageHost) {
        if (s.connects.isEmpty() || host == null) return true;
        String h = host.toLowerCase(Locale.ROOT);
        if (pageHost != null && h.equals(pageHost.toLowerCase(Locale.ROOT))) return true;
        for (String c : s.connects) {
            if (c.equals("*") || c.equals(h) || h.endsWith("." + c)) return true;
            if (c.equals("self") && pageHost != null && h.equals(pageHost)) return true;
            if (c.equals("localhost") && (h.equals("localhost") || h.equals("127.0.0.1"))) return true;
        }
        return false;
    }

    static Script byId(Context ctx, String id) {
        for (Script s : all(ctx)) if (s.id().equals(id)) return s;
        return null;
    }

    /** Is version {@code a} newer than {@code b} (dotted numbers)? */
    static boolean newer(String a, String b) {
        String[] x = a.trim().split("[.\\-]"), y = b.trim().split("[.\\-]");
        for (int i = 0; i < Math.max(x.length, y.length); i++) {
            long p = i < x.length ? num(x[i]) : 0, q = i < y.length ? num(y[i]) : 0;
            if (p != q) return p > q;
        }
        return false;
    }

    private static long num(String s) {
        String d = s.replaceAll("[^0-9].*$", "");
        try {
            return d.isEmpty() ? 0 : Long.parseLong(d.length() > 15 ? d.substring(0, 15) : d);
        } catch (Exception e) {
            return 0;
        }
    }
}
