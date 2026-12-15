# WEFT language specification — draft 0.1 (W0/W1)

This is the WEFT-I specification draft required by VVF-WEFT-001 Phase W0, covering what W1 implements. The admission status of every instruction the directive names is in [`instructions.toml`](instructions.toml). Code: `crates/vvf-weft/src/{ir,validate,text,reference}.rs`.

## 1. Representations

| Layer | Status in W1 | Where |
| --- | --- | --- |
| WEFT-S, source text | Printer and parser for the W1 subset. Used for diagnostics, fixtures and the fuzz corpus. Never parsed during playback | `text.rs`, `weft lift`, `weft validate` |
| WEFT-I, typed IR | `Programme { domain, rwus }`, validated into `Valid` | `ir.rs`, `validate.rs` |
| WEFT-E, execution plan | Ephemeral: built per brick and dropped after it; its construction time is in every measurement | `cpu.rs` (`Plan`), `direct.rs` |
| WEFT-B, binary | **Not defined.** Reserved; needs a separate format revision (§4.4, W7) | — |

## 2. Types

The W1 subset uses only these. The other types in directive §6 (`curve<T>`, `residual<T>`, `mask`, `buffer<T>`, `dependency`, `fixed<P>`) have no W1 construct that needs them and are not defined yet.

| Type | Definition |
| --- | --- |
| `u8` channel | 0..=255 |
| `rgb` | three `u8` channels. The only sample format in VVF field programmes |
| `domain` | `width × height` pixels over `frames` ticks; every dimension ≥ 1 |
| `span` | half-open tick interval `[start, end)`, `start < end ≤ frames` |
| `region` | rectangle `(x, y, w, h)`, `w, h ≥ 1`, inside the domain (checked arithmetic) |
| `values` | `u r g b`: one value broadcast over the region; or `p` followed by one value per pixel, row-major within the region |

Integer arithmetic in the semantics below is exact (`i64`). There is no floating point anywhere in WEFT.

## 3. Reconstruction Work Units

An RWU is `(op, region, span)`. It writes every cell `(pixel, tick)` of `region × span` exactly once, and reads nothing but its own payload.

`o = tick − span.start` is the RWU-local offset. `i` is the pixel's row-major index within the region.

| op | Payload | Value of pixel `i` at offset `o` |
| --- | --- | --- |
| `fill` | `values v` | `v[i]` |
| `ramp` | `den`, `values from`, `values to` | `interp(from[i], to[i], o, den)` |
| `piecewise` | `k`, ticks `t₀..t_{k−1}`, `k` × `values` | if `o = tⱼ`: `knotⱼ[i]`; else, for `tⱼ₋₁ < o < tⱼ`: `interp(knotⱼ₋₁[i], knotⱼ[i], o − tⱼ₋₁, tⱼ − tⱼ₋₁)` |
| `sample` | `w·h·len` rgb, pixel-major | `samples[i·len + o]`, where `len = span.end − span.start` |

`hold` is `fill` over a span longer than one tick; WEFT-I does not distinguish the two.

**Interpolation** (identical to `vvf_core::interpolate_rgb`, and property-tested against it). For each channel:

```text
n = (end − start) · o
d = round_half_away_from_zero(n / den)    # n ≥ 0: (n + ⌊den/2⌋) div den;  n < 0: −((−n + ⌊den/2⌋) div den)
interp = clamp(start + d, 0, 255)
```

**Preconditions** (validation rejects otherwise):
- `ramp`: `den ≥ 1` and `len − 1 ≤ den`. There is no extrapolation, so the clamp never binds. It is kept for exactness.
- `piecewise`: `k ≥ 2`, `t₀ = 0`, `t_{k−1} = len − 1`, ticks strictly increasing, `k` payloads.
- `values p`: exactly `w·h` entries.
- `sample`: exactly `w·h·len` entries.

## 4. Programme validity: exclusive coverage

A programme is valid when every RWU satisfies §3 and the RWUs together cover every `(pixel, tick)` of the domain **exactly once**.

Consequences:
- No uninitialised reads and no ambiguous overlapping writes. Directive §8 requires overlapping writes to carry explicit ordering; W1 admits no overlap at all.
- **No RWU depends on another.** Any execution order, any parallel split and any fusion of disjoint RWUs gives the same samples. The only dependency is publication: tick `t` may be emitted once every RWU whose span contains `t` has written it. That is derivable from the spans, so `barrier`, `parallel` and `emit` need no opcode in W1 (they are `implicit` in the matrix).
- Validation sorts the `(pixel, start, end)` incidences and checks that each pixel's spans tile `[0, frames)`. That costs O(N log N) time and 12 bytes per incidence, bounded by `max_incidences`.

## 5. WEFT-S grammar (0.1)

```ebnf
programme   = header domain { rwu } ;
header      = "weft" "0.1" ;
domain      = "domain" u32 u32 u32 ;                       (* width height frames *)
rwu         = fill | ramp | piecewise | sample ;
place       = u32 u32 u32 u32 u32 u32 ;                    (* x y w h start end *)
fill        = "fill" place values ;
ramp        = "ramp" place u32 values values ;             (* den from to *)
piecewise   = "piecewise" place u32 { u32 } { values } ;   (* k, k ticks, k values *)
sample      = "sample" place { rgb } ;                     (* w·h·(end−start) *)
values      = "u" rgb | "p" { rgb } ;                      (* p: w·h entries *)
rgb         = u8 u8 u8 ;
```

There is one RWU per line, tokens are separated by whitespace, and `#` starts a comment. An unknown header version is rejected. Payload sizes are checked against the byte budget **before** allocation.

## 6. Resource contract

| Resource | Kind | Bound |
| --- | --- | --- |
| Domain width, height, frames | hard | `Limits::{max_width, max_height, max_frames}` |
| RWU count | hard | `max_rwus` |
| Coverage incidences | hard | `max_incidences` |
| Payload bytes | hard | `max_payload_bytes` (WEFT-S checks before allocating) |
| Knots | hard | `max_knots` |
| Output + carry frame | hard | `max_output_bytes`, checked by both executors before allocating |
| Ramp accumulator state (WEFT-CPU) | derived | 24 bytes per pixel of each live per-pixel ramp, freed when the span ends. Bounded by `pixels × 24`, because live ramps never overlap |
| WEFT-E plan bytes | derived | ≤ payload bytes + 36 bytes per ramp pixel. Reported by `weft compare` |
| Compile time | measured | Reported per stage. There is no wall-clock bound: time is bounded by the counts above |

Hard bounds are enforced in code. Estimates are only reported, never trusted from the programme.

## 7. Security model

- Untrusted WEFT-I (WEFT-S text today, WEFT-B later) is always parsed and checked by `validate`. Executors accept only `Valid`.
- **Trusted internal route.** `direct::compile` builds WEFT-E from a VVF programme that VVF's own validation has accepted. Lifting a VVF-valid programme gives exclusive coverage by construction, and merging keeps it. That route therefore skips WEFT's coverage sort, and it is differentially tested against VVF and WEFT-REF. VVF's own validation is never skipped.
- Prohibited by construction: system calls, file or network access, dynamic loading, pointers, recursion and loops. The language has no control flow, so every programme's work is `Σ area × len` cell writes.
- The crate is `#![forbid(unsafe_code)]`, and `unsafe_code = "forbid"` is set for the whole workspace.
- Tested: overlap, gap, out-of-domain, coordinate overflow, bad shapes, out-of-range channels, unknown instructions and versions, oversized declarations, 2,000 arbitrary strings and 2,000 mutated programmes. None panics, and every accepted mutant executes identically on WEFT-REF and WEFT-CPU (`tests/adversarial.rs`).

## 8. Versioning

`weft 0.1` names this text format and the instruction semantics above. An instruction's meaning does not change within a version. The WEFT crate version (`0.1.0`) is separate from the programme format version.
