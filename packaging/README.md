# Releases

`docs/Distribution.md` says what a release holds and why. This page says how to make one.

GitHub builds a **draft**. The release key stays on the maintainer's PC, so only `sign_release.py` there can
turn the draft into something a launcher accepts. Never put the key in a GitHub secret.

You need `git`, [`gh`](https://cli.github.com) (signed in) and [`uv`](https://docs.astral.sh/uv/), and the key in
`%APPDATA%\FreeRealmsRevival\release-signing-key.hex` (64 hex digits; `--key` names another file). Keep an offline
copy: launchers accept no other key, so if it is lost, every player must install again by hand.

## What runs where (2026-12-23)

**Tested** means that an automatic test starts it on that kind of machine. **Besides Windows on a PC, the game itself was played on one
Mac only, in two short runs** ([what was seen](macos/README.md)). The rows marked "new" have jobs in `packaging-checks.yml` that have **not run yet**.

| For | File | Built | Tested |
|---|---|---|---|
| Windows, PC: launcher | `FreeRealmsRevival-Setup-x64.exe`, `-x64.msi` | yes | yes |
| Windows 11, ARM: launcher | the same x64 files, in Windows' own emulation | yes | no |
| Windows 11, ARM: ARM launcher | none in a release ([why](windows/README.md#windows-on-arm)) | links on a PC; checks job is new | no |
| Linux, PC: launcher in Wine | `.AppImage`, `_amd64.deb` | yes | launcher yes, game no |
| Linux, ARM: launcher in Hangover | experiment, `_arm64.deb` from the checks only ([more](linux/README.md#64-bit-arm)) | new | no |
| Mac, Apple Silicon: launcher in Wine 11.0 with Rosetta 2 | `FreeRealmsRevival.dmg` | yes | launcher yes, game no |
| Mac, Apple Silicon, macOS 27: launcher in Mach9, offered first | the same `.dmg` ([more](macos/README.md#mach9-without-rosetta-2)) | yes | checks job is new; setup and, apart from it, the game by hand on one Mac |
| Mac, Intel: launcher in Wine | the same `.dmg` | yes | Wine hangs on GitHub's virtual Macs |
| Server: Windows, PC | `free-realms-server-windows-x86_64.zip` | yes | yes |
| Server: Windows, ARM | `free-realms-server-windows-arm64.zip` | links on a PC; workflow job is new | no |
| Server: Linux, PC | `free-realms-server-linux-x86_64.tar.gz` | yes | yes, with systemd |
| Server: Linux, ARM | `free-realms-server-linux-aarch64.tar.gz` | links on a PC (musl); workflow job is new | no |
| Server: Mac, both kinds | `free-realms-server-macos-universal.zip` | on one Mac; workflow job is new | its own check passed on that Mac, both halves; no player joined |

On Linux `free-realms-server-linux-$(uname -m).tar.gz` names the right file. Change this table when a job has run.

A release needs the files for PCs and the `.dmg`; without one of them no draft is made. The three server files for ARM and
Mac are **optional** (`packaging/release_files.py` holds both lists). If the job of an optional file fails, the draft is
made without it: the run ends red, its summary and the draft's notes name the missing file, and `sign_release.py` warns.
Publish without it, or delete the draft, fix the job and build again. Whether these three jobs pass on GitHub is not
known yet: run "Packaging checks" first.

## Cut a release

1. Set the new version in `launcher/Cargo.toml` and in `launcher/Cargo.lock` (the `osfr-launcher` entry), commit,
   and push to `main`. The version must be higher than every published one: launchers never go back.
2. Build the draft and wait for it:

   ```
   gh workflow run release.yml -R Thomasc33/free-realms-revival -f version=0.4.0
   gh run watch -R Thomasc33/free-realms-revival
   ```

   Pushing a tag `v0.4.0` does the same.
   The run is also red when only an optional file is missing. The draft is there then: read the run's summary.
3. Write the notes. Keep the part "Not in this release" if the draft has one. The first bullet under `## New` is the news line on the launcher's Play page.

   ```
   gh release edit v0.4.0 -R Thomasc33/free-realms-revival --notes-file notes.md
   ```
4. Check and sign. This downloads the draft, checks that our workflow built each file from that commit, makes the
   two manifests and `SHA256SUMS.txt`, signs them, uploads them, and compares what GitHub then holds. It stays a draft.

   ```
   git fetch origin
   uv run packaging/sign_release.py publish --tag v0.4.0 --upstream-tag v0.1.52
   ```

   `--upstream-tag` is the upstream server release that supplies the files we did not change. Use the newest one
   merged into `main`. Read the list of changed files it prints: anything you do not expect there is a reason to stop.
5. Try the draft's launcher and installers, then publish with the same command and `--yes`:

   ```
   uv run packaging/sign_release.py publish --tag v0.4.0 --upstream-tag v0.1.52 --yes
   ```

The repository must be public to publish: players download without an account, and GitHub keeps build attestations
only for public repositories. To rehearse steps 2 to 4 while it is private, compare the SHA-256 values that the
workflow logged with those the tool prints, and add `--allow-unattested`.

**If a release is bad**, publish a higher version. Launchers that have it refuse anything older, and a published
release is never signed again.

**If a draft is wrong**, delete it (`gh release delete v0.4.0 -R Thomasc33/free-realms-revival`), fix `main`, and
start again at step 2.

## Bring in upstream's changes

Server and content:

```
git remote add upstream https://github.com/FadedSociety/free-realms-expanded   # once
git fetch upstream
git merge upstream/main
```

Launcher:

```
git subtree pull --prefix launcher https://github.com/FadedSociety/free-realms-launcher main
```

After a merge, check that these are still ours, because upstream's versions would hand our players to upstream's updates:

- `launcher/src/release.rs`: `REPO`, and `RELEASE_KEY` read from `launcher/release-key.pub`;
- `launcher/Cargo.toml`: our version, not theirs.

`both_updates_come_from_our_repository` in the launcher's tests fails if the first is lost. If upstream deleted a content
file that its release still lists, the server manifest keeps upstream's copy until `--upstream-tag` names a release
without it. For the same reason, prefer merging at an upstream release: content that is newer than `--upstream-tag` has
to be shipped as ours.

## Tests

```
uv run --no-project --with cryptography python packaging/test_sign_release.py
```

They use throwaway keys and never touch GitHub or the real key. One of them runs the launcher's own verifier over
the signatures; it needs `cargo`, or `LLVM_MINGW_ROOT` as in `launcher/build.ps1`. The release workflow runs them too.

To install a whole signed release into a scratch folder with upstream's files from GitHub (about 700 MB), see the ignored
test `a_signed_release_installs_with_live_upstream_files` in `launcher/tests/release.rs`.
