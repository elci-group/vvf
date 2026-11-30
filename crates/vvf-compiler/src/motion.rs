// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact integer-translation sprite extraction for v2 motion caches.
//!
//! One binary-mask template is taken from the first tick at which any pixel
//! with an observed strict-majority background differs from that background.
//! The template is then located at each later tick by exact comparison: first
//! at the constant-velocity prediction and the previous position, then by a
//! bounded raster scan of anchor-coloured pixels, so there is no translation
//! search window. The sprite's interval ends at the first tick where it is not
//! found; a later reappearance (interior absence) rejects the candidate.
//!
//! Changes the sprite does not explain (other objects, pixels without an
//! observed majority) stay in ordinary per-pixel schedules. Pixels the sprite
//! never covers keep their independent schedules; covered pixels are
//! re-planned exactly with occluded ticks treated as unobserved. Occluded
//! samples are never visible: every opaque sprite pixel equals the source at
//! its tick, and the caller still decodes the complete candidate and admits it
//! only on a strict complete-file byte win.

use crate::{container_work_bound, plan_pixel, reserve, CompileOptions, Work};
use vvf_core::{Error, Gate, GateKind, Limits, MotionCache, Programme, Rgb, Scene, Video};

/// Exact template verifications per tick for the anchor scan. Exceeding it
/// (many identically coloured candidates) conservatively rejects the sprite.
const SCAN_CANDIDATES: usize = 64;

struct Template {
    width: u32,
    height: u32,
    appearance: Vec<Rgb>,
    mask: Vec<bool>,
    /// Raster-first opaque pixel, local to the template.
    anchor: (u32, u32),
}

/// A located sprite: its template, first tick and one position per tick.
struct Track {
    template: Template,
    first: usize,
    positions: Vec<(u32, u32)>,
}

enum Located {
    Found((u32, u32)),
    Absent,
    Ambiguous,
}

struct Frame<'a> {
    samples: &'a [Rgb],
    background: &'a [Rgb],
    known: &'a [bool],
    width: u32,
    height: u32,
}

impl Frame<'_> {
    /// True when the template's opaque pixels at `(left, top)` all equal the
    /// source. The whole template rectangle must lie inside the frame.
    fn matches(
        &self,
        template: &Template,
        (left, top): (u32, u32),
        work: &mut Work,
    ) -> Result<bool, Error> {
        let inside = |start: u32, size: u32, limit: u32| matches!(start.checked_add(size), Some(end) if end <= limit);
        if !inside(left, template.width, self.width) || !inside(top, template.height, self.height) {
            return Ok(false);
        }
        // The sprite is present only where its anchor is not explained by an
        // observed background, matching the scan's candidate rule.
        let (anchor_x, anchor_y) = template.anchor;
        let anchor = (top + anchor_y) as usize * self.width as usize + (left + anchor_x) as usize;
        if self.known[anchor] && self.samples[anchor] == self.background[anchor] {
            return Ok(false);
        }
        work.charge(template.appearance.len())?;
        for y in 0..template.height {
            for x in 0..template.width {
                let local = y as usize * template.width as usize + x as usize;
                if !template.mask[local] {
                    continue;
                }
                let index = (top + y) as usize * self.width as usize + (left + x) as usize;
                if self.samples[index] != template.appearance[local] {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// Try the hints, then scan for anchor-coloured pixels that are not
    /// explained by an observed background.
    fn locate(
        &self,
        template: &Template,
        hints: &[(u32, u32)],
        work: &mut Work,
    ) -> Result<Located, Error> {
        for &hint in hints {
            if self.matches(template, hint, work)? {
                return Ok(Located::Found(hint));
            }
        }
        work.charge(self.samples.len())?;
        let (anchor_x, anchor_y) = template.anchor;
        let colour =
            template.appearance[anchor_y as usize * template.width as usize + anchor_x as usize];
        let mut verified = 0usize;
        for (index, sample) in self.samples.iter().enumerate() {
            if *sample != colour || (self.known[index] && *sample == self.background[index]) {
                continue;
            }
            let x = (index % self.width as usize) as u32;
            let y = (index / self.width as usize) as u32;
            let (Some(left), Some(top)) = (x.checked_sub(anchor_x), y.checked_sub(anchor_y)) else {
                continue;
            };
            if hints.contains(&(left, top)) {
                continue;
            }
            if verified == SCAN_CANDIDATES {
                return Ok(Located::Ambiguous);
            }
            verified += 1;
            if self.matches(template, (left, top), work)? {
                return Ok(Located::Found((left, top)));
            }
        }
        Ok(Located::Absent)
    }
}

/// Build the single-sprite candidate scene, or `None` when no exact reused
/// sprite exists. `independent` is the already compiled per-pixel field.
pub(crate) fn candidate(
    video: &Video,
    independent: &Programme,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Scene>, Error> {
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    if frames < 3 || video.width > i32::MAX as u32 || video.height > i32::MAX as u32 {
        return Ok(None);
    }
    // Conservative bound for the background, observation and coverage flags,
    // sort scratch, timelines, trajectories and a one-gate-per-pixel field
    // before allocation. Larger re-planned schedules are bounded below.
    let per_pixel = std::mem::size_of::<Vec<Gate>>()
        + std::mem::size_of::<Gate>()
        + std::mem::size_of::<Rgb>()
        + 2 * std::mem::size_of::<bool>();
    let per_frame = std::mem::size_of::<u32>()
        + std::mem::size_of::<(i32, i32)>()
        + 2 * std::mem::size_of::<Rgb>()
        + std::mem::size_of::<bool>();
    let scratch_bytes = pixels
        .checked_mul(per_pixel)
        .and_then(|bytes| {
            frames
                .checked_mul(per_frame)
                .and_then(|extra| bytes.checked_add(extra))
        })
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<MotionCache>()))
        .and_then(|bytes| bytes.checked_add(std::mem::size_of::<Scene>()))
        .ok_or(Error::Limit("motion candidate allocation"))?;
    if scratch_bytes > limits.max_output_bytes {
        return Err(Error::Limit("motion candidate allocation"));
    }
    // Sorting packed RGB values permits deterministic exact mode counts without
    // a source-controlled hash table. Charge its bounded comparison envelope
    // plus all source scans before beginning the candidate search.
    let sort_levels = usize::BITS as usize - frames.leading_zeros() as usize;
    let search_work = pixels
        .checked_mul(frames)
        .and_then(|samples| samples.checked_mul(sort_levels + 8))
        .ok_or(Error::Limit("motion candidate work"))?;
    work.charge(search_work)?;
    let mut background = Vec::new();
    reserve(&mut background, pixels, limits)?;
    let mut known = Vec::new();
    reserve(&mut known, pixels, limits)?;
    let mut values = Vec::new();
    reserve(&mut values, frames, limits)?;
    for pixel in 0..pixels {
        values.clear();
        values.extend(video.frames.iter().map(|frame| pack(frame[pixel])));
        values.sort_unstable();
        let mut best = (0usize, 0u32);
        let mut cursor = 0;
        while cursor < values.len() {
            let value = values[cursor];
            let start = cursor;
            while cursor < values.len() && values[cursor] == value {
                cursor += 1;
            }
            let count = cursor - start;
            if count > best.0 {
                best = (count, value);
            }
        }
        // A persistent reference needs an observed strict majority; this
        // experiment never guesses unseen backgrounds. Other pixels are only
        // ever reproduced by their own schedules.
        let observed = best.0 > frames / 2;
        known.push(observed);
        background.push(if observed {
            unpack(best.1)
        } else {
            video.frames[0][pixel]
        });
    }
    let view = |tick: usize| Frame {
        samples: &video.frames[tick],
        background: &background,
        known: &known,
        width: video.width,
        height: video.height,
    };
    let mut first = None;
    for (tick, frame) in video.frames.iter().enumerate() {
        if let Some(bounds) = difference_bounds(frame, &background, &known, video.width) {
            first = Some((tick, bounds));
            break;
        }
    }
    let Some((first, (left, top, width, height))) = first else {
        return Ok(None);
    };
    let template = template_at(
        video,
        &background,
        &known,
        first,
        (left, top, width, height),
        limits,
    )?;
    let mut positions: Vec<(u32, u32)> = Vec::new();
    reserve(&mut positions, frames - first, limits)?;
    positions.push((left, top));
    let mut end = frames;
    for tick in first + 1..frames {
        let previous = positions[positions.len() - 1];
        let mut hints = [previous; 2];
        let mut hint_count = 1;
        if let Some(&before) = positions
            .len()
            .checked_sub(2)
            .and_then(|i| positions.get(i))
        {
            // Constant-velocity prediction first, then a stationary sprite.
            let predict =
                |now: u32, then: u32| (2 * i64::from(now) - i64::from(then)).try_into().ok();
            if let (Some(x), Some(y)) =
                (predict(previous.0, before.0), predict(previous.1, before.1))
            {
                hints = [(x, y), previous];
                hint_count = 2;
            }
        }
        match view(tick).locate(&template, &hints[..hint_count], work)? {
            Located::Found(position) => positions.push(position),
            Located::Absent => {
                end = tick;
                break;
            }
            Located::Ambiguous => return Ok(None),
        }
    }
    // Interior absence: once missing, the same sprite must not reappear.
    for tick in end.saturating_add(1)..frames {
        if !matches!(view(tick).locate(&template, &[], work)?, Located::Absent) {
            return Ok(None);
        }
    }
    let track = Track {
        template,
        first,
        positions,
    };
    let field = occluded_field(
        video,
        independent,
        options,
        &track,
        &background,
        limits,
        work,
    )?;
    let Track {
        template,
        positions,
        ..
    } = track;
    let mut trajectory = Vec::new();
    reserve(&mut trajectory, positions.len(), limits)?;
    trajectory.extend(positions.iter().map(|&(x, y)| (x as i32, y as i32)));
    let cache = MotionCache {
        cache_id: 0,
        width: template.width,
        height: template.height,
        pixels: template.appearance,
        mask: template.mask,
        start_tick: first as u32,
        end_tick: end as u32,
        positions: trajectory,
        priority: 0,
    };
    let mut motion = Vec::new();
    reserve(&mut motion, 1, limits)?;
    motion.push(cache);
    let scene = Scene {
        field,
        modulation: None,
        motion,
        gain: None,
    };
    scene.validate(limits)?;
    Ok(Some(scene))
}

fn template_at(
    video: &Video,
    background: &[Rgb],
    known: &[bool],
    tick: usize,
    (left, top, width, height): (u32, u32, u32, u32),
    limits: &Limits,
) -> Result<Template, Error> {
    let visual_samples = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("motion appearance allocation"))?;
    let mut appearance = Vec::new();
    let mut mask = Vec::new();
    reserve(&mut appearance, visual_samples, limits)?;
    reserve(&mut mask, visual_samples, limits)?;
    let mut anchor = None;
    let frame = &video.frames[tick];
    for y in 0..height {
        for x in 0..width {
            let index = (top + y) as usize * video.width as usize + (left + x) as usize;
            let opaque = known[index] && frame[index] != background[index];
            if opaque && anchor.is_none() {
                anchor = Some((x, y));
            }
            mask.push(opaque);
            appearance.push(if opaque { frame[index] } else { [0; 3] });
        }
    }
    let anchor = anchor.ok_or(Error::Invalid("motion template anchor"))?;
    Ok(Template {
        width,
        height,
        appearance,
        mask,
        anchor,
    })
}

/// Field under the sprite: never-covered pixels keep their independent
/// schedules (re-planned exactly when the profile is lossy), pixels whose
/// visible samples share one value become one constant gate, and other
/// covered pixels are re-planned with occluded ticks interpolated between
/// their visible neighbours.
fn occluded_field(
    video: &Video,
    independent: &Programme,
    options: &CompileOptions,
    track: &Track,
    background: &[Rgb],
    limits: &Limits,
    work: &mut Work,
) -> Result<Programme, Error> {
    let Track {
        template,
        first,
        positions,
    } = track;
    let first = *first;
    let pixels = video.frames[0].len();
    let frames = video.frames.len();
    let exact = CompileOptions {
        max_error: 0,
        ..options.clone()
    };
    let mut covered = Vec::new();
    reserve(&mut covered, pixels, limits)?;
    covered.resize(pixels, false);
    for &(left, top) in positions {
        work.charge(template.mask.len())?;
        for y in 0..template.height {
            for x in 0..template.width {
                if template.mask[y as usize * template.width as usize + x as usize] {
                    covered[(top + y) as usize * video.width as usize + (left + x) as usize] = true;
                }
            }
        }
    }
    let occluded = |pixel: usize, tick: usize| -> bool {
        let Some(&(left, top)) = tick.checked_sub(first).and_then(|i| positions.get(i)) else {
            return false;
        };
        let x = (pixel % video.width as usize) as u32;
        let y = (pixel / video.width as usize) as u32;
        match (x.checked_sub(left), y.checked_sub(top)) {
            (Some(lx), Some(ly)) if lx < template.width && ly < template.height => {
                template.mask[ly as usize * template.width as usize + lx as usize]
            }
            _ => false,
        }
    };
    // Every pixel's visible samples are scanned once for the constant test.
    work.charge(
        pixels
            .checked_mul(frames)
            .ok_or(Error::Limit("motion field work"))?,
    )?;
    let mut programmes = Vec::new();
    reserve(&mut programmes, pixels, limits)?;
    let mut timeline = Vec::new();
    reserve(&mut timeline, frames, limits)?;
    let mut hidden = Vec::new();
    reserve(&mut hidden, frames, limits)?;
    let mut total_gates = 0usize;
    let mut total_knots = 0usize;
    let mut programme_bytes = pixels
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .ok_or(Error::Limit("motion field allocation"))?;
    for pixel in 0..pixels {
        hidden.clear();
        hidden.extend((0..frames).map(|tick| covered[pixel] && occluded(pixel, tick)));
        let mut visible = (0..frames).filter(|&tick| !hidden[tick]);
        let reference = visible.next().map(|tick| video.frames[tick][pixel]);
        let constant = match reference {
            Some(value) => visible.all(|tick| video.frames[tick][pixel] == value),
            None => true,
        };
        let (gates, gate_bytes) = if constant {
            let reference = reference.unwrap_or(background[pixel]);
            let mut schedule = Vec::new();
            reserve(&mut schedule, 1, limits)?;
            schedule.push(Gate {
                start: 0,
                end: frames as u32,
                reference,
                kind: GateKind::Constant,
            });
            (schedule, std::mem::size_of::<Gate>())
        } else if !covered[pixel] && options.max_error == 0 {
            let source = &independent.pixels[pixel];
            work.charge(source.len())?;
            let mut schedule = Vec::new();
            reserve(&mut schedule, source.len(), limits)?;
            schedule.extend(source.iter().cloned());
            let bytes = schedule_bytes(&schedule)?;
            (schedule, bytes)
        } else {
            timeline.clear();
            timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
            fill_hidden(&mut timeline, &hidden);
            let output_budget = limits
                .max_output_bytes
                .checked_sub(programme_bytes)
                .ok_or(Error::Limit("motion field allocation"))?;
            plan_pixel(
                &timeline,
                &exact,
                limits,
                work,
                output_budget,
                limits.max_gates.saturating_sub(total_gates),
                limits.max_knots.saturating_sub(total_knots),
            )?
        };
        programme_bytes = programme_bytes
            .checked_add(gate_bytes)
            .ok_or(Error::Limit("motion field allocation"))?;
        if programme_bytes > limits.max_output_bytes {
            return Err(Error::Limit("motion field allocation"));
        }
        total_gates = total_gates
            .checked_add(gates.len())
            .ok_or(Error::Limit("motion field gate count"))?;
        if total_gates > limits.max_gates {
            return Err(Error::Limit("motion field gate count"));
        }
        for gate in &gates {
            if let GateKind::PiecewiseLinear { knots } = &gate.kind {
                total_knots = total_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("motion field knot count"))?;
                if total_knots > limits.max_knots {
                    return Err(Error::Limit("motion field knot count"));
                }
            }
        }
        programmes.push(gates);
    }
    Ok(Programme {
        width: video.width,
        height: video.height,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frame_count: frames as u32,
        pixels: programmes,
    })
}

fn schedule_bytes(schedule: &[Gate]) -> Result<usize, Error> {
    schedule.iter().try_fold(0usize, |bytes, gate| {
        let extra = match &gate.kind {
            GateKind::PiecewiseLinear { knots } => {
                knots.len().checked_mul(std::mem::size_of::<(u32, Rgb)>())
            }
            GateKind::Raw { samples } => samples.len().checked_mul(std::mem::size_of::<Rgb>()),
            _ => Some(0),
        };
        extra
            .and_then(|extra| extra.checked_add(std::mem::size_of::<Gate>()))
            .and_then(|gate_bytes| bytes.checked_add(gate_bytes))
            .ok_or(Error::Limit("motion field allocation"))
    })
}

/// Replace hidden samples by integer interpolation between the nearest
/// visible neighbours, holding the nearest one at either end. At least one
/// sample is visible; the values are never displayed.
fn fill_hidden(timeline: &mut [Rgb], hidden: &[bool]) {
    let mut previous: Option<usize> = None;
    let mut tick = 0;
    while tick < timeline.len() {
        if !hidden[tick] {
            previous = Some(tick);
            tick += 1;
            continue;
        }
        let run_end = (tick..timeline.len())
            .find(|&t| !hidden[t])
            .unwrap_or(timeline.len());
        for t in tick..run_end {
            timeline[t] = match (previous, (run_end < timeline.len()).then_some(run_end)) {
                (Some(a), Some(b)) => std::array::from_fn(|c| {
                    let (low, high) = (i64::from(timeline[a][c]), i64::from(timeline[b][c]));
                    let offset = (high - low) * (t - a) as i64 / (b - a) as i64;
                    (low + offset) as u8
                }),
                (Some(a), None) => timeline[a],
                (None, Some(b)) => timeline[b],
                (None, None) => timeline[t],
            };
        }
        tick = run_end;
    }
}

/// Bound the optional encode/parse/decode work for admission. The cached
/// field may carry several gates per pixel, so per-frame decoding charges the
/// lookup and knot evaluation of the largest schedule, plus the overlay.
pub(crate) fn verification_work(
    independent: &Scene,
    candidate: &Scene,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<usize, Error> {
    let baseline = container_work_bound(independent, limits, work)?;
    let cached = container_work_bound(candidate, limits, work)?;
    let pixels = video.frames[0].len();
    work.charge(candidate.field.pixels.len())?;
    let (longest, knots) = candidate
        .field
        .pixels
        .iter()
        .fold((1usize, 0usize), |(n, k), s| {
            let knots = s
                .iter()
                .map(|gate| match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => knots.len(),
                    _ => 0,
                })
                .max()
                .unwrap_or(0);
            (n.max(s.len()), k.max(knots))
        });
    let lookup = usize::BITS as usize - longest.leading_zeros() as usize;
    let overlay = candidate
        .motion
        .iter()
        .try_fold(0usize, |n, cache| n.checked_add(cache.pixels.len()))
        .ok_or(Error::Limit("motion verification work"))?;
    // The generous per-pixel envelope includes lookup, integer evaluation,
    // occupancy and comparison.
    let frame_work = pixels
        .checked_mul(16 + lookup + knots)
        .and_then(|cost| cost.checked_add(overlay))
        .and_then(|cost| cost.checked_add(64))
        .ok_or(Error::Limit("motion verification work"))?;
    baseline
        .checked_add(
            cached
                .checked_mul(4)
                .ok_or(Error::Limit("motion verification work"))?,
        )
        .and_then(|cost| {
            frame_work
                .checked_mul(video.frames.len())
                .and_then(|decode| cost.checked_add(decode))
        })
        .ok_or(Error::Limit("motion verification work"))
}

fn pack(rgb: Rgb) -> u32 {
    (u32::from(rgb[0]) << 16) | (u32::from(rgb[1]) << 8) | u32::from(rgb[2])
}

fn unpack(value: u32) -> Rgb {
    [(value >> 16) as u8, (value >> 8) as u8, value as u8]
}

/// Bounding box of pixels whose observed background differs at this tick.
fn difference_bounds(
    frame: &[Rgb],
    background: &[Rgb],
    known: &[bool],
    width: u32,
) -> Option<(u32, u32, u32, u32)> {
    let mut left = width;
    let mut top = u32::MAX;
    let mut right = 0;
    let mut bottom = 0;
    for (index, ((sample, base), observed)) in frame.iter().zip(background).zip(known).enumerate() {
        if *observed && sample != base {
            let x = (index % width as usize) as u32;
            let y = (index / width as usize) as u32;
            left = left.min(x);
            right = right.max(x);
            top = top.min(y);
            bottom = bottom.max(y);
        }
    }
    (top != u32::MAX).then(|| (left, top, right - left + 1, bottom - top + 1))
}
