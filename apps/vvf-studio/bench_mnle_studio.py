"""Compare both verified Studio export paths with a real local RGBV source."""
import argparse
import json
from pathlib import Path
import tempfile
from time import monotonic

from studio import Codec, Project, inspect_file
from studio_mnle import export_aligned


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--vvf", required=True)
    p.add_argument("source", type=Path)
    p.add_argument("aligned_output", type=Path)
    opts = p.parse_args()
    codec = Codec(opts.vvf)
    video = inspect_file(opts.source)
    if video.count < 24:
        p.error("requires 24 or more source frames")
    with tempfile.TemporaryDirectory(prefix="mnle-bench-") as temp:
        root = Path(temp)
        encoded = root / "source.vvf"
        codec.run("encode", opts.source, "-o", encoded, "--tiled", "--no-spill",
                  "--tile-edge", 64, "--window-frames", 8, "--max-error", 0, "--workers", 2)
        project = Project(root / "studio", create=True, vvf=opts.vvf)
        try:
            identity = codec.import_vvf(project, encoded)
            for revision,(lo,hi) in enumerate(((16,24),(0,8))):
                project.command({"op":"append","asset":identity,"in":lo,"out":hi}, revision, str(revision))
            a = monotonic()
            aligned = export_aligned(codec,project,opts.aligned_output)
            a = monotonic()-a
            b = monotonic()
            conventional = codec.export(project,root/"baseline.vvf")
            b = monotonic()-b
            if aligned["samples_sha256"] != conventional["samples_sha256"]:
                raise ValueError("independent Studio exports differ")
            print(json.dumps({"width":video.width,"height":video.height,
                              "aligned":aligned,"aligned_total_seconds":a,
                              "conventional_bytes":conventional["bytes"],
                              "conventional_total_seconds":b}, indent=2))
        finally:
            project.close()


if __name__ == "__main__":
    main()
