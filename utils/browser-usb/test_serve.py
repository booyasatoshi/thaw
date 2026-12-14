"""Receipt lifecycle checks; no USB operations or firmware assets required."""

import importlib.util
import json
import tempfile
import unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("browser_usb_serve", Path(__file__).with_name("serve.py"))
serve = importlib.util.module_from_spec(spec)
spec.loader.exec_module(serve)


class NewAttemptTest(unittest.TestCase):
    def fixture(self, directory, writes=False):
        assets = Path(directory)
        manifest = {
            "attemptId": "previous-run",
            "expectedSerial": "MOCK-SPARE",
            "files": {"bundle": {"path": "bundle.tgz"}},
        }
        receipt = {
            "attemptId": "previous-run",
            "expectedSerial": "MOCK-SPARE",
            "deviceWritesStarted": writes,
            "error": {"reason": "RAM readback mismatch"},
        }
        (assets / "assets.json").write_text(json.dumps(manifest))
        (assets / "browser-receipt.json").write_text(json.dumps(receipt))
        return assets, manifest, receipt

    def test_new_run_keeps_receipt_and_requires_application_start(self):
        with tempfile.TemporaryDirectory() as directory:
            assets, before, receipt = self.fixture(directory)
            fresh = serve.begin_new_attempt(assets, "previous-run")
            self.assertNotEqual(fresh["attemptId"], before["attemptId"])
            self.assertTrue(fresh["requiresApplicationStart"])
            self.assertEqual(fresh["files"], before["files"])
            self.assertFalse((assets / "browser-receipt.json").exists())
            saved = list((assets / "attempt-receipts").glob("*.json"))
            self.assertEqual(len(saved), 1)
            self.assertEqual(json.loads(saved[0].read_text()), receipt)
            self.assertEqual(json.loads((assets / "assets.json").read_text()), fresh)

    def test_flash_or_unknown_write_state_cannot_be_restarted(self):
        for writes in (True, None):
            with self.subTest(writes=writes), tempfile.TemporaryDirectory() as directory:
                assets, before, receipt = self.fixture(directory, writes)
                with self.assertRaises(ValueError):
                    serve.begin_new_attempt(assets, "previous-run")
                self.assertEqual(json.loads((assets / "assets.json").read_text()), before)
                self.assertEqual(json.loads((assets / "browser-receipt.json").read_text()), receipt)

    def test_stale_page_cannot_reset_another_attempt(self):
        with tempfile.TemporaryDirectory() as directory:
            assets, before, receipt = self.fixture(directory)
            with self.assertRaises(ValueError):
                serve.begin_new_attempt(assets, "stale-page")
            self.assertEqual(json.loads((assets / "assets.json").read_text()), before)
            self.assertEqual(json.loads((assets / "browser-receipt.json").read_text()), receipt)


if __name__ == "__main__":
    unittest.main()
