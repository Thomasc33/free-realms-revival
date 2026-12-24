"""The community server list: python -m unittest tests/test_servers.py"""

import contextlib
import datetime
import hashlib
import importlib.util
import io
import ipaddress
import json
import os
import re
import socket
import struct
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("servers", ROOT / "scripts" / "servers.py")
servers = importlib.util.module_from_spec(spec)
spec.loader.exec_module(servers)

NOW = datetime.datetime(2026, 12, 21, 12, 0, tzinfo=datetime.timezone.utc)


def compress(point):
    x, y, z, _ = point
    inverse = pow(z, -1, servers.P)
    x, y = x * inverse % servers.P, y * inverse % servers.P
    return (y | (x & 1) << 255).to_bytes(32, "little")


def sign(seed, message):
    """RFC 8032 signing, for the fake server only."""
    digest = hashlib.sha512(seed).digest()
    a = int.from_bytes(digest[:32], "little") & (1 << 254) - 8 | 1 << 254
    key = compress(servers._multiply(a, servers.BASE_POINT))
    r = int.from_bytes(hashlib.sha512(digest[32:] + message).digest(), "little") % servers.ORDER
    point = compress(servers._multiply(r, servers.BASE_POINT))
    h = int.from_bytes(hashlib.sha512(point + key + message).digest(), "little") % servers.ORDER
    return key, point + ((r + h * a) % servers.ORDER).to_bytes(32, "little")


SEEDS = [bytes([n]) * 32 for n in range(1, 6)]
KEYS = [sign(seed, b"")[0].hex() for seed in SEEDS]


def entry(n=0, **changes):
    return {
        "name": f"Housing Party {n}",
        "description": "Come decorate",
        "address": f"8.8.4.{n + 1}:20042",
        "broker": f"8.8.4.{n + 1}:20043",
        "identity": f"{n:02x}" * 32,
        "listing_key": KEYS[n],
        "owner": "some-host",
        "region": "EU",
        "terms": servers.TERMS[-1],
        **changes,
    }


def rules(**changes):
    return {"cheats": False, "cheats_used": False, "starting_coins": 500, "coin_rate": 100, "xp_rate": 200, **changes}


def refused(test, call, *args):
    with test.assertRaises(servers.Refused) as caught:
        call(*args)
    return str(caught.exception)


class Folder(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.folder = Path(temporary.name)

    def put(self, slug, value):
        text = value if isinstance(value, str) else json.dumps(value)
        (self.folder / f"{slug}.json").write_text(text, encoding="utf-8")


class Rules(Folder):
    def test_a_good_entry_passes_and_the_schema_says_the_same_as_the_code(self):
        servers.check_entry(entry())
        servers.check_entry(entry(website="https://example.org/a/b", description=""))
        servers.check_entry(entry(address="[2606:4700::1111]:20042", broker="[2606:4700::1111]:20043"))
        schema = json.loads((ROOT / "servers/schema/server.schema.json").read_text(encoding="utf-8"))
        self.assertEqual(tuple(schema["required"]), servers.REQUIRED)
        self.assertEqual(set(schema["properties"]), {*servers.REQUIRED, *servers.OPTIONAL})
        self.assertEqual(tuple(schema["properties"]["region"]["enum"]), servers.REGIONS)
        self.assertEqual(tuple(schema["properties"]["terms"]["enum"]), servers.TERMS)
        shape = schema["properties"]["rules"]
        self.assertEqual(set(shape["required"]), set(servers.RULES) - set(servers.RULES_OPTIONAL))
        self.assertEqual({k: v["type"] for k, v in shape["properties"].items()},
                         {k: "boolean" if v[0] is bool else "integer" for k, v in servers.RULES.items()})
        for key, (kind, least, most) in servers.RULES.items():
            if kind is int:
                self.assertEqual([shape["properties"][key][k] for k in ("minimum", "maximum")], [least, most])
        for field, pattern in {
            "name": servers.NAME, "description": servers.TEXT, "identity": servers.HEX32,
            "listing_key": servers.HEX32, "owner": servers.OWNER, "website": servers.WEBSITE,
        }.items():
            self.assertEqual(schema["properties"][field]["pattern"], f"^{pattern.pattern}$")
        for field in ("address", "broker"):
            self.assertRegex(entry()[field], schema["properties"][field]["pattern"])

    def test_the_example_in_the_readme_has_the_right_shape(self):
        text = (ROOT / "servers/README.md").read_text(encoding="utf-8")
        example = json.loads(re.search(r"```json\n(.*?)```", text, re.S)[1])
        with mock.patch.object(servers, "public_ip", ipaddress.ip_address), \
             mock.patch.object(servers, "usable_key", lambda key: True):
            servers.check_entry(example)
        self.assertIn("public IP", refused(self, servers.check_entry, example))

    def test_the_real_list_is_valid(self):
        servers.load(ROOT / "servers")

    def test_wrong_shapes_are_refused(self):
        for bad in ([], "x", {}, entry(extra="x"), entry(name=3), entry(website=None), entry(region="XX"),
                    entry(identity="AB" * 32), entry(identity="ab"), entry(owner="a--b"), entry(owner="-a"),
                    entry(owner="a" * 40), entry(owner="github-actions[bot]"), entry(listing_key="00" * 32)):
            refused(self, servers.check_entry, bad)
        for field in servers.REQUIRED:
            self.assertIn(field, refused(self, servers.check_entry, {k: v for k, v in entry().items() if k != field}))

    def test_a_listing_needs_the_current_terms(self):
        text = (ROOT / "docs/Server-operator-terms.md").read_text(encoding="utf-8")
        form_text = (ROOT / ".github/ISSUE_TEMPLATE/add-server.yml").read_text(encoding="utf-8")
        host = (ROOT / "prototype/osfr-tools/src/bin/freerealms_server/admin.rs").read_text(encoding="utf-8")
        launcher = (ROOT / "launcher/src/directory.rs").read_text(encoding="utf-8")
        for place in (text, form_text, host, launcher):
            self.assertIn(servers.TERMS[-1], place)
        for bad in ("", "2020-01-01", "yes", None, True):
            refused(self, servers.check_entry, entry(terms=bad))

    def test_an_entry_from_before_the_terms_stays_until_it_changes(self):
        old = {k: v for k, v in entry().items() if k != "terms"}
        self.put("old", old)
        out = self.folder.parent / f"{self.folder.name}.json"
        self.addCleanup(out.unlink, missing_ok=True)
        with contextlib.redirect_stdout(io.StringIO()):
            self.assertEqual(servers.main(["--servers", str(self.folder), "build", "--out", str(out),
                                           "--no-probe", "--previous", str(self.folder / "old.json")]), 0)
        self.assertEqual([row["slug"] for row in json.loads(out.read_text())["servers"]], ["old"])
        check = lambda base, head: servers.check_owner(base, head, "some-host", False)
        self.assertEqual(check({"old": old}, {"old": old, "new": entry(1)}), ["new"])
        self.assertEqual(check({"old": old}, {"old": entry(description="New")}), ["old"])
        for base in ({}, {"old": entry()}, {"old": {**old, "description": "Before"}}):
            self.assertIn("terms", refused(self, check, base, {"old": old}))

    def test_rules_are_optional_and_every_wrong_value_is_refused(self):
        servers.check_entry(entry())
        servers.check_entry(entry(rules=rules()))
        servers.check_entry(entry(rules=rules(cheats=True, cheats_used=True, starting_station_cash=0)))
        for bad in (None, [], "x", {}, rules(extra=1), rules(cheats="off"), rules(cheats=1), rules(cheats=0),
                    rules(cheats_used=None), rules(cheats=True), rules(starting_coins=-1), rules(starting_coins=1000001),
                    rules(starting_coins=1.5), rules(starting_coins=True), rules(starting_coins="5"),
                    rules(starting_station_cash=10**30), rules(coin_rate=0), rules(coin_rate=99), rules(xp_rate=1001),
                    rules(xp_rate=float("nan")), rules(xp_rate={"a": 1}),
                    {k: v for k, v in rules().items() if k != "cheats"}):
            with self.subTest(bad):
                refused(self, servers.check_entry, entry(rules=bad))
        self.put("twice", json.dumps(entry(rules=rules()))[:-2] + ', "cheats": true}}')
        refused(self, servers.load, self.folder)

    def test_a_server_keeps_saying_that_cheats_were_used(self):
        used, clean = entry(rules=rules(cheats_used=True)), entry(rules=rules())
        for head in ({"a": clean}, {"a": entry()}, {"b": clean}):
            self.assertIn("label stays", refused(self, servers.check_owner, {"a": used}, head, "some-host", False))
        servers.check_owner({"a": used}, {"a": {**used, "description": "New"}}, "some-host", False)
        servers.check_owner({"a": clean}, {"a": used}, "some-host", False)
        servers.check_owner({"a": used}, {}, "some-host", False)

    def test_only_plain_text_without_links_or_official_claims(self):
        for name in ("ab", "a" * 33, "Party\n", "Party\x00x", "Par‮ty", "Pаrty", "<b>Party</b>", " Party",
                     "Two  spaces", "Join example.org", "www. party", "http party", "Party @someone",
                     "Official Server", "0FFICIAL realm", "Off1c1al", "O f f i c i a l", "Of-fi-cial", "Daybreak Realm",
                     "S0ny Realm", "Realm Admin", "Adm1n", "a d m i n", "Free Realms Revival", "GM Hangout",
                     "The Moderators"):
            with self.subTest(name):
                refused(self, servers.check_entry, entry(name=name))
        for name in ("Badminton Club", "Unofficial Fun", "Mr. Fox's Realm!", "So Epic", "Modern Times"):
            servers.check_entry(entry(name=name))
        for text in ("x" * 101, "see https://example.org", "discord.gg", "the official one", "by Sony", "tab\there"):
            refused(self, servers.check_entry, entry(description=text))
        servers.check_entry(entry(description="Friendly staff, no mods. An unofficial fan server"))

    def test_only_public_addresses_on_the_two_ports(self):
        for ip in ("127.0.0.1", "10.0.0.1", "172.16.0.1", "192.168.1.5", "169.254.169.254", "100.64.0.1", "0.0.0.0",
                   "224.0.0.1", "239.1.1.1", "255.255.255.255", "203.0.113.7", "240.0.0.1", "008.8.8.8", "134744072",
                   "[::1]", "[::]", "[fe80::1]", "[fc00::1]", "[ff02::1]", "[ff0e::1]", "[::ffff:127.0.0.1]",
                   "[::ffff:8.8.8.8]", "[64:ff9b::7f00:1]", "[2002:7f00:1::]", "[2001:0:7f00:1::]", "[2001:db8::1]",
                   "[2606:4700:0:0::1111]", "[2606:4700::1111%eth0]", "example.org", "localhost", ""):
            with self.subTest(ip):
                refused(self, servers.check_entry, entry(address=f"{ip}:20042", broker=f"{ip}:20043"))
        for address, broker in (("8.8.4.1:20043", "8.8.4.1:20043"), ("8.8.4.1:20042", "8.8.4.1:22"),
                                ("8.8.4.1:20042", "8.8.4.2:20043"), ("8.8.4.1:020042", "8.8.4.1:20043"),
                                ("8.8.4.1:20042 ", "8.8.4.1:20043")):
            refused(self, servers.check_entry, entry(address=address, broker=broker))

    def test_only_plain_https_websites(self):
        for site in ("http://example.org", "https://example.org:8443/", "https://user@example.org", "https://1.2.3.4/",
                     "https://localhost/", "https://example.org/?a=b", "https://example.org/#x", "javascript:alert(1)",
                     "https://example.org/<b>", "https://xn--exmple-cua.org", "https://example.org/" + "a" * 200, "",
                     "https://example.org\\@evil.example", "https://EXAMPLE.org"):
            refused(self, servers.check_entry, entry(website=site))

    def test_files_must_be_small_plain_json_with_safe_names(self):
        self.put("housing-party", entry())
        self.assertEqual(list(servers.load(self.folder)), ["housing-party"])
        for slug, text in (("Bad_Name", entry(1)), ("a--b", entry(1)), ("a" * 41, entry(1)),
                           ("big", json.dumps(entry(1)) + " " * 2048), ("broken", "{"), ("deep", "[" * 2000),
                           ("twice", json.dumps(entry(1))[:-1] + ', "name": "Other"}'), ("bom", "﻿{}")):
            with self.subTest(slug):
                self.put(slug, text)
                message = refused(self, servers.load, self.folder)
                self.assertNotIn("Housing", message)
                (self.folder / f"{slug}.json").unlink()
        refused(self, servers.check_slug, "con")
        (self.folder / "run.py").write_text("")
        refused(self, servers.load, self.folder)

    def test_links_to_other_files_are_not_followed(self):
        target = self.folder / "elsewhere"
        target.write_text("secret")
        inside = self.folder / "servers"
        inside.mkdir()
        try:
            (inside / "link.json").symlink_to(target)
        except OSError:
            self.skipTest("this account may not make links")
        self.assertIn("Only <name>.json", refused(self, servers.load, inside))

    def test_no_two_entries_for_one_server_and_few_per_person(self):
        for field in ("identity", "listing_key", "name"):
            self.put("one", entry(0))
            self.put("two", entry(1, **{field: entry(0)[field]}))
            self.assertIn("has the same", refused(self, servers.load, self.folder))
        self.put("two", entry(1, address=entry()["address"], broker=entry()["broker"]))
        self.assertIn("same address", refused(self, servers.load, self.folder))
        for n in range(4):
            self.put(("one", "two", "three", "four")[n], entry(n, owner=("Some-Host", "some-host")[n % 2]))
        self.assertIn("One person", refused(self, servers.load, self.folder))


class Ownership(unittest.TestCase):
    def test_only_the_owner_or_a_maintainer_changes_an_entry(self):
        base = {"a": entry(0, owner="alice"), "b": entry(1, owner="bob")}
        check = servers.check_owner
        self.assertEqual(check(base, base, "carol", False), [])
        self.assertEqual(check(base, {**base, "a": entry(0, owner="alice", description="New")}, "Alice", False), ["a"])
        self.assertEqual(check(base, {"b": base["b"]}, "alice", False), ["a"])
        taken = {**base, "a": entry(0, owner="mallory")}
        removed = {"b": base["b"]}
        renamed = {"b": base["b"], "c": entry(0, owner="mallory")}
        for head in (taken, removed, renamed):
            refused(self, check, base, head, "mallory", False)
        refused(self, check, base, taken, "alice", False)  # nor give it away to someone who did not ask
        refused(self, check, base, {**base, "c": entry(2, owner="carol")}, "mallory", False)
        self.assertEqual(check(base, taken, "maintainer", True), ["a"])


class Broker:
    """Answers one listing check after another, like osfr-login with --listing-key-file."""

    def __init__(self, seed, identity, reply=None):
        self.seed, self.identity, self.reply = seed, identity, reply
        self.sock = socket.create_server(("127.0.0.1", 0))
        self.address = "127.0.0.1:%d" % self.sock.getsockname()[1]
        threading.Thread(target=self.run, daemon=True).start()

    def run(self):
        while True:
            try:
                peer, _ = self.sock.accept()
            except OSError:
                return
            with peer:
                size, = struct.unpack("<I", peer.recv(4))
                body = peer.recv(size)
                assert body[:6] == b"AUTH2\x03" and len(body) == 38
                proof = sign(self.seed, b"osfr-listing-v1" + self.identity + body[6:])[1]
                peer.sendall(b"\x01" + proof + bytes(4) if self.reply is None else self.reply)


class Proof(unittest.TestCase):
    def test_signatures_follow_rfc_8032(self):
        for key, message, signature in (  # section 7.1, tests 1 and 2
            ("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a", "",
             "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e06522490155"
             "5fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b"),
            ("3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c", "72",
             "92a009a9f0d4cab8720e820b5f642540a2b27b5416503f8fb3762223ebdb69da"
             "085ac1e43e15996e458f3613d0f11d8c387b2eaeb4302aeeb00d291612bb0c00"),
        ):
            key, message, signature = map(bytes.fromhex, (key, message, signature))
            self.assertTrue(servers.verify(key, message, signature))
            self.assertFalse(servers.verify(key, message + b"x", signature))
            s = int.from_bytes(signature[32:], "little") + servers.ORDER
            self.assertFalse(servers.verify(key, message, signature[:32] + s.to_bytes(32, "little")))
        for weak in (bytes(32), b"\x01" + bytes(31), b"\xec" + b"\xff" * 30 + b"\x7f", b"\xff" * 32):
            self.assertFalse(servers.usable_key(weak))

    def ask(self, broker, **changes):
        self.addCleanup(broker.sock.close)
        row = entry(broker=broker.address, **changes)
        return servers.prove(row, timeout=2.0, allow=ipaddress.ip_address)

    def test_only_the_machine_with_the_key_proves_the_identity(self):
        identity = bytes(32)
        self.assertTrue(self.ask(Broker(SEEDS[0], identity)))
        self.assertFalse(self.ask(Broker(SEEDS[1], identity)))
        self.assertFalse(self.ask(Broker(SEEDS[0], b"\x01" * 32)))
        self.assertFalse(self.ask(Broker(SEEDS[0], identity, reply=bytes(69))))
        self.assertFalse(self.ask(Broker(SEEDS[0], identity, reply=b"\x01short")))

    def test_the_connection_itself_refuses_private_addresses(self):
        with mock.patch.object(socket, "create_connection") as connect:
            for broker in ("127.0.0.1:20043", "169.254.169.254:20043", "[::1]:20043", "example.org:20043"):
                self.assertFalse(servers.prove(entry(broker=broker)))
            connect.assert_not_called()

    def test_a_server_that_trickles_bytes_runs_out_of_time(self):
        class Slow(contextlib.nullcontext):
            def sendall(self, _): pass
            def settimeout(self, _): pass
            def recv(self, _): return b"\x01"

        slow = Slow()
        slow.enter_result = slow
        with mock.patch.object(socket, "create_connection", return_value=slow):
            self.assertFalse(servers.prove(entry(), timeout=-1))

    def test_an_ipv6_server_is_unknown_not_offline_where_there_is_no_ipv6(self):
        import errno

        broken = OSError(errno.ENETUNREACH, "")
        with mock.patch.object(socket, "create_connection", side_effect=broken):
            self.assertIsNone(servers.prove(entry(broker="[2606:4700::1111]:20043")))
            self.assertIs(servers.prove(entry()), False)


class Publish(Folder):
    def test_offline_servers_are_marked_after_two_weeks_and_never_dropped(self):
        listed = {"a": entry(0), "b": entry(1), "c": entry(2)}
        first = servers.publish(listed, {"a": True, "b": False, "c": None}, {}, NOW)
        a, b, c = first["servers"]
        self.assertEqual((a["slug"], a["online"], a["checked"], a["offline_since"], a["stale"]),
                         ("a", True, "2026-12-21T12:00:00Z", None, False))
        self.assertEqual((b["online"], b["offline_since"], b["stale"]), (False, "2026-12-21T12:00:00Z", False))
        self.assertEqual((c["online"], c["checked"], c["offline_since"]), (None, None, None))
        before = {(row["slug"], row["identity"]): row for row in first["servers"]}
        later = servers.publish(listed, {"b": False}, before, NOW + datetime.timedelta(days=14))["servers"][1]
        self.assertEqual((later["offline_since"], later["stale"]), ("2026-12-21T12:00:00Z", True))
        back = servers.publish(listed, {"b": True}, before, NOW + datetime.timedelta(days=15))["servers"][1]
        self.assertEqual((back["offline_since"], back["stale"]), (None, False))

    def test_build_writes_the_published_file(self):
        (self.folder / "servers").mkdir()
        out, old = self.folder / "site" / "servers.json", self.folder / "old.json"
        old.write_text("not json")
        command = ["--servers", str(self.folder / "servers"), "build", "--out", str(out), "--previous", str(old)]
        with contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(servers.main(command), 0)
            self.assertEqual(json.loads(out.read_text())["servers"], [])
            (self.folder / "servers/a.json").write_text(json.dumps(entry(rules=rules())))
            self.assertEqual(servers.main([*command, "--no-probe"]), 0)
        row, = json.loads(out.read_text())["servers"]
        self.assertEqual({k: row[k] for k in entry(rules=rules())}, entry(rules=rules()))


def form(action=servers.ADD, name="Housing Party", details=None, website="_No response_", confirm=None, row=None):
    row = row or entry()
    details = details or "\n".join(
        [f"{key}: {row[key]}" for key in servers.DETAILS] + ([f"rules: {json.dumps(row['rules'])}"] if "rules" in row else []))
    confirm = confirm or "\n".join(["- [X] yes"] * servers.BOXES)
    answers = (action, name, "Come decorate", details, "EU - Europe", website, confirm)
    return "\r\n\r\n".join(f"### {title}\r\n\r\n{text}" for title, text in zip(servers.FORM, answers))


class Form(Folder):
    def test_the_form_has_the_headings_the_script_reads(self):
        text = (ROOT / ".github/ISSUE_TEMPLATE/add-server.yml").read_text(encoding="utf-8")
        labels = re.findall(r"^      label: (.+)$", text, re.M)
        self.assertEqual([label.strip('"') for label in labels], list(servers.FORM))
        for option in (servers.ADD, servers.REMOVE, *servers.REGIONS):
            self.assertRegex(text, rf"(?m)^        - {option}\b")
        self.assertEqual(text.count("- label: "), servers.BOXES)

    def test_add_change_and_remove(self):
        slug, new = servers.apply_form({}, form(), "some-host")
        self.assertEqual((slug, new), ("housing-party", entry(name="Housing Party")))
        listed = {slug: new}
        self.assertEqual(servers.apply_form(listed, form(name="New Name"), "Some-Host")[0], slug)
        self.assertEqual(servers.apply_form(listed, form(action=servers.REMOVE), "some-host"), (slug, None))
        self.assertEqual(servers.apply_form(listed, form(row=entry(1)), "bob")[0], "housing-party-2")
        for body in (form(name="Stolen"), form(action=servers.REMOVE)):
            self.assertIn("another GitHub account", refused(self, servers.apply_form, listed, body, "mallory"))
        # A newer launcher also says the rules; the label for used cheats cannot be taken back.
        cheated = entry(rules=rules(cheats_used=True))
        _, after = servers.apply_form(listed, form(row=cheated), "some-host")
        self.assertEqual(after["rules"], cheated["rules"])
        for row in (entry(), entry(rules=rules())):
            self.assertIn("label stays", refused(self, servers.apply_form, {slug: after}, form(row=row), "some-host"))
        refused(self, servers.apply_form, listed, form(), "some-host")
        refused(self, servers.apply_form, {}, form(action=servers.REMOVE), "some-host")

    def test_hostile_forms_are_refused_without_repeating_them(self):
        evil = "$(curl evil) `id` ${{ github.token }} @everyone <script>"
        for body in (None, "", evil, "x" * 9000, form(name=evil), form(name="Party\r\n### Region\r\n\r\nNA"),
                     form(name="Party\r\n### " + evil), form(details="owner: root"), form(details=evil),
                     form(details="address: 127.0.0.1:20042"), form(website=evil), form(action=evil),
                     form(confirm="- [ ] yes\n- [X] yes\n- [X] yes\n- [X] yes"),
                     form(confirm="- [X] yes"), form(confirm="- [X] yes\n- [X] yes\n- [X] yes"),
                     form(row=entry(rules=evil)), form(row=entry(rules=rules(cheats=evil)))):
            message = refused(self, servers.apply_form, {}, body, "some-host")
            for part in ("curl", "everyone", "script>", "root"):
                self.assertNotIn(part, message)

    def test_the_form_command_writes_the_entry_and_its_outputs(self):
        event, out = self.folder / "event.json", self.folder / "out"
        listed = self.folder / "servers"
        listed.mkdir()
        issue = {"body": form(), "user": {"login": "some-host", "type": "User"}}
        event.write_text(json.dumps({"issue": issue}))
        with mock.patch.dict(os.environ, GITHUB_EVENT_PATH=str(event), GITHUB_OUTPUT=str(out)), \
             contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(servers.main(["--servers", str(listed), "form"]), 0)
            self.assertEqual(json.loads((listed / "housing-party.json").read_text()), entry(name="Housing Party"))
            self.assertRegex(out.read_text(), r"slug<<\w+\nhousing-party\n")
            with mock.patch.object(servers, "prove", return_value=False):
                event.write_text(json.dumps({"issue": {**issue, "body": form(name="Other")}}))
                self.assertEqual(servers.main(["--servers", str(listed), "form", "--probe"]), 1)
        self.assertRegex(out.read_text(), r"refused<<\w+\nhousing-party.json did not prove")


if __name__ == "__main__":
    unittest.main()
