# Free Realms Revival on Linux

Unofficial fan project, not connected with or endorsed by the game's former publishers.

**The game itself has not been tested on Linux.** The launcher is tested in Wine on every build
(see below). Whether the 2014 game runs well, or at all, is not known yet. Reports are welcome.

The game and the launcher are Windows programs. These packages do not change that: they start the
same signed launcher as on Windows, in Wine, in a folder of their own.

## Install

- **Debian, Ubuntu, Mint:** open `free-realms-revival_amd64.deb` with the software center, or
  `sudo apt install ./free-realms-revival_amd64.deb`.
- **Any 64-bit PC distribution with glibc:** make `FreeRealmsRevival-x86_64.AppImage` executable
  (file manager: Properties, Permissions) and open it. Keep the file: the menu entry points to it.
  Without FUSE, start it with `--appimage-extract-and-run`.

Check a download first: `sha256sum -c --ignore-missing SHA256SUMS.txt`.

The first start explains itself, looks for Wine, makes a Windows folder, and starts the launcher.
Do not run it as root; only installing the `.deb` needs your password.

## Wine

The game is a 32-bit program, so Wine must be able to run those. The setup tests exactly that. If
your Wine cannot, or there is none, it offers two ways:

1. **Download Wine** (73 MB): the pinned Wine 11.0 build of
   [Kron4ek/Wine-Builds](https://github.com/Kron4ek/Wine-Builds), checked against the SHA-256 in
   `packaging/common/pins.sh`, unpacked into this program's own folder. No root, no 32-bit packages.
   This private copy gets no security updates from your distribution.
2. **Show me how**: the command for your distribution, for example
   `sudo dpkg --add-architecture i386 && sudo apt update && sudo apt install wine wine64 wine32:i386`.

Why Wine is not inside the AppImage: it would grow by 73 MB for everybody, including those who have a
Wine that is kept up to date; every Wine update would need a new release of ours; and whoever hands
out Wine's programs must also offer the exact LGPL source of that build, which we could not honestly
promise for somebody else's binaries. A checked download on request has none of these problems.

## DirectX

The game needs `d3dx9_31.dll`. Wine brings its own version, and that is used. If the game starts but
shows broken graphics, right-click the menu entry and choose "Install Microsoft DirectX files", or run
`free-realms-revival --directx`. That uses a pinned winetricks to fetch Microsoft's file from
Microsoft (needs the package `cabextract`). DXVK is not installed: nothing shows yet that it is needed.

## Where things are

Everything is in `~/.local/share/free-realms-revival`:

| Path | What |
|---|---|
| `prefix/` | the Windows folder: the game, **your characters, settings and login keys** |
| `prefix/drive_c/FreeRealmsRevival/` | the launcher that runs; it updates itself here |
| `wine/` | the private Wine, if you chose it |
| `setup.log`, `launcher.log` | what happened |

A newer package replaces this launcher only if it is really newer. A launcher that updated itself is
never replaced by an older one.

**Uninstall:** `sudo apt remove free-realms-revival`, or run the AppImage with `--remove-menu-entry` and
delete it. Your game and characters stay. To delete those too, delete the folder above.

**Your own files:** a new Windows folder has no `Z:` drive and no links to your Documents, Desktop, Downloads and so on, so the game and
launcher do not show them. **But Wine is not a sandbox:** a harmful program in it can still reach your files, like any program you start.
A USB stick may still get a drive letter. A folder made by an older version keeps its drive and links, because you may have files
behind them. **With such a folder, the game and launcher can still reach your files directly.** This program leaves it alone. A later version
may offer to close it, but will never do that by itself.

**One Wine for one folder:** the file `made-by-wine` in the Windows folder names the Wine that made it. No other one opens it, because that
could damage it. If that Wine is gone, the program says which one it was.

The launcher's own protective sandbox for the game does not work in Wine. Your own realm starts without it.
For somebody else's realm the launcher asks you first: only go on if you trust that host.

## What is tested

On every packaging build, on Ubuntu with a virtual screen: the `.deb` installs and is removed; the
graphical setup with zenity downloads Wine and opens the launcher; the launcher reaches GitHub over
HTTPS, draws its window and makes a login key only you can read; the AppImage uses the same data, adds
its menu entry and draws the window too; `--directx` installs Microsoft's file. Most of the launcher's own
tests also run in Wine. Once, by hand, the install commands above gave a Wine that runs 32-bit programs on
Debian 13, Ubuntu 24.04 and 26.04, Fedora, Arch and openSUSE Leap 16. Not tested: the game, real graphics
cards, Wayland, kdialog and yad, openSUSE Tumbleweed, and the launcher itself outside Ubuntu.

## 64-bit ARM

**An experiment. Neither the launcher nor the game has been seen running on ARM Linux.** No release holds it.

An ordinary Wine for ARM cannot run PC programs. [Hangover](https://github.com/AndreRH/hangover) (LGPL, since 2016) is Wine
plus the emulators FEX and Box64: only the program itself is emulated, Wine runs natively. Its releases have `.deb` files for
Debian and Ubuntu on ARM. It uses Box64 for 32-bit programs such as the game; `HODLL=libwow64fex.dll` picks FEX.

`FRR_ARM64=1 packaging/linux/build.sh ...` also makes `free-realms-revival_arm64.deb`. It holds the same files as the PC
package and uses the Wine you installed: install Hangover first. Setup then runs a 32-bit PC program, as on a PC, and
stops if that fails. `packaging/tests/linux-arm64.sh` tries both emulators on GitHub's ARM machines.

Direct3D 9 goes through Wine's own OpenGL version. Hangover also carries DXVK, which needs a Vulkan 1.3 driver; many ARM
boards have none. An AppImage waits until the game has been seen working.

## Hosting a server

`free-realms-server-linux-x86_64.tar.gz` and `-aarch64.tar.gz` (64-bit ARM: Raspberry Pi 4 and 5, AWS Graviton) hold native Linux programs, no Wine. See the README inside,
[server/README.md](server/README.md).

## Building

`packaging/linux/build.sh osfr-launcher.exe 0.4.0 dist` and `packaging/linux/build-server.sh 0.4.0 dist`.
