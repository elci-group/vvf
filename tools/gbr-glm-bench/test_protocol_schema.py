import json
import unittest

from protocol_schema import candidate_schema
import provider


class ContractTests(unittest.TestCase):
    task = {"id": "schema-test", "width": 2, "height": 2, "frames": 1}

    def test_schema_binds_identity_and_complete_r0_size(self):
        schema = candidate_schema(self.task, "r0")
        self.assertFalse(schema["additionalProperties"])
        self.assertEqual(schema["properties"]["task_id"]["enum"], ["schema-test"])
        pixels = schema["properties"]["result"]["properties"]["pixels"]
        self.assertEqual((pixels["minItems"], pixels["maxItems"]), (4, 4))
        self.assertEqual(pixels["items"]["items"]["maximum"], 255)

    def test_ir_and_corrections_are_bounded_not_arbitrary_code(self):
        schema = candidate_schema(self.task, "r1")
        instructions = schema["properties"]["result"]["properties"]["instructions"]
        self.assertEqual(instructions["maxItems"], 4)
        self.assertEqual({s["properties"]["op"]["enum"][0] for s in instructions["items"]["anyOf"]},
                         {"span", "ramp", "copy"})
        schema = candidate_schema(self.task, "r3")
        corrections = schema["properties"]["result"]["properties"]["corrections"]
        self.assertEqual(corrections["minItems"], 0)
        self.assertEqual(corrections["items"]["properties"]["index"]["maximum"], 3)

    def test_invalid_dimensions_rejected_before_a_request(self):
        for changes in ({"frames": 0}, {"width": True}, {"height": 1025}, {"width":512,"height":512,"frames":16}, {"frames": 17}, {"id": ""}):
            with self.assertRaises(ValueError):
                candidate_schema(self.task | changes, "r1")

    def test_native_schema_and_prompt_contract_are_distinct(self):
        manifest = {"endpoint": provider.OPENROUTER_ENDPOINT, "model": "z-ai/glm-5.3-flash",
                    "reasoning_effort": "low", "checkpoint_revision": None, "tokenizer": None,
                    "quantisation": "fp8", "response_contract": "schema_v1"}
        encoded = provider.make_payload(manifest, self.task, "r1")
        payload = json.loads(encoded)
        self.assertTrue(payload["response_format"]["json_schema"]["strict"])
        self.assertNotIn("plugins", payload)  # No provider response repair.
        zai = manifest | {"endpoint": provider.ZAI_ENDPOINT, "model": "glm-4.7-flash",
                          "reasoning_effort": "non-thinking"}
        payload = json.loads(provider.make_payload(zai, self.task, "r1"))
        self.assertEqual(payload["response_format"], {"type": "json_object"})
        self.assertIn("additionalProperties", payload["messages"][0]["content"])

    def test_layout_clarification_is_a_separately_versioned_contract(self):
        manifest = {"endpoint": provider.OPENROUTER_ENDPOINT, "model": "z-ai/glm-5.3-flash",
                    "reasoning_effort": "low", "checkpoint_revision": None, "tokenizer": None,
                    "quantisation": "fp8", "response_contract": "schema_v1"}
        before = json.loads(provider.make_payload(manifest, self.task, "r1"))
        after = json.loads(provider.make_payload(manifest | {"response_contract": "schema_v2"}, self.task, "r1"))
        self.assertNotIn("((t*height)+y)*width+x", before["messages"][0]["content"])
        self.assertIn("((t*height)+y)*width+x", after["messages"][0]["content"])
        self.assertEqual(before["response_format"], after["response_format"])
