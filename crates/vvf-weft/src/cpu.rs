//! WEFT-E lowering and the WEFT-CPU executor (path C).
//!
//! Lowering turns a validated programme into an execution plan of three
//! action kinds, executed under *frame carry*: tick `t` starts as a copy of
//! tick `t − 1` (one bulk copy), so work is needed only where something
//! changes.
//!
//! - `Write`: a `fill` is written once, at the first emitted tick of its span.
//!   Exclusive coverage guarantees nothing else writes those cells until the
//!   span ends, so the carried value stays correct.
//! - `Ramp`: live for its span. Uniform ramps write one value per tick over
//!   the region. Per-pixel ramps advance an exact quotient/remainder
//!   accumulator per channel instead of dividing (see [`Lane`]).
//! - `Stream`: live for its span; samples are stored frame-major so each
//!   tick copies whole row slices.
//!
//! WEFT-E is ephemeral: it is built per execution, and its construction time
//! is part of every measurement.

use crate::ir::{interpolate, Domain, Op, Payload, Rect, Rgb, Span};
use crate::validate::{Error, Valid};

/// One channel of a per-pixel ramp: value(o) = base ± ⌊(a·o + ⌊den/2⌋) / den⌋,
/// which is exactly [`interpolate`] for `|to − from| = a`. The quotient and
/// remainder advance by `(a / den, a % den)` per tick, with one carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lane {
    pub(crate) base: u8,
    pub(crate) negative: bool,
    pub(crate) step_q: u16,
    pub(crate) step_r: u32,
}

#[derive(Clone, Debug)]
pub(crate) enum Action {
    Write {
        region: Rect,
        value: Payload,
    },
    UniformRamp {
        region: Rect,
        from: Rgb,
        to: Rgb,
        den: u32,
    },
    Ramp {
        region: Rect,
        den: u32,
        lanes: Vec<[Lane; 3]>,
    },
    Stream {
        region: Rect,
        samples: Vec<Rgb>,
    },
}

#[derive(Clone, Debug)]
pub struct Plan {
    pub(crate) domain: Domain,
    pub(crate) actions: Vec<(Span, Action)>,
    /// Action indices ordered by span start.
    pub(crate) order: Vec<u32>,
    pub(crate) bytes: usize,
}

/// Counters for one plan execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CpuStats {
    /// Actions executed, summed over ticks (one-shot writes count once).
    pub dispatches: u64,
    /// Frame carries (bulk copies).
    pub carries: u64,
    /// Pixel values written by actions (excluding carries).
    pub pixel_writes: u64,
    /// Peak bytes of live ramp accumulator state.
    pub peak_state_bytes: usize,
}

impl Plan {
    pub fn actions(&self) -> usize {
        self.actions.len()
    }
    /// Bytes held by the plan's payloads.
    pub fn bytes(&self) -> usize {
        self.bytes
    }
    pub fn kinds(&self) -> [usize; 4] {
        let mut k = [0; 4];
        for (_, a) in &self.actions {
            k[match a {
                Action::Write { .. } => 0,
                Action::UniformRamp { .. } => 1,
                Action::Ramp { .. } => 2,
                Action::Stream { .. } => 3,
            }] += 1;
        }
        k
    }
}

pub(crate) fn lanes(from: Rgb, to: Rgb, den: u32) -> [Lane; 3] {
    let mut out = [Lane {
        base: 0,
        negative: false,
        step_q: 0,
        step_r: 0,
    }; 3];
    for c in 0..3 {
        let d = i32::from(to[c]) - i32::from(from[c]);
        let a = d.unsigned_abs();
        out[c] = Lane {
            base: from[c],
            negative: d < 0,
            step_q: (a / den) as u16,
            step_r: a % den,
        };
    }
    out
}

/// Lower a validated programme (consumes it, so payloads move rather than copy).
pub fn lower(valid: Valid) -> Plan {
    let domain = valid.domain();
    let programme = valid.into_programme();
    let mut actions = Vec::with_capacity(programme.rwus.len());
    let mut bytes = 0usize;
    for rwu in programme.rwus {
        let region = rwu.region;
        let area = region.area();
        let action = match rwu.op {
            Op::Fill { value } => Action::Write { region, value },
            Op::Ramp {
                from: Payload::Uniform(from),
                to: Payload::Uniform(to),
                den,
            } => Action::UniformRamp {
                region,
                from,
                to,
                den,
            },
            Op::Ramp { from, to, den } => Action::Ramp {
                region,
                den,
                lanes: (0..area)
                    .map(|i| lanes(from.get(i), to.get(i), den))
                    .collect(),
            },
            Op::Piecewise { .. } => {
                // Lowered through split-piecewise semantics, one knot interval at a time.
                let split = crate::passes::split_piecewise(crate::ir::Programme {
                    domain,
                    rwus: vec![crate::ir::Rwu {
                        region,
                        span: rwu.span,
                        op: rwu.op,
                    }],
                });
                for part in split.rwus {
                    let valid_part = Valid::trusted(crate::ir::Programme {
                        domain,
                        rwus: vec![part],
                    });
                    let sub = lower(valid_part);
                    bytes += sub.bytes;
                    actions.extend(sub.actions);
                }
                continue;
            }
            Op::Sample { samples } => {
                let len = rwu.span.len() as usize;
                let mut frame_major = vec![[0u8; 3]; samples.len()];
                for (i, chunk) in samples.chunks_exact(len).enumerate() {
                    for (o, s) in chunk.iter().enumerate() {
                        frame_major[o * area + i] = *s;
                    }
                }
                Action::Stream {
                    region,
                    samples: frame_major,
                }
            }
        };
        bytes += action_bytes(&action);
        actions.push((rwu.span, action));
    }
    Plan::assemble(domain, actions, bytes)
}

impl Plan {
    pub(crate) fn assemble(domain: Domain, actions: Vec<(Span, Action)>, bytes: usize) -> Self {
        let mut order: Vec<u32> = (0..actions.len() as u32).collect();
        order.sort_by_key(|&i| actions[i as usize].0.start);
        Plan {
            domain,
            actions,
            order,
            bytes,
        }
    }
}

pub(crate) fn action_bytes(action: &Action) -> usize {
    match action {
        Action::Write { value, .. } => value.bytes(),
        Action::UniformRamp { .. } => 10,
        Action::Ramp { lanes, .. } => lanes.len() * std::mem::size_of::<[Lane; 3]>(),
        Action::Stream { samples, .. } => samples.len() * 3,
    }
}

#[inline]
fn rows(region: Rect, width: usize) -> impl Iterator<Item = (usize, usize)> {
    let w = region.width as usize;
    (region.y..region.y + region.height).map(move |y| {
        let at = y as usize * width + region.x as usize;
        (at, at + w)
    })
}

fn write_payload(frame: &mut [Rgb], width: usize, region: Rect, value: &Payload) {
    let w = region.width as usize;
    match value {
        Payload::Uniform(v) => {
            for (a, b) in rows(region, width) {
                frame[a..b].fill(*v);
            }
        }
        Payload::PerPixel(values) => {
            for ((a, b), src) in rows(region, width).zip(values.chunks_exact(w)) {
                frame[a..b].copy_from_slice(src);
            }
        }
    }
}

/// Live state of one active action.
struct Live {
    action: u32,
    end: u32,
    /// Per-pixel (quotient, remainder) per channel, for `Ramp`.
    state: Vec<[(u32, u32); 3]>,
}

fn start_state(lanes: &[[Lane; 3]], den: u32, offset: u32) -> Vec<[(u32, u32); 3]> {
    lanes
        .iter()
        .map(|l| {
            let mut s = [(0, 0); 3];
            for c in 0..3 {
                let a = u64::from(l[c].step_q) * u64::from(den) + u64::from(l[c].step_r);
                let n = a * u64::from(offset) + u64::from(den / 2);
                s[c] = ((n / u64::from(den)) as u32, (n % u64::from(den)) as u32);
            }
            s
        })
        .collect()
}

/// Execute ticks `[start, end)`, handing each completed frame to `emit`
/// (publication happens as soon as a tick's live actions are done).
pub fn execute_with(
    plan: &Plan,
    start: u32,
    end: u32,
    max_output_bytes: usize,
    mut emit: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
) -> Result<CpuStats, Error> {
    let domain = plan.domain;
    if start >= end || end > domain.frames {
        return Err(Error::Invalid("tick interval"));
    }
    let width = domain.width as usize;
    let pixels = domain.pixels();
    if pixels.checked_mul(3).is_none_or(|b| b > max_output_bytes) {
        return Err(Error::Limit("carry frame"));
    }
    let mut stats = CpuStats::default();
    let mut frame = vec![[0u8; 3]; pixels];
    let mut live: Vec<Live> = Vec::new();
    let mut state_bytes = 0usize;
    // Activate everything whose span contains `start`.
    let mut next = 0usize;
    let mut pending: Vec<(u32, u32)> = Vec::new(); // (action, offset at first tick)
    while next < plan.order.len() && plan.actions[plan.order[next] as usize].0.start <= start {
        let i = plan.order[next];
        let span = plan.actions[i as usize].0;
        if span.end > start {
            pending.push((i, start - span.start));
        }
        next += 1;
    }
    for tick in start..end {
        if tick > start {
            while next < plan.order.len() && plan.actions[plan.order[next] as usize].0.start == tick
            {
                pending.push((plan.order[next], 0));
                next += 1;
            }
        }
        for (i, offset) in pending.drain(..) {
            let (span, action) = &plan.actions[i as usize];
            match action {
                Action::Write { region, value } => {
                    write_payload(&mut frame, width, *region, value);
                    stats.dispatches += 1;
                    stats.pixel_writes += region.area() as u64;
                }
                Action::Ramp { lanes, den, .. } => {
                    let state = start_state(lanes, *den, offset);
                    state_bytes += state.len() * 24;
                    live.push(Live {
                        action: i,
                        end: span.end,
                        state,
                    });
                }
                _ => live.push(Live {
                    action: i,
                    end: span.end,
                    state: Vec::new(),
                }),
            }
        }
        stats.peak_state_bytes = stats.peak_state_bytes.max(state_bytes);
        for l in &mut live {
            let (span, action) = &plan.actions[l.action as usize];
            let offset = tick - span.start;
            match action {
                Action::UniformRamp {
                    region,
                    from,
                    to,
                    den,
                } => {
                    let v = interpolate(*from, *to, offset, *den);
                    for (a, b) in rows(*region, width) {
                        frame[a..b].fill(v);
                    }
                    stats.pixel_writes += region.area() as u64;
                }
                Action::Ramp { region, den, lanes } => {
                    let den = *den;
                    let mut index = 0;
                    for (a, b) in rows(*region, width) {
                        for px in &mut frame[a..b] {
                            let lane = &lanes[index];
                            let st = &mut l.state[index];
                            for c in 0..3 {
                                let (q, r) = &mut st[c];
                                let value = if lane[c].negative {
                                    i32::from(lane[c].base) - *q as i32
                                } else {
                                    i32::from(lane[c].base) + *q as i32
                                };
                                px[c] = value.clamp(0, 255) as u8;
                                *r += lane[c].step_r;
                                *q += u32::from(lane[c].step_q);
                                if *r >= den {
                                    *r -= den;
                                    *q += 1;
                                }
                            }
                            index += 1;
                        }
                    }
                    stats.pixel_writes += index as u64;
                }
                Action::Stream { region, samples } => {
                    let area = region.area();
                    let src = &samples[offset as usize * area..(offset as usize + 1) * area];
                    let w = region.width as usize;
                    for ((a, b), row) in rows(*region, width).zip(src.chunks_exact(w)) {
                        frame[a..b].copy_from_slice(row);
                    }
                    stats.pixel_writes += area as u64;
                }
                Action::Write { .. } => unreachable!("writes are never live"),
            }
            stats.dispatches += 1;
        }
        emit(tick, &frame)?;
        live.retain(|l| {
            let keep = l.end > tick + 1;
            if !keep {
                state_bytes -= l.state.len() * 24;
            }
            keep
        });
        if tick + 1 < end {
            stats.carries += 1;
        }
    }
    Ok(stats)
}

/// Execute into owned frames (the shape VVF's `decode_sequence` returns).
pub fn execute(
    plan: &Plan,
    start: u32,
    end: u32,
    max_output_bytes: usize,
) -> Result<(Vec<Vec<Rgb>>, CpuStats), Error> {
    let frames = (end.saturating_sub(start)) as usize;
    let bytes = plan
        .domain
        .pixels()
        .checked_mul(frames)
        .and_then(|n| n.checked_mul(3));
    if bytes.is_none_or(|b| b > max_output_bytes) {
        return Err(Error::Limit("output bytes"));
    }
    let mut out = Vec::with_capacity(frames);
    let stats = execute_with(plan, start, end, max_output_bytes, |_, f| {
        out.push(f.to_vec());
        Ok(())
    })?;
    Ok((out, stats))
}
