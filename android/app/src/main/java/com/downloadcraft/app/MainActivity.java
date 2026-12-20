package com.downloadcraft.app;

import android.os.Bundle;
import androidx.core.view.WindowCompat;
import com.google.androidgamesdk.GameActivity;

/**
 * Download Craft's one window. GameActivity hands the screen, touches and
 * the soft keyboard to libdownloadcraft.so (src/android.rs), which draws the
 * app with egui.
 */
public class MainActivity extends GameActivity {
    static {
        System.loadLibrary("downloadcraft");
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        // GameActivity draws under the status and navigation bars; the app
        // does not leave room for them, so keep it between the bars. (After
        // super.onCreate, which turns that on.)
        WindowCompat.setDecorFitsSystemWindows(getWindow(), true);
    }
}
