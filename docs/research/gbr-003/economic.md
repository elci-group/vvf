# GBR-003 economic and environmental account, 14 December 2026

Experimental profile only. This account uses CPU times already filed for Phase A, Phase B, Phase C, the native UHD comparison, and the temporal benchmark. No new timing was taken. No power or energy counter was read. No model was called. Paid inference stays suspended. Phase D stays blocked. Nothing here admits output. Gate G10 stays open. Gate G5 stays open. Gate G3 stays open. Suspension condition 4 stays open. The inference ceiling stays absent.

A megapixel in the Phase A column is 1,000,000 pixels. A timeline minute at 24 fps is 1,440 frames. A timeline hour is 86,400 frames. Repeating one frame's median across those frames is arithmetic. It is not a measured playback session.

## Denominator

§15 defines the denominator as admitted work that displaces native computation. The admitted total is 0 pixels, 0 frames, 0 CPU-seconds, and 0 GPU-seconds. Every ratio that divides by admitted displacement is undefined: cost per admitted programme, per verified-and-admitted megapixel, per displaced CPU-second, and per displaced GPU-second.

The synthetic programmes ran. Their CPU time is a cost of producing the fixture. It has not been subtracted from a native decode, because no programme was admitted against native content. The planner's catalogue for interview tick 0 is empty. Hypothesis H6 stays unsupported.

G10 asks for an acceptable economic and environmental cost of admitted work. The ledger that gate reads is empty. G10 stays open.

## Synthetic execution, Phase A

Phase A remains the execution baseline. The monolithic release medians and the published milliseconds per megapixel are:

| Frame | Median | ms / megapixel |
| --- | ---: | ---: |
| 1024² | 0.169 ms | 0.162 |
| 2048² | 0.753 ms | 0.180 |
| 3840×2160 | 1.771 ms | 0.214 |
| 4096² | 15.86 ms | 0.945 |

The per-megapixel column is the raw median divided by `pixels / 1,000,000`, in milliseconds, then rounded. Raw medians in [phase-a.json](phase-a.json) are 169,431.5 ns, 753,204.5 ns, 1,771,261.5 ns, and 15,856,453.5 ns. The 4096² cost per pixel is 5.3× the 2048² cost. Phase B's execute samples are a different process and are not this baseline.

CPU time to repeat the UHD median for a 24 fps timeline, using 1,771,261.5 ns:

| Span | Frames | CPU time |
| --- | ---: | ---: |
| One frame | 1 | 1.771 ms |
| One timeline minute | 1,440 | 2.551 s |
| One timeline hour | 86,400 | 153.037 s |

A 4096² frame holds 16,777,216 / 8,294,400 = 2.0227 UHD frames of pixels. Spreading the 4096² median across the pixels of one UHD frame gives 7.839 ms. The direct UHD measurement is 1.771 ms. The difference is the same per-pixel cliff.

These seconds are CPU time spent on the periodic fixture. They are not seconds removed from the interview decode.

## Smaller documents, higher local CPU

On the Phase C paired samples the discriminating periodic tile is the smaller document and the slower execution. At UHD the paired R1 median is 1.862 ms and the tile median is 7.840 ms. That pair is not a replacement for the Phase A baseline. On this fixture the byte saving is a CPU cost.

The temporal span medians include every delivery copy. A constant 256² programme of 64 frames is 2,639 bytes at 0.730 ms for 4,194,304 pixels, 0.174 ms per megapixel of the span, with frame 0 offered at 0.255 ms. A 1024² tile across 16 frames is 803 bytes at 5.458 ms for 16,777,216 pixels of span, 0.325 ms per megapixel, with frame 0 offered at 0.618 ms. Both totals are synthetic and unadmitted.

## Native decode already filed

These rows are native cost. GBR removed none of them.

| Source | Per frame | Wall per timeline minute |
| --- | ---: | ---: |
| This host, serial tick 0, median 11,355,423,087 ns | 11.355 s | 16,352 s (4.542 h) |
| This host, frames 0..8, span median divided by eight | 1.792 s | 2,580 s |
| WEFT W1 path A, 105.4 s over 128 frames, published | 0.823 s | 1,186 s |
| ELIM-001 P1a, 2.70 s over 128 frames, published | 21.1 ms | 30.4 s |
| ELIM-001 P1a, 51.4 fps, published | 19.5 ms | 28.0 s |

The tick-0 row prices a fresh one-frame call, brick open included. The span row divides one eight-frame median by eight; that quotient is not a per-frame median. The two ELIM rows differ because 128 / 2.70 s is 47.4 fps, while 51.4 fps is the other published rate. ELIM-001 does not name the CPU. WEFT W1 names this CPU model for its own protocol. None of these rows was re-run.

Side by side, the synthetic UHD median is 1.771 ms and the serial interview frame is 11.355 s. They are different jobs. The synthetic time does not reduce the interview time.

## Verification CPU time

`verify` remains V2 and was timed at 64² and 256². The medians are 0.340 ms and 9.195 ms. The oracle is most of both totals. Those two samples are not scaled to UHD. From 512² upward the per-pixel oracle stays off.

The stable large digest sample is the 4096² encoder-side SHA-256 median, 33.714 ms for 50,331,648 bytes, 1.49 GB/s, as filed in Phase B. That hash is not `verify`, and V3 is not the production check. G3 stays open.

## Energy, network, and money

| Category | What is on file |
| --- | --- |
| Local CPU time | The medians above |
| Local CPU energy | Unrecorded. Thermal zone 0 was logged. No joule, RAPL, or powercap sample is in the JSON files |
| Local GPU energy | Unrecorded. No GPU reconstruction was run |
| Verification energy | Unrecorded. The verification rows above are CPU time |
| Network cost | Unrecorded. GBR-003 issued no request |
| Inference energy | Unknown. No provider figure is on file, and this account states no energy model |
| Data-centre overhead | Unknown |
| Currency | Unrecorded. No price is named |
| Failed, expired, and duplicate requests | Empty sample. No GBR-003 request was issued |
| Programme-cache reuse | No hit counter. The Phase A cache-aware variants were slower than the monolithic 4096² programme |

A client-side joule figure would still leave system energy unknown while provider energy is unknown. The client-side joule figure is itself unrecorded, so there is no local energy saving on the ledger.

## What this leaves open

G10 stays open because admitted displacement is zero and every energy term is unrecorded. G5 stays open for the same empty subtraction. Playback improvement is G11 and is unmeasured. Phase D stays blocked. Nothing in this account authorises an external model call.
