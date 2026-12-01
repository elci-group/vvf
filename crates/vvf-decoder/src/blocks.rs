// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Decode-time block headers for field-only programmes.
//!
//! A header covers a contiguous run of pixels on one row whose gates share
//! one schedule: the same intervals, and each interval either constant or
//! linear. The numbers stay on the pixels. The header tells the decoder
//! which reconstruction to run, so a frame does not search for that gate
//! again at every pixel. Runs shorter than [`MIN_RUN`] stay on the
//! per-pixel path. Nothing here is written into the container.

use vvf_core::{Error, Gate, GateKind, Scene};

/// Shortest run that earns a header. Below this, one header per handful of
/// pixels costs more to store and walk than a direct gate lookup.
pub(crate) const MIN_RUN: usize = 16;

/// One shared gate interval. `linear` selects endpoint interpolation;
/// otherwise the pixel's reference is the sample for the whole interval.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SharedGate {
    pub start: u32,
    pub end: u32,
    pub linear: bool,
}

/// Operative header for `count` contiguous pixels on one row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BlockHeader {
    pub count: u32,
    pub gates: Vec<SharedGate>,
}

/// One piece of a row, in left-to-right order. Counts on a row sum to the
/// programme width.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RowPiece {
    Scalar { count: u32 },
    Header(BlockHeader),
}

/// Per-row headers built once from a validated field. `uniform` is set when
/// at least one header exists, which is the only case decode consults.
#[derive(Clone, Debug)]
pub(crate) struct BlockPlan {
    pub rows: Vec<Vec<RowPiece>>,
    pub uniform: bool,
}

impl BlockPlan {
    pub(crate) fn build(scene: &Scene) -> Result<Self, Error> {
        let width = scene.field.width as usize;
        if !scene.is_field_only() || width < MIN_RUN {
            return Ok(Self {
                rows: Vec::new(),
                uniform: false,
            });
        }
        let height = scene.field.height as usize;
        let mut rows = Vec::new();
        rows.try_reserve_exact(height)
            .map_err(|_| Error::Limit("decode allocation"))?;
        let mut uniform = false;
        if scene.field.pixels.len() != width.saturating_mul(height) {
            return Err(Error::Invalid("pixel programme count"));
        }
        for row in scene.field.pixels.chunks_exact(width) {
            let (pieces, row_uniform) = build_row(row)?;
            uniform |= row_uniform;
            rows.push(pieces);
        }
        Ok(Self { rows, uniform })
    }
}

fn build_row(pixels: &[Vec<Gate>]) -> Result<(Vec<RowPiece>, bool), Error> {
    let width = pixels.len();
    let mut pieces = Vec::new();
    let mut uniform = false;
    let mut x = 0;
    while x < width {
        if let Some(end) = operative_run(pixels, x) {
            if end - x >= MIN_RUN {
                uniform = true;
                pieces.push(RowPiece::Header(header(&pixels[x], end - x)?));
                x = end;
                continue;
            }
        }
        let start = x;
        x += 1;
        while x < width {
            if let Some(end) = operative_run(pixels, x) {
                if end - x >= MIN_RUN {
                    break;
                }
                x = end;
            } else {
                x += 1;
            }
        }
        pieces.push(RowPiece::Scalar {
            count: count_u32(x - start)?,
        });
    }
    Ok((pieces, uniform))
}

/// End index (exclusive) of the operative run that starts at `x`, if that
/// pixel's gates are all constant or linear.
fn operative_run(pixels: &[Vec<Gate>], x: usize) -> Option<usize> {
    if !is_operative(&pixels[x]) {
        return None;
    }
    let mut end = x + 1;
    while end < pixels.len() && matches_seed(&pixels[x], &pixels[end]) {
        end += 1;
    }
    Some(end)
}

fn is_operative(gates: &[Gate]) -> bool {
    !gates.is_empty()
        && gates
            .iter()
            .all(|gate| matches!(gate.kind, GateKind::Constant | GateKind::Linear { .. }))
}

fn matches_seed(seed: &[Gate], gates: &[Gate]) -> bool {
    seed.len() == gates.len()
        && seed.iter().zip(gates).all(|(seed_gate, gate)| {
            seed_gate.start == gate.start
                && seed_gate.end == gate.end
                && matches!(
                    (&seed_gate.kind, &gate.kind),
                    (GateKind::Constant, GateKind::Constant)
                        | (GateKind::Linear { .. }, GateKind::Linear { .. })
                )
        })
}

fn header(seed: &[Gate], count: usize) -> Result<BlockHeader, Error> {
    let mut gates = Vec::new();
    gates
        .try_reserve_exact(seed.len())
        .map_err(|_| Error::Limit("decode allocation"))?;
    for gate in seed {
        let linear = match gate.kind {
            GateKind::Constant => false,
            GateKind::Linear { .. } => true,
            _ => return Err(Error::Invalid("block gate kind")),
        };
        gates.push(SharedGate {
            start: gate.start,
            end: gate.end,
            linear,
        });
    }
    Ok(BlockHeader {
        count: count_u32(count)?,
        gates,
    })
}

fn count_u32(count: usize) -> Result<u32, Error> {
    u32::try_from(count).map_err(|_| Error::Limit("block header count"))
}
