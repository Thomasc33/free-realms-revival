# Releases

`docs/Distribution.md` says what a release holds and why. This page says how to make one.

GitHub builds a **draft**. The release key stays on the maintainer's PC, so only `sign_release.py` there can
turn the draft into something a launcher accepts. Never put the key in a GitHub secret.

You need `git`, [`gh`](https://cli.github.com) (signed in) and [`uv`](https://docs.astral.sh/uv/), and the key in
`%APPDATA%\FreeRealmsRevival\release-signing-key.hex` (64 hex digits; `--key` names another file). Keep an offline
copy: launchers accept no other key, so if it is lost, every player must install again by hand.

## What runs where (2026-12-23)

**Tested** means that an automatic test starts it on that kind of machine. **Besides Windows on a PC, the game itself was played on one
Mac only, for minutes** ([what was seen](macos/README.md)). "New" means a job in the workflows that has **not run yet**.

| For | File | Built | Tested |
|---|---|---|---|
| Windows, PC: launcher | `FreeRealmsRevival-Setup-x64.exe`, `-x64.msi` | yes | yes |
| Windows 11, ARM: launcher | the same x64 files, in Windows' own emulation | yes | no |
| Windows 11, ARM: ARM launcher | `osfr-launcher-windows-arm64.exe`, without an installer ([more](windows/README.md#windows-on-arm)) | links on a PC; workflow job is new | new |
| Linux, PC: native launcher | `FreeRealmsRevival-x86_64.AppImage`, `free-realms-revival_amd64.deb` | new | new; the game never |
| Linux, ARM: native launcher | `-aarch64.AppImage`, `_arm64.deb` ([Wine there](linux/README.md#wine)) | new | new; the game never |
| Mac, Apple Silicon: native launcher | `FreeRealmsRevival.dmg` | on one Mac; workflow job is new | by hand on that Mac, with the game in Mach9; not in Wine 11.0 |
| Mac, Intel: native launcher | the same `.dmg` | the same | its page through Rosetta 2 on that Mac; Wine 11.0 hangs on GitHub's virtual Intel Macs |
| Server: Windows, PC | `free-realms-server-windows-x86_64.zip` | yes | yes |
| Server: Windows, ARM | `free-realms-server-windows-arm64.zip` | links on a PC; workflow job is new | no |
| Server: Linux, PC | `free-realms-server-linux-x86_64.tar.gz` | yes | yes, with systemd |
| Server: Linux, ARM | `free-realms-server-linux-aarch64.tar.gz` | links on a PC (musl); workflow job is new | no |
| Server: Mac, both kinds | `free-realms-server-macos-universal.zip` | on one Mac; workflow job is new | its own check passed on that Mac, both halves; no player joined |

On Linux `free-realms-server-linux-$(uname -m).tar.gz` names the right file. Change this table when a job has run.

A release needs every one of these files, and the native launcher and server for each kind of computer; without one of them no draft is
made, and the run names it (`packaging/release_files.py`). `sign_release.py` checks the same list again. Many of these jobs are new: run
"Packaging checks" first.

## No path of the builder's computer

A compiler writes the paths of source files into a program, and so the name of the account that built it. Every release build passes
`--remap-path-prefix` with the home folder, and `home_paths.py` refuses a program that still holds a path in one; `server_zip.py` and
`sign_release.py` ask it too. A program you built yourself without that flag cannot be packed or signed.

## Licences of the libraries

Every package holds `THIRD-PARTY-LICENSES.txt`: the licence texts of the Rust libraries in its programs, from the lock file,
and of the other parts: the C runtime in the Windows programs, the setup program, and the runtime of the AppImages.
After every change to a `Cargo.lock`, or to Rust's version, write them again and commit them:

```
cargo install cargo-about --locked --version 0.9.3   # once
python3 packaging/licenses.py                         # launcher, server, and the phone app where this checkout has it
```

The job "licenses" fails when a file is missing or old, and when a library has no licence, has no licence text, or has a
licence that is not in `packaging/licenses/about.toml`. Add a licence there only if it may be combined with
AGPL-3.0-or-later. `rust-std.txt` (Rust's own library) and `parts-*.txt` were put together by hand from the official sources, for the versions that
the releases are built with; the check fails when a workflow or `pins.sh` names another one.
The sign-in service (`identity/`) uses no library; the same check fails when it does.
Fonts, pictures, sounds and other files inside a program are listed in `packaging/licenses/embedded.toml`, with the licence text of those
that are somebody else's. The same check fails for a new file that is not in that list, and for a font without its text.
The AppImages begin with a small program that is linked with libfuse. Its licence (LGPL-2.1, section 6d) asks for the source at the same place, so
every release has `AppImage-runtime-source.tar.gz`. Never leave it out while there are AppImages.
A release also has `THIRD-PARTY-LICENSES.txt` as a file of its own, for the programs that are downloaded without a package.

## Our own packs

The launcher offers the packs that `packs/finished.txt` names, and downloads one only when the player asks for it. After a change to
one of them, give it a new `version` in its `mod.json`, then:

```
git add packs
python3 packaging/packs.py     # writes launcher/assets/packs.json, the list with every SHA-256 that the launcher holds
```

and commit both. `--out FOLDER` also writes the zips. "Packaging checks" fails when the list is old. `sign_release.py` makes the zips again
from the release's commit and puts them on the release, so there is nothing to upload by hand.

**Painted pictures** are not in Git; only their SHA-256 values are, in `packs/SHA256SUMS`. For such a pack, paint first, on the computer that runs
`packs.py` (two to three minutes, up to 7 GB of memory):

```
uv run --no-project --python 3.14.2 --with-requirements packs/tools/requirements.txt python packs/tools/build.py
```

It writes `packs/build` and compares every file with the list. Both tools then take the pictures from there, and stop at one that is missing,
different or left over. **The computer that signs does not paint: copy `packs/build` to it from the one that made the list.** Another kind of
computer paints slightly other pictures (a Windows PC did, for 38 files of 0.6.0), and they are refused.
`packs.py --check` also works without the pictures and names the packs whose pictures it did not check. So "Packaging checks" cannot see a
picture list that is newer than `packs.json`; `sign_release.py` does, and refuses.

## Cut a release

1. Set the new version in `launcher/Cargo.toml` and in `launcher/Cargo.lock` (the `osfr-launcher` entry), commit,
   and push to `main`. The version must be higher than every published one: launchers never go back.
2. Build the draft and wait for it:

   ```
   gh workflow run release.yml -R Thomasc33/free-realms-revival -f version=0.4.0
   gh run watch -R Thomasc33/free-realms-revival
   ```

   Pushing a tag `v0.4.0` does the same.
3. Write the notes. The first bullet under `## New` is the news line on the launcher's Play page.

   ```
   gh release edit v0.4.0 -R Thomasc33/free-realms-revival --notes-file notes.md
   ```
4. Check and sign. This downloads the draft, checks that our workflow built each file from that commit, makes the
   manifests for each kind of computer and `SHA256SUMS.txt`, signs them, uploads them, and compares what GitHub then holds. It stays a draft.

   ```
   git fetch origin
   uv run --no-project --python 3.14.2 --with-requirements packs/tools/requirements.txt python packs/tools/build.py   # the packs' pictures
   uv run --locked packaging/sign_release.py publish --tag v0.4.0 --upstream-tag v0.1.52
   ```

   `--upstream-tag` is the upstream server release that supplies the files we did not change. Use the newest one
   merged into `main`. Read the list of changed files it prints: anything you do not expect there is a reason to stop.
5. Try the draft's launcher and installers, then publish with the same command and `--yes`:

   ```
   uv run --locked packaging/sign_release.py publish --tag v0.4.0 --upstream-tag v0.1.52 --yes
   ```

The repository must be public to publish: players download without an account, and GitHub keeps build attestations
only for public repositories. To rehearse steps 2 to 4 while it is private, compare the SHA-256 values that the
workflow logged with those the tool prints, and add `--allow-unattested`. The tool refuses that option once the repository is public.

If one installer could not be built, `--allow-missing FreeRealmsRevival.dmg` goes on without it. Name every missing one, and say so in the notes.
The commit of a release must be on `main`.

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
uv run --no-project --with-requirements packaging/requirements.txt python packaging/test_sign_release.py
python3 packaging/test_packs.py
```

They use throwaway keys and never touch GitHub or the real key. One of them runs the launcher's own verifier over
the signatures; it needs `cargo`, or `LLVM_MINGW_ROOT` as in `launcher/build.ps1`. The release workflow runs them too.

To install a whole signed release into a scratch folder with upstream's files from GitHub (about 700 MB), see the ignored
test `a_signed_release_installs_with_live_upstream_files` in `launcher/tests/release.rs`.
