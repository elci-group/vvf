# GBR-003 Phase C: experimental IR2, 14 December 2026

Experimental profile only. IR2 is a bounded executor beside R1. `parse_candidate` rejects its JSON. `verification::verify` is still the V2 canonical decode. Nothing here admits output, raises `Task::pixels`, or calls a model. Paid inference stays suspended. Gate G3 stays open. Suspension condition 4 stays open: every frame below is synthetic. One sealed interview frame is measured in [native-uhd.md](native-uhd.md).

Phase A remains the published execution baseline (1024² 0.169 ms, 2048² 0.753 ms, UHD 1.771 ms, 4096² 15.86 ms). The R1 samples in this file are the paired control for IR2, taken in the same process.

Machine: Intel Core 5 120U. L1 data 48 KiB, L1 instruction 32 KiB, L2 1280 KiB, L3 12288 KiB. Thermal zone 0 was 70.0 °C at the start and 74.0 °C at the end. Release build, 3 warm-ups, 30 iterations. Median is the mean of the two central samples. p95 is nearest-rank, so N=30 selects sorted index 28. Exactness was checked once before each timed loop. Samples are in [phase-c.json](phase-c.json).

`plan_ns` on the native rows is one `vvf_compiler::compile` call. It is a single shot. The decode columns are the 30-iteration `Decoder::decode_frame` loop. `encode_coded` may re-plan; its byte count is one call.

## What IR2 is

The programme is `{width, height, frames, ops}` with the §7 operations: `affine_field`, `ramp_2d`, `periodic_field`, `repeat`, `repeat_2d`, `copy_rect`, `copy_strided`, `patch`, `temporal_copy`, `subprogram`. Execution accepts 1 to 64 frames and retains one frame. Discovery still accepts one or two frames. A temporal ramp, measured after this file, repaints the retained frame once per index. See [temporal-ramp.md](temporal-ramp.md). A motion-linked copy, measured after this file, samples a scratch of frame 0. See [temporal-shift.md](temporal-shift.md). Nested subprograms are rejected. The store cap is `2 * pixels * frames`, independent of the JSON length. Coverage must be complete. Patch may overwrite. Channel arithmetic is checked `i64` into `u8`.

Discovery is a deterministic classifier. It emits every exact programme it knows and sorts them by JSON length. It is exhaustive over those classes. High-entropy frames produce an empty list. Above 4,096 unstructured pixels the R1 span document is left unmaterialised.

A lone `periodic_field` is recorded as non-discriminating. The discriminating periodic programme is a ramp of the `min(256, side)` tile plus `repeat_2d` when the frame extends past that tile. The repeat uses modulo, so 3840×2160 and 320×300 are legal.

## Programme size

R1 bytes are the candidate JSON. The periodic rows use `periodic::candidate`, so 1024², 2048² and 4096² match the Phase A documents (1,536 / 2,816 / 5,120 instructions, 68,568 / 122,313 / 219,271 bytes). UHD discovery counted 3,184 instructions and 137,943 bytes. IR2 bytes are the programme JSON. A 90% reduction means the IR2 document is under one tenth of the R1 document.

| Class | Frame | IR2 | Bytes | R1 bytes | 90% |
| --- | --- | ---: | ---: | ---: | --- |
| Periodic opcode | 1024², 2048², UHD, 4096² | 1 | 155 | 68,568 / 122,313 / 137,943 / 219,271 | yes, non-discriminating |
| Periodic tile | same | 2 | 202 | same | yes |
| Constant | 256² | 1 affine | 121 | 151 (one Span) | no; 50% missed too |
| Affine | 256² | 1 | 118 | 15,098 | yes |
| Split | 256² | 2 ramps | 255 | 9,363 | yes |
| Split, repeated-row form | 256² | patch + repeat_2d | 7,175 | 9,363 | no; 50% missed |
| Sparse, 3 corrections | 64² | affine + patch | 229 | 4,026 | yes |
| Repeated non-ramp row | 64² | patch + repeat + repeat_2d | 269 | 4,803 | yes |
| Noise | 16×16 | none | — | 11,002 (256 spans) | planner keeps the frame |
| Noise | 80×52 | none | — | not materialised (4,160 pixels) | planner keeps the frame |
| Temporal still, periodic 64² | 2 frames | affine + temporal_copy | 159 | 3,935 for one frame | yes, against that one frame |
| Temporal still, opcode | 2 frames | periodic_field + temporal_copy | 191 | 3,935 for one frame | yes, non-discriminating |

The constant result is the planner-win on a regular frame: R1 is already one span, and the IR2 document is 121 bytes beside 151. The two-ramp split meets 90%. Encoding that same split as a patched row does not meet 50%. Noise is the empty catalogue. The second identical frame has an IR2 temporal copy; the R1 document covers one frame.

## Execution

Paired release medians, milliseconds. The tile is the discriminating programme. The opcode is the non-discriminating one.

| Frame | R1 min / median / p95 / max | Tile | Opcode |
| --- | --- | --- | --- |
| 1024² | 0.200 / 0.215 / 0.236 / 0.245 | 0.783 / 0.791 / 0.795 / 0.799 | 5.952 / 6.014 / 6.127 / 6.144 |
| 2048² | 0.717 / 0.763 / 0.892 / 0.984 | 3.170 / 3.425 / 3.931 / 4.186 | 24.478 / 24.789 / 25.824 / 28.954 |
| 3840×2160 | 1.768 / 1.862 / 2.035 / 2.043 | 7.607 / 7.840 / 8.564 / 8.606 | 49.110 / 49.734 / 65.613 / 66.638 |
| 4096² | 14.443 / 14.965 / 15.422 / 16.108 | 23.115 / 23.573 / 24.563 / 25.756 | 107.798 / 109.234 / 122.504 / 123.731 |

Tile medians are 3.7×, 4.5×, 4.2× and 1.6× the paired R1 medians. Opcode medians are 28×, 32×, 27× and 7.3× those R1 medians. The size target is met. The execution target is missed. The opcode is the smaller document and the slower executor: it evaluates the field at every pixel, while R1 and the tile copy runs that are already written.

A zero-step `affine_field` over a constant frame took a 4.048 ms median at 1024² (min 4.038, p95 4.123, max 4.153) and a 77.579 ms median at 4096² (min 76.491, p95 87.423, max 88.220). A unit step overflows `u8` before either axis reaches 1024, so this is the affine field that fits. It writes every pixel from the formula.

UHD and the 320×300 test path were exact, including heights that are outside a multiple of 256. 8K was left unrun.

## Native compile and decode

The compiler emits one temporal gate per pixel. A one-frame spatial field becomes one constant gate per pixel: 4,096 gates at 64² and 65,536 at 256², for periodic, constant, split, affine, and noise alike. Decode time follows that gate list.

| Class | Side | plan_ns (single shot) | Programme | Samples | File | Decode min / median / p95 / max |
| --- | ---: | ---: | ---: | ---: | ---: | --- |
| Periodic | 64 | 654,210 | 127 | 99 | 99 | 0.015 / 0.016 / 0.017 / 0.024 |
| Constant | 64 | 333,087 | 86 | 96 | 86 | 0.015 / 0.016 / 0.019 / 0.021 |
| Split | 64 | 340,952 | 100 | 95 | 95 | 0.015 / 0.015 / 0.015 / 0.017 |
| Affine | 64 | 329,430 | 121 | 106 | 106 | 0.015 / 0.016 / 0.016 / 0.025 |
| Noise | 64 | 334,242 | 9,154 | 10,442 | 9,154 | 0.015 / 0.016 / 0.016 / 0.016 |
| Periodic | 256 | 5,434,148 | 440 | 385 | 385 | 0.249 / 0.257 / 0.276 / 0.279 |
| Constant | 256 | 5,544,636 | 405 | 380 | 380 | 0.242 / 0.252 / 0.278 / 0.295 |
| Noise | 256 | 5,375,144 | 135,458 | 160,108 | 135,458 | 0.250 / 0.283 / 0.690 / 0.797 |

File bytes are `encode_coded` and may include a re-plan. At 64² the structured files are 86–106 bytes. The IR2 affine document is 116–119 bytes, so the entropy-coded native file is the smaller description at that size. At 256² the same affine IR2 document is 121 bytes beside a 385-byte periodic file and a 380-byte constant file. The native gate list is still one gate per pixel; the byte growth is in the entropy coder. Noise has no IR2 candidate. Its native file is 9,154 bytes at 64² and 135,458 bytes at 256², against an unstructured R1 JSON of 175,744 bytes at 64². The 256² noise frame is above the 4,096-pixel span-document cap, so that R1 JSON was left unmaterialised.

Decode medians at 64² sit between 0.015 and 0.016 ms for every class. At 256² they sit between 0.252 and 0.283 ms. Spatial structure leaves the native decode on the same median. IR2 can name the periodic field in 202 bytes, while the native programme carries one constant gate per pixel. The gap is on synthetic frames. Camera video remains unmeasured, so suspension condition 4 stays open.

## Targets

The 90% size target is met for the discriminating periodic tile, the affine field, the two-ramp split, the sparse residual, and the repeated non-ramp row. It is missed for a constant frame, where R1 is already one span, and for the patched-row encoding of the split. The execution target is missed on the periodic ladder: the tile is slower than R1 at every measured size, and the opcode is slower again. Verification is unchanged. IR2 was exact against the generators before timing. It does not replace `verify`.

Hypothesis H6, that a generative system may beat this deterministic planner, is unsupported here. No generative programme was run. Where IR2 had no candidate, the deterministic description remains the result.
