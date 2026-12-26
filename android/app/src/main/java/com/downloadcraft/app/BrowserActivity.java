package com.downloadcraft.app;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.graphics.Bitmap;
import android.graphics.Color;
import android.graphics.Typeface;
import android.graphics.drawable.GradientDrawable;
import android.net.Uri;
import android.os.Bundle;
import android.text.TextUtils;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.Menu;
import android.view.MenuItem;
import android.view.View;
import android.view.ViewGroup;
import android.view.WindowManager;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.webkit.CookieManager;
import android.webkit.URLUtil;
import android.webkit.ValueCallback;
import android.webkit.WebChromeClient;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.PopupMenu;
import android.widget.ProgressBar;
import android.widget.TextView;
import android.widget.Toast;

import java.io.ByteArrayInputStream;
import java.io.File;
import java.util.ArrayList;
import java.util.Collections;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.concurrent.atomic.AtomicInteger;

/**
 * Download Craft's own browser: Android's WebView with an address bar, a
 * bottom bar, ad and tracker blocking, and a "Video found" chip. Every
 * download a page starts (and every video or stream it plays) goes to the
 * app's engine with the page's cookies, user agent and address as Referer
 * (Platform.incoming, read by Rust).
 */
public class BrowserActivity extends Activity {
    private static final int BG = Color.rgb(0x16, 0x18, 0x1D);
    private static final int BAR = Color.rgb(0x1F, 0x23, 0x2B);
    private static final int FG = Color.rgb(0xEC, 0xEE, 0xF2);
    private static final int DIM = Color.rgb(0x9A, 0xA1, 0xAD);
    private static final int ACCENT = Color.rgb(0x3B, 0x82, 0xF6);
    private static final int REQ_UPLOAD = 4201;
    private static final String HOME = "https://www.google.com/";

    private volatile WebView web;
    private EditText address;
    private ProgressBar progress;
    private TextView videoChip, shield;
    private FrameLayout content;
    private View fullView;
    private WebChromeClient.CustomViewCallback fullCallback;
    private ValueCallback<Uri[]> uploadCallback;
    private SharedPreferences prefs;

    /** Media the page loaded: address -> how to call it. */
    private final Map<String, String> media = Collections.synchronizedMap(new LinkedHashMap<>());
    /** The Referer each media request went out with (an embedded player's own site). */
    private final Map<String, String> referers = Collections.synchronizedMap(new LinkedHashMap<>());
    private final AtomicInteger blocked = new AtomicInteger();
    private volatile String pageUrl = "";

    private int dp(float v) {
        return (int) TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_DIP, v, getResources().getDisplayMetrics());
    }

    private GradientDrawable round(int color, float radiusDp) {
        GradientDrawable d = new GradientDrawable();
        d.setColor(color);
        d.setCornerRadius(dp(radiusDp));
        return d;
    }

    private TextView barButton(String glyph, String label, View.OnClickListener click) {
        TextView b = new TextView(this);
        b.setText(glyph);
        b.setTextColor(FG);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 22);
        b.setGravity(Gravity.CENTER);
        b.setContentDescription(label);
        b.setOnClickListener(click);
        b.setBackgroundResource(android.R.drawable.list_selector_background);
        b.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1));
        return b;
    }

    @SuppressLint("SetJavaScriptEnabled")
    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        prefs = getSharedPreferences("browser", MODE_PRIVATE);
        FilterLists.start(this);
        UserScripts.onDepsReady = () -> runOnUiThread(() -> {
            registerScriptsEverywhere();
            if (web != null) web.reload();
        });
        UserScripts.fetchAllDeps(this);
        checkScriptUpdates(false);
        if ((getApplicationInfo().flags & android.content.pm.ApplicationInfo.FLAG_DEBUGGABLE) != 0) WebView.setWebContentsDebuggingEnabled(true);
        getWindow().setStatusBarColor(BAR);
        getWindow().setNavigationBarColor(BAR);
        getWindow().setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(BG);

        // ---- tabs strip ----
        LinearLayout strip = new LinearLayout(this);
        strip.setBackgroundColor(BAR);
        strip.setGravity(Gravity.CENTER_VERTICAL);
        strip.setPadding(dp(8), dp(6), dp(4), 0);
        android.widget.HorizontalScrollView tabScroll = new android.widget.HorizontalScrollView(this);
        tabScroll.setHorizontalScrollBarEnabled(false);
        tabRow = new LinearLayout(this);
        tabRow.setGravity(Gravity.CENTER_VERTICAL);
        tabScroll.addView(tabRow);
        strip.addView(tabScroll, new LinearLayout.LayoutParams(0, dp(44), 1));
        android.widget.ImageView plus = icon(R.drawable.ic_b_add, FG, 24);
        plus.setContentDescription("New tab");
        plus.setOnClickListener(v -> newTab(prefs.getString("home", HOME), true));
        strip.addView(plus, new LinearLayout.LayoutParams(dp(48), dp(44)));
        root.addView(strip);

        // ---- address and the shield ----
        LinearLayout top = new LinearLayout(this);
        top.setBackgroundColor(BAR);
        top.setGravity(Gravity.CENTER_VERTICAL);
        top.setPadding(dp(10), dp(6), dp(10), dp(8));
        LinearLayout pillBox = new LinearLayout(this);
        pillBox.setGravity(Gravity.CENTER_VERTICAL);
        pillBox.setBackground(round(BG, 24));
        shieldIcon = icon(R.drawable.ic_b_shield, FG, 22);
        shield = badge();
        FrameLayout shieldBtn = badged(shieldIcon, shield);
        shieldBtn.setContentDescription("Ad blocker");
        shieldBtn.setOnClickListener(v -> shieldMenu());
        pillBox.addView(shieldBtn, new LinearLayout.LayoutParams(dp(52), dp(48)));
        address = new EditText(this);
        address.setSingleLine(true);
        address.setTextColor(FG);
        address.setHintTextColor(DIM);
        address.setHint("Search or type a web address");
        address.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        address.setSelectAllOnFocus(true);
        address.setImeOptions(EditorInfo.IME_ACTION_GO);
        address.setInputType(android.text.InputType.TYPE_TEXT_VARIATION_URI);
        address.setBackground(null);
        address.setPadding(0, dp(8), dp(14), dp(8));
        address.setOnEditorActionListener((v, id, ev) -> {
            if (id == EditorInfo.IME_ACTION_GO || (ev != null && ev.getKeyCode() == KeyEvent.KEYCODE_ENTER)) {
                go(address.getText().toString());
                hideKeyboard();
                return true;
            }
            return false;
        });
        pillBox.addView(address, new LinearLayout.LayoutParams(0, dp(48), 1));
        // Scripts running on this page: their number on an icon, only while
        // there are any. A tap lists them.
        scriptsCount = badge();
        scriptsBtn = badged(icon(R.drawable.ic_b_extension, FG, 22), scriptsCount);
        scriptsBtn.setVisibility(View.GONE);
        scriptsBtn.setOnClickListener(v -> pageScriptsSheet());
        pillBox.addView(scriptsBtn, new LinearLayout.LayoutParams(dp(52), dp(48)));
        top.addView(pillBox, new LinearLayout.LayoutParams(0, dp(48), 1));
        root.addView(top);

        progress = new ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal);
        progress.setMax(100);
        progress.setProgressTintList(android.content.res.ColorStateList.valueOf(ACCENT));
        progress.setVisibility(View.INVISIBLE);
        root.addView(progress, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(3)));

        // ---- find in page (hidden until asked) ----
        findBar = new LinearLayout(this);
        findBar.setBackgroundColor(BAR);
        findBar.setGravity(Gravity.CENTER_VERTICAL);
        findBar.setPadding(dp(12), dp(4), dp(4), dp(4));
        findBar.setVisibility(View.GONE);
        EditText findText = new EditText(this);
        findText.setSingleLine(true);
        findText.setTextColor(FG);
        findText.setHintTextColor(DIM);
        findText.setHint("Find in page");
        findText.setBackground(round(BG, 18));
        findText.setPadding(dp(14), dp(6), dp(14), dp(6));
        findCount = new TextView(this);
        findCount.setTextColor(DIM);
        findCount.setPadding(dp(8), 0, dp(4), 0);
        findText.addTextChangedListener(new android.text.TextWatcher() {
            public void beforeTextChanged(CharSequence c, int a1, int b1, int c1) {}
            public void onTextChanged(CharSequence c, int a1, int b1, int c1) { web.findAllAsync(c.toString()); }
            public void afterTextChanged(android.text.Editable e) {}
        });
        findBar.addView(findText, new LinearLayout.LayoutParams(0, dp(42), 1));
        findBar.addView(findCount);
        android.widget.ImageView up = icon(R.drawable.ic_b_up, FG, 24);
        up.setOnClickListener(v -> web.findNext(false));
        findBar.addView(up, new LinearLayout.LayoutParams(dp(44), dp(44)));
        android.widget.ImageView down = icon(R.drawable.ic_b_down, FG, 24);
        down.setOnClickListener(v -> web.findNext(true));
        findBar.addView(down, new LinearLayout.LayoutParams(dp(44), dp(44)));
        android.widget.ImageView shut = icon(R.drawable.ic_b_close, FG, 22);
        shut.setOnClickListener(v -> {
            findBar.setVisibility(View.GONE);
            web.clearMatches();
            hideKeyboard();
        });
        findBar.addView(shut, new LinearLayout.LayoutParams(dp(44), dp(44)));
        findInput = findText;
        root.addView(findBar);

        // ---- the page, with the chip over it ----
        content = new FrameLayout(this);
        videoChip = new TextView(this);
        videoChip.setText("Video found");
        videoChip.setTextColor(Color.WHITE);
        videoChip.setTypeface(Typeface.create("sans-serif-medium", Typeface.BOLD));
        videoChip.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        videoChip.setGravity(Gravity.CENTER_VERTICAL);
        // A drawn bold arrow over a tray (the text arrow was thin).
        videoChip.setCompoundDrawablesRelativeWithIntrinsicBounds(R.drawable.ic_download_bold, 0, 0, 0);
        videoChip.setCompoundDrawablePadding(dp(10));
        videoChip.setPadding(dp(18), dp(14), dp(22), dp(14));
        GradientDrawable pillBg = new GradientDrawable(GradientDrawable.Orientation.TL_BR, new int[]{Color.rgb(0x4F, 0x8D, 0xFF), Color.rgb(0x25, 0x63, 0xEB)});
        pillBg.setCornerRadius(dp(28));
        videoChip.setBackground(pillBg);
        videoChip.setElevation(dp(10));
        videoChip.setVisibility(View.GONE);
        videoChip.setOnClickListener(v -> videoMenu());
        FrameLayout.LayoutParams chipAt = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT, Gravity.BOTTOM | Gravity.END);
        chipAt.setMargins(0, 0, dp(16), dp(16));
        content.addView(videoChip, chipAt);
        root.addView(content, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));

        // ---- bottom bar: big icons with labels, like other browsers ----
        LinearLayout bottom = new LinearLayout(this);
        bottom.setBackgroundColor(BAR);
        backBtn = barItem(R.drawable.ic_b_back, "Back", v -> { if (web.canGoBack()) web.goBack(); });
        bottom.addView(backBtn);
        fwdBtn = barItem(R.drawable.ic_b_forward, "Forward", v -> { if (web.canGoForward()) web.goForward(); });
        bottom.addView(fwdBtn);
        bottom.addView(barItem(R.drawable.ic_download_bold, "Downloads", v -> backToApp()));
        // Tabs: the count in a rounded box.
        LinearLayout tabsItem = new LinearLayout(this);
        tabsItem.setOrientation(LinearLayout.VERTICAL);
        tabsItem.setGravity(Gravity.CENTER);
        tabsItem.setBackgroundResource(android.R.drawable.list_selector_background);
        tabCount = new TextView(this);
        tabCount.setTextColor(FG);
        tabCount.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        tabCount.setTypeface(Typeface.DEFAULT_BOLD);
        tabCount.setGravity(Gravity.CENTER);
        GradientDrawable box = new GradientDrawable();
        box.setStroke(dp(2), FG);
        box.setCornerRadius(dp(5));
        tabCount.setBackground(box);
        LinearLayout.LayoutParams cl = new LinearLayout.LayoutParams(dp(24), dp(24));
        cl.setMargins(0, dp(1), 0, dp(1));
        tabsItem.addView(tabCount, cl);
        TextView tabsLabel = new TextView(this);
        tabsLabel.setText("Tabs");
        tabsLabel.setTextColor(DIM);
        tabsLabel.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        tabsLabel.setGravity(Gravity.CENTER);
        tabsLabel.setPadding(0, dp(3), 0, 0);
        tabsItem.addView(tabsLabel, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        tabsItem.setOnClickListener(v -> tabsDialog());
        bottom.addView(tabsItem, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1));
        bottom.addView(barItem(R.drawable.ic_b_more, "Menu", v -> menuSheet()));
        root.addView(bottom, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(64)));
        setContentView(root);

        updateShield();
        Uri start = getIntent().getData();
        restoreTabs();
        if (start != null) newTab(start.toString(), true);
        else if (tabs.isEmpty()) newTab(prefs.getString("last", prefs.getString("home", HOME)), true);
        takeScript(getIntent());
    }

    static volatile boolean visible;

    @Override
    protected void onResume() {
        super.onResume();
        visible = true;
    }

    /** A script dropped on the paired PC's window: its install sheet. */
    private void takeScript(Intent i) {
        java.io.File f = Platform.scriptFile(this);
        if (i == null || !i.getBooleanExtra("script", false) || !f.isFile()) return;
        i.removeExtra("script");
        try (java.io.FileInputStream in = new java.io.FileInputStream(f)) {
            java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0) out.write(buf, 0, n);
            String text = out.toString("UTF-8");
            getWindow().getDecorView().post(() -> confirmScript(text));
        } catch (Exception e) {
            Toast.makeText(this, "Couldn't read the script from your PC", Toast.LENGTH_LONG).show();
        }
        f.delete();
    }

    // ---- tabs ----

    private static final class Tab {
        WebView w;
        String title = "New tab";
        android.graphics.Bitmap thumb, icon;
    }

    /** A small picture of a tab's page (its top), for the tabs screen. */
    private void snap(Tab t) {
        WebView w = t.w;
        int ww = w.getWidth(), wh = w.getHeight();
        if (ww <= 0 || wh <= 0 || w.getVisibility() != View.VISIBLE) return;
        float k = 0.4f;
        int h = Math.min(wh, (int) (ww * 1.3f));
        try {
            android.graphics.Bitmap b = android.graphics.Bitmap.createBitmap((int) (ww * k), (int) (h * k), android.graphics.Bitmap.Config.RGB_565);
            android.graphics.Canvas c = new android.graphics.Canvas(b);
            c.scale(k, k);
            c.translate(-w.getScrollX(), -w.getScrollY());
            w.draw(c);
            t.thumb = b;
        } catch (Throwable ignored) {
        }
    }



    /** Scripts registered in every frame of each tab (androidx.webkit), and for which script set. */
    private final java.util.Map<WebView, androidx.webkit.ScriptHandler> frameScripts = new java.util.HashMap<>();
    private final java.util.Map<WebView, Integer> frameScriptsGen = new java.util.HashMap<>();

    private static boolean everyFrame() {
        return androidx.webkit.WebViewFeature.isFeatureSupported(androidx.webkit.WebViewFeature.DOCUMENT_START_SCRIPT);
    }

    /** (Re)registers the user scripts in every frame of {@code w}, when the scripts changed. */
    private void registerScripts(WebView w) {
        if (!everyFrame()) return;
        Integer had = frameScriptsGen.get(w);
        if (had != null && had == UserScripts.generation) return;
        androidx.webkit.ScriptHandler old = frameScripts.remove(w);
        if (old != null) old.remove();
        try {
            frameScripts.put(w, androidx.webkit.WebViewCompat.addDocumentStartJavaScript(w, UserScripts.everyFrame(this), java.util.Collections.singleton("*")));
        } catch (Exception ignored) {
        }
        frameScriptsGen.put(w, UserScripts.generation);
    }

    private void registerScriptsEverywhere() {
        for (Tab t : tabs) registerScripts(t.w);
    }

    private final List<Tab> tabs = new ArrayList<>();
    private LinearLayout tabRow, findBar;
    private EditText findInput;
    private TextView tabCount, findCount, scriptsCount;
    private FrameLayout scriptsBtn;
    private android.widget.ImageView shieldIcon;
    private View backBtn, fwdBtn;

    private android.widget.ImageView icon(int res, int tint, int sizeDp) {
        android.widget.ImageView i = new android.widget.ImageView(this);
        i.setImageResource(res);
        i.setColorFilter(tint);
        i.setScaleType(android.widget.ImageView.ScaleType.CENTER);
        int pad = Math.max(0, dp(24 - sizeDp) / 2);
        i.setPadding(pad, pad, pad, pad);
        i.setBackgroundResource(android.R.drawable.list_selector_background);
        return i;
    }

    /** A bottom-bar button: a 26 dp icon over its label. */
    private View barItem(int res, String label, View.OnClickListener click) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setGravity(Gravity.CENTER);
        b.setBackgroundResource(android.R.drawable.list_selector_background);
        android.widget.ImageView i = new android.widget.ImageView(this);
        i.setImageResource(res);
        i.setColorFilter(FG);
        b.addView(i, new LinearLayout.LayoutParams(dp(26), dp(26)));
        TextView t = new TextView(this);
        t.setText(label);
        t.setTextColor(DIM);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        t.setPadding(0, dp(3), 0, 0);
        b.addView(t, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        b.setContentDescription(label);
        b.setOnClickListener(click);
        b.setLayoutParams(new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.MATCH_PARENT, 1));
        return b;
    }

    private Tab tabOf(WebView w) {
        for (Tab t : tabs) if (t.w == w) return t;
        return null;
    }

    private void newTab(String url, boolean show) {
        Tab t = new Tab();
        t.w = new WebView(this);
        setUpWeb(t.w);
        t.w.setVisibility(View.GONE);
        content.addView(t.w, 0, new FrameLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT));
        tabs.add(t);
        if (show || web == null) showTab(tabs.size() - 1);
        if (url != null && !url.isEmpty()) {
            WebView keep = web;
            web = t.w;
            go(url);
            web = keep;
        }
        refreshTabs();
        if (!show) Toast.makeText(this, "Opened in a new tab", Toast.LENGTH_SHORT).show();
    }

    private void showTab(int i) {
        if (i < 0 || i >= tabs.size()) return;
        Tab was = tabOf(web);
        if (was != null) snap(was);
        for (Tab t : tabs) t.w.setVisibility(View.GONE);
        Tab t = tabs.get(i);
        t.w.setVisibility(View.VISIBLE);
        web = t.w;
        applyDesktop();
        String u = web.getUrl();
        pageUrl = u == null ? "" : u;
        if (!address.hasFocus()) address.setText(pageUrl);
        forgetVideos();
        blocked.set(0);
        refreshChip();
        updateShield();
        refreshTabs();
    }

    private void closeTab(int i) {
        if (i < 0 || i >= tabs.size()) return;
        Tab t = tabs.remove(i);
        frameScripts.remove(t.w);
        frameScriptsGen.remove(t.w);
        boolean wasShown = t.w == web;
        content.removeView(t.w);
        t.w.destroy();
        if (tabs.isEmpty()) {
            web = null;
            newTab(prefs.getString("home", HOME), true);
        } else if (wasShown) {
            showTab(Math.min(i, tabs.size() - 1));
        }
        refreshTabs();
    }

    /** The strip of tab pills (the shown one outlined) and the count. */
    private void refreshTabs() {
        if (tabRow == null) return;
        tabRow.removeAllViews();
        for (int i = 0; i < tabs.size(); i++) {
            final int at = i;
            Tab t = tabs.get(i);
            LinearLayout pill = new LinearLayout(this);
            pill.setGravity(Gravity.CENTER_VERTICAL);
            pill.setPadding(dp(14), 0, dp(4), 0);
            GradientDrawable bg = round(t.w == web ? BG : BAR, 20);
            if (t.w == web) bg.setStroke(dp(2), ACCENT);
            pill.setBackground(bg);
            TextView name = new TextView(this);
            name.setText(t.title.isEmpty() ? "New tab" : t.title);
            name.setTextColor(t.w == web ? FG : DIM);
            name.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
            name.setSingleLine(true);
            name.setEllipsize(TextUtils.TruncateAt.END);
            name.setMaxWidth(dp(130));
            pill.addView(name);
            android.widget.ImageView x = icon(R.drawable.ic_b_close, DIM, 18);
            x.setOnClickListener(v -> closeTab(at));
            pill.addView(x, new LinearLayout.LayoutParams(dp(34), dp(34)));
            pill.setOnClickListener(v -> showTab(at));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(38));
            lp.setMargins(0, 0, dp(6), 0);
            tabRow.addView(pill, lp);
        }
        if (tabCount != null) tabCount.setText(String.valueOf(tabs.size()));
        if (backBtn != null && web != null) {
            backBtn.setAlpha(web.canGoBack() ? 1f : 0.4f);
            fwdBtn.setAlpha(web.canGoForward() ? 1f : 0.4f);
        }
    }

    /** The tabs screen (like Chrome's): a card per tab with its page's picture and its own close button. */
    private void tabsDialog() {
        Tab cur = tabOf(web);
        if (cur != null) snap(cur);
        android.app.Dialog d = new android.app.Dialog(this, android.R.style.Theme_Black_NoTitleBar);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(0x12, 0x14, 0x18));
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(6), dp(8), dp(12), dp(8));
        android.widget.ImageView back = icon(R.drawable.ic_b_back, FG, 24);
        back.setOnClickListener(v -> d.dismiss());
        bar.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        TextView title = new TextView(this);
        title.setTextColor(FG);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        bar.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        TextView closeAll = new TextView(this);
        closeAll.setText("Close all");
        closeAll.setTextColor(DIM);
        closeAll.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        closeAll.setPadding(dp(12), dp(10), dp(12), dp(10));
        bar.addView(closeAll);
        TextView add = new TextView(this);
        add.setText("+  New tab");
        add.setTextColor(Color.WHITE);
        add.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        add.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        add.setPadding(dp(18), dp(10), dp(18), dp(10));
        add.setBackground(round(Color.rgb(0x25, 0x63, 0xEB), 22));
        bar.addView(add);
        root.addView(bar);
        android.widget.GridLayout grid = new android.widget.GridLayout(this);
        grid.setColumnCount(2);
        grid.setPadding(dp(8), dp(4), dp(8), dp(24));
        android.widget.ScrollView sv = new android.widget.ScrollView(this);
        sv.addView(grid);
        root.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        Runnable[] fill = new Runnable[1];
        fill[0] = () -> {
            grid.removeAllViews();
            title.setText(tabs.size() == 1 ? "1 tab" : tabs.size() + " tabs");
            int cardW = (getResources().getDisplayMetrics().widthPixels - dp(16)) / 2 - dp(12);
            int thumbH = dp(200);
            for (int i = 0; i < tabs.size(); i++) {
                Tab t = tabs.get(i);
                int at = i;
                boolean shown = t.w == web;
                LinearLayout card = new LinearLayout(this);
                card.setOrientation(LinearLayout.VERTICAL);
                GradientDrawable bg = new GradientDrawable();
                bg.setColor(Color.rgb(0x22, 0x26, 0x2E));
                bg.setCornerRadius(dp(16));
                if (shown) bg.setStroke(dp(3), Color.rgb(0x3B, 0x82, 0xF6));
                card.setBackground(bg);
                card.setClipToOutline(true);
                card.setPadding(dp(3), dp(3), dp(3), dp(3));
                LinearLayout head = new LinearLayout(this);
                head.setGravity(Gravity.CENTER_VERTICAL);
                head.setPadding(dp(10), 0, 0, 0);
                android.widget.ImageView fav = new android.widget.ImageView(this);
                if (t.icon != null) fav.setImageBitmap(t.icon);
                else {
                    fav.setImageResource(R.drawable.ic_b_search);
                    fav.setColorFilter(DIM);
                }
                head.addView(fav, new LinearLayout.LayoutParams(dp(16), dp(16)));
                TextView name = new TextView(this);
                String u = t.w.getUrl();
                name.setText(t.title.isEmpty() || t.title.equals("New tab") && u != null && u.startsWith("http") ? hostOf(u) : t.title);
                name.setTextColor(FG);
                name.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
                name.setSingleLine(true);
                name.setEllipsize(android.text.TextUtils.TruncateAt.END);
                name.setPadding(dp(8), 0, 0, 0);
                head.addView(name, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
                android.widget.ImageView x = icon(R.drawable.ic_b_close, FG, 18);
                x.setContentDescription("Close tab");
                x.setOnClickListener(v -> {
                    closeTab(at);
                    if (tabs.isEmpty()) {
                        d.dismiss();
                        return;
                    }
                    fill[0].run();
                });
                head.addView(x, new LinearLayout.LayoutParams(dp(40), dp(40)));
                card.addView(head);
                android.widget.ImageView pic = new android.widget.ImageView(this);
                pic.setBackground(round(Color.rgb(0x2C, 0x31, 0x3B), 12));
                pic.setClipToOutline(true);
                if (t.thumb != null) {
                    pic.setImageBitmap(t.thumb);
                    pic.setScaleType(android.widget.ImageView.ScaleType.MATRIX);
                    float k = (float) (cardW - dp(6)) / t.thumb.getWidth();
                    android.graphics.Matrix m = new android.graphics.Matrix();
                    m.setScale(k, k);
                    pic.setImageMatrix(m);
                } else {
                    pic.setImageResource(R.drawable.ic_b_home);
                    pic.setColorFilter(DIM);
                    pic.setScaleType(android.widget.ImageView.ScaleType.CENTER);
                }
                card.addView(pic, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, thumbH));
                card.setOnClickListener(v -> {
                    showTab(at);
                    d.dismiss();
                });
                android.widget.GridLayout.LayoutParams lp = new android.widget.GridLayout.LayoutParams();
                lp.width = cardW;
                lp.setMargins(dp(6), dp(6), dp(6), dp(6));
                grid.addView(card, lp);
            }
        };
        fill[0].run();
        add.setOnClickListener(v -> {
            d.dismiss();
            newTab(prefs.getString("home", HOME), true);
        });
        closeAll.setOnClickListener(v -> new AlertDialog.Builder(this).setTitle("Close all " + tabs.size() + " tabs?")
                .setPositiveButton("Close all", (a2, b2) -> {
                    while (tabs.size() > 1) closeTab(tabs.size() - 1);
                    closeTab(0);
                    d.dismiss();
                })
                .setNegativeButton("Cancel", null).show());
        d.setContentView(root);
        d.show();
    }

    private void saveTabs() {
        org.json.JSONArray a = new org.json.JSONArray();
        int shown = 0;
        for (int i = 0; i < tabs.size(); i++) {
            String u = tabs.get(i).w.getUrl();
            if (u != null && u.startsWith("http")) a.put(u);
            if (tabs.get(i).w == web) shown = i;
        }
        prefs.edit().putString("tabs", a.toString()).putInt("tab", shown).apply();
    }

    private void restoreTabs() {
        try {
            org.json.JSONArray a = new org.json.JSONArray(prefs.getString("tabs", "[]"));
            for (int i = 0; i < a.length() && i < 30; i++) newTab(a.getString(i), false);
        } catch (Exception ignored) {
        }
        if (!tabs.isEmpty()) showTab(Math.min(prefs.getInt("tab", 0), tabs.size() - 1));
    }

    // ---- history and bookmarks ----

    private org.json.JSONArray list(String key) {
        try {
            return new org.json.JSONArray(prefs.getString(key, "[]"));
        } catch (Exception e) {
            return new org.json.JSONArray();
        }
    }

    private void remember(String key, String url, String title, int max) {
        if (url == null || !url.startsWith("http")) return;
        org.json.JSONArray old = list(key), out = new org.json.JSONArray();
        try {
            out.put(new org.json.JSONObject().put("u", url).put("t", title == null ? "" : title).put("at", System.currentTimeMillis()));
            for (int i = 0; i < old.length() && out.length() < max; i++) {
                if (!old.getJSONObject(i).optString("u").equals(url)) out.put(old.get(i));
            }
        } catch (Exception ignored) {
        }
        prefs.edit().putString(key, out.toString()).apply();
    }

    // ---- History and Bookmarks: a full page with site icons, days, search, × per row ----

    private File faviconFile(String url) {
        String host = url == null ? null : Uri.parse(url).getHost();
        if (host == null) return null;
        File d = new File(getCacheDir(), "favicons");
        d.mkdirs();
        return new File(d, host.replaceAll("[^A-Za-z0-9.-]", "_") + ".png");
    }

    private void saveFavicon(String url, Bitmap icon) {
        File f = faviconFile(url);
        if (f == null || icon == null) return;
        new Thread(() -> {
            try (java.io.FileOutputStream o = new java.io.FileOutputStream(f)) {
                icon.compress(Bitmap.CompressFormat.PNG, 100, o);
            } catch (Exception ignored) {
            }
        }).start();
    }

    /** The site's icon when it was seen before, else its first letter on a colour of its own. */
    private View siteIcon(String url) {
        int size = dp(40);
        File f = faviconFile(url);
        if (f != null && f.exists()) {
            Bitmap b = android.graphics.BitmapFactory.decodeFile(f.getPath());
            if (b != null) {
                android.widget.FrameLayout box = new android.widget.FrameLayout(this);
                box.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 12));
                android.widget.ImageView i = new android.widget.ImageView(this);
                i.setImageBitmap(b);
                android.widget.FrameLayout.LayoutParams lp = new android.widget.FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER);
                box.addView(i, lp);
                box.setLayoutParams(new LinearLayout.LayoutParams(size, size));
                return box;
            }
        }
        String host = Uri.parse(url).getHost();
        if (host == null) host = "?";
        host = host.replaceFirst("^www\\.", "");
        TextView t = new TextView(this);
        t.setText(host.isEmpty() ? "?" : host.substring(0, 1).toUpperCase(Locale.ROOT));
        t.setGravity(Gravity.CENTER);
        t.setTextColor(Color.WHITE);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 17);
        t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        float[] hsv = {Math.abs(host.hashCode()) % 360, 0.55f, 0.62f};
        t.setBackground(round(Color.HSVToColor(hsv), 12));
        t.setLayoutParams(new LinearLayout.LayoutParams(size, size));
        return t;
    }

    private static String dayLabel(long at) {
        if (at <= 0) return "Earlier";
        java.util.Calendar c = java.util.Calendar.getInstance();
        java.util.Calendar d = java.util.Calendar.getInstance();
        d.setTimeInMillis(at);
        int days = (int) ((startOfDay(c) - startOfDay(d)) / 86_400_000L);
        if (days <= 0) return "Today";
        if (days == 1) return "Yesterday";
        if (days < 7) return new java.text.SimpleDateFormat("EEEE", Locale.getDefault()).format(new java.util.Date(at));
        return new java.text.SimpleDateFormat("d MMMM yyyy", Locale.getDefault()).format(new java.util.Date(at));
    }

    private static long startOfDay(java.util.Calendar c0) {
        java.util.Calendar c = (java.util.Calendar) c0.clone();
        c.set(java.util.Calendar.HOUR_OF_DAY, 0);
        c.set(java.util.Calendar.MINUTE, 0);
        c.set(java.util.Calendar.SECOND, 0);
        c.set(java.util.Calendar.MILLISECOND, 0);
        return c.getTimeInMillis();
    }

    private void removePage(String key, String url) {
        org.json.JSONArray a = list(key), out = new org.json.JSONArray();
        for (int i = 0; i < a.length(); i++) {
            org.json.JSONObject o = a.optJSONObject(i);
            if (o != null && !url.equals(o.optString("u"))) out.put(o);
        }
        prefs.edit().putString(key, out.toString()).apply();
    }

    private void pagesDialog(String key, String heading) {
        boolean marks = key.equals("bookmarks");
        android.app.Dialog d = new android.app.Dialog(this, android.R.style.Theme_Black_NoTitleBar);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(0x12, 0x14, 0x18));
        // Top bar: back, title, Clear all.
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(6), dp(8), dp(12), dp(4));
        android.widget.ImageView back = icon(R.drawable.ic_b_back, FG, 24);
        back.setOnClickListener(v -> d.dismiss());
        bar.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        TextView title = new TextView(this);
        title.setText(heading);
        title.setTextColor(FG);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        bar.addView(title, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        TextView clear = new TextView(this);
        clear.setText("Clear all");
        clear.setTextColor(Color.rgb(0xF8, 0x71, 0x71));
        clear.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        clear.setPadding(dp(14), dp(10), dp(14), dp(10));
        clear.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 20));
        bar.addView(clear);
        root.addView(bar);
        // Search.
        LinearLayout sbox = new LinearLayout(this);
        sbox.setGravity(Gravity.CENTER_VERTICAL);
        sbox.setPadding(dp(14), 0, dp(14), 0);
        sbox.setBackground(round(Color.rgb(0x22, 0x26, 0x2E), 24));
        sbox.addView(icon(R.drawable.ic_b_search, DIM, 20), new LinearLayout.LayoutParams(dp(20), dp(20)));
        android.widget.EditText search = new android.widget.EditText(this);
        search.setHint(marks ? "Search bookmarks" : "Search history");
        search.setHintTextColor(DIM);
        search.setTextColor(FG);
        search.setSingleLine(true);
        search.setBackground(null);
        search.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        search.setPadding(dp(10), dp(12), dp(4), dp(12));
        sbox.addView(search, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        slp.setMargins(dp(14), dp(4), dp(14), dp(8));
        root.addView(sbox, slp);
        LinearLayout listBox = new LinearLayout(this);
        listBox.setOrientation(LinearLayout.VERTICAL);
        listBox.setPadding(dp(14), 0, dp(14), dp(24));
        android.widget.ScrollView sv = new android.widget.ScrollView(this);
        sv.addView(listBox);
        root.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        Runnable[] fill = new Runnable[1];
        fill[0] = () -> {
            listBox.removeAllViews();
            String q = search.getText().toString().trim().toLowerCase(Locale.ROOT);
            org.json.JSONArray a = list(key);
            String lastDay = null;
            LinearLayout group = null;
            int shown = 0;
            for (int i = 0; i < a.length(); i++) {
                org.json.JSONObject o = a.optJSONObject(i);
                if (o == null) continue;
                String u = o.optString("u"), t = o.optString("t");
                if (!q.isEmpty() && !u.toLowerCase(Locale.ROOT).contains(q) && !t.toLowerCase(Locale.ROOT).contains(q)) continue;
                shown++;
                String day = marks ? "" : dayLabel(o.optLong("at", 0));
                if (group == null || !day.equals(lastDay)) {
                    lastDay = day;
                    if (!day.isEmpty()) {
                        TextView h = new TextView(this);
                        h.setText(day);
                        h.setTextColor(DIM);
                        h.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
                        h.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
                        h.setPadding(dp(6), dp(14), 0, dp(8));
                        listBox.addView(h);
                    }
                    group = new LinearLayout(this);
                    group.setOrientation(LinearLayout.VERTICAL);
                    group.setBackground(round(Color.rgb(0x1E, 0x22, 0x29), 18));
                    group.setPadding(0, dp(4), 0, dp(4));
                    listBox.addView(group);
                }
                LinearLayout row = new LinearLayout(this);
                row.setGravity(Gravity.CENTER_VERTICAL);
                row.setPadding(dp(12), dp(10), dp(4), dp(10));
                row.setBackgroundResource(android.R.drawable.list_selector_background);
                row.addView(siteIcon(u));
                LinearLayout words = new LinearLayout(this);
                words.setOrientation(LinearLayout.VERTICAL);
                words.setPadding(dp(14), 0, dp(6), 0);
                TextView tt = new TextView(this);
                tt.setText(t.isEmpty() ? u : t);
                tt.setTextColor(FG);
                tt.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
                tt.setSingleLine(true);
                tt.setEllipsize(android.text.TextUtils.TruncateAt.END);
                words.addView(tt);
                TextView uu = new TextView(this);
                String host = Uri.parse(u).getHost();
                String when = "";
                long at = o.optLong("at", 0);
                if (!marks && at > 0) when = "  ·  " + android.text.format.DateFormat.getTimeFormat(this).format(new java.util.Date(at));
                uu.setText((host == null ? u : host.replaceFirst("^www\\.", "")) + when);
                uu.setTextColor(DIM);
                uu.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12.5f);
                uu.setSingleLine(true);
                uu.setEllipsize(android.text.TextUtils.TruncateAt.END);
                words.addView(uu);
                row.addView(words, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
                android.widget.ImageView x = icon(R.drawable.ic_b_close, DIM, 20);
                x.setPadding(dp(12), dp(12), dp(12), dp(12));
                x.setContentDescription("Remove");
                x.setOnClickListener(v -> {
                    removePage(key, u);
                    fill[0].run();
                });
                row.addView(x, new LinearLayout.LayoutParams(dp(44), dp(44)));
                row.setOnClickListener(v -> {
                    d.dismiss();
                    go(u);
                });
                row.setOnLongClickListener(v -> {
                    pageActions(key, u, t, fill[0]);
                    return true;
                });
                group.addView(row);
            }
            if (shown == 0) {
                TextView e = new TextView(this);
                e.setText(!q.isEmpty() ? "Nothing matches \"" + q + "\"" : marks ? "No bookmarks yet.\nMenu → Bookmark page adds the page you are on." : "No history yet.\nPages you open show up here.");
                e.setTextColor(DIM);
                e.setGravity(Gravity.CENTER);
                e.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
                e.setPadding(dp(24), dp(80), dp(24), dp(24));
                listBox.addView(e);
            }
            clear.setVisibility(list(key).length() == 0 ? View.GONE : View.VISIBLE);
        };
        search.addTextChangedListener(new android.text.TextWatcher() {
            public void beforeTextChanged(CharSequence c, int a1, int b1, int c1) {}
            public void onTextChanged(CharSequence c, int a1, int b1, int c1) {}
            public void afterTextChanged(android.text.Editable e) { fill[0].run(); }
        });
        clear.setOnClickListener(v -> new AlertDialog.Builder(this)
                .setMessage(marks ? "Remove every bookmark?" : "Clear all browsing history?")
                .setPositiveButton(marks ? "Remove all" : "Clear", (dd, w) -> {
                    prefs.edit().remove(key).apply();
                    fill[0].run();
                })
                .setNegativeButton("Cancel", null)
                .show());
        fill[0].run();
        d.setContentView(root);
        d.show();
    }

    /** Long press on a page: open in a new tab, copy, bookmark, remove. */
    private void pageActions(String key, String url, String title, Runnable refill) {
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, title.isEmpty() ? url : title);
        sheetRow(box, R.drawable.ic_b_add, "Open in a new tab", null, null, v -> {
            d.dismiss();
            newTab(url, true);
        }, true, false);
        sheetRow(box, R.drawable.ic_b_link, "Copy link", null, null, v -> {
            d.dismiss();
            android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
            if (cm != null) cm.setPrimaryClip(android.content.ClipData.newPlainText("link", url));
            Toast.makeText(this, "Link copied", Toast.LENGTH_SHORT).show();
        }, false, false);
        if (!key.equals("bookmarks") && !bookmarked(url)) sheetRow(box, R.drawable.ic_b_star, "Bookmark it", null, null, v -> {
            d.dismiss();
            remember("bookmarks", url, title, 500);
            Toast.makeText(this, "Bookmarked", Toast.LENGTH_SHORT).show();
        }, false, false);
        sheetRow(box, R.drawable.ic_b_close, "Remove", null, null, v -> {
            d.dismiss();
            removePage(key, url);
            refill.run();
        }, false, true);
        showSheet(d, box);
    }

    private boolean bookmarked(String url) {
        org.json.JSONArray a = list("bookmarks");
        for (int i = 0; i < a.length(); i++) if (url.equals(a.optJSONObject(i).optString("u"))) return true;
        return false;
    }

    private void toggleBookmark() {
        if (pageUrl.isEmpty()) return;
        if (bookmarked(pageUrl)) {
            org.json.JSONArray a = list("bookmarks"), out = new org.json.JSONArray();
            for (int i = 0; i < a.length(); i++) if (!pageUrl.equals(a.optJSONObject(i).optString("u"))) out.put(a.opt(i));
            prefs.edit().putString("bookmarks", out.toString()).apply();
            Toast.makeText(this, "Bookmark removed", Toast.LENGTH_SHORT).show();
        } else {
            Tab t = tabOf(web);
            remember("bookmarks", pageUrl, t == null ? "" : t.title, 500);
            Toast.makeText(this, "Bookmarked", Toast.LENGTH_SHORT).show();
        }
    }

    // ---- the menu sheet ----

    private LinearLayout sheetRow(LinearLayout parent, int res, String title, String sub, String badge, View.OnClickListener click, boolean top, boolean bottom) {
        LinearLayout row = new LinearLayout(this);
        row.setGravity(Gravity.CENTER_VERTICAL);
        row.setPadding(dp(18), dp(14), dp(16), dp(14));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.rgb(0x2A, 0x2E, 0x37));
        float r = dp(22), s0 = dp(4);
        bg.setCornerRadii(new float[]{top ? r : s0, top ? r : s0, top ? r : s0, top ? r : s0, bottom ? r : s0, bottom ? r : s0, bottom ? r : s0, bottom ? r : s0});
        row.setBackground(bg);
        android.widget.ImageView i = new android.widget.ImageView(this);
        i.setImageResource(res);
        i.setColorFilter(FG);
        row.addView(i, new LinearLayout.LayoutParams(dp(26), dp(26)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(18), 0, dp(8), 0);
        TextView t = new TextView(this);
        t.setText(title);
        t.setTextColor(FG);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 17);
        words.addView(t);
        if (sub != null && !sub.isEmpty()) {
            TextView st = new TextView(this);
            st.setText(sub);
            st.setTextColor(DIM);
            st.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
            words.addView(st);
        }
        row.addView(words, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        if (badge != null) {
            TextView b = new TextView(this);
            b.setText(badge);
            b.setTextColor(FG);
            b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
            b.setPadding(dp(16), dp(8), dp(16), dp(8));
            b.setBackground(round(BG, 20));
            row.addView(b);
        }
        row.setOnClickListener(click);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(0, dp(2), 0, bottom ? dp(10) : 0);
        parent.addView(row, lp);
        return row;
    }

    /** A row for two tiles side by side. */
    private LinearLayout pairRow(LinearLayout box) {
        LinearLayout r = new LinearLayout(this);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(0, dp(8), 0, 0);
        box.addView(r, lp);
        return r;
    }

    /** A script's own picture (@icon: a link or data: address), kept in the cache. */
    private void scriptIcon(UserScripts.Script sc, android.widget.ImageView view) {
        String src = sc.icon == null ? "" : sc.icon.trim();
        if (src.isEmpty()) return;
        File f = new File(getCacheDir(), "script-icons/" + Integer.toHexString(src.hashCode()) + ".img");
        new Thread(() -> {
            android.graphics.Bitmap bm = null;
            try {
                byte[] bytes;
                if (f.exists()) {
                    bytes = java.nio.file.Files.readAllBytes(f.toPath());
                } else if (src.startsWith("data:")) {
                    int comma = src.indexOf(',');
                    String body = src.substring(comma + 1);
                    bytes = src.substring(0, comma).contains(";base64") ? android.util.Base64.decode(body, android.util.Base64.DEFAULT) : Uri.decode(body).getBytes(java.nio.charset.StandardCharsets.UTF_8);
                } else if (src.startsWith("http")) {
                    java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(src).openConnection();
                    c.setConnectTimeout(8000);
                    c.setReadTimeout(8000);
                    try (java.io.InputStream in = c.getInputStream()) {
                        java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
                        byte[] buf = new byte[8192];
                        int n;
                        while ((n = in.read(buf)) > 0 && o.size() < 2_000_000) o.write(buf, 0, n);
                        bytes = o.toByteArray();
                    }
                } else {
                    return;
                }
                bm = android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.length);
                if (bm != null && !f.exists()) {
                    f.getParentFile().mkdirs();
                    try (java.io.FileOutputStream o = new java.io.FileOutputStream(f)) {
                        o.write(bytes);
                    }
                }
            } catch (Throwable ignored) {
            }
            android.graphics.Bitmap shown = bm;
            if (shown != null) runOnUiThread(() -> {
                view.clearColorFilter();
                view.setImageTintList(null);
                view.setImageBitmap(shown);
            });
        }).start();
    }

    private View tile(int res, String label, View.OnClickListener click) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setGravity(Gravity.CENTER);
        b.setPadding(0, dp(14), 0, dp(12));
        b.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 20));
        android.widget.ImageView i = new android.widget.ImageView(this);
        i.setImageResource(res);
        i.setColorFilter(FG);
        b.addView(i, new LinearLayout.LayoutParams(dp(26), dp(26)));
        TextView t = new TextView(this);
        t.setText(label);
        t.setTextColor(FG);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        t.setPadding(0, dp(6), 0, 0);
        b.addView(t, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        b.setOnClickListener(click);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1);
        lp.setMargins(dp(3), 0, dp(3), 0);
        b.setLayoutParams(lp);
        return b;
    }

    /** A sheet rising from the bottom, styled like the menu; fill {@code box}, then {@link #showSheet}. */
    private android.app.Dialog sheet(LinearLayout box, String title) {
        android.app.Dialog d = new android.app.Dialog(this);
        d.requestWindowFeature(android.view.Window.FEATURE_NO_TITLE);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(14), dp(10), dp(14), dp(14));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.rgb(0x1C, 0x1F, 0x26));
        bg.setCornerRadii(new float[]{dp(26), dp(26), dp(26), dp(26), 0, 0, 0, 0});
        box.setBackground(bg);
        View handle = new View(this);
        handle.setBackground(round(DIM, 3));
        LinearLayout.LayoutParams hl = new LinearLayout.LayoutParams(dp(40), dp(5));
        hl.gravity = Gravity.CENTER_HORIZONTAL;
        hl.setMargins(0, 0, 0, dp(12));
        box.addView(handle, hl);
        if (title != null) {
            TextView t = new TextView(this);
            t.setText(title);
            t.setTextColor(FG);
            t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 20);
            t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
            t.setPadding(dp(6), 0, 0, dp(12));
            box.addView(t);
        }
        return d;
    }

    private void showSheet(android.app.Dialog d, LinearLayout box) {
        new DragSheet(this, d, box).show();
    }

    private TextView note(LinearLayout box, String text) {
        TextView t = new TextView(this);
        t.setText(text);
        t.setTextColor(DIM);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        t.setPadding(dp(6), dp(4), dp(6), dp(12));
        box.addView(t);
        return t;
    }

    /** The browser's menu, as a sheet from the bottom (like other browsers). */
    private void menuSheet() {
        android.app.Dialog d = new android.app.Dialog(this);
        d.requestWindowFeature(android.view.Window.FEATURE_NO_TITLE);
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        box.setPadding(dp(14), dp(10), dp(14), dp(6));
        GradientDrawable bg = new GradientDrawable();
        bg.setColor(Color.rgb(0x1C, 0x1F, 0x26));
        bg.setCornerRadii(new float[]{dp(26), dp(26), dp(26), dp(26), 0, 0, 0, 0});
        box.setBackground(bg);
        View handle = new View(this);
        handle.setBackground(round(DIM, 3));
        LinearLayout.LayoutParams hl = new LinearLayout.LayoutParams(dp(40), dp(5));
        hl.gravity = Gravity.CENTER_HORIZONTAL;
        hl.setMargins(0, 0, 0, dp(14));
        box.addView(handle, hl);

        boolean desktop = prefs.getBoolean("desktop", false);
        sheetRow(box, R.drawable.ic_b_star, bookmarked(pageUrl) ? "Remove bookmark" : "Bookmark page", null, null, v -> { d.dismiss(); toggleBookmark(); }, true, false);
        sheetRow(box, R.drawable.ic_b_search, "Find in page", null, null, v -> {
            d.dismiss();
            findBar.setVisibility(View.VISIBLE);
            findInput.requestFocus();
            ((InputMethodManager) getSystemService(INPUT_METHOD_SERVICE)).showSoftInput(findInput, 0);
        }, false, false);
        sheetRow(box, R.drawable.ic_b_desktop, "Desktop site", null, desktop ? "On" : "Off", v -> {
            d.dismiss();
            prefs.edit().putBoolean("desktop", !desktop).apply();
            applyDesktop();
            web.reload();
        }, false, false);
        boolean block = prefs.getBoolean("block", true);
        int scripts = UserScripts.all(this).size();
        sheetRow(box, R.drawable.ic_b_shield, "Ad blocker", "uBlock Origin's lists and a pop-up blocker", block ? "On" : "Off", v -> {
            d.dismiss();
            filterListsDialog();
        }, false, false);
        sheetRow(box, R.drawable.ic_b_code, "User scripts", scripts == 0 ? "Like Tampermonkey: add from Greasy Fork or a file" : scripts + " installed", null, v -> {
            d.dismiss();
            scriptsDialog();
        }, false, false);
        int nCmds = gm.menuList().size();
        if (nCmds > 0) sheetRow(box, R.drawable.ic_b_code, "Script commands", nCmds + (nCmds == 1 ? " on this page" : " on this page"), null, v -> {
            d.dismiss();
            scriptCommandsSheet();
        }, false, false);
        sheetRow(box, R.drawable.ic_download_bold, "Download a video on this page", null, null, v -> {
            d.dismiss();
            if (media.isEmpty() && !videoPage(pageUrl)) Toast.makeText(this, "No video found yet. Start playing it, then try again.", Toast.LENGTH_LONG).show();
            else videoMenu();
        }, false, true);

        LinearLayout tiles = new LinearLayout(this);
        tiles.addView(tile(R.drawable.ic_b_history, "History", v -> { d.dismiss(); pagesDialog("history", "History"); }));
        tiles.addView(tile(R.drawable.ic_b_star, "Bookmarks", v -> { d.dismiss(); pagesDialog("bookmarks", "Bookmarks"); }));
        tiles.addView(tile(R.drawable.ic_download_bold, "Downloads", v -> { d.dismiss(); backToApp(); }));
        tiles.addView(tile(R.drawable.ic_b_settings, "Settings", v -> { d.dismiss(); settingsDialog(); }));
        LinearLayout.LayoutParams tl = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        tl.setMargins(0, 0, 0, dp(8));
        box.addView(tiles, tl);

        LinearLayout nav = new LinearLayout(this);
        View b1 = barItem(R.drawable.ic_b_back, "Back", v -> { d.dismiss(); if (web.canGoBack()) web.goBack(); });
        b1.setAlpha(web.canGoBack() ? 1f : 0.4f);
        nav.addView(b1);
        View b2 = barItem(R.drawable.ic_b_forward, "Forward", v -> { d.dismiss(); if (web.canGoForward()) web.goForward(); });
        b2.setAlpha(web.canGoForward() ? 1f : 0.4f);
        nav.addView(b2);
        nav.addView(barItem(R.drawable.ic_b_share, "Share", v -> { d.dismiss(); share(pageUrl); }));
        nav.addView(barItem(R.drawable.ic_b_refresh, "Refresh", v -> { d.dismiss(); web.reload(); }));
        box.addView(nav, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, dp(64)));

        new DragSheet(this, d, box).show();
    }

    private void settingsDialog() {
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Browser settings");
        String[] names = {"Google", "DuckDuckGo", "Bing", "Brave Search", "Startpage"};
        String[] keys = {"google", "duckduckgo", "bing", "brave", "startpage"};
        String eng = prefs.getString("engine", "google");
        String engName = "Google";
        for (int i = 0; i < keys.length; i++) if (keys[i].equals(eng)) engName = names[i];
        String home = prefs.getString("home", "");
        note(box, "Browsing");
        sheetRow(box, R.drawable.ic_b_search, "Search engine", engName, null, v -> {
            d.dismiss();
            new AlertDialog.Builder(this).setTitle("Search engine").setSingleChoiceItems(names, java.util.Arrays.asList(keys).indexOf(eng), (dd, w) -> {
                prefs.edit().putString("engine", keys[w]).apply();
                dd.dismiss();
                Toast.makeText(this, "Searching with " + names[w], Toast.LENGTH_SHORT).show();
            }).show();
        }, true, false);
        sheetRow(box, R.drawable.ic_b_home, "Home page", home.isEmpty() ? "Start page · tap to use this page" : home.replaceFirst("^https?://(www\\.)?", "") + " · tap to use this page", null, v -> {
            d.dismiss();
            onMenuId(8);
        }, false, true);
        note(box, "Protection and add-ons");
        sheetRow(box, R.drawable.ic_b_shield, "Ad blocker", prefs.getBoolean("block", true) ? "On" : "Off", null, v -> {
            d.dismiss();
            filterListsDialog();
        }, true, false);
        sheetRow(box, R.drawable.ic_b_code, "User scripts", UserScripts.all(this).size() + " installed", null, v -> {
            d.dismiss();
            scriptsDialog();
        }, false, true);
        note(box, "This page");
        sheetRow(box, R.drawable.ic_b_link, "Copy address", null, null, v -> {
            d.dismiss();
            onMenuId(2);
        }, true, false);
        sheetRow(box, R.drawable.ic_b_share, "Open in another app", null, null, v -> {
            d.dismiss();
            onMenuId(4);
        }, false, true);
        note(box, "Privacy");
        sheetRow(box, R.drawable.ic_b_history, "Clear browsing history", null, null, v -> {
            d.dismiss();
            new AlertDialog.Builder(this).setMessage("Clear all browsing history?").setPositiveButton("Clear", (dd, w) -> {
                prefs.edit().remove("history").apply();
                Toast.makeText(this, "History cleared", Toast.LENGTH_SHORT).show();
            }).setNegativeButton("Cancel", null).show();
        }, true, false);
        sheetRow(box, R.drawable.ic_b_close, "Clear cookies and site data", "Signs you out of sites", null, v -> {
            d.dismiss();
            new AlertDialog.Builder(this).setMessage("Clear cookies, site data and the cache? You will be signed out of sites.").setPositiveButton("Clear", (dd, w) -> onMenuId(9))
                    .setNegativeButton("Cancel", null).show();
        }, false, true);
        LinearLayout.LayoutParams sp = new LinearLayout.LayoutParams(1, dp(10));
        box.addView(new View(this), sp);
        sheetRow(box, R.drawable.ic_b_back, "Back to Download Craft", null, null, v -> {
            d.dismiss();
            onMenuId(10);
        }, true, true);
        showSheet(d, box);
    }

    @SuppressLint("SetJavaScriptEnabled")
    private void setUpWeb(WebView w) {
        watchStreams(w);
        registerScripts(w);
        w.addJavascriptInterface(new ScriptErrors(), "DCScriptErrors");
        w.addJavascriptInterface(gm, "DCGM");
        WebSettings s = w.getSettings();
        s.setJavaScriptEnabled(true);
        s.setDomStorageEnabled(true);
        s.setMediaPlaybackRequiresUserGesture(true);
        // Pop-ups get their own window request (onCreateWindow), where they
        // are refused: with one window, an ad's window.open took over the page.
        s.setSupportMultipleWindows(true);
        s.setJavaScriptCanOpenWindowsAutomatically(false);
        s.setBuiltInZoomControls(true);
        s.setDisplayZoomControls(false);
        s.setLoadWithOverviewMode(true);
        s.setUseWideViewPort(true);
        s.setGeolocationEnabled(false);
        CookieManager.getInstance().setAcceptCookie(true);
        // Like Chrome: players inside frames (behind Cloudflare's check) need their cookies.
        CookieManager.getInstance().setAcceptThirdPartyCookies(w, true);

        w.setWebViewClient(new WebViewClient() {
            @Override
            public boolean shouldOverrideUrlLoading(WebView view, WebResourceRequest req) {
                String scheme = req.getUrl().getScheme();
                if (scheme == null) return false;
                // A user script link (Greasy Fork's Install button): offered
                // for the browser's script manager.
                String p = req.getUrl().getPath();
                if (req.isForMainFrame() && p != null && p.toLowerCase(Locale.ROOT).endsWith(".user.js")) {
                    offerScript(req.getUrl().toString());
                    return true;
                }
                // A redirect of the whole page to an ad site (a player's
                // click-jack): stays where it is.
                String to = req.getUrl().getHost();
                if (req.isForMainFrame() && to != null && !to.equals(hostOf(pageUrl)) && prefs.getBoolean("block", true)
                        && AdHosts.blocked(to) && !prefs.getBoolean("allow:" + hostOf(pageUrl), false)) {
                    blockedPopup();
                    return true;
                }
                if (scheme.equals("http") || scheme.equals("https") || scheme.equals("about") || scheme.equals("data") || scheme.equals("blob")) {
                    return false;
                }
                if (scheme.equals("magnet")) {
                    Platform.incoming.add("url\t" + req.getUrl());
                    backToApp();
                    return true;
                }
                // intent:, mailto:, tel:, market:... go where Android sends them.
                try {
                    Intent i = scheme.equals("intent") ? Intent.parseUri(req.getUrl().toString(), Intent.URI_INTENT_SCHEME)
                            : new Intent(Intent.ACTION_VIEW, req.getUrl());
                    i.addCategory(Intent.CATEGORY_BROWSABLE);
                    i.setComponent(null);
                    startActivity(i);
                } catch (Exception e) {
                    Toast.makeText(BrowserActivity.this, "No app opens that link", Toast.LENGTH_SHORT).show();
                }
                return true;
            }

            @Override
            public void onPageStarted(WebView view, String url, Bitmap favicon) {
                if (view == web) gm.clearMenus();
                runScripts(view, url, true);
                if (view != web) return;
                pageUrl = url;
                forgetVideos();
                blocked.set(0);
                if (!address.hasFocus()) address.setText(url);
                refreshChip();
                updateShield();
            }

            @Override
            public void onPageFinished(WebView view, String url) {
                runScripts(view, url, false);
                Tab t = tabOf(view);
                if (t != null && view.getTitle() != null && !view.getTitle().isEmpty()) t.title = view.getTitle();
                remember("history", url, view.getTitle(), 300);
                refreshTabs();
                if (view != web) return;
                pageUrl = url;
                if (!address.hasFocus()) address.setText(url);
                prefs.edit().putString("last", url).apply();
                refreshChip();
            }

            @Override
            public void doUpdateVisitedHistory(WebView view, String url, boolean isReload) {
                if (view != web) return;
                refreshTabs();
                // Single-page sites (YouTube) change the address without a load.
                if (!url.equals(pageUrl)) {
                    // Its next video: the last one's streams are not this one's.
                    if (!url.split("#", 2)[0].equals(pageUrl.split("#", 2)[0]) && view.getProgress() >= 100) forgetVideos();
                    pageUrl = url;
                    if (!address.hasFocus()) address.setText(url);
                    refreshChip();
                    updateScriptsBtn();
                }
            }

            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                String url = req.getUrl().toString();
                String host = req.getUrl().getHost();
                if (!req.isForMainFrame() && prefs.getBoolean("block", true) && AdHosts.blocked(host)
                        && !prefs.getBoolean("allow:" + hostOf(pageUrl), false)
                        && !UserScripts.trusts(BrowserActivity.this, pageUrl, host)) {
                    blocked.incrementAndGet();
                    runOnUiThread(BrowserActivity.this::updateShieldOnly);
                    return new WebResourceResponse("text/plain", "utf-8", new ByteArrayInputStream(new byte[0]));
                }
                if (view == web) {
                    noteTokens(url, req.getRequestHeaders());
                    noteMedia(url, req.getRequestHeaders());
                }
                return null;
            }
        });
        w.setFindListener((at, total, done) -> {
            if (findCount != null) findCount.setText(total == 0 ? "0/0" : (at + 1) + "/" + total);
        });
        w.setWebChromeClient(new WebChromeClient() {
            @Override
            public void onReceivedIcon(WebView view, android.graphics.Bitmap icon) {
                Tab t = tabOf(view);
                if (t != null) t.icon = icon;
                saveFavicon(view.getUrl(), icon);
            }

            @Override
            public void onReceivedTitle(WebView view, String title) {
                Tab t = tabOf(view);
                if (t != null && title != null) {
                    t.title = title;
                    refreshTabs();
                }
            }

            @Override
            public void onProgressChanged(WebView view, int p) {
                if (view != web) return;
                progress.setProgress(p);
                progress.setVisibility(p >= 100 ? View.INVISIBLE : View.VISIBLE);
            }

            @Override
            public boolean onCreateWindow(WebView view, boolean dialog, boolean gesture, android.os.Message result) {
                // Every pop-up refused (players open ads in them on the first
                // tap); a link meant for a new tab still works with a long press.
                if (!prefs.getBoolean("block", true) || prefs.getBoolean("allow:" + hostOf(pageUrl), false)) {
                    WebView.HitTestResult hit = view.getHitTestResult();
                    String link = hit != null ? hit.getExtra() : null;
                    if (link != null && link.startsWith("http")) newTab(link, true);
                    return false;
                }
                blockedPopup();
                return false;
            }

            @Override
            public void onShowCustomView(View view, CustomViewCallback cb) {
                fullView = view;
                fullCallback = cb;
                ((FrameLayout) getWindow().getDecorView()).addView(view, new FrameLayout.LayoutParams(-1, -1));
                getWindow().getDecorView().setSystemUiVisibility(View.SYSTEM_UI_FLAG_FULLSCREEN | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY);
            }

            @Override
            public void onHideCustomView() {
                leaveFullScreen();
            }

            @Override
            public boolean onShowFileChooser(WebView view, ValueCallback<Uri[]> cb, FileChooserParams params) {
                uploadCallback = cb;
                try {
                    startActivityForResult(params.createIntent(), REQ_UPLOAD);
                    return true;
                } catch (Exception e) {
                    uploadCallback = null;
                    return false;
                }
            }
        });
        w.setDownloadListener((url, agent, disposition, mime, length) -> {
            String name = URLUtil.guessFileName(url, disposition, mime);
            // A user script served as a file: offered to the script manager.
            if (url.toLowerCase(Locale.ROOT).split("[?#]")[0].endsWith(".user.js") || name.toLowerCase(Locale.ROOT).endsWith(".user.js")) {
                offerScript(url);
                return;
            }
            String size = length > 0 ? " (" + human(length) + ")" : "";
            new AlertDialog.Builder(this)
                    .setTitle("Download this file?")
                    .setMessage(name + size)
                    .setPositiveButton("Download", (d, which) -> handOver(url, name))
                    .setNegativeButton("Cancel", null)
                    .show();
        });
        w.setOnLongClickListener(v -> {
            WebView.HitTestResult hit = w.getHitTestResult();
            String link = hit.getExtra();
            int type = hit.getType();
            if (link == null || !(type == WebView.HitTestResult.SRC_ANCHOR_TYPE || type == WebView.HitTestResult.SRC_IMAGE_ANCHOR_TYPE
                    || type == WebView.HitTestResult.IMAGE_TYPE)) {
                return false;
            }
            String[] items = {"Open in new tab", "Download with Download Craft", "Copy link", "Share link", "Open"};
            new AlertDialog.Builder(this)
                    .setTitle(link)
                    .setItems(items, (d, which) -> {
                        if (which == 0) newTab(link, false);
                        else if (which == 1) handOver(link, URLUtil.guessFileName(link, null, null));
                        else if (which == 2) copy(link);
                        else if (which == 3) share(link);
                        else go(link);
                    })
                    .show();
            return true;
        });
    }

    // ---- user scripts (Tampermonkey's job) and filter lists ----

    /** Runs the enabled scripts meant for {@code url}: document-start ones as the page starts, the rest when it has loaded. */
    private void runScripts(WebView view, String url, boolean starting) {
        // Registered in every frame instead (androidx.webkit), like Tampermonkey.
        if (everyFrame()) return;
        List<UserScripts.Script> all = UserScripts.all(this);
        for (int i = 0; i < all.size(); i++) {
            UserScripts.Script sc = all.get(i);
            if (!sc.enabled || !UserScripts.runsOn(sc, url)) continue;
            boolean early = sc.runAt.equals("document-start");
            if (early != starting) continue;
            view.evaluateJavascript(UserScripts.program(this, sc, i), null);
        }
    }

    private void offerScript(String url) {
        agent = web.getSettings().getUserAgentString();
        new Thread(() -> {
            String text;
            try {
                text = fetchText(url, pageUrl);
            } catch (Exception e) {
                runOnUiThread(() -> Toast.makeText(this, "Couldn't read the script: " + e.getMessage(), Toast.LENGTH_LONG).show());
                return;
            }
            runOnUiThread(() -> confirmScript(text));
        }).start();
    }

    /** The install sheet for a script's text (from a link or a file). */
    private void confirmScript(String text) {
        UserScripts.Script sc = UserScripts.parse(text);
        if (sc == null) {
            Toast.makeText(this, "That isn't a user script", Toast.LENGTH_LONG).show();
            return;
        }
        UserScripts.Script old = null;
        for (UserScripts.Script x : UserScripts.all(this)) if (x.name.equals(sc.name) && x.namespace.equals(sc.namespace)) old = x;
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, null);
        // Icon, name, version.
        LinearLayout head = new LinearLayout(this);
        head.setGravity(Gravity.CENTER_VERTICAL);
        head.setPadding(dp(6), 0, dp(6), dp(12));
        android.widget.ImageView ic = icon(R.drawable.ic_b_code, ACCENT, 28);
        ic.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 14));
        ic.setPadding(dp(11), dp(11), dp(11), dp(11));
        ic.setScaleType(android.widget.ImageView.ScaleType.FIT_CENTER);
        head.addView(ic, new LinearLayout.LayoutParams(dp(52), dp(52)));
        scriptIcon(sc, ic);
        LinearLayout names = new LinearLayout(this);
        names.setOrientation(LinearLayout.VERTICAL);
        names.setPadding(dp(14), 0, 0, 0);
        TextView nm = new TextView(this);
        nm.setText(sc.name);
        nm.setTextColor(FG);
        nm.setTextSize(TypedValue.COMPLEX_UNIT_SP, 19);
        nm.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        nm.setMaxLines(2);
        nm.setEllipsize(android.text.TextUtils.TruncateAt.END);
        names.addView(nm);
        TextView ver = new TextView(this);
        String v = sc.version.isEmpty() ? "User script" : "Version " + sc.version;
        if (old != null) v += old.version.isEmpty() ? " · installed already" : " · you have " + old.version;
        ver.setText(v);
        ver.setTextColor(DIM);
        ver.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        names.addView(ver);
        head.addView(names, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        box.addView(head);
        if (!sc.description.isEmpty()) note(box, sc.description).setTextColor(FG);
        // What it does, in plain words.
        List<String> sites = UserScripts.siteNames(sc);
        boolean every = sites.contains("Every website");
        StringBuilder where = new StringBuilder();
        for (int i = 0; i < sites.size() && i < 6; i++) where.append(i > 0 ? ", " : "").append(sites.get(i));
        if (sites.size() > 6) where.append(" and ").append(sites.size() - 6).append(" more");
        boolean more = !sc.connects.isEmpty() || !sc.requires.isEmpty();
        sheetRow(box, R.drawable.ic_b_link, "Runs on", where.length() == 0 ? "No website listed" : where.toString(), null, null, true, !more);
        if (!sc.connects.isEmpty()) {
            String to = sc.connects.contains("*") ? "Any website" : android.text.TextUtils.join(", ", sc.connects.subList(0, Math.min(4, sc.connects.size()))) + (sc.connects.size() > 4 ? " and " + (sc.connects.size() - 4) + " more" : "");
            sheetRow(box, R.drawable.ic_b_share, "Connects to", to, null, null, false, sc.requires.isEmpty());
        }
        if (!sc.requires.isEmpty()) sheetRow(box, R.drawable.ic_b_extension, "Loads", sc.requires.size() + (sc.requires.size() == 1 ? " extra library" : " extra libraries"), null, null, false, true);
        // The warning, on amber.
        LinearLayout warn = new LinearLayout(this);
        warn.setGravity(Gravity.CENTER_VERTICAL);
        warn.setPadding(dp(14), dp(10), dp(14), dp(10));
        warn.setBackground(round(Color.rgb(0x33, 0x2A, 0x16), 14));
        warn.addView(icon(R.drawable.ic_b_shield, Color.rgb(0xFB, 0xBF, 0x24), 22), new LinearLayout.LayoutParams(dp(24), dp(24)));
        TextView wt = new TextView(this);
        wt.setText("Install only scripts you trust. It can read and change " + (every ? "every page you open." : "the pages it runs on."));
        wt.setTextColor(Color.rgb(0xFD, 0xE6, 0x8A));
        wt.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        wt.setPadding(dp(12), 0, 0, 0);
        warn.addView(wt, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        LinearLayout.LayoutParams wl = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        wl.setMargins(0, dp(12), 0, dp(14));
        box.addView(warn, wl);
        // Cancel | Install.
        LinearLayout btns = new LinearLayout(this);
        btns.addView(sheetButton("Cancel", Color.rgb(0x2A, 0x2E, 0x37), FG, x -> d.dismiss()), sheetButtonAt(0));
        String act = old == null ? "Install" : UserScripts.newer(sc.version, old.version) ? "Update" : "Install again";
        btns.addView(sheetButton(act, ACCENT, Color.WHITE, x -> {
            d.dismiss();
            try {
                UserScripts.save(this, text);
                registerScriptsEverywhere();
                Toast.makeText(this, "Installed: " + sc.name, Toast.LENGTH_SHORT).show();
                web.reload();
            } catch (Exception e) {
                Toast.makeText(this, "Couldn't save it: " + e.getMessage(), Toast.LENGTH_LONG).show();
            }
        }), sheetButtonAt(10));
        box.addView(btns);
        showSheet(d, box);
    }

    private TextView sheetButton(String text, int fill, int color, View.OnClickListener click) {
        TextView b = new TextView(this);
        b.setText(text);
        b.setTextColor(color);
        b.setTextSize(TypedValue.COMPLEX_UNIT_SP, 16);
        b.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        b.setGravity(Gravity.CENTER);
        b.setBackground(round(fill, 24));
        b.setOnClickListener(click);
        return b;
    }

    private LinearLayout.LayoutParams sheetButtonAt(int leftDp) {
        LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(0, dp(48), 1);
        l.leftMargin = dp(leftDp);
        return l;
    }

    private static final int REQ_SCRIPT = 4202, REQ_BACKUP_SAVE = 4203, REQ_BACKUP_OPEN = 4204;
    private AlertDialog scriptsShown;

    /** The script manager (like Tampermonkey's dashboard): every script with an on/off switch and Delete; add from a file, a link or Greasy Fork. */
    private void scriptsDialog() {
        List<UserScripts.Script> all = UserScripts.all(this);
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "User scripts");
        // Those for the page that is open come first.
        java.util.Collections.sort(all, (x, y) -> Boolean.compare(UserScripts.runsOn(y, pageUrl), UserScripts.runsOn(x, pageUrl)));
        int live = 0;
        for (UserScripts.Script x : all) if (x.enabled) live++;
        if (!all.isEmpty()) note(box, all.size() + (all.size() == 1 ? " script" : " scripts") + " · " + live + " on");
        if (all.isEmpty()) note(box, "No scripts yet. Scripts change the pages they run on: remove ads, add buttons, download helpers and more.");
        for (int i = 0; i < all.size(); i++) {
            UserScripts.Script sc = all.get(i);
            int errs = errorsOf(sc.name).length();
            LinearLayout row = sheetRow(box, R.drawable.ic_b_code, sc.name, scriptFacts(sc), null, null, i == 0, i == all.size() - 1);
            LinearLayout words = (LinearLayout) row.getChildAt(1);
            boolean here = sc.enabled && UserScripts.runsOn(sc, pageUrl);
            if (here || errs > 0) {
                TextView st = new TextView(this);
                st.setText(errs > 0 ? errs + (errs == 1 ? " error" : " errors") + (here ? " · on this page" : "") : "Running on this page");
                st.setTextColor(errs > 0 ? 0xFFFF8A8A : 0xFF4ADE80);
                st.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
                words.addView(st);
            }
            if (row.getChildAt(0) instanceof android.widget.ImageView) scriptIcon(sc, (android.widget.ImageView) row.getChildAt(0));
            android.widget.Switch on = new android.widget.Switch(this);
            on.setChecked(sc.enabled);
            on.setOnCheckedChangeListener((v, checked) -> {
                File off = new File(sc.file.getPath() + ".off");
                try {
                    if (checked) off.delete(); else off.createNewFile();
                } catch (Exception ignored) {
                }
                UserScripts.changed();
                registerScriptsEverywhere();
                web.reload();
            });
            row.addView(on);
            android.widget.ImageView del = icon(R.drawable.ic_b_delete, 0xFFFF6B6B, 22);
            del.setPadding(dp(11), dp(11), dp(11), dp(11));
            del.setContentDescription("Delete");
            del.setOnClickListener(v -> new AlertDialog.Builder(this)
                    .setTitle("Delete \"" + sc.name + "\"?")
                    .setPositiveButton("Delete", (d2, w2) -> {
                        sc.file.delete();
                        new File(sc.file.getPath() + ".off").delete();
                        UserScripts.changed();
                        registerScriptsEverywhere();
                        d.dismiss();
                        web.reload();
                        scriptsDialog();
                    })
                    .setNegativeButton("Cancel", null).show());
            row.addView(del, new LinearLayout.LayoutParams(dp(44), dp(44)));
            row.setOnClickListener(v -> {
                d.dismiss();
                scriptSheet(sc);
            });
        }
        LinearLayout r1 = pairRow(box);
        r1.addView(tile(R.drawable.ic_b_add, "Add from a file", v -> {
            d.dismiss();
            Intent pick = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
            startActivityForResult(pick, REQ_SCRIPT);
        }));
        r1.addView(tile(R.drawable.ic_b_link, "Add from a link", v -> {
            d.dismiss();
            EditText link = new EditText(this);
            link.setHint("https://…/script.user.js");
            new AlertDialog.Builder(this).setTitle("Script link").setView(link)
                    .setPositiveButton("Read it", (d2, w2) -> offerScript(link.getText().toString().trim()))
                    .setNegativeButton("Cancel", null).show();
        }));
        LinearLayout r2 = pairRow(box);
        r2.addView(tile(R.drawable.ic_b_search, "Find on Greasy Fork", v -> {
            d.dismiss();
            go("https://greasyfork.org/");
        }));
        r2.addView(tile(R.drawable.ic_b_code, "New script", v -> {
            d.dismiss();
            editScript(null);
        }));
        LinearLayout r3 = pairRow(box);
        r3.addView(tile(R.drawable.ic_b_up, "Back up all", v -> {
            d.dismiss();
            String day = new java.text.SimpleDateFormat("yyyy-MM-dd", Locale.ROOT).format(new java.util.Date());
            startActivityForResult(new Intent(Intent.ACTION_CREATE_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE)
                    .setType("application/json").putExtra(Intent.EXTRA_TITLE, "download-craft-scripts-" + day + ".json"), REQ_BACKUP_SAVE);
        }));
        r3.addView(tile(R.drawable.ic_b_down, "Restore backup", v -> {
            d.dismiss();
            startActivityForResult(new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*"), REQ_BACKUP_OPEN);
        }));
        LinearLayout r4 = pairRow(box);
        r4.addView(tile(R.drawable.ic_b_refresh, "Check for updates", v -> {
            d.dismiss();
            Toast.makeText(this, "Checking the scripts for updates…", Toast.LENGTH_SHORT).show();
            checkScriptUpdates(true);
        }));
        r4.addView(tile(R.drawable.ic_b_shield, "Ad blocker", v -> {
            d.dismiss();
            filterListsDialog();
        }));
        note(box, "Back up saves a file: choose Google Drive in the save screen to keep it in the cloud. Scripts update by themselves once a day.");
        showSheet(d, box);
    }

    /** "imdb.com +1 · v2.6 · 53 KB · 14 days ago". */
    private String scriptFacts(UserScripts.Script sc) {
        List<String> sites = UserScripts.siteNames(sc);
        String s = sites.isEmpty() ? "" : sites.get(0) + (sites.size() > 1 ? " +" + (sites.size() - 1) : "") + " · ";
        if (!sc.version.isEmpty()) s += "v" + sc.version + " · ";
        long n = sc.file == null ? 0 : sc.file.length();
        s += n >= 1048576 ? String.format(Locale.ROOT, "%.1f MB", n / 1048576f) : Math.max(1, n / 1024) + " KB";
        if (sc.file != null) {
            long days = (System.currentTimeMillis() - sc.file.lastModified()) / 86400000L;
            s += " · " + (days <= 0 ? "today" : days == 1 ? "yesterday" : days < 60 ? days + " days ago" : days / 30 + " months ago");
        }
        return s;
    }

    /** The ad blocker: on/off, its lists, update now. */
    private void filterListsDialog() {
        boolean on = prefs.getBoolean("block", true);
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Ad blocker");
        LinearLayout row = sheetRow(box, R.drawable.ic_b_shield, on ? "On" : "Off",
                FilterLists.size() > 0 ? String.format(Locale.ROOT, "%,d ad and tracker sites blocked, plus pop-ups", FilterLists.size()) : "Reading the lists…", null, null, true, true);
        android.widget.Switch sw = new android.widget.Switch(this);
        sw.setChecked(on);
        sw.setOnCheckedChangeListener((v, checked) -> {
            prefs.edit().putBoolean("block", checked).apply();
            Toast.makeText(this, checked ? "Ad blocker on" : "Ad blocker off", Toast.LENGTH_SHORT).show();
            updateShield();
            web.reload();
            d.dismiss();
        });
        row.addView(sw);
        StringBuilder lists = new StringBuilder();
        for (String[] l : FilterLists.LISTS) lists.append(lists.length() == 0 ? "" : "\n").append("• ").append(l[0]);
        sheetRow(box, R.drawable.ic_b_refresh, "Update the lists now", "Updated by themselves every week", null, v -> {
            d.dismiss();
            Toast.makeText(this, "Updating the filter lists…", Toast.LENGTH_SHORT).show();
            FilterLists.updateNow(this, () -> runOnUiThread(() ->
                    Toast.makeText(this, String.format(Locale.ROOT, "Filter lists updated: %,d sites", FilterLists.size()), Toast.LENGTH_LONG).show()));
        }, true, false);
        sheetRow(box, R.drawable.ic_b_extension, "Lists in use", lists.toString(), null, null, false, false);
        sheetRow(box, R.drawable.ic_b_settings, "Allow ads on one site", "Tap the shield in the address bar on that site", null, null, false, true);
        showSheet(d, box);
    }

    // ----- The user scripts' native side (GM_* calls that a page cannot do itself) -----

    private final GmBridge gm = new GmBridge();

    /** Called from scripts in any frame; every call carries the secret only scripts have. */
    private final class GmBridge {
        private android.content.SharedPreferences valuesPrefs;

        /** Opened on first use (the activity has no context yet while it is being made). */
        private android.content.SharedPreferences values() {
            if (valuesPrefs == null) valuesPrefs = getSharedPreferences("gm_values", MODE_PRIVATE);
            return valuesPrefs;
        }
        private final java.util.Map<String, String> results = new java.util.concurrent.ConcurrentHashMap<>();
        private final java.util.Map<String, java.net.HttpURLConnection> open = new java.util.concurrent.ConcurrentHashMap<>();
        private final java.util.concurrent.atomic.AtomicLong ids = new java.util.concurrent.atomic.AtomicLong();
        /** Menu commands of the shown page: id → (script, caption). */
        final java.util.LinkedHashMap<String, String[]> menus = new java.util.LinkedHashMap<>();

        private boolean ok(String t) {
            return UserScripts.TOKEN.equals(t);
        }

        synchronized void clearMenus() {
            menus.clear();
        }

        synchronized List<String[]> menuList() {
            List<String[]> out = new ArrayList<>();
            for (java.util.Map.Entry<String, String[]> e : menus.entrySet()) out.add(new String[]{e.getKey(), e.getValue()[0], e.getValue()[1]});
            return out;
        }

        private org.json.JSONObject store(String script) {
            try {
                return new org.json.JSONObject(values().getString(script, "{}"));
            } catch (Exception e) {
                return new org.json.JSONObject();
            }
        }

        @android.webkit.JavascriptInterface
        public String getValue(String t, String script, String key) {
            if (!ok(t)) return null;
            synchronized (this) {
                org.json.JSONObject o = store(script);
                return o.has(key) ? o.optString(key, null) : null;
            }
        }

        @android.webkit.JavascriptInterface
        public void setValue(String t, String script, String key, String json) {
            if (!ok(t)) return;
            synchronized (this) {
                org.json.JSONObject o = store(script);
                try {
                    o.put(key, json);
                } catch (Exception ignored) {
                }
                values().edit().putString(script, o.toString()).apply();
            }
        }

        @android.webkit.JavascriptInterface
        public void deleteValue(String t, String script, String key) {
            if (!ok(t)) return;
            synchronized (this) {
                org.json.JSONObject o = store(script);
                o.remove(key);
                values().edit().putString(script, o.toString()).apply();
            }
        }

        @android.webkit.JavascriptInterface
        public String listValues(String t, String script) {
            if (!ok(t)) return "[]";
            synchronized (this) {
                org.json.JSONArray a = new org.json.JSONArray();
                java.util.Iterator<String> it = store(script).keys();
                while (it.hasNext()) a.put(it.next());
                return a.toString();
            }
        }

        @android.webkit.JavascriptInterface
        public void openTab(String t, String url, boolean background) {
            if (!ok(t) || url == null || !(url.startsWith("http://") || url.startsWith("https://"))) return;
            runOnUiThread(() -> newTab(url, !background));
        }

        @android.webkit.JavascriptInterface
        public void clipboard(String t, String text) {
            if (!ok(t)) return;
            runOnUiThread(() -> {
                android.content.ClipboardManager cm = (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                if (cm != null) cm.setPrimaryClip(android.content.ClipData.newPlainText("text", text));
            });
        }

        @android.webkit.JavascriptInterface
        public void notify(String t, String title, String text) {
            if (!ok(t)) return;
            runOnUiThread(() -> Toast.makeText(BrowserActivity.this, title + (text.isEmpty() ? "" : ": " + text), Toast.LENGTH_LONG).show());
        }

        @android.webkit.JavascriptInterface
        public void download(String t, String url, String name) {
            if (!ok(t) || url == null || !url.startsWith("http")) return;
            runOnUiThread(() -> handOver(url, name == null || name.isEmpty() ? Uri.parse(url).getLastPathSegment() : name));
        }

        @android.webkit.JavascriptInterface
        public String resource(String t, String script, String name, boolean asUrl) {
            if (!ok(t)) return null;
            UserScripts.Script s = UserScripts.byId(BrowserActivity.this, script);
            if (s == null) return null;
            for (String[] r : s.resources) {
                if (!r[0].equals(name)) continue;
                File f = UserScripts.cached(BrowserActivity.this, r[1]);
                try {
                    byte[] data = java.nio.file.Files.readAllBytes(f.toPath());
                    if (!asUrl) return new String(data, java.nio.charset.StandardCharsets.UTF_8);
                    String type = java.net.URLConnection.guessContentTypeFromName(Uri.parse(r[1]).getLastPathSegment());
                    return "data:" + (type == null ? "application/octet-stream" : type) + ";base64," + android.util.Base64.encodeToString(data, android.util.Base64.NO_WRAP);
                } catch (Exception e) {
                    return null;
                }
            }
            return null;
        }

        @android.webkit.JavascriptInterface
        public void menuAdd(String t, String script, String id, String caption) {
            if (!ok(t)) return;
            synchronized (this) {
                UserScripts.Script s = UserScripts.byId(BrowserActivity.this, script);
                menus.put(id, new String[]{s == null ? script : s.name, caption});
            }
        }

        @android.webkit.JavascriptInterface
        public void menuRemove(String t, String id) {
            if (!ok(t)) return;
            synchronized (this) {
                menus.remove(id);
            }
        }

        @android.webkit.JavascriptInterface
        public String xhrStart(String t, String script, String json) {
            String id = "x" + ids.incrementAndGet();
            if (!ok(t)) {
                results.put(id, "{\"error\":\"refused\"}");
                return id;
            }
            new Thread(() -> results.put(id, request(id, script, json))).start();
            return id;
        }

        @android.webkit.JavascriptInterface
        public String xhrPoll(String t, String id) {
            if (!ok(t)) return "{\"error\":\"refused\"}";
            String r = results.remove(id);
            return r == null ? "" : r;
        }

        @android.webkit.JavascriptInterface
        public void xhrAbort(String t, String id) {
            if (!ok(t)) return;
            java.net.HttpURLConnection c = open.remove(id);
            if (c != null) c.disconnect();
        }

        /** GM_xmlhttpRequest done by the app: any site (within the script's @connect), with the browser's cookies. */
        private String request(String id, String script, String json) {
            try {
                org.json.JSONObject o = new org.json.JSONObject(json);
                String url = o.getString("url");
                Uri u = Uri.parse(url);
                if (!"http".equals(u.getScheme()) && !"https".equals(u.getScheme())) return err("only http and https links");
                UserScripts.Script s = UserScripts.byId(BrowserActivity.this, script);
                String pageHost = Uri.parse(o.optString("page")).getHost();
                if (s != null && !UserScripts.mayConnect(s, u.getHost(), pageHost))
                    return err("this script may not connect to " + u.getHost() + " (not in its @connect list)");
                java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(url).openConnection();
                open.put(id, c);
                String method = o.optString("method", "GET");
                c.setRequestMethod(method);
                int timeout = o.optInt("timeout", 0);
                c.setConnectTimeout(timeout > 0 ? timeout : 20000);
                c.setReadTimeout(timeout > 0 ? timeout : 60000);
                c.setInstanceFollowRedirects(true);
                String ua = agent == null || agent.isEmpty() ? android.webkit.WebSettings.getDefaultUserAgent(BrowserActivity.this) : agent;
                c.setRequestProperty("User-Agent", ua);
                if (!o.optBoolean("anonymous")) {
                    String cookie = CookieManager.getInstance().getCookie(url);
                    if (cookie != null && !cookie.isEmpty()) c.setRequestProperty("Cookie", cookie);
                }
                org.json.JSONObject h = o.optJSONObject("headers");
                if (h != null) {
                    java.util.Iterator<String> it = h.keys();
                    while (it.hasNext()) {
                        String k = it.next();
                        c.setRequestProperty(k, h.optString(k));
                    }
                }
                String data = o.isNull("data") ? null : o.optString("data", null);
                if (data != null && !method.equals("GET") && !method.equals("HEAD")) {
                    c.setDoOutput(true);
                    try (java.io.OutputStream out = c.getOutputStream()) {
                        out.write(data.getBytes(java.nio.charset.StandardCharsets.UTF_8));
                    }
                }
                int status = c.getResponseCode();
                java.io.InputStream in = status >= 400 ? c.getErrorStream() : c.getInputStream();
                byte[] body = in == null ? new byte[0] : UserScripts.readAll(in, 50_000_000);
                StringBuilder heads = new StringBuilder();
                for (java.util.Map.Entry<String, List<String>> e : c.getHeaderFields().entrySet()) {
                    if (e.getKey() == null) continue;
                    for (String v : e.getValue()) heads.append(e.getKey().toLowerCase(Locale.ROOT)).append(": ").append(v).append("\r\n");
                }
                org.json.JSONObject r = new org.json.JSONObject()
                        .put("status", status).put("statusText", c.getResponseMessage() == null ? "" : c.getResponseMessage())
                        .put("headers", heads.toString()).put("finalUrl", c.getURL().toString())
                        .put("type", c.getContentType() == null ? "" : c.getContentType());
                if (o.optBoolean("binary")) r.put("b64", android.util.Base64.encodeToString(body, android.util.Base64.NO_WRAP));
                else r.put("text", new String(body, charsetOf(c.getContentType())));
                return r.toString();
            } catch (java.net.SocketTimeoutException e) {
                return "{\"error\":\"timed out\",\"timeout\":true}";
            } catch (Exception e) {
                return err(String.valueOf(e.getMessage()));
            } finally {
                open.remove(id);
            }
        }

        private String err(String m) {
            try {
                return new org.json.JSONObject().put("error", m).toString();
            } catch (Exception e) {
                return "{\"error\":\"failed\"}";
            }
        }

        private java.nio.charset.Charset charsetOf(String type) {
            if (type != null) {
                java.util.regex.Matcher m = java.util.regex.Pattern.compile("charset=([\\w-]+)", java.util.regex.Pattern.CASE_INSENSITIVE).matcher(type);
                if (m.find()) {
                    try {
                        return java.nio.charset.Charset.forName(m.group(1));
                    } catch (Exception ignored) {
                    }
                }
            }
            return java.nio.charset.StandardCharsets.UTF_8;
        }
    }

    /** The shown page's script commands (GM_registerMenuCommand), from the browser menu. */
    private void scriptCommandsSheet() {
        List<String[]> cmds = gm.menuList();
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Script commands");
        if (cmds.isEmpty()) note(box, "No script on this page has commands.");
        for (int i = 0; i < cmds.size(); i++) {
            String[] c = cmds.get(i);
            sheetRow(box, R.drawable.ic_b_code, c[2], c[1], null, v -> {
                d.dismiss();
                web.evaluateJavascript("window.__dcgmRun&&window.__dcgmRun(" + org.json.JSONObject.quote(c[0]) + ")", null);
            }, i == 0, i == cmds.size() - 1);
        }
        showSheet(d, box);
    }

    /** Script updates (@updateURL / @downloadURL): once a day by themselves, or now. */
    private void checkScriptUpdates(boolean now) {
        long last = prefs.getLong("scripts_checked", 0);
        if (!now && System.currentTimeMillis() - last < 24L * 3600_000L) return;
        prefs.edit().putLong("scripts_checked", System.currentTimeMillis()).apply();
        new Thread(() -> {
            List<String> updated = new ArrayList<>();
            int checked = 0;
            for (UserScripts.Script s : UserScripts.all(this)) {
                String meta = !s.updateURL.isEmpty() ? s.updateURL : s.downloadURL;
                if (meta.isEmpty() || !meta.startsWith("http")) continue;
                checked++;
                try {
                    UserScripts.Script remote = UserScripts.parse(fetchText(meta, ""));
                    if (remote == null || !UserScripts.newer(remote.version, s.version)) continue;
                    String src = s.downloadURL.isEmpty() || meta.equals(s.downloadURL) ? null : fetchText(s.downloadURL, "");
                    if (src == null) src = meta.endsWith(".meta.js") ? null : fetchText(meta, "");
                    if (src == null || UserScripts.parse(src) == null) continue;
                    boolean off = !s.enabled;
                    if (!s.file.getName().equals(UserScripts.save(this, src).getName())) s.file.delete();
                    if (off) new File(UserScripts.dir(this), s.file.getName() + ".off").createNewFile();
                    updated.add(s.name + " " + remote.version);
                } catch (Exception ignored) {
                }
            }
            int n = checked;
            runOnUiThread(() -> {
                if (!updated.isEmpty()) {
                    registerScriptsEverywhere();
                    Toast.makeText(this, "Updated: " + String.join(", ", updated), Toast.LENGTH_LONG).show();
                } else if (now) {
                    Toast.makeText(this, n == 0 ? "No script has an update address" : "All scripts are up to date", Toast.LENGTH_SHORT).show();
                }
            });
        }).start();
    }

    // ----- Script details, editor, errors, backup (like Tampermonkey's dashboard) -----

    /** Errors a script threw in pages, newest last (kept per script name). */
    private org.json.JSONArray errorsOf(String name) {
        try {
            return new org.json.JSONArray(prefs.getString("err:" + name, "[]"));
        } catch (Exception e) {
            return new org.json.JSONArray();
        }
    }

    /** Called from pages (any frame) when a user script throws. */
    private final class ScriptErrors {
        @android.webkit.JavascriptInterface
        public void error(String name, String message, String where) {
            if (name == null || message == null) return;
            synchronized (BrowserActivity.this) {
                org.json.JSONArray a = errorsOf(name);
                org.json.JSONArray out = new org.json.JSONArray();
                for (int i = Math.max(0, a.length() - 19); i < a.length(); i++) out.put(a.opt(i));
                try {
                    out.put(new org.json.JSONObject().put("t", System.currentTimeMillis())
                            .put("m", message.length() > 2000 ? message.substring(0, 2000) : message)
                            .put("u", where == null ? "" : (where.length() > 300 ? where.substring(0, 300) : where)));
                } catch (Exception ignored) {
                }
                prefs.edit().putString("err:" + name, out.toString()).apply();
            }
        }
    }

    private void scriptSheet(UserScripts.Script sc) {
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, sc.name);
        StringBuilder info = new StringBuilder();
        if (!sc.description.isEmpty()) info.append(sc.description).append("\n\n");
        info.append(scriptFacts(sc));
        info.append(sc.enabled ? " · on" : " · off");
        info.append(UserScripts.runsOn(sc, pageUrl) ? " · runs on this page" : "");
        note(box, info.toString());
        org.json.JSONArray errs = errorsOf(sc.name);
        sheetRow(box, R.drawable.ic_b_edit, "Edit the script", "Change its code, with colours", null, v -> {
            d.dismiss();
            editScript(sc);
        }, true, false);
        sheetRow(box, R.drawable.ic_b_warning, "Errors", errs.length() == 0 ? "No errors so far" : errs.length() + " recent: tap to see them",
                null, errs.length() == 0 ? null : v -> {
                    d.dismiss();
                    errorsSheet(sc);
                }, false, false);
        sheetRow(box, R.drawable.ic_b_share, "Share the script", "Send its code to another app", null, v -> {
            d.dismiss();
            startActivity(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain")
                    .putExtra(Intent.EXTRA_SUBJECT, sc.file.getName()).putExtra(Intent.EXTRA_TEXT, sc.source == null ? "" : sc.source), "Share " + sc.name));
        }, false, false);
        sheetRow(box, R.drawable.ic_b_delete, "Delete", "Remove this script", null, v -> new AlertDialog.Builder(this)
                .setTitle("Delete \"" + sc.name + "\"?")
                .setPositiveButton("Delete", (d2, w2) -> {
                    sc.file.delete();
                    new File(sc.file.getPath() + ".off").delete();
                    prefs.edit().remove("err:" + sc.name).apply();
                    UserScripts.changed();
                    registerScriptsEverywhere();
                    d.dismiss();
                    web.reload();
                })
                .setNegativeButton("Cancel", null).show(), false, true);
        showSheet(d, box);
    }

    private void errorsSheet(UserScripts.Script sc) {
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Errors: " + sc.name);
        org.json.JSONArray errs = errorsOf(sc.name);
        java.text.DateFormat f = java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT, java.text.DateFormat.SHORT);
        for (int i = errs.length() - 1; i >= 0; i--) {
            org.json.JSONObject e = errs.optJSONObject(i);
            if (e == null) continue;
            TextView t = new TextView(this);
            t.setText(f.format(new java.util.Date(e.optLong("t"))) + " · " + hostOf(e.optString("u")) + "\n" + e.optString("m"));
            t.setTextColor(FG);
            t.setTypeface(Typeface.MONOSPACE);
            t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
            t.setTextIsSelectable(true);
            t.setPadding(dp(14), dp(12), dp(14), dp(12));
            t.setBackground(round(Color.rgb(0x26, 0x2A, 0x33), 14));
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT);
            lp.setMargins(0, 0, 0, dp(8));
            box.addView(t, lp);
        }
        sheetRow(box, R.drawable.ic_b_close, "Clear the errors", null, null, v -> {
            prefs.edit().remove("err:" + sc.name).apply();
            d.dismiss();
        }, true, true);
        showSheet(d, box);
    }

    private static final java.util.regex.Pattern JS_TOKENS = java.util.regex.Pattern.compile(
            "(//[^\\n]*|/\\*[\\s\\S]*?\\*/)|(\"(?:\\\\.|[^\"\\\\\\n])*\"|'(?:\\\\.|[^'\\\\\\n])*'|`(?:\\\\.|[^`\\\\])*`)"
                    + "|\\b(function|return|var|let|const|if|else|for|while|do|switch|case|break|continue|new|try|catch|finally|throw|typeof|instanceof|in|of|async|await|class|extends|this|null|undefined|true|false)\\b"
                    + "|\\b(\\d+(?:\\.\\d+)?)\\b");

    /** Colours for JavaScript: comments grey, strings green, keywords purple, numbers orange. */
    private static void colour(android.text.Editable e) {
        for (android.text.style.ForegroundColorSpan sp : e.getSpans(0, e.length(), android.text.style.ForegroundColorSpan.class)) e.removeSpan(sp);
        if (e.length() > 400_000) return;
        java.util.regex.Matcher m = JS_TOKENS.matcher(e);
        int[] colours = {0, 0xFF7F8C98, 0xFF98C379, 0xFFC678DD, 0xFFD19A66};
        while (m.find()) {
            for (int g = 1; g <= 4; g++) {
                if (m.group(g) != null) {
                    e.setSpan(new android.text.style.ForegroundColorSpan(colours[g]), m.start(), m.end(), android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE);
                    break;
                }
            }
        }
    }

    /** Full-screen editor; {@code sc} null = a new script. */
    /** A small chip button for the editor's tool rows. */
    private TextView chip(String text, View.OnClickListener click) {
        TextView c = new TextView(this);
        c.setText(text);
        c.setTextColor(FG);
        c.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        c.setGravity(Gravity.CENTER);
        c.setMinWidth(dp(40));
        c.setPadding(dp(12), dp(8), dp(12), dp(8));
        c.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 16));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT);
        lp.setMargins(dp(3), dp(4), dp(3), dp(4));
        c.setLayoutParams(lp);
        c.setOnClickListener(click);
        return c;
    }

    private void editScript(UserScripts.Script sc) {
        android.app.Dialog d = new android.app.Dialog(this, android.R.style.Theme_Black_NoTitleBar);
        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);
        root.setBackgroundColor(Color.rgb(0x15, 0x17, 0x1C));
        // ---- top bar ----
        LinearLayout bar = new LinearLayout(this);
        bar.setGravity(Gravity.CENTER_VERTICAL);
        bar.setPadding(dp(6), dp(8), dp(10), dp(4));
        android.widget.ImageView back = icon(R.drawable.ic_b_back, FG, 24);
        bar.addView(back, new LinearLayout.LayoutParams(dp(48), dp(48)));
        LinearLayout titles = new LinearLayout(this);
        titles.setOrientation(LinearLayout.VERTICAL);
        TextView title = new TextView(this);
        title.setText(sc == null ? "New script" : sc.name);
        title.setTextColor(FG);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 17);
        title.setSingleLine(true);
        title.setEllipsize(android.text.TextUtils.TruncateAt.END);
        titles.addView(title);
        TextView status = new TextView(this);
        status.setTextColor(DIM);
        status.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        titles.addView(status);
        bar.addView(titles, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        TextView save = new TextView(this);
        save.setText("Save");
        save.setTextColor(Color.WHITE);
        save.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        save.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        save.setPadding(dp(20), dp(10), dp(20), dp(10));
        save.setBackground(round(Color.rgb(0x25, 0x63, 0xEB), 22));
        bar.addView(save);
        root.addView(bar);
        // ---- tools row ----
        LinearLayout tools = new LinearLayout(this);
        tools.setPadding(dp(8), 0, dp(8), dp(4));
        tools.setOrientation(LinearLayout.VERTICAL);
        LinearLayout top = new LinearLayout(this), all = new LinearLayout(this);
        tools.addView(top);
        tools.addView(all);
        root.addView(tools);
        // ---- find bar (hidden until Find) ----
        LinearLayout findBar = new LinearLayout(this);
        findBar.setOrientation(LinearLayout.VERTICAL);
        findBar.setPadding(dp(10), dp(4), dp(10), dp(6));
        findBar.setBackgroundColor(Color.rgb(0x1C, 0x1F, 0x26));
        findBar.setVisibility(View.GONE);
        LinearLayout fr1 = new LinearLayout(this);
        fr1.setGravity(Gravity.CENTER_VERTICAL);
        EditText q = new EditText(this);
        q.setHint("Find");
        q.setSingleLine(true);
        q.setTextColor(FG);
        q.setHintTextColor(DIM);
        q.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        q.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 12));
        q.setPadding(dp(12), dp(8), dp(12), dp(8));
        fr1.addView(q, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        TextView count = new TextView(this);
        count.setTextColor(DIM);
        count.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
        count.setPadding(dp(8), 0, dp(4), 0);
        fr1.addView(count);
        findBar.addView(fr1);
        LinearLayout fr2 = new LinearLayout(this);
        fr2.setGravity(Gravity.CENTER_VERTICAL);
        fr2.setPadding(0, dp(6), 0, 0);
        EditText rep = new EditText(this);
        rep.setHint("Replace with");
        rep.setSingleLine(true);
        rep.setTextColor(FG);
        rep.setHintTextColor(DIM);
        rep.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
        rep.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 12));
        rep.setPadding(dp(12), dp(8), dp(12), dp(8));
        fr2.addView(rep, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        findBar.addView(fr2);
        LinearLayout fr3 = new LinearLayout(this);
        fr3.setPadding(0, dp(4), 0, 0);
        findBar.addView(fr3);
        root.addView(findBar);
        // ---- code with line numbers ----
        float[] size = {prefs.getFloat("editor_size", 12.5f)};
        boolean[] wrap = {prefs.getBoolean("editor_wrap", false)};
        TextView gutter = new TextView(this);
        gutter.setTypeface(Typeface.MONOSPACE);
        gutter.setTextColor(Color.rgb(0x5C, 0x63, 0x70));
        gutter.setGravity(Gravity.END);
        gutter.setPadding(dp(6), dp(8), dp(6), dp(24));
        gutter.setBackgroundColor(Color.rgb(0x18, 0x1B, 0x21));
        EditText code = new EditText(this);
        code.setTypeface(Typeface.MONOSPACE);
        code.setTextColor(Color.rgb(0xE6, 0xE8, 0xEC));
        code.setGravity(Gravity.TOP | Gravity.START);
        code.setBackgroundColor(Color.TRANSPARENT);
        code.setPadding(dp(10), dp(8), dp(12), dp(24));
        code.setInputType(android.text.InputType.TYPE_CLASS_TEXT | android.text.InputType.TYPE_TEXT_FLAG_MULTI_LINE | android.text.InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
        String start = sc != null && sc.source != null ? sc.source
                : "// ==UserScript==\n// @name         My script\n// @version      1.0\n// @match        *://*/*\n// @run-at       document-idle\n// @grant        none\n// ==/UserScript==\n\n(function () {\n  'use strict';\n\n})();\n";
        code.setText(start);
        colour(code.getText());
        LinearLayout rowBox = new LinearLayout(this);
        rowBox.addView(gutter, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.MATCH_PARENT));
        android.widget.HorizontalScrollView hs = new android.widget.HorizontalScrollView(this);
        hs.setFillViewport(true);
        hs.addView(code, new ViewGroup.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        rowBox.addView(hs, new LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1));
        android.widget.ScrollView sv = new android.widget.ScrollView(this);
        sv.setFillViewport(true);
        sv.addView(rowBox, new ViewGroup.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.WRAP_CONTENT));
        root.addView(sv, new LinearLayout.LayoutParams(ViewGroup.LayoutParams.MATCH_PARENT, 0, 1));
        // ---- key row ----
        LinearLayout keys = new LinearLayout(this);
        keys.setPadding(dp(6), dp(2), dp(6), dp(2));
        keys.setBackgroundColor(Color.rgb(0x1C, 0x1F, 0x26));
        android.widget.HorizontalScrollView keyScroll = new android.widget.HorizontalScrollView(this);
        keyScroll.setHorizontalScrollBarEnabled(false);
        keyScroll.addView(keys);
        root.addView(keyScroll);
        for (String k : new String[]{"Tab", "{", "}", "(", ")", "[", "]", ";", "'", "\"", "`", "=", "=>", "/", "<", ">", "!", "&", "|", "$", ".", ","}) {
            keys.addView(chip(k, v -> {
                int a0 = Math.max(code.getSelectionStart(), 0), b0 = Math.max(code.getSelectionEnd(), 0);
                code.getText().replace(Math.min(a0, b0), Math.max(a0, b0), k.equals("Tab") ? "  " : k);
            }));
        }
        // ---- behaviour ----
        Runnable[] applyLayout = new Runnable[1];
        Runnable numbers = () -> {
            if (wrap[0]) return;
            int n = 1;
            CharSequence t = code.getText();
            for (int i = 0; i < t.length(); i++) if (t.charAt(i) == '\n') n++;
            StringBuilder b2 = new StringBuilder();
            for (int i = 1; i <= n; i++) b2.append(i).append(i < n ? "\n" : "");
            gutter.setText(b2);
        };
        applyLayout[0] = () -> {
            code.setTextSize(TypedValue.COMPLEX_UNIT_SP, size[0]);
            gutter.setTextSize(TypedValue.COMPLEX_UNIT_SP, size[0]);
            gutter.setVisibility(wrap[0] ? View.GONE : View.VISIBLE);
            code.setHorizontallyScrolling(!wrap[0]);
            ViewGroup.LayoutParams lp = code.getLayoutParams();
            lp.width = wrap[0] ? sv.getWidth() > 0 ? sv.getWidth() : getResources().getDisplayMetrics().widthPixels : ViewGroup.LayoutParams.WRAP_CONTENT;
            code.setLayoutParams(lp);
            code.setMinWidth(getResources().getDisplayMetrics().widthPixels - dp(50));
            numbers.run();
        };
        Runnable where = () -> {
            int at = Math.max(code.getSelectionStart(), 0);
            CharSequence t = code.getText();
            int line = 1, col = 1;
            for (int i = 0; i < at && i < t.length(); i++) {
                if (t.charAt(i) == '\n') { line++; col = 1; } else col++;
            }
            status.setText("Line " + line + ", column " + col);
        };
        // Undo / redo: snapshots after a short pause in typing.
        java.util.ArrayList<String> undo = new java.util.ArrayList<>();
        java.util.ArrayList<String> redo = new java.util.ArrayList<>();
        undo.add(start);
        boolean[] restoring = {false};
        android.os.Handler h = new android.os.Handler(android.os.Looper.getMainLooper());
        Runnable snapshot = () -> {
            String now = code.getText().toString();
            if (!undo.get(undo.size() - 1).equals(now)) {
                undo.add(now);
                if (undo.size() > 200) undo.remove(0);
                redo.clear();
            }
        };
        Runnable recolour = () -> colour(code.getText());
        code.addTextChangedListener(new android.text.TextWatcher() {
            public void beforeTextChanged(CharSequence c, int a1, int b1, int n1) {}
            public void onTextChanged(CharSequence c, int a1, int b1, int n1) {}
            public void afterTextChanged(android.text.Editable e) {
                h.removeCallbacks(recolour);
                h.postDelayed(recolour, 400);
                numbers.run();
                if (!restoring[0]) {
                    h.removeCallbacks(snapshot);
                    h.postDelayed(snapshot, 700);
                }
            }
        });
        code.setAccessibilityDelegate(new View.AccessibilityDelegate() {
            @Override
            public void sendAccessibilityEvent(View host, int type) {
                super.sendAccessibilityEvent(host, type);
                if (type == android.view.accessibility.AccessibilityEvent.TYPE_VIEW_TEXT_SELECTION_CHANGED) where.run();
            }
        });
        java.util.function.Consumer<String> restore = text -> {
            restoring[0] = true;
            int at = Math.min(code.getSelectionStart(), text.length());
            code.setText(text);
            code.setSelection(Math.max(0, at));
            colour(code.getText());
            restoring[0] = false;
        };
        // Find.
        int[] hit = {-1};
        Runnable[] findNext = new Runnable[1];
        java.util.function.IntFunction<Boolean> findFrom = from -> {
            String needle = q.getText().toString();
            if (needle.isEmpty()) { count.setText(""); return false; }
            String hay = code.getText().toString();
            String hl = hay.toLowerCase(Locale.ROOT), nl = needle.toLowerCase(Locale.ROOT);
            int total = 0;
            for (int i = hl.indexOf(nl); i >= 0; i = hl.indexOf(nl, i + Math.max(1, nl.length()))) total++;
            int i = hl.indexOf(nl, Math.max(0, from));
            if (i < 0) i = hl.indexOf(nl);
            if (i < 0) { count.setText("0 found"); return false; }
            int k = 0;
            for (int j = hl.indexOf(nl); j >= 0 && j <= i; j = hl.indexOf(nl, j + Math.max(1, nl.length()))) k++;
            count.setText(k + " of " + total);
            hit[0] = i;
            code.requestFocus();
            code.setSelection(i, i + needle.length());
            return true;
        };
        findNext[0] = () -> findFrom.apply(hit[0] < 0 ? code.getSelectionStart() : hit[0] + 1);
        q.addTextChangedListener(new android.text.TextWatcher() {
            public void beforeTextChanged(CharSequence c, int a1, int b1, int n1) {}
            public void onTextChanged(CharSequence c, int a1, int b1, int n1) {}
            public void afterTextChanged(android.text.Editable e) { hit[0] = -1; findFrom.apply(0); q.requestFocus(); }
        });
        fr3.addView(chip("Previous", v -> {
            String needle = q.getText().toString().toLowerCase(Locale.ROOT);
            if (needle.isEmpty()) return;
            String hl = code.getText().toString().toLowerCase(Locale.ROOT);
            int i = hl.lastIndexOf(needle, Math.max(0, hit[0] - 1));
            if (i < 0) i = hl.lastIndexOf(needle);
            if (i >= 0) findFrom.apply(i);
        }));
        fr3.addView(chip("Next", v -> findNext[0].run()));
        fr3.addView(chip("Replace", v -> {
            String needle = q.getText().toString();
            int a0 = code.getSelectionStart(), b0 = code.getSelectionEnd();
            if (!needle.isEmpty() && b0 - a0 == needle.length() && code.getText().toString().substring(a0, b0).equalsIgnoreCase(needle)) {
                code.getText().replace(a0, b0, rep.getText().toString());
            }
            findNext[0].run();
        }));
        fr3.addView(chip("Replace all", v -> {
            String needle = q.getText().toString();
            if (needle.isEmpty()) return;
            String text = code.getText().toString();
            String out = java.util.regex.Pattern.compile(java.util.regex.Pattern.quote(needle), java.util.regex.Pattern.CASE_INSENSITIVE)
                    .matcher(text).replaceAll(java.util.regex.Matcher.quoteReplacement(rep.getText().toString()));
            if (!out.equals(text)) {
                snapshot.run();
                restore.accept(out);
                snapshot.run();
            }
            Toast.makeText(this, "Replaced", Toast.LENGTH_SHORT).show();
        }));
        // Tool chips.
        editTool(top, R.drawable.ic_b_undo, "Undo", v -> {
            snapshot.run();
            if (undo.size() > 1) {
                redo.add(undo.remove(undo.size() - 1));
                restore.accept(undo.get(undo.size() - 1));
            }
        });
        editTool(top, R.drawable.ic_b_redo, "Redo", v -> {
            if (!redo.isEmpty()) {
                String t = redo.remove(redo.size() - 1);
                undo.add(t);
                restore.accept(t);
            }
        });
        editTool(top, R.drawable.ic_b_search, "Find", v -> {
            boolean show = findBar.getVisibility() != View.VISIBLE;
            findBar.setVisibility(show ? View.VISIBLE : View.GONE);
            if (show) q.requestFocus();
        });
        editTool(top, R.drawable.ic_b_check, "Check", v -> checkSyntax(code.getText().toString(), (msg, line) -> {
            if (line <= 0) {
                Toast.makeText(this, msg, Toast.LENGTH_SHORT).show();
                return;
            }
            new AlertDialog.Builder(this).setTitle("Line " + line).setMessage(msg)
                    .setPositiveButton("Go to line", (dd, w) -> goToLine(code, sv, line)).setNegativeButton("Close", null).show();
        }));
        // The whole script at once; Undo brings any of it back.
        java.util.function.Consumer<String> replaceAll = t -> {
            snapshot.run();
            restore.accept(t);
            snapshot.run();
        };
        android.content.ClipboardManager clip = (android.content.ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
        editTool(all, R.drawable.ic_b_copy, "Copy all", v -> {
            clip.setPrimaryClip(android.content.ClipData.newPlainText("script", code.getText().toString()));
            Toast.makeText(this, "Script copied", Toast.LENGTH_SHORT).show();
        });
        editTool(all, R.drawable.ic_b_paste, "Paste all", v -> {
            android.content.ClipData c = clip.getPrimaryClip();
            CharSequence t = c == null || c.getItemCount() == 0 ? null : c.getItemAt(0).coerceToText(this);
            if (t == null || t.length() == 0) {
                Toast.makeText(this, "Nothing is copied", Toast.LENGTH_SHORT).show();
                return;
            }
            replaceAll.accept(t.toString().replace("\r\n", "\n"));
            Toast.makeText(this, "Replaced with the copied text. Undo brings the old one back.", Toast.LENGTH_SHORT).show();
        });
        editTool(all, R.drawable.ic_b_delete, "Clear all", v -> {
            replaceAll.accept("");
            Toast.makeText(this, "Cleared. Undo brings it back.", Toast.LENGTH_SHORT).show();
        });
        editTool(all, R.drawable.ic_b_select, "Select all", v -> {
            code.requestFocus();
            code.selectAll();
        });
        Runnable saveView = () -> {
            prefs.edit().putBoolean("editor_wrap", wrap[0]).putFloat("editor_size", size[0]).apply();
            applyLayout[0].run();
        };
        editTool(top, R.drawable.ic_b_more, "More", v -> {
            LinearLayout box = new LinearLayout(this);
            android.app.Dialog m = sheet(box, "Editor");
            note(box, "Lines");
            sheetRow(box, R.drawable.ic_b_code, "Comment or uncomment", "The line, or the lines selected", null, x -> {
                m.dismiss();
                snapshot.run();
                int[] r = lineRange(code);
                String part = code.getText().subSequence(r[0], r[1]).toString();
                String[] lines = part.split("\n", -1);
                boolean allOff = true;
                for (String l : lines) if (!l.trim().isEmpty() && !l.trim().startsWith("//")) allOff = false;
                StringBuilder o = new StringBuilder();
                for (int i = 0; i < lines.length; i++) {
                    String l = lines[i];
                    if (allOff) l = l.replaceFirst("// ?", "");
                    else if (!l.trim().isEmpty()) l = "// " + l;
                    o.append(i > 0 ? "\n" : "").append(l);
                }
                code.getText().replace(r[0], r[1], o);
                snapshot.run();
            }, true, false);
            sheetRow(box, R.drawable.ic_b_copy, "Copy the line down", null, null, x -> {
                m.dismiss();
                snapshot.run();
                int[] r = lineRange(code);
                code.getText().insert(r[1], "\n" + code.getText().subSequence(r[0], r[1]));
                snapshot.run();
            }, false, false);
            sheetRow(box, R.drawable.ic_b_delete, "Delete the line", null, null, x -> {
                m.dismiss();
                snapshot.run();
                int[] r = lineRange(code);
                int len = code.getText().length();
                if (r[1] < len) code.getText().delete(r[0], r[1] + 1);
                else code.getText().delete(Math.max(0, r[0] - 1), r[1]);
                snapshot.run();
            }, false, true);
            note(box, "Go to");
            LinearLayout g = pairRow(box);
            g.addView(tile(R.drawable.ic_b_up, "Top", x -> { m.dismiss(); sv.scrollTo(0, 0); code.setSelection(0); }));
            g.addView(tile(R.drawable.ic_b_down, "End", x -> { m.dismiss(); code.setSelection(code.getText().length()); sv.post(() -> sv.fullScroll(View.FOCUS_DOWN)); }));
            g.addView(tile(R.drawable.ic_b_search, "Line…", x -> {
                m.dismiss();
                EditText n = new EditText(this);
                n.setInputType(android.text.InputType.TYPE_CLASS_NUMBER);
                new AlertDialog.Builder(this).setTitle("Go to line").setView(n).setPositiveButton("Go", (dd, w) -> {
                    try { goToLine(code, sv, Integer.parseInt(n.getText().toString().trim())); } catch (Exception ignored) {}
                }).setNegativeButton("Cancel", null).show();
            }));
            note(box, "View").setPadding(dp(6), dp(14), dp(6), dp(4));
            LinearLayout z = new LinearLayout(this);
            z.addView(sheetButton("A−", Color.rgb(0x2A, 0x2E, 0x37), FG, x -> { size[0] = Math.max(9f, size[0] - 1f); saveView.run(); }), sheetButtonAt(0));
            z.addView(sheetButton("A+", Color.rgb(0x2A, 0x2E, 0x37), FG, x -> { size[0] = Math.min(22f, size[0] + 1f); saveView.run(); }), sheetButtonAt(8));
            z.addView(sheetButton(wrap[0] ? "Wrap: on" : "Wrap: off", wrap[0] ? ACCENT : Color.rgb(0x2A, 0x2E, 0x37), wrap[0] ? Color.WHITE : FG, x -> { m.dismiss(); wrap[0] = !wrap[0]; saveView.run(); }), sheetButtonAt(8));
            box.addView(z);
            showSheet(m, box);
        });
        sv.post(applyLayout[0]);
        where.run();
        back.setOnClickListener(v -> {
            if (code.getText().toString().equals(start)) { d.dismiss(); return; }
            new AlertDialog.Builder(this).setTitle("Leave without saving?")
                    .setPositiveButton("Leave", (a1, b1) -> d.dismiss()).setNegativeButton("Keep editing", null).show();
        });
        save.setOnClickListener(v -> {
            String text = code.getText().toString();
            UserScripts.Script parsed = UserScripts.parse(text);
            if (parsed == null) {
                Toast.makeText(this, "The script needs its ==UserScript== header", Toast.LENGTH_LONG).show();
                return;
            }
            try {
                boolean off = sc != null && !sc.enabled;
                if (sc != null && !parsed.name.equals(sc.name)) {
                    sc.file.delete();
                    new File(sc.file.getPath() + ".off").delete();
                }
                File f = UserScripts.save(this, text);
                if (off) new File(f.getPath() + ".off").createNewFile();
                registerScriptsEverywhere();
                Toast.makeText(this, "Saved: " + parsed.name, Toast.LENGTH_SHORT).show();
                d.dismiss();
                web.reload();
            } catch (Exception e) {
                Toast.makeText(this, "Couldn't save it: " + e.getMessage(), Toast.LENGTH_LONG).show();
            }
        });
        d.setContentView(root);
        android.view.Window w = d.getWindow();
        if (w != null) w.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
        d.show();
    }

    /** An editor button: its icon over its name, an equal share of the row. */
    private void editTool(LinearLayout row, int res, String label, View.OnClickListener click) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setGravity(Gravity.CENTER);
        b.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 14));
        b.addView(icon(res, FG, 20), new LinearLayout.LayoutParams(dp(20), dp(20)));
        TextView t = new TextView(this);
        t.setText(label);
        t.setTextColor(DIM);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        t.setPadding(0, dp(2), 0, 0);
        b.addView(t);
        b.setContentDescription(label);
        b.setOnClickListener(click);
        LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(0, dp(50), 1);
        l.setMargins(dp(3), dp(3), dp(3), dp(3));
        row.addView(b, l);
    }

    /** Start and end of the whole lines the cursor or selection touches. */
    private static int[] lineRange(EditText code) {
        String t = code.getText().toString();
        int a = Math.max(0, Math.min(code.getSelectionStart(), code.getSelectionEnd()));
        int b = Math.max(0, Math.max(code.getSelectionStart(), code.getSelectionEnd()));
        int s = a == 0 ? 0 : t.lastIndexOf('\n', a - 1) + 1;
        int e = t.indexOf('\n', b);
        return new int[]{s, e < 0 ? t.length() : e};
    }

    private void goToLine(EditText code, android.widget.ScrollView sv, int line) {
        CharSequence t = code.getText();
        int at = 0, n = 1;
        while (n < line && at < t.length()) {
            if (t.charAt(at) == '\n') n++;
            at++;
        }
        code.requestFocus();
        code.setSelection(Math.min(at, t.length()));
        android.text.Layout l = code.getLayout();
        if (l != null) {
            int y = l.getLineTop(l.getLineForOffset(at));
            sv.post(() -> sv.smoothScrollTo(0, Math.max(0, y - dp(80))));
        }
    }

    /** Parses the script in a blank page (not run: it sits in an if (false) block) and reports the first syntax error and its line. */
    private void checkSyntax(String src, java.util.function.BiConsumer<String, Integer> done) {
        WebView v = new WebView(this);
        v.getSettings().setJavaScriptEnabled(true);
        boolean[] answered = {false};
        Object bridge = new Object() {
            @android.webkit.JavascriptInterface
            public void r(String msg, int line) {
                runOnUiThread(() -> {
                    if (answered[0]) return;
                    answered[0] = true;
                    done.accept(msg, line);
                    v.destroy();
                });
            }
        };
        v.addJavascriptInterface(bridge, "R");
        // Line 1: the error catcher; line 2: "if (0) {"; the script starts on line 3.
        String html = "<script>window.onerror=function(m,u,l){R.r(String(m).replace(/^Uncaught /,''),l-2);return true;}</script>\n"
                + "<script>if (0) {\n" + src.replace("</script", "<\\/script") + "\n}\nR.r('No syntax errors', 0);</script>";
        v.loadDataWithBaseURL("https://dc-check.invalid/", html, "text/html", "utf-8", null);
        new android.os.Handler(android.os.Looper.getMainLooper()).postDelayed(() -> bridge.getClass(), 0);
    }

    private void writeBackup(Uri uri) {
        try {
            org.json.JSONArray list = new org.json.JSONArray();
            for (UserScripts.Script sc : UserScripts.all(this)) {
                list.put(new org.json.JSONObject().put("name", sc.name).put("enabled", sc.enabled).put("source", sc.source == null ? "" : sc.source));
            }
            String json = new org.json.JSONObject().put("app", "Download Craft").put("kind", "user-scripts").put("version", 1)
                    .put("saved", System.currentTimeMillis()).put("scripts", list).toString(1);
            try (java.io.OutputStream o = getContentResolver().openOutputStream(uri, "wt")) {
                o.write(json.getBytes(java.nio.charset.StandardCharsets.UTF_8));
            }
            Toast.makeText(this, "Backed up " + list.length() + (list.length() == 1 ? " script" : " scripts"), Toast.LENGTH_LONG).show();
        } catch (Exception e) {
            Toast.makeText(this, "Couldn't save the backup: " + e.getMessage(), Toast.LENGTH_LONG).show();
        }
    }

    private void readBackup(Uri uri) {
        new Thread(() -> {
            int n = 0;
            String err = null;
            try (java.io.InputStream in = getContentResolver().openInputStream(uri)) {
                java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[16384];
                int r;
                while (in != null && (r = in.read(buf)) > 0 && b.size() < 20_000_000) b.write(buf, 0, r);
                String text = b.toString("UTF-8");
                org.json.JSONArray list;
                if (text.trim().startsWith("{")) {
                    list = new org.json.JSONObject(text).optJSONArray("scripts");
                } else {
                    list = new org.json.JSONArray();
                    if (UserScripts.parse(text) != null) list.put(new org.json.JSONObject().put("source", text).put("enabled", true));
                }
                if (list == null) throw new Exception("not a scripts backup");
                for (int i = 0; i < list.length(); i++) {
                    org.json.JSONObject o = list.getJSONObject(i);
                    String src = o.optString("source");
                    if (UserScripts.parse(src) == null) continue;
                    File f = UserScripts.save(this, src);
                    File off = new File(f.getPath() + ".off");
                    if (o.optBoolean("enabled", true)) off.delete(); else off.createNewFile();
                    n++;
                }
            } catch (Exception e) {
                err = e.getMessage();
            }
            int added = n;
            String why = err;
            runOnUiThread(() -> {
                UserScripts.changed();
                registerScriptsEverywhere();
                Toast.makeText(this, why != null ? "Couldn't restore: " + why : "Restored " + added + (added == 1 ? " script" : " scripts"), Toast.LENGTH_LONG).show();
                if (added > 0) web.reload();
            });
        }).start();
    }

    private void readScriptFile(Uri uri) {
        new Thread(() -> {
            try (java.io.InputStream in = getContentResolver().openInputStream(uri)) {
                java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                byte[] buf = new byte[16384];
                int n;
                while ((n = in.read(buf)) > 0) {
                    out.write(buf, 0, n);
                    if (out.size() > 4 * 1024 * 1024) throw new java.io.IOException("the file is too big for a script");
                }
                String text = out.toString("UTF-8");
                runOnUiThread(() -> confirmScript(text));
            } catch (Exception e) {
                runOnUiThread(() -> Toast.makeText(this, "Couldn't read that file: " + e.getMessage(), Toast.LENGTH_LONG).show());
            }
        }).start();
    }

    private long lastPopupNote;

    /** Counts a refused pop-up on the shield and says so (once in a while). */
    private void blockedPopup() {
        blocked.incrementAndGet();
        runOnUiThread(() -> {
            updateShield();
            long now = System.currentTimeMillis();
            if (now - lastPopupNote > 8000) {
                lastPopupNote = now;
                Toast.makeText(this, "Blocked a pop-up ad", Toast.LENGTH_SHORT).show();
            }
        });
    }

    // ---- media found on the page ----

    private static final String[] MEDIA_EXT = {".m3u8", ".mpd", ".mp4", ".webm", ".m4v", ".mov", ".mkv", ".mp3", ".m4a", ".flv"};

    private final java.util.Set<String> subtitles = Collections.synchronizedSet(new java.util.LinkedHashSet<>());

    /** A download's headers with the page's subtitle files among them (the app keeps those). */
    private String withSubtitles(String headers) {
        try {
            org.json.JSONArray list = new org.json.JSONArray();
            int room = 3800;
            synchronized (subtitles) {
                for (String s : subtitles) {
                    room -= s.length() + 8;
                    if (room > 0) list.put(new org.json.JSONArray().put(s).put(""));
                }
            }
            if (list.length() == 0) return headers;
            org.json.JSONObject o = headers.isEmpty() ? new org.json.JSONObject() : new org.json.JSONObject(headers);
            return o.put("x-dc-subtitles", list.toString()).toString();
        } catch (org.json.JSONException e) {
            return headers;
        }
    }

    // ---- only a part of the video ----

    /** "@part=from-to" for the next download; "" for all of it. */
    private String part = "";

    private String takePart() {
        String p = part;
        part = "";
        return p;
    }

    /** "1:30" or "1:02:30" in seconds; -1 when it is not a time. */
    static double seconds(String s) {
        double v = 0;
        if (s.trim().isEmpty()) return -1;
        for (String p : s.trim().split(":")) {
            try {
                v = v * 60 + Double.parseDouble(p.trim());
            } catch (NumberFormatException e) {
                return -1;
            }
        }
        return v;
    }

    /** The row "Only a part of the video", which asks from where to where. */
    private void partRow(LinearLayout list) {
        part = "";
        TextView row = chip("Only a part of the video", false, null);
        row.setOnClickListener(v -> {
            LinearLayout box = new LinearLayout(this);
            box.setPadding(dp(20), dp(8), dp(20), 0);
            android.widget.EditText a = new android.widget.EditText(this), b = new android.widget.EditText(this);
            a.setHint("From, 1:30");
            b.setHint("To, 5:40");
            for (android.widget.EditText e : new android.widget.EditText[]{a, b}) {
                e.setInputType(android.text.InputType.TYPE_CLASS_DATETIME | android.text.InputType.TYPE_DATETIME_VARIATION_TIME);
                box.addView(e, new LinearLayout.LayoutParams(0, -2, 1));
            }
            new android.app.AlertDialog.Builder(this).setTitle("Only a part of the video").setView(box)
                    .setPositiveButton("OK", (d, w) -> {
                        double from = a.getText().toString().trim().isEmpty() ? 0 : seconds(a.getText().toString()), to = seconds(b.getText().toString());
                        if (from < 0 || to <= from + 0.5) {
                            Toast.makeText(this, "Write times like 1:30, the end after the start.", Toast.LENGTH_LONG).show();
                            return;
                        }
                        part = String.format(Locale.ROOT, "@part=%.1f-%.1f", from, to);
                        row.setText("Part " + a.getText() + " – " + b.getText());
                    })
                    .setNegativeButton("The whole video", (d, w) -> {
                        part = "";
                        row.setText("Only a part of the video");
                    }).show();
        });
        list.addView(row);
    }

    /** The post of the video on the screen, in a feed; "" elsewhere. */
    private String postUrl = "";

    private void findPost(Runnable then) {
        postUrl = "";
        String host = hostOf(pageUrl);
        boolean feed = host.endsWith("facebook.com") || host.endsWith("instagram.com");
        if (!feed || pageUrl.matches(".*(/reel/|/videos/|[?&]v=|/p/|/share/).*")) {
            then.run();
            return;
        }
        String js;
        try (java.io.InputStream in = getAssets().open("feed_post.js")) {
            java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
            byte[] buf = new byte[8192];
            int n;
            while ((n = in.read(buf)) > 0) b.write(buf, 0, n);
            js = b.toString("UTF-8");
        } catch (java.io.IOException e) {
            then.run();
            return;
        }
        web.evaluateJavascript(js, r -> {
            try {
                if (r != null && r.startsWith("\"http")) postUrl = new org.json.JSONArray("[" + r + "]").getString(0);
            } catch (org.json.JSONException ignored) {
            }
            then.run();
        });
    }

    private void noteMedia(String url, Map<String, String> headers) {
        String l = url.toLowerCase(Locale.ROOT);
        int q = l.indexOf('?');
        String path = q >= 0 ? l.substring(0, q) : l;
        String kind = null;
        for (String e : MEDIA_EXT) {
            if (path.endsWith(e)) {
                kind = e.substring(1).toUpperCase(Locale.ROOT);
                break;
            }
        }
        if (path.endsWith(".vtt") || path.endsWith(".srt") || path.endsWith(".ttml")) {
            // Subtitles the player loaded; not the pictures of its time line.
            if (subtitles.size() < 20 && !path.matches(".*(thumb|sprite|preview|storyboard|seek).*") && !path.matches(".*[-_/]\\d{2,}\\.vtt$") && !isPiece(path)) subtitles.add(url);
            return;
        }
        if (kind == null) return;
        if (isPiece(path)) return;
        if (kind.equals("M3U8")) kind = "Stream (HLS)";
        else if (kind.equals("MPD")) kind = "Stream (DASH)";
        if (media.size() < 40 && !media.containsKey(url)) {
            if (headers != null) {
                for (Map.Entry<String, String> h : headers.entrySet()) {
                    if (h.getKey() != null && h.getKey().equalsIgnoreCase("Referer") && h.getValue() != null) referers.put(url, h.getValue());
                }
            }
            media.put(url, kind);
            if (kind.startsWith("Stream")) readAhead(url, kind);
            runOnUiThread(this::refreshChip);
        }
    }

    private static String streamWatch;

    /** Puts stream_watch.js in every frame of {@code w}: see there what it tells. */
    private void watchStreams(WebView w) {
        if (!everyFrame() || !androidx.webkit.WebViewFeature.isFeatureSupported(androidx.webkit.WebViewFeature.WEB_MESSAGE_LISTENER)) return;
        java.util.Set<String> all = java.util.Collections.singleton("*");
        try {
            if (streamWatch == null) {
                try (java.io.InputStream in = getAssets().open("stream_watch.js")) {
                    java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
                    byte[] buf = new byte[8192];
                    int n;
                    while ((n = in.read(buf)) > 0) b.write(buf, 0, n);
                    streamWatch = b.toString("UTF-8");
                }
            }
            androidx.webkit.WebViewCompat.addWebMessageListener(w, "dcStream", all, (view, message, origin, mainFrame, reply) -> {
                if (view != web || message.getData() == null) return;
                try {
                    org.json.JSONObject o = new org.json.JSONObject(message.getData());
                    notePlayed(o, String.valueOf(origin));
                } catch (Exception ignored) {
                }
            });
            androidx.webkit.WebViewCompat.addDocumentStartJavaScript(w, streamWatch, all);
        } catch (Exception ignored) {
        }
    }

    private final Map<String, double[]> played = Collections.synchronizedMap(new LinkedHashMap<>()); // {seconds, height, sound only}
    /** Media the page's own code fetched: a whole file, or a piece of one. */
    private final Map<String, String> loose = Collections.synchronizedMap(new LinkedHashMap<>());
    private volatile double playing;

    /** What a player at {@code origin} uses (any page can say so: only http links are taken). */
    private void notePlayed(org.json.JSONObject o, String origin) {
        String url = o.optString("u"), kind = o.optString("k");
        double secs = o.optDouble("d", 0);
        if (kind.equals("len")) {
            // A preview beside the video does not hide how long the video is.
            if (secs >= 120 || playing < 120) playing = secs;
            return;
        }
        if (url.length() > 8000 || !(url.startsWith("https://") || url.startsWith("http://"))) return;
        if (!referers.containsKey(url) && origin.startsWith("http")) referers.put(url, origin + "/");
        String path = url.split("[?#]", 2)[0].toLowerCase(Locale.ROOT);
        if (kind.equals("part")) {
            if (!isPiece(path) && loose.size() < 30 && !media.containsKey(url)) loose.put(url, o.optString("m").contains("webm") ? "WEBM" : "MP4");
        } else if (kind.equals("file") || kind.equals("src")) {
            if (secs > 0) played.put(url, new double[]{secs, o.optDouble("h", 0), o.optInt("a", 0)});
            synchronized (media) {
                if (!media.containsKey(url) && media.size() < 60) media.put(url, o.optInt("a", 0) == 1 ? "MP3" : "MP4");
            }
        } else {
            synchronized (media) {
                String had = media.get(url);
                if (had != null && had.startsWith("Stream") || had == null && media.size() >= 60) return;
                media.put(url, kind.equals("dash") ? "Stream (DASH)" : "Stream (HLS)");
                readAhead(url, media.get(url));
            }
        }
        refreshChip();
    }

    /** Another page, or another video on the same one: what was found belongs to the old one. */
    private void forgetVideos() {
        media.clear();
        subtitles.clear();
        referers.clear();
        variants.clear();
        played.clear();
        loose.clear();
        tokens.clear();
        playing = 0;
        reads.clear();
        page++;
    }

    /** The site's own "x-..." request headers, for the addresses that had some: some servers want them again. */
    private final Map<String, String> tokens = Collections.synchronizedMap(new LinkedHashMap<String, String>() {
        @Override
        protected boolean removeEldestEntry(Map.Entry<String, String> e) {
            return size() > 200;
        }
    });

    /** The ones {@code url} was asked with, else its server's last ones; "" for none. */
    private String tokensFor(String url) {
        String own = tokens.get(url), host = hostOf(url);
        if (own != null) return own;
        synchronized (tokens) {
            for (Map.Entry<String, String> e : tokens.entrySet()) if (!host.isEmpty() && host.equals(hostOf(e.getKey()))) own = e.getValue();
        }
        return own == null ? "" : own;
    }

    private void noteTokens(String url, Map<String, String> headers) {
        if (headers == null) return;
        org.json.JSONObject o = null;
        for (Map.Entry<String, String> h : headers.entrySet()) {
            String k = h.getKey() == null ? "" : h.getKey().toLowerCase(Locale.ROOT), v = h.getValue();
            if (!k.startsWith("x-") || k.equals("x-requested-with") || k.equals("x-client-data") || v == null || v.length() > 4096 || v.matches("(?s).*[\\r\\n].*")) continue;
            try {
                if (o == null) o = new org.json.JSONObject();
                o.put(k, v);
            } catch (Exception ignored) {
            }
        }
        if (o != null) tokens.put(url, o.toString());
    }

    /**
     * A piece of a stream, not a video of its own: an init segment
     * ("init-s1080p-v1-a1.mp4", "init.mp4"), numbered segments and fragments.
     */
    static boolean isPiece(String path) {
        String name = path.substring(path.lastIndexOf('/') + 1);
        if (name.endsWith(".m4s") || name.endsWith(".ts")) return true;
        if (name.matches("^(init|seg|segment|frag|fragment|chunk|part)([-_.].*)?\\.(mp4|m4v|m4a|webm|ts)$")) return true;
        if (name.matches(".*[-_](init|seg|frag|chunk)[-_]?\\d*\\.(mp4|m4v|m4a|webm|ts)$")) return true;
        return path.contains("/range/") || path.matches(".*/(seg|frag|chunk)-?\\d+.*");
    }

    /** A page the app's own readers know (YouTube, X, TikTok...). */
    private static boolean videoPage(String url) {
        if (url == null) return false;
        String l = url.toLowerCase(Locale.ROOT);
        return l.contains("youtube.com/watch") || l.contains("youtu.be/") || l.contains("youtube.com/shorts/")
                || l.contains("m.youtube.com/watch") || l.contains("x.com/") && l.contains("/status/")
                || l.contains("twitter.com/") && l.contains("/status/") || l.contains("tiktok.com/") && l.contains("/video/")
                || l.contains("facebook.com/") && (l.contains("/videos/") || l.contains("/reel/") || l.contains("watch"))
                || l.contains("instagram.com/reel") || l.contains("instagram.com/p/") || l.contains("vimeo.com/")
                || l.contains("dailymotion.com/video") || l.contains("soundcloud.com/");
    }

    private void refreshChip() {
        int n = media.isEmpty() ? Math.min(1, loose.size()) : media.size();
        boolean page = videoPage(pageUrl);
        if (n == 0 && !page) {
            videoChip.setVisibility(View.GONE);
            return;
        }
        videoChip.setText(n > 1 ? n + " videos found" : "Video found");
        videoChip.setVisibility(View.VISIBLE);
    }

    // ---- the "Download a video" sheet ----

    /** One video the sheet shows, with what reading it found. */
    static final class Found extends VideoList.Item {
        String kind, referer, length = "", size = "";
        int height;
        final List<String[]> qualities = new ArrayList<>(); // {label, url}
    }

    private String pageTitle = "", pageThumb = "";

    /** The page's title and picture (og: tags, the player's poster). */
    private void readPageFacts(Runnable then) {
        String js = "(function(){function m(p){var e=document.querySelector('meta[property=\\''+p+'\\'],meta[name=\\''+p+'\\']');return e?e.content:''}"
                + "var v=document.querySelector('video[poster]');"
                + "return JSON.stringify({t:m('og:title')||m('twitter:title')||document.title||'',i:m('og:image')||m('twitter:image')||(v?v.poster:'')});})()";
        web.evaluateJavascript(js, r -> {
            try {
                String raw = r;
                if (raw != null && raw.startsWith("\"")) raw = new org.json.JSONArray("[" + raw + "]").getString(0);
                org.json.JSONObject o = new org.json.JSONObject(raw == null ? "{}" : raw);
                pageTitle = o.optString("t", "").trim();
                pageThumb = o.optString("i", "").trim();
            } catch (Exception ignored) {
            }
            then.run();
        });
    }

    /** A file name from the page's title ("Shang-Chi and the Legend of... .mp4"). */
    private String titledName(String url, String ext) {
        String t = pageTitle.replaceAll("(?i)\\s*[|\\-–—]\\s*(watch|stream|free|online|hd|full movie).*$", "")
                .replaceAll("[\\\\/:*?\"<>|\\r\\n\\t]", " ").replaceAll("\\s+", " ").trim();
        if (t.length() > 120) t = t.substring(0, 120).trim();
        if (t.isEmpty()) return URLUtil.guessFileName(url, null, null);
        return t + "." + ext;
    }

    private java.net.HttpURLConnection open(String url, String referer) throws java.io.IOException {
        java.net.HttpURLConnection c = (java.net.HttpURLConnection) new java.net.URL(url).openConnection();
        c.setConnectTimeout(10000);
        c.setReadTimeout(15000);
        c.setRequestProperty("User-Agent", agent);
        if (referer != null && !referer.isEmpty()) {
            c.setRequestProperty("Referer", referer);
            try {
                Uri u = Uri.parse(referer);
                c.setRequestProperty("Origin", u.getScheme() + "://" + u.getHost() + (u.getPort() > 0 ? ":" + u.getPort() : ""));
            } catch (Exception ignored) {
            }
        }
        String cookie = CookieManager.getInstance().getCookie(url);
        if (cookie != null) c.setRequestProperty("Cookie", cookie);
        try {
            org.json.JSONObject extra = new org.json.JSONObject(tokensFor(url));
            for (java.util.Iterator<String> i = extra.keys(); i.hasNext(); ) {
                String k = i.next();
                c.setRequestProperty(k, extra.getString(k));
            }
        } catch (org.json.JSONException ignored) {
        }
        return c;
    }

    /** "https://player.example/" of a page's address; "" for none. */
    private static String siteOf(String page) {
        java.util.regex.Matcher m = java.util.regex.Pattern.compile("^https?://[^/?#]+").matcher(page == null ? "" : page);
        return m.find() ? m.group() + "/" : "";
    }

    private String fetchText(String url, String referer) throws java.io.IOException {
        java.net.HttpURLConnection c = open(url, referer);
        int code = c.getResponseCode();
        String site = siteOf(referer);
        if ((code == 400 || code == 401 || code == 403) && !site.isEmpty() && !site.equals(referer)) {
            // Some stream servers take only what a browser sends another
            // site: the player's site, without the page's own address.
            c.disconnect();
            c = open(url, site);
        }
        // Read to its end and not disconnected: the quality's own list comes
        // from the same server, over the same connection.
        try (java.io.InputStream in = c.getInputStream()) {
            java.io.ByteArrayOutputStream b = new java.io.ByteArrayOutputStream();
            byte[] buf = new byte[16384];
            int n;
            while ((n = in.read(buf)) > 0 && b.size() < (4 << 20)) b.write(buf, 0, n);
            return b.toString("UTF-8");
        } catch (java.io.IOException e) {
            c.disconnect();
            throw e;
        }
    }

    private static String resolve(String base, String rel) {
        try {
            return new java.net.URL(new java.net.URL(base), rel.trim()).toString();
        } catch (Exception e) {
            return rel.trim();
        }
    }

    private static double sumExtinf(String text) {
        double t = 0;
        for (String line : text.split("\n")) {
            if (line.startsWith("#EXTINF:")) {
                try {
                    t += Double.parseDouble(line.substring(8).split(",")[0].trim());
                } catch (Exception ignored) {
                }
            }
        }
        return t;
    }

    private static String clock(double s) {
        long t = Math.round(s);
        return t >= 3600 ? String.format(Locale.ROOT, "%d:%02d:%02d", t / 3600, t / 60 % 60, t % 60) : String.format(Locale.ROOT, "%d:%02d", t / 60, t % 60);
    }

    /**
     * A list of pieces without qualities: is it the video? One piece from
     * its middle is looked at (the first ones may be an advert's).
     */
    private void lookInside(Found f, String text) {
        if (text.contains("#EXT-X-IMAGES-ONLY") || text.contains("#EXT-X-I-FRAMES-ONLY")) {
            f.unread = true;
            return;
        }
        List<String> pieces = new ArrayList<>();
        for (String line : text.split("\n")) {
            line = line.trim();
            if (!line.isEmpty() && !line.startsWith("#")) pieces.add(line);
        }
        if (pieces.isEmpty() || text.contains("#EXT-X-BYTERANGE")) return;
        java.net.HttpURLConnection c = null;
        try {
            c = open(resolve(f.url, pieces.get(pieces.size() / 2)), f.referer);
            c.setReadTimeout(6000);
            byte[] b = new byte[64 << 10];
            int n = 0, k;
            try (java.io.InputStream in = c.getInputStream()) {
                while (n < b.length && (k = in.read(b, n, b.length - n)) > 0) n += k;
            }
            boolean locked = text.matches("(?s).*#EXT-X-KEY:METHOD=(?!NONE).*");
            if (!locked && VideoList.pieceKind(b, n) != VideoList.VIDEO) f.unread = true;
            long whole = n < b.length ? n : c.getContentLengthLong();
            f.thin = VideoList.thin(whole, f.seconds / pieces.size());
        } catch (Exception ignored) {
        } finally {
            if (c != null) c.disconnect();
        }
    }

    /** Reads one video: a playlist's qualities, length and size, a file's size. */
    private void readFound(Found f) {
        try {
            if (f.kind.startsWith("Stream (HLS)")) {
                String text = fetchText(f.url, f.referer);
                if (text.contains("#EXT-X-STREAM-INF")) {
                    f.master = true;
                    String[] lines = text.split("\n");
                    List<long[]> facts = new ArrayList<>(); // {height, bandwidth}
                    List<String> urls = new ArrayList<>();
                    for (int i = 0; i < lines.length; i++) {
                        String line = lines[i].trim();
                        if (!line.startsWith("#EXT-X-STREAM-INF")) continue;
                        long bw = 0, h = 0;
                        java.util.regex.Matcher m = java.util.regex.Pattern.compile("(?<![A-Z-])BANDWIDTH=(\\d+)").matcher(line);
                        if (m.find()) bw = Long.parseLong(m.group(1));
                        m = java.util.regex.Pattern.compile("RESOLUTION=\\d+x(\\d+)").matcher(line);
                        if (m.find()) h = Long.parseLong(m.group(1));
                        for (int k = i + 1; k < lines.length; k++) {
                            String u = lines[k].trim();
                            if (u.isEmpty() || u.startsWith("#")) continue;
                            urls.add(resolve(f.url, u));
                            facts.add(new long[]{h, bw});
                            break;
                        }
                    }
                    // Its qualities, sound and picture lists are no videos of their own,
                    // also when the player asks for them only later.
                    for (String u : urls) markVariant(u);
                    java.util.regex.Matcher sound = java.util.regex.Pattern.compile("#EXT-X-(?:MEDIA|IMAGE-STREAM-INF|I-FRAME-STREAM-INF):[^\n]*\\bURI=\"([^\"]+)\"").matcher(text);
                    while (sound.find()) markVariant(resolve(f.url, sound.group(1)));
                    // Best first; one per height.
                    List<Integer> order = new ArrayList<>();
                    for (int i = 0; i < urls.size(); i++) order.add(i);
                    order.sort((x, y) -> Long.compare(facts.get(y)[0] * 100_000_000L + facts.get(y)[1], facts.get(x)[0] * 100_000_000L + facts.get(x)[1]));
                    if (!urls.isEmpty()) {
                        try {
                            f.seconds = sumExtinf(fetchText(urls.get(order.get(0)), f.referer));
                        } catch (Exception ignored) {
                        }
                    }
                    java.util.Set<Long> seen = new java.util.HashSet<>();
                    for (int i : order) {
                        long h = facts.get(i)[0], bw = facts.get(i)[1];
                        if (h > 0 && !seen.add(h)) continue;
                        String label = h > 0 ? h + "p" : (bw > 0 ? (bw / 1000) + " kbit/s" : "Quality " + (f.qualities.size() + 1));
                        if (f.seconds > 0 && bw > 0) label += " · ~" + human((long) (bw / 8.0 * f.seconds));
                        f.qualities.add(new String[]{label, urls.get(i)});
                    }
                    if (!f.qualities.isEmpty() && f.seconds > 0) {
                        long bw = facts.get(order.get(0))[1];
                        if (bw > 0) f.size = "~" + human((long) (bw / 8.0 * f.seconds));
                    }
                } else {
                    f.seconds = sumExtinf(text);
                    if (f.seconds >= 60) lookInside(f, text);
                }
            } else if (f.kind.startsWith("Stream (DASH)")) {
                String text = fetchText(f.url, f.referer);
                java.util.regex.Matcher m = java.util.regex.Pattern.compile("mediaPresentationDuration=\"P(?:(\\d+)D)?T(?:(\\d+)H)?(?:(\\d+)M)?(?:([\\d.]+)S)?\"").matcher(text);
                if (m.find()) {
                    double[] unit = {86400, 3600, 60, 1};
                    for (int i = 0; i < 4; i++) if (m.group(i + 1) != null) f.seconds += Double.parseDouble(m.group(i + 1)) * unit[i];
                }
                m = java.util.regex.Pattern.compile("<Representation[^>]*\\sheight=\"(\\d+)\"").matcher(text);
                while (m.find()) f.height = Math.max(f.height, Integer.parseInt(m.group(1)));
                f.master = true;
            } else if (!f.kind.startsWith("Stream")) {
                java.net.HttpURLConnection c = open(f.url, f.referer);
                c.setRequestProperty("Range", "bytes=0-0");
                try {
                    int code = c.getResponseCode();
                    String type = String.valueOf(c.getContentType()).toLowerCase(Locale.ROOT);
                    // An address without a name: what the server says it is.
                    if (type.contains("mpegurl") || type.contains("dash+xml")) {
                        f.kind = type.contains("dash") ? "Stream (DASH)" : "Stream (HLS)";
                        f.stream = true;
                        f.seconds = 0;
                        c.disconnect();
                        readFound(f);
                        return;
                    }
                    if (code >= 400 && !f.audio && f.seconds <= 0 || type.contains("text/html")) f.unread = true;
                    if (type.contains("webm")) f.kind = "WEBM";
                    else if (type.contains("audio/mp4") || type.contains("m4a")) f.kind = "M4A";
                    else if (type.startsWith("audio/mpeg")) f.kind = "MP3";
                    if (type.startsWith("audio/")) f.audio = true;
                    String cr = c.getHeaderField("Content-Range");
                    if (cr != null && cr.contains("/")) {
                        try {
                            f.bytes = Long.parseLong(cr.substring(cr.lastIndexOf('/') + 1).trim());
                        } catch (Exception ignored) {
                        }
                    }
                    if (f.bytes < 0) f.bytes = c.getContentLengthLong();
                } finally {
                    c.disconnect();
                }
                if (f.bytes > 0) f.size = human(f.bytes);
            }
        } catch (Exception ignored) {
        }
        if (f.seconds > 0) f.length = clock(f.seconds);
        f.read = true;
    }

    private final java.util.Set<String> variants = Collections.synchronizedSet(new java.util.HashSet<>());

    private void markVariant(String url) {
        variants.add(url);
    }

    private volatile String agent = "";

    /** The streams of this page that were read, or are being read. */
    private final Map<String, Found> reads = Collections.synchronizedMap(new LinkedHashMap<>());
    private int page; // counts forgetVideos()

    private Found foundOf(String url, String kind) {
        Found f = new Found();
        f.url = url;
        f.kind = kind;
        String r = referers.get(url);
        f.referer = r != null ? r : pageUrl;
        f.stream = kind.startsWith("Stream");
        f.audio = kind.equals("MP3") || kind.equals("M4A");
        return f;
    }

    /**
     * Reads a stream's playlist while it plays, so that the sheet has its
     * qualities, length and size when it is opened. A moment after the player
     * asked for it: an address good for one use is the player's.
     */
    private void readAhead(String url, String kind) {
        runOnUiThread(() -> {
            int now = page;
            web.postDelayed(() -> {
                if (now != page || isFinishing() || reads.size() >= 8 || reads.containsKey(url) || variants.contains(url)) return;
                if (agent.isEmpty()) agent = web.getSettings().getUserAgentString();
                Found f = foundOf(url, kind);
                reads.put(url, f);
                new Thread(() -> readFound(f)).start();
            }, 1500);
        });
    }

    private void videoMenu() {
        agent = web.getSettings().getUserAgentString();
        readPageFacts(() -> findPost(this::showVideoSheet));
    }

    private void showVideoSheet() {
        LinearLayout list = new LinearLayout(this);
        android.app.Dialog dialog = sheet(list, "Download a video");
        boolean youtube = hostOf(pageUrl).endsWith("youtube.com") || hostOf(pageUrl).endsWith("youtu.be");
        partRow(list);
        if (!postUrl.isEmpty() || videoPage(pageUrl)) {
            pageVideo(list, dialog);
            if (!postUrl.isEmpty()) {
                showSheet(dialog, list);
                return;
            }
            // YouTube's own pieces are no use by themselves.
            if (youtube) {
                showSheet(dialog, list);
                return;
            }
        }
        List<Map.Entry<String, String>> entries;
        synchronized (media) {
            entries = new ArrayList<>(media.entrySet());
        }
        synchronized (loose) {
            for (Map.Entry<String, String> e : loose.entrySet()) if (!media.containsKey(e.getKey())) entries.add(e);
        }
        Collections.reverse(entries); // newest first: the one playing now
        List<Found> found = new ArrayList<>(), fresh = new ArrayList<>();
        for (Map.Entry<String, String> e : entries) {
            // Read while it played (or still being read); once more when that failed.
            Found f = reads.get(e.getKey());
            if (f == null || f.read && f.seconds <= 0 && f.qualities.isEmpty()) {
                f = foundOf(e.getKey(), e.getValue());
                fresh.add(f);
                if (f.stream) reads.put(f.url, f);
            }
            double[] facts = played.get(f.url);
            if (facts != null && !f.stream) {
                f.seconds = facts[0];
                f.height = (int) facts[1];
            }
            f.part = loose.containsKey(f.url) && facts == null;
            found.add(f);
        }
        TextView wait = new TextView(this);
        wait.setText(!found.isEmpty() ? "Reading the videos…" : videoPage(pageUrl) ? "" : "No video yet: play it first.");
        wait.setTextColor(DIM);
        wait.setPadding(0, dp(6), 0, dp(6));
        list.addView(wait);
        showSheet(dialog, list);

        // The picture comes by itself: it can be larger than all the rest.
        Picture picture = new Picture();
        if (!pageThumb.isEmpty() && !found.isEmpty()) picture.load(resolve(pageUrl, pageThumb), pageUrl);
        for (Found f : fresh) new Thread(() -> readFound(f)).start();

        // The cards as soon as the video itself is read, and again when a
        // slower one changes them.
        LinearLayout cards = new LinearLayout(this);
        cards.setOrientation(LinearLayout.VERTICAL);
        list.addView(cards);
        long start = android.os.SystemClock.uptimeMillis();
        String[] drawn = {null};
        Runnable[] look = {null};
        look[0] = () -> {
            if (!dialog.isShowing()) return;
            long waited = android.os.SystemClock.uptimeMillis() - start;
            boolean every = true;
            List<Found> known = new ArrayList<>();
            for (Found f : found) {
                f.variant = variants.contains(f.url); // its master shows it
                if (f.read) known.add(f);
                else every = false;
            }
            if (VideoList.enough(found, waited)) {
                List<Found> shown = VideoList.shown(known, playing);
                StringBuilder now = new StringBuilder("-");
                for (Found f : shown) now.append(f.url).append(' ');
                if (!now.toString().equals(drawn[0])) {
                    drawn[0] = now.toString();
                    cards.removeAllViews();
                    list.removeView(wait);
                    for (Found f : shown) cards.addView(card(f, picture, dialog));
                    if (shown.isEmpty() && !videoPage(pageUrl)) {
                        TextView none = new TextView(this);
                        none.setText("Only small pieces found. Play the video for a few seconds, then try again.");
                        none.setTextColor(DIM);
                        cards.addView(none);
                    }
                }
            }
            if (!every && waited < 30000) cards.postDelayed(look[0], 100);
        };
        look[0].run();
    }

    /** The page's picture for the cards: they stand without it and get it when it is there. */
    private final class Picture {
        private Bitmap bitmap;
        private boolean coming;
        private final List<Runnable> waiting = new ArrayList<>();

        void load(String url, String referer) {
            coming = true;
            new Thread(() -> {
                Bitmap b = null;
                try {
                    java.net.HttpURLConnection c = open(url, referer);
                    try (java.io.InputStream in = c.getInputStream()) {
                        java.io.ByteArrayOutputStream o = new java.io.ByteArrayOutputStream();
                        byte[] buf = new byte[16384];
                        int n;
                        while ((n = in.read(buf)) > 0 && o.size() < (12 << 20)) o.write(buf, 0, n);
                        byte[] bytes = o.toByteArray();
                        // A poster of thousands of pixels, for a card 132 dp wide.
                        android.graphics.BitmapFactory.Options how = new android.graphics.BitmapFactory.Options();
                        how.inJustDecodeBounds = true;
                        android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.length, how);
                        how.inSampleSize = 1;
                        while (how.outWidth / (how.inSampleSize * 2) >= dp(132)) how.inSampleSize *= 2;
                        how.inJustDecodeBounds = false;
                        b = android.graphics.BitmapFactory.decodeByteArray(bytes, 0, bytes.length, how);
                    }
                } catch (Exception ignored) {
                }
                Bitmap done = b;
                runOnUiThread(() -> {
                    bitmap = done;
                    coming = false;
                    for (Runnable r : waiting) r.run();
                    waiting.clear();
                });
            }).start();
        }

        /** Fills {@code view}, now or later; {@code none} when there is no picture after all. */
        void into(android.widget.ImageView view, Runnable none) {
            Runnable put = () -> {
                if (bitmap != null) view.setImageBitmap(bitmap);
                else none.run();
            };
            if (coming) waiting.add(put);
            else put.run();
        }

        boolean expected() {
            return coming || bitmap != null;
        }
    }

    /** The video of the page that is open: its picture, title and qualities
     *  with their sizes, read by the app; a tap downloads and the page stays. */
    private void pageVideo(LinearLayout list, android.app.Dialog dialog) {
        String page = postUrl.isEmpty() ? pageUrl : postUrl;
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        LinearLayout top = new LinearLayout(this);
        top.setGravity(Gravity.CENTER_VERTICAL);
        android.widget.ImageView img = new android.widget.ImageView(this);
        img.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
        img.setBackground(round(Color.rgb(0x2A, 0x2E, 0x37), 10));
        img.setClipToOutline(true);
        top.addView(img, new LinearLayout.LayoutParams(dp(128), dp(72)));
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(dp(12), 0, 0, 0);
        TextView title = new TextView(this);
        title.setTextColor(FG);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        title.setMaxLines(3);
        title.setEllipsize(TextUtils.TruncateAt.END);
        title.setText(pageTitle.replaceAll(" - YouTube$", ""));
        words.addView(title);
        TextView state = new TextView(this);
        state.setTextColor(DIM);
        state.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        state.setPadding(0, dp(4), 0, 0);
        state.setText("Reading the qualities…");
        words.addView(state);
        top.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        card.addView(top);
        LinearLayout grid = new LinearLayout(this);
        grid.setOrientation(LinearLayout.VERTICAL);
        grid.setPadding(0, dp(10), 0, 0);
        card.addView(grid);
        list.addView(card);

        // The app could not read it (or took too long): its own sheet can try.
        Runnable elsewhere = () -> {
            state.setText("The qualities could not be read.");
            grid.addView(chip("Open it in Download Craft", true, v -> {
                dialog.dismiss();
                Platform.incoming.add("url\t" + page);
                backToApp();
            }));
        };
        String id = String.valueOf(System.nanoTime());
        Platform.factsWaiting.put(id, answer -> {
            if (!dialog.isShowing()) return;
            try {
                org.json.JSONObject o = new org.json.JSONObject(answer);
                org.json.JSONArray q = o.getJSONArray("q");
                if (q.length() == 0) {
                    elsewhere.run();
                    return;
                }
                String name = o.optString("title", "").trim(), thumb = o.optString("thumb", "");
                if (!name.isEmpty()) title.setText(name);
                loadInto(img, thumb);
                state.setText("Tap a quality to download");
                String[] sound = {""};
                soundRow(grid, o.optJSONArray("s"), sound);
                LinearLayout row = null;
                for (int i = 0; i < q.length(); i++) {
                    org.json.JSONObject one = q.getJSONObject(i);
                    if (i % 2 == 0) {
                        row = new LinearLayout(this);
                        grid.addView(row, new LinearLayout.LayoutParams(-1, -2));
                    }
                    String key = one.optString("key"), label = one.optString("label");
                    row.addView(quality(label, one.optString("size"), i == 0, v -> {
                        dialog.dismiss();
                        String ext = key.equals("mp3") || key.equals("m4a") || key.equals("aac") ? key : "mp4";
                        String base = title.getText().toString().replaceAll("[\\\\/:*?\"<>|\\r\\n\\t]", " ").replaceAll("\\s+", " ").trim();
                        if (base.length() > 120) base = base.substring(0, 120).trim();
                        String file = base.isEmpty() ? "" : base + "." + ext;
                        String cookie = hostOf(page).contains("youtu") ? "" : CookieManager.getInstance().getCookie(page);
                        choosePlace(file.isEmpty() ? label : label + " · " + file, "dl\t" + page + "\t" + clean(file) + "\t" + page + "\t" + clean(cookie) + "\t\t" + page + "\t" + clean(thumb) + "\t" + (key + sound[0]).trim() + takePart());
                    }));
                }
                if (q.length() % 2 == 1 && row != null) {
                    // An odd last one keeps its half of the row.
                    LinearLayout.LayoutParams half = new LinearLayout.LayoutParams(0, 1, 1);
                    half.setMargins(dp(4), 0, dp(4), 0);
                    row.addView(new View(this), half);
                }
            } catch (Exception e) {
                elsewhere.run();
            }
        });
        String cookie = hostOf(page).contains("youtu") ? "" : CookieManager.getInstance().getCookie(page);
        // YouTube's page already holds its qualities and sizes: read from its
        // player, nothing more is asked of YouTube.
        String js = "(function(){try{var p=document.querySelector('#movie_player'),r=p&&p.getPlayerResponse?p.getPlayerResponse():window.ytInitialPlayerResponse;"
                + "var d=r.streamingData,k=['itag','mimeType','width','height','fps','bitrate','averageBitrate','contentLength','approxDurationMs','isDrc','xtags','audioTrack','targetDurationSec','type','drmFamilies'];"
                + "return JSON.stringify({id:r.videoDetails.videoId,title:r.videoDetails.title,formats:(d.adaptiveFormats||[]).concat(d.formats||[]).map(function(f){var o={};k.forEach(function(n){if(f[n]!==undefined)o[n]=f[n]});return o})})"
                + "}catch(e){return ''}})()";
        web.evaluateJavascript(js, r -> {
            String held = "";
            try {
                if (r != null && r.startsWith("\"")) held = new org.json.JSONArray("[" + r + "]").getString(0);
            } catch (Exception ignored) {
            }
            Platform.incoming.add("facts\t" + id + "\t" + page + "\t" + clean(cookie) + "\t" + clean(held));
        });
        list.postDelayed(() -> {
            if (Platform.factsWaiting.remove(id) != null && dialog.isShowing()) elsewhere.run();
        }, 45000);
    }

    /** The languages a video's sound comes in, when there are several: a row
     *  of choices, the original first; {@code picked[0]} is what the chosen
     *  one adds to the quality. */
    private void soundRow(LinearLayout into, org.json.JSONArray tracks, String[] picked) throws org.json.JSONException {
        if (tracks == null || tracks.length() < 2) return;
        TextView head = new TextView(this);
        head.setText("Sound language");
        head.setTextColor(DIM);
        head.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
        head.setPadding(dp(4), 0, 0, dp(2));
        into.addView(head);
        LinearLayout row = new LinearLayout(this);
        List<TextView> all = new ArrayList<>();
        for (int i = 0; i < tracks.length(); i++) {
            String key = tracks.getJSONObject(i).optString("key");
            TextView c = new TextView(this);
            c.setText(tracks.getJSONObject(i).optString("label"));
            c.setTextSize(TypedValue.COMPLEX_UNIT_SP, 14);
            c.setSingleLine(true);
            c.setGravity(Gravity.CENTER);
            c.setPadding(dp(14), 0, dp(14), 0);
            c.setTextColor(i == 0 ? Color.WHITE : FG);
            c.setBackground(round(i == 0 ? ACCENT : Color.rgb(0x2A, 0x2E, 0x37), 18));
            c.setOnClickListener(v -> {
                picked[0] = key;
                for (TextView one : all) {
                    one.setTextColor(one == v ? Color.WHITE : FG);
                    one.setBackground(round(one == v ? ACCENT : Color.rgb(0x2A, 0x2E, 0x37), 18));
                }
            });
            all.add(c);
            LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(-2, dp(38));
            l.setMargins(dp(4), dp(4), dp(4), dp(8));
            row.addView(c, l);
        }
        android.widget.HorizontalScrollView slide = new android.widget.HorizontalScrollView(this);
        slide.setHorizontalScrollBarEnabled(false);
        slide.addView(row);
        into.addView(slide);
    }

    /** A quality: its name over its size. */
    private View quality(String label, String size, boolean primary, View.OnClickListener click) {
        LinearLayout b = new LinearLayout(this);
        b.setOrientation(LinearLayout.VERTICAL);
        b.setGravity(Gravity.CENTER);
        b.setBackground(round(primary ? ACCENT : Color.rgb(0x2A, 0x2E, 0x37), 14));
        TextView t = new TextView(this);
        t.setText(label);
        t.setTextColor(primary ? Color.WHITE : FG);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        t.setGravity(Gravity.CENTER);
        t.setSingleLine(true);
        b.addView(t);
        if (!size.isEmpty()) {
            TextView s = new TextView(this);
            s.setText(size);
            s.setTextColor(primary ? 0xFFDCE7FF : DIM);
            s.setTextSize(TypedValue.COMPLEX_UNIT_SP, 12);
            s.setGravity(Gravity.CENTER);
            b.addView(s);
        }
        b.setOnClickListener(click);
        LinearLayout.LayoutParams l = new LinearLayout.LayoutParams(0, dp(52), 1);
        l.setMargins(dp(4), dp(4), dp(4), dp(4));
        b.setLayoutParams(l);
        return b;
    }

    private void loadInto(android.widget.ImageView img, String url) {
        if (url.isEmpty()) return;
        new Thread(() -> {
            try (java.io.InputStream in = open(url, "").getInputStream()) {
                Bitmap b = android.graphics.BitmapFactory.decodeStream(in);
                runOnUiThread(() -> img.setImageBitmap(b));
            } catch (Exception ignored) {
            }
        }).start();
    }

    private View card(Found f, Picture thumb, android.app.Dialog dialog) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setPadding(dp(12), dp(12), dp(12), dp(12));
        GradientDrawable back = round(BG, 14);
        back.setStroke(dp(1), Color.rgb(0x2A, 0x2F, 0x3A));
        card.setBackground(back);
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.setMargins(0, dp(6), 0, dp(6));
        card.setLayoutParams(lp);

        LinearLayout top = new LinearLayout(this);
        top.setOrientation(LinearLayout.HORIZONTAL);
        FrameLayout pic = thumb.expected() ? new FrameLayout(this) : null;
        if (pic != null) {
            pic.setBackground(round(BAR, 9));
            pic.setClipToOutline(true);
            android.widget.ImageView img = new android.widget.ImageView(this);
            img.setScaleType(android.widget.ImageView.ScaleType.CENTER_CROP);
            pic.addView(img, new FrameLayout.LayoutParams(-1, -1));
            if (!f.length.isEmpty()) {
                TextView time = new TextView(this);
                time.setText(f.length);
                time.setTextColor(Color.WHITE);
                time.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
                time.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
                time.setPadding(dp(5), dp(1), dp(5), dp(1));
                time.setBackground(round(0xCC000000, 5));
                FrameLayout.LayoutParams at = new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.END);
                at.setMargins(0, 0, dp(5), dp(5));
                pic.addView(time, at);
            }
            top.addView(pic, new LinearLayout.LayoutParams(dp(132), dp(74)));
        }
        LinearLayout words = new LinearLayout(this);
        words.setOrientation(LinearLayout.VERTICAL);
        words.setPadding(pic != null ? dp(12) : 0, 0, 0, 0);
        if (pic != null) thumb.into((android.widget.ImageView) pic.getChildAt(0), () -> {
            pic.setVisibility(View.GONE);
            words.setPadding(0, 0, 0, 0);
        });
        String ext = f.stream ? "mp4" : f.kind.toLowerCase(Locale.ROOT);
        String name = titledName(f.url, ext);
        TextView title = new TextView(this);
        title.setText(name.endsWith("." + ext) ? name.substring(0, name.length() - ext.length() - 1) : name);
        title.setTextColor(FG);
        title.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        title.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        title.setMaxLines(2);
        title.setEllipsize(TextUtils.TruncateAt.END);
        words.addView(title);

        // What it is, how long, how large.
        LinearLayout line = new LinearLayout(this);
        line.setGravity(Gravity.CENTER_VERTICAL);
        line.setPadding(0, dp(6), 0, 0);
        TextView badge = new TextView(this);
        badge.setText(f.kind.equals("Stream (HLS)") ? "HLS" : f.kind.equals("Stream (DASH)") ? "DASH" : f.kind);
        badge.setTextColor(Color.rgb(0x6E, 0xA8, 0xFF));
        badge.setTextSize(TypedValue.COMPLEX_UNIT_SP, 11);
        badge.setTypeface(Typeface.create("sans-serif-medium", Typeface.BOLD));
        badge.setPadding(dp(7), dp(2), dp(7), dp(2));
        badge.setBackground(round(Color.rgb(0x1F, 0x33, 0x57), 5));
        line.addView(badge);
        List<String> said = new ArrayList<>();
        if (!f.length.isEmpty()) said.add(f.length);
        boolean several = f.qualities.size() > 1;
        if (!several && f.height > 0) said.add(f.height + "p");
        if (!several && !f.size.isEmpty()) said.add(f.size);
        if (!said.isEmpty()) {
            TextView facts = new TextView(this);
            facts.setText(TextUtils.join(" · ", said));
            facts.setTextColor(DIM);
            facts.setTextSize(TypedValue.COMPLEX_UNIT_SP, 13);
            facts.setSingleLine(true);
            facts.setEllipsize(TextUtils.TruncateAt.END);
            facts.setGravity(Gravity.CENTER_VERTICAL);
            if (!f.length.isEmpty()) {
                facts.setCompoundDrawablesRelativeWithIntrinsicBounds(R.drawable.ic_b_timer, 0, 0, 0);
                facts.setCompoundDrawablePadding(dp(4));
            }
            LinearLayout.LayoutParams at = new LinearLayout.LayoutParams(-2, -2);
            at.setMargins(dp(9), 0, 0, 0);
            line.addView(facts, at);
        }
        words.addView(line);
        top.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        card.addView(top);

        LinearLayout under = new LinearLayout(this);
        under.setOrientation(LinearLayout.VERTICAL);
        under.setPadding(0, dp(12), 0, 0);
        if (!several) {
            String url = f.qualities.isEmpty() ? f.url : f.qualities.get(0)[1];
            under.addView(downloadButton(v -> {
                dialog.dismiss();
                handOver(url, name, f.referer);
            }));
        } else {
            // Two in a row, best first: a tap downloads.
            under.setPadding(0, dp(8), 0, 0);
            LinearLayout row = null;
            for (int i = 0; i < f.qualities.size(); i++) {
                String[] q = f.qualities.get(i), said2 = q[0].split(" · ", 2);
                if (i % 2 == 0) {
                    row = new LinearLayout(this);
                    LinearLayout.LayoutParams wide = new LinearLayout.LayoutParams(-1, -2);
                    wide.setMargins(-dp(4), 0, -dp(4), 0); // the boxes' own margins, taken back at the edges
                    under.addView(row, wide);
                }
                row.addView(quality(said2[0], said2.length > 1 ? said2[1] : "", i == 0, v -> {
                    dialog.dismiss();
                    handOver(q[1], name, f.referer);
                }));
            }
            if (f.qualities.size() % 2 == 1) {
                LinearLayout.LayoutParams half = new LinearLayout.LayoutParams(0, 1, 1);
                half.setMargins(dp(4), 0, dp(4), 0);
                row.addView(new View(this), half);
            }
        }
        card.addView(under);
        return card;
    }

    /** The blue "Download" with its arrow, icon and word together in the middle. */
    private View downloadButton(View.OnClickListener click) {
        LinearLayout b = new LinearLayout(this);
        b.setGravity(Gravity.CENTER);
        b.setBackground(round(ACCENT, 12));
        android.widget.ImageView arrow = new android.widget.ImageView(this);
        arrow.setImageResource(R.drawable.ic_download_bold);
        b.addView(arrow, new LinearLayout.LayoutParams(dp(20), dp(20)));
        TextView t = new TextView(this);
        t.setText("Download");
        t.setTextColor(Color.WHITE);
        t.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        t.setTypeface(Typeface.create("sans-serif-medium", Typeface.NORMAL));
        t.setPadding(dp(8), 0, 0, 0);
        b.addView(t);
        b.setLayoutParams(new LinearLayout.LayoutParams(-1, dp(46)));
        b.setOnClickListener(click);
        return b;
    }

    private TextView chip(String text, boolean primary, View.OnClickListener click) {
        TextView c = new TextView(this);
        c.setText(text);
        c.setTextColor(primary ? Color.WHITE : FG);
        c.setTextSize(TypedValue.COMPLEX_UNIT_SP, 15);
        c.setGravity(Gravity.CENTER);
        c.setPadding(dp(14), dp(10), dp(14), dp(10));
        c.setBackground(round(primary ? ACCENT : BAR, 22));
        LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(-1, -2);
        lp.setMargins(0, dp(4), 0, dp(4));
        c.setLayoutParams(lp);
        c.setOnClickListener(click);
        return c;
    }

    // ---- handing over to the app ----

    private void handOver(String url, String name) {
        handOver(url, name, pageUrl);
    }

    /** To the app, with the Referer the player used (its own site) and the page. */
    private void handOver(String url, String name, String referer) {
        String cookie = CookieManager.getInstance().getCookie(url);
        String agent = web.getSettings().getUserAgentString();
        String line = "dl\t" + url + "\t" + clean(name) + "\t" + clean(referer) + "\t" + clean(cookie) + "\t" + clean(agent) + "\t" + clean(pageUrl)
                + "\t" + clean(pageThumb.isEmpty() ? "" : resolve(pageUrl, pageThumb));
        choosePlace(name, line + "\t" + takePart(), withSubtitles(tokensFor(url)));
    }

    /** With a paired PC that answers now: this phone or the PC (else no question). {@code line}: the download, up to its quality. */
    private void choosePlace(String name, String line) {
        choosePlace(name, line, "");
    }

    /** {@code headers}: the site's own request headers as JSON, or empty. */
    private void choosePlace(String name, String line, String headers) {
        java.util.function.Consumer<String> go = pc -> {
            Platform.incoming.add(line + "\t" + pc + "\t" + headers);
            Toast.makeText(this, pc.isEmpty() ? "Downloading: " + name : "Sending to " + pc + ": " + name, Toast.LENGTH_SHORT).show();
        };
        String[] paired = Platform.pcs;
        if (paired.length == 0) {
            go.accept("");
            return;
        }
        // Only those that are on and reachable: all asked at once, a second at most.
        new Thread(() -> {
            boolean[] on = new boolean[paired.length];
            Thread[] asks = new Thread[paired.length];
            for (int i = 0; i < paired.length; i++) {
                int n = i;
                asks[i] = new Thread(() -> on[n] = answers(paired[n].substring(paired[n].indexOf('\t') + 1)));
                asks[i].start();
            }
            List<String> up = new ArrayList<>();
            for (int i = 0; i < paired.length; i++) {
                try {
                    asks[i].join(1500);
                } catch (InterruptedException ignored) {
                }
                if (on[i]) up.add(paired[i].split("\t")[0]);
            }
            runOnUiThread(() -> {
                if (up.isEmpty() || isFinishing() || isDestroyed()) go.accept("");
                else askPlace(name, up, go);
            });
        }).start();
    }

    /** Whether a computer's Remote control takes connections at {@code address} ("http://192.168.0.5:8765"). */
    private static boolean answers(String address) {
        Uri u = Uri.parse(address);
        if (u.getHost() == null) return false;
        try (java.net.Socket s = new java.net.Socket()) {
            s.connect(new java.net.InetSocketAddress(u.getHost(), u.getPort() > 0 ? u.getPort() : 8765), 1000);
            return true;
        } catch (Exception e) {
            return false;
        }
    }

    private void askPlace(String name, List<String> pcs, java.util.function.Consumer<String> go) {
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Where to download?");
        note(box, name).setMaxLines(2);
        sheetRow(box, R.drawable.ic_b_down, "Download on this phone", "Saved on this phone", null, v -> {
            d.dismiss();
            go.accept("");
        }, true, false);
        for (int i = 0; i < pcs.size(); i++) {
            String pc = pcs.get(i);
            sheetRow(box, R.drawable.ic_b_desktop, "Continue with PC", pc + " downloads it", null, v -> {
                d.dismiss();
                go.accept(pc);
            }, false, i == pcs.size() - 1);
        }
        showSheet(d, box);
    }

    private static String clean(String s) {
        return s == null ? "" : s.replace('\t', ' ').replace('\n', ' ');
    }

    private void backToApp() {
        startActivity(new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_REORDER_TO_FRONT | Intent.FLAG_ACTIVITY_SINGLE_TOP));
    }

    // ---- address, menu, shield ----

    private void go(String typed) {
        String t = typed.trim();
        if (t.isEmpty()) return;
        String url;
        if (t.matches("^[a-zA-Z][a-zA-Z0-9+.-]*://.*") || t.startsWith("about:")) {
            url = t;
        } else if (!t.contains(" ") && t.contains(".") && !t.endsWith(".")) {
            url = "https://" + t;
        } else {
            url = search(t);
        }
        web.loadUrl(url);
        web.requestFocus();
    }

    private String search(String words) {
        String engine = prefs.getString("engine", "google");
        String q = Uri.encode(words);
        switch (engine) {
            case "duckduckgo": return "https://duckduckgo.com/?q=" + q;
            case "bing": return "https://www.bing.com/search?q=" + q;
            case "brave": return "https://search.brave.com/search?q=" + q;
            case "startpage": return "https://www.startpage.com/do/search?q=" + q;
            default: return "https://www.google.com/search?q=" + q;
        }
    }

    private void menu(View anchor) {
        PopupMenu m = new PopupMenu(this, anchor);
        Menu mm = m.getMenu();
        mm.add(0, 1, 0, "Download a video on this page");
        mm.add(0, 2, 0, "Copy address");
        mm.add(0, 3, 0, "Share page");
        mm.add(0, 4, 0, "Open in another app");
        mm.add(0, 5, 0, "Desktop site").setCheckable(true).setChecked(prefs.getBoolean("desktop", false));
        mm.add(0, 6, 0, "Block ads and trackers").setCheckable(true).setChecked(prefs.getBoolean("block", true));
        mm.add(0, 11, 0, "Ad blocker (" + (prefs.getBoolean("block", true) ? "on" : "off") + ")…");
        mm.add(0, 12, 0, "User scripts (" + UserScripts.all(this).size() + ")…");
        mm.add(0, 7, 0, "Search engine…");
        mm.add(0, 8, 0, "Set this page as home");
        mm.add(0, 9, 0, "Clear cookies and site data");
        mm.add(0, 10, 0, "Back to Download Craft");
        m.setOnMenuItemClickListener(this::onMenu);
        m.show();
    }

    private boolean onMenu(MenuItem item) {
        return onMenuId(item.getItemId());
    }

    private boolean onMenuId(int id) {
        switch (id) {
            case 1:
                if (media.isEmpty() && !videoPage(pageUrl)) {
                    Toast.makeText(this, "No video found yet. Start playing it, then try again.", Toast.LENGTH_LONG).show();
                } else {
                    videoMenu();
                }
                return true;
            case 2: copy(pageUrl); return true;
            case 3: share(pageUrl); return true;
            case 4:
                try {
                    startActivity(Intent.createChooser(new Intent(Intent.ACTION_VIEW, Uri.parse(pageUrl)), "Open with"));
                } catch (Exception ignored) {
                }
                return true;
            case 5:
                prefs.edit().putBoolean("desktop", !prefs.getBoolean("desktop", false)).apply();
                applyDesktop();
                web.reload();
                return true;
            case 6:
                prefs.edit().putBoolean("block", !prefs.getBoolean("block", true)).apply();
                updateShield();
                web.reload();
                return true;
            case 7: {
                String[] names = {"Google", "DuckDuckGo", "Bing", "Brave Search", "Startpage"};
                String[] keys = {"google", "duckduckgo", "bing", "brave", "startpage"};
                new AlertDialog.Builder(this).setTitle("Search engine").setItems(names, (d, w) -> {
                    prefs.edit().putString("engine", keys[w]).apply();
                }).show();
                return true;
            }
            case 8:
                prefs.edit().putString("home", pageUrl).apply();
                Toast.makeText(this, "Home page set", Toast.LENGTH_SHORT).show();
                return true;
            case 9:
                CookieManager.getInstance().removeAllCookies(null);
                android.webkit.WebStorage.getInstance().deleteAllData();
                web.clearCache(true);
                web.clearHistory();
                Toast.makeText(this, "Cookies and site data cleared", Toast.LENGTH_SHORT).show();
                return true;
            case 10: backToApp(); return true;
            case 11: filterListsDialog(); return true;
            case 12: scriptsDialog(); return true;
        }
        return false;
    }

    private void applyDesktop() {
        WebSettings s = web.getSettings();
        if (prefs.getBoolean("desktop", false)) {
            s.setUserAgentString("Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36");
        } else {
            s.setUserAgentString(null);
        }
    }

    /** The scripts that are on and run on the open page. */
    private List<UserScripts.Script> pageScripts() {
        List<UserScripts.Script> out = new java.util.ArrayList<>();
        for (UserScripts.Script x : UserScripts.all(this)) if (x.enabled && UserScripts.runsOn(x, pageUrl)) out.add(x);
        return out;
    }

    private void updateScriptsBtn() {
        if (scriptsBtn == null) return;
        List<UserScripts.Script> on = pageScripts();
        scriptsBtn.setVisibility(on.isEmpty() ? View.GONE : View.VISIBLE);
        if (on.isEmpty()) return;
        setBadge(scriptsCount, on.size() > 9 ? "9+" : String.valueOf(on.size()), Color.rgb(0xDC, 0x26, 0x26));
        scriptsBtn.setContentDescription(on.size() == 1 ? "1 script on this page" : on.size() + " scripts on this page");
    }

    /** What runs here: switches, the scripts' own commands, and the way to
     *  the full list. A tap on a script opens it. */
    private void pageScriptsSheet() {
        List<UserScripts.Script> all = new java.util.ArrayList<>();
        for (UserScripts.Script x : UserScripts.all(this)) if (UserScripts.runsOn(x, pageUrl)) all.add(x);
        LinearLayout box = new LinearLayout(this);
        android.app.Dialog d = sheet(box, "Scripts on this page");
        for (int i = 0; i < all.size(); i++) {
            UserScripts.Script sc = all.get(i);
            int errs = errorsOf(sc.name).length();
            LinearLayout row = sheetRow(box, R.drawable.ic_b_code, sc.name, errs > 0 ? errs + (errs == 1 ? " error" : " errors") : "v" + sc.version, null, v -> {
                d.dismiss();
                scriptSheet(sc);
            }, i == 0, i == all.size() - 1);
            if (row.getChildAt(0) instanceof android.widget.ImageView) scriptIcon(sc, (android.widget.ImageView) row.getChildAt(0));
            android.widget.Switch on = new android.widget.Switch(this);
            on.setChecked(sc.enabled);
            on.setOnCheckedChangeListener((v, checked) -> {
                File off = new File(sc.file.getPath() + ".off");
                try {
                    if (checked) off.delete(); else off.createNewFile();
                } catch (Exception ignored) {
                }
                UserScripts.changed();
                registerScriptsEverywhere();
                updateScriptsBtn();
                web.reload();
            });
            row.addView(on);
        }
        LinearLayout r = pairRow(box);
        if (!gm.menuList().isEmpty()) r.addView(tile(R.drawable.ic_b_more, "Script commands", v -> {
            d.dismiss();
            scriptCommandsSheet();
        }));
        r.addView(tile(R.drawable.ic_b_extension, "All scripts", v -> {
            d.dismiss();
            scriptsDialog();
        }));
        showSheet(d, box);
    }

    private void updateShield() {
        updateScriptsBtn();
        updateShieldOnly();
    }

    private void updateShieldOnly() {
        boolean on = prefs.getBoolean("block", true) && !prefs.getBoolean("allow:" + hostOf(pageUrl), false);
        int n = blocked.get();
        shieldIcon.setColorFilter(on ? Color.rgb(0x4A, 0xDE, 0x80) : DIM);
        setBadge(shield, on ? (n > 99 ? "99+" : n > 0 ? String.valueOf(n) : "") : "off", Color.rgb(0x47, 0x4D, 0x5A));
    }

    /** The small number on an icon's lower right corner. */
    private TextView badge() {
        TextView b = new TextView(this);
        b.setTextColor(Color.WHITE);
        b.setTextSize(TypedValue.COMPLEX_UNIT_DIP, 10);
        b.setTypeface(Typeface.DEFAULT_BOLD);
        b.setGravity(Gravity.CENTER);
        b.setIncludeFontPadding(false);
        b.setSingleLine(true);
        b.setPadding(dp(4), 0, dp(4), 0);
        b.setMinWidth(dp(16));
        b.setVisibility(View.GONE);
        return b;
    }

    private void setBadge(TextView b, String text, int fill) {
        b.setText(text);
        b.setBackground(round(fill, 8));
        b.setVisibility(text.isEmpty() ? View.GONE : View.VISIBLE);
    }

    /** An icon in the middle of its button, with a badge that stays inside. */
    private FrameLayout badged(View icon, TextView badge) {
        FrameLayout f = new FrameLayout(this);
        f.addView(icon, new FrameLayout.LayoutParams(dp(24), dp(24), Gravity.CENTER));
        // From the middle of the icon to the right, however wide the number is.
        FrameLayout.LayoutParams l = new FrameLayout.LayoutParams(ViewGroup.LayoutParams.WRAP_CONTENT, dp(16), Gravity.START | Gravity.CENTER_VERTICAL);
        l.setMargins(dp(27), dp(9), 0, 0);
        l.setMarginStart(dp(27));
        f.addView(badge, l);
        return f;
    }

    private void shieldMenu() {
        String host = hostOf(pageUrl);
        boolean allowed = prefs.getBoolean("allow:" + host, false);
        String msg = blocked.get() + " ads and trackers blocked on this page.";
        new AlertDialog.Builder(this)
                .setTitle(TextUtils.isEmpty(host) ? "Blocking" : host)
                .setMessage(msg)
                .setPositiveButton(allowed ? "Block on this site" : "Allow ads on this site", (d, w) -> {
                    prefs.edit().putBoolean("allow:" + host, !allowed).apply();
                    web.reload();
                })
                .setNegativeButton("Close", null)
                .show();
    }

    private static String hostOf(String url) {
        try {
            String h = Uri.parse(url).getHost();
            return h == null ? "" : h;
        } catch (Exception e) {
            return "";
        }
    }

    private void copy(String text) {
        ClipboardManager cm = (ClipboardManager) getSystemService(Context.CLIPBOARD_SERVICE);
        cm.setPrimaryClip(ClipData.newPlainText("link", text));
        Toast.makeText(this, "Copied", Toast.LENGTH_SHORT).show();
    }

    private void share(String text) {
        startActivity(Intent.createChooser(new Intent(Intent.ACTION_SEND).setType("text/plain").putExtra(Intent.EXTRA_TEXT, text), "Share"));
    }

    private void hideKeyboard() {
        InputMethodManager im = (InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
        im.hideSoftInputFromWindow(address.getWindowToken(), 0);
        address.clearFocus();
    }

    private static String human(long b) {
        if (b >= 1L << 30) return String.format(Locale.ROOT, "%.2f GB", b / (double) (1L << 30));
        if (b >= 1L << 20) return String.format(Locale.ROOT, "%.1f MB", b / (double) (1L << 20));
        if (b >= 1L << 10) return String.format(Locale.ROOT, "%.0f KB", b / 1024.0);
        return b + " B";
    }

    private void leaveFullScreen() {
        if (fullView == null) return;
        ((FrameLayout) getWindow().getDecorView()).removeView(fullView);
        fullView = null;
        getWindow().getDecorView().setSystemUiVisibility(0);
        if (fullCallback != null) fullCallback.onCustomViewHidden();
        fullCallback = null;
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        if (intent.getData() != null) go(intent.getData().toString());
        takeScript(intent);
    }

    @Override
    protected void onActivityResult(int req, int code, Intent data) {
        super.onActivityResult(req, code, data);
        if (req == REQ_BACKUP_SAVE && code == RESULT_OK && data != null && data.getData() != null) {
            writeBackup(data.getData());
            return;
        }
        if (req == REQ_BACKUP_OPEN && code == RESULT_OK && data != null && data.getData() != null) {
            readBackup(data.getData());
            return;
        }
        if (req == REQ_SCRIPT && code == RESULT_OK && data != null && data.getData() != null) {
            readScriptFile(data.getData());
            return;
        }
        if (req == REQ_UPLOAD && uploadCallback != null) {
            uploadCallback.onReceiveValue(WebChromeClient.FileChooserParams.parseResult(code, data));
            uploadCallback = null;
        }
    }

    @Override
    protected void onSaveInstanceState(Bundle out) {
        super.onSaveInstanceState(out);
        saveTabs();
    }

    @Override
    public void onBackPressed() {
        if (fullView != null) leaveFullScreen();
        else if (findBar.getVisibility() == View.VISIBLE) { findBar.setVisibility(View.GONE); web.clearMatches(); }
        else if (address.hasFocus()) hideKeyboard();
        else if (web.canGoBack()) web.goBack();
        else super.onBackPressed();
    }

    @Override
    protected void onPause() {
        super.onPause();
        visible = false;
        saveTabs();
        CookieManager.getInstance().flush();
    }

    @Override
    protected void onDestroy() {
        for (Tab t : tabs) t.w.destroy();
        super.onDestroy();
    }
}
