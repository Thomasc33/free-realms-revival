"""python3 packaging/test_packs.py

A pack whose pictures are painted, not committed (packs/SHA256SUMS)."""
import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

import packs

WORDS = json.dumps({"id": "plus-hat", "name": "Hat", "version": "1", "author": "A", "description": "A hat."}).encode()


class PaintedPack(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.build = Path(temp.name, "packs/build")
        self.hat = self.build / "plus-hat/client/hat.dds"
        files = {"mod.json": WORDS, "client/hat.dds": b"red"}
        lines = "".join(f"{hashlib.sha256(data).hexdigest()}  plus-hat/{path}\n" for path, data in files.items())
        self.git = {packs.FINISHED: b"plus-hat\n", packs.SUMS: lines.encode(), "packs/plus-hat/mod.json": WORDS}
        for name, value in (("ROOT", Path(temp.name)), ("BUILD", self.build), ("tracked", lambda commit, run: dict(self.git))):
            patch = mock.patch.object(packs, name, value)
            patch.start()
            self.addCleanup(patch.stop)

    def paint(self, data=b"red"):
        self.hat.parent.mkdir(parents=True, exist_ok=True)
        self.hat.write_bytes(data)
        # An older copy of a text file: the commit's own goes into the zip.
        (self.build / "plus-hat/mod.json").write_bytes(b"old")

    def test_no_pack_without_its_very_pictures(self):
        def refused(words):
            for unpainted in (None, []):  # a half painted folder is no excuse for a check either
                with self.assertRaisesRegex(packs.Wrong, f"{words}.*packs/tools/build.py"):
                    packs.make(unpainted=unpainted)
        with self.assertRaisesRegex(packs.Wrong, "plus-hat/client/hat.dds is missing.*packs/tools/build.py"):
            packs.make()
        self.paint(b"blue")
        refused("plus-hat/client/hat.dds is not the one")
        self.paint()
        (self.hat.parent / "spare.dds").write_bytes(b"x")
        refused("plus-hat/client/spare.dds is not in")
        (self.hat.parent / "spare.dds").unlink()
        self.hat.unlink()
        refused("plus-hat/client/hat.dds is missing")

    def test_the_same_bytes_twice_and_a_check_without_paint(self):
        self.paint()
        made = packs.make()
        self.assertEqual(packs.make(), made)
        self.assertIn(b"red", made[0][1])
        self.assertIn(WORDS, made[0][1])
        where = packs.ROOT / packs.LIST
        where.parent.mkdir(parents=True)
        where.write_text(packs.listed(made), "utf-8", newline="\n")

        def check():
            unpainted = []
            packs.check(packs.make(unpainted=unpainted), unpainted)
            return unpainted
        self.assertEqual(check(), [])
        self.build.rename(self.build.with_name("away"))
        self.assertEqual(check(), ["plus-hat"])
        where.write_text(packs.listed(made).replace("A hat.", "A cap."), "utf-8", newline="\n")
        with self.assertRaises(packs.Wrong):
            check()

    def test_windows_writes_the_same_tables(self):
        """Seven tables of the outfit pack had other line ends on Windows, so signing 0.6.0 stopped there."""
        sys.path.insert(0, str(Path(__file__).resolve().parent.parent / "packs/tools"))
        import plus_outfits_rows

        def windows(path, text, encoding=None, errors=None, newline=None):
            path.write_bytes((text if newline == "\n" else text.replace("\n", "\r\n")).encode(encoding))
        out = Path(self.build, "outfits")
        with mock.patch.object(Path, "write_text", windows), mock.patch.object(sys, "argv", ["rows", "--out", str(out)]):
            self.assertEqual(plus_outfits_rows.main(), 0)
        tables = list(out.rglob("*.json"))
        self.assertGreater(len(tables), 5)
        self.assertEqual([path.name for path in tables if b"\r" in path.read_bytes()], [])


if __name__ == "__main__":
    unittest.main()
