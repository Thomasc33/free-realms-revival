package org.freerealmsrevival.client;

import android.animation.ValueAnimator;
import android.annotation.SuppressLint;
import android.app.ActivityManager;
import android.content.Context;
import android.os.Build;
import android.os.Handler;
import android.os.HandlerThread;
import android.provider.Settings;
import android.util.Log;
import android.view.Choreographer;
import android.view.Surface;
import java.io.File;
import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Paths;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.TimeUnit;
import java.util.function.Consumer;

/**
 * One run of the Rust client, on a thread of its own: opening the packs and drawing would keep the
 * interface's thread too busy. The activity calls this from its own thread, and every method only
 * leaves a job for the game thread, except for {@link #hide}, which waits.
 */
final class Game {
    /** What the activity has to know; called on the game thread. */
    interface Shell {
        /** The player wants to write a line, which begins with this. */
        void typing(String text);

        /** Where that line stands now, as {@link Native#line} says it, with the file of its letters. */
        void lineAt(String place, String letters);

        /** Nothing is being written any more. */
        void lineGone();

        /** Back was pressed and the game had nothing to close. */
        void nothingToClose();

        /** The client could not start. */
        void failed(String why);

        /** The game folder was opened, or the game began or ended to be playable: it says why not itself. */
        void opened(boolean playable, boolean worldFailed);

        /** There is no world yet, or only that of a backup (`first`), or the player wants to move it. No frames
         *  until {@link #uncover}. */
        void world(boolean first);

        /** After {@link #stand}: one of `Native.NOTHING`, `KEPT` and `PRESENT`, and whether the world cannot be
         *  read while the backup has one. */
        void standing(int standing, boolean broken);

        /** After {@link #hold}: the world is stopped, or could not be saved. */
        void held(boolean saved);

        /** What the task with this number says now, as JSON; null when it could not begin. */
        void task(int number, String status);
    }

    /** The view: pixels, pixels per point, and what is covered, in points. */
    record Layout(int width, int height, float scale, float left, float top, float right, float bottom) {}

    /** Milliseconds between two looks at a world that stops, or at a task. */
    private static final int LOOK = 100;
    /** (R) Nanoseconds between two looks at the phone's memory. */
    private static final long MEMORY = 5_000_000_000L;
    /** (R) Nanoseconds between two calls to free some of it. */
    private static final long FREEING = 60_000_000_000L;
    /** (R) Milliseconds that the interface may stand still for the game thread. Android gives up at 5000. */
    private static final int PATIENCE = 2000;

    /**
     * One thread for the life of the process. A new activity may come before the old one is gone, and
     * there can be only one solo world: here the old one always ends first.
     */
    private static final Handler THREAD;

    static {
        HandlerThread thread = new HandlerThread("game");
        thread.start();
        THREAD = new Handler(thread.getLooper());
    }

    private final Context app;
    private final Shell shell;
    private final String folder, save;
    private final boolean noBc;
    private final Tilt tilt;

    // From here on only the game thread's.
    private long client, task;
    private int number;
    private String told, place = "";
    private boolean over, visible, drawable, covered, waiting, playable, keptAlive, shortOfMemory;
    private long last, looked, freed;
    private final Choreographer.FrameCallback frame = this::frame;
    private final Runnable look = this::look, holding = this::holding, saving = this::saving;

    Game(Context app, Shell shell, File folder, File save, boolean noBc) {
        this.app = app;
        this.shell = shell;
        this.folder = folder.getPath();
        this.save = save.getPath();
        this.noBc = noBc;
        tilt = new Tilt(app);
    }

    /**
     * Words that only this phone says: Android's number for this app on this phone, which no backup and no
     * move to another phone carries along. So a world that came along is told from one that was played here.
     * Empty when Android does not tell it.
     */
    @SuppressLint("HardwareIds")
    private String mark() {
        String id = Settings.Secure.getString(app.getContentResolver(), Settings.Secure.ANDROID_ID);
        return id == null ? "" : id;
    }

    /** The view has a window of this size. The first one starts the client. */
    void show(Surface surface, Layout layout) {
        THREAD.post(() -> {
            if (over || !surface.isValid()) return;
            try {
                if (client == 0) {
                    Native.arrive(save, mark(), Build.MODEL);
                    shortOfMemory = false;
                    client = Native.start(app, surface, folder, save, layout.width, layout.height, noBc);
                    if (tilt.known()) Native.canTilt(client);
                    calm();
                    apply(layout);
                    opened();
                } else {
                    // The size first: the new surface is made ready with it.
                    apply(layout);
                    if (!drawable) Native.surface(client, surface);
                }
                drawable = true;
            } catch (RuntimeException | UnsatisfiedLinkError error) {
                Log.e("FreeRealms", "cannot draw", error);
                // The window may have gone meanwhile; then the next one gets its try.
                if (!surface.isValid()) return;
                over = true;
                shell.failed(error.getMessage());
            }
            next();
        });
    }

    /** Effects flash less when the phone is set to no animations. */
    private void calm() {
        Native.calm(client, !ValueAnimator.areAnimatorsEnabled());
    }

    void resize(Layout layout) {
        with(client -> apply(layout));
    }

    private void apply(Layout at) {
        Native.resize(client, at.width, at.height, at.scale, at.left, at.top, at.right, at.bottom);
    }

    /**
     * The view's window goes away. Waits until the client has let go of it, as Android demands; that is at
     * most a frame, for nothing on the game thread waits for a save. Should the client just be opening its
     * files, it finds a dead window later, which is only a failed frame.
     */
    void hide() {
        CountDownLatch done = new CountDownLatch(1);
        THREAD.post(() -> {
            drawable = false;
            if (client != 0) Native.surface(client, null);
            done.countDown();
        });
        try {
            if (!done.await(PATIENCE, TimeUnit.MILLISECONDS)) Log.w("FreeRealms", "the window went before the game let go of it");
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
    }

    /** The app is on the screen again. The game files may have been copied in meanwhile. */
    void enter() {
        THREAD.post(() -> {
            visible = true;
            if (client != 0) calm();
            // Never under a screen that moves the world or puts the files right.
            if (client != 0 && !covered && !Native.playable(client)) {
                Native.open(client, null);
                opened();
            }
            next();
        });
    }

    /** The app has left the screen, and Android may end it without a word: save, and stay until that is done. */
    void leave() {
        SaveService.keep(app);
        THREAD.post(() -> {
            visible = false;
            tilt.want(false, THREAD);
            if (keptAlive) SaveService.release(app);
            keptAlive = true;
            if (client != 0) Native.leave(client);
            THREAD.removeCallbacks(saving);
            saving();
        });
    }

    private void saving() {
        if (client != 0 && Native.saving(client)) {
            THREAD.postDelayed(saving, LOOK);
            return;
        }
        if (keptAlive) SaveService.release(app);
        keptAlive = false;
    }

    /** The end of this run: the world is saved and its server stopped. */
    void stop() {
        SaveService.keep(app);
        THREAD.post(() -> {
            over = true;
            tilt.want(false, THREAD);
            Choreographer.getInstance().removeFrameCallback(frame);
            THREAD.removeCallbacks(holding);
            endNow();
            if (client != 0) Native.stop(client);
            client = 0;
            THREAD.removeCallbacks(saving);
            saving();
            SaveService.release(app);
        });
    }

    void touch(int id, int phase, float x, float y) {
        with(client -> Native.touch(client, id, phase, x, y));
    }

    void release() {
        with(Native::release);
    }

    void write(String line, boolean done) {
        with(client -> Native.write(client, line, done));
    }

    /** The keyboard covers so many points at the bottom. */
    void keyboard(float covered) {
        with(client -> Native.keyboard(client, covered));
    }

    /** The keyboard went away. */
    void leaveLine(String line) {
        with(client -> Native.leaveLine(client, line));
    }

    void lowMemory() {
        with(Native::lowMemory);
    }

    void back() {
        THREAD.post(() -> {
            if (client == 0 || !Native.back(client)) shell.nothingToClose();
        });
    }

    /** Another screen is over the game: no frames. */
    void cover() {
        THREAD.post(() -> {
            covered = true;
            tilt.want(false, THREAD);
            if (client != 0) Native.release(client);
        });
    }

    void uncover() {
        THREAD.post(() -> {
            covered = false;
            next();
        });
    }

    /** Open the game folder again, or another one (not null). */
    void open(File folder) {
        with(client -> {
            Native.open(client, folder == null ? null : folder.getPath());
            opened();
        });
    }

    private void opened() {
        playable = Native.playable(client);
        shell.opened(playable, Native.world(client) == Native.WORLD_FAILED);
    }

    private void with(Consumer<Long> job) {
        THREAD.post(() -> {
            if (client != 0) job.accept(client);
        });
    }

    private void next() {
        if (waiting || over || client == 0 || !visible || !drawable || covered) return;
        waiting = true;
        last = 0;
        Choreographer.getInstance().postFrameCallback(frame);
    }

    private void frame(long now) {
        waiting = false;
        if (over || client == 0 || !visible || !drawable || covered) return;
        long before = last;
        float dt = before == 0 ? 1 / 60f : (now - before) / 1e9f;
        tilt.tell(client);
        watchMemory(now);
        int wanted = Native.frame(client, dt);
        tilt.want((wanted & Native.TILT) != 0, THREAD);
        if (Native.playable(client) != playable) opened();
        boolean first = Native.world(client) == Native.NO_WORLD;
        if (first || (wanted & Native.WORLD) != 0) {
            covered = true;
            tilt.want(false, THREAD);
            Native.release(client);
            shell.world(first);
        }
        next();
        last = now;
        boolean typing = (wanted & Native.TYPING) != 0;
        if (typing || !place.isEmpty()) {
            String at = Native.line(client);
            if (at.isEmpty()) shell.lineGone();
            else if (!at.equals(place)) shell.lineAt(at, Native.letters(client));
            place = at;
        }
        if (typing) shell.typing(Native.text(client));
    }

    /** Whether the phone runs short of memory: from Android 14 on it does not say so by itself. */
    private void watchMemory(long now) {
        if (now - looked < MEMORY) return;
        looked = now;
        var memory = new ActivityManager.MemoryInfo();
        app.getSystemService(ActivityManager.class).getMemoryInfo(memory);
        long available = available();
        boolean low = memory.lowMemory || available < memory.threshold;
        if (low && (freed == 0 || now - freed >= FREEING)) {
            freed = now;
            Native.lowMemory(client);
        }
        // (R) It is over with half as much again. Until then the view stays as it is, or it would grow into the next shortage.
        boolean still = low || shortOfMemory && available < memory.threshold * 3 / 2;
        if (still != shortOfMemory) Native.shortOfMemory(client, still);
        shortOfMemory = still;
    }

    /** Bytes that a program can still get. `MemoryInfo.availMem` also counts pages that the system must keep. */
    private static long available() {
        try (var lines = Files.lines(Paths.get("/proc/meminfo"))) {
            var line = lines.filter(one -> one.startsWith("MemAvailable:")).findFirst();
            return line.map(one -> Long.parseLong(one.replaceAll("\\D", "")) * 1024).orElse(Long.MAX_VALUE);
        } catch (IOException | RuntimeException unreadable) {
            return Long.MAX_VALUE;
        }
    }

    // The player's world.

    void newWorld() {
        with(Native::newWorld);
    }

    /** Ask what there is to play. The world must be stopped, or not be there yet. */
    void stand() {
        with(client -> {
            int standing = Native.standing(client);
            shell.standing(standing, standing == Native.PRESENT && Native.broken(client));
        });
    }

    /** Stop the solo server, which saves, before anything touches the world. {@link #open} goes on. */
    void hold() {
        with(client -> {
            Native.hold(client);
            holding();
        });
    }

    private void holding() {
        if (client == 0) return;
        int world = Native.world(client);
        if (world == Native.STOPPING) THREAD.postDelayed(holding, LOOK);
        else shell.held(world != Native.WORLD_FAILED);
    }

    /** Meet the PC that shows `code`, as the task `number`. */
    void join(int number, String device, String code) {
        begin(number, client -> Native.join(client, device, code));
    }

    /** Go on with the world of the phone's backup. */
    void fromBackup(int number, String device) {
        begin(number, client -> Native.fromBackup(client, device));
    }

    /** List the earlier worlds, after deleting the one called `name` or going back to it. */
    void earlier(int number, String device, String name, boolean restore) {
        begin(number, client -> Native.earlier(client, device, name, restore));
    }

    private interface Begin {
        long task(long client);
    }

    private void begin(int number, Begin begin) {
        with(client -> {
            endNow();
            this.number = number;
            task = begin.task(client);
            if (task == 0) shell.task(number, null);
            else look();
        });
    }

    private void look() {
        if (task == 0) return;
        String status = Native.status(task);
        if (!status.equals(told)) shell.task(number, told = status);
        THREAD.postDelayed(look, LOOK);
    }

    void answer(int answer) {
        THREAD.post(() -> {
            if (task != 0) Native.answer(task, answer);
        });
    }

    /** Stop the task. The answer, on the game thread, is false when it is too late. */
    void cancel(Consumer<Boolean> stopped) {
        THREAD.post(() -> stopped.accept(task == 0 || Native.cancel(task)));
    }

    void end() {
        THREAD.post(this::endNow);
    }

    private void endNow() {
        THREAD.removeCallbacks(look);
        if (task != 0) Native.end(task);
        task = 0;
        told = null;
    }
}
