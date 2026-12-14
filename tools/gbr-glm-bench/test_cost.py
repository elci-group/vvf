import unittest
from cost import scenario


class CostTests(unittest.TestCase):
    def test_directive_4k24_output_only_example(self):
        result = scenario(3840, 2160, 24, .05, 3, .5)
        self.assertEqual(result["pixels_per_second"], 9953280)
        self.assertEqual(result["tokens_per_second"], 29859840)
        self.assertAlmostEqual(result["usd_per_playback_hour"], 53747.712)
        self.assertFalse(result["measured"])

    def test_invalid_scenarios(self):
        for fraction in (float("nan"), float("inf"), -1, 1.1):
            with self.assertRaises(ValueError):
                scenario(3840, 2160, 24, fraction, 3, .5)
