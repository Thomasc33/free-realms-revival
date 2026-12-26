package org.freerealmsrevival.client;

import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.os.Handler;
import android.os.Looper;
import android.util.Log;
import java.io.File;
import java.util.function.Consumer;

/**
 * The game's files that the app downloads itself, `fetch/src/android.rs`: private to the app, and one for
 * the life of the process, because the download goes on when the screen is gone. The main thread's only.
 */
final class Fetch {
    static {
        System.loadLibrary("fr_app");
    }

    /** `Phase` and `Problem` in `fetch/src/job.rs`. */
    static final int IDLE = 0, LISTING = 1, COMPARING = 2, DOWNLOADING = 3, WAITING = 4, CHECKING = 5, READY = 6, FAILED = 7;
    static final int NO_SPACE = 1, OFFLINE = 2, NOT_ALLOWED = 3, HOST = 4, DAMAGED = 5, RELEASE = 6, DISK = 7;

    record Status(int phase, int problem, long done, long total, long need, long disk) {
        boolean running() {
            return phase != IDLE && phase != READY && phase != FAILED;
        }

        /** It runs, but only a connection brings it on. */
        boolean away() {
            return phase == WAITING && (problem == OFFLINE || problem == NOT_ALLOWED);
        }
    }

    private static final String WANTED = "downloading", WITHOUT = "without";
    private static Fetch only;

    private final Context app;
    private final SharedPreferences kept;
    /** Holds the downloads and is itself no game folder. */
    final File root;
    private final long fetch;
    /** Moves the older files back. Nobody else may use the native side meanwhile. */
    private Thread returning;

    static Fetch of(Context context) {
        if (only == null) only = new Fetch(context.getApplicationContext());
        return only;
    }

    private Fetch(Context app) {
        this.app = app;
        Web.start(app);
        kept = app.getSharedPreferences("download", Context.MODE_PRIVATE);
        root = new File(app.getNoBackupFilesDir(), "game");
        fetch = create(Web.class, root.getPath());
    }

    /** Without a folder for the downloads there are none. */
    boolean works() {
        return fetch != 0 && returning == null;
    }

    /** What this version of the app plays with, once it is all there; or null. */
    File current() {
        return folder(false);
    }

    /**
     * Only an earlier version's files are here. The server in this app is newer than they are, so it must
     * not open the player's world with them, unless {@link #olderPlays} says so.
     */
    boolean outdated() {
        return current() == null && folder(true) != null;
    }

    /** Whether they do for playing all the same, because only the patch number of their release differs. */
    boolean olderPlays() {
        return works() && olderPlays(fetch);
    }

    /**
     * Give up on the update for now. `then` hears of the older files, whole again; or of null if they are not for
     * playing. It can take seconds, so it runs beside the main thread, and until then nothing here {@link #works}.
     */
    void goBack(Consumer<File> then) {
        if (!works()) return;
        returning = new Thread(() -> {
            String folder = goBack(fetch);
            new Handler(Looper.getMainLooper()).post(() -> {
                settle();
                then.accept(folder == null ? null : new File(folder));
            });
        }, "older files");
        returning.start();
    }

    /** Wait until the older files are back, if they are on their way. */
    void settle() {
        while (returning != null) {
            try {
                returning.join();
                returning = null;
            } catch (InterruptedException e) {
                Log.w("FreeRealms", "download: still waiting");
            }
        }
    }

    private File folder(boolean older) {
        String folder = works() ? folder(fetch, older) : null;
        return folder == null ? null : new File(folder);
    }

    /** What the player's own folder lacks, in a sentence, unless the player has said to play without it; or null. */
    String lacks(File own) {
        String lacks = works() ? lacks(fetch, own.getPath()) : null;
        return lacks == null || lacks.equals(kept.getString(WITHOUT, null)) ? null : lacks;
    }

    /** Whether the player's own folder is of another release: then it is left alone. */
    boolean foreign(File own) {
        return works() && foreign(fetch, own.getPath());
    }

    void playWithout(String lacks) {
        kept.edit().putString(WITHOUT, lacks).apply();
    }

    /** From now on {@link #start} brings what `own` lacks, or with null the app's own copy of the files. */
    void bring(File own) {
        if (works()) bring(fetch, own == null ? null : own.getPath());
    }

    Status status() {
        if (returning != null) return new Status(IDLE, 0, 0, 0, 0, 0);
        long[] all = works() ? status(fetch) : new long[] {FAILED, DISK, 0, 0, 0, 0};
        return new Status((int) all[0], (int) all[1], all[2], all[3], all[4], all[5]);
    }

    /** Whether the player wants the download to run, so that it goes on after the app was ended. */
    boolean wanted() {
        return kept.getBoolean(WANTED, false);
    }

    void forget() {
        kept.edit().putBoolean(WANTED, false).apply();
    }

    /** Call it while the app is on the screen: Android starts the service that goes on afterwards only then. */
    void start(boolean mobileData, boolean repair) {
        if (!works()) return;
        kept.edit().putBoolean(WANTED, true).apply();
        start(fetch, mobileData, repair);
        try {
            app.startForegroundService(new Intent(app, FetchService.class));
        } catch (IllegalStateException e) {
            // It runs all the same, for as long as the app is on the screen.
            Log.w("FreeRealms", "download: " + e.getClass().getSimpleName());
        }
    }

    /** Stop soon. The player's wish stays, unless {@link #forget} was called. */
    void pause() {
        if (!works() || !status().running()) return;
        pause(fetch);
        Web.stopAll();
    }

    /** Remove what the current files have replaced. Nothing may be reading it any more. */
    void tidy() {
        if (works()) tidy(fetch);
    }

    private static native long create(Class<?> web, String folder);
    private static native String folder(long fetch, boolean older);
    private static native boolean olderPlays(long fetch);
    private static native String goBack(long fetch);
    private static native String lacks(long fetch, String own);
    private static native boolean foreign(long fetch, String own);
    private static native void bring(long fetch, String own);
    private static native void start(long fetch, boolean mobileData, boolean repair);
    private static native void pause(long fetch);
    private static native long[] status(long fetch);
    private static native void tidy(long fetch);
}
