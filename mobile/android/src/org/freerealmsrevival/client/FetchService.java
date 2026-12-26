package org.freerealmsrevival.client;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.app.Service;
import android.content.Intent;
import android.content.pm.ServiceInfo;
import android.os.Handler;
import android.os.IBinder;
import android.os.Looper;
import android.os.PowerManager;

/**
 * Keeps the app alive while it downloads and another app is on the screen. Android demands a notification
 * for that. The app does not ask to show it: from Android 13 on the player finds it only in the list of
 * active apps, and the download runs all the same.
 */
public final class FetchService extends Service {
    private static final String CHANNEL = "download";
    private static final int ID = 1;
    /** (R) Milliseconds between two looks at the download. */
    private static final int LOOK = 1000;

    private final Handler main = new Handler(Looper.getMainLooper());
    private final Runnable look = this::look;
    private PowerManager.WakeLock awake;
    private String shown;

    @Override
    public void onCreate() {
        super.onCreate();
        awake = ((PowerManager) getSystemService(POWER_SERVICE)).newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "freerealms:download");
        awake.setReferenceCounted(false);
        var channel = new NotificationChannel(CHANNEL, getString(R.string.download), NotificationManager.IMPORTANCE_LOW);
        ((NotificationManager) getSystemService(NOTIFICATION_SERVICE)).createNotificationChannel(channel);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        shown = null;
        main.removeCallbacks(look);
        look();
        // Not made again by itself: the download goes on when the player opens the app.
        return START_NOT_STICKY;
    }

    private void look() {
        Fetch.Status status = Fetch.of(this).status();
        String text = status.away() ? getString(R.string.waiting) : Words.amount(status);
        if (!text.equals(shown)) {
            shown = text;
            // Also when it has ended already: Android demands it after every start.
            startForeground(ID, notification(text, status), ServiceInfo.FOREGROUND_SERVICE_TYPE_DATA_SYNC);
        }
        if (!status.running()) {
            stopSelf();
            return;
        }
        // Without a connection there is nothing to stay awake for.
        if (status.away()) awake.release();
        else awake.acquire(10L * LOOK);
        main.postDelayed(look, LOOK);
    }

    private Notification notification(String text, Fetch.Status status) {
        Intent open = new Intent(this, GameActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        return new Notification.Builder(this, CHANNEL)
                .setSmallIcon(android.R.drawable.stat_sys_download)
                .setContentTitle(getString(R.string.download))
                .setContentText(text)
                .setProgress(1000, Words.permille(status), status.total() == 0)
                .setContentIntent(PendingIntent.getActivity(this, 0, open, PendingIntent.FLAG_IMMUTABLE))
                .setOngoing(true)
                .setOnlyAlertOnce(true)
                .build();
    }

    /** Android 15 and later allow six hours a day. The rest comes when the player opens the app. */
    @Override
    public void onTimeout(int id, int type) {
        stopSelf();
    }

    /** Also when the player swipes the app away. */
    @Override
    public void onDestroy() {
        main.removeCallbacks(look);
        awake.release();
        if (!GameActivity.onScreen) Fetch.of(this).pause();
        super.onDestroy();
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
