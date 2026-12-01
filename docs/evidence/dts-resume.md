# DTS qualification resumed — 2026-12-01

Recovered Claude session `bea3ce63-6043-4939-8d69-ec1a5916b618` from its local JSONL history. Its final user instruction cancelled the long measurement batch after host memory pressure; this continuation performs bounded qualification instead.

## Helper offer lifetime correction

`run_bricks` used `lend.then_some(HelpOffer)`. Rust evaluates the guard argument even when `lend` is false; the discarded guard immediately runs `Drop`, which clears the global helper offer. A streaming pass overlapping consolidation could therefore withdraw the consolidation pass's helpers. The guard now uses `lend.then(|| HelpOffer)`, so only a lending pass constructs and drops it.

## Current source checks

- `cargo test --offline --release -p vvf-compiler --lib`: **76 passed**.
- `cargo test --offline --release -p vvf-compiler --features mesut --lib`: **78 passed**.
- These include helper/serial equivalence under binding work, byte, gate and knot limits, plus the Mesut serial-equivalence and work-budget tests.
- `cargo test --offline --release -p vvf-cli --test tiled --no-run`: **blocked at compilation**, with 37 errors in unrelated unfinished `vvf-verify` colour/media changes, starting with missing `crates/vvf-verify/src/colour.rs`. The helper lifetime fix is not yet compiled or integration tested.
- Scoped analysis: `uni --only fract --timeout 30 --fail-under 80 apps/vvf-cli`: **92/100**. This is a structural analysis score, not a correctness result.

## Measurement scope

The saved Claude binaries are used because current CLI compilation is blocked. Their hashes, commands, environment, input hashes and logs are recorded in the measurement JSON. They exclude the guard correction above and later source edits. Measurements use the retained 240×24, 1,440-frame strip for P1 and the first 160 frames of the retained 240×135 clip for P2, with a fixed single-brick plan. They do not qualify the original whole fixture, budgeted multi-pass behaviour, or the updated source.

The original full measurement batch remains unqualified. No production performance gate is claimed from these smaller inputs.

## Bounded results

One sequential run per configuration on a shared host; no statistical confidence interval is claimed. Wall time includes the full encode and its verification.

| Configuration | Total encode seconds | Planning seconds |
| --- | ---: | ---: |
| p1_ordinary | 22.129 | 21.305 |
| p1_m1 | 21.777 | 20.964 |
| p1_m2 | 11.402 | 10.478 |
| p1_m4 | 8.438 | 7.548 |
| p1_m8 | 7.102 | 6.168 |
| p2_w1 | 13.610 | — |
| p2_w2 | 8.690 | — |
| p2_w4 | 7.087 | — |
| p2_w8 | 6.690 | — |
| p2_off | 13.052 | — |

P1's eight-worker strip encode took 7.102 seconds versus ordinary's 22.129 seconds (3.12×); planning took 6.168 versus 21.305 seconds (3.45×). One Mesut worker took 21.777 seconds. All five output SHA-256 values were `8450070c5fe1996749dd7088922ec86f6d8d4cbf911672e762cc9fa5df86dffc`.

P2's eight-worker encode took 6.690 seconds versus helpers disabled at 13.052 seconds (1.95×). The eight-worker run recorded one helped plan with seven helper threads. All five P2 files had SHA-256 `41b7e2513a7bc5bcb65b1c46fc58de21c19fb6b0540a787f49a564476618e392`. Every run reported a decoded-source digest matching its input digest.

The single-brick worker-busy percentage uses brick concurrency and does not account for borrowed helpers; it does not establish the directive's idle-time gate. These results support local acceleration on the retained inputs, while full-fixture, budgeted multi-pass, repeated timing and current CLI integration checks remain pending.

Commands, binary identities, input identities and complete encoder logs are in [dts-resume-runs.json](dts-resume-runs.json). Recheck the retained result integrity with `deliver --spec docs/evidence/dts-resume-deliver.toml --base . --strict --allow-commands`.
