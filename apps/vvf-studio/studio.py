#!/usr/bin/env python3
"""P0 reference edit host. Video-only RGBV; real VVF operations require the CLI."""
from __future__ import annotations
import argparse
import contextlib
import http.client
import hashlib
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

    def validate(self):
        require(all(type(x) is int and 0 < x <= MAX_U32 for x in
                    (self.width, self.height, self.num, self.den, self.count)), "invalid RGBV header")
        require(self.frame_bytes <= MAX_FRAME, "frame exceeds reference host cap")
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
    def __init__(self, root, create=False):
        self.root = Path(root).resolve()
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
        return Video(*row).validate()

    def asset_path(self, identity):
        self.asset(identity)
        p = self.assets / (identity + ".rgbv")
        require(p.is_file() and not p.is_symlink(), "asset missing or unsafe")
        return p

    def import_rgbv(self, path, label=None):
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
            identity = digest(temp)
            target = self.assets / (identity + ".rgbv")
            with self.tx():
                try:
                    publish(temp, target)
                except FileExistsError:
                    require(not target.is_symlink() and digest(target) == identity,
                            "existing asset identity mismatch")
                self.db.execute("INSERT OR IGNORE INTO assets VALUES(?,?,?,?,?,?,?)",
                                (identity, (label or path.name)[:256], *video.format(), video.count))
            return identity
        finally:
            temp.unlink(missing_ok=True)

    def validate(self, graph):
        require(isinstance(graph, dict) and set(graph) == {"clips"}, "invalid graph")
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
        if fmt:
            Video(*fmt, count).validate()
        return fmt, count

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

    def checked_path(self, identity):
        path = self.asset_path(identity)
        require(digest(path) == identity, "immutable asset hash mismatch")
        require(inspect_file(path) == self.asset(identity), "asset metadata mismatch")
        return path

    def render_rgbv(self, target, snapshot=None):
        snapshot = self.state() if snapshot is None else snapshot
        graph = snapshot["graph"]
        fmt, count = self.validate(graph)
        require(fmt is not None, "empty timeline")
        video = Video(*fmt, count).validate()
        paths = {identity: self.checked_path(identity) for identity in {c["asset"] for c in graph["clips"]}}
        target = Path(target).absolute()
        require(not target.exists(), "target already exists")
        with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-render-") as work:
            temp = Path(work) / "master.rgbv"
            with temp.open("xb") as out:
                out.write(video.header())
                for c in graph["clips"]:
                    with paths[c["asset"]].open("rb") as src:
                        src.seek(HEADER.size + c["in"] * video.frame_bytes)
                        remaining = (c["out"] - c["in"]) * video.frame_bytes
                        while remaining:
                            block = src.read(min(CHUNK, remaining))
                            require(block, "unexpected end of source")
                            out.write(block)
                            remaining -= len(block)
                flush_file(out)
            # Detect source mutation during evaluation before publication.
            for identity, path in paths.items():
                require(digest(path) == identity, "source changed during render")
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
        for c in snap["graph"]["clips"]:
            n = c["out"] - c["in"]
            if tick < n:
                path = self.checked_path(c["asset"])
                video = self.asset(c["asset"])
                with path.open("rb") as f:
                    f.seek(HEADER.size + (c["in"] + tick) * video.frame_bytes)
                    data = f.read(video.frame_bytes)
                require(len(data) == video.frame_bytes and digest(path) == c["asset"], "incomplete or changed frame")
                return video, data
            tick -= n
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
        with tempfile.TemporaryDirectory(dir=project.root, prefix=".native-import-") as work:
            rgb = Path(work) / "decoded.rgbv"
            self.run("verify", path, "--conformance")
            self.run("decode", path, "-o", rgb, "--decode-n", 0)
            return project.import_rgbv(rgb, Path(path).name)

    def export(self, project, target):
        target = Path(target).absolute()
        require(not target.exists(), "target already exists")
        with tempfile.TemporaryDirectory(dir=target.parent, prefix=".studio-export-") as work:
            master = Path(work) / "master.rgbv"
            result = project.render_rgbv(master)
            encoded = Path(work) / "master.vvf"
            decoded = Path(work) / "check.rgbv"
            self.run("encode", master, "-o", encoded, "--tiled", "--memory-profile", "consumer")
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
    render.add_argument("--vvf", help="trusted VVF CLI for native export")
    render.add_argument("--endpoint")
    render.add_argument("--authorize-delivery", action="store_true")
    render.add_argument("--local-ip", help="explicitly permit only this non-public resolved address")
    preview = sub.add_parser("frame")
    preview.add_argument("tick", type=int)
    preview.add_argument("path", type=Path)
    args = p.parse_args(argv)
    project = Project(args.project, create=args.action == "init")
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
    except (StudioError, transport.TransportError, OSError, sqlite3.Error, subprocess.SubprocessError, json.JSONDecodeError, http.client.HTTPException) as e:
        print(json.dumps({"error": str(e)}), file=sys.stderr)
        sys.exit(1)
