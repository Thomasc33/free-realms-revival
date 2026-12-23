"""Offline checks for client_r2.py. Run with python -m unittest test_client_r2."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch
import zlib

import client_r2 as r2


class SnapshotTests(unittest.TestCase):
    def test_stream_layout_dedup_and_determinism(self):
        with tempfile.TemporaryDirectory() as tmp, patch.object(r2, "BLOCK", 256):
            out = Path(tmp)
            files = [("a", b"a"), ("b", b"bc"), ("empty", b""),
                     ("pack", bytes(range(256)) * 2 + b"z" * 200)]
            pin = r2.stage(files, out)
            self.assertEqual(pin, r2.stage(files, out))
            index = json.loads((out / (pin + ".json")).read_bytes())
            self.assertEqual([c["size"] for c in index["chunks"]], [3, 256, 256, 200])
            self.assertEqual(len(list((out / "chunks").iterdir())), 3)
            stream = bytearray()
            for chunk in index["chunks"]:
                body = (out / "chunks" / chunk["key"]).read_bytes()
                self.assertEqual(r2.digest(body), chunk["key"])
                raw = zlib.decompress(body) if chunk["zlib"] else body
                self.assertEqual(r2.digest(raw), chunk["sha256"])
                stream.extend(raw)
            self.assertEqual(stream, b"".join(data for _, data in files))

    def test_changed_pack_cannot_publish_an_index(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            with self.assertRaises(ValueError):
                r2.stage([("Assets_010.pack", b"changed")], out)
            self.assertFalse(list(out.glob("*.json")))
