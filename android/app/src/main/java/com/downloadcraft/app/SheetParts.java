package com.downloadcraft.app;

import android.app.Activity;
import android.graphics.Color;
import android.graphics.drawable.GradientDrawable;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.View;
import android.widget.LinearLayout;
import android.widget.TextView;

import java.util.ArrayList;
import java.util.List;

/** What the browser's video sheet and the share sheet are both made of. */
final class SheetParts {
    static final int ACCENT = Color.rgb(0x3B, 0x82, 0xF6);
    private final Activity a;
    final int sheet, card, line, fg, dim;

    /** {@code light}: the app's look, which need not be the phone's. */
    SheetParts(Activity a, boolean light) {
        this.a = a;
        sheet = light ? Color.WHITE : Color.rgb(0x1C, 0x1F, 0x26);
        card = light ? Color.rgb(0xEE, 0xF1, 0xF6) : Color.rgb(0x2A, 0x2E, 0x37);
        line = light ? Color.rgb(0xD5, 0xDA, 0xE3) : Color.rgb(0x44, 0x49, 0x55);
        fg = light ? Color.rgb(0x16, 0x1A, 0x22) : Color.rgb(0xEC, 0xEE, 0xF2);
        dim = light ? Color.rgb(0x5B, 0x64, 0x73) : Color.rgb(0x9A, 0xA1, 0xAD);
    }

    int dp(float v) {
        return Math.round(v * a.getResources().getDisplayMetrics().density);
    }

    GradientDrawable round(int color, float radiusDp) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radiusDp));
        return d;
    }

    TextView text(String s, float size, int color) {
        TextView t = new TextView(a);
        t.setText(s);
        t.setTextColor(color);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, size);
        return t;
    }

    /** A quality: its name over its size. */
    View quality(String label, String size, boolean primary, View.OnClickListener click) {
        LinearLayout b = new LinearLayout(a);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setGravity(Gravity.CENTER);
        b.setBackground(round(primary ? ACCENT : card, 14));
        TextView t = text(label, 15, primary ? Color.WHITE : fg);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        b.addView(t);
        if (!size.isEmpty()) {
            TextView s = text(size, 12, primary ? 0xFFDCE7FF : dim);
            s.setGravity(Gravity.CENTER);
            b.addView(s);
        }
        b.setOnClickListener(click);
        LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(0, dp(52), 1);
        l.setMargins(dp(4), dp(4), dp(4), dp(4));
        b.setLayoutParams(l);
        return b;
    }

    /** A pill in one of two states. */
    void pill(TextView c, boolean on) {
        c.setTextColor(on ? Color.WHITE : fg);
        c.setBackground(round(on ? ACCENT : card, 18));
    }

    TextView pill(String label, boolean on) {
        TextView c = text(label, 14, fg);
        c.setSingleLine(true);
        c.setGravity(Gravity.CENTER);
        c.setPadding(dp(14), 0, dp(14), 0);
        pill(c, on);
        return c;
    }

    /** The languages a video's sound comes in, when there are several: a row
     *  of choices, the original first; {@code picked[0]} is what the chosen
     *  one adds to the quality. */
    void soundRow(LinearLayout into, org.json.JSONArray tracks, String[] picked) throws org.json.JSONException {
        if (tracks == null || tracks.length() < 2) return;
        TextView head = text("Sound language", 13, dim);
        head.setPadding(dp(4), 0, 0, dp(2));
        into.addView(head);
        LinearLayout row = new LinearLayout(a);
        List<TextView> all = new ArrayList<>();
        for (int i = 0; i < tracks.length(); i++) {
            String key = tracks.getJSONObject(i).optString("key");
            TextView c = pill(tracks.getJSONObject(i).optString("label"), i == 0);
            c.setOnClickListener(v -> {
                picked[0] = key;
                for (TextView one : all) pill(one, one == v);
            });
            all.add(c);
            LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(-2, dp(38));
            l.setMargins(dp(4), dp(4), dp(4), dp(8));
            row.addView(c, l);
        }
        android.widget.HorizontalScrollView slide = new android.widget.HorizontalScrollView(a);
        slide.setHorizontalScrollBarEnabled(false);
        slide.addView(row);
        into.addView(slide);
    }
}
