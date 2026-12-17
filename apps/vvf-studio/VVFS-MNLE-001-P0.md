# VVFS-MNLE-001 · P0 execution contract

## Decision

Implement B05/B07 as a narrow native VVF export of aligned temporal
cuts and joins. The typed intermediate geometry is the existing v12
TilePlan and validated container index; do not introduce a format or
duplicate codec. This is not a general programme transformation API.

The request is a snapshot's ordered visible intervals (half-open
source frame indices). The native planner must require equal spatial
tile layouts, dimensions, and exact timebase representation. An
interval must start at a brick-window boundary and end at such a
boundary or at source EOF. A short window may occur only as the last
window of the output. For the one-short-window case the output header
must use its actual effective window size. Blank intervals, RGBV,
partial windows, incompatible geometry and unavailable decode paths
are explicitly rejected by this opt-in export. The established
conventional export remains separate and unchanged.

## Claims and release gates

- Construction relocates complete compressed bricks without pixel
  reconstruction, entropy re-encode, or a raster file. Rebuild only
  the existing header/index/trailer using the native writer. No change
  to the canonical decoder, bitstream or GScene design.
- Verify exactness separately: a source-range assembler uses the
  existing decoder by original source coordinates; the candidate is
  decoded by output coordinates. Compare all bytes, not just hashes.
  Validation necessarily reconstructs fields of pixels, but streams
  them rather than materialising complete RGBV files. This proves
  preservation of decoded source samples, not the fidelity of the
  original encode.
- Use immutable project assets and a fixed graph revision. Recheck
  source hashes before atomic no-overwrite publication. A plan or
  verification failure must leave no published file.
- Bound segment count, index memory, per-brick buffering and
  compressed output. Cancellation/time limits for the verification
  subprocess use the existing range reader. Record write and
  verification costs separately. A no-reconstruct *construction*
  measurement is not an end-to-end speed or playback claim.
- Compare bytes against the conventional exact export wherever
  completed. Reduced compute alone cannot admit a larger result.
  Keep experimental; no default switch, native-Goya UI claim, or
  production admission before corpus, resource, and hosted CI gates.

## Results · 17 December 2026

| Input and method | Verified output | Native construction | Verification / end-to-end | Compactness |
| --- | --- | ---: | --- | --- |
| Emirates rendered gameplay, 320×180, 12 fps, reordered 2×8 frames via Studio graph | Entire RGBV digest also matched the existing verified export | 0.004 s | 0.323 s native path vs 4.906 s existing path, one observed run after import | 531,875 vs 532,186 bytes (0.058% smaller) |
| Synthetic 17×11, two native sources via Studio CLI, 8 frames | Entire RGBV digest matched the existing verified export | See receipt | ≈0.10 s native CLI vs ≈0.29 s existing API, not a controlled timing comparison | 1,738 vs 352 bytes (4.94× larger); not admissible |
| UVG Beauty[16:32] + Jockey[0:16], 3840×2160, 24 fps source | All 796,262,400 RGB sample bytes match the independent retained input, no RGBV intermediate created | 0.265 s, 270 copied bricks | 79.59 s for the offline exact verification; not a playback benchmark | 89,731,914 bytes; no conventional 4K size comparison here |

Timings are hosted Linux measurements, not external-editor comparisons or
device qualifications. The UHD run directly compared the candidate
decode against retained source pixels; Studio's own path instead streams
source decode and candidate decode. No end-to-end 4K speedup, 512 MiB
peak or real-time playback claim is established. The file's internal
semantics are unchanged; exactness checks compare all intended edited
samples. Candidate payload corruption or a valid wrong-order result
cannot pass Studio certification when it changes those samples.

Seven new Studio tests cover compressed payload identity, odd spatial
tile edges, short output and final tail, incompatible/misaligned inputs,
checksum failure, destination no-overwrite, actual Studio CLI comparison,
explicit byte ceiling and a valid wrong-order candidate. In total 44
Studio tests passed with the Goya compiler and native VVF CLI enabled.
The prior native cross-window range integration test also passed. CI
now validates the capability ledger, and the existing native Studio CI
step automatically includes the new tests. Hosted CI has not run on
these changes. No commit or push was made.

## How to run

From the Linux bundle, `./run-local.sh PROJECT --create` still opens
the reference Studio; browser and native Goya compiler integration are
unchanged. The new export is deliberately CLI-only and opt-in:

```sh
python3 studio.py PROJECT render-aligned final.vvf --vvf ./bin/vvf
# Optionally add --max-bytes N: fail before certification if the
# candidate exceeds your allowed result size.
```

Direct `vvf splice-tiles` emits an **unverified candidate**; for a
certified project export use Studio's `render-aligned`. To repeat the
two benchmarks, use `bench_mnle_studio.py` and `bench_mnle_uhd.py` with
your local corresponding sources. Example output and the two measured
reports are in the bundle. The included Emirates VVF is 16 frames,
not a 4K playback demo.

## Checkpoint and next decision

The registry enumerates all 100 requirements and their current status.
B05 and B07 are **experimental partial**; B10 lacks a qualified
zero-raster end-to-end workflow, and no capability is newly admitted.
The 4.94× counterexample rules out default activation. Next, evaluate
whether only the boundary and unusually expensive bricks can be
re-encoded, then put that hybrid candidate behind an encoded-size
comparison guard. Do not change the canonical window/bitstream solely
to make edits fit. Support for arbitrary trims remains on the conventional
path. Prioritise persistent bounded range decode and audio preservation
as independent priorities for competitive editing, ahead of adding
decorative GScenes. Feature UI follows verified semantics and the
existing Astra/GGM workflow. No claim of general MPIR edits, bitstream
changes, 4K timeline playback, exclusivity or production admission.
