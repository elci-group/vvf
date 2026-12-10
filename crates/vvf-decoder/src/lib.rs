// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Portable deterministic random-access reconstruction without compiler machinery.
#![forbid(unsafe_code)]

#[cfg(feature = "acceleration")]
pub mod accelerated;
mod blocks;
pub mod cidm;
pub mod hdls;
pub mod hdls_paged;
pub mod hdls_scoped;
#[cfg(feature = "mesut")]
mod mesut_backend;
pub mod property_video;
pub mod ssp;
pub mod temporal;
pub mod tiled;
pub mod weft;
pub mod zonal_cache;
pub mod zoned;

use std::mem::size_of;
use vvf_core::{
    Error, GainGroup, Gate, GateKind, GateSampler, Limits, Modulation, Programme, RegionalGain,
    Rgb, Scene, Video, GAIN_DENOMINATOR, NO_MODULATION,
};

/// Row-major output rectangle in source pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A programme is validated once and remains immutable throughout decoding.
#[derive(Clone)]
pub struct Decoder {
    scene: std::sync::Arc<Scene>,
    limits: Limits,
    gate_cursor: bool,
    /// When set, full-width field-only requests use [`blocks::BlockPlan`].
    block_headers: bool,
    blocks: std::sync::Arc<blocks::BlockPlan>,
    #[cfg(not(feature = "mesut"))]
    weft_experiment: Option<std::sync::Arc<weft::lower::Lowered>>,
    #[cfg(feature = "mesut")]
    cancellation: Option<vvf_execution::CancellationToken>,
}

fn checked_add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("decode size overflow"))
}

fn checked_mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("decode size overflow"))
}

fn reserve<T>(items: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(items)
        .map_err(|_| Error::Limit("decode allocation"))?;
    Ok(result)
}

impl Decoder {
    pub fn new(programme: Programme, limits: Limits) -> Result<Self, Error> {
        programme.validate(&limits)?;
        Self::assemble(
            Scene {
                field: programme,
                modulation: None,
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            },
            limits,
        )
    }

    pub fn new_scene(scene: Scene, limits: Limits) -> Result<Self, Error> {
        scene.validate(&limits)?;
        Self::assemble(scene, limits)
    }

    fn assemble(scene: Scene, limits: Limits) -> Result<Self, Error> {
        let blocks = std::sync::Arc::new(blocks::BlockPlan::build(&scene)?);
        Ok(Self {
            scene: std::sync::Arc::new(scene),
            limits,
            gate_cursor: true,
            block_headers: true,
            blocks,
            #[cfg(not(feature = "mesut"))]
            weft_experiment: None,
            #[cfg(feature = "mesut")]
            cancellation: None,
        })
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn programme(&self) -> &Programme {
        &self.scene.field
    }

    /// Ablation switch for the sequential gate cursor (VVF-SSA-001 Phase 1).
    /// Output, accepted requests and work charges are identical either way;
    /// only evaluation speed differs.
    #[doc(hidden)]
    pub fn with_gate_cursor(mut self, enabled: bool) -> Self {
        self.gate_cursor = enabled;
        self
    }

    /// Ablation switch for row block headers. Output, accepted requests and
    /// work charges are identical either way; only evaluation speed differs.
    /// `VVF_NO_BLOCK_HEADERS` turns this off in the CLI.
    #[doc(hidden)]
    pub fn with_block_headers(mut self, enabled: bool) -> Self {
        self.block_headers = enabled;
        self
    }

    /// Opt into an experimental constant-field sequence kernel. Off performs
    /// no WEFT lowering. Mesut builds retain their normal scheduler.
    #[doc(hidden)]
    pub fn with_weft_mode(self, mode: weft::ReconstructionMode) -> Self {
        #[cfg(not(feature = "mesut"))]
        {
            let mut decoder = self;
            decoder.weft_experiment = None;
            if mode != weft::ReconstructionMode::Off && decoder.scene.is_field_only() {
                decoder.weft_experiment = weft::lower::lower_constant_field(
                    decoder.programme(),
                    mode,
                    decoder.limits.max_output_bytes,
                )
                .map(std::sync::Arc::new);
            }
            decoder
        }
        #[cfg(feature = "mesut")]
        {
            let _ = mode;
            self
        }
    }

    /// Select the admitted kernel for a sequence; Off means the reference
    /// decoder (including for ineligible or unsupported requests).
    #[doc(hidden)]
    pub fn weft_route(&self, start: u32, end: u32) -> weft::ReconstructionMode {
        #[cfg(not(feature = "mesut"))]
        if let Some(experiment) = &self.weft_experiment {
            let admitted = || {
                if start >= end || end > self.programme().frame_count {
                    return None;
                }
                let frames = (end - start) as usize;
                let samples = self.programme().pixels.len().checked_mul(frames)?;
                // Both scalar and block-header paths charge the direct gate
                // lookup plus constant evaluation per pixel. A refusal uses
                // the original decoder for identical limit/error semantics.
                let work = samples.checked_mul(lookup_cost(1) + 1)?;
                let retained = samples
                    .checked_mul(size_of::<Rgb>())?
                    .checked_add(frames.checked_mul(size_of::<Vec<Rgb>>())?)?
                    .checked_add(self.scratch_bytes().ok()?)?
                    .checked_add(experiment.bytes)?;
                (work <= self.limits.max_work && retained <= self.limits.max_output_bytes)
                    .then_some(experiment.kernel.mode())
            };
            if let Some(mode) = admitted() {
                return mode;
            }
        }
        #[cfg(feature = "mesut")]
        let _ = (start, end);
        weft::ReconstructionMode::Off
    }

    #[cfg(feature = "mesut")]
    pub fn with_cancellation(mut self, token: vvf_execution::CancellationToken) -> Self {
        self.cancellation = Some(token);
        self
    }

    /// Reconstruct one integer tick directly, without evaluating prior frames.
    pub fn decode_frame(&self, timestamp: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            timestamp,
            Rect {
                x: 0,
                y: 0,
                width: self.programme().width,
                height: self.programme().height,
            },
        )
    }

    pub fn decode_region(&self, timestamp: u32, rectangle: Rect) -> Result<Vec<Rgb>, Error> {
        let mut work = 0;
        self.region(timestamp, rectangle, &mut work)
    }

    /// Reconstruct the half-open tick interval [start, end).
    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        let _context = vvf_core::expenditure::current().map(|context| context.with_request(start, end).enter());
        vvf_core::expenditure::measure(vvf_core::expenditure::Operation::Decode, None, || {
        #[cfg(feature = "mesut")]
        return mesut_backend::sequence(self, start, end);
        #[cfg(not(feature = "mesut"))]
        self.decode_sequence_serial(start, end)
        })
    }

    #[cfg_attr(feature = "mesut", allow(dead_code))]
    fn decode_sequence_serial(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start >= end || end > self.programme().frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let frames_count = (end - start) as usize;
        let pixel_count = checked_mul(
            self.programme().width as usize,
            self.programme().height as usize,
        )?;
        let samples = checked_mul(pixel_count, frames_count)?;
        let frame_bytes = checked_mul(samples, size_of::<Rgb>())?;
        let outer_bytes = checked_mul(frames_count, size_of::<Vec<Rgb>>())?;
        let scratch_bytes = self.scratch_bytes()?;
        if checked_add(checked_add(frame_bytes, outer_bytes)?, scratch_bytes)?
            > self.limits.max_output_bytes
        {
            return Err(Error::Limit("sequence output bytes"));
        }
        if samples > self.limits.max_work {
            return Err(Error::Limit("sequence work"));
        }
        #[cfg(not(feature = "mesut"))]
        if let Some(experiment) = self
            .weft_experiment
            .as_ref()
            .filter(|_| self.weft_route(start, end) != weft::ReconstructionMode::Off)
        {
            let reconstruct = || -> Result<Vec<Vec<Rgb>>, Error> {
                let mut frames = reserve(frames_count)?;
                for _ in start..end {
                    let mut frame = reserve(pixel_count)?;
                    frame.resize(pixel_count, [0; 3]);
                    experiment
                        .kernel
                        .execute(&mut frame)
                        .map_err(|_| Error::Invalid("WEFT plan execution"))?;
                    frames.push(frame);
                }
                Ok(frames)
            };
            // All output is private. A failed experiment cannot publish a
            // partial sequence and never changes acceptance by the reference.
            if let Ok(frames) = reconstruct() {
                return Ok(Video {
                    width: self.programme().width,
                    height: self.programme().height,
                    timebase_num: self.programme().timebase_num,
                    timebase_den: self.programme().timebase_den,
                    frames,
                });
            }
        }
        let mut frames = reserve(frames_count)?;
        let mut work = 0;
        let rectangle = Rect {
            x: 0,
            y: 0,
            width: self.programme().width,
            height: self.programme().height,
        };
        let retained = checked_add(checked_add(frame_bytes, outer_bytes)?, scratch_bytes)?;
        let mut cursor = self.gate_cursor(rectangle, frames_count, retained)?;
        for timestamp in start..end {
            frames.push(self.region_with(timestamp, rectangle, &mut work, cursor.as_mut())?);
        }
        Ok(Video {
            width: self.programme().width,
            height: self.programme().height,
            timebase_num: self.programme().timebase_num,
            timebase_den: self.programme().timebase_den,
            frames,
        })
    }

    /// Bounded ordered reconstruction. Each frame is released when the sink
    /// returns; a slow sink prevents admission of the next wave. The scene's
    /// curves, references and resources are validated before any work is ready.
    #[cfg(feature = "mesut")]
    pub fn decode_sequence_to_sink(
        &self,
        start: u32,
        end: u32,
        mut sink: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        mesut_backend::stream(self, start, end, 0, |tick, frame| sink(tick, &frame))
    }

    /// Store frames using Mesut's blocking executor, without retaining the
    /// sequence or copying a full frame into a serialization buffer.
    #[cfg(feature = "mesut")]
    pub fn decode_sequence_to_writer<W: std::io::Write + Send + 'static>(
        &self,
        start: u32,
        end: u32,
        writer: W,
    ) -> Result<W, Error> {
        mesut_backend::write(self, start, end, writer)
    }

    fn region(&self, timestamp: u32, rectangle: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        self.region_with(timestamp, rectangle, work, None)
    }

    /// A gate cursor for `frames` sequential requests over `rectangle`, when
    /// enabled, worthwhile and affordable: its slots must fit in the output
    /// byte limit beside the `retained` bytes the request already accounts.
    /// Declining one never changes output, accepted requests or work.
    fn gate_cursor(
        &self,
        rectangle: Rect,
        frames: usize,
        retained: usize,
    ) -> Result<Option<GateCursor<'_>>, Error> {
        if !self.gate_cursor || frames < 2 {
            return Ok(None);
        }
        let slots = checked_mul(rectangle.width as usize, rectangle.height as usize)?;
        let bytes = checked_mul(slots, size_of::<CursorSlot<'_>>())?;
        if checked_add(retained, bytes)? > self.limits.max_output_bytes {
            return Ok(None);
        }
        GateCursor::new(rectangle, slots).map(Some)
    }

    fn region_with<'s>(
        &'s self,
        timestamp: u32,
        rectangle: Rect,
        work: &mut usize,
        cursor: Option<&mut GateCursor<'s>>,
    ) -> Result<Vec<Rgb>, Error> {
        if timestamp >= self.programme().frame_count {
            return Err(Error::Invalid("decode timestamp"));
        }
        if rectangle.width == 0 || rectangle.height == 0 {
            return Err(Error::Invalid("empty rectangle"));
        }
        let right = rectangle
            .x
            .checked_add(rectangle.width)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        let bottom = rectangle
            .y
            .checked_add(rectangle.height)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        if right > self.programme().width || bottom > self.programme().height {
            return Err(Error::Invalid("rectangle outside image"));
        }
        let count = checked_mul(rectangle.width as usize, rectangle.height as usize)?;
        if checked_mul(count, size_of::<Rgb>())? > self.limits.max_output_bytes {
            return Err(Error::Limit("frame output bytes"));
        }
        if checked_add(*work, count)? > self.limits.max_work {
            return Err(Error::Limit("decode work"));
        }
        let output_bytes = checked_mul(count, size_of::<Rgb>())?;
        if checked_add(output_bytes, self.scratch_bytes()?)? > self.limits.max_output_bytes {
            return Err(Error::Limit("frame output and scratch bytes"));
        }
        let gain = if let Some(curve) = &self.scene.gain {
            // The curve sampler scans its bounded payload to uphold its public
            // validation contract. Reserve that cost and one multiplication
            // per channel per output pixel before sampling or decoding pixels.
            let sample_work = checked_add(checked_mul(curve.knots.len(), 3)?, 1)?;
            let gain_work = checked_add(sample_work, checked_mul(count, 3)?)?;
            if checked_add(*work, gain_work)? > self.limits.max_work {
                return Err(Error::Limit("decode gain work"));
            }
            *work = checked_add(*work, gain_work)?;
            Some(curve.sample(timestamp)?)
        } else {
            None
        };
        let regional = match &self.scene.regional_gain {
            Some(regional) => {
                // Every group is sampled exactly once per requested timestamp;
                // validation bounds the group count, so the per-pixel first
                // containing-region scan is bounded and deterministic.
                let groups = regional.regions.len() + 1;
                let mut samples = reserve(groups)?;
                let mut sample_work = 0usize;
                let push_group = |samples: &mut Vec<([u16; 3], Option<[i16; 3]>)>,
                                  group: &GainGroup,
                                  sample_work: &mut usize|
                 -> Result<(), Error> {
                    let offset_cost = match &group.offset {
                        Some(curve) => checked_add(checked_mul(curve.knots.len(), 3)?, 1)?,
                        None => 0,
                    };
                    *sample_work = checked_add(
                        *sample_work,
                        checked_add(
                            checked_add(checked_mul(group.gain.knots.len(), 3)?, 1)?,
                            offset_cost,
                        )?,
                    )?;
                    let gain = group.gain.sample(timestamp)?;
                    let offset = match &group.offset {
                        Some(curve) => Some(curve.sample(timestamp)?),
                        None => None,
                    };
                    samples.push((gain, offset));
                    Ok(())
                };
                for entry in &regional.regions {
                    push_group(&mut samples, &entry.group, &mut sample_work)?;
                }
                push_group(&mut samples, &regional.default, &mut sample_work)?;
                let selection_work = checked_mul(count, groups)?;
                let regional_work = checked_add(sample_work, selection_work)?;
                if checked_add(*work, regional_work)? > self.limits.max_work {
                    return Err(Error::Limit("decode regional gain work"));
                }
                *work = checked_add(*work, regional_work)?;
                Some(RegionalSamples { regional, samples })
            }
            None => None,
        };
        let curve_count = self
            .scene
            .modulation
            .as_ref()
            .map_or(0, |modulation| modulation.curves.len());
        let mut modulation_offsets = reserve(curve_count)?;
        modulation_offsets.resize(curve_count, [0i32; 3]);
        if let Some(modulation) = &self.scene.modulation {
            sample_modulation(
                modulation,
                timestamp,
                &mut modulation_offsets,
                work,
                &self.limits,
            )?;
        }
        let mut output = reserve(count)?;
        // Full-width field-only rows with a shared schedule skip the per-pixel
        // search. The cursor is left untouched: a later crop still resolves
        // directly, and work below is charged as a direct lookup either way.
        if self.blocks_apply(rectangle) {
            self.fill_block_rows(timestamp, rectangle.y, bottom, &mut output, work)?;
        } else {
            // A cursor follows only the rectangle it was built for, and only from
            // the same or the previous tick; anything else resolves directly.
            let mut cursor = cursor.filter(|cursor| cursor.rectangle == rectangle);
            let follow = cursor
                .as_mut()
                .is_some_and(|cursor| cursor.begin(timestamp));
            let mut slot = 0usize;
            for y in rectangle.y..bottom {
                #[cfg(feature = "mesut")]
                if self
                    .cancellation
                    .as_ref()
                    .is_some_and(|token| token.is_cancelled())
                {
                    return Err(Error::Limit("Mesut compute task cancelled or failed"));
                }
                for x in rectangle.x..right {
                    let index = checked_add(
                        checked_mul(y as usize, self.programme().width as usize)?,
                        x as usize,
                    )?;
                    let gates = self
                        .programme()
                        .pixels
                        .get(index)
                        .ok_or(Error::Invalid("pixel index"))?;
                    let lookup = lookup_cost(gates.len());
                    *work = checked_add(*work, lookup)?;
                    if *work > self.limits.max_work {
                        return Err(Error::Limit("decode work"));
                    }
                    // Work is charged as a direct lookup whether or not a cursor
                    // resolves the gate, so limits accept the same requests.
                    let (gate, sampler) = match cursor.as_deref_mut() {
                        Some(cursor) => cursor.resolve(slot, gates, timestamp, follow)?,
                        None => {
                            let (_, gate) = active_gate(gates, timestamp)?;
                            (gate, None)
                        }
                    };
                    slot += 1;
                    let evaluation = evaluation_cost(&gate.kind)?;
                    *work = checked_add(*work, evaluation)?;
                    if *work > self.limits.max_work {
                        return Err(Error::Limit("decode work"));
                    }
                    let source = match sampler {
                        Some(sampler) => sampler.sample_offset(timestamp - gate.start)?,
                        None => gate.sample(timestamp)?,
                    };
                    // Regional selection precedes composition: the first region
                    // containing the pixel decides the group, else the default.
                    let group = regional.as_ref().map(|samples| samples.select(x, y));
                    let coefficients = group
                        .as_ref()
                        .map_or(gain, |(group_gain, _)| Some(*group_gain));
                    let mut composed = [0i32; 3];
                    for channel in 0..3 {
                        composed[channel] = if let Some(coefficients) = coefficients {
                            let product =
                                i32::from(source[channel]) * i32::from(coefficients[channel]);
                            (product + i32::from(GAIN_DENOMINATOR) / 2)
                                / i32::from(GAIN_DENOMINATOR)
                        } else {
                            i32::from(source[channel])
                        };
                    }
                    // The group offset lands between the multiplication and any
                    // modulation, sharing one final range check with it.
                    if let Some((_, offset)) = &group {
                        if let Some(offset) = offset {
                            for channel in 0..3 {
                                composed[channel] += i32::from(offset[channel]);
                            }
                        }
                    }
                    if let Some(modulation) = &self.scene.modulation {
                        let assignment = *modulation
                            .assignments
                            .get(index)
                            .ok_or(Error::Invalid("modulation assignment index"))?;
                        *work = checked_add(*work, 1)?;
                        if *work > self.limits.max_work {
                            return Err(Error::Limit("decode work"));
                        }
                        if assignment != NO_MODULATION {
                            let offset = modulation_offsets
                                .get(usize::from(assignment))
                                .ok_or(Error::Invalid("modulation assignment index"))?;
                            for channel in 0..3 {
                                composed[channel] += offset[channel];
                            }
                        }
                    }
                    if composed.iter().any(|value| !(0..=255).contains(value)) {
                        return Err(Error::Invalid("modulated RGB out of range"));
                    }
                    let pixel = [composed[0] as u8, composed[1] as u8, composed[2] as u8];
                    output.push(pixel);
                }
            }
            if let Some(cursor) = cursor {
                cursor.finish(timestamp);
            }
        }
        // Overlay caches in normative order: lower priority and then lower
        // cache ID are drawn first; later opaque samples replace them.
        let cache_count = self.scene.motion.len();
        let sort_levels = usize::BITS as usize - cache_count.max(1).leading_zeros() as usize;
        let cache_order_work = checked_mul(cache_count, sort_levels + 1)?;
        *work = checked_add(*work, cache_order_work)?;
        if *work > self.limits.max_work {
            return Err(Error::Limit("motion cache ordering work"));
        }
        let mut order: Vec<usize> = reserve(cache_count)?;
        order.extend(0..self.scene.motion.len());
        order.sort_unstable_by_key(|&i| {
            let c = &self.scene.motion[i];
            (c.priority, c.cache_id)
        });
        for cache_index in order {
            let cache = &self.scene.motion[cache_index];
            if timestamp < cache.start_tick || timestamp >= cache.end_tick {
                continue;
            }
            let (origin_x, origin_y) = cache.positions[(timestamp - cache.start_tick) as usize];
            let ox = i64::from(origin_x);
            let oy = i64::from(origin_y);
            let left = ox.max(i64::from(rectangle.x));
            let top = oy.max(i64::from(rectangle.y));
            let right_cache = ox + i64::from(cache.width);
            let bottom_cache = oy + i64::from(cache.height);
            let right = right_cache.min(i64::from(right));
            let bottom = bottom_cache.min(i64::from(bottom));
            if left >= right || top >= bottom {
                continue;
            }
            let overlay_work = usize::try_from((right - left) * (bottom - top))
                .map_err(|_| Error::Limit("motion work"))?;
            *work = checked_add(*work, overlay_work)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("motion work"));
            }
            for y in top..bottom {
                for x in left..right {
                    let sx =
                        usize::try_from(x - ox).map_err(|_| Error::Invalid("motion coordinate"))?;
                    let sy =
                        usize::try_from(y - oy).map_err(|_| Error::Invalid("motion coordinate"))?;
                    let si = checked_add(checked_mul(sy, cache.width as usize)?, sx)?;
                    if cache.mask[si] {
                        let oi = checked_add(
                            checked_mul(
                                (y - i64::from(rectangle.y)) as usize,
                                rectangle.width as usize,
                            )?,
                            (x - i64::from(rectangle.x)) as usize,
                        )?;
                        output[oi] = cache.pixels[si];
                    }
                }
            }
        }
        Ok(output)
    }

    /// Full-width rows of a field whose plan carries at least one header.
    fn blocks_apply(&self, rectangle: Rect) -> bool {
        self.block_headers
            && self.blocks.uniform
            && rectangle.x == 0
            && rectangle.width == self.programme().width
            && self.blocks.rows.len() == self.programme().height as usize
    }

    /// Fill `[y0, y1)` at `timestamp` from row headers. Charges the same
    /// lookup and evaluation work as a direct seek.
    fn fill_block_rows(
        &self,
        timestamp: u32,
        y0: u32,
        y1: u32,
        output: &mut Vec<Rgb>,
        work: &mut usize,
    ) -> Result<(), Error> {
        let width = self.programme().width as usize;
        for y in y0..y1 {
            #[cfg(feature = "mesut")]
            if self
                .cancellation
                .as_ref()
                .is_some_and(|token| token.is_cancelled())
            {
                return Err(Error::Limit("Mesut compute task cancelled or failed"));
            }
            let row = self
                .blocks
                .rows
                .get(y as usize)
                .ok_or(Error::Invalid("block row"))?;
            let base = checked_mul(y as usize, width)?;
            let mut x = 0usize;
            for piece in row {
                let count = piece_count(piece) as usize;
                let end = checked_add(x, count)?;
                if end > width {
                    return Err(Error::Invalid("block coverage"));
                }
                let pixels = self
                    .programme()
                    .pixels
                    .get(checked_add(base, x)?..checked_add(base, end)?)
                    .ok_or(Error::Invalid("pixel index"))?;
                match piece {
                    blocks::RowPiece::Scalar { .. } => {
                        self.fill_scalar(timestamp, pixels, output, work)?;
                    }
                    blocks::RowPiece::Header(header) => {
                        self.fill_header(timestamp, header, pixels, output, work)?;
                    }
                }
                x = end;
            }
            if x != width {
                return Err(Error::Invalid("block coverage"));
            }
        }
        Ok(())
    }

    fn fill_scalar(
        &self,
        timestamp: u32,
        pixels: &[Vec<Gate>],
        output: &mut Vec<Rgb>,
        work: &mut usize,
    ) -> Result<(), Error> {
        for gates in pixels {
            let lookup = lookup_cost(gates.len());
            *work = checked_add(*work, lookup)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("decode work"));
            }
            let (_, gate) = active_gate(gates, timestamp)?;
            let evaluation = evaluation_cost(&gate.kind)?;
            *work = checked_add(*work, evaluation)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("decode work"));
            }
            output.push(gate.sample(timestamp)?);
        }
        Ok(())
    }

    fn fill_header(
        &self,
        timestamp: u32,
        header: &blocks::BlockHeader,
        pixels: &[Vec<Gate>],
        output: &mut Vec<Rgb>,
        work: &mut usize,
    ) -> Result<(), Error> {
        let index = shared_index(&header.gates, timestamp)?;
        let shared = &header.gates[index];
        let lookup = lookup_cost(header.gates.len());
        let count = pixels.len();
        if count != header.count as usize {
            return Err(Error::Invalid("block coverage"));
        }
        let step = checked_add(lookup, 1)?;
        // A product that does not fit falls through to the per-pixel charge,
        // so a tight limit still fails on the same sample as a direct seek.
        let bulk = checked_mul(count, step).ok().filter(|&bulk| {
            checked_add(*work, bulk)
                .ok()
                .is_some_and(|total| total <= self.limits.max_work)
        });
        if let Some(bulk) = bulk {
            *work = checked_add(*work, bulk)?;
            push_header_samples(timestamp, shared, index, pixels, output)?;
            return Ok(());
        }
        for gates in pixels {
            *work = checked_add(*work, lookup)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("decode work"));
            }
            *work = checked_add(*work, 1)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("decode work"));
            }
            output.push(header_sample(timestamp, shared, index, gates)?);
        }
        Ok(())
    }

    fn scratch_bytes(&self) -> Result<usize, Error> {
        let cache_order = checked_mul(self.scene.motion.len(), size_of::<usize>())?;
        let curve_offsets = checked_mul(
            self.scene
                .modulation
                .as_ref()
                .map_or(0, |modulation| modulation.curves.len()),
            size_of::<[i32; 3]>(),
        )?;
        let regional_groups = self
            .scene
            .regional_gain
            .as_ref()
            .map_or(0, |regional| regional.regions.len() + 1);
        let regional_samples =
            checked_mul(regional_groups, size_of::<([u16; 3], Option<[i16; 3]>)>())?;
        checked_add(checked_add(cache_order, curve_offsets)?, regional_samples)
    }
}

fn lookup_cost(len: usize) -> usize {
    usize::BITS as usize - len.leading_zeros() as usize + 1
}

fn evaluation_cost(kind: &GateKind) -> Result<usize, Error> {
    match kind {
        GateKind::PiecewiseLinear { knots } => checked_add(knots.len(), 1),
        _ => Ok(1),
    }
}

fn piece_count(piece: &blocks::RowPiece) -> u32 {
    match piece {
        blocks::RowPiece::Scalar { count } => *count,
        blocks::RowPiece::Header(header) => header.count,
    }
}

fn shared_index(gates: &[blocks::SharedGate], timestamp: u32) -> Result<usize, Error> {
    let insertion = gates.partition_point(|gate| gate.start <= timestamp);
    let index = insertion
        .checked_sub(1)
        .ok_or(Error::Invalid("missing active gate"))?;
    let gate = gates.get(index).ok_or(Error::Invalid("gate index"))?;
    if timestamp >= gate.end {
        return Err(Error::Invalid("gate schedule"));
    }
    Ok(index)
}

fn push_header_samples(
    timestamp: u32,
    shared: &blocks::SharedGate,
    index: usize,
    pixels: &[Vec<Gate>],
    output: &mut Vec<Rgb>,
) -> Result<(), Error> {
    for gates in pixels {
        output.push(header_sample(timestamp, shared, index, gates)?);
    }
    Ok(())
}

fn header_sample(
    timestamp: u32,
    shared: &blocks::SharedGate,
    index: usize,
    gates: &[Gate],
) -> Result<Rgb, Error> {
    let gate = gates.get(index).ok_or(Error::Invalid("gate index"))?;
    if gate.start != shared.start || gate.end != shared.end {
        return Err(Error::Invalid("block gate schedule"));
    }
    if shared.linear {
        let GateKind::Linear { end } = &gate.kind else {
            return Err(Error::Invalid("block gate kind"));
        };
        let span = shared
            .end
            .checked_sub(shared.start)
            .and_then(|len| len.checked_sub(1))
            .filter(|span| *span > 0)
            .ok_or(Error::Invalid("linear gate needs two ticks"))?;
        let offset = timestamp
            .checked_sub(shared.start)
            .ok_or(Error::Invalid("tick outside gate"))?;
        return Ok(vvf_core::interpolate_rgb(
            gate.reference,
            *end,
            offset,
            span,
        ));
    }
    if !matches!(gate.kind, GateKind::Constant) {
        return Err(Error::Invalid("block gate kind"));
    }
    if timestamp < gate.start || timestamp >= gate.end {
        return Err(Error::Invalid("tick outside gate"));
    }
    Ok(gate.reference)
}

/// The gate active at `timestamp`. Validation guarantees nonempty, contiguous
/// schedules; binary search still uses checked access to keep the error
/// contract.
fn active_gate(gates: &[Gate], timestamp: u32) -> Result<(usize, &Gate), Error> {
    let insertion = gates.partition_point(|gate| gate.start <= timestamp);
    let gate_index = insertion
        .checked_sub(1)
        .ok_or(Error::Invalid("missing active gate"))?;
    let gate = gates.get(gate_index).ok_or(Error::Invalid("gate index"))?;
    Ok((gate_index, gate))
}

/// Active gate index and its once-validated sampler for one pixel.
type CursorSlot<'a> = (u32, GateSampler<'a>);

/// Per-pixel active gates carried between consecutive ticks of one sequence
/// request (VVF-SSA-001 Phase 1). The encoded schedule already states which
/// gate governs each pixel for how long, so a sequential request need not
/// search for it again every frame, nor revalidate it every sample. Direct
/// seeks never use a cursor; a cursor asked for any tick other than its last
/// or the next one resolves every pixel by binary search, as a seek does.
struct GateCursor<'a> {
    rectangle: Rect,
    /// The tick every slot is positioned at; `None` while unpositioned or
    /// after a frame that did not complete.
    tick: Option<u32>,
    slots: Vec<CursorSlot<'a>>,
}

impl<'a> GateCursor<'a> {
    fn new(rectangle: Rect, slots: usize) -> Result<Self, Error> {
        Ok(Self {
            rectangle,
            tick: None,
            slots: reserve(slots)?,
        })
    }

    /// Re-seat a cursor that was positioned at `tick` over `rectangle`, from
    /// the gate indices `suspend` exported. Each gate is checked to govern
    /// `tick` and its sampler is validated once more, so a Mesut stripe job
    /// pays one validation per pixel per run of frames, not per frame.
    #[cfg(feature = "mesut")]
    fn resume(
        decoder: &'a Decoder,
        rectangle: Rect,
        indices: Vec<u32>,
        tick: u32,
    ) -> Result<Self, Error> {
        let width = decoder.programme().width as usize;
        let mut slots = reserve(indices.len())?;
        let mut source = indices.into_iter();
        for y in rectangle.y..rectangle.y + rectangle.height {
            for x in rectangle.x..rectangle.x + rectangle.width {
                let gates = decoder
                    .programme()
                    .pixels
                    .get(checked_add(checked_mul(y as usize, width)?, x as usize)?)
                    .ok_or(Error::Invalid("pixel index"))?;
                let index = source.next().ok_or(Error::Invalid("cursor slot"))?;
                let gate = gates
                    .get(index as usize)
                    .ok_or(Error::Invalid("gate index"))?;
                if gate.start > tick || gate.end <= tick {
                    return Err(Error::Invalid("gate schedule"));
                }
                slots.push((index, gate.sampler()?));
            }
        }
        if source.next().is_some() {
            return Err(Error::Invalid("cursor slot"));
        }
        Ok(Self {
            rectangle,
            tick: Some(tick),
            slots,
        })
    }

    /// The tick the cursor is positioned at and its gate indices, or `None`
    /// if its last frame did not complete.
    #[cfg(feature = "mesut")]
    fn suspend(self) -> Option<(u32, Vec<u32>)> {
        let tick = self.tick?;
        Some((
            tick,
            self.slots.into_iter().map(|(index, _)| index).collect(),
        ))
    }

    /// Start a frame at `timestamp`; true when slots may step forward from
    /// their positions instead of being resolved afresh.
    fn begin(&mut self, timestamp: u32) -> bool {
        let follow = self
            .tick
            .take()
            .is_some_and(|tick| tick == timestamp || tick.checked_add(1) == Some(timestamp));
        if !follow {
            self.slots.clear();
        }
        follow
    }

    fn finish(&mut self, timestamp: u32) {
        self.tick = Some(timestamp);
    }

    /// The gate governing `slot` at `timestamp` and its validated sampler.
    fn resolve(
        &mut self,
        slot: usize,
        gates: &'a [Gate],
        timestamp: u32,
        follow: bool,
    ) -> Result<(&'a Gate, Option<GateSampler<'a>>), Error> {
        if follow {
            let (index, sampler) = self
                .slots
                .get_mut(slot)
                .ok_or(Error::Invalid("cursor slot"))?;
            let current = gates
                .get(*index as usize)
                .ok_or(Error::Invalid("gate index"))?;
            if current.end > timestamp {
                return Ok((current, Some(*sampler)));
            }
            // Contiguous schedules: the next gate starts where this one ends
            // and lasts at least one tick, so one step reaches `timestamp`.
            let next = *index as usize + 1;
            let gate = gates
                .get(next)
                .ok_or(Error::Invalid("missing active gate"))?;
            if gate.start > timestamp || gate.end <= timestamp {
                return Err(Error::Invalid("gate schedule"));
            }
            *index = u32::try_from(next).map_err(|_| Error::Limit("gate index"))?;
            *sampler = gate.sampler()?;
            return Ok((gate, Some(*sampler)));
        }
        if self.slots.len() != slot {
            return Err(Error::Invalid("cursor slot"));
        }
        let (index, gate) = active_gate(gates, timestamp)?;
        let sampler = gate.sampler()?;
        self.slots.push((
            u32::try_from(index).map_err(|_| Error::Limit("gate index"))?,
            sampler,
        ));
        Ok((gate, Some(sampler)))
    }
}

/// Pre-sampled groups for one timestamp: one slot per region in table order,
/// then the default group in the final slot. Validation bounds the region
/// count and guarantees disjoint rectangles, so the per-pixel first
/// containing-region scan is bounded and unambiguous.
struct RegionalSamples<'a> {
    regional: &'a RegionalGain,
    samples: Vec<([u16; 3], Option<[i16; 3]>)>,
}

impl RegionalSamples<'_> {
    /// The sampled `(gain, offset)` that governs pixel `(x, y)`.
    fn select(&self, x: u32, y: u32) -> ([u16; 3], Option<[i16; 3]>) {
        for (index, entry) in self.regional.regions.iter().enumerate() {
            if entry.region.contains(x, y) {
                return self.samples.get(index).copied().unwrap_or(([256; 3], None));
            }
        }
        self.samples.last().copied().unwrap_or(([256; 3], None))
    }
}

fn sample_modulation(
    modulation: &Modulation,
    timestamp: u32,
    offsets: &mut [[i32; 3]],
    work: &mut usize,
    limits: &Limits,
) -> Result<(), Error> {
    for (index, curve) in modulation.curves.iter().enumerate() {
        // sample() validates knot topology before its binary search; charge
        // enough for both validation scans and the search walk.
        let evaluation_cost = checked_add(checked_mul(curve.knots.len(), 3)?, 1)?;
        *work = checked_add(*work, evaluation_cost)?;
        if *work > limits.max_work {
            return Err(Error::Limit("decode modulation work"));
        }
        let local = curve.sample(timestamp)?;
        let parent = curve
            .parent
            .map(|parent| offsets[usize::from(parent)])
            .unwrap_or([0; 3]);
        for channel in 0..3 {
            offsets[index][channel] = parent[channel] + i32::from(local[channel]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::{GainCurve, Gate, ModulationCurve};

    fn constant_fixture() -> Programme {
        let rgb = [
            [1, 2, 3], [1, 2, 3], [9, 8, 7],
            [9, 8, 7], [4, 5, 6], [4, 5, 6],
        ];
        Programme {
            width: 3,
            height: 2,
            timebase_num: 1001,
            timebase_den: 24000,
            frame_count: 5,
            pixels: rgb
                .into_iter()
                .map(|reference| {
                    vec![Gate {
                        start: 0,
                        end: 5,
                        reference,
                        kind: GateKind::Constant,
                    }]
                })
                .collect(),
        }
    }

    #[test]
    fn weft_constant_kernels_match_reference_on_a_nonzero_seek() {
        use weft::ReconstructionMode::{Direct, Off, Plan};
        let reference = Decoder::new(constant_fixture(), Limits::default()).unwrap();
        #[cfg(not(feature = "mesut"))]
        assert!(reference.weft_experiment.is_none());
        let expected = reference.decode_sequence(2, 5).unwrap();
        assert_eq!(
            (expected.width, expected.height, expected.timebase_num, expected.timebase_den),
            (3, 2, 1001, 24000)
        );
        for mode in [Direct, Plan] {
            let decoder = reference.clone().with_weft_mode(mode);
            assert_eq!(decoder.weft_route(4, 6), Off);
            #[cfg(not(feature = "mesut"))]
            assert_eq!(decoder.weft_route(2, 5), mode);
            #[cfg(feature = "mesut")]
            assert_eq!(decoder.weft_route(2, 5), Off);
            assert_eq!(decoder.decode_sequence(2, 5).unwrap(), expected);
            assert_eq!(decoder.decode_frame(4).unwrap(), expected.frames[2]);
            let crop = Rect { x: 1, y: 0, width: 2, height: 1 };
            assert_eq!(decoder.decode_region(4, crop).unwrap(), expected.frames[2][1..3]);
            assert_eq!(decoder.with_weft_mode(Off).weft_route(2, 5), Off);
        }
    }

    #[cfg(not(feature = "mesut"))]
    #[test]
    fn weft_declines_at_the_reference_work_limit_and_respects_memory_headroom() {
        use weft::ReconstructionMode::{Direct, Off, Plan};
        let limits = Limits { max_work: 54, ..Limits::default() };
        let reference = Decoder::new(constant_fixture(), limits).unwrap();
        let expected = reference.decode_sequence(2, 5).unwrap();
        for mode in [Direct, Plan] {
            let mut decoder = reference.clone().with_weft_mode(mode);
            assert_eq!(decoder.weft_route(2, 5), mode);
            assert_eq!(decoder.decode_sequence(2, 5).unwrap(), expected);
            assert_eq!(decoder.weft_route(0, 4), Off);
            assert_eq!(decoder.decode_sequence(0, 4), reference.decode_sequence(0, 4));
            assert_eq!(decoder.decode_sequence(0, 4), Err(Error::Limit("decode work")));

            // Enough for the original output, but not its output plus the
            // retained lowering. The request succeeds via the reference.
            decoder.limits.max_output_bytes = 3 * (6 * size_of::<Rgb>() + size_of::<Vec<Rgb>>());
            assert_eq!(decoder.weft_route(2, 5), Off);
            assert_eq!(decoder.decode_sequence(2, 5).unwrap(), expected);
        }
    }

    #[test]
    fn weft_declines_nonconstant_programmes() {
        use weft::ReconstructionMode::{Direct, Off, Plan};
        let reference = Decoder::new(fixture(), Limits::default()).unwrap();
        for mode in [Direct, Plan] {
            let decoder = reference.clone().with_weft_mode(mode);
            assert_eq!(decoder.weft_route(0, 4), Off);
            assert_eq!(decoder.decode_sequence(0, 4), reference.decode_sequence(0, 4));
        }
    }

    fn fixture() -> Programme {
        Programme {
            width: 2,
            height: 2,
            timebase_num: 1,
            timebase_den: 25,
            frame_count: 4,
            pixels: vec![
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [1, 2, 3],
                    kind: GateKind::Constant,
                }],
                vec![
                    Gate {
                        start: 0,
                        end: 1,
                        reference: [0, 0, 0],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 1,
                        end: 4,
                        reference: [10, 0, 0],
                        kind: GateKind::Linear { end: [20, 0, 0] },
                    },
                ],
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [3, 2, 1],
                    kind: GateKind::Raw {
                        samples: vec![[3, 2, 1], [1, 2, 3], [7, 8, 9], [5, 4, 3]],
                    },
                }],
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [0, 0, 0],
                    kind: GateKind::PiecewiseLinear {
                        knots: vec![(0, [0, 0, 0]), (1, [9, 0, 0]), (3, [3, 0, 0])],
                    },
                }],
            ],
        }
    }

    /// A deterministic programme mixing every gate kind with lengths 1..=6,
    /// so gates start and end at many different ticks.
    fn schedule_fixture() -> Programme {
        schedule_fixture_sized(5, 3, 23)
    }

    fn schedule_fixture_sized(width: u32, height: u32, frames: u32) -> Programme {
        let mut state = 0x2545_f491_4f6c_dd1du64;
        let mut next = |bound: u32| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % u64::from(bound)) as u32
        };
        let mut pixels = Vec::new();
        for _ in 0..width * height {
            let mut gates = Vec::new();
            let mut start = 0;
            while start < frames {
                let len = (1 + next(6)).min(frames - start);
                let reference = [next(200) as u8, next(200) as u8, next(200) as u8];
                let kind = match (next(4), len) {
                    (1, 2..) => GateKind::Linear {
                        end: [next(256) as u8, 7, next(256) as u8],
                    },
                    (2, 3..) => GateKind::PiecewiseLinear {
                        knots: vec![
                            (0, reference),
                            (1, [9, next(256) as u8, 1]),
                            (len - 1, [250, 3, 4]),
                        ],
                    },
                    (3, _) => GateKind::Raw {
                        samples: (0..len)
                            .map(|i| {
                                if i == 0 {
                                    reference
                                } else {
                                    [i as u8, next(256) as u8, 5]
                                }
                            })
                            .collect(),
                    },
                    _ => GateKind::Constant,
                };
                gates.push(Gate {
                    start,
                    end: start + len,
                    reference,
                    kind,
                });
                start += len;
            }
            pixels.push(gates);
        }
        Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels,
        }
    }

    fn direct_frames(decoder: &Decoder, start: u32, end: u32) -> Vec<Vec<Rgb>> {
        (start..end)
            .map(|tick| decoder.decode_frame(tick).unwrap())
            .collect()
    }

    #[test]
    fn gate_cursor_sequences_match_direct_seeks_byte_for_byte() {
        let programme = schedule_fixture();
        let cursor = Decoder::new(programme.clone(), Limits::default()).unwrap();
        let direct = cursor.clone().with_gate_cursor(false);
        for (start, end) in [(0, 23), (5, 6), (7, 19), (22, 23), (1, 3)] {
            let expected = direct_frames(&cursor, start, end);
            assert_eq!(
                cursor.decode_sequence_serial(start, end).unwrap().frames,
                expected
            );
            assert_eq!(
                direct.decode_sequence_serial(start, end).unwrap().frames,
                expected
            );
        }
    }

    #[test]
    fn gate_cursor_steps_only_to_the_same_or_next_tick() {
        let decoder = Decoder::new(schedule_fixture(), Limits::default()).unwrap();
        let full = Rect {
            x: 0,
            y: 0,
            width: 5,
            height: 3,
        };
        let mut cursor = decoder.gate_cursor(full, 2, 0).unwrap().unwrap();
        // Forward steps, repeats, jumps both ways and the final tick.
        for tick in [0, 1, 1, 2, 7, 8, 3, 4, 5, 0, 22, 21, 22] {
            let mut work = 0;
            let frame = decoder
                .region_with(tick, full, &mut work, Some(&mut cursor))
                .unwrap();
            assert_eq!(frame, decoder.decode_frame(tick).unwrap(), "tick {tick}");
        }
        // A cursor built for another rectangle is ignored, not misapplied.
        let crop = Rect {
            x: 1,
            y: 1,
            width: 3,
            height: 2,
        };
        let mut work = 0;
        assert_eq!(
            decoder
                .region_with(6, crop, &mut work, Some(&mut cursor))
                .unwrap(),
            decoder.decode_region(6, crop).unwrap()
        );
    }

    #[test]
    fn gate_cursor_never_changes_accepted_requests_or_work() {
        let programme = schedule_fixture();
        let outcome = |limits: Limits, cursor: bool| {
            Decoder::new(programme.clone(), limits)
                .and_then(|decoder| {
                    decoder
                        .with_gate_cursor(cursor)
                        .decode_sequence_serial(0, 23)
                })
                .map(|video| video.frames)
        };
        let least = |set: &dyn Fn(&mut Limits, usize)| {
            (1..)
                .find(|&value| {
                    let mut limits = Limits::default();
                    set(&mut limits, value);
                    outcome(limits, false).is_ok()
                })
                .unwrap()
        };
        let set_work = |limits: &mut Limits, value: usize| limits.max_work = value;
        let set_bytes = |limits: &mut Limits, value: usize| limits.max_output_bytes = value;
        for set in [&set_work as &dyn Fn(&mut Limits, usize), &set_bytes] {
            let threshold = least(set);
            for value in threshold - 3..threshold + 3 {
                let mut limits = Limits::default();
                set(&mut limits, value);
                assert_eq!(
                    outcome(limits, true),
                    outcome(limits, false),
                    "limit {value}"
                );
            }
        }
        // At the tightest accepted output budget the cursor is declined.
        let mut limits = Limits::default();
        limits.max_output_bytes = least(&set_bytes);
        let decoder = Decoder::new(programme, limits).unwrap();
        let full = Rect {
            x: 0,
            y: 0,
            width: 5,
            height: 3,
        };
        assert!(decoder
            .gate_cursor(full, 23, limits.max_output_bytes)
            .unwrap()
            .is_none());
        assert!(decoder.gate_cursor(full, 1, 0).unwrap().is_none());
    }

    /// Large enough for the Mesut stripe path (work bound ≥ 1,024), with a
    /// gain curve and a partly masked sprite that crosses stripe boundaries.
    #[cfg(feature = "mesut")]
    #[test]
    fn mesut_stripes_match_direct_seeks_with_gain_and_motion() {
        let scene = Scene {
            field: schedule_fixture_sized(40, 17, 23),
            modulation: None,
            gain: Some(GainCurve {
                knots: vec![(0, [256, 256, 256]), (22, [256, 200, 256])],
            }),
            regional_gain: None,
            motion: vec![vvf_core::MotionCache {
                cache_id: 1,
                width: 6,
                height: 9,
                pixels: vec![[9, 8, 7]; 54],
                mask: (0..54).map(|i| i % 3 != 0).collect(),
                start_tick: 2,
                end_tick: 20,
                positions: (0..18).map(|i| (2 * i - 3, i - 2)).collect(),
                priority: 0,
            }],
        };
        let decoder = Decoder::new_scene(scene, Limits::default()).unwrap();
        let direct = decoder.clone().with_gate_cursor(false);
        for (start, end) in [(0, 23), (3, 4), (5, 21), (21, 23)] {
            let expected = direct_frames(&decoder, start, end);
            assert_eq!(
                decoder.decode_sequence(start, end).unwrap().frames,
                expected
            );
            assert_eq!(direct.decode_sequence(start, end).unwrap().frames, expected);
            let mut streamed = Vec::new();
            decoder
                .decode_sequence_to_sink(start, end, |tick, frame| {
                    streamed.push((tick, frame.to_vec()));
                    Ok(())
                })
                .unwrap();
            let ticks: Vec<u32> = streamed.iter().map(|(tick, _)| *tick).collect();
            assert_eq!(ticks, (start..end).collect::<Vec<_>>());
            assert_eq!(
                streamed.into_iter().map(|(_, f)| f).collect::<Vec<_>>(),
                expected
            );
        }
    }

    #[cfg(feature = "mesut")]
    #[test]
    fn mesut_stripes_cover_every_row_once() {
        for height in [1, 2, 7, 17, 135] {
            for workers in [1, 2, 3, 8, 64] {
                let bands = mesut_backend::stripes(240, height, workers);
                assert_eq!(bands.len(), workers.min(height as usize));
                let mut y = 0;
                for band in &bands {
                    assert_eq!((band.x, band.y, band.width), (0, y, 240));
                    assert!(band.height >= 1);
                    y += band.height;
                }
                assert_eq!(y, height);
            }
        }
    }

    #[test]
    fn direct_seek_boundary_order_and_cropped_region() {
        let decoder = Decoder::new(fixture(), Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(3).unwrap(),
            vec![[1, 2, 3], [20, 0, 0], [5, 4, 3], [3, 0, 0]]
        );
        assert_eq!(
            decoder.decode_frame(1).unwrap(),
            vec![[1, 2, 3], [10, 0, 0], [1, 2, 3], [9, 0, 0]]
        );
        let crop = Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 2,
        };
        assert_eq!(
            decoder.decode_region(2, crop).unwrap(),
            vec![[15, 0, 0], [6, 0, 0]]
        );
        let sequence = decoder.decode_sequence(1, 4).unwrap();
        assert_eq!(sequence.frames.len(), 3);
        for (offset, frame) in sequence.frames.iter().enumerate() {
            assert_eq!(frame, &decoder.decode_frame(offset as u32 + 1).unwrap());
        }
        assert_eq!(decoder.decode_frame(3).unwrap(), sequence.frames[2]);
    }

    #[test]
    fn rejects_invalid_queries_and_invalid_programmes() {
        let decoder = Decoder::new(fixture(), Limits::default()).unwrap();
        assert!(decoder.decode_frame(4).is_err());
        assert!(decoder.decode_sequence(3, 2).is_err());
        assert!(decoder.decode_sequence(0, 5).is_err());
        assert!(decoder.decode_sequence(2, 2).is_err());
        for rectangle in [
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
            Rect {
                x: 2,
                y: 0,
                width: 1,
                height: 1,
            },
            Rect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1,
            },
        ] {
            assert!(decoder.decode_region(0, rectangle).is_err());
        }
        let mut programme = fixture();
        programme.pixels[1][1].start = 2;
        assert!(Decoder::new(programme, Limits::default()).is_err());
    }

    #[test]
    fn sequence_allocation_and_aggregate_work_are_bounded() {
        // A programme can be retained within this limit, while one hundred
        // frames of output exceed it. Direct frame access still succeeds.
        let mut programme = fixture();
        programme.frame_count = 100;
        programme.pixels = vec![
            vec![Gate {
                start: 0,
                end: 100,
                reference: [1, 2, 3],
                kind: GateKind::Constant
            }];
            4
        ];
        let decoder = Decoder::new(
            programme,
            Limits {
                max_output_bytes: 1024,
                ..Limits::default()
            },
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(99).unwrap().len(), 4);
        assert!(matches!(
            decoder.decode_sequence(0, 100),
            Err(Error::Limit(_))
        ));
        let decoder = Decoder::new(
            fixture(),
            Limits {
                max_work: 20,
                ..Limits::default()
            },
        )
        .unwrap();
        assert!(matches!(
            decoder.decode_sequence(0, 4),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn modulation_composes_once_and_applies_before_motion_in_regions_and_seeks() {
        let modulation = Modulation {
            curves: vec![
                ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0, 0, 0]), (3, [2, -2, 0])],
                },
                ModulationCurve {
                    parent: Some(0),
                    knots: vec![(0, [1, 0, 0]), (3, [1, 0, 0])],
                },
            ],
            assignments: vec![1, NO_MODULATION, NO_MODULATION, NO_MODULATION],
        };
        let decoder = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: Some(modulation),
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(1).unwrap()[0], [3, 1, 3]);
        assert_eq!(decoder.decode_frame(3).unwrap()[0], [4, 0, 3]);
        assert_eq!(
            decoder
                .decode_region(
                    1,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                )
                .unwrap(),
            vec![[3, 1, 3]]
        );
        assert_eq!(
            decoder.decode_sequence(1, 4).unwrap().frames[0][0],
            decoder.decode_frame(1).unwrap()[0]
        );
    }

    #[test]
    fn modulation_rejects_out_of_gamut_instead_of_clamping() {
        let decoder = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: Some(Modulation {
                    curves: vec![ModulationCurve {
                        parent: None,
                        knots: vec![(0, [-2, 0, 0]), (3, [-2, 0, 0])],
                    }],
                    assignments: vec![0, NO_MODULATION, NO_MODULATION, NO_MODULATION],
                }),
                gain: None,
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert!(matches!(
            decoder.decode_frame(0),
            Err(Error::Invalid("modulated RGB out of range"))
        ));
    }

    #[test]
    fn gain_rounds_per_channel_supports_full_range_and_direct_seeks() {
        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [1, 255, 64],
            kind: GateKind::Constant,
        }];
        let decoder = Decoder::new_scene(
            Scene {
                field,
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [128, 128, 256]), (3, [128, 128, 256])],
                }),
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [1, 128, 64]);
        assert_eq!(decoder.decode_frame(0).unwrap()[0], [1, 128, 64]);
        assert_eq!(
            decoder.decode_sequence(1, 4).unwrap().frames[0][0],
            [1, 128, 64]
        );

        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [255, 0, 0],
            kind: GateKind::Constant,
        }];
        let max_gain = Decoder::new_scene(
            Scene {
                field,
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [1024, 0, 0]), (3, [1024, 0, 0])],
                }),
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert!(matches!(max_gain.decode_frame(0), Err(Error::Invalid(_))));

        let unity = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [256; 3]), (3, [256; 3])],
                }),
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(
            unity.decode_frame(3).unwrap(),
            Decoder::new(fixture(), Limits::default())
                .unwrap()
                .decode_frame(3)
                .unwrap()
        );

        let zero = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [0; 3]), (3, [0; 3])],
                }),
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(zero.decode_frame(2).unwrap(), vec![[0; 3]; 4]);
    }

    #[test]
    fn gain_then_additive_composition_precedes_gamut_check_and_motion() {
        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [255, 10, 20],
            kind: GateKind::Constant,
        }];
        let decoder = Decoder::new_scene(
            Scene {
                field,
                gain: Some(GainCurve {
                    knots: vec![(0, [1024, 256, 256]), (3, [1024, 256, 256])],
                }),
                regional_gain: None,
                modulation: Some(Modulation {
                    curves: vec![
                        ModulationCurve {
                            parent: None,
                            knots: vec![(0, [-510, 0, 0]), (3, [-510, 0, 0])],
                        },
                        ModulationCurve {
                            parent: Some(0),
                            knots: vec![(0, [-255, 0, 0]), (3, [-255, 0, 0])],
                        },
                    ],
                    assignments: vec![1, NO_MODULATION, NO_MODULATION, NO_MODULATION],
                }),
                motion: vec![vvf_core::MotionCache {
                    cache_id: 7,
                    width: 1,
                    height: 1,
                    pixels: vec![[9, 8, 7]],
                    mask: vec![true],
                    start_tick: 0,
                    end_tick: 4,
                    positions: vec![(0, 0); 4],
                    priority: 0,
                }],
            },
            Limits::default(),
        )
        .unwrap();
        // 255 * 4 is temporarily 1020; the assigned additive offset brings it
        // back into gamut. The motion overlay is applied after that composition.
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [9, 8, 7]);
        let mut no_motion = decoder.scene().clone();
        no_motion.motion.clear();
        let no_motion = Decoder::new_scene(no_motion, Limits::default()).unwrap();
        assert_eq!(no_motion.decode_frame(2).unwrap()[0], [255, 10, 20]);
    }

    fn regional_scene(
        field: Programme,
        default_gain: u16,
        region: vvf_core::temporal::Region,
        group: GainGroup,
    ) -> Scene {
        Scene {
            field,
            modulation: None,
            gain: None,
            regional_gain: Some(vvf_core::RegionalGain {
                default: GainGroup {
                    gain: GainCurve {
                        knots: vec![(0, [default_gain; 3]), (3, [default_gain; 3])],
                    },
                    offset: None,
                },
                regions: vec![vvf_core::GainRegion { region, group }],
            }),
            motion: Vec::new(),
        }
    }

    #[test]
    fn regional_groups_apply_per_region_on_direct_seeks_and_default_elsewhere() {
        let regional = regional_scene(
            fixture(),
            256,
            vvf_core::temporal::Region {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [512; 3]), (3, [512; 3])],
                },
                offset: None,
            },
        );
        let decoder = Decoder::new_scene(regional, Limits::default()).unwrap();
        // Top-left pixel [1, 2, 3] doubles; every other pixel stays unity.
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [2, 4, 6]);
        assert_eq!(decoder.decode_frame(0).unwrap()[0], [2, 4, 6]);
        let plain = Decoder::new(fixture(), Limits::default()).unwrap();
        for tick in 0..4u32 {
            let frame = decoder.decode_frame(tick).unwrap();
            let expected = plain.decode_frame(tick).unwrap();
            for (index, pixel) in expected.iter().enumerate() {
                if index == 0 {
                    continue;
                }
                assert_eq!(frame[index], *pixel, "tick {tick} pixel {index}");
            }
        }
        assert_eq!(
            decoder
                .decode_region(
                    3,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                )
                .unwrap(),
            vec![[2, 4, 6]]
        );
        assert_eq!(
            decoder
                .decode_region(
                    3,
                    Rect {
                        x: 1,
                        y: 1,
                        width: 1,
                        height: 1,
                    },
                )
                .unwrap(),
            vec![[3, 0, 0]]
        );
    }

    #[test]
    fn regional_offset_composes_after_gain_and_shares_one_gamut_check() {
        let mut field = fixture();
        field.pixels = vec![
            vec![Gate {
                start: 0,
                end: 4,
                reference: [255, 0, 0],
                kind: GateKind::Constant,
            }];
            4
        ];
        // 255 * 2 rounds to 510; a -255 offset rescues it to 255. Clamping
        // the intermediate product would emit 0 instead.
        let rescued = Decoder::new_scene(
            regional_scene(
                field.clone(),
                256,
                vvf_core::temporal::Region {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                },
                GainGroup {
                    gain: GainCurve {
                        knots: vec![(0, [512; 3]), (3, [512; 3])],
                    },
                    offset: Some(vvf_core::temporal::OffsetCurve {
                        knots: vec![(0, [-255, 0, 0]), (3, [-255, 0, 0])],
                    }),
                },
            ),
            Limits::default(),
        )
        .unwrap();
        assert_eq!(rescued.decode_frame(1).unwrap()[0], [255, 0, 0]);

        // The group offset lands before modulation, and both share one final
        // range check: doubled gain, -255 offset and +2 modulation reject.
        let mut with_modulation = regional_scene(
            field,
            256,
            vvf_core::temporal::Region {
                x: 0,
                y: 0,
                width: 2,
                height: 2,
            },
            GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [512; 3]), (3, [512; 3])],
                },
                offset: Some(vvf_core::temporal::OffsetCurve {
                    knots: vec![(0, [-255, 0, 0]), (3, [-255, 0, 0])],
                }),
            },
        );
        with_modulation.modulation = Some(Modulation {
            curves: vec![ModulationCurve {
                parent: None,
                knots: vec![(0, [2, 0, 0]), (3, [2, 0, 0])],
            }],
            assignments: vec![0, 0, 0, 0],
        });
        let composed = Decoder::new_scene(with_modulation, Limits::default()).unwrap();
        assert!(matches!(
            composed.decode_frame(0),
            Err(Error::Invalid("modulated RGB out of range"))
        ));
    }

    #[test]
    fn regional_offset_interpolates_with_house_rounding() {
        let mut field = fixture();
        field.pixels = vec![
            vec![Gate {
                start: 0,
                end: 4,
                reference: [100, 100, 100],
                kind: GateKind::Constant,
            }];
            4
        ];
        let decoder = Decoder::new_scene(
            regional_scene(
                field,
                256,
                vvf_core::temporal::Region {
                    x: 0,
                    y: 0,
                    width: 2,
                    height: 2,
                },
                GainGroup {
                    gain: GainCurve {
                        knots: vec![(0, [256; 3]), (3, [256; 3])],
                    },
                    offset: Some(vvf_core::temporal::OffsetCurve {
                        knots: vec![(0, [0, 0, 0]), (3, [-3, 6, 9])],
                    }),
                },
            ),
            Limits::default(),
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(1).unwrap()[0], [99, 102, 103]);
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [98, 104, 106]);
        assert_eq!(decoder.decode_frame(3).unwrap()[0], [97, 106, 109]);
    }

    #[test]
    fn regional_group_sampling_and_selection_are_bounded_by_work() {
        let regional = regional_scene(
            fixture(),
            256,
            vvf_core::temporal::Region {
                x: 0,
                y: 0,
                width: 1,
                height: 1,
            },
            GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [512; 3]), (3, [512; 3])],
                },
                offset: None,
            },
        );
        let decoder = Decoder::new_scene(
            regional,
            Limits {
                max_work: 21,
                ..Limits::default()
            },
        )
        .unwrap();
        assert!(matches!(
            decoder.decode_frame(0),
            Err(Error::Limit("decode regional gain work"))
        ));
    }

    fn charged(decoder: &Decoder, tick: u32, rectangle: Rect) -> Result<(Vec<Rgb>, usize), Error> {
        let mut work = 0;
        let frame = decoder.region_with(tick, rectangle, &mut work, None)?;
        Ok((frame, work))
    }

    fn row_programme(width: u32, height: u32, frames: u32, gates: Vec<Gate>) -> Programme {
        Programme {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels: vec![gates; (width * height) as usize],
        }
    }

    #[test]
    fn block_headers_match_direct_seeks_work_and_limits() {
        let frames = 8u32;
        let mut pixels = Vec::new();
        for i in 0..64u32 {
            let reference = [(i % 200) as u8, (i % 50) as u8, 7];
            let schedule = if i < 20 {
                vec![Gate {
                    start: 0,
                    end: frames,
                    reference,
                    kind: GateKind::Constant,
                }]
            } else if i < 24 {
                vec![Gate {
                    start: 0,
                    end: frames,
                    reference: [1, 2, 3],
                    kind: GateKind::Raw {
                        samples: vec![
                            [1, 2, 3],
                            [4, 5, 6],
                            [7, 8, 9],
                            [9, 1, 2],
                            [3, 4, 5],
                            [6, 7, 8],
                            [2, 2, 2],
                            [0, 1, 2],
                        ],
                    },
                }]
            } else if i < 48 {
                vec![
                    Gate {
                        start: 0,
                        end: 3,
                        reference,
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 3,
                        end: frames,
                        reference: [10, reference[1], 2],
                        kind: GateKind::Linear {
                            end: [20, 30, reference[0]],
                        },
                    },
                ]
            } else {
                vec![Gate {
                    start: 0,
                    end: frames,
                    reference: [255, 0, 1],
                    kind: GateKind::Linear { end: [254, 255, 0] },
                }]
            };
            pixels.push(schedule);
        }
        // A second row repeats the pattern so a one-row stripe is a real request.
        pixels.extend(pixels.clone());
        let programme = Programme {
            width: 64,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: frames,
            pixels,
        };
        let fast = Decoder::new(programme.clone(), Limits::default()).unwrap();
        let slow = fast.clone().with_block_headers(false);
        assert!(fast.blocks.uniform);
        assert!(slow.blocks.uniform);
        let full = Rect {
            x: 0,
            y: 0,
            width: 64,
            height: 2,
        };
        let stripe = Rect {
            x: 0,
            y: 1,
            width: 64,
            height: 1,
        };
        let crop = Rect {
            x: 2,
            y: 0,
            width: 10,
            height: 2,
        };
        for tick in 0..frames {
            for rectangle in [full, stripe, crop] {
                assert_eq!(
                    charged(&fast, tick, rectangle).unwrap(),
                    charged(&slow, tick, rectangle).unwrap(),
                    "tick {tick}"
                );
            }
        }
        assert_eq!(
            fast.decode_sequence_serial(0, frames).unwrap().frames,
            slow.decode_sequence_serial(0, frames).unwrap().frames
        );

        let narrow = Decoder::new(
            row_programme(
                8,
                1,
                4,
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [1, 2, 3],
                    kind: GateKind::Constant,
                }],
            ),
            Limits::default(),
        )
        .unwrap();
        assert!(!narrow.blocks.uniform);

        // Gain is a scene-level operation, so a uniform field does not use
        // block headers and both switches reconstruct the same frame.
        let gained_field = row_programme(
            32,
            1,
            4,
            vec![Gate {
                start: 0,
                end: 4,
                reference: [10, 20, 30],
                kind: GateKind::Constant,
            }],
        );
        let gained = Decoder::new_scene(
            Scene {
                field: gained_field,
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [512; 3]), (3, [512; 3])],
                }),
                regional_gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        let gained_slow = gained.clone().with_block_headers(false);
        assert!(!gained.blocks.uniform);
        assert_eq!(
            gained.decode_frame(0).unwrap(),
            gained_slow.decode_frame(0).unwrap()
        );
        assert_eq!(gained.decode_frame(0).unwrap()[0], [20, 40, 60]);

        let outcome = |max_work: usize, headers: bool| {
            Decoder::new(
                row_programme(
                    32,
                    1,
                    4,
                    vec![Gate {
                        start: 0,
                        end: 4,
                        reference: [3, 4, 5],
                        kind: GateKind::Constant,
                    }],
                ),
                Limits {
                    max_work,
                    ..Limits::default()
                },
            )
            .and_then(|decoder| {
                decoder
                    .with_block_headers(headers)
                    .decode_sequence_serial(0, 4)
                    .map(|video| video.frames)
            })
        };
        let threshold = (1..).find(|&value| outcome(value, false).is_ok()).unwrap();
        for value in threshold - 3..threshold + 3 {
            assert_eq!(outcome(value, true), outcome(value, false), "limit {value}");
        }
    }

    #[cfg(feature = "mesut")]
    #[test]
    fn regional_sequences_match_serial_direct_seeks_byte_for_byte() {
        let regional = regional_scene(
            fixture(),
            256,
            vvf_core::temporal::Region {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            },
            GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [384; 3]), (3, [384; 3])],
                },
                offset: Some(vvf_core::temporal::OffsetCurve {
                    knots: vec![(0, [-3, 0, 3]), (3, [-3, 0, 3])],
                }),
            },
        );
        let decoder = Decoder::new_scene(regional, Limits::default()).unwrap();
        let sequence = decoder.decode_sequence(0, 4).unwrap();
        for (tick, frame) in sequence.frames.iter().enumerate() {
            assert_eq!(frame, &decoder.decode_frame(tick as u32).unwrap());
        }
    }

    #[cfg(feature = "acceleration")]
    #[test]
    fn accelerated_paths_fall_back_to_the_reference_decoder_on_regional_scenes() {
        let regional = regional_scene(
            fixture(),
            256,
            vvf_core::temporal::Region {
                x: 0,
                y: 0,
                width: 2,
                height: 1,
            },
            GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [384; 3]), (3, [384; 3])],
                },
                offset: None,
            },
        );
        let decoder = Decoder::new_scene(regional, Limits::default()).unwrap();
        let accelerated = decoder
            .decode_frame_accelerated(2, vvf_accelerators::Backend::Auto)
            .unwrap();
        assert_eq!(accelerated.pixels, decoder.decode_frame(2).unwrap());
        assert_eq!(
            accelerated.fallback,
            Some("scene composition uses scalar reference")
        );
    }
}
