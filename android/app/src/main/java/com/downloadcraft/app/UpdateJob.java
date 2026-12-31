package com.downloadcraft.app;

import android.app.PendingIntent;
import android.app.job.JobInfo;
import android.app.job.JobParameters;
import android.app.job.JobScheduler;
import android.app.job.JobService;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;

import androidx.core.app.NotificationCompat;
import androidx.core.app.NotificationManagerCompat;

import java.net.HttpURLConnection;
import java.net.URL;

/**
 * Looks for a new version twice a day, also while the app is closed, and
 * says so in a notification: once for each version. Tapping it opens the
 * app, which shows its Update card. Nothing is downloaded here.
 */
public class UpdateJob extends JobService {
    private static final int JOB = 77;
    private static final int NOTICE = 1078;
    private static final String RELEASES = "https://github.com/hungry-detective/downloadcraft/releases/";

    /** Asked at every start of the app: "Check by itself" in About decides. */
    static void plan(Context ctx) {
        try {
            JobScheduler js = ctx.getSystemService(JobScheduler.class);
            boolean on = !"0".equals(Platform.prefs(ctx).getString("update_check", "1"));
            if (!on) {
                js.cancel(JOB);
            } else if (js.getPendingJob(JOB) == null) {
                js.schedule(new JobInfo.Builder(JOB, new ComponentName(ctx, UpdateJob.class))
                        .setPeriodic(12 * 60 * 60 * 1000L)
                        .setRequiredNetworkType(JobInfo.NETWORK_TYPE_ANY)
                        .setPersisted(true)
                        .build());
            }
        } catch (Exception e) {
            android.util.Log.w("DownloadCraft", "no update job", e);
        }
    }

    @Override
    public boolean onStartJob(JobParameters params) {
        new Thread(() -> {
            try {
                String tag = newest();
                if (tag != null && newer(tag, versionOf(this)) && hasApk(tag)) tell(this, tag);
            } catch (Exception e) {
                android.util.Log.w("DownloadCraft", "update check failed", e);
            }
            jobFinished(params, false);
        }, "update-check").start();
        return true;
    }

    @Override
    public boolean onStopJob(JobParameters params) {
        return false;
    }

    private static HttpURLConnection head(String url) throws Exception {
        HttpURLConnection c = (HttpURLConnection) new URL(url).openConnection();
        c.setRequestMethod("HEAD");
        c.setInstanceFollowRedirects(false);
        c.setConnectTimeout(20000);
        c.setReadTimeout(20000);
        return c;
    }

    /** "v0.15.5": where ".../releases/latest" leads. */
    private static String newest() throws Exception {
        HttpURLConnection c = head(RELEASES + "latest");
        try {
            String to = c.getHeaderField("Location");
            int at = to == null ? -1 : to.indexOf("/releases/tag/");
            return at < 0 ? null : to.substring(at + "/releases/tag/".length());
        } finally {
            c.disconnect();
        }
    }

    /** The Android file can come later than the release, or not at all. */
    private static boolean hasApk(String tag) throws Exception {
        HttpURLConnection c = head(RELEASES + "download/" + tag + "/DownloadCraft-" + tag.substring(1) + "-android.apk");
        try {
            return c.getResponseCode() < 400;
        } finally {
            c.disconnect();
        }
    }

    private static String versionOf(Context ctx) throws Exception {
        return ctx.getPackageManager().getPackageInfo(ctx.getPackageName(), 0).versionName;
    }

    /** Whether tag "v1.2.3" is newer than version "1.2.2". */
    static boolean newer(String tag, String have) {
        if (!tag.matches("v\\d+(\\.\\d+)*")) return false;
        String[] a = tag.substring(1).split("\\."), b = have.split("[^0-9]+");
        for (int i = 0; i < Math.max(a.length, b.length); i++) {
            int x = i < a.length ? Integer.parseInt(a[i]) : 0;
            int y = i < b.length && !b[i].isEmpty() ? Integer.parseInt(b[i]) : 0;
            if (x != y) return x > y;
        }
        return false;
    }

    /** The notification, once for each version. */
    static synchronized void tell(Context ctx, String tag) {
        SharedPreferences p = Platform.prefs(ctx);
        if (!Platform.canNotify(ctx) || tag.equals(p.getString("update_told", ""))) return;
        Platform.channels(ctx);
        Intent open = new Intent(ctx, MainActivity.class).putExtra("update", true)
                .addFlags(Intent.FLAG_ACTIVITY_NEW_TASK | Intent.FLAG_ACTIVITY_SINGLE_TOP | Intent.FLAG_ACTIVITY_CLEAR_TOP);
        NotificationCompat.Builder b = new NotificationCompat.Builder(ctx, Platform.CHANNEL_NEWS)
                .setSmallIcon(R.drawable.ic_stat_download)
                .setContentTitle("New update available")
                .setContentText("Download Craft " + tag + " is out. Tap to update.")
                .setContentIntent(PendingIntent.getActivity(ctx, 78, open, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT))
                .setAutoCancel(true);
        NotificationManagerCompat.from(ctx).notify(NOTICE, b.build());
        p.edit().putString("update_told", tag).apply();
    }
}
