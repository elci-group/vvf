# VMT Phase 0: AV1 baselines against measured VVF

**Date:** 2026-12-02
**Directive:** [VVF-VMT-001](../directives/VVF-VMT-001.md)
**Tree:** `main` working tree, release binary built 2026-12-01 22:49, newer than every source file. Piecewise fitting is off by default (f98eaff).
**Rivals:** ffmpeg with SVT-AV1 1.7.0 (`libsvtav1`), libaom (`libaom-av1`) and dav1d. There is no hardware AV1 encoder on this machine: the Raptor Lake-U iGPU decodes AV1 but `av1_qsv` and `av1_vaapi` fail to open.
**Raw rows:** [vmt-phase0.tsv](vmt-phase0.tsv).

The machine is the shared 12-core, 7.5 GB desktop (load 1.8–7.5 during the pass). Timings are single runs. VVF's whole-frame encoder runs on one thread (user ≈ wall), and the AV1 encoders use up to 12.

## 1. The sources

VMT asks for an uncompressed 4K master. **The repository has none.** Every VVF measurement so far, including the 30 s 4K result, encodes decoded frames of one YouTube AV1 file (`experiments/4k-x9gDMk7hcCU`, 3840×2160 4:2:0 BT.709, 24 fps, 2.55 Mbit/s).

| Fact | Value |
| --- | --- |
| AV1 packets for t = [10, 40) s, 720 frames | **9,151,350 B** |
| The same 720 frames as RGB24 | 17,915,904,000 B (the source AV1 is 0.051% of it) |
| VVF lossless file for those frames ([merge measurement](merge-measurement.md) §3) | 381,332,048 B: **41.7× the AV1 that produced the pixels** |

So VMT's "RAW" row and its "AV1-derived" rows are the same experiment here. The pixels VVF encodes already have an exact 9.15 MB description: the AV1 bitstream plus a deterministic decoder and colour conversion. A lossless coder that beat that would be beating AV1 at describing AV1's own output. VMT-6 cannot be tested honestly on this source.

## 2. The 4K ladder (30 s, t = 10 s)

SVT-AV1 preset 8, crf 35, 4:2:0. Times include the source decode and the area downscale.

| Rung | Bytes | Encode wall / user CPU | Peak RSS | PSNR own resolution | PSNR lanczos-upscaled to 2160p |
| --- | --- | --- | --- | --- | --- |
| 2160p | 5,183,393 | 67.3 s / 582 s (10.7 fps) | 4.2 GiB | 38.48 / 46.58 dB | = own |
| 1080p | 2,183,672 | 30.8 s / 252 s | 2.2 GiB | 38.51 / 45.53 dB | 38.12 / 43.20 dB |
| 720p | 1,353,077 | 15.5 s / 128 s | 1.4 GiB | 38.56 / 44.71 dB | 37.47 / 40.85 dB |
| 480p (854×480) | 834,895 | 10.9 s / 89 s | 1.0 GiB | 38.71 / 44.15 dB | 35.48 / 37.18 dB |

PSNR is YUV 4:2:0 against the decoded source (area-scaled the same way for own resolution), as **pooled / per-frame mean**: pooled is 10·log10(255² / mean MSE), the figure ffmpeg prints, and a few cut frames dominate it. Frames are paired by timestamp. One frame (n = 381, a cut) pairs with its neighbour under either timestamp or index pairing (MSE 7,081, 9.6 dB) and is excluded; with it, ffmpeg reports 35.3 dB for 2160p.

- **Upscaling recovers little.** 480p upscaled to 4K is 3.0 dB (pooled) below the 2160p encode for 16% of its bytes; 1080p is 0.36 dB below for 42%.
- **These are the budgets VMT §3 would ask VVF to meet** at each rung. VVF has no rung to offer (§3).

| Decode | Wall | Rate |
| --- | --- | --- |
| Source AV1, dav1d, 4K | 3.84 s | 188 fps |
| SVT 2160p file, dav1d | 5.73 s | 126 fps |
| VVF 4K file ([merge measurement](merge-measurement.md), 8-frame windows) | 2,802 s | 0.26 fps (≈ 720× slower than dav1d) |

**VVF against SVT-AV1 2160p on the same 720 frames:**

| | SVT-AV1 p8 | VVF | Ratio |
| --- | --- | --- | --- |
| Bytes | 5,183,393 | 381,332,048 | 73.6× |
| Encode | 67.3 s | 17,137 s measured with piecewise on; ≈ 4,000 s projected now ([planner profile](planner-profile.md)), not measured | 255× measured, ≈ 60× projected |
| Decode | 5.73 s | 2,802 s | 489× |
| Fidelity | 38.48 dB pooled, 46.58 dB per-frame mean | exact | — |

## 3. VMT checkpoints on the 4K run

Against the SVT-AV1 2160p budget (67.3 s, 5,183,393 B):

| Checkpoint | VVF state |
| --- | --- |
| VMT-T at 67 s | Pass 1 runs at 0.53 frames/s (1,359 s for 720 frames), so about 36 frames sit in the spill. **Nothing is decodable**: a v12 file is valid only once its index and trailer are written last ([reference-v12](../../specs/reference-v12.md)). |
| VMT-S at 5.18 MB | 1.36% of VVF's final file. At VVF's average density that is about 10 of 720 frames. |
| VMT-C | Nothing satisfies both budgets. |
| VMT-F | Exact at 381 MB after 17,137 s. |

**A progressive structure already exists, unexposed.** Pass 1 writes exact version 13 bricks for every span, and they are verified: 415 MB of spill for the whole clip after 1,359 s, **7.9% of the encode time**. Pass 2 then spends 92% of the time making them 8.2% smaller (415 → 381 MB). The pass-2 share will be lower now that piecewise is off; that is not measured. In VMT terms, VVF reaches full exact coverage early, and refinement buys bytes, not fidelity. The spill is not playable today: it holds bricks and checks, not a v12 index.

VVF has **no resolution ladder.** It codes at native resolution only. Its coverage grows in time (spans, windows) and space (tiles), never through 480p → 720p → 1080p layers. VMT §3's milestones have nothing to measure in VVF today.

## 4. Fidelity-matched comparison (the sources VVF finishes)

Two sources from the same window, where VVF runs in seconds:
- **clip240:** 30 s area-scaled to 240×135 (720 frames, 69,984,000 B RGB24);
- **crop960:** 960×540×32 centre crop at t = 10 s (sha256 `d1124226…`, the Phase 0 crop).

VVF ran on the default whole-frame path, current build, one thread. `--max-error E` bounds every sample's error by E (L∞). AV1 4:4:4 runs are libaom `gbrp` at `-cpu-used 6`; 4:2:0 runs are SVT-AV1. All PSNR figures are RGB24 averages against the source RGB, frames paired by index. clip240 is padded to 240×136 for AV1 (odd heights are refused) and cropped back.

### Lossless

| Source | VVF | libaom lossless | VVF against it | Encode VVF / AV1 |
| --- | --- | --- | --- | --- |
| crop960 | 1,089,401 B, exact | 2,136,466 B, exact | **−49.0%** | 10.2 s / 8.5 s |
| clip240 | 5,214,935 B, exact | 8,904,099 B (13 of 720 frames off by 1: libaom's lossless mode is not exact at 240×136) | **−41.4%** | 25.1 s / 12.1 s |

Earlier rivals on clip240 ([merge measurement](merge-measurement.md)): FFV1 14,001,987 B (VVF −63%), x264 lossless RGB 7,194,575 B (VVF −28%). The current build encodes the clip in 25.1 s (137 s on 2026-12-01, before piecewise went off) to 5,214,935 B (5,215,042 before).

### Lossy, at matched PSNR

AV1 bytes at VVF's PSNR come from log-linear interpolation between the bracketing crf points.

| Source | VVF setting | VVF bytes, PSNR | AV1 bytes at that PSNR | VVF against AV1 |
| --- | --- | --- | --- | --- |
| clip240 | `--max-error 4` | 2,244,024, 49.03 dB | ≈ 2.43 M (4:4:4, crf 16–8) | **−8%** |
| clip240 | `--max-error 8` | 1,701,254, 44.83 dB | ≈ 1.28 M (4:4:4, crf 30–16) | +33% |
| clip240 | `--max-error 16` | 1,224,282, 39.27 dB | ≈ 0.34 M (4:2:0, crf 35–15) | 3.6× |
| crop960 | `--max-error 4` | 901,601, 51.85 dB | ≈ 0.22 M (4:4:4, crf 30–16) | 4.0× |
| crop960 | `--max-error 8` | 876,688, 48.19 dB | < 147,445 (4:4:4 crf 30 is already 50.07 dB) | > 5.9× |
| crop960 | `--max-error 16` | 881,301, 43.01 dB | < 34,193 (4:2:0 crf 35 is already 43.61 dB) | > 25.8× |

- **VVF's lossy mode does not trade bytes for error.** On crop960, `--max-error 16` is no smaller than 8, and only 19% below lossless. AV1 falls 10–60× over the same PSNR range. The bound only loosens gate fitting; there is no quantiser or rate-distortion search.
- **The crossover is near 48–49 dB.** Above it, VVF's exactness and v13 samples coder win. Below it, AV1 wins by a margin that grows with the error allowed.
- **4:2:0 AV1 has a ceiling on RGB sources:** 45.85 dB (crop960) and 40.40 dB (clip240) at crf 1. The conversion to 4:2:0 loses that much before any coding. A lossless or near-lossless VMT comparison must use 4:4:4 AV1.

## 5. VMT grade

The grade depends on the baseline chosen:

| Baseline | Fidelity | Resources | Grade |
| --- | --- | --- | --- |
| Lossy AV1 at 4K (SVT p8, 38.5 dB) | VVF is exact | Worse on every measured axis: 74× bytes, ≈ 60–255× encode, 489× decode, RSS 694 MiB against 4.2 GiB is the only advantage | **VMT-2** by the letter (one advantage: peak memory), VMT-1 in substance |
| Lossless AV1 at 240×135 and 960×540 | equal (exact) | Storage −41% / −49%; encode 1.2–2.1× slower wall on one thread against eight | **VMT-2** |
| VMT-6 | — | 381 MB lossless against 5.18 MB lossy | **Not met (74×)**, and not testable on an AV1-derived source (§1) |

## 6. Method notes (harness faults found and fixed during the pass)

- ffmpeg's `psnr` filter pairs frames by timestamp. Matroska's millisecond timestamps against a 1/24 s raw stream pair neighbouring frames (crop960 showed a flat 28.6 dB at every crf). The small sources pair frames by index through raw dumps. On the 4K mp4 against Matroska, both pairings misalign one cut frame (§2), which is excluded.
- Cropping a 4:2:0 frame to 135 rows gives 134. Convert to RGB first, then crop.
- `-lossless 1` is silently ignored by this ffmpeg's libaom wrapper (max error 26). `-aom-params lossless=1` is exact on crop960.
- libaom asserts (`pass2_strategy.c:4116`) at 240×136 in two-pass crf mode; `-lag-in-frames 0` avoids it.
- SVT-AV1 at 1080p and above fails to open under `ulimit -v 6 GiB`. The AV1 runs had no address-space limit; VVF runs kept it.
- `vvf decode x.vvf -o -` writes a file named `-`; it does not stream to stdout on the whole-frame path.
- `vvf encode --max-work 1e11` is rejected by this build (`--max-work must be positive`); pass an integer.
