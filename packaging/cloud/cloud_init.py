"""Put install.sh into cloud-init.yaml, the file people paste when they rent a server.

    python packaging/cloud/cloud_init.py            write it, after a change to install.sh
    python packaging/cloud/cloud_init.py --check    only say whether it is up to date

The script travels inside the file, so a new server runs exactly what is in this repository, without a download
that nothing vouches for. It is packed because AWS allows only 16 KB.
"""
import base64
import gzip
import re
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = HERE / "cloud-init.yaml"
AWS_LIMIT = 16 * 1024
KEY_PREFIX = bytes.fromhex("302a300506032b6570032100")
TEXT = """\
#cloud-config
# Sets up a Free Realms Revival server (unofficial fan project) on a new Ubuntu 24.04 computer at any
# provider. Paste all of it into the box called "user data", "cloud-init" or "custom data".
# You may change the name on the last line. Never put a password or key in here: programs on the server can read it.
#
# The long block is packaging/cloud/install.sh, packed. Made by packaging/cloud/cloud_init.py: do not edit it by hand.
write_files:
  - path: /usr/local/sbin/free-realms-install
    permissions: '0755'
    encoding: gz+b64
    content: {packed}
runcmd:
  - [/usr/local/sbin/free-realms-install, --name, "My Realm"]
"""


def main() -> None:
    script = (HERE / "install.sh").read_bytes()
    if b"\r" in script:
        raise SystemExit("install.sh has Windows line ends.")
    key = bytes.fromhex((HERE.parent.parent / "launcher" / "release-key.pub").read_text().strip())
    if f"KEY='{base64.b64encode(KEY_PREFIX + key).decode()}'".encode() not in script:
        raise SystemExit("install.sh does not hold the key in launcher/release-key.pub.")
    text = TEXT.format(packed=base64.b64encode(gzip.compress(script, 9, mtime=0)).decode())
    if len(text) > AWS_LIMIT:
        raise SystemExit(f"cloud-init.yaml would have {len(text)} bytes; AWS takes {AWS_LIMIT}.")
    if "--check" not in sys.argv[1:]:
        TARGET.write_text(text, encoding="ascii", newline="\n")
        print(f"{TARGET.name}: {len(text)} bytes")
        return
    # Compare what it unpacks to: another zlib may pack the same script differently.
    found = TARGET.read_text(encoding="ascii")
    packed = re.search(r"^    content: (\S+)$", found, re.M)
    if not packed or gzip.decompress(base64.b64decode(packed[1])) != script or found.replace(packed[1], "") != TEXT.format(packed=""):
        raise SystemExit("cloud-init.yaml is out of date. Run: python packaging/cloud/cloud_init.py")
    print("cloud-init.yaml is up to date, and install.sh holds the release key.")


if __name__ == "__main__":
    main()
