# VVF-TD-002: Luna swarm development increment

> **In short:** A record of the TD-002 increment that three agents built in parallel: the property runtime, the field reconstruction cache and measured expert selection, with the commands to try each.

This increment was implemented by three `gpt-6-luna` agents working on
separate files, with integration and review by the primary agent. Their
assignments were the property runtime, field reconstruction cache, and
measured expert selection. The resulting code remains an experimental
reference implementation; no enterprise acceptance gate is qualified.

## Runnable interfaces

```sh
bin/vvf encode input.rgbv -o output.vvf --profile lossless
bin/vvf encode input.rgbv -o smallest.vvf --profile storage
bin/vvf decode smallest.vvf -o decoded.rgbv --cache-zones
bin/vvf benchmark input.rgbv --profile storage --cache-zones
```

The lossless CLI profile requires `--max-error 0` and verifies exact source
samples before writing the output. Storage and balanced profiles preserve
the supplied compiled scene, subject to the source compiler's explicit error
bound. All currently registered experts use the same exact reconstruction
contract; the selector makes its choice using complete measured file sizes.
The CLI prints the selected expert, reference size and candidate results.
Omitting both `--profile` and `--zones` retains the existing encoding path.

Cached decoding accepts field-only scenes. Gain, modulation and motion
wrappers require the existing decoder; an explicit `--cache-zones` request
for those mechanisms is rejected before an output is written. Cached
decoding reuses constant gate results across timestamps and samples a shared
schedule once per request. It still writes output pixels. The counters
`gate_evaluations`, `cache_hits` and `pixel_writes` distinguish those costs.
Parsing v7 still expands the wire representation before cache construction;
this increment does not eliminate that startup allocation.

## Property runtime

`vvf_core::properties` is a general scalar property API, independent of the
pixel container. It supports hierarchical scope lifetimes, constant values,
integer curves, inherited values, differential values and explicit
invalidation. Missing, invalidated and zero-valued properties are distinct.
Timed replacement/additive breaks have deterministic precedence and expiry;
direct queries evaluate the relevant definitions without historical replay.

The property API does not introduce a new bitstream version or make the
compiler infer arbitrary properties from source footage. It is not yet wired
into the media pipeline. Geometric/chromatic derivation, spatial break masks
and curve-valued breaks remain future work. See the adjacent module's API
documentation for arithmetic and precedence rules.

## Validation and boundaries

The CLI integration regression covers storage admission, exact cached decode,
benchmarking, source-lossless enforcement and rejection of unsupported cached
wrappers. Module tests cover property resolution, break expiry, cache seeks,
gate modes and resource limits. Existing v1–v7 conformance tests remain part
of the workspace suite. Retained command results and source hashes are in
[the validation record](evidence/luna-swarm-validation.json); the full graded
analysis snapshot is [retained separately](evidence/luna-swarm-uni.json).

This increment does not implement arbitrary zonal boundaries, nested runtime
composition, class transitions, external AV1 payloads, advanced chromatic
experts or distributed reconstruction. No codec superiority, cross-platform
qualification, energy saving or wall-clock acceleration is inferred from
synthetic byte counts or evaluation counters.

## Retained result

The constructed 32×8, eight-frame two-region fixture produced 3,816 bytes
with the existing native selector and 191 bytes with the storage profile.
Cached sequence reconstruction evaluated 9 gates, recorded 7 persistent
constant hits and still wrote all 2,048 output pixels. Decoded RGBV matched
the source exactly. These are synthetic byte/evaluation counts, not a codec
comparison or a claim about wall-clock speed or energy.

The full release workspace suite, Clippy, formatting and all 29 Deliver
checks passed. The graded analysis remains provisional at **73/100**, below
80. Its Poka prerequisite rejected the `lwoodz` identifier and that analyzer
also timed out. Other platform, structure and governance findings remain
open; the validation record distinguishes reviewed test assertions from
production paths. No analysis threshold was lowered.
