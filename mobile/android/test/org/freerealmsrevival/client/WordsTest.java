package org.freerealmsrevival.client;

/** What the download screen says. `build.py --check` runs it on the computer, without Android. */
final class WordsTest {
    public static void main(String[] args) {
        is(Words.bytes(999), "999 bytes");
        is(Words.bytes(999_949_999), "999.9 MB");
        is(Words.bytes(3_340_000_000L), "3.34 GB");

        Words.Speed speed = new Words.Speed();
        is(speed.left(1), null);
        for (int second = 0; second <= 30; second++) speed.take(second * 1000L, second < 20 ? 0 : (second - 20) * 1_000_000L);
        // Of the 15 s that count, 5 were still.
        is(speed.left(100_000_000), "about 3 min left");
        is(speed.left(1_000_000), "less than a minute left");

        var waits = new Fetch.Status(Fetch.WAITING, Fetch.NOT_ALLOWED, 1, 4, 0, 0);
        is(Words.page(waits, Words.Why.FIRST, null, "phone").second(), "Use mobile data");
        is(Words.permille(waits), 250);
        var idle = new Fetch.Status(Fetch.IDLE, 0, 0, 2_000_000_000, 5_000_000_000L, 0);
        is(Words.page(idle, Words.Why.UPDATE, null, "phone").second(), "Later");
        is(Words.page(idle, Words.Why.PATCH, null, "phone").second(), "Not now");
        is(Words.page(idle, Words.Why.LATER, null, "phone").second(), "I have the files");
        is(Words.page(idle, Words.Why.UPDATE, null, "tablet").text().contains("with 5.00 GB free on this tablet"), true);
        var lacks = Words.page(idle, Words.Why.LACKS, "1 file is missing: client/a.pack.", "phone");
        is(lacks.second(), "Play without them");
        is(lacks.text().contains("1 file is missing: client/a.pack. The app can download just that: 2.00 GB"), true);
        var foreign = Words.page(idle, Words.Why.FOREIGN, null, "phone");
        is(foreign.second(), "I have the files");
        is(foreign.text().contains("It stays as it is. The app can download files of its own: 2.00 GB"), true);
        // A check that ended says what it found, not that the files are broken.
        var full = new Fetch.Status(Fetch.FAILED, Fetch.NO_SPACE, 0, 0, 1_500_000, 0);
        is(Words.page(full, Words.Why.BROKEN, null, "phone").text().contains("needs 1.5 MB more"), true);
    }

    private static void is(Object found, Object wanted) {
        if (!java.util.Objects.equals(found, wanted)) throw new AssertionError(found + " instead of " + wanted);
    }
}
