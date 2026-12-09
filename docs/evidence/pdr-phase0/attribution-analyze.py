# Byte attribution of a resegmentation run. Usage: analyze.py ROWS.tsv FILE_BYTES_IN
import sys
rows = [l.rstrip("\n").split("\t") for l in open(sys.argv[1]).readlines()[1:] if l.strip()]
file_in = int(sys.argv[2])
F, IDX = 45, 8
t = dict(s_in=0, s_out=0, s_restart=0, s_extra=0, p_in=0, p_out=0, p_extra=0, o_in=0, o_out=0, o_extra=0)
old = [0]*10; new = [0]*10; w0 = 0; w0_idx = 0; nbricks = 0
for r in rows:
    win, mode, bi, bo, n = int(r[0]), r[2], int(r[3]), int(r[4]), int(r[5])
    nbricks += 1
    extra = n - 1
    if win == 0:
        w0 += bo - bi; w0_idx += extra * IDX
    if mode == "samples":
        t["s_in"] += bi; t["s_out"] += bo; t["s_extra"] += extra; t["s_restart"] += int(r[6])
    elif mode == "programme":
        t["p_in"] += bi; t["p_out"] += bo; t["p_extra"] += extra
        for i in range(10):
            old[i] += int(r[6 + i]); new[i] += int(r[16 + i])
    else:
        t["o_in"] += bi; t["o_out"] += bo; t["o_extra"] += extra
total_extra_bricks = t["s_extra"] + t["p_extra"] + t["o_extra"]
delta = (t["s_out"] - t["s_in"]) + (t["p_out"] - t["p_in"]) + (t["o_out"] - t["o_in"])
index = total_extra_bricks * IDX
def mb(x): return f"{x/1e6:+.3f} MB"
print(f"file_in={file_in} bricks_in={nbricks} extra_bricks={total_extra_bricks}")
print(f"total extra (bricks + index) {mb(delta + index)} = {100*(delta+index)/file_in:+.2f}%")
print(f"  index entries            {mb(index)}")
print(f"  framing (45 B/brick)     {mb(total_extra_bricks * F)}")
s_delta = t["s_out"] - t["s_in"] - t["s_extra"] * F
print(f"  samples bricks payload   {mb(s_delta)}  (in {t['s_in']/1e6:.1f} MB)")
print(f"    prediction restart     {mb(t['s_restart'])}  (fresh minus primed cuts)")
print(f"    model/context restart  {mb(s_delta - t['s_restart'])}  (remainder: fresh statistics, first frame of cut 0 unchanged)")
if t["p_in"]:
    p_delta = t["p_out"] - t["p_in"] - t["p_extra"] * F
    payload_new = t["p_out"] - (t["p_extra"] + sum(1 for r in rows if r[2]=="programme")) * F
    scale = payload_new / new[0]  # bytes per cost unit
    names = ["gate overhead (kind, duration)", "fixed colours (refs, ends)", "raw samples", "inner knots"]
    print(f"  programme bricks payload {mb(p_delta)}  (in {t['p_in']/1e6:.1f} MB; {scale*8:.4f} bits per cost unit)")
    parts = 0
    for i, name in enumerate(names):
        d = (new[1+i] - old[1+i]) * scale; parts += d
        print(f"    {name:30s} {mb(d)}")
    print(f"    remainder (model restart, non-additive) {mb(p_delta - parts)}")
    print(f"    gates: {old[5]} -> {new[5]} (const {old[6]}->{new[6]}, linear {old[7]}->{new[7]}, piecewise {old[8]}->{new[8]}, raw {old[9]}->{new[9]})")
if t["o_in"]:
    print(f"  other bricks             {mb(t['o_out']-t['o_in']-t['o_extra']*F)}")
print(f"first-window-only (computed): {mb(w0 + w0_idx)} = {100*(w0+w0_idx)/file_in:+.2f}% of the file")
