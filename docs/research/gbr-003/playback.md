# GBR-003 playback and decoder independence, 14 December 2026

Experimental profile only. This account reads the crate edges and the decode figures already filed. No new timing was taken. No playback session was run. No model was called. Paid inference stays suspended. Phase D stays blocked. Nothing here admits output. Gate G9 stays open. Gate G11 stays open. Suspension condition 4 stays open. The inference ceiling stays absent.

## Where GBR sits in the build

`crates/vvf-gbr/Cargo.toml` says the package is deliberately isolated from the production workspace and the decoder. The root workspace members are `vvf-core`, `vvf-compiler`, `vvf-container`, `vvf-decoder`, `vvf-execution`, `vvf-verify`, `vvf-network`, `vvf-accelerators`, `vvf-weft`, `vvf-cli`, `vvfa-convert`, the weft app, and `vvf-tdqb`. `vvf-gbr` is not among them.

The dependency arrow runs from `vvf-gbr` to `vvf-decoder`. `vvf-decoder` depends on `vvf-execution`, `vvf-core`, and, optionally, `vvf-accelerators`. Its features are `acceleration`, `gpu`, and `mesut`. The `vvf` binary in `apps/vvf-cli` depends on `vvf-execution`, `vvf-core`, `vvf-compiler`, `vvf-container`, `vvf-decoder`, `vvf-verify`, and optional `vvf-accelerators`. In this tree the only other manifest that names `vvf-gbr` is `tools/gbr-glm-bench`, whose own note keeps it off the production decoder.

A provider failure has no edge into `vvf-decoder` or `vvf` along which to stall a decode. That is the shape of the current build. It is not a drill in which providers were enabled, then disabled, during playback.

## What the scheduler will not credit

`scheduler::Estimate::may_submit` is submission arithmetic. The module states that an estimate does not reserve work, defer local reconstruction, admit a result, or provide playback-buffer credit. A true result grants no scheduling credit and no completion credit. `scheduler::Obligation` records the §12 labels. `mark_admitted` clears that local flag and does not call `verification::verify`. Playback position, the native frontier, contention, seeking, and stop are unwired. G7 stays open. See the [scheduling note](scheduler.md).

## Playback controls already on file

These are native decode figures. Each one was taken with GBR absent from the decoder. They are the control arm a later comparison would use. They are not a measured improvement.

| Control | Figure | Role |
| --- | --- | --- |
| This host, serial tick 0 of `4k-today.vvf` | 11.355 s median | One fresh frame, brick open included |
| This host, serial frames 0..8 | 14.335 s median | One span. Dividing by eight gives 1.792 s, and that quotient is not a per-frame median |
| WEFT W1 path A, 128 frames, this CPU model, published | 105.4 s | Whole-file serial brick sum. Not re-run |
| ELIM-001 P1a, 128 frames, 8 workers, published | 2.70 s wall, 51.4 fps | Cool-start progressive decode. The directive does not name that CPU. Not re-run |
| Phase A periodic UHD execution | 1.771 ms median | Synthetic fixture. A different job from the interview |

The timeline arithmetic on these medians is in [economic.md](economic.md). Seek, stop, and presentation were not part of the serial probe. The probe called `TiledDecoder` from the research example. The decoder did not call back into GBR.

## Gates

G9 asks for decoder independence when providers fail. The current manifests give the decoder no GBR dependency to fail. The playback drill that disables providers and still finishes the file is unrun. G9 stays open.

G11 asks for a measured improvement on complete playback. A paired run of one file, with an admitted GBR result and without one, is unrun. Admitted displacement remains zero, as the economic account records. G11 stays open.

§3.1 still requires that native reconstruction move only after verification and admission. `verification::verify` is unchanged and is still the V2 canonical decode. `Task::pixels` is unchanged.

Phase D stays blocked. Nothing in this account authorises an external model call.
