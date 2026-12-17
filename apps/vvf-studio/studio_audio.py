"""Bounded 48 kHz stereo PCM, with V1-following timeline semantics."""
from fractions import Fraction
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import subprocess
import tempfile
import wave

RATE = 48000
CHANNELS = 2
SAMPLE_BYTES = 4
MAX_BYTES = 512 * 1024**2
BUFFER = 1024**2
DOMAIN = b"VVF-Studio/AV-asset/v1\x00"
ID = re.compile(r"[0-9a-f]{64}\Z")


class AudioError(ValueError):
    pass


def frame_to_sample(frame, num, den):
    """A timeline interval is [floor(start*rate), floor(end*rate))."""
    if any(type(n) is not int for n in (frame, num, den)) or frame < 0 or num <= 0 or den <= 0:
        raise AudioError("invalid frame/sample boundary")
    return frame * num * RATE // den


def _hash(path):
    h = hashlib.sha256()
    with Path(path).open("rb") as src:
        for chunk in iter(lambda: src.read(BUFFER), b""):
            h.update(chunk)
    return h.digest()


def audio_identity(rgbv_path, pcm_path=None):
    video = _hash(rgbv_path)
    if pcm_path is None:
        return video.hex()
    return hashlib.sha256(DOMAIN + video + _hash(pcm_path)).hexdigest()


def _target(project, identity):
    if not isinstance(identity, str) or not ID.fullmatch(identity):
        raise AudioError("invalid audio asset ID")
    return project.assets / (identity + ".pcm")


def audio_path(project, identity):
    path = _target(project, identity)
    try:
        mode = path.lstat().st_mode
    except FileNotFoundError:
        return None
    if not stat.S_ISREG(mode):
        raise AudioError("unsafe audio sidecar path")
    return path


def check_audio_identity(project, identity, path=None):
    path = project.asset_path(identity) if path is None else Path(path)
    pcm = audio_path(project, identity)
    if pcm is not None:
        v = project.asset(identity)
        if pcm.stat().st_size != frame_to_sample(v.count, v.num, v.den) * SAMPLE_BYTES:
            return False
    return audio_identity(path, pcm) == identity


def publish_audio(project, identity, pcm_path):
    """Publish the staged sidecar before making its database entry visible."""
    pcm_path = Path(pcm_path)
    target = _target(project, identity)
    with pcm_path.open("rb") as src:
        os.fsync(src.fileno())
    try:
        os.link(pcm_path, target)
    except FileExistsError:
        if audio_path(project, identity) is None or _hash(target) != _hash(pcm_path):
            raise AudioError("existing audio sidecar differs")
    if os.name == "posix":
        fd = os.open(project.assets, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
        try:
            os.fsync(fd)
        finally:
            os.close(fd)
    return target


def _starts_at_zero(stream):
    try:
        # Refuse absent timestamps as well as delayed/negative stream origins.
        return int(stream["start_pts"]) == 0 and Fraction(stream["start_time"]) == 0
    except (KeyError, ValueError, TypeError, ZeroDivisionError):
        return False


def decode_audio(source, dest, video, ffprobe=None, ffmpeg=None):
    """Normalize the one supported audio stream; leave no file for silent media."""
    source, dest = Path(source).resolve(strict=True), Path(dest).absolute()
    probe, codec = ffprobe or shutil.which("ffprobe"), ffmpeg or shutil.which("ffmpeg")
    if not probe or not codec or not source.is_file():
        raise AudioError("FFmpeg and FFprobe with a local source file are required")
    demux = {".mkv": "matroska", ".webm": "matroska", ".mp4": "mov", ".m4v": "mov", ".mov": "mov"}.get(source.suffix.lower())
    if demux is None:
        raise AudioError("unsupported media container for audio")
    common = ["-v", "error", "-protocol_whitelist", "file,pipe", "-f", demux]
    result = subprocess.run([probe, *common, "-show_entries", "stream=codec_type,start_pts,start_time",
                             "-of", "json", str(source)], capture_output=True, timeout=30)
    if result.returncode or len(result.stdout) > 262144:
        raise AudioError("audio timing probe failed")
    streams = json.loads(result.stdout)["streams"]
    sounds = [s for s in streams if s["codec_type"] == "audio"]
    if not sounds:
        return False
    pictures = [s for s in streams if s["codec_type"] == "video"]
    if len(sounds) != 1 or len(pictures) != 1:
        raise AudioError("audio import needs exactly one video and one audio stream")
    if not all(map(_starts_at_zero, (sounds[0], pictures[0]))):
        raise AudioError("audio and video require an explicit common zero start; delayed or unknown origins unsupported")
    count = frame_to_sample(video.count, video.num, video.den)
    if not 0 < count * SAMPLE_BYTES <= MAX_BYTES:
        raise AudioError("normalized audio exceeds sidecar limit")
    try:
        out = dest.open("xb")
    except FileExistsError:
        raise
    try:
        with out:
            r = subprocess.run([codec, "-nostdin", *common, "-xerror", "-i", str(source),
                "-map", "0:a:0", "-vn", "-sn", "-dn",
                "-af", f"aresample={RATE}:async=1000:first_pts=0,apad=whole_len={count},atrim=end_sample={count}",
                "-ac", str(CHANNELS), "-ar", str(RATE), "-c:a", "pcm_s16le", "-f", "s16le", "pipe:1"],
                stdout=out, stderr=subprocess.DEVNULL, timeout=300)
            if r.returncode or out.tell() != count * SAMPLE_BYTES:
                raise AudioError("audio decode failed or returned the wrong sample count")
            out.flush()
            os.fsync(out.fileno())
    except BaseException:
        dest.unlink(missing_ok=True)
        raise
    return True


def _spans(graph):
    spans = []
    for c in graph["clips"]:
        identity, start, stop = c["asset"], c["in"], c["out"]
        if spans and spans[-1][0] == identity and spans[-1][2] == start:
            spans[-1] = (identity, spans[-1][1], stop)
        else:
            spans.append((identity, start, stop))
    return spans


def _silence(dst, count):
    blank = bytes(min(BUFFER, count * SAMPLE_BYTES))
    remaining = count * SAMPLE_BYTES
    while remaining:
        n = min(len(blank), remaining)
        dst.writeframesraw(blank[:n])
        remaining -= n


def render_audio(project, graph, dest):
    """Write a frozen-graph WAV, truncating/padding at most one boundary sample per splice."""
    fmt, total_frames = project.validate(graph)
    if not fmt:
        raise AudioError("empty timeline")
    num, den = fmt[2:]
    sample = lambda t: frame_to_sample(t, num, den)
    total = sample(total_frames)
    if not 0 < total * SAMPLE_BYTES <= MAX_BYTES:
        raise AudioError("timeline audio exceeds bounded WAV output")
    spans = _spans(graph)
    assets = {identity: project.asset_path(identity) for identity, _, _ in spans}
    pcm = {identity: audio_path(project, identity) for identity in assets}
    for identity, path in assets.items():
        if not check_audio_identity(project, identity, path):
            raise AudioError("audio source hash mismatch")
    dest = Path(dest).absolute()
    if dest.exists() or dest.is_symlink():
        raise FileExistsError(dest)
    out = tempfile.NamedTemporaryFile(dir=dest.parent, prefix=".studio-audio-", delete=False)
    temp = Path(out.name)
    try:
        with out:
            with wave.open(out, "wb") as wav:
                wav.setparams((CHANNELS, 2, RATE, total, "NONE", "not compressed"))
                at = 0
                for identity, start, stop in spans:
                    end = at + stop - start
                    length = sample(end) - sample(at)
                    path = pcm[identity]
                    available = min(length, sample(stop) - sample(start)) if path else 0
                    if available:
                        with path.open("rb") as f:
                            f.seek(sample(start) * SAMPLE_BYTES)
                            remaining = available * SAMPLE_BYTES
                            while remaining:
                                data = f.read(min(BUFFER, remaining))
                                if not data:
                                    raise AudioError("audio sidecar is truncated")
                                wav.writeframesraw(data)
                                remaining -= len(data)
                    _silence(wav, length - available)
                    at = end
                _silence(wav, total - sample(at))
            out.flush()
            os.fsync(out.fileno())
        for identity, path in assets.items():
            if not check_audio_identity(project, identity, path):
                raise AudioError("audio source changed during render")
        os.link(temp, dest)  # publish atomically without replacing any existing output
    finally:
        temp.unlink(missing_ok=True)
    return {"samples": total, "sample_rate": RATE, "channels": CHANNELS,
            "tracks": "V1-following; overlays picture-only", "audio": any(pcm.values())}
