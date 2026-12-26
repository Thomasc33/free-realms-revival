package org.freerealmsrevival.client;

import android.app.Service;
import android.content.Context;
import android.content.Intent;
import android.os.IBinder;
import android.util.Log;

/**
 * Does nothing, but Android neither ends nor freezes an app that has one: it runs while the game saves after
 * it left the screen, and while a transfer still has its short time there. An ordinary service may do so for about a minute, which needs no notification.
 */
public final class SaveService extends Service {
    private static int needed;

    static synchronized void keep(Context app) {
        needed++;
        try {
            app.startService(new Intent(app, SaveService.class));
        } catch (IllegalStateException e) {
            // Too long in the background. The save begins all the same.
            Log.w("FreeRealms", "nothing keeps the app alive off the screen");
        }
    }

    static synchronized void release(Context app) {
        if (--needed == 0) app.stopService(new Intent(app, SaveService.class));
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int id) {
        return START_NOT_STICKY;
    }

    @Override
    public IBinder onBind(Intent intent) {
        return null;
    }
}
