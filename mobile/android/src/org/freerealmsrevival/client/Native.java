package org.freerealmsrevival.client;

import android.content.Context;
import android.view.Surface;

/**
 * The Rust client, `app/src/android.rs`. Only {@link Game} makes the calls with a client or a task, and
 * only on the game thread. A call that fails throws a RuntimeException.
 */
final class Native {
    static {
        System.loadLibrary("fr_app");
    }

    static final int DOWN = 0, MOVE = 1, UP = 2, CANCEL = 3;
    /** What {@link #frame} adds up. */
    static final int TYPING = 1, WORLD = 2, TILT = 4;
    /** What {@link #world} says. */
    static final int NO_WORLD = 1, STOPPING = 2, STOPPED = 3, WORLD_FAILED = 4;
    /** What {@link #standing} says: nothing to play, the world of the phone's backup, a world. */
    static final int NOTHING = 0, KEPT = 1, PRESENT = 2;

    static native void arrive(String save, String mark, String device);
    static native long start(Context app, Surface surface, String folder, String save, int width, int height,
            boolean noBc);
    static native void surface(long client, Surface surface);
    static native void resize(long client, int width, int height, float scale, float left, float top, float right,
            float bottom);
    static native void open(long client, String folder);
    static native boolean playable(long client);
    static native void touch(long client, int id, int phase, float x, float y);
    static native void release(long client);
    static native boolean back(long client);
    static native void leave(long client);
    static native boolean saving(long client);
    static native void lowMemory(long client);
    static native void shortOfMemory(long client, boolean on);
    static native void canTilt(long client);
    static native void tilt(long client, float x, float y, float z);
    static native void calm(long client, boolean on);
    static native void stop(long client);
    static native void write(long client, String line, boolean done);
    static native String text(long client);
    /** Where the player writes: x, y, width, height and size of the letters in points, and what (see
     *  {@link GameActivity#lineAt}); empty when nothing is being written. */
    static native String line(long client);
    /** The font file of those letters. */
    static native String letters(long client);
    /** The keyboard covers so many points at the bottom. */
    static native void keyboard(long client, float covered);
    static native void leaveLine(long client, String line);
    static native int frame(long client, float dt);

    static native int world(long client);
    static native int standing(long client);
    static native boolean broken(long client);
    static native void newWorld(long client);
    static native void hold(long client);

    static native long join(long client, String device, String code);
    static native long fromBackup(long client, String device);
    static native long earlier(long client, String device, String name, boolean restore);
    static native String status(long task);
    static native void answer(long task, int answer);
    static native boolean cancel(long task);
    static native void end(long task);

    // From any thread.
    static native void focus(boolean otherMusic, boolean silenced);
    static native String code(byte[] grey, int width, int height, int row);

    private Native() {}
}
