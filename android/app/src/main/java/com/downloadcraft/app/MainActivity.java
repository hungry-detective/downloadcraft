package com.downloadcraft.app;

import android.content.Intent;
import android.os.Bundle;
import androidx.core.view.WindowCompat;
import com.google.androidgamesdk.GameActivity;
import java.lang.ref.WeakReference;

/**
 * Download Craft's one window. GameActivity hands the screen, touches and
 * the soft keyboard to libdownloadcraft.so (src/android.rs), which draws the
 * app with egui. This side passes on what only Android has: links shared or
 * opened with the app, pickers' answers (see Platform).
 */
public class MainActivity extends GameActivity {
    static volatile boolean visible;

    static {
        System.loadLibrary("downloadcraft");
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        Platform.activity = new WeakReference<>(this);
        Platform.windowComes();
        super.onCreate(savedInstanceState);
        // GameActivity draws under the status and navigation bars; the app
        // does not leave room for them, so keep it between the bars. (After
        // super.onCreate, which turns that on.)
        WindowCompat.setDecorFitsSystemWindows(getWindow(), true);
        Platform.channels(this);
        UpdateJob.plan(this);
        Platform.take(this, getIntent());
    }

    @Override
    protected void onNewIntent(Intent intent) {
        super.onNewIntent(intent);
        setIntent(intent);
        Platform.take(this, intent);
    }

    @Override
    protected void onResume() {
        super.onResume();
        visible = true;
        Platform.activity = new WeakReference<>(this);
    }

    @Override
    protected void onPause() {
        visible = false;
        super.onPause();
    }

    @Override
    protected void onActivityResult(int requestCode, int resultCode, Intent data) {
        super.onActivityResult(requestCode, resultCode, data);
        Platform.onResult(requestCode, resultCode, data);
    }
}
