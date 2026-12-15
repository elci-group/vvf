# Compatibility, regression and security status

Scope: the initial stateless-prefix experiment. The subsequent feature-gated
continuation work has its own [results and verification](continuation.md).

12 December 2026. This report qualifies the isolated research work, not an
integrated adaptive decoder or a production admission.

| Check | Outcome / retained evidence |
| --- | --- |
| Frozen production/build inputs | All tracked crate, application and build inputs match the baseline SHA256 manifest; `source-freeze-verification.log` |
| Full real-asset baseline | Nine successful decodes, all output lengths valid and all RGBV hashes match preserved encoder source digests; `baseline/baseline.json`, `source-provenance.json` |
| Full workspace suite | `cargo test --locked --workspace`: exit 0, 830 passed, 0 failed, 1 ignored, 112 test groups; `workspace-tests.log` and `workspace-tests.json` |
| Final probe's explicit example test | `cargo test --locked -p vvf-decoder --example acr_probe`: 1 passed, 0 failed; `probe-test.log` |
| Probe fidelity determinism and exact correction | Summary generator requires identical fidelity on repetitions, exact P0 and exact corrections; raw rows retain outcomes |
| Report failure cases | Missing observation, duplicate observation and nonexact correction are rejected; `report-verification.log` |
| Python harness parsing | All three harness files pass `python3 -m py_compile` |
| Whitespace / source formatting | `git diff --check`; new Rust example formatted with rustfmt |
| Required repository analysis | `uni --fail-under 80 .`: initial and final runs exit 1, 67/100, below the required threshold; retained in `uni-initial.log` and `uni.log`. This is a failed analysis check, not a successful admission |

The example test verifies every experimental phase on a keyed synthetic
sequence: decoded prefixes equal exact truth, held tails equal the last
prefix value, subsequent keys remain exact, and later N0 reconstruction is
identical. It rejects damaged index integrity, corruption in an omitted
segment tail, wrong parent/child geometry and truncated child headers.
The full corpus benchmark additionally compares N0 corrections with exact
truth on the selected real-footage bricks. These are distinct from a
completed property-based or fuzz campaign.

No production codec sources, decoder defaults, wire versions or encoder
paths changed. No approximate value can enter normative predictive state
through this example: the existing range decoder owns exact state, and held
frames are separate output copies after the callback. There is no new
confidence-based integrity bypass or remote execution surface.

The research example validates child dimensions/timebase/frame count before
reconstruction, bounds selected bricks/repetitions, checks aggregate scratch
and frame-size arithmetic against a conservative research allocation
estimate, and retains normal index/segment integrity checks. That estimate
is not a unified decoder memory ledger or a proof of process RSS. Original
512 MiB encoding ledger records are preserved; no new encoding memory
measurement is claimed. Experimental peak RSS is reported separately.

Remaining security and reliability work includes certified bound/state
property tests, payload/index/dependency fuzzing, adversarial digest trust,
network fragmentation/amplification controls, protocol parsing, cancellation
and retry races, overload, loss, latency, interrupted correction and offline
fallback. These are specified in [design.md](design.md) and remain gated with
the runtime components. None has been declared passed through absence of an
implementation.

Independent reproduction has not occurred. CPU-only selected-brick evidence
does not qualify GPU cooperation, mixed-N whole-frame presentation, sustained
thermal performance, calibrated uncertainty, server economics or 4K24
adaptive playback. The failed analysis threshold remains visible even
though codec and example tests pass.
