# EES-01 cost attribution

Status: measured on the twelve TDQB contest clips. This is not an execution-specialisation milestone, and it does not change the normative decoder. `verify_brick` was not on the timed path and remains in the encoder. Qualification stays pending.

Schema `vvf.ees-01/v1` is `results/ees-01-decoder-costs.json`, written at revision `1797871-dirty` on x86_64-linux by `tdqb --ees`. That command leaves `results/tdqb-1-bounded.json`, `qualification/dqm.toml`, and `results/tdqb-1-primitives.json` in place. Peak RSS of the process was 4,736 KiB. Each cold figure is the median of nine release repeats. A repeat is `parse_scene`, then `Decoder::new_scene`, then `decode_sequence` of every frame. The sample compare sits outside those clocks. Hardware counters are unavailable: `perf` is not installed, and `/proc/sys/kernel/perf_event_paranoid` is 2. They were not estimated.

`account_coded_parse` times a second parse of each version-13 file. Production `parse` takes the same path with the clocks off. The version-13 round-trip tests in `vvf-container` passed after that split.

## Answers

1. **Where does version 13 spend its time?**
   On the cold path, in `parse_scene`. `Decoder::new_scene` is a few microseconds, about 0–4% of cold time. `decode_sequence` is the rest. For a version-13 programme the accounted parse is the range-decoder expansion into gates: framing is under a microsecond, the file checksum is a small fraction, and expansion is about 98% of the accounted parse on the flicker programme. Samples mode spends that parse building one raw gate per pixel. Residual decoding, when it happens, is inside that expansion. There is no separate residual stage during `decode_sequence`.

2. **Why is native faster on flicker?**
   Both files become the same execution structure. The native file is wire 1, field-only, 113,668 bytes, 536 raw gates, 34,304 stored samples, one gate per pixel across 64 frames. The field programme is wire 13, 45,775 bytes, and the same 536 raw gates and 34,304 samples. Execute medians are 365 µs (native, range 353–376 µs) and 368 µs (field programme, range 355–662 µs). Those ranges overlap. Parse medians are 356 µs and 5,710 µs, and those ranges do not. Cold medians are 726 µs and 6,084 µs, a ratio of 8.4×, the same ratio as the schema v12 fused timers (779 µs against 6,559 µs). The absolute microseconds are a new sample. The gap is the cost of range-decoding the compact programme into raw gates the decoder then walks. The walk itself is already at the native walk's speed.

3. **What work is repeated?**
   Wherever `raw_samples` equals `output_pixels`, parse has already stored every output pixel and `decode_sequence` copies it into the output frames. That is every samples file, and the programme files for exceptions, exposure, regional-exposure, and flicker. On flicker the second walk is the 368 µs execute stage, about 6% of the 6,084 µs cold time. The range decode and the first materialisation are fused inside the 5,710 µs parse. Constant and linear programmes do not store those samples at parse: expansion records gate parameters, and execute evaluates them. On those rows execute is often as fast as native execute, or faster, because the native file also applies a motion cache. Block-plan construction does not show up as a separate cost. `verify_brick` is not invoked. An in-memory copy of the resident bytes is outside the cold timer and is at most a few tens of microseconds. Disk acquisition was not part of this path. VmRSS deltas were 0 KiB at page granularity except the flicker native execute, which rose 28 KiB.

4. **Can version 13 be prepared for cheaper execution?**
   A faster gate kernel would not close the flicker gap. Execute is already level with native. One-shot playback already pays the expansion inside parse, so calling that expansion "preparation" and then adding it again would double-count it. Retaining the expanded programme would make a later playback of the same brick pay the execute stage only. On flicker that is about 0.37 ms against a cold 6.1 ms in this cold sample. The warm-reuse section times that later playback as its own sample. A direct residual decode into output frames, skipping the intermediate raw gates, would remove the second walk. That walk is the small term. The large term is the range decoder itself, which still has to run to recover the samples. No strategy in this phase was switched on. EES-02 has not started.

## Candidates

`v13-f` is the shortest field-only programme across the searches `compile_brick` runs. `v13-r` is the gate-sparse re-plan. At 64 frames `v13-r` is unavailable, recorded with that reason, and it is not a zero-cost file. `v13-s` is the samples file. `v13-w` is the file `compile_brick` keeps. Every available file reconstructed with 0 incorrect samples. Lengths match the locked contest: the ranked winner is the samples file on exceptions and exposure, and the field programme everywhere else.

On the nine clips under 64 frames the re-plan is never shorter than the field programme. The lengths are equal on exceptions (470), exposure (2,051), and regional-exposure (2,310), and those pairs have the same gate census. Elsewhere the field programme is shorter: moving 305 against 708, the four rigid sprites 309/401, 415/590, 517/782, and 592/928, and frozen-24 3,502 against 4,706. The re-plan is the file that introduces raw gates on the sprite rows. The schema v12 "programme" length was this field programme, including under 64 frames. The two lengths are no longer one number.

Cold playback, median microseconds. A dash is the unavailable re-plan.

| Clip | Native | V13-F | V13-R | V13-S | V13-W |
| --- | ---: | ---: | ---: | ---: | ---: |
| moving | 117 | 242 | 367 | 2,494 | 263 |
| exceptions | 539 | 3,731 | 3,344 | 4,350 | 2,880 |
| exposure | 234 | 1,912 | 1,946 | 2,994 | 2,303 |
| regional-exposure | 139 | 983 | 957 | 1,569 | 1,008 |
| sprite 24×8×12 | 54 | 169 | 199 | 620 | 152 |
| sprite 32×12×16 | 119 | 260 | 399 | 1,395 | 257 |
| sprite 40×16×20 | 240 | 477 | 717 | 2,998 | 426 |
| sprite 48×16×24 | 333 | 618 | 954 | 4,160 | 552 |
| 67×8×64, constant | 634 | 716 | — | 11,579 | 612 |
| 48×16×24, frozen | 915 | 769 | 2,265 | 5,622 | 725 |
| 67×8×64, frozen | 526 | 791 | — | 7,541 | 676 |
| 67×8×64, flicker | 726 | 6,084 | — | 10,586 | 6,693 |

Parse ranges sit entirely below the matching version-13 parse on every row. Cold ranges do not. The 64-frame constant sprite and the frozen-24 sprite overlap native, and the same 647-byte programme measured as `v13-f` and as `v13-w` lands on either side of the native median (716 µs and 612 µs). Frozen-24's field-programme median is 769 µs against native 915 µs, with overlapping ranges. Samples-mode cold ranges sit above native on every row.

Summing these twelve cold medians, as a sum of separate clips and not as one combined workload, gives native 4.575 ms, field programme 16.753 ms, samples 55.906 ms, and the ranked winner 16.546 ms. The ranked sum is 3.6× the native sum in this process. The schema v12 sum of fused medians was 2.933 ms native and 14.310 ms ranked, a 4.9× ratio. Both samples are nine-repeat release medians. The flicker ratio is the stable one.

## Flicker, median microseconds

| Stage | Native | Field programme | Samples |
| --- | ---: | ---: | ---: |
| Parse | 356 | 5,710 | 10,199 |
| Prepare (`new_scene`) | 5 | 6 | 6 |
| Execute (`decode_sequence`) | 365 | 368 | 380 |
| Cold | 726 | 6,084 | 10,586 |

The field programme's accounted parse is 146 ns of framing, 109 µs of checksum, and 5,986 µs of `code_programme`. Expansion is 98% of that accounted parse. Samples mode's accounted expansion is 9,880 µs, which also transposes decoded frames into per-pixel raw gates, and then execute walks the same 536 gates.

## Warm reuse

`tdqb --ees-warm` wrote `results/ees-01-warm-reuse.json`, schema `vvf.ees-01-warm/v1`, revision `1797871-dirty`, x86_64-linux. Peak RSS of that process was 4,332 KiB. The command leaves the cold file, the v12 primitives file, `results/tdqb-1-bounded.json`, and `qualification/dqm.toml` in place. Nine release repeats. Every available candidate reconstructed with 0 incorrect samples on the first decode and on the last later decode.

The clock that produces `warm_ns` is `decode_sequence` on a `Decoder` that has already decoded the brick once. `parse_scene` and `Decoder::new_scene` run once before that first decode. Their times, and the first decode, are single observations. They stay outside `warm_ns`. A one-shot playback in this process is those three observations added together. Hardware counters remain unavailable. `verify_brick` was not called. `decode_sequence` is the normative function.

On the field programme, that first walk and the later median stay close. The ratio of warm median to first walk runs from 0.89 on the 24×8×12 sprite (19 µs, then 17 µs) to 1.02. Flicker is 0.98. Retaining the decoder removes the parse from a later playback. In this process it leaves the walk itself at the cost of the walk that just followed parse.

Later-playback medians, microseconds. A dash is the unavailable re-plan. The 48×16×24 re-plan median sits on a wide range, 126–216 µs, so that one median is not an order against the other candidates.

| Clip | Native | V13-F | V13-R | V13-S | V13-W |
| --- | ---: | ---: | ---: | ---: | ---: |
| moving | 61 | 39 | 37 | 61 | 39 |
| exceptions | 72 | 63 | 62 | 62 | 62 |
| exposure | 63 | 63 | 62 | 62 | 62 |
| regional-exposure | 85 | 62 | 63 | 63 | 64 |
| sprite 24×8×12 | 24 | 17 | 16 | 24 | 17 |
| sprite 32×12×16 | 62 | 46 | 39 | 63 | 46 |
| sprite 40×16×20 | 126 | 96 | 81 | 127 | 95 |
| sprite 48×16×24 | 180 | 152 | 202 | 181 | 151 |
| 67×8×64, constant | 329 | 245 | — | 336 | 247 |
| 48×16×24, frozen | 180 | 152 | 126 | 184 | 151 |
| 67×8×64, frozen | 328 | 241 | — | 338 | 241 |
| 67×8×64, flicker | 344 | 336 | — | 338 | 337 |

The field-programme warm range sits entirely below the native warm range on ten rows. Exposure and flicker overlap. Where the expanded programme is constants and linears, the later walk is cheaper than the native walk, which still applies a motion cache. Where both sides are one raw gate per pixel, the later walks overlap. That is exceptions, exposure, regional-exposure, and flicker.

Summing the twelve warm medians, as separate clips and not as one workload, gives native 1,854 µs, field programme 1,512 µs, samples 1,837 µs, and the ranked winner 1,514 µs. The matching one-shot observations, each a single parse plus prepare plus first walk, sum to native 2,962 µs, field programme 11,097 µs, samples 36,513 µs, and ranked winner 12,065 µs. The re-plan sum covers nine clips and stays out of these totals. These sums are a different sample from the cold medians above.

### Flicker, this process

| Stage | Native | Field programme | Samples |
| --- | ---: | ---: | ---: |
| Parse, one observation | 407 | 5,387 | 9,048 |
| Prepare, one observation | 11 | 6 | 5 |
| First `decode_sequence` | 511 | 343 | 343 |
| One-shot | 930 | 5,736 | 9,396 |
| Later median | 344 | 336 | 338 |
| Later range | 337–524 | 333–339 | 335–343 |

The field programme and the native file again expand to 536 raw gates and 34,304 samples. The later medians are 336 µs and 344 µs, and the ranges overlap because the native later samples reach 524 µs. The same 45,775-byte file timed as the ranked winner has a later median of 337 µs. Parse is 5,387 µs of the field programme's 5,736 µs one-shot, 94%. The later walk is 5.9% of that one-shot. The cold sample's 368 µs execute and 6,084 µs cold median stay that sample's figures. The shape agrees: a later playback of the retained raw programme is a third of a millisecond, and the range decoder remains on the first playback.

The 64-frame constant sprite is the separated row where the field walk pulls ahead soonest in this sample. Field warm is 245 µs (241–298) against native 329 µs (325–331). The one-shot observations are 499 µs and 382 µs. The field cumulative of the rounded one-shot plus two rounded later medians is 989 µs, and the native cumulative is 1,040 µs. On flicker the later ranges overlap, so further playbacks stay level with native while the first playback has already paid 5,736 µs against 930 µs. That crossover count is an illustration of these clocks. It is not a playback policy, and it does not change `compile_brick`.

## What this does not establish

Portrait and UHD playback were not measured. The 512 MiB budget was not exercised. Contextual omission was not timed. No persistent wire format changed, and no encoded file was rewritten. The proposed `PreparedExecution` trait was not added. These rows are not in `qualified_primitives`. `verify_brick` stays. Warm reuse of a decoder that already exists is the section above, and it calls the same `decode_sequence`.
