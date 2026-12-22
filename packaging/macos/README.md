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

**Rosetta 2:** Apple says it stays in general use up to macOS 27, and only in part from macOS 28. The
Intel builds of Wine may stop working then.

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

On a Mac: `packaging/macos/build.sh osfr-launcher.exe 0.4.0 dist`. The app gets an ad-hoc signature. It names
nobody, but without it macOS calls a downloaded app "damaged". It cannot be notarised without an Apple
developer account.
