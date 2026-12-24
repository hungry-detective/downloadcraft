package com.downloadcraft.app;

import android.content.ContentResolver;
import android.content.Context;
import android.content.SharedPreferences;
import android.database.Cursor;
import android.net.Uri;
import android.provider.DocumentsContract;
import android.provider.DocumentsContract.Document;

import java.io.File;
import java.io.FileInputStream;
import java.io.InputStream;
import java.io.OutputStream;
import java.util.Map;

/**
 * Folders Android opens only through its document interface (anywhere on a
 * memory card or USB drive). The user picked each one; it is known here by
 * its ordinary path, and a finished file is copied into it.
 */
final class Trees {
    static final String STORAGE = "com.android.externalstorage.documents";
    private static final String KEY = "tree|";

    private static SharedPreferences store(Context ctx) {
        return ctx.getSharedPreferences("trees", Context.MODE_PRIVATE);
    }

    static void remember(Context ctx, String path, Uri tree) {
        store(ctx).edit().putString(KEY + path, tree.toString()).apply();
    }

    /** The picked folder that holds {@code path}: {its path, its tree}; null when none does. */
    private static String[] over(Context ctx, String path) {
        String[] best = null;
        for (Map.Entry<String, ?> e : store(ctx).getAll().entrySet()) {
            if (!e.getKey().startsWith(KEY)) continue;
            String dir = e.getKey().substring(KEY.length());
            boolean in = path.equals(dir) || path.startsWith(dir + "/");
            if (in && (best == null || dir.length() > best[0].length())) best = new String[]{dir, String.valueOf(e.getValue())};
        }
        return best;
    }

    static boolean holds(Context ctx, String path) {
        return over(ctx, path) != null;
    }

    /** The document at {@code path}, or null when there is none (or the drive is out). */
    static Uri find(Context ctx, String path) {
        String[] t = over(ctx, path);
        if (t == null) return null;
        Uri tree = Uri.parse(t[1]);
        String id = DocumentsContract.getTreeDocumentId(tree) + (path.length() > t[0].length() ? slash(DocumentsContract.getTreeDocumentId(tree)) + path.substring(t[0].length() + 1) : "");
        Uri doc = DocumentsContract.buildDocumentUriUsingTree(tree, id);
        try (Cursor c = ctx.getContentResolver().query(doc, new String[]{Document.COLUMN_DOCUMENT_ID}, null, null, null)) {
            return c != null && c.moveToFirst() ? doc : null;
        } catch (Exception e) {
            return null;
        }
    }

    /** "1234-5678:" takes a name right behind it, "1234-5678:Movies" a slash first. */
    private static String slash(String id) {
        return id.endsWith(":") ? "" : "/";
    }

    private static Uri folder(Context ctx, String path) throws Exception {
        Uri there = find(ctx, path);
        if (there != null) return there;
        String[] t = over(ctx, path);
        if (t == null) throw new Exception("this folder is not open to the app any more: pick it again");
        if (path.equals(t[0])) throw new Exception("the card or USB drive is not in the phone");
        int cut = path.lastIndexOf('/');
        Uri made = DocumentsContract.createDocument(ctx.getContentResolver(), folder(ctx, path.substring(0, cut)), Document.MIME_TYPE_DIR, path.substring(cut + 1));
        if (made == null) throw new Exception("the folder could not be made there");
        return made;
    }

    /** Copies {@code from} into the folder {@code dir}; the name it got there, or "error: ...". */
    static String put(Context ctx, String from, String dir) {
        ContentResolver cr = ctx.getContentResolver();
        File src = new File(from);
        Uri made = null;
        try {
            Uri folder = folder(ctx, dir);
            String name = src.getName();
            int dot = name.lastIndexOf('.');
            for (int n = 1; find(ctx, dir + "/" + name) != null; n++) {
                name = dot > 0 ? src.getName().substring(0, dot) + " (" + n + ")" + src.getName().substring(dot) : src.getName() + " (" + n + ")";
            }
            // A type Android does not know: it adds no second extension then.
            made = DocumentsContract.createDocument(cr, folder, "application/octet-stream", name);
            if (made == null) return "error: the file could not be made there";
            long total = 0;
            try (InputStream in = new FileInputStream(src); OutputStream out = cr.openOutputStream(made, "w")) {
                byte[] buf = new byte[1 << 20];
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                    total += n;
                }
            }
            String got = name;
            long size = -1;
            try (Cursor c = cr.query(made, new String[]{Document.COLUMN_DISPLAY_NAME, Document.COLUMN_SIZE}, null, null, null)) {
                if (c != null && c.moveToFirst()) {
                    got = c.getString(0);
                    size = c.getLong(1);
                }
            }
            if (total != src.length() || size != total) throw new Exception("the copy is not whole");
            return got;
        } catch (Exception e) {
            if (made != null) {
                try { DocumentsContract.deleteDocument(cr, made); } catch (Exception ignored) { }
            }
            String why = e.getMessage() == null ? e.toString() : e.getMessage();
            return "error: " + (why.contains("ENOSPC") ? "there is not enough space on it" : why);
        }
    }

    static boolean delete(Context ctx, String path) {
        Uri doc = find(ctx, path);
        if (doc == null || path.equals(over(ctx, path)[0])) return false;
        try {
            return DocumentsContract.deleteDocument(ctx.getContentResolver(), doc);
        } catch (Exception e) {
            return false;
        }
    }
}
