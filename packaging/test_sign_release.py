"""uv run --no-project --with-requirements packaging/requirements.txt python packaging/test_sign_release.py

Everything here uses throwaway keys and a stand-in for `gh`; the network and the real key are never
touched. The last check asks the launcher's own verifier, so it needs a Rust toolchain: it uses
launcher/build.ps1 when LLVM_MINGW_ROOT is set, else `cargo`, and is skipped without either.
"""
import contextlib
import gzip
import io
import json
import os
import re
import shutil
import struct
import subprocess
import sys
import tarfile
import tempfile
import unittest
import zipfile
from pathlib import Path
from unittest import mock

import packs
import release_files
import server_zip
import sign_release as tool
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey

TAG, UPSTREAM = "v0.4.0", "v0.1.52"
real_run = tool.run
real_packs = packs.make


def packs_without_paint(commit, run):
    """The packs, also where nobody painted their pictures, as on GitHub: the row of such a pack is the list's, and its zip
    lacks them. The tool itself refuses that; packaging/test_packs.py tests it."""
    made = real_packs(commit, run, unpainted := [])
    packs.check(made, unpainted)
    return made


def header(platform):
    """The start of a program for that kind of computer: as much of it as `kinds` looks at."""
    if platform.startswith("windows"):
        machine = 0xAA64 if platform.endswith("arm64") else 0x8664
        return b"MZ".ljust(0x3C, b"\0") + (0x40).to_bytes(4, "little") + b"PE\0\0" + machine.to_bytes(2, "little")
    if platform.startswith("linux"):
        return b"\x7fELF\x02\x01".ljust(18, b"\0") + (183 if platform.endswith("arm64") else 62).to_bytes(2, "little")
    if platform == "macos-universal":
        halves = [header("macos-x64"), header("macos-arm64")]
        table = [struct.pack(">5I", part, 0, 64 + 8 * at, 8, 0) for at, part in enumerate((0x01000007, 0x0100000C))]
        return (bytes.fromhex("cafebabe00000002") + b"".join(table)).ljust(64, b"\0") + b"".join(halves)
    processor = 0x0100000C if platform.endswith("arm64") else 0x01000007
    return bytes.fromhex("cffaedfe") + processor.to_bytes(4, "little")


def linux_files(platform):
    """{name: (mode, bytes)} of what packaging/linux/build-server.sh packs, with stand-ins for the programs."""
    def ours(path):
        return tool.run("git", "show", f"HEAD:{path}", binary=True)
    files = {f"bin/{name.removesuffix('.exe')}": (0o755, header(platform) + name.encode()) for name in tool.ZIP_PROGRAMS}
    for path in ("packaging/linux/server/README.md", "packaging/linux/server/free-realms-server.service",
                 "packaging/linux/server/prepare.py", "LICENSE", "LICENSE-Apache-2.0.txt", "NOTICE", "launcher/release-key.pub"):
        files[Path(path).name] = 0o644, ours(path)
    files["THIRD-PARTY-LICENSES.txt"] = 0o644, ours("packaging/licenses/THIRD-PARTY-LICENSES-server.txt")
    files["install.sh"] = 0o755, ours("packaging/cloud/install.sh")
    files["VERSION"] = 0o644, TAG[1:].encode() + b"\n"
    return files


def linux_archive(files, *more, uid=0):
    """The .tar.gz with these files; `more` are entries of any kind."""
    out = io.BytesIO()
    time = int(tool.run("git", "show", "-s", "--format=%ct", "HEAD"))
    with tarfile.open(fileobj=out, mode="w:gz", format=tarfile.GNU_FORMAT) as archive:
        for folder in ("free-realms-server", "free-realms-server/bin"):
            item = tarfile.TarInfo(folder)
            item.type, item.mode, item.mtime = tarfile.DIRTYPE, 0o755, time
            archive.addfile(item)
        for name, (mode, data) in files.items():
            item = tarfile.TarInfo("free-realms-server/" + name)
            item.mode, item.size, item.mtime, item.uid = mode, len(data), time, uid
            archive.addfile(item, io.BytesIO(data))
        for item in more:
            item.mtime = time
            archive.addfile(item)
    return out.getvalue()


class FakeGitHub:
    """The draft release, and the few gh and git calls that `publish` makes."""

    def __init__(self, assets):
        self.assets = dict(assets)
        self.draft, self.private, self.published = True, False, []
        self.unattested, self.calls = set(), []
        self.version = TAG[1:]
        self.tamper = None
        self.on_main = True
        self.notes = "## New\n- A feature\n"

    def run(self, *command, binary=False, stdin=None):
        self.calls.append(command)
        text = " ".join(map(str, command))
        flag = lambda name: command[command.index(name) + 1]
        if text.startswith("gh release view"):
            return json.dumps({"tagName": TAG, "isDraft": self.draft, "targetCommitish": "a" * 40, "body": self.notes, "assets": [
                {"name": n, "digest": "sha256:" + tool.sha256(b)} for n, b in self.assets.items()]})
        if text.startswith("gh release download"):
            for at, word in enumerate(command):
                if word == "-p":
                    Path(flag("-D"), command[at + 1]).write_bytes(self.assets[command[at + 1]])
            return ""
        if text.startswith("gh release upload"):
            for path in command[command.index("--clobber") + 1:]:
                self.assets[Path(path).name] = Path(path).read_bytes()
            if self.tamper:
                self.assets[self.tamper] += b"!"
            return ""
        if text.startswith("gh release list"):
            return json.dumps([{"tagName": t} for t in self.published])
        if text.startswith("gh release edit"):
            assert "--draft=false" in command
            self.draft = False
            return ""
        if text.startswith("gh repo view"):
            return json.dumps({"isPrivate": self.private})
        if text.startswith("gh attestation verify"):
            assert flag("--source-digest") == "a" * 40 and flag("--signer-workflow") == tool.WORKFLOW
            if Path(command[3]).name in self.unattested:
                raise tool.Refused("no attestations")
            return ""
        if text.startswith("git ls-remote"):
            # As git does it, also with the refs that somebody named to look like the real ones.
            return "\n".join("c" * 40 + f"\t{name[:10]}a/{name}" for name in command[3:]) + (
                "\n" + "b" * 40 + "\trefs/heads/main" if text.endswith("refs/heads/main") else "")
        if text.startswith("git merge-base --is-ancestor"):
            assert command[3:] == ("a" * 40, "b" * 40)
            if not self.on_main:
                raise tool.Refused("exit code 1")
            return ""
        if text.startswith("git cat-file -e"):
            return ""
        if text.endswith("launcher/Cargo.toml"):
            return f'[package]\nname = "osfr-launcher"\nversion = "{self.version}"'
        if text.endswith("launcher/release-key.pub"):
            return tool.PUBLIC_KEY.read_text()
        if text.startswith(("git ls-tree", "git show -s")) or text.endswith(packs.LIST):
            command = [word.replace("a" * 40, "HEAD") for word in command]
        assert command[0] == "git" and command[1] in ("ls-tree", "cat-file", "show"), text
        return real_run(*command, binary=binary, stdin=stdin)


class SignRelease(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        """What the workflow built, with stand-ins for the programs. Packing the content is slow: once."""
        cls.repository = tool.repository_files("HEAD")
        cls.built = {name: b"MZ ours " + name.encode() for name in (*tool.REQUIRED, "freerealms-server.exe")}
        with tempfile.TemporaryDirectory() as temp, contextlib.redirect_stdout(io.StringIO()):
            for name in tool.ZIP_PROGRAMS:
                Path(temp, name).write_bytes(cls.built[name])
            server_zip.pack(TAG[1:], temp, Path(temp, tool.SERVER_ZIP))
            cls.built[tool.SERVER_ZIP] = Path(temp, tool.SERVER_ZIP).read_bytes()
            for name in tool.ZIP_PROGRAMS:  # other computers have programs of their own
                Path(temp, name).write_bytes(header("windows-arm64") + name.encode())
                Path(temp, name.removesuffix(".exe")).write_bytes(header("macos-universal") + name.encode())
            for name in tool.OTHER_SERVER_ZIPS:
                server_zip.pack(TAG[1:], temp, Path(temp, name))
                cls.built[name] = Path(temp, name).read_bytes()
            for platform in ("linux-x64", "linux-arm64"):
                cls.built[tool.NATIVE_SERVERS[platform]] = linux_archive(linux_files(platform))
        cls.built |= {name: header(platform) + b"launcher" for platform, name in tool.NATIVE_LAUNCHERS.items()}
        del cls.built["freerealms-server.exe"]  # only inside the zip

    def setUp(self):
        self.temp = Path(tempfile.mkdtemp(prefix="osfr-sign-test-"))
        self.addCleanup(shutil.rmtree, self.temp, ignore_errors=True)  # Git's files are read-only, and Windows then keeps them
        quiet = contextlib.redirect_stdout(io.StringIO())
        quiet.__enter__()
        self.addCleanup(quiet.__exit__, None, None, None)
        self.key = Ed25519PrivateKey.generate()
        self.key_file = self.temp / "key.hex"
        self.key_file.write_text(self.key.private_bytes_raw().hex() + "\r\n")
        public = self.temp / "release-key.pub"
        public.write_bytes(self.key.public_key().public_bytes_raw().hex().encode() + b"\r\n")
        upstream = Ed25519PrivateKey.generate()

        # Upstream's release: our unchanged bank.json, other settings and tips, and its own gateway.
        bank = self.repository["content/bank.json"]
        files = [tool.entry_for(p, d, a) for p, d, a in [
            ("bin/osfr-gateway.exe", b"MZ theirs", "g"), ("bin/osfr-login.exe", b"MZ theirs", "l"),
            ("bin/osfr-account.exe", b"MZ theirs", "a"), ("content/bank.json", bank, "bank"),
            ("content/housing_settings.json", b"{}", "housing"), ("content/splash_screens.json", b"old", "splash"),
            ("terrain/zone_0.hgt", b"land", "land")]]
        self.theirs = self.temp / "upstream"
        self.theirs.mkdir()
        raw = json.dumps({"version": 1, "tag": UPSTREAM, "files": files}).encode()
        (self.theirs / tool.SERVER_MANIFEST).write_bytes(raw)
        (self.theirs / f"{tool.SERVER_MANIFEST}.sig").write_bytes(upstream.sign(raw))
        for name, data in self.built.items():
            (self.temp / name).write_bytes(data)

        painted = mock.patch.object(packs, "make", packs_without_paint)
        painted.start()
        self.addCleanup(painted.stop)
        verified = tool.upstream_manifest
        for name, value in {"PUBLIC_KEY": public,
                            "UPSTREAM_KEY": upstream.public_key().public_bytes_raw().hex(),
                            "upstream_manifest": lambda tag, folder=None: verified(tag, folder or self.theirs)}.items():
            patch = mock.patch.object(tool, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def publish(self, hub, *extra):
        with mock.patch.object(tool, "run", hub.run):
            tool.main(["publish", "--tag", TAG, "--upstream-tag", UPSTREAM, "--key", str(self.key_file), *extra])

    def refused(self, text, call, *args):
        with self.assertRaises(SystemExit) as stop:
            call(*args)
        self.assertIn(text, str(stop.exception))

    def test_manifests_take_ours_where_it_differs_and_upstream_elsewhere(self):
        out = self.temp / "out"
        tool.main(["manifest", "--tag", TAG, "--upstream-tag", UPSTREAM, "--launcher",
                   str(self.temp / tool.LAUNCHER), "--server", str(self.temp), "--out", str(out)])
        manifest = json.loads((out / tool.SERVER_MANIFEST).read_bytes())
        self.assertEqual((manifest["version"], manifest["tag"]), (1, TAG))
        entries = {e["path"]: e for e in manifest["files"]}
        for path in ("content/bank.json", "terrain/zone_0.hgt"):
            self.assertEqual(entries[path]["upstream"], UPSTREAM, path)
        gateway = entries["bin/osfr-gateway.exe"]
        self.assertNotIn("upstream", gateway)
        self.assertEqual(gateway["asset"], "osfr-gateway.exe")
        self.assertEqual(gateway["sha256"], tool.sha256(self.built["osfr-gateway.exe"]))
        # Decorating needs the first, and the second is the tips without the membership offers.
        for path in ("content/housing_settings.json", "content/splash_screens.json"):
            self.assertNotIn("upstream", entries[path], path)
            data = (out / entries[path]["asset"]).read_bytes()
            self.assertEqual(data, self.repository[path])
            self.assertEqual((entries[path]["size"], entries[path]["sha256"]), (len(data), tool.sha256(data)))
            self.assertNotIn(b"\r\n", data, "git's bytes, not a Windows checkout's")
        settings = json.loads(self.repository["content/housing_settings.json"])
        self.assertIs(settings["creative_catalog"], False)  # upstream's `true` breaks decorating
        self.assertIn("content/item-table.json", entries, "data/release belongs to the content too")
        self.assertFalse(any("admin-web/test" in path for path in entries))
        launcher = json.loads((out / tool.LAUNCHER_MANIFEST).read_bytes())
        self.assertEqual([e["path"] for e in launcher["files"]], [tool.LAUNCHER])

    def test_upstream_must_have_signed_its_manifest_for_that_tag(self):
        self.refused("form v1.2.3", tool.main, ["manifest", "--tag", TAG, "--upstream-tag", "latest",
                                                 "--launcher", "x", "--server", "x", "--out", str(self.temp)])
        with self.assertRaisesRegex(tool.Refused, "not a version 1 manifest"):
            tool.upstream_manifest("v0.1.53")
        path = self.theirs / tool.SERVER_MANIFEST
        path.write_bytes(path.read_bytes() + b" ")
        with self.assertRaisesRegex(tool.Refused, "not signed by upstream"):
            tool.upstream_manifest(UPSTREAM)

    def test_signatures_are_raw_and_only_the_release_key_signs(self):
        path = self.temp / "file"
        path.write_bytes(b"release bytes")
        tool.main(["sign", "--key", str(self.key_file), str(path)])
        signature = (self.temp / "file.sig").read_bytes()
        self.assertEqual(len(signature), 64)
        self.key.public_key().verify(signature, b"release bytes")
        wrong = self.temp / "wrong.hex"
        seed = Ed25519PrivateKey.generate().private_bytes_raw().hex()
        for text, says in [(seed, "does not belong"), (seed[:-2], "64 hex digits"), ("secret!", "not hexadecimal")]:
            wrong.write_text(text)
            self.refused(says, tool.main, ["sign", "--key", str(wrong), str(path)])
        wrong.unlink()
        self.refused("No signing key", tool.main, ["sign", "--key", str(wrong), str(path)])

    def test_publish_signs_a_draft_and_publishes_only_with_yes(self):
        hub = FakeGitHub(self.built)
        self.publish(hub)
        self.assertTrue(hub.draft, "still a draft without --yes")
        public = self.key.public_key()
        for name in (tool.LAUNCHER_MANIFEST, tool.SERVER_MANIFEST, tool.SUMS):
            public.verify(hub.assets[name + ".sig"], hub.assets[name])
        sums = dict(reversed(line.split("  ")) for line in hub.assets[tool.SUMS].decode().splitlines())
        self.assertEqual(sums, {n: tool.sha256(b) for n, b in hub.assets.items() if not n.startswith(tool.SUMS)})
        self.publish(hub, "--yes")  # the same command again
        self.assertFalse(hub.draft)
        self.refused("already published", self.publish, hub, "--yes")

    def test_every_kind_of_computer_gets_its_own_programs(self):
        hub = FakeGitHub(self.built)
        self.publish(hub)
        windows = {e["path"]: e for e in json.loads(hub.assets[tool.SERVER_MANIFEST])["files"]}
        self.assertNotIn("platform", json.loads(hub.assets[tool.SERVER_MANIFEST]), "old launchers refuse it")
        for platform, asset in tool.NATIVE_LAUNCHERS.items():
            ending = ".exe" if platform.startswith("windows") else ""
            for kind in ("launcher", "server"):
                name = f"{kind}-manifest-{platform}.json"
                self.key.public_key().verify(hub.assets[name + ".sig"], hub.assets[name])
                manifest = json.loads(hub.assets[name])
                self.assertEqual((manifest["version"], manifest["tag"], manifest["platform"]), (1, TAG, platform))
                entries = {e["path"]: e for e in manifest["files"]}
                if kind == "launcher":
                    self.assertEqual({p: e["asset"] for p, e in entries.items()}, {"osfr-launcher" + ending: asset})
                for path, entry in entries.items():
                    if path.startswith("bin/osfr-") or kind == "launcher":
                        data = hub.assets[entry["asset"]]
                        self.assertIn(platform, tool.kinds(data), path)
                        self.assertEqual((entry["size"], entry["sha256"]), (len(data), tool.sha256(data)))
                    else:
                        self.assertEqual(entry, windows[path])
                if kind == "server":
                    self.assertEqual(len(entries), len(windows))

    def test_no_release_without_a_launcher_and_a_server_for_every_kind_of_computer(self):
        for name in (*tool.NATIVE_LAUNCHERS.values(), *tool.NATIVE_SERVERS.values()):
            hub = FakeGitHub({n: b for n, b in self.built.items() if n != name})
            self.refused(f"The draft lacks {name}", self.publish, hub, "--allow-missing", name)
        archive = tool.NATIVE_SERVERS["linux-x64"]
        files = {name: data for name, data in linux_files("linux-x64").items() if name != "bin/osfr-gateway"}
        hub = FakeGitHub({**self.built, archive: linux_archive(files)})
        self.refused(f"{archive} lacks bin/osfr-gateway", self.publish, hub)

    def test_a_program_for_another_kind_of_computer_is_refused(self):
        mixed = {"osfr-launcher-macos-arm64": self.built["osfr-launcher-macos-x64"]}
        self.refused("is not a program for macos-arm64", self.publish, FakeGitHub({**self.built, **mixed}))
        unproven = FakeGitHub(self.built)
        unproven.unattested = {"osfr-launcher-linux-x64"}
        self.refused("No proof", self.publish, unproven)
        for data in (b"", b"MZ", b"MZ" + b"\xff" * 80, b"\x7fELF", bytes.fromhex("cafebabeffffffff"), b"\xcf\xfa\xed\xfe"):
            self.assertEqual(tool.kinds(data), set())

    def test_a_program_that_names_its_builders_home_folder_is_refused(self):
        for path in (rb"/Users/runner/.cargo/registry", rb"/home/runner/work", rb"C:\Users\runneradmin\.cargo"):
            for name in ("osfr-launcher-linux-x64", "osfr-gateway.exe"):
                built = {**self.built, name: self.built[name] + b"\0" + path + b"\0"}
                self.refused("the computer it was built on", self.publish, FakeGitHub(built))
        plain = rb"~/.cargo/registry /users/list C:\users\steamuser C:\Users\Rowan\AppData /home/runner/work/llvm-mingw/llvm-mingw/x.hpp"
        self.assertEqual(tool.home_paths.found(plain), [])

    def test_publish_refuses_anything_unproven(self):
        def hub(**change):
            made = FakeGitHub(self.built)
            for name, value in change.items():
                setattr(made, name, value)
            return made
        attempts = {
            "No proof": hub(unattested={"osfr-gateway.exe"}),
            "<< RESULT, how it ran": hub(notes="## New\n<< RESULT, how it ran\n"),
            "is not version 0.4.0": hub(version="0.4.1"),
            "is not newer": hub(published=["v0.10.0"]),
            "other bytes than were signed": hub(tamper="osfr-login.exe"),
            "does not have: evil.exe": hub(assets={**self.built, "evil.exe": b"MZ"}),
            "The draft lacks osfr-login.exe": hub(assets={n: b for n, b in self.built.items() if n != "osfr-login.exe"}),
            "lacks FreeRealmsRevival.dmg": hub(assets={n: b for n, b in self.built.items() if n != "FreeRealmsRevival.dmg"}),
            "is private": hub(private=True),
            "is not on GitHub's main": hub(on_main=False),
        }
        for text, made in attempts.items():
            with self.subTest(text):
                self.refused(text, self.publish, made, "--yes")
                self.assertTrue(made.draft)
        public = hub(unattested={"osfr-gateway.exe"})
        for more in ([], ["--yes"]):
            self.refused("is public", self.publish, public, "--allow-unattested", *more)
        self.assertEqual(public.assets, self.built, "nothing was signed")
        self.publish(hub(unattested={"osfr-gateway.exe"}, private=True), "--allow-unattested")
        some = hub(assets={n: b for n, b in self.built.items() if n != "FreeRealmsRevival.dmg"})
        self.refused("lacks FreeRealmsRevival.dmg", self.publish, some, "--allow-missing", "FreeRealmsRevival-x64.msi")
        self.refused("not missing: FreeRealmsRevival-x64.msi", self.publish, some, "--allow-missing", "FreeRealmsRevival.dmg",
                     "FreeRealmsRevival-x64.msi")
        self.publish(some, "--allow-missing", "FreeRealmsRevival.dmg")
        with contextlib.redirect_stderr(io.StringIO()):
            self.refused("2", self.publish, some, "--allow-missing", "--yes")  # it must name the files
        self.assertTrue(some.draft)
        bare = hub(assets={n: b for n, b in self.built.items() if n not in tool.PACKAGES})
        self.refused("no installer at all", self.publish, bare, "--yes", "--allow-missing", *tool.PACKAGES)
        no_launcher = hub(assets={n: b for n, b in self.built.items() if n != tool.LAUNCHER})
        self.refused("lacks osfr-launcher.exe", self.publish, no_launcher, "--allow-missing", tool.LAUNCHER)
        for name in (tool.LICENSES, tool.RUNTIME_SOURCE):
            without = hub(assets={n: b for n, b in self.built.items() if n != name})
            self.refused("lacks " + name, self.publish, without, "--allow-missing", name)

    def test_the_draft_needs_every_file_and_names_the_missing_ones(self):
        artifacts, assets, notes = self.temp / "artifacts", self.temp / "assets", self.temp / "notes.md"
        for name, artifact in release_files.REQUIRED.items():
            (artifacts / artifact / "deeper").mkdir(parents=True, exist_ok=True)
            (artifacts / artifact / "deeper" / name).write_bytes(name.encode())
        release_files.main(artifacts, assets, notes)
        self.assertEqual({path.name for path in assets.iterdir()}, set(release_files.REQUIRED))
        self.assertIn(tool.LICENSES, notes.read_text())
        shutil.rmtree(assets)
        shutil.copy(artifacts / "package-macos/deeper/FreeRealmsRevival.dmg", artifacts / "package-macos")
        for artifact in ("launcher-linux-arm64", "package-server-macos", "licenses"):
            shutil.rmtree(artifacts / artifact)  # a failed job leaves no artifact
        with self.assertRaises(SystemExit) as stop:
            release_files.main(artifacts, assets, notes)
        for says in ("holds 0 files named osfr-launcher-linux-arm64", "holds 0 files named THIRD-PARTY-LICENSES.txt", "holds 0 files named free-realms-server-macos-universal.zip",
                     "holds 2 files named FreeRealmsRevival.dmg"):
            self.assertIn(says, str(stop.exception))
        self.assertFalse(assets.exists(), "no half a release")

    def test_the_server_zip_holds_exactly_what_the_release_signs(self):
        def check(change):
            with zipfile.ZipFile(self.temp / tool.SERVER_ZIP) as old:
                files = {name.removeprefix(server_zip.TOP): old.read(name) for name in old.namelist()}
            change(files)
            with zipfile.ZipFile(self.temp / "changed.zip", "w") as new:
                for name, data in files.items():
                    new.writestr(server_zip.TOP + name, data)
            entries = [tool.entry_for(p, d, "x") for p, d in self.repository.items()]
            tool.check_server_zip(self.temp / "changed.zip", self.temp, entries, TAG[1:])
        check(lambda files: None)
        for name in ("osfr-gateway.exe", "content/housing_settings.json", "keys/server.id", "client/Resources/Models.txt"):
            with self.assertRaisesRegex(tool.Refused, "does not sign: " + name):
                check(lambda files: files.update({name: b"other"}))
        for name in ("freerealms-server.exe", "content/quests.json", "admin-web/index.html", "NOTICE", "THIRD-PARTY-LICENSES.txt"):
            with self.assertRaisesRegex(tool.Refused, "lacks " + name):
                check(lambda files: files.pop(name))

    def test_the_server_zips_for_other_computers_hold_only_their_programs_and_signed_content(self):
        entries = [tool.entry_for(p, d, "x") for p, d in self.repository.items()]
        for name, ending in tool.OTHER_SERVER_ZIPS.items():
            tool.check_server_zip(self.temp / name, self.temp, entries, TAG[1:])
            with self.assertRaisesRegex(tool.Refused, "says it is version"):
                tool.check_server_zip(self.temp / name, self.temp, entries, "99.0.0")
            program = "osfr-gateway" + ending
            with zipfile.ZipFile(self.temp / name) as archive:
                if not ending:
                    self.assertEqual(archive.getinfo(server_zip.TOP + program).external_attr >> 16, 0o100755)
            for file, says in (("keys/server.id", "does not sign: keys/server.id"),
                               ("osfr-gateway" + ("" if ending else ".exe"), "does not sign: osfr-gateway"),
                               (program, f"{program} is not a program for " + ("macos" if not ending else "windows") + "-arm64")):
                shutil.copy(self.temp / name, self.temp / "good.zip")
                with zipfile.ZipFile(self.temp / name, "a") as archive:
                    archive.writestr(server_zip.TOP + file, header("windows-x64") + b"other")
                with self.assertRaisesRegex(tool.Refused, says):
                    tool.check_server_zip(self.temp / name, self.temp, entries, TAG[1:])
                shutil.copy(self.temp / "good.zip", self.temp / name)
        with self.assertRaisesRegex(tool.Refused, "not a program for macos-arm64 and macos-x64"):
            (self.temp / "freerealms-server").write_bytes(header("macos-arm64") + b"one kind only")
            server_zip.pack(TAG[1:], self.temp, self.temp / "free-realms-server-macos-universal.zip")

    def test_the_linux_server_archives_hold_exactly_what_the_commit_has(self):
        # install.sh from this archive becomes the updater that runs as root on every rented server.
        link = tarfile.TarInfo("free-realms-server/content")
        link.type, link.linkname = tarfile.SYMTYPE, "/etc"
        second = tarfile.TarInfo("free-realms-server/NOTICE")
        outside = tarfile.TarInfo("../install.sh")
        for platform in ("linux-x64", "linux-arm64"):
            name, good = tool.NATIVE_SERVERS[platform], linux_files(platform)
            other = header("linux-arm64" if platform == "linux-x64" else "linux-x64") + b"other"
            cases = {
                "does not sign: keys/server.id": linux_archive({**good, "keys/server.id": (0o600, b"secret")}),
                "does not sign: install.sh": linux_archive({**good, "install.sh": (0o755, b"#!/bin/sh\n")}),
                "does not sign: prepare.py": linux_archive({**good, "prepare.py": (0o4755, good["prepare.py"][1])}),
                "says it is version '0.1.0'": linux_archive({**good, "VERSION": (0o644, b"0.1.0\n")}),
                "lacks THIRD-PARTY-LICENSES.txt": linux_archive(
                    {file: data for file, data in good.items() if file != "THIRD-PARTY-LICENSES.txt"}),
                "bin/freerealms-server is not a program for": linux_archive({**good, "bin/freerealms-server": (0o755, other)}),
                "does not sign: content": linux_archive(good, link),
                "does not sign: NOTICE": linux_archive(good, second),
                "does not sign: ../install.sh": linux_archive(good, outside),
                "has another owner": linux_archive(good, uid=1000),
                "after its gzip data": linux_archive(good) + bytes(16),
            }
            for says, data in cases.items():
                with self.subTest(says, platform=platform):
                    (self.temp / name).write_bytes(data)
                    with self.assertRaisesRegex(tool.Refused, re.escape(says)):
                        tool.check_linux_archive(self.temp / name, platform, "HEAD", TAG[1:])
            # What Python's tarfile does not see but GNU tar unpacks, and the other way round.
            plain = gzip.decompress(linux_archive(good))
            end = len(plain.rstrip(b"\0")) + 511 & ~511
            evil = tarfile.TarInfo("free-realms-server/install.sh").tobuf(tarfile.GNU_FORMAT)
            for what, header_at in {"device": 329, "size": 124, "mode": 100, "time": 136, "prefix": 345, "none": None}.items():
                changed = bytearray(evil)
                if header_at:
                    changed[header_at:header_at + 7] = b"zzzzzzz"
                changed[148:156] = b"%06o\0 " % (sum(changed[:148]) + 256 + sum(changed[156:]))
                for start in (end, end + 1024):
                    raw = plain[:start].ljust(start, b"\0") + bytes(changed) + bytes(1024)
                    (self.temp / name).write_bytes(gzip.compress(raw, 1))
                    with self.subTest(what, at=start - end), self.assertRaises(tool.Refused):
                        tool.check_linux_archive(self.temp / name, platform, "HEAD", TAG[1:])
            link_with_size = tarfile.TarInfo("free-realms-server/bin")  # who skips the size, and who takes it for the next entry?
            link_with_size.type, link_with_size.linkname, link_with_size.size = tarfile.SYMTYPE, "x", 512
            raw = plain[:end] + link_with_size.tobuf(tarfile.GNU_FORMAT) + evil + bytes(1024)
            (self.temp / name).write_bytes(gzip.compress(raw, 1))
            with self.assertRaisesRegex(tool.Refused, "odd entry"):
                tool.check_linux_archive(self.temp / name, platform, "HEAD", TAG[1:])
            hub = FakeGitHub({**self.built, name: next(iter(cases.values()))})
            self.refused("does not sign: keys/server.id", self.publish, hub, "--yes")
            self.assertTrue(hub.draft)

    @unittest.skipIf(sys.version_info < (3, 11), "licenses.py needs tomllib")
    def test_a_pack_is_released_only_as_the_launcher_knows_it(self):
        """The zips are made twice, for the launcher's list and here. A pack holds what its folder says, and nothing else."""
        mod = json.dumps({"format": 2, "id": "plus-hat", "name": "Hat", "version": "1.0.0", "author": "Us", "description": "A hat."})
        files = {"mod.json": mod.encode(), "client/hat.png": b"picture", "source/hat.svg": b"drawing"}
        row, data = packs.pack("plus-hat", files)
        self.assertEqual(packs.pack("plus-hat", dict(reversed(files.items()))), (row, data))
        self.assertEqual(zipfile.ZipFile(io.BytesIO(data)).namelist(), ["client/hat.png", "mod.json"])
        self.assertFalse(row["world"])
        self.assertTrue(packs.pack("plus-hat", {**files, "server/items.json": b"{}"})[0]["world"])
        for wrong in ({"notes.exe": b""}, {"client/HAT.png": b""}, {"client/../hat.png": b""}, {"mod.json": mod.replace("plus-hat", "x-hat").encode()}):
            with self.assertRaises(packs.Wrong):
                packs.pack("plus-hat", {**files, **wrong})

        hub = FakeGitHub(self.built)
        with mock.patch.object(packs, "make", lambda commit, run: [(row, data)]):
            self.refused("list of packs", self.publish, hub)
            real = hub.run
            hub.run = lambda *command, **more: json.dumps([row]) if str(command[-1]).endswith(packs.LIST) else real(*command, **more)
            self.publish(hub)
        self.assertEqual(hub.assets[row["asset"]], data)
        self.assertIn(f"{row['sha256']}  {row['asset']}", hub.assets[tool.SUMS].decode())

    def test_the_licence_check_sees_files_of_others_by_content_and_place(self):
        import licenses
        (self.temp / "app/tests").mkdir(parents=True)
        listed = '[[launcher]]\nwhat = "a picture"\n%s\nfiles = ["app/a.png"]\n[[launcher]]\nwhat = "data"\nfiles = ["app/data/*"]\n'
        (self.temp / "app/a.png").write_bytes(b"\x89PNG")
        (self.temp / "app/data").mkdir()

        def check(reason='no_text = "ours"', **files):
            (self.temp / "embedded.toml").write_text(listed % reason)
            for name, data in files.items():
                (self.temp / "app" / name.replace("__", "/")).write_bytes(data)
            subprocess.run(["git", "add", "app"], cwd=self.temp, check=True, capture_output=True)
            licenses.embedded("launcher")
            subprocess.run(["git", "rm", "-rqf", "--cached", "app"], cwd=self.temp, check=True)
        subprocess.run(["git", "init", "-q"], cwd=self.temp, check=True)
        with mock.patch.multiple(licenses, ROOT=self.temp, HERE=self.temp, FOLDERS={"launcher": ("app",)}):
            check(data__list=b"text")
            self.refused("needs text, or no_text", check, "")
            self.refused("app/tests/table", lambda: check(**{"tests__table.json": b"{}"}))
            (self.temp / "app/tests/table.json").unlink()
            self.refused("app/data/font.bin", lambda: check(**{"data__font.bin": b"\0\1\0\0\0\x0f\0\x80"}))

    def test_the_launcher_accepts_these_signatures(self):
        launcher = tool.ROOT / "launcher"
        test = ["--lib", "signed_release_files_are_accepted", "--", "--ignored"]
        if os.name == "nt" and os.environ.get("LLVM_MINGW_ROOT"):
            words = ",".join(f"'{word}'" for word in test)
            command = ["powershell", "-NoProfile", "-ExecutionPolicy", "Bypass", "-Command",
                       f"& '{launcher / 'build.ps1'}' test -TestArgs {words}; exit $LASTEXITCODE"]
        elif (os.name == "nt" or sys.platform == "darwin") and shutil.which("cargo"):
            command = ["cargo", "test", "--locked", "--manifest-path", str(launcher / "Cargo.toml"), *test]
        else:
            self.skipTest("the launcher's verifier needs Windows or macOS and a Rust toolchain")
        hub = FakeGitHub(self.built)
        self.publish(hub)
        signed = self.temp / "signed"
        signed.mkdir()
        for name, data in hub.assets.items():
            (signed / name).write_bytes(data)
        shutil.copy(tool.PUBLIC_KEY, signed / "release-key.pub")
        env = {**os.environ, "OSFR_SIGNED_DIR": str(signed), "OSFR_SIGNED_TAG": TAG}

        def verdict():
            done = subprocess.run(command, env=env, capture_output=True, text=True, errors="replace")
            return done.returncode, done.stdout + done.stderr
        code, text = verdict()
        self.assertEqual(code, 0, text)
        self.assertIn("1 passed", text)
        path = signed / tool.SERVER_MANIFEST
        path.write_bytes(path.read_bytes().replace(b"v0.4.0", b"v0.4.1"))
        code, text = verdict()
        self.assertNotEqual(code, 0, "an edited manifest must fail")
        self.assertIn("not signed by the release key", text)


if __name__ == "__main__":
    unittest.main()
