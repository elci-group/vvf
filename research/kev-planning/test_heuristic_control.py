import copy
import json
import unittest
from pathlib import Path
from heuristic_control import fit, predict, prepare, check_separation

class ControlTests(unittest.TestCase):
    def test_known_optimal_split_and_deterministic_ties(self):
        rows=[]
        for fraction in [0,1]:
            for _ in range(3):
                rows.append(dict(features=dict(repeated_fraction=fraction,mean_absolute_delta=0,frames=8),costs=dict(programme=1 if fraction==0 else 10,replan=10 if fraction==0 else 1,samples=20)))
        tree,cost=fit(rows,1)
        self.assertEqual(cost,6)
        self.assertEqual(predict(tree,rows[0]["features"]),"programme")
        self.assertEqual(predict(tree,rows[-1]["features"]),"replan")
        self.assertEqual(fit(list(reversed(rows)),1),(tree,cost))
        self.assertEqual(fit(rows,0)[0],{"candidate":"programme"})
    def test_source_aliases_and_overlapping_groups_rejected(self):
        left=[dict(source="one",source_path="a")]
        for right in [[dict(source="one",source_path="b")],[dict(source="two",source_path="a")]]:
            with self.assertRaises(ValueError):check_separation(left,right)
        check_separation(left,[dict(source="two",source_path="b")])
    def test_incomplete_or_unverified_outcomes_are_not_training_labels(self):
        original=json.loads((Path(__file__).parent/"development.jsonl").read_text().splitlines()[0])
        for mode in ["missing","inexact","nan"]:
            row=copy.deepcopy(original)
            if mode=="missing":row["_vvf"]["candidate_results"].pop()
            elif mode=="inexact":row["_vvf"]["candidate_results"][0]["exact"]=False
            else:row["state"]["repeated_fraction"]=float("nan")
            with self.assertRaises(ValueError):prepare(row)

if __name__=="__main__":unittest.main()
