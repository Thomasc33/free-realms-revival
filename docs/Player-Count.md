# Player count

We would like to know how many people play Free Realms Revival. There is no server of ours for this, no name, no ID
and no list of players: GitHub counts how often each file of a release is downloaded, and that is all we use.

**The numbers:** [the page on the branch `stats`](https://github.com/Thomasc33/free-realms-revival/blob/stats/README.md), new once a day.

## What the launcher does

- **It asks first.** "Count me" and "Don't count me" are two equal buttons, and nobody is counted without pressing the first. Closing the question is not
  a yes: it comes back at the next start, three times in all.
- **Only players who gave an age of 16 or more are asked or counted.** The launcher asks for the age when somebody wants to play with others, or turns the switch on in Settings. Before that, or
  for a younger player, there is no question and no counting.
- On a day you play, when the game has started, the launcher asks GitHub for **one** tiny text file of
  [the release `player-count`](https://github.com/Thomasc33/free-realms-revival/releases/tag/player-count). Playing again that day asks for nothing.
- The file's name says which system you use and what the day is for this installation: `first-windows.txt` (the first
  day that is counted), `month-…` or `week-…` (the first day in this month or week), `month-week-…` (both), or `day-…`.
- **We see** how often each file was asked for, and so does everybody: the totals are public. **GitHub sees** your internet address, as it already
  does when the launcher looks for updates. What GitHub does with it is in
  [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **On your computer** the launcher keeps your answer or the last counted day in `player-count.txt` beside its settings, and how often it asked in
  `launcher.json`. (`player-count.lock` is empty: it keeps two launcher windows from writing at once.)
- If GitHub cannot be reached or refuses, nothing happens: the game starts as always, and the next start tries again. If it was reached but its answer got
  lost, it may have counted, so that day is not tried again: rather one too few than one twice.
  Days played without internet are not kept and not counted.

**To change your answer:** Settings, **Count me as a player**. When it is off, nothing is asked for and the last counted day is deleted, in every
launcher window at once.

**For parents:** the launcher does not ask or count players who said they are under 16, or who were not asked for their age. The game is the same
with and without counting.

Only the launchers of our own releases count. One that you build yourself, or that a fork publishes, does not.

## What the numbers mean

- **A player is one installation**, not one person.
- **Weeks** run from Monday, and the launcher's days, weeks and months end at midnight UTC. GitHub only tells the number of the moment, not when a
  download happened, and that number is up to a quarter of an hour old. So a day on the page is what came in between two readings.
- **Late readings move players.** A reading is due at 23:47 UTC and is booked on that day, also when GitHub starts it hours late. Whoever started after
  midnight UTC, which is evening in America, then counts for the day before. After the last day of a week or month they also count for the old week or
  month and are missing from the new one. The totals stay right.
- **Too low:** people who did not say yes, were not asked because they never gave their age, play offline, or have an older launcher are missing. GitHub also counts quick repeats from one
  internet address once, so two players in one home who start at the same moment on the same system can be one.
- **Too high:** a new installation, a move from one kind of launcher to another, or a deleted settings folder is a new player. "New" also includes everybody who played before counting began. A home folder that is reset at each start counts every time.
- **Easy to fake.** Anybody can download the files a thousand times with one line in a terminal, without an account, and
  nothing here can tell. Look at the trend, and do not trust a sudden jump. Never use these numbers as proof of anything.

### Downloads

Installers (`.exe` setup, `.msi`, `.dmg`, `.deb`, `.AppImage`) are what a new person takes. Everything else is shown apart:

- `osfr-launcher.exe` and the other bare launcher programs: an installed launcher downloads them to **update itself**, together
  with `launcher-manifest.json` and its signature (`update_launcher` in `launcher/src/release.rs`). The website does not offer them.
- `osfr-gateway`, `osfr-login`, `osfr-account`, the world content and `server-manifest.json`: every launcher downloads these for its own world.
- **Checks and robots.** Each file has a few downloads before any person comes: our release tool downloads what it signs,
  and others watch new releases. The page takes the least downloaded installer of a version, at most 4, for that and subtracts it from each
  installer. It is an estimate. On 2026-12-24 it left about 4 downloads over all versions.

## Running it (maintainers)

`scripts/player_count.py` does the counting and `.github/workflows/player-count.yml` runs it every day. To begin, **in this order**:

1. Check that every launcher of the coming release counts: each finished program must contain the text `releases/download/player-count`
   (`grep -a`). A release job that does not set `OSFR_RELEASE_VERSION` makes one that counts nobody.
2. Push `main` and run the workflow **Player count** once by hand. It makes the branch `stats` and notes where all counters stand.
3. `python3 scripts/player_count.py files player-count` writes the 25 files. **On the same UTC day as the launcher release, shortly before it,** make
   a release with the tag `player-count` from them. It must be a **prerelease** and never "latest". Launchers up to 0.5.1 show prereleases in their
   news, so it has a title and text for players. The tag goes on the oldest commit: GitHub seems to list releases by the date of their commit, and
   the launchers keep that order within a day, so the launcher release should stand above it. (R) That order is not documented and not tried.

   ```
   gh release create player-count player-count/*.txt -R Thomasc33/free-realms-revival --prerelease --latest=false \
     --target b80de3e2e4ed5b8fd12d54ecdc36931bb4990163 --title "How we count players" \
     --notes "Nothing to download here. The new launcher asks if it may count you, with these files: no name, no ID. See docs/Player-Count.md."
   ```
4. Publish the launcher that counts. Without the files its requests fail, quietly, and are tried again at each start.

Never delete or replace the files. If it happens all the same, the page keeps what it had. Do not rename the repository either: GitHub would answer older
launchers with a redirect to the new name, which they take for a count.

**The 60 days.** GitHub says: "In a public repository, scheduled workflows are automatically disabled when no repository activity has
occurred in 60 days" ([source](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule)). It does not
say what activity is. The workflow's own commit every day should be: `simonw/ca-fires-history`, where only a workflow
committed, kept running for a year without a person's commit and was turned off after those commits had stopped.
That was on the main branch; ours are on `stats`, which nobody has tested. The page therefore says when it was last updated. If it is old,
open the workflow and press **Enable workflow**. A stop loses no totals, only which day they belong to.

**Which builds count.** A build counts only when `OSFR_RELEASE_VERSION` is set and GitHub Actions builds it in this repository
(`BASE` in `launcher/src/player_count.rs`). A new release job for another system must set `OSFR_RELEASE_VERSION` too. A launcher in Wine asks Wine
for the real system, so the Mac and Linux packages count as Mac and Linux. `OSFR_PLAYER_COUNT_BASE=http://127.0.0.1:PORT` at build time makes one that
counts at a stand-in: it is the address before the file name.

## How GitHub counts

GitHub does not document its counter. This is what we saw on 2026-12-24 with files of v0.4.1 that had 0 downloads, from one address:

| Requests | Counted |
|---|---:|
| three whole downloads within two seconds | 1 |
| only the first answer (the redirect), nothing downloaded | 1 |
| `HEAD`, with or without the redirect | 1 |
| a download that was cut off | 1 |
| twice within a second with two different program names, 12 minutes after a `HEAD` | 1 more |

So the counter rises at github.com, when it hands out the redirect. The launcher stops there: it takes the redirect as "counted" and does not fetch the
file. If it went on, a player whose filter blocks the file host would be counted again at every start. Quick repeats from one address count once whatever the program calls itself, and
after 12 minutes a new one counts. The number in the API changed 9 to 15 minutes later. It may change without notice.

## What GitHub allows

- **Size:** releases have no limit on "the total size of a release, nor bandwidth usage" ([About releases](https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases#storage-and-bandwidth-quotas)).
- **Rate limits:** the 60 requests an hour without an account belong to [the REST API](https://docs.github.com/en/rest/using-the-rest-api/rate-limits-for-the-rest-api),
  per internet address. Downloading a release file is not a REST request. For the workflow, with GitHub's own token, the limit is 1,000 an hour; it makes one or two.
- **Fair use:** the [Acceptable Use Policies](https://docs.github.com/en/site-policy/acceptable-use-policies/github-acceptable-use-policies) forbid
  "excessive automated bulk activity" (4) and let GitHub throttle an account whose use is "significantly excessive in relation to other users of similar features" (9). They name no number.

| Players a day | Downloads | What we think |
|---:|---|---|
| 100 | one every 14 minutes | no problem |
| 10,000 | 7 a minute | no problem: less than a popular program's updates |
| 100,000 | 70 a minute, a few hundred at busy hours | probably fine, but ask GitHub's support first. If GitHub refuses, the launcher just stops counting |

No rule we found mentions using the counter this way, for or against.

## For the phone app

1. Add `playcount = { path = "../playcount" }`, the crate the launcher uses. It has no dependencies, no network and no window.
2. When the world is on screen, not at app start, call `playcount::played(file, SystemTime::now(), System::Ios or Android, send)` on a background thread.
3. `send` asks for `https://github.com/Thomasc33/free-realms-revival/releases/download/player-count/<name>` with the app's own HTTPS code and **does not follow
   the redirect**. Status 301, 302, 303, 307 or 308 is `Sent::Counted`, any other status is `Sent::Not`, and so is no connection.
   A connection without an answer is `Sent::Unknown`.
4. `file` is `player-count.txt` in the app's private folder. Keep it out of backups, or a restored phone counts as an old installation.
5. Ask with the launcher's words and its two equal buttons (`launcher/src/counting.rs`), nothing preselected, only after the age question and only a player who may
   play with others; at most three times. `playcount::choose(file, yes)` keeps the answer, `playcount::choice(file)` reads it, `None` is "not chosen".
6. Put the switch and the line for parents in Settings. It uses the same two functions. Under 16: no switch, no question, do not call `played`, and call
   `choose(file, false)` as soon as the age says so.
7. Debug builds, tests, simulators and review builds must not count.
8. **App Store, privacy label:** the cautious answer is "Data Not Linked to You": Usage Data, Product Interaction, for Analytics; no tracking, so no tracking question.
   Asking first does not change this answer. Name GitHub in the privacy policy.
9. **Google Play, Data safety:** the cautious answer is "App activity, App interactions": collected, not shared, encrypted on the way, optional, for Analytics; no advertising ID.
   GitHub sees the internet address, so the privacy policy must say so. The app is for children too, so read the Families rules first: players under 16 are not counted.
10. Both forms are the owner's statement: read the stores' current wording before answering.
