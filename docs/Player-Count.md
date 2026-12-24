# Player count

We would like to know how many people play Free Realms Revival. There is no server of ours for this, no name, no ID
and no list of players: GitHub counts how often each file of a release is downloaded, and that is all we use.

**The numbers:** [the page on the branch `stats`](https://github.com/Thomasc33/free-realms-revival/blob/stats/README.md), new once a day.

## What the launcher does

- On a day you play, when the game has started, the launcher downloads **one** tiny text file from
  [the release `player-count`](https://github.com/Thomasc33/free-realms-revival/releases/tag/player-count). Playing again that day downloads nothing.
- The file's name says which system you use and what the day is for this installation: `first-windows.txt` (the first
  day ever), `month-…` or `week-…` (the first day in this month or week), `month-week-…` (both), or `day-…`.
- **We see** how often each file was downloaded, as everybody does. **GitHub sees** your internet address, as it already
  does when the launcher looks for updates. What GitHub does with it is in
  [GitHub's privacy statement](https://docs.github.com/en/site-policy/privacy-policies/github-general-privacy-statement).
- **On your computer** the launcher keeps the last counted day, one number in `player-count.txt` beside its settings.
- If GitHub cannot be reached, nothing happens: the game starts as always, and the next start tries again.
  Days played without internet are not kept and not counted.

**To turn it off:** Settings, **Count me as a player**. Then nothing is downloaded and the last counted day is deleted.
The launcher tells you about this once, before your first game, and counts nobody before that.

Only the launchers of our own releases count. One that you build yourself, or that a fork publishes, does not.

## What the numbers mean

- **A player is one installation**, not one person.
- **Weeks** run from Monday, and days, weeks and months end at midnight UTC. GitHub only tells the number now, not when a
  download happened, and it is up to a quarter of an hour late. So the day is what came in between two readings, shortly before midnight, or later when GitHub is late.
- **Too low:** people who turned it off, play offline, or have an older launcher are missing. GitHub also counts quick repeats from one
  internet address once, so two players in one home who start at the same moment on the same system can be one.
- **Too high:** a new installation, or a deleted settings folder, is a new player. A home folder that is reset at each start counts every time.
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

1. Merge to `main` and run the workflow **Player count** once by hand. It makes the branch `stats` and notes where all counters stand.
2. `python3 scripts/player_count.py files player-count` writes the 25 files. Make a release with the tag `player-count` from them. It must be a
   **prerelease** and never "latest". Launchers up to 0.5.1 show prereleases in their news, so give it a title and text for players. For example:

   ```
   gh release create player-count player-count/*.txt -R Thomasc33/free-realms-revival --prerelease --latest=false \
     --title "How we count players" --notes "Nothing to download here. The next launcher counts players with these files: no name, no ID, and you can turn it off. See docs/Player-Count.md."
   ```
3. Only then publish a launcher that counts. Without the files its requests fail, quietly, and are tried again at each start.

Never delete or replace the files. If it happens all the same, the page keeps what it had.

**The 60 days.** GitHub says: "In a public repository, scheduled workflows are automatically disabled when no repository activity has
occurred in 60 days" ([source](https://docs.github.com/en/actions/reference/workflows-and-actions/events-that-trigger-workflows#schedule)). It does not
say what activity is. The workflow's own commit every day should be: `simonw/ca-fires-history`, where only a workflow
committed, kept running for a year without a person's commit and was turned off after those commits had stopped.
That was on the main branch; ours are on `stats`, which nobody has tested. The page therefore says when it was last updated. If it is old,
open the workflow and press **Enable workflow**. A stop loses no totals, only which day they belong to.

**Which builds count.** A build counts only when `OSFR_RELEASE_VERSION` is set and GitHub Actions builds it in this repository
(`BASE` in `launcher/src/player_count.rs`). A new release job for another system must set `OSFR_RELEASE_VERSION` too. A launcher in Wine asks Wine
for the real system, so the Mac and Linux packages count as Mac and Linux. `OSFR_PLAYER_COUNT_BASE=http://127.0.0.1:PORT` at build time makes one that
counts at a stand-in.

## How GitHub counts

GitHub does not document its counter. This is what we saw on 2026-12-24 with files of v0.4.1 that had 0 downloads, from one address:

| Requests | Counted |
|---|---:|
| three whole downloads within two seconds | 1 |
| only the first answer (the redirect), nothing downloaded | 1 |
| `HEAD`, with or without the redirect | 1 |
| a download that was cut off | 1 |
| twice within a second with two different program names, 12 minutes after a `HEAD` | 1 more |

So the counter rises at github.com, when it hands out the redirect; quick repeats from one address count once whatever the program calls itself, and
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
3. `send` downloads `https://github.com/Thomasc33/free-realms-revival/releases/download/player-count/<name>` with the app's own HTTPS code, following the redirect.
4. `file` is `player-count.txt` in the app's private folder. Keep it out of backups, or a restored phone counts as an old installation.
5. Show the launcher's words (`launcher/src/counting.rs`) once before the first game, with the switch, and put the switch in Settings. Send nothing before.
6. When the switch goes off, delete the file. When it goes on again, make an empty one, so that nobody is "new" twice.
7. Debug builds, tests, simulators and review builds must not count.
8. **App Store, privacy label:** the cautious answer is "Data Not Linked to You": Usage Data, Product Interaction, for Analytics; no tracking, so no tracking question.
   Apple's exception for optional data does not fit something that is on by default. Name GitHub in the privacy policy.
9. **Google Play, Data safety:** the cautious answer is "App activity, App interactions": collected, not shared, encrypted on the way, optional, for Analytics; no advertising ID.
   GitHub sees the internet address, so the privacy policy must say so. If the app is offered to children, read the Families rules first.
10. Both forms are the owner's statement: read the stores' current wording before answering.
