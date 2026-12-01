// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Conditional dot scopes (ARG-HDLS Phase 2): exact conversion of sparse
//! line schedules into dots with bounded exception intervals, the scoped-dot
//! expert, and a streaming source builder whose per-pixel history window is
//! bounded by the exception policy.
use std::mem::size_of;
use vvf_core::{
    hdls::{programme_bytes, HybridField},
    hdls_scopes::{DotScopes, ScopedField},
    Error, Gate, GateKind, Limits, Programme, Rgb, Scene,
};

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("HDLS scope size"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("HDLS scope size"))
}
fn reserve<T>(count: usize) -> Result<Vec<T>, Error> {
    let mut values = Vec::new();
    values
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("HDLS scope allocation"))?;
    Ok(values)
}

/// Encoder policy for scoped dots. Not part of the file format: any exact
/// scope set that validates is decodable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScopePolicy {
    /// Longest exception interval a dot keeps (hysteresis): a pixel that
    /// differs from its dot value for longer becomes a line schedule. In the
    /// source builder it also bounds each pixel's open history window.
    pub max_run: u32,
    /// Exception intervals separated by at most this many ticks at the dot
    /// value are merged. An interval costs 8 bytes and a bridged tick 3, so
    /// bridging up to 2 ticks is always smaller.
    pub merge_gap: u32,
}

impl Default for ScopePolicy {
    fn default() -> Self {
        Self {
            max_run: 64,
            merge_gap: 2,
        }
    }
}

/// v1 bytes of one schedule inside the sparse child: count plus gates.
fn schedule_bytes(schedule: &[Gate]) -> Result<usize, Error> {
    schedule.iter().try_fold(4usize, |n, gate| {
        add(
            add(n, 13)?,
            match &gate.kind {
                GateKind::Constant => 0,
                GateKind::Linear { .. } => 3,
                GateKind::PiecewiseLinear { knots } => add(4, mul(knots.len(), 7)?)?,
                GateKind::Raw { samples } => add(4, mul(samples.len(), 3)?)?,
            },
        )
    })
}

/// Exception intervals of `samples` against `base` (= `samples[0]`) under
/// `policy`, or `None` when a merged interval exceeds `max_run`.
fn exceptions(samples: &[Rgb], policy: ScopePolicy) -> Option<Vec<(u32, u32)>> {
    let base = samples[0];
    let mut intervals: Vec<(u32, u32)> = Vec::new();
    let mut t = 1usize;
    while t < samples.len() {
        if samples[t] == base {
            t += 1;
            continue;
        }
        let start = t;
        while t < samples.len() && samples[t] != base {
            t += 1;
        }
        let (start, end) = (start as u32, t as u32);
        match intervals.last_mut() {
            Some(last) if start - last.1 <= policy.merge_gap => last.1 = end,
            _ => intervals.push((start, end)),
        }
        let last = intervals.last()?;
        if last.1 - last.0 > policy.max_run {
            return None;
        }
    }
    Some(intervals)
}

/// Bytes a pixel costs as a line (address plus schedule) and as a scope.
fn costs(schedule: &[Gate], intervals: &[(u32, u32)]) -> Result<(usize, usize), Error> {
    let ticks = intervals.iter().map(|(s, e)| (e - s) as usize).sum();
    Ok((
        add(4, schedule_bytes(schedule)?)?,
        ScopedField::scope_bytes(intervals.len(), ticks)?,
    ))
}

/// Converts every line whose scoped form is strictly smaller into a scoped
/// dot. Exact: the scoped dot shows its dot value outside its intervals and
/// the original samples inside them. Work is one unit per evaluated sample.
pub fn scope_field(
    field: HybridField,
    policy: ScopePolicy,
    limits: &Limits,
) -> Result<ScopedField, Error> {
    field.validate(limits)?;
    let frames = field.frame_count as usize;
    let lines = field.line_pixels.len();
    if mul(lines, add(frames, 4)?)? > limits.max_work {
        return Err(Error::Limit("HDLS scope conversion work"));
    }
    let scratch = mul(frames, size_of::<Rgb>())?;
    if add(field.allocation_bytes()?, mul(scratch, 2)?)? > limits.max_output_bytes {
        return Err(Error::Limit("HDLS scope conversion residency"));
    }
    let HybridField {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        dots,
        line_pixels,
        lines: programme,
    } = field;
    let mut scopes = DotScopes::default();
    let mut kept_pixels = Vec::new();
    let mut kept = Vec::new();
    let mut samples: Vec<Rgb> = reserve(frames)?;
    for (pixel, schedule) in line_pixels
        .into_iter()
        .zip(programme.map(|p| p.pixels).unwrap_or_default())
    {
        samples.clear();
        for gate in &schedule {
            let sampler = gate.sampler()?;
            for offset in 0..gate.end - gate.start {
                samples.push(sampler.sample_offset(offset)?);
            }
        }
        let scoped = exceptions(&samples, policy)
            .filter(|intervals| !intervals.is_empty())
            .map(|intervals| costs(&schedule, &intervals).map(|c| (c, intervals)))
            .transpose()?
            .filter(|((line, scope), _)| scope < line);
        match scoped {
            Some((_, intervals)) => {
                scopes.pixels.push(pixel);
                scopes
                    .counts
                    .push(u32::try_from(intervals.len()).map_err(|_| Error::Limit("HDLS scopes"))?);
                for &(s, e) in &intervals {
                    scopes
                        .samples
                        .extend_from_slice(&samples[s as usize..e as usize]);
                }
                scopes.intervals.extend(intervals);
            }
            None => {
                kept_pixels.push(pixel);
                kept.push(schedule);
            }
        }
    }
    drop(samples);
    scopes.pixels.shrink_to_fit();
    scopes.counts.shrink_to_fit();
    scopes.intervals.shrink_to_fit();
    scopes.samples.shrink_to_fit();
    kept_pixels.shrink_to_fit();
    kept.shrink_to_fit();
    let lines = if kept.is_empty() {
        None
    } else {
        Some(Programme {
            width: u32::try_from(kept.len()).map_err(|_| Error::Limit("HDLS line count"))?,
            height: 1,
            timebase_num,
            timebase_den,
            frame_count,
            pixels: kept,
        })
    };
    let scoped = ScopedField {
        field: HybridField {
            width,
            height,
            timebase_num,
            timebase_den,
            frame_count,
            dots,
            line_pixels: kept_pixels,
            lines,
        },
        scopes,
    };
    scoped.validate(limits)?;
    Ok(scoped)
}

/// The scoped-dot expert: a v10 file with conditional scopes, offered only
/// when at least one dot is scoped and the complete file is smaller than the
/// reference. Same admission discipline as `compile_hybrid`.
pub fn compile_scoped(
    scene: &Scene,
    limits: &Limits,
    reference_bytes: usize,
    policy: ScopePolicy,
) -> Result<Option<Vec<u8>>, Error> {
    if !scene.is_field_only() {
        return Err(Error::Unsupported("HDLS scene layers"));
    }
    scene.validate(limits)?;
    let source_bytes = programme_bytes(&scene.field)?;
    let frames = scene.field.frame_count as usize;
    let memory_bound = source_bytes
        .checked_mul(6)
        .and_then(|n| n.checked_add(mul(frames, 2 * size_of::<Rgb>()).ok()?))
        .and_then(|n| n.checked_add(4096))
        .ok_or(Error::Limit("HDLS scoped candidate residency"))?;
    if memory_bound > limits.max_output_bytes {
        return Err(Error::Limit("HDLS scoped candidate residency"));
    }
    let field = HybridField::from_programme(scene.field.clone(), limits)?;
    if field.line_pixels.is_empty() {
        return Ok(None);
    }
    let scoped = scope_field(field, policy, limits)?;
    if scoped.scopes.is_empty() {
        return Ok(None);
    }
    let bytes = vvf_container::hdls::encode_scoped(&scoped, limits)?;
    if bytes.len() >= reference_bytes {
        return Ok(None);
    }
    if vvf_container::hdls::parse_scoped(&bytes, limits)? != scoped {
        return Err(Error::Invalid("HDLS scoped candidate reconstruction"));
    }
    Ok(Some(bytes))
}

/// Per-pixel builder state; plain dots have none.
enum Pixel {
    /// A dot with closed exception intervals and, while `open` is set, one
    /// open interval whose samples (with up to `merge_gap` trailing ticks at
    /// the dot value, counted by `gap`) end `samples`.
    Scoped {
        pixel: u32,
        intervals: Vec<(u32, u32)>,
        samples: Vec<Rgb>,
        open: Option<u32>,
        gap: u32,
    },
    /// Promoted: every sample from tick 0.
    Line { pixel: u32, samples: Vec<Rgb> },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScopedSourceStats {
    pub frames: u32,
    pub persistent_pixels: usize,
    pub scoped_pixels: usize,
    pub dynamic_pixels: usize,
    /// Scoped dots that exceeded `max_run` and became lines.
    pub promotions: usize,
    /// Builder heap capacity, excluding caller-owned frames.
    pub peak_bytes: usize,
    pub work_units: usize,
}

pub struct ScopedSourceCompilation {
    pub field: ScopedField,
    pub stats: ScopedSourceStats,
}

/// Streaming exact source builder. A pixel that leaves its first value
/// opens an exception; while it returns within `max_run` ticks it stays a
/// dot, holding only its exception samples. Past `max_run` it is promoted
/// once to a line and keeps its full history from then on. A failed push
/// invalidates the builder.
pub struct ScopedSourceBuilder {
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    frame_count: u32,
    policy: ScopePolicy,
    dots: Vec<Rgb>,
    /// 0 for a plain dot, else 1 + index into `states`.
    map: Vec<u32>,
    states: Vec<Pixel>,
    tick: u32,
    failed: bool,
    limits: Limits,
    /// Bytes of sample and interval storage held by `states`.
    held: usize,
    fixed: usize,
    peak: usize,
    work: usize,
    promotions: usize,
}

impl ScopedSourceBuilder {
    pub fn new(
        width: u32,
        height: u32,
        timebase_num: u32,
        timebase_den: u32,
        frame_count: u32,
        policy: ScopePolicy,
        limits: Limits,
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
            return Err(Error::Invalid("HDLS source dimensions"));
        }
        let pixels = mul(width as usize, height as usize)?;
        if width as usize > limits.max_width
            || height as usize > limits.max_height
            || pixels > limits.max_pixels
            || pixels > u32::MAX as usize - 1
            || frame_count as usize > limits.max_frames
        {
            return Err(Error::Limit("HDLS source dimensions"));
        }
        let fixed = mul(pixels, size_of::<Rgb>() + size_of::<u32>())?;
        if fixed > limits.max_output_bytes || pixels > limits.max_work {
            return Err(Error::Limit("HDLS source residency"));
        }
        let mut map = reserve(pixels)?;
        map.resize(pixels, 0);
        Ok(Self {
            width,
            height,
            timebase_num,
            timebase_den,
            frame_count,
            policy,
            dots: reserve(pixels)?,
            map,
            states: Vec::new(),
            tick: 0,
            failed: false,
            limits,
            held: 0,
            fixed,
            peak: fixed,
            work: pixels,
            promotions: 0,
        })
    }

    pub fn push_frame(&mut self, frame: &[Rgb]) -> Result<(), Error> {
        if self.failed {
            return Err(Error::Invalid("HDLS source builder failed"));
        }
        let result = self.push(frame);
        if result.is_err() {
            self.failed = true;
        }
        result
    }

    fn charge_work(&mut self, n: usize) -> Result<(), Error> {
        self.work = add(self.work, n)?;
        if self.work > self.limits.max_work {
            return Err(Error::Limit("HDLS source work"));
        }
        Ok(())
    }

    /// Accounts a change of held capacity (old and new held together while
    /// a vector reallocates).
    fn account(&mut self, before: usize, after: usize) -> Result<(), Error> {
        let states = mul(self.states.capacity(), size_of::<Pixel>())?;
        let during = add(add(add(self.fixed, states)?, self.held)?, after)?;
        if during > self.limits.max_output_bytes {
            return Err(Error::Limit("HDLS source residency"));
        }
        self.peak = self.peak.max(during);
        self.held = self.held - before + after;
        Ok(())
    }

    fn push(&mut self, frame: &[Rgb]) -> Result<(), Error> {
        if self.tick >= self.frame_count || frame.len() != self.map.len() {
            return Err(Error::Invalid("HDLS source frame"));
        }
        self.charge_work(frame.len())?;
        if self.tick == 0 {
            self.dots.extend_from_slice(frame);
            self.tick = 1;
            return Ok(());
        }
        let tick = self.tick;
        for (index, &colour) in frame.iter().enumerate() {
            let base = self.dots[index];
            let entry = self.map[index] as usize;
            if entry == 0 {
                if colour == base {
                    continue;
                }
                let before = mul(self.states.capacity(), size_of::<Pixel>())?;
                let mut samples = Vec::new();
                samples
                    .try_reserve_exact(self.policy.max_run.clamp(1, 16) as usize)
                    .map_err(|_| Error::Limit("HDLS source allocation"))?;
                samples.push(colour);
                self.states
                    .try_reserve(1)
                    .map_err(|_| Error::Limit("HDLS source allocation"))?;
                let after = mul(self.states.capacity(), size_of::<Pixel>())?;
                // The state vector's growth is accounted as held bytes.
                self.account(0, add(after - before, mul(samples.capacity(), 3)?)?)?;
                self.states.push(Pixel::Scoped {
                    pixel: index as u32,
                    intervals: Vec::new(),
                    samples,
                    open: Some(tick),
                    gap: 0,
                });
                self.map[index] = u32::try_from(self.states.len())
                    .map_err(|_| Error::Limit("HDLS source pixels"))?;
                continue;
            }
            let before = self.state_bytes(entry - 1);
            let promote = match &mut self.states[entry - 1] {
                Pixel::Line { samples, .. } => {
                    samples.push(colour);
                    false
                }
                Pixel::Scoped {
                    intervals,
                    samples,
                    open,
                    gap,
                    ..
                } => match *open {
                    None if colour == base => false,
                    None => {
                        samples.push(colour);
                        *open = Some(tick);
                        *gap = 0;
                        false
                    }
                    Some(start) => {
                        if colour == base {
                            if *gap == self.policy.merge_gap {
                                // The interval closes before its trailing
                                // ticks at the dot value.
                                let end = tick - *gap;
                                samples.truncate(samples.len() - *gap as usize);
                                intervals.push((start, end));
                                *open = None;
                                *gap = 0;
                                false
                            } else {
                                samples.push(colour);
                                *gap += 1;
                                false
                            }
                        } else {
                            samples.push(colour);
                            *gap = 0;
                            tick + 1 - start > self.policy.max_run
                        }
                    }
                },
            };
            if promote {
                self.promote(entry - 1, base, tick)?;
            }
            let after = self.state_bytes(entry - 1);
            self.account(before, after)?;
        }
        self.tick += 1;
        Ok(())
    }

    fn state_bytes(&self, i: usize) -> usize {
        match &self.states[i] {
            Pixel::Scoped {
                intervals, samples, ..
            } => intervals.capacity() * size_of::<(u32, u32)>() + samples.capacity() * 3,
            Pixel::Line { samples, .. } => samples.capacity() * 3,
        }
    }

    /// Rebuilds a scoped dot's history from tick 0 through `tick` as a line.
    /// The caller accounts the change of held bytes.
    fn promote(&mut self, i: usize, base: Rgb, tick: u32) -> Result<(), Error> {
        let length = tick as usize + 1;
        self.charge_work(length)?;
        let frames = self.frame_count as usize;
        let (pixel, history) = {
            let Pixel::Scoped {
                pixel,
                intervals,
                samples,
                open,
                ..
            } = &self.states[i]
            else {
                return Ok(());
            };
            let mut history = reserve(length.max(frames / 4).min(frames))?;
            history.resize(length, base);
            let mut next = 0;
            let open_start = open.unwrap_or(tick);
            for &(s, e) in intervals
                .iter()
                .chain(std::iter::once(&(open_start, tick + 1)))
            {
                for t in s..e {
                    history[t as usize] = samples[next];
                    next += 1;
                }
            }
            (*pixel, history)
        };
        self.states[i] = Pixel::Line {
            pixel,
            samples: history,
        };
        self.promotions += 1;
        Ok(())
    }

    pub fn finish(mut self) -> Result<ScopedSourceCompilation, Error> {
        if self.failed {
            return Err(Error::Invalid("HDLS source builder failed"));
        }
        if self.tick != self.frame_count {
            return Err(Error::Invalid("HDLS source incomplete"));
        }
        let frames = self.frame_count;
        let count = self.states.len();
        self.charge_work(mul(count, 8)?)?;
        let mut states = std::mem::take(&mut self.states);
        states.sort_unstable_by_key(|state| match state {
            Pixel::Scoped { pixel, .. } | Pixel::Line { pixel, .. } => *pixel,
        });
        let mut scopes = DotScopes::default();
        let mut line_pixels = Vec::new();
        let mut schedules = Vec::new();
        for state in states {
            match state {
                Pixel::Scoped {
                    pixel,
                    mut intervals,
                    mut samples,
                    open,
                    gap,
                } => {
                    if let Some(start) = open {
                        samples.truncate(samples.len() - gap as usize);
                        intervals.push((start, frames - gap));
                    }
                    let base = self.dots[pixel as usize];
                    let ticks = samples.len();
                    let scope = ScopedField::scope_bytes(intervals.len(), ticks)?;
                    let first = intervals[0].0;
                    // The same pixel as a line: constant prefix and raw tail.
                    let line = add(
                        4,
                        add(4, add(13, add(17, mul((frames - first) as usize, 3)?)?)?)?,
                    )?;
                    if scope < line {
                        scopes.pixels.push(pixel);
                        scopes.counts.push(intervals.len() as u32);
                        scopes.intervals.extend(intervals);
                        scopes.samples.extend(samples);
                    } else {
                        self.charge_work(frames as usize)?;
                        let mut history = reserve(frames as usize)?;
                        history.resize(frames as usize, base);
                        let mut next = 0;
                        for &(s, e) in &intervals {
                            for t in s..e {
                                history[t as usize] = samples[next];
                                next += 1;
                            }
                        }
                        line_pixels.push(pixel);
                        schedules.push(line_schedule(base, history)?);
                    }
                }
                Pixel::Line { pixel, samples } => {
                    let base = self.dots[pixel as usize];
                    line_pixels.push(pixel);
                    schedules.push(line_schedule(base, samples)?);
                }
            }
        }
        let field = HybridField {
            width: self.width,
            height: self.height,
            timebase_num: self.timebase_num,
            timebase_den: self.timebase_den,
            frame_count: frames,
            dots: self.dots,
            line_pixels,
            lines: if schedules.is_empty() {
                None
            } else {
                Some(Programme {
                    width: u32::try_from(schedules.len())
                        .map_err(|_| Error::Limit("HDLS line count"))?,
                    height: 1,
                    timebase_num: self.timebase_num,
                    timebase_den: self.timebase_den,
                    frame_count: frames,
                    pixels: schedules,
                })
            },
        };
        let scoped = ScopedField { field, scopes };
        scoped.validate(&self.limits)?;
        let stats = ScopedSourceStats {
            frames,
            persistent_pixels: scoped.field.dots.len()
                - scoped.field.line_pixels.len()
                - scoped.scopes.pixels.len(),
            scoped_pixels: scoped.scopes.pixels.len(),
            dynamic_pixels: scoped.field.line_pixels.len(),
            promotions: self.promotions,
            peak_bytes: self.peak,
            work_units: self.work,
        };
        Ok(ScopedSourceCompilation {
            field: scoped,
            stats,
        })
    }
}

/// A complete history as v1 gates: a constant prefix at `base`, then a raw
/// tail from the first change (constant when the tail never varies).
fn line_schedule(base: Rgb, mut history: Vec<Rgb>) -> Result<Vec<Gate>, Error> {
    let frames = history.len() as u32;
    let first = history
        .iter()
        .position(|&c| c != base)
        .unwrap_or(history.len()) as u32;
    let mut gates = reserve(2)?;
    if first == frames {
        gates.push(Gate {
            start: 0,
            end: frames,
            reference: base,
            kind: GateKind::Constant,
        });
        return Ok(gates);
    }
    gates.push(Gate {
        start: 0,
        end: first,
        reference: base,
        kind: GateKind::Constant,
    });
    let tail: Vec<Rgb> = history.split_off(first as usize);
    let reference = tail[0];
    let kind = if tail.iter().all(|&c| c == reference) {
        GateKind::Constant
    } else {
        GateKind::Raw { samples: tail }
    };
    gates.push(Gate {
        start: first,
        end: frames,
        reference,
        kind,
    });
    Ok(gates)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exceptions_merge_short_gaps_and_respect_the_run_bound() {
        let b = [9u8; 3];
        let x = [1u8; 3];
        let policy = ScopePolicy {
            max_run: 4,
            merge_gap: 2,
        };
        // Gaps of 2 merge, a gap of 3 does not.
        let s = [b, x, b, b, x, b, b, b, x, b];
        assert_eq!(exceptions(&s, policy), Some(vec![(1, 5), (8, 9)]));
        // A merged run of 5 > 4 is refused.
        let s = [b, x, x, b, x, x, b];
        assert_eq!(exceptions(&s, policy), None);
        assert_eq!(exceptions(&[b, b, b], policy), Some(vec![]));
    }
}
