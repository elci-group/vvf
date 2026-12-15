#!/usr/bin/env python3
# Copyright (c) 2026 VVF contributors
# SPDX-License-Identifier: MIT
"""Draw the documentation figures in docs/img/ from measured data.

Every number below is copied from the evidence file named beside it; rerun
after a re-measurement and commit the SVGs. The figures are plain SVG with
light and dark styles (prefers-color-scheme), so GitHub shows them in either
theme. `--frames` also rebuilds the still-frame strip with ffmpeg from
docs/evidence/dmst-p1/frames/.
"""
import argparse
import re
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "docs" / "img"

STYLE = """<style>
.s{fill:#ffffff}.t{fill:#191919;font:600 15px system-ui,-apple-system,Segoe UI,sans-serif}
.l{fill:#191919;font:13px system-ui,-apple-system,Segoe UI,sans-serif}
.m{fill:#666666;font:12px system-ui,-apple-system,Segoe UI,sans-serif}
.v{fill:#191919;font:600 12px system-ui,-apple-system,Segoe UI,sans-serif;font-variant-numeric:tabular-nums}
.g{stroke:#e7e7e7;stroke-width:1}.a{stroke:#c2c2c2;stroke-width:1}
.c1{fill:#257de0}.c1s{stroke:#257de0}.c2{fill:#f47230}.c2s{stroke:#f47230}.c0{fill:#c2c2c2}
.box{fill:#f9f9f9;stroke:#c2c2c2;stroke-width:1}.hl{fill:#cce3fd;stroke:#257de0;stroke-width:1}
.arr{stroke:#666666;stroke-width:1.5;fill:none}.ah{fill:#666666}
@media (prefers-color-scheme: dark){
.s{fill:#191919}.t,.l,.v{fill:#efefef}.m{fill:#9c9c9c}.g{stroke:#303030}.a{stroke:#474747}
.c1{fill:#338ced}.c1s{stroke:#338ced}.c2{fill:#e76624}.c2s{stroke:#e76624}.c0{fill:#474747}
.box{fill:#0b0b0b;stroke:#474747}.hl{fill:#0f4a96;stroke:#338ced}.arr{stroke:#9c9c9c}.ah{fill:#9c9c9c}}
</style>"""


def svg(w, h, title, body):
    return (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" '
            f'role="img" aria-label="{title}"><title>{title}</title>{STYLE}'
            f'<rect class="s" width="{w}" height="{h}" rx="8"/>{body}</svg>\n')


def esc(text):
    return text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")


def hbars(title, subtitle, rows, unit, note, highlight=None, width=640):
    """One-series horizontal bars: rows of (label, value, end text[, tier])."""
    left, right, top, bar, gap = 150, 150, 62, 22, 10
    plot = width - left - right
    peak = max(r[1] for r in rows)
    h = top + len(rows) * (bar + gap) + 40
    out = [f'<text class="t" x="16" y="26">{esc(title)}</text>',
           f'<text class="m" x="16" y="45">{esc(subtitle)}</text>']
    for i, row in enumerate(rows):
        label, value, end = row[:3]
        y = top + i * (bar + gap)
        w = max(2.0, plot * value / peak)
        cls = "c1" if highlight is None or highlight(i, row) else "c0"
        out.append(f'<text class="l" x="{left - 10}" y="{y + bar / 2 + 4.5}" text-anchor="end">{esc(label)}</text>')
        # rounded data end, square at the baseline
        out.append(f'<path class="{cls}" d="M{left},{y} h{w - 4:.1f} a4,4 0 0 1 4,4 v{bar - 8} a4,4 0 0 1 -4,4 h-{w - 4:.1f} z"/>')
        out.append(f'<text class="v" x="{left + w + 8:.1f}" y="{y + bar / 2 + 4.5}">{esc(end)}</text>')
    out.append(f'<line class="a" x1="{left}" y1="{top - 6}" x2="{left}" y2="{top + len(rows) * (bar + gap) - gap + 6}"/>')
    out.append(f'<text class="m" x="16" y="{h - 14}">{esc(note)}</text>')
    return svg(width, h, title, "".join(out))


def levels_chart():
    # docs/evidence/dmst-p1/measure.txt, measure2.txt, measure3.txt (30 s 4K clip, 720 frames)
    lossless = 337_561_799
    data = [(0, lossless, None, "Perfect"), (2, 261_989_298, 52.6, "Near UHD"), (4, 196_713_810, 48.4, "Near UHD"),
            (8, 143_792_877, 44.4, "Near UHD"), (16, 100_817_315, 40.1, "Economic"),
            (32, 61_008_799, 34.7, "Reserved"), (64, 30_839_488, 28.8, "Reserved")]
    rows = []
    for n, b, psnr, tier in data:
        q = "exact" if psnr is None else f"{psnr} dB"
        rows.append((f"{tier}  N={n}", b, f"{b / 1e6:.0f} MB · {q}"))
    return hbars("File size at each --shift-error level", "30 s of 4K (720 frames, 17.9 GB as raw RGB)",
                 rows, "MB", "N = largest error per colour channel (0-255). Source: docs/evidence/dmst-p1/measure*.txt")


def lossless_chart():
    # docs/evidence/codec-compare-crop960-20261208.tsv (960x540, 32 frames, all exact)
    rows = [("VVF", 1_089_401), ("AV1 (libaom, lossless)", 2_136_466), ("FFV1", 2_239_413), ("x264 (lossless)", 2_254_091)]
    rows = [(n, b, f"{b / 1e6:.2f} MB") for n, b in rows]
    return hbars("Lossless file size, real footage", "960×540 crop, 32 frames (49.8 MB as raw RGB); every file decodes exactly",
                 rows, "MB", "Source: docs/evidence/codec-compare-crop960-20261208.tsv",
                 highlight=lambda i, r: i == 0)


def playback_chart():
    # docs/evidence/dmst-p1/review/20261211-215055/run-01-e0-full.txt (lossless 30 s 4K, vvf play --overlay)
    log = ROOT / "docs/evidence/dmst-p1/review/20261211-215055/run-01-e0-full.txt"
    pts = []
    for line in log.read_text().splitlines():
        m = re.match(r"\[(\d+):(\d+):([\d.]+)\] frame\s+(\d+)/(\d+).*?decode\s+(\d+)/", line)
        if m:
            t = int(m[1]) * 3600 + int(m[2]) * 60 + float(m[3])
            pts.append((t, int(m[4]), int(m[6]), int(m[5])))
    t0 = pts[0][0]
    total = pts[0][3]
    pts = [(t - t0, shown, dec) for t, shown, dec, _ in pts]
    width, height = 640, 360
    left, right, top, bottom = 56, 120, 78, 60
    pw, ph = width - left - right, height - top - bottom
    tmax = max(p[0] for p in pts)
    tmax = -(-int(tmax) // 5) * 5
    x = lambda t: left + pw * t / tmax
    y = lambda f: top + ph - ph * f / total
    out = ['<text class="t" x="16" y="26">Playing 30 s of lossless 4K: decoding stays ahead of the picture</text>',
           '<text class="m" x="16" y="45">vvf play, progressive decoder, 8 workers, shared 12-core laptop; frames over time</text>']
    for f in range(0, total + 1, 180):
        out.append(f'<line class="g" x1="{left}" y1="{y(f):.1f}" x2="{left + pw}" y2="{y(f):.1f}"/>')
        out.append(f'<text class="m" x="{left - 8}" y="{y(f) + 4:.1f}" text-anchor="end">{f}</text>')
    for t in range(0, tmax + 1, 5):
        out.append(f'<text class="m" x="{x(t):.1f}" y="{top + ph + 18}" text-anchor="middle">{t} s</text>')
    out.append(f'<line class="a" x1="{left}" y1="{top + ph}" x2="{left + pw}" y2="{top + ph}"/>')
    for cls, idx, name in (("c1s", 2, "decoded"), ("c2s", 1, "shown")):
        d = " ".join(f"{'M' if i == 0 else 'L'}{x(p[0]):.1f},{y(p[idx]):.1f}" for i, p in enumerate(pts))
        out.append(f'<path class="{cls}" d="{d}" fill="none" stroke-width="2" stroke-linejoin="round"/>')
    # direct labels at the line ends (the legend), nudged apart
    dec_end = next(p for p in pts if p[2] >= total)
    out.append(f'<text class="l" x="{x(dec_end[0]):.1f}" y="{y(total) - 9:.1f}" text-anchor="end">decoded (~44 fps)</text>')
    last = pts[-1]
    out.append(f'<text class="l" x="{x(last[0]) + 6:.1f}" y="{y(last[1]) + 18:.1f}">shown (24 fps)</text>')
    out.append(f'<text class="m" x="16" y="{height - 26}">Waited 0.9 s before starting; 0 rebuffers.</text>')
    out.append(f'<text class="m" x="16" y="{height - 10}">Source: docs/evidence/dmst-p1/review/20261211-215055/run-01-e0-full.txt</text>')
    return svg(width, height, "Frames decoded and frames shown over time while playing 30 s of 4K", "".join(out))


TELEMETRY = ROOT / "docs/evidence/dmst-p1/transcode/20261211-221315-4k"


def tsv(path):
    lines = path.read_text().splitlines()
    head = lines[0].split("\t")
    return [dict(zip(head, line.split("\t"))) for line in lines[1:]]


def level_lines(title, subtitle, levels, series, unit, ymax, step, note, ymin=0):
    """Two series over the --shift-error levels (an ordinal x axis), named at their right ends."""
    width, height = 640, 340
    left, right, top, bottom = 56, 150, 66, 62
    pw, ph = width - left - right, height - top - bottom
    x = lambda i: left + pw * i / (len(levels) - 1)
    y = lambda v: top + ph - ph * (v - ymin) / (ymax - ymin)
    out = [f'<text class="t" x="16" y="26">{esc(title)}</text>', f'<text class="m" x="16" y="45">{esc(subtitle)}</text>']
    v = ymin
    while v <= ymax + 1e-9:
        out.append(f'<line class="g" x1="{left}" y1="{y(v):.1f}" x2="{left + pw}" y2="{y(v):.1f}"/>')
        out.append(f'<text class="m" x="{left - 8}" y="{y(v) + 4:.1f}" text-anchor="end">{v:g}{unit}</text>')
        v += step
    for i, n in enumerate(levels):
        out.append(f'<text class="m" x="{x(i):.1f}" y="{top + ph + 18}" text-anchor="middle">N={n}</text>')
    ends = []
    for cls, name, values in series:
        pts = [(x(i), y(val)) for i, val in enumerate(values) if val is not None]
        d = " ".join(f"{'M' if i == 0 else 'L'}{px:.1f},{py:.1f}" for i, (px, py) in enumerate(pts))
        out.append(f'<path class="{cls}s" d="{d}" fill="none" stroke-width="2" stroke-linejoin="round"/>')
        for px, py in pts:
            out.append(f'<circle class="{cls}" cx="{px:.1f}" cy="{py:.1f}" r="4"/>')
        ends.append([pts[-1][1], name])
    ends.sort()
    for i in range(1, len(ends)):  # keep end labels 16 px apart
        ends[i][0] = max(ends[i][0], ends[i - 1][0] + 16)
    for py, name in ends:
        out.append(f'<text class="l" x="{left + pw + 10}" y="{py + 4:.1f}">{esc(name)}</text>')
    out.append(f'<text class="m" x="16" y="{height - 26}">{esc(note)}</text>')
    out.append(f'<text class="m" x="16" y="{height - 10}">Source: {TELEMETRY.relative_to(ROOT)}/</text>')
    return svg(width, height, title, "".join(out))


def decode_cost_chart():
    # decode.tsv: 128-frame 4K clip, progressive decoder, 8 workers, cool start, 3 rotated rounds
    rows = tsv(TELEMETRY / "decode.tsv")
    levels = sorted({int(r["level"]) for r in rows})
    med = lambda n, key: sorted(float(r[key]) for r in rows if int(r["level"]) == n)[1]
    return level_lines("Decoding 128 frames of 4K at each level: less CPU, not less time",
                       "Median of 3 cool-start runs, progressive decoder, 8 workers",
                       levels, [("c1", "CPU time", [med(n, "user_s") for n in levels]),
                                ("c2", "wall time", [med(n, "wall_s") for n in levels])],
                       " s", 20, 5, "Wall time rises from 2.5 s to 3.2-3.4 s as CPU time falls by 59%; the cause is not yet known.")


def generation_chart():
    # transcode.tsv: e0 -> eN (direct) against eN -> eN (re-encoded at its own level)
    rows = tsv(TELEMETRY / "transcode.tsv")
    levels = [2, 4, 8, 16, 32, 64]
    psnr = lambda s, t: float(next(r["psnr_vs_source"] for r in rows if r["from"] == str(s) and r["to"] == str(t)))
    return level_lines("Re-encoding a lossy file at its own level loses quality again",
                       "128 frames of 4K; PSNR of each result against the original source",
                       levels, [("c1", "encoded once", [psnr(0, n) for n in levels]),
                                ("c2", "encoded twice", [psnr(n, n) for n in levels])],
                       " dB", 55, 5, "Each encode stays within N of its input, so two generations can be up to 2N off.", ymin=20)


def pipeline_diagram():
    width, height = 720, 300
    out = ['<defs><marker id="ah" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto">'
           '<path class="ah" d="M0,0 L10,5 L0,10 z"/></marker></defs>',
           '<text class="t" x="16" y="26">How a VVF file is made and played</text>']

    def box(x, y, w, h, lines, cls="box"):
        out.append(f'<rect class="{cls}" x="{x}" y="{y}" width="{w}" height="{h}" rx="6"/>')
        for i, (text, kind) in enumerate(lines):
            out.append(f'<text class="{kind}" x="{x + w / 2}" y="{y + 22 + i * 17}" text-anchor="middle">{esc(text)}</text>')

    def arrow(x1, y1, x2, y2):
        out.append(f'<path class="arr" d="M{x1},{y1} L{x2},{y2}" marker-end="url(#ah)"/>')

    # encode row
    box(16, 50, 120, 70, [("Source video", "l"), ("RGB frames", "m"), ("(file or pipe)", "m")])
    box(166, 50, 150, 70, [("Cut into bricks", "l"), ("tiles × time windows", "m"), ("e.g. 256² px × 64 frames", "m")])
    box(346, 50, 180, 70, [("Code each brick", "l"), ("predict every sample,", "m"), ("range-code the surprise", "m")], "hl")
    box(556, 50, 148, 70, [("Check, then seal", "l"), ("decode and compare", "m"), ("with the source", "m")])
    for a, b in ((136, 166), (316, 346), (526, 556)):
        arrow(a, 85, b - 2, 85)
    # file
    box(556, 150, 148, 48, [(".vvf file", "l"), ("bricks + index", "m")])
    arrow(630, 120, 630, 148)
    # decode row
    box(16, 220, 140, 62, [("Screen / pipe", "l"), ("ffplay or RGB out", "m")])
    box(180, 220, 170, 62, [("Play buffer", "l"), ("starts when it won't stall", "m")])
    box(374, 220, 170, 62, [("Decode bricks", "l"), ("in parallel, frame by frame", "m")], "hl")
    arrow(630, 198, 630, 250)
    out.append('<path class="arr" d="M630,250 L546,250" marker-end="url(#ah)"/>')
    arrow(374, 251, 352, 251)
    arrow(180, 251, 158, 251)
    out.append('<text class="m" x="16" y="146">Lossless: the decoded frames equal the source bit for bit.</text>')
    out.append('<text class="m" x="16" y="164">Lossy (--max-error / --shift-error N): every colour value within N.</text>')
    out.append('<text class="m" x="16" y="182">Each tile × window brick is independent, so both sides use every core.</text>')
    return svg(width, height, "Encode: source frames are cut into bricks, each brick is coded and checked, and the file is sealed. "
               "Decode: bricks are decoded in parallel into a play buffer and shown.", "".join(out))


def frame_strip():
    """Six 400×300 native-resolution crops (no scaling) of frame 100, in two rows."""
    src = ROOT / "docs/evidence/dmst-p1/frames"
    tiles = [("src", "Original"), ("e4", "N=4 (near UHD)"), ("e8", "N=8 (near UHD)"),
             ("e16", "N=16 (economic)"), ("e32", "N=32 (reserved)"), ("e64", "N=64 (reserved)")]
    inputs, filters = [], []
    for i, (tag, label) in enumerate(tiles):
        inputs += ["-i", str(src / f"4k-f100-{tag}-crop.png")]
        filters.append(f"[{i}:v]crop=400:300:150:130,drawbox=y=262:h=38:w=iw:color=black@0.6:t=fill,"
                       f"drawtext=text='{label}':fontcolor=white:fontsize=22:x=12:y=270[t{i}]")
    filters.append("[t0][t1][t2]hstack=3[r0];[t3][t4][t5]hstack=3[r1];[r0][r1]vstack=2,pad=iw+0:ih+0")
    subprocess.run(["ffmpeg", "-v", "error", "-y", *inputs, "-filter_complex", ";".join(filters),
                    "-frames:v", "1", "-q:v", "3", str(OUT / "shift-levels-strip.jpg")], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--frames", action="store_true", help="also rebuild the still-frame strip (needs ffmpeg)")
    args = parser.parse_args()
    OUT.mkdir(parents=True, exist_ok=True)
    for name, draw in (("shift-levels-size.svg", levels_chart), ("lossless-960.svg", lossless_chart),
                       ("playback-4k30.svg", playback_chart), ("pipeline.svg", pipeline_diagram),
                       ("shift-decode-cost.svg", decode_cost_chart), ("shift-generations.svg", generation_chart)):
        (OUT / name).write_text(draw(), encoding="utf-8")
        print("wrote", (OUT / name).relative_to(ROOT))
    if args.frames:
        frame_strip()
        print("wrote docs/img/shift-levels-strip.jpg")


if __name__ == "__main__":
    main()
