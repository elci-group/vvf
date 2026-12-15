// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Frame-carry sequence decoding for field-only programmes: WEFT's
//! reconstruction path and the default for programme bricks (VVF-WEFT-001,
//! path D2; record and evidence in `docs/directives/VVF-WEFT-001.md`). The
//! WEFT IR and reference executor in `crates/vvf-weft` check it
//! differentially.
//!
//! A sequence request `[start, end)` over the whole picture is reconstructed
//! tick by tick into one carried frame:
//!
//! - **Frame carry.** Tick `t` starts as tick `t − 1`. A `Constant` gate (or a
//!   `Linear` gate with equal endpoints) is written once, when it starts or at
//!   the first requested tick, and costs nothing afterwards.
//! - **Start events.** Gate starts inside the request are bucketed by tick
//!   once (a counting sort in pixel order), so no per-pixel search runs.
//! - **Row runs.** Live gates (`Linear`, `PiecewiseLinear`, `Raw`) that start
//!   on the same tick at horizontally adjacent pixels, with the same interval
//!   and kind, form one run. Identical linear gates write one value per tick
//!   as a slice fill. Raw runs are transposed to frame-major order
//!   [`RAW_CHUNK`] ticks at a time and copied as one row slice per tick, so
//!   the extra memory is `RAW_CHUNK` rows per live run, not its samples.
//! - **Division-free linear gates.** An exact quotient/remainder accumulator
//!   per channel reproduces [`vvf_core::interpolate_rgb`] without dividing.
//!   Piecewise gates use [`vvf_core::GateSampler`].
//!
//! Output is identical to the per-pixel path, and so are accepted requests:
//! [`sequence_work`] is the work the per-pixel path charges, checked before
//! any decoding. The scratch it needs is bounded by [`scratch_bound`]; the
//! decoder uses this path only when that bound fits its output byte limit.

use vvf_core::{Error, Gate, GateKind, GateSampler, Programme, Rgb};

/// Ticks of a raw run transposed at once.
pub(crate) const RAW_CHUNK: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Channel {
    base: u8,
    negative: bool,
    step_q: u16,
    step_r: u32,
    q: u32,
    r: u32,
}

fn linear_at(from: Rgb, to: Rgb, den: u32, offset: u32) -> [Channel; 3] {
    let mut ch = [Channel {
        base: 0,
        negative: false,
        step_q: 0,
        step_r: 0,
        q: 0,
        r: 0,
    }; 3];
    for c in 0..3 {
        let d = i32::from(to[c]) - i32::from(from[c]);
        let a = d.unsigned_abs();
        let n = u64::from(a) * u64::from(offset) + u64::from(den / 2);
        ch[c] = Channel {
            base: from[c],
            negative: d < 0,
            step_q: (a / den) as u16,
            step_r: a % den,
            q: (n / u64::from(den)) as u32,
            r: (n % u64::from(den)) as u32,
        };
    }
    ch
}

/// Current value of a linear pixel, then advance it one tick.
#[inline]
fn step(ch: &mut [Channel; 3], den: u32) -> Rgb {
    let mut px = [0u8; 3];
    for (c, s) in ch.iter_mut().enumerate() {
        let v = if s.negative {
            i32::from(s.base) - s.q as i32
        } else {
            i32::from(s.base) + s.q as i32
        };
        px[c] = v.clamp(0, 255) as u8;
        s.r += s.step_r;
        s.q += u32::from(s.step_q);
        if s.r >= den {
            s.r -= den;
            s.q += 1;
        }
    }
    px
}

enum Body<'a> {
    Linear {
        den: u32,
        ch: Vec<[Channel; 3]>,
    },
    UniformLinear {
        den: u32,
        ch: [Channel; 3],
    },
    Raw(&'a [Rgb]),
    /// Borrowed per-pixel samples, and up to [`RAW_CHUNK`] frame-major rows
    /// holding offsets `[base, base + filled)`.
    RawRows {
        cols: Vec<&'a [Rgb]>,
        rows: Vec<Rgb>,
        base: u32,
        filled: u32,
    },
    Piecewise(Vec<GateSampler<'a>>),
}

struct Run<'a> {
    p0: u32,
    w: u32,
    end: u32,
    offset: u32,
    body: Body<'a>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    Linear(u32),
    Raw,
    Piecewise,
}

/// `None` for gates whose value never changes over their interval.
fn tag(gate: &Gate) -> Option<Tag> {
    match &gate.kind {
        GateKind::Constant => None,
        GateKind::Linear { end } if *end == gate.reference => None,
        GateKind::Linear { .. } => Some(Tag::Linear(gate.end - gate.start - 1)),
        GateKind::Raw { .. } => Some(Tag::Raw),
        GateKind::PiecewiseLinear { .. } => Some(Tag::Piecewise),
    }
}

struct Pending<'a> {
    pixel: u32,
    gate: &'a Gate,
    tag: Tag,
    offset: u32,
}

/// Group `pending` (ascending pixels) into row runs and append them to `live`.
fn group<'a>(
    pending: &mut Vec<Pending<'a>>,
    width: u32,
    live: &mut Vec<Run<'a>>,
) -> Result<(), Error> {
    let mut i = 0;
    while i < pending.len() {
        let first = &pending[i];
        let row = first.pixel / width;
        let mut j = i + 1;
        while j < pending.len() {
            let (prev, next) = (&pending[j - 1], &pending[j]);
            if next.pixel != prev.pixel + 1
                || next.pixel / width != row
                || next.tag != first.tag
                || next.gate.start != first.gate.start
                || next.gate.end != first.gate.end
            {
                break;
            }
            j += 1;
        }
        let members = &pending[i..j];
        let w = (j - i) as u32;
        let offset = first.offset;
        let body = match first.tag {
            Tag::Linear(den) => {
                let end_of = |gate: &Gate| match gate.kind {
                    GateKind::Linear { end } => Ok(end),
                    _ => Err(Error::Invalid("carry run kind")),
                };
                let same = members.iter().all(|m| {
                    m.gate.reference == first.gate.reference && m.gate.kind == first.gate.kind
                });
                if same && w > 1 {
                    Body::UniformLinear {
                        den,
                        ch: linear_at(first.gate.reference, end_of(first.gate)?, den, offset),
                    }
                } else {
                    let ch = members
                        .iter()
                        .map(|m| Ok(linear_at(m.gate.reference, end_of(m.gate)?, den, offset)))
                        .collect::<Result<_, Error>>()?;
                    Body::Linear { den, ch }
                }
            }
            Tag::Raw => {
                let samples_of = |gate: &'a Gate| match &gate.kind {
                    GateKind::Raw { samples } => Ok(samples.as_slice()),
                    _ => Err(Error::Invalid("carry run kind")),
                };
                if w == 1 {
                    Body::Raw(samples_of(first.gate)?)
                } else {
                    let cols = members
                        .iter()
                        .map(|m| samples_of(m.gate))
                        .collect::<Result<Vec<_>, _>>()?;
                    let rows = vec![[0u8; 3]; w as usize * RAW_CHUNK];
                    Body::RawRows {
                        cols,
                        rows,
                        base: offset,
                        filled: 0,
                    }
                }
            }
            Tag::Piecewise => Body::Piecewise(
                members
                    .iter()
                    .map(|m| m.gate.sampler())
                    .collect::<Result<_, _>>()?,
            ),
        };
        live.push(Run {
            p0: first.pixel,
            w,
            end: first.gate.end,
            offset,
            body,
        });
        i = j;
    }
    pending.clear();
    Ok(())
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("decode size overflow"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("decode size overflow"))
}

/// Work the per-pixel path charges for a full-picture field-only request
/// `[start, end)`: per pixel and tick, the lookup cost of the pixel's gate
/// count plus the evaluation cost of the active gate.
pub(crate) fn sequence_work(programme: &Programme, start: u32, end: u32) -> Result<usize, Error> {
    let ticks = (end - start) as usize;
    let mut work = 0usize;
    for gates in &programme.pixels {
        work = add(work, mul(crate::lookup_cost(gates.len()), ticks)?)?;
        for gate in gates {
            let lo = gate.start.max(start);
            let hi = gate.end.min(end);
            if lo < hi {
                work = add(
                    work,
                    mul(crate::evaluation_cost(&gate.kind)?, (hi - lo) as usize)?,
                )?;
            }
        }
    }
    Ok(work)
}

/// An upper bound on the scratch bytes [`sequence`] allocates: the carried
/// frame, start events, run headers, linear state for every pixel, and
/// [`RAW_CHUNK`] frame-major rows plus a column slice for every pixel.
pub(crate) fn scratch_bound(programme: &Programme) -> Result<usize, Error> {
    let pixels = programme.pixels.len();
    let mut gates = 0usize;
    let mut raw = 0usize;
    for schedule in &programme.pixels {
        gates = add(gates, schedule.len())?;
        for gate in schedule {
            if let GateKind::Raw { samples } = &gate.kind {
                raw = add(raw, samples.len())?;
            }
        }
    }
    let frame = mul(pixels, std::mem::size_of::<Rgb>())?;
    let events = mul(
        gates,
        std::mem::size_of::<(u32, u32)>() + std::mem::size_of::<Pending<'_>>(),
    )?;
    let heads = mul(
        add(programme.frame_count as usize, 1)?,
        2 * std::mem::size_of::<u32>(),
    )?;
    let runs = mul(
        pixels,
        std::mem::size_of::<Run<'_>>() + std::mem::size_of::<[Channel; 3]>(),
    )?;
    let raw_rows = if raw == 0 {
        0
    } else {
        mul(
            pixels,
            RAW_CHUNK * std::mem::size_of::<Rgb>() + std::mem::size_of::<&[Rgb]>(),
        )?
    };
    add(add(add(frame, events)?, add(heads, runs)?)?, raw_rows)
}

/// Reconstruct `[start, end)` of a validated field programme, handing each
/// completed frame to `emit`.
pub(crate) fn sequence(
    programme: &Programme,
    start: u32,
    end: u32,
    mut emit: impl FnMut(&[Rgb]) -> Result<(), Error>,
) -> Result<(), Error> {
    let pixels = programme.pixels.len();
    let width = programme.width;
    let mut frame = vec![[0u8; 3]; pixels];
    let mut live: Vec<Run<'_>> = Vec::new();
    let mut pending: Vec<Pending<'_>> = Vec::new();
    let span = (end - start) as usize;
    let mut heads = vec![0u32; span + 1];
    for schedule in &programme.pixels {
        for gate in schedule {
            if gate.start > start && gate.start < end {
                heads[(gate.start - start) as usize] += 1;
            }
        }
    }
    let mut total = 0u32;
    for h in heads.iter_mut() {
        let n = *h;
        *h = total;
        total += n;
    }
    let mut fill = heads.clone();
    let mut events: Vec<(u32, u32)> = vec![(0, 0); total as usize];
    for (pixel, schedule) in programme.pixels.iter().enumerate() {
        for (g, gate) in schedule.iter().enumerate() {
            if gate.start > start && gate.start < end {
                let slot = &mut fill[(gate.start - start) as usize];
                events[*slot as usize] = (pixel as u32, g as u32);
                *slot += 1;
            } else if gate.start <= start && start < gate.end {
                match tag(gate) {
                    None => frame[pixel] = gate.reference,
                    Some(tag) => pending.push(Pending {
                        pixel: pixel as u32,
                        gate,
                        tag,
                        offset: start - gate.start,
                    }),
                }
            }
        }
    }
    drop(fill);
    group(&mut pending, width, &mut live)?;
    for tick in start..end {
        let k = (tick - start) as usize;
        if k > 0 {
            for &(pixel, g) in &events[heads[k] as usize..heads[k + 1] as usize] {
                let gate = &programme.pixels[pixel as usize][g as usize];
                match tag(gate) {
                    None => frame[pixel as usize] = gate.reference,
                    Some(tag) => pending.push(Pending {
                        pixel,
                        gate,
                        tag,
                        offset: 0,
                    }),
                }
            }
            group(&mut pending, width, &mut live)?;
        }
        for run in &mut live {
            let p0 = run.p0 as usize;
            let w = run.w as usize;
            let slice = &mut frame[p0..p0 + w];
            match &mut run.body {
                Body::Linear { den, ch } => {
                    for (px, c) in slice.iter_mut().zip(ch.iter_mut()) {
                        *px = step(c, *den);
                    }
                }
                Body::UniformLinear { den, ch } => slice.fill(step(ch, *den)),
                Body::Raw(samples) => slice[0] = samples[run.offset as usize],
                Body::RawRows {
                    cols,
                    rows,
                    base,
                    filled,
                } => {
                    if run.offset >= *base + *filled {
                        // Transpose the next chunk: rows r hold offset base + r.
                        let o0 = run.offset as usize;
                        let n = RAW_CHUNK.min(cols[0].len() - o0);
                        for (k, col) in cols.iter().enumerate() {
                            for (r, s) in col[o0..o0 + n].iter().enumerate() {
                                rows[r * w + k] = *s;
                            }
                        }
                        *base = run.offset;
                        *filled = n as u32;
                    }
                    let o = (run.offset - *base) as usize;
                    slice.copy_from_slice(&rows[o * w..(o + 1) * w]);
                }
                Body::Piecewise(samplers) => {
                    for (px, s) in slice.iter_mut().zip(samplers.iter()) {
                        *px = s.sample_offset(run.offset)?;
                    }
                }
            }
            run.offset += 1;
        }
        emit(&frame)?;
        live.retain(|r| r.end > tick + 1);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::{Decoder, SequencePath};
    use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb};

    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: u64) -> u64 {
            self.next() % n.max(1)
        }
    }

    /// Valid programmes with a small palette (equal neighbours are common)
    /// and, a third of the time, one gate schedule shared by every pixel.
    fn generate(seed: u64) -> Programme {
        let mut rng = Rng(seed | 1);
        let width = 1 + rng.below(12) as u32;
        let height = 1 + rng.below(6) as u32;
        let frames = 1 + rng.below(24) as u32;
        let palette: Vec<Rgb> = (0..1 + rng.below(6))
            .map(|_| [rng.next() as u8, rng.next() as u8, rng.next() as u8])
            .collect();
        let shared = rng.below(3) == 0;
        let colour = |rng: &mut Rng| -> Rgb {
            if rng.below(4) == 0 {
                [rng.next() as u8, rng.next() as u8, rng.next() as u8]
            } else {
                palette[rng.below(palette.len() as u64) as usize]
            }
        };
        let cuts_for = |rng: &mut Rng| -> Vec<u32> {
            let mut cuts = vec![0];
            let mut t = 0;
            while t < frames {
                t = (t + 1 + rng.below(u64::from(frames)) as u32).min(frames);
                cuts.push(t);
            }
            cuts
        };
        let shared_cuts = cuts_for(&mut rng);
        let mut pixels = Vec::new();
        for _ in 0..width * height {
            let cuts = if shared {
                shared_cuts.clone()
            } else {
                cuts_for(&mut rng)
            };
            let mut schedule = Vec::new();
            for w in cuts.windows(2) {
                let (start, end) = (w[0], w[1]);
                let len = end - start;
                let reference = colour(&mut rng);
                let kind = match rng.below(if len >= 2 { 4 } else { 1 }) {
                    0 => GateKind::Constant,
                    1 => GateKind::Linear {
                        end: colour(&mut rng),
                    },
                    2 => {
                        let mut ticks = vec![0];
                        for o in 1..len - 1 {
                            if rng.below(3) == 0 {
                                ticks.push(o);
                            }
                        }
                        ticks.push(len - 1);
                        let knots = ticks
                            .iter()
                            .enumerate()
                            .map(|(i, &o)| (o, if i == 0 { reference } else { colour(&mut rng) }))
                            .collect();
                        GateKind::PiecewiseLinear { knots }
                    }
                    _ => {
                        let mut samples = vec![reference];
                        samples.extend((1..len).map(|_| colour(&mut rng)));
                        GateKind::Raw { samples }
                    }
                };
                schedule.push(Gate {
                    start,
                    end,
                    reference,
                    kind,
                });
            }
            pixels.push(schedule);
        }
        Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 30,
            frame_count: frames,
            pixels,
        }
    }

    fn decode(
        p: &Programme,
        limits: Limits,
        carry: bool,
        start: u32,
        end: u32,
    ) -> Result<Vec<Vec<Rgb>>, Error> {
        Ok(Decoder::new(p.clone(), limits)?
            .with_carry(carry)
            .decode_sequence(start, end)?
            .frames)
    }

    #[test]
    fn carry_matches_per_pixel_path() {
        for seed in 1..600 {
            let p = generate(seed);
            let f = p.frame_count;
            let limits = Limits::default();
            assert_eq!(
                decode(&p, limits, true, 0, f),
                decode(&p, limits, false, 0, f),
                "seed {seed}"
            );
            let mut rng = Rng(seed ^ 0x9e37_79b9);
            let s = rng.below(u64::from(f)) as u32;
            let e = s + 1 + rng.below(u64::from(f - s)) as u32;
            assert_eq!(
                decode(&p, limits, true, s, e),
                decode(&p, limits, false, s, e),
                "seed {seed} [{s},{e})"
            );
        }
    }

    #[test]
    fn work_charge_and_acceptance_are_unchanged() {
        for seed in 1..300 {
            let p = generate(seed);
            let f = p.frame_count;
            if f < 2 {
                continue;
            }
            let w = super::sequence_work(&p, 0, f).unwrap();
            for max_work in [w, w - 1] {
                let limits = Limits {
                    max_work,
                    ..Limits::default()
                };
                // Validation itself must pass under this limit for the comparison to mean anything.
                if Decoder::new(p.clone(), limits).is_err() {
                    continue;
                }
                let with = decode(&p, limits, true, 0, f);
                let without = decode(&p, limits, false, 0, f);
                assert_eq!(with, without, "seed {seed} max_work {max_work}");
                assert_eq!(
                    without.is_ok(),
                    max_work == w,
                    "seed {seed}: charge differs from the per-pixel path"
                );
            }
        }
    }

    #[test]
    fn declines_when_scratch_does_not_fit() {
        for seed in 1..200 {
            let p = generate(seed);
            let f = p.frame_count;
            let output =
                p.pixels.len() * f as usize * 3 + f as usize * std::mem::size_of::<Vec<Rgb>>();
            // Room for the output (and the cursor) but not the carry scratch.
            let limits = Limits {
                max_output_bytes: output + p.pixels.len() * 64,
                ..Limits::default()
            };
            assert_eq!(
                decode(&p, limits, true, 0, f),
                decode(&p, limits, false, 0, f),
                "seed {seed}"
            );
        }
    }

    fn stream(
        p: &Programme,
        limits: Limits,
        carry: bool,
        start: u32,
        end: u32,
    ) -> Result<(Vec<Vec<Rgb>>, SequencePath), Error> {
        let mut frames = Vec::new();
        let mut next = start;
        let path = Decoder::new(p.clone(), limits)?
            .with_carry(carry)
            .stream_sequence(start, end, |tick, frame| {
                assert_eq!(tick, next, "ticks in order");
                next += 1;
                frames.push(frame.to_vec());
                Ok(())
            })?;
        Ok((frames, path))
    }

    /// The streamed default path (every programme brick of a tiled file)
    /// equals `decode_sequence` with and without carry, over random
    /// intervals, and takes carry whenever it is enabled and there are at
    /// least two ticks.
    #[test]
    fn streamed_sequence_matches_decode_sequence() {
        for seed in 1..600 {
            let p = generate(seed);
            let f = p.frame_count;
            let limits = Limits::default();
            let mut rng = Rng(seed ^ 0x5bd1_e995);
            let s = rng.below(u64::from(f)) as u32;
            let e = s + 1 + rng.below(u64::from(f - s)) as u32;
            for (start, end) in [(0, f), (s, e)] {
                let expected = decode(&p, limits, false, start, end).unwrap();
                for carry in [true, false] {
                    let (frames, path) = stream(&p, limits, carry, start, end).unwrap();
                    assert_eq!(
                        frames, expected,
                        "seed {seed} [{start},{end}) carry {carry}"
                    );
                    let carried = carry && end - start >= 2;
                    assert_eq!(path == SequencePath::Carry, carried, "seed {seed} path");
                }
            }
        }
    }

    /// Streaming charges the same work, holds one frame instead of the
    /// interval, and falls back to the per-frame path when the carry scratch
    /// does not fit.
    #[test]
    fn streamed_sequence_limits() {
        for seed in 1..300 {
            let p = generate(seed);
            let f = p.frame_count;
            if f < 2 {
                continue;
            }
            let w = super::sequence_work(&p, 0, f).unwrap();
            for max_work in [w, w - 1] {
                let limits = Limits {
                    max_work,
                    ..Limits::default()
                };
                if Decoder::new(p.clone(), limits).is_err() {
                    continue;
                }
                let decoded = decode(&p, limits, false, 0, f);
                assert_eq!(
                    stream(&p, limits, true, 0, f).map(|r| r.0),
                    decoded,
                    "seed {seed} carry"
                );
                assert_eq!(
                    stream(&p, limits, false, 0, f).map(|r| r.0),
                    decoded,
                    "seed {seed} per frame"
                );
            }
            let frame = p.pixels.len() * 3;
            let tight = Limits {
                max_output_bytes: frame + p.pixels.len() * 64,
                ..Limits::default()
            };
            if Decoder::new(p.clone(), tight).is_ok() {
                let (frames, path) = stream(&p, tight, true, 0, f).unwrap();
                assert_eq!(
                    frames,
                    decode(&p, Limits::default(), false, 0, f).unwrap(),
                    "seed {seed} tight"
                );
                assert_eq!(
                    path,
                    SequencePath::PerFrame,
                    "seed {seed}: scratch cannot fit"
                );
            }
        }
    }
}
