"""Run against the actual Rust binary with VVF_STUDIO_TEST_VVF=/path/to/vvf."""
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from time import monotonic
import unittest

from studio import Codec, Project, Video
from studio_mnle import export_aligned
from studio_range import inspect_vvf

VVF = os.environ.get("VVF_STUDIO_TEST_VVF")


@unittest.skipUnless(VVF, "real splice-enabled VVF CLI is required")
class Mnle(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.temp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(cls.temp.cleanup)
        cls.work = Path(cls.temp.name)
        cls.a, cls.b, cls.c, cls.d = [cls.work / (x + ".vvf") for x in "abcd"]
        for i, (output, count, window, tile) in enumerate([
            (cls.a, 11, 4, 8), (cls.b, 8, 4, 8), (cls.c, 2, 2, 8), (cls.d, 8, 4, 16),
        ]):
            raw = output.with_suffix(".rgbv")
            raw.write_bytes(Video(17, 11, 1, 24, count).header() + bytes(
                (v * 17 + v // (17 * 11 * 3) * (7 + i) + i * 83) % 256
                for v in range(17 * 11 * 3 * count)))
            cls.invoke("encode", raw, "-o", output, "--tiled", "--no-spill", "--window-frames", window,
                       "--tile-edge", tile, "--max-error", 0, "--workers", 1)

    @staticmethod
    def invoke(*args, okay=True):
        r = subprocess.run([VVF, *map(str,args)], capture_output=True, text=True, timeout=60)
        if (r.returncode == 0) != okay:
            raise AssertionError((args, r.returncode, r.stderr, r.stdout))
        return r

    def project(self, path, spans):
        project = Project(path, create=True, vvf=VVF)
        self.addCleanup(project.close)
        codec = Codec(VVF)
        ids = {path:codec.import_vvf(project,path) for path,_,_ in spans}
        for rev, (path,start,stop) in enumerate(spans):
            project.command({"op":"append","asset":ids[path],"in":start,"out":stop}, rev, str(rev))
        return project

    def payloads(self, path):
        data = path.read_bytes()
        offset = struct.unpack_from("<Q", data, len(data)-12)[0]
        sizes = struct.unpack_from(f"<{(len(data)-offset-24)//8}Q", data, offset+8)
        cursor = 40
        result = []
        for length in sizes:
            result.append(data[cursor:cursor+length])
            cursor += length
        self.assertEqual(cursor, offset)
        return result

    def test_cli_true_compressed_relocation(self):
        out = self.work / "relocate.vvf"
        report = self.invoke("splice-tiles", out, self.a, 4, 8, self.b, 0, 4, self.a, 8, 11)
        self.assertIn("reconstructed_frames=0",report.stdout)
        self.assertEqual(inspect_vvf(VVF,out)["count"],11)
        self.assertEqual(self.payloads(out),self.payloads(self.a)[6:12]+self.payloads(self.b)[:6]+self.payloads(self.a)[12:])
        self.invoke("verify",out,"--conformance")

    def test_short_tail_and_short_only(self):
        for name, spans, count in [("short-only", (self.a,8,11),3),
                                   ("short-source",(self.b,0,4,self.c,0,2),6)]:
            out = self.work / (name + ".vvf")
            self.invoke("splice-tiles",out,*spans)
            self.assertEqual(inspect_vvf(VVF,out)["count"],count)
            self.invoke("verify",out,"--conformance")

    def test_invalid_ranges_and_formats_leave_no_output(self):
        corrupt = self.work / "corrupt.vvf"
        b = bytearray(self.a.read_bytes())
        b[-1] ^= 1
        corrupt.write_bytes(b)
        for spans in [(self.a,1,4),(self.a,4,7),(self.a,4,4),(self.a,4,12),
                      (self.a,8,11,self.b,0,4),(self.a,0,4,self.d,0,4),(corrupt,0,4),
                      (self.a.with_suffix(".rgbv"),0,4)]:
            out = self.work / "refused.vvf"
            self.invoke("splice-tiles",out,*spans,okay=False)
            self.assertFalse(out.exists())
            self.assertFalse(list(self.work.glob(".vvf-splice-*")))

    def test_no_overwrite(self):
        out = self.work / "existing.vvf"
        out.write_bytes(b"untouched")
        self.invoke("splice-tiles",out,self.a,0,4,okay=False)
        self.assertEqual(out.read_bytes(),b"untouched")
        self.assertFalse(list(self.work.glob(".vvf-splice-*")))

    def test_studio_command_and_actual_baseline(self):
        root = self.work / "editor"
        project = self.project(root, [(self.a,4,8),(self.b,0,4)])
        out = self.work / "studio.vvf"
        started = monotonic()
        result = subprocess.check_output([sys.executable,str(Path(__file__).resolve().parents[1]/"studio.py"),
                                          str(root),"render-aligned",str(out),"--vvf",VVF],text=True,timeout=60)
        native_total = monotonic()-started
        receipt = json.loads(result)
        reference = self.work / "baseline.vvf"
        started = monotonic()
        normal = Codec(VVF).export(project,reference)
        conventional_total = monotonic()-started
        self.assertEqual(receipt["samples_sha256"],normal["samples_sha256"])
        self.assertEqual(receipt["frames"],8)
        self.assertEqual(receipt["revision"],2)
        if os.environ.get("VVF_MNLE_BENCH"):
            path = Path(os.environ["VVF_MNLE_BENCH"])
            path.write_text(json.dumps(dict(aligned=receipt, aligned_cli_total_seconds=native_total,
                                conventional_bytes=normal["bytes"],conventional_total_seconds=conventional_total),
                                indent=2)+"\n")

    def test_studio_byte_ceiling_refuses_without_publication(self):
        project = self.project(self.work/"budget-editor", [(self.b,0,4)])
        out = self.work/"budget-output.vvf"
        with self.assertRaisesRegex(ValueError,"exceeds the caller's byte ceiling"):
            export_aligned(Codec(VVF),project,out,max_bytes=1)
        self.assertFalse(out.exists())

    def test_studio_does_not_publish_valid_but_wrong_candidate(self):
        project = self.project(self.work/"wrong-editor", [(self.a,0,4),(self.b,0,4)])
        out = self.work/"wrong-output.vvf"

        class Wrong(Codec):
            def run(self, kind, dest, *unused):
                # Valid native stream, same geometry and duration, wrong edit order.
                return super().run(kind,dest, Mnle.b,0,4,Mnle.a,0,4)

        with self.assertRaisesRegex(ValueError,"differs from source timeline"):
            export_aligned(Wrong(VVF),project,out)
        self.assertFalse(out.exists())
        self.assertFalse(list(self.work.glob(".studio-mnle-*")))


if __name__ == "__main__":
    unittest.main()
