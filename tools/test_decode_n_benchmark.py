import copy
import unittest

from decode_n_benchmark import summarize


class SummaryTests(unittest.TestCase):
    def rows(self):
        return [dict(kind="d", n=str(n), brick="0", round="0", frames="64",
                     decoded_frames=str(max(1, 64 - n)), held_frames=str(min(63, n)),
                     fetched_bytes="100", samples="192", exact_samples="192",
                     max_error="0", sae="0", sse="0", wall_ns="100", cpu_ns="90")
                for n in [0, 1, 2, 4, 8, 16, 32, 64]]

    def test_complete_exact_ladder(self):
        result = summarize(self.rows())
        self.assertIsNone(result["d0"]["psnr_db"])
        self.assertEqual(result["d0"]["reconstructed_fraction"], 1)
        self.assertEqual(result["d64"]["reconstructed_fraction"], 1 / 64)

    def test_incomplete_and_duplicate_pairs_fail(self):
        rows = self.rows()
        for bad in [rows[:-1], rows + [rows[1]], rows + [rows[0]]]:
            with self.assertRaises(ValueError):
                summarize(bad)

    def test_exact_zero_cannot_pass_with_distortion(self):
        rows = copy.deepcopy(self.rows())
        rows[0]["sse"] = "1"
        with self.assertRaises(ValueError):
            summarize(rows)


if __name__ == "__main__":
    unittest.main()
