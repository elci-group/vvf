import json
import io
import os
from pathlib import Path
import tempfile
import unittest
from unittest import mock
import urllib.error

import provider


class SafetyTests(unittest.TestCase):
    def test_smaller_reservation_requires_bounded_route_and_preserves_old_ledger(self):
        manifest = self.manifest() | {"endpoint":provider.OPENROUTER_ENDPOINT, "model":"z-ai/glm-5.3-flash",
                                     "reservation_profile":"mistral_flash_bounded_20mill_v1"}
        payload = provider.make_payload(manifest, {}, "r1")
        self.assertEqual(provider.reservation_amount(manifest, payload), 20_000)
        changed = json.loads(payload)
        changed["provider"]["max_price"]["completion"] = 1
        with self.assertRaises(ValueError):
            provider.reservation_amount(manifest, json.dumps(changed).encode())
        with self.assertRaises(ValueError):
            provider.reservation_amount(manifest, payload + b" "*8192)
        with tempfile.TemporaryDirectory() as directory:
            ledger = str(Path(directory)/"budget.sqlite")
            provider.reserve(ledger, "old", 300_000)
            provider.reserve(ledger, "new1", 300_000, 20_000)
            provider.reserve(ledger, "new2", 300_000, 20_000)
            with self.assertRaises(ValueError):
                provider.reserve(ledger, "new3", 300_000, 20_000)

    def test_high_effort_is_preserved_and_medium_is_not_silently_mapped(self):
        for endpoint, model in ((provider.ENDPOINT, "zai-glm-5-3-flash"),
                                (provider.OPENROUTER_ENDPOINT, "z-ai/glm-5.3-flash")):
            manifest = self.manifest() | {"endpoint": endpoint, "model": model, "reasoning_effort": "high"}
            payload = json.loads(provider.make_payload(manifest, {}, "r1"))
            actual = payload["reasoning"]["effort"] if endpoint == provider.OPENROUTER_ENDPOINT else payload["reasoning_effort"]
            self.assertEqual(actual, "high")
            with self.assertRaises(ValueError):
                provider.make_payload(manifest | {"reasoning_effort": "medium"}, {}, "r1")

    def manifest(self):
        return {"endpoint": provider.ENDPOINT, "model": "zai-glm-5-3-flash",
                "reasoning_effort": "low", "checkpoint_revision": None,
                "tokenizer": None, "quantisation": None}

    def test_provider_and_effort_allowlisting(self):
        for changes in ({"endpoint": "https://attacker.invalid"},
                        {"model": "alias"}, {"reasoning_effort": "max"}):
            with self.assertRaises(ValueError):
                provider.make_payload(self.manifest() | changes, {}, "r1")

    def test_zai_model_specific_thinking_parameters(self):
        manifest = self.manifest() | {"endpoint": provider.ZAI_ENDPOINT, "model": "glm-4.7-flash", "reasoning_effort": "non-thinking"}
        payload = json.loads(provider.make_payload(manifest, {}, "r1"))
        self.assertEqual(payload["thinking"], {"type": "disabled"})
        self.assertNotIn("reasoning_effort", payload)
        payload = json.loads(provider.make_payload(manifest | {"model": "glm-5.3-flash", "reasoning_effort": "low"}, {}, "r1"))
        self.assertEqual(payload["reasoning_effort"], "low")
        self.assertEqual(payload["thinking"], {"type": "enabled"})
        self.assertFalse(payload["do_sample"])

    def test_openrouter_pins_mistral_without_provider_fallback(self):
        manifest = self.manifest() | {"endpoint": provider.OPENROUTER_ENDPOINT, "model": "z-ai/glm-5.3-flash"}
        payload = json.loads(provider.make_payload(manifest, {}, "r1"))
        self.assertEqual(payload["provider"]["only"], ["mistral"])
        self.assertFalse(payload["provider"]["allow_fallbacks"])
        self.assertEqual(payload["reasoning"]["effort"], "low")

    def test_provider_error_retains_numeric_code_without_secret_text(self):
        error = urllib.error.HTTPError(provider.ENDPOINT, 429, "", {},
            io.BytesIO(b'{"error":{"code":"1113","message":"SECRET_TEST_ONLY"}}'))
        self.assertEqual(provider.provider_error_code(error), "1113")
        error = urllib.error.HTTPError(provider.ENDPOINT, 429, "", {},
            io.BytesIO(b'{"error":{"code":"SECRET_TEST_ONLY"}}'))
        self.assertIsNone(provider.provider_error_code(error))

    def test_bounded_payload_and_r3_requires_independent_base(self):
        with self.assertRaises(ValueError):
            provider.make_payload(self.manifest(), {"data": "x" * 65536}, "r0")
        with self.assertRaises(ValueError):
            provider.make_payload(self.manifest(), {}, "r3")
        payload = json.loads(provider.make_payload(self.manifest(), {}, "r1"))
        self.assertNotIn("tools", payload)
        self.assertFalse(payload["stream"])

    def test_failed_and_duplicate_requests_cannot_reclaim_budget(self):
        with tempfile.TemporaryDirectory() as directory:
            path = str(Path(directory) / "ledger.sqlite")
            provider.reserve(path, "one", 500_000)
            provider.reserve(path, "two", 500_000)
            with self.assertRaises(ValueError):
                provider.reserve(path, "three", 500_000)
            with self.assertRaises(ValueError):
                provider.reserve(path, "one", 500_000)
            with self.assertRaises(ValueError):
                provider.reserve(path, "four", 100_000_000)

    def test_redirects_and_trace_overwrites_are_prohibited(self):
        with self.assertRaises(ValueError):
            provider.NoRedirect().redirect_request(None, None, 302, "", {}, "https://other.invalid")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "trace"
            provider.private_write(path, b"first")
            with self.assertRaises(FileExistsError):
                provider.private_write(path, b"replacement")
            self.assertEqual(path.stat().st_mode & 0o777, 0o600)

    def test_cross_process_serial_slot_blocks_concurrent_submission(self):
        with tempfile.TemporaryDirectory() as directory:
            ledger = Path(directory) / "ledger.sqlite"
            first = provider.acquire_serial_slot(ledger)
            try:
                with self.assertRaises(BlockingIOError):
                    provider.acquire_serial_slot(ledger)
            finally:
                os.close(first)
            os.close(provider.acquire_serial_slot(ledger))

    def run_client(self, directory, response=None, error=None):
        root = Path(directory)
        (root / "manifest.json").write_text(json.dumps(self.manifest()))
        (root / "task.json").write_text(json.dumps({"id": "test"}))
        argv = ["provider.py", str(root / "manifest.json"), str(root / "task.json"),
                str(root / "traces"), "--ledger", str(root / "ledger.sqlite"),
                "--authorize-paid", "--authorize-transmission", "--budget-micro-usd", "500000"]
        with mock.patch("sys.argv", argv), mock.patch.dict("os.environ", {"MISTRAL_API_KEY": "TEST_ONLY", "VVF_GBR_DISABLE": "0"}), \
             mock.patch.object(provider, "send", return_value=(json.dumps(response).encode(), "test-provider-id"), side_effect=error) as send, \
             mock.patch("builtins.print"):
            code = provider.main()
        send.assert_called_once()
        records = list((root / "traces").glob("*.record.json"))
        self.assertEqual(len(records), 1)
        self.assertNotIn("TEST_ONLY", records[0].read_text())
        return code, json.loads(records[0].read_text())

    def test_incomplete_paid_response_is_retained_but_not_emitted_as_candidate(self):
        with tempfile.TemporaryDirectory() as directory:
            code, record = self.run_client(directory, response={"model": "zai-glm-5-3-flash",
                "usage": {"completion_tokens": 4096}, "choices": [{"finish_reason": "length", "message": {"content": "partial"}}]})
            self.assertEqual(code, 1)
            self.assertEqual(record["status"], "failed")
            self.assertEqual(record["usage"]["completion_tokens"], 4096)
            self.assertFalse(list((Path(directory) / "traces").glob("*.candidate.json")))
            self.assertEqual(len(list((Path(directory) / "traces").glob("*.response.json"))), 1)

    def test_http_failures_have_no_retries_and_keep_reservation(self):
        with tempfile.TemporaryDirectory() as directory:
            code, record = self.run_client(directory, error=urllib.error.HTTPError(provider.ENDPOINT, 429, "TEST_ONLY", {}, None))
            self.assertEqual(code, 1)
            self.assertEqual(record["http_status"], 429)
            self.assertIsNone(record["actual_billed_usd"])
            self.assertEqual(record["reserved_micro_usd"], provider.RESERVE_MICRO_USD)

    def test_finished_candidate_stays_unverified(self):
        with tempfile.TemporaryDirectory() as directory:
            code, record = self.run_client(directory, response={"model": "zai-glm-5-3-flash",
                "choices": [{"finish_reason": "stop", "message": {"content": "{}"}}]})
            self.assertEqual(code, 0)
            self.assertFalse(record["verified"])
            self.assertFalse(record["g0_pass"])
            self.assertFalse(record["live_accelerator_eligible"])


if __name__ == "__main__":
    unittest.main()
