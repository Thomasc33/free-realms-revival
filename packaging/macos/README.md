# Free Realms Revival on macOS

Unofficial fan project, not connected with or endorsed by the game's former publishers.

`FreeRealmsRevival.dmg` holds one app for Apple Silicon and Intel. It starts the native launcher, which runs the
servers for solo play as Mac programs too. Only the game is a Windows program, and it runs in Wine. How to install the app and
what macOS says about it is in [READ-ME-FIRST.txt](READ-ME-FIRST.txt), which is also on the disk image.

**The game was played for a short time on one Mac, with [Mach9](#mach9-without-rosetta-2).** On other Macs it may run badly or not at all.

Seen on 2026-12-23 on that Mac (M4 Pro, macOS 27.3, a 1920 x 1080 display), with throwaway home folders:

- The app from the disk image, opened in Finder in a folder that may not be written to: it offered to copy the characters of the older
  app, whose data the v0.5.1 Windows launcher had made. Copy, then PLAY: the same character, in the world, with the older app's Mach9.
  Exit Game: the servers saved and ended. The app's signature was still good and the older app's files were unchanged.
- The launcher's Intel half draws its page there through Rosetta 2.
- Not tried: a downloaded copy with "Open Anyway", the game with Wine 11.0, a Mac without Rosetta 2, a real Intel Mac, combat, minigames,
  full screen, long sessions. Nobody listened to the sound.

On GitHub's virtual Macs Wine 11.0 made its Windows folder on Apple Silicon. On Intel it hung (in `win32u`, waiting for a lock) before any of
our programs ran. We do not know if real Intel Macs do the same.

## Coming from an older version

Versions up to 0.5.1 ran the Windows launcher in Wine. Put the new app in place of the old one. The first time it offers to copy your
characters, login keys and the downloaded game. Quit the old app first. Nothing in the old folder is deleted. After that the
two are separate. An old app that you keep still works, but it does not turn into the new one by itself: download the new one once.

## Updates

The launcher updates itself, and only with files signed by our release key. The app holds the launcher as data, and its start script runs a copy
in `launcher` in your own folder (below). That copy is what an update replaces, in one step, with the one before put back if something fails. So an
update cannot break the app's signature, and it works when the app is in a folder that you may not write to. A newer app replaces an older
copy; a copy that updated itself further stays.

If the launcher does not start any more, quit it and delete the folder `launcher` (below). That is safe: the next start puts a fresh copy
there, and your game and characters are elsewhere.

## Which Wine (checked December 2026)

On **Apple Silicon with macOS 27 or later** the launcher asks once, and offers [Mach9](#mach9-without-rosetta-2) first and Wine 11.0 with
Rosetta 2 second. Who has a Windows folder already keeps its Wine. On every other Mac the launcher uses a
Wine from this table:

| Wine | State | Here |
|---|---|---|
| Homebrew `wine-stable`, `wine@staging`, `wine@devel` | **Disabled since 2026-09-01**: they do not pass Gatekeeper. Copies installed before still work | used if found |
| [Gcenx/macOS_Wine_builds](https://github.com/Gcenx/macOS_Wine_builds) | Maintained; these are the builds Homebrew installed. Run 32-bit programs. Intel programs, so Apple Silicon needs Rosetta 2 | the launcher offers the stable 11.0 build, pinned by SHA-256 |
| MacPorts | Wine at `/opt/local/bin/wine` | used if found; on Apple Silicon only if it is an Intel program itself, not a script |
| [CrossOver](https://www.codeweavers.com/crossover) | Maintained, paid, with a trial; signed by its maker. The best supported way | by hand, see below |
| Whisky | Unmaintained since April 2025, removed from Homebrew | do not use |
| [Sikarugir](https://github.com/Sikarugir-App/Sikarugir) | Maintained successor of Wineskin, macOS 14.6 or later. Makes its own app around a Windows program | by hand |

**CrossOver:** choose it in the launcher's Settings. The launcher makes a bottle of its own.

**Rosetta 2:** Apple [says](https://support.apple.com/en-us/102527) that from macOS 28 it "will be available only for
certain older, unmaintained games that rely on Intel-based frameworks". A Windows game in Wine is hardly that (R), so
expect the Intel builds of Wine to stop working there.

## Mach9, without Rosetta 2

[Mach9](https://github.com/athei/mach9) 0.8.1 is a Wine for Apple Silicon and macOS 27: a young third-party project, tested with this game on
one Mac. The launcher downloads it (115 MB, pinned by SHA-256) only after you agree. It has a Windows folder of its own, and neither Wine ever
opens the other's. To change your mind, open the launcher's Settings.

What there is (December 2026), for a 32-bit Direct3D 9 game:

| Wine for ARM | Emulator | Direct3D 9 | macOS | State and licence |
|---|---|---|---|---|
| [Mach9](https://github.com/athei/mach9) | FEX, 32 and 64-bit | [mtld3d](https://github.com/athei/mtld3d): Direct3D 9 on Metal, made for this | 27 | Since July 2026, new versions every week, one main author. Signed and notarised, says its author. Zlib; Wine and DXMT in it LGPL, sources listed. Its [list](https://github.com/athei/mtld3d/blob/main/docs/GAMES.md) of playable games has many 32-bit ones of our game's age. **What the launcher offers** |
| CrossOver Preview | FEX | not checked; mtld3d can be added, says mtld3d | 26.5 | Since [July 2026](https://www.codeweavers.com/blog/mjohnson/2026/7/31/crossover-preview-the-right-to-bear-arm64-on-mac), not in a normal release yet. Paid; we may not ship it |
| [wine-macos-arm64](https://github.com/iagodpassos/wine-macos-arm64) | FEX | Wine's own, on OpenGL only | 27 | Days old, one author, "games are not a goal". LGPL |
| Wine 11.23 and later | [none included](https://www.heise.de/en/news/Wine-for-Mac-adds-native-ARM64-support-on-macOS-11545090.html) | Wine's own | 27 | Wine 12.0 is due in January 2027. LGPL |

[DXMT](https://github.com/3Shain/dxmt) does not help: it does Direct3D 10 and 11, not 9. Building such a Wine ourselves needs an
Apple developer account, because macOS runs PC code in it only with the entitlement
`com.apple.developer.cross-architecture-support`.

**Plan:** look again when Wine 12 is out, and before macOS 28 comes.

## Hosting a server

`free-realms-server-macos-universal.zip` holds Mac programs for Apple Silicon and Intel: no Wine, no Rosetta 2. Built on a real Mac (M4 Pro, macOS 27.3) on
2026-12-23, where both halves passed the server's own check. No player has joined it there.
See [server/READ-ME-FIRST.txt](server/READ-ME-FIRST.txt).

## Where things are

| In `~/Library/Application Support` | What |
|---|---|
| `Free Realms Revival/client` | the game |
| `Free Realms Revival/server` | the servers for solo play and, in `server/state`, **your characters** |
| `FreeRealmsExpanded` | **your login keys** and settings |
| `Free Realms Revival/launcher` | the launcher that runs; `start.log` beside it says when it was replaced |
| `Free Realms Revival/wine`, `prefix` | Wine and its Windows folder. With Mach9 both are in `Free Realms Revival arm64` |

To uninstall, drag the app to the Trash. To delete the game and your characters too, delete these folders. An older app's characters are inside
`prefix`: keep it until you have copied them.

**Your own files:** a new Windows folder has no `Z:` drive and no links to your Documents, Desktop, Downloads and so on. One made by an early version
keeps them, because you may have files behind them. **Wine is not a sandbox:** a harmful program in it can reach your files, like any program you start. For
somebody else's realm the launcher asks you first: only go on if you trust that host.

## Building

On a Mac: build `launcher/` for `aarch64-apple-darwin` and `x86_64-apple-darwin`, then
`packaging/macos/build.sh ARM64-LAUNCHER X86_64-LAUNCHER 0.5.1 dist`. For the server: `packaging/macos/build-server.sh 0.5.1 dist`. The app gets an ad-hoc
signature. It names nobody, but without it macOS calls a downloaded app "damaged". It cannot be notarised without an Apple developer account.
