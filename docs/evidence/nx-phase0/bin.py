#!/usr/bin/env python3
"""bin.py BINARY SAMPLES: share of user cycles per decoder stage.
Walks each sample's inline chain innermost-first; the first frame whose
function names a stage decides. Generic std frames fall through to their
caller."""
import collections, re, subprocess, sys
binary, samples = sys.argv[1], sys.argv[2]
BASE = 0x555555554000
ips = collections.Counter(); outside = 0
for line in open(samples):
    ip = int(line, 16)
    if BASE <= ip < BASE + (1 << 28): ips[ip - BASE] += 1
    else: outside += 1
addrs = sorted(ips); chains = {}
for i in range(0, len(addrs), 4000):
    out = subprocess.run(["addr2line", "-f", "-i", "-C", "-e", binary, "-a"] + [hex(a) for a in addrs[i:i+4000]], capture_output=True, text=True).stdout.splitlines()
    cur = None; j = 0
    while j < len(out):
        l = out[j]
        if l.startswith("0x"): cur = int(l, 16); chains[cur] = []; j += 1; continue
        name = re.sub(r"::<.*$", "", l)            # drop turbofish
        name = re.sub(r"<[^<>]*>", "", name)       # drop simple generics
        last = name.split("::")[-1]
        chains[cur].append((last, l)); j += 2
STAGES = {
    "range decoder (adaptive bit)": {"bit"},
    "residual code (sized / trees, contexts, bias)": {"code_residual_sized", "code_inner", "code", "context", "learn", "zero", "with_bias", "bias_correction"},
    "prediction (neighbours, median, activity, colour transform)": {"neighbours_at", "activity", "gradient", "med", "rct", "spatial", "predicted", "prediction", "predict_sample", "predict_at", "predict_both", "neighbours", "start_row", "rct"},
    "block loop (choice, flags, copy regions, walk)": {"code_blocks"},
    "frame loop / key frames (Samples::code)": set(),
    "programme bricks (gates)": {"sample_offset", "resolve", "validate", "sample", "region_with", "coded_scene", "code_programme_in", "interpolate"},
    "brick framing, CRC, placement, output": {"crc32", "decode_range", "place", "stream_samples_brick", "segments"},
}
def stage(chain):
    for last, full in chain:
        if last == "code" and "BitTree" in full: return "residual code (sized / trees, contexts, bias)"
        if last == "code" and "Samples" in full: return "frame loop / key frames (Samples::code)"
        if last == "code" and "Colours" in full: return "residual code (sized / trees, contexts, bias)"
        for s, names in STAGES.items():
            if last in names and last != "code": return s
    return "other"
total = sum(ips.values()) + outside
c = collections.Counter()
for a, n in ips.items(): c[stage(chains.get(a, []))] += n
c["outside binary (libc memcpy/memset, vdso)"] = outside
print(f"samples={total}")
for s, n in c.most_common(): print(f"{100*n/total:6.2f}%  {s}")
