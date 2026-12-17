"""Repeatable same-cut compactness comparison on a local video-only RGBV clip."""
import argparse
import hashlib
import json
from pathlib import Path
import tempfile
from time import monotonic

from studio import Codec, Project, Video, inspect_file
from studio_hybrid import export_hybrid


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf", required=True)
    p.add_argument("source",type=Path)
    p.add_argument("output_dir",type=Path)
    a = p.parse_args()
    a.output_dir.mkdir(exist_ok=True)
    video = inspect_file(a.source)
    if video.count < 40:
        p.error("requires 40 or more source frames")
    codec = Codec(a.vvf)
    with tempfile.TemporaryDirectory(prefix="hybrid-bench-") as root:
        root = Path(root)
        source = root/"source.vvf"
        codec.run("encode",a.source,"-o",source,"--tiled","--no-spill","--tile-edge",64,
                  "--window-frames",8,"--max-error",0,"--workers",2)
        rows = []
        for slug, edits, mode in (
            ("gap-cut-compare", ((0,11),(19,40)), None),
            ("gap-cut-ceiling", ((0,11),(19,40)), "measured"),
            ("phase-shift-compare", ((1,17),), None),
        ):
            project = Project(root/slug,create=True,vvf=a.vvf)
            try:
                identity = codec.import_vvf(project,source)
                for rev,(lo,hi) in enumerate(edits):
                    project.command({"op":"append","asset":identity,"in":lo,"out":hi},rev,str(rev))
                tick = monotonic()
                info = export_hybrid(codec,project,a.output_dir/f"{slug}.vvf",max_bytes=rows[0]["conventional_bytes"] if mode=="measured" else mode)
                info["elapsed_seconds"] = monotonic()-tick
                count = sum(hi-lo for lo,hi in edits)
                n = video.frame_bytes
                h = hashlib.sha256(Video(*video.format(),count).header())
                with a.source.open("rb") as f:
                    for lo,hi in edits:
                        f.seek(24+lo*n)
                        for _ in range(lo,hi):
                            b = f.read(n)
                            assert len(b)==n
                            h.update(b)
                if h.hexdigest()!=info["samples_sha256"]:
                    raise ValueError("edited output disagrees with the original raster oracle")
                info.update(case=slug,edits=edits,source_reference_checked=True)
                rows.append(info)
            finally:
                project.close()
    print(json.dumps(rows,indent=2))


if __name__=="__main__":
    main()
