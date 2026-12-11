# VVF — Shot-Spliced Prioritisation (SSP)

> **In short:** The idea: reuse whole earlier shots, as broadcasts repeat them. On a synthetic corpus of exact repeats it saves 31.75%, meeting its gate; a long-term-reference format (v15) is authorised. Its one real-footage win, coding scene cuts from scratch, became part of version 13.

**Directive:** VVF-SSP-001 (proposed architecture, priority high as submitted)
**Classification:** Structural-temporal encoding optimisation
**Status:** Phase P0 measurement done ([probe](../evidence/ssp-probe.md)). **Phase A gate met** on a synthetic exact-recurrence corpus ([corpus evidence](../evidence/ssp-corpus.md)): the P1 entry condition (≥10% real-coder whole-file saving, clean negative control, ≥5 admitted shots) holds on `ssp-broadcast` at 31.75%. **Phase B1 (v15 long-term-reference wrapper, presentation order = structural order, flat references, lossless reuse only) is authorized and in implementation**, gated on the same economic rule at emission time. The probe's one measured real-footage win, intra coding at cuts, landed as [VVF-TD-004](VVF-TD-004.md) Phase 4.
**Depends on:** [VVF-TD-003](VVF-TD-003.md) (bounded encoding, v12 bricks), [VVF-TD-004](VVF-TD-004.md) (v13 coder, used as the economic oracle).

## 1. Mandate as submitted

SSP separates presentation chronology from structural encoding order. Shots that are structurally congruent but not adjacent may share a foundation (an anchor, a consensus image or procedural definitions). Each member then carries only its residual, and a deterministic relativistic timestamp map restores presentation order. Admission is economic: a group is only admitted if B_SSP < B_independent (§7), with bounded memory, reference depth and seek latency. The governing principle: *encode structural continuity wherever it exists; preserve chronological continuity wherever it matters.*

## 2. Reconciliation with the repository

The directive (§21) was written without inspecting the repository. Against the tree as of 2026-11-30:

| Directive element | Existing implementation | Gap or conflict |
| --- | --- | --- |
| Shots, splice boundaries (§3, §4.3) | None. v8 `BRKS` break rules stop curve interpolation at declared ticks. v12 windows are fixed-length. | Shot detection exists only in the probe (`ssp_probe::detect_cuts`, agrees with ffmpeg `scdet` on 129 of 129 cuts) |
| Integer ticks, rational timebase (§4.2) | Every version: u32 ticks and a numerator/denominator timebase in the header. One frame per tick. | Variable frame durations, audio, subtitles and chapters are outside VVF's video-only scope |
| Four temporal domains (§4) | Presentation = decode order everywhere. v13 samples mode decodes in order at parse. | T_s ≠ T_p needs a presentation map; nothing reorders today |
| Fingerprinting tiers (§5) | None in the codec | Tier 0 thumbnails and Tier 3 real-coder verification exist in the probe |
| Economic admission (§7) | Already the rule: `compiler::experts` and `coded::encode_smallest` keep the smallest complete exact file, and the native reference is always retained | None. SSP would be one more candidate, measured the same way |
| Foundations, inheritance (§8) | v2 temporal dictionaries, v4 modulation base field, v10 HDLS persistent dots, v13 previous-frame prediction | No long-term or cross-shot reference |
| Random access, residency (§13) | v12 `TIDX` brick index, HDLS file-backed tile LRU, decoder `decode_frame` direct seeks for programmes | v13 samples mode has no restart points (TD-004 Phase 4) |
| Resource governance (§14) | TD-003 ledger, spill, bounded windows | None new |
| Record tags `SSPH`…`SSPC` (§11) | VVF allocates whole-file *versions* (1–13), not a general section directory. In-file tags in use: `CURV`, `BRKS`, `MONO`, `PROP`, `PMAP`, `ZONE`, `DOTS`, `LINE`, `CAMR`, `PLAN`, `RSDL`, `TIDX`, `TEND` | No collision. If ever built, SSP would be a new version (14) wrapping v13 children, like v12 |
| `vvf-ssp` crate (§15) | — | Premature: the only code is the probe, which belongs in `vvf-verify` like TD-004's |
| Mechanism portfolio (§10) | Built: curve modulation, null references, DCSS (DDCC), zonalism, approximate depth (v11), Mesut (optional), Padagonia (TD-003). Not present: Identical Neighbour Vectors, Unclism, Absolutes/Resolutes as defined there, edge-tone estimation, nVVF selection | The integration list names several mechanisms that do not exist |

## 3. Evidence (P0 probe)

On the full 17.5-minute multi-camera interview (130 shots, cameras alternating throughout, the directive's best-case genre), at 480×270:

- **Recurrence exists visually but not economically.** For 96 of 129 cuts, Tier 0 found an earlier frame within 120 s much closer than the frame before the cut. With the real v13 coder, no earlier shot beat intra coding by a measurable amount (2 cuts, 54 bytes). A block-switched, decodable predictor saved 1.3% of cut-frame bytes, about **0.02% of the file**, against the §17.4 target of at least 10%. Motion compensation (±16 px) did not help. Recurring set-ups share layout and colour, not samples: people move, framing shifts, and noise is independent between takes.
- **The cut itself is the real cost.** Samples mode predicts a new shot's first frame from the frame before the cut, and that cost 1.52× intra at 128 of 129 cuts. Coding it intra saves **0.61% of the file** and gives a restart point at every shot.

## 4. Roadmap (revised by the evidence)

| Phase | Deliverable | Exit gate |
| --- | --- | --- |
| **P0. Architecture and baseline** (**done**, uncommitted) | Reconciliation (§2), probe, shot detection, Tier 0 screening, economic oracle on the v13 coder | Met for the real interview corpus. Release gates G03 (economic rejection) and G07 (demonstrable compression gain) are answered *negatively* for this content. |
| → TD-004 (**done** as [TD-004 Phase 4](../evidence/td004-phase4.md)) | **Cut-aware samples mode**: key frames (intra, fresh models) at estimated cuts, which are restart points | Size on the interview at least 0.5% smaller. Exact round trips. Seek from any shot start without decoding earlier shots. **Status:** met. 0.61% smaller at 240×135, 162 keys, exact at 200 random seeks. |
| → Phase A (**done**, [corpus evidence](../evidence/ssp-corpus.md)) | Exact-recurrence corpus generator (broadcast/slides/mixed + independent control) and the P1 entry gate measured on the real v13 coder | **Met on ssp-broadcast: 31.75% whole-file saving, negative control −0.02%, 7 admitted shots at ≈35.6% each.** Synthetic exact recurrence only; no real-footage claim. |
| P1 → Phase B1 (**authorized**, in implementation) | v15 long-term-reference wrapper over v13 children; causal references, flat depth ≤ 1; presentation order = structural order (B1); bounded residency; economic admission with the independent encoding retained; `--no-ssp` ablation | Whole v15 file strictly smaller than the best independent keyed-v13 file on the gate corpus; exact reconstruction; byte determinism; random access from shot starts; v15 rejected on any fault. Reordered presentation (PORD) and deeper reference chains remain gated on future evidence. |
| P2–P7 | Fingerprinting, differential classes, governance, integration, hardening, streaming | Inherit P1's gate. Re-plan from P1 evidence. |

## 5. Retained principles

These hold whether or not SSP is built, and they match what VVF already does:
- complete-file economic admission, with the independent encoding always available;
- no interpolation across splice boundaries;
- integer ticks;
- validation of every dependency before use;
- no mandatory Mesut or Padagonia decoder dependency.

## 6. Non-goals

- **Admission by similarity.** Neural or perceptual similarity is not admission evidence. The probe found thumbnail distance does not predict a coding win.
- **Lossy reuse.** SSP shall not trade accuracy for size. A lossy foundation belongs to lossy profiles under a separate decision.
