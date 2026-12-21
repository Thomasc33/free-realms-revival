# How Free Realms Revival is built, shipped and listed

This is the shared contract between the launcher, the installers, the server list and the website.
Change it here first.

## Names and addresses

| Thing | Value |
|---|---|
| Repository | `https://github.com/Thomasc33/free-realms-revival` |
| Website | `https://thomasc33.github.io/free-realms-revival/` (built from `site/`) |
| Server list | `https://thomasc33.github.io/free-realms-revival/servers.json` (built from `servers/*.json`) |
| Name shown to people | Free Realms Revival, always with "unofficial fan project" nearby |
| Upstream | `FadedSociety/free-realms-expanded` (server) and `FadedSociety/free-realms-launcher` (launcher) |
| First release | `v0.4.0`: one tag for launcher and server. `launcher/Cargo.toml` carries the same version |
| Saves and settings folder | unchanged: `%APPDATA%\FreeRealmsExpanded` and `%LOCALAPPDATA%\FreeRealmsExpanded` |

## What is never in this repository, a release, an installer or the website

Game client files, game art, screenshots with a player's name, saves, private keys, passwords, and personal
details. The launcher downloads the game from the community host, as the original launcher does.

## Release assets

| Asset | Made by |
|---|---|
| `osfr-launcher.exe`, `launcher-manifest.json`, `launcher-manifest.json.sig` | release workflow, then signed |
| `osfr-gateway.exe`, `osfr-login.exe`, `osfr-account.exe`, `server-manifest.json`, `server-manifest.json.sig` | same |
| `FreeRealmsRevival-Setup-x64.exe`, `FreeRealmsRevival-x64.msi` | `packaging/windows/` |
| `FreeRealmsRevival-x86_64.AppImage`, `free-realms-revival_amd64.deb`, `free-realms-server-linux-x86_64.tar.gz` | `packaging/linux/` |
| `FreeRealmsRevival.dmg` | `packaging/macos/` |
| `<12 hex digits>_<path>`: server content this project changed, one asset per file | signing step |
| `SHA256SUMS.txt`, `SHA256SUMS.txt.sig` | signing step |

`server-manifest.json` lists every server file with its size and SHA-256. Files this project changed are on our
release. Unchanged content stays on the upstream release: such an entry has `"upstream": "<upstream tag>"` and is
fetched from `https://github.com/FadedSociety/free-realms-expanded/releases/download/<upstream tag>/<asset>`.
Our signature covers every hash, so upstream cannot change what our players run.

## Signing

One Ed25519 release key. The launcher holds the public half (`launcher/release-key.pub`, 64 hex digits). The private half
stays offline on the maintainer's PC and is never a GitHub secret, so a stolen GitHub login cannot ship code to
players. The workflow builds a **draft** release; `packaging/sign_release.py` checks, signs and publishes it.

## Server list

`servers/<slug>.json`, one file per server, added by pull request or by the "Add my server" issue form.

```json
{
  "name": "Housing Party",
  "description": "Come decorate",
  "address": "203.0.113.7:20042",
  "broker": "203.0.113.7:20043",
  "identity": "<64 lowercase hex digits: the realm's Ed25519 server identity>",
  "owner": "<GitHub login>",
  "region": "NA | EU | AS | OC | SA | AF",
  "website": "https://... (optional)"
}
```

The published `servers.json` is `{"version": 1, "generated": "<RFC 3339>", "servers": [ ...the same objects plus "slug" ]}`.
Being listed is not an endorsement. Every place that shows the list says that servers are run by strangers.

## Zero trust

- A player's launcher treats every server that is not on this PC as hostile: it pins the server identity, never
  sends a password, never accepts program files or scripts from it, and limits what the game can reach.
- A host's server treats every player as hostile: new accounts are plain players, admin tools answer only on this PC,
  limits apply per address, and nothing a client sends is believed without a check.
