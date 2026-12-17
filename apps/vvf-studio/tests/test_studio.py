import hashlib
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from studio import Project, Codec, StudioError, inspect_file

CLI = Path(__file__).resolve().parents[1] / "studio.py"


def fixture(path, values, width=3, height=2, num=1, den=24):
    frames = [bytes([v, (v+1)%256, (v+2)%256]) * (width*height) for v in values]
    path.write_bytes(b"RGBV" + struct.pack("<IIIII", width, height, num, den, len(frames)) + b"".join(frames))
    return frames


class StudioTests(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.base = Path(self.tmp.name)
        self.root = self.base / "project"
        self.p = Project(self.root, create=True)
        self.source = self.base / "source.rgbv"
        self.frames = fixture(self.source, range(10, 18))
        self.before = hashlib.sha256(self.source.read_bytes()).hexdigest()
        self.a = self.p.import_rgbv(self.source)

    def tearDown(self):
        self.p.close()
        self.tmp.cleanup()

    def op(self, name, **payload):
        rev = self.p.state()["revision"]
        return self.p.command(dict(op=name, **payload), rev, f"op-{rev}")

    def add(self):
        self.op("append", asset=self.a, **{"in": 0, "out": 8})

    def render(self, expected, name="out.rgbv"):
        target = self.base / name
        receipt = self.p.render_rgbv(target)
        self.assertEqual(receipt["frames"], len(expected))
        # Independent oracle: direct test-frame concatenation, no Studio renderer calls.
        oracle = b"RGBV" + struct.pack("<IIIII",3,2,1,24,len(expected)) + b"".join(expected)
        self.assertEqual(target.read_bytes(), oracle)
        self.assertEqual(receipt["samples_sha256"], hashlib.sha256(oracle).hexdigest())
        return target

    def test_edit_render_reopen(self):
        self.add()
        self.op("split", clip=0, at=3)
        self.op("trim", clip=1, **{"in": 4, "out": 7})
        self.op("delete", clip=0)
        self.render(self.frames[4:7])
        self.op("undo")
        self.render(self.frames[:3]+self.frames[4:7], "undo.rgbv")
        self.op("redo")
        self.p.close()
        self.p = Project(self.root)
        self.render(self.frames[4:7], "reopen.rgbv")
        self.assertEqual(hashlib.sha256(self.source.read_bytes()).hexdigest(), self.before)

    def test_split_every_boundary(self):
        self.add()
        for cut in range(1,8):
            self.op("split", clip=cut-1, at=cut)
        self.render(self.frames)

    def test_frame_oracle(self):
        self.add()
        self.op("trim", clip=0, **{"in": 2, "out": 6})
        for i in range(4):
            v,d = self.p.frame(i)
            self.assertEqual(v.width,3)
            self.assertEqual(d,self.frames[i+2])
        with self.assertRaises(StudioError):
            self.p.frame(4)

    def test_wrong_revision_and_replay(self):
        cmd = {"op":"append","asset":self.a,"in":1,"out":4}
        self.assertFalse(self.p.command(cmd,0,"A")["replayed"])
        self.assertTrue(self.p.command(cmd,0,"A")["replayed"])
        with self.assertRaises(StudioError):
            self.p.command(dict(cmd, out=5),0,"A")
        with self.assertRaises(StudioError):
            self.p.command({"op":"undo"},0,"B")
        self.assertEqual(len(self.p.state()["graph"]["clips"]),1)

    def test_invalid_edit_not_committed(self):
        self.add()
        before = self.p.state()
        for payload in [
            {"op":"split","clip":0,"at":0}, {"op":"split","clip":0,"at":8},
            {"op":"trim","clip":0,"in":1,"out":9}, {"op":"delete","clip":-1},
            {"op":"append","asset":"../secret","in":0,"out":1},
            {"op":"append","asset":self.a,"in":False,"out":1},
        ]:
            with self.assertRaises(StudioError):
                self.p.command(payload,before["revision"],"bad")
            self.assertEqual(self.p.state(), before)

    def test_wrong_format_rejected(self):
        different = self.base / "other.rgbv"
        fixture(different,[1,2], width=4)
        b = self.p.import_rgbv(different)
        self.add()
        with self.assertRaisesRegex(StudioError,"mixed"):
            self.op("append",asset=b,**{"in":0,"out":2})

    def test_truncated_and_extra_bytes(self):
        for raw in [b"", self.source.read_bytes()[:-1],self.source.read_bytes()+b"x"]:
            path = self.base / "bad.rgbv"
            path.write_bytes(raw)
            with self.assertRaises(StudioError):
                self.p.import_rgbv(path)
        self.assertEqual(len(self.p.list_assets()),1)

    def test_no_overwrite(self):
        self.add()
        with self.assertRaises(StudioError):
            self.p.render_rgbv(self.source)
        self.assertEqual(hashlib.sha256(self.source.read_bytes()).hexdigest(),self.before)

    def test_asset_mutation_detected(self):
        self.add()
        stored = self.p.asset_path(self.a)
        with stored.open("r+b") as f:
            f.seek(24)
            f.write(b"\x00")
        target = self.base / "out.rgbv"
        with self.assertRaisesRegex(StudioError,"hash mismatch"):
            self.p.render_rgbv(target)
        self.assertFalse(target.exists())

    def test_duplicate_and_redo_branch(self):
        self.assertEqual(self.a,self.p.import_rgbv(self.source))
        self.assertEqual(len(self.p.list_assets()),1)
        self.add()
        self.op("split",clip=0,at=4)
        self.op("undo")
        self.op("trim",clip=0,**{"in":0,"out":6})
        with self.assertRaises(StudioError):
            self.op("redo")

    def test_uncommitted_process_exit(self):
        self.add()
        # Acknowledged revision persists; uncommitted SQLite mutation must not.
        self.p.close()
        code = ("import sqlite3,os,sys; c=sqlite3.connect(sys.argv[1]);"
                "c.execute('BEGIN IMMEDIATE'); c.execute('UPDATE meta SET revision=999'); os._exit(7)")
        result = subprocess.run([sys.executable,"-c",code,str(self.root/"project.sqlite3")])
        self.assertEqual(result.returncode,7)
        self.p = Project(self.root)
        self.assertEqual(self.p.state()["revision"],1)
        self.render(self.frames)

    def test_history_10000_edits(self):
        self.add()
        initial = self.p.state()["graph"]
        for i in range(10000):
            self.p.command({"op":"trim","clip":0,"in":i%2,"out":8},i+1,f"stress-{i}")
        final = self.p.state()["graph"]
        for i in range(10000):
            self.p.command({"op":"undo"},10001+i,f"undo-{i}")
        self.assertEqual(self.p.state()["graph"],initial)
        for i in range(10000):
            self.p.command({"op":"redo"},20001+i,f"redo-{i}")
        self.assertEqual(self.p.state()["graph"],final)

    def test_explicit_missing_codec(self):
        with self.assertRaisesRegex(StudioError,"unavailable"):
            Codec(str(self.base/"missing"))

    def test_user_cli(self):
        def run(*args):
            cmd = subprocess.run([sys.executable,str(CLI),str(self.root),*map(str,args)],
                                 capture_output=True,text=True,check=True)
            return cmd.stdout
        import json
        data = json.loads(run("state"))
        self.assertEqual(data["revision"],0)
        run("edit",json.dumps({"op":"append","asset":self.a,"in":0,"out":2}),"--revision",0,"--id","cli")
        target=self.base/"cli.rgbv"
        run("render",target)
        self.assertEqual(inspect_file(target).count,2)
        self.assertEqual(target.read_bytes()[24:],b"".join(self.frames[:2]))

    @unittest.skipUnless(os.environ.get("VVF_STUDIO_TEST_VVF"), "real VVF CLI not supplied; no native qualification")
    def test_real_vvf_roundtrip(self):
        self.add()
        self.op("trim",clip=0,**{"in":2,"out":7})
        codec = Codec(os.environ["VVF_STUDIO_TEST_VVF"])
        output = self.base / "native.vvf"
        receipt = codec.export(self.p,output)
        self.assertEqual(receipt["frames"],5)
        decoded_asset = codec.import_vvf(self.p,output)
        expected = b"RGBV"+struct.pack("<IIIII",3,2,1,24,5)+b"".join(self.frames[2:7])
        self.assertEqual(self.p.asset_path(decoded_asset).suffix, ".vvf")
        self.assertEqual(self.p.asset_path(decoded_asset).read_bytes(), output.read_bytes())
        self.assertEqual(self.p.native_samples(self.p.asset_path(decoded_asset), self.p.asset(decoded_asset), 1, 4),
                         tuple(self.frames[3:6]))
        self.op("place", asset=decoded_asset, track=1, at=0, **{"in":0,"out":5})
        from studio_playback import TimelinePlayback
        snap = TimelinePlayback(self.p)
        self.assertEqual([f for _, frames in snap.batches(batch=2) for f in frames], self.frames[2:7])
        restored = self.base / "restored.rgbv"
        self.p.render_rgbv(restored)
        self.assertEqual(restored.read_bytes(), expected)


if __name__ == "__main__":
    unittest.main()
