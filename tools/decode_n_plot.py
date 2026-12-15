#!/usr/bin/env python3
"""Plot the measured integer dN curve; requires matplotlib."""
import argparse
import json
from pathlib import Path

import matplotlib
matplotlib.use("Agg")
import matplotlib.pyplot as plt


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("output", type=Path)
    args = parser.parse_args()
    data = json.loads((args.folder / "summary.json").read_text())
    names = ["4K, 128 frames", "Phone, 128 frames", "4K, 720 frames"]
    fig, axes = plt.subplots(2, 3, figsize=(12, 6), sharex=True, sharey="row")
    for column, ((asset, rows), name) in enumerate(zip(data["assets"].items(), names)):
        ns = list(range(1, 9))
        quality = [rows[f"d{n}"]["psnr_db"] for n in ns]
        gains = [100 * (1 - rows[f"d{n}"]["median_paired_cpu_ratio"]) for n in ns]
        lows = [100 * (1 - max(rows[f"d{n}"]["paired_cpu_ratios"])) for n in ns]
        highs = [100 * (1 - min(rows[f"d{n}"]["paired_cpu_ratios"])) for n in ns]
        axes[0, column].plot(ns, quality, "o-", color="#067584")
        axes[0, column].set_title(name)
        axes[0, column].annotate("dN=0: exact", xy=(0.03, .94), xycoords="axes fraction", fontsize=9)
        axes[1, column].plot([0, *ns], [0, *gains], "o-", color="#9d5405")
        axes[1, column].fill_between(ns, lows, highs, color="#9d5405", alpha=.15, label="range across five rounds")
        axes[1, column].axhline(0, color="#777777", linewidth=.7)
        for row in range(2):
            ax = axes[row, column]
            ax.set_xticks(range(9))
            ax.grid(alpha=.2)
            ax.spines[["top", "right"]].set_visible(False)
        axes[1, column].set_xlabel("Decoder work scalar dN")
    axes[0, 0].set_ylabel("RGB PSNR (dB; higher is better)")
    axes[1, 0].set_ylabel("Decode CPU time saved (%)")
    axes[1, 1].legend(loc="upper left", fontsize=8)
    fig.suptitle("Decoder N: integer work/quality curve", fontsize=15)
    fig.text(.5, .015, "Selected warm bricks; five rotated repetitions. CPU excludes truth/scoring. The two 4K clips overlap; there are two source types.", ha="center", fontsize=9)
    fig.tight_layout(rect=(0, .045, 1, .95))
    fig.savefig(args.output)


if __name__ == "__main__":
    main()
