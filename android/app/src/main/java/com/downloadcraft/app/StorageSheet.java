package com.downloadcraft.app;

import android.app.Activity;
import android.app.Dialog;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.graphics.drawable.RippleDrawable;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.view.ViewGroup;
import android.view.Window;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.io.File;

/** "Save downloads to": the phone's storage, its memory cards, or a folder, as cards with their free space. */
final class StorageSheet {
    interface Picked {
        void at(int which);
    }

    private static final int ACCENT = Color.rgb(0x3B, 0x82, 0xF6);
    private final Activity a;
    private final Dialog dialog;
    private final LinearLayout box;
    private final Picked picked;
    private final int sheet, card, line, fg, dim, icon;
    private int rows;

    /** {@code light}: the app's look, which need not be the phone's. */
    StorageSheet(Activity a, String title, boolean light, Picked picked) {
        this.a = a;
        this.picked = picked;
        sheet = light ? Color.WHITE : Color.rgb(0x1C, 0x1F, 0x26);
        card = light ? Color.rgb(0xF3, 0xF5, 0xF9) : Color.rgb(0x2A, 0x2E, 0x37);
        line = light ? Color.rgb(0xD5, 0xDA, 0xE3) : Color.rgb(0x44, 0x49, 0x55);
        fg = light ? Color.rgb(0x16, 0x1A, 0x22) : Color.rgb(0xEC, 0xEE, 0xF2);
        dim = light ? Color.rgb(0x5B, 0x64, 0x73) : Color.rgb(0x9A, 0xA1, 0xAD);
        icon = light ? ACCENT : Color.rgb(0x8F, 0xBC, 0xFF);
        dialog = new Dialog(a);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        box = new LinearLayout(a);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(16), dp(10), dp(16), dp(18));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(sheet);
        bg.setCornerRadii(new float[]{dp(26), dp(26), dp(26), dp(26), 0, 0, 0, 0});
        box.setBackground(bg);
        View handle = new View(a);
        handle.setBackground(round(line, 3));
        LinearLayout.LayoutParams hl = new LinearLayout.LayoutParams(dp(40), dp(5));
        hl.gravity = Gravity.CENTER_HORIZONTAL;
        hl.setMargins(0, 0, 0, dp(12));
        box.addView(handle, hl);
        TextView t = text(title, 20, fg);
        t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        t.setPadding(dp(4), 0, 0, dp(12));
        box.addView(t);
    }

    /** A storage, with how full it is and what is free. */
    void storage(int res, String name, File dir, boolean inUse) {
        long whole = dir.getTotalSpace(), free = dir.getUsableSpace();
        String size = whole <= 0 ? "" : android.text.format.Formatter.formatShortFileSize(a, free) + " free of " + android.text.format.Formatter.formatShortFileSize(a, whole);
        row(res, name, size, inUse, whole <= 0 ? -1 : 1f - (float) free / whole);
    }

    /** A folder of the user's own; {@code now} is its name when it is the one in use. */
    void folder(String now) {
        boolean inUse = !now.isEmpty();
        row(R.drawable.ic_b_folder, "Choose a folder", inUse ? "Now: " + now : "On the phone, a card or a USB drive", inUse, -1);
    }

    private void row(int res, String name, String sub, boolean inUse, float full) {
        int which = rows++;
        LinearLayout r = new LinearLayout(a);
        r.setGravity(Gravity.CENTER_VERTICAL);
        r.setPadding(dp(14), dp(13), dp(14), dp(13));
        GradientDrawable bg = round(card, 18);
        if (inUse) bg.setStroke(dp(2), ACCENT);
        r.setBackground(new RippleDrawable(android.content.res.ColorStateList.valueOf(0x333B82F6), bg, null));

        ImageView i = new ImageView(a);
        i.setImageResource(res);
        i.setColorFilter(icon);
        i.setBackground(round((ACCENT & 0xFFFFFF) | 0x33000000, 14));
        i.setPadding(dp(11), dp(11), dp(11), dp(11));
        r.addView(i, new LinearLayout.LayoutParams(dp(46), dp(46)));

        LinearLayout words = new LinearLayout(a);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(14), 0, dp(10), 0);
        TextView n = text(name, 16.5f, fg);
        n.setSingleLine(true);
        n.setEllipsize(TextUtils.TruncateAt.END);
        words.addView(n);
        if (full >= 0) {
            LinearLayout bar = new LinearLayout(a);
            bar.setBackground(round(line, 3));
            float used = Math.max(0.02f, Math.min(1, full));
            View in = new View(a);
            // Nearly full: a warning colour.
            in.setBackground(round(full > 0.93f ? Color.rgb(0xF5, 0x9E, 0x0B) : ACCENT, 3));
            bar.addView(in, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, used));
            bar.addView(new View(a), new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1 - used));
            LinearLayout.LayoutParams bl = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(5));
            bl.setMargins(0, dp(7), 0, dp(5));
            words.addView(bar, bl);
        }
        if (!sub.isEmpty()) {
            TextView s = text(sub, 13, dim);
            s.setMaxLines(2);
            s.setEllipsize(TextUtils.TruncateAt.MIDDLE);
            words.addView(s);
        }
        r.addView(words, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));

        ImageView end = new ImageView(a);
        end.setImageResource(inUse ? R.drawable.ic_b_check : R.drawable.ic_b_forward);
        end.setColorFilter(inUse ? icon : dim);
        r.addView(end, new LinearLayout.LayoutParams(dp(20), dp(20)));

        r.setContentDescription(name + (sub.isEmpty() ? "" : ", " + sub) + (inUse ? ", in use" : ""));
        r.setOnClickListener(v -> {
            picked.at(which);
            dialog.dismiss();
        });
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(0, 0, 0, dp(10));
        box.addView(r, lp);
    }

    void show(Runnable closed) {
        dialog.setOnDismissListener(d -> closed.run());
        new DragSheet(a, dialog, box).show();
    }

    private TextView text(String s, float size, int color) {
        TextView t = new TextView(a);
        t.setText(s);
        t.setTextColor(color);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, size);
        return t;
    }

    private GradientDrawable round(int color, int r) {
        GradientDrawable g = new GradientDrawable();
        g.setColor(color);
        g.setCornerRadius(dp(r));
        return g;
    }

    private int dp(int v) {
        return Math.round(v * a.getResources().getDisplayMetrics().density);
    }
}
