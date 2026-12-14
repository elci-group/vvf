import unittest

from rerun import double_pixels, double_task, select_jobs


class RerunTests(unittest.TestCase):
    def test_spatial_doubling_preserves_time_and_spatial_pattern(self):
        pixels = list(range(8))
        self.assertEqual(double_pixels(pixels, 2, 2, 2),
                         [0,0,1,1,0,0,1,1,2,2,3,3,2,2,3,3,
                          4,4,5,5,4,4,5,5,6,6,7,7,6,6,7,7])

    def test_doubling_correction_base_preserves_error_density(self):
        reference = [[0, 0, 0] for _ in range(4)]
        base = [[1, 0, 0], [0, 0, 0], [0, 0, 0], [0, 0, 0]]
        doubled = double_pixels(base, 2, 2, 1)
        expected = double_pixels(reference, 2, 2, 1)
        self.assertEqual([i for i, (a,b) in enumerate(zip(doubled, expected)) if a != b], [0,1,4,5])
        doubled[0][0] = 9
        self.assertEqual(base[0][0], 1)
        self.assertEqual(doubled[1][0], 1)

    def test_failed_values_and_completed_bad_json_are_not_selected_for_retry(self):
        def row(status, digest):
            return {"pipeline_status": status, "request_sha256": digest}
        jobs = select_jobs({"records": [row("V2_exact", "a"), row("V2_mismatch", "b"),
                                        row("V1_or_sandbox_rejected", "c"),
                                        row("request_failed", "d"), row("request_failed", "d")]})
        self.assertEqual([operation for operation, _ in jobs], ["spatial_double", "response_retry"])

    def test_scope_cannot_silently_expand_beyond_single_doubling(self):
        task = {"id":"source-2x2-f2","width":2,"height":2,"frames":2,"gates":[{} for _ in range(4)]}
        doubled = double_task(task)
        self.assertEqual((doubled["width"], doubled["height"], doubled["frames"]), (4,4,2))
        self.assertEqual(len(doubled["gates"]),16)
        with self.assertRaises(ValueError):
            double_task(doubled)
