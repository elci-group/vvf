import unittest
import provider

from task_encoding import encode_task


class EncodingTests(unittest.TestCase):
    def test_modulo_source_covers_both_discontinuities_without_healing_gates(self):
        task = {"id":"periodic", "width":512, "height":2, "frames":1,
                "gates":[{"kind":"constant", "rgb":[x%256,(255+y)%256,255-x%256]}
                         for y in range(2) for x in range(512)]}
        manifest = {"task_encoding":"spatial_affine_mod256_v1", "affine_contract":{
            "origin":[0,255,255], "step_x":[1,0,-1], "step_y":[0,1,0]}}
        encoded, contract = encode_task(task, manifest)
        self.assertIn("modulo 256", contract)
        self.assertEqual(encoded["width"], 512)
        task["gates"][256]["rgb"][0] = 255
        with self.assertRaises(ValueError):
            encode_task(task, manifest)

    def task(self):
        return {"id":"small","width":2,"height":2,"frames":1,
                "gates":[{"kind":"constant","rgb":[12,34,56]} for _ in range(4)]}

    def test_shared_gate_rejects_one_different_pixel(self):
        task = self.task()
        encoded, _ = encode_task(task, {"task_encoding":"shared_gate_v1"})
        self.assertNotIn("gates", encoded)
        self.assertEqual(encoded["shared_gate"], task["gates"][0])
        task["gates"][3]["rgb"][0] += 1
        with self.assertRaises(ValueError):
            encode_task(task, {"task_encoding":"shared_gate_v1"})

    def test_affine_descriptor_is_checked_at_every_spatial_pixel(self):
        task = self.task()
        task["gates"] = [{"kind":"constant","rgb":[x,y,x+y]} for y in range(2) for x in range(2)]
        manifest = {"task_encoding":"spatial_affine_v1", "affine_contract":{
            "origin":[0,0,0],"step_x":[1,0,1],"step_y":[0,1,1]}}
        encoded, _ = encode_task(task, manifest)
        self.assertEqual(encoded["spatial_affine"], manifest["affine_contract"])
        task["gates"][2]["rgb"][1] += 1
        with self.assertRaises(ValueError):
            encode_task(task, manifest)

    def test_full_encoding_preserves_original_payload_and_null_defaults(self):
        task = self.task()
        encoded, contract = encode_task(task, {"task_encoding":None})
        self.assertEqual(encoded, task)
        self.assertEqual(contract, "")

    def test_large_output_cap_is_explicit_and_bounded(self):
        manifest = {"endpoint":provider.OPENROUTER_ENDPOINT,"model":"z-ai/glm-5.3-flash",
                    "reasoning_effort":"low","checkpoint_revision":None,"tokenizer":None,"quantisation":"fp8"}
        for cap in (0, True, 8192, 131072):
            with self.assertRaises(ValueError):
                provider.make_payload(manifest | {"max_tokens":cap}, self.task(), "r1")

    def test_repeated_affine_encoding_has_no_temporal_change(self):
        task = self.task()
        task["gates"] = [{"kind":"constant","rgb":[x,y,x+y]} for y in range(2) for x in range(2)]
        manifest = {"task_encoding":"spatial_affine_repeat_v1", "affine_contract":{
            "origin":[0,0,0],"step_x":[1,0,1],"step_y":[0,1,1]}}
        for frames in (2, 4):
            task["frames"] = frames
            encoded, contract = encode_task(task, manifest)
            self.assertEqual(encoded["frames"], frames)
            self.assertIn("no temporal term", contract)
            self.assertEqual(encoded["spatial_affine"], manifest["affine_contract"])
            with self.assertRaises(ValueError):
                encode_task(task, manifest | {"task_encoding":"spatial_affine_v1"})
        task["gates"][3] = {"kind":"linear","first":[1,1,2],"last":[2,2,3]}
        with self.assertRaises(ValueError):
            encode_task(task, manifest)
