"""The player and download count: python -m unittest tests/test_player_count.py

`fixtures/github-releases.json` is GitHub's own answer of 2026-12-24, cut down to the fields that are read."""

import copy
import datetime
import http.server
import importlib.util
import json
import re
import tempfile
import threading
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("player_count", ROOT / "scripts" / "player_count.py")
count = importlib.util.module_from_spec(spec)
spec.loader.exec_module(count)

RECORDED = json.loads((ROOT / "tests" / "fixtures" / "github-releases.json").read_text())


def at(day, clock="23:47"):
    return datetime.datetime.fromisoformat(f"2027-01-{day:02}T{clock}:00+00:00")


class Github:
    """The recorded releases plus the counted files, whose numbers a test moves."""

    def __init__(self):
        self.list = copy.deepcopy(RECORDED)
        files = [
            {"id": 9000 + at, "name": f"{kind}-{system}.txt", "download_count": 0}
            for at, (kind, system) in enumerate((k, s) for k in count.KINDS for s in count.SYSTEMS)
        ]
        self.list.append({"tag_name": count.TAG, "draft": False, "published_at": "2027-01-01T00:00:00Z", "assets": files})

    def file(self, name, tag=count.TAG):
        return next(a for r in self.list if r["tag_name"] == tag for a in r["assets"] if a["name"] == name)

    def play(self, **files):
        for name, more in files.items():
            self.file(name.replace("_", "-") + ".txt")["download_count"] += more


class PlayerCount(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.folder = Path(self.temp.name) / "stats"
        self.github = Github()
        self.run_at(at(3))  # a Sunday

    def run_at(self, now):
        count.update(self.folder, self.github.list, now)
        return count.load(self.folder)[1]

    def test_one_download_counts_for_every_period_it_begins(self):
        self.github.play(first_windows=3, month_week_mac=1, month_linux=1, week_ios=2, day_android=4)
        self.github.file("FreeRealmsRevival.dmg", "v0.5.1")["download_count"] += 5
        self.github.file("osfr-launcher.exe", "v0.5.1")["download_count"] += 7
        [row] = self.run_at(at(4))
        self.assertEqual((row["first_day"], row["last_day"], row["days"]), ("2027-01-04", "2027-01-04", 1))
        self.assertEqual([row[k] for k in ("new", "month", "week", "day")], [3, 5, 6, 11])
        self.assertEqual([row[f"day_{s}"] for s in count.SYSTEMS], [3, 1, 1, 2, 4])
        self.assertEqual((row["installer_mac"], row["installer_windows"], row["launcher_program"]), (5, 0, 7))

    def test_missed_days_second_runs_and_new_files_lose_and_invent_nobody(self):
        self.github.play(day_mac=2)
        self.run_at(at(4, "10:00"))
        self.github.play(day_mac=3)
        rows = self.run_at(at(4))
        self.assertEqual([(r["last_day"], r["day"]) for r in rows], [("2027-01-04", 5)], "two runs on one day")
        # Two days without a run, and the file was uploaded again in between.
        self.github.play(day_mac=1)
        self.github.file("day-mac.txt").update(id=77, download_count=6)
        rows = self.run_at(at(7))
        self.assertEqual((rows[-1]["first_day"], rows[-1]["last_day"], rows[-1]["day"]), ("2027-01-05", "2027-01-07", 6))
        self.assertEqual(count.per_day(rows)[datetime.date(2027, 1, 6)], 2)
        # A late answer with an old number, then the right one; then the whole release is gone.
        self.github.file("day-mac.txt")["download_count"] = 4
        self.assertEqual(self.run_at(at(8))[-1]["day"], 0)
        self.github.file("day-mac.txt")["download_count"] = 9
        self.assertEqual(self.run_at(at(9))[-1]["day"], 3)
        self.github.list.pop()
        self.assertEqual(self.run_at(at(10))[-1]["day"], 0)
        # An old answer names the file from before the upload again, and then the new one.
        self.github.list.append(Github().list[-1])
        for day, number, downloads in ((11, 9021, 5), (12, 77, 9), (13, 9021, 5)):
            self.github.file("day-mac.txt").update(id=number, download_count=downloads)
            self.assertEqual(self.run_at(at(day))[-1]["day"], 0)
        # GitHub was late by a few hours: still the day before.
        self.assertEqual(self.run_at(at(15, "03:20"))[-1]["last_day"], "2027-01-14")

    def test_bars_hold_everybody_when_two_runs_touch_one_day(self):
        self.github.play(day_mac=4)
        self.run_at(at(4, "13:00"))  # by hand; then the run of the evening is missed
        self.github.play(day_mac=4)
        rows = self.run_at(at(5))
        self.assertEqual([(r["first_day"], r["last_day"]) for r in rows], [("2027-01-04", "2027-01-04"), ("2027-01-05", "2027-01-05")])
        self.github.play(day_mac=3)
        self.run_at(at(6, "11:00"))
        self.github.play(day_mac=4)
        rows = self.run_at(at(7))
        self.assertEqual(sum(count.per_day(rows).values()), sum(r["day"] for r in rows))
        self.assertEqual(sum(r["day"] for r in rows), 15)

    def test_a_bad_answer_changes_no_file(self):
        def files():
            return {path.name: path.read_bytes() for path in self.folder.iterdir()}

        before = files()
        for bad in ([], [{"tag_name": "v1"}], [None], [{"tag_name": "v1", "assets": [{"id": 1, "name": "a", "download_count": None}]}]):
            with self.assertRaises(count.Failed):
                count.update(self.folder, bad, at(4))
        with self.assertRaises(count.Failed):
            self.run_at(at(2))
        self.assertEqual(files(), before)

    def test_pages_are_followed_and_an_error_page_is_a_failure(self):
        many = [{"tag_name": f"v0.0.{n}", "assets": []} for n in range(230)]
        broken = False

        class Handler(http.server.BaseHTTPRequestHandler):
            def do_GET(self):
                page = int(re.search(r"[?&]page=(\d+)", self.path)[1])
                body = json.dumps({"message": "rate limit"} if broken else many[page * 100 - 100 : page * 100]).encode()
                self.send_response(403 if broken and page == 2 else 200)
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_):
                pass

        server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        threading.Thread(target=server.serve_forever, daemon=True).start()
        self.addCleanup(server.server_close)
        self.addCleanup(server.shutdown)
        address = f"http://127.0.0.1:{server.server_port}"
        self.assertEqual(count.releases(api=address, wait=0), many)
        broken = True
        with self.assertRaises(count.Failed):
            count.releases(api=address, wait=0)

    def test_updates_and_checks_are_not_shown_as_people(self):
        groups = {a["name"]: count.group("v0.5.1", a["name"])[0] for a in RECORDED[0]["assets"]}
        self.assertEqual({n for n, g in groups.items() if g == "installer"}, {
            "FreeRealmsRevival-Setup-x64.exe", "FreeRealmsRevival-x64.msi", "FreeRealmsRevival-x86_64.AppImage",
            "free-realms-revival_amd64.deb", "FreeRealmsRevival.dmg"})
        self.assertEqual(groups["osfr-launcher.exe"], "launcher_program")
        self.assertEqual({groups[n] for n in ("launcher-manifest.json", "launcher-manifest.json.sig", "SHA256SUMS.txt")}, {"other"})
        # On 2026-12-24 every installer had 3 to 6 downloads. Four of them stood out: three of v0.4.1, one of v0.4.0.
        text = (self.folder / "README.md").read_text()
        self.assertIn("**About 4 installer downloads look like people**", text)
        self.assertIn("Nobody has been counted yet", text)

    def test_the_files_are_the_ones_the_launcher_asks_for(self):
        rust = (ROOT / "playcount" / "src" / "lib.rs").read_text()
        kinds = re.search(r"KINDS: \[&str; \d+\] = \[(.*?)\]", rust)[1]
        self.assertEqual(re.findall(r'"([a-z-]+)"', kinds), list(count.KINDS))
        self.assertEqual(re.findall(r'Self::\w+ => "(\w+)"', rust), list(count.SYSTEMS))
        self.assertEqual(re.search(r'TAG: &str = "(.*?)"', rust)[1], count.TAG)
        count.write_files(self.folder / "files")
        self.assertEqual({p.name for p in (self.folder / "files").iterdir()}, {a["name"] for a in self.github.list[-1]["assets"]})


if __name__ == "__main__":
    unittest.main()
