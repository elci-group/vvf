#!/usr/bin/env python3
"""VVF-LD-001 LD-2 Phase 0: summarise ld2_probe TSVs.

Per source and factor:
- redundant layering: base + enhancement against today's coding (all one
  segment, block-samples), as built and decoded exactly;
- non-redundant bound: the same less the enhancement's spend on the pixels
  a base keeping exact block sums would make free (`derivable_bits`). No
  lifting design that codes the other pixels as the enhancement does can
  beat it;
- base-only fidelity (PSNR of the bilinearly upscaled base) and decode time
  of base (+ upscale) and enhancement against today's decode.
"""
import math, sys

def summarise(path):
    rows = []
    with open(path) as f:
        head = f.readline().rstrip('\n').split('\t')
        for line in f:
            rows.append(dict(zip(head, line.rstrip('\n').split('\t'))))
    print(f'## {path}')
    for factor in sorted({r['factor'] for r in rows}, key=int):
        rs = [r for r in rows if r['factor'] == factor]
        g = lambda k: sum(float(r[k]) for r in rs)
        ref, base, enh = g('reference_bytes'), g('base_bytes'), g('enhancement_bytes')
        der = g('derivable_bits') / 8
        stored = g('stored_bytes')
        samples = sum(int(r['pixels']) * int(r['frames']) * 3 for r in rs)
        mse = g('base_sse') / samples
        rd, bd, up, ed = g('reference_decode_s'), g('base_decode_s'), g('upscale_s'), g('enhancement_decode_s')
        ch = [g(f'choice{k}') for k in range(4)]
        print(f'  factor {factor}: {len(rs)} bricks; stored {stored/1e6:.1f} MB, reference (one segment) {ref/1e6:.1f} MB')
        print(f'    base {base/1e6:.2f} MB ({100*base/ref:.1f}% of reference), enhancement {enh/1e6:.2f} MB ({100*enh/ref:.1f}%)')
        print(f'    redundant layering: {100*(base+enh)/ref-100:+.1f}%; non-redundant bound: {100*(base+enh-der)/ref-100:+.1f}% (derivable pixels {100*der/enh:.1f}% of enhancement)')
        print(f'    base-only PSNR {10*math.log10(255**2/mse):.2f} dB')
        print(f'    decode vs reference: base {100*bd/rd:.1f}% + upscale {100*up/rd:.1f}%; enhancement {100*ed/rd:.1f}%; exact total {100*(bd+up+ed)/rd:.1f}%')
        print(f'    enhancement blocks: spatial {100*ch[0]/sum(ch):.1f}%, temporal {100*ch[1]/sum(ch):.1f}%, base-spatial {100*ch[2]/sum(ch):.1f}%, base-temporal {100*ch[3]/sum(ch):.1f}%')
        # Per-brick spread of the redundant cost.
        cost = sorted((float(r['base_bytes']) + float(r['enhancement_bytes'])) / float(r['reference_bytes']) - 1 for r in rs)
        q = lambda p: 100 * cost[min(len(cost) - 1, int(p * len(cost)))]
        print(f'    per-brick redundant cost: min {100*cost[0]:+.1f}%, median {q(0.5):+.1f}%, max {100*cost[-1]:+.1f}%')

for p in sys.argv[1:]:
    summarise(p)
