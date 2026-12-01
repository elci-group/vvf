// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Restricted row-scoped and rectangular, clip-persistent storage candidates.
//! Rows feed the SS-1 (v3) table; rectangular SS-R regions feed version 14.
use super::{add, mul, reserve, Budget, Reader};
use crate::scene::Work;
use vvf_core::{
    ChromaticLine, ChromaticRegion, Error, Gate, GateKind, Limits, Rgb, Scene, MAX_REGIONS,
};

const REGION_DESCRIPTOR_BYTES: usize = 26;
const REGION_RECORD_BYTES: usize = 26;
/// SS-R line basis tag; SS-2 would introduce tag 2 in a future version.
const REGION_LINE_TAG: u8 = 1;

fn pixel_colours(schedule: &[Gate]) -> impl Iterator<Item = Rgb> + Clone + '_ {
    schedule.iter().flat_map(|gate| {
        let (end, knots, raw): (Option<Rgb>, &[(u32, Rgb)], &[Rgb]) = match &gate.kind {
            GateKind::Constant => (None, &[], &[]),
            GateKind::Linear { end } => (Some(*end), &[], &[]),
            GateKind::PiecewiseLinear { knots } => (None, knots, &[]),
            GateKind::Raw { samples } => (None, &[], samples),
        };
        std::iter::once(gate.reference)
            .chain(end)
            .chain(knots.iter().map(|&(_, rgb)| rgb))
            .chain(raw.iter().copied())
    })
}

fn colours(row: &[Vec<Gate>]) -> impl Iterator<Item = Rgb> + Clone + '_ {
    row.iter().flat_map(|schedule| pixel_colours(schedule))
}

fn rows_colours<'a>(
    pixels: &'a [Vec<Gate>],
    width: usize,
    first: usize,
    last: usize,
) -> impl Iterator<Item = Rgb> + Clone + 'a {
    pixels[first * width..last * width]
        .iter()
        .flat_map(|row| pixel_colours(row))
}

fn columns_colours<'a>(
    pixels: &'a [Vec<Gate>],
    width: usize,
    first: usize,
    last: usize,
) -> impl Iterator<Item = Rgb> + Clone + 'a {
    (first..=last).flat_map(move |x| {
        pixels
            .iter()
            .skip(x)
            .step_by(width)
            .flat_map(|schedule| pixel_colours(schedule))
    })
}

/// Count the candidate's colours with one charge each, then fit only when the
/// 26-byte region descriptor can pay for itself.
fn eligible_fit<'a>(
    colours: impl Iterator<Item = Rgb> + Clone + 'a,
    work: &mut Work,
) -> Result<Option<(ChromaticLine, usize)>, Error> {
    let mut count = 0;
    for _ in colours.clone() {
        work.charge(1)?;
        count = add(count, 1)?;
    }
    work.charge(mul(count, 4)?)?;
    if mul(count, 2)? > REGION_DESCRIPTOR_BYTES {
        Ok(ChromaticLine::fit(colours).map(|line| (line, count)))
    } else {
        Ok(None)
    }
}

pub(super) fn plan(
    scene: &Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<Vec<Option<ChromaticLine>>, Error> {
    let rows = scene.field.height as usize;
    if mul(rows, std::mem::size_of::<Option<ChromaticLine>>())? > limits.max_output_bytes {
        return Err(Error::Limit("chromatic planning allocation"));
    }
    work.charge(rows)?;
    let mut models = reserve(rows)?;
    for row in scene.field.pixels.chunks(scene.field.width as usize) {
        let mut count = 0;
        for _ in colours(row) {
            work.charge(1)?;
            count = add(count, 1)?;
        }
        work.charge(mul(count, 4)?)?;
        let model = if mul(count, 2)? > 9 {
            ChromaticLine::fit(colours(row))
        } else {
            None
        };
        models.push(model);
    }
    Ok(models)
}

/// One rectangular candidate before whole-file admission.
#[derive(Clone, Copy)]
struct RegionCandidate {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    line: ChromaticLine,
    savings: usize,
}

impl RegionCandidate {
    fn savings(count: usize) -> Result<usize, Error> {
        mul(count, 2)?
            .checked_sub(REGION_DESCRIPTOR_BYTES)
            .ok_or(Error::Limit("regional savings"))
    }

    fn overlaps(&self, other: &RegionCandidate) -> bool {
        let (ax, ay, aw, ah) = (
            u64::from(self.x),
            u64::from(self.y),
            u64::from(self.width),
            u64::from(self.height),
        );
        let (bx, by, bw, bh) = (
            u64::from(other.x),
            u64::from(other.y),
            u64::from(other.width),
            u64::from(other.height),
        );
        ax < bx + bw && bx < ax + aw && ay < by + bh && by < ay + ah
    }

    fn region(&self) -> Result<ChromaticRegion, Error> {
        ChromaticRegion::new(
            self.x,
            self.y,
            self.width,
            self.height,
            self.line.baseline(),
            self.line.direction(),
        )
    }
}

/// An open run of consecutive same-basis seeds, carrying the canonical union
/// line and the run's total colour count.
struct RunState {
    first: usize,
    last: usize,
    line: ChromaticLine,
    colours: usize,
}

/// Search rectangular SS-R candidates: row and column seeds, then runs of
/// consecutive same-basis seeds merged while the union still fits one exact
/// canonical line, then a deterministic greedy overlap resolution. Returns
/// regions in wire order (sorted by origin), at most [`MAX_REGIONS`] of them.
pub(super) fn plan_regions(
    scene: &Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<Vec<ChromaticRegion>, Error> {
    let width = scene.field.width as usize;
    let height = scene.field.height as usize;
    let pixels = &scene.field.pixels;
    let seeds = add(height, width)?;
    if mul(seeds, std::mem::size_of::<(Option<ChromaticLine>, usize)>())? > limits.max_output_bytes
    {
        return Err(Error::Limit("regional planning allocation"));
    }
    work.charge(seeds)?;
    let mut rows: Vec<Option<(ChromaticLine, usize)>> = reserve(height)?;
    for row in pixels.chunks(width) {
        rows.push(eligible_fit(colours(row), work)?);
    }
    let mut columns: Vec<Option<(ChromaticLine, usize)>> = reserve(width)?;
    for x in 0..width {
        columns.push(eligible_fit(columns_colours(pixels, width, x, x), work)?);
    }
    let mut candidates: Vec<RegionCandidate> = reserve(seeds)?;
    for (y, seed) in rows.iter().enumerate() {
        if let Some((line, count)) = seed {
            candidates.push(RegionCandidate {
                x: 0,
                y: y as u32,
                width: width as u32,
                height: 1,
                line: *line,
                savings: RegionCandidate::savings(*count)?,
            });
        }
    }
    for (x, seed) in columns.iter().enumerate() {
        if let Some((line, count)) = seed {
            candidates.push(RegionCandidate {
                x: x as u32,
                y: 0,
                width: 1,
                height: height as u32,
                line: *line,
                savings: RegionCandidate::savings(*count)?,
            });
        }
    }
    // Row runs, scanned top to bottom: a run extends only while the union of
    // its rows still fits one exact canonical line.
    let mut run: Option<RunState> = None;
    for (y, seed) in rows.iter().enumerate() {
        let Some((line, count)) = *seed else {
            if let Some(state) = run.take() {
                candidates.push(row_run(state, width as u32)?);
            }
            continue;
        };
        work.charge(count)?;
        run = match run {
            None => Some(RunState {
                first: y,
                last: y + 1,
                line,
                colours: count,
            }),
            Some(state) => {
                match ChromaticLine::fit(rows_colours(pixels, width, state.first, y + 1)) {
                    Some(union) => {
                        work.charge(state.colours)?;
                        Some(RunState {
                            last: y + 1,
                            line: union,
                            colours: add(state.colours, count)?,
                            first: state.first,
                        })
                    }
                    None => {
                        candidates.push(row_run(state, width as u32)?);
                        Some(RunState {
                            first: y,
                            last: y + 1,
                            line,
                            colours: count,
                        })
                    }
                }
            }
        };
    }
    if let Some(state) = run.take() {
        candidates.push(row_run(state, width as u32)?);
    }
    // Column runs, scanned left to right.
    let mut run: Option<RunState> = None;
    for (x, seed) in columns.iter().enumerate() {
        let Some((line, count)) = *seed else {
            if let Some(state) = run.take() {
                candidates.push(column_run(state, height as u32)?);
            }
            continue;
        };
        work.charge(count)?;
        run = match run {
            None => Some(RunState {
                first: x,
                last: x + 1,
                line,
                colours: count,
            }),
            Some(state) => {
                match ChromaticLine::fit(columns_colours(pixels, width, state.first, x)) {
                    Some(union) => {
                        work.charge(state.colours)?;
                        Some(RunState {
                            last: x + 1,
                            line: union,
                            colours: add(state.colours, count)?,
                            first: state.first,
                        })
                    }
                    None => {
                        candidates.push(column_run(state, height as u32)?);
                        Some(RunState {
                            first: x,
                            last: x + 1,
                            line,
                            colours: count,
                        })
                    }
                }
            }
        };
    }
    if let Some(state) = run.take() {
        candidates.push(column_run(state, height as u32)?);
    }
    // Deterministic greedy overlap resolution, no backtracking.
    work.charge(candidates.len())?;
    candidates.sort_unstable_by(|a, b| {
        b.savings
            .cmp(&a.savings)
            .then_with(|| a.y.cmp(&b.y))
            .then_with(|| a.x.cmp(&b.x))
            .then_with(|| a.width.cmp(&b.width))
            .then_with(|| a.height.cmp(&b.height))
            .then_with(|| a.line.baseline().cmp(&b.line.baseline()))
            .then_with(|| a.line.direction().cmp(&b.line.direction()))
    });
    let mut accepted: Vec<RegionCandidate> = reserve(candidates.len().min(MAX_REGIONS))?;
    for candidate in &candidates {
        work.charge(accepted.len().max(1))?;
        if accepted.iter().all(|other| !candidate.overlaps(other)) {
            accepted.push(*candidate);
            if accepted.len() == MAX_REGIONS {
                break;
            }
        }
    }
    accepted.sort_unstable_by(|a, b| {
        a.y.cmp(&b.y)
            .then_with(|| a.x.cmp(&b.x))
            .then_with(|| a.width.cmp(&b.width))
            .then_with(|| a.height.cmp(&b.height))
    });
    let mut regions = reserve(accepted.len())?;
    for candidate in &accepted {
        regions.push(candidate.region()?);
    }
    Ok(regions)
}

fn row_run(state: RunState, width: u32) -> Result<RegionCandidate, Error> {
    Ok(RegionCandidate {
        x: 0,
        y: state.first as u32,
        width,
        height: (state.last - state.first) as u32,
        line: state.line,
        savings: RegionCandidate::savings(state.colours)?,
    })
}

fn column_run(state: RunState, height: u32) -> Result<RegionCandidate, Error> {
    Ok(RegionCandidate {
        x: state.first as u32,
        y: 0,
        width: (state.last - state.first) as u32,
        height,
        line: state.line,
        savings: RegionCandidate::savings(state.colours)?,
    })
}

pub(super) fn write_rgb(
    output: &mut Vec<u8>,
    rgb: Rgb,
    model: Option<ChromaticLine>,
) -> Result<(), Error> {
    if let Some(model) = model {
        output.push(model.scalar(rgb)?);
    } else {
        output.extend_from_slice(&rgb);
    }
    Ok(())
}

pub(super) fn read_rgb(
    reader: &mut Reader<'_>,
    model: Option<ChromaticLine>,
) -> Result<Rgb, Error> {
    match model {
        Some(model) => model.reconstruct(reader.u8()?),
        None => reader.rgb(),
    }
}

pub(super) fn write_models(output: &mut Vec<u8>, models: &[Option<ChromaticLine>]) {
    for model in models {
        output.push(u8::from(model.is_some()));
        if let Some(model) = model {
            output.extend_from_slice(&model.baseline());
            for d in model.direction() {
                output.extend_from_slice(&d.to_le_bytes());
            }
        }
    }
}

pub(super) fn read_model(reader: &mut Reader<'_>) -> Result<Option<ChromaticLine>, Error> {
    match reader.u8()? {
        0 => Ok(None),
        1 => {
            let baseline = reader.rgb()?;
            let mut direction = [0; 3];
            for d in &mut direction {
                let b = reader.take(2)?;
                *d = i16::from_le_bytes([b[0], b[1]]);
            }
            Ok(Some(ChromaticLine::new(baseline, direction)?))
        }
        _ => Err(Error::Unsupported("chromatic row mode")),
    }
}

/// The version-14 region table: one `u32` count, then one 26-byte record per
/// region. Records are sorted by origin and pairwise disjoint; unknown basis
/// tags are unsupported, never clamped.
pub(super) fn write_regions(
    output: &mut Vec<u8>,
    regions: &[ChromaticRegion],
) -> Result<(), Error> {
    if regions.is_empty() || regions.len() > MAX_REGIONS {
        return Err(Error::Limit("region table"));
    }
    let count = u32::try_from(regions.len()).map_err(|_| Error::Limit("wire count"))?;
    output.extend_from_slice(&count.to_le_bytes());
    for region in regions {
        let (x, y) = region.origin();
        let (width, height) = region.extent();
        for value in [x, y, width, height] {
            output.extend_from_slice(&value.to_le_bytes());
        }
        output.push(REGION_LINE_TAG);
        output.extend_from_slice(&region.line().baseline());
        for d in region.line().direction() {
            output.extend_from_slice(&d.to_le_bytes());
        }
    }
    Ok(())
}

pub(super) fn read_regions(
    reader: &mut Reader<'_>,
    budget: &mut Budget<'_>,
    width: u32,
    height: u32,
) -> Result<Vec<ChromaticRegion>, Error> {
    let raw = reader.u32()? as usize;
    if raw == 0 {
        return Err(Error::Invalid("empty region table"));
    }
    if raw > MAX_REGIONS {
        return Err(Error::Limit("region count"));
    }
    if mul(raw, REGION_RECORD_BYTES)? > reader.remaining() {
        return Err(Error::Invalid("region table exceeds input"));
    }
    budget.work(raw)?;
    let mut regions = budget.allocate(raw)?;
    let mut previous: Option<(u32, u32, u32, u32)> = None;
    for _ in 0..raw {
        let x = reader.u32()?;
        let y = reader.u32()?;
        let rect_width = reader.u32()?;
        let rect_height = reader.u32()?;
        if reader.u8()? != REGION_LINE_TAG {
            return Err(Error::Unsupported("region basis"));
        }
        let baseline = reader.rgb()?;
        let mut direction = [0; 3];
        for component in &mut direction {
            let bytes = reader.take(2)?;
            *component = i16::from_le_bytes([bytes[0], bytes[1]]);
        }
        if rect_width > width
            || x > width - rect_width
            || rect_height > height
            || y > height - rect_height
        {
            return Err(Error::Invalid("region outside frame"));
        }
        let region = ChromaticRegion::new(x, y, rect_width, rect_height, baseline, direction)?;
        let key = (y, x, rect_width, rect_height);
        if previous.is_some_and(|previous| key <= previous) {
            return Err(Error::Invalid("unsorted region table"));
        }
        if regions.iter().any(|other: &ChromaticRegion| {
            let (ox, oy) = other.origin();
            let (ow, oh) = other.extent();
            x < ox + ow && ox < x + rect_width && y < oy + oh && oy < y + rect_height
        }) {
            return Err(Error::Invalid("overlapping regions"));
        }
        previous = Some(key);
        regions.push(region);
    }
    Ok(regions)
}
