import json
from types import SimpleNamespace
import unittest

from qualify import classify_replay


class QualificationTests(unittest.TestCase):
    def test_mathematical_failure_stays_a_scored_mismatch(self):
        result = SimpleNamespace(stdout=json.dumps({"exact": False, "matching_channels": 11}), returncode=1)
        checked = classify_replay(result)
        self.assertEqual(checked["pipeline_status"], "V2_mismatch")
        self.assertEqual(checked["measurement"]["matching_channels"], 11)
        self.assertFalse(checked["admitted"])

    def test_parse_failure_is_not_reclassified_as_inexact_channels(self):
        checked = classify_replay(SimpleNamespace(stdout="", returncode=1))
        self.assertEqual(checked["pipeline_status"], "V1_or_sandbox_rejected")
        self.assertIsNone(checked["measurement"])

    def test_exact_candidate_still_cannot_enter_live_decoder(self):
        checked = classify_replay(SimpleNamespace(stdout='{"exact":true}', returncode=0))
        self.assertEqual(checked["pipeline_status"], "V2_exact")
        self.assertFalse(checked["admitted"])
