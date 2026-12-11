#!/usr/bin/env python3
"""ranklog.py TSV...: what the programme candidate costs (time) and earns (bytes).
For each --rank-log file: programme wins, bytes lost if programme were never
tried (sum of samples_len - brick_bytes), time spent on programme candidates
(compile_ns) against samples (samples_ns), and the distribution of
programme_len / samples_len."""
import csv, sys
for path in sys.argv[1:]:
    rows = list(csv.DictReader(open(path), delimiter="\t"))
    n = len(rows); total = sum(int(r["brick_bytes"]) for r in rows)
    wins = [r for r in rows if int(r["brick_bytes"]) < int(r["samples_len"])]
    lost = sum(int(r["samples_len"]) - int(r["brick_bytes"]) for r in rows)
    comp = sum(int(r["compile_ns"]) for r in rows) / 1e9; samp = sum(int(r["samples_ns"]) for r in rows) / 1e9
    ratios = sorted(int(r["programme_len"]) / int(r["samples_len"]) for r in rows if int(r["programme_len"]) > 0)
    q = lambda p: ratios[min(len(ratios) - 1, int(p * len(ratios)))]
    print(f"{path.split('/')[-1]}: bricks={n} programme_wins={len(wins)} file={total} "
          f"bytes_if_programme_never_tried=+{lost} (+{100*lost/total:.3f}%) "
          f"programme_cpu={comp:.0f}s samples_cpu={samp:.0f}s")
    print(f"  programme_len/samples_len: min={ratios[0]:.3f} p5={q(.05):.3f} p25={q(.25):.3f} median={q(.5):.3f} p75={q(.75):.3f}")
    for r in wins:
        print(f"  win: frame_start={r['frame_start']} tile={r['tile']} programme={r['programme_len']} samples={r['samples_len']} saves={int(r['samples_len'])-int(r['programme_len'])}")
