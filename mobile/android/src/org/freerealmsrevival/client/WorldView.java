package org.freerealmsrevival.client;

import android.app.AlertDialog;
import android.content.Intent;
import android.net.Uri;
import android.os.Build;
import android.provider.Settings;
import android.text.InputType;
import android.text.format.DateUtils;
import android.view.View;
import android.view.inputmethod.EditorInfo;
import android.view.inputmethod.InputMethodManager;
import android.widget.Button;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.util.ArrayList;
import java.util.List;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The first screen of a player without a world, and later the way to move their world to and from their PC
 * and to go back to an earlier one. The solo server is stopped for as long as it shows. As
 * `ios/FreeRealms/World.swift`.
 */
final class WorldView extends Panel {
    /** (R) A transfer goes on this long after the app left the screen, in milliseconds. */
    private static final int AWAY = 15_000;
    /** The answers of `Native.answer`. */
    private static final int YES = 0, MINE = 1, THEIRS = 2, PEOPLE = 3;

    private final GameActivity activity;
    private final Game game;
    /** There is no world yet, so there is nothing to go back to. */
    private final boolean first;
    private final Runnable away = this::away;
    private Scanner scanner;
    /** The task that runs; what an earlier one still says is not for this screen. */
    private int number;
    private boolean running;
    /** The app is off the screen and stays alive for the task. */
    private boolean kept;
    private JSONObject status;
    private String phase = "";
    /** Where the back button leads. */
    private Runnable back;

    WorldView(GameActivity activity, Game game, boolean first) {
        super(activity);
        this.activity = activity;
        this.game = game;
        this.first = first;
        if (first) {
            menu();
        } else {
            page("Saving your world", "", null, busy());
            game.hold();
        }
    }

    private void page(String title, String text, Runnable back, List<View> views, View beside, Button... actions) {
        if (scanner != null) scanner.stop();
        scanner = null;
        this.back = back;
        keyboard(false, this);
        show(title, text, views, beside, running ? 1000 : 400, actions);
    }

    private void page(String title, String text, Runnable back, List<View> views, Button... actions) {
        page(title, text, back, views, null, actions);
    }

    private List<View> busy() {
        return List.of(new ProgressBar(getContext()));
    }

    @Override
    void back() {
        if (back != null) back.run();
        else activity.moveTaskToBack(true);
    }

    /** The world has stopped, or could not be saved. */
    void held(boolean saved) {
        if (saved) menu();
        else page("Your world could not be saved", "Go back to the game and try again. Nothing was moved.", this::leave, List.of(),
                button("Back to the game", true, this::leave));
    }

    private void menu() {
        end();
        page("One moment", "", null, busy());
        game.stand();
    }

    /** What there is to play, after {@link #menu} asked. */
    void standing(int standing, boolean broken) {
        if (running) return;
        // The world of a backup comes before a new one, and once it is here this is no first start any more.
        if (first && standing == Native.KEPT) {
            fromBackup();
            return;
        }
        boolean fresh = first && standing == Native.NOTHING;
        Button pc = button("Continue from my PC", fresh, this::scan);
        Button earlier = button("Earlier worlds", false, () -> earlier(null, false));
        List<Button> all = new ArrayList<>();
        if (fresh) {
            all.add(button("New world", true, this::newWorld));
            all.add(pc);
            if (activity.hasEarlierWorlds()) all.add(earlier);
            page("Free Realms", "Play alone in a world of your own. It is saved on this " + device() + " and in its backups.", null,
                    List.of(), all.toArray(new Button[0]));
            return;
        }
        if (broken) {
            all.add(button("Try again", true, this::leave));
            all.add(button("Continue the backup's", false, this::fromBackup));
            all.add(earlier);
            all.add(pc);
            page("Your character did not get in",
                    "If trying again does not help, the backup has your world as it was before. You can also go on with an earlier world or your PC's.", this::leave, List.of(),
                    all.toArray(new Button[0]));
            return;
        }
        all.add(button("Back to the game", false, this::leave));
        if (activity.canCheckFiles()) all.add(button("Check the files", false, activity::checkFiles));
        all.add(earlier);
        all.add(pc);
        page("Your world", "Continue on the device you like. Whichever has the newer progress brings it to the other.", this::leave,
                List.of(), all.toArray(new Button[0]));
    }

    private void newWorld() {
        end();
        game.newWorld();
        activity.close(this);
    }

    private void leave() {
        end();
        game.open(null);
        activity.close(this);
    }

    // The code of the PC.

    private void scan() {
        end();
        List<Button> all = new ArrayList<>();
        all.add(button("Back", false, this::menu));
        all.add(button("Enter the code", false, this::enter));
        if (activity.hasCamera()) all.add(button("Use the camera", true, () -> activity.askForCamera(this::camera)));
        page("Continue from my PC", "On your PC, open the launcher and choose Continue on your phone. Then point your " + device()
                + " at the code, or enter it.", this::menu, List.of(), all.toArray(new Button[0]));
    }

    private void camera(boolean allowed) {
        Button code = button("Enter the code", true, this::enter), back = button("Back", false, this::scan);
        if (!allowed) {
            page("Continue from my PC", "Free Realms may not use the camera. Allow it in Settings, or enter the code.", this::scan,
                    List.of(), back, button("Settings", false, () -> activity.startActivity(new Intent(
                            Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.parse("package:" + activity.getPackageName())))), code);
            return;
        }
        Scanner[] own = new Scanner[1];
        Scanner eyes = own[0] = new Scanner(getContext(), new Scanner.Eyes() {
            @Override
            public void found(String code) {
                if (scanner == own[0]) join(code);
            }

            @Override
            public void other() {
                if (scanner == own[0]) words("Continue from my PC",
                        "That is not a Free Realms code. On your PC, open the launcher and choose Continue on your phone.");
            }

            @Override
            public void noCamera() {
                if (scanner != own[0]) return;
                page("Continue from my PC", "The camera cannot be used. Enter the code that your PC shows.", WorldView.this::scan,
                        List.of(), button("Back", false, WorldView.this::scan), button("Enter the code", true, WorldView.this::enter));
            }
        });
        eyes.setLayoutParams(new LinearLayout.LayoutParams(px(320), px(240)));
        page("Continue from my PC", "Point your " + device() + " at the code that your PC shows.", this::scan, List.of(), eyes, back, code);
        scanner = eyes;
    }

    private void enter() {
        EditText field = new EditText(getContext());
        field.setHint("FRW1/…");
        field.setHintTextColor(0xFF7F8CA0);
        field.setTextColor(0xFFFFFFFF);
        field.setSingleLine();
        // The code is a secret: no suggestions, and no keyboard that learns it.
        field.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_CAP_CHARACTERS | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS
                | InputType.TYPE_TEXT_VARIATION_VISIBLE_PASSWORD);
        field.setImeOptions(EditorInfo.IME_ACTION_GO | EditorInfo.IME_FLAG_NO_FULLSCREEN | EditorInfo.IME_FLAG_NO_EXTRACT_UI
                | EditorInfo.IME_FLAG_NO_PERSONALIZED_LEARNING);
        field.setImportantForAutofill(IMPORTANT_FOR_AUTOFILL_NO);
        field.setOnEditorActionListener((view, action, event) -> {
            if (action == EditorInfo.IME_ACTION_GO) join(field.getText().toString());
            return true;
        });
        page("Enter the code", "Copy it from your PC. It works once, for 3 minutes. Don't share it.", this::scan, List.of(field),
                button("Back", false, this::scan), button("Continue", true, () -> join(field.getText().toString())));
        keyboard(true, field);
    }

    private void keyboard(boolean on, View view) {
        var keyboard = getContext().getSystemService(InputMethodManager.class);
        if (on && view.requestFocus()) keyboard.showSoftInput(view, 0);
        if (!on && getWindowToken() != null) keyboard.hideSoftInputFromWindow(getWindowToken(), 0);
    }

    // A task.

    private void join(String code) {
        begin();
        Web.home();
        game.join(number, Build.MODEL, code.trim());
    }

    private void fromBackup() {
        begin();
        game.fromBackup(number, Build.MODEL);
    }

    private void earlier(String name, boolean restore) {
        begin();
        game.earlier(number, Build.MODEL, name, restore);
    }

    private void begin() {
        end();
        number++;
        running = true;
        setKeepScreenOn(true);
        page("One moment", "", this::cancel, busy(), button("Cancel", false, this::cancel));
    }

    /** Ends a task that runs, cleanly. */
    void end() {
        removeCallbacks(away);
        keep(false);
        if (running) {
            game.end();
            Web.anywhere();
        }
        running = false;
        status = null;
        phase = "";
        setKeepScreenOn(false);
    }

    /** What the task says now. */
    void task(int number, String json) {
        if (!running || number != this.number) return;
        if (json == null) {
            end();
            page("That did not work", "The game's files are missing.", this::menu, List.of(), button("Back", true, this::menu));
            return;
        }
        try {
            status = new JSONObject(json);
        } catch (JSONException e) {
            throw new IllegalStateException("the client's own words", e);
        }
        String now = status.optString("phase");
        if (now.equals(phase)) return;
        phase = now;
        look();
    }

    private void look() {
        String pc = status.optString("pc");
        Button cancel = button("Cancel", false, this::cancel);
        switch (phase) {
            case "idle", "connecting" -> page("Looking for your PC", "", this::cancel, busy(), cancel);
            case "comparing" ->
                    page(!pc.isEmpty() ? "Connected to " + pc : status.optString("way").equals("kept") ? "Your world" : "Earlier worlds", "",
                            this::cancel, busy(), cancel);
            case "ask" -> ask(pc);
            // The yes is not where the button was that led here.
            case "askPeople" -> page(status.optBoolean("anew") ? "Before you continue" : "Who can do what there", status.optString("warning"),
                    this::cancel, lines("people").isEmpty() ? List.of() : List.of(text(lines("people"), 15, 0xFFFFFFFF)), button("Use it", false, () -> game.answer(PEOPLE)), cancel);
            case "copying" -> page("Copying your world", "Keep the app open.", this::cancel, busy(), cancel);
            case "waiting" -> page("Look at your PC", status.optString("way").equals("receive")
                    ? "Your " + device() + " has the world. Your PC asks once more, so that it knows."
                    : "Your PC asks whether to use this world.", this::cancel, busy(), button("Stop waiting", false, this::cancel));
            case "worlds" -> list();
            default -> finish(pc);
        }
    }

    private String lines(String name) {
        return lines(status.optJSONArray(name));
    }

    private static String lines(JSONArray all) {
        StringBuilder text = new StringBuilder();
        for (int i = 0; all != null && i < all.length(); i++) text.append(i == 0 ? "" : "\n").append(all.optString(i));
        return text.toString();
    }

    private void ask(String pc) {
        String mine = lines("mine"), theirs = lines("theirs"), device = device();
        String newer = status.optBoolean("update")
                ? "\nYour PC has an older version of the game. Once you have played here, update it before you go back." : "";
        Button cancel = button("Cancel", false, this::cancel);
        String way = status.optString("way");
        if (way.equals("kept")) {
            askKept(mine, theirs);
        } else if (way.equals("send")) {
            page("Send to my PC", "Your " + device + " has newer progress.\n" + mine, this::cancel, List.of(), cancel,
                    button("Send to my PC", true, () -> game.answer(YES)));
        } else if (way.equals("choose") && mine.isEmpty()) {
            page("The world on this " + device + " cannot be read", status.optString("why") + "\nYour PC has this one:\n" + theirs
                    + "\nIf you continue it here, the other is kept under Earlier worlds." + newer, this::cancel, List.of(), cancel,
                    button("Continue the PC's", true, () -> game.answer(THEIRS)));
        } else if (way.equals("choose")) {
            // No side is recommended, and the PC's date is its own word.
            View sides = sides("On this " + device, mine + played(0, false), "On " + pc, theirs + played(1, false));
            page("You played on both. Which one do you want to continue?",
                    "The two can't be combined. The other one is kept, and you can go back to it." + newer, this::cancel, List.of(sides),
                    button("Continue the " + device + "'s", false, () -> game.answer(MINE)),
                    button("Continue the PC's", false, () -> game.answer(THEIRS)), button("Not now", false, this::cancel));
        } else {
            String older = status.optBoolean("older")
                    ? "\nThe copy on this " + device + " is older. It is kept under Earlier worlds." : "";
            page("Continue this world?", theirs + "\nFrom " + pc + "." + older + newer, this::cancel, List.of(), cancel,
                    button("Continue", true, () -> game.answer(YES)));
        }
    }

    /** Go on with the world of the backup; `mine` is another one that is here too. */
    private void askKept(String mine, String theirs) {
        String device = device();
        String lost = status.optBoolean("lost") ? "\nThe backup's newest copy cannot be read. This is the one before it." : "";
        boolean older = status.optBoolean("older");
        if (!mine.isEmpty()) {
            JSONArray at = status.optJSONArray("played");
            boolean dated = status.optBoolean("dated") && at != null && !at.isNull(0) && !at.isNull(1);
            long here = dated ? at.optLong(0) : 0, there = dated ? at.optLong(1) : 0;
            page("There are two worlds. Which one do you want to continue?",
                    "They can't be combined. The other one is kept, and you can go back to it." + lost, null,
                    List.of(sides("On this " + device, mine + played(0, there < here), "In the backup", theirs + played(1, here < there))),
                    button("Continue the " + device + "'s", false, () -> game.answer(MINE)),
                    button("Continue the backup's", false, () -> game.answer(THEIRS)));
            return;
        }
        String broken = older ? "\nThe one that was on this " + device + " cannot be read. It is kept under Earlier worlds." : "";
        List<Button> all = new ArrayList<>();
        // With another world here, that one is settled first.
        if (!first) all.add(button("Back", false, this::menu));
        else if (!older) all.add(button("Continue from my PC", false, this::scan));
        all.add(button("Continue", true, () -> game.answer(YES)));
        page("Your world from the backup", theirs + "\nAs it was on " + date(status.optLong("saved"))
                + ". What you played after that is not in it." + lost + broken, first ? null : this::menu, List.of(), all.toArray(new Button[0]));
    }

    private View sides(String left, String below, String right, String under) {
        LinearLayout sides = new LinearLayout(getContext());
        for (String[] side : new String[][] {{left, below}, {right, under}}) {
            LinearLayout one = new LinearLayout(getContext());
            one.setOrientation(LinearLayout.VERTICAL);
            one.addView(text(side[0], 17, 0xFFFFFFFF));
            one.addView(text(side[1], 15, 0xFFB8C4D6));
            sides.addView(one, new LinearLayout.LayoutParams(0, -2, 1));
        }
        return sides;
    }

    private String played(int side, boolean newer) {
        JSONArray at = status.optJSONArray("played");
        String when = at == null || at.isNull(side) ? "unknown" : date(at.optLong(side));
        return "\nLast played: " + when + (newer ? "\nThis one is newer." : "");
    }

    /** `seconds` are Unix's. */
    private String date(long seconds) {
        return DateUtils.formatDateTime(getContext(), seconds * 1000,
                DateUtils.FORMAT_SHOW_DATE | DateUtils.FORMAT_SHOW_YEAR | DateUtils.FORMAT_SHOW_TIME | DateUtils.FORMAT_ABBREV_ALL);
    }

    private void finish(String pc) {
        String why = status.optString("why"), way = status.optString("way");
        boolean failed = phase.equals("failed"), unreached = status.optBoolean("unreached"), full = status.optBoolean("full");
        end();
        Button play = button("Play", true, this::leave), game = button("Back to the game", true, this::leave);
        Button menu = button("Back", true, this::menu);
        if (failed && full) {
            page("There is no room for the other world", why, this::menu, List.of(), button("Back", false, this::menu),
                    button("Earlier worlds", true, () -> earlier(null, false)));
            return;
        }
        if (failed && first && way.equals("kept")) {
            page("The world from the backup did not open",
                    why + " Whatever you choose, it is kept. Once this app can read it, it is under Earlier worlds.", null, List.of(),
                    button("New world", false, () -> confirm("Begin a new world?", "The one from the backup does not come back by itself.",
                            "New world", this::newWorld)),
                    button("Continue from my PC", false, this::scan), button("Try again", true, this::menu));
            return;
        }
        if (failed) {
            page("That did not work", why + (unreached ? "\nCheck that both are on the same Wi-Fi." : ""), this::menu, List.of(), menu);
            return;
        }
        String untold = why.isEmpty() ? "" : "\nYour PC does not know yet. Tell it with a new code the next time you change.";
        switch (way) {
            case "send" ->
                    page("Sent to " + pc, "Your PC now has this world. You can go on there.", this::leave, List.of(), game);
            case "receive" -> page("Your world is here", "Go on where you were on " + pc + "." + untold, this::leave, List.of(), play);
            case "kept" -> {
                if (why.isEmpty()) leave();
                else page("Your world on this " + device() + " goes on", "The one in the backup cannot be used now. " + why
                        + " It is kept. Once this app can read it, it is under Earlier worlds.", this::leave, List.of(), play);
            }
            case "restored" ->
                    page("Your earlier world is back", "The one you had is kept under Earlier worlds.", this::leave, List.of(), play);
            case "nothing" ->
                    page("There is no world yet", "Neither your PC nor this " + device() + " has one.", this::menu, List.of(), menu);
            default -> page("Up to date", "Your PC and your " + device() + " are up to date.", this::leave, List.of(), game);
        }
    }

    private void cancel() {
        int task = number;
        // The PC's world was chosen and is here already.
        boolean here = phase.equals("waiting") && status.optString("way").equals("receive");
        game.cancel(stopped -> post(() -> {
            if (!running || task != number) return;
            if (!stopped) {
                words("Copying your world", "It is too late to cancel: your world is just being put in place. That takes a moment.");
            } else if (here) {
                untold();
            } else {
                menu();
            }
        }));
    }

    private void untold() {
        end();
        page("Your world is here", "Your PC does not know yet. Tell it with a new code the next time you change.", this::leave, List.of(),
                button("Play", true, this::leave));
    }

    // Earlier worlds.

    private void list() {
        JSONArray worlds = status.optJSONArray("worlds");
        end();
        List<View> rows = new ArrayList<>();
        for (int i = 0; worlds != null && i < worlds.length(); i++) {
            JSONObject world = worlds.optJSONObject(i);
            if (world != null) rows.add(row(world));
        }
        String text = rows.isEmpty() ? "There are none yet. A world that another one replaces is kept here."
                : first ? "" : "Your present world is kept here too.";
        if (!rows.isEmpty()) text = (text + "\nEarlier worlds are only on this " + device() + ". Its online backup has just the world you play.").trim();
        page("Earlier worlds", text, this::menu, rows, button("Back", true, this::menu));
    }

    private View row(JSONObject world) {
        String characters = lines(world.optJSONArray("characters")), device = world.optString("device"), name = world.optString("name");
        String date = date(world.optLong("kept"));
        TextView words = text((characters.isEmpty() ? "A world that cannot be read" : characters) + "\n" + date + ", "
                + (device.isEmpty() ? Words.bytes(world.optLong("size")) : device), 15, 0xFFFFFFFF);
        LinearLayout row = new LinearLayout(getContext());
        row.setPadding(0, px(6), 0, px(6));
        row.addView(words, new LinearLayout.LayoutParams(0, -2, 1));
        row.addView(button("Go back to this", false, () -> confirm("Go back to this world?",
                "Your present world is kept under Earlier worlds.", "Go back to it", () -> earlier(name, true))));
        row.addView(button("Delete", false,
                () -> confirm("Delete this world?", "It cannot be brought back.", "Delete", () -> earlier(name, false))));
        return row;
    }

    private void confirm(String title, String text, String yes, Runnable act) {
        new AlertDialog.Builder(getContext(), android.R.style.Theme_DeviceDefault_Dialog_Alert).setTitle(title).setMessage(text)
                .setNegativeButton("Cancel", null).setPositiveButton(yes, (dialog, which) -> act.run()).show();
    }

    // Leaving the app.

    /**
     * Android stops an app some time after it left the screen, without a word. So the transfer ends before, and
     * the app stays alive until then; a world that is just being moved in is finished or undone at the next start.
     */
    @Override
    void onScreen(boolean on) {
        removeCallbacks(away);
        if (!on && scanner != null) scan();
        keep(!on && running);
        if (kept) postDelayed(away, AWAY);
    }

    private void keep(boolean on) {
        if (on == kept) return;
        kept = on;
        if (on) SaveService.keep(activity.getApplicationContext());
        else SaveService.release(activity.getApplicationContext());
    }

    private void away() {
        int task = number;
        boolean here = phase.equals("waiting") && status.optString("way").equals("receive");
        game.cancel(stopped -> post(() -> {
            if (!running || task != number || !stopped) return;
            if (here) {
                untold();
                return;
            }
            end();
            page("The transfer stopped", "The app was closed for too long. Nothing was changed on this " + device()
                    + ". Show a new code on your PC and try again.", this::menu, List.of(), button("Back", true, this::menu));
        }));
    }
}
