package org.freerealmsrevival.client;

import android.annotation.SuppressLint;
import android.content.Context;
import android.graphics.ImageFormat;
import android.hardware.camera2.CameraAccessException;
import android.hardware.camera2.CameraCaptureSession;
import android.hardware.camera2.CameraCharacteristics;
import android.hardware.camera2.CameraDevice;
import android.hardware.camera2.CameraManager;
import android.hardware.camera2.CaptureRequest;
import android.hardware.camera2.params.OutputConfiguration;
import android.hardware.camera2.params.SessionConfiguration;
import android.media.Image;
import android.media.ImageReader;
import android.os.Handler;
import android.os.HandlerThread;
import android.util.Log;
import android.util.Size;
import android.view.Surface;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import java.nio.ByteBuffer;
import java.util.List;

/**
 * The camera, looking for the code that the PC shows. The code is a secret: it goes to `found` and nowhere
 * else, and no picture is kept. It runs while this view has a window.
 */
final class Scanner extends SurfaceView implements SurfaceHolder.Callback {
    /** All are called on the main thread. */
    interface Eyes {
        void found(String code);

        /** A code that is not ours. */
        void other();

        void noCamera();
    }

    /** Every transfer code starts like this (`savesync/README.md`). */
    private static final String START = "FRW1/";

    private final Eyes eyes;
    private final CameraManager cameras;
    private final HandlerThread thread = new HandlerThread("camera");
    private final Handler handler;
    private final Handler main;
    private String camera;
    private Size size;

    // The camera thread's.
    private CameraDevice device;
    private ImageReader pictures;
    private boolean ended;
    /** The camera was asked for and has not answered. */
    private boolean opening;
    /** Nobody needs this thread any more. */
    private boolean left;

    Scanner(Context context, Eyes eyes) {
        super(context);
        this.eyes = eyes;
        cameras = (CameraManager) context.getSystemService(Context.CAMERA_SERVICE);
        main = new Handler(context.getMainLooper());
        thread.start();
        handler = new Handler(thread.getLooper());
        setContentDescription("Camera");
        // Above the game's own window, and still below the buttons.
        setZOrderMediaOverlay(true);
        try {
            choose();
        } catch (CameraAccessException | RuntimeException e) {
            trouble(e);
        }
        if (size != null) {
            getHolder().setFixedSize(size.getWidth(), size.getHeight());
            getHolder().addCallback(this);
        } else {
            main.post(eyes::noCamera);
        }
    }

    /** The first one on the back, or else any; and a picture that is fine enough for the code and no larger. */
    private void choose() throws CameraAccessException {
        for (String id : cameras.getCameraIdList()) {
            var about = cameras.getCameraCharacteristics(id);
            var sizes = about.get(CameraCharacteristics.SCALER_STREAM_CONFIGURATION_MAP);
            Integer facing = about.get(CameraCharacteristics.LENS_FACING);
            boolean back = facing != null && facing == CameraCharacteristics.LENS_FACING_BACK;
            if (sizes == null || camera != null && !back) continue;
            Size best = null;
            Size[] all = sizes.getOutputSizes(ImageFormat.YUV_420_888);
            for (Size one : all == null ? new Size[0] : all) {
                boolean fits = one.getWidth() <= 1280 && one.getWidth() * 3 == one.getHeight() * 4;
                if (fits && (best == null || one.getWidth() > best.getWidth())) best = one;
            }
            if (best == null) continue;
            camera = id;
            size = best;
            if (back) return;
        }
    }

    private void trouble(Exception why) {
        Log.w("FreeRealms", "camera: " + why.getClass().getSimpleName());
    }

    private void fail() {
        stopNow();
        main.post(eyes::noCamera);
    }

    @Override
    public void surfaceCreated(SurfaceHolder holder) {}

    /** Also for the size asked for, and only that one goes to the camera. */
    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        if (width != size.getWidth() || height != size.getHeight()) return;
        Surface surface = holder.getSurface();
        handler.post(() -> open(surface));
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        stop();
    }

    /** The camera is free again soon after. This view is not used again. */
    void stop() {
        handler.post(() -> {
            left = true;
            stopNow();
        });
    }

    private void stopNow() {
        ended = true;
        if (device != null) device.close();
        if (pictures != null) pictures.close();
        device = null;
        pictures = null;
        leave();
    }

    /** Not before a camera that is just opening has answered: without this thread nobody would close it. */
    private void leave() {
        if (left && !opening) thread.quitSafely();
    }

    @SuppressLint("MissingPermission") // The world's screen asked for it.
    private void open(Surface surface) {
        if (ended || device != null || pictures != null) return;
        pictures = ImageReader.newInstance(size.getWidth(), size.getHeight(), ImageFormat.YUV_420_888, 2);
        pictures.setOnImageAvailableListener(this::look, handler);
        opening = true;
        try {
            cameras.openCamera(camera, new CameraDevice.StateCallback() {
                @Override
                public void onOpened(CameraDevice opened) {
                    opening = false;
                    if (ended) {
                        opened.close();
                        leave();
                        return;
                    }
                    device = opened;
                    begin(surface);
                }

                @Override
                public void onDisconnected(CameraDevice gone) {
                    opening = false;
                    gone.close();
                    fail();
                }

                @Override
                public void onError(CameraDevice broken, int error) {
                    opening = false;
                    broken.close();
                    fail();
                }
            }, handler);
        } catch (CameraAccessException | RuntimeException e) {
            opening = false;
            trouble(e);
            fail();
        }
    }

    private void begin(Surface surface) {
        try {
            CaptureRequest.Builder request = device.createCaptureRequest(CameraDevice.TEMPLATE_PREVIEW);
            request.addTarget(surface);
            request.addTarget(pictures.getSurface());
            // One without it ignores this.
            request.set(CaptureRequest.CONTROL_AF_MODE, CaptureRequest.CONTROL_AF_MODE_CONTINUOUS_PICTURE);
            var outputs = List.of(new OutputConfiguration(surface), new OutputConfiguration(pictures.getSurface()));
            device.createCaptureSession(new SessionConfiguration(SessionConfiguration.SESSION_REGULAR, outputs, handler::post,
                    new CameraCaptureSession.StateCallback() {
                        @Override
                        public void onConfigured(CameraCaptureSession session) {
                            if (ended) return;
                            try {
                                session.setRepeatingRequest(request.build(), null, handler);
                            } catch (CameraAccessException | RuntimeException e) {
                                trouble(e);
                                fail();
                            }
                        }

                        @Override
                        public void onConfigureFailed(CameraCaptureSession session) {
                            fail();
                        }
                    }));
        } catch (CameraAccessException | RuntimeException e) {
            trouble(e);
            fail();
        }
    }

    private void look(ImageReader reader) {
        if (ended) return;
        String code;
        try (Image picture = reader.acquireLatestImage()) {
            if (picture == null) return;
            Image.Plane grey = picture.getPlanes()[0];
            ByteBuffer buffer = grey.getBuffer();
            byte[] bytes = new byte[buffer.remaining()];
            buffer.get(bytes);
            code = Native.code(bytes, picture.getWidth(), picture.getHeight(), grey.getRowStride());
        } catch (RuntimeException e) {
            // A picture that nobody can read; the next one comes at once.
            trouble(e);
            return;
        }
        if (code == null) return;
        if (code.regionMatches(true, 0, START, 0, START.length())) {
            stopNow();
            main.post(() -> eyes.found(code));
        } else {
            main.post(eyes::other);
        }
    }
}
