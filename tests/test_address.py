"""Changing the project's addresses: python -m unittest tests/test_address.py"""

import importlib.util
import json
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
spec = importlib.util.spec_from_file_location("address", ROOT / "scripts" / "address.py")
address = importlib.util.module_from_spec(spec)
spec.loader.exec_module(address)


class Reports(unittest.TestCase):
    def test_the_report_address_goes_into_both_places_and_out_again(self):
        now = json.loads((ROOT / "address.json").read_text(encoding="utf-8"))["reports"]
        for name in address.REPORTS:
            data = (ROOT / name).read_bytes()
            url = "https://reports.example.workers.dev"
            changed = address.change_reports(name, data, url)
            self.assertEqual(changed.count(url.encode()), 1, name)
            self.assertEqual(address.change_reports(name, changed, now), data, name)
            with self.assertRaises(SystemExit):
                address.change_reports(name, b"nothing", url)
        self.assertEqual(address.change_reports("README.md", b"x", "y"), b"x")

    def test_only_an_https_address_is_accepted(self):
        shape = address.SHAPES["website"]
        self.assertTrue(shape.fullmatch("https://reports.example.workers.dev"))
        for bad in ("http://example.com", "https://example.com?x=1", 'https://example.com/"', "https://u@example.com"):
            self.assertIsNone(shape.fullmatch(bad), bad)


if __name__ == "__main__":
    unittest.main()
