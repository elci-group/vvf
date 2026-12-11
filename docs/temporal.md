# Temporal scenes (experimental v8)

> **In short:** Format version 8 wraps an unchanged base file and adds curves that shift the whole scene, or rectangular zones of it, over time, plus *break* rules for sparse exceptions. A candidate is kept only if it decodes exactly and the whole file is strictly smaller.

Version 8 implements the directive VVF-TD-002 Phase 04 temporal curve engine
and break-rule profile. A v8 file wraps an unchanged version 1–7 base file and
adds two length-bounded sections: `CURV`, holding an optional scene root
offset curve and up to 256 rectangular zonal delta curves, and `BRKS`, holding
differential break populations and break rules. `MONO` remains a reserved,
untransmitted tag. The normative semantics and byte layout are in the
[v8 profile](../specs/reference-v8.md). The v1–v7 layouts and readers are
unchanged, and `parse_scene` keeps rejecting v8 bytes.

## APIs

- `vvf_core::temporal` holds `TemporalScene { base, temporal }`, validation
  that is total and fails closed before evaluation, and the only evaluation
  path (`evaluate_region`, `prepare_tick`, `evaluate_pixel`). For each pixel
  and tick the order is: gate, gain, root offset, zonal delta, per-pixel
  modulation, gamut check, the single winning break rule, then a second gamut
  check. Precedence is highest priority, then lowest table ordinal. A rule
  expires structurally at the end of its half-open tick range. Out-of-gamut
  values are rejected, never clamped.
- `vvf_container::{encode_temporal_scene, parse_temporal_scene,
  inspect_temporal_scene}` write and read the wrapper. Parsing bounds every
  count by its minimum record size before allocating, and rejects
  noncanonical varints, unknown tags, trailing bytes and embedded v8 bases.
- `vvf_decoder::temporal::TemporalDecoder` decodes frames, regions and
  sequences under the same output and work limits as `Decoder`. It reads no
  history, so a direct seek equals sequential decoding.
- `vvf_compiler::temporal::lift_break_rules` and the `temporal-breaks` expert
  lift sparse exceptions in field-only scenes into rules and populations, and
  promote dense pixels that share one whole-domain delta into zonal curves. A
  candidate is admitted only if it reconstructs every pixel and tick exactly
  and the complete file is strictly smaller than the current selection.

```sh
bin/vvf encode input.rgbv -o out.vvf --profile storage --max-error 0
bin/vvf inspect out.vvf          # wire_version=8 ... break_rules=N
bin/vvf encode input.rgbv -o ref.vvf --profile storage --no-temporal-breaks
```

## Retained result

The following was measured on the 16×12, 32-tick synthetic fixtures compiled
field-only (`--max-error 0 --no-motion --no-gain-curves
--max-break-diff-depth 0`). Every row decoded byte-identically to its source.

| Fixture | Native reference | v8 candidate | Selected |
| --- | ---: | ---: | --- |
| moving | 5,108 | 3,356 (38 rules, 1 population) | v8 |
| illumination | 22,308 | 3,294 (1 zone) | v8 |
| exceptions | 22,308 | 3,428 (2 zones) | v8 |
| flash | 4,105 | 2,960 | v9 (2,554) |
| cut | 4,865 | 2,924 | v9 (2,540) |
| static, noise, repeat | — | not admitted | native |

These are synthetic byte counts. They are not a codec comparison, and they
make no claim about wall-clock speed, energy use or AV1 parity. With default
compile options the `exceptions` fixture compiles to v4 modulation instead,
which this field-only expert reports as ineligible.

## Boundaries

- Base scenes containing motion caches are rejected (`Unsupported`).
- Break rules target field RGB only and carry no reference property.
- Populations nest exactly two levels.
- The compiler lifts exceptions only around a constant persistent value, uses
  priority 0 for rules that never overlap, emits no root curve or zone
  hierarchy, and never writes a v7 base. The parser accepts all of these.
- The density threshold is applied per pixel, which is more conservative than
  the directive's per-region rule.
- Encode and parse split the work budget differently, so a file encoded at an
  exact work limit is not guaranteed to parse under the same limits.
- No VVF-TD-002 enterprise acceptance gate is qualified by this increment.
