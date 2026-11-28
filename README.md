# VVF — Vectoral Video Format

Experimental Rust reference implementation of Sprints VVF-001 and VVF-002, with restricted SS-1 storage and additive shared-curve experiments. This repository tests independently gated pixel timelines; it does not claim a production codec or general compression advantage. All runtime crates use safe Rust and the standard library only.

The compiler fits constant section means, endpoint-linear functions and piecewise-linear curves, and falls back to exact raw samples. A deterministic byte-cost dynamic programme selects gate boundaries separately for every pixel. An optional container dictionary shares normalized temporal functions while preserving each gate’s reference and interval. Optional opaque translated sprites composite over a persistent field. The container parser and decoder require no compiler, inference system, filesystem or network access. Integer-tick frame/region/sequence queries seek directly into validated pixel schedules.

## Build and try

```sh
cargo test --workspace --locked --offline
baby --install-dir "$PWD/bin" --no-boar --no-clean
bin/vvf generate flash -o /tmp/flash.rgbv
bin/vvf encode /tmp/flash.rgbv -o /tmp/flash.vvf --profile balanced
bin/vvf inspect /tmp/flash.vvf --gates --functions --motion
bin/vvf verify /tmp/flash.vvf --conformance
bin/vvf decode /tmp/flash.vvf -o /tmp/flash.decoded.rgbv
bin/vvf benchmark /tmp/flash.rgbv
```

For lossy compilation, add `--max-error 3`: every reconstructed RGB8 channel differs from its canonical source by at most three integer levels. Default error zero is exact. Outputs must not already exist. `generate` accepts `static`, `gradient`, `flash`, `cut`, `noise`, `repeat`, `moving`, `overlap`, `illumination`, `exceptions`, `correlated`, `exposure` and `colour-gain`. Disable features independently with `--no-shared-functions`, `--no-motion`, `--no-subspacing`, `--no-dcss` and `--no-null-classing` on encode/benchmark. Set `--max-break-diff-depth 0 --no-gain-curves` as well to reproduce the original independent-gate codec. `inspect` reports aggregate mode, gate and payload counts; no verbose gate dump is implied.

The CLI currently ingests/emits the documented RGBV RGB8 fixture interchange format, not Y4M. The future Y4M/AV1/VVC command contract remains a roadmap item. The CLI supports balanced, lossless and storage profiles, with a 64-tick candidate search horizon and a bounded fitting-work budget; larger clips can return a typed limit error. References store section means for constants and the first sample for predictive/raw gates. RGB8 channels are reconstructed as supplied, without colour conversion or transfer-function inference.

## Evidence and boundaries

[Original reference profile](specs/reference-v0.md), [dictionary/motion extension](specs/reference-v2.md), [SS-1 extension](specs/reference-v3.md), [shared-curve extension](specs/reference-v4.md), [global-gain extension](specs/reference-v5.md), [DCSS/null-scope extension](specs/reference-v6.md) (directive [VVF-TD-002](docs/directives/VVF-TD-002.md), [reconciliation](docs/directives/VVF-TD-002-reconciliation.md)), [rectangular schedule sharing](specs/reference-v7.md), [reproducible benchmark](docs/benchmark.md), and [PAMPER artefact map](docs/elci/registry.md) explain the current implementation and evidence classifications. The local AV1/FFV1 experiment compares exact decoded RGB samples and retains every result. VVF is larger than AV1 on the four structured synthetic clips. This is not a perceptually matched lossy study or a real-world performance result; HEVC/VVC remain unmeasured.

Sprint VVF-002 adds dictionary storage sharing and integer-translation motion caches. The parser expands shared functions into bounded independent gate payloads: this reduces stored bytes, not repeated function evaluation or pixel output work. The motion compiler searches for one reusable binary-mask sprite over an observed strict-majority static background; it rejects changing appearance, changing masks, unknown background and uneconomic candidates. The decoder accepts multiple explicitly ordered sprites, including overlap, while automatic multi-object tracking remains unsupported. Underlying pixel programmes are retained when covered and revealed unchanged afterward.

The SS-1 experiment shares an exact integer RGB baseline and direction across each eligible row for the whole clip. References, endpoints, knots and raw colours become one-byte scalars on disk; parsing expands them back into ordinary RGB gates. Version3 is emitted only when its complete file is smaller than the same scene encoded without subspacing; optional search-limit exhaustion retains the baseline. `inspect` reports modelled rows and descriptor bytes. This preserves direct seeks and the existing error budget, but does not reduce steady-state RGB evaluation. Arbitrary regions, SS-0/SS-2 and changing bases remain unsupported. [Retained tests and byte counts](docs/evidence/subspacing-tests.txt) cover exact/lossy fixtures, all gate types, mixed rows, dictionaries, motion and malformed inputs.

Bounded common-cause modulation now adds shared additive RGB curves over a persistent field. `--max-break-diff-depth 0..2` disables the experiment, permits flat shared curves, or also permits one parent level (default two). The decoder evaluates shared curves once per requested timestamp before motion overlays. Compiler candidates must reconstruct source RGB exactly and beat the complete baseline file, including assignments and wrapper overhead. `generate illumination` and `generate exceptions` provide constructed test sources. [Experiment and limitations](docs/modulation.md) distinguish supported differential reconstruction from any measured hierarchy-specific savings.

Exact shared-curve fitting is enabled by default. It compares flat and parent-relative fits against the already verified dense scene, removing knots only when all integer-tick colours remain exact. Disable it with `--no-curve-fitting`. [Curve fitting and BR-D evidence](docs/curve-fitting.md) document the bounded search and correlated-group fixture; the v4 wire layout is unchanged.

Global multiplicative RGB gain is an independent optional experiment, enabled by default and disabled with `--no-gain-curves`. It infers bounded Q8 coefficients over frame-zero detail, verifies exact source reconstruction and chooses only a complete-file improvement over the existing additive/fitted result. [Gain arithmetic, v5 format and evidence](docs/gain.md) describe the restricted scope. Regional gain groups and joint gain-plus-offset inference remain deferred.

General resource graphs, checkpoint resources, scaling/rotation/affine motion, streaming, HDR, continuous coverage-guided fuzzing and production qualification remain unimplemented. Wire version1 remains readable, and the encoder emits it when a version2 extension offers no whole-file size benefit. The extension is experimental and unsupported features fail explicitly. Arbitrary integer ticks within the clip are addressable without replay; fractional/sub-tick sampling is unsupported. Bit-exact arithmetic is tested locally; cross-platform interoperability has not yet been demonstrated independently.

## Rectangular zonal storage (VVF-TD-002)

`encode` and `benchmark` accept opt-in `--zones`. Identical temporal schedules
share rectangular domains only when the complete v7 file is smaller than the
existing encoding. `inspect` reports `zones` and `zone_bytes`. Parsing expands
them into existing pixel schedules. The opt-in `decode --cache-zones` path
reuses identical field schedules and persistent constant gate results; it
reports evaluations, cache hits and output writes, and falls back to the
standard decoder with a notice for wrapped scenes or tight envelopes so its
acceptance never diverges from the reference.
See [wire specification](specs/reference-v7.md) and [scope and evidence](docs/zonalism.md).

## Directive development APIs

Explicit `--profile lossless|storage|balanced` selects measured native or zonal
encoding. The lossless CLI profile rejects nonzero `--max-error`; all profiles
verify the configured source error bound. A versioned expert register reports
complete candidate file sizes and retains its native reference on rejection.
`vvf_core::properties` adds a general scalar scope/curve/break runtime API;
its generic records can now be serialized in experimental property-video v9. See the
[Luna swarm implementation scope](docs/luna-swarm.md) for interfaces, evidence
and remaining work.

## Property-video representation

Version 9 stores shared scalar properties, curves and bounded replacement or
additive breaks, with a rectangular RGB patch map. The property decoder handles
frames, regions and direct seeks without replay. Explicit profiles consider
this expert alongside native and zonal encodings; `--no-property-video` disables
it for ablation. See the [scope and wire contract](docs/property-video.md).

## Temporal scenes

Version 8 wraps an unchanged v1–v7 base with a root offset curve, rectangular
zonal delta curves, and bounded break rules and populations that have explicit
precedence and structural expiry. The `temporal-breaks` expert lifts sparse
exceptions in field-only scenes and admits a candidate only after exact
reconstruction and a strictly smaller complete file. `--no-temporal-breaks`
disables it for ablation. See [temporal scenes](docs/temporal.md) and the
[v8 profile](specs/reference-v8.md).

## Feature ablation

```sh
python3 tools/ablation.py --vvf bin/vvf --output /tmp/vvf-ablation-new
```

This runs independent gates (A), dictionaries (B), dictionaries plus motion (C), motion alone, and all features including subspacing on the original eight fixtures plus constructed illumination and exception sources. Historical A/B/C and motion-only configurations explicitly disable subspacing; A/B/C/D disable modulation, while E/F measure dense flat and depth-two search. G/H enable exact fitting with flat and grouped curves; A–F explicitly disable fitting. A–H disable gain; I compares the global-gain candidate over thirteen fixtures. Each configuration must reconstruct exact RGB and emit identical bytes when repeated. [Ablation evidence and limitations](docs/ablation-002.md) retain gains and regressions. The earlier [AV1 comparison](docs/benchmark.md) remains part of the record.

## Acceptance

```sh
python3 tools/sync_docs.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked --offline -- -D warnings
cargo test --workspace --release --locked --offline
deliver --spec deliver.toml --allow-commands --strict
uni --fail-under 80 .
```

CI checks debug and release reconstruction, parser mutations, malformed intervals/counts, and resource budgets. `uni` is a local ecosystem tool, not a Cargo dependency. Inspect its findings even when the numeric threshold passes. The original, [SS-1](docs/evidence/subspacing-uni.json), [modulation](docs/evidence/modulation-uni.json) and [curve-fitting `uni` snapshots](docs/evidence/curve-fit-uni.json) scored **73/100**, below the requested80 threshold; [reviewed findings](docs/evidence/analysis-notes.md) include tool defects and open release limitations. The wave-4 remediation snapshot ([wave5-remediation-uni.json](docs/evidence/wave5-remediation-uni.json)) retains the same provisional score and analyzer-scoping defects; [review remediation](docs/evidence/review-wave4-remediation.md) records each finding's disposition. The current snapshot scores **92.8/100** after [analysis remediation](docs/evidence/analysis-remediation.md), with no threshold lowered. Canonical PAMPER coverage is21/83 draft artefacts, with62 explicitly missing and none approved. Experimental implementation license: MIT.
