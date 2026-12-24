# Windows installers

| File | For |
|---|---|
| `FreeRealmsRevival-Setup-x64.exe` | Most players: a setup wizard |
| `FreeRealmsRevival-x64.msi` | People who prefer or need a Windows Installer package |

Both install the same thing. The setup program carries the `.msi` and runs it, so using both on one PC still gives one
installed launcher and one entry in Settings.

## What Windows will say

**The installers are not code signed.** Windows does not know who made them and will warn you:

1. The browser may say the file "isn't commonly downloaded". Choose to keep it.
2. When you open it, a blue window may say **"Windows protected your PC"** and "Microsoft Defender SmartScreen prevented
   an unrecognized app from starting", with **Unknown publisher**. Choose **More info**, then **Run anyway**.
3. A PC with Smart App Control turned on, or a school or work PC, may refuse to run it at all. There is no button to
   get past that.

The warning is reasonable: check that you have the real file first. Download only from this project's
[releases page](https://github.com/Thomasc33/free-realms-revival/releases), and compare the file with `SHA256SUMS.txt` there:

```powershell
Get-FileHash .\FreeRealmsRevival-Setup-x64.exe
```

Setup never asks for an administrator password. If a file with this name does, do not run it.

## What it does

- Installs the launcher in `%LOCALAPPDATA%\Programs\Free Realms Revival`, for your Windows account only. The launcher
  can write there, which it needs to update itself.
- Adds a Start menu shortcut and, if you leave the box ticked, a desktop shortcut.
- Does not contain the game. The launcher downloads it from the community host on first run.

## Uninstalling

Settings, Apps, Free Realms Revival, Uninstall. This removes the launcher, also after it has updated itself, and its
shortcuts. It does **not** remove:

- `%APPDATA%\FreeRealmsExpanded`: saves and settings
- `%LOCALAPPDATA%\FreeRealmsExpanded`: the downloaded game and your own realm

Delete those folders yourself only if you are sure you will never play again.

After the launcher updates itself, Settings still shows the version that was first installed. That is harmless.

## Silent use

```powershell
FreeRealmsRevival-Setup-x64.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART            # add /TASKS= for no desktop shortcut
msiexec /i FreeRealmsRevival-x64.msi /qn                                            # add ADDLOCAL=Launcher for no desktop shortcut
```

## Windows on ARM

Take the same x64 files. **Not tested on an ARM PC.** Windows 11 on ARM
[runs x64 and x86 programs](https://learn.microsoft.com/en-us/windows/arm/overview) in its own emulation, and the game is x86
in any case. Windows 10 on ARM runs no x64 programs: the setup program refuses to install there.

An ARM launcher builds (`packaging-checks.yml` keeps it as `launcher-windows-arm64`) but is not released, because the
launcher cannot yet look after an ARM copy of itself:

- its update always installs the x64 `osfr-launcher.exe`, so an ARM copy would turn into an x64 one at the first update;
- the realm it installs has x64 server programs, which then run in emulation;
- its exe has no icon: `launcher/build.rs` makes one only for x64.

The game's sandbox asks Windows for protections (`MITIGATIONS` in `launcher/src/sandbox.rs`) that nobody has tried with an
emulated x86 game. The checks run the sandbox tests on GitHub's ARM machines, but there the stand-in game is an ARM program.

`free-realms-server-windows-arm64.zip` is the server for people who host on ARM. It needs no launcher.

## Building

`.github/workflows/package-windows.yml` builds, installs, checks and uninstalls both files on a GitHub runner. By hand:

```powershell
dotnet tool install -g wix --version 6.0.2
wix extension add -g WixToolset.UI.wixext/6.0.2
packaging\windows\build.ps1 -Launcher osfr-launcher.exe -Version 0.4.0 -Out installers
```

- **WiX 6.0.2** (needs the .NET SDK) makes the `.msi`. From version 6, the WiX makers ask for a maintenance fee from those who use
  their binaries to earn money; this project earns none. Version 7 also makes each user accept a licence agreement
  before it builds, so moving to it is the maintainer's decision. WiX 6 gets security fixes until 2027-02-05.
- **Inno Setup 6.7** makes the `.exe`. It is on GitHub's Windows runners and free to use.
- `notice.txt` is the page both wizards show before installing. Keep it plain ASCII.
- The icon and the wizard pictures come from `packaging/icon/make_icon.py` (`uv run packaging/icon/make_icon.py`). They are
  original drawings, with no game art.
- Never change the `UpgradeCode` in `launcher.wxs`: new versions find the old one by it.
- `wix msi validate` prints warnings ICE40, ICE61 and ICE91. They are expected: the package deliberately replaces a
  launcher that updated itself, lets a rebuild of the same version replace it, and installs per user only.
