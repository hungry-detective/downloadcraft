package com.downloadcraft.app;

import android.app.Activity;
import android.app.Dialog;
import android.content.Intent;
import android.graphics.Bitmap;
import android.graphics.BitmapFactory;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.text.TextUtils;
import android.view.Gravity;
import android.view.View;
import android.view.Window;
import android.widget.ImageView;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.Toast;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.InputStream;
import java.net.HttpURLConnection;
import java.net.URL;

/**
 * A link shared with Download Craft from another app: a sheet over that app
 * with the video's qualities or the file's size. A tap downloads, the sheet
 * goes and the other app is there again. The download runs in our process
 * (TransferService keeps it), whose window need not have been open.
 */
public class ShareActivity extends Activity {
    private static final int REQ_FIRST = 4301;
    private SharedLink link;
    private SheetParts p;
    private Dialog dialog;
    private ImageView picture;
    private TextView title, state;
    private ProgressBar busy;
    private LinearLayout choices;
    private String question = "", thumb = "";
    private boolean leaving;

    @Override
    protected void onCreate(Bundle saved) {
        super.onCreate(saved);
        Intent i = getIntent();
        link = SharedLink.of(i);
        if (link == null || "1".equals(Platform.prefs(this).getString("share_full_app", ""))) {
            openInApp(i);
            return;
        }
        p = new SheetParts(this, "1".equals(Platform.prefs(this).getString("light", "")));
        sheet();
        if (!Platform.running && Platform.wantsPermissions(this).length > 0) {
            requestPermissions(Platform.wantsPermissions(this), REQ_FIRST);
        } else {
            read();
        }
    }

    @Override
    public void onRequestPermissionsResult(int req, String[] what, int[] got) {
        if (req == REQ_FIRST && question.isEmpty()) read();
    }

    /** A file, a torrent, several links, or the user wants the whole app. */
    private void openInApp(Intent i) {
        leaving = true;
        // Copied in here: the right to read a shared file ends with this screen.
        new Thread(() -> {
            if (link != null) Platform.incoming.add(link.forTheApp());
            else Platform.take(getApplicationContext(), i);
            runOnUiThread(() -> {
                SharedLink.openApp(this);
                finish();
            });
        }).start();
    }

    private void sheet() {
        dialog = new Dialog(this);
        dialog.requestWindowFeature(Window.FEATURE_NO_TITLE);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(p.dp(16), p.dp(10), p.dp(16), p.dp(18));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(p.sheet);
        int r = p.dp(26);
        bg.setCornerRadii(new float[]{r, r, r, r, 0, 0, 0, 0});
        box.setBackground(bg);
        View handle = new View(this);
        handle.setBackground(p.round(p.line, 3));
        LinearLayout.LayoutParams hl = new LinearLayout.LayoutParams(p.dp(40), p.dp(5));
        hl.gravity = Gravity.CENTER_HORIZONTAL;
        hl.setMargins(0, 0, 0, p.dp(14));
        box.addView(handle, hl);

        LinearLayout top = new LinearLayout(this);
        top.setGravity(Gravity.CENTER_VERTICAL);
        picture = new ImageView(this);
        picture.setBackground(p.round(p.card, 12));
        picture.setClipToOutline(true);
        picture.setImageResource(R.drawable.ic_download_bold);
        picture.setColorFilter(SheetParts.ACCENT);
        int in = p.dp(14);
        picture.setPadding(in, in, in, in);
        top.addView(picture, new LinearLayout.LayoutParams(p.dp(54), p.dp(54)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(p.dp(12), 0, 0, 0);
        String host = String.valueOf(Uri.parse(link.url).getHost());
        title = p.text(!link.title.isEmpty() ? link.title : !link.name.isEmpty() ? link.name : host, 16, p.fg);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        title.setMaxLines(2);
        title.setEllipsize(TextUtils.TruncateAt.END);
        words.addView(title);
        LinearLayout now = new LinearLayout(this);
        now.setGravity(Gravity.CENTER_VERTICAL);
        now.setPadding(0, p.dp(4), 0, 0);
        busy = new ProgressBar(this);
        busy.setIndeterminateTintList(android.content.res.ColorStateList.valueOf(SheetParts.ACCENT));
        LinearLayout.LayoutParams bl = new LinearLayout.LayoutParams(p.dp(16), p.dp(16));
        bl.setMargins(0, 0, p.dp(8), 0);
        now.addView(busy, bl);
        state = p.text("Reading the link…", 13, p.dim);
        state.setMaxLines(2);
        state.setEllipsize(TextUtils.TruncateAt.MIDDLE);
        now.addView(state);
        words.addView(now);
        top.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        box.addView(top);

        choices = new LinearLayout(this);
        choices.setOrientation(LinearLayout.VERTICAL);
        choices.setPadding(0, p.dp(12), 0, 0);
        box.addView(choices);

        dialog.setOnDismissListener(d -> {
            leaving = true;
            finish();
            overridePendingTransition(0, 0);
        });
        new DragSheet(this, dialog, box).show();
    }

    /** The app is started when it does not run, and asked what the link is. */
    private void read() {
        Platform.begin(this);
        question = "share" + System.nanoTime();
        Platform.factsWaiting.put(question, this::answered);
        Platform.incoming.add(link.question(question));
        choices.postDelayed(() -> {
            // No answer: it can still be downloaded, or opened in the app.
            if (Platform.factsWaiting.remove(question) != null && !leaving) answered("{\"q\":[{\"key\":\"\",\"label\":\"Download\",\"size\":\"\"}],\"about\":\"The site did not answer in time\"}");
        }, 45000);
    }

    private void answered(String json) {
        if (leaving || !dialog.isShowing()) return;
        busy.setVisibility(View.GONE);
        choices.removeAllViews();
        try {
            JSONObject o = new JSONObject(json);
            if (o.optBoolean("app")) {
                Platform.incoming.add(link.forTheApp());
                SharedLink.openApp(this);
                dialog.dismiss();
                return;
            }
            JSONArray q = o.getJSONArray("q");
            boolean video = o.optBoolean("video");
            String name = !link.name.isEmpty() ? link.name : SharedLink.fileName(o.optString("name"));
            String said = o.optString("title").trim();
            if (link.title.isEmpty() && link.name.isEmpty()) {
                if (!said.isEmpty()) title.setText(said);
                else if (!name.isEmpty()) title.setText(name);
            }
            thumb = o.optString("thumb");
            showPicture(thumb);
            if (q.length() == 0) {
                state.setText(o.optString("about").isEmpty() ? "Nothing to download was found." : o.optString("about"));
                LinearLayout row = new LinearLayout(this);
                row.addView(p.quality("Open in the browser", "", true, v -> {
                    startActivity(new Intent(this, BrowserActivity.class).setData(Uri.parse(link.url)).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
                    dialog.dismiss();
                }));
                row.addView(p.quality("Save the page", "", false, v -> download(name, "")));
                choices.addView(row);
                return;
            }
            String about = o.optString("about");
            if (about.isEmpty()) about = video ? "Tap a quality to download" : String.valueOf(Uri.parse(link.url).getHost());
            if (!link.folder.isEmpty()) about += " · to " + link.folder.substring(link.folder.lastIndexOf('/') + 1);
            state.setText(about);
            String[] sound = {""};
            p.soundRow(choices, o.optJSONArray("s"), sound);
            LinearLayout row = null;
            for (int i = 0; i < q.length(); i++) {
                JSONObject one = q.getJSONObject(i);
                if (i % 2 == 0) {
                    row = new LinearLayout(this);
                    choices.addView(row, new LinearLayout.LayoutParams(-1, -2));
                }
                String key = one.optString("key");
                row.addView(p.quality(one.optString("label"), one.optString("size"), i == 0, v -> {
                    String file = name;
                    if (video) {
                        String ext = key.equals("mp3") || key.equals("m4a") || key.equals("aac") ? key : o.optBoolean("photo") ? "jpg" : "mp4";
                        String base = !link.name.isEmpty() ? link.name.replaceAll("\\.[A-Za-z0-9]{2,4}$", "") : SharedLink.fileName(!said.isEmpty() ? said : link.title);
                        if (base.length() > 120) base = base.substring(0, 120).trim();
                        file = base.isEmpty() ? "" : base + "." + ext;
                    } else if (file.isEmpty() && !link.title.isEmpty()) {
                        file = SharedLink.fileName(link.title) + (o.optString("about").startsWith("Video") ? ".mp4" : "");
                    }
                    download(file, (key + sound[0]).trim());
                }));
            }
            if (q.length() % 2 == 1 && q.length() > 1 && row != null) {
                // An odd last one keeps its half of the row.
                LinearLayout.LayoutParams half = new LinearLayout.LayoutParams(0, 1, 1);
                half.setMargins(p.dp(4), 0, p.dp(4), 0);
                row.addView(new View(this), half);
            }
            under(o.optBoolean("subs"), video && !o.optBoolean("photo") && !o.optBoolean("still"));
        } catch (Exception e) {
            state.setText("The link could not be read.");
        }
    }

    /** Below the qualities: subtitles beside the video, and the way into the app. */
    private void under(boolean subsOn, boolean video) {
        LinearLayout row = new LinearLayout(this);
        row.setPadding(0, p.dp(10), 0, 0);
        if (video) {
            boolean[] on = {subsOn};
            TextView subs = p.pill(on[0] ? "Subtitles: on" : "Subtitles: off", on[0]);
            subs.setOnClickListener(v -> {
                on[0] = !on[0];
                subs.setText(on[0] ? "Subtitles: on" : "Subtitles: off");
                p.pill(subs, on[0]);
                Platform.incoming.add("cmd\t" + (on[0] ? "subtitles" : "nosubtitles"));
            });
            pill(row, subs);
        }
        TextView more = p.pill("More options", false);
        more.setOnClickListener(v -> {
            Platform.incoming.add(link.forTheApp());
            SharedLink.openApp(this);
            dialog.dismiss();
        });
        pill(row, more);
        choices.addView(row);
    }

    private void pill(LinearLayout row, TextView c) {
        LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(0, p.dp(40), 1);
        l.setMargins(p.dp(4), 0, p.dp(4), 0);
        row.addView(c, l);
    }

    private void download(String file, String quality) {
        Platform.incoming.add(link.download(file, thumb, quality));
        // From this screen Android lets the service start; Rust tells it the rest.
        TransferService.update(this, new String[]{"1", "Starting…", file, "-1"});
        Toast.makeText(this, "Downloading" + (file.isEmpty() ? "" : ": " + file), Toast.LENGTH_SHORT).show();
        dialog.dismiss();
    }

    private void showPicture(String address) {
        if (address.isEmpty()) return;
        new Thread(() -> {
            try {
                HttpURLConnection c = (HttpURLConnection) new URL(address).openConnection();
                c.setConnectTimeout(10000);
                c.setReadTimeout(15000);
                try (InputStream in = c.getInputStream()) {
                    Bitmap b = BitmapFactory.decodeStream(in);
                    runOnUiThread(() -> {
                        if (b == null || leaving) return;
                        picture.setPadding(0, 0, 0, 0);
                        picture.clearColorFilter();
                        picture.setScaleType(ImageView.ScaleType.CENTER_CROP);
                        picture.setLayoutParams(new LinearLayout.LayoutParams(p.dp(112), p.dp(64)));
                        picture.setImageBitmap(b);
                    });
                }
            } catch (Exception ignored) {
            }
        }).start();
    }

    @Override
    protected void onDestroy() {
        leaving = true;
        Platform.factsWaiting.remove(question);
        if (dialog != null) {
            dialog.setOnDismissListener(null);
            dialog.dismiss();
        }
        super.onDestroy();
    }
}
