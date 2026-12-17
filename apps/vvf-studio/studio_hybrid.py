"""Experimental same-format VVF splicing with bounded repair windows."""
from contextlib import closing
from dataclasses import dataclass
from pathlib import Path
import re
import subprocess
import tempfile
import threading
from time import monotonic

from studio import Video, digest, publish, require
from studio_mnle import MAX_SPANS, verify_candidate
from studio_range import MAX_BATCH_BYTES, MAX_BATCH_FRAMES, decoder_pipe, stream_vvf_range

MAX_REPAIRS = 8
MAX_REPAIR_RGB = 512 * 1024**2  # total bytes streamed, not an RSS measurement
MAX_ONE_REPAIR_RGB = 256 * 1024**2
MAX_PLAN_WINDOWS = 4096
MAX_CANDIDATE_BYTES = 512 * 1024**2
LAYOUT = re.compile(rb"tile=(\d{1,5})x(\d{1,5}) window_frames=(\d{1,5}) frames=(\d{1,5})\r?\n\Z")

ESTIMATE = re.compile(rb"container_bytes=(\d{1,15}) bricks=(\d{1,8}) frames=(\d{1,6})\r?\n\Z")

@dataclass(frozen=True)
class Piece:
    identity: str
    start: int
    end: int


@dataclass(frozen=True)
class Plan:
    grid: int
    edge: int
    operations: tuple
    copied_frames: int
    repaired_frames: int
    repair_windows: int


def layout(codec, path):
    with decoder_pipe([codec.executable, "tile-layout", str(path)], 15) as out:
        data = out.read(128)
        match = LAYOUT.fullmatch(data)
        require(match is not None, "could not read the native VVF tile layout")
    return tuple(map(int, match.groups()))


def estimate_size(codec, args, expected_frames):
    with decoder_pipe([codec.executable, "splice-estimate", *map(str, args)], 15) as out:
        match = ESTIMATE.fullmatch(out.read(128))
        require(match is not None, "native splice size estimate failed")
    size, _, frames = map(int, match.groups())
    require(frames == expected_frames, "native splice size estimate has incorrect duration")
    return size


def plan_hybrid(video, spans, layouts):
    """Find exact source windows; everything else is a bounded repair."""
    formats = {spec[:3] for spec in layouts.values()}
    if len(formats) != 1 or any(identity not in layouts for _, _, identity, _ in spans):
        return None, "timeline is not entirely on one native VVF grid"
    tw, th, grid = formats.pop()
    edge = max(tw, th)
    if (tw, th) != (min(video.width, edge), min(video.height, edge)):
        return None, "the existing encoder cannot reproduce this tile shape"
    if grid <= 0 or (video.count + grid - 1) // grid > MAX_PLAN_WINDOWS:
        return None, "output window count exceeds the experimental planning budget"
    ops = []
    copied = repaired = repairs = i = 0
    for lo in range(0, video.count, grid):
        hi = min(video.count, lo + grid)
        pieces = []
        pos = lo
        while pos < hi:
            require(i < len(spans), "timeline ended before planned window")
            a, b, identity, offset = spans[i]
            require(a <= pos < b, "timeline spans do not cover the output")
            end = min(hi, b)
            first = offset + pos - a
            pieces.append(Piece(identity, first, first + end - pos))
            pos = end
            i += pos == b
        if len(pieces) == 1:
            p = pieces[0]
            available = layouts[p.identity][3]
            if p.start % grid == 0 and p.end == min(p.start + grid, available):
                copied += hi - lo
                if ops and isinstance(ops[-1], Piece) and ops[-1].identity == p.identity and ops[-1].end == p.start:
                    ops[-1] = Piece(p.identity, ops[-1].start, p.end)
                else:
                    ops.append(p)
                continue
        repairs += 1
        repaired += hi - lo
        if (repairs > MAX_REPAIRS or len(ops) >= MAX_SPANS
                or (hi-lo) * video.frame_bytes > MAX_ONE_REPAIR_RGB
                or repaired * video.frame_bytes > MAX_REPAIR_RGB):
            return None, "repair exceeds the experimental window or byte budget"
        ops.append(tuple(pieces))
    if not copied:
        return None, "no output windows match whole source windows"
    if len(ops) > MAX_SPANS:
        return None, "splice operation count exceeds the experimental budget"
    return Plan(grid, edge, tuple(ops), copied, repaired, repairs), None


def encode_repair(codec, dest, video, plan, pieces, assets, source_videos):
    """Feed only this output window to native N0 encode; never write a raster file."""
    count = sum(p.end - p.start for p in pieces)
    args = [codec.executable, "encode", "-", "-o", str(dest), "--tiled", "--no-spill",
            "--tile-edge", str(plan.edge), "--window-frames", str(count), "--max-error", "0",
            "--workers", "2", "--memory-budget", "512MiB"]
    window = min(MAX_BATCH_FRAMES, MAX_BATCH_BYTES // video.frame_bytes)
    with subprocess.Popen(args, stdin=subprocess.PIPE, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as process:
        def interrupt():
            if process.poll() is None:
                process.kill()
        timer = threading.Timer(180, interrupt)
        timer.daemon = True
        timer.start()
        try:
            try:
                with process.stdin as out:
                    out.write(Video(*video.format(), count).header())
                    for piece in pieces:
                        for first in range(piece.start, piece.end, 64):
                            with closing(stream_vvf_range(
                                    codec.executable, assets[piece.identity], source_videos[piece.identity],
                                    first, min(first + 64, piece.end), window)) as frames:
                                for frame in frames:
                                    out.write(frame)
            except BrokenPipeError as err:
                raise ValueError("bounded native repair stopped before all frames entered") from err
            require(process.wait() == 0, "bounded native repair failed")
        finally:
            timer.cancel()
            interrupt()


def export_hybrid(codec, project, target, *, max_bytes=None):
    target = Path(target).absolute()
    require(target.suffix.lower() == ".vvf" and not target.exists(),
            "hybrid export needs a new .vvf target")
    require(max_bytes is None or type(max_bytes) is int and 0 < max_bytes <= MAX_CANDIDATE_BYTES,
            "hybrid byte ceiling must be within 1..512 MiB")
    snap = project.state()
    fmt, count = project.validate(snap["graph"])
    require(fmt is not None, "empty timeline")
    video = Video(*fmt, count).validate(materialized=False)
    spans = project.timeline_spans(snap["graph"])
    assets = {identity: project.checked_path(identity) for _, _, identity, _ in spans if identity}
    source_videos = {identity: project.asset(identity) for identity in assets}
    layouts = {identity: layout(codec, path) for identity, path in assets.items() if path.suffix == ".vvf"}
    for identity, (_, _, _, length) in layouts.items():
        require(length == source_videos[identity].count, "source layout length mismatch")
    plan, reason = plan_hybrid(video, spans, layouts)
    if plan is None and max_bytes is not None:
        raise ValueError(f"no bounded hybrid candidate: {reason}; conventional comparison not requested")
    with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-hybrid-") as work:
        root = Path(work)
        candidate = root / "candidate.vvf"
        conventional = root / "baseline.vvf"
        baseline = None
        if max_bytes is None:
            started = monotonic()
            baseline = codec.export(project, conventional, snapshot=snap)
            conventional_seconds = monotonic()-started
        else:
            conventional_seconds = None
        ceiling = baseline["bytes"] if baseline else max_bytes
        size = None
        verification_seconds = None
        build_seconds = None
        if plan is not None:
            started = monotonic()
            args = []
            repaired_bytes = 0
            # Keep conventional export reusable; don't publish until the candidate
            # passes a byte check and an independent full-output sample comparison.
            for idx, operation in enumerate(plan.operations):
                if isinstance(operation, Piece):
                    args.extend((assets[operation.identity], operation.start, operation.end))
                else:
                    repaired = root / f"repair-{idx:04}.vvf"
                    encode_repair(codec, repaired, video, plan, operation, assets, source_videos)
                    repaired_bytes += repaired.stat().st_size
                    if repaired_bytes > min(ceiling, MAX_CANDIDATE_BYTES):
                        reason = "repair payload alone exceeds the byte ceiling"
                        break
                    args.extend((repaired, 0, sum(p.end-p.start for p in operation)))
            if reason is None:
                size = estimate_size(codec, args, count)
                if size > min(ceiling, MAX_CANDIDATE_BYTES):
                    reason = "hybrid candidate exceeds the byte ceiling"
                else:
                    codec.run("splice-tiles", candidate, *args)
                    require(candidate.stat().st_size == size, "hybrid candidate length differs from preflight")
            build_seconds = monotonic()-started
        if reason is None:
            started = monotonic()
            sample_digest = verify_candidate(project, codec, video, spans, assets, candidate)
            require(baseline is None or sample_digest == baseline["samples_sha256"],
                    "hybrid and independently verified conventional output differ")
            selected = candidate
            verification_seconds = monotonic()-started
        else:
            require(baseline is not None, f"{reason}; no output published")
            selected = conventional
            sample_digest = baseline["samples_sha256"]
        for identity, path in assets.items():
            require(project.asset_matches(identity, path), "source changed during hybrid export")
        result = {"revision": snap["revision"], "format": "VVF", "admission": "experimental",
                  "selected": "hybrid" if reason is None else "conventional", "fallback_reason": reason,
                  "frames": count, "bytes": selected.stat().st_size,
                  "samples_sha256": sample_digest, "output_sha256": digest(selected),
                  "maximum_bytes": ceiling, "hybrid_candidate_bytes": size,
                  "conventional_bytes": baseline["bytes"] if baseline else None,
                  "planned_copied_frames": plan.copied_frames if plan else 0,
                  "planned_repaired_frames": plan.repaired_frames if plan else 0,
                  "planned_repair_windows": plan.repair_windows if plan else 0,
                  "build_seconds": build_seconds, "verification_seconds": verification_seconds,
                  "conventional_seconds": conventional_seconds}
        publish(selected, target)
    return result
