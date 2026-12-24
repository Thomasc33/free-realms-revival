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

## Changing the address

`address.json` holds the current website and repository, and where the launcher sends problem reports (empty: nowhere;
`--reports` changes it, see [relay/README.md](../relay/README.md)). To move to another one:

1. **Get the new address ready.** For your own domain, add it under Settings > Pages in the repository, and wait
   until it opens with HTTPS. GitHub then forwards the old website.
2. **Rewrite everything:** `python scripts/address.py --website https://example.com`. A new repository or owner
   name goes in with `--repository Owner/name`. Add `--dry-run` to see the files first.
3. **Release a new version** and publish the website again.

Launchers people already have keep getting updates after GitHub renames a repository, because GitHub forwards the
old name and every update is checked with our release key. So never give the old repository name to something else.
Until such a launcher has updated, its Join page says that the community list cannot be reached. Players' saves and settings do not
depend on the address.

## What is never in this repository, a release, an installer or the website

Game client files, game art, screenshots with a player's name, saves, private keys, passwords, and personal
details. The launcher downloads the game from the community host, as the original launcher does.

## Release assets

| Asset | Made by |
|---|---|
| `osfr-launcher.exe`, `launcher-manifest.json`, `launcher-manifest.json.sig` | release workflow, then signed |
| `osfr-gateway.exe`, `osfr-login.exe`, `osfr-account.exe`, `server-manifest.json`, `server-manifest.json.sig` | same |
| `osfr-launcher-KIND` (`windows-arm64.exe`, `macos-arm64`, `macos-x64`, `linux-x64`, `linux-arm64`): the native launchers. The Mac and Linux packages hold the same ones | release workflow, `native-launchers.yml` |
| `launcher-manifest-KIND.json`, `server-manifest-KIND.json` and their `.sig`; `osfr-gateway-KIND` and so on: what those launchers update from | signing step, out of the files built above and below |
| `free-realms-server-windows-x86_64.zip`: the three server programs above, `freerealms-server.exe`, `admin-web`, our world content, licences and the guide | release workflow, `packaging/server_zip.py` |
| `free-realms-server-windows-arm64.zip`, `free-realms-server-macos-universal.zip`: the same for those computers, with programs of their own | release workflow, `package-server.yml` |
| `FreeRealmsRevival-Setup-x64.exe`, `FreeRealmsRevival-x64.msi` | `packaging/windows/` |
| `FreeRealmsRevival-x86_64.AppImage`, `-aarch64.AppImage`, `free-realms-revival_amd64.deb`, `_arm64.deb`, `free-realms-server-linux-x86_64.tar.gz` | `packaging/linux/` |
| `free-realms-server-linux-aarch64.tar.gz` | `packaging/linux/`, in `package-server.yml` |
| `FreeRealmsRevival.dmg`: one app for Apple Silicon and Intel | `packaging/macos/` |
| `<12 hex digits>_<path>`: server content this project changed, one asset per file | signing step |
| `SHA256SUMS.txt`, `SHA256SUMS.txt.sig` | signing step |

Every one is needed. If the job of one fails, there is no draft, and the run names the missing file.
`packaging/release_files.py` holds the list.

**Updates inside the packages.** The Mac app, the `.deb` and the AppImage hold the native launcher as data. Their start script
(`packaging/common/start.sh`) runs a copy in the player's own folder, and the launcher replaces that copy with the signed one for its
kind of computer. So an update never changes the package itself. Players of a package up to v0.5.1, which ran the Windows
launcher in Wine, must download the new package once; the launcher then offers to copy their characters.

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
`scripts/servers.py` holds the rules and `servers/schema/` the JSON schema; `servers/README.md` explains both to hosts.

```json
{
  "name": "Housing Party",
  "description": "Come decorate",
  "address": "203.0.113.7:20042",
  "broker": "203.0.113.7:20043",
  "identity": "<64 lowercase hex digits: the realm's server identity, which players pin>",
  "listing_key": "<64 lowercase hex digits: public half of the Ed25519 key that proves the identity>",
  "owner": "<GitHub login>",
  "region": "NA | EU | AS | OC | SA | AF",
  "website": "https://... (optional)",
  "terms": "<accepted version of docs/Server-operator-terms.md>",
  "rules": {"cheats": false, "cheats_used": false, "starting_coins": 0, "starting_station_cash": 0, "coin_rate": 100, "xp_rate": 100}
}
```

`terms` is needed in every new or changed entry; an older entry without it still loads and is published.

`rules` is optional: older entries, launchers and announces lack it, and every reader treats it as not said. It is the
host's own word. A changed server can lie, so it is shown as "The host says" and nothing depends on it. The live
directory takes the same object with its own signature, so older directories still accept the announce.

Addresses are public IP literals, the same for both, on ports 20042 and 20043. DNS names are refused: the launcher's
login takes only an IP, and a name could be pointed at a private address after the check.

The server identity is 32 random bytes that a realm shows to everyone, so a copycat can show it too. What proves it is
the listing key: the login broker signs `osfr-listing-v1`, the identity and a fresh nonce with it (AUTH2 type 3, server
v0.1.5 and later). The launcher's "Copy for GitHub" gives the host both values.

The published `servers.json` is `{"version": 1, "generated": "<RFC 3339>", "servers": [ ... ]}`: the same objects plus

| Field | Meaning |
|---|---|
| `slug` | the file name without `.json` |
| `online` | `true`: the server proved its identity at the last check. `false`: it did not. `null`: GitHub could not check (IPv6) |
| `checked` | when that check was made, RFC 3339, or `null` |
| `offline_since` | when the first failed check in a row was made, or `null` |
| `stale` | `true` after 14 days offline. Such servers are marked, never deleted |

`python scripts/servers.py build --out <dir>/servers.json` writes it: the pages workflow calls that, and
`server-list-refresh.yml` starts the pages workflow every half hour while the list is not empty.
A pull request may change an entry only when its author is the entry's `owner` or a maintainer. The form takes
`owner` from GitHub's own record of who wrote the issue.
Being listed is not an endorsement. Every place that shows the list says that servers are run by strangers.

## Zero trust

- A player's launcher treats every server that is not on this PC as hostile: it pins the server identity, never
  sends a password, never accepts program files or scripts from it, and limits what the game can reach.
- A host's server treats every player as hostile: new accounts are plain players, admin tools answer only on this PC,
  limits apply per address, and nothing a client sends is believed without a check.
