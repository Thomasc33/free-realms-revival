#!/usr/bin/env python3
"""How many people play and download Free Realms Revival, from GitHub's own download counters.

    python3 scripts/player_count.py update FOLDER   read the counters, add what is new to FOLDER, draw its page
    python3 scripts/player_count.py files FOLDER    write the tiny files that the release `player-count` holds

`.github/workflows/player-count.yml` runs the first one every day on the branch `stats`. What the numbers
mean is in docs/Player-Count.md. Standard library only.
"""

import argparse
import csv
import datetime
import http.client
import json
import math
import os
import sys
import time
import urllib.error
import urllib.request
from collections import defaultdict
from pathlib import Path

REPO = "Thomasc33/free-realms-revival"
API = "https://api.github.com"
# The next three are also in playcount/src/lib.rs.
TAG = "player-count"
SYSTEMS = ("windows", "mac", "linux", "ios", "android")
# {the kind in a file's name: what one download of it counts as}
KINDS = {
    "first": ("new", "month", "week", "day"),
    "month-week": ("month", "week", "day"),
    "month": ("month", "day"),
    "week": ("week", "day"),
    "day": ("day",),
}
NAMES = {"windows": "Windows", "mac": "Mac", "linux": "Linux", "ios": "iPhone and iPad", "android": "Android"}
INSTALLERS = {
    ".msi": "windows", "-setup-x64.exe": "windows", "-setup-arm64.exe": "windows", ".dmg": "mac",
    ".deb": "linux", ".appimage": "linux", ".ipa": "ios", ".apk": "android",
}
# (R) Every file of a release is downloaded this often at most by our own checks and by robots.
OWN_CHECKS = 4
DAY = datetime.timedelta(days=1)
STATE, HISTORY = "latest.json", "history.csv"
COLUMNS = (
    ["first_day", "last_day", "days", "new", "month", "week", "day"]
    + [f"day_{system}" for system in SYSTEMS]
    + [f"installer_{system}" for system in SYSTEMS]
    + ["launcher_program", "server"]
)


class Failed(Exception):
    """Nothing was written: the next run counts from where the last good one stopped."""


# --- GitHub ---------------------------------------------------------------------------------------

def releases(repository=REPO, api=API, token=None, wait=5):
    """Every published release, page by page."""
    found = []
    for page in range(1, 101):
        address = f"{api}/repos/{repository}/releases?per_page=100&page={page}"
        headers = {"Accept": "application/vnd.github+json", "User-Agent": "free-realms-revival-player-count"}
        if token:
            headers["Authorization"] = f"Bearer {token}"
        for left in (2, 1, 0):
            try:
                with urllib.request.urlopen(urllib.request.Request(address, headers=headers), timeout=30) as answer:
                    items = json.load(answer)
                break
            except (OSError, ValueError, http.client.HTTPException) as error:
                if not left:
                    raise Failed(f"GitHub did not answer: {error}") from None
                time.sleep(wait)
        if not isinstance(items, list):
            raise Failed("GitHub answered with something else than a list of releases")
        found += items
        if len(items) < 100:
            return found
    raise Failed("GitHub's list of releases does not end")


# --- Counting -------------------------------------------------------------------------------------

def group(tag, name):
    """What a file is: ('player', system, kind), ('installer', system), or ('launcher_program' | 'server' | 'other',)."""
    lower = name.lower()
    if tag == TAG:
        kind, _, system = lower.removesuffix(".txt").rpartition("-")
        return ("player", system, kind) if kind in KINDS and system in SYSTEMS else ("other",)
    for ending, system in INSTALLERS.items():
        if lower.endswith(ending):
            return ("installer", system)
    # The launcher updates itself with these files, so they are no sign of a new person.
    if lower.startswith("osfr-launcher") and not lower.endswith((".json", ".sig")):
        return ("launcher_program",)
    if lower.startswith(("free-realms-server-", "osfr-gateway", "osfr-login", "osfr-account")):
        return ("server",)
    return ("other",)  # world content, manifests, signatures and checksums


def total(asset):
    return sum(asset["counts"].values())


def merge(old, found):
    """The counters now. A file that was uploaded again starts at 0, with a new id: each id keeps its own number, so
    an old answer that names the old one again adds nothing. A lower number for the same id is an old answer too, and
    is not believed. Files that are gone stay."""
    assets = {name: {**asset, "counts": dict(asset["counts"])} for name, asset in old.items()}
    try:
        for release in found:
            if release.get("draft"):
                continue
            for item in release["assets"]:
                name, number, count = f"{release['tag_name']}/{item['name']}", str(item["id"]), item["download_count"]
                if type(count) is not int or count < 0:
                    raise ValueError(count)
                counts = assets.setdefault(name, {"counts": {}, "from": release.get("published_at") or ""})["counts"]
                counts[number] = max(counts.get(number, 0), count)
    except (AttributeError, KeyError, TypeError, ValueError) as error:
        raise Failed(f"GitHub's list of releases has an unknown form: {error!r}") from None
    return assets


def new_row(old, assets, since, now):
    """What came in between two runs, and the days it belongs to: those with more than half their time inside."""
    row = dict.fromkeys(COLUMNS, 0)
    for name, asset in assets.items():
        more = total(asset) - (total(old[name]) if name in old else 0)
        kind = group(*name.split("/", 1))
        if not more:
            continue
        if kind[0] == "player":
            for period in KINDS[kind[2]]:
                row[period] += more
            row[f"day_{kind[1]}"] += more
        elif kind[0] == "installer":
            row[f"installer_{kind[1]}"] += more
        elif kind[0] in row:
            row[kind[0]] += more
    half = DAY / 2
    first, last = (since + half).date(), (now - half).date()
    if last < first:
        first = last = (since + (now - since) / 2).date()
    row.update(first_day=first.isoformat(), last_day=last.isoformat(), days=(last - first).days + 1)
    return row


def add_row(rows, row):
    """A second run on a day adds to that day's row."""
    if rows and rows[-1]["last_day"] == row["last_day"] and row["days"] == 1:
        last = dict(rows[-1])
        for column in COLUMNS[3:]:
            last[column] += row[column]
        return [*rows[:-1], last]
    return [*rows, row]


def load(folder):
    try:
        state = json.loads((folder / STATE).read_text(encoding="utf-8"))
    except FileNotFoundError:
        return None, []
    with (folder / HISTORY).open(newline="", encoding="utf-8") as file:
        rows = [{key: value if key.endswith("_day") else int(value) for key, value in row.items()} for row in csv.DictReader(file)]
    return state, rows


def update(folder, found, now):
    """One run. The first one only notes where the counters stand: what was before is not ours to explain."""
    state, rows = load(folder)
    if state is None:
        assets = merge({}, found)
        state = {"since": now.isoformat(timespec="seconds"), "start": {name: total(asset) for name, asset in assets.items()}}
    else:
        if not found:
            raise Failed("GitHub lists no releases, but there were some")
        since = datetime.datetime.fromisoformat(state["at"])
        if now <= since:
            raise Failed("the last run is in the future")
        old = state["assets"]
        assets = merge(old, found)
        rows = add_row(rows, new_row(old, assets, since, now))
    state.update(at=now.isoformat(timespec="seconds"), assets=assets)
    # Everything is worked out before the first file changes.
    pages = {"README.md": page(state, rows)} | {f"chart-{mode}.svg": chart(rows, mode) for mode in THEMES}
    folder.mkdir(parents=True, exist_ok=True)
    (folder / STATE).write_text(json.dumps(state, indent=1, sort_keys=True) + "\n", encoding="utf-8")
    with (folder / HISTORY).open("w", newline="", encoding="utf-8") as file:
        writer = csv.DictWriter(file, COLUMNS, lineterminator="\n")
        writer.writeheader()
        writer.writerows(rows)
    for name, text in pages.items():
        (folder / name).write_text(text, encoding="utf-8")


# --- The page -------------------------------------------------------------------------------------

def date(text):
    return datetime.date.fromisoformat(text)


def per_day(rows):
    """{day: players}. Several days that were read together get an equal share each. Two runs can touch the same day."""
    days = defaultdict(float)
    for row in rows:
        for back in range(row["days"]):
            days[date(row["last_day"]) - back * DAY] += row["day"] / row["days"]
    return dict(days)


def per_period(rows, column, start):
    """{first day of the week or month: players}."""
    found = defaultdict(int)
    for row in rows:
        found[start(date(row["last_day"]))] += row[column]
    return dict(found)


def monday(day):
    return day - day.weekday() * DAY


def month(day):
    return day.replace(day=1)


def short(day):
    return f"{day.day} {day:%b}"


def number(value):
    return f"{round(value):,}"


def table(head, rows):
    lines = [head, ["---"] + ["---:"] * (len(head) - 1), *rows]
    return "\n".join("| " + " | ".join(str(cell) for cell in line) + " |" for line in lines)


def players(state, rows):
    if not any(row["day"] for row in rows):
        return "**Nobody has been counted yet.** Counting needs a launcher that takes part."
    last = date(rows[-1]["last_day"])
    recent = [row for row in rows if date(row["last_day"]) > last - 30 * DAY]
    weeks, months = per_period(rows, "week", monday), per_period(rows, "month", month)
    before = monday(monday(last) - DAY)
    lines = [
        (f"On {short(last)}, the newest day", per_day(rows)[last]),
        (f"This week, since Monday {short(monday(last))}", weeks.get(monday(last), 0)),
        (f"The week before, from {short(before)}", weeks.get(before, 0)),
        (f"This month, {last:%B}", months.get(month(last), 0)),
        ("New players in the last 30 days", sum(row["new"] for row in recent)),
        ("New players since counting began", sum(row["new"] for row in rows)),
    ]
    all_days = sum(row["day"] for row in recent) or 1
    systems = [
        (NAMES[system], number(played), f"{100 * played / all_days:.0f}%")
        for system in SYSTEMS
        if (played := sum(row[f"day_{system}"] for row in recent))
    ]
    return "\n\n".join([
        table(["Players", "Number"], [(text, number(value)) for text, value in lines]),
        "<picture>\n  <source media=\"(prefers-color-scheme: dark)\" srcset=\"chart-dark.svg\">\n"
        "  <img alt=\"Players per day, per week and per month\" src=\"chart-light.svg\">\n</picture>",
        "Days played in the last 30 days, by system. Somebody who played on three days counts three times:",
        table(["System", "Days played", "Share"], systems),
    ])


def downloads(state):
    tags, sums = {}, defaultdict(int)
    for name, asset in state["assets"].items():
        tag, file = name.split("/", 1)
        kind = group(tag, file)
        if tag == TAG:
            continue
        release = tags.setdefault(tag, {"from": asset["from"], "installer": []})
        sums[kind[0]] += total(asset)
        if kind[0] == "installer":
            release["installer"].append((kind[1], total(asset)))
    lines, people = [], 0
    for tag, release in sorted(tags.items(), key=lambda item: item[1]["from"], reverse=True):
        files = release["installer"]
        if not files:
            continue
        # Our checks and robots take every file alike, so the least wanted file shows how much that is.
        own = min(OWN_CHECKS, min(count for _, count in files))
        likely = sum(count - own for _, count in files)
        people += likely
        by = [number(sum(count for system, count in files if system == wanted)) for wanted in ("windows", "mac", "linux")]
        lines.append((tag, *by, number(sum(count for _, count in files)), number(own * len(files)), f"**{number(likely)}**"))
    text = table(["Installers", "Windows", "Mac", "Linux", "All", "Checks and robots (estimate)", "Look like people"], lines)
    rest = table(["Not counted as people", "Downloads"], [
        ("The launcher's own program: updates of an installed launcher, some by hand", number(sums["launcher_program"])),
        ("Server files, by launchers and by people who host", number(sums["server"])),
        ("World content, manifests, signatures and checksums", number(sums["other"])),
    ])
    return f"**About {number(people)} installer downloads look like people**, over all versions.\n\n{text}\n\n{rest}"


def page(state, rows, note=""):
    at = datetime.datetime.fromisoformat(state["at"])
    began = datetime.datetime.fromisoformat(state["since"])
    guide = f"https://github.com/{REPO}/blob/main/docs/Player-Count.md"
    return f"""# Who plays Free Realms Revival
{note}
Last updated **{at.day} {at:%B %Y, %H:%M} UTC**. Counting began on {began.day} {began:%B %Y}. If the last update is more than two days old, the
[workflow](https://github.com/{REPO}/actions/workflows/player-count.yml) has stopped: open it and press **Enable workflow** or **Run workflow**.

## Players

{players(state, rows)}

## Downloads

{downloads(state)}

## How far to trust this

- A player is one installation. The same person on two computers is two; a family on one computer is one.
- Only people who said yes when the launcher asked, and were online, are in here. The launcher asks only players who gave an age
  of 16 or more. The real number is higher.
- "New" means new to the count: the first day we counted that installation. Everybody who already played before is new once, and so is everybody who moves to another kind of launcher
  or installs again.
- Two players in one home who start at the same moment on the same system can count as one.
- Anybody can download the counted files on purpose and push the numbers up. Nothing here proves that a number is right.
- **Days, weeks and months end when the counters are read,** not at midnight. GitHub only tells the number of the moment. The reading is due at 23:47
  UTC, and GitHub often starts it late. Until it has run, everybody counts for the day it was due, also people who started after midnight UTC, which is
  evening in America. When that day was the last of a week or month, they count for that week or month too, and are missing from the
  new one. The other way round, the last quarter of an hour before a reading can land on the next day, week or month. No total is lost.
- If readings were missed, the days between two readings show an average, not what was seen, and their weeks and months go to the last of those days.
- "Checks and robots" is a guess: what the least downloaded installer of a version has, at most {OWN_CHECKS} for each file.

GitHub sees the internet address of everybody who is counted; we do not. What is sent, and how to turn it off: [Player count]({guide}). The numbers behind this page: [`{HISTORY}`]({HISTORY}), [`{STATE}`]({STATE}).
"""


# --- The chart ------------------------------------------------------------------------------------

THEMES = {
    "light": {"paper": "#ffffff", "ink": "#191919", "soft": "#666666", "grid": "#e7e7e7", "base": "#c2c2c2", "bar": "#257de0"},
    "dark": {"paper": "#0d1117", "ink": "#efefef", "soft": "#9c9c9c", "grid": "#303030", "base": "#474747", "bar": "#338ced"},
}
WIDTH, LEFT, RIGHT, PLOT, PANEL = 880, 56, 20, 120, 200


def top_of(values):
    """The axis ends at a round number that divides in two."""
    most = max([*values, 2])
    step = 10 ** math.floor(math.log10(most))
    return next(int(step * by) for by in (1, 2, 4, 6, 8, 10) if step * by >= most and step * by % 2 == 0)


def panel(title, bars, top, colors):
    """`bars`: (label, value or None for "not counted"). The highest and the newest carry their number."""
    values = [value for _, value in bars if value is not None]
    limit, floor = top_of(values), top + 40 + PLOT
    slot = (WIDTH - LEFT - RIGHT) / len(bars)
    wide = min(24, slot - 2)
    out = [f'<text x="{LEFT}" y="{top + 18}" fill="{colors["ink"]}" font-size="15" font-weight="600">{title}</text>']
    for part in (0, 0.5, 1):
        y = floor - PLOT * part
        out.append(f'<line x1="{LEFT}" x2="{WIDTH - RIGHT}" y1="{y}" y2="{y}" stroke="{colors["base" if not part else "grid"]}"/>')
        out.append(f'<text x="{LEFT - 8}" y="{y + 4}" fill="{colors["soft"]}" text-anchor="end">{number(limit * part)}</text>')
    counted = [at for at, (_, value) in enumerate(bars) if value is not None]
    marked = {counted[-1], max(counted, key=lambda at: bars[at][1])} if counted else set()
    if len(marked) == 2 and abs(max(marked) - min(marked)) * slot < 36:
        marked.remove(counted[-1])
    every = math.ceil(len(bars) * 64 / (WIDTH - LEFT - RIGHT))
    for at, (label, value) in enumerate(bars):
        middle = LEFT + slot * (at + 0.5)
        if (len(bars) - 1 - at) % every == 0:
            out.append(f'<text x="{middle:.1f}" y="{floor + 18}" fill="{colors["soft"]}" text-anchor="middle">{label}</text>')
        if value:
            high = max(PLOT * value / limit, 1)
            r = min(4, high, wide / 2)
            x = middle - wide / 2
            out.append(
                f'<path fill="{colors["bar"]}" d="M{x:.1f} {floor}v{r - high:.1f}q0 {-r:.1f} {r:.1f} {-r:.1f}h{wide - 2 * r:.1f}'
                f'q{r:.1f} 0 {r:.1f} {r:.1f}v{high - r:.1f}z"/>'
            )
        if at in marked:
            y = floor - PLOT * value / limit - 6
            out.append(f'<text x="{middle:.1f}" y="{y:.1f}" fill="{colors["ink"]}" text-anchor="middle">{number(value)}</text>')
    return out


def chart(rows, mode):
    colors = THEMES[mode]
    out = [
        f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {WIDTH} {3 * PANEL + 10}" width="{WIDTH}" height="{3 * PANEL + 10}" '
        'font-family="system-ui, -apple-system, Segoe UI, sans-serif" font-size="12" role="img">',
        "<title>Players per day, per week and per month</title>",
        f'<rect width="100%" height="100%" fill="{colors["paper"]}"/>',
    ]
    last = date(rows[-1]["last_day"]) if rows else datetime.date.today()
    first = date(rows[0]["first_day"]) if rows else last

    def series(found, day, before, count, start):
        """The newest `count` periods; the ones before counting began stay empty."""
        bars = []
        for _ in range(count):
            bars.append((short(day) if start is not month else f"{day:%b %Y}", found.get(day, 0) if rows and day >= start(first) else None))
            day = start(before(day))
        return bars[::-1]

    previous = lambda day: day - DAY  # noqa: E731
    panels = [
        ("Players per day, last 60 days", series(per_day(rows), last, previous, 60, lambda day: day)),
        ("Players per week, weeks from Monday; the last one is not over", series(per_period(rows, "week", monday), monday(last), previous, 26, monday)),
        ("Players per month; the last one is not over", series(per_period(rows, "month", month), month(last), previous, 12, month)),
    ]
    for at, (title, bars) in enumerate(panels):
        out += panel(title, bars, at * PANEL, colors)
    return "\n".join([*out, "</svg>", ""])


# --- The counted files ----------------------------------------------------------------------------

def write_files(folder):
    folder.mkdir(parents=True, exist_ok=True)
    for kind in KINDS:
        for system in SYSTEMS:
            text = f"Free Realms Revival counts its players by how often this file is downloaded.\nhttps://github.com/{REPO}/blob/main/docs/Player-Count.md\n"
            (folder / f"{kind}-{system}.txt").write_text(text, encoding="utf-8", newline="\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("what", choices=["update", "files"])
    parser.add_argument("folder", type=Path)
    parser.add_argument("--api", default=API, help="a stand-in for GitHub's API, for tests")
    asked = parser.parse_args()
    if asked.what == "files":
        return write_files(asked.folder)
    try:
        found = releases(api=asked.api, token=os.environ.get("GITHUB_TOKEN"))
        update(asked.folder, found, datetime.datetime.now(datetime.timezone.utc))
    except Failed as error:
        sys.exit(f"::error::{error}. Nothing was changed.")


if __name__ == "__main__":
    main()
