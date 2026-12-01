#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Reproducible lossless feature ablations; no external codec or network required."""
import argparse
import hashlib
import json
import platform
import struct
import subprocess
from pathlib import Path

CONFIGS = {
    "A_independent": ["--no-shared-functions", "--no-motion", "--no-subspacing"],
    "B_dictionary": ["--no-motion", "--no-subspacing"],
    "C_motion_dictionary": ["--no-subspacing"],
    "motion_only": ["--no-shared-functions", "--no-subspacing"],
    "D_subspacing": [],
    "E_modulation_flat": ["--max-break-diff-depth", "1"],
    "F_modulation_grouped": ["--max-break-diff-depth", "2"],
    "G_curve_fit_flat": ["--max-break-diff-depth", "1"],
    "H_curve_fit_grouped": ["--max-break-diff-depth", "2"],
    "I_gain_curves": [],
    "J_rows_only": ["--no-regions"],
}


def metrics(text):
    result = {}
    for token in text.split():
        if "=" not in token:
            continue
        key, value = token.split("=", 1)
        try:
            result[key] = int(value)
        except ValueError:
            result[key] = value
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--vvf", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--repetitions", type=int, default=3)
    args = parser.parse_args()
    if not 1 <= args.repetitions <= 20:
        parser.error("repetitions must be 1..20")
    binary = args.vvf.resolve()
    args.output.mkdir(parents=True, exist_ok=False)
    report = {
        "classification": "Benchmarked synthetic lossless feature ablation; not production qualification",
        "platform": platform.platform(),
        "vvf_sha256": hashlib.sha256(binary.read_bytes()).hexdigest(),
        "version": subprocess.check_output([str(binary), "--version"], text=True).strip(),
        "repetitions": args.repetitions,
        "timing_scope": "CLI benchmark compiler, container encode, parse+sequence and last-tick seek measured internally with Instant; no process startup included",
        "configs": CONFIGS,
        "results": [],
    }
    # Preserve the historical feature definitions as new experiments are added.
    for name in list(CONFIGS)[:6]:
        CONFIGS[name].extend(["--max-break-diff-depth", "0"])
    for name in list(CONFIGS)[:8]:
        CONFIGS[name].append("--no-curve-fitting")
    for name in list(CONFIGS)[:10]:
        CONFIGS[name].append("--no-gain-curves")
    destination = args.output / "report.json"
    for name in ["static", "gradient", "flash", "cut", "noise", "repeat", "moving", "overlap", "illumination", "exceptions", "correlated", "exposure", "colour-gain", "columns", "baseshift"]:
        source = args.output / (name + ".rgbv")
        subprocess.run([str(binary), "generate", name, "-o", str(source)], check=True, capture_output=True)
        original = source.read_bytes()
        width, height, num, den, frames = struct.unpack("<5I", original[4:24])
        result = {"name": name, "width": width, "height": height, "frame_count": frames, "timebase": [num, den], "source_rgb_bytes": len(original)-24, "source_sha256": hashlib.sha256(original).hexdigest(), "configurations": {}}
        for config, flags in CONFIGS.items():
            encoded = args.output / (name + "." + config + ".vvf")
            decoded = args.output / (name + "." + config + ".rgbv")
            command = [str(binary), "encode", str(source), "-o", str(encoded), *flags]
            enc_text = subprocess.check_output(command, text=True)
            subprocess.run([str(binary), "decode", str(encoded), "-o", str(decoded)], check=True, capture_output=True)
            if decoded.read_bytes() != original:
                raise RuntimeError(f"lossless mismatch: {name}/{config}")
            data = encoded.read_bytes()
            query = [str(binary), "benchmark", str(source), *flags]
            runs = [metrics(subprocess.check_output(query, text=True)) for _ in range(args.repetitions)]
            result["configurations"][config] = {"bytes": len(data), "sha256": hashlib.sha256(data).hexdigest(), "wire_version": int.from_bytes(data[4:6], "little"), "command": command, "metrics": metrics(enc_text), "timing_runs": runs, "max_error": 0}
            # Repeat encoding itself, not just the measurement command, to catch nondeterminism.
            repeated = args.output / (name + "." + config + ".repeat.vvf")
            subprocess.run([str(binary), "encode", str(source), "-o", str(repeated), *flags], check=True, capture_output=True)
            if repeated.read_bytes() != data:
                raise RuntimeError(f"non-deterministic bytes: {name}/{config}")
        a, b, c = (result["configurations"][k]["bytes"] for k in list(CONFIGS)[:3])
        result["dictionary_delta_bytes"] = b-a
        result["motion_delta_bytes"] = c-b
        result["total_delta_bytes"] = c-a
        d = result["configurations"]["D_subspacing"]["bytes"]
        result["subspacing_delta_bytes"] = d-c
        flat = result["configurations"]["E_modulation_flat"]["bytes"]
        grouped = result["configurations"]["F_modulation_grouped"]["bytes"]
        result["modulation_flat_delta_bytes"] = flat-d
        result["modulation_grouped_delta_bytes"] = grouped-flat
        fit_flat = result["configurations"]["G_curve_fit_flat"]["bytes"]
        fit_grouped = result["configurations"]["H_curve_fit_grouped"]["bytes"]
        result["curve_fit_flat_delta_bytes"] = fit_flat-flat
        result["curve_fit_grouped_delta_bytes"] = fit_grouped-grouped
        gain = result["configurations"]["I_gain_curves"]["bytes"]
        result["gain_delta_bytes"] = gain-fit_grouped
        j = result["configurations"]["J_rows_only"]["bytes"]
        result["region_delta_bytes"] = d-j
        report["results"].append(result)
        destination.write_text(json.dumps(report, indent=2) + "\n")
        print(f"{name}: A={a} B={b} C={c} D={d} flat={flat} grouped={grouped} fit_flat={fit_flat} fit_grouped={fit_grouped} gain={gain} J={j} dictionary={b-a:+d} motion={c-b:+d} subspacing={d-c:+d} regions={d-j:+d}", flush=True)
    print(destination)


if __name__ == "__main__":
    main()
