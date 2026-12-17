"""Bounded local delivery from one frozen Studio graph (no network writes)."""
from contextlib import closing
from copy import deepcopy
from fractions import Fraction
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import stat
import subprocess
import tempfile
import threading
import wave
import zipfile

from studio import CHUNK, HEADER, MAX_ASSET, StudioError, Video, digest, inspect_file, publish, require

MAX_AUDIO = 512 * 1024**2
MAX_MOVIE = MAX_ASSET
HEADROOM = 16 * 1024**2

def _session(project, target, snapshot, suffix):
    out = Path(target).absolute()
    require(out.suffix.lower() == suffix and out.parent.is_dir(), f"delivery requires an existing parent and {suffix} extension")
    require(not os.path.lexists(out), "target already exists")
    snap = deepcopy(project.state() if snapshot is None else snapshot)
    fmt, count = project.validate(snap["graph"])
    require(fmt is not None, "empty timeline")
    return out, snap, Video(*fmt, count).validate()

def _sources(project, snap):
    for key in ("clips", "layers"):
        for identity in {piece["asset"] for piece in snap["graph"].get(key, [])}:
            project.checked_path(identity)

def _space(path, estimate):
    require(shutil.disk_usage(path).free >= estimate + HEADROOM, "insufficient temporary space for delivery")

def _audio(path, video):
    require(path.is_file() and path.stat().st_size <= MAX_AUDIO, "PCM delivery exceeds audio limit")
    try:
        with wave.open(str(path), "rb") as wav:
            channels, rate, width, count = wav.getnchannels(), wav.getframerate(), wav.getsampwidth(), wav.getnframes()
            expected = Fraction(video.count * video.num * rate, video.den)
            require(count > 0 and abs(count - expected) < 1 and wav.getcomptype() == "NONE", "audio duration does not match the selected video revision")
            remaining = count
            frame_bytes = channels * width
            while remaining:
                n = min(remaining, CHUNK // frame_bytes)
                require(len(wav.readframes(n)) == n * frame_bytes, "PCM payload truncated")
                remaining -= n
    except (wave.Error, EOFError) as exc:
        raise StudioError("invalid PCM WAV") from exc
    return {"channels":channels, "rate":rate, "bits_per_sample":width*8, "samples_per_channel":count}

def _render_audio(project, target, snap, video):
    from studio_audio import render_audio
    result = render_audio(project, snap["graph"], target)
    return {**_audio(target, video), "has_source_audio": result["audio"], "tracks": result["tracks"]}

def _tool(name, args, output=False):
    executable = shutil.which(name)
    require(executable is not None, name + " unavailable")
    try:
        result = subprocess.run([executable, *map(str, args)], stdin=subprocess.DEVNULL,
                                stdout=subprocess.PIPE if output else subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL, timeout=300)
    except (OSError, subprocess.TimeoutExpired) as exc:
        raise StudioError(name + " failed or timed out") from exc
    require(result.returncode == 0, name + " failed")
    return result.stdout

def _probe(path, video, pcm, width, height):
    data = json.loads(_tool("ffprobe", ["-v","error","-show_entries",
             "stream=codec_name,codec_type,width,height,pix_fmt,nb_frames,r_frame_rate,start_pts,duration_ts,time_base,sample_rate,channels",
             "-of","json",path], output=True))
    streams = data.get("streams", [])
    require(len(streams) == 2, "delivery has unexpected streams")
    v, a = streams
    duration = Fraction(video.count * video.num, video.den)
    try:
        require(v["codec_type"] == "video" and v["codec_name"] == "h264" and v["pix_fmt"] == "yuv420p"
                and (v["width"], v["height"]) == (width, height)
                and int(v["nb_frames"]) == video.count and Fraction(v["r_frame_rate"]) == Fraction(video.den, video.num)
                and int(v["start_pts"]) == 0
                and abs(int(v["duration_ts"])*Fraction(v["time_base"])-duration) <= Fraction(v["time_base"]),
                "H.264 delivery timeline validation failed")
        aduration = int(a["duration_ts"])*Fraction(a["time_base"])
        require(a["codec_type"] == "audio" and a["codec_name"] == "aac"
                and int(a["sample_rate"]) == pcm["rate"] and a["channels"] == pcm["channels"]
                and int(a["start_pts"]) == 0 and abs(aduration-duration) <= Fraction(1024, pcm["rate"]),
                "AAC delivery sync validation failed")
    except (KeyError, TypeError, ValueError, ZeroDivisionError) as exc:
        if isinstance(exc, StudioError):
            raise
        raise StudioError("incomplete MP4 verification metadata") from exc
    return {"video_seconds": float(duration), "audio_seconds": float(aduration),
            "sync_end_delta_ms": float(aduration-duration)*1000}

def _publish(source, target):
    with source.open("rb") as f:
        os.fsync(f.fileno())
    try:
        publish(source, target)
    except FileExistsError as exc:
        raise StudioError("target already exists") from exc

MAX_PROXY_WORK = 1024**3  # total RGB input, not peak memory


def _proxy_pipe(project, snap, args, cancelled):
    from studio_playback import TimelinePlayback
    playback = TimelinePlayback(project, snap)
    executable = shutil.which("ffmpeg")
    require(executable is not None, "ffmpeg unavailable")
    h = hashlib.sha256(playback.video.header())
    with subprocess.Popen([executable,*map(str,args)],stdin=subprocess.PIPE,stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as process:
        def stop():
            if process.poll() is None: process.kill()
        timer=threading.Timer(300,stop)
        timer.daemon=True
        timer.start()
        try:
            try:
                with process.stdin as sink, closing(playback.batches(batch=2)) as batches:
                    for tick, frames in batches:
                        require(not cancelled or not cancelled(),"preview revision changed")
                        for frame in frames:
                            sink.write(frame);h.update(frame)
            except BrokenPipeError as exc:
                raise StudioError("preview transcode stopped before all frames") from exc
            require(process.wait()==0,"ffmpeg preview failed")
        finally:
            timer.cancel()
            stop()
    return h.hexdigest()


def export_mp4(project, target, snapshot=None, *, proxy=False, cancelled=None):
    """H.264/AAC playback copy. Proxy preserves timing, reduces dimensions/quality."""
    out, snap, video = _session(project, target, snapshot, ".mp4")
    raw_bytes = HEADER.size + video.frame_bytes * video.count
    # Reserve enough for the scratch RGBV plus conservative output/audio room.
    if proxy:
        require(video.count*video.num<=30*video.den and raw_bytes-HEADER.size<=MAX_PROXY_WORK,
                "audible preview exceeds its duration or work limit")
        _space(out.parent, 16*1024**2)
    else:
        _space(out.parent, 2 * raw_bytes)
    _sources(project, snap)
    with tempfile.TemporaryDirectory(dir=out.parent, prefix=".studio-mp4-") as work:
        d=Path(work); rgbv=d/"timeline.rgbv"; pcm=d/"timeline.wav"; movie=d/"delivery.mp4"
        if not proxy:
            result=project.render_rgbv(rgbv, snapshot=snap)
            require(inspect_file(rgbv) == video, "RGBV timeline mismatch")
        audio=_render_audio(project, pcm, snap, video)
        scale=min(Fraction(1), Fraction(1280,video.width), Fraction(720,video.height)) if proxy else Fraction(1)
        w,h=(max(2, 2*math.ceil(n*scale/2)) for n in (video.width,video.height)) if proxy else (
            (video.width+1)//2*2,(video.height+1)//2*2)
        rgb_filter = f"scale={w}:{h}:out_color_matrix=bt709:out_range=tv" if proxy else (
            f"pad={w}:{h}:0:0:black,scale=iw:ih:out_color_matrix=bt709:out_range=tv")
        input_args=["-i","pipe:0"] if proxy else ["-skip_initial_bytes",HEADER.size,"-i",rgbv]
        args=["-hide_banner","-loglevel","error","-nostdin","-n","-filter_threads",2,
            "-f","rawvideo","-pixel_format","rgb24","-video_size",f"{video.width}x{video.height}",
            "-framerate",f"{video.den}/{video.num}",*input_args,
            "-i",pcm,"-map","0:v:0","-map","1:a:0","-vf",rgb_filter+",setsar=1,format=yuv420p",
            "-c:v","libx264","-threads:v",2,"-preset","veryfast" if proxy else "medium",
            "-crf",27 if proxy else 18,"-color_range","tv","-colorspace","bt709",
            "-color_trc","bt709","-color_primaries","bt709",
            "-c:a","aac","-b:a","96k" if proxy else "192k","-movflags","+faststart",
            "-fs",16*1024**2 if proxy else MAX_MOVIE,movie]
        if proxy:
            source_digest=_proxy_pipe(project,snap,args,cancelled)
        else:
            _tool("ffmpeg",args)
            source_digest=result["samples_sha256"]
        require(0 < movie.stat().st_size < (16*1024**2 if proxy else MAX_MOVIE), "MP4 output exceeds delivery limit")
        verification=_probe(movie, video, audio, w,h)
        receipt={"format":"MP4", "profile":"web-proxy" if proxy else "delivery",
                 "revision":snap["revision"], "frames":video.count,"width":w,"height":h,
                 "bytes":movie.stat().st_size,"output_sha256":digest(movie),
                 "source_rgbv_sha256":source_digest,"audio":audio,
                 "verification":verification,"exact":False}
        _sources(project, snap)
        require(not cancelled or not cancelled(),"preview revision changed")
        _publish(movie,out)
        return receipt

def _member(zip_file, name, source):
    item=zipfile.ZipInfo(name)
    item.create_system=3
    item.external_attr=(stat.S_IFREG | 0o600) << 16
    item.file_size=source.stat().st_size
    with source.open("rb") as src,zip_file.open(item,"w",force_zip64=True) as dst:
        shutil.copyfileobj(src,dst,CHUNK)

def _hash_member(bundle, name):
    h=hashlib.sha256()
    with bundle.open(name) as f:
        for part in iter(lambda: f.read(CHUNK), b""):
            h.update(part)
    return h.hexdigest()

def export_master(project, codec, target, snapshot=None):
    """ZIP with exact N0 VVF, exact timeline PCM and verified member manifest."""
    out,snap,video=_session(project,target,snapshot,".zip")
    raw_bytes=HEADER.size+video.frame_bytes*video.count
    _space(out.parent, 3 * raw_bytes)
    _sources(project, snap)
    with tempfile.TemporaryDirectory(dir=out.parent,prefix=".studio-master-") as work:
        d=Path(work); coded=d/"video.vvf"; pcm=d/"audio.wav"; archive=d/"master.zip"
        verification=codec.export(project,coded,snapshot=snap)
        require(verification["revision"]==snap["revision"] and verification["frames"]==video.count,
                "encoded video does not match export snapshot")
        audio=_render_audio(project,pcm,snap,video)
        vhash, ahash=digest(coded),digest(pcm)
        require(verification["output_sha256"]==vhash and 0<coded.stat().st_size<=MAX_ASSET,
                "verified VVF output changed or exceeded its limit")
        manifest={"schema":"vvf-studio.master/1","revision":snap["revision"],
                  "timeline":video.__dict__,"time_origin":{"num":0,"den":1},
                  "video":{"path":"video.vvf","fidelity":"N0 exact RGB8","sha256":vhash,"bytes":coded.stat().st_size,
                           "rgbv_sha256":verification["samples_sha256"],"verification":verification["verification"]},
                  "audio":{"path":"audio.wav","fidelity":"Exact rendered timeline PCM, not source bitstream",
                           "sha256":ahash,"bytes":pcm.stat().st_size,**audio}}
        encoded=(json.dumps(manifest,sort_keys=True,indent=2,allow_nan=False)+"\n").encode()
        _space(out.parent,coded.stat().st_size+pcm.stat().st_size)
        with zipfile.ZipFile(archive,"x",compression=zipfile.ZIP_STORED) as bundle:
            _member(bundle,"video.vvf",coded)
            _member(bundle,"audio.wav",pcm)
            bundle.writestr(zipfile.ZipInfo("manifest.json"),encoded)
        with zipfile.ZipFile(archive) as check:
            require(check.namelist()==["video.vvf","audio.wav","manifest.json"] and check.read("manifest.json")==encoded
                    and _hash_member(check,"video.vvf")==vhash and _hash_member(check,"audio.wav")==ahash,
                    "archive integrity validation failed")
        receipt={"format":"VVF+PCM ZIP","revision":snap["revision"],"frames":video.count,
                 "exact":True,"bytes":archive.stat().st_size,"output_sha256":digest(archive),"manifest":manifest}
        _sources(project, snap)
        _publish(archive,out)
        return receipt
