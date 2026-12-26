package org.freerealmsrevival.client;

import android.Manifest;
import android.app.Activity;
import android.content.Context;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.content.res.Configuration;
import android.graphics.Color;
import android.graphics.Insets;
import android.graphics.Rect;
import android.graphics.Typeface;
import android.media.AudioManager;
import android.os.Build;
import android.os.Bundle;
import android.text.Editable;
import android.text.InputFilter;
import android.text.InputType;
import android.text.TextWatcher;
import android.util.TypedValue;
import android.view.Gravity;
import android.view.KeyEvent;
import android.view.MotionEvent;
import android.view.SurfaceHolder;
import android.view.SurfaceView;
import android.view.View;
import android.view.WindowInsets;
import android.view.WindowInsetsController;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.FrameLayout;
import android.widget.LinearLayout;
import android.widget.TextView;
import android.window.OnBackInvokedDispatcher;
import java.io.File;
import java.util.List;
import java.util.function.Consumer;

/**
 * The whole app: a view for the {@link Game} to draw on, its fingers, a line to write in, and the screens
 * over it that bring the game's files and move the player's world.
 */
public final class GameActivity extends Activity implements SurfaceHolder.Callback, Game.Shell {
    private static final int LONGEST_LINE = 500;
    private static final int CAMERA = 1;

    /** Whether the player sees the app. */
    static boolean onScreen;

    private Game game;
    private FrameLayout root;
    private SurfaceView view;
    private EditText line;
    /** What is written in it, see {@link #become}, and the file of its letters. */
    private int entry = -1;
    /** Return empties the line, and the game is not to take that for writing. */
    private boolean emptying;
    private String font = "";
    private Focus focus;
    private Fetch fetch;
    /** The screen over the game, if there is one. */
    private Panel panel;
    /** Next to the client's own "Try again": for files that are damaged, and for a world that does not start. */
    private LinearLayout ways;
    private Button check, world;
    private boolean worldFailed;
    private Consumer<Boolean> cameraAnswer;
    private int width, height;
    /** What the system or a notch covers, in pixels: left, top, right, bottom. */
    private final int[] covered = new int[4];

    @Override
    protected void onCreate(Bundle state) {
        super.onCreate(state);
        root = new FrameLayout(this);
        view = new SurfaceView(this);
        view.getHolder().addCallback(this);
        view.setOnTouchListener((v, event) -> touch(event));
        root.addView(view, new FrameLayout.LayoutParams(-1, -1));
        line = makeLine();
        root.addView(line, new FrameLayout.LayoutParams(0, 0, Gravity.TOP | Gravity.LEFT));
        root.setOnApplyWindowInsetsListener((v, insets) -> {
            cover(insets);
            return insets;
        });
        setContentView(root);
        fullScreen();
        if (Build.VERSION.SDK_INT >= 33) {
            getOnBackInvokedDispatcher().registerOnBackInvokedCallback(OnBackInvokedDispatcher.PRIORITY_DEFAULT, this::back);
        }
        setVolumeControlStream(AudioManager.STREAM_MUSIC);
        focus = new Focus(getApplicationContext());
        fetch = Fetch.of(this);
        fetch.settle();
        ways = new LinearLayout(this);
        check = way(R.string.check_files, this::checkFiles);
        // The menu is out of reach then, and with it the PC's and the earlier worlds.
        world = way(R.string.your_world, () -> world(false));
        ways.setVisibility(View.GONE);
        root.addView(ways, new FrameLayout.LayoutParams(-2, -2, Gravity.BOTTOM | Gravity.CENTER_HORIZONTAL));
        game = new Game(getApplicationContext(), this, gameFolder(), saveFolder(), noBc());
    }

    /** For tests, on graphics that say they take the game's textures and do not: see README.md. */
    private boolean noBc() {
        boolean debug = (getApplicationInfo().flags & ApplicationInfo.FLAG_DEBUGGABLE) != 0;
        return debug && getIntent().getBooleanExtra("no_bc", false);
    }

    private Button way(int text, Runnable action) {
        Button button = new Button(this);
        button.setText(text);
        button.setOnClickListener(v -> action.run());
        ways.addView(button);
        return button;
    }

    private File saveFolder() {
        return new File(getFilesDir(), "solo");
    }

    /** The downloaded files, those the player has copied, or where they go. */
    private File gameFolder() {
        File current = fetch.current();
        if (current != null) return current;
        // Nothing plays while the player is asked about another release, or about what is missing there.
        if (fetch.foreign(ownFolder()) || fetch.lacks(ownFolder()) != null) return fetch.root;
        if (DownloadView.brought(ownFolder())) return ownFolder();
        return fetch.outdated() ? fetch.root : ownFolder();
    }

    /**
     * Where the player's `client` and `server` folders go: Android/data/(this app)/files, which a
     * computer reaches over a cable. Without shared storage, the app's private folder.
     */
    private File ownFolder() {
        File shared = getExternalFilesDir(null);
        return shared != null ? shared : getFilesDir();
    }

    // The app on and off the screen.

    @Override
    protected void onStart() {
        super.onStart();
        onScreen = true;
        // Before the game's own sound begins, or it would hear itself.
        focus.enter();
        game.enter();
        if (panel != null) panel.onScreen(true);
    }

    @Override
    protected void onStop() {
        onScreen = false;
        endLine();
        if (panel != null) panel.onScreen(false);
        focus.leave();
        game.leave();
        super.onStop();
    }

    @Override
    protected void onDestroy() {
        if (panel instanceof WorldView world) world.end();
        game.stop();
        super.onDestroy();
    }

    @Override
    public void onWindowFocusChanged(boolean focused) {
        super.onWindowFocusChanged(focused);
        if (focused) fullScreen();
        else game.release();
    }

    /** Only while the game is on the screen. One in the background just goes when it must; it is saved. */
    @Override
    @SuppressWarnings("deprecation") // Android 14 and later do not send these two levels: see Game.watchMemory.
    public void onTrimMemory(int level) {
        super.onTrimMemory(level);
        if (level == TRIM_MEMORY_RUNNING_LOW || level == TRIM_MEMORY_RUNNING_CRITICAL) game.lowMemory();
    }

    @Override
    public void failed(String why) {
        runOnUiThread(() -> {
            TextView text = new TextView(this);
            text.setText(getString(R.string.cannot_draw) + "\n\n" + why.replaceFirst("^Rust error: ", ""));
            text.setGravity(Gravity.CENTER);
            root.addView(text, new FrameLayout.LayoutParams(-1, -1));
        });
    }

    // The screens over the game.

    private void open(Panel next) {
        endLine();
        game.cover();
        if (panel != null) root.removeView(panel);
        panel = next;
        root.addView(next, new FrameLayout.LayoutParams(-1, -1));
        ways.setVisibility(View.GONE);
        root.requestApplyInsets();
        next.onScreen(onScreen);
    }

    /** Back to the game. */
    void close(Panel old) {
        if (panel != old) return;
        root.removeView(old);
        panel = null;
        game.uncover();
    }

    @Override
    public void opened(boolean playable, boolean worldFailed) {
        runOnUiThread(() -> {
            if (panel instanceof Opening) close(panel);
            if (panel != null || isDestroyed()) return;
            this.worldFailed = worldFailed;
            check.setText(canCheckFiles() ? R.string.check_files : R.string.get_files);
            // Without this a player whose own copy does not fit their world has no way to other files.
            check.setVisibility(!playable && (canCheckFiles() || worldFailed && fetch.works()) ? View.VISIBLE : View.GONE);
            world.setVisibility(worldFailed ? View.VISIBLE : View.GONE);
            ways.setVisibility(View.VISIBLE);
            // The app may have ended before the last update was tidied up.
            if (playable) fetch.tidy();
            // The files open when only the world did not start; the client says so itself.
            else if (!worldFailed && fetch.works()) download(false);
        });
    }

    private void download(boolean repair) {
        String note = null;
        boolean whole = !fetch.foreign(ownFolder()) && fetch.lacks(ownFolder()) == null;
        if (DownloadView.brought(ownFolder()) && whole && !canCheckFiles()) note = getString(worldFailed ? R.string.own_files_world : R.string.own_files_fail);
        else if (onlyBackup()) note = getString(R.string.world_from_backup);
        open(new DownloadView(this, fetch, ownFolder(), note, repair, new DownloadView.Done() {
            @Override
            public void ready() {
                play(fetch.current());
            }

            @Override
            public void brought() {
                play(ownFolder());
            }

            @Override
            public void older(File folder) {
                play(folder);
            }
        }));
    }

    /** A phone made from a backup has the player's world, but no game files, and nothing was played on it yet. */
    private boolean onlyBackup() {
        String[] kept = new File(getFilesDir(), "backup").list((folder, name) -> name.startsWith("world"));
        return kept != null && kept.length > 0 && !new File(saveFolder(), "state").exists();
    }

    private void play(File folder) {
        open(new Opening(this));
        game.open(folder);
    }

    /** Until the answer is there, see {@link #opened}: the game below still shows how it was without the files. */
    private static final class Opening extends Panel {
        Opening(GameActivity activity) {
            super(activity);
            show("Looking for the files…", "This takes a few seconds.", List.of(), null, 0);
        }

        @Override
        void back() {
            ((GameActivity) getContext()).moveTaskToBack(true);
        }
    }

    /** Whether the app downloaded the files, and so can check them. */
    boolean canCheckFiles() {
        return fetch.current() != null;
    }

    /**
     * Read all downloaded files, bring the damaged ones again and open the game anew; or offer to download them, if the
     * player brought their own. The save is not touched.
     */
    void checkFiles() {
        if (!fetch.works()) return;
        if (panel instanceof WorldView world) world.end();
        // Nothing may play while its files are put right.
        game.hold();
        download(canCheckFiles());
    }

    @Override
    public void world(boolean first) {
        runOnUiThread(() -> {
            if (panel == null && !isDestroyed()) open(new WorldView(this, game, first));
        });
    }

    @Override
    public void standing(int standing, boolean broken) {
        runOnUiThread(() -> {
            if (panel instanceof WorldView world) world.standing(standing, broken);
        });
    }

    @Override
    public void held(boolean saved) {
        runOnUiThread(() -> {
            if (panel instanceof WorldView world) world.held(saved);
        });
    }

    @Override
    public void task(int number, String status) {
        runOnUiThread(() -> {
            if (panel instanceof WorldView world) world.task(number, status);
        });
    }

    boolean hasEarlierWorlds() {
        String[] kept = new File(getFilesDir(), "backup/earlier").list();
        return kept != null && kept.length > 0;
    }

    boolean hasCamera() {
        return getPackageManager().hasSystemFeature(PackageManager.FEATURE_CAMERA_ANY);
    }

    /** Only when the player wants to use it. */
    void askForCamera(Consumer<Boolean> answer) {
        if (checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
            answer.accept(true);
            return;
        }
        cameraAnswer = answer;
        requestPermissions(new String[] {Manifest.permission.CAMERA}, CAMERA);
    }

    @Override
    public void onRequestPermissionsResult(int request, String[] asked, int[] answers) {
        super.onRequestPermissionsResult(request, asked, answers);
        Consumer<Boolean> answer = cameraAnswer;
        cameraAnswer = null;
        // Without answers the question was only interrupted.
        if (request != CAMERA || answer == null || answers.length == 0 || !(panel instanceof WorldView)) return;
        answer.accept(answers[0] == PackageManager.PERMISSION_GRANTED);
    }

    // The view.

    @Override
    public void surfaceCreated(SurfaceHolder holder) {}

    @Override
    public void surfaceChanged(SurfaceHolder holder, int format, int width, int height) {
        this.width = width;
        this.height = height;
        // The stick is at the edge, where a swipe means "back". (R) Above it, it still does.
        view.setSystemGestureExclusionRects(List.of(new Rect(0, height * 2 / 5, width, height)));
        game.show(holder.getSurface(), layout());
    }

    /** Another density, as on a foldable's other screen, may come without another size in pixels. */
    @Override
    public void onConfigurationChanged(Configuration now) {
        super.onConfigurationChanged(now);
        root.requestApplyInsets();
        if (width > 0) game.resize(layout());
    }

    @Override
    public void surfaceDestroyed(SurfaceHolder holder) {
        game.hide();
    }

    private Game.Layout layout() {
        float scale = getResources().getDisplayMetrics().density;
        return new Game.Layout(width, height, scale, covered[0] / scale, covered[1] / scale, covered[2] / scale,
                covered[3] / scale);
    }

    @SuppressWarnings("deprecation") // Android 10 knows only the old names.
    private void fullScreen() {
        if (Build.VERSION.SDK_INT >= 30) {
            getWindow().setDecorFitsSystemWindows(false);
            WindowInsetsController bars = root.getWindowInsetsController();
            if (bars == null) return; // Not on the screen yet; the focus brings us here again.
            bars.setSystemBarsBehavior(WindowInsetsController.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE);
            bars.hide(WindowInsets.Type.systemBars());
        } else {
            root.setSystemUiVisibility(View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY | View.SYSTEM_UI_FLAG_FULLSCREEN
                    | View.SYSTEM_UI_FLAG_HIDE_NAVIGATION | View.SYSTEM_UI_FLAG_LAYOUT_STABLE
                    | View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN | View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION);
        }
    }

    @SuppressWarnings("deprecation")
    private void cover(WindowInsets insets) {
        if (Build.VERSION.SDK_INT >= 30) {
            Insets all = insets.getInsets(WindowInsets.Type.systemBars() | WindowInsets.Type.displayCutout());
            cover(all.left, all.top, all.right, all.bottom);
            int keys = insets.getInsets(WindowInsets.Type.ime()).bottom;
            if (panel != null) panel.setPadding(all.left, all.top, all.right, Math.max(all.bottom, keys));
            keys(keys > all.bottom ? keys : 0);
        } else if (insets.getDisplayCutout() != null) {
            // The bars only come for a moment; with a stable layout Android 10 counts them always.
            var cutout = insets.getDisplayCutout();
            cover(cutout.getSafeInsetLeft(), cutout.getSafeInsetTop(), cutout.getSafeInsetRight(), cutout.getSafeInsetBottom());
        } else {
            cover(0, 0, 0, 0);
        }
    }

    private void cover(int left, int top, int right, int bottom) {
        covered[0] = left;
        covered[1] = top;
        covered[2] = right;
        covered[3] = bottom;
        int gap = Math.round(8 * getResources().getDisplayMetrics().density);
        var below = (FrameLayout.LayoutParams) ways.getLayoutParams();
        below.bottomMargin = bottom + gap;
        ways.setLayoutParams(below);
        if (panel != null) panel.setPadding(left, top, right, bottom);
        if (game != null && width > 0) game.resize(layout());
    }

    // Fingers.

    /** `MotionEvent.FLAG_CANCELED`, which older systems never set. */
    private static final int CANCELED = 0x20;

    private boolean touch(MotionEvent event) {
        int action = event.getActionMasked(), index = event.getActionIndex();
        switch (action) {
            case MotionEvent.ACTION_DOWN, MotionEvent.ACTION_POINTER_DOWN -> {
                finger(event, index, Native.DOWN);
            }
            case MotionEvent.ACTION_MOVE -> {
                for (int i = 0; i < event.getPointerCount(); i++) finger(event, i, Native.MOVE);
            }
            // The palm of a hand is taken away too, once Android has understood what it is.
            case MotionEvent.ACTION_POINTER_UP, MotionEvent.ACTION_UP ->
                    finger(event, index, (event.getFlags() & CANCELED) != 0 ? Native.CANCEL : Native.UP);
            // The system took the gesture; none of the fingers may count as a tap.
            case MotionEvent.ACTION_CANCEL -> {
                for (int i = 0; i < event.getPointerCount(); i++) finger(event, i, Native.CANCEL);
            }
            default -> {
                return false;
            }
        }
        return true;
    }

    private void finger(MotionEvent event, int index, int phase) {
        float scale = getResources().getDisplayMetrics().density;
        game.touch(event.getPointerId(index), phase, event.getX(index) / scale, event.getY(index) / scale);
    }

    // Back.

    private void back() {
        if (line.getVisibility() == View.VISIBLE) endLine();
        else if (panel != null) panel.back();
        else game.back();
    }

    /** Up to Android 12. */
    @Override
    @SuppressWarnings("deprecation")
    public void onBackPressed() {
        back();
    }

    @Override
    public void nothingToClose() {
        runOnUiThread(() -> moveTaskToBack(true));
    }

    // Writing. The game draws the box and says where it is; the text and the caret lie exactly there.

    private EditText makeLine() {
        EditText line = new EditText(this) {
            /** Back closes the keyboard before anybody hears of it, and the line has to go too. */
            @Override
            public boolean onKeyPreIme(int code, KeyEvent event) {
                if (code == KeyEvent.KEYCODE_BACK && event.getAction() == KeyEvent.ACTION_UP) endLine();
                return super.onKeyPreIme(code, event);
            }
        };
        line.setVisibility(View.GONE);
        line.setSingleLine();
        line.setBackground(null);
        line.setTextColor(Color.WHITE);
        line.setPadding(0, 0, 0, 0);
        line.setIncludeFontPadding(false);
        line.setGravity(Gravity.CENTER_VERTICAL);
        line.setFilters(new InputFilter[] {new InputFilter.LengthFilter(LONGEST_LINE)});
        line.addTextChangedListener(new TextWatcher() {
            @Override
            public void beforeTextChanged(CharSequence s, int start, int count, int after) {}

            @Override
            public void onTextChanged(CharSequence s, int start, int before, int count) {}

            @Override
            public void afterTextChanged(Editable text) {
                if (line.getVisibility() == View.VISIBLE && !emptying) game.write(text.toString(), false);
            }
        });
        line.setOnEditorActionListener((v, action, event) -> {
            // Return on a real keyboard comes twice, down and up.
            if (event != null && event.getAction() != KeyEvent.ACTION_DOWN) return true;
            // The game goes to the next line or ends the writing.
            game.write(line.getText().toString(), true);
            // The next letter may come before the game's answer, and must not bring this line back.
            emptying = true;
            line.setText("");
            emptying = false;
            return true;
        });
        return line;
    }

    @Override
    public void typing(String text) {
        runOnUiThread(() -> {
            if (panel != null) return;
            // The same text again would only move the caret.
            if (!line.getText().toString().equals(text)) {
                line.setText(text);
                line.setSelection(line.length());
            }
            line.setVisibility(View.VISIBLE);
            line.requestFocus();
            keyboard().showSoftInput(line, 0);
            // (R) Android 10 does not say how much its keyboard covers.
            if (Build.VERSION.SDK_INT < 30) keys(height * 11 / 20);
        });
    }

    @Override
    public void lineAt(String place, String letters) {
        String[] parts = place.split(" ");
        float scale = getResources().getDisplayMetrics().density;
        int[] at = new int[4];
        for (int i = 0; i < 4; i++) at[i] = Math.round(Float.parseFloat(parts[i]) * scale);
        float size = Float.parseFloat(parts[4]) * scale;
        int entry = Integer.parseInt(parts[5]);
        runOnUiThread(() -> {
            var where = (FrameLayout.LayoutParams) line.getLayoutParams();
            where.leftMargin = at[0];
            where.topMargin = at[1];
            where.width = at[2];
            where.height = at[3];
            line.setLayoutParams(where);
            line.setTextSize(TypedValue.COMPLEX_UNIT_PX, size);
            if (!letters.equals(font)) {
                font = letters;
                line.setTypeface(new File(letters).canRead() ? Typeface.createFromFile(letters) : Typeface.DEFAULT);
            }
            become(entry);
        });
    }

    /** The keyboard for sentences (0), a first name (1), a last name (2), a word or a code (3) or a number (4). */
    private void become(int now) {
        if (entry == now) return;
        entry = now;
        int action = switch (now) {
            case 0 -> EditorInfo.IME_ACTION_SEND;
            case 1 -> EditorInfo.IME_ACTION_NEXT;
            default -> EditorInfo.IME_ACTION_DONE;
        };
        line.setImeOptions(action | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI);
        // The new kind also makes the keyboard read the new action.
        line.setInputType(switch (now) {
            case 0 -> InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_SENTENCES;
            case 1, 2 -> InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_WORDS | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            case 3 -> InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS;
            default -> InputType.TYPE_CLASS_NUMBER;
        });
        // Names 1 and 2 have the same kind, which alone would change nothing.
        keyboard().restartInput(line);
    }

    @Override
    public void lineGone() {
        runOnUiThread(this::endLine);
    }

    private void keys(int covered) {
        if (game != null) game.keyboard(covered / getResources().getDisplayMetrics().density);
    }

    private void endLine() {
        if (line.getVisibility() != View.VISIBLE) return;
        line.setVisibility(View.GONE);
        // After return the game has the line already and ignores this one.
        game.leaveLine(line.getText().toString());
        keyboard().hideSoftInputFromWindow(line.getWindowToken(), 0);
        if (Build.VERSION.SDK_INT < 30) keys(0);
        fullScreen();
    }

    private InputMethodManager keyboard() {
        return (InputMethodManager) getSystemService(Context.INPUT_METHOD_SERVICE);
    }
}
