import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest import mock

import generation


class GenerationTests(unittest.TestCase):
    def test_read_only_accounting_retains_private_raw_and_redacts_console(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            keyfile = root / "key"
            keyfile.write_text("TEST_BEARER_SECRET")
            raw = json.dumps({"data": {"model": "test-model", "total_cost": .001,
                                     "account_private_metadata": "PRIVATE_TEST"}}).encode()
            response = mock.MagicMock()
            response.__enter__.return_value.read.return_value = raw
            opener = mock.Mock()
            opener.open.return_value = response
            output = io.StringIO()
            with mock.patch("sys.argv", ["generation.py", "test-id", str(root / "result.json"),
                                        "--credential-file", str(keyfile)]), \
                 mock.patch.object(generation.urllib.request, "build_opener", return_value=opener), \
                 contextlib.redirect_stdout(output):
                self.assertEqual(generation.main(), 0)
            request = opener.open.call_args.args[0]
            self.assertEqual(request.get_method(), "GET")
            self.assertEqual(request.full_url, "https://openrouter.ai/api/v1/generation?id=test-id")
            self.assertNotIn("TEST_BEARER_SECRET", output.getvalue())
            self.assertNotIn("PRIVATE_TEST", output.getvalue())
            self.assertEqual((root / "result.json").stat().st_mode & 0o777, 0o600)
            self.assertEqual((root / "result.json").read_bytes(), raw)
