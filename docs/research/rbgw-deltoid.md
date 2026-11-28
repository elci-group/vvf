# RBGW deltoid-in-Reuleaux: mathematical validation study

Status: research note answering VVF-TD-002 §7.4 for the proposed deltoid-in-Reuleaux
chromatic solution space (§7.2) before any encoder adoption (reconciliation Phase 06).
Scope: validation only; no encoder or container change proposed. Incumbents: SS-1
(`specs/reference-v3.md`) and DCSS (§6.3). Verification scripts (throwaway, results cited
inline): `/tmp/kilo/rbgw/{geom_check,count_classes,quant_err}.py`.

## 1. Geometry: Reuleaux triangle and inscribed deltoid

Work on the chromaticity plane as the unit equilateral triangle `T`, vertices `R,G,B`, side 1,
centroid at origin: `p(r,g) = ((b−g)/2, (2r−g−b)/(2√3))`, `b = 1−r−g`; `A_T = √3/4 ≈ 0.433013`.

**Reuleaux triangle of width 1**: `{p : |p−V_i| ≤ 1 ∀i}` (unit disks at the vertices); area =
triangle + three 60° segments, `A_R = √3/4 + 3(π/6 − √3/4) = (π−√3)/2 ≈ 0.704771` (MC,
2·10⁶ points: 0.704495); constant diameter 1. Every point of `Rlw \ T` lies outside a triangle
side (arc midpoint opposite R: chromaticity r = 1 + 2/√3 ≈ 2.1547 > 1) — the annular region
around the deltoid is largely outside the gamut; only points of `T` are chromaticities.

**Deltoid** (3-cusped hypocycloid, rolling radius `a`): `x = 2a·cos t + a·cos 2t`,
`y = 2a·sin t − a·sin 2t`; cusps at radius `3a` (t = 0, 2π/3, 4π/3). Green's theorem:
`A = ½∮(x dy − y dx) = a²∫₀^{2π}(1 − cos 3t) dt = 2πa²`; perimeter `16a`. Verified: shoelace
over a 200 000-gon gives `2π` at `a = 1`, `0.23271057` at `a*`; perimeter `3.0792014 = 16a*`.

**Maximal inscribed deltoid**: `conv(deltoid)` is the equilateral triangle of its cusps, side
`3√3·a`; a Reuleaux triangle has diameter 1, so any inscribed equilateral triangle has side ≤ 1:
`a ≤ a* = 1/(3√3) ≈ 0.192450` — global over all placements, attained with cusps on the vertices.
Numerics: cusp chord `3√3·a* = 1.0`; 120 000 boundary samples within `1.0 + 2e-16` of every
vertex and inside `T` (violation 0); supports `max_θ(h_D − h_R) = 2.2e-16` at `a*`, `+5.77e-4`
at `1.001·a*`. Areas: `A_D = 2π/27 ≈ 0.232711`; `A_D/A_R ≈ 33.02%`; `A_D/A_T ≈ 53.74%` —
the entire geometric "gain" RBGW can claim.

## 2. Forward map and sufficiency

Forward: `φ(R,G,B) = (r,g) = (R/S, G/S)`, `S = R+G+B ∈ 1..765` (`S = 0` only for black, a
sentinel). Exact rational arithmetic; integer-implementable, deterministic.

**`(r,g)` alone is NOT sufficient.** `φ` discards `S` and is scale-invariant:
`(1,1,1) → (1/3,1/3) = (255,255,255)`; the class `(1,1,1)` spans 255 intensities. Distinct
chromaticities = primitive (gcd-1) triples in `[0,255]³ \ {0}`: `C = 13 936 093` (Möbius
`Σ μ(d)⌊255/d⌋³ + 118 920 = 13 936 093` reconciles exactly; sanity: Σ ⌊255/max⌋ over
classes = 16 777 215 ✓). Chromaticity carries `log₂ C ≈ 23.73 bits`; the (class, S) product
has ~636× more cells than realisable colours — dimensionally sufficient (§7.4), informationally
misallocated.

**With exact `S`: bijective.** `R = r·S, G = g·S, B = S − R − G` reconstructs exactly, so
`(r,g,S)` is sufficient; `S` needs `⌈log₂ 766⌉ = 10 bits`. **With byte-level `S`** (`Ŝ =
3·round(S/3)`, `|Ŝ−S| ≤ 1`): `R̂ − R = round(r·(Ŝ−S))` ≤ 1 code value per channel, attained:
`(220,20,20)` (S = 260 → Ŝ = 261) → `(221,20,20)`; byte-level intensity is lossy, exact `S`
mandatory for lossless profiles.

## 3. Quantisation

Scheme: k-bit grid on `[0,1]²` (`q = round(x·(2^k−1))`), reconstruct with exact `S`
(`R̂ = round(q_r·S/(2^k−1))`, deterministic integer rounding), 200 000 seeded random RGB8 colours:

| k | sampled max err (code values) | worst-case B-channel bound `765/(2^k−1)` | colours exact |
| --- | --- | --- | --- |
| 8 | 3 | 3.00 | 42.1% |
| 10 | 1 | 0.748 | 99.7% |
| 11 | 0 | 0.374 | 100% |
| 16 | 0 | 0.0117 | 100% |

R,G need `2^k−1 > 765`; B (sum of two grid errors) needs `2^k−1 > 1530`: **k ≥ 11 makes grid +
exact-S lossless for all colours** (100% measured from k = 11 up; k = 10 fails on 0.27%).
The deltoid boundary plays no role in this error — cell size over the *simplex* matters,
because 5 396 424 colours (32.17%) lie outside the deltoid and need 3-byte escape anyway.
Coverage: 11 380 791 colours (67.83%) lie inside the maximal deltoid — class density is
centre-weighted (67.94% of 9 467 575 classes vs 53.74% area), but coverage is not bytes (§4).

Incumbents: SS-1 costs 1 byte/colour only where a whole row is *exactly* collinear (9 B basis
+ 1 B row tag ⇒ profitable from 6 scalars/row), else 3 B; DCSS costs `⌈log₂(b−a+1)⌉` per
non-constant channel, always ≤ 3 B and lossless. Both are population-adaptive; a deltoid is
a fixed geometry, identical for every population — it encodes the gamut, not the content.

## 4. Encoded cost and break-even

Counting floor: any injective lossless code over 16 777 215 colours needs ≥ 24 bits (3.000 B)
worst case, and the uniform-population entropy is also 24 bits. §7.4's "lower total encoded
cost" for *general* (non-collinear, non-contraction-friendly) populations can only come from
population-adaptive structure, which a fixed deltoid does not supply. Best lossless
RBGW-deltoid candidates, fully charged:

| encoding (lossless) | bits/colour | bytes/colour |
| --- | --- | --- |
| chromaticity class index + exact S | 24 + 10 | 4.25 |
| uniform grid, k = 11 (min exact) + exact S | 22 + 10 | 4.00 |
| uniform grid, k = 13 (min injective by counting) + S | 26 + 10 | 4.50 |
| joint entropy code, whole gamut | 24 | 3.000 (tie — not lower) |
| deltoid-restricted entropy code + 1-bit membership flag | ≥ 24.44 | ≥ 3.06 |

The last row closes the hybrid escape: a sub-region covering a fraction `f` of colours,
entropy-coded at `log₂(f·16 777 215)` bits with a 1-bit flag on every colour, beats 24 bits
only if `−f·log₂ f > 1`, but `−f·log₂ f ≤ 0.5308` (max at f ≈ 0.368) < 1; the deltoid also
captures 67.83% of colours, so a 23-bit index cannot enumerate it (`2^23 < 11 380 791`).
Directory overhead (§12.5: grid metadata, membership flags) only widens the gap; a zone
guaranteed all-inside is exactly DCSS contraction — lossless, simpler, dominating.
**Break-even population size: none exists**: the per-colour deficit is positive before
overhead, so `C_RB(n) > C_ref(n)` ∀ `n ≥ 1`; SS-1 has a real break-even (n ≥ 6 collinear
scalars/row) because it encodes an observed population property.

## 5. Verdict

**Reject** the deltoid-in-Reuleaux superposition as a chromatic representation. Binding
reason: geometric area does not convert into encoded cost — the deltoid's 53.74% of the
simplex (33.02% of the Reuleaux) still leaves 9 467 575 chromaticity classes needing 24
bits, and with the mandatory 10-bit intensity dimension every lossless encoding costs
32–34 bits against the 24-bit (3-byte) floor, with **no population-size break-even**.
§7.4 scorecard: deterministic forward/inverse — yes; sufficient dimensionality — yes (2+1);
bounded reconstruction error — yes (0 for k ≥ 11, ±1 for byte-level S); efficient
quantisation — only at 22 bits/axis-equivalent cost; lower total encoded cost — **no**.
RBGW therefore remains experimental per §7.4; per reconciliation Phase 06, SS-1 stays the
only admitted relational-chroma expert. Residual RBGW ideas (sector classification,
dominance heuristics) belong in compiler analysis, not the bitstream.

Three decisive numbers: **53.74%** — deltoid area fraction of the gamut simplex (33.02% of
the Reuleaux); **32 bits** — cheapest lossless chromaticity+intensity encoding (4.00 B) vs
the 24-bit floor; **no break-even** — max partition+flag gain 0.531 bits < 1-bit flag cost.

Conclusion
