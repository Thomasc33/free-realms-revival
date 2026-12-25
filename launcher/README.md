# Free Realms Expanded launcher

## Hello, Free Realmers!

Welcome back to the Realms! This launcher is the easy way into
[Free Realms Expanded](https://github.com/FadedSociety/free-realms-expanded), the
fan revival of Free Realms. It downloads the game, keeps it up to date, and lets you
play on your own PC or host a realm for your friends.

### Get playing in three steps

1. Grab `osfr-launcher.exe` from the
   [latest release](https://github.com/FadedSociety/free-realms-launcher/releases/latest)
   and run it.
2. On the **Play** tab, press **Download Client**. Already have the Free Realms
   client? Choose the folder with `FreeRealms.exe` instead.
3. Press **PLAY NOW!** Your first login makes your account. Want company? The
   **Host** tab sets up a realm for your friends, and the **Servers** tab lists
   realms you can join.

**Already using v0.3.19 or earlier?** Those versions cannot update themselves. Download
v0.3.20 or newer from the link above once. Close the old launcher after playing and replace
only `osfr-launcher.exe` in the same folder; keep your server, client and settings.
Starting with v0.3.20, the launcher offers newer versions when idle. **Update now**
verifies the signed download, replaces the launcher and restarts it. **Later** keeps this
version for the rest of the session. If the install folder is read-only, use the release
page to update manually.

### Here's where we're at

It's an early preview. Hundreds of quests, the combat jobs, battles, dungeons and
minigames are in, and every update brings more. Some things are still rough, so you
will find bugs. The game's own
[README](https://github.com/FadedSociety/free-realms-expanded#hello-free-realmers)
has the latest news.

### Here's how you can help

- **Tell us what breaks.** Open an issue on
  [Free Realms Expanded](https://github.com/FadedSociety/free-realms-expanded/issues)
  (game problems) or [here](https://github.com/FadedSociety/free-realms-launcher/issues)
  (launcher problems), with what you did and what happened. A screenshot helps a lot.
- **Share what you remember.** Old screenshots, videos and memories of where things
  stood help us put the world back together.

The rest of this page is for people building or hosting the launcher.

## How the launcher works

Standalone Rust launcher. It prepares an existing, writable client copy and
starts its local `FreeRealms.exe`. Choose that copy and an optional locale pair
in Settings. A pinned patch manifest served from this PC can install or repair
files in that copy; one served from anywhere else is refused. It never executes a
batch file or runs Python.

The game runs in a sandbox (`src/sandbox.rs`): a restricted, low-integrity token in
a job that ends with the launcher. If it cannot be set up for someone else's realm,
the launcher asks before playing without it.

The woodland controls and lettering are drawn in `assets/ui/woodland.svg`. The moving scenery behind
them, `assets/ui/flight.mjpg`, was recorded in the game. To build with something else, set
`LAUNCHER_FLIGHT` to its absolute path; `assets/ui/backdrop.png` is an illustrated still. Click the logo on Play to let
the runners out, or click the sky for fireflies.

**Admin** beside **Get started** opens staff tools inside the launcher. Start a local realm,
leave the game open and click **Connect**. Select a character in **Players** to moderate them
or use **Grant items**. Review the name and amount before confirming. **Announce** addresses
everyone online; **History** shows recorded staff actions. The gateway checks your role.
**Spawn** needs a gateway with scenery support: place one temporary, non-interactive event
actor at your character’s feet in the open world. Clear it or let it disappear after two minutes.

To join a friend's realm, open **Settings → Advanced settings → Join a realm** and enter the game
address. Paste the 64-digit server identity the host sends, or press **Ask the
realm for its identity**, then check the short fingerprint against the one the
host sees. Pick an account handle and choose **Create my key**. The launcher
stores the private key and trusted profile in your Windows user profile, adds
the realm to the list, and shows the public key. A realm hosted with **Host for
friends** makes your account on your first PLAY; otherwise send that public key
to the host for enrollment. It is safe to share; never send a private key.
Return to **Play** and use **Change** to select the saved realm.

The trusted server identity is the one you saved: pasted from the host, or
fetched once and checked by its fingerprint. Login refuses any other identity.
Login goes to the realm's AUTH2 broker: by default the game address's IP at port
20043, given as an IP literal (`default_broker` in `src/main.rs`, `broker_ip_allowed` in
`src/auth.rs`; since v0.2.2 public addresses are allowed, wildcard, multicast and link-local are not). The host must enroll the
public key for the supplied account handle. A refused login explains that the
host may still need to add the key. The broker intentionally returns one
generic refusal for unknown, disabled, wrong-key and locked accounts.

The launcher keeps the command-line key tools for operator setup and recovery:

```powershell
& $exe --new-key my-realm
& $exe --print-public-key my-realm
```

`--new-key` writes an owner-only key under the current user's
`APPDATA\FreeRealmsExpanded\profiles\<id>` directory and prints only the
public key. `--print-public-key` exports the public half for an existing local
profile. These commands run before UI startup and return their output directly.
The controller option controls this launcher window. It does not inject game
input or start the existing in-game Python bridge. Window size and controller navigation are saved automatically.

PLAY also runs an asset responder on `127.0.0.1` for as long as the client
runs, so keep the launcher open while you play. Without one the client exits
with code 27 when `manifest.crc` fails (`notes/Research/Client Runtime
Dependencies.md`). Like the native harness, it answers `/manifest.crc` with the
CRC-32 and size of the client's own `Assets_manifest.txt`, so the client keeps
that local manifest, and answers `/<digits>/<name>` with the file of exactly
that name in the client's `indirect-assets/` folder, byte for byte: a `.z` file
must already be the A1B2C3D4 envelope the client inflates. A realm's patch
manifest fills that folder. Every other request, including `..`, separators,
`%` escapes, absolute paths and links (hard links too), gets 404.

## Play locally

The launcher can run its own realm on your PC, so no host is needed. The server files live in a `server/`
folder beside `osfr-launcher.exe`, and the launcher gets and updates them itself from the latest
[GitHub Release of free-realms-expanded](https://github.com/FadedSociety/free-realms-expanded/releases):

- **First use.** Until `server/` is complete the button reads **Play locally (downloads the server first)**.
  Pressing it downloads the latest release into `server/`, checks every file, installs it and stops. Nothing is
  started for you: press **Play locally (no host needed)** afterwards.
- **Each start.** With a server installed, the launcher checks GitHub in the background. If a newer release
  exists the message line says "A server update is available", then shows the download progress, and only the
  files that changed are downloaded. The window stays usable, and the launcher never starts the server or the
  client by itself. Play locally waits while a check or download is running.
- **Offline.** If GitHub cannot be reached, the message line says so and the installed server is used as it is.
- **Repair.** Delete `server/.osfr-release.json` to make the next start re-check every file against the release.

```text
server/
  bin/        osfr-gateway.exe, osfr-login.exe, osfr-account.exe
  content/    gameplay content (data/content from free-realms-expanded)
  state/      character.json and identity.json, your saves (created and kept here)
  keys/       client-login-key.bin   (copied from your FreeRealms.exe on first local play)
  terrain/    optional
  world/      optional
```

When that folder is complete, **Play locally (no host needed)** starts the gateway and login servers with no
console windows, makes this PC's key-pair profile for the local realm the first time (and enrolls its public key
with `osfr-account`), then launches your client against it. The servers stop when the client closes; your saves
stay in `server/state`. Logs are in the local profile's `realm/logs` folder under
`%APPDATA%\FreeRealmsExpanded\profiles`.

### Under 16: your own world only

Players under 16 play their own world on their own computer, with everything in it. Joining other servers, hosting for
others (friends on a VPN too), listing a realm and the shared ID are for players of 16 and over.

- The launcher asks for the month and year of birth at the first try to do one of those things. It never asks at the
  start or for your own world. Somebody whose 16th birthday is in the current month counts as younger until the month is over.
- It saves only the outcome and the day of the answer, in `launcher.json`:
  `"play_with_others":{"allowed":false,"day":"2026-12-23"}`. The month and year of birth are not saved, logged, sent or
  put in a problem report.
- After "own world only" it does not ask again for a year.
- **Wrong answer?** A parent, or an adult who made a mistake, can reset it: close the launcher, open `launcher.json` in a
  text editor, change the word `play_with_others` to `reset`, and save. The launcher asks again at the next try. The file is in
  `%APPDATA%\FreeRealmsExpanded` on Windows, `~/Library/Application Support/FreeRealmsExpanded` on a Mac and
  `~/.config/FreeRealmsExpanded` on Linux.
- **What this cannot do.** It is the launcher's own rule and it believes the answer. A server cannot check it, and a
  changed launcher can skip it.

### Host for friends

Tick **Host for friends (LAN or VPN)** before **Play locally** to run the realm on this PC's LAN address, or
its Tailscale (100.64.0.0/10) address when one is up, on ports 20041 (game, UDP), 20042 (login, UDP) and 20043
(key-pair login, TCP). Windows asks once to let osfr-gateway and osfr-login through its firewall: allow private
networks. While hosting, the launcher shows the address and the server fingerprint, and **Copy join details**
copies both for your friends. The realm is open: a friend's first login makes their player account, at most
three new accounts an hour from one address and 64 in all. To let only certain players in, list their handles,
one per line, in `server/state/whitelist.txt`. Your own account is the realm's admin.

Players can report another player to you (server v0.5.2 or later). The **Host** tab shows how many reports there are;
press the button to read them. They are in `server/reports` on this PC only, in no backup, and go after 90 days.

### Host on the internet (port forwarding or a server host)

Tick **On the internet** under Host for friends and enter your public IP (search "what is my IP"). Then forward
these ports from your router to this PC, or open them at your server host: **UDP 20041 and 20042, and TCP
20043**. The realm listens on every network address, players join at `<your public IP>:20042` with the server
identity from **Copy join details**, and your own game keeps using this PC directly, so it works even when the
router cannot loop back to its own public address. The same account limits, whitelist and key-pair logins apply.
The game's own network traffic is not encrypted (the original client's protocol); logins never send a password.

### No client yet?

**Play → Download Client** installs the game and its completed asset packs into
`%LOCALAPPDATA%\FreeRealmsExpanded\client`. Allow about 3 GB of downloads and 5 GB on disk.
The launcher checks the Cloudflare R2 index against a built-in SHA-256 digest, verifies each
downloaded chunk and checks every file before replacing it. Resume and repair reuse verified
chunks from partial and installed packs. If the index is unreachable on an empty install, the
launcher can use the older community mirrors and assemble the packs locally.
See [publishing a client snapshot](R2.md) for the format and operator commands.

Use **Pause** and **Resume Download** to take a break. When the button changes to **Play Now!**, press it to start. Click either runner to make them jump.

**Settings** keeps window size, interface size, controller navigation and the game folder up front. Open **Advanced settings** at the bottom for manual realm enrollment, language overlays, patch configuration and admin tools. Our releases never carry client files. If PLAY reports that DirectX is missing
(`d3dx9_31.dll`), the link under the message opens Microsoft's DirectX End-User Runtime page.

**Interface size** is for game windows of more than 1080 lines, where the original buttons and text become tiny. *Automatic*
gives them the share of the picture they have at 1080 lines, or Windows' own scaling when that is more, and never makes
them so large that the shop no longer fits. The fixed steps work in any window with room. The text is drawn at the new
size, not enlarged, and the world keeps the full resolution. It changes `FreeRealms.exe`, only when that is the known
original, and keeps the original beside it; *Original* puts it back (`src/interface_size.rs`,
`../tools/client-fixes/interface_scale.c`). If it cannot be changed, the game starts all the same and the launcher says why.

The same change widens the view in windows wider than 16:9: the original keeps the angle from side to side and loses
height, so people lose their heads and legs. The view now keeps the height of 16:9 and shows more at the sides. *Original*
has the original view too. Known limit: camera scenes set their own angle and still lose height on very wide windows.
Character creation was not opened in such a window; from the code it probably does the same.

**Fill the screen**, under Window size, opens the game maximised: all but the taskbar, or the Mac's menu bar and Dock. It is
the first choice of a new install on a screen of more than 1920 x 1080 pixels. A size that was chosen before stays. The
width and height beside it are the window's when the player makes it smaller in the game.

### What the release contains

The project lead decides what a release contains; the launcher installs exactly the files the release manifest
lists and nothing else. A release carries one manifest asset, `server-manifest.json`, and one asset per file:

```json
{
  "version": 1,
  "tag": "v0.1.0",
  "files": [
    { "path": "bin/osfr-gateway.exe", "size": 12345678, "sha256": "<64 hex digits>", "asset": "osfr-gateway.exe" }
  ]
}
```

- `version` is the manifest format, currently `1`. `tag` must equal the release's own tag, so a manifest cannot
  be replayed from another release.
- `path` is relative to `server/`, with `/` separators: portable ASCII names only, no `..`, drive letters, UNC
  or absolute paths, Windows device names, alternate data streams, or leading dots. `state/` is refused
  outright.
- `size` and `sha256` are checked for every download. `asset` is the file's name on the release (letters,
  digits, `.`, `_`, `-`). GitHub allows at most 1000 assets per release.
- Caps: a 4 MiB manifest, 5000 files, 2 GiB per file and 4 GiB in total.

### How an update stays safe

- **HTTPS only.** The launcher talks to `api.github.com` and `github.com` and follows the redirect to GitHub's
  release storage (`objects.githubusercontent.com` or `release-assets.githubusercontent.com`), re-checking every
  hop. Anything else, and plain HTTP, is refused (literal loopback HTTP exists only for the automated tests).
  TLS is Windows' own WinHTTP there; on macOS and Linux it is `rustls` with Mozilla's certificate list.
- **Stage, verify, then swap.** Files are downloaded into `server/.update-stage/` and each is checked for size
  and SHA-256 before anything in `server/` changes. Only when all of them pass are the files swapped in, with
  the replaced ones set aside and put back if any step fails. A crash mid-swap is rolled back on the next
  start. The release marker `server/.osfr-release.json` is written last, so a half-finished update is never
  recorded as installed. Nothing downloaded is run before it is verified.
- **Your data is yours.** `server/state/` is never read or written by an update. Files under `keys/` and any
  `*.key` or `*.pem` file are installed only when missing and never overwritten. Files you add yourself are
  left alone; files an older release shipped and a newer one dropped are removed.
- **Trust.** Both server and launcher manifests require a raw Ed25519 signature made by the
  release key pinned in the launcher. A GitHub login alone cannot authorize executable bytes.

### Publishing a launcher update

On the release machine, set `LLVM_MINGW_ROOT` as for a normal build. Run
`.\build.ps1 -Action package -Signer <path-to-maintainer-sign_manifest.py>`.
Packaging builds the locked release target, takes the tag from `Cargo.toml`, and invokes the
same offline signer used for server releases. It does not upload or change an existing release.
Keep the signer and its private seed outside the repository and the upload directory.

Publish `osfr-launcher.exe`, `launcher-manifest.json`, and `launcher-manifest.json.sig` together
in a draft GitHub launcher release with the exact printed tag. Add player-facing release notes,
then publish it as the latest stable release. Never edit the manifest after signing.

## The world on the phone

**Hidden in release builds until the phone app can be downloaded:** set `PHONE_APP_IS_OUT` in `src/moving.rs` to `true` then. Development
builds and tests have it.

On the Host page, with **Just me** chosen, **Continue on your phone** shows a code for the phone app, and **Earlier
worlds** goes back to a world that was replaced. `src/moving.rs` has the windows, `src/own_world.rs` the order of a
start, and `../savesync` everything else; `../savesync/README.md` says what travels. Rules to keep:

- `World::open` comes before anything that may make an account, or an empty world takes the place of one that is on its
  way in. `Own::prepare` is that order.
- Whoever makes, starts or replaces the own world holds `world.lock` (`bring::starting`): one launcher window at a time.
- After a world has come in, `realm/enrolled` and `realm/admin` are written from the account in it.
- The code is a secret: it is drawn, and copied when the player presses the button, but never logged and never put into a text.
- It needs a server that holds `state.lock` (`FIRST_SERVER`), the first after v0.5.1.

Building the launcher needs the `savesync/` and `playcount/` folders beside `launcher/`.

## macOS, Linux and Windows on ARM

The launcher and the servers are native programs on macOS (Apple Silicon and Intel), Linux (x64 and ARM) and
Windows on ARM. Only the game itself is a Windows program and runs in Wine on macOS and Linux.
**It has run on one Apple Silicon Mac, never on Linux, an Intel Mac or an ARM PC**; see "What was tried" below.

| | Windows | macOS | Linux |
|---|---|---|---|
| Game, server, Wine | `%LOCALAPPDATA%\FreeRealmsExpanded` | `~/Library/Application Support/Free Realms Revival` | `$XDG_DATA_HOME` or `~/.local/share`, then `free-realms-revival` |
| Downloads and hashes | WinHTTP, CNG (`src/patch/windows.rs`) | ureq with rustls, sha2, md-5 (`src/patch/portable.rs`) | the same |
| Key files | private to the account (ACL) | 0600 in 0700 folders, and only if the player owns them | the same |
| Game process | sandbox (`src/sandbox.rs`), job | Wine (`src/wine.rs`, `src/game/unix.rs`), no sandbox | the same |
| Local servers end with the launcher | job; when the game closes, their input closes first and they save (servers since v0.4.0; not yet tried on Windows) | their input closes (`--stop-with-stdin`) | the same |

What differs by system is in `src/platform.rs` and those files.

- **Wine:** the launcher looks for the one chosen in Settings, else `FRR_WINE`, an installed Wine 8 or newer, its own
  copy, and then CrossOver. When none works it offers the download that `packaging/common/pins.sh` pins (a test
  compares the two). It makes the Windows folder in `prefix/` and first proves that 32-bit programs run in it. What
  the game says in Wine goes to `game.log` beside it. The client reaches local servers on 127.0.0.1.
- **One Wine for one Windows folder:** `prefix/made-by-wine` names the Wine that made it, and no other one opens it. The
  packages up to v0.5.1 kept the same files by the same rules, so the launcher can use their folder.
- **What the game sees:** the client's folder, as drive `Y:` if no other drive holds it. A Windows folder that is new has no
  `Z:` drive for the whole disk and no links to the player's Desktop, Documents and so on. It is marked before Wine fills
  it (`prefix/closed-by-package`) and closed again at every start. An older folder without the mark, and a CrossOver
  bottle, stay as they are.
- **Characters from the packages up to v0.5.1:** those apps keep the player's data inside the Windows folder, this launcher in the
  folders above. While it has no characters of its own it offers to copy them, with the login keys and the game
  (`src/bring.rs`). The two are separate after that, and the window says so.
- **Window size:** the game must fit between the Mac's menu bar and Dock, or macOS shrinks its window and the picture is
  squeezed. The launcher makes the size fit at every start and says so in Settings. *Fill the screen* leaves it to the
  game's own maximised window, which fits by itself.
- **Retina screens:** with Mach9 and the larger interface the game draws every pixel of the screen: the launcher turns on
  Wine's Retina mode with a display scale of 200 %, and off again for the game's own program (`src/wine.rs`, `sharpen`).
- **No sandbox:** Wine does not protect the player's files. For another person's realm the launcher shows the same
  warning and asks for the same consent as in Windows when the sandbox fails. It never starts the game unprotected by itself.
- **Apple Silicon:** with macOS 27 or later the launcher asks which Wine to use, as the package does. Mach9 0.8.1, a young
  third-party project that needs no Rosetta 2, comes first; Wine 11.0 with Rosetta 2 is the other choice. Who has a
  folder already keeps its Wine. The answer is kept in `which-wine` once it has worked, and Settings asks again. On
  earlier versions only Wine 11.0 is offered. Scripts and other ARM Wines are refused, for they could damage the folder.
- **Linux on ARM:** there is no Wine to download. Install one that runs Intel programs (Hangover, or Wine through
  FEX or box64) and choose it in Settings.

### Releases for each kind of computer

A launcher installs only programs for its own system and processor. Windows x64 keeps `launcher-manifest.json` and
`server-manifest.json`, unchanged, because the launchers already out refuse any other form. Every other kind has
`launcher-manifest-KIND.json` and `server-manifest-KIND.json`, where KIND is `windows-arm64`, `macos-arm64`, `macos-x64`,
`linux-x64` or `linux-arm64`. They are signed in the same way and state `"platform": "KIND"` inside. The launcher refuses
one that states another kind. When a release has none, it says so and changes nothing.
`packaging/sign_release.py` writes them from the attested files of the draft.

### Building there

`cargo build --release --locked` in this folder, with Rust and a C compiler. Linux also needs `pkg-config` and
`libudev-dev` (controllers). For Windows on ARM: target `aarch64-pc-windows-gnullvm`, llvm-mingw's
`aarch64-w64-mingw32-clang` as the linker and `-C target-feature=+crt-static`.

To test the macOS and Linux download code on Windows, build with `RUSTFLAGS="--cfg osfr_portable"`.
`--test-wine --screenshot <unused.png>` shows the Wine window and settings as on a Mac; it downloads and starts nothing.

### What was tried (2026-12-23)

On one Mac: M4 Pro, macOS 27.3, a 1920 x 1080 display. The game ran on Mach9 0.8.1, with a home folder
of its own and a macOS sandbox profile around everything.

| Check | Result |
|---|---|
| macOS on Apple Silicon: `cargo build --locked` | Builds, links and runs |
| macOS on Apple Silicon: `--lib`, `--bins` and `tests/{auth,patch,release,ui}.rs` | Passed: 298 (`broker_endpoints.rs` too). The tests that need a player's client, a network or Windows are skipped or not built |
| Launcher pages at 640 x 480 to 1280 x 800 (captures) | Looked at; the Wine texts were shortened to fit |
| PLAY with no Wine, then "Download Wine" (Mach9, 115 MB) | Offered, downloaded, checked and unpacked by the launcher |
| "Use Mach9" in the question about the two ways, with no Windows folder | Asked before anything ran. The new folder is marked and closed, `Templates` too; the answer was remembered |
| Leaving in the middle of a walk | The servers saved and ended in 0.13 s. The last steps, not on disk at that moment, were there at the next start |
| Characters from the packages | Offered, copied with the game in about a second, same character at the same place. The package's folder was a stand-in, filled with this launcher's own realm: not one that the Windows launcher made |
| Key files in a folder with an inherited access list | The list is taken off new and existing files |
| Local realm with ARM servers, started by PLAY | Starts; stops when the game closes. After `kill -9` of the launcher both servers saved and were gone within a second; the game window stays open until the player closes it |
| The game on Mach9 | New character, walked in the world, left by Exit Game, came back to the same character. Three short runs, the longest about two minutes. No fights, minigames, full screen or long sessions; the sound was not listened to |
| Window size | 1600 x 992 opened as 1600 x 959, squeezed. With the limit the picture and the window are both 1600 x 959 |
| Server update check on macOS | The release has no Mac server; the launcher says so and keeps the installed one |
| Intel Mac, Linux x64 | `cargo check` passes; for Linux with stand-ins for the C headers and libudev. Not linked, not run |
| Linux on ARM | `cargo check --tests` passed on 2026-12-23, before the changes made on the Mac. Not linked, not run |
| Windows x64: the whole test suite | Passed on a Windows PC before the changes made on the Mac. **Not repeated since**: with those only `cargo check --tests` ran, from the Mac, and passed |
| `aarch64-pc-windows-gnullvm` | Built and linked with its icon, before those changes. Not run |
| The pinned Wine downloads | All three match their SHA-256 |
| The usual Wine 11.0 with Rosetta 2, CrossOver, a Mac without Rosetta 2, joining another person's realm from a Mac, the client download on a Mac | Not tried |
| The sandbox on Windows on ARM, with the emulated x86 game | Not tried |

### Known gaps

- The workflow jobs that build launchers for these systems (`native-launchers.yml`) have not run yet.
- An update replaces the launcher's own file, so do not start one that lies inside a Mac `.app` or in a folder you may not write
  to. The packages start a copy in the player's folder (`packaging/common/start.sh`).
- A game or a player key inside the Windows folder of the older Wine packages is not found by itself. Choose the game folder in Settings.
- The launcher does not add DirectX files to Wine. The game brings its own `d3dx9_31.dll`.

## Building

On Windows, with Rust (rustup) and an unpacked [llvm-mingw](https://github.com/mstorsjo/llvm-mingw) UCRT
toolchain:

```powershell
rustup target add x86_64-pc-windows-gnullvm
$env:LLVM_MINGW_ROOT = 'C:\tools\llvm-mingw-ucrt-x86_64'
./build.ps1 build
./build.ps1 test
& ./target/x86_64-pc-windows-gnullvm/debug/osfr-launcher.exe
```

`build.ps1` runs `cargo` (from `CARGO_HOME` when set, else from PATH) with `--locked` for the
`x86_64-pc-windows-gnullvm` target, linking with llvm-mingw's clang. Pass `-LlvmMingw <folder>` instead of
`LLVM_MINGW_ROOT` if you prefer. Output goes to `target/` unless `CARGO_TARGET_DIR` is set. Add `-Release` for
a release build. The real-broker test in `tests/auth.rs` runs only when `OSFR_SERVER_BIN` names a folder holding
the server's `osfr-login.exe`; otherwise it is skipped.

The target receives Rust's `+crt-static`: the failing old artifact had empty
rustflags and imported the missing `libunwind.dll`. Never add llvm-mingw's bin
folder to PATH: host build scripts then select an incompatible compiler.
Start the executable from PowerShell or cmd; Git Bash's loader is unsuitable
for this UCRT build. The launcher keeps its OpenGL renderer.

Controller: left stick/D-pad moves focus, A selects, B returns, LB advances,
Start toggles Settings. Tab/Shift+Tab, Space/Enter, Escape and mouse also work.
The original `scripts/launcher/gamepad.json` is compiled in, not duplicated.

Capture the running launcher without any game launch (output folder must exist;
Play is disabled for the entire capture run, including controller activation):

```powershell
$reports = Join-Path $lab 'reports/rust-launcher-20261015'
New-Item -ItemType Directory -Force $reports | Out-Null
New-Item -ItemType Directory -Force (Join-Path $lab 'build/w86b') | Out-Null
$env:OSFR_LAUNCHER_LOG = Join-Path $lab 'build/w86b/home-review.log'
& $exe --screenshot (Join-Path $reports 'launcher.png')
$env:OSFR_LAUNCHER_LOG = Join-Path $lab 'build/w86b/settings-review.log'
& $exe --settings-page --screenshot (Join-Path $reports 'settings.png')
Remove-Item Env:OSFR_LAUNCHER_LOG
```

The screenshot comes from the native window's egui renderer and the app then
closes. `--settings-page` can also open Settings without capture mode. Existing
output files are refused. Capture failure, timeout, invalid arguments and
`run_native` errors return a nonzero exit code.

W86c adds `--window-size WIDTHxHEIGHT` for bounded layout review, using logical
egui points (640–3840 by 480–2160); default remains 940 x 790. At this PC's 150%
display scaling, `--window-size 853x533` captures 1280 x 800 physical pixels;
`--window-size 1280x800` captures 1920 x 1200. Short windows use a smaller banner
and tighter spacing. The standard single-realm Home and Settings fit at
1280 x 800 physical pixels without scrolling; longer realm lists may scroll. Captures remain
unable to prepare or launch the game at any size.

The skin bundles Lilita One for titles and captions, keeps Ubuntu body text and
readable address fonts, and uses egui's real controls for keyboard/controller
focus, Space/Enter activation and accessibility. Font and art provenance are in
DEPENDENCIES.md. W86c's final screenshots and before/after audit are under
`lab/reports/rust-launcher-20261016/`; `notes/Design/Rust Launcher.md` records the
13-test result and focus-ring canary. Physical controller actions remain open.

`OSFR_LAUNCHER_LOG` enables an exclusive, bounded 1 MiB file of startup/rendering
diagnostics and panic/error output. Its parent must exist and the file must be
unused. It does not log launch arguments, tokens or form contents. Omit the
variable for normal operation.

**W86b evidence (2026-10-16):** offline build and 12 tests pass. Home and
Settings each saved a 1410 x 1185 PNG through their own running-window capture.
Physical controller navigation, actual client launch, release packaging and
second-PC acceptance remain unverified. See `notes/Design/Rust Launcher.md` for
root-cause logs, provenance, security review and the remaining full-launcher gates.

## Evidence (2026-10-22)

Native runs are under `lab/runs/`. Every client run cited here used the
`run-local-baseline.py` harness, not this launcher.

| What | State | Evidence |
|---|---|---|
| Launcher window, Settings and join screen draw | Proven (window captures) | `lab/reports/rust-launcher-20261016/`, `lab/reports/rust-launcher-w131/` |
| Key creation and AUTH2 broker login against a real `osfr-login` | Proven by tests only | `tests/auth.rs` `real_broker_enrol_generated_key_and_receive_token`; pin canary `wrong_pin_sends_no_proof_canary` |
| Pinned patch download, resume and repair | Proven by loopback tests only; no real patch host | `tests/patch.rs`; `lab/reports/rust-launcher-w121/README.md` |
| Launcher starts `FreeRealms.exe` | Pending (lead native run, L024) | — |
| The client needs a `manifest.crc` asset server | Proven natively (harness) | `client-baseline-20261008T015537Z` exited with code 27 after four failed `manifest.crc` requests; `client-baseline-20261021T193008Z` got 7 of 339 asset requests answered 200 (`manifest.crc`, fence, lamp and sconce models). Since T442 the launcher's loopback responder serves `manifest.crc` and indirect assets: `IndirectServerAddress` points at it (`assets::Responder`, `src/lib.rs`; `src/tests.rs:121-122`), and only the client's other URLs still go to `127.0.0.1:9` (`offline_urls`). Not yet run natively (L024) |
| Dev-mode login, Character Select, world entry | Proven natively (harness) | `client-baseline-20261020T173403Z`, `client-baseline-20261020T204059Z` |
| Account-store login: legacy save migrated into the store, then world entry | Proven natively (harness) | `client-baseline-20261014T023623Z` (`notes/Reviews/Native Login Accounts 023623.md`) |
| Role-checked `realm` commands without `--dev-tools` on an account-store gateway (admin `realm god` ran, player refused) | Proven natively (harness, dev-mode login) | `client-baseline-20261021T193008Z` |
| Gateway HMAC handoff | Proven natively (harness, dev-mode login) | L023 removed the public fixed ticket on account-store servers: login gives every account, 1/1 included, an HMAC binding ticket (`prototype/osfr-tools/src/login.rs:457-459`), and the gateway refuses any other ticket and logs `auth_failure` (`prototype/osfr-tools/src/bin/osfr-gateway.rs:1133-1139`). In `client-baseline-20261022T005637Z` the real client (1/1) entered on it through an account-store gateway. Tickets are still reusable and never expire (Security Model S02/L3) |
| Key-pair login of the real client (broker token redeemed by the client) | Not run | The harness runs login in loopback dev mode; key-pair native verification belongs with this launcher (`lab/autopilot/native-notes/2026-10-20.md`, harness repairs) |
| Character creation on a fresh key-pair account | Not run | `notes/Reviews/Native Login Accounts 023623.md` (Open) |
| VPN broker | Proven with `osfr-bot` only | L053 ran gateway, login and broker on the host's Tailscale address and passed the bot from the host and from Windows Sandbox (through the host's NAT, not Tailscale) (`lab/autopilot/native-notes/2026-10-22.md`, `lab/runs/lan-test-20261022T041757Z`). A second PC and the real client are still not run |
| Physical controller, release package, fresh second PC | Not run | — |

## W98 skin evidence (2026-10-16)

W98 replaces the earlier geometry-only button and panel surfaces with bundled
imagegen sprites. The nine-slice renderer holds corners fixed, tiles the bumpy
edge strips, and stretches only the plain panel centre. The capture-only options
`--test-focus-play` and `--test-vine-growth-ms 0..1500` exist to produce review
images; screenshot mode disables Play and closes after capture. Build and test
results, including any host-specific test limitations, are recorded in
`lab/reports/rust-launcher-w98/README.md`.

## W112 art and login evidence (2026-10-16)

W112 moves vine growth to the banner's right edge and checks every revealed
pixel against protected text and starburst rectangles. It gives the list row,
text field and status plank smooth bevels, aligns repeating button/panel edges
to complete bead periods, and draws a cover-fitted backdrop over the full
viewport. PLAY uses the selected realm's stored profile when its profile ID is
set and passes the resulting session token through the existing launch path.
The W112 report contains before/after captures, per-gate test output, art
provenance and remaining limitations.

## W121 pinned patching (2026-10-16)

Settings applies to the selected realm. Set the existing client folder, the
full HTTPS manifest URL, its trusted SHA-256 pin, and optionally a mirror
manifest URL. Obtain the pin independently from the realm operator. Never use
a hash supplied by the same untrusted download as the trust anchor. Pins,
Advanced patch URLs and realm choices apply to the current session.
There is no default download host or bundled community-client distribution.

Normal patch checks start automatically once the folder, URL and pin are set.
**Verify and repair** repeats the same check and rehashes existing files;
same-size tampering is detected. PLAY stays disabled for configured patches
until that exact folder/realm/URL/pin selection verifies successfully. With no
patch URL, the existing local-client workflow remains available. File count,
bytes and current file appear on both pages. Cancel preserves resumable data;
closing the launcher signals cancellation too.

The version-1 JSON manifest has this shape (the example digest is SHA-256 of
an empty file):

```json
{"version":1,"files":[{"path":"data/example.bin","size":0,"sha256":"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"}]}
```

File URLs are relative to the manifest's directory. A mirror serves the exact
same manifest and relative file tree. Serve Content-Length on every response;
resumed responses must have an exact `206 Content-Range`, or return the whole
file with `200` to restart. Redirects, content compression, URL credentials,
queries and fragments are rejected. HTTPS uses Windows certificate validation
and TLS 1.2; plain HTTP is accepted only for literal loopback test servers.
No cookies, system credentials or login tokens enter patch requests.

Downloads go to `<file>.osfr-part` alongside their destination. A valid complete
partial can be installed without another download. Interrupted partials resume
with Range; a bad final hash discards their contents and retries from zero.
Three attempts use 100/200/400 ms backoff and try the optional mirror. Only a
size/hash-verified, synced partial replaces the installed file, using a
same-directory atomic rename. Existing files survive failed verification.

Manifest limits (R): 4 MiB, 50,000 files, 16 GiB per file, 128 GiB total.
Paths use portable ASCII components, at most 220 bytes, with `/` separators;
traversal, Windows device names/ADS, duplicate case aliases, overlapping paths,
launcher-state names, junctions, symlinks and hard-linked targets/partials are
rejected. Use a private, user-owned client folder: hostile simultaneous local
filesystem mutation is outside the existing launcher's isolation boundary.
Do not run two patchers on the same copy. Atomicity is per file, not across
the whole manifest; a failed update must finish before PLAY unlocks.

Cancellation is checked between hash/I/O blocks and every 20 ms in backoff.
Synchronous WinHTTP calls have 3-second stage timeouts; cancellation waits for
an in-flight call to return. Manifest and file body attempts also have 30-second
and 120-second deadlines. A very large/slow file may require another resume.

W121 uses std, existing serde, Windows WinHTTP and Windows CNG SHA-256. No Cargo
dependency or lockfile change; `getrandom` stays at 0.2.17. It also centres field
text, increases panel inner padding, fits both standard compact pages, and
replaces raw profile IDs with the saved-profile dropdown and Local login.

`--test-download --screenshot <unused.png>` previews the client download without network or disk installation.
`--test-patch-progress --screenshot <unused.png>` renders synthetic progress for
visual review only. It cannot download, prepare or launch anything and is
rejected without screenshot mode. Actual HTTP transfer/resume and the UI's
worker/PLAY route are separately tested. Full output, canary, threat model,
security self-review and before/final captures are in
`lab/reports/rust-launcher-w121/README.md`. Native game launch, public HTTPS host,
fresh-PC acceptance and normal-token stored-profile tests remain lead gates.

W131 adds the key-pair setup flow to Settings. `--test-join-flow --screenshot
<unused.png>` captures a synthetic example at any supported `--window-size`; it
does not create a key, save a profile, or contact a server. The default window
is 940 x 790 logical points. At 150% display scale, use `--window-size 853x533`
for a 1280 x 800 physical capture.

## Client overlay for the character creator (L024, private realms only)

A stock client's creator offers looks whose textures are missing or unproven
(skin tones 7/8 and four extra faces), has no starting sets, and its dressing-room
scene lacks nine terrain chunks. `scripts/bundle/client_overlay.py` lists the 22
community files that fix this, each with its SHA-256 pin and the path the
client opens; the native harness installs from that same list. `make_bundle.py`
builds it into the playtest bundle's `client-overlay/` folder, a W121 patch
folder; the host serves only that folder at the patch URL. On its own:

```powershell
python -I scripts/bundle/client_overlay.py --out <new folder>
```

Both refuse unless every cached source matches its pin (no overlay folder, and
no bundle), then print the manifest pin to give friends with the patch URL. The
bundle also puts the two pinned customization tables in its `login-resources/`,
so `osfr-login` refuses the looks they hide (its `listening` line shows
`"creator_allow_list":true`).
`client_overlay_lands_byte_identical` in `tests/patch.rs` (ignored; needs the lab
cache) installs it through W121.

**Provenance.** All 22 files were downloaded on 2026-10-08 from
`https://opensourcefreerealms.com/client/<overlay path>`. Each is listed in that
site's public `clientmanifest.xml` (SHA-256
`9555ac7c5361d1734334df99f03f0f2149b35ee579098ffb709c0ec91fd78b42`), which the
community [Launcher](https://github.com/Open-Source-Free-Realms/Launcher)
(`e6a2674`) installs from; length and XXHash64 match that manifest. Per-file URL,
size and hashes: `lab/references/asset-cache/cache-index.json` and
`creator-public-tables.json`.

| Overlay path | What it is |
| --- | --- |
| `Resources/CharacterCreate/CharacterCreateItemStartingSets.txt` | Community-populated table, 4 rows. The stock file has none, so creation fails (`startingSetId=-1`). |
| `Resources/CharacterCreateCustomizationSkinTone.txt` | The original table minus the 8 rows that select skin 7/8. |
| `Resources/CharacterCreateCustomizationFaceType.txt` | The original table minus 4 extra face rows. |
| `custom/sg_dressing_room.gzne`, `custom/sg_dressing_room_{0,4,8}_{0,4,8}.gcnk` and `.gck2` (19 files) | Community-made creator scene. Not original assets: they do not match the original manifest rows. |

**Overlay licence: not established.** The launcher's licence does not cover these
files. The table formats are the game's; the starting sets and scene come from
the community download. Public availability and matching checksums do not
establish permission to mirror, bundle or redistribute them. The full client
download separately includes `custom/characterCreateType.gfx` and
`custom/characterSelectV2.gfx`; those movies are not part of the 22-file overlay.

**Local play (2026-10-28).** The launcher does not ship these files either: before it starts the
local realm it downloads any of the 22 the player's client copy lacks from the project bucket's copy of
the client download, or else from that same public community host (`CREATOR_OVERLAY` in `src/local.rs`),
and writes each only after its SHA-256
matches the pin, exactly as a community-launcher install would.

**Client paths** (FreeRealms.exe). StartingSets: `./Resources/CharacterCreate/`
(0x017e802c, set by 0x0071efb0) + the file name (0x017e8dc8, read by 0x00723e90).
Customization tables: `Resources/` (0x017ed7d8, passed by 0x008ec05d to
0x00982f10) + `CharacterCreateCustomization` + the category suffix (0x0097f570) +
`.txt`; not `CharacterCreate/`, where the harness used to copy them. `custom/` is
an ordinary folder the client's loose-file index scans (notes/Research/Native
Character Selection Labels.md).

## Names in character select

The stock character select movie (`characterSelectV2.gfx`, Assets_006.pack entry
6072) titles each row with the character's id, so players see "1" and "0" instead
of their name and "Add a Character". Before each launch the launcher reads that
movie from the player's own client, checks its SHA-256, changes the one title
operand from `_id` to `_name` and writes the result to `custom/characterSelectV2.gfx`
(`src/character_select.rs`). No client file is shipped; an existing file there, or
a different client's movie, is left alone.

## Welcome artwork and legacy overlays

Download and Repair skip the community title icon and What's New graphic.
On Play the launcher uses our castle-and-balloon artwork (`assets/ui/welcome.png`)
for the What's New panel and keeps the Shop button. Only known community copies
are replaced or retired; the launch backup holds `welcome.previous` and
`title.previous`. Other custom artwork is left alone.

Use **Admin** to manage a local realm. The launcher no longer ships the optional
Flash panel or the GM and Redeem Code hub buttons. If an earlier launcher installed
them, close the game and choose **Remove legacy GM overlay** in advanced settings.
**Add admin wheel labels** only adds missing text for the separate player menu.

## Fixes to the game's own files

Before each launch, for every realm, the launcher fixes the player's own `UI/ScriptsBase.bin`,
`LoadingScreen.xml` and one line of `locale/en_us_data.dat` (`src/client_fixes.rs`): **Add Station Cash** gives free Station Cash
instead of opening the credit card pages, the shop's sort menu gets its options, and early chat
messages keep their text, and no loading screen sells membership or Station Cash cards.
The shop's prices are gold instead of a red that reads as "can't afford": a copy of the player's own
`marketplace.gfx` with two colours changed goes into `custom/`, and undoing it deletes that copy. It changes only the exact files it knows, by SHA-256; anything else is
left alone with a line in the log. The originals stay beside them as `ScriptsBase.bin.original`,
`LoadingScreen.xml.original` and `en_us_data.dat.shop-line`. **Repair downloaded client** and **Verify and repair** put the originals back before they
check, and the next launch fixes them again. To play on the unchanged files, tick **Use the original game files** in advanced
settings. The added script's source and a Python version of the same edits, for checking, are in
`../tools/client-fixes/`.

## Text the stock locale lacks

Some server text has no row in the stock locale; the opening's reconstructed
objective labels showed as `<STRING 0 NOT FOUND>` in the journal. The server
release lists those rows (hash, tag, text) in `content/locale-additions.json`.
Before each launch the launcher adds any missing row to the player's own
`locale/en_us_data.dat` and `.dir` (`src/client_text.rs`), keeping both in hash
order with the `.dir` header's `Count` and `MD5Checksum` updated: byte for byte
what the community locale tool (FreeRealmsLocaleTools, MIT) writes. Existing rows
are never changed.

## Licence

The project's launcher code is licensed under the [GNU AGPL v3 or later](LICENSE)
since 2026-10-29 (previously MIT OR Apache-2.0). See [dependencies and artwork](DEPENDENCIES.md)
and [historical overlay credits](assets/gm/CREDITS.md) for separate terms.
For release builds, use the [source tag](https://github.com/FadedSociety/free-realms-launcher/tags)
matching the launcher version. Distributors of modified binaries must provide
the corresponding source for their own builds under the applicable terms.
