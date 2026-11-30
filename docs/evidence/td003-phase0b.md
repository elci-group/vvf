# VVF-TD-003 Phase 0b — accounting and residency quick wins

**Directive:** [VVF-TD-003](../directives/VVF-TD-003.md), §14 Phase 0b
**Date:** 2026-11-29
**Status:** Implemented in the `hd-experts` working tree (uncommitted). Exit gate met for output identity; the residency effect is limited (see §3).
**Builds on:** [Phase 0](td003-phase0.md)
**Identity evidence:** [td003-phase0b-identity.sha256](td003-phase0b-identity.sha256)

## 1. Changes

| Item | Change | Location |
| --- | --- | --- |
| Exact gate capacity | Already present in the working tree from separate in-progress work (`try_reserve_exact(1)` in `plan_pixel`). Verified, not changed. | `crates/vvf-compiler/src/lib.rs` |
| Exact knot capacity | Piecewise knot vectors grow amortised during fitting and are `shrink_to_fit` when stored in a gate. The retained capacity now equals what the allocation accounting charges. | `plan_pixel` |
| Hierarchical modulation without a field clone | The depth-two candidate differs from the flat candidate only in its `Modulation`. It is now held as a modulation and swapped into the flat candidate (`with_modulation`) for validation, work bounding and encoding. This removes one full per-pixel programme clone. The former clone's work is still charged, so budget outcomes and output are unchanged. | `hierarchical_modulation`, `with_modulation`, `modulation_verification_work` |
| Cumulative stage ledger | `StageLedger` bounds what an optional stage retains *together*: candidate scene, encodings (by capacity), parsed check copy. It charges against the stage's whole headroom. Each step was previously capped only individually (modulation at headroom/4 per step; motion at the full cap per step). Exceeding the ledger falls back to the baseline, the same path as any other `Limit`. | modulation stage in `compile_scene_dense`; motion stage in `compile_scene_baseline` |
| Early release | The losing flat or hierarchical encoding, and the selected encoding once parsed, are dropped before decode verification. | `compile_scene_dense`, `compile_scene_baseline` |
| Streaming RGBV ingest | `vvf_verify::source_read` parses RGBV from any `Read`, buffering one frame. Validation and results are identical to `source_parse`, which shares the header code. `vvf encode` and `vvf benchmark` use it, so the serialized source and the parsed `Video` are never resident together. Oversized files are still refused with `Limit("input bytes")` before reading. | `crates/vvf-verify/src/lib.rs`, `apps/vvf-cli/src/main.rs` (`read_source`) |

The ledger checks retained bytes *after* each allocation and falls back if they exceed the headroom. Reservation before allocation is Phase 2.

## 2. Exit gate: output identity

The unpatched and patched trees were built from the same snapshot and run on the same inputs. All **75** outputs, plus their stdout reports and exit codes, are byte-identical:

- **Synthetic benchmark corpus:** all 13 generators × 5 modes (default, `--profile storage`, `--profile lossless`, `--zones`, `--max-error 2`), 65 encodes.
- **Real 4K-source crops**, `--profile storage --max-work 1e11 --max-output-bytes 1 GiB`, 10 encodes:
  - 960×540×{2, 8, 16} at three timestamps
  - 480×270×32
  - 1920×1080×2, in both default and storage modes

Other checks:

- `cargo test --workspace --release`: 252 passed, 0 failed, including the new `streaming_source_read_matches_parse` test. It checks equality with `source_parse`, rejection of every truncation, trailing-byte rejection, and the file-size limit.
- `cargo clippy --workspace --all-targets`: no new warnings. The only warning is the pre-existing unused `belongs_to` in `vvf-execution`.
- `cargo check -p vvf-compiler --features mesut`: passes.
- The changed hunks are rustfmt-clean. Pre-existing formatting drift elsewhere in `vvf-compiler/src/lib.rs` and `vvf-cli/src/main.rs` was left untouched.

Programme cost for one-gate pixels is 72 B, within the ≤ ~80 B gate.

## 3. Measured residency effect

| Encode (`vvf encode`, max RSS) | Before | After |
| --- | --- | --- |
| 960×540×2, default | 163 MiB | 120 MiB (−26%) |
| 960×540×2, storage | 164 MiB | 123 MiB (−24%) |
| 1920×1080×2, default and storage | 405–406 MiB | 406 MiB (0%) |
| 960×540×8 / ×16, 480×270×32, three timestamps, storage | 97–225 MiB | unchanged (±1 MiB) |

The instrumented trace at 960×540×2 shows the modulation stage's extra working set falling from 98.5 MiB to 62.9 MiB. The remaining ~37 MiB is the flat candidate's field clone.

0b helps only where modulation search sets the process peak, which means short clips at moderate resolution. Elsewhere the peak is set later, by expert selection or final verification, so RSS does not move.

## 4. Accounting audit: does `max_output_bytes` bound residency?

A black-box test ran the full pipeline with `max_output_bytes` at 32, 64, 128 and 256 MiB. It compared the absolute heap peak, excluding the source, against the cap.

| Finding | Evidence |
| --- | --- |
| The compile stage respects the cap exactly | At caps of 32, 64 and 128 MiB it stops at the cap with `Limit("compiler programme allocation")` |
| Each expert's own working set stays within the cap that selection receives | Selection's peak over its entry residency is below the cap in every run |
| **Cross-stage residency is not accounted** | Successful runs exceed the cap: 960×540×8 at 64 MiB reaches 106 MiB (×1.66) in final verification; 960×540×2 at 64 MiB reaches 79 MiB (×1.24) in selection; 1920×1080×2 at 256 MiB reaches 329 MiB (×1.28) in final verification |

**Cause.** The CLI passes the same `Limits` to compilation, expert selection and final verification. The compiled programme stays resident while selection receives the full cap again. Final verification then decodes the whole sequence, a second source-sized `Video`, which no stage charges.

**Disposition.** Fixing this needs one ledger across the whole encode, and it changes what `max_output_bytes` means for `select_encoding_*`. That is the Phase 2 scope: build on the `vvf-execution` `MemoryBudget`/`Reservation` governor. Phase 1 covers frame-windowed final verification. Neither is in 0b.

## 5. Not done in 0b

- **In-place modulation candidate.** The flat candidate still clones the field. Building it in place with an undo log would save ~37 MiB at 960×540×2. It is deferred because the baseline must stay readable during verification-work bounding.
- **Whole-encode ledger** (§4): Phase 2.
- **Throughput:** Phase 0c.
