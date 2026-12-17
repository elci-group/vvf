# VVF-T — VVF-to-AV1 transcoding engine

> **In short:** Keep VVF as the archival master and emit standard AV1 for existing players. T0 round-trips a 32-frame crop exactly through lossless libaom. T1 streams that decode one frame at a time: on a 64-frame crop the capped libaom pipe stays inside 512 MiB and stays exact, at a larger file. SVT-AV1's own resident set stays above 512 MiB. T3 counts that archive's stored constant row runs and raw row runs. Its key index is absent. T4 keeps the T0 SVT-AV1 file: this library has no input for those runs. `vvf transcode` is the command that writes the AV1 file. The codec is unchanged.

**Directive:** VVF-T-001 (transcoding programme as submitted)
**Classification:** Distribution. VVF owns the archive; AV1 owns playback. No format version changes.
**Status:** T0 measured on crop960 ([evidence](../evidence/vvf-t0-crop960.md)). T1 measured on a 64-frame crop of the same source ([evidence](../evidence/vvf-t1-crop960x64.md)). Stdout now streams one frame. A queue of 2 plus libaom `-lag-in-frames 2` keeps the decoder to the end of the encode, stays exact, and fits in 512 MiB; the lossless file is 8.9% larger. SVT-AV1 at `-la_depth 2` still exceeds 512 MiB on its own. T3 measured on that archive ([evidence](../evidence/vvf-t3-crop960x64.md)): `vvf inspect --structure` exports 21,906 constant row runs and 67,279 raw row runs. The key index is absent, piecewise gates are 0, and motion caches are 0. T4 measured on crop960 ([evidence](../evidence/vvf-t4-crop960.md)): preset 8 crf 35 stays at 37,582 bytes and the T0 PSNR. Unknown hint keys are ignored. `use-q-file=1` grows the file to 564,586 bytes. `vvf transcode` writes AV1 through ffmpeg. On a 64×64×8 synthetic, `--lossless` matches `vvf decode`. That is a command check, not a crop960 measurement. Codec unchanged.
**Depends on:** [VVF-VMT-001](VVF-VMT-001.md), [VVF-RT30-001](VVF-RT30-001.md), [VVF-LANA-001](VVF-LANA-001.md), [WEFT W0](../weft/architecture.md). The audio analogue is [AUD-004](../../research/vvfa-streaming/AUD-004-assessment.md).

## 1. Mandate as submitted

Separate the format that retains a master from the format that distributes it. A host can keep a VVF archive and deliver AV1 to televisions, browsers and phones that already decode AV1. Client-side VVF playback is then not a condition of adoption.

Three generations:

| Generation | Standing | What it does |
| --- | --- | --- |
| 1 | Immediate priority | Decode VVF to canonical frames and feed an existing AV1 encoder |
| 2 | Research | Use VVF's spatial and temporal decisions as hints to the AV1 encoder |
| 3 | Experimental hypothesis | Convert selected VVF structures into AV1 coding decisions without fully materialising frames |

Generation 2 is the interesting claim: VVF has already spent work finding redundancies an AV1 encoder would otherwise search for. Those signals start as hints. AV1 has its own references, block rules and rate-distortion loop. The research question is how much of that search the hints can remove at the same visual quality.

Signals named in the submission, and the AV1 use proposed for each:

| VVF information | Proposed AV1 use |
| --- | --- |
| Constant gates | Skip and prediction candidates |
| Linear gates | Temporal prediction hints |
| Piecewise gates | Partitioning candidates |
| Exact block copies | Reference-frame selection |
| Motion sprites | Motion-vector candidates |
| Raw sample regions | Complex-region identification |
| Temporal discontinuities | Scene-cut and keyframe decisions |
| Legology | Content-aware spatial partitioning |
| Corrective indices | Residual complexity estimation |
| Regional variation | Quantisation allocation |

**VVF-T phases as submitted:**

| Phase | Objective |
| --- | --- |
| T0 | Canonical VVF-to-AV1 transcoding |
| T1 | Bounded-memory streaming frame pipeline |
| T2 | Concurrent VVF decoding and AV1 encoding |
| T3 | Structural metadata extraction |
| T4 | VVF-assisted AV1 encoding |
| T5 | Partial representation-level translation |
| T6 | On-demand transcoding and delivery caching |
| T7 | Distributed transcoding through LANA |

Backends named in the submission: SVT-AV1 for lossy delivery, libaom as the reference backend including lossless. The baseline keeps no intermediate raw file. Reconstructed frames enter a bounded queue that the encoder consumes.

Acceptance, against encoding the same pictures to AV1 from a conventional source:

- **Fidelity.** Lossless mode round-trips exactly.
- **Compression.** AV1 output is equivalent or smaller at equivalent visual quality.
- **Performance.** The structure-assisted path takes equivalent or less time.
- **Memory.** 512 MiB total working set at the start, lookahead and buffering included.
- **Interoperability.** The AV1 bitstream is standard and plays with no VVF decoder.
- **Economics.** Archival savings exceed transcoding, cache and operating cost.

The submission's calculator assumes a move from lossless AV1 masters, ignores transcoding, migration and cache cost, and applies a 45% size reduction: 1,000 TB becomes 550 TB, 450 TB released, £81,000 a year gross. It cites a 41–49% lossless advantage over AV1 as the hypothesis behind that 45%, and asks for a wider corpus before the figure is treated as general.

The commercial claim: VVF complements AV1 and competes for the archive. Popular assets can be transcoded ahead of demand. The longer-term claim, left unproven by the submission, is that AV1 encoding from VVF is faster than AV1 encoding from uncompressed pictures, because the structure is already known.

## 2. Reconciliation

| Submission | In the repository today | Consequence for VVF-T |
| --- | --- | --- |
| VVF is smaller than lossless AV1, by about 41–49% | [VMT Phase 0](../evidence/vmt-phase0.md) and [QQDE](../evidence/qqde-phase0.md): 960×540×32 is −49.0% (1,089,401 B against libaom lossless 2,136,466 B); 240×135×720 is −41.4% (5,214,935 B against 8,904,099 B). Both windows are decoded YouTube AV1, not uncompressed masters | 45% sits inside that two-window band. It is a hypothesis for a 1,000 TB estate, not a measured estate saving. A wider corpus is still required |
| £81,000 a year | Arithmetic of the submission's own calculator: 450 TB × £15/TB/month × 12. The £15 rate is an input, not a quote from a storage bill | Report it as gross calculator output. The acceptance rule (net of transcode, cache and operations) has no measurement |
| Lossless VVF can replace a lossy delivery file | The same VMT window: lossless VVF is 381,332,048 B against SVT-AV1 p8 crf 35 at 5,183,393 B (38.5 dB), about 74×. README's 30 s figure is about 65× | The transcoder's delivery file is the AV1 encode. The VVF size advantage is archival, against lossless AV1 |
| Exact lossless round-trip | VVF's lossless decode is exact. On clip240, libaom `gbrp` lossless was off by 1 on 13 of 720 frames ([QQDE](../evidence/qqde-phase0.md)). AV1 4:2:0 on these RGB sources cannot pass 45.9 dB | "Exact" is a libaom `gbrp` lossless criterion, and it is reported per window. SVT-AV1 delivery is lossy and is scored on bitrate and visual quality |
| 512 MiB total, encoder included | 512 MiB is the VVF consumer ledger. The 30 s 4K encode peaked at 694 MiB RSS against that ledger ([merge measurement](../evidence/merge-measurement.md)). The same window's SVT-AV1 p8 encode peaked at 4.2 GiB (VMT) | T0 reports two resident sets: the VVF decode, and the AV1 encoder. A single 512 MiB cap that includes SVT-AV1 lookahead is not the pass gate |
| No intermediate raw file | `vvf decode -o -` already streams RGBV (24-byte header, then frames) to stdout for another encoder (`apps/vvf-cli/src/tiled.rs`). `Decoder::decode_sequence_to_sink` exists behind the `mesut` feature and releases each frame when the sink returns | T0 measures the existing stdout stream into ffmpeg. An in-process queue is T1, and only if the pipe misses a stated gate. `vvf transcode` is that pipe as a command |
| Hints from gates, copies, sprites, legology | Field programmes evaluate `Constant`, `Linear`, `PiecewiseLinear` and `Raw`. On the default 4K interview, programme bricks are mostly constant pixel-ticks (76.6% on the 720-frame file) and piecewise gates are absent from the corpus. Phone and native-camera programme bricks are about 99% raw ([WEFT census](../weft/architecture.md)). Motion, gain and sprite stages are unused on those programme bricks unless `--animation` is on. Copy and correction live inside the samples entropy chain. Legology is the LANA far-to-near offer filter, not a picture partitioner | T3 may export constant-gate runs, raw regions and existing key intervals. Piecewise, sprite and legology rows have nothing to measure on the default corpus. Samples-brick decisions stay behind reconstruction |
| Assisted encoding is faster | Unmeasured for video. [AUD-004](../../research/vvfa-streaming/AUD-004-assessment.md) tested the same shape of claim on audio: stored structure did not make delivery preparation cheaper than decode-then-encode, and that result is frozen | T4 is an ablation with a null result allowed. Generation 1 does not depend on it |
| Concurrent decode and encode | VMT-era 4K decode was 0.26 fps. [RT30](VVF-RT30-001.md) later records playback around real time on the 30 s clip (about 44 fps straight after an encode; cool and hot 4K30 runs higher). SVT-AV1 took 67 s for that 30 s window | Which side is the long pole has changed since VMT and is not a transcode clock. T2 waits on a T0 timing |
| T7 through LANA | [VVF-LANA-001](VVF-LANA-001.md) is not admitted: no sockets, no measured speedup, and the production decoder does not link it | T7 is not scheduled |

One 4K RGB frame is 3840×2160×3 = 24,883,200 bytes (23.7 MiB). Encoder lookahead stores many of those frames plus its own search state. That is why the 4.2 GiB SVT-AV1 figure and the 512 MiB VVF ledger are different budgets.

## 3. Disposition

| Phase | Decision |
| --- | --- |
| T0 Canonical transcode | **Measured** on one window ([evidence](../evidence/vvf-t0-crop960.md)). `tools/vvf_t0.py` drives `vvf decode -o -` into ffmpeg. No new crate and no AV1 library in the workspace. The lossless arm is exact and its simultaneous resident set is 367,276 KiB. The SVT-AV1 arm matches conventional length and PSNR; the encoder alone exceeds 512 MiB. Container hashes differ. One run, one crop |
| T1 Bounded queue | **Measured** ([evidence](../evidence/vvf-t1-crop960x64.md)). Standard-scene `vvf decode -o -` uses `stream_sequence` and flushes each frame. Against the T0 binary, stdout VmHWM on this 64-frame file fell from 333,256 KiB to 153,012 KiB with the same RGBV. A harness queue of 2, a 1 MiB pipe and libaom lag 2 keep the decoder until encode ends (EOF at 9.031 s of 9.756 s) at 308,988 KiB simultaneous, exact, and 8.9% larger. SVT-AV1 `la_depth` 2 holds that queue at 2 and the encoder at 616,388 KiB |
| T2 Overlap | Not opened. On the capped libaom row in [T1](../evidence/vvf-t1-crop960x64.md) the decoder is already inside the encoder's wall |
| T3 Metadata | **Measured** ([evidence](../evidence/vvf-t3-crop960x64.md)). `vvf inspect --structure` counts constant row runs, raw row runs and the container key index. On this programme the index is absent (0 intervals), piecewise gates are 0, motion caches are 0, and legology is absent. Linear gates are stored and are outside the export |
| T4 Assisted encode | **Measured, null** ([evidence](../evidence/vvf-t4-crop960.md)). Preset 8 crf 35 on crop960 is 37,582 bytes at the T0 PSNR. `roi-map-file` is absent from SVT-AV1 1.7.0 and leaves that file. `enable-force-key-frames=1` has no stored keys to force and leaves that file. `use-q-file=1` grows it to 564,586 bytes at a higher PSNR. Hints are not authoritative AV1 decisions |
| T5 Representation-level | Not scheduled. Samples-brick coding depends on the reconstructed neighbourhood, which is the limit WEFT already recorded. Any later probe still checks exactness by reconstructing the frames it claims to skip |
| T6 Cache and on-demand | A delivery question once T0 produces a standards-compliant file. Out of the codec |
| T7 LANA | Not scheduled. Reopen only if LANA is admitted on its own directive |

Generation 1 has a clock, a byte count and an exactness column on crop960. The pipe wall sits on the encoder: 7.996 s against 8.032 s for lossless libaom, and 0.664 s against 0.545 s for SVT-AV1 preset 8, where the 0.793 s file decode is longer than the encoder. Generation 2 stays a measured question about encoder search. Generation 3 stays a hypothesis.

## 4. Phase 0

[vvf-t0-crop960.md](../evidence/vvf-t0-crop960.md). The source hash is the published crop960 RGB (`d1124226…`). The VVF master is 1,089,401 B and exact, the same length as the December comparison. Lossless AV1 from that RGB, and from the pipe, are both 2,136,466 B and exact. SVT-AV1 preset 8 crf 35 is 37,582 B at 43.43 dB pooled on both paths. The decoder and encoder overlapped for a handful of 20 ms polls; ffmpeg then held the 32 frames and the decoder exited. The bounded queue is §5, on a 64-frame cut.

## 5. Phase 1

[vvf-t1-crop960x64.md](../evidence/vvf-t1-crop960x64.md). Sixty-four frames, 960×540. Streaming stdout matches the previous binary's RGBV (`4b491c1e…`) and drops the decoder high-water mark by 180,244 KiB. The capped libaom row is exact and inside 512 MiB. The capped SVT-AV1 row is not: the encoder alone is 616,388 KiB. File decode still gathers the whole interval.

The codec, the container and the decoder's public reconstruction stay as they are. A transcoder that required a VVF decoder in the television would miss the interoperability rule in §1.

## 6. Phase 3

[vvf-t3-crop960x64.md](../evidence/vvf-t3-crop960x64.md). The census is the container parse. Encode prints the compiler scene, and on this file the two gate totals differ. Constant gates cover 19,947,230 pixel-ticks (60.1%) in 21,906 row runs, and raw gates cover 13,080,346 pixel-ticks (39.4%) in 67,279 row runs. Neighbouring constant gates are colour steps (98,286) and are left as stored. The key index is absent. Piecewise gates, motion caches and legology contribute no rows. Linear gates (4,239) stay on the dimensions line.

`vvf inspect --structure` prints those counts. The file format is unchanged.

## 7. Phase 4

[vvf-t4-crop960.md](../evidence/vvf-t4-crop960.md). The quality target is the T0 SVT-AV1 command, preset 8, crf 35, on the published crop960 RGB. The Matroska file is 37,582 bytes and the RGB PSNR figures match T0. `roi-map-file` is not a parameter of this SVT-AV1 1.7.0 library; passing it, or an unknown key, leaves the length and the PSNR. `enable-force-key-frames=1` has an empty key index behind it and leaves the same length and PSNR. `use-q-file=1` is a real switch, takes no row-run map, and the file grows to 564,586 bytes with pooled PSNR 45.76 dB.

The assisted path does not make a smaller file or a shorter encode at the T0 figures. The codec is unchanged.

## 8. Command

`vvf transcode input.vvf -o output.mkv` is the delivery command. It runs this binary as `vvf decode input.vvf -o -` and writes each RGB frame into ffmpeg. No raw file is kept. The output name chooses the container.

The default encoder is libsvtav1, preset 8, crf 35, pixel format yuv420p: the T0 delivery setting. `--lossless` selects libaom-av1, `lossless=1`, cpu-used 6, pixel format gbrp. `--preset` and `--crf` change the SVT-AV1 setting and are rejected together with `--lossless`. `--ffmpeg PATH` names the binary. Decode options (`--start`, `--end`, `--max-work`, `--max-output-bytes`, and the tiled decode flags) are forwarded. The output path must not already exist. Hints are not passed.

SVT-AV1 1.7.0 rejects a picture whose width or height is under 64. The command reports the encoder failure and removes the file it had created.

The CLI test `transcode_writes_av1_without_a_raw_file` encodes a 64×64×8 RGBV, writes AV1, refuses to replace that file, and checks that the lossless file decodes to the same RGB as `vvf decode`. It is a command check. It is not a crop960 measurement. The codec is unchanged.
