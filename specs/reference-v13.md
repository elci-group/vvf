# VVF experimental reference profile: entropy-coded programmes and samples

Status: experimental **version 13**, allocated by VVF-TD-004 (entropy-coded
container) after the [pre-directive probe](../docs/evidence/td004-probe.md).
Versions 1–12 keep their meaning and parsers. A version 13 file represents a
**field-only scene**, with no modulation, gain or motion, exactly. Samples are
source RGB8 with the existing integer-tick timebase. Reference implementation:
`vvf_container::coded`.

VVF-TD-004 Phase 3 ([evidence](../docs/evidence/td004-phase3.md)) revised the
programme and samples coding below: neighbour gate structure, chosen raw
prediction and temporal knots in mode 0, per-pixel predictor selection in
modes 1 and 2. Version 13 is experimental and unreleased, so files written
before that revision do not decode under it.

A follow-up (Phase 3b, [evidence](../docs/evidence/td004-phase3b.md)) revised
it again in place: trained initial probabilities for the colour trees and the
programme structure models ([Initial probabilities](#initial-probabilities)),
and bias correction of samples-mode colour predictions. Files written before
it do not decode under it either.

## Layout

All fixed integers are unsigned little endian.

| Field | Bytes / interpretation |
| --- | --- |
| Header (32 B) | `VVF0`, u16 = 13, u16 flags = 0, then six u32: width, height, timebase numerator, denominator, frame count, pixel count (= width × height) |
| Mode | u8: 0 = programme, 1 = samples, 2 = keyed samples |
| Payload length | u64 |
| Payload | Range-coded bytes |
| Checksum | u32 IEEE CRC32 (as v1) over every preceding byte |

The file size is exactly 45 bytes plus the payload length. Width, height, both
timebase values and the frame count are nonzero and within the decoder's
limits. Nonzero flags, an unknown mode, a length mismatch, a checksum
mismatch, unconsumed payload bytes and trailing data are rejected.

## Range coder

The payload is a binary adaptive range coder (LZMA's scheme):

- **State.** The encoder holds `low` (u64, initially 0), `range` (u32, initially 2³² − 1), `cache` (initially 0) and `pending` (initially 1).
- **Probabilities.** Each adaptive probability is a u16 *p* with 15 fractional bits, initially 16384 unless [Initial probabilities](#initial-probabilities) gives another value. It is the probability that the next bit is 0.
- **Coding a bit.** With `bound = (range >> 15) × p`:
  - a 0 sets `range = bound` and `p += (32768 − p) >> 5`;
  - a 1 adds `bound` to `low`, sets `range −= bound` and `p −= p >> 5`.
- **Normalisation.** While `range < 2²⁴`: `range <<= 8` and *shift low*.
- **Shift low.**
  - If the low 32 bits of `low` are below `0xFF000000`, or bit 32 is set, emit `cache + carry`, followed by `pending − 1` bytes of `0xFF + carry`. The carry is bit 32 of `low`, and all byte sums are modulo 256. Then set `cache` to bits 24–31 of `low` and `pending = 0`.
  - In every case, increment `pending` and set `low = (low & 0xFFFFFF) << 8`.
- **Termination.** The encoder shifts low five times.
- **Decoding.** The decoder reads a first byte, which must be 0, then four bytes into `code`. It decides each bit by `code < bound` with the same updates, and reads one byte per normalisation shift. It must consume the payload exactly.

Every model below is a set of such probabilities, created at its initial values for each file (and each segment of mode 2).

- **Bit tree** of *n* bits in a context: codes a symbol most significant bit first, using node probabilities indexed 1…2ⁿ − 1 within that context.
- **Unsigned integer** in a context:
  - its bit length *L* (0 for zero, at most 32) with a 6-bit tree;
  - then the *L* − 1 bits below the leading one, most significant first, each with its own probability indexed by (context, *L*, bit position).
- **Colour value**, given a context set *k* (0 or 1), a prediction *P* and an activity context per channel:
  - Transform: `T(r, g, b) = (g, r − g, b − g)`.
  - For each channel *c* in order G, R−G, B−G, code `(T(v)[c] − P[c]) mod 256` with an 8-bit tree in context `(k × 3 + c) × 8 + activity[c]`.
  - The decoder restores `g = (P₀ + e₀) mod 256`, `r = (g + P₁ + e₁) mod 256` and `b = (g + P₂ + e₂) mod 256`.
  - In modes 1 and 2 each *P*[c] is first bias-corrected ([Bias correction](#bias-correction)); programme mode never corrects.
- **Prediction.** Let *a*, *b* and *c* be the transformed left, upper and upper-left samples. A missing left uses the upper (or 0 if both are missing), a missing upper uses *a*, and a missing upper-left uses *b*.
  - The prediction per channel is the median edge predictor `MED(a, b, c)`: `min(a, b)` when `c ≥ max(a, b)`, `max(a, b)` when `c ≤ min(a, b)`, and otherwise `a + b − c`.
  - Activity buckets `|a−b| + |b−c| + |a−c|` at 0, 1–2, 3–5, 6–10, 11–20, 21–40, 41–80 and above (0–7).
  - Bias context (modes 1 and 2): `5 × q(a − c) + q(b − c)`, where `q(d)` is 0 for d ≤ −7, 1 for −6…−1, 2 for 0, 3 for 1…6 and 4 for d ≥ 7.
- **Spatial prediction at tick *t*** applies the above to the left, upper and upper-left pixels' reconstructed samples at *t*.
- **Temporal prediction at tick *t* from (*s*, *u*)**, where *s* < *t* and *u* is the pixel's own value at *s*: let *a*, *b* and *c* be the left, upper and upper-left pixels' changes `T(sample at t) − T(sample at s)`, with the same substitution for missing neighbours (all zero when there are none). The prediction is `T(u)[ch] + MED(a, b, c)` per channel, and the activity is that of *a*, *b* and *c*.
- **Residual size** of a value *v* against a prediction *P* (used only by the reference encoder's raw-gate choice): the sum over channels of `min(r, 256 − r)`, where `r = (T(v)[c] − P[c]) mod 256`.

## Mode 0: programme

Pixels in raster order, each schedule complete before the next. Gates are coded in order from tick 0 until the schedule reaches the frame count; there is no gate count.

1. **Each gate**, starting at tick *s*. Let *L* and *U* be the gates of the left and upper pixels' schedules that cover *s*, absent in the first column and row.
   - **Mode:** a 2-bit tree in context `5 × kind(L) + kind(U)`, with kind 4 for an absent gate: 0 constant, 1 linear, 2 piecewise, 3 raw.
   - **End.** The candidates are *L*'s end, then *U*'s end, skipping absent gates and a second candidate equal to the first. For the *i*-th candidate tried (*i* = 0 or 1), one adaptive bit in context `(mode × 3 + agreement) × 2 + i` says whether the gate ends there; *agreement* is 0 unless both *L* and *U* exist, 1 when their ends are equal and 2 otherwise. If no candidate is taken, the duration follows as an unsigned integer in the context of the mode. It must be nonzero and fit the remaining ticks.
   - **Reference:** a colour value (set 0), predicted spatially at *s*.
2. **Mode payload:**
   - **Linear:** the endpoint, predicted spatially at `end − 1`.
   - **Piecewise:**
     - The inner knot count is an unsigned integer in context 0. It is at most duration − 2.
     - Each inner knot gives its offset step from the previous knot (an unsigned integer in context 1, nonzero, staying below duration − 1) and its value, predicted temporally at its tick from the previous knot's tick and value.
     - Then the last knot's value, predicted temporally at `end − 1` from the previous knot. The first knot is the reference at offset 0, and the last knot's offset is duration − 1.
   - **Raw:** for a duration of at least 3, one adaptive bit in context `[kind(L) = 3] + 2 × [kind(U) = 3]` selects the predictor: 1 temporal, 0 spatial. Then samples 1…duration − 1, each predicted at its tick: temporally from the previous tick and sample, or spatially. Sample 0 is the reference. The reference encoder selects temporal when its residual sizes over the gate sum to less (not normative).
3. **Validation:** every gate must satisfy the v1 gate rules. The schedule must end exactly at the frame count.

Separate model instances serve modes (25 contexts), end decisions (24), raw predictor bits (4), durations (4), knot counts and steps (2) and colours (set 0).

## Mode 1: samples

Frames in order and, within each frame, pixels in raster order.

- **Frame 0:** each sample is a colour value (set 0) predicted spatially from the current frame.
- **Later frames** choose a predictor per pixel. Each pixel keeps two counts, *Eₛ* and *Eₜ* (unsigned, zero before frame 1).
  - When `Eₜ ≤ Eₛ`, the sample is a colour value in set 1, predicted as the same pixel in the previous frame plus `MED` of the neighbours' changes since the previous frame (temporal prediction from the previous tick). Otherwise it is a colour value in set 0, predicted spatially from the current frame.
  - After coding value *v*, both counts are updated: `E ← E − (E >> 3) + cost`. The cost is *v*'s code length under that predictor (bias-corrected) and its set, in 1/256 bit. Each of the 24 tree decisions costs `BIT_COST[p >> 3]`, where *p* is the probability of the decision's actual bit, taken before that decision adapts. For the predictor not used, that is the set's probabilities as they stand, since coding *v* in the other set leaves them unchanged.
  - `BIT_COST[i]`, for *i* in 0…4095, approximates `−log₂((8i + 4) / 2¹⁵)` in 1/256 bit and is defined exactly, in integers, as follows:
    - Let `p = 8i + 4`, `m = ⌊log₂ p⌋`, `y = p << (32 − m)` and `L = m << 16`.
    - For *k* = 0…15: `y ← (y × y) >> 32`; if `y ≥ 2³³`, then `y ← y >> 1` and `L ← L | (1 << (15 − k))`. Intermediate products need 66 bits.
    - Then `BIT_COST[i] = ((15 << 16) − L + 128) >> 8`.

A parser represents the result as one raw gate per pixel spanning every tick, so every scene consumer reads it unchanged. Its allocation, `pixels × frames × 3` bytes, must fit the output limit before decoding.

## Mode 2: keyed samples

Added by VVF-TD-004 Phase 4 ([evidence](../docs/evidence/td004-phase4.md)). Each frame is a **key** or follows one. The frames from a key up to the next key (or the end) form a **segment**. A segment is coded exactly like a mode 1 payload of those frames, with its own range coder, fresh models, zero error counts and its first frame predicted spatially. A segment therefore decodes without any earlier one.

| Field | Bytes / interpretation |
| --- | --- |
| Segments | `K` range-coded byte strings, in frame order, contiguous |
| Index | `K` entries of 16 bytes: u32 first frame, u64 segment byte length, u32 IEEE CRC32 of the segment's bytes |
| Trailer | u32 `K`, then u32 IEEE CRC32 over the index entries and `K` |

Constraints:

- `1 ≤ K ≤ frame count`.
- The first entry's first frame is 0, first frames strictly increase and are below the frame count.
- Every length is nonzero, and the lengths sum to the index's offset in the payload.
- Every segment checksum matches, and every segment's range coder consumes exactly its bytes.

The file checksum still covers everything. A reader that only seeks verifies the framing, the index checksum and the segments it decodes, so a damaged segment fails only the reads that need it. A writer emits mode 1, which is byte-identical to a single-segment mode 2 payload without the index, when there is one key.

**Key placement (reference encoder, not normative).** Frame 0 is a key. With cut detection enabled (the default), a frame is a key when, over about 64 evenly spaced rows, coding it as a key is estimated cheaper than predicting it from the previous frame. The estimate charges, on top of the key's own cost:
- its learning overhead once more, for the intra models later frames must relearn;
- for the predicted frames that follow, the larger of this frame's and the previous frame's relearning estimate: the rows' predicted samples coded with fresh models and with temporal prediction everywhere (no error counts yet), less their cost as coded;
- the segment's fixed bytes.

No cut is placed on the frame directly after frame 0 or after a cut key (the temporal models are still untrained there, and the estimate would otherwise favour a key at every frame); one may directly follow an interval key. An optional maximum interval adds a key when that many frames have passed since the last one. Estimates are integer code lengths of the same adaptive models (`-log2 p` in 1/256 bit from a fixed table), so placement is deterministic.

## Bias correction

Added by Phase 3b, for modes 1 and 2 only. Each segment (each file in mode 1) keeps, per context set *k*, channel *c* and bias context *q* (25), a correction *C*, a sum *B* and a count *N*, all signed integers, initially 0.

- **Prediction.** A colour value's channel *c* is predicted as `P[c] + C(k, c, q)`, and its residual is taken against that.
- **Update**, after the channel is coded with residual *r* (in 0…255): let `e = r` if `r < 128`, else `r − 256`. Then:
  - `B ← B + clamp(e + C, −4, 4)` and `N ← N + 1`;
  - if `N = 32`: `B ← ⌊B / 2⌋` and `N ← 16`;
  - `C ← ⌊(2B + N) / (2N)⌋` (the mean error rounded to the nearest integer, ties upward).
- The cost of the predictor not used (mode 1) is taken with its own corrected prediction, without updating its state.

## Initial probabilities

Added by Phase 3b. They were trained on frames of the experiment source disjoint from the evaluation crops (`td004_priors`).

**Colour trees.** Each tree context `(k, c, activity)` starts from a two-sided geometric distribution of its residual symbols with ratio *R*/2¹⁶:
- weights `w[0] = 2⁴⁰`, and for *d* = 1…128 `w[d] = max(1, ⌊w[d − 1] × R / 2¹⁶⌋)`;
- symbol *v* (0…255) weighs `w[min(v, 256 − v)]`;
- tree node *n* (1…255), whose subtrees hold the symbols of its two children, starts at `clamp(⌊2¹⁵ × W(2n) / W(n)⌋, 32, 32736)`, where `W(n)` is the summed weight of the symbols below node *n* (a leaf, `n ≥ 256`, is symbol `n − 256`).

*R* per context set *k*, channel and activity bucket 0…7:

| k | Channel | 0 | 1 | 2 | 3 | 4 | 5 | 6 | 7 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | G | 2531 | 12699 | 21312 | 32808 | 43997 | 49772 | 52845 | 61800 |
| 0 | R−G | 947 | 10465 | 12385 | 19299 | 29576 | 37476 | 45290 | 55829 |
| 0 | B−G | 983 | 10949 | 13573 | 23202 | 33102 | 39266 | 45775 | 52757 |
| 1 | G | 849 | 19521 | 30173 | 43102 | 54239 | 58817 | 61402 | 62922 |
| 1 | R−G | 733 | 20417 | 26157 | 33807 | 46871 | 55171 | 58843 | 60220 |
| 1 | B−G | 626 | 18552 | 25094 | 33540 | 46370 | 51910 | 55774 | 62310 |

**Programme structure.** These 512 values, in order, initialise:
- the mode tree (25 contexts × entries 0…3 of each 2-bit tree; entry 0 is unused);
- the end decisions (24);
- the raw predictor bits (4);
- the bit-length trees of durations (4 contexts × entries 0…63);
- the bit-length trees of knot counts and steps (2 contexts × entries 0…63).

All other probabilities (unsigned mantissas, the unused gate-count model) start at 16384.

```text
16384 29025 30050 8213 16384 21561 18096 14688 16384 16384 16384 16384 16384 19055 26149 6685
16384 26394 27085 15017 16384 21616 18261 14721 16384 21010 13272 14640 16384 16385 16384 16383
16384 17803 14765 12996 16384 17571 16004 16199 16384 16386 16385 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16381 16384 16381 16384 16384 16384 16384 16384 19237 26279 6568
16384 18192 14635 13042 16384 16383 16385 16382 16384 5825 21743 3081 16384 10127 17697 8190
16384 24127 24613 15324 16384 17630 15849 16221 16384 16384 16384 16384 16384 10761 17415 9203
16384 16545 16703 16177 6588 16384 3521 16384 17567 12233 15293 16384 12503 16384 17632 14152
16384 16384 16384 16384 16386 16383 6878 16384 3353 16384 17411 13322 17272 21386 20494 22990
16384 23304 23304 16384 23304 16384 16384 16384 22121 16384 16384 16384 16384 16384 16384 16384
13352 19223 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
11176 17062 19223 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 21341 21341 16384 21341 16384 16384 16384 21070 16384 16384 16384 16384 16384 16384 16384
11464 16952 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 18489 16952 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16385 16385 16384 16385 16384 16384 16384 16383 16384 16384 16384 16384 16384 16384 16384
16384 16385 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16385 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 21047 21047 16384 21047 16384 16384 16384 17047 16384 16384 16384 16384 16384 16384 16384
12770 18930 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 14428 18930 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16387 16387 16384 16387 16384 16384 16384 16387 16384 16384 16384 16384 16384 16384 16384
16387 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16381 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16387 16387 16384 16387 16384 16384 16384 16387 16384 16384 16384 16384 16384 16384 16384
16381 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16387 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384 16384
```

## Selection and nesting

- **Selection.** An encoder writes version 13 only when its complete file is smaller than every other exact candidate. The CLI's storage, lossless and balanced profiles measure it as the `entropy-coded` expert. `--no-entropy-coding` ablates it.
- **Nesting.** Version 12 bricks may be version 13 files, under the same geometry rules as other children.
- **Random access.** Programme mode keeps direct random access after parsing. Mode 1 decodes in order from frame 0. Mode 2 decodes any frame range from the last key at or before its start, with two frames resident, without expanding the file (`coded::decode_samples_range`; `vvf decode --start/--end`). `vvf encode --key-interval N` bounds the distance between keys of a samples file.
