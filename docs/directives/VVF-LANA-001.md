# VVF-LANA-001 — Local Area Network Acceleration

**Organisation:** ViCo Labs. **Programme:** VVF Experimental Decoder Research.
**Classification:** Experimental, opt-in. **Revision:** 1.10. **Date:** 15 December 2026.
**Status:** **Not admitted.** The control plane, an execution ledger, a
bounded reconstruction check, a witness inspection, a brick clock, a
structural programme check, and a samples-coded window clock are implemented
in the isolated crate `crates/vvf-lana`. It is not a workspace member and
opens no sockets.
`reconstruct` calls `vvf-decoder` on a field of at most 64×64 and four frames.
`brick` times one constant brick through `vvf-container` and `vvf-decoder`.
`structure` compares a private programme with the host field and does not
call the decoder. `samples` times expansion of a samples-coded window
separately from the paint, checks the file trailer without expanding it, and
times a direct frame decode beside the raw-gate expansion.
`vvf-decoder` does not call this crate. No speedup has been measured.
Revision 1.4 records the brick clock. Revision 1.5 records the structural
quote. Revision 1.6 records the samples split. Revision 1.7 records how that
expansion grows, and that a matching trailer does not admit the picture.
Revision 1.8 records that the direct decode is the same order as the raw-gate
expansion. Skipping that programme does not remove the cost.
Revision 1.9 records that a last-frame request on this one-segment window
still walks all eight frames. Revision 1.10 keeps that open segment with
the host and offers only later segments, each starting at its own key.
**Related:** [VVF-GBR-002](VVF-GBR-002.md), [VVF-DX](VVF-DX.md), [AFRO](../afro.md).

## Mandate

LANA offers the existing deterministic reconstruction implementation to other
machines on the local network: laptops, desktops, phones, and other consented
appliances. It is the deterministic counterpart of GBR. GBR spends external
model inference. LANA spends unused local compute. Neither is a dependency of
the canonical decoder.

`drive` finishes a caller-described queue and subtracts transfer, verification,
retention, orchestration, and duplicate work from the claimed saving. A
positive result is not a measurement of a machine, a network, or a VVF file.
`reconstruct` makes that comparison for one synthetic field: it runs the
canonical decoder, returns the pixels or a private programme, checks the
return by decoding again, and gives the visit counts and byte lengths to
`drive`. LANA stays proposed until the same comparison is made on a real
reconstruction whose admitted saving exceeds those costs.

## Independence

> External computation may remove an outstanding reconstruction obligation
> only by delivering work that the local verifier has already checked. An
> offer, a transfer, a disconnection, or an expected device is never a reason
> to defer that obligation.

Native CPU and GPU keep walking the queue from the earliest eligible block.
If a block is already admitted, they skip it. If LANA or GBR produces nothing,
they reconstruct it. Disabling every participant does not stall or fail that
walk. Delegated verification (`LANA-V`) does not remove reconstruction.
Whichever admissible reconstruction is published first wins; the other result
is a duplicate and is not applied again.

Reverse scheduling changes which eligible block is offered. It does not change
predecessor edges. A block whose predecessors are still open is not offered
and is not claimed.

## What the crate decides

| Piece | Role |
| --- | --- |
| `schedule` | Forward native claims, far-to-near external candidates, first publication wins |
| `legology` | Among that far-to-near order, keep a block only when its return saves enough work per payload byte |
| `rev` | Authenticated participation, consent, cancellation, thermal headroom, and quota |
| `admit` | Fidelity, integrity, deadline, and resource cost, using local evidence |
| `bandwidth` | Raw RGB8 return bits. Protocol overhead and outbound descriptors are excluded |
| `hypothetical` | Caller-supplied rates and one efficiency factor. Not a benchmark |
| `orchestrator` | One queue, the four sources, and the rules above |
| `drive` | Finish the queue. Native steps are not delayed by offers. The ledger uses the units it is given |
| `reconstruct` | Canonical decode of a bounded constant or linear field, private LANA-R and LANA-P payloads, the local re-decode, and a witness that is exact only when every sample is inspected |
| `brick` | Wall time of one constant brick through the native container and `Decoder::decode_sequence` |
| `structure` | LANA-P compared with the host field by its header and colour law. The output buffer is priced separately |
| `samples` | Samples-coded window. Expansion into raw gates is timed apart from the later paint. The file trailer is checked without that expansion and does not admit the picture. A direct decode that skips the raw-gate programme is timed beside that expansion and is the same order. A last-frame request on the one-segment window still walks every frame from the key |
| `horizon` | The segment that contains the host cursor stays with the host. Later segments, each starting at a key, are the only offers. The split does not admit the picture |

The four sources are native CPU, native GPU, LANA, and GBR. AFRO remains the
native frame orchestrator in `vvf-execution`. This crate does not import it.
Rev here is availability supplied by the host, not a sensor driver.

Returned forms:

| Code | Return | Reconstruction effect |
| --- | --- | --- |
| LANA-R | Reconstructed pixels | Can remove the block after admission |
| LANA-P | Compact reconstruction programme | Can remove the block after admission |
| LANA-I | Indices and intermediate state | Can remove the block after admission |
| LANA-C | Corrective indices | Approximate contract only |
| LANA-V | Delegated verification | Records verification only, and only when the trust policy allows it |

An offer is bound to the form Legology selected. A different form on that
offer is rejected. A result that arrives with no offer is still eligible if
the local checks pass, which covers a result already on the wire when the
canonical chain takes the block.

Participation requires authentication and consent. Discovery does not.
Cancellation drops that device's offers. A thermal floor stops new offers.
A result already offered can still be admitted. Quota and headroom are
caller-supplied. This crate does not read temperatures or discover peers.
The experimental transport remains `vvf-network` under [VVF-DX](VVF-DX.md).

## Illustrative arithmetic

These figures are produced by `hypothetical::illustrative_household` from
fixed inputs. They are not timings.

Native 10 fps is kept in full. Desktop 12, laptop 6, phone 3, and GBR 2 are
summed and multiplied by the supplied efficiency of 75%. The product is
27.250 fps, which is 2.725× the native rate and rounds to 2.73×. The 24 fps
line is crossed only while those external inputs and that efficiency are
present. Removing the external contributions leaves 10 fps.

An RGB8 3840×2160 frame is 24,883,200 bytes. At 24 fps the raw return stream,
with no protocol overhead, is:

| Remote share | Exact payload | Published rounding |
| ---: | ---: | --- |
| 5% | 238,878,720 bit/s | 239 Mbit/s |
| 10% | 477,757,440 bit/s | 478 Mbit/s |
| 20% | 955,514,880 bit/s | 956 Mbit/s |
| 50% | 2,388,787,200 bit/s | 2.39 Gbit/s |
| 100% | 4,777,574,400 bit/s | 4.78 Gbit/s |

## Bounds

One queue holds at most 4,096 blocks, and each block has at most 16
predecessors. Duplicate predecessors and cycles are rejected. A reconstruction
job has edges of at most 64, at most four frames, and at most 4,096 samples.
The crate forbids unsafe code. It path-depends on `vvf-core`, `vvf-container`,
and `vvf-decoder`, and does not enable that decoder's `mesut` or `acceleration`
features.

```sh
cargo test --offline --manifest-path crates/vvf-lana/Cargo.toml
cargo clippy --offline --manifest-path crates/vvf-lana/Cargo.toml --all-targets -- -D warnings
```

## Reconstruction check

`reconstruct` accepts a constant or linear field. It builds a field-only
programme and calls `vvf_decoder::Decoder::decode_frame`. LANA-R is `LANAR`,
version 1, width, height and frame count as little-endian `u16`, then the
RGB8 samples. LANA-P is `LANAP`, the same prefix, a kind byte, and the
constant or linear colours. The timebase is not in the payload. The executor
rebuilds the programme at 1/24. Neither layout is a VVF bitstream.

The check decodes the original field again. For LANA-P it also decodes the
programme in the payload, then compares every sample. Visit counts are output
samples. The claimed saving is the native sample count. The check's cost is
that re-decode plus the comparison, and for LANA-P the payload decode as well.

An 8×8 constant frame has 64 samples and 192 raw sample bytes. Its LANA-P
payload is 16 bytes. Its LANA-R payload is 204 bytes. With one work unit per
payload byte, `drive` admits the frame from the programme return:
verification is 192, transfer is 16, retention is 16, orchestration is 2, and
avoided work is 64. `savings_exceed_cost` is false. The pixel return costs
128 visits to check and transfers 204 bytes, against the same 64. Changing
one programme colour makes the fidelity flag false. `drive` rejects that
return, charges the 192-visit check, and the canonical chain finishes the
frame. An unreadable payload still pays for the original 64-sample decode.

`price` refuses a check whose decode visits are below the native sample
count. A check that skipped the re-decode because the host already held the
picture would report a saving this experiment does not have.

This run is the canonical decoder on a synthetic field. It is not a timing of
a VVF file, a household, or a 4K frame.

## Verification room

On that admitted programme return the ledger is 192 verification + 16 transfer
+ 16 retention + 2 orchestration. The sum is 226. Against 64 avoided visits
the net is −162. The costs other than verification are 34, so verification
must be 29 visits or fewer before the net is positive. Zero is not a gain, so
30 visits is not enough.

`inspect` reads samples from the payload and from the local gate. It does not
call `Decoder::decode_frame`. Fidelity is set only when the inspected count
equals the field. Covering all 64 samples is exact for this field and still
costs 64 visits, which is outside the room of 30. Covering 29 samples is
inside the room, the matching witness does not set fidelity, and `drive`
rejects it. The canonical chain then spends the 64 native visits. A changed
pixel outside those 29 still matches the witness.

The 16-byte programme is 12 times smaller than the 192 raw sample bytes.
That is 176 fewer bytes on this field. The size advantage does not enter the
room left for an exact check.

A second caller-supplied illustration keeps native 10 fps and applies 75%
efficiency to one external pool of 54 fps. The effective rate is 50.500 fps,
5.05× native, 26.500 fps above 24 fps. Removing the external pool leaves
10 fps. The 2.73× household above is unchanged. Neither figure is a timing.

## Brick clock

A 64×64 constant tile over 8 frames is a legal plan edge and window.
`vvf_container::encode` writes 65,572 bytes: a 32-byte header, a 4-byte CRC,
and 16 bytes for each of the 4,096 pixel gates. The window is 32,768 samples,
98,304 raw RGB8 bytes.

`brick::time_constant_brick` parses that file and times
`Decoder::decode_sequence`. The clock is `Instant`. Hardware counters are not
read. Native and replay alternate which one runs first. Each figure below is
the median of 31 warm observations. Compare walks two distinct decodes.
Replay is one decode plus a compare of every sample.

Two consecutive release runs of that test:

| Run | Native | Native spread | Replay | Replay spread | Compare | Net |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 111,831 ns | 24,602 ns | 119,345 ns | 46,185 ns | 6,326 ns | −7,514 ns |
| Second | 92,700 ns | 19,836 ns | 99,415 ns | 13,719 ns | 6,009 ns | −6,715 ns |

The median gap is about the compare. The two runs do not agree on the
absolute decode time. Neither run resolves a gain: the net is negative, and
it is smaller than the spread of the observations. With transfer and
orchestration priced at zero, `drive` admits the brick and
`savings_exceed_cost` is false.

This is a constant field through the native scene container. It is not a
samples-coded brick, a 4K file, or a household.

## Structural equivalence

`structure::equate` reads a LANA-P payload and compares its dimensions and
colour law with the host field. It does not call `Decoder` and it does not
walk samples. A match restates the field the host already holds. A whole-field
constant programme is 16 bytes, for an 8×8 frame and for a 4096×4096 frame.
A linear programme is 19 bytes. A changed colour parses and does not match.
A pixel payload, a truncated payload, an unknown kind, and a trailing byte
do not parse.

The output buffer stays in the quote. `quote_pixels` refuses a positive
native term paired with a zero paint. Examined payload bytes are not sample
visits and are not added into the quote. In sample visits the 8×8 constant
field is native 64 and finalise 64, with verify, transfer, and overhead at
0. The net is 0. Zero is not a saving.

The native scene length model is 36 bytes of framing plus 16 bytes for each
pixel's constant gate. A 4096×4096 constant frame is 16,777,216 gates,
268,435,492 container bytes, and 50,331,648 raw RGB8 bytes. That file was
not encoded or timed. The structural check is still 16 bytes. Painting still
scales with the sample count: the same quote with finalise equal to
16,777,216 has net 0.

On the 64×64×8 brick, finalise is the native decode median from the same
call and verify is the median of 31 warm structural comparisons. Transfer
and overhead are zero. Two consecutive release runs:

| Run | Structural median | Structural spread | Native median in that call | Native spread |
| --- | ---: | ---: | ---: | ---: |
| First | 23 ns | 28 ns | 65,324 ns | 46,576 ns |
| Second | 22 ns | 27 ns | 71,243 ns | 240,653 ns |

The structural spread is wider than the structural median, so those
nanoseconds are not a resolved cost. They sit below the native median of the
same call. The quote net is −23 ns and −22 ns. `saving` is false. A changed
colour on that payload parses, does not match, and does not save. The native
medians in this table are not a replacement for the brick-clock table above.

## Samples-coded window

The same 64×64×8 geometry, encoded with `encode_samples_exact` and read back
with `parse_scene`. The parse expands the file into one raw gate per pixel.
`decode_sequence` then paints those samples. Both medians include the
allocations those calls make. The native figure is the sum of the two
medians, not a median of combined observations. Hardware counters are not read.

A flat window of colour `[12, 34, 56]` is 229 bytes. A lattice, whose colour
depends on x, y, and the frame, is 456 bytes. The raw window is 98,304 bytes.
The constant-gate scene for this geometry remains 65,572 bytes. The samples
file does not parse as LANA-P.

Two consecutive release runs, 31 warm observations, expansion and paint
alternating:

| Run | Pattern | Expansion | Expansion spread | Paint | Paint spread | Sum of medians |
| --- | --- | ---: | ---: | ---: | ---: | ---: |
| First | Flat | 4,653,729 ns | 106,844 ns | 87,394 ns | 24,852 ns | 4,741,123 ns |
| Second | Flat | 4,657,174 ns | 244,883 ns | 88,525 ns | 12,672 ns | 4,745,699 ns |
| First | Lattice | 4,672,740 ns | 175,991 ns | 87,376 ns | 16,075 ns | 4,760,116 ns |
| Second | Lattice | 4,678,330 ns | 4,008,214 ns | 89,547 ns | 28,612 ns | 4,767,877 ns |

On the flat window the expansion median is about 53 times the paint median,
and the gap is larger than the combined spread. The lattice medians sit next
to the flat medians. The second lattice expansion series has a wide spread.
The paint median is the same order as the constant-brick decode. The
expansion is the added stage. A smaller file is not a faster reconstruction:
229 bytes expand in about 4.7 ms, and the 65,572-byte constant-gate scene
decodes in about a tenth of a millisecond on the earlier clock.

`quote_reexpand` sets verify to the expansion and finalise to the paint.
With transfer and overhead at zero the net is 0. Zero is not a saving.
Checking the file by expanding it again repeats the expensive stage.

## Expansion and the file trailer

Flat windows of 8 frames at three edges, same encoder and the same clock.
Coded sizes are 87, 116, and 229 bytes. Raw samples are 2,048, 8,192, and
32,768. Two consecutive release runs:

| Run | Edge | Expansion | Expansion spread | Per sample | Paint | Paint spread |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 16 | 752,028 ns | 45,571 ns | 367 ns | 17,658 ns | 7,253 ns |
| Second | 16 | 368,343 ns | 457,305 ns | 179 ns | 10,269 ns | 14,828 ns |
| First | 32 | 1,230,572 ns | 1,368,988 ns | 150 ns | 32,594 ns | 48,597 ns |
| Second | 32 | 1,230,893 ns | 1,253,610 ns | 150 ns | 33,376 ns | 72,952 ns |
| First | 64 | 4,740,123 ns | 3,843,161 ns | 144 ns | 92,632 ns | 145,716 ns |
| Second | 64 | 4,747,567 ns | 4,747,644 ns | 144 ns | 100,510 ns | 112,168 ns |

The 16-edge medians do not agree. The 32-edge and 64-edge expansion medians
do. From 8,192 samples to 32,768 the expansion median grows 3.85× and 3.86×
while the sample count grows 4×. The spreads are as wide as those medians, so
this is not a resolved curve. It is not a sublinear verification result. The
64-edge medians sit next to the flat row above, with wider spreads. That
earlier table is unchanged.

`file_checksum` checks the IEEE CRC-32 trailer and does not call `parse_scene`.
A matching trailer on the 229-byte file took 988 ns and 1,948 ns in the same
two runs (spreads 56 ns and 76 ns). Those two medians do not agree. Both are
below the expansion medians. `admits` stays false when the trailer matches
and when a payload byte has been changed. The trailer can reject a damaged
file. It does not reconstruct a sample.

## Direct decode beside the gate programme

The flat 64×64×8 window again: 229 bytes, samples mode 1. `account_coded_parse`
reports framing, the checksum taken inside that parse, the raw-gate expansion,
and field validation. `decode_samples_range` emits each frame and does not
retain it. One discarded call precedes each series. The two calls alternate
which one runs first. Hardware counters are not read. Each figure below is the
median of that component. Their sum is not a median of one combined observation.

Two consecutive release runs, 31 warm observations:

| Run | Framing | Framing spread | Checksum | Checksum spread | Gate | Gate spread | Validate | Validate spread | Stream | Stream spread |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| First | 134 ns | 370 ns | 700 ns | 1,095 ns | 4,692,506 ns | 5,237,517 ns | 20,039 ns | 43,637 ns | 4,952,073 ns | 7,372,606 ns |
| Second | 27 ns | 378 ns | 616 ns | 1,169 ns | 4,548,111 ns | 5,872,674 ns | 19,579 ns | 55,229 ns | 4,810,055 ns | 5,670,331 ns |

The framing medians do not agree, and each spread is wider than its median.
The in-parse checksum sits near 0.6 µs and 0.7 µs. That is a different clock
from the standalone trailer medians above, 988 ns and 1,948 ns. Those two
records stay separate. Field validation sits near 20 µs in both runs.

The gate medians sit next to the flat expansion row: about 4.55 ms and about
4.69 ms. The direct decode sits next to them: about 4.81 ms and about 4.95 ms.
On both series the spread is wider than the median, so these are not resolved
single costs. The expansion and paint table above is unchanged.

The direct decode still walks every sample. Skipping the per-pixel raw-gate
programme leaves a cost of the same order. The stream does not retain frames.
A retained copy would add work on the order of the paint measured above.
Repeating the direct decode as a check spends that walk again. Doing the work
twice has a net of zero. Neither path admits the picture.

## The last frame of one segment

The same flat window: 229 bytes, samples mode 1, one key, and that key is
frame 0. `decode_samples_range` asked for the last frame walks every frame
from the key. It decoded 8 frames and emitted 1. The seven frames before the
request are the prefix. `admits` stays false.

Two consecutive release runs, 31 warm observations, the full window and the
last frame alternating:

| Run | Full window | Full spread | Last frame | Last-frame spread |
| --- | ---: | ---: | ---: | ---: |
| First | 4,787,476 ns | 892,905 ns | 4,792,433 ns | 216,035 ns |
| Second | 4,803,016 ns | 110,997 ns | 4,795,926 ns | 287,048 ns |

The four medians sit between 4.79 ms and 4.80 ms. They sit next to the
direct-decode row above. That row is unchanged. The first full series has a
wider spread. Within each run the gap between the full window and the last
frame is about 5 µs and about 7 µs, and each gap sits inside that run's
combined spread. The last-frame request is not a shorter reconstruction.

The range decoder starts at the key that covers the requested frame. On this
file that key is the first frame, so a one-frame witness pays for the
segment. Repeating the walk to check a returned frame spends the segment
again.

## Untouched segments

The host keeps the segment that contains its cursor. A frame in that segment
is reached from the segment's key. LANA is offered only later segments. Each
of those starts at a key the host has not entered, so the decode restarts
there and does not walk the host segment. The two ranges do not overlap. A
returned segment is still not an admitted picture.

An 8-frame flat window with a forced key every four frames has keys at 0 and
4. With the cursor in the first segment, the host range is frames 0..4 and
the offer is frames 4..8. Decoding the offer starts at key 4 and decodes 4
frames. Decoding the host range starts at key 0 and decodes 4 frames. Both
ranges emit the flat colour `[12, 34, 56]`. A request that starts at frame 5
does not start at that segment's key and is refused.

Once the cursor enters the second segment, the offer list is empty. That
segment is the host's immediate work.

The same flat colour with no forced key is one segment, key 0. Its horizon
is empty. That is the shape of the window whose last frame still walks all
eight frames. There is no untouched segment to offer.

This split does not move bytes onto a network. If a horizon return never
arrives, the host continues when its cursor reaches that segment. LANA-I, a
physical network, and production admission are not in this revision.

## Not in this crate

- Sockets, discovery packets, certificates, or a change to `vvf-network`.
- A decoder, encoder, or bitstream change. LANA-C and LANA-V are not executed here.
- A claim that a household reaches 27.25 fps, or that any device saved energy.
- Admission into the default playback path.

**End of directive — VVF-LANA-001.**
