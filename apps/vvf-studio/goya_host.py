#!/usr/bin/env python3
"""VVF Studio editing host connected to Goya's native Wayland scene runner."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import uuid

from studio import Codec, Project, StudioError, require
from studio_media import ingest, ALLOWED
from studio import Video, MAX_ASSET, HEADER
from studio_range import RangeError

EVENT = re.compile(r"goya-scene: button '([a-z_]+)' activated\n?")
ACTIONS = (
    ("asset_previous", "Asset -"), ("asset_next", "Asset +"), ("append", "Append"),
    ("clip_previous", "Clip -"), ("clip_next", "Clip +"),
    ("previous", "Frame -"), ("next", "Frame +"), ("split", "Split"),
    ("trim_begin", "Set in"), ("trim_end", "Set out"),
    ("delete", "Delete"), ("undo", "Undo"), ("redo", "Redo"),
    ("render", "Render"), ("track_next", "Track +"),
    ("layer_next", "Select layer"), ("place_layer", "Place layer"),
    ("move_layer", "Move layer"), ("split_layer", "Split layer"),
    ("delete_layer", "Delete layer"),
)

def text(s):
    # GY-LANG literals only: no arbitrary escapes or executable content.
    return json.dumps(re.sub(r'[^A-Za-z0-9 .:/,!?+_()-]', '?', str(s))[:75])

class EditingHost:
    def __init__(self, project, codec=None, target=None):
        self.project, self.codec, self.target = project, codec, target
        self.asset_idx = self.clip = self.tick = self.layer = 0
        self.track = 1
        self.notice = "Native Goya connected"

    def clips(self):
        return self.project.state()["graph"]["clips"]

    def visible(self):
        assets = self.project.list_assets()
        clips = self.clips()
        if assets:
            self.asset_idx = min(self.asset_idx, len(assets) - 1)
        self.clip = min(self.clip, max(0, len(clips) - 1))
        graph = self.project.state()["graph"]
        _, count = self.project.validate(graph)
        self.layer = min(self.layer,max(0,len(graph.get("layers",[]))-1))
        self.tick = min(self.tick, max(0, count - 1))
        return assets, clips, count

    def dispatch(self, action):
        a, c, total = self.visible()
        mut = None
        layers = self.project.state()["graph"].get("layers",[])
        if action in ("asset_previous", "asset_next"):
            require(a, "No assets")
            self.asset_idx = (self.asset_idx + (1 if action.endswith("next") else -1)) % len(a)
        elif action in ("clip_previous", "clip_next"):
            require(c, "No clips")
            self.clip = (self.clip + (1 if action.endswith("next") else -1)) % len(c)
            self.tick = sum(x["out"] - x["in"] for x in c[:self.clip])
        elif action in ("previous", "next"):
            require(total, "Timeline empty")
            self.tick = min(total - 1, max(0, self.tick + (1 if action == "next" else -1)))
            p = self.tick
            for i, row in enumerate(c):
                n = row["out"] - row["in"]
                if p < n:
                    self.clip = i
                    break
                p -= n
        elif action == "append":
            require(a, "No assets")
            asset = a[self.asset_idx]
            mut = {"op": "append", "asset": asset["id"], "in": 0, "out": asset["video"]["count"]}
        elif action == "track_next":
            self.track = self.track % 31 + 1
        elif action == "layer_next":
            require(layers, "No positioned clips")
            self.layer = (self.layer + 1) % len(layers)
            self.tick = layers[self.layer]["at"]
        elif action == "place_layer":
            require(a, "No assets")
            asset = a[self.asset_idx]
            mut = {"op":"place","track":self.track,"at":self.tick,
                   "asset":asset["id"],"in":0,"out":asset["video"]["count"]}
        elif action in ("move_layer", "split_layer", "delete_layer"):
            require(layers, "No positioned clips")
            layer = layers[self.layer]
            mut = {"op":action.replace("_","-"),"layer":self.layer}
            if action == "move_layer":
                mut.update(at=self.tick,track=self.track)
            elif action == "split_layer":
                mut.update(at=layer["in"]+self.tick-layer["at"])
        elif action in ("undo", "redo"):
            mut = {"op": action}
        elif action in ("split", "trim_begin", "trim_end", "delete"):
            require(c, "No clips")
            clip = c[self.clip]
            at = clip["in"] + self.tick - sum(r["out"] - r["in"] for r in c[:self.clip])
            require(clip["in"] <= at < clip["out"], "Seek inside selected clip")
            mut = {"op": "delete", "clip": self.clip}
            if action == "split":
                mut.update(op="split", at=at)
            elif action == "trim_begin":
                mut.update(op="trim", **{"in": at, "out": clip["out"]})
            elif action == "trim_end":
                mut.update(op="trim", **{"in": clip["in"], "out": at + 1})
        elif action == "render":
            require(self.target is not None and self.codec is not None, "Configure VVF CLI and output on launch")
            self.codec.export(self.project, self.target)
        else:
            raise StudioError("Unsupported native action")
        if mut:
            self.project.command(mut, self.project.state()["revision"], uuid.uuid4().hex)
        self.notice = f"{action.replace('_', ' ')} OK"

    def accept(self, line):
        event = EVENT.fullmatch(line)
        if event is None or event[1] not in dict(ACTIONS):
            return False
        try:
            self.dispatch(event[1])
        except (StudioError, RangeError, OSError, subprocess.SubprocessError) as error:
            self.notice = f"Edit rejected: {error}"
        return True

    def scene(self):
        assets, clips, count = self.visible()
        r = self.project.state()["revision"]
        asset_label = assets[self.asset_idx]["label"] if assets else "Use --input to import a source"
        if clips:
            c = clips[self.clip]
            clip_label = f"Clip {self.clip + 1}/{len(clips)}: source {c['in']} to {c['out']} (exclusive)"
        else:
            clip_label = "Timeline empty"
        controls = []
        for i, (name, label) in enumerate(ACTIONS):
            x, y = 7 + i % 5 * 78, 59 + i // 5 * 17
            controls.append(f'@button {name} {{ position: ({x}, {y}, 0); extent: (74, 16, 0); text: {text(label)}; text-size: 2; fill: #224b55 }}')
        layers = self.project.state()["graph"].get("layers", [])
        lines = [f"VVF Studio  Rev {r}  Frame {self.tick}/{max(0,count-1)}", f"Asset: {asset_label}",
                 f"Track {self.track}  Layers {self.layer+1 if layers else 0}/{len(layers)}  {clip_label}", self.notice]
        nodes = []
        for id_, y, line in zip(("title", "asset_status", "timeline_state", "status"), (4, 22, 40, 128), lines):
            nodes.append(f'@cell {id_} {{ position: (8, {y}, 0); extent: (384, 16, 0); text: {text(line)}; text-size: 2.5; fill: #dcecf2 }}')
        return '\n'.join(["@ontology vvf_studio_native {", "@cell window { extent: (400, 150, 0); fill: #10202b",
                           *nodes, *controls, "} }", ""])

def publish(path, scene):
    stage = path.with_suffix(".new")
    stage.write_text(scene, encoding="utf-8")
    os.replace(stage, path)

def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("project", type=Path)
    parser.add_argument("--create", action="store_true")
    parser.add_argument("--input", type=Path, action="append", default=[], help="RGBV, VVF, or a supported conventional video")
    parser.add_argument("--media-fps", default="24", help="Explicit CFR for conventional sources")
    parser.add_argument("--discard-audio", action="store_true", help="Allow video-only import of media with audio")
    parser.add_argument("--codec", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--goya-scene", type=Path, required=True, help="Path to Goya's native scene binary")
    parser.add_argument("--frames", type=int, default=2**31 - 1)
    args = parser.parse_args(argv)
    if not 1 <= args.frames < 2**32:
        parser.error("--frames outside native runner range")
    project = Project(args.project, create=args.create, vvf=args.codec)
    try:
        codec = Codec(args.codec) if args.codec else None
        for src in args.input:
            if src.suffix.lower() == ".vvf":
                require(codec is not None, "VVF input requires --codec")
                codec.import_vvf(project, src)
            elif src.suffix.lower() in ALLOWED:
                ingest(project, src, args.media_fps, args.discard_audio, Video, require, MAX_ASSET, HEADER.size)
            else:
                project.import_rgbv(src)
        host = EditingHost(project, codec, args.output)
        with tempfile.TemporaryDirectory(prefix="goya-vvf-studio-") as tmp:
            path = Path(tmp) / "studio.gscene"
            publish(path, host.scene())
            with subprocess.Popen(
                [str(args.goya_scene.resolve()), "--file", str(path), "--live", "--watch", "--frames", str(args.frames)],
                stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", bufsize=1,
            ) as runner:
                presented = False
                try:
                    for line in runner.stdout:
                        print(line, end="", flush=True)
                        if host.accept(line):
                            publish(path, host.scene())
                        if re.search(r"goya-scene live: [1-9][0-9]* frames,", line):
                            presented = True
                        if "live unavailable:" in line:  # The reference runner reports this but exits 0.
                            raise StudioError("Native Wayland display unavailable")
                finally:
                    if runner.poll() is None and not presented:
                        runner.terminate()
                if runner.wait() != 0 or not presented:
                    raise StudioError("Native Goya runner exited without a complete live presentation")
    finally:
        project.close()
    return 0

if __name__ == "__main__":
    try:
        sys.exit(main())
    except KeyboardInterrupt:
        sys.exit(130)
    except (StudioError, RangeError, OSError, subprocess.SubprocessError) as error:
        print(f"vvf-studio native: {error}", file=sys.stderr)
        sys.exit(1)
