# VVF-TD-004 Phase 5 — default adoption

**Directive:** [VVF-TD-004](../directives/VVF-TD-004.md)
**Date:** 2026-11-30
**Status:** Implemented in the `hd-experts` working tree (uncommitted). **The exit gate is met:** CLI and decoder behaviour is documented below and in the README, all 367 existing tests pass unchanged, and two CLI tests were added.

**Raw output:** [td004-phase5-runs.txt](td004-phase5-runs.txt)

## 1. What changed

**The default path.** Plain `vvf encode` (no `--profile`, no `--zones`, not `--tiled`) used to write the native scene file. It now writes that file as the reference, then measures the version 13 candidates against it, the same set `--tiled` bricks use (`vvf_compiler::coded::encode_coded`):
- the compiled scene as a programme;
- a gate-sparse re-plan coded as a programme;
- the samples.

The smallest complete file wins and ties keep the native file. The report adds one line:

| Report line | Meaning |
| --- | --- |
| `entropy_coded=selected native_bytes=N coded_bytes=M` | The version 13 file was smaller and was written |
| `entropy_coded=retained native_bytes=N coded_bytes=M` | The native file was not larger and was written |
| `entropy_coded=skipped reason=resource-limit limit=… native_bytes=N` | A candidate exceeded the limits or the declared budget; the native file was written |

- **Lossless sources** are coded from their own samples. The source stays resident (and counted in the ledger) through selection instead of being decoded again from the scene, then is released before verification.
- **Lossy sources** (`--max-error > 0`) code the compiled scene's reconstruction, as the expert does.
- **Unchanged:** `--profile` (expert registry), `--zones` (zonal layout as requested), `--tiled`, `--hdls-source` and `--key-interval`, which now also applies when the default path chose a samples file.
- **Ablation:** `--no-entropy-coding` writes exactly the pre-Phase-5 default file and prints no `entropy_coded` line.

**Decoder.** Nothing new is needed: `vvf decode`, `verify` and `inspect` have read version 13 since Phase 1, and verification after encoding decodes the chosen file whichever it is.

**Two fixes the default path needed.** Both were found by running it under a declared budget:
1. **Parsed programmes were 3× too large.** The v13 parser grew each pixel's schedule with `push`, leaving room for at least four gates per pixel while the budget charged one gate per gate. On 1920×1080×2 the parsed programme held 450 MB against 149 MB for the compiled scene, so `--memory-budget 512MiB` failed at `memory budget: decoder` after choosing v13. The parser now trims each schedule to its exact length (`crates/vvf-container/src/coded.rs`). The same failure also affected `--profile storage` under a budget before this phase.
2. **The candidates broke invariant I2.** Each v13 candidate (re-plan, samples) ran under the stage's whole cap while the earlier candidates, a decoded video or a re-planned field were still held. Under `--memory-budget 384MiB` the live heap peaked at 499 MB, 24% over the budget (`tools/td003-heap` assertion). Each step now runs within what the cap leaves after held allocations, and a candidate that no longer fits is skipped (`crates/vvf-compiler/src/coded.rs`). The heap then peaks at 347 MB, and v13 is still chosen (342,188 bytes; the gate-sparse re-plan no longer fits, so it is 1 byte larger than unbudgeted).

## 2. Results

Lossless default `vvf encode` (with `--max-work 1e11 --max-output-bytes 4 GiB`), before and after this phase. Every file was decoded with `vvf decode` and compared with its source by `cmp`: all are byte-identical.

| Source | Before | After | Smaller by | Mode | Encode time | Peak RSS |
| --- | --- | --- | --- | --- | --- | --- |
| 480×270×32 | 6,084,280 | **543,966** | 11× | programme | 2.8 → 8.8 s | 69 → 80 MB |
| 960×540×8 | 11,600,926 | **61,759** | 188× | programme | 1.3 → 6.3 s | 145 → 186 MB |
| 1920×1080×2 | 33,569,347 | **342,187** | 98× | programme | 3.0 → 7.8 s | 423 → 605 MB |
| 960×540×32 | 24,372,514 | **1,112,370** | 22× | programme | 5.3 → 20.7 s | 221 → 306 MB |
| 30 s clip, 240×135×720 | 27,139,199 | **5,215,614** | 5.2× | — | 184 → 350 s | 213 → 246 MB |

- **Sizes.** At this phase the default path gave the same files as `--profile storage` on all four crops. After the swarm merge it briefly did not on 480×270×32 (570,127 against 543,224, [merged measurement](merge-measurement.md) §1), because the default path coded only the stage-selected scene. That is now fixed (§4). The crops were 1.5% of raw before Phase 5 at best; now they are 0.5–4.4%.
- **Time.** Encoding takes 2–5× as long. These are single runs on a desktop shared with other encodes (the 30 s clip ran alongside two other tiled encodes), so the ratios are approximate.
- **Memory.** Peak RSS rises 15–43%, from the candidates and the resident lossless source. Under a declared budget the ledger and the heap assertion hold:

| 1920×1080×2, `--memory-budget` | Before | After |
| --- | --- | --- |
| 512 MiB | native, 33,569,347 B | v13, 342,187 B; heap 499 MB ≤ 537 MB |
| 384 MiB | native, 33,569,347 B | v13, 342,188 B; heap 347 MB ≤ 403 MB |
| 256 MiB | fails at `scene allocation` | fails the same way (compile, before selection) |
| 384 MiB with `--profile storage` | fails at `memory budget: decoder` | native, within budget |

## 3. Tests

- **Existing tests:** all 367 pass unchanged. None asserted the default path's output bytes or version, so none needed updating.
- **`apps/vvf-cli/tests/default_coded.rs`** (new):
  - `default_encode_keeps_the_smaller_of_native_and_entropy_coded`: on six generated fixtures, the default file is never larger than the `--no-entropy-coding` file; a version 13 file is strictly smaller and reports `selected`, a retained file is byte-identical to the ablation and reports `retained`; every file verifies by frames and decodes to the source byte for byte. Version 13 must win on at least four of the six.
  - `default_encode_considers_v13_from_stdin_lossy_and_under_a_budget`: stdin and file input give identical files; a lossy encode measures the candidates and passes `vvf verify --max-error 3`; a 64 MiB budget gives the same file; `--zones` measures nothing and writes no version 13 file.
- `cargo test --workspace --release --locked --offline`: 369 passed, 0 failed.
- `cargo clippy --workspace --all-targets -- -D warnings` and `cargo check -p vvf-cli --all-features`: pass.

## 4. Open

- ~~Default against storage on 480×270×32~~ **Fixed:** the default path now compiles `compile_scene_alternatives` and codes both scenes with `encode_coded_over`, as the tiled bricks do. The default then equals storage on all four crops ([merged measurement](merge-measurement.md) §1). `default_encode_keeps_the_smaller_of_native_and_entropy_coded` now also asserts that the default is never larger than a storage file won by the `entropy-coded` expert.

- **Encode time.** The default path now pays for the re-plan and the samples candidate on every encode. A cheaper rule (for example, skip the samples candidate when the programme is already far smaller) was not attempted; it would change sizes only where the skipped candidate would have won.
- **`vvf benchmark`** without a profile also measures the candidates now (it shares `encode_selected`), so its encode times include them.
