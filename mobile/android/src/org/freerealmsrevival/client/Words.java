package org.freerealmsrevival.client;

import java.util.ArrayDeque;
import java.util.Locale;

/**
 * What the download screen says, as in `ios/FreeRealms/Download.swift`. Nothing of Android is in here, so
 * `test/WordsTest.java` runs on any computer.
 */
final class Words {
    private Words() {}

    /** Why the screen is there, besides what the download itself says. */
    enum Why {
        /** There are no files yet. */
        FIRST,
        /** The app is newer than the files. */
        UPDATE,
        /** The same, but the older files do as well. */
        PATCH,
        /** The app is newer, and the player does not want the files now. */
        LATER,
        /** The files are all there, and yet the game does not open. */
        BROKEN,
        /** The player's own copy is not whole. */
        LACKS,
        /** The player's own copy is not whole and of another release. */
        FOREIGN
    }

    record Page(String title, String text, String main, String second) {}

    /** `lacks` says what is missing, if that is why. */
    static Page page(Fetch.Status status, Why why, String lacks, String device) {
        String button = status.done() > 0 ? "Continue" : "Download";
        String other = why == Why.LACKS ? "Play without them" : why == Why.PATCH ? "Not now" : why == Why.UPDATE ? "Later" : "I have the files";
        String total = bytes(status.total()), disk = bytes(status.disk()), room = bytes(status.need());
        return switch (status.phase()) {
            case Fetch.LISTING -> new Page("Asking what is needed", "This does not use your connection much.", "Pause", other);
            case Fetch.COMPARING, Fetch.CHECKING ->
                    new Page("Checking the files", "This does not use your connection much.", "Pause", other);
            case Fetch.DOWNLOADING -> new Page("Downloading",
                    "You can use other apps meanwhile. If Android stops the download, it goes on where it was when you come back.",
                    "Pause", other);
            case Fetch.WAITING -> new Page("Waiting", waiting(status.problem()), "Pause",
                    status.problem() == Fetch.NOT_ALLOWED ? "Use mobile data" : other);
            case Fetch.FAILED -> new Page("The download stopped", failed(status, device),
                    status.problem() == Fetch.DISK ? "Check and try again" : "Try again", other);
            default -> {
                if (why == Why.BROKEN) {
                    yield new Page("The game's files do not open",
                            "The app can check them and download the damaged ones again. Your character is safe.",
                            "Check the files", other);
                }
                if (why == Why.LATER) {
                    yield new Page("Your world waits", "This version of the app needs newer game files. Your world could be "
                            + "damaged with the old ones, so it does not start before the new ones are here. Your character "
                            + "stays as it is.", button, other);
                }
                if (why == Why.LACKS && status.done() == 0) {
                    yield new Page("Some files are missing", "Your copy of the game is not whole. " + lacks + " The app can download "
                            + "just that: " + total + ", with " + room + " free on this " + device + ". Without it, things in the "
                            + "game stay empty or invisible.", button, other);
                }
                if (why == Why.FOREIGN) {
                    yield new Page("Another version of the game", "Your copy of the game is not the version that this app plays, or some "
                            + "of its files are damaged. It stays as it is. The app can download files of its own: " + total
                            + ", over Wi-Fi. They take " + disk + " on this " + device + ", which needs " + room + " free.", button, other);
                }
                if (status.done() > 0) yield new Page("Paused", "What is there stays there.", button, other);
                if (why == Why.UPDATE || why == Why.PATCH) {
                    yield new Page("New game files", "This version of the app has newer files: up to " + total + " to download, with "
                            + room + " free on this " + device + ". Your character stays as it is."
                            + (why == Why.PATCH ? " You can also play with the older files and do this another time." : ""), button, other);
                }
                yield new Page("The game's files", "Free Realms needs the files of the original game, which are not part of this "
                        + "app. It can download them from the community's server: " + total + ", over Wi-Fi. They take " + disk
                        + " on this " + device + ", which needs " + room + " free.", button, other);
            }
        };
    }

    private static String waiting(int problem) {
        return switch (problem) {
            case Fetch.OFFLINE -> "There is no connection. The download goes on by itself when it is back.";
            case Fetch.NOT_ALLOWED -> "There is no Wi-Fi. The download goes on by itself when it is back.";
            default -> "The server does not answer. The app keeps trying for a while.";
        };
    }

    private static String failed(Fetch.Status status, String device) {
        return switch (status.problem()) {
            case Fetch.NO_SPACE -> "This " + device + " is too full. The game needs "
                    + (status.need() > 0 ? bytes(status.need()) + " more" : "more space") + ". Delete something, then try again.";
            case Fetch.DAMAGED -> "The server sent a damaged file several times. Nothing damaged was kept. Try again later.";
            case Fetch.RELEASE -> "The list of files is not signed by this project, or not made for this app. Nothing was "
                    + "changed. Try again later, or update the app.";
            case Fetch.DISK -> "This " + device + " could not store or read a file. Restarting it may help.";
            default -> "The server does not answer, or no longer has the files. What is there stays there. Try again later.";
        };
    }

    static String mobileData(Fetch.Status status) {
        String left = bytes(Math.max(status.total() - status.done(), 0));
        return "There is no Wi-Fi, or it is a hotspot. Up to " + left + " are left to download, which may cost you money.";
    }

    static String amount(Fetch.Status status) {
        return bytes(status.done()) + " of " + bytes(status.total());
    }

    static int permille(Fetch.Status status) {
        return status.total() <= 0 ? 0 : (int) Math.min(1000, status.done() * 1000.0 / status.total());
    }

    /** As the phone's own settings count: 1 GB is a thousand MB. */
    static String bytes(long count) {
        if (count < 1000) return count + " bytes";
        if (count < 999_500) return Math.round(count / 1e3) + " KB";
        if (count < 999_950_000) return String.format(Locale.ROOT, "%.1f MB", count / 1e6);
        return String.format(Locale.ROOT, "%.2f GB", count / 1e9);
    }

    /** How fast it was over the last seconds, and so how long it still takes. */
    static final class Speed {
        private record Seen(long at, long bytes) {}

        private final ArrayDeque<Seen> seen = new ArrayDeque<>();

        void take(long millis, long bytes) {
            seen.add(new Seen(millis, bytes));
            while (millis - seen.getFirst().at > 15_000) seen.removeFirst();
        }

        /** Null while nobody can tell. */
        String left(long bytes) {
            if (seen.isEmpty()) return null;
            Seen first = seen.getFirst(), last = seen.getLast();
            if (last.at - first.at <= 4000 || last.bytes <= first.bytes) return null;
            double minutes = bytes / ((last.bytes - first.bytes) / (double) (last.at - first.at)) / 60_000;
            return minutes < 1 ? "less than a minute left" : "about " + (long) Math.ceil(minutes) + " min left";
        }
    }
}
