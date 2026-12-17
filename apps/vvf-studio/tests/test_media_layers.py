import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from studio import Project, StudioError, Video, HEADER

class LayerTest(unittest.TestCase):
    def test_precedence_offsets_black_gaps_and_history(self):
        with tempfile.TemporaryDirectory() as td:
            root=Path(td)
            p=Project(root/"p",create=True)
            try:
                def asset(name, values):
                    source=root/name
                    source.write_bytes(Video(1,1,1,24,len(values)).header()+bytes(x for v in values for x in [v]*3))
                    return p.import_rgbv(source)
                a=asset("a.rgbv",[11,12,13,14])
                b=asset("b.rgbv",[21,22,23,24])
                c=asset("c.rgbv",[31,32,33,34])
                def edit(op, **kw):
                    rev=p.state()["revision"]
                    return p.command(dict(op=op,**kw),rev,f"id-{rev}")
                edit("append",asset=a,**{"in":0,"out":4})
                edit("place",asset=b,track=1,at=1,**{"in":1,"out":4})
                edit("place",asset=c,track=2,at=2,**{"in":0,"out":1})
                with self.assertRaisesRegex(StudioError,"overlap"):
                    edit("place",asset=c,track=1,at=2,**{"in":0,"out":1})
                edit("place",asset=c,track=1,at=6,**{"in":2,"out":4})
                edit("split-layer",layer=2,at=3)
                expected=[11,22,31,24,0,0,33,34]
                self.assertEqual([p.frame(i)[1][0] for i in range(len(expected))],expected)
                out=root/"out.rgbv"; p.render_rgbv(out)
                self.assertEqual(list(out.read_bytes()[HEADER.size::3]),expected)
                edit("move-layer",layer=1,track=3,at=3)
                self.assertEqual(p.frame(3)[1],bytes([31]*3))
                edit("undo")
                self.assertEqual(p.frame(2)[1],bytes([31]*3))
                edit("redo")
                self.assertEqual(p.frame(3)[1],bytes([31]*3))
            finally:
                p.close()

@unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"),"native FFmpeg unavailable")
class MediaTest(unittest.TestCase):
    def test_cli_mp4_ingest_retains_audio_and_source_is_unchanged(self):
        with tempfile.TemporaryDirectory() as td:
            root=Path(td); source=root/"clip.mp4"; project=root/"edit"
            subprocess.run(["ffmpeg","-v","error","-f","lavfi","-i","color=s=64x32:r=12:d=0.5",
                "-f","lavfi","-i","sine=d=0.5","-c:v","mpeg4","-c:a","aac","-shortest",str(source)],check=True)
            before=source.read_bytes()
            def cli(*args):
                return subprocess.run([sys.executable,str(Path(__file__).resolve().parents[1]/"studio.py"),
                                       str(project),*map(str,args)],capture_output=True)
            self.assertEqual(cli("init").returncode,0)
            retained=cli("import-media",source,"--fps",12)
            self.assertEqual(retained.returncode,0,retained.stderr)
            audible=json.loads(retained.stdout)
            self.assertTrue(audible["audio_retained"])
            sidecar=project/"assets"/(audible["asset"]+".pcm")
            self.assertEqual(sidecar.stat().st_size,6*4000*4)
            self.assertTrue(any(sidecar.read_bytes()))
            result=cli("import-media",source,"--fps",12,"--discard-audio")
            self.assertEqual(result.returncode,0,result.stderr)
            meta=json.loads(result.stdout)
            self.assertEqual((meta["frames"],meta["audio_retained"]),(6,False))
            self.assertNotEqual(audible["asset"], meta["asset"])
            self.assertEqual(source.read_bytes(),before)
            self.assertEqual(cli("edit",json.dumps(dict(op="place",asset=meta["asset"], track=1,at=1, **{"in":0,"out":6})),"--revision",0,"--id","layer").returncode,0)
            out=root/"out.rgbv"
            self.assertEqual(cli("render",out).returncode,0)
            self.assertEqual(HEADER.unpack(out.read_bytes()[:HEADER.size]),(b"RGBV",64,32,1,12,7))
