# Architecture

Evidence: Implemented; local behavior Verified by workspace tests. Six crates separate core numeric/types, candidate compiler, binary container, decoder, verification sources and CLI. The normative [reference profile](../../specs/reference-v0.md) defines integer ticks, RGB8 channels, half-open gates, signed rounding and wire records.

C0 validates canonical RGB; per-pixel fitting generates constant, endpoint-linear, piecewise and raw candidates; a deterministic suffix dynamic programme chooses minimum serialized gate bytes among candidates within the configured horizon. All quantised predictions are rechecked with reference arithmetic. Section means are integer nearest-rounded RGB values. The selected Programme is the typed IR and contains explicit pixel ownership and intervals. The CLI reconstructs emitted bytes and verifies the promised error before publishing output.

A container owns each pixel schedule and gate payload. The original profile has no resource dependencies. The version2 extension adds a finite function dictionary and self-contained sprite resources; references are range-checked and dictionary expansion is charged before allocation. No arbitrary resource graph or checkpoint replay is introduced. Validated programmes are immutable inside Decoder. Each request finds the active gate by timestamp, evaluates only finite operators and returns owned row-major samples. Standalone decoder depends only on vvf-core, without encoder/search code. Scene contains the persistent field and bounded motion caches. At each requested tick, the decoder evaluates the underlying field, then applies active binary-mask sprites in (priority,cache_id) order; later entries cover earlier entries without modifying the field. Resource dictionaries and dependency graphs need a versioned extension, not silent reinterpretation of current fields.

An optimisation may share physical storage in later profiles only while preserving independent logical ownership. Future transforms must retain strict order and include bounded dependency validation. No unsafe blocks or arbitrary executable functions are present.

## Sprint VVF-002 experiment

Dictionary references share normalized functions while every gate owns its start, end and RGB reference. Expansion preserves logical per-pixel programmes exactly; there is no runtime shared evaluation cache. The writer charges each definition once and selects sharing only when total container bytes decrease. The compiler compares a single observed moving-sprite candidate with the independent field using the same dictionary setting and actual whole-file costs. Reconstructed candidate bytes must match every canonical source pixel exactly before selection, even when the general profile permits loss. Optional search exhaustion retains the already valid independent programme. Background estimates require a strict observed majority and are never substituted into the visible output without verification.

Motion resources contain explicit appearance, occupancy mask, activation interval, one integer position per active tick, priority and stable identifier. This is a restricted translation experiment; scaling, rotation, continuous interpolation and deformation are not supported. Binary occupancy avoids unspecified alpha/colour conversion arithmetic. Decoding multiple overlapping sprites is supported independently of the compiler’s one-object candidate generator. Feature ablation separates storage reductions from evaluation cost and memory expansion.

## Bounded shared temporal modulation

The experimental [v4 extension](../../specs/reference-v4.md) stores additive
RGB curves and pixel assignments around an embedded v1/v2/v3 field. At most
two dependency levels are accepted, with topological parents and bounded
knot/assignment resources. Shared curves are evaluated once per requested
integer timestamp; the decoder then adds offsets to the field before
compositing existing sprites. No history replay or inferred luminance is
introduced. The compiler compares whole files, preserves the baseline on
optional search exhaustion, and checks modulation candidates exactly against
the source. Fixed-width parent-relative knots do not imply a depth saving.
The experiment does not complete the broader VVF-003 lighting roadmap.
