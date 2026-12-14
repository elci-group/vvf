import hashlib
import json
from pathlib import Path
import tempfile
import unittest

import provider
from summarize import summary


class LedgerTests(unittest.TestCase):
    def fixture(self, root, request_id, cost=None, status="failed"):
        provider.reserve(str(root / "budget.sqlite"), request_id, 1_000_000)
        task = {"id": "test", "width": 2, "height": 2, "frames": 1}
        payload = json.dumps({"messages": [{}, {"content": json.dumps({"task": task})}]}).encode()
        (root / (request_id + ".request.json")).write_bytes(payload)
        record = {"request_id": request_id, "started_unix_ns": 1, "status": status,
                  "request_sha256": hashlib.sha256(payload).hexdigest(),
                  "manifest": {"model": "test-model"}, "representation": "r1",
                  "usage": {"cost": cost} if cost is not None else None}
        (root / (request_id + ".record.json")).write_text(json.dumps(record))

    def test_rejected_and_unknown_costs_are_never_dropped(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root, "paid-mismatch", .003, "candidate_pending_V1_V2")
            (root / "paid-mismatch.verification.json").write_text(json.dumps({"measurement": {"exact": False}}))
            self.fixture(root, "network-failure")
            result = summary(root, root / "budget.sqlite")
            self.assertEqual(result["attempts"], 2)
            self.assertEqual(result["known_provider_reported_cost_usd"], "0.003")
            self.assertEqual(result["attempts_with_unknown_cost"], 1)
            self.assertEqual(result["status_counts"], {"V2_mismatch": 1, "request_failed": 1})
            self.assertIsNone(result["complete_invoice_total_usd"])

    def test_interrupted_reserved_attempt_stays_in_denominator(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            provider.reserve(str(root / "budget.sqlite"), "interrupted", 1_000_000)
            result = summary(root, root / "budget.sqlite")
            self.assertEqual(result["attempts"], 1)
            self.assertEqual(result["missing_final_records"], ["interrupted"])
            self.assertEqual(result["reserved_usd"], "0.25")

    def test_repaired_candidate_cannot_be_scored_as_original_output(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root, "wrapped", status="candidate_pending_V1_V2")
            (root / "wrapped.response.json").write_text(json.dumps({"choices": [{"message": {"content": "```json\n{}\n```"}}]}))
            (root / "wrapped.candidate.json").write_text("{}")
            with self.assertRaisesRegex(ValueError, "unmodified"):
                summary(root, root / "budget.sqlite")

    def test_generation_accounting_discrepancy_is_not_silently_reconciled(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root, "different-cost", .003)
            (root / "different-cost.generation.json").write_text(json.dumps({"data": {"total_cost": .004}}))
            with self.assertRaisesRegex(ValueError, "accounting cost discrepancy"):
                summary(root, root / "budget.sqlite")

    def test_accounting_reasoning_tokens_are_not_added_to_cost_again(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            self.fixture(root, "accounted", .003)
            (root / "accounted.generation.json").write_text(json.dumps({"data": {
                "total_cost": .003, "native_tokens_completion": 100, "native_tokens_reasoning": 80}}))
            result = summary(root, root / "budget.sqlite")
            self.assertEqual(result["generation_accounting_reported_total_usd"], "0.003")
            self.assertEqual(result["known_provider_reported_cost_usd"], "0.003")
