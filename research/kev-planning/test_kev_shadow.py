import copy
import unittest
from kev_shadow import request, parse_response, advise, source_features
import io

class KevBoundary(unittest.TestCase):
    def fixture(self):
        return {"model":"kev-latest", "answers":{"representation":{"type":"choice", "choice":"programme", "confidence":.4, "probabilities":{"programme":.6,"replan":.3,"samples":.1}}}}
    def test_complete_ranking_and_no_outcome_leakage(self):
        self.assertEqual(parse_response(self.fixture())["ranking"], ["programme","replan","samples"])
        self.assertEqual(set(request(dict(width=128,height=128,frames=16))["state"]), {"feature_schema","width","height","frames"})
    def test_rejects_malformed_advice(self):
        for probabilities in [{"programme":1}, {"programme":float("nan"),"replan":.3,"samples":.1}, {"programme":.9,"replan":.9,"samples":.9}, {"unknown":.6,"replan":.3,"samples":.1}]:
            response=self.fixture();response["answers"]["representation"]["probabilities"]=probabilities
            with self.assertRaises(ValueError):parse_response(response)
        response=self.fixture();response["answers"]["representation"]["choice"]="samples"
        with self.assertRaises(ValueError):parse_response(response)
    def test_source_features_distinguish_content_and_bound_sampling(self):
        static = source_features(io.BytesIO(bytes([40])*3*64*64*32), 64, 64, 32)
        self.assertEqual(static["sampled_pairs"], 256)
        self.assertEqual(static["repeated_fraction"], 1)
        self.assertEqual(static["mean_absolute_delta"], 0)
        fade = source_features(io.BytesIO(bytes([0])*12+bytes([255])*12), 2, 2, 2)
        self.assertEqual(fade["repeated_fraction"], 0)
        self.assertEqual(fade["mean_absolute_delta"], 1)
        self.assertEqual(request(fade)["state"]["feature_schema"], "vvf.kev/v2")
        with self.assertRaises(ValueError): source_features(io.BytesIO(b""), 1, 1, 1)
        fade["mean_absolute_delta"] = float("nan")
        with self.assertRaises(ValueError): request(fade)

    def test_initial_field_features_are_normalized_and_versioned(self):
        features=dict(width=16,height=16,frames=8,sampled_pairs=112,repeated_fraction=1,mean_absolute_delta=0,gate_density=.125,constant_coverage=1,linear_coverage=0,raw_coverage=0,piecewise_coverage=0)
        self.assertEqual(request(features)["state"]["feature_schema"], "vvf.kev/v3")
        features["raw_coverage"]=1
        with self.assertRaises(ValueError):request(features)
        features["raw_coverage"]=0
        features["gate_density"]=0
        with self.assertRaises(ValueError):request(features)

    def test_unavailable_service_is_shadow_fallback(self):
        result=advise("http://127.0.0.1:1",dict(width=1,height=1,frames=1),"missing",timeout=2)
        self.assertIn("fallback",result)
        self.assertFalse(result["influences_encoding"])

if __name__ == "__main__": unittest.main()
