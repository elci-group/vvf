import array
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch
import wave
import zipfile

sys.path.insert(0,str(Path(__file__).resolve().parents[1]))
from studio import Codec, Project, StudioError, Video
from studio_delivery import export_master, export_mp4

class DeliveryTests(unittest.TestCase):
    def setUp(self):
        self.work=tempfile.TemporaryDirectory()
        self.addCleanup(self.work.cleanup)
        self.root=Path(self.work.name)
        self.p=Project(self.root/"project",create=True)
        self.addCleanup(self.p.close)
        v=Video(21,15,1001,24000,9)
        src=self.root/"source.rgbv"
        with src.open("wb") as f:
            f.write(v.header())
            for i in range(v.count):
                f.write(bytes([25*i,50,100])*v.width*v.height)
        raw=self.root/"source.pcm"
        with raw.open("wb") as f:
            f.write(array.array("h",[1200,-1300]*(v.count * v.num * 48000 // v.den)).tobytes())
        self.a=self.p.import_rgbv(src,pcm_path=raw)
        self.p.command({"op":"append","asset":self.a,"in":2,"out":8},0,"cut")
        self.snap=self.p.state()
        self.p.command({"op":"trim","clip":0,"in":3,"out":7},1,"new")

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"),"FFmpeg unavailable")
    def test_mp4_and_proxy_are_synced_to_frozen_revision(self):
        for proxy in (False,True):
            out=self.root/f"{proxy}.mp4"
            report=export_mp4(self.p,out,self.snap,proxy=proxy)
            self.assertEqual((report["revision"],report["frames"]),(1,6))
            self.assertEqual((report["width"],report["height"]),(22,16))
            self.assertEqual(report["audio"]["samples_per_channel"],6*2002)
            self.assertTrue(report["audio"]["has_source_audio"])
            self.assertAlmostEqual(report["verification"]["sync_end_delta_ms"],0,delta=22)
            self.assertEqual(report["output_sha256"],hashlib.sha256(out.read_bytes()).hexdigest())
            self.assertFalse(report["exact"])
            decoded = subprocess.check_output(["ffmpeg","-v","error","-nostdin","-i",str(out),
                                               "-map","0:a:0","-c:a","pcm_s16le","-f","s16le","pipe:1"])
            pcm = array.array("h")
            pcm.frombytes(decoded)
            self.assertGreater(max(pcm), 600)
            self.assertLess(min(pcm), -600)
            self.assertAlmostEqual(len(pcm)//2, 12012, delta=1024)
            with self.assertRaises(StudioError):
                export_mp4(self.p,out,self.snap)

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"),"FFmpeg unavailable")
    def test_proxy_streams_without_full_raster_and_discard_on_cancel(self):
        with patch.object(self.p,"render_rgbv",side_effect=AssertionError("full RGBV forbidden for proxy")):
            cancelled=self.root/"cancel.mp4"
            with self.assertRaisesRegex(StudioError,"revision changed"):
                export_mp4(self.p,cancelled,self.snap,proxy=True,cancelled=lambda:True)
            self.assertFalse(cancelled.exists())
            self.assertFalse(list(self.root.glob(".studio-mp4-*")))
            out=self.root/"streamed.mp4"
            self.assertEqual(export_mp4(self.p,out,self.snap,proxy=True)["frames"],6)

    @unittest.skipUnless(os.environ.get("VVF_STUDIO_TEST_VVF"),"Set VVF_STUDIO_TEST_VVF for actual codec verification")
    def test_exact_native_bundle(self):
        out=self.root/"archive.zip"
        codec=Codec(os.environ["VVF_STUDIO_TEST_VVF"])
        report=export_master(self.p,codec,out,self.snap)
        with zipfile.ZipFile(out) as z:
            m=json.loads(z.read("manifest.json"))
            audio=z.read("audio.wav")
            self.assertEqual(m,report["manifest"])
            self.assertEqual(m["audio"]["sha256"],hashlib.sha256(audio).hexdigest())
            audiofile=self.root/"readback.wav"; audiofile.write_bytes(audio)
            with wave.open(str(audiofile),"rb") as wav:
                self.assertEqual((wav.getnframes(),wav.getframerate()),(12012,48000))
                self.assertEqual(wav.readframes(1),array.array("h",[1200,-1300]).tobytes())
            video=self.root/"readback.vvf"; video.write_bytes(z.read("video.vvf"))
        decoded=self.root/"reconstructed.rgbv"
        codec.run("decode",video,"-o",decoded,"--decode-n",0)
        expected=self.root/"oracle.rgbv"
        self.p.render_rgbv(expected,snapshot=self.snap)
        self.assertEqual(decoded.read_bytes(),expected.read_bytes())
        self.assertEqual(report["frames"],6)

    def test_hidden_base_mutation_fails_without_publication(self):
        v=Video(21,15,1001,24000,9)
        second=self.root/"overlay.rgbv"
        second.write_bytes(v.header()+b"\x00"*(v.frame_bytes*v.count))
        asset=self.p.import_rgbv(second)
        self.p.command({"op":"place","asset":asset,"in":0,"out":9,"track":1,"at":0},2,"overlay")
        path=self.p.asset_path(self.a)
        with path.open("ab") as f:
            f.write(b"x")
        out=self.root/"no.mp4"
        with self.assertRaises(StudioError):
            export_mp4(self.p,out)
        self.assertFalse(out.exists())

if __name__=="__main__":
    unittest.main()
