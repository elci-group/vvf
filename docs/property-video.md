# Property-backed video (experimental v9)

> **In short:** Format version 9 stores shared *properties* (named curves with breaks) and maps rectangles of the picture onto them, so a colour trajectory shared by a whole region is stored once. Explicit profiles consider it alongside the other experts; `--no-property-video` turns it off.

The property runtime is now connected to a video bitstream and decoder. A
version-9 file stores generic scope, definition, curve and break records in
`PROP`. A `PMAP` partition binds three property keys to each rectangle's RGB8
channels. Definitions persist across the clip, so shared channel trajectories
are stored once and referenced by their visual domains.

Version 8 is the separate [temporal-scene format](temporal.md). Property
video uses version 9 so the two ABIs never overlap. The
existing version-1–7 byte layouts and readers remain unchanged. See the
[v9 wire specification](../specs/reference-v9.md).

## APIs and reconstruction

`vvf_core::property_video::PropertyVideo` contains the timeline, generic
property document and rectangular patches. Its `runtime` method validates
the scope hierarchy and exact, nonoverlapping frame partition, then prepares
a separately owned property runtime under cumulative work and memory limits.

`vvf_container::property_video::{encode_property_video,parse_property_video}`
write and read the version-9 representation. The parser rejects unknown
kinds, invalid counts, noncanonical/overflowing integers, malformed sections,
corruption and invalid geometry. Parsing prepares sufficient state for direct
random access; playback does not replay earlier frames. `parse_scene` remains
the version-1–7 API rather than expanding properties into raw frame history.

`vvf_decoder::property_video::PropertyDecoder` supports frames, cropped
regions and sequences. RGB values must resolve to integer samples in 0–255.
Missing, invalidated and out-of-range values produce typed errors. Valid zero
values render as zero. No clipping or transparency is inferred from an absent
property. Curves and definitions resolve first; one applicable replacement or
additive break then applies according to the existing property precedence
contract. At the break's half-open end, the underlying value resumes.

Patches can span rows. The decoder writes their intersections into the output
rectangle by coordinate, preserving the same result regardless of patch shape.
Every query includes resident state, output and bounded differential scratch
in its memory envelope. Sequence queries share one work allowance across all
returned frames. Structural parsing does not prove every property is defined
and in gamut at every tick; reconstruction checks those conditions at query
time, and compiler admission verifies its required fidelity against source.

Precedence resolves per tick: within the nearest applicable scope the highest
precedence wins, and equal precedences keep the earliest table record
(lowest table ordinal), so overlapping hand-authored files resolve
order-independently. Replay of earlier ticks never occurs.

The compiler's sparse-break admission is per scalar trajectory: a trajectory
whose non-modal runs are at most one eighth of its length stores a modal
constant plus replacement breaks; anything denser falls back to an exact
curve. This is intentionally more conservative than the directive's
per-region pixel-ticks/product promotion rule, and admission remains
never-bigger against the complete candidate.

A deterministic mutation wave covers `parse_property_video` (canonical
varints, section-length interplay, accepted-file canonicality); see the
[fuzz report](evidence/property-video-fuzz.txt). Module tests additionally
assert the property expert's decode equals the canonical `Gate::sample`
path sample for sample.

## Compiler and CLI

The property expert currently accepts field-only scenes. It samples exact
channel trajectories, shares identical scalar trajectories, represents
constants once, and uses endpoint-linear curves only when they reproduce
every sampled tick. Other trajectories retain exact integer-tick knots.
A second candidate uses modal constants with sparse replacement breaks;
complete encoded bytes decide between the property representations.

Identical trajectories are shared through an ordered dictionary, so work
grows with samples times the logarithm of the distinct-trajectory count and
memory with the distinct trajectories, not with every pixel channel. A pixel
whose gate schedule equals its upper or left neighbour's reuses that
neighbour's keys without resampling; the comparison is charged by schedule
payload. Patches are maximal equal-key row runs that extend downwards while
the row below repeats the same span and keys, so a frame of shared columns or
flat regions needs a few hundred rectangles rather than one per row run. The
partition must stay within the runtime's patch cap (the smaller of
`max_dictionary_entries` and 65,536); a finer partition fails as
`Limit("property compiler patches")`.

When an expert exhausts its budget, the selector's measurement reason names
the limit that fired, for example `candidate exhausted its assigned resource
budget: property compiler patches`.

Explicit `--profile storage|lossless|balanced` compares this candidate with
the native reference and zonal sharing. The selected complete file must be
smaller than the retained selection; hard source error and resource limits
remain in force. Lossless CLI compilation requires a zero error bound and
checks exact source equality before writing output.

```sh
bin/vvf encode input.rgbv -o selected.vvf --profile storage
bin/vvf inspect selected.vvf
bin/vvf verify selected.vvf --conformance
bin/vvf decode selected.vvf -o reconstructed.rgbv
bin/vvf benchmark input.rgbv --profile storage --no-property-video
```

`--no-property-video` disables the new expert for ablation. `--zones` without
an explicit profile retains the existing v7-only candidate path. Benchmarking
with `--cache-zones` restricts selection to experts supported by the field
cache. Decoding ignores the flag on a property video — its property decoder
handles the scopes and breaks directly — and `--cache-zones` on v1–v7 scenes
falls back to the standard decoder with a notice whenever the scene wraps
gain, modulation or motion, or when the cache's bounded construction or
envelope would reject what the reference decoder accepts.

## Qualification

This is restricted RGB8 property-video support. Arbitrary spatial masks,
overlapping/nested composition, geometry transforms, trajectory-valued breaks,
external codecs and distributed reconstruction remain future work. Unused
scalar definitions may express nonchromatic attributes, but v9's renderer
binds only RGB channels. No enterprise gate or codec superiority is claimed.
The [validation record](evidence/property-video-validation.json) retains
commands, source hashes and measured results. The [graded analysis report](evidence/property-video-uni.json)
records outstanding release limitations separately.

## Retained measurement

The deterministic 8×1, 64-frame shared-red-channel fixture produced a
1,732-byte native reference and a 439-byte selected v9 file. Disabling the
property expert retained 1,732 bytes. The decoded RGBV source matched exactly.
This measures a constructed VVF-to-VVF case, not AV1 or real-world footage.
The release workspace suite, Clippy, formatting and all 36 Deliver checks
passed. Source hashes remained unchanged during qualification. The graded
analysis remains provisional at 73/100, below the required 80; reviewed
findings and analyzer-scoping limitations are retained in the validation
record rather than treated as passing release gates.
