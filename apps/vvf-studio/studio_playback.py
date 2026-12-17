"""Immutable revision playback: ordered, bounded and independent of a display backend."""
from contextlib import closing
from itertools import islice
from pathlib import Path

from studio import HEADER, StudioError, Video, index, require
from studio_range import MAX_BATCH_BYTES, MAX_BATCH_FRAMES, stream_vvf_range


def fingerprint(path):
    stat = Path(path).stat()
    return stat.st_dev, stat.st_ino, stat.st_size, stat.st_mtime_ns, stat.st_ctime_ns


class TimelinePlayback:
    """A timeline snapshot with source integrity checked before playback starts."""

    def __init__(self, project, snapshot=None):
        self.project = project
        snap = project.state() if snapshot is None else snapshot
        self.revision = snap["revision"]
        graph = snap["graph"]
        fmt, self.count = project.validate(graph)
        require(fmt, "empty timeline")
        self.video = Video(*fmt, self.count).validate(materialized=False)
        self.spans = project.timeline_spans(graph)
        self.sources = {}
        for identity in {row[2] for row in self.spans if row[2]}:
            path = project.asset_path(identity)
            before = fingerprint(path)
            project.checked_path(identity)
            require(fingerprint(path) == before, "source changed while preparing playback")
            self.sources[identity] = path, project.asset(identity), before

    def batches(self, first=0, end=None, batch=MAX_BATCH_FRAMES, stream=True):
        first = index(first, "first frame")
        end = self.count if end is None else index(end, "exclusive end frame")
        if not first < end <= self.count or type(batch) is not int or not 1 <= batch <= MAX_BATCH_FRAMES:
            raise StudioError("invalid playback range or batch size")
        frame_bytes = self.video.frame_bytes
        step = min(batch, MAX_BATCH_BYTES // frame_bytes)
        for left, right, asset, source_start in self.spans:
            here, stop = max(first, left), min(end, right)
            if here >= stop:
                continue
            if asset is None:
                frame = bytes(frame_bytes)
                for pos in range(here, stop, step):
                    yield pos, (frame,) * min(step, stop-pos)
                continue
            path, video, original = self.sources[asset]
            if stream and path.suffix == ".vvf":
                for span_pos in range(here,stop,64):
                    span_end = min(span_pos+64,stop)
                    offset = source_start+span_pos-left
                    require(fingerprint(path) == original, "immutable source changed during playback")
                    with closing(stream_vvf_range(self.project.vvf,path,video,offset,
                                                  offset+span_end-span_pos,step)) as native:
                        for pos in range(span_pos,span_end,step):
                            n = min(step,span_end-pos)
                            frames = tuple(islice(native,n))
                            require(fingerprint(path) == original and len(frames) == n,
                                    "source changed or truncated during playback")
                            if pos+n==span_end:
                                # Confirm native exit before returning the final batch.
                                require(next(native,None) is None,"native stream returned extra frames")
                            yield pos, frames
                            del frames
                continue
            for pos in range(here, stop, step):
                require(fingerprint(path) == original, "immutable source changed during playback")
                offset = source_start + pos - left
                number = min(step, stop-pos)
                if path.suffix == ".vvf":
                    frames = self.project.native_samples(path, video, offset, offset+number)
                else:
                    with path.open("rb") as source:
                        source.seek(HEADER.size+offset*frame_bytes)
                        frames = tuple(source.read(frame_bytes) for _ in range(number))
                require(fingerprint(path) == original and all(len(frame)==frame_bytes for frame in frames),
                        "source changed or truncated during playback")
                yield pos, frames
                del frames
