#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Export actual decoder frames for the local dN visual report.

Requires Pillow and NumPy. Screenshots are lossless PNG exports, not generated
or reconstructed illustrations. Selection uses the existing frame diagnostics.
"""
import argparse
import csv
import hashlib
import json
import math
import os
from pathlib import Path
import shutil
import struct
import subprocess
import sys
import time

import numpy as np
from PIL import Image


def digest(path):
    with Path(path).open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def score(reference, candidate):
    delta = candidate.astype(np.int16) - reference.astype(np.int16)
    squared = delta.astype(np.int32) ** 2
    sse = int(squared.sum(dtype=np.uint64))
    samples = int(reference.size)
    return dict(sse=sse, samples=samples, mse=sse / samples,
                psnr_db=10 * math.log10(255 ** 2 * samples / sse) if sse else None,
                max_error=int(np.abs(delta).max()))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", type=Path, default=Path("target/release/vvf"))
    parser.add_argument("--measurements", type=Path, default=Path("docs/evidence/decode-n/integer-1-7-v1"))
    parser.add_argument("--output", type=Path, default=Path("reports/decode-n"))
    args = parser.parse_args()
    origin_probe = Path("target/release/examples/decode_n_frame_map")
    if not origin_probe.is_file():
        parser.error("build canonical provenance first: cargo build --release --locked --offline -p vvf-container --example decode_n_frame_map")
    assets_dir = args.output / "assets"
    evidence_dir = args.output / "evidence"
    assets_dir.mkdir(parents=True, exist_ok=True)
    evidence_dir.mkdir(parents=True, exist_ok=True)
    manifest = json.loads((args.measurements / "manifest.json").read_text())
    summary = json.loads((args.measurements / "summary.json").read_text())
    data = {"generated_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "policy": "suffix-hold-v1", "levels": list(range(9)),
            "selection": "Highest RGB mean squared error among the measured tile-frames, separately per clip and dN; ties prefer the earliest frame, then lowest brick index.",
            "scope": "25 sampled bricks across three clips, two source types; the two 4K clips overlap. This is not an exhaustive worst-frame scan of the videos.",
            "decoder_sha256": digest(args.vvf), "datasets": []}
    frozen = Path("target/decode-n-report/vvf")
    frozen.parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(args.vvf, frozen)
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    env["VVF_PROGRESSIVE"] = "1"
    names = [("4k-short", "4K · short clip", "128 frames · 5.33 seconds"),
             ("phone", "Phone footage", "128 frames · portrait"),
             ("4k-long", "4K · 30 seconds", "720 frames · longer clip")]
    verification = []
    for index, run in enumerate(manifest["runs"]):
        asset = Path(run["asset"])
        if digest(asset) != run["sha256"]:
            raise ValueError(f"source hash changed: {asset}")
        with (args.measurements / f"asset{index}.frames.tsv").open() as stream:
            rows = [{k: int(v) if k != "kind" else v for k, v in row.items()}
                    for row in csv.DictReader(stream, delimiter="\t")]
        header = asset.open("rb").read(40)
        if header[:4] != b"VVF0" or struct.unpack_from("<H", header, 4)[0] != 12:
            raise ValueError("expected tiled asset")
        width, height, num, den, total, tw, th, window = struct.unpack_from("<8I", header, 8)
        tiles_across = (width + tw - 1) // tw
        tile_count = tiles_across * ((height + th - 1) // th)
        slug, title, subtitle = names[index]
        dataset = dict(id=slug, title=title, subtitle=subtitle,
                       width=width, height=height, num=num, den=den, frames=total,
                       source_sha256=run["sha256"], sampled_bricks=len({r["brick"] for r in rows}),
                       curves=summary["assets"][str(asset)], worst={}, fixed={}, gallery=[])
        worst = {}
        for n in range(1, 9):
            worst[n] = max((r for r in rows if r["kind"] == "d" and r["n"] == n),
                           key=lambda r: (r["sse"] / r["samples"], -r["global_tick"], -r["brick"]))
        fixed = worst[7]
        jobs = {(0, r["global_tick"]) for r in worst.values()}
        for n in range(1, 9):
            jobs.update([(n, worst[n]["global_tick"]), (n, fixed["global_tick"])])
        exported = {}
        for n, tick in sorted(jobs):
            filename = f"{slug}-d{n}-f{tick}.png"
            destination = assets_dir / filename
            command = [str(frozen.resolve()), "decode", str(asset), "-o", "-",
                       "--decode-n", str(n), "--start", str(tick), "--end", str(tick + 1),
                       "--workers", "8", "--max-output-bytes", "536870912"]
            started = time.monotonic()
            decoded = subprocess.run(command, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True)
            if decoded.stdout[:4] != b"RGBV" or len(decoded.stdout) != 24 + width * height * 3:
                raise ValueError("wrong exported frame extent")
            if struct.unpack_from("<5I", decoded.stdout, 4) != (width, height, num, den, 1):
                raise ValueError("wrong exported frame geometry")
            image = Image.frombytes("RGB", (width, height), decoded.stdout[24:])
            image.save(destination, compress_level=6)
            raw_sha = hashlib.sha256(decoded.stdout[24:]).hexdigest()
            verification.append(dict(dataset=slug, n=n, tick=tick, png=f"assets/{filename}",
                                     rgb_sha256=raw_sha, png_sha256=digest(destination),
                                     argv=command[1:], stderr=decoded.stderr.decode(),
                                     export_s=round(time.monotonic() - started, 3)))
            exported[(n, tick)] = destination
            print(f"{slug}: d{n}, frame {tick}", flush=True)

        def case(n, selected, mode):
            tick, brick = selected["global_tick"], selected["brick"]
            tile = brick % tile_count
            x, y = (tile % tiles_across) * tw, (tile // tiles_across) * th
            w, h = min(tw, width - x), min(th, height - y)
            reference_path = exported[(0, tick)]
            candidate_path = exported[(n, tick)]
            reference = np.asarray(Image.open(reference_path).convert("RGB"))
            candidate = np.asarray(Image.open(candidate_path).convert("RGB"))
            reference_crop = reference[y:y + h, x:x + w]
            candidate_crop = candidate[y:y + h, x:x + w]
            tile_score = score(reference_crop, candidate_crop)
            # Independent range export must agree exactly with the measured
            # tile-frame; a mismatch aborts the report rather than relabeling it.
            expected = next(r for r in rows if r["kind"] == "d" and r["n"] == n
                            and r["brick"] == brick and r["global_tick"] == tick)
            if tile_score["sse"] != expected["sse"] or tile_score["max_error"] != expected["max_error"]:
                raise ValueError(f"screenshot disagrees with measured diagnostics: {slug} d{n} f{tick}")
            prefix = f"{slug}-{mode}-d{n}"
            crops = {}
            for label, array in [("exact", reference_crop), ("decoded", candidate_crop),
                                 ("difference", np.minimum(np.abs(candidate_crop.astype(np.int16) - reference_crop.astype(np.int16)) * 4, 255).astype(np.uint8))]:
                path = assets_dir / f"{prefix}-{label}.png"
                Image.fromarray(array).save(path, compress_level=6)
                crops[label] = f"assets/{path.name}"
            return dict(n=n, tick=tick, timestamp_s=tick * num / den, brick=brick,
                        tile=tile, rect=dict(x=x, y=y, width=w, height=h),
                        reference=f"assets/{reference_path.name}", candidate=f"assets/{candidate_path.name}",
                        crops=crops, tile_metrics=tile_score, frame_metrics=score(reference, candidate))

        for n in range(1, 9):
            dataset["worst"][str(n)] = case(n, worst[n], "worst")
            dataset["fixed"][str(n)] = case(n, fixed, "fixed")
        # dN0 has no unique worst frame. Show the same exact frame and region
        # as dN1 (worst mode), or as dN7 (fixed mode), with zero error.
        dataset["worst"]["0"] = case(0, worst[1], "worst")
        dataset["fixed"]["0"] = case(0, fixed, "fixed")
        dataset["fixed_anchor"] = dict(tick=fixed["global_tick"], brick=fixed["brick"])
        dataset["gallery"] = [dataset["worst"][str(n)] for n in range(1, 8)]
        data["datasets"].append(dataset)
        print(f"{slug}: measured screenshot equality verified", flush=True)
    (args.output / "data.js").write_text("window.REPORT_DATA = " + json.dumps(data, separators=(",", ":"), allow_nan=False) + ";\n")
    (evidence_dir / "report-data.json").write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
    (evidence_dir / "exports.json").write_text(json.dumps(verification, indent=2) + "\n")
    for name in ["summary.json", "analysis.json"]:
        shutil.copy2(args.measurements / name, evidence_dir / name)
    for index in range(3):
        shutil.copy2(args.measurements / f"asset{index}.frames.tsv", evidence_dir)
    shutil.copy2("docs/img/decode-n-integer-curve.svg", assets_dir / "integer-curve.svg")
    frozen.unlink()
    subprocess.run([sys.executable, str(Path(__file__).with_name("decode_n_report_provenance.py")),
                    "--report", str(args.output), "--vvf", str(args.vvf), "--probe", str(origin_probe)], check=True)


if __name__ == "__main__":
    main()
