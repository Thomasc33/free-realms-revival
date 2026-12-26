<p align="center">
  <img src="site/assets/img/wordmark.svg" alt="Free Realms Revival" width="420">
</p>

<p align="center">
  <strong>An unofficial, open-source fan project for the original Free Realms client.</strong>
</p>

<p align="center">
  <a href="https://thomasc33.github.io/free-realms-revival/download.html"><strong>Download the launcher</strong></a> ·
  <a href="https://thomasc33.github.io/free-realms-revival/servers.html">Find a realm</a> ·
  <a href="https://thomasc33.github.io/free-realms-revival/host.html">Host a realm</a> ·
  <a href="https://discord.gg/nDvu45Mxa">Discord</a> ·
  <a href="https://github.com/Thomasc33/free-realms-revival/releases">Releases</a>
</p>

# Free Realms Revival

Return to Sacred Grove, follow the Royal Courier's quest line, or take a break from adventuring to decorate your island. You can play on your own computer, invite friends to a realm you host, or join a community server.

<p align="center">
  <a href="site/assets/game/friends.webp"><img src="site/assets/game/friends-small.webp" alt="Friends meeting in Sanctuary" width="32%"></a>
  <a href="site/assets/game/race.webp"><img src="site/assets/game/race-small.webp" alt="A kart boosting along a stone track" width="32%"></a>
  <a href="site/assets/game/home.webp"><img src="site/assets/game/home-small.webp" alt="A player and a winged zebra on a decorated island at sunset" width="32%"></a>
</p>

The original Free Realms service closed in 2014. This project pairs the 2014 Windows client with a new server written in Rust. The launcher handles installation and starts the server for local play.

**The game is still in development.** You can explore, take on quests, fight enemies, collect pets and try minigames. A few things from the original are not here yet, and most quests and battles were tested by programs and AI agents more than by people. The [roadmap](ROADMAP.md) says what works, what is missing and how sure we are.

## Getting started

1. **Install the launcher.** Choose your platform on the [download page](https://thomasc33.github.io/free-realms-revival/download.html). On 64-bit Windows, use `FreeRealmsRevival-Setup-x64.exe`.
2. **Get the game.** Open **Play** and select **Download Client**. If you already have a copy, open **Settings** and select the folder containing `FreeRealms.exe`.
3. **Start playing.** On **Play**, the box above the button says **Your own world**. If it does not, select **Change** and choose it. Press **PLAY NOW!** The launcher downloads and checks the server on first use. Your first login creates your account.

You can pause the client download and resume it later. On Windows, the default game folder is `%LOCALAPPDATA%\FreeRealmsExpanded\client`. The older folder name keeps existing installations and settings working.

Windows is the primary platform. The [Linux](packaging/linux/README.md) and [macOS](packaging/macos/README.md) packages hold a launcher made for that system; only the game itself runs in Wine. Support for both is experimental. There is no phone version to download: a first one for iPhone and iPad is in a small private test, [by invitation](https://thomasc33.github.io/free-realms-revival/download.html#phone).

## Playing together

| What you want to do | Where to start |
| --- | --- |
| Join a friend's realm | On **Play**, select **Change** and **Join a friend's realm**. Paste the join details, confirm the fingerprint with your friend and press **Join**. |
| Find other players | Open **Servers** or browse the [community server list](https://thomasc33.github.io/free-realms-revival/servers.html). Each realm has its own operator and rules. |
| Host for an evening | Open **Host** in the launcher and follow the [hosting guide](https://thomasc33.github.io/free-realms-revival/host.html). |
| Keep a realm online | Follow the [dedicated server guide](docs/Host-from-the-command-line.md) for Windows, Linux or a Mac. |
| Change how your realm looks or plays | Start with the [modding guide](docs/Modding.md) or explore the [Studio tools](notes/Design/Studio%20Toolkit.md). |

Before joining an unfamiliar realm or opening yours to the public, read the [player and host safety guide](https://thomasc33.github.io/free-realms-revival/safety.html).

## What's new

The launcher on `main` downloads prebuilt asset packs from Cloudflare R2. The current snapshot transfers about **3.1 GB** and takes about **5 GB** on disk. The server adds about 0.7 GB. With both, plan for 6.5 GB on your disk, or about 8 GB on a Mac or on Linux, where Wine needs room too. The launcher checks each chunk against a SHA-256 digest and can reuse intact parts of a damaged pack during repair.

See the [release notes](https://github.com/Thomasc33/free-realms-revival/releases) for what ships in each published build. The [snapshot guide](launcher/R2.md) explains how maintainers package and verify the client.

## Help restore the game

**Something does not work?** The [help page](https://thomasc33.github.io/free-realms-revival/help.html) has the most likely problems, and how to back up your world.

**Found a bug?** Use **Report a problem** in the launcher or [open an issue](https://github.com/Thomasc33/free-realms-revival/issues). Include the game location, quest or activity name, the steps you took, and what happened. For a stuck quest, the last objective that worked is especially helpful.

Reports are public. Remove account details, private chat and identifying information from screenshots or log excerpts. For a security issue, follow the [private reporting instructions](SECURITY.md).

**Remember how something worked?** A dated gameplay video, a screenshot you have permission to share, or a description of the original quest sequence can help settle a missing detail. Please leave game binaries, asset packs and other players' personal information out of reports.

## Working on the code

The launcher and server live in this repository. Start with the part you want to change.

| Location | Contents |
| --- | --- |
| [launcher/](launcher/) | Launcher for Windows, macOS and Linux, downloads, repair, updates and hosting controls |
| [prototype/osfr-tools/](prototype/osfr-tools/) | Rust gateway, login, accounts and gameplay systems |
| [data/content/](prototype/osfr-tools/data/content/) | Quests, NPCs, items, encounters and other gameplay tables |
| [scripts/](scripts/) and [tests/](tests/) | Content tools, test harnesses and Python checks |
| [packaging/](packaging/) | Platform installers and server bundles |
| [site/](site/) and [servers/](servers/README.md) | Project website and community realm directory |
| [Project Map](notes/Project%20Map.md) | Generated index of server modules and their tests |

### Check the server

From the repository root, use a current stable Rust toolchain with support for the 2024 edition. These commands check the server binaries and run a focused player test suite.

```sh
cd prototype/osfr-tools
cargo check --locked --bin osfr-gateway --bin osfr-login --bin osfr-account --bin freerealms-server
cargo test --locked --test players
```

To run a playable realm, use the launcher or follow the [server setup instructions](docs/Host-from-the-command-line.md). A source checkout omits the original client and private reference data used by some tests.

### Build the launcher on Windows

Install the Rust target and set `LLVM_MINGW_ROOT` to the directory containing the unpacked LLVM-MinGW toolchain. Run these commands in PowerShell from the repository root.

```powershell
rustup target add x86_64-pc-windows-gnullvm
cd launcher
.\build.ps1 build
.\build.ps1 test
```

For gameplay changes, keep tunable values in the content tables and mark reconstructed rules with **(R)**. Add a focused test and describe what you verified in the original client. Include any remaining gaps so the next contributor knows where to start.

## Credits and licence

Free Realms Revival is a modified fork of [Free Realms Expanded](https://github.com/FadedSociety/free-realms-expanded) v0.1.52 and its [launcher](https://github.com/FadedSociety/free-realms-launcher) v0.3.21. This fork brings the launcher and server together and maintains its own installers, release process and community server directory. See the [distribution guide](docs/Distribution.md) for details.

Thanks to the Free Realms Expanded contributors, Sanctuary, BubbaJoeX's fork, FreeRealms-Legacy, FreeRealmsLocaleTools, fr-adr-toolkit, the Free Realms Wiki contributors and the players who preserved records of the game.

Our contributions are licensed under the [GNU AGPL v3 or later](LICENSE). Third-party code, game data and community material retain their own terms. See [NOTICE](NOTICE) for attribution and licensing details. If you run a modified version over a network, offer players the corresponding source for your version, including your changes.

Free Realms Revival is an unofficial, non-commercial fan project. It is independent of Daybreak Game Company and Sony. Free Realms and related trademarks belong to their respective owners.
