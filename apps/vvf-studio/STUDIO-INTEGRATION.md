# VVF Studio: P0 integration slice

Baseline: 62ad0bb8b6eac1afca33e28a444fc1b0eefce4d0. Keep the original encoder, bitstream and exact decoding. Native UI means a Goya-rendered and hit-tested scene connected to the real edit graph; browser stand-ins do not pass. Preserve immutable sources, revision checks, and existing import/export tests.

## Contracts
- Native tiled VVF is retained compressed in the project. Metadata admission uses the native container index and conformance; no source-wide decoded RGBV is written. Each edit request uses a zero-based half-open range, native N0 reconstruction, a bounded frame batch and strict matching RGBV header/payload/EOF. Untiled formats without the file-backed path are not silently materialised.
- Conventional media qualification covers the explicitly supported media inputs, explicit omissions, frame/timebase handling, opaque video overlays, non-destructive graph operations and preview/export parity. Audio mixing/advanced compositing require separate qualification.
- 4K timeline qualification separates playback readiness from first-frame delay, then measures time-to-frame, throughput and missed source cadence deadlines without intentional pacing. Any target-fps comparison either uses matching source timebase or labels a cadence stress test. Report exact hash evidence, source construction, range size, repeats, hardware/process and measurement omissions. Windowing does not mean real-time.
- Offline CI gates remain offline and locked. Restore pinned dependency hydration on a clean runner before those gates. Keep local qualification distinct from hosted Windows/Linux assertions. No publishing.
