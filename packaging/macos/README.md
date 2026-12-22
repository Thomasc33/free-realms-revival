# Free Realms Revival on macOS

Unofficial fan project, not connected with or endorsed by the game's former publishers.

**We have not seen the launcher open on a Mac yet, and the game has not been tested on one.** The app,
its dialogs, the Wine download and Wine itself work on a virtual Apple Silicon Mac (macOS 15). There the
launcher then stops, because it gets no OpenGL window from Wine:
`NotSupported("extension to create ES context with wgl is not present")`. That message is about its second
try. The first fails because the launcher's window library asks for OpenGL 3.3 without the "forward
compatible" flag, which Wine's Mac driver refuses (`winemac.drv/opengl.c`). So expect the same on a real Mac.
Asking again with the flag did not help on the virtual Mac, which has no graphics hardware; nobody has tried
it on a real one. Until somebody has, this package is a preview for people who want to help.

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

## DirectX

Wine brings its own `d3dx9_31.dll`, and that is used. Whether the game's Direct3D 9 graphics work
through Wine on a Mac is unknown.

## Building

On a Mac: `packaging/macos/build.sh osfr-launcher.exe 0.4.0 dist`. The app gets an ad-hoc signature. It names
nobody, but without it macOS calls a downloaded app "damaged". It cannot be notarised without an Apple
developer account.
