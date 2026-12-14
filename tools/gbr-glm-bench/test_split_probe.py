import unittest

from split_probe import StripAttempts, strip_task, stitch_programmes


class SplitTests(unittest.TestCase):
    def test_strip_values_retain_global_row_origin(self):
        parent={"id":"full","width":2,"height":4,"frames":1,"gates":list(range(8))}
        task,y0=strip_task(parent,2,1)
        self.assertEqual((task["width"],task["height"],task["frames"],y0),(2,2,1,2))
        self.assertEqual(task["gates"],[4,5,6,7])
        self.assertEqual(parent["gates"],list(range(8)))

    def part(self,y0,rgb):
        return {"y0":y0,"candidate":{"task_id":str(y0),"width":2,"height":2,"frames":1,
                "result":{"type":"r1","instructions":[{"op":"span","count":2,"rgb":rgb},
                                                        {"op":"copy","start":0,"count":2}]}}}

    def test_local_copy_indices_are_rebased_without_changing_pixels(self):
        parent={"id":"full","width":2,"height":4,"frames":1}
        first=self.part(0,[1,2,3]);second=self.part(2,[4,5,6])
        result=stitch_programmes(parent,[second,first])
        instructions=result["result"]["instructions"]
        self.assertEqual([op["start"] for op in instructions if op["op"]=="copy"],[0,4])
        self.assertEqual(instructions[2]["rgb"],[4,5,6])
        self.assertEqual(second["candidate"]["result"]["instructions"][1]["start"],0)

    def test_missing_overlapping_or_incomplete_strips_cannot_make_a_full_block(self):
        parent={"id":"full","width":2,"height":4,"frames":1}
        for parts in ([self.part(0,[0,0,0])],
                      [self.part(0,[0,0,0]),self.part(1,[1,1,1])],
                      [self.part(1,[0,0,0]),self.part(2,[1,1,1])]):
            with self.assertRaises(ValueError):
                stitch_programmes(parent,parts)

    def outcome(self, request, exact):
        return {"request_id":request,"pipeline_status":"V2_exact" if exact else "V2_mismatch",
                "measurement":{"exact":exact}}

    def test_exact_strips_are_preserved_while_only_failed_strips_retry(self):
        tracker=StripAttempts(2,1)
        good=self.part(0,[1,2,3]);bad=self.part(2,[4,5,6])
        tracker.add(0,self.outcome("kept",True),good)
        tracker.add(1,self.outcome("bad-first",False),bad)
        self.assertEqual(tracker.retry_parts(),[1])
        tracker.add(1,self.outcome("good-retry",True),bad)
        self.assertEqual(tracker.retry_parts(),[])
        self.assertEqual(tracker.final_parts()[0][0]["request_id"],"kept")
        self.assertEqual(tracker.final_parts()[1][0]["request_id"],"good-retry")
        self.assertEqual(len(tracker.history[1]),2)
        with self.assertRaises(ValueError):
            tracker.add(0,self.outcome("unwanted-repeat",True),good)

    def test_retry_exhaustion_does_not_promote_a_wrong_strip(self):
        tracker=StripAttempts(1,1)
        candidate=self.part(0,[1,2,3])
        tracker.add(0,self.outcome("bad-first",False),candidate)
        tracker.add(0,self.outcome("bad-second",False),candidate)
        self.assertEqual(tracker.retry_parts(),[])
        self.assertEqual(len(tracker.exact),0)
        self.assertEqual(len(tracker.history[0]),2)
        with self.assertRaises(ValueError):
            tracker.add(0,self.outcome("third",True),candidate)

    def test_nonresponse_has_no_completion_credit(self):
        tracker=StripAttempts(1,1)
        tracker.add(0,{"request_id":"network-failed","pipeline_status":"request_failed"},None)
        self.assertEqual(tracker.retry_parts(),[0])
        self.assertEqual(len(tracker.exact),0)
        self.assertIsNone(tracker.final_parts()[0][1])

    def test_resuming_does_not_reset_a_previously_exhausted_retry_count(self):
        tracker=StripAttempts(2,1)
        candidate=self.part(0,[1,2,3])
        tracker.add(0,self.outcome("retained-good",True),candidate)
        tracker.add(1,self.outcome("original-failure",False),candidate)
        tracker.add(1,self.outcome("prior-retry-failure",False),candidate)
        self.assertEqual(tracker.retry_parts(),[])
        self.assertEqual(len(tracker.history[1]),2)
        self.assertEqual(tracker.exact[0][0]["request_id"],"retained-good")
