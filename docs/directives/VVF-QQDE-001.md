# VVF — Quantitative–Qualitative Declarative Encoding (QQDE) and the competitive framework

> **In short:** The idea: deliver an exact file early, then keep improving it. VVF already works that way: pass 1 makes a verified exact file in 34–42% of the encode time, and pass 2 shrinks it 16–18%. `--snapshot` now publishes the playable pass-1 result early. A lossy-first variant and confidence scores were not admitted.

**Directive:** VVF-QQDE-001 (proposal as submitted, with a companion competitive framework: grades E–S, milestones M1–M8)
**Classification:** Encoder architecture (acceptance and refinement) and benchmark method
**Status:** Phase 0 measured ([evidence](../evidence/qqde-phase0.md)). **Partly admitted.**
- **Admitted:** the exact-first half. VVF already does it, unexposed. Pass 1 makes a verified exact encoding in 34–42% of the encode time; pass 2 then shrinks it 16–18% without changing a pixel.
- **Not admitted:** the lossy-first half (G0/G1), method-confidence scores and perceptual priorities. VVF's lossy mode is no faster than lossless, and confidence has no place in an exactness contract.

**P1 is built (2026-12-02):** `--snapshot PATH` publishes the exact pass-1 snapshot after every span, then the refined output. On a 4-span 4K strip:
- the first frames are playable at 13% of the encode, and the whole clip at 86%;
- every generation is exact, and the output is byte-identical;
- the snapshot decodes 2.4× faster than the refined file, at +24% bytes ([§7](../evidence/qqde-phase0.md)).

**P2 pass ordering is built (2026-12-02):** `--snapshot PATH` now runs every first pass before refinement, reading the whole snapshot through span-offset views. `--snapshot-interleave` retains P1. A four-span synthetic check reached whole-clip exactness at 42% of wall time versus 87% interleaved, with identical final bytes ([§8](../evidence/qqde-phase0.md)). Append-only publication and separate deferred-refinement commands remain future work; publication still rewrites prior bricks. The competitive framework is adopted as the scorecard. The codec is unchanged.
**Depends on:** [VVF-VMT-001](VVF-VMT-001.md), [TD-003](VVF-TD-003.md), [MADP-001](VVF-MADP-001.md), [SCS-001](VVF-SCS-001.md).

## 1. Mandate as submitted

- Replace binary completion with per-region declarations:
  - reconstruction fidelity, compression efficiency, method confidence and render completeness;
  - the selected method, any remaining discrepancy, and refinement eligibility.
- Accept a region at a threshold and move on. Get every region above threshold before spending on marginal gains.
- Publish independently usable generations: G0 structural, G1 accepted, G2 refined, G3 exact, G4 optimised (exact, smaller).
- Configurable acceptance policies (resolution, minimum fidelity, confidence, exactness, refinement).
- Refine after the encode using what was learnt: structure maps, what worked, residuals, cost measurements.
- Prioritise qualitative properties (structure, text, flicker, faces) over noise.
- Risks, with mitigations: repeated work, flicker, discarded source, atomic publication, metadata cost, confidence mistaken for correctness, non-termination. Replace "100% confidence" with *verified exactness + bounded optimisation exhaustion*.
- Companion framework:
  - eight competitive variables, held at matched fidelity and never averaged;
  - grades E (functional) to S (superior on every primary metric);
  - use-case profiles;
  - milestones M1–M8, with M7 = lossless VVF smaller than lossy AV1 on defined content classes.

## 2. Reconciliation with the repository

| QQDE element | Today | Note |
| --- | --- | --- |
| "Demanding the encoder find the most concise encoding" | It doesn't search exhaustively. Each brick keeps the smaller of two candidates; piecewise fitting, the one open-ended search, is off | The "last 1–2%" work was found and removed (63–68% of a brick for ≤ 0.18%) |
| G3 exact, G4 optimised exact | **Exists as the two passes.** Pass 1: v13 samples only, verified. Pass 2: full search, verified, same pixels | Only publication is missing |
| G0–G2 lossy generations | `--max-error` is an L∞ bound inside the same search. It is not faster (48.1 against 48.4 s), and pass 1 stays lossless | Needs a quantising coder, not a scheduler |
| Per-region declarations | Each brick carries its own CRC and is verified exactly, and the encoder reports `brick_max_error` | Fidelity is a number VVF already proves. Compression efficiency is measurable (spill against final bytes) |
| Method confidence | No estimator exists. Correctness comes from decoding and comparing, never from confidence | Not admitted: see §4 |
| Qualitative priority (faces, text) | No detectors. [SSA-001](VVF-SSA-001.md): a 10 ms detector at 4 Hz costs 2.3× the whole decode | Not admitted for exact output. Meaningful only with a lossy coder |
| Refine with knowledge from the first pass | Pass 2 already reads pass 1's verified bricks. Carried plans (plan reuse, MADP P1 previous winner) are the knowledge that pays | Plan reuse is built; MADP P1 awaits go-ahead |
| Atomic generation publication | A v12 file is written once, index and trailer last | §3 P1 |

## 3. Evidence (Phase 0)

See [qqde-phase0.md](../evidence/qqde-phase0.md):
- **Exact first, optimised later, measured.**
  - 1024×512×64 crop: the exact spill is ready after 4.46 s (42% of the encode) at 2,976,369 B; the final file is 2,503,356 B (−15.9%).
  - 3840×512×64 strip: ready after 16.3 s (34%) at 10,221,882 B; final 8,351,260 B (−18.3%).
  - Time to a verified exact file would improve **2.4–3.0×**, at +19–22% bytes until refinement lands.
- **Search in pass 1 is the wrong trade.** `--spill-search` makes the spill 13% smaller, pass 1 1.8× slower, total time 11% longer, and the output identical.
- **Lossy is not faster.** Strip `--max-error 4`: 48.1 s against 48.4 s lossless, for −20% bytes.
- **A snapshot needs no re-encoding.** The spill bricks are valid v12 children (same tiles, 8-frame windows). Keeping them costs ~1.1–1.2× the final size in spill until G4.
- **Scorecard against lossless AV1: Grade C.**
  - Storage: −41/−49%.
  - CPU: −41% on the crop, +75% on the clip.
  - Encode wall: +20–107%.
  - Decode: 1.5–2.8× slower.
  - Memory: higher.

## 4. Dispositions

| Element | Decision |
| --- | --- |
| Acceptance-driven exact encoding (G3 → G4) | **Admitted. It exists.** Exposing it is P1 |
| **P1 Publish the pass-1 snapshot** | **Built 2026-12-02** (`--snapshot PATH`). Measured: whole-clip exact at 86% of the encode with interleaved passes; 0.11% overhead; snapshot decode 2.4× faster at +24% bytes. As proposed: Retain the spill bricks, and at span boundaries write a valid v12 snapshot (8-frame windows) of the spans covered so far. Swap atomically to the refined file on completion. Measure time to first playable exact file, snapshot overhead, spill disk, and snapshot decode speed. Gate: every snapshot decodes bit-exactly over its frames, and the final file is byte-identical to today's |
| P2 Pass-1-first ordering and deferred refinement | **Pass ordering built 2026-12-02.** All first passes precede refinement by default under `--snapshot`; pass 2 reads span-offset views of the full snapshot. The historical ~41% projection is supported by a 42% synthetic check, not a fresh 4K run. Atomic immutable publication still copies prior bricks: append-only publication remains future work, as do `--refine none` and a separate source-free refinement command. See §8 of the evidence for failure semantics and tests |
| G0–G2 lossy generations, acceptance thresholds on fidelity | **Not admitted.** No fast lossy coder exists to accept from. This is the same decision as VMT's rate-distortion engine: **yours, a change of direction** |
| Method confidence as an acceptance input | **Not admitted.** VVF's contract is verified exactness. A confidence score can only rank search effort |
| Weighted known exclusion scores (follow-up, 2026-12-02) | **Measured, not admitted** ([§6](../evidence/qqde-phase0.md)). `--rank-log` is built, with `tools/rank_fit.py`. On 945 native-4K transitions, winners change 22% of the time. No weighted rule (margin, streak, neighbours) held +0.1% bytes on held-out spans: best +0.79% for −45% compile time. The same data shows **MADP P1 costs +1.25%**, so it is **now opt-in** (`--winner-ranking`, 2026-12-02, at the user's request). Only proven exclusions, which cannot change bytes, remain admissible |
| "Bounded optimisation exhaustion" | **Adopted as wording.** Every VVF output is exact by verification and smallest *within its declared search* (two candidates, piecewise off). It is never claimed optimal |
| Qualitative priorities (faces, text, flicker) | **Not admitted** for exact output. They are lossy-coder questions |
| Per-region declaration metadata | **Not admitted as a format change.** Per-brick facts (bytes, max error, pass) belong in the encoder report and the P1 snapshot log first |
| Competitive framework (variables, E–S grades, use-case profiles, no averaging) | **Adopted as the scorecard** for benchmark evidence. Matched fidelity is stated per row |
| Milestones M1–M8 | Tracked. **M1 met for lossless content** (−41/−49% against lossless AV1, two sources, one title). M2 depends on P1. M3–M6 not met. M7 is untestable on an AV1-derived source (VMT P1) |

## 5. Retained principles

- Publish what is already verified; never publish what is only estimated.
- Refinement that cannot change pixels (G4) needs no fidelity policy. Refinement that can change pixels needs a lossy coder first.
- Deferral is judged by what the deferred work buys. Piecewise bought ≤ 0.18% and was removed. Pass 2 buys 16–18% and is kept, but moved after the first playable file.
