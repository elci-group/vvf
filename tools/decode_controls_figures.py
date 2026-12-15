#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Create labelled comparison sheets from actual same-time decoded crops."""
import argparse
import json
from pathlib import Path
from PIL import Image, ImageDraw, ImageFont


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    args = parser.parse_args()
    results = json.loads((args.folder / "summary.json").read_text())
    try:
        title_font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 23)
        font = ImageFont.truetype("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", 15)
    except OSError:
        title_font = font = ImageFont.load_default()
    policies = [("exact", "Exact reference"), ("rgb565", "RGB565"), ("yuv420", "4:2:0 cache"),
                ("down2", "Half width / height"), ("down4", "Quarter width / height"),
                ("down8", "Eighth width / height"), ("rgb332", "RGB332"), ("gray8", "Greyscale"),
                ("stripes2", "Sample tile columns / 2"), ("stripes4", "Sample tile columns / 4")]
    for case, rows in results["cases"].items():
        image = Image.new("RGB", (1248, 1210), "#f5f7f1")
        draw = ImageDraw.Draw(image)
        tick = rows["source/exact"]["tick"]
        draw.text((24, 18), f"Same requested frame #{tick} | {case}", fill="#163b30", font=title_font)
        draw.text((24, 57), "Actual 512px crops shown at 256px. No frame holding. ROI results are separate (changed field of view).", fill="#53645a", font=font)
        for i, (policy, title) in enumerate(policies):
            x, y = 24 + (i % 4) * 306, 103 + (i // 4) * 365
            draw.rectangle((x, y, x + 288, y + 344), fill="white", outline="#d9e2d7")
            draw.text((x + 12, y + 10), title, fill="#163b30", font=font)
            crop = Image.open(args.folder / case / f"{policy}-crop.png").convert("RGB")
            crop = crop.resize((256, 256), Image.Resampling.NEAREST)
            image.paste(crop, (x + 16, y + 39))
            kind = "source" if policy in ["exact", "stripes2", "stripes4"] else "output"
            row = rows[f"{kind}/{policy}"]
            psnr = "exact" if row["psnr_db"] is None else f"{row['psnr_db']:.1f} dB"
            draw.text((x + 12, y + 303), f"Whole-frame RGB PSNR: {psnr}", fill="#53645a", font=font)
            detail = (f"CPU saved: {100 * (1-row['median_cpu_fraction']):.1f}%" if kind == "source"
                      else f"Cache size: {100 * row['cache_fraction']:.1f}% of RGB24")
            draw.text((x + 12, y + 325), detail, fill="#53645a", font=font)
        draw.text((24, 1180), "PSNR scores full frames, not these crops. Source sampling and cache conversion have different cost boundaries.", fill="#53645a", font=font)
        image.save(args.folder / f"comparison-{case}.png")


if __name__ == "__main__":
    main()
