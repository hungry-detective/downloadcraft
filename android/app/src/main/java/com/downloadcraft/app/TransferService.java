package com.downloadcraft.app;

import android.app.Notification;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.net.wifi.WifiManager;
import android.os.Build;
import android.os.IBinder;
import android.os.PowerManager;

import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;
import androidx.core.app.ServiceCompat;

/**
 * Keeps downloads going while the app is in the background: a foreground
 * service with one notice ("2 downloading · 4.1 MB/s", a progress bar, the
 * files, Pause all) and the phone kept awake on Wi-Fi. The downloads
 * themselves run in libdownloadcraft.so; Rust tells this service how they go
 * once a second ("transfers") and stops it when none runs.
 */
public class TransferService extends Service {
    static final int NOTICE_ID = 1001;
    static final String ACTION_PAUSE_ALL = "com.downloadcraft.app.PAUSE_ALL";
    static final String ACTION_UPDATE = "com.downloadcraft.app.UPDATE";

    private static volatile boolean running;
    /** Something is downloading. It can end before Android has started us. */
    private static volatile boolean wanted;
    private static volatile String title = "", text = "", lines = "";
    private static volatile int percent = -1;

    private PowerManager.WakeLock wake;
    private WifiManager.WifiLock wifi;

    /**
     * From Rust: args = {count, title, text, percent (-1 unknown), lines
     * ("\n" between files)}. A count of 0 stops the service.
     */
    static void update(Context ctx, String[] a) {
        int count = Integer.parseInt(a[0]);
        title = a[1];
        text = a[2];
        percent = Integer.parseInt(a[3]);
        lines = a.length > 4 ? a[4] : "";
        Context app = ctx.getApplicationContext();
        wanted = count > 0;
        if (count <= 0) {
            if (running) app.stopService(new Intent(app, TransferService.class));
            return;
        }
        Intent i = new Intent(app, TransferService.class).setAction(ACTION_UPDATE);
        if (!running) {
            try {
                // From the background Android may refuse (Android 12+):
                // the downloads still run while the app is kept.
                androidx.core.content.ContextCompat.startForegroundService(app, i);
            } catch (Exception e) {
                android.util.Log.w("DownloadCraft", "foreground service refused", e);
            }
        } else if (Platform.canNotify(app)) {
            NotificationManagerCompat.from(app).notify(NOTICE_ID, build(app));
        }
    }

    static Notification build(Context ctx) {
        Platform.channels(ctx);
        Intent pause = new Intent(ctx, TransferService.class).setAction(ACTION_PAUSE_ALL);
        PendingIntent pausePi = PendingIntent.getService(ctx, 1, pause, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, Platform.CHANNEL_RUNNING)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle(title)
                .setContentText(text)
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .setShowWhen(false)
                .setContentIntent(Platform.openApp(ctx))
                .setForegroundServiceBehavior(NotificationCompat.FOREGROUND_SERVICE_IMMEDIATE);
        // A file on its way to or from a PC has nothing to pause.
        if (!title.startsWith("Sending") && !title.startsWith("Receiving")) b.addAction(0, "Pause all", pausePi);
        if (percent >= 0) b.setProgress(100, percent, false);
        else b.setProgress(0, 0, true);
        if (!lines.isEmpty()) {
            NotificationCompat.InboxStyle s = new NotificationCompat.InboxStyle().setBigContentTitle(title);
            for (String l : lines.split("\n")) s.addLine(l);
            s.setSummaryText(text);
            b.setStyle(s);
        }
        return b.build();
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        if (intent != null && ACTION_PAUSE_ALL.equals(intent.getAction())) {
            Platform.incoming.add("cmd\tpauseall");
        }
        Notification n = build(this);
        int type = Build.VERSION.SDK_INT >= 29 ? ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC : 0;
        try {
            ServiceCompat.startForeground(this, NOTICE_ID, n, type);
        } catch (Exception e) {
            android.util.Log.w("DownloadCraft", "startForeground failed", e);
            stopSelf();
            return START_NOT_STICKY;
        }
        if (!wanted) {
            // Over already: the notice would have stayed for good.
            stopSelf();
            return START_NOT_STICKY;
        }
        if (!running) {
            running = true;
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            wake = pm.newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "DownloadCraft:downloads");
            wake.acquire(6 * 60 * 60 * 1000L);
            WifiManager wm = (WifiManager) getApplicationContext().getSystemService(WIFI_SERVICE);
            if (wm != null) {
                // Not LOW_LATENCY: that one works only with the screen on.
                wifi = wm.createWifiLock(WifiManager.WIFI_MODE_FULL_HIGH_PERF, "DownloadCraft:downloads");
                wifi.acquire();
            }
        }
        return START_NOT_STICKY;
    }

    @Override
    public void onTimeout(int startId, int fgsType) {
        // Android 15 limits data-sync services to 6 hours a day.
        stopSelf();
    }

    @Override
    public void onDestroy() {
        running = false;
        if (wake != null && wake.isHeld()) wake.release();
        if (wifi != null && wifi.isHeld()) wifi.release();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
