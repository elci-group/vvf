# PS4 decode throughput: rewrite baseline and a decode-oriented mode (2026-12-17)

Goal set by the user: 1080p at 60 fps on PS4 (6 Jaguar cores at 1.6 GHz):
77 cycles per pixel, about 90–100 instructions at Jaguar's IPC.

All counts: serial decode on desktop P-core 2 (`pcount`), KOTA – Oregon
(k611gsX3-Bs), 1920×1080. Instructions are the PS4-relevant measure (the
console is instruction-bound: 973 instr/px at IPC ~1.2 on 6 cores ≈ the
7 fps it showed).

| Coding | MB/frame | instr/px | cycles/px | lossless |
|---|---|---|---|---|
| VVF `--tiled --profile playback` (A) | 0.822 | 984 | 246 | yes |
| VVF + `--copy-edge 8 --golomb --cut-rule none --no-programme` (E0) | 0.772 | 510 | 154 | yes |
| FFV1 level 3, range coder (48 frames) | 0.909 | 554 | 207 | yes |
| FFV1 level 3, Golomb-Rice (48 frames) | 1.035 | 330 | 112 | yes |
| rans_probe.rs, first version (96 frames) | 0.809 | 267 | 70 | yes |
| rans_probe.rs, row loop + per-channel states | 0.809 | 215 | 71 | yes |

VVF sizes are over 192 frames from t = 30 s; the probe over the first 96
of them (sizes include its tables, 4.2 KB/frame).

## Current decoder

- Original file: 14.3 adaptive binary decisions per pixel (counted), each a
  dependent chain (shift, multiply, compare, update) of ~6–7 Jaguar cycles:
  ~100 cycles/px floor, so this bitstream cannot reach 60 fps whatever the
  decoder does.
- Profile: `BitTree::code` 45% (`bit` 34%), `Colours::learn` 19%,
  `code_blocks` per-pixel model work the rest. The tree loop is already
  ~20 instructions per decision (~300 instr/px); ~680 instr/px is model work
  (neighbours, median, activity contexts, three bias updates, row upkeep).
  A decoder-only rewrite can address the model work: estimate ~2×.
- Rejected: branch-free `RangeDecoder::bit` (masks): +15% instructions,
  +28% cycles on the original file (its branches mispredict on only ~13% of
  decisions, and the masks lengthen the dependency chain).

## Decode-oriented mode prototype (`rans_probe.rs`)

Same predictors as VVF block-samples (8×8 copy / spatial MED / temporal MED
of change, encoder's choice), residuals mod 256 in RCT space, static per-frame
rANS tables (12-bit) per channel × 16 activity buckets, one rANS state per
channel (3 independent decode chains), no bias correction. Lossless (byte
compare against the source).

Table layouts (96 frames, desktop P-core; the decoder is now
`apps/ps4/src/rvf.rs`, which `rans_probe.rs` includes):

| Tables | MB/frame | instr/px | cycles/px | per context |
|---|---|---|---|---|
| 12-bit packed (u32 per slot) | 0.809 | 214 | 74 | 16 KB |
| 12-bit split (u8 symbol per slot + 256 × u32) | 0.809 | 211 | 72 | 5 KB |
| 11-bit split | 0.814 | 211 | 69 | 3 KB |
| 11-bit packed | 0.814 | 213 | 71 | 8 KB |

The desktop's caches hide the difference; the PS4's (2 MB L2 per four
cores, each decoding its own brick with its own 49 tables) decide it, so the
player's benchmark (v1.14, `.rvf` files) times both layouts on the console.
Expected output check: FNV `9f79de40139a9f9b` for both files. Host run of the
benchmark (desktop, not PS4): RVF split 25.8 fps on one core, 91.6 fps on
six; VVF serial 8.8 fps, progressive 26.8 fps.

Next measured steps: tables that fit the cache (31% of cycles is the table
load; 49 × 16 KB tables), output written as RGB inside the decode loop, a
joint all-zero pixel symbol, then the same probe built for the PS4 to measure
Jaguar directly.

## Exact resolution layers (decoder policy: hold the source frame rate, then maximise resolution)

`layer_probe.rs`: static per-frame entropy per context plus table bytes
(calibrated: the single layer estimates 0.805 MB/frame against 0.809 coded),
96 KOTA frames, block modes shared by every layer and counted once.

| Coding | MB/frame | vs single layer |
|---|---|---|
| Single layer (RVF prediction) | 0.805 | — |
| Half resolution alone (rounded 2×2 RGB mean) | 0.318 | 40% of single |
| Half res + full-res refinement, 4th pixel as its 2-bit sum remainder (a) | 1.199 | +49.0% |
| (a) with contexts by the block-mean gap (b) | 1.120 | +39.2% |
| (b) with prediction moved halfway to the block mean (c) | 1.145 | +42.2% |
| Integer Haar (S-transform): LL + 3 detail bands, each band predicted like a picture | 0.906 | +12.6% |
| Haar with detail contexts by LL activity | 0.909 | +13.0% |

The remainder of a 2×2 sum costs ~1.45 bits per sample, more than the ~1 bit
that KOTA's temporal prediction spends on the pixel itself. The Haar layers
repeat nothing (one value per pixel), but band-wise prediction captures less
of the frame-to-frame correlation than full-resolution prediction.

## PS4 results (v1.14, console, 2026-12-17; log in `ps4-v114-console.txt`)

11-bit RVF file (the 12-bit file and the same-clip VVF comparison were not
run). Output check matched the desktop (FNV `9f79de40139a9f9b`).

| Decoder | 1 core | 6 cores | cycles/px (1.6 GHz) |
|---|---|---|---|
| RVF packed tables | 5.72 fps | 30.5 fps | 135 (1 core), 152 (6) |
| RVF split tables | 5.66 fps | 32.6 fps | 136 (1 core), 142 (6) |
| VVF progressive, original KOTA (playback, whole clip) | — | 6.9–7.3 fps | ~1000 |
| VVF progressive, E0 KOTA (playback, whole clip) | — | 11.2–13.4 fps | ~550 |

- Jaguar needs ~1.9× the desktop P-core's cycles per pixel for the same code (136 vs 69–72).
- Split tables are 7% faster on six cores, where the cores share L2; on one core both layouts are equal.
- RVF decodes 1080p at ~4.6× the original file's rate and ~2.6× the E0 file's. On six cores it sustains 1080p24 at full resolution with about 35% headroom. 1080p30 is marginal once playback takes a core, and 1080p60 needs about 2× more.

## Seventh core (v1.16–v1.18, console, 2026-12-17)

- v1.16: run-time opt-in refused in 6-CPU mode. cpuset_setaffinity returned -1; scePthreadSetaffinity and sceKernelSetCpumodeGame(5 or 1) returned EPERM (0x80020001).
- v1.17: param.sfo ATTRIBUTE 0x10000 ("CPU mode (7 CPU)"). The kernel then reports CPU mode 5, affinity 0x7f, and a thread pinned to core 6 runs there (`ps4-v117-console.txt`).
- RVF, 11-bit file, fixed share per core: split 32.65 → 34.68 fps (+6.2%), packed 29.87 → 31.49 fps (+5.4%) from six to seven cores. Each core decodes the whole clip, so the shared core 6 holding up its share understates the gain. v1.18 times every core for a fixed 12 s instead.
- v1.18 benchmark: timed runs with process CPU (getrusage) as cores busy; the progressive decoder with (frame lookahead, windows ahead) = (2,2) as in playback, (16,2), (64,2), (64,3). Host (7 mixed desktop threads, not PS4): 14.5 / 15.1 / 13.5 / 17.7 fps, 6.4–6.6 cores busy.
