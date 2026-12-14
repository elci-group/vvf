import unittest

from orientation_summary import summarize


class SummaryTests(unittest.TestCase):
    def group(self):
        return {'repeat':0,'orientation':'vertical','calls':2,'serial_wall_ns':4_000_000_000,
                'parts':[{'part':0,'pipeline_status':'V2_exact','usage':{'cost':.001}},
                         {'part':1,'pipeline_status':'V2_mismatch','usage':{'cost':.002}}],
                'assembled_verification':{'measurement':{'exact':False}}}

    def test_rejected_candidate_cost_and_denominator_are_retained(self):
        result=summarize([self.group()])['conditions'][0]
        self.assertEqual(result['candidate_rejection_percent'],50)
        self.assertEqual(result['known_reported_cost_usd'],'0.003')
        self.assertEqual(result['exact_full_blocks'],0)

    def test_transport_failure_is_separate_from_numeric_rejection(self):
        group=self.group()
        group['parts'][1]={'part':1,'pipeline_status':'request_failed','usage':None}
        result=summarize([group])['conditions'][0]
        self.assertEqual(result['candidate_rejection_percent'],0)
        self.assertEqual(result['request_or_incomplete_failures'],1)
        self.assertEqual(result['completed_candidates'],1)

    def test_duplicate_groups_and_retries_cannot_inflate_comparison(self):
        with self.assertRaises(ValueError):
            summarize([self.group(),self.group()])
        group=self.group()
        group['parts'].append(group['parts'][1])
        with self.assertRaises(ValueError):
            summarize([group])
