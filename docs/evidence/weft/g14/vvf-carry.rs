//! Path D (VVF-WEFT-001 gate G14): the optimisations behind WEFT-CPU's
//! speed, written directly against VVF's field programme, as a patch to
//! `vvf-decoder`'s `decode_sequence` would be. No IR, no WEFT types, no
//! validation beyond VVF's own; gates are borrowed from the programme.
//!
//! - **Frame carry.** Tick `t` starts as tick `t − 1`. A `Constant` gate is
//!   written once, when it starts (or at the first requested tick).
//! - **Live runs.** Only pixels in a `Linear`, `PiecewiseLinear` or `Raw` gate
//!   are visited each tick; the rest cost nothing.
//! - **Division-free linear gates.** An exact quotient/remainder accumulator
//!   per channel replaces `interpolate`'s division (the same rule as
//!   `vvf_core::interpolate_rgb`).
//! - **Start events.** Gate starts are bucketed by tick once (counting sort),
//!   so no per-pixel search runs during decoding.
//! - **Row runs** ([`Mode::RowRuns`]). Gates that start on the same tick at
//!   horizontally adjacent pixels, with the same end and kind (and, for
//!   linear gates, the same length), are grouped into one run. A run of
//!   identical linear gates is written as one value per tick (a slice
//!   fill). A run of raw gates is transposed once to frame-major order and
//!   copied as one row slice per tick. [`Mode::PerPixel`] keeps one run per
//!   pixel and reads raw samples in place; it is the ablation.
//!
//! Piecewise gates (none in the benchmark corpus) use VVF's own sampler.
#![forbid(unsafe_code)]

use vvf_core::{Error, Gate, GateKind, GateSampler, Limits, Programme, Rgb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    PerPixel,
    RowRuns,
}

/// Counters for one decode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// Gate starts handled (constant writes plus live insertions).
    pub starts: u64,
    /// Live runs started.
    pub runs: u64,
    /// Live run updates (one per live run per tick).
    pub run_updates: u64,
    /// Pixels written by live runs.
    pub live_pixels: u64,
}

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
    let mut ch = [Channel { base: 0, negative: false, step_q: 0, step_r: 0, q: 0, r: 0 }; 3];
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
        let v = if s.negative { i32::from(s.base) - s.q as i32 } else { i32::from(s.base) + s.q as i32 };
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
    Linear { den: u32, ch: Vec<[Channel; 3]> },
    UniformLinear { den: u32, ch: [Channel; 3] },
    Raw(&'a [Rgb]),
    /// Frame-major samples from offset `base` onward.
    RawRows { rows: Vec<Rgb>, base: u32 },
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

fn tag(gate: &Gate) -> Option<Tag> {
    match &gate.kind {
        GateKind::Constant => None,
        GateKind::Linear { end } if *end == gate.reference => None,
        GateKind::Linear { .. } => Some(Tag::Linear(gate.end - gate.start - 1)),
        GateKind::Raw { .. } => Some(Tag::Raw),
        GateKind::PiecewiseLinear { .. } => Some(Tag::Piecewise),
    }
}

/// Live gates starting together, in pixel order, waiting to be grouped.
struct Pending<'a> {
    pixel: u32,
    gate: &'a Gate,
    tag: Tag,
    offset: u32,
}

/// Group `pending` (ascending pixels) into runs and append them to `live`.
fn group<'a>(
    pending: &mut Vec<Pending<'a>>,
    width: u32,
    mode: Mode,
    live: &mut Vec<Run<'a>>,
    stats: &mut Stats,
) -> Result<(), Error> {
    let mut i = 0;
    while i < pending.len() {
        let first = &pending[i];
        let mut j = i + 1;
        if mode == Mode::RowRuns {
            let row = first.pixel / width;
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
        }
        let members = &pending[i..j];
        let w = (j - i) as u32;
        let offset = first.offset;
        let body = match first.tag {
            Tag::Linear(den) => {
                let same = members.iter().all(|m| m.gate == first.gate || (m.gate.reference == first.gate.reference && m.gate.kind == first.gate.kind));
                if same && w > 1 {
                    let GateKind::Linear { end } = first.gate.kind else { unreachable!() };
                    Body::UniformLinear { den, ch: linear_at(first.gate.reference, end, den, offset) }
                } else {
                    let ch = members
                        .iter()
                        .map(|m| {
                            let GateKind::Linear { end } = m.gate.kind else { unreachable!() };
                            linear_at(m.gate.reference, end, den, offset)
                        })
                        .collect();
                    Body::Linear { den, ch }
                }
            }
            Tag::Raw if w == 1 => {
                let GateKind::Raw { samples } = &first.gate.kind else { unreachable!() };
                Body::Raw(samples)
            }
            Tag::Raw => {
                let len = (first.gate.end - first.gate.start) as usize;
                let o0 = offset as usize;
                let wu = w as usize;
                let mut rows = vec![[0u8; 3]; wu * (len - o0)];
                for (k, m) in members.iter().enumerate() {
                    let GateKind::Raw { samples } = &m.gate.kind else { unreachable!() };
                    for (o, s) in samples[o0..].iter().enumerate() {
                        rows[o * wu + k] = *s;
                    }
                }
                Body::RawRows { rows, base: offset }
            }
            Tag::Piecewise => Body::Piecewise(members.iter().map(|m| m.gate.sampler()).collect::<Result<_, _>>()?),
        };
        stats.runs += 1;
        live.push(Run { p0: first.pixel, w, end: first.gate.end, offset, body });
        i = j;
    }
    pending.clear();
    Ok(())
}

/// Decode ticks `[start, end)`, handing each frame to `emit` as it completes.
pub fn decode_with(
    programme: &Programme,
    limits: &Limits,
    mode: Mode,
    start: u32,
    end: u32,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<Stats, Error> {
    programme.validate(limits)?;
    if start >= end || end > programme.frame_count {
        return Err(Error::Invalid("sequence interval"));
    }
    let pixels = programme.pixels.len();
    if pixels.checked_mul(3).is_none_or(|b| b > limits.max_output_bytes) {
        return Err(Error::Limit("carry frame"));
    }
    let width = programme.width;
    let mut frame = vec![[0u8; 3]; pixels];
    let mut live: Vec<Run<'_>> = Vec::new();
    let mut pending: Vec<Pending<'_>> = Vec::new();
    let mut stats = Stats::default();
    // Bucket later gate starts by tick: counts, prefix sums, fill (pixel order).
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
                stats.starts += 1;
                match tag(gate) {
                    None => frame[pixel] = gate.reference,
                    Some(tag) => pending.push(Pending { pixel: pixel as u32, gate, tag, offset: start - gate.start }),
                }
            }
        }
    }
    group(&mut pending, width, mode, &mut live, &mut stats)?;
    for tick in start..end {
        let k = (tick - start) as usize;
        if k > 0 {
            for &(pixel, g) in &events[heads[k] as usize..heads[k + 1] as usize] {
                stats.starts += 1;
                let gate = &programme.pixels[pixel as usize][g as usize];
                match tag(gate) {
                    None => frame[pixel as usize] = gate.reference,
                    Some(tag) => pending.push(Pending { pixel, gate, tag, offset: 0 }),
                }
            }
            group(&mut pending, width, mode, &mut live, &mut stats)?;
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
                Body::RawRows { rows, base } => {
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
            stats.live_pixels += w as u64;
        }
        stats.run_updates += live.len() as u64;
        emit(tick, &frame)?;
        live.retain(|r| r.end > tick + 1);
    }
    Ok(stats)
}

/// Decode into owned frames, the shape `Decoder::decode_sequence` returns.
pub fn decode_sequence(
    programme: &Programme,
    limits: &Limits,
    mode: Mode,
    start: u32,
    end: u32,
) -> Result<(Vec<Vec<Rgb>>, Stats), Error> {
    let frames = end.saturating_sub(start) as usize;
    let bytes = programme.pixels.len().checked_mul(frames).and_then(|n| n.checked_mul(3));
    if bytes.is_none_or(|b| b > limits.max_output_bytes) {
        return Err(Error::Limit("sequence output bytes"));
    }
    let mut out = Vec::with_capacity(frames);
    let stats = decode_with(programme, limits, mode, start, end, |_, f| {
        out.push(f.to_vec());
        Ok(())
    })?;
    Ok((out, stats))
}
