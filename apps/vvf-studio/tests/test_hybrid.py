"""End-to-end hybrid qualification through the native CLI, with separate plan tests."""
import json
import os
import random
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from studio import Codec, Project, Video, digest
from studio_hybrid import Piece, export_hybrid, plan_hybrid

VVF = os.environ.get("VVF_STUDIO_TEST_VVF")


class Plans(unittest.TestCase):
    def test_phase_repair_and_resynchronisation(self):
        v = Video(17,11,1,24,16)
        native = {"a":(8,8,4,16), "b":(8,8,4,16)}
        p, _ = plan_hybrid(v,[(0,7,"a",0),(7,16,"b",7)],native)
        self.assertEqual(p.operations, (Piece("a",0,4),(Piece("a",4,7),Piece("b",7,8)),Piece("b",8,16)))
        self.assertEqual((p.copied_frames,p.repaired_frames,p.repair_windows),(12,4,1))

    def test_misaligned_continuous_source_has_no_reuse(self):
        p, reason = plan_hybrid(Video(17,11,1,24,8),[(0,8,"a",1)],{"a":(8,8,4,16)})
        self.assertIsNone(p)
        self.assertIn("no output windows",reason)

    def test_lookalike_short_tail_from_middle_is_not_reusable(self):
        p, _ = plan_hybrid(Video(17,11,1,24,6),[(0,6,"a",0)],{"a":(8,8,4,16)})
        self.assertEqual(p.operations, (Piece("a",0,4),(Piece("a",4,6),)))

    def test_seeded_plan_never_changes_visible_source_coordinates(self):
        rng = random.Random(126101)
        layouts = {"a":(8,8,4,18),"b":(8,8,4,18)}
        useful = 0
        for _ in range(300):
            spans=[]
            expected=[]
            for _ in range(rng.randint(1,4)):
                identity = rng.choice(("a","b"))
                lo=rng.randrange(0,16)
                length=rng.randint(1,min(8,18-lo))
                start=len(expected)
                spans.append((start,start+length,identity,lo))
                expected.extend((identity,tick) for tick in range(lo,lo+length))
            p,_=plan_hybrid(Video(17,11,1,24,len(expected)),spans,layouts)
            if p is None:
                continue
            useful+=1
            actual=[]
            for op in p.operations:
                if isinstance(op, Piece):
                    self.assertEqual(op.start%4,0)
                    self.assertEqual(len(actual)%4,0)
                    if op.end%4:
                        self.assertEqual(op.end,18)
                    pieces=(op,)
                else:
                    pieces=op
                actual.extend((x.identity,tick) for x in pieces for tick in range(x.start,x.end))
            self.assertEqual(actual,expected)
        self.assertGreater(useful,20)

    def test_excessive_native_repair_window_is_refused(self):
        p, reason = plan_hybrid(Video(3840,2160,1,24,32),[(0,23,"a",0),(23,32,"b",23)],
                                {"a":(256,256,16,32),"b":(256,256,16,32)})
        self.assertIsNone(p)
        self.assertIn("repair exceeds",reason)


@unittest.skipUnless(VVF, "splice-enabled native VVF required")
class Hybrid(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temp.cleanup)
        cls.path = Path(cls.temp.name)
        cls.codec = Codec(VVF)
        cls.video = Video(17,11,1,24,16)
        for i in (0,1):
            raw = cls.path/f"s{i}.rgbv"
            n = cls.video.frame_bytes
            raw.write_bytes(cls.video.header()+b"".join(
                bytes(((j*23+t*(i+5)+i*59)%256 for j in range(n))) for t in range(16)))
            cls.codec.run("encode",raw,"-o",raw.with_suffix(".vvf"),"--tiled","--no-spill",
                          "--tile-edge",8,"--window-frames",4,"--max-error",0,"--workers",1)

    def editor(self, slug, edits):
        p = Project(self.path/slug,create=True,vvf=VVF)
        self.addCleanup(p.close)
        ids = [self.codec.import_vvf(p,self.path/f"s{i}.vvf") for i in (0,1)]
        for rev,(key,lo,hi) in enumerate(edits):
            p.command({"op":"append","asset":ids[key],"in":lo,"out":hi},rev,str(rev))
        return p

    @staticmethod
    def bricks(path):
        data = path.read_bytes()
        index = struct.unpack_from("<Q",data,len(data)-12)[0]
        rows = list(struct.iter_unpack("<Q",data[index+8:-16]))
        at = 40
        result = []
        for length, in rows:
            result.append(data[at:at+length])
            at += length
        assert at == index
        return result

    def test_native_cli_mixed_window_exact_and_reused(self):
        p = self.editor("mixed",[(0,0,7),(1,7,16)])
        out = self.path/"mixed.vvf"
        result = subprocess.check_output(
            [sys.executable,str(Path(__file__).resolve().parents[1]/"studio.py"),str(p.root),
             "render-hybrid",str(out),"--vvf",VVF,"--max-bytes","10000000"], text=True,timeout=60)
        info = json.loads(result)
        self.assertEqual(info["selected"],"hybrid")
        self.assertEqual((info["planned_copied_frames"],info["planned_repaired_frames"]),(12,4))
        self.assertIsNone(info["conventional_bytes"])
        a,b,d=map(self.bricks,(self.path/"s0.vvf",self.path/"s1.vvf",out))
        self.assertEqual(d[:6],a[:6])
        self.assertEqual(d[12:],b[12:])
        raw = self.path/"mixed-check.rgbv"
        self.codec.run("decode",out,"-o",raw,"--decode-n",0)
        n = self.video.frame_bytes
        self.assertEqual(raw.read_bytes(),
            (self.path/"s0.rgbv").read_bytes()[:24+7*n]+(self.path/"s1.rgbv").read_bytes()[24+7*n:])

    def test_size_regression_uses_actual_smaller_conventional_result(self):
        p = self.editor("compare",[(0,0,7),(1,7,16)])
        out = self.path/"safe.vvf"
        receipt = export_hybrid(self.codec,p,out)
        self.assertEqual(receipt["selected"],"conventional")
        self.assertEqual(receipt["bytes"],receipt["conventional_bytes"])
        # The candidate may be discarded before stitching when just its repairs exceed the baseline.
        self.assertIn("exceeds the byte ceiling",receipt["fallback_reason"])
        self.assertEqual(digest(out),receipt["output_sha256"])

    def test_pure_phase_shift_automatically_uses_existing_path(self):
        p = self.editor("unaligned",[(0,1,9)])
        out = self.path/"unaligned.vvf"
        receipt = export_hybrid(self.codec,p,out)
        self.assertEqual(receipt["selected"],"conventional")
        self.assertIn("no output windows",receipt["fallback_reason"])

    def test_byte_ceiling_and_wrong_candidate_fail_closed(self):
        p = self.editor("fail",[(0,0,7),(1,7,16)])
        out = self.path/"no.vvf"
        with self.assertRaisesRegex(ValueError,"exceeds the byte ceiling"):
            export_hybrid(self.codec,p,out,max_bytes=1)
        self.assertFalse(out.exists())
        original = self.codec.run

        def wrong(kind,*args):
            if kind=="splice-tiles":
                return original(kind,args[0],self.path/"s1.vvf",0,16)
            return original(kind,*args)
        with patch.object(self.codec,"run",side_effect=wrong), patch(
                "studio_hybrid.estimate_size", return_value=(self.path/"s1.vvf").stat().st_size):
            with self.assertRaisesRegex(ValueError,"differs from source timeline"):
                export_hybrid(self.codec,p,out,max_bytes=10000000)
        self.assertFalse(out.exists())
        self.assertFalse(list(self.path.glob(".studio-hybrid-*")))
