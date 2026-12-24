"""The community server list: check the entries in servers/, prove who runs them, publish servers.json.

    python scripts/servers.py check                        every rule, no network
    python scripts/servers.py build --out DIR/servers.json also asks each server for its proof
    python scripts/servers.py probe                        only ask, and print the answers
    python scripts/servers.py pr / form                    used by the workflows in .github/workflows

Standard library only: the workflows run it on text and addresses that strangers supply, so it brings no
packages with it. Nothing a stranger wrote is ever printed; messages name the rule and the file. The shape
and the reasons are in docs/Distribution.md and servers/README.md.
"""

import argparse
import concurrent.futures
import datetime
import errno
import hashlib
import ipaddress
import json
import os
import re
import secrets
import socket
import stat
import struct
import sys
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PUBLISHED = "https://thomasc33.github.io/free-realms-revival/servers.json"

REQUIRED = ("name", "description", "address", "broker", "identity", "listing_key", "owner", "region")
# `terms` is newer than the list: an older entry without it stays listed, a new or changed one needs it.
OPTIONAL = ("website", "terms", "rules")
# docs/Server-operator-terms.md: the versions an entry may have accepted; the form writes the last one.
TERMS = ("2026-12-23",)
# What the host says about the server; missing means not said. (type, least, most); the same as
# prototype/osfr-tools/src/server_rules.rs.
RULES = {
    "cheats": (bool, False, True),
    "cheats_used": (bool, False, True),
    "starting_coins": (int, 0, 1_000_000),
    "starting_station_cash": (int, 0, 1_000_000),
    "coin_rate": (int, 100, 1000),
    "xp_rate": (int, 100, 1000),
}
RULES_OPTIONAL = ("starting_coins", "starting_station_cash")
REGIONS = ("NA", "EU", "AS", "OC", "SA", "AF")
LOGIN_PORT, BROKER_PORT = 20042, 20043  # launcher/src/local.rs

MAX_FILE = 2048
MAX_SERVERS = 500
MAX_PER_OWNER = 3
STALE_DAYS = 14

# ASCII only: that alone shuts out control characters, bidi overrides and look-alike letters.
NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9 '&!?.,:()_-]{2,31}")
TEXT = re.compile(r"[A-Za-z0-9 '&!?.,:;()_+-]{0,100}")
SLUG = re.compile(r"[a-z0-9]+(-[a-z0-9]+)*")
HEX32 = re.compile(r"[0-9a-f]{64}")
OWNER = re.compile(r"[A-Za-z0-9](-?[A-Za-z0-9]){0,38}")
WEBSITE = re.compile(r"https://([a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\.)+[a-z]{2,24}(/[A-Za-z0-9._~/+-]*)?")
LINK = re.compile(r"://|\bwww\.|\bhttps?\b|[a-z0-9-]\.[a-z]{2,}", re.I)
DEVICE_NAMES = {"con", "prn", "aux", "nul", *(f"{p}{n}" for p in ("com", "lpt") for n in range(10))}

# Names that would pass a stranger's server off as ours, the publisher's, or as staff.
RESERVED = ("official", "daybreak", "sonyonline", "freerealmsrevival", "freerealmsexpanded", "fadedsociety")
RESERVED_WORDS = {"sony", "soe", "verified", "endorsed", "approved"}
# Fine in a description ("friendly staff"), not as the name of a server.
STAFF = ("administrator", "moderator", "gamemaster")
STAFF_WORDS = {"admin", "admins", "mod", "mods", "gm", "gms", "staff", "support", "trusted"}


class Refused(Exception):
    """A rule was broken. The text is ours alone, never the submitter's."""


# --- Rules ---------------------------------------------------------------------------------------


def public_ip(text):
    """The address, when it is one that a stranger may ask us to connect to; else None."""
    try:
        ip = ipaddress.ip_address(text)
    except ValueError:
        return None
    if not ip.is_global or ip.is_multicast or ip.is_reserved or ip.is_unspecified or ip.is_loopback:
        return None
    if ip.version == 6:
        # Only plain global unicast. The rest can wrap a private IPv4 address (mapped, NAT64, 6to4, Teredo).
        tunnels = ("2002::/16", "2001::/23")
        if ip not in ipaddress.ip_network("2000::/3") or any(ip in ipaddress.ip_network(n) for n in tunnels):
            return None
    return ip


def endpoint(text, port):
    """`IP:port` in its one normal spelling, or None. Names are refused: the launcher takes only an IP."""
    match = re.fullmatch(r"(?:\[([0-9a-f:]{2,39})\]|([0-9.]{7,15})):(\d{1,5})", text)
    ip = match and public_ip(match[1] or match[2])
    if not ip:
        return None
    normal = f"[{ip}]:{port}" if ip.version == 6 else f"{ip}:{port}"
    return ip if text == normal else None


def reserved(text, name):
    """True when the text claims to be official, the publisher or (a name) staff, also in l33t or spaced out."""
    text, parts, whole = text.lower(), RESERVED, RESERVED_WORDS
    if name:
        parts, whole = RESERVED + STAFF, RESERVED_WORDS | STAFF_WORDS
    for one in "il":
        plain = text.translate(str.maketrans({"0": "o", "1": one, "3": "e", "4": "a", "5": "s", "7": "t", "!": "i"}))
        words = [w for w in re.split(r"[^a-z0-9]+", plain) if w and w != "unofficial"]
        # "a d m i n" reads as one word.
        words += "".join(w if len(w) == 1 else " " for w in words).split()
        if whole.intersection(words) or any(part in "".join(words) for part in parts):
            return True
    return False


def check_entry(entry):
    """Raise Refused unless `entry` is exactly the shape in docs/Distribution.md."""
    if not isinstance(entry, dict):
        raise Refused("The entry must be one JSON object.")
    if set(REQUIRED) - set(entry):
        raise Refused("Missing: " + ", ".join(k for k in REQUIRED if k not in entry) + ".")
    if set(entry) - set(REQUIRED) - set(OPTIONAL):
        raise Refused("There is a field that the list does not have. See servers/README.md.")
    if not all(isinstance(v, str) for k, v in entry.items() if k != "rules"):
        raise Refused("Every value except the rules must be text in quotes.")
    if "terms" in entry:
        check_terms(entry)
    if "rules" in entry:
        check_rules(entry["rules"])
    for field, pattern, rule in (
        ("name", NAME, "The name must be 3 to 32 plain letters, digits, spaces and simple punctuation."),
        ("description", TEXT, "The description may be up to 100 plain letters, digits and simple punctuation."),
    ):
        text = entry[field]
        if not pattern.fullmatch(text) or text != " ".join(text.split()):
            raise Refused(rule)
        if LINK.search(text):
            raise Refused(f"No links in the {field}; use the website field. (Put a space after a full stop.)")
        if reserved(text, field == "name"):
            raise Refused(f"The {field} sounds official, or like staff or a company. Please choose other words.")
    address, broker = endpoint(entry["address"], LOGIN_PORT), endpoint(entry["broker"], BROKER_PORT)
    if not address or not broker or address != broker:
        raise Refused(
            f"The address must be a public IP address with port {LOGIN_PORT}, and the broker the same IP address with "
            f"port {BROKER_PORT}. Home-network, VPN (100.64 to 100.127) and named addresses cannot be listed."
        )
    if not HEX32.fullmatch(entry["identity"]) or not HEX32.fullmatch(entry["listing_key"]):
        raise Refused("The identity and the listing key must each be 64 digits from 0-9 and a-f.")
    if not usable_key(bytes.fromhex(entry["listing_key"])):
        raise Refused("The listing key is not a real key. Copy it from the launcher again.")
    if not OWNER.fullmatch(entry["owner"]) or len(entry["owner"]) > 39:
        raise Refused("The owner must be a GitHub user name.")
    if entry["region"] not in REGIONS:
        raise Refused("The region must be one of " + ", ".join(REGIONS) + ".")
    if "website" in entry:
        site = entry["website"]
        if len(site) > 200 or not WEBSITE.fullmatch(site) or "xn--" in site:
            raise Refused("The website must be a plain https:// address, or left out.")


def check_terms(entry):
    """For every new or changed entry; `check_entry` alone lets an older one be without."""
    if entry.get("terms") not in TERMS:
        raise Refused("Read docs/Server-operator-terms.md; the terms field names the version you accept: " + TERMS[-1] + ".")


def check_rules(rules):
    """The host's own words about the server. Only the shape can be checked: a changed server can lie."""
    wanted = set(RULES) - set(RULES_OPTIONAL)
    if not isinstance(rules, dict) or wanted - set(rules) or set(rules) - set(RULES):
        raise Refused("The rules need " + ", ".join(sorted(wanted)) + ", and may have " + " and ".join(RULES_OPTIONAL) + ".")
    for key, value in rules.items():
        kind, least, most = RULES[key]
        # In Python True is a number too, so the type must be exactly this one.
        if type(value) is not kind or not least <= value <= most:
            raise Refused(f"The rule {key} must be " + ("true or false." if kind is bool else f"a whole number from {least} to {most}."))
    if rules["cheats"] and not rules["cheats_used"]:
        raise Refused("With cheats on, cheats_used must be true as well.")


def keep_mark(old, new):
    """A listed server that once had cheats on keeps saying so. Only while it stays listed with the same identity:
    a host can lose the label by removing the entry and adding it again, or with a new identity."""
    used = lambda entry: bool(entry.get("rules", {}).get("cheats_used"))
    if old and new and old["identity"] == new["identity"] and used(old) and not used(new):
        raise Refused("This server was listed as one where cheats have been used. That label stays.")


def check_slug(slug):
    if not SLUG.fullmatch(slug) or len(slug) > 40 or slug in DEVICE_NAMES:
        raise Refused("The file name must be lowercase letters, digits and single dashes, up to 40.")


def once(pairs):
    entry = dict(pairs)
    if len(entry) != len(pairs):
        raise Refused("A field is there twice.")
    return entry


def load(folder):
    """Every entry in `folder` as {slug: entry}, or Refused. Only the files directly inside it are entries."""
    entries, problems = {}, []
    if Path(folder).is_symlink():
        raise Refused("servers/ must be a real folder.")
    paths = sorted(Path(folder).iterdir()) if Path(folder).is_dir() else []
    for path in paths:
        # A link could point anywhere on the machine that runs this check.
        mode = path.lstat().st_mode
        if path.name == "README.md" and stat.S_ISREG(mode) or path.name == "schema" and stat.S_ISDIR(mode):
            continue
        shown = path.name if re.fullmatch(r"[A-Za-z0-9._-]{1,64}", path.name) else "a file with an unusual name"
        try:
            if not stat.S_ISREG(mode) or path.suffix != ".json":
                raise Refused("Only <name>.json files belong in servers/.")
            check_slug(path.stem)
            if path.stat().st_size > MAX_FILE:
                raise Refused(f"The file is larger than {MAX_FILE} bytes.")
            try:
                entry = json.loads(path.read_bytes().decode("utf-8"), object_pairs_hook=once)
            except (ValueError, RecursionError):
                raise Refused("The file is not valid JSON.") from None
            check_entry(entry)
            entries[path.stem] = entry
        except Refused as error:
            problems.append(f"{shown}: {error}")
    if len(paths) > MAX_SERVERS + 2:
        problems.append(f"The list holds at most {MAX_SERVERS} servers.")
    for field in ("identity", "listing_key", "address", "name"):
        seen = {}
        for slug, entry in entries.items():
            other = seen.setdefault(entry[field].lower(), slug)
            if other != slug:
                problems.append(f"{slug}.json: has the same {field.replace('_', ' ')} as {other}.json.")
    owners = [entry["owner"].lower() for entry in entries.values()]
    if any(owners.count(owner) > MAX_PER_OWNER for owner in set(owners)):
        problems.append(f"One person may list at most {MAX_PER_OWNER} servers.")
    if problems:
        raise Refused("\n".join(problems))
    return entries


def changed(base, head):
    return [slug for slug in sorted(set(base) | set(head)) if base.get(slug) != head.get(slug)]


def check_owner(base, head, author, maintainer):
    """Only its owner, or a maintainer, may add, change or remove an entry. Returns the changed slugs."""
    author, slugs = author.lower(), changed(base, head)
    for slug in slugs:
        for side, entry in (("belongs to", base.get(slug)), ("names as owner", head.get(slug))):
            if entry and entry["owner"].lower() != author and not maintainer:
                raise Refused(f"{slug}.json {side} someone else. Only the owner or a maintainer may do this.")
    known = {entry["identity"]: entry for entry in base.values()}
    for slug in slugs:
        if slug in head:
            check_terms(head[slug])
            keep_mark(known.get(head[slug]["identity"]), head[slug])
    return slugs


# --- Proof: the login broker signs a fresh number (AUTH2 type 3) ---------------------------------

# Ed25519 verification after RFC 8032, section 6. It handles public data only, so it need not be constant-time.
P = 2**255 - 19
ORDER = 2**252 + 27742317777372353535851937790883648493
D = -121665 * pow(121666, -1, P) % P


def _add(a, b):
    x = (a[1] - a[0]) * (b[1] - b[0]) % P
    y = (a[1] + a[0]) * (b[1] + b[0]) % P
    t, z = 2 * a[3] * b[3] * D % P, 2 * a[2] * b[2] % P
    e, f, g, h = y - x, z - t, z + t, y + x
    return e * f % P, g * h % P, f * g % P, e * h % P


def _multiply(scalar, point):
    result = (0, 1, 1, 0)
    while scalar:
        if scalar & 1:
            result = _add(result, point)
        point = _add(point, point)
        scalar >>= 1
    return result


def _same(a, b):
    return not (a[0] * b[2] - b[0] * a[2]) % P and not (a[1] * b[2] - b[1] * a[2]) % P


def _point(raw):
    """The curve point these 32 bytes spell, or None."""
    y = int.from_bytes(raw, "little")
    sign, y = y >> 255, y & (1 << 255) - 1
    if y >= P:
        return None
    square = (y * y - 1) * pow(D * y * y + 1, -1, P) % P
    x = pow(square, (P + 3) // 8, P)
    if (x * x - square) % P:
        x = x * pow(2, (P - 1) // 4, P) % P
    if (x * x - square) % P or (not x and sign):
        return None
    if x & 1 != sign:
        x = P - x
    return x, y, 1, x * y % P


BASE_POINT = _point((4 * pow(5, -1, P) % P).to_bytes(32, "little"))


def usable_key(key):
    """A curve point that is not one of the few weak ones, for which anyone can make a signature."""
    point = _point(key)
    return point is not None and not _same(_multiply(8, point), (0, 1, 1, 0))


def verify(key, message, signature):
    if len(key) != 32 or len(signature) != 64 or not usable_key(key):
        return False
    r, s = _point(signature[:32]), int.from_bytes(signature[32:], "little")
    if r is None or s >= ORDER:
        return False
    h = int.from_bytes(hashlib.sha512(signature[:32] + key + message).digest(), "little") % ORDER
    return _same(_multiply(s, BASE_POINT), _add(r, _multiply(h, _point(key))))


def prove(entry, timeout=4.0, allow=public_ip):
    """Ask the server's broker to sign a fresh number with the listing key, for the listed identity.

    True: proven. False: no answer, or a wrong one. None: this machine cannot reach such an address
    (GitHub's runners have no IPv6). The address is an IP by the rules above and is checked again right
    here, so no name lookup can swap it for a private one.
    """
    match = re.fullmatch(r"\[?([0-9a-f:.]+?)\]?:(\d{1,5})", entry["broker"])
    ip = match and allow(match[1])
    if not ip:
        return False
    nonce = secrets.token_bytes(32)
    body = b"AUTH2\x03" + nonce
    end = time.monotonic() + timeout
    try:
        with socket.create_connection((str(ip), int(match[2])), timeout=timeout) as peer:
            peer.sendall(struct.pack("<I", len(body)) + body)
            reply = b""
            while len(reply) < 69:
                # One deadline for the whole reply: a server that trickles bytes gains nothing.
                peer.settimeout(max(0.01, end - time.monotonic()))
                part = peer.recv(69 - len(reply))
                if not part or time.monotonic() > end:
                    return False
                reply += part
    except OSError as error:
        unreachable = error.errno in (errno.ENETUNREACH, errno.EAFNOSUPPORT, errno.EADDRNOTAVAIL)
        return None if ip.version == 6 and unreachable else False
    message = b"osfr-listing-v1" + bytes.fromhex(entry["identity"]) + nonce
    return reply[0] == 1 and verify(bytes.fromhex(entry["listing_key"]), message, reply[1:65])


def prove_all(entries, slugs=None):
    """{slug: True/False/None}; a server gets a second try before it counts as offline."""

    def ask(slug):
        return prove(entries[slug]) or prove(entries[slug])

    slugs = list(entries if slugs is None else slugs)
    with concurrent.futures.ThreadPoolExecutor(16) as pool:
        return dict(zip(slugs, pool.map(ask, slugs)))


# --- Publishing ----------------------------------------------------------------------------------


def stamp(when):
    return when.strftime("%Y-%m-%dT%H:%M:%SZ")


def unstamp(text):
    try:
        return datetime.datetime.strptime(text, "%Y-%m-%dT%H:%M:%SZ").replace(tzinfo=datetime.timezone.utc)
    except (TypeError, ValueError):
        return None


def previous(source):
    """The list as last published; it remembers since when a server is offline. {} when there is none."""
    try:
        if source.startswith("https://"):
            with urllib.request.urlopen(source, timeout=10) as reply:
                data = reply.read(4 << 20)
        else:
            data = Path(source).read_bytes()
        rows = json.loads(data)["servers"]
        return {(row["slug"], row["identity"]): row for row in rows}
    except (OSError, ValueError, KeyError, TypeError):
        print("No earlier list could be read; offline times start again.", file=sys.stderr)
        return {}


def publish(entries, results, before, now):
    """The published list: each entry plus `slug`, `online`, `checked`, `offline_since` and `stale`."""
    servers = []
    for slug, entry in sorted(entries.items(), key=lambda item: item[1]["name"].lower()):
        online, old = results.get(slug), before.get((slug, entry["identity"]), {})
        since = None if online else unstamp(old.get("offline_since"))
        if online is False and (since is None or since > now):
            since = now
        servers.append({
            "slug": slug,
            **entry,
            "online": online,
            "checked": None if online is None else stamp(now),
            "offline_since": since and stamp(since),
            "stale": bool(since and now - since >= datetime.timedelta(days=STALE_DAYS)),
        })
    return {"version": 1, "generated": stamp(now), "servers": servers}


# --- The "Add my server" form --------------------------------------------------------------------

FORM = {  # heading in .github/ISSUE_TEMPLATE/add-server.yml -> key
    "What do you want to do?": "action",
    "Server name": "name",
    "Short description": "description",
    "Details from the launcher": "details",
    "Region": "region",
    "Website": "website",
    "Please confirm": "confirm",
}
ADD, REMOVE = "Add or change my server", "Remove my server"
BOXES = 4  # the last one accepts docs/Server-operator-terms.md
DETAILS = ("address", "broker", "identity", "listing_key")


def read_form(body):
    """The form's answers. A heading typed inside an answer shows up as a second one and is refused."""
    if not isinstance(body, str) or len(body) > 8000:
        raise Refused("The form is too long.")
    answers, key = {}, None
    for line in body.replace("\r\n", "\n").split("\n"):
        if line.startswith("### "):
            key = FORM.get(line[4:].strip())
            if key is None or key in answers:
                raise Refused("The form's headings were changed. Please send a new form.")
            answers[key] = []
        elif key:
            answers[key].append(line)
        elif line.strip():
            raise Refused("The form's headings were changed. Please send a new form.")
    if set(answers) != set(FORM.values()):
        raise Refused("Parts of the form are missing. Please send a new form.")
    text = {k: "\n".join(v).strip() for k, v in answers.items()}
    return {k: "" if v == "_No response_" else v for k, v in text.items()}


def read_details(text):
    """The lines that the launcher's Host tab copies: DETAILS, and `rules` from a newer launcher."""
    found = {}
    for line in filter(None, (line.strip() for line in text.split("\n"))):
        key, _, value = line.partition(":")
        if key not in (*DETAILS, "rules") or key in found:
            raise Refused("The launcher details must be the lines that the launcher copies, and nothing else.")
        found[key] = value.strip()
    if "rules" in found:
        try:
            found["rules"] = json.loads(found["rules"], object_pairs_hook=once)
        except (ValueError, RecursionError):
            raise Refused("The rules line was changed. Copy the details from the launcher again.") from None
    return found


def apply_form(entries, body, author):
    """The change a form asks for: (slug, new entry or None to remove). `author` comes from GitHub."""
    answers = read_form(body)
    details = read_details(answers["details"])
    identity = details.get("identity", "")
    slug = next((s for s, e in entries.items() if e["identity"] == identity), None)
    if slug and entries[slug]["owner"].lower() != author.lower():
        raise Refused("This server is already on the list under another GitHub account.")
    if answers["action"] == REMOVE:
        if not slug:
            raise Refused("No server with this identity is on the list.")
        return slug, None
    if answers["action"] != ADD:
        raise Refused("Choose what you want to do.")
    boxes = [line for line in answers["confirm"].split("\n") if line.strip()]
    if len(boxes) != BOXES or not all(re.match(r"- \[[xX]\] ", box) for box in boxes):
        raise Refused("Please tick every box.")
    entry = {
        "name": " ".join(answers["name"].split()),
        "description": " ".join(answers["description"].split()),
        **{key: details.get(key, "") for key in DETAILS},
        "owner": author,
        "region": answers["region"][:2],
        "terms": TERMS[-1],
    }
    if "rules" in details:
        entry["rules"] = details["rules"]
    if answers["website"]:
        entry["website"] = answers["website"]
    check_entry(entry)
    keep_mark(entries.get(slug), entry)
    if not slug:
        base = re.sub(r"[^a-z0-9]+", "-", entry["name"].lower()).strip("-")
        slug = next(s for s in (base, *(f"{base}-{n}" for n in range(2, 1000)))
                    if s not in entries and s not in DEVICE_NAMES)
    check_slug(slug)
    if entries.get(slug) == entry:
        raise Refused("The list already says exactly this.")
    return slug, entry


def write_entry(folder, slug, entry):
    path = Path(folder) / f"{slug}.json"
    if entry is None:
        path.unlink()
    else:
        path.write_text(json.dumps(entry, indent=2) + "\n", encoding="utf-8", newline="\n")


# --- Command line --------------------------------------------------------------------------------

NOT_PROVEN = (
    "did not prove that it is this server. Is it running, is TCP port 20043 open to the internet, and is "
    '"List my realm" ticked in the launcher?'
)
NOT_REACHABLE = "has an IPv6 address, which GitHub cannot reach. A maintainer has to check it by hand."


def demand_proof(entries, slugs):
    results = prove_all(entries, slugs)
    problems = [f"{s}.json {NOT_PROVEN if ok is False else NOT_REACHABLE}" for s, ok in results.items() if not ok]
    if problems:
        raise Refused("\n".join(problems))


def output(name, value):
    """A step output, when GitHub runs this."""
    if os.environ.get("GITHUB_OUTPUT"):
        mark = secrets.token_hex(16)
        with open(os.environ["GITHUB_OUTPUT"], "a", encoding="utf-8") as file:
            file.write(f"{name}<<{mark}\n{value}\n{mark}\n")


def run(args):
    if args.command == "pr":
        base, head = load(args.base), load(args.head)
        slugs = check_owner(base, head, os.environ["AUTHOR"], os.environ.get("MAINTAINER") == "true")
        demand_proof(head, [s for s in slugs if s in head])
        print(f"{len(slugs)} changed, all rules met.")
        return
    entries = load(args.servers)
    if args.command == "check":
        print(f"{len(entries)} servers, all rules met.")
        for slug in (slug for slug, entry in entries.items() if "terms" not in entry):
            print(f"{slug}.json has no terms. A new or changed entry needs them: {TERMS[-1]}.")
    elif args.command == "probe":
        for slug, ok in prove_all(entries).items():
            print(f"{slug}: { {True: 'online', False: 'offline', None: 'cannot be checked from here'}[ok]}")
    elif args.command == "build":
        results = {} if args.no_probe else prove_all(entries)
        before = previous(args.previous) if entries else {}
        now = datetime.datetime.now(datetime.timezone.utc).replace(microsecond=0)
        out = Path(args.out)
        out.parent.mkdir(parents=True, exist_ok=True)
        text = json.dumps(publish(entries, results, before, now), indent=1) + "\n"
        out.write_text(text, encoding="utf-8", newline="\n")
        print(f"{len(entries)} servers written.")
    elif args.command == "form":
        issue = json.loads(Path(os.environ["GITHUB_EVENT_PATH"]).read_text(encoding="utf-8"))["issue"]
        if issue["user"]["type"] != "User":
            raise Refused("Only a person can list a server.")
        slug, entry = apply_form(entries, issue["body"], issue["user"]["login"])
        write_entry(args.servers, slug, entry)
        after = load(args.servers)  # duplicates and limits, with the change in place
        if entry and args.probe:
            demand_proof(after, [slug])
        output("slug", slug)
        output("action", "Remove" if entry is None else "Change" if slug in entries else "Add")


def main(argv=None):
    parser = argparse.ArgumentParser(description="The community server list.")
    parser.add_argument("--servers", default=str(ROOT / "servers"), help="the folder with the entries")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("check")
    commands.add_parser("probe")
    build = commands.add_parser("build")
    build.add_argument("--out", required=True)
    build.add_argument("--no-probe", action="store_true", help="publish without asking the servers")
    build.add_argument("--previous", default=PUBLISHED, help="the earlier list: an https URL or a file")
    pr = commands.add_parser("pr", help="AUTHOR and MAINTAINER come from the environment")
    pr.add_argument("--base", required=True)
    pr.add_argument("--head", required=True)
    form = commands.add_parser("form", help="reads the issue from GITHUB_EVENT_PATH")
    form.add_argument("--probe", action="store_true")
    try:
        run(parser.parse_args(argv))
    except Refused as error:
        output("refused", error)
        print(f"Refused:\n{error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
