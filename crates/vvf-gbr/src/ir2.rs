//! Experimental IR2 for GBR-003 Phase C.
//!
//! This is not an approved IR and not an admission path. [`crate::protocol::parse_candidate`]
//! rejects these documents. [`crate::verification`] is unchanged and still runs
//! the V2 canonical decode. A lone [`Op::PeriodicField`] meets a size target on
//! the periodic fixture and does not discriminate the language; discovery also
//! emits the two-operation tile.
//!
//! Execution is deterministic, integer-exact, and statically bounded. There is
//! no native code, network, filesystem, or nested programme. The store cap is
//! `2 * pixels * frames`, independent of the JSON length. A programme may name
//! up to [`MAX_FRAMES`] frames. The machine retains one frame. [`execute_progressive`]
//! hands that frame to the caller before a later temporal copy is applied, so
//! a persistent background can be admitted without keeping the whole span.
//! A temporal ramp repaints that same buffer for each frame index and emits
//! the frame before the next index overwrites it. A motion-linked copy keeps
//! a scratch of frame 0 for the duration of that op, emits frame 0, then
//! writes each later frame from the scratch. The exposed edge uses the fill.
//! The steady store remains one frame.

use crate::experimental::{self, MAX_OUTPUT_BYTES, MAX_PIXELS};
use crate::periodic;
use crate::protocol::{Candidate, Instruction, Representation};
use serde::{Deserialize, Serialize};
use vvf_core::{Error, Rgb};

pub const MAX_OPS: usize = 4096;
pub const MAX_PATCH: usize = 4096;
/// Longest persistent span in the §13 candidate list. Experimental only.
pub const MAX_FRAMES: u32 = 64;
/// Discovery window for a motion-linked copy, in pixels, on each axis.
/// Execution accepts any `i32` step. A step outside this window is not
/// inferred from two frames.
pub const MAX_MOTION: i32 = 8;
/// Unstructured R1 JSON is materialised only at or below this pixel count.
pub const MAX_UNSTRUCTURED: usize = 4096;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Programme {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub ops: Vec<Op>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatchPixel {
    pub index: usize,
    pub rgb: Rgb,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Op {
    AffineField {
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
    },
    Ramp2d {
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
    },
    PeriodicField {
        period_w: u32,
        period_h: u32,
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
    },
    Repeat {
        start: usize,
        count: usize,
        times: u32,
    },
    Repeat2d {
        period_w: u32,
        period_h: u32,
    },
    CopyRect {
        src_x: u32,
        src_y: u32,
        width: u32,
        height: u32,
        dst_x: u32,
        dst_y: u32,
    },
    CopyStrided {
        src: usize,
        count: usize,
        origin: usize,
        stride: usize,
    },
    Patch {
        pixels: Vec<PatchPixel>,
    },
    TemporalCopy {
        source_frame: u32,
    },
    /// Affine field plus a per-frame step. Repaints the one retained frame.
    TemporalRamp {
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
        step_frame: [i64; 3],
    },
    /// Translation of frame 0. Later frames sample a scratch of that frame.
    TemporalShift {
        dx: i32,
        dy: i32,
        fill: Rgb,
    },
    Subprogram {
        tile_height: u32,
        count: u32,
        body: Vec<Op>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Discovery {
    pub programmes: Vec<Programme>,
    pub r1_instructions: Option<usize>,
    pub r1_bytes: Option<usize>,
    pub unstructured_pixels: Option<usize>,
    /// `r1_bytes` came from [`periodic::candidate`].
    pub periodic_r1: bool,
    pub temporal: bool,
    pub source_frames: u32,
    /// How many frames the R1 document itself covers. R1 has no temporal copy.
    pub r1_covers_frames: u32,
}

pub fn programme_bytes(programme: &Programme) -> Result<usize, Error> {
    Ok(serde_json::to_vec(programme)
        .map_err(|_| Error::Invalid("GBR IR2 json"))?
        .len())
}

pub fn op_label(programme: &Programme) -> String {
    programme
        .ops
        .iter()
        .map(op_name)
        .collect::<Vec<_>>()
        .join("+")
}

/// A lone periodic opcode does not discriminate an IR. A tile, an affine
/// field, or any other shape does.
pub fn discriminates(programme: &Programme) -> bool {
    let periodic = programme
        .ops
        .iter()
        .any(|op| matches!(op, Op::PeriodicField { .. }));
    let tiled = programme
        .ops
        .iter()
        .any(|op| matches!(op, Op::Ramp2d { .. } | Op::Repeat2d { .. }));
    !periodic || tiled
}

pub fn periodic_opcode(width: u32, height: u32) -> Programme {
    Programme {
        width,
        height,
        frames: 1,
        ops: vec![Op::PeriodicField {
            period_w: periodic::PERIOD as u32,
            period_h: periodic::PERIOD as u32,
            origin: [0, 0, 255],
            step_x: [1, 0, -1],
            step_y: [0, 1, 0],
        }],
    }
}

/// Ramp of the `min(256, side)` tile, then [`Op::Repeat2d`] when the frame
/// extends past that tile. The repeat uses modulo, so the height need not be
/// a multiple of the period.
pub fn periodic_tile(width: u32, height: u32) -> Programme {
    let tile_w = (periodic::PERIOD as u32).min(width);
    let tile_h = (periodic::PERIOD as u32).min(height);
    let mut ops = vec![Op::Ramp2d {
        x: 0,
        y: 0,
        width: tile_w,
        height: tile_h,
        origin: [0, 0, 255],
        step_x: [1, 0, -1],
        step_y: [0, 1, 0],
    }];
    if tile_w < width || tile_h < height {
        ops.push(Op::Repeat2d {
            period_w: tile_w,
            period_h: tile_h,
        });
    }
    Programme {
        width,
        height,
        frames: 1,
        ops,
    }
}

pub fn execute(programme: &Programme) -> Result<Vec<Rgb>, Error> {
    let mut out = Vec::new();
    execute_progressive(programme, |_, frame| {
        out.extend_from_slice(frame);
        Ok(())
    })?;
    Ok(out)
}

/// Runs `programme` and calls `emit` once per frame, in order.
///
/// The slice is the one retained frame. It is valid only for that call.
/// A temporal copy of a persistent background presents the same pixels again
/// under the next frame index. A motion-linked copy presents a frame sampled
/// from a scratch of frame 0. The caller copies anything it needs to keep.
pub fn execute_progressive<F>(programme: &Programme, mut emit: F) -> Result<(), Error>
where
    F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
{
    let n = experimental::admit(programme.width, programme.height)?;
    if programme.frames == 0 || programme.frames > MAX_FRAMES {
        return Err(Error::Invalid("GBR IR2 frames"));
    }
    let frames = programme.frames as usize;
    let total = n
        .checked_mul(frames)
        .ok_or(Error::Limit("GBR IR2 pixels"))?;
    if total > MAX_PIXELS {
        return Err(Error::Limit("GBR IR2 pixels"));
    }
    let bytes = total
        .checked_mul(std::mem::size_of::<Rgb>())
        .ok_or(Error::Limit("GBR IR2 bytes"))?;
    if bytes > MAX_OUTPUT_BYTES {
        return Err(Error::Limit("GBR IR2 bytes"));
    }
    account(&programme.ops, 0, programme.height as usize, &mut 0, &mut 0)?;
    let mut machine = Machine {
        width: programme.width as usize,
        height: programme.height as usize,
        frames,
        n,
        pixels: vec![[0; 3]; n],
        written: vec![0; n],
        filled: vec![0; frames],
        emitted0: false,
        ready: Vec::new(),
        stores: 0,
        store_cap: total.saturating_mul(2),
        tile_rows: None,
        in_subprogram: false,
    };
    machine.drive(&programme.ops, &mut emit)
}

pub fn discover_frame(pixels: &[Rgb], width: u32, height: u32) -> Result<Discovery, Error> {
    let n = experimental::admit(width, height)?;
    if pixels.len() != n {
        return Err(Error::Invalid("GBR IR2 shape"));
    }
    discover_one(pixels, width, height, n)
}

pub fn discover_frames(frames: &[Vec<Rgb>], width: u32, height: u32) -> Result<Discovery, Error> {
    if frames.is_empty() || frames.len() > 2 {
        return Err(Error::Invalid("GBR IR2 frames"));
    }
    let n = experimental::admit(width, height)?;
    if frames.iter().any(|frame| frame.len() != n) {
        return Err(Error::Invalid("GBR IR2 shape"));
    }
    let mut discovery = discover_one(&frames[0], width, height, n)?;
    discovery.source_frames = frames.len() as u32;
    if frames.len() == 2 && frames[0] == frames[1] {
        for programme in &mut discovery.programmes {
            programme.frames = 2;
            programme.ops.push(Op::TemporalCopy { source_frame: 0 });
        }
        verify_programmes(&discovery.programmes, &frames[0], Some(&frames[1]))?;
        discovery.programmes.sort_by(|left, right| {
            programme_bytes(left)
                .unwrap_or(usize::MAX)
                .cmp(&programme_bytes(right).unwrap_or(usize::MAX))
                .then_with(|| op_label(left).cmp(&op_label(right)))
        });
        discovery.temporal = true;
        discovery.r1_covers_frames = 1;
        return Ok(discovery);
    }
    if frames.len() == 2 {
        let width_px = width as usize;
        let height_px = height as usize;
        if let Some((origin, step_x, step_y)) = affine_fit(&frames[0], width_px, height_px) {
            if let Some(step_frame) = uniform_step(&frames[0], &frames[1]) {
                let programme = Programme {
                    width,
                    height,
                    frames: 2,
                    ops: vec![Op::TemporalRamp {
                        origin,
                        step_x,
                        step_y,
                        step_frame,
                    }],
                };
                verify_programmes(
                    std::slice::from_ref(&programme),
                    &frames[0],
                    Some(&frames[1]),
                )?;
                discovery.programmes = vec![programme];
                discovery.temporal = true;
                discovery.unstructured_pixels = None;
                discovery.r1_covers_frames = 1;
                return Ok(discovery);
            }
        }
        // A unique translation inside ±MAX_MOTION, with one fill color on the
        // exposed edge, extends each frame-0 programme. Zero or several
        // matches leave the pair unstructured. An empty catalogue cannot name
        // the source, so it stays unstructured too.
        if !discovery.programmes.is_empty() {
            if let Some((dx, dy, fill)) = unique_shift(&frames[0], &frames[1], width_px, height_px)
            {
                for programme in &mut discovery.programmes {
                    programme.frames = 2;
                    programme.ops.push(Op::TemporalShift { dx, dy, fill });
                }
                discovery.programmes.sort_by(|left, right| {
                    programme_bytes(left)
                        .unwrap_or(usize::MAX)
                        .cmp(&programme_bytes(right).unwrap_or(usize::MAX))
                        .then_with(|| op_label(left).cmp(&op_label(right)))
                });
                verify_programmes(&discovery.programmes, &frames[0], Some(&frames[1]))?;
                discovery.temporal = true;
                discovery.unstructured_pixels = None;
                discovery.r1_covers_frames = 1;
                return Ok(discovery);
            }
        }
        discovery.programmes.clear();
        discovery.temporal = false;
        discovery.r1_instructions = None;
        discovery.r1_bytes = None;
        discovery.periodic_r1 = false;
        discovery.unstructured_pixels = Some(n.saturating_mul(2));
        discovery.r1_covers_frames = 0;
    }
    Ok(discovery)
}

fn discover_one(pixels: &[Rgb], width: u32, height: u32, n: usize) -> Result<Discovery, Error> {
    let w = width as usize;
    let h = height as usize;
    let periodic_hit = periodic::mismatch(pixels, w).is_none();
    let affine = affine_fit(pixels, w, h);
    let mut programmes = Vec::new();
    if periodic_hit {
        programmes.push(periodic_opcode(width, height));
        let tile = periodic_tile(width, height);
        if tile.ops.iter().any(|op| matches!(op, Op::Repeat2d { .. })) {
            programmes.push(tile);
        }
    }
    if let Some((origin, step_x, step_y)) = affine {
        programmes.push(affine_programme(width, height, origin, step_x, step_y));
    }
    let split = if affine.is_none() {
        split_programme(pixels, width, height)
    } else {
        None
    };
    if let Some(programme) = &split {
        programmes.push(programme.clone());
    }
    let sparse = if affine.is_none() {
        sparse_programme(pixels, width, height)
    } else {
        None
    };
    if let Some(programme) = &sparse {
        programmes.push(programme.clone());
    }
    let repeated = if affine.is_none() && h > 1 {
        repeated_programme(pixels, width, height)
    } else {
        None
    };
    if let Some(programme) = &repeated {
        programmes.push(programme.clone());
    }
    verify_programmes(&programmes, pixels, None)?;
    programmes.sort_by(|left, right| {
        programme_bytes(left)
            .unwrap_or(usize::MAX)
            .cmp(&programme_bytes(right).unwrap_or(usize::MAX))
            .then_with(|| op_label(left).cmp(&op_label(right)))
    });

    let (r1_instructions, r1_bytes, periodic_r1, unstructured_pixels) = if periodic_hit {
        let (instructions, bytes) = periodic_r1(width, height)?;
        (Some(instructions), Some(bytes), true, None)
    } else if programmes.is_empty() {
        if n <= MAX_UNSTRUCTURED {
            let instructions = unstructured_spans(pixels);
            let (count, bytes) = r1_document(
                format!("noise-{width}x{height}"),
                width,
                height,
                instructions,
            )?;
            (Some(count), Some(bytes), false, None)
        } else {
            (None, None, false, Some(n))
        }
    } else {
        let mut choices = Vec::new();
        if let Some((_origin, step_x, step_y)) = affine {
            let id = if step_x == [0; 3] && step_y == [0; 3] {
                format!("constant-{width}x{height}")
            } else {
                format!("affine-{width}x{height}")
            };
            choices.push(r1_document(
                id,
                width,
                height,
                affine_r1(pixels, w, step_x, step_y)?,
            )?);
        }
        if split.is_some() {
            choices.push(r1_document(
                format!("split-{width}x{height}"),
                width,
                height,
                split_r1(pixels, w, h)?,
            )?);
        }
        if repeated.is_some() {
            choices.push(r1_document(
                format!("repeated-{width}x{height}"),
                width,
                height,
                repeated_r1(pixels, w, h)?,
            )?);
        }
        if sparse.is_some() {
            choices.push(r1_document(
                format!("sparse-{width}x{height}"),
                width,
                height,
                sparse_r1(pixels, w, h, affine_steps_or_zero(pixels, w, h))?,
            )?);
        }
        choices.sort_by_key(|(instructions, bytes)| (*instructions, *bytes));
        let (instructions, bytes) = choices
            .into_iter()
            .next()
            .ok_or(Error::Invalid("GBR IR2 discovery"))?;
        (Some(instructions), Some(bytes), false, None)
    };

    Ok(Discovery {
        programmes,
        r1_instructions,
        r1_bytes,
        unstructured_pixels,
        periodic_r1,
        temporal: false,
        source_frames: 1,
        r1_covers_frames: 1,
    })
}

fn verify_programmes(
    programmes: &[Programme],
    frame: &[Rgb],
    second: Option<&[Rgb]>,
) -> Result<(), Error> {
    for programme in programmes {
        let got = execute(programme)?;
        let n = frame.len();
        if got.len() != n * programme.frames as usize || got[..n] != *frame {
            return Err(Error::Invalid("GBR IR2 discovery"));
        }
        if let Some(second) = second {
            if programme.frames != 2 || got[n..] != *second {
                return Err(Error::Invalid("GBR IR2 discovery"));
            }
        }
    }
    Ok(())
}

fn account(
    ops: &[Op],
    depth: usize,
    height: usize,
    op_count: &mut usize,
    patches: &mut usize,
) -> Result<(), Error> {
    for op in ops {
        *op_count += 1;
        if *op_count > MAX_OPS {
            return Err(Error::Limit("GBR IR2 ops"));
        }
        match op {
            Op::Subprogram {
                tile_height,
                count,
                body,
            } => {
                if depth >= 1 || body.is_empty() || *tile_height == 0 || *count == 0 {
                    return Err(Error::Invalid("GBR IR2 subprogram"));
                }
                let tile = *tile_height as usize;
                let copies = *count as usize;
                let rows = tile
                    .checked_mul(copies)
                    .ok_or(Error::Invalid("GBR IR2 subprogram"))?;
                if rows > height {
                    return Err(Error::Invalid("GBR IR2 subprogram"));
                }
                for child in body {
                    if !body_allowed(child) {
                        return Err(Error::Invalid("GBR IR2 subprogram"));
                    }
                }
                account(body, depth + 1, height, op_count, patches)?;
            }
            Op::Patch { pixels } => {
                if pixels.is_empty() {
                    return Err(Error::Invalid("GBR IR2 patch"));
                }
                *patches += pixels.len();
                if *patches > MAX_PATCH {
                    return Err(Error::Limit("GBR IR2 patch"));
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn body_allowed(op: &Op) -> bool {
    matches!(
        op,
        Op::Ramp2d { .. }
            | Op::Repeat { .. }
            | Op::Patch { .. }
            | Op::CopyRect { .. }
            | Op::CopyStrided { .. }
    )
}

struct Machine {
    width: usize,
    height: usize,
    frames: usize,
    n: usize,
    pixels: Vec<Rgb>,
    written: Vec<u8>,
    /// One flag per offered frame. The pixel buffer is valid only for the current callback.
    filled: Vec<u8>,
    emitted0: bool,
    ready: Vec<usize>,
    stores: usize,
    store_cap: usize,
    tile_rows: Option<usize>,
    in_subprogram: bool,
}

impl Machine {
    fn drive<F>(&mut self, ops: &[Op], emit: &mut F) -> Result<(), Error>
    where
        F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
    {
        for op in ops {
            if let Op::TemporalRamp {
                origin,
                step_x,
                step_y,
                step_frame,
            } = op
            {
                self.temporal_ramp(*origin, *step_x, *step_y, *step_frame, emit)?;
            } else if let Op::TemporalShift { dx, dy, fill } = op {
                self.temporal_shift(*dx, *dy, *fill, emit)?;
            } else {
                self.exec_op(op)?;
                self.drain(emit)?;
            }
        }
        self.finish(emit)
    }

    fn drain<F>(&mut self, emit: &mut F) -> Result<(), Error>
    where
        F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
    {
        for frame in std::mem::take(&mut self.ready) {
            emit(frame as u32, &self.pixels)?;
        }
        Ok(())
    }

    fn finish<F>(&mut self, emit: &mut F) -> Result<(), Error>
    where
        F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
    {
        let frame0 = self.written.iter().all(|flag| *flag == 1);
        if !self.emitted0 && frame0 && self.frames == 1 {
            self.filled[0] = 1;
            self.emitted0 = true;
            emit(0, &self.pixels)?;
        }
        if !frame0 || self.filled.iter().any(|flag| *flag == 0) {
            return Err(Error::Invalid("GBR IR2 coverage"));
        }
        Ok(())
    }

    fn exec_ops(&mut self, ops: &[Op]) -> Result<(), Error> {
        for op in ops {
            self.exec_op(op)?;
        }
        Ok(())
    }

    fn exec_op(&mut self, op: &Op) -> Result<(), Error> {
        match op {
            Op::AffineField {
                origin,
                step_x,
                step_y,
            } => self.formula_frame(*origin, *step_x, *step_y, None, None),
            Op::PeriodicField {
                period_w,
                period_h,
                origin,
                step_x,
                step_y,
            } => {
                if *period_w == 0 || *period_h == 0 {
                    return Err(Error::Invalid("GBR IR2 range"));
                }
                self.formula_frame(
                    *origin,
                    *step_x,
                    *step_y,
                    Some(*period_w as usize),
                    Some(*period_h as usize),
                )
            }
            Op::Ramp2d {
                x,
                y,
                width,
                height,
                origin,
                step_x,
                step_y,
            } => self.ramp2d(
                *x as usize,
                *y as usize,
                *width as usize,
                *height as usize,
                *origin,
                *step_x,
                *step_y,
            ),
            Op::Repeat {
                start,
                count,
                times,
            } => self.repeat(*start, *count, *times),
            Op::Repeat2d { period_w, period_h } => {
                self.repeat2d(*period_w as usize, *period_h as usize)
            }
            Op::CopyRect {
                src_x,
                src_y,
                width,
                height,
                dst_x,
                dst_y,
            } => self.copy_rect(
                *src_x as usize,
                *src_y as usize,
                *width as usize,
                *height as usize,
                *dst_x as usize,
                *dst_y as usize,
            ),
            Op::CopyStrided {
                src,
                count,
                origin,
                stride,
            } => self.copy_strided(*src, *count, *origin, *stride),
            Op::Patch { pixels } => self.patch(pixels),
            Op::TemporalCopy { source_frame } => self.temporal_copy(*source_frame as usize),
            Op::TemporalRamp { .. } | Op::TemporalShift { .. } => {
                Err(Error::Invalid("GBR IR2 temporal"))
            }
            Op::Subprogram {
                tile_height,
                count,
                body,
            } => self.subprogram(*tile_height as usize, *count as usize, body),
        }
    }

    fn formula_frame(
        &mut self,
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
        period_w: Option<usize>,
        period_h: Option<usize>,
    ) -> Result<(), Error> {
        if self.tile_rows.is_some() {
            return Err(Error::Invalid("GBR IR2 subprogram"));
        }
        if self.written[..self.n].iter().any(|flag| *flag != 0) {
            return Err(Error::Invalid("GBR IR2 written"));
        }
        for y in 0..self.height {
            for x in 0..self.width {
                let px = match period_w {
                    Some(period) => x % period,
                    None => x,
                };
                let py = match period_h {
                    Some(period) => y % period,
                    None => y,
                };
                let rgb = sample(origin, step_x, px, step_y, py)?;
                self.pixels[y * self.width + x] = rgb;
            }
        }
        self.written[..self.n].fill(1);
        self.bump(self.n)
    }

    fn ramp2d(
        &mut self,
        x0: usize,
        y0: usize,
        width: usize,
        height: usize,
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
    ) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        let x1 = x0
            .checked_add(width)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        let y1 = y0
            .checked_add(height)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        if x1 > self.width || y1 > self.height {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if let Some(limit) = self.tile_rows {
            if y1 > limit {
                return Err(Error::Invalid("GBR IR2 subprogram"));
            }
        }
        for y in y0..y1 {
            for x in x0..x1 {
                let rgb = sample(origin, step_x, x - x0, step_y, y - y0)?;
                let index = y * self.width + x;
                if self.written[index] != 0 {
                    return Err(Error::Invalid("GBR IR2 written"));
                }
                self.pixels[index] = rgb;
                self.written[index] = 1;
            }
        }
        self.bump(width * height)
    }

    fn repeat(&mut self, start: usize, count: usize, times: u32) -> Result<(), Error> {
        if count == 0 || times == 0 {
            return Err(Error::Invalid("GBR IR2 repeat"));
        }
        let times = times as usize;
        let total = count
            .checked_mul(
                times
                    .checked_add(1)
                    .ok_or(Error::Invalid("GBR IR2 repeat"))?,
            )
            .ok_or(Error::Invalid("GBR IR2 repeat"))?;
        let end = start
            .checked_add(total)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        if end > self.n || !self.in_tile(start, end) {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if self.written[start..start + count].contains(&0) {
            return Err(Error::Invalid("GBR IR2 repeat"));
        }
        for step in 1..=times {
            let dst = start + step * count;
            self.copy_span(start, count, dst, count)?;
        }
        Ok(())
    }

    fn repeat2d(&mut self, period_w: usize, period_h: usize) -> Result<(), Error> {
        if self.tile_rows.is_some() || self.in_subprogram {
            return Err(Error::Invalid("GBR IR2 subprogram"));
        }
        if period_w == 0 || period_h == 0 || period_w > self.width || period_h > self.height {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if !self.rect_written(0, 0, period_w, period_h) {
            return Err(Error::Invalid("GBR IR2 repeat2d"));
        }
        for y in 0..period_h {
            self.fill_row(y, period_w)?;
        }
        for y in period_h..self.height {
            let source = (y % period_h) * self.width;
            self.copy_span(source, self.width, y * self.width, self.width)?;
        }
        Ok(())
    }

    fn fill_row(&mut self, y: usize, period_w: usize) -> Result<(), Error> {
        let row = y * self.width;
        let mut filled = period_w;
        let mut region = period_w;
        while filled < self.width {
            let room = self.width - filled;
            let count = region.min(room);
            self.copy_span(row, count, row + filled, count)?;
            filled += count;
            if count < region {
                break;
            }
            region = region
                .checked_mul(2)
                .ok_or(Error::Invalid("GBR IR2 range"))?;
        }
        Ok(())
    }

    fn copy_rect(
        &mut self,
        src_x: usize,
        src_y: usize,
        width: usize,
        height: usize,
        dst_x: usize,
        dst_y: usize,
    ) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if src_x.saturating_add(width) > self.width
            || src_y.saturating_add(height) > self.height
            || dst_x.saturating_add(width) > self.width
            || dst_y.saturating_add(height) > self.height
        {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if rects_overlap(src_x, src_y, width, height, dst_x, dst_y, width, height) {
            return Err(Error::Invalid("GBR IR2 overlap"));
        }
        if let Some(limit) = self.tile_rows {
            if src_y + height > limit || dst_y + height > limit {
                return Err(Error::Invalid("GBR IR2 subprogram"));
            }
        }
        for row in 0..height {
            let src = (src_y + row) * self.width + src_x;
            let dst = (dst_y + row) * self.width + dst_x;
            self.copy_span(src, width, dst, width)?;
        }
        Ok(())
    }

    fn copy_strided(
        &mut self,
        src: usize,
        count: usize,
        origin: usize,
        stride: usize,
    ) -> Result<(), Error> {
        if count == 0 || stride == 0 {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        let src_end = src
            .checked_add(count)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        if src_end > self.n || !self.in_tile(src, src_end) {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if self.written[src..src_end].contains(&0) {
            return Err(Error::Invalid("GBR IR2 copy"));
        }
        for k in 0..count {
            let dst = origin
                .checked_add(
                    stride
                        .checked_mul(k)
                        .ok_or(Error::Invalid("GBR IR2 range"))?,
                )
                .ok_or(Error::Invalid("GBR IR2 range"))?;
            if dst >= self.n || (dst >= src && dst < src_end) {
                return Err(Error::Invalid(if dst >= self.n {
                    "GBR IR2 range"
                } else {
                    "GBR IR2 overlap"
                }));
            }
            if self.tile_rows.is_some() && !self.in_tile(dst, dst + 1) {
                return Err(Error::Invalid("GBR IR2 subprogram"));
            }
            if self.written[dst] != 0 {
                return Err(Error::Invalid("GBR IR2 written"));
            }
        }
        for k in 0..count {
            let dst = origin + stride * k;
            self.pixels[dst] = self.pixels[src + k];
            self.written[dst] = 1;
        }
        self.bump(count)
    }

    fn patch(&mut self, pixels: &[PatchPixel]) -> Result<(), Error> {
        if pixels.is_empty() {
            return Err(Error::Invalid("GBR IR2 patch"));
        }
        for pixel in pixels {
            if pixel.index >= self.n {
                return Err(Error::Invalid("GBR IR2 range"));
            }
            if let Some(limit) = self.tile_rows {
                if pixel.index / self.width >= limit {
                    return Err(Error::Invalid("GBR IR2 subprogram"));
                }
            }
            self.pixels[pixel.index] = pixel.rgb;
            self.written[pixel.index] = 1;
        }
        self.bump(pixels.len())
    }

    fn temporal_ramp<F>(
        &mut self,
        origin: [i64; 3],
        step_x: [i64; 3],
        step_y: [i64; 3],
        step_frame: [i64; 3],
        emit: &mut F,
    ) -> Result<(), Error>
    where
        F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
    {
        if self.tile_rows.is_some() || self.written[..self.n].iter().any(|flag| *flag != 0) {
            return Err(Error::Invalid("GBR IR2 temporal"));
        }
        for frame in 0..self.frames {
            for y in 0..self.height {
                for x in 0..self.width {
                    let rgb = sample_frame(origin, step_x, x, step_y, y, step_frame, frame)?;
                    self.pixels[y * self.width + x] = rgb;
                }
            }
            self.written[..self.n].fill(1);
            self.bump(self.n)?;
            self.filled[frame] = 1;
            if frame == 0 {
                self.emitted0 = true;
            }
            emit(frame as u32, &self.pixels)?;
        }
        Ok(())
    }

    fn temporal_shift<F>(&mut self, dx: i32, dy: i32, fill: Rgb, emit: &mut F) -> Result<(), Error>
    where
        F: FnMut(u32, &[Rgb]) -> Result<(), Error>,
    {
        if self.tile_rows.is_some()
            || self.emitted0
            || self.filled.iter().any(|flag| *flag != 0)
            || self.written[..self.n].iter().any(|flag| *flag == 0)
        {
            return Err(Error::Invalid("GBR IR2 temporal"));
        }
        let scratch = self.pixels.clone();
        self.filled[0] = 1;
        self.emitted0 = true;
        emit(0, &self.pixels)?;
        for frame in 1..self.frames {
            for y in 0..self.height {
                for x in 0..self.width {
                    self.pixels[y * self.width + x] =
                        sample_shift(&scratch, self.width, self.height, x, y, dx, dy, frame, fill)?;
                }
            }
            self.written[..self.n].fill(1);
            self.bump(self.n)?;
            self.filled[frame] = 1;
            emit(frame as u32, &self.pixels)?;
        }
        Ok(())
    }

    fn temporal_copy(&mut self, source_frame: usize) -> Result<(), Error> {
        if self.tile_rows.is_some() || source_frame >= self.frames {
            return Err(Error::Invalid("GBR IR2 temporal"));
        }
        if self.written.contains(&0) {
            return Err(Error::Invalid("GBR IR2 temporal"));
        }
        if source_frame > 0 && self.filled[source_frame] == 0 {
            return Err(Error::Invalid("GBR IR2 temporal"));
        }
        if !self.emitted0 {
            self.filled[0] = 1;
            self.emitted0 = true;
            self.ready.push(0);
        }
        let Some(dest) = self.filled.iter().position(|flag| *flag == 0) else {
            return Err(Error::Invalid("GBR IR2 temporal"));
        };
        self.filled[dest] = 1;
        self.ready.push(dest);
        self.bump(self.n)
    }

    fn subprogram(&mut self, tile_height: usize, count: usize, body: &[Op]) -> Result<(), Error> {
        if self.in_subprogram || tile_height == 0 || count == 0 {
            return Err(Error::Invalid("GBR IR2 subprogram"));
        }
        let rows = tile_height
            .checked_mul(count)
            .ok_or(Error::Invalid("GBR IR2 subprogram"))?;
        if rows > self.height {
            return Err(Error::Invalid("GBR IR2 subprogram"));
        }
        self.in_subprogram = true;
        self.tile_rows = Some(tile_height);
        let body_result = self.exec_ops(body);
        self.tile_rows = None;
        self.in_subprogram = false;
        body_result?;
        if !self.rect_written(0, 0, self.width, tile_height) {
            return Err(Error::Invalid("GBR IR2 subprogram"));
        }
        for y in tile_height..self.height {
            let start = y * self.width;
            if self.written[start..start + self.width].contains(&1) {
                return Err(Error::Invalid("GBR IR2 subprogram"));
            }
        }
        for copy in 1..count {
            for row in 0..tile_height {
                let src = row * self.width;
                let dst = (copy * tile_height + row) * self.width;
                self.copy_span(src, self.width, dst, self.width)?;
            }
        }
        Ok(())
    }

    fn copy_span(
        &mut self,
        src: usize,
        count: usize,
        dst: usize,
        dst_count: usize,
    ) -> Result<(), Error> {
        if count != dst_count || count == 0 {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        let src_end = src
            .checked_add(count)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        let dst_end = dst
            .checked_add(count)
            .ok_or(Error::Invalid("GBR IR2 range"))?;
        if src_end > self.n || dst_end > self.n {
            return Err(Error::Invalid("GBR IR2 range"));
        }
        if spans_overlap(src, count, dst, count) {
            return Err(Error::Invalid("GBR IR2 overlap"));
        }
        if self.written[src..src_end].contains(&0) {
            return Err(Error::Invalid("GBR IR2 copy"));
        }
        if self.written[dst..dst_end].contains(&1) {
            return Err(Error::Invalid("GBR IR2 written"));
        }
        self.pixels.copy_within(src..src_end, dst);
        self.written[dst..dst_end].fill(1);
        self.bump(count)
    }

    fn rect_written(&self, x: usize, y: usize, width: usize, height: usize) -> bool {
        (0..height).all(|row| {
            let start = (y + row) * self.width + x;
            self.written[start..start + width]
                .iter()
                .all(|flag| *flag == 1)
        })
    }

    fn in_tile(&self, start: usize, end: usize) -> bool {
        if end == 0 || start >= end {
            return false;
        }
        let Some(limit) = self.tile_rows else {
            return true;
        };
        let y0 = start / self.width;
        let y1 = (end - 1) / self.width;
        y0 < limit && y1 < limit
    }

    fn bump(&mut self, count: usize) -> Result<(), Error> {
        self.stores = self
            .stores
            .checked_add(count)
            .ok_or(Error::Limit("GBR IR2 stores"))?;
        if self.stores > self.store_cap {
            return Err(Error::Limit("GBR IR2 stores"));
        }
        Ok(())
    }
}

fn unique_shift(
    first: &[Rgb],
    second: &[Rgb],
    width: usize,
    height: usize,
) -> Option<(i32, i32, Rgb)> {
    if first.len() != second.len() || width == 0 || height == 0 {
        return None;
    }
    let mut found = None;
    for dy in -MAX_MOTION..=MAX_MOTION {
        for dx in -MAX_MOTION..=MAX_MOTION {
            if dx == 0 && dy == 0 {
                continue;
            }
            if let Some(fill) = explains_shift(first, second, width, height, dx, dy) {
                if found.is_some() {
                    return None;
                }
                found = Some((dx, dy, fill));
            }
        }
    }
    found
}

fn explains_shift(
    first: &[Rgb],
    second: &[Rgb],
    width: usize,
    height: usize,
    dx: i32,
    dy: i32,
) -> Option<Rgb> {
    let mut fill = None;
    for y in 0..height {
        for x in 0..width {
            let src_x = i32::try_from(x).ok()?.checked_sub(dx)?;
            let src_y = i32::try_from(y).ok()?.checked_sub(dy)?;
            if src_x >= 0 && src_y >= 0 && (src_x as usize) < width && (src_y as usize) < height {
                let src = first[src_y as usize * width + src_x as usize];
                if second[y * width + x] != src {
                    return None;
                }
            } else {
                let exposed = second[y * width + x];
                match fill {
                    None => fill = Some(exposed),
                    Some(color) if color != exposed => return None,
                    _ => {}
                }
            }
        }
    }
    fill
}

fn sample_shift(
    scratch: &[Rgb],
    width: usize,
    height: usize,
    x: usize,
    y: usize,
    dx: i32,
    dy: i32,
    frame: usize,
    fill: Rgb,
) -> Result<Rgb, Error> {
    let k = i32::try_from(frame).map_err(|_| Error::Invalid("GBR IR2 range"))?;
    let shift_x = dx.checked_mul(k).ok_or(Error::Invalid("GBR IR2 range"))?;
    let shift_y = dy.checked_mul(k).ok_or(Error::Invalid("GBR IR2 range"))?;
    let src_x = i32::try_from(x)
        .map_err(|_| Error::Invalid("GBR IR2 range"))?
        .checked_sub(shift_x)
        .ok_or(Error::Invalid("GBR IR2 range"))?;
    let src_y = i32::try_from(y)
        .map_err(|_| Error::Invalid("GBR IR2 range"))?
        .checked_sub(shift_y)
        .ok_or(Error::Invalid("GBR IR2 range"))?;
    if src_x >= 0 && src_y >= 0 {
        let sx = src_x as usize;
        let sy = src_y as usize;
        if sx < width && sy < height {
            return Ok(scratch[sy * width + sx]);
        }
    }
    Ok(fill)
}

fn uniform_step(first: &[Rgb], second: &[Rgb]) -> Option<[i64; 3]> {
    let (left, right) = (first.first()?, second.first()?);
    if first.len() != second.len() {
        return None;
    }
    let step = sub_rgb(*right, *left);
    if first
        .iter()
        .zip(second)
        .all(|(a, b)| sub_rgb(*b, *a) == step)
    {
        Some(step)
    } else {
        None
    }
}

fn sample_frame(
    origin: [i64; 3],
    step_x: [i64; 3],
    x: usize,
    step_y: [i64; 3],
    y: usize,
    step_frame: [i64; 3],
    frame: usize,
) -> Result<Rgb, Error> {
    let mut rgb = [0; 3];
    for channel in 0..3 {
        let along_x = step_x[channel]
            .checked_mul(x as i64)
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        let along_y = step_y[channel]
            .checked_mul(y as i64)
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        let along_frame = step_frame[channel]
            .checked_mul(frame as i64)
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        let value = origin[channel]
            .checked_add(along_x)
            .and_then(|sum| sum.checked_add(along_y))
            .and_then(|sum| sum.checked_add(along_frame))
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        rgb[channel] = u8::try_from(value).map_err(|_| Error::Invalid("GBR IR2 value"))?;
    }
    Ok(rgb)
}

fn sample(
    origin: [i64; 3],
    step_x: [i64; 3],
    x: usize,
    step_y: [i64; 3],
    y: usize,
) -> Result<Rgb, Error> {
    let mut rgb = [0; 3];
    for channel in 0..3 {
        let along_x = step_x[channel]
            .checked_mul(x as i64)
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        let along_y = step_y[channel]
            .checked_mul(y as i64)
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        let value = origin[channel]
            .checked_add(along_x)
            .and_then(|sum| sum.checked_add(along_y))
            .ok_or(Error::Invalid("GBR IR2 value"))?;
        rgb[channel] = u8::try_from(value).map_err(|_| Error::Invalid("GBR IR2 value"))?;
    }
    Ok(rgb)
}

fn spans_overlap(a: usize, a_len: usize, b: usize, b_len: usize) -> bool {
    a < b.saturating_add(b_len) && b < a.saturating_add(a_len)
}

fn rects_overlap(
    ax: usize,
    ay: usize,
    aw: usize,
    ah: usize,
    bx: usize,
    by: usize,
    bw: usize,
    bh: usize,
) -> bool {
    ax < bx.saturating_add(bw)
        && bx < ax.saturating_add(aw)
        && ay < by.saturating_add(bh)
        && by < ay.saturating_add(ah)
}

fn op_name(op: &Op) -> &'static str {
    match op {
        Op::AffineField { .. } => "affine_field",
        Op::Ramp2d { .. } => "ramp_2d",
        Op::PeriodicField { .. } => "periodic_field",
        Op::Repeat { .. } => "repeat",
        Op::Repeat2d { .. } => "repeat_2d",
        Op::CopyRect { .. } => "copy_rect",
        Op::CopyStrided { .. } => "copy_strided",
        Op::Patch { .. } => "patch",
        Op::TemporalCopy { .. } => "temporal_copy",
        Op::TemporalRamp { .. } => "temporal_ramp",
        Op::TemporalShift { .. } => "temporal_shift",
        Op::Subprogram { .. } => "subprogram",
    }
}

fn as_i64(rgb: Rgb) -> [i64; 3] {
    [i64::from(rgb[0]), i64::from(rgb[1]), i64::from(rgb[2])]
}

fn sub_rgb(left: Rgb, right: Rgb) -> [i64; 3] {
    [
        i64::from(left[0]) - i64::from(right[0]),
        i64::from(left[1]) - i64::from(right[1]),
        i64::from(left[2]) - i64::from(right[2]),
    ]
}

fn predict(
    origin: [i64; 3],
    step_x: [i64; 3],
    x: usize,
    step_y: [i64; 3],
    y: usize,
) -> Option<Rgb> {
    sample(origin, step_x, x, step_y, y).ok()
}

fn affine_fit(
    pixels: &[Rgb],
    width: usize,
    height: usize,
) -> Option<([i64; 3], [i64; 3], [i64; 3])> {
    let (origin, step_x, step_y) = basis(pixels, width, height);
    for y in 0..height {
        for x in 0..width {
            if predict(origin, step_x, x, step_y, y)? != pixels[y * width + x] {
                return None;
            }
        }
    }
    Some((origin, step_x, step_y))
}

fn basis(pixels: &[Rgb], width: usize, height: usize) -> ([i64; 3], [i64; 3], [i64; 3]) {
    let origin = as_i64(pixels[0]);
    let step_x = if width >= 2 {
        sub_rgb(pixels[1], pixels[0])
    } else {
        [0; 3]
    };
    let step_y = if height >= 2 {
        sub_rgb(pixels[width], pixels[0])
    } else {
        [0; 3]
    };
    (origin, step_x, step_y)
}

fn affine_steps_or_zero(pixels: &[Rgb], width: usize, height: usize) -> [i64; 3] {
    basis(pixels, width, height).1
}

fn affine_programme(
    width: u32,
    height: u32,
    origin: [i64; 3],
    step_x: [i64; 3],
    step_y: [i64; 3],
) -> Programme {
    Programme {
        width,
        height,
        frames: 1,
        ops: vec![Op::AffineField {
            origin,
            step_x,
            step_y,
        }],
    }
}

fn split_programme(pixels: &[Rgb], width: u32, height: u32) -> Option<Programme> {
    let w = width as usize;
    let h = height as usize;
    if w < 2 || w % 2 != 0 {
        return None;
    }
    let mid = w / 2;
    let left = pixels[0];
    let right = pixels[mid];
    if left == right {
        return None;
    }
    for y in 0..h {
        for x in 0..w {
            let expect = if x < mid { left } else { right };
            if pixels[y * w + x] != expect {
                return None;
            }
        }
    }
    Some(Programme {
        width,
        height,
        frames: 1,
        ops: vec![
            constant_rect(0, 0, mid as u32, height, left),
            constant_rect(mid as u32, 0, (w - mid) as u32, height, right),
        ],
    })
}

fn constant_rect(x: u32, y: u32, width: u32, height: u32, rgb: Rgb) -> Op {
    Op::Ramp2d {
        x,
        y,
        width,
        height,
        origin: as_i64(rgb),
        step_x: [0; 3],
        step_y: [0; 3],
    }
}

fn sparse_programme(pixels: &[Rgb], width: u32, height: u32) -> Option<Programme> {
    let w = width as usize;
    let h = height as usize;
    let (origin, step_x, step_y) = basis(pixels, w, h);
    let mut corrections = Vec::new();
    for y in 0..h {
        for x in 0..w {
            let pred = predict(origin, step_x, x, step_y, y)?;
            if pred != pixels[y * w + x] {
                corrections.push(PatchPixel {
                    index: y * w + x,
                    rgb: pixels[y * w + x],
                });
                if corrections.len() > 16 {
                    return None;
                }
            }
        }
    }
    if corrections.is_empty() {
        return None;
    }
    Some(Programme {
        width,
        height,
        frames: 1,
        ops: vec![
            Op::AffineField {
                origin,
                step_x,
                step_y,
            },
            Op::Patch {
                pixels: corrections,
            },
        ],
    })
}

fn repeated_programme(pixels: &[Rgb], width: u32, height: u32) -> Option<Programme> {
    let w = width as usize;
    let h = height as usize;
    if h < 2 {
        return None;
    }
    let row = &pixels[..w];
    if !(1..h).all(|y| &pixels[y * w..(y + 1) * w] == row) {
        return None;
    }
    let period = row_period(row);
    if period > MAX_PATCH {
        return None;
    }
    let mut ops = vec![Op::Patch {
        pixels: (0..period)
            .map(|index| PatchPixel {
                index,
                rgb: row[index],
            })
            .collect(),
    }];
    if period < w {
        let times = u32::try_from(w / period - 1).ok()?;
        if times == 0 {
            return None;
        }
        ops.push(Op::Repeat {
            start: 0,
            count: period,
            times,
        });
    }
    ops.push(Op::Repeat2d {
        period_w: width,
        period_h: 1,
    });
    Some(Programme {
        width,
        height,
        frames: 1,
        ops,
    })
}

fn row_period(row: &[Rgb]) -> usize {
    let width = row.len();
    for period in 1..=width {
        if width % period != 0 {
            continue;
        }
        if (0..width).all(|index| row[index] == row[index % period]) {
            return period;
        }
    }
    width
}

fn periodic_r1(width: u32, height: u32) -> Result<(usize, usize), Error> {
    let candidate = periodic::candidate(width, height);
    let instructions = match &candidate.result {
        Representation::R1 { instructions } => instructions.len(),
        _ => return Err(Error::Invalid("GBR IR2 discovery")),
    };
    let bytes = serde_json::to_vec(&candidate)
        .map_err(|_| Error::Invalid("GBR IR2 json"))?
        .len();
    Ok((instructions, bytes))
}

fn r1_document(
    task_id: String,
    width: u32,
    height: u32,
    instructions: Vec<Instruction>,
) -> Result<(usize, usize), Error> {
    let count = instructions.len();
    let candidate = Candidate {
        task_id,
        width,
        height,
        frames: 1,
        result: Representation::R1 { instructions },
    };
    let bytes = serde_json::to_vec(&candidate)
        .map_err(|_| Error::Invalid("GBR IR2 json"))?
        .len();
    Ok((count, bytes))
}

fn to_i16(step: [i64; 3]) -> Result<[i16; 3], Error> {
    let mut out = [0; 3];
    for channel in 0..3 {
        out[channel] = i16::try_from(step[channel]).map_err(|_| Error::Invalid("GBR IR2 value"))?;
    }
    Ok(out)
}

fn affine_r1(
    pixels: &[Rgb],
    width: usize,
    step_x: [i64; 3],
    step_y: [i64; 3],
) -> Result<Vec<Instruction>, Error> {
    let height = pixels.len() / width;
    if step_x == [0; 3] && step_y == [0; 3] {
        return Ok(vec![Instruction::Span {
            count: pixels.len(),
            rgb: pixels[0],
        }]);
    }
    let step = to_i16(step_x)?;
    if step_y == [0; 3] {
        let mut instructions = vec![row_instruction(&pixels[..width], step)?];
        for _ in 1..height {
            instructions.push(Instruction::Copy {
                start: 0,
                count: width,
            });
        }
        return Ok(instructions);
    }
    let mut instructions = Vec::with_capacity(height);
    for y in 0..height {
        instructions.push(row_instruction(&pixels[y * width..(y + 1) * width], step)?);
    }
    Ok(instructions)
}

fn row_instruction(row: &[Rgb], step: [i16; 3]) -> Result<Instruction, Error> {
    if step == [0; 3] {
        Ok(Instruction::Span {
            count: row.len(),
            rgb: row[0],
        })
    } else {
        Ok(Instruction::Ramp {
            count: row.len(),
            first: row[0],
            step,
        })
    }
}

fn split_r1(pixels: &[Rgb], width: usize, height: usize) -> Result<Vec<Instruction>, Error> {
    let mid = width / 2;
    let mut instructions = vec![
        Instruction::Span {
            count: mid,
            rgb: pixels[0],
        },
        Instruction::Span {
            count: width - mid,
            rgb: pixels[mid],
        },
    ];
    for _ in 1..height {
        instructions.push(Instruction::Copy {
            start: 0,
            count: width,
        });
    }
    Ok(instructions)
}

fn repeated_r1(pixels: &[Rgb], width: usize, height: usize) -> Result<Vec<Instruction>, Error> {
    let mut instructions = Vec::new();
    let mut x = 0;
    while x < width {
        let mut end = x + 1;
        while end < width && pixels[end] == pixels[x] {
            end += 1;
        }
        instructions.push(Instruction::Span {
            count: end - x,
            rgb: pixels[x],
        });
        x = end;
    }
    for _ in 1..height {
        instructions.push(Instruction::Copy {
            start: 0,
            count: width,
        });
    }
    Ok(instructions)
}

fn sparse_r1(
    pixels: &[Rgb],
    width: usize,
    height: usize,
    step_x: [i64; 3],
) -> Result<Vec<Instruction>, Error> {
    let step = to_i16(step_x)?;
    let mut instructions = Vec::new();
    for y in 0..height {
        let row = &pixels[y * width..(y + 1) * width];
        let mut x = 0;
        while x < width {
            let ramp_end = ramp_end(row, x, step_x);
            if ramp_end > x + 1 {
                instructions.push(Instruction::Ramp {
                    count: ramp_end - x,
                    first: row[x],
                    step,
                });
                x = ramp_end;
                continue;
            }
            let mut end = x + 1;
            while end < width && row[end] == row[x] {
                end += 1;
            }
            instructions.push(Instruction::Span {
                count: end - x,
                rgb: row[x],
            });
            x = end;
        }
    }
    Ok(instructions)
}

fn ramp_end(row: &[Rgb], start: usize, step: [i64; 3]) -> usize {
    if step == [0; 3] || start + 1 >= row.len() {
        return start;
    }
    let mut end = start + 1;
    while end < row.len() {
        let Ok(pred) = sample(as_i64(row[start]), step, end - start, [0; 3], 0) else {
            break;
        };
        if pred != row[end] {
            break;
        }
        end += 1;
    }
    end
}

fn unstructured_spans(pixels: &[Rgb]) -> Vec<Instruction> {
    pixels
        .iter()
        .map(|rgb| Instruction::Span {
            count: 1,
            rgb: *rgb,
        })
        .collect()
}
