# ACR mathematical, state and delivery design — not implemented or admitted

These are specifications for later gated work. They do not assert that a
useful certified approximate primitive has been found. Repository audit and
P1 measurements precede runtime ledger or scheduling changes.

## Certified reconstruction evidence

The supported baseline domain is RGB8 integers `D={0,...,255}`. Do not claim
HDR or higher bit depth support from this experiment. Future domains must
name their integer range and use sufficiently wide checked intermediates.

For verified estimate `v` and nonnegative certified bound `b`, construct
`[max(0,v-b), min(255,v+b)]` using widened signed integers before clipping.
Reject invalid domains, negative bounds and malformed evidence. Clipping is
valid only because the authoritative value is independently known to be in
the declared domain. A display value outside the domain is invalid.

Each certificate must bind the authoritative asset digest, representation
version, temporal/region/channel scope, dependency digests, primitive,
derivation and bound. A server-supplied number or statistical interval is
not a certificate. Locally validate the derivation against trusted asset
information; a CRC or an untrusted server's hash is not a proof of error.

Intersection uses integer `lo=max(lo_i)`, `hi=min(hi_i)`:

- `lo>hi`: inconsistent evidence, return a typed error and retain evidence;
  no sample may be chosen from it.
- `lo==hi`: unique authoritative value established, provided every
  contributing constraint is valid and refers to the same value.
- Otherwise retain the interval and original provenance.

For fine evidence `[l,u]`, the tight interval-derived lower bound on coarse
error is `max(l-vc, 0, vc-u)`. For symmetric fine bound `bf`, the directive's
`max(0,abs(vc-vf)-bf)` follows from the reverse triangle inequality. Strictly
positive proves the coarse value is incorrect; strictly greater than the
active display tolerance proves it inadmissible. Equality is admissible at
the boundary. In the submitted example `[147,151]` excludes 158 and proves
error at least 7. Equal estimates without certified evidence prove nothing.

For an omitted RGB8 value, the only universal certificate supplied by the
domain is `[0,255]`. Relative to a held value `v`, the bound is
`max(v,255-v)`; treating it as `b=phase` would be invalid. Observed errors
measured after N0 reconstruction are evaluation truth, not a cheap online
certificate or a zero-cost correction trigger.

Primitive-specific future bounds:

- A validated linear gate interpolates inside the channel-wise convex hull
  of its integer endpoints with the specified deterministic rounding.
  Holding one endpoint has maximum channel error no greater than endpoint
  difference. A piecewise gate requires every relevant knot, not just its
  first/last values.
- Constant gates are already exact; raw values must be read or bounded by
  separately certified information. Scanning raw samples for bounds is work
  and must be charged.
- Sequential error composition uses triangle inequalities (sum), and gains
  use a validated Lipschitz bound plus rounding terms. Unsigned wrapping,
  clamp order and out-of-range rejection must match the normative operation.
  Do not extrapolate a linear bound across modular predictor arithmetic.
- Exact state dependencies must either be reconstructed exactly or remain
  unavailable; bounds on displayed values do not authorize approximate
  predictor inputs.

`D_m(P)=V(2^m P)-V(P)` and curvature are well-defined for named policies
only after a monotonic finer/coarser relationship is qualified. Prefix
lengths round to integers: several phases can produce identical output.
`G_m` divides by a policy-label difference, not by physical error or work;
its scale has no intrinsic probabilistic meaning. N0 is a separate case.
No correlation or phase agreement is treated as independent evidence.

## SVH ledger contract

Use one frame summary, then sparse brick/region overrides, then sparse
pixel/channel exceptions. Bound retained bytes, node counts and total
capacity (including allocator and index overhead); refuse refinement of
metadata granularity when budget is exhausted. Budget is at most 5% of the
configured decoder budget, not 5% of an unconstrained observed allocation.
Ledger work must stay within its measured overhead budget. Do not allocate
a byte for every channel by default.

Track `RESOLVED`, `BOUNDED`, `SCHRODINGER`, `CONTRADICTED`, `UNAVAILABLE`
separately from display admission. Retain a typed inconsistent-evidence
error outside the five-state classification rather than classifying an
empty interval as resolved. Absence of evidence starts unavailable; a
heuristic estimate makes it Schrödinger. A certificate supplies a bounded
set; a valid singleton resolves it. If a displayed candidate lies outside
that set it is contradicted even if another authoritative value is known.
Replacing the displayed candidate requires a new admission decision.

Inherited certificates may only be narrowed by equally valid constraints.
Heuristic confidence never erases a contradiction or promotes a value to
resolved. Replacing an asset or dependency generation invalidates inherited
evidence. Display substitutes never enter exact predictor buffers, caches
labelled exact, or normative checkpoint state.

Confidence means an estimated probability for a declared tolerance,
evidence feature set, calibration population and model version. Until a
calibration study exists, represent confidence as absent, not as an
invented percentage. Use asset-disjoint train/calibration/test partitions
with held-out content classes. Publish Brier score, predeclared ECE bins,
false confidence threshold/count/denominator, false escalation, precision
and recall, and content-class drift. A confidence model's feature cost and
truth acquisition cost are included in probe economics.

## Selective correction and presentation contract

Obligations (contradicted active tolerance, integrity, exact dependencies)
precede optional utility. If a mandatory correction cannot meet its deadline,
the presentation gate must report fidelity unavailable or use an explicitly
permitted fallback. It must not silently clear uncertainty.

For optional review, estimate the expected fidelity/visual/uncertainty and
future-dependency benefit against CPU, GPU, memory, network, server, latency
and energy cost. Normalize weights into declared comparable units, for
example microseconds of application-equivalent budget. Keep those policy
weights separate from currency costs. Reject NaN, negative costs/benefits,
zero denominators without an explicit free-correction case, and stale cost
estimates. Include probe cost, failed reviews and duplicate work.

Use existing memory leases, cancellation, retention and fidelity-context
keys. Order eligible methods: local correction, received refinement,
deferred dependency, retrieval, regional exact, full exact. Eligibility
includes valid dependencies and sufficient certified output; nominal cost
alone is insufficient. Coalesce adjacent tiles/time spans under byte,
request and deadline limits. No display-only historical correction after
presentation unless it benefits caching, replay or a future dependency.

An eventual controller should reuse AFRO/DME measurements with hysteresis,
minimum dwell time and bounded queues. Operating phases above 2 expire back
to the high-fidelity policy; application exact-only mode bypasses all ACR
paths. These are proposed behaviours, not current integration claims.

## Correction request proposal: `vvf.acr.request/v1`

An opt-in client-side S1 manager can use the existing immutable v12 object,
its trailer/index and key-segment structure. S0 is unchanged file delivery.
No mandatory sidecar, independently encoded rendition, server transcoding,
uploaded frames or confidence map is needed. A custom endpoint is optional;
static byte-range delivery is preferred.

Logical request fields:

```json
{
  "schema": "vvf.acr.request/v1",
  "asset_sha256": "<trusted authoritative object digest>",
  "container_version": 12,
  "temporal_span": [64, 128],
  "bricks": [135, 136],
  "current_policy": "prefix-v1/P2",
  "requested_policy": "exact/N0",
  "dependencies": ["<validated key/dependency identifier>"],
  "max_response_bytes": 2097152,
  "remaining_deadline_ms": 120,
  "generation": 1
}
```

The phase does not constrain error by itself. Half-open spans, brick counts,
coordinates and byte ranges must agree with the locally validated index.
Deadline is a relative remaining budget at send time; independent machines
do not share monotonic clock origins. The client enforces its own absolute
monotonic deadline and max outstanding work. Server response fields bind
asset/version, exact ranges, total size, representation, dependencies and
content integrity. Unknown versions, asset mismatches, cycles, inconsistent
range lengths, over-budget payloads, truncation, overflow, stale generation
and decompression excess fail closed. Retry budgets are bounded. Rejection
does not disable local N0 decoding.

Resolve range offsets from validated v12 lengths, never untrusted pixel
coordinates alone. Existing `TiledFile` fetches whole bricks: the experiment
does **not** claim segment-range network savings. A future range source
must retrieve enough framing/index and complete segment CRC coverage before
using a prefix. Index and all extra fetches count in egress and request cost.
CRC32 is corruption detection; trusted digests or an authenticated manifest
are additionally needed for adversarial remote integrity.

Content cache keys include authoritative digest, version, brick/segment
range, dependency digest and output representation/fidelity. Exclude client
deadline and confidence so identical compressed ranges share cache entries.
Deduplicate before issue, coalesce compatible adjacent ranges, cap range
count and bytes per request, bound client outstanding requests/bytes and
cancel optional retrieval when late. Do not assume HTTP multi-range support
or shared CDN caching: test single contiguous ranges, coalesced ranges,
fragmentation, full-object fallbacks, hit ratios and request amplification.

## Infrastructure cost model

Use measured quantities with explicit configurable rates; no cloud prices
or production savings have been measured in this work.

`C = stored_GiB_month * storage_rate + egress_GiB * egress_rate
   + compute_seconds * compute_rate + requests * request_rate
   + cache_cost + operations_cost`

Count authoritative objects, optional indexes, corrections, cache replicas,
metadata and independently encoded comparators in storage. Include origin
and edge requests, cache misses, repeated/aborted transfers, whole-brick
overfetch, correction generation and operational allocation. State the
storage amortization period and viewer volume; do not add monthly storage
cost directly to a single session without allocation.

Report cost per delivered minute, viewing hour, completed session, 1,000
viewing hours, successful refinement and concurrent-viewer hour (with the
concurrency model stated). Break-even requires
`saved storage + saved compute > added egress + requests + cache + operations`
using signed baseline differences. Treat missing cost dimensions as unknown,
not zero. Compare actual equivalent fidelity/bandwidth and presentation
conditions for N0, independent N encodes, conventional renditions and AV1.
The current prefix experiment fetches the same bytes: storage and egress
savings are both zero for that implementation, irrespective of CPU savings.

## Required hardening before any runtime admission

Exhaustively verify finite RGB8 interval and contradiction calculations
against enumerated truth; property-test state transitions, scope identities,
dependency cycles, bounds and deadline arithmetic. Fuzz malformed indexes,
correction payloads and state transitions with bounded allocations. Test
latency, bandwidth, loss, cold cache, overload, partial availability,
interruption and offline fallback. Keep heuristic detector PR curves separate
from certified contradictions (zero false certified declarations required).
No such fuzz campaign or remote-service resilience run is claimed here.
