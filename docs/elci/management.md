# Management

## Milestone plan

VVF-001 is the foundational experiment: normative restricted profile, compiler, standalone decoder, exact and bounded-lossy corpus, cost reporting and conventional baseline. VVF-002 implements and measures optional dictionary storage reuse and stationary fields with translated cached objects; the decoder supports ordered overlap while the compiler detects only one exact reusable sprite. VVF-003 adds illumination CCM and a direct independent-delta ablation. Broad optimisation, GPU/SIMD, streaming and production qualification follow only after measurable value. No calendar commitments are inferred from the directive.

## Decision register

D001: standard-library-only safe Rust runtime to reduce decoder surface. D002: canonical RGB8 fixtures with one integer tick/frame; Y4M colour management deferred to prevent unqualified lossless claims. D003: signed integer delta interpolation with ties away from zero; no normative floating point. D004: self-contained per-pixel schedules with direct seeks in experimental wire version1, CRC32 for accidental corruption only. D005: pinned local lossless FFV1 and AV1 baselines for sprint1; structured clips currently lose to AV1. Broader matched-quality AV1/HEVC/VVC studies remain required. D006: candidate byte minimisation with hard error/work bounds, not the full joint objective. D007: adopt the supplied PAMPER v0.0.1 canonical 83-artefact catalogue with exact IDs and prerequisite mappings; record the 21 authored artefacts as unapproved drafts and retain the remaining 62 as missing/planned. No approvals or full-framework compliance are inferred from implementation.

## Dependency register

Core and runtime have no third-party Cargo dependencies. Workspace path dependencies are pinned by the repository and Cargo.lock. Rust/Cargo stable, rustfmt and Clippy are required. baby/deliver/uni are ecosystem tooling; local CLI execution requires none of them. Python3, GNU time and pinned FFmpeg are optional benchmark tools. CI uses checkout v4 and rust-toolchain stable; immutable action hashes/toolchain pinning remain production release requirements.

## Risk register

Critical: metadata growth; noise currently expands versus raw. High: bounded search can reject long/large input; no real-time guarantee. Critical: malformed input; bounded counts, fallible reservations, no unsafe, checksum and adversarial tests mitigate but do not prove absence of defects. Critical: deterministic arithmetic portability; cross-platform corpus verification remains open. High: benchmark bias from tiny synthetic sources and FFV1 GOP1; retain limitations/results. High: patent and prior-art overlap; commercial review outstanding. High: canonical PAMPER coverage and independent approvals remain incomplete; 21 substantive drafts are mapped and 62 catalogue artefacts are missing/planned. The supplied registry is available; full canonical compliance is not claimed. Each later feature requires a separate measured ablation and resource policy.


D008: retain wire version1; define experimental version2 for bounded dictionary and sprite resources. D009: dictionary parsing expands logical gates, so no runtime evaluation-sharing claim is made. D010: motion search requires observed strict-majority backgrounds, exact sprite reuse and exact whole-file verification; choose only strict byte savings. D011: A/B/C plus motion-only lossless ablations retain all eight synthetic fixtures and repeated byte determinism, including unsupported tracking cases that fall back to independent gates.

D012: add a bounded v4 experiment for shared additive RGB trajectories and
one differential parent level. Keep the existing scene as a whole-file
fallback, require exact candidate reconstruction, and preserve integer-tick
seeks. Flat and grouped ablations remain separate; no hierarchy-specific,
conventional-codec or energy advantage is inferred. The broader common-cause
illumination roadmap, including multiplicative gains and robust roots,
remains incomplete.
