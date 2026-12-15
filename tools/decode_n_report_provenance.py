#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Verify and label canonical frame origins in the dN visual report.

Frame maps use the codec's own key-index reader and retention rule. Every
uniform-frame claim is independently checked against an exact canonical decode.
"""
import argparse
import csv
import hashlib
import io
import json
import os
from pathlib import Path
import subprocess

from PIL import Image


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--report", type=Path, default=Path("reports/decode-n"))
    parser.add_argument("--vvf", default="target/release/vvf")
    parser.add_argument("--probe", default="target/release/examples/decode_n_frame_map")
    args = parser.parse_args()
    root = args.report
    data = json.loads((root / "evidence/report-data.json").read_text())
    assets = {"4k-short": "target/nx/4k-np.vvf", "phone": "target/nx/iphone-np.vvf", "4k-long": "target/nx/4k30-np.vvf"}
    env = {k: v for k, v in os.environ.items() if not k.startswith("VVF_")}
    env["VVF_PROGRESSIVE"] = "1"
    audit = []
    for dataset in data["datasets"]:
        slug = dataset["id"]
        asset = assets[slug]
        with Path(asset).open("rb") as stream:
            if hashlib.file_digest(stream, "sha256").hexdigest() != dataset["source_sha256"]:
                raise ValueError(f"canonical asset digest changed: {asset}")
        canonical = {}
        maps = {}
        for mode in ["worst", "fixed"]:
            for n, case in dataset[mode].items():
                tick = case["tick"]
                key = (int(n), tick)
                if key not in maps:
                    raw = subprocess.check_output([args.probe, asset, str(tick), n], text=True)
                    maps[key] = [dict((k, int(v)) for k, v in row.items()) for row in csv.DictReader(io.StringIO(raw), delimiter="\t")]
                mapping = maps[key]
                origins = sorted({row["canonical_frame"] for row in mapping})
                selected = next(row for row in mapping if row["tile"] == case["tile"])
                origin = selected["canonical_frame"]
                if origin not in canonical:
                    raw = subprocess.run([args.vvf, "decode", asset, "-o", "-", "--start", str(origin), "--end", str(origin + 1), "--workers", "8", "--max-output-bytes", "536870912"], env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE, check=True).stdout
                    if len(raw) != 24 + dataset["width"] * dataset["height"] * 3:
                        raise ValueError("canonical frame extent")
                    canonical[origin] = Image.frombytes("RGB", (dataset["width"], dataset["height"]), raw[24:])
                    print(f"{slug}: exact canonical frame {origin}", flush=True)
                candidate = Image.open(root / case["candidate"]).convert("RGB")
                reference = Image.open(root / case["reference"]).convert("RGB")
                rect = case["rect"]
                box = (rect["x"], rect["y"], rect["x"] + rect["width"], rect["y"] + rect["height"])
                expected_tile = canonical[origin].crop(box).tobytes()
                actual_tile = candidate.crop(box).tobytes()
                if actual_tile != expected_tile:
                    raise ValueError(f"canonical tile mismatch: {slug} {mode} N={n}")
                rgb = candidate.tobytes()
                uniform = len(origins) == 1
                if uniform and rgb != canonical[origin].tobytes():
                    raise ValueError(f"canonical whole-frame mismatch: {slug} {mode} N={n}")
                case["provenance"] = dict(
                    output_frame=tick, canonical_frame=origins[0] if uniform else None,
                    canonical_frames=origins, tile_canonical_frame=origin,
                    lag_frames=tick - origins[0] if uniform else None,
                    tile_lag_frames=tick - origin,
                    tile_lag_ms=(tick - origin) * dataset["num"] / dataset["den"] * 1000,
                    tile_canonical_pixels_verified=True,
                    whole_frame_canonical_pixels_verified=uniform,
                    same_pixels_as_requested_frame=case["frame_metrics"]["sse"] == 0,
                    canonical_rgb_sha256=hashlib.sha256(canonical[origin].tobytes()).hexdigest() if uniform else None,
                    output_rgb_sha256=hashlib.sha256(rgb).hexdigest(),
                    requested_rgb_sha256=hashlib.sha256(reference.tobytes()).hexdigest(),
                )
                audit.append(dict(dataset=slug, mode=mode, n=int(n), **case["provenance"]))
        # Gallery objects are serialized separately from the interactive cases.
        dataset["gallery"] = [dataset["worst"][str(n)] for n in range(1, 8)]
    data["provenance_decoder_sha256"] = hashlib.sha256(Path(args.vvf).read_bytes()).hexdigest()
    data["provenance_probe_sha256"] = hashlib.sha256(Path(args.probe).read_bytes()).hexdigest()
    data["frame_identity_note"] = "Output frame numbers identify requested presentation slots. Held output can be pixel-identical to an earlier canonical source frame. This policy introduces temporal staleness, not same-timestamp spatial approximation."
    (root / "evidence/report-data.json").write_text(json.dumps(data, indent=2, allow_nan=False) + "\n")
    (root / "evidence/frame-provenance.json").write_text(json.dumps(audit, indent=2, allow_nan=False) + "\n")
    (root / "data.js").write_text("window.REPORT_DATA = " + json.dumps(data, separators=(",", ":"), allow_nan=False) + ";\n")
    print(f"Verified canonical origins for {len(audit)} comparisons", flush=True)


if __name__ == "__main__":
    main()
