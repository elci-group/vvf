#!/usr/bin/env python3
"""P0 reference edit host. Video-only RGBV; real VVF operations require the CLI."""
from __future__ import annotations
import argparse
import contextlib
import http.client
import hashlib
import heapq
import json
import os
from pathlib import Path
import re
import shutil
import sqlite3
import struct
import subprocess
import sys
import tempfile
from dataclasses import dataclass
import transport

HEADER = struct.Struct("<4sIIIII")
MAX_ASSET = 2 * 1024**3
MAX_FRAME = 32 * 1024**2
MAX_CLIPS = 10000
MAX_GRAPH_BYTES = 4 * 1024**2
HISTORY_BYTES = 128 * 1024**2
CHUNK = 1024**2
MAX_U32 = 2**32 - 1
HASH = re.compile(r"[0-9a-f]{64}\Z")


class StudioError(ValueError):
    pass


def require(condition, reason):
    if not condition:
        raise StudioError(reason)


@dataclass(frozen=True)
class Video:
    width: int
    height: int
    num: int
    den: int
    count: int

    @property
    def frame_bytes(self):
        return self.width * self.height * 3

    def format(self):
        return (self.width, self.height, self.num, self.den)

    def header(self):
        return HEADER.pack(b"RGBV", self.width, self.height, self.num, self.den, self.count)

    def validate(self, materialized=True):
        require(all(type(x) is int and 0 < x <= MAX_U32 for x in
                    (self.width, self.height, self.num, self.den, self.count)), "invalid RGBV header")
        require(self.frame_bytes <= MAX_FRAME, "frame exceeds reference host cap")
        if materialized:
            require(HEADER.size + self.frame_bytes * self.count <= MAX_ASSET, "asset exceeds reference host cap")
        return self


def inspect_file(path):
    with open(path, "rb") as source:
        raw = source.read(HEADER.size)
        require(len(raw) == HEADER.size, "truncated RGBV header")
        magic, *values = HEADER.unpack(raw)
        require(magic == b"RGBV", "not RGBV")
        video = Video(*values).validate()
        require(os.fstat(source.fileno()).st_size == HEADER.size + video.frame_bytes * video.count,
                "RGBV byte length does not match header")
    return video


def digest(path):
    h = hashlib.sha256()
    with open(path, "rb") as source:
        for block in iter(lambda: source.read(CHUNK), b""):
            h.update(block)
    return h.hexdigest()


def copy_bounded(source, target, cap=MAX_ASSET):
    count = 0
    while block := source.read(CHUNK):
        count += len(block)
        require(count <= cap, "copy exceeded byte limit")
        target.write(block)
    return count


def flush_file(file):
    file.flush()
    os.fsync(file.fileno())


def sync_dir(path):
    if os.name == "posix":
        fd = os.open(path, os.O_RDONLY | getattr(os, "O_DIRECTORY", 0))
        try:
            os.fsync(fd)
        finally:
            os.close(fd)


def publish(temp, target):
    # Atomic no-replace publication on same filesystem. No unsafe overwrite fallback.
    os.link(temp, target)
    sync_dir(Path(target).parent)


def bounded_json(value):
    s = json.dumps(value, separators=(",", ":"), sort_keys=True, allow_nan=False)
    require(len(s.encode()) <= MAX_GRAPH_BYTES, "graph exceeds budget")
    return s


def index(value, label):
    require(type(value) is int and 0 <= value <= MAX_U32, f"invalid {label}")
    return value


class Project:
    """SQLite transaction journal with monotonic revision and durable undo/redo states."""
    def __init__(self, root, create=False, vvf=None):
        self.root = Path(root).resolve()
        self.vvf = vvf
        if create:
            self.root.mkdir(mode=0o700, parents=False, exist_ok=False)
        require(self.root.is_dir(), "project directory not found")
        path = self.root / "project.sqlite3"
        require(create or path.is_file(), "project database not found")
        self.assets = self.root / "assets"
        self.assets.mkdir(mode=0o700, exist_ok=True)
        require(not self.assets.is_symlink(), "asset directory must not be a symlink")
        self.db = sqlite3.connect(path, isolation_level=None, timeout=5)
        self.db.execute("PRAGMA journal_mode=WAL")
        self.db.execute("PRAGMA synchronous=FULL")
        self.db.execute("PRAGMA foreign_keys=ON")
        if create:
            self.db.executescript("""
                BEGIN IMMEDIATE;
                CREATE TABLE meta(schema_version INTEGER NOT NULL, revision INTEGER NOT NULL, cursor INTEGER NOT NULL);
                CREATE TABLE states(pos INTEGER PRIMARY KEY, graph TEXT NOT NULL);
                CREATE TABLE assets(id TEXT PRIMARY KEY, label TEXT NOT NULL, width INTEGER NOT NULL,
                    height INTEGER NOT NULL, num INTEGER NOT NULL, den INTEGER NOT NULL, count INTEGER NOT NULL);
                CREATE TABLE commands(id TEXT PRIMARY KEY, revision INTEGER NOT NULL, request TEXT NOT NULL);
                INSERT INTO meta VALUES(1,0,0);
                INSERT INTO states VALUES(0,'{"clips":[]}');
                COMMIT;
            """)
        require(self.db.execute("SELECT schema_version FROM meta").fetchone() == (1,), "unsupported project schema")
        self.validate(self.state()["graph"])

    def close(self):
        self.db.close()

    @contextlib.contextmanager
    def tx(self):
        self.db.execute("BEGIN IMMEDIATE")
        try:
            yield
            self.db.execute("COMMIT")
        except BaseException:
            self.db.execute("ROLLBACK")
            raise

    def state(self):
        rev, cur = self.db.execute("SELECT revision,cursor FROM meta").fetchone()
        g = self.db.execute("SELECT graph FROM states WHERE pos=?", (cur,)).fetchone()
        require(g is not None, "missing graph revision")
        return {"revision": rev, "cursor": cur, "graph": json.loads(g[0])}

    def list_assets(self):
        return [{"id": r[0], "label": r[1], "video": Video(*r[2:]).__dict__}
                for r in self.db.execute("SELECT * FROM assets ORDER BY id")]

    def asset(self, identity):
        require(isinstance(identity, str) and HASH.fullmatch(identity), "invalid asset identity")
        row = self.db.execute("SELECT width,height,num,den,count FROM assets WHERE id=?", (identity,)).fetchone()
        require(row is not None, "asset not in project")
        return Video(*row).validate(materialized=False)

    def asset_path(self, identity):
        self.asset(identity)
        p = self.assets / (identity + ".rgbv")
        if not p.exists() and not p.is_symlink():
            p = self.assets / (identity + ".vvf")
        require(p.is_file() and not p.is_symlink(), "asset missing or unsafe")
        return p

    def import_rgbv(self, path, label=None, *, pcm_path=None):
        # Copy first, then validate and identify exact staged bytes.
        path = Path(path)
        require(path.is_file(), "source is not a file")
        with tempfile.NamedTemporaryFile(dir=self.assets, prefix=".import-", delete=False) as dest:
            temp = Path(dest.name)
            try:
                with path.open("rb") as source:
                    copy_bounded(source, dest)
                flush_file(dest)
            except BaseException:
                temp.unlink(missing_ok=True)
                raise
        try:
            video = inspect_file(temp)
            from studio_audio import audio_identity, publish_audio
            identity = audio_identity(temp, pcm_path)
            picture_digest = digest(temp)
            target = self.assets / (identity + ".rgbv")
            with self.tx():
                try:
                    publish(temp, target)
                except FileExistsError:
                    require(not target.is_symlink() and digest(target) == picture_digest,
                            "existing asset identity mismatch")
                if pcm_path is not None:
                    publish_audio(self, identity, pcm_path)
                self.db.execute("INSERT OR IGNORE INTO assets VALUES(?,?,?,?,?,?,?)",
                                (identity, (label or path.name)[:256], *video.format(), video.count))
                require(self.asset_matches(identity, target), "staged asset failed integrity check")
            return identity
        finally:
            temp.unlink(missing_ok=True)

    def validate(self, graph):
        require(isinstance(graph, dict) and set(graph) in ({"clips"}, {"clips", "layers"}), "invalid graph")
        clips = graph["clips"]
        require(isinstance(clips, list) and len(clips) <= MAX_CLIPS, "clip quota")
        fmt = None
        count = 0
        for clip in clips:
            require(isinstance(clip, dict) and set(clip) == {"asset", "in", "out"}, "invalid clip")
            video = self.asset(clip["asset"])
            start, end = index(clip["in"], "in"), index(clip["out"], "out")
            require(start < end <= video.count, "clip range outside source")
            if fmt is None:
                fmt = video.format()
            require(fmt == video.format(), "mixed dimensions or timebases require explicit normalization")
            count += end - start
        layers = graph.get("layers", [])
        require(isinstance(layers, list) and len(clips) + len(layers) <= MAX_CLIPS, "clip quota")
        by_track = {}
        for c in layers:
            require(isinstance(c, dict) and set(c) == {"asset", "in", "out", "track", "at"}, "invalid layer clip")
            track, at = index(c["track"], "track"), index(c["at"], "timeline position")
            require(1 <= track <= 31, "track outside 1..31")
            video = self.asset(c["asset"])
            start, end = index(c["in"], "in"), index(c["out"], "out")
            require(start < end <= video.count, "clip range outside source")
            fmt = fmt or video.format()
            require(fmt == video.format(), "mixed dimensions or timebases require explicit normalization")
            stop = at + end - start
            count = max(count, stop)
            by_track.setdefault(track, []).append((at, stop))
        for spans in by_track.values():
            spans.sort()
            require(all(a[1] <= b[0] for a, b in zip(spans, spans[1:])), "overlap within same track")
        if fmt:
            Video(*fmt, count).validate(materialized=False)
        return fmt, count

    @staticmethod
    def base_segment(clips, start, stop):
        """Take intersections at cumulative V1 coordinates without touching source bytes."""
        pos = 0
        result = []
        for c in clips:
            end = pos + c["out"] - c["in"]
            lo, hi = max(start, pos), min(stop, end)
            if lo < hi:
                result.append(dict(c, **{"in": c["in"] + lo - pos, "out": c["in"] + hi - pos}))
            pos = end
            if pos >= stop:
                break
        return result

    def source_frame(self, identity, tick):
        tick = index(tick, "source frame")
        video = self.asset(identity)
        require(tick < video.count, "frame outside source")
        path = self.checked_path(identity)
        if path.suffix == ".vvf":
            data, = self.native_samples(path, video, tick, tick + 1)
        else:
            with path.open("rb") as f:
                f.seek(HEADER.size + tick * video.frame_bytes)
                data = f.read(video.frame_bytes)
        require(len(data) == video.frame_bytes and self.asset_matches(identity, path), "incomplete or changed source frame")
        return video, data

    def command(self, command, expected, command_id):
        require(isinstance(command_id, str) and 0 < len(command_id) <= 128, "invalid command id")
        index(expected, "expected revision")
        require(isinstance(command, dict) and isinstance(command.get("op"), str), "invalid command")
        request = bounded_json(command)
        with self.tx():
            prior = self.db.execute("SELECT revision,request FROM commands WHERE id=?", (command_id,)).fetchone()
            if prior:
                require(prior[1] == request, "command ID reused with changed payload")
                return {"revision": prior[0], "replayed": True}
            state = self.state()
            require(expected == state["revision"], "stale revision")
            cursor, graph = state["cursor"], state["graph"]
            clips = graph["clips"]
            op = command["op"]
            if op in {"undo", "redo"}:
                require(set(command) == {"op"}, "unexpected command fields")
                cursor += -1 if op == "undo" else 1
                require(self.db.execute("SELECT 1 FROM states WHERE pos=?", (cursor,)).fetchone(), "no history in direction")
            else:
                if op == "append":
                    require(set(command) == {"op", "asset", "in", "out"}, "unexpected command fields")
                    clips.append({k: command[k] for k in ("asset", "in", "out")})
                elif op in {"insert-range", "overwrite-range"}:
                    require(set(command) == {"op", "asset", "in", "out", "at"}, "unexpected command fields")
                    asset = self.asset(command["asset"])
                    start, end = index(command["in"], "source in"), index(command["out"], "source out")
                    require(start < end <= asset.count, "clip range outside source")
                    where = index(command["at"], "V1 edit point")
                    base_length = sum(c["out"] - c["in"] for c in clips)
                    require(where <= base_length, "Edit point lies beyond V1; choose a V1 frame or its end")
                    added = end - start
                    stop = where if op == "insert-range" else min(base_length, where + added)
                    graph["clips"] = [
                        *self.base_segment(clips, 0, where),
                        {"asset": command["asset"], "in": start, "out": end},
                        *self.base_segment(clips, stop, base_length),
                    ]
                    if op == "insert-range" and graph.get("layers"):
                        rippled = []
                        for layer in graph["layers"]:
                            at = layer["at"]
                            layer_end = at + layer["out"] - layer["in"]
                            if at >= where:
                                rippled.append(dict(layer, at=at + added))
                            elif layer_end > where:
                                cut = layer["in"] + where - at
                                rippled.append(dict(layer, out=cut))
                                rippled.append(dict(layer, at=where + added, **{"in": cut}))
                            else:
                                rippled.append(layer)
                        graph["layers"] = rippled
                elif op == "place":
                    require(set(command) == {"op", "asset", "in", "out", "track", "at"}, "unexpected command fields")
                    graph.setdefault("layers", []).append({k: v for k, v in command.items() if k != "op"})
                elif op in {"move-layer", "trim-layer", "delete-layer", "split-layer"}:
                    fields = {"move-layer":{"track","at"}, "trim-layer":{"in","out"}, "delete-layer":set(), "split-layer":{"at"}}[op]
                    require(set(command) == {"op", "layer"} | fields, "unexpected command fields")
                    layers = graph.get("layers", [])
                    i = index(command["layer"], "layer")
                    require(i < len(layers), "layer not found")
                    if op == "delete-layer":
                        del layers[i]
                    elif op == "split-layer":
                        c = layers[i]
                        at = index(command["at"], "source split")
                        require(c["in"] < at < c["out"], "split must be inside clip")
                        layers[i:i+1] = [dict(c, out=at), dict(c, at=c["at"]+at-c["in"], **{"in":at})]
                    else:
                        layers[i] = dict(layers[i], **{k: command[k] for k in fields})
                elif op in {"split", "delete", "trim"}:
                    require(set(command) == ({"op","clip","at"} if op == "split" else
                                             {"op","clip","in","out"} if op == "trim" else {"op","clip"}),
                            "unexpected command fields")
                    i = index(command["clip"], "clip")
                    require(i < len(clips), "clip not found")
                    c = clips[i]
                    if op == "split":
                        at = index(command["at"], "source split")
                        require(c["in"] < at < c["out"], "split must be inside clip")
                        clips[i:i+1] = [dict(c, out=at), dict(c, **{"in": at})]
                    elif op == "trim":
                        clips[i] = dict(c, **{"in": command["in"], "out": command["out"]})
                    else:
                        del clips[i]
                else:
                    raise StudioError("unsupported edit operation")
                self.validate(graph)
                encoded = bounded_json(graph)
                used = self.db.execute("SELECT COALESCE(SUM(length(graph)),0) FROM states WHERE pos<=?", (cursor,)).fetchone()[0]
                require(used + len(encoded) <= HISTORY_BYTES, "history quota reached; commit refused")
                self.db.execute("DELETE FROM states WHERE pos>?", (cursor,))
                cursor += 1
                self.db.execute("INSERT INTO states VALUES(?,?)", (cursor, encoded))
            rev = state["revision"] + 1
            self.db.execute("UPDATE meta SET revision=?,cursor=?", (rev, cursor))
            self.db.execute("INSERT INTO commands VALUES(?,?,?)", (command_id, rev, request))
            return {"revision": rev, "replayed": False}

    def asset_matches(self, identity, path):
        from studio_audio import check_audio_identity
        return check_audio_identity(self, identity, path)

    def checked_path(self, identity):
        path = self.asset_path(identity)
        require(self.asset_matches(identity, path), "immutable asset hash mismatch")
        if path.suffix == ".rgbv":
            require(inspect_file(path) == self.asset(identity), "asset metadata mismatch")
        return path

    def timeline_spans(self, graph):
        """Return (start, end, visible asset or None, source start) for opaque video."""
        self.validate(graph)
        events = {}
        def add(track, pos, c):
            end = pos + c["out"] - c["in"]
            events.setdefault(pos, []).append((-track, end, c["asset"], c["in"]-pos))
            events.setdefault(end, [])
            return end
        pos = 0
        for c in graph["clips"]:
            pos = add(0, pos, c)
        for c in graph.get("layers", []):
            add(c["track"], c["at"], c)
        bounds = sorted(events.keys() | {0})
        active = []
        spans = []
        for start, end in zip(bounds, bounds[1:]):
            for item in events.get(start, []):
                heapq.heappush(active, item)
            while active and active[0][1] <= start:
                heapq.heappop(active)
            current = (start, end, active[0][2], start + active[0][3]) if active else (start,end,None,0)
            if spans and current[2] == spans[-1][2] and (not current[2] or current[3] == spans[-1][3]+start-spans[-1][0]):
                old = spans.pop()
                current = old[0], end, old[2], old[3]
            spans.append(current)
        return spans

    def native_samples(self, path, video, start, end):
        from studio_range import read_vvf_range
        executable = self.vvf or Codec(None).executable
        return read_vvf_range(executable, path, video.__dict__, start, end)

    def render_rgbv(self, target, snapshot=None):
        snapshot = self.state() if snapshot is None else snapshot
        graph = snapshot["graph"]
        fmt, count = self.validate(graph)
        require(fmt is not None, "empty timeline")
        video = Video(*fmt, count).validate()
        spans = self.timeline_spans(graph)
        paths = {identity: self.checked_path(identity) for identity in {c[2] for c in spans if c[2]}}
        target = Path(target).absolute()
        require(not target.exists(), "target already exists")
        with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-render-") as work:
            temp = Path(work) / "master.rgbv"
            with temp.open("xb") as out:
                out.write(video.header())
                black = bytes(CHUNK)
                for start, end, identity, offset in spans:
                    remaining = (end - start) * video.frame_bytes
                    if identity is None:
                        while remaining:
                            n = min(CHUNK, remaining)
                            out.write(black[:n])
                            remaining -= n
                    elif paths[identity].suffix == ".vvf":
                        source_video = self.asset(identity)
                        last = offset + end - start
                        from studio_range import MAX_BATCH_BYTES, MAX_BATCH_FRAMES
                        batch = min(MAX_BATCH_FRAMES, MAX_BATCH_BYTES // source_video.frame_bytes)
                        for first in range(offset, last, batch):
                            for frame in self.native_samples(paths[identity], source_video, first, min(first+batch,last)):
                                out.write(frame)
                    else:
                        with paths[identity].open("rb") as src:
                            src.seek(HEADER.size + offset * video.frame_bytes)
                            while remaining:
                                block = src.read(min(CHUNK, remaining))
                                require(block, "unexpected end of source")
                                out.write(block)
                                remaining -= len(block)
                flush_file(out)
            # Detect source mutation during evaluation before publication.
            for identity, path in paths.items():
                require(self.asset_matches(identity, path), "source changed during render")
            require(inspect_file(temp) == video, "render header mismatch")
            receipt = {"revision": snapshot["revision"], "samples_sha256": digest(temp),
                       "frames": count, "bytes": temp.stat().st_size,
                       "format": "RGBV", "verification": "reference graph render"}
            publish(temp, target)
        return receipt

    def frame(self, tick):
        tick = index(tick, "timeline frame")
        snap = self.state()
        fmt, count = self.validate(snap["graph"])
        require(fmt and tick < count, "frame outside timeline")
        for start, end, identity, offset in self.timeline_spans(snap["graph"]):
            if start <= tick < end:
                if identity is None:
                    video = Video(*fmt, count).validate(materialized=False)
                    return video, bytes(video.frame_bytes)
                path = self.checked_path(identity)
                video = self.asset(identity)
                first = offset + tick - start
                if path.suffix == ".vvf":
                    data, = self.native_samples(path, video, first, first+1)
                else:
                    with path.open("rb") as f:
                        f.seek(HEADER.size + first * video.frame_bytes)
                        data = f.read(video.frame_bytes)
                require(len(data) == video.frame_bytes and self.asset_matches(identity, path), "incomplete or changed frame")
                return video, data
        raise StudioError("frame not found")


class Codec:
    """Structured real CLI invocation; no claim of native qualification without it."""
    def __init__(self, executable):
        resolved = shutil.which(executable) if executable else shutil.which("vvf")
        require(resolved is not None, "VVF executable unavailable")
        self.executable = str(Path(resolved).resolve())

    def run(self, *args):
        # Child diagnostics are suppressed in this reference host; no shell.
        # A timeout bounds wait; this prototype does not yet enforce OS RSS/disk quotas.
        result = subprocess.run([self.executable, *map(str,args)], stdin=subprocess.DEVNULL,
                                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=300)
        require(result.returncode == 0, f"VVF {args[0]} failed (exit {result.returncode})")

    def import_vvf(self, project, path):
        from studio_range import inspect_vvf
        path = Path(path)
        require(path.is_file(), "source is not a file")
        with tempfile.TemporaryDirectory(dir=project.assets, prefix=".native-import-") as work:
            temp = Path(work)/"source.vvf"
            with path.open("rb") as source, temp.open("xb") as dest:
                copy_bounded(source, dest)
                flush_file(dest)
            video = Video(**inspect_vvf(self.executable, temp)).validate(materialized=False)
            self.run("verify", temp, "--conformance", "--window-frames", 4, "--workers", 2)
            identity = digest(temp)
            target = project.assets / (identity + ".vvf")
            with project.tx():
                try:
                    publish(temp, target)
                except FileExistsError:
                    require(not target.is_symlink() and digest(target) == identity,
                            "existing asset identity mismatch")
                project.db.execute("INSERT OR IGNORE INTO assets VALUES(?,?,?,?,?,?,?)",
                                   (identity,path.name[:256],*video.format(),video.count))
            project.vvf = self.executable
            return identity

    def export(self, project, target, snapshot=None):
        project.vvf = self.executable
        target = Path(target).absolute()
        require(not target.exists(), "target already exists")
        with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-export-") as work:
            master = Path(work) / "master.rgbv"
            result = project.render_rgbv(master, snapshot=snapshot)
            encoded = Path(work) / "master.vvf"
            decoded = Path(work) / "check.rgbv"
            self.run("encode", master, "-o", encoded, "--max-error", 0, "--tiled", "--memory-profile", "consumer")
            self.run("verify", encoded, "--conformance")
            self.run("verify", encoded, "--source", master)
            self.run("decode", encoded, "-o", decoded, "--decode-n", 0)
            require(inspect_file(decoded) == inspect_file(master) and digest(decoded) == digest(master),
                    "native exact roundtrip mismatch")
            result.update(format="VVF", verification="conformance + source verify + exact RGBV decode",
                          output_sha256=digest(encoded), bytes=encoded.stat().st_size)
            with encoded.open("rb") as f:
                os.fsync(f.fileno())
            publish(encoded, target)
            return result


def main(argv=None):
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("project", type=Path)
    sub = p.add_subparsers(dest="action", required=True)
    sub.add_parser("init")
    sub.add_parser("state")
    sub.add_parser("assets")
    imp = sub.add_parser("import")
    imp.add_argument("path", type=Path)
    imp.add_argument("--vvf", help="trusted path to real VVF CLI for .vvf sources")
    conventional = sub.add_parser("import-media", help="Normalize a local conventional video to RGB8 CFR")
    conventional.add_argument("path", type=Path)
    conventional.add_argument("--fps", required=True, help="Explicit output rate, e.g. 24 or 24000/1001")
    conventional.add_argument("--discard-audio", action="store_true", help="Import only picture, even when the source has audio")
    remote = sub.add_parser("import-url")
    remote.add_argument("url")
    remote.add_argument("--format", choices=("rgbv","vvf"), required=True)
    remote.add_argument("--vvf")
    remote.add_argument("--local-ip", help="explicitly permit only this non-public resolved address")
    cmd = sub.add_parser("edit")
    cmd.add_argument("command", help="typed JSON edit command")
    cmd.add_argument("--revision", type=int, required=True)
    cmd.add_argument("--id", required=True)
    render = sub.add_parser("render")
    render.add_argument("path", type=Path)
    render.add_argument("--vvf", help="trusted VVF CLI for native sources and export")
    render.add_argument("--endpoint")
    render.add_argument("--authorize-delivery", action="store_true")
    render.add_argument("--local-ip", help="explicitly permit only this non-public resolved address")
    for kind in ("render-mp4", "render-master", "render-proxy"):
        delivery = sub.add_parser(kind, help="Local verified delivery or bounded preview")
        delivery.add_argument("path",type=Path)
        delivery.add_argument("--vvf",help="trusted VVF CLI for a native source or verified master")
    aligned = sub.add_parser("render-aligned", help="Experimental exact VVF export for whole compatible bricks")
    aligned.add_argument("path", type=Path)
    aligned.add_argument("--max-bytes", type=int, help="Refuse candidates above this byte ceiling")
    aligned.add_argument("--vvf", help="trusted VVF CLI with splice-tiles support")
    hybrid = sub.add_parser("render-hybrid", help="Experimental hybrid trim with exact compactness guard")
    hybrid.add_argument("path", type=Path)
    hybrid.add_argument("--max-bytes", type=int, help="Use this explicit ceiling instead of a conventional comparison")
    hybrid.add_argument("--vvf", help="trusted VVF CLI with tile-layout and splice-tiles")
    preview = sub.add_parser("frame")
    preview.add_argument("tick", type=int)
    preview.add_argument("path", type=Path)
    preview.add_argument("--vvf", help="trusted VVF CLI for native source playback")
    args = p.parse_args(argv)
    project = Project(args.project, create=args.action == "init", vvf=getattr(args,"vvf",None))
    try:
        if args.action in ("init", "state"):
            result = project.state()
        elif args.action == "assets":
            result = project.list_assets()
        elif args.action == "import":
            path = args.path.resolve(strict=True)
            if path.suffix.lower() == ".vvf":
                result = {"asset": Codec(args.vvf).import_vvf(project, path)}
            else:
                result = {"asset": project.import_rgbv(path)}
        elif args.action == "import-media":
            from studio_media import ingest
            result = ingest(project, args.path, args.fps, args.discard_audio, Video, require, MAX_ASSET, HEADER.size)
        elif args.action == "import-url":
            with tempfile.TemporaryDirectory(dir=project.root, prefix=".remote-import-") as work:
                path = Path(work) / ("download." + args.format)
                with path.open("xb") as dest:
                    transport.get(args.url, dest, explicit_local_ip=args.local_ip)
                    flush_file(dest)
                identity = (Codec(args.vvf).import_vvf(project, path) if args.format == "vvf"
                            else project.import_rgbv(path, "remote RGBV"))
                result = {"asset": identity}
        elif args.action == "edit":
            result = project.command(json.loads(args.command), args.revision, args.id)
        elif args.action == "render-aligned":
            from studio_mnle import export_aligned
            result = export_aligned(Codec(args.vvf), project, args.path, max_bytes=args.max_bytes)
        elif args.action in {"render-mp4", "render-master", "render-proxy"}:
            from studio_delivery import export_mp4, export_master
            if args.action == "render-master":
                result = export_master(project, Codec(args.vvf), args.path)
            else:
                result = export_mp4(project,args.path,proxy=args.action=="render-proxy")
        elif args.action == "render-hybrid":
            from studio_hybrid import export_hybrid
            result = export_hybrid(Codec(args.vvf), project, args.path, max_bytes=args.max_bytes)
        elif args.action == "frame":
            video, data = project.frame(args.tick)
            with args.path.open("xb") as f:
                f.write(f"P6\n{video.width} {video.height}\n255\n".encode())
                f.write(data)
            result = {"path": str(args.path), "format": "PPM", "frame": args.tick}
        else:
            require(not args.endpoint or args.authorize_delivery, "endpoint delivery requires explicit authorization")
            require(not args.authorize_delivery or args.endpoint, "no endpoint provided")
            if args.endpoint:
                transport.validate_url(args.endpoint)
            result = (Codec(args.vvf).export(project, args.path) if args.path.suffix.lower() == ".vvf"
                      else project.render_rgbv(args.path))
            if args.endpoint:
                try:
                    result["delivery"] = transport.put(args.endpoint, args.path,
                        expected_sha256=result.get("output_sha256", result["samples_sha256"]),
                        explicit_local_ip=args.local_ip)
                except (ValueError, OSError, http.client.HTTPException) as error:
                    # Local verified output persists; never claim a remote success.
                    print(json.dumps({"local_output_retained":str(args.path), "delivery":"failed or ambiguous"}))
                    raise StudioError("delivery failed or ambiguous; do not retry automatically") from error
        print(json.dumps(result, sort_keys=True))
        return 0
    finally:
        project.close()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (ValueError, transport.TransportError, OSError, sqlite3.Error, subprocess.SubprocessError, json.JSONDecodeError, http.client.HTTPException) as e:
        print(json.dumps({"error": str(e)}), file=sys.stderr)
        sys.exit(1)
