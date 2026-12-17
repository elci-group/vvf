# Experimental VVF audio-only stream, version 1

VVF never produces lossy audio. Every VVFA stream decodes to the exact source
samples, and VVF players present those samples without reducing clarity: no
bit-depth truncation, no gain changes mid-track, and resampling only where an
output device has a fixed clock. The approximate VVFA-D research stream
(`VVFD` magic, AUD-004, frozen) is not part of VVF. It is compiled only with
the `vvf-container` feature `lossy-audio-research`, which no shipped build
enables, and a VVFA decoder refuses its bytes.

This is an independent `VVFA` format; it does not alter video container versions.
All fields are unsigned little-endian unless specified. There is no alignment
padding. Unknown versions, formats, layout values and unknown feature bits are
mandatory refusal conditions. No inference, searching or arbitration occurs in
the decoder. Samples are interleaved in opaque source channel order (layout 0).

## Stream header (24 bytes)

| Field | Bytes | Value |
|---|---:|---|
| Magic | 4 | ASCII VVFA |
| Version | 2 | 1 |
| Format | 1 | 0: signed i32 PCM; 1: original binary32 bits |
| Mandatory features | 1 | Bit 0: bounded Rice; bit 1: LPC (mode 10); bit 2: partitioned Rice (coding 36); bits 3..7 refused |
| Sample rate | 4 | Positive |
| Channels | 2 | 1 through 32 |
| Layout | 2 | 0, unspecified |
| Total frames | 8 | Per-channel sample count |

An empty stream has zero frames and no blocks. No synthetic video is required.
Integer PCM with smaller effective depths is supplied sign-extended as i32;
original WAV metadata and packed PCM file bytes are outside this interface.
Binary32 samples are supplied as i32 bit containers, preserving NaNs, infinities,
subnormals and signed zero. There is no floating-point arithmetic.

## Blocks

Each block has first frame u64, frame count u32 (1..4096), payload length u32,
and payload IEEE CRC32 u32 (reflected polynomial 0xedb88320, initial/final XOR
0xffffffff). The checksum detects accidental corruption, not malicious edits.
Block ranges must cover the stream consecutively without gaps or overlap.
A block has no external dependencies. Truncation and trailing bytes are errors.

Payload starts with transform u8: 0 independent channels, 1 reversible stereo
mid-side (integer format only). For each channel, a u32 record length precedes
its record. There are exactly as many records as channels.

A record is mode u8, width u8, lag u8, residual coding u8, signed i64 base,
then residual values. Widths are bounded by 35. Mode 0 requires width 32;
mode 8 requires width 33. Residual coding 0 is fixed-width packing: least
significant bit first, contiguous across values, zero final padding, exact byte
length ceil(frames*width/8).

Residual coding 36 selects partitioned Rice and requires mandatory feature bit 2.
Its data starts with partition order p (u8, 1..6; frame_count >= 2^p), then 2^p
parameter bytes k_i (each < width), then one contiguous LSB-first bitstream. In
it, partition i covers values [floor(i*F/2^p), floor((i+1)*F/2^p)) for frame
count F, each value coded exactly as single-parameter Rice below with k=k_i,
including the 31-zero escape. The same exact-count, padding, overflow and
"not larger than fixed-width packing" rules apply to the whole data field,
parameter bytes included. It shares Rice's mode and format restrictions.

Residual coding 1..35 selects bounded Rice with parameter k=coding-1. It requires
mandatory stream feature bit 0, a nonzero prediction mode and 0 <= k < width.
For each unsigned mapped value v, q=v>>k. For q<31, store q zero bits, one bit,
then the low k bits of v. For q>=31, store exactly 31 zero bits, one bit, then
the complete width-bit value v. Escape values whose quotient was less than 31
are noncanonical and refused. Bit fields are least significant bit first. A
32nd zero in a unary prefix is an immediate error. Every recovered value must
fit width bits. Exactly frame_count values are required; trailing bytes and
nonzero final padding are refused. Rice data must not exceed the corresponding
fixed-width byte length. Thus the existing geometry-based payload bound holds.
Unknown coding values, undeclared Rice, Rice on mode 0, and Rice on binary32
are refused. Previously written feature-zero streams remain valid. Earlier
decoders that do not support Rice refuse its mandatory feature bit.
The standalone decode_block API understands all known residual coding; stream
and seek adapters additionally enforce the enclosing feature declaration.

| Mode | Interpretation |
|---|---|
| 0 | Original i32 bits, base 0 |
| 1 | Unsigned sample-minus-base (observed minimum), SSE |
| 2 | Previous sample prediction, TRP |
| 3 | 2*previous - previous-previous, TRP |
| 4 | Same-channel sample at lag 1..64, TRP recurrence |
| 5 | Channel zero at same frame, AADC anchor |
| 6 | Channel zero delayed by lag 0..32, PSDR |
| 7 | Negative channel zero delayed by lag 0..32, PSDR |
| 8 | Signed values with no predictor (also widened stereo side) |
| 9 | SSE unsigned offset values shifted left by lag 1..32 |
| 10 | Quantised linear prediction of order lag 1..32, TRP-4 (feature bit 1) |

Mode 10 inserts parameters between base and residual data: shift u8 (0..15),
coefficient precision P u8 (1..16), wasted bits W u8 (0..32), then lag
coefficients zigzag-packed at P bits (fixed-width packing rules, zero padding).
Decoded coefficients therefore satisfy |c| <= 2^15. Residuals are zigzag. The
decoder reconstructs a reduced plane y and outputs x = y * 2^W (checked; the
product must fit the plane bounds). Base is y[0]'s prediction and must fit the
plane bounds. y[n] = r[n] + p[n] where p[0] = base; p[n] = y[n-1] for
0 < n < lag; otherwise p[n] = floor(sum_{i<lag} c_i * y[n-1-i] / 2^shift)
(arithmetic right shift). With |y| <= 2^32 the sum is below 2^53, so i64
arithmetic cannot overflow. Mode 10 is refused without feature bit 1, in
channel-zero-independent form only (it uses no anchor), and for binary32.
Encoders derive coefficients with Welch-windowed autocorrelation and
Levinson-Durbin in IEEE binary64 using only basic arithmetic and rounding; the
quantised coefficients are stored, so decoders never repeat that analysis.

Except modes 0, 1 and 9, packed values use zigzag: nonnegative r maps to 2*r;
negative r maps to -2*r-1. Base is zero except for modes 1 and 9, whose bases must
fit the decoded plane bounds (including the widened stereo side). Mode 9
requires width+lag <= 33 and reconstructs base + (packed_value << lag).
This additive record mode is refused by decoders that only support modes 0..8. Modes 5..7 are forbidden in channel zero. Missing history predicts
zero; gradient with one preceding sample predicts that sample. All prediction
and correction arithmetic is signed i64. Valid decoded planes fit i32 except
the stereo side plane, bounded to [-4294967295,4294967295]. Overflow is refusal.
Mode 0 alone is permitted for the binary32 format.

Stereo forward: D=L-R; M=R+floor(D/2). Stored channels are M,D. Inverse:
R=M-floor(D/2); L=R+D. Floor means Euclidean division by positive two.
All final samples must fit i32. Anchor references use transformed channel zero,
so dependency depth is at most one. No cycles or previous-block state exist.

## Resource contract and arbitration

The caller supplies maximum encoded bytes and total interleaved output samples.
Before payload allocation, a stream block's payload length must not exceed
1 + channels * (16 + L + ceil(frame_count * 35 / 8)), the largest legal
collection of packed records at that geometry, where L is 67 (mode 10's
3 parameter bytes and 32 coefficients of 16 bits) when feature bit 1 is
declared and 0 otherwise. `decode_block` assumes every known feature. Oversized declared lengths are refused even
if they fit a broader stream byte budget.
The parser validates counts and block geometry before reconstruction, grows
stream output only after validating each block, and bounds block payload bytes.
`decode_block` provides independent block reconstruction for external scheduling.
The incremental `stream::Encoder` and `stream::Decoder` retain one block at a
time and accept standard Write/Read sources. `next_block` yields its source frame
identity only after checksum and arithmetic validation. I/O errors poison the
instance; partial encoded output must be discarded. `finish` verifies total
frames and flushes writes. The whole-stream convenience API retains the output;
it is not a playback lane.
There is no persisted seek index yet. `seek::IndexedDecoder` builds a bounded
in-memory offset index by scanning framing. Opening validates source coverage,
file lengths and entry budgets; selected block reads then validate checksum and
reconstruction. Seeking has no dependency on earlier payload validity. Index
entries are not trusted from an external file or caller-supplied offset table.
`parallel::encode_pcm` serialises independently verified blocks in canonical
source order and emits this same version-1 stream, without worker metadata or
runtime scheduling decisions in the bitstream.

Candidates compete on complete record bytes plus a configurable integer penalty
per estimated operation. Raw is always admitted. Ties retain the earlier,
simpler candidate. Stereo transformed payloads compete on complete payload bytes.
No calibrated cycles, memory or latency model is claimed. Default promotion,
fixed-point gain/filter predictors, general Golomb coding and calibrated named
profiles remain subject to measured qualification. Rice, partitioned Rice, LPC and
adaptive segmentation are opt-in and do not change the existing default profile.
`Options::archival()` (CLI `--profile archival`) is an experimental preset
enabling all four with 4096-frame source blocks. Arbitration retains the three
cheapest candidates by single-parameter cost for a partitioned-Rice pass.

Adaptive encoding considers binary subdivisions only when a preliminary observed
range-width estimate suggests savings. Bisection is bounded to depth three, at
most eight leaves, and does not split a leaf smaller than 256 frames (minimum
new child 128). The final partial source block may be smaller. Full candidate
payloads compete including every additional 20-byte block header. A split must
be strictly smaller or the original block wins. Nonzero operation penalties
bypass adaptive splitting until a calibrated split decode-cost model exists.
These remain ordinary independent blocks, with no new decoder representation or
adaptive-search obligation. Each parallel work unit retains one source range,
may return multiple validated leaves, and must exactly cover that range before
any of its results are incorporated. A final stream's frame ordering is identical
to serial encoding with the same source block limit and options.


## Asynchronous execution and presentation adapters

`audio::lane` executes this same decoder on a dedicated thread with bounded slots
and caller-specified wait deadlines. Scheduling decisions do not change normative
bytes, arithmetic, source ranges or reconstruction. Queue cancellation abandons
unconsumed output; callers must not treat cancellation as successful validation.

`audio::clock` treats a source frame index as an exact rational time. With sample
rate S, video seconds-per-tick N/D and audio origin O (integer video ticks), frame
F has position O + F*D/(S*N). The timestamp API returns whole ticks plus the exact
remainder over S*N. Integer tick T maps to floor or ceil((T-O)*N*S/D), selected
explicitly by the caller. T before O is refused. Calculations use u128
intermediates with checked u64 outputs; this is scheduling metadata, not PCM
arithmetic. These adapters introduce no new fields or mandatory feature bits.
