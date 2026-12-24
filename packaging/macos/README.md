# Free Realms Revival on macOS

Unofficial fan project, not connected with or endorsed by the game's former publishers.

**The launcher window opens. The game itself has not been tested on a Mac.** It may run badly or not at all.

What was seen, on GitHub's virtual Macs in December 2026, with the Wine 11.0 this app downloads:

| Mac | Seen |
|---|---|
| Apple Silicon, macOS 15 and macOS 26 | The app from the disk image sets up Wine, and the launcher window opens and draws its first page |
| Intel, macOS 15 and macOS 26 | It does not start. Wine 11.0 itself hangs while it makes its Windows folder: its desktop process waits for ever for a lock (in `win32u`), before any of our programs run. We do not know if real Intel Macs do the same |
| Any real Mac | Not tried by us. A virtual Mac has no graphics chip, so the test lets Wine draw in software. A real Mac uses its own graphics |

The window needs a small change in the launcher's window library (`launcher/vendor/glutin`): Wine on macOS
refuses the OpenGL 3.3 it asks for, so there it takes plain OpenGL 2.1. Older launchers do not open here.

`FreeRealmsRevival.dmg` holds an app that starts the same Windows launcher as on a PC, in Wine, in a
folder of its own. How to install it and what Gatekeeper says is in
[READ-ME-FIRST.txt](READ-ME-FIRST.txt), which is also on the disk image.

## Which Wine (checked December 2026)

| Wine | State | Here |
|---|---|---|
| Homebrew `wine-stable`, `wine@staging`, `wine@devel` | **Disabled since 2026-09-01**: they do not pass Gatekeeper. Copies installed before still work | used if found |
| [Gcenx/macOS_Wine_builds](https://github.com/Gcenx/macOS_Wine_builds) | Maintained; these are the builds Homebrew installed. Run 32-bit programs. Intel programs, so Apple Silicon needs Rosetta 2 | the app offers the stable 11.0 build, pinned by SHA-256 |
| MacPorts | Wine at `/opt/local/bin/wine` | used if found |
| [CrossOver](https://www.codeweavers.com/crossover) | Maintained, paid, with a trial; signed by its maker. The best supported way | by hand, see below |
| Whisky | Unmaintained since April 2025, removed from Homebrew | do not use |
| [Sikarugir](https://github.com/Sikarugir-App/Sikarugir) | Maintained successor of Wineskin, macOS 14.6 or later. Makes its own app around a Windows program | by hand |

**CrossOver or Sikarugir:** make a 64-bit Windows 10 bottle or wrapper, and install
`Free Realms Revival.app/Contents/Resources/osfr-launcher.exe` in it (right-click the app, Show Package
Contents). Copy the file out first: the launcher updates itself and must not do that inside the app.

**Rosetta 2:** Apple [says](https://support.apple.com/en-us/102527) that from macOS 28 it "will be available only for
certain older, unmaintained games that rely on Intel-based frameworks". A Windows game in Wine is hardly that (R), so
expect the Intel builds of Wine to stop working there.

## Without Rosetta 2

**An experiment. We have not seen it run.** It needs Apple Silicon and macOS 27. In Terminal:

```sh
FRR_ARM64_WINE=1 "/Applications/Free Realms Revival.app/Contents/MacOS/free-realms-revival"
```

The app then offers the Wine of [Mach9](https://github.com/athei/mach9) 0.8.1 (115 MB, pinned by SHA-256) and keeps everything in
`~/Library/Application Support/Free Realms Revival arm64`, apart from your normal game: it starts with **no characters
and downloads the game again**. Deleting that folder undoes the experiment.

What there is (December 2026), for a 32-bit Direct3D 9 game:

| Wine for ARM | Emulator | Direct3D 9 | macOS | State and licence |
|---|---|---|---|---|
| [Mach9](https://github.com/athei/mach9) | FEX, 32 and 64-bit | [mtld3d](https://github.com/athei/mtld3d): Direct3D 9 on Metal, made for this | 27 | Since July 2026, new versions every week, one main author. Signed and notarised, says its author. Zlib; Wine and DXMT in it LGPL, sources listed. Its [list](https://github.com/athei/mtld3d/blob/main/docs/GAMES.md) of playable games has many 32-bit ones of our game's age. **What the option uses** |
| CrossOver Preview | FEX | not checked; mtld3d can be added, says mtld3d | 26.5 | Since [July 2026](https://www.codeweavers.com/blog/mjohnson/2026/7/31/crossover-preview-the-right-to-bear-arm64-on-mac), not in a normal release yet. Paid; we may not ship it |
| [wine-macos-arm64](https://github.com/iagodpassos/wine-macos-arm64) | FEX | Wine's own, on OpenGL only | 27 | Days old, one author, "games are not a goal". LGPL |
| Wine 11.23 and later | [none included](https://www.heise.de/en/news/Wine-for-Mac-adds-native-ARM64-support-on-macOS-11545090.html) | Wine's own | 27 | Wine 12.0 is due in January 2027. LGPL |

[DXMT](https://github.com/3Shain/dxmt) does not help: it does Direct3D 10 and 11, not 9. Building such a Wine ourselves needs an
Apple developer account, because macOS runs PC code in it only with the entitlement
`com.apple.developer.cross-architecture-support`.

**Plan:** keep Rosetta 2 as the normal way up to macOS 27. When somebody has played the game on a real Mac with the option, make it
the normal way on macOS 27 and later, before macOS 28 comes. Look again when Wine 12 is out.

## Hosting a server

`free-realms-server-macos-universal.zip` holds Mac programs for Apple Silicon and Intel: no Wine, no Rosetta 2. Not tried on
a real Mac. See [server/READ-ME-FIRST.txt](server/READ-ME-FIRST.txt).

## Where things are

Everything is in `~/Library/Application Support/Free Realms Revival`: `prefix` (the game, **your
characters, settings and login keys**), `wine` (the private Wine), `setup.log` and `launcher.log`.
To uninstall, drag the app to the Trash. To delete game and characters too, delete that folder.

A newer app replaces the launcher in there only if it is really newer. A launcher that updated itself is
never replaced by an older one.

**Not a safety cage:** a Windows program in Wine can read and change your files like any program you start.
The launcher's own protective sandbox for the game does not work in Wine. Your own realm starts without it.
For somebody else's realm the launcher asks you first: only go on if you trust that host.

## DirectX

Wine brings its own `d3dx9_31.dll`, and that is used. Whether the game's Direct3D 9 graphics work
through Wine on a Mac is unknown.

## Building

On a Mac: `packaging/macos/build.sh osfr-launcher.exe 0.4.0 dist` and `packaging/macos/build-server.sh 0.4.0 dist`. The app gets an ad-hoc signature. It names
nobody, but without it macOS calls a downloaded app "damaged". It cannot be notarised without an Apple
developer account.
