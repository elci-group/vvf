"""Bounded, exact native range reads for Studio's tiled VVF sources."""
from contextlib import contextmanager
from pathlib import Path
import re
import shutil
import struct
import subprocess
import threading

HEADER = struct.Struct("<4s5I")
MAX_FRAME_BYTES = 32 * 1024**2
MAX_BATCH_BYTES = 112 * 1024**2
MAX_BATCH_FRAMES = 4
FIELDS = ("width", "height", "num", "den", "count")
META = re.compile(rb"width=(\d{1,10}) height=(\d{1,10}) frames=(\d{1,10}) timebase=(\d{1,10})/(\d{1,10})\r?\n?\Z")


class RangeError(ValueError):
    pass


def executable(path):
    value = shutil.which(path or "vvf")
    if value is None:
        raise RangeError("Native VVF CLI unavailable")
    return str(Path(value).resolve())


def metadata_values(meta):
    vals = tuple(meta[k] for k in FIELDS) if isinstance(meta, dict) else tuple(getattr(meta, k) for k in FIELDS)
    if not all(type(x) is int and 0 < x < 2**32 for x in vals):
        raise RangeError("Invalid VVF source metadata")
    if vals[0] * vals[1] * 3 > MAX_FRAME_BYTES:
        raise RangeError("Source frame exceeds Studio's native frame budget")
    return vals


@contextmanager
def decoder_pipe(command, timeout):
    with subprocess.Popen(command, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                          stderr=subprocess.DEVNULL) as proc:
        expired = threading.Event()

        def cancel():
            expired.set()
            if proc.poll() is None:
                proc.kill()

        timer = threading.Timer(timeout, cancel)
        timer.daemon = True
        timer.start()
        try:
            yield proc.stdout
            if proc.wait() != 0:
                raise RangeError("Native VVF request timed out" if expired.is_set() else
                                 "Native VVF request failed")
        finally:
            timer.cancel()
            if proc.poll() is None:
                proc.kill()
                proc.wait()


def inspect_vvf(vvf_executable, source_path):
    """Native v12 index metadata without reconstructing any frame."""
    cli = executable(vvf_executable)
    with decoder_pipe([cli, "metadata", str(Path(source_path).resolve())], 15) as out:
        data = out.read(257)
        match = META.fullmatch(data)
        if match is None:
            raise RangeError("Native VVF metadata unavailable; use the Studio build with tiled range support")
        w, h, count, num, den = map(int, match.groups())
    meta = dict(zip(FIELDS, (w, h, num, den, count)))
    metadata_values(meta)
    return meta


# Alias for callers that prefer the intent-revealing name.
inspect_vvf_metadata = inspect_vvf


def _iter_range(vvf_executable, source_path, meta, start, end, window, timeout):
    """Yields speculative frame arrivals; successful exhaustion verifies the range."""
    w, h, num, den, count = metadata_values(meta)
    if type(start) is not int or type(end) is not int or not 0 <= start < end <= count:
        raise RangeError("Invalid half-open VVF range")
    frame_bytes = w * h * 3
    if end-start > 64 or not 1 <= window <= MAX_BATCH_FRAMES or window * frame_bytes > MAX_BATCH_BYTES:
        raise RangeError("VVF request exceeds Studio's bounded range or window budget")
    cli = executable(vvf_executable)
    cmd = [cli, "decode", str(Path(source_path).resolve()), "-o", "-", "--start", str(start),
           "--end", str(end), "--decode-n", "0", "--no-afro", "--workers", "2",
           "--window-frames", str(window)]
    with decoder_pipe(cmd, timeout) as out:
        if out.read(HEADER.size) != HEADER.pack(b"RGBV", w, h, num, den, end - start):
            raise RangeError("Native VVF returned a different range or source format")
        for _ in range(start, end):
            frame = out.read(frame_bytes)
            if len(frame) != frame_bytes:
                raise RangeError("Native VVF range was truncated")
            yield frame
        if out.read(1):
            raise RangeError("Native VVF returned trailing data")


def iter_vvf_range(vvf_executable, source_path, meta, start, end):
    if type(start) is not int or type(end) is not int:
        raise RangeError("Invalid half-open VVF range")
    return _iter_range(vvf_executable, source_path, meta, start, end, end-start, 120)


def stream_vvf_range(vvf_executable, source_path, meta, start, end, window):
    """One native process for up to 64 frames; window and pipe backpressure bound buffering."""
    return _iter_range(vvf_executable, source_path, meta, start, end, window, 180)


def read_vvf_range(vvf_executable, source_path, meta, start, end):
    """Publishes results only after exact byte counts, EOF and success exit."""
    return tuple(iter_vvf_range(vvf_executable, source_path, meta, start, end))
