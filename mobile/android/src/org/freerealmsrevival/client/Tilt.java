package org.freerealmsrevival.client;

import android.content.Context;
import android.hardware.Sensor;
import android.hardware.SensorEvent;
import android.hardware.SensorEventListener;
import android.hardware.SensorManager;
import android.hardware.display.DisplayManager;
import android.os.Handler;
import android.view.Display;
import android.view.Surface;

/** How the device is held, measured only while the game asks for it. This needs no permission. */
final class Tilt implements SensorEventListener {
    private final SensorManager sensors;
    private final Sensor gravity;
    private final Display display;
    private boolean on;
    private float x, y, z;

    Tilt(Context app) {
        sensors = app.getSystemService(SensorManager.class);
        Sensor best = sensors.getDefaultSensor(Sensor.TYPE_GRAVITY);
        gravity = best != null ? best : sensors.getDefaultSensor(Sensor.TYPE_ACCELEROMETER);
        display = app.getSystemService(DisplayManager.class).getDisplay(Display.DEFAULT_DISPLAY);
    }

    boolean known() {
        return gravity != null;
    }

    /** The measurements come on the thread of `handler`. */
    void want(boolean wanted, Handler handler) {
        if (wanted == on || gravity == null) return;
        on = wanted;
        x = y = z = 0;
        if (on) sensors.registerListener(this, gravity, SensorManager.SENSOR_DELAY_GAME, handler);
        else sensors.unregisterListener(this);
    }

    /** Tell the client where down is on the screen, however the screen is turned. */
    void tell(long client) {
        if (!on || x == 0 && y == 0 && z == 0) return;
        // The sensor measures what holds the device up, along the axes of the device as it was made.
        switch (display.getRotation()) {
            case Surface.ROTATION_90 -> Native.tilt(client, y, -x, -z);
            case Surface.ROTATION_180 -> Native.tilt(client, x, y, -z);
            case Surface.ROTATION_270 -> Native.tilt(client, -y, x, -z);
            default -> Native.tilt(client, -x, -y, -z);
        }
    }

    @Override
    public void onSensorChanged(SensorEvent event) {
        x = event.values[0];
        y = event.values[1];
        z = event.values[2];
    }

    @Override
    public void onAccuracyChanged(Sensor sensor, int accuracy) {}
}
