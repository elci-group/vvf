# Expert selection

> **In short:** With an explicit `--profile`, several alternative encoders (*experts*) each build a complete file, and the smallest that reconstructs exactly is kept. So the result is never larger than the plain native file, and the work spent searching stays within the configured cap.

The compiler exposes a deterministic selector over an already compiled VVF
`Scene`. The current versioned registry contains `native-reference` (v1–v6)
`zonal-sharing` (v7), `property-video` (v9) and `temporal-breaks` (v8).
Selection measures encoded complete-file sizes and chooses an optional expert
only when its resulting bytes are strictly smaller than the current selection.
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
v9 bytes to the property-video parser instead of `parse_scene`. Likewise,
v8 temporal scenes are parsed with `vvf_container::parse_temporal_scene` and
rendered by `vvf_decoder::temporal::TemporalDecoder`; the CLI dispatches both by
the header version. The `temporal-breaks` expert accepts field-only scenes and
admits a candidate only after checking exact reconstruction of every pixel and
tick; see [temporal scenes](temporal.md). The CLI's `--no-property-video` and
`--no-temporal-breaks` flags each disable one expert for ablation, and
`--cache-zones` restricts selection to the native and zonal layouts.
