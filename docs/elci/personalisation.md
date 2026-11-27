# Personalisation

The implemented balanced CompileOptions profile uses a 64-tick maximum candidate segment and 100,000,000 compiler work units by default. max_error defaults to zero and can be 0–255; it bounds the absolute error of every RGB8 channel, not a bitrate or perceptual-quality target. Compiler parameters are deterministic and independent of user identity.

Limits are caller-configurable: dimensions4096×4096, frames65,536, pixels/gates/knots16,777,216, serialized input and output allocations256MiB and operation work1,000,000,000 by default. Individual checks can reject a clip below other limits. Source/IR/output caps count their own allocations, not a process-wide peak memory cap. Callers must tune all limits together for their hardware and workload. No auto-detected hardware backend or learned adaptation exists.

Library clients may lower caps for untrusted inputs or select shorter search horizons. The CLI currently exposes only balanced profile and max_error; it does not silently reduce requested quality when work is exhausted. The result is a typed resource-limit error. Preference persistence, regional quality and hardware profiles are future requirements.


SceneCompileOptions exposes independent shared_functions and motion_cache flags, both enabled by default. Max motion caches defaults32 and max dictionary entries65,536. Sprite references, positions, appearance samples, expansion allocations and per-query work are bounded. Dictionary expansion may consume more memory than its wire representation; it does not bypass the original gate/knot/allocation caps. The CLI has --no-shared-functions and --no-motion for reproducible A/B/C and motion-only ablations. A dictionary is omitted when its entire container costs more than the inline representation.
