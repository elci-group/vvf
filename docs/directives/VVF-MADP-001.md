# VVF — Moving Average Driven Planning (MADP)

> **In short:** The idea: in each tile, reuse the encoding method that won in the previous time window and skip the other. On 4K footage the winner changed 22% of the time, so the shortcut made files 1.25% larger, above its 0.1% limit. It is off by default (`--winner-ranking` turns it on).

**Directive:** VVF-MADP-001 (proposal as submitted)
**Classification:** Encoder optimisation (decision frequency)
**Status (2026-12-02):** **P1 fails its 30 s 4K bytes gate.** On 945 full-frame 4K transitions, the winner changed 22% of the time, and the >2% rule costs +1.25% bytes ([QQDE Phase 0 §6.3](../evidence/qqde-phase0.md)). **Switched off by default at the user's request.** It is opt-in under `--winner-ranking`; `--no-winner-ranking` still wins. The code and tests are kept, and `--rank-log` records the data to revisit it.

**Earlier status:** Phase 0 measured ([evidence](../evidence/madp-phase0.md)). **Moving-average divergence planning is not admitted.** VVF already plans per window and per pixel timeline, not per frame. Running statistics predicted no decision that the previous window's result did not. **The decision-persistence principle holds at the 4K brick shape:** a tile keeps its winning representation in 27 of 28 window transitions, across camera cuts. At the user's request, ranking candidates by the previous winner was measured:
- exactly, with the loser stopped by the incumbent: about −1%;
- skipping the other candidate when the previous window won by more than 2%: −9.5% and −14.9% of brick time, with no byte change on 40 bricks.

That guarded skip is P1. It is implemented on pass 2, opt-in since 2026-12-02 (`--winner-ranking`). The 30-second native-4K acceptance gate **failed**: +1.25% bytes (see the status above).
**Depends on:** [VVF-MCRFLD-001](VVF-MCRFLD-001.md) (candidate exclusion), [VVF-TD-003](VVF-TD-003.md) (spans and windows), [VVF-SCS-001](VVF-SCS-001.md).

## 1. Mandate as submitted

- Make temporal windows, not frames, the unit of planning. Frames become divergences from an established plan.
- Keep moving averages of colour, luminance, displacement, edge density, temporal gradients, residual magnitude and entropy, method success and yield, at 4, 16, 64 and 256 frames. Replan only on divergence; distinguish parameter, structural and methodological change.
- O(1) rolling sums. A planner running at lower frequency than the frame rate, modelled at 2.44× using the 127.5 s Mesut planning benchmark.
- Safeguards: shot resets, transient detection, determinism, exact residuals.

## 2. Reconciliation with the repository

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Window as the unit of planning | The planner plans each pixel's whole timeline over the brick window (64 frames at 4K, 720 at 240×135). Gates span frames (mean 14–29 frames) | Present. Nothing is planned per frame |
| "Frames as divergences from a plan" | Gates (constant, linear, piecewise, raw) over time; v13 temporal prediction plus exact residuals | Present |
| Residual magnitude → predictor suitability | v13 samples mode picks each pixel's predictor by decayed absolute-error sums (an exponential moving average) | Present, per pixel |
| Shot resets | Keyed samples at estimated cuts (TD-004 Phase 4) | Present |
| Method success rate and yield over time | — | **Gap.** Each brick evaluates every admitted candidate from scratch, and a tile's previous result is not used |
| The 127.5 s planning benchmark | The Mesut sweep: v6 whole-frame, an old path | Not representative of the tiled v13 encoder |
| Exact losslessness | Every candidate is exact; the native reference is kept | Unaffected: P1 only skips candidates |

## 3. Evidence (Phase 0)

See [madp-phase0.md](../evidence/madp-phase0.md):
- **Persistence:** at 256² × 64, 19/20 and 8/8 tiles keep their winner across windows, including through 4 cuts. At 128² × 8, only 40–47%.
- **Ranking by previous winner, exact:** −1.0 to −1.3%. Margins are 1–13%, so a loser exceeds the incumbent only near its end.
- **Previous winner only:** −22.7% / −24.0% at +0.21% / ±0.
- **Guarded at 2% margin:** −9.5% / −14.9% at ±0.
- **Divergence triggers** on `mad_t`: −0.4% to −2.4%.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **0. Measurement** (**done**, uncommitted) | Reconciliation (§2), `madp_probe`, `madp_rank`, replays, [evidence](../evidence/madp-phase0.md) | Met |
| **P1. Previous-winner ranking with a margin guard** (implemented; **gate failed 2026-12-02, opt-in**) | Pass 2 keeps each tile's last winner and its margin over the runner-up (a few bytes per tile, carried across spans in tile order, so it is deterministic at every worker count). For bricks of ≥ 64 frames, if the last margin exceeded `M` = 2%, only that candidate runs: samples only (no planner), or planner and programme only. Otherwise every candidate runs. Ablation `--no-winner-ranking`; telemetry `ranked=N skipped_planner=N skipped_samples=N` | On the tree after the piecewise change: the 30 s native-4K run and a 4K strip within +0.1% bytes, pass 2 at least 10% faster. Files byte-identical at 1/2/4/8 workers. The 240×135 clip within +0.5% (its 720-frame bricks are a single window, so the rule never applies) |
| Exact incumbent bounds (coded-size abort in the samples coder; interleaved plan-and-code) | — | **Not admitted**: about 1% for two new encoder hooks |
| Multi-scale moving averages, divergence-triggered replanning, method knowledge graph | — | **Not admitted.** Statistics predicted nothing the previous margin did not. Reopen only on a source where winners flip with measurable statistics |

## 5. Retained principles

- Skipping is a heuristic and is reported as one, with its byte cost measured (as in MC-RFLD P1).
- Decisions depend only on data already encoded in tile order, never on timing.
- No decoder or wire change.
