"""Opt-in, aligned VVF export. Construction and certification are deliberately separate."""
from contextlib import closing
import hashlib
from pathlib import Path
import tempfile
from time import monotonic

from studio import Video, digest, publish, require
from studio_range import MAX_BATCH_BYTES, MAX_BATCH_FRAMES, inspect_vvf, stream_vvf_range

MAX_SPANS = 128
MAX_CERTIFY_SECONDS = 900


def export_aligned(codec, project, target, snapshot=None, max_bytes=None):
    target = Path(target).absolute()
    require(target.suffix.lower() == ".vvf", "aligned export requires a VVF target")
    require(not target.exists(), "target already exists")
    require(max_bytes is None or (type(max_bytes) is int and max_bytes > 0),
            "aligned export byte ceiling must be positive")
    snap = project.state() if snapshot is None else snapshot
    fmt, count = project.validate(snap["graph"])
    require(fmt is not None, "empty timeline")
    video = Video(*fmt, count).validate(materialized=False)
    spans = project.timeline_spans(snap["graph"])
    require(0 < len(spans) <= MAX_SPANS, "aligned export span limit")
    require(all(identity is not None for _, _, identity, _ in spans),
            "aligned export cannot synthesize blank intervals")
    assets = {identity: project.checked_path(identity) for _, _, identity, _ in spans}
    require(all(path.suffix == ".vvf" for path in assets.values()),
            "aligned export needs native VVF throughout the visible timeline")
    with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-mnle-") as work:
        candidate = Path(work) / "candidate.vvf"
        args = [arg for start, stop, identity, offset in spans
                for arg in (assets[identity], offset, offset + stop - start)]
        started = monotonic()
        codec.run("splice-tiles", candidate, *args)
        build_seconds = monotonic() - started
        size = candidate.stat().st_size
        require(max_bytes is None or size <= max_bytes,
                "aligned export exceeds the caller's byte ceiling; use conventional export")
        verify_started = monotonic()
        sample_digest = verify_candidate(project, codec, video, spans, assets, candidate)
        for identity, path in assets.items():
            require(project.asset_matches(identity, path), "source changed during aligned export")
        output_hash = digest(candidate)
        verification_seconds = monotonic() - verify_started
        publish(candidate, target)
    return {"revision": snap["revision"], "format": "VVF", "execution": "M1 candidate; v12 brick relocation",
            "admission": "experimental", "frames": count, "bytes": size, "max_bytes": max_bytes,
            "samples_sha256": sample_digest, "output_sha256": output_hash,
            "verification": "every output RGB byte compared with the source edit graph",
            "build_seconds": build_seconds, "verification_seconds": verification_seconds}


def verify_candidate(project, codec, video, spans, assets, candidate):
    """Reference splice by source coordinate vs canonical candidate decode."""
    executable = codec.executable
    count = video.count
    window = min(MAX_BATCH_FRAMES, MAX_BATCH_BYTES // video.frame_bytes)
    revisions = {identity: project.asset(identity) for identity in assets}
    require(Video(**inspect_vvf(executable, candidate)) == video,
            "aligned export candidate metadata mismatch")
    deadline = monotonic() + MAX_CERTIFY_SECONDS
    sample_hash = hashlib.sha256(video.header())

    def sample_stream(path, meta, start, end):
        for first in range(start, end, 64):
            require(monotonic() < deadline, "aligned export verification budget exhausted")
            with closing(stream_vvf_range(executable, path, meta, first,
                                          min(first + 64, end), window)) as frames:
                for frame in frames:
                    require(monotonic() < deadline, "aligned export verification budget exhausted")
                    yield frame

    def reference():
        for start, stop, identity, offset in spans:
            with closing(sample_stream(assets[identity], revisions[identity], offset,
                                       offset + stop - start)) as frames:
                yield from frames

    with closing(reference()) as expected, closing(sample_stream(candidate, video, 0, count)) as actual:
        for tick, (a, b) in enumerate(zip(expected, actual, strict=True)):
            require(a == b, f"aligned export differs from source timeline at frame {tick}")
            sample_hash.update(a)
    return sample_hash.hexdigest()
