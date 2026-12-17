from pathlib import Path
import shutil
import struct
import subprocess
import sys
import tempfile
import unittest
import wave

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from studio import Project, Video
from studio_audio import (AudioError, audio_identity, check_audio_identity, decode_audio,
                          frame_to_sample, publish_audio, render_audio, RATE)


def stereo(samples):
    return b"".join(struct.pack("<hh", s, s) for s in samples)


def left_samples(path):
    with wave.open(str(path), "rb") as f:
        assert f.getparams()[:3] == (2, 2, RATE)
        return [pair[0] for pair in struct.iter_unpack("<hh", f.readframes(f.getnframes()))]


class TimelineAudio(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        self.p = Project(self.root/"project", create=True)
        self.addCleanup(self.p.close)

    def pair(self, label, values, num=1, den=24):
        frames = len(values)
        video = Video(1,1,num,den,frames)
        rgb = self.root/(label+".rgbv")
        pcm = self.root/(label+".pcm")
        rgb.write_bytes(video.header() + bytes([0,0,0])*frames)
        pcm.write_bytes(stereo(v for i,v in enumerate(values)
                       for _ in range(frame_to_sample(i+1,num,den)-frame_to_sample(i,num,den))))
        identity = audio_identity(rgb, pcm)
        shutil.copyfile(rgb,self.p.assets/(identity+".rgbv"))
        with self.p.tx():
            publish_audio(self.p, identity, pcm)
            self.p.db.execute("INSERT INTO assets VALUES(?,?,?,?,?,?,?)",
                              (identity,label,*video.format(),frames))
        return identity

    def edit(self, op, **extras):
        revision = self.p.state()["revision"]
        self.p.command(dict(op=op,**extras),revision,str(revision))

    def cut(self, op, asset, start, stop, **extras):
        self.edit(op,asset=asset,**{"in":start,"out":stop},**extras)

    def render(self, file):
        dest = self.root/file
        result = render_audio(self.p,self.p.state()["graph"],dest)
        return result,left_samples(dest)

    def test_v1_trim_insert_overwrite_and_silent_overlay_extension(self):
        a=self.pair("a",[100,200,300,400,500])
        b=self.pair("b",[1100,1200,1300,1400,1500])
        self.assertNotEqual(a,b) # identical picture, different audio
        self.cut("append",a,0,5)
        self.edit("trim",clip=0,**{"in":1,"out":4})
        self.cut("insert-range",b,1,3,at=1)
        self.cut("overwrite-range",b,3,4,at=2)
        self.cut("place",b,0,3,track=1,at=4)
        report, pcm = self.render("cut.wav")
        self.assertEqual(report["samples"],14000)
        self.assertEqual(pcm[::2000],[200,1200,1400,300,400,0,0])
        frozen = self.p.state()
        self.edit("undo")
        self.assertEqual(self.render("undo.wav")[1][::2000],[200,1200,1400,300,400])
        self.assertTrue(check_audio_identity(self.p,a))
        path=self.p.assets/(a+".pcm")
        path.unlink()
        self.assertFalse(check_audio_identity(self.p,a))
        with self.assertRaisesRegex(AudioError,"audio source hash mismatch"):
            render_audio(self.p,frozen["graph"],self.root/"fail.wav")
        self.assertFalse((self.root/"fail.wav").exists())

    def test_fractional_framerate_does_not_accumulate_per_cut_error(self):
        a=self.pair("a",[400,500,600],1001,24000)
        # 29.97 fps alternates 1601/1602 PCM sample frames.
        b=self.pair("b",[100,200,300],1001,30000)
        self.assertNotEqual(a,b)
        for i in range(71):
            self.cut("append",b,i%3,i%3+1)
        report,pcm=self.render("fractional.wav")
        self.assertEqual(len(pcm),frame_to_sample(71,1001,30000))
        self.assertEqual(report["samples"],len(pcm))
        for i in range(71):
            self.assertEqual(pcm[frame_to_sample(i,1001,30000)],100*(i%3+1))

    @unittest.skipUnless(shutil.which("ffmpeg") and shutil.which("ffprobe"),"FFmpeg required")
    def test_ffmpeg_normalization_and_delayed_refusal(self):
        target=self.root/"input.mov"
        common=["ffmpeg","-nostdin","-v","error","-f","lavfi","-i","color=s=64x32:r=24:d=0.5"]
        sound=["-f","lavfi","-i","sine=frequency=440:sample_rate=44100:duration=0.25"]
        codecs=["-c:v","mpeg4","-c:a","pcm_s16le"]
        subprocess.run([*common,*sound,*codecs,str(target)],check=True)
        pcm=self.root/"decoded.pcm"
        self.assertTrue(decode_audio(target,pcm,Video(64,32,1,24,12)))
        self.assertEqual(pcm.stat().st_size,48000*4//2)
        self.assertTrue(any(pcm.read_bytes()[:24000]))
        self.assertFalse(any(pcm.read_bytes()[-24000:]))
        delayed=self.root/"late.mov"
        subprocess.run([*common,"-itsoffset","0.1",*sound,*codecs,str(delayed)],check=True)
        with self.assertRaisesRegex(AudioError,"common zero start"):
            decode_audio(delayed,self.root/"bad.pcm",Video(64,32,1,24,12))
        self.assertFalse((self.root/"bad.pcm").exists())
