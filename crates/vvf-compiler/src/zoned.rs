// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Zone-tree planning and admission (VVF-TD-002 Phase 03, §4.8).
//!
//! The planner finds the clip's background colour (the commonest colour of
//! pixels that never change), marks 8×8 blocks that ever differ from it,
//! groups them into disjoint rectangles of equal kind and gives each a zone:
//! a solid fill (Z0) when the block is one unchanging colour, otherwise a
//! nested brick compiled from the rectangle's samples over the ticks where
//! it differs from the background. A tree is admitted only when its complete
//! file, metadata and boundaries included, is smaller than the current
//! selection and decodes exactly to the same frames.
use crate::tiled::{compile_brick_with, native_options, BrickSearch};
use crate::SceneCompileOptions;
use std::collections::BTreeMap;
use vvf_container::parse_scene;
use vvf_container::zoned::{encode_zone_tree, Zone, ZonePayload, ZoneTree};
use vvf_core::{
    CompositionRule, Error, GateKind, Limits, Rect, Rgb, Scene, TemporalRange, Video, ZoneClass,
    ZoneDescriptor, ZoneId, ZoneLimits,
};
use vvf_decoder::zoned::ZonedDecoder;
use vvf_decoder::Decoder;

/// Planning block edge, in pixels.
pub const ZONE_BLOCK: u32 = 8;

/// Why a zone tree was or was not kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZoneTreeReport {
    pub admitted: bool,
    pub candidate_bytes: Option<usize>,
    pub current_bytes: usize,
    pub zones: usize,
    pub reason: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Block {
    Quiet,
    Fill(Rgb),
    Dynamic,
}

fn crop(video: &Video, rect: Rect, start: u32, end: u32) -> Video {
    let (x0, y0, w, h) = (
        rect.x() as usize,
        rect.y() as usize,
        rect.width() as usize,
        rect.height() as usize,
    );
    let width = video.width as usize;
    Video {
        width: rect.width(),
        height: rect.height(),
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frames: video.frames[start as usize..end as usize]
            .iter()
            .map(|frame| {
                (y0..y0 + h)
                    .flat_map(|y| frame[y * width + x0..y * width + x0 + w].iter().copied())
                    .collect()
            })
            .collect(),
    }
}

/// The commonest colour among pixels whose value never changes; black when
/// every pixel changes. Ties take the smallest colour.
fn background(video: &Video) -> Rgb {
    let mut counts: BTreeMap<Rgb, usize> = BTreeMap::new();
    let first = &video.frames[0];
    for (index, &colour) in first.iter().enumerate() {
        if video.frames.iter().all(|frame| frame[index] == colour) {
            *counts.entry(colour).or_insert(0) += 1;
        }
    }
    counts
        .into_iter()
        .max_by(|a, b| a.1.cmp(&b.1).then(b.0.cmp(&a.0)))
        .map_or([0; 3], |(colour, _)| colour)
}

fn classify(video: &Video, bg: Rgb, bx: u32, by: u32, block: u32) -> Block {
    let width = video.width;
    let (x1, y1) = (
        (bx + block).min(video.width),
        (by + block).min(video.height),
    );
    let first = video.frames[0][(by * width + bx) as usize];
    let mut quiet = true;
    let mut uniform = true;
    for frame in &video.frames {
        for y in by..y1 {
            for x in bx..x1 {
                let sample = frame[(y * width + x) as usize];
                quiet &= sample == bg;
                uniform &= sample == first;
            }
        }
        if !quiet && !uniform {
            return Block::Dynamic;
        }
    }
    if quiet {
        Block::Quiet
    } else {
        Block::Fill(first)
    }
}

/// Disjoint block rectangles of equal kind, greedily grown right then
/// down, in raster order.
fn rectangles(
    grid: &[Block],
    columns: usize,
    rows: usize,
) -> Vec<(usize, usize, usize, usize, Block)> {
    let mut taken = vec![false; grid.len()];
    let mut out = Vec::new();
    for row in 0..rows {
        for column in 0..columns {
            let kind = grid[row * columns + column];
            if kind == Block::Quiet || taken[row * columns + column] {
                continue;
            }
            let same = |r: usize, c: usize, taken: &[bool]| {
                grid[r * columns + c] == kind && !taken[r * columns + c]
            };
            let mut w = 1;
            while column + w < columns && same(row, column + w, &taken) {
                w += 1;
            }
            let mut h = 1;
            while row + h < rows && (column..column + w).all(|c| same(row + h, c, &taken)) {
                h += 1;
            }
            for r in row..row + h {
                for c in column..column + w {
                    taken[r * columns + c] = true;
                }
            }
            out.push((column, row, w, h, kind));
        }
    }
    out
}

fn zone_class(scene: &Scene) -> ZoneClass {
    let gates = scene.field.pixels.iter().flatten();
    if scene
        .field
        .pixels
        .iter()
        .all(|schedule| schedule.len() == 1 && matches!(schedule[0].kind, GateKind::Constant))
    {
        ZoneClass::Z1
    } else if gates
        .clone()
        .all(|gate| matches!(gate.kind, GateKind::Constant | GateKind::Linear { .. }))
    {
        ZoneClass::Z2
    } else {
        ZoneClass::Z4
    }
}

/// Plans a zone tree for `video` (frames reconstructed exactly). `None`
/// when no zone structure exists to exploit: every block differs from the
/// background, or the plan would exceed the zone registry's bounds.
pub fn plan_zone_tree(
    video: &Video,
    options: &SceneCompileOptions,
    entropy_coding: bool,
    limits: &Limits,
) -> Result<Option<ZoneTree>, Error> {
    if video.frames.is_empty() || video.width == 0 || video.height == 0 {
        return Ok(None);
    }
    let bg = background(video);
    let block = ZONE_BLOCK;
    let columns = video.width.div_ceil(block) as usize;
    let rows = video.height.div_ceil(block) as usize;
    let mut grid = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            grid.push(classify(
                video,
                bg,
                column as u32 * block,
                row as u32 * block,
                block,
            ));
        }
    }
    if grid.iter().all(|kind| *kind == Block::Dynamic) {
        return Ok(None);
    }
    let rects = rectangles(&grid, columns, rows);
    if rects.len() > ZoneLimits::default().max_zones.min(u16::MAX as usize - 1) {
        return Ok(None);
    }
    let options = SceneCompileOptions {
        pixels: crate::CompileOptions {
            max_error: 0,
            ..options.pixels
        },
        ..native_options(options)
    };
    let frames = video.frames.len() as u32;
    let mut zones = Vec::with_capacity(rects.len());
    for (index, (column, row, w, h, kind)) in rects.into_iter().enumerate() {
        let x = column as u32 * block;
        let y = row as u32 * block;
        let rect = Rect::new(
            x,
            y,
            (w as u32 * block).min(video.width - x),
            (h as u32 * block).min(video.height - y),
        )?;
        let id = ZoneId(index as u16);
        let (lifetime, class, payload) = match kind {
            Block::Quiet => unreachable!("quiet blocks are never zoned"),
            Block::Fill(colour) => (
                TemporalRange::new(0, frames)?,
                ZoneClass::Z0,
                ZonePayload::Fill(colour),
            ),
            Block::Dynamic => {
                // The ticks where the rectangle differs from the background.
                let differs = |t: usize| {
                    let frame = &video.frames[t];
                    (rect.y()..rect.y() + rect.height()).any(|py| {
                        let row = (py * video.width) as usize;
                        frame[row + rect.x() as usize..row + (rect.x() + rect.width()) as usize]
                            .iter()
                            .any(|sample| *sample != bg)
                    })
                };
                let start = (0..video.frames.len()).find(|&t| differs(t)).unwrap_or(0) as u32;
                let end = (0..video.frames.len())
                    .rev()
                    .find(|&t| differs(t))
                    .map_or(frames, |t| t as u32 + 1);
                let samples = crop(video, rect, start, end);
                let bytes = compile_brick_with(
                    &samples,
                    &options,
                    limits,
                    BrickSearch::MotionOrModulation,
                    entropy_coding,
                )?;
                let scene = parse_scene(&bytes, limits)?;
                (
                    TemporalRange::new(start, end)?,
                    zone_class(&scene),
                    ZonePayload::Nested {
                        bytes,
                        scene: Box::new(scene),
                    },
                )
            }
        };
        zones.push(Zone {
            descriptor: ZoneDescriptor::new(
                id,
                rect,
                lifetime,
                class,
                0,
                None,
                Vec::new(),
                CompositionRule::Overwrite,
            )?,
            payload,
        });
    }
    Ok(Some(ZoneTree {
        width: video.width,
        height: video.height,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frame_count: frames,
        background: bg,
        zones,
    }))
}

/// Admission (§4.8): plans a zone tree for the frames `scene` reconstructs
/// and keeps it instead of `current` (the selected file for `scene`) only
/// when its complete file is strictly smaller and decodes to exactly the
/// same frames. A resource limit keeps `current`.
pub fn select_zone_tree(
    scene: &Scene,
    current: Vec<u8>,
    options: &SceneCompileOptions,
    entropy_coding: bool,
    limits: &Limits,
) -> Result<(Vec<u8>, ZoneTreeReport), Error> {
    let report = |admitted, candidate_bytes, zones, reason| ZoneTreeReport {
        admitted,
        candidate_bytes,
        current_bytes: current.len(),
        zones,
        reason,
    };
    let attempt = || -> Result<Option<(Vec<u8>, usize)>, Error> {
        let video = Decoder::new_scene(scene.clone(), *limits)?
            .decode_sequence(0, scene.field.frame_count)?;
        let Some(tree) = plan_zone_tree(&video, options, entropy_coding, limits)? else {
            return Ok(None);
        };
        let zones = tree.zones.len();
        let bytes = encode_zone_tree(&tree, limits)?;
        if bytes.len() < current.len() {
            let decoded =
                ZonedDecoder::new(tree, *limits)?.decode_sequence(0, video.frames.len() as u32)?;
            if decoded.frames != video.frames {
                return Err(Error::Invalid("zone tree reconstruction"));
            }
        }
        Ok(Some((bytes, zones)))
    };
    match attempt() {
        Ok(Some((bytes, zones))) if bytes.len() < current.len() => {
            let r = report(true, Some(bytes.len()), zones, "smaller");
            Ok((bytes, r))
        }
        Ok(Some((bytes, zones))) => {
            let r = report(false, Some(bytes.len()), zones, "not-smaller");
            Ok((current, r))
        }
        Ok(None) => {
            let r = report(false, None, 0, "no-zone-structure");
            Ok((current, r))
        }
        Err(Error::Limit(_)) => {
            let r = report(false, None, 0, "resource-limit");
            Ok((current, r))
        }
        Err(error) => Err(error),
    }
}
