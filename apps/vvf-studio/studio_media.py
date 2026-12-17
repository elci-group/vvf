"""Explicit SDR/RGB8 CFR video ingest via trusted local FFmpeg utilities."""
from pathlib import Path
from fractions import Fraction
import json
import shutil
import subprocess
import tempfile

ALLOWED = {".mp4", ".m4v", ".mov", ".mkv", ".webm"}
HDR = {"smpte2084", "arib-std-b67", "smpte428"}
SUPPORTED_8BIT = {"yuv420p", "yuv422p", "yuv444p", "yuvj420p", "yuvj422p", "yuvj444p", "rgb24", "bgr24", "gbrp", "nv12"}

def ingest(project, path, fps, discard_audio, video_type, require, max_asset, header_size):
    path = path.resolve(strict=True)
    require(path.is_file() and path.suffix.lower() in ALLOWED, "expected a local MP4/MOV/MKV/WebM source")
    require(0 < path.stat().st_size <= max_asset, "conventional input exceeds asset cap")
    require(isinstance(fps,str) and len(fps) <= 20, "invalid output fps")
    try:
        rate = Fraction(fps)
    except (ValueError, ZeroDivisionError):
        require(False, "invalid output fps")
    require(1 <= rate <= 120 and rate.numerator <= 2**31-1 and rate.denominator <= 2**31-1, "output fps outside supported range")
    ffmpeg, ffprobe = shutil.which("ffmpeg"), shutil.which("ffprobe")
    require(ffmpeg and ffprobe, "FFmpeg and FFprobe required")
    prefix = ["-v","error","-protocol_whitelist","file,pipe","-f","matroska" if path.suffix.lower() in (".mkv",".webm") else "mov"]
    with tempfile.TemporaryDirectory(dir=project.root,prefix=".media-import-") as d:
        probe = subprocess.run([ffprobe,*prefix,"-show_entries",
                                "stream=codec_type,width,height,pix_fmt,color_transfer:stream_disposition=attached_pic",
                                "-of","json",str(path)],stdout=subprocess.PIPE,stderr=subprocess.DEVNULL,timeout=30)
        require(probe.returncode == 0 and len(probe.stdout) <= 256*1024, "media probe failed")
        streams = json.loads(probe.stdout)["streams"]
        videos = [x for x in streams if x.get("codec_type")=="video" and not x.get("disposition",{}).get("attached_pic")]
        require(len(videos)==1 and sum(x.get("codec_type")=="video" for x in streams)==1,
                "import needs exactly one video stream and no attached picture")
        v=videos[0]
        require(v.get("color_transfer") not in HDR and v.get("pix_fmt") in SUPPORTED_8BIT,
                "HDR, alpha and higher-bit-depth sources are not supported")
        w,h=v["width"],v["height"]
        frame=video_type(w,h,rate.denominator,rate.numerator,1).validate()
        limit=(max_asset-header_size)//frame.frame_bytes
        rgb=Path(d)/"normalized.rgbv"
        with rgb.open("w+b") as out:
            out.write(frame.header()); out.flush()
            # The extra frame detects a limit hit instead of silently truncating.
            proc=subprocess.run([ffmpeg,"-nostdin",*prefix,"-noautorotate","-i",str(path),
                                 "-map","0:v:0","-an","-sn","-dn",
                                 "-vf",f"fps={rate.numerator}/{rate.denominator},scale={w}:{h}",
                                 "-c:v","rawvideo","-threads:v","1","-pix_fmt","rgb24",
                                 "-frames:v",str(limit+1),"-f","rawvideo","pipe:1"],
                                stdout=out,stderr=subprocess.DEVNULL,timeout=300)
            require(proc.returncode==0, "video normalization failed")
            count, rest = divmod(out.tell()-header_size,frame.frame_bytes)
            require(not rest and 0<count<=limit, "normalized media exceeds cap or contains an incomplete frame")
            out.seek(0)
            out.write(video_type(w,h,rate.denominator,rate.numerator,count).header())
        from studio_audio import decode_audio
        pcm=Path(d)/"normalized.pcm"
        audio_retained = (not discard_audio and decode_audio(
            path, pcm, video_type(w,h,rate.denominator,rate.numerator,count), ffprobe, ffmpeg))
        identity=project.import_rgbv(rgb,path.name,pcm_path=pcm if audio_retained else None)
    return {"asset":identity,"normalization":"SDR RGB8 constant frame rate; original left unchanged",
            "frames":count,"output_fps":str(rate),"audio_retained":bool(audio_retained)}
