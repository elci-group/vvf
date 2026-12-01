# VVF-TD-002 Phase 03 — Dynamic Zonalism: zone trees (version 15)

**Directive:** [VVF-TD-002](../directives/VVF-TD-002.md) §4, [reconciliation](../directives/VVF-TD-002-reconciliation.md) Phase 03
**Date:** 2026-12-01
**Status:** implemented code-first and merged into the `main` working tree, uncommitted. Measured on the merged tree ([merged measurement](merge-measurement.md)).

## Why this phase

The reconciliation lists v6 (DCSS, nulls), v7 (rectangular schedule sharing), v8 (temporal curves, break rules) and v9 (property video) as built, and the RBGW deltoid as rejected. Phase 03 was the next roadmap phase with nothing on the wire: `vvf_core::zones` held a validated logical registry (descriptors, depth, cycle checks) that no file format used, and v7 expands its rectangles into plain per-pixel schedules.

## What was built

| Part | Where | What |
| --- | --- | --- |
| Model | `crates/vvf-core/src/zone_tree.rs` | `ZoneTree`, `Zone`, `ZonePayload` (fill, or nested complete file); `validate_tree` (registry rules, child inside parent in space and time, class/payload consistency, nested geometry); `composition_order` (parents and dependencies first, then priority, then identifier); `composite` (overwrite, saturating add, max) |
| Wire | `crates/vvf-container/src/zoned.rs`, [spec](../../specs/reference-v15.md) | Version 15 (14 is SS-R regions). Nested payloads restricted to v1–v7 and v13, so trees never recurse; payloads parse under the remaining output limit |
| Decoder | `crates/vvf-decoder/src/zoned.rs` | Direct per-tick reconstruction in composition order |
| Planner | `crates/vvf-compiler/src/zoned.rs` | Background = commonest never-changing colour; 8×8 blocks classed quiet / fill / dynamic; greedy disjoint rectangles; dynamic zones compiled with the native expert (and v13) over the ticks where they differ from the background. Admission (§4.8): kept only when the complete file is strictly smaller and decodes to the same frames; a resource limit keeps the current file |
| CLI | `apps/vvf-cli/src/main.rs` | Opt-in `--zone-tree` on `encode` and `benchmark` (the ablation switch is its absence); `decode`, `inspect`, `verify` and the encoder's own verification read v15 |

## Tests

- `crates/vvf-verify/tests/zone_tree.rs` (5 tests):
  - a hand-built tree with a fill parent, a nested child, an additive overlay that depends on the child and a max-composited high-priority fill round-trips byte for byte, composites in the normative order and equals an independent painter at every tick, with direct seeks;
  - every truncation, a trailing byte and every single flipped byte are refused;
  - structurally invalid trees are refused at encode, and wire-level defects (flags, reserved byte, class, composition, payload kind) with recomputed checksums at parse; a tree nested in a tree is `Unsupported`; header and output limits are enforced;
  - a planned tree for a mostly static clip has the expected background, fill and time-bounded nested zones, reconstructs exactly, and is admitted only when smaller;
  - noise has no zone structure and keeps the current file.
- `apps/vvf-cli/tests/zone_tree.rs`: `encode --zone-tree` never exceeds the default encode; a selected tree inspects as `wire_version=15`, verifies and decodes byte-identically; without the flag no v15 file is written.

## Measured after merge

| Source | default | `--profile storage` | `--zone-tree` | Time, default → zone-tree |
| --- | --- | --- | --- | --- |
| 480×270×32 | 570,127 | 543,224 | **554,225** (tree admitted) | 3.4 → 7.8 s |
| 960×540×8 | 61,003 | 61,003 | 61,003 (kept) | 2.0 → 5.4 s |
| 1920×1080×2 | 341,392 | 341,392 | 341,392 (kept) | 3.8 → 6.7 s |
| 960×540×32 | 1,111,540 | 1,111,540 | 1,111,540 (kept) | 13.2 → 27.8 s |
| 30 s clip, 240×135 | 5,215,042 | 5,215,042 | 5,215,042 (kept) | 137 → 141 s |

All files decode exactly. A tree was admitted on one source of five, and even there `--profile storage` was smaller. Planning cost up to 2.1× the default encode. The flat planner finds few zones in camera footage that are worth their cost.

On the 48×24×16 CLI fixture a 3-zone tree was admitted at 3,297 bytes against 3,423 for the selected v13 file (a unit fixture, not a measurement).

## Open

- The planner is flat: hierarchy, dependencies and non-overwrite rules are in the format and decoder but not planned.
- Class transitions with hysteresis (§4.6, Phase 3.2), a persistent zone cache keyed by change (3.3) and occlusion recovery (G06).
- `--zone-tree` decodes the selected scene to plan from its frames, so it holds a full decoded copy during planning; that allocation is not charged to the encode ledger yet. It is not combined with `--tiled`.
