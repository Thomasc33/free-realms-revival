package org.freerealmsrevival.client;

import android.app.AlertDialog;
import android.content.Context;
import android.os.SystemClock;
import android.view.View;
import android.widget.Button;
import android.widget.ProgressBar;
import android.widget.TextView;
import java.io.File;
import java.util.List;

/** Says how big the download is, asks before mobile data, and shows how it goes. */
final class DownloadView extends Panel {
    interface Done {
        /** The files are all there. */
        void ready();

        /** The player has copied files of their own to the app's folder. */
        void brought();

        /** The player goes on with the files of an earlier version. */
        void older(File folder);
    }

    /** (R) Milliseconds between two looks at the download. */
    private static final int LOOK = 250;

    private final Fetch fetch;
    private final File own;
    private final Done done;
    private final ProgressBar bar;
    private final TextView amount;
    private final Button main, second;
    private final Runnable look = this::look;
    private Words.Why why;
    /** What the player's own folder lacks, if that is what this is about. */
    private String lacks;
    private Words.Speed speed = new Words.Speed();
    private String note;
    private boolean mobileData, on, copying, returning;
    /** What comes after the older files are back, while the player is in another app. */
    private Runnable returned;

    /** `own` is where the player's own files go. With `repair` it checks all files at once. */
    DownloadView(Context context, Fetch fetch, File own, String note, boolean repair, Done done) {
        super(context);
        this.fetch = fetch;
        this.own = own;
        this.note = note;
        this.done = done;
        reason();
        bar = new ProgressBar(context, null, android.R.attr.progressBarStyleHorizontal);
        bar.setMax(1000);
        amount = text("", 15, 0xFFFFFFFF);
        main = button("", true, this::press);
        second = button("", false, this::pressSecond);
        page();
        // An update that only moves files over has nothing to ask.
        boolean free = (why == Words.Why.UPDATE || why == Words.Why.PATCH) && fetch.status().total() == 0;
        if (!fetch.status().running() && (repair || why != Words.Why.BROKEN && (free || fetch.wanted()))) start();
        Fetch.Status status = fetch.status();
        shown(status, status.running());
    }

    private void reason() {
        boolean foreign = fetch.current() == null && fetch.foreign(own);
        lacks = fetch.current() == null && !foreign ? fetch.lacks(own) : null;
        why = foreign ? Words.Why.FOREIGN : lacks != null ? Words.Why.LACKS : fetch.current() != null ? Words.Why.BROKEN
                : fetch.outdated() ? update() : Words.Why.FIRST;
        // It may go on since before this screen.
        if (!fetch.status().running()) fetch.bring(lacks != null ? own : null);
    }

    private Words.Why update() {
        return fetch.olderPlays() ? Words.Why.PATCH : Words.Why.UPDATE;
    }

    private void page() {
        copying = false;
        show("", "", List.of(bar, amount), null, 0, second, main);
    }

    @Override
    void onScreen(boolean on) {
        this.on = on;
        if (on && returned != null) {
            Runnable then = returned;
            returned = null;
            then.run();
            return;
        }
        look();
    }

    @Override
    protected void onDetachedFromWindow() {
        removeCallbacks(look);
        super.onDetachedFromWindow();
    }

    /** Back leaves the app, and the download goes on. */
    @Override
    void back() {
        if (copying) {
            page();
            look();
        } else {
            ((GameActivity) getContext()).moveTaskToBack(true);
        }
    }

    // What the player does.

    private void press() {
        if (fetch.status().running()) {
            fetch.forget();
            fetch.pause();
        } else if (!mobileData && Web.trouble(false) == Web.NOT_ALLOWED) {
            ask();
        } else {
            start();
        }
    }

    private void pressSecond() {
        Fetch.Status status = fetch.status();
        if (status.phase() == Fetch.WAITING && status.problem() == Fetch.NOT_ALLOWED) {
            ask();
            return;
        }
        // The files so far stay for another time.
        fetch.forget();
        fetch.pause();
        if (why == Words.Why.PATCH) {
            goBack();
        } else if (why == Words.Why.LACKS) {
            fetch.playWithout(lacks);
            done.brought();
        } else if (why == Words.Why.UPDATE) {
            why = Words.Why.LATER;
            look();
        } else {
            copy();
        }
    }

    private void goBack() {
        returning = true;
        words("Putting the old version back…", "This takes a few seconds.");
        for (View part : List.of(bar, amount, main, second)) part.setVisibility(GONE);
        fetch.goBack(older -> {
            returned = () -> back(older);
            if (GameActivity.onScreen) onScreen(true);
        });
    }

    private void back(File older) {
        returning = false;
        // Another screen has taken over and looked for itself.
        if (!isAttachedToWindow()) return;
        if (older != null) {
            done.older(older);
            return;
        }
        why = Words.Why.LATER;
        for (View part : List.of(main, second)) part.setVisibility(VISIBLE);
        look();
    }

    private void ask() {
        new AlertDialog.Builder(getContext(), android.R.style.Theme_DeviceDefault_Dialog_Alert)
                .setTitle("Use mobile data?")
                .setMessage(Words.mobileData(fetch.status()))
                .setNegativeButton("Wait for Wi-Fi", (dialog, which) -> start())
                .setPositiveButton("Use mobile data", (dialog, which) -> {
                    mobileData = true;
                    start();
                })
                .show();
    }

    private void start() {
        fetch.start(mobileData, why == Words.Why.BROKEN || fetch.status().problem() == Fetch.DISK);
        if (why != Words.Why.UPDATE && why != Words.Why.PATCH && why != Words.Why.LACKS) {
            why = fetch.outdated() ? update() : Words.Why.FIRST;
        }
        note = null;
        speed = new Words.Speed();
        look();
    }

    /** Other apps cannot open this folder on newer phones, but a computer can. */
    private void copy() {
        copying = true;
        show("I have the files", "Connect this " + device() + " to your computer with a cable and choose file transfer. Copy the client "
                + "and server folders of your own installed game here:\n\nAndroid/data/" + getContext().getPackageName() + "/files",
                List.of(), null, 400, button("Back", false, this::back), button("Look for them", true, () -> {
                    if (brought(own)) {
                        reason();
                        if (why == Words.Why.LACKS || why == Words.Why.FOREIGN) {
                            page();
                            look();
                        } else {
                            done.brought();
                        }
                    }
                    else words("I have the files", "The client and server folders are not there yet. Copy both into\n\nAndroid/data/"
                            + getContext().getPackageName() + "/files");
                }));
    }

    /** Whether the player has copied a game into this folder. */
    static boolean brought(File folder) {
        return new File(folder, "client").isDirectory() && new File(folder, "server/content").isDirectory();
    }

    // What it shows.

    private void look() {
        removeCallbacks(look);
        if (!on || returning) return;
        Fetch.Status status = fetch.status();
        if (status.phase() == Fetch.READY && why != Words.Why.BROKEN && !copying) {
            fetch.forget();
            if (why == Words.Why.LACKS) done.brought();
            else done.ready();
            return;
        }
        boolean running = status.running();
        // Android may have stopped it while the app was away, or it was still ending then.
        if (!running && status.phase() == Fetch.IDLE && fetch.wanted() && why != Words.Why.BROKEN && !copying) {
            fetch.start(mobileData, false);
            status = fetch.status();
            running = true;
        }
        setKeepScreenOn(running && !status.away());
        if (!copying) shown(status, running);
        postDelayed(look, LOOK);
    }

    private void shown(Fetch.Status status, boolean running) {
        Words.Page page = Words.page(status, why, lacks, device());
        words(page.title(), note != null && !running ? note + "\n\n" + page.text() : page.text());
        boolean counted = status.total() > 0 && (running || status.done() > 0);
        bar.setVisibility(counted ? VISIBLE : GONE);
        bar.setProgress(Words.permille(status));
        String left = null;
        if (status.phase() == Fetch.DOWNLOADING) {
            speed.take(SystemClock.elapsedRealtime(), status.done());
            left = speed.left(Math.max(status.total() - status.done(), 0));
        } else if (status.phase() == Fetch.WAITING) {
            speed = new Words.Speed();
        }
        amount.setVisibility(counted ? VISIBLE : GONE);
        amount.setText(left == null ? Words.amount(status) : Words.amount(status) + "  ·  " + left);
        if (!page.main().contentEquals(main.getText())) main.setText(page.main());
        if (!page.second().contentEquals(second.getText())) second.setText(page.second());
    }
}
