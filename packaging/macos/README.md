# Free Realms Revival on macOS

Unofficial fan project, not connected with or endorsed by the game's former publishers.

**The game was played for a short time on one Mac, with [Mach9](#mach9-without-rosetta-2). With Wine 11.0 only the launcher window was
seen.** On other Macs the game may run badly or not at all.

Seen with Mach9 0.8.1 and the unmodified v0.5.1 launcher, on 2026-12-23, on one Mac with an M4 Pro and macOS 27.3:

- Solo play: made a character and walked in the world at 59 FPS on a 60 Hz display, with no visible graphics faults. The processes were
  arm64 and used about 2.3 GB of memory.
- Rosetta 2 was installed but unused, so a Mac without it is untested.
- There were two short runs: no combat, no minigames, no fullscreen, no long session. Nobody listened to the sound. The launcher's
  5 GB game download was not exercised.
- That run did not use this app: it started Mach9 by hand, with the home folder redirected. This app was then run on the same Mac up to
  the finished setup (`--setup-only`): it made a closed Windows folder and copied a game folder. The launcher and the game have not been
  started through it yet.

Seen on GitHub's virtual Macs in December 2026, with the Wine 11.0 this app downloads:

| Mac | Seen |
|---|---|
| Apple Silicon, macOS 15 and macOS 26 | The app from the disk image sets up Wine, and the launcher window opens and draws its first page |
| Intel, macOS 15 and macOS 26 | It does not start. Wine 11.0 itself hangs while it makes its Windows folder: its desktop process waits for ever for a lock (in `win32u`), before any of our programs run. We do not know if real Intel Macs do the same |
| Any real Mac | Wine 11.0 was not tried by us. A virtual Mac has no graphics chip, so the test lets Wine draw in software. A real Mac uses its own graphics |

The window needs a small change in the launcher's window library (`launcher/vendor/glutin`): Wine on macOS
refuses the OpenGL 3.3 it asks for, so there it takes plain OpenGL 2.1. Older launchers do not open here.

`FreeRealmsRevival.dmg` holds an app that starts the same Windows launcher as on a PC, in Wine, in a
folder of its own. How to install it and what Gatekeeper says is in
[READ-ME-FIRST.txt](READ-ME-FIRST.txt), which is also on the disk image.

## Which Wine (checked December 2026)

On **Apple Silicon with macOS 27 or later** the app asks once, and offers [Mach9](#mach9-without-rosetta-2) first and Wine 11.0 with
Rosetta 2 second. If you already have a game folder, "Keep as it is" comes first. On every other Mac nothing is asked, and the app uses a
Wine from this table:

| Wine | State | Here |
|---|---|---|
| Homebrew `wine-stable`, `wine@staging`, `wine@devel` | **Disabled since 2026-09-01**: they do not pass Gatekeeper. Copies installed before still work | used if found |
| [Gcenx/macOS_Wine_builds](https://github.com/Gcenx/macOS_Wine_builds) | Maintained; these are the builds Homebrew installed. Run 32-bit programs. Intel programs, so Apple Silicon needs Rosetta 2 | the app offers the stable 11.0 build, pinned by SHA-256 |
| MacPorts | Wine at `/opt/local/bin/wine` | used if found; on Apple Silicon only if it is an Intel program itself, not a script |
| [CrossOver](https://www.codeweavers.com/crossover) | Maintained, paid, with a trial; signed by its maker. The best supported way | by hand, see below |
| Whisky | Unmaintained since April 2025, removed from Homebrew | do not use |
| [Sikarugir](https://github.com/Sikarugir-App/Sikarugir) | Maintained successor of Wineskin, macOS 14.6 or later. Makes its own app around a Windows program | by hand |

**CrossOver or Sikarugir:** make a 64-bit Windows 10 bottle or wrapper, and install
`Free Realms Revival.app/Contents/Resources/osfr-launcher.exe` in it (right-click the app, Show Package
Contents). Copy the file out first: the launcher updates itself and must not do that inside the app.

**Rosetta 2:** Apple [says](https://support.apple.com/en-us/102527) that from macOS 28 it "will be available only for
certain older, unmaintained games that rely on Intel-based frameworks". A Windows game in Wine is hardly that (R), so
expect the Intel builds of Wine to stop working there.

## Mach9, without Rosetta 2

[Mach9](https://github.com/athei/mach9) 0.8.1 is a Wine for Apple Silicon and macOS 27: a young third-party project, tested with this game on
one Mac. The app downloads it (115 MB, pinned by SHA-256) only after you agree.

- **A folder of its own:** `~/Library/Application Support/Free Realms Revival arm64`. Neither Wine ever opens the other's Windows folder, and
  your older folder is not changed, moved or deleted.
- **Your characters:** if the other folder has some, the app offers to copy them, with your settings, login keys and the downloaded game.
  From then on the two folders are separate. It offers this only until you have started the game in the new folder, and it refuses
  if the game's data has a link that leads out of it, because both folders would then share those files. The copy shares its
  disk space with the original where the disk can do that (APFS).
- **Changing your mind:** quit the game, and run this in Terminal. The app remembers the answer (`which-wine`) once the setup has worked.

```sh
"/Applications/Free Realms Revival.app/Contents/MacOS/free-realms-revival" --choose-wine
```

What there is (December 2026), for a 32-bit Direct3D 9 game:

| Wine for ARM | Emulator | Direct3D 9 | macOS | State and licence |
|---|---|---|---|---|
| [Mach9](https://github.com/athei/mach9) | FEX, 32 and 64-bit | [mtld3d](https://github.com/athei/mtld3d): Direct3D 9 on Metal, made for this | 27 | Since July 2026, new versions every week, one main author. Signed and notarised, says its author. Zlib; Wine and DXMT in it LGPL, sources listed. Its [list](https://github.com/athei/mtld3d/blob/main/docs/GAMES.md) of playable games has many 32-bit ones of our game's age. **What the app offers** |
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

Everything is in `~/Library/Application Support/Free Realms Revival`, or with Mach9 in the folder of the same name with ` arm64` at the end: `prefix` (the game, **your
characters, settings and login keys**), `wine` (the private Wine), `setup.log` and `launcher.log`.
To uninstall, drag the app to the Trash. To delete game and characters too, delete these folders.

A newer app replaces the launcher in there only if it is really newer. A launcher that updated itself is
never replaced by an older one.

**Your own files:** a new Windows folder has no `Z:` drive and no links to your Documents, Desktop, Downloads and so on, so the game and
launcher do not show them. **But Wine is not a sandbox:** a harmful program in it can still reach your files, like any program you start.
A USB stick or disk image may still get a drive letter. A folder made by an older version of this app keeps its drive and links, because you may have
files behind them. **With such a folder, the game and launcher can still reach your files directly.** The app leaves it alone. A later
version may offer to close it, but will never do that by itself.

**One Wine for one folder:** the file `made-by-wine` in the Windows folder names the Wine that made it. The app opens it with no other one,
because that could damage it. If that Wine is gone, the app says which one it was.

**The native launcher** (`launcher/README.md`) uses the same Wine and the same Windows folder, but keeps its characters outside. The first
time, it offers to copy the ones from this app.

The launcher's own protective sandbox for the game does not work in Wine. Your own realm starts without it.
For somebody else's realm the launcher asks you first: only go on if you trust that host.

## DirectX

With Mach9 the game uses its own copy of Microsoft's `d3dx9_31.dll`, as in the test above. Wine 11.0 uses the version Wine
brings. Whether the game's graphics work with that on a Mac is unknown.

## Building

On a Mac: `packaging/macos/build.sh osfr-launcher.exe 0.4.0 dist` and `packaging/macos/build-server.sh 0.4.0 dist`. The app gets an ad-hoc signature. It names
nobody, but without it macOS calls a downloaded app "damaged". It cannot be notarised without an Apple
developer account.
