# Expert selection

The compiler exposes a deterministic selector over an already compiled VVF
`Scene`. The current versioned registry contains `native-reference` (v1–v6)
`zonal-sharing` (v7), and `property-video` (v9). Selection measures encoded complete-file sizes and
chooses zonal sharing only when the resulting bytes are strictly smaller.
Every result therefore remains no larger than its native reference.

`lossless`, `storage`, and `balanced` profiles (also `L`/`VVF-L`, `S`/`VVF-S`,
and `H`/`VVF-H`) currently require exact reconstruction of the supplied
`Scene`. The selector does not recompile source samples and makes no claim
that a scene previously compiled with nonzero error is lossless against its
original source video. A source-video caller that requires losslessness must
compile with `max_error = 0` and verify that output against the source.

The reference and optional expert search each receive at most half of the
configured `max_work`, so the total assigned work stays within the cap. The
reference stage can use its whole share to select among native encodings; it
is not an unbudgeted global optimum. The optional search receives only the
remaining `max_output_bytes` after retaining the reference and both expert
measurements. A resource-limit failure in the optional search keeps the valid
reference. Unsupported gain, modulation, or motion scenes are reported as
ineligible for zonal sharing. Measurements are encoded byte counts and
eligibility results only; the selector does not estimate or claim decode
latency or energy use.

`select_encoding_with_experts` accepts an explicit subset of the registered
experts for capability constraints and ablation. The native reference must
remain enabled; unknown or duplicate descriptors are rejected before encoding.
Property-video records are rendered by their own decoder; callers must dispatch
v9 bytes to the property-video parser instead of `parse_scene`.
