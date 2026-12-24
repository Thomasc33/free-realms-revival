# Free Realms Revival on Linux

Unofficial fan project, not connected with or endorsed by the game's former publishers.

The launcher and its servers for solo play are Linux programs. Only the game is a Windows program, and it runs in Wine.

**This launcher has not run on any Linux computer yet, and the game has not been played on Linux.** The packages are tested on virtual
Ubuntu machines before each release (see [below](#what-is-tested)). Reports are welcome.

## Install

You need glibc 2.35 or newer: Ubuntu 22.04, Debian 12, Fedora 36 or later. `uname -m` says which computer you have.

- **Debian, Ubuntu, Mint:** open `free-realms-revival_amd64.deb` (`x86_64`) or `free-realms-revival_arm64.deb` (`aarch64`) with the software center,
  or `sudo apt install ./free-realms-revival_amd64.deb`.
- **Others:** make `FreeRealmsRevival-x86_64.AppImage` or `-aarch64.AppImage` executable (file manager: Properties, Permissions) and open it. Keep the
  file: the menu entry points to it. Without FUSE, start it with `--appimage-extract-and-run`. It needs `libudev`, OpenGL and X11 or Wayland
  from your system, which every desktop has.

Check a download first: `sha256sum -c --ignore-missing SHA256SUMS.txt`. Do not run it as root; only installing the `.deb` needs your password.

## Coming from an older version

Versions up to 0.5.1 ran the Windows launcher in Wine. Install the new package over the old one. The first time, the launcher offers to copy
your characters, login keys and the downloaded game (about 5 GB). Quit the old one first. Nothing in the old folder is deleted. After that the two
are separate. An old AppImage that you keep still works, but it does not turn into the new one by itself: download the new one once.

## Updates

The launcher updates itself, and only with files signed by our release key. The package holds the launcher as data, and its start script runs a copy in
your own folder (below). That copy is what an update replaces, in one step, with the one before put back if something fails. So the
package itself never changes, and no password is needed. A newer package replaces an older copy; a copy that updated itself further stays.

If the launcher does not start any more, quit it and delete the folder `launcher` (below). That is safe: the next start puts a fresh copy
there, and your game and characters are elsewhere.

## Wine

The game is a 32-bit program, so Wine must be able to run those. The launcher tests exactly that before the game starts. If there is no such Wine:

- **On a PC** it offers to download the pinned Wine 11.0 build of [Kron4ek/Wine-Builds](https://github.com/Kron4ek/Wine-Builds) (73 MB, checked by SHA-256) into
  its own folder. That copy gets no security updates from your distribution. Or install Wine yourself, for example with
  `sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install wine wine64 wine32:i386`.
- **On 64-bit ARM** there is none to download. An ordinary Wine for ARM cannot run PC programs. Install [Hangover](https://github.com/AndreRH/hangover)
  (Wine with emulators, `.deb` files for Debian and Ubuntu) and choose it in Settings if the launcher does not find it. **Nobody has tried the game there.**

Why Wine is not inside the AppImage: it would grow by 73 MB for everybody, including those who have a
Wine that is kept up to date; every Wine update would need a new release of ours; and whoever hands
out Wine's programs must also offer the exact LGPL source of that build, which we could not honestly
promise for somebody else's binaries. A checked download on request has none of these problems.

## Where things are

| Path | What |
|---|---|
| `~/.local/share/free-realms-revival/client` | the game |
| `~/.local/share/free-realms-revival/server` | the servers for solo play and, in `server/state`, **your characters** |
| `~/.config/FreeRealmsExpanded` | **your login keys** and settings |
| `~/.local/share/free-realms-revival/launcher` | the launcher that runs; `start.log` beside it says when it was replaced |
| `~/.local/share/free-realms-revival/wine`, `prefix` | Wine and its Windows folder |

**Uninstall:** `sudo apt remove free-realms-revival`, or run the AppImage with `--remove-menu-entry` and delete it. Your game and characters stay. To
delete those too, delete these folders. An older version's characters are inside `prefix`: keep it until you have copied them.

**Your own files:** a new Windows folder has no `Z:` drive and no links to your Documents, Desktop, Downloads and so on. One made by an early version keeps
them, because you may have files behind them. **Wine is not a sandbox:** a harmful program in it can reach your files, like any program you start. For
somebody else's realm the launcher asks you first: only go on if you trust that host.

## What is tested

`packaging/tests/linux.sh`, on Ubuntu 24.04 with a virtual screen, on a PC and on ARM: the `.deb` installs and is removed; every library is there; the
launcher opens its window and makes a login key only you can read; the AppImage does the same and adds its menu entry. **These checks are new and have
not run yet.** `packaging/tests/start-test.sh` tries the start script with a stand-in launcher; that passed, on a Mac. Not tested: Wine
with this launcher, the game, real graphics cards, a Wayland desktop, other distributions.

## Hosting a server

`free-realms-server-linux-x86_64.tar.gz` and `-aarch64.tar.gz` (64-bit ARM: Raspberry Pi 4 and 5, AWS Graviton) hold native Linux programs, no Wine. See the README inside,
[server/README.md](server/README.md).

## Building

`cargo build --release --locked` in `launcher/`, on the computer it is for. Then, on a PC,
`packaging/linux/build.sh OSFR-LAUNCHER 0.5.1 dist` for either kind, and `packaging/linux/build-server.sh 0.5.1 dist`.
