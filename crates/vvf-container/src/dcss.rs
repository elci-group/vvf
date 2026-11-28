// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-six scene colour-space contraction and null references (DCSS §6.3,
//! Null Classing §5). One descriptive axis-aligned colour space and one
//! scene-scope null reference per scene; both are serialization transforms of
//! the immutable Scene and never alter reconstruction.
use super::{mul, reserve, Reader};
use crate::scene::Work;
use std::mem::size_of;
use vvf_core::{ChromaticLine, ColourSpace, Error, GateKind, Limits, Rgb, Scene};

/// Serialization plan for one scene. Emitted v6 files always carry contracted
/// residual colours on rows without an SS-1 model — contraction is intrinsic
/// to the wire format, never optional — plus the null-reference operator flag
/// when `null_flags` is set. The block is always nine bytes when present.
pub(super) struct ColourPlan {
    pub space: ColourSpace,
    pub null: Rgb,
    pub null_flags: bool,
}

impl ColourPlan {
    /// Wire width of one inline colour triple at this position.
    pub(super) fn colour_width(&self, model: Option<ChromaticLine>) -> Result<usize, Error> {
        if model.is_some() {
            Ok(1)
        } else {
            Ok(self.space.residual_bytes())
        }
    }

    /// Wire width of one gate reference at this position.
    pub(super) fn reference_width(
        &self,
        model: Option<ChromaticLine>,
        rgb: Rgb,
    ) -> Result<usize, Error> {
        if self.null_flags && rgb == self.null {
            Ok(0)
        } else {
            self.colour_width(model)
        }
    }
}

/// Every stored colour in the scene field: references, endpoints, knots and
/// raw samples. Sprite pixels, dictionary deltas and curves are excluded.
fn colours<'a>(scene: &'a Scene) -> impl Iterator<Item = Rgb> + Clone + 'a {
    scene.field.pixels.iter().flatten().flat_map(|gate| {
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

/// Derive the scene colour space and null reference. The space bounds every
/// stored colour; the null reference is the most frequent gate reference,
/// ties resolved by the lexicographically smallest RGB triple.
pub(super) fn plan(
    scene: &Scene,
    null_flags: bool,
    limits: &Limits,
    work: &mut Work,
) -> Result<ColourPlan, Error> {
    let mut min = [255u8; 3];
    let mut max = [0u8; 3];
    for rgb in colours(scene) {
        work.charge(1)?;
        for c in 0..3 {
            min[c] = min[c].min(rgb[c]);
            max[c] = max[c].max(rgb[c]);
        }
    }
    let space = ColourSpace::new(min, max)?;
    let mut null = [0u8; 3];
    if null_flags {
        let total = scene
            .field
            .pixels
            .iter()
            .try_fold(0usize, |n, p| super::add(n, p.len()))?;
        if mul(total, size_of::<Rgb>())? > limits.max_output_bytes {
            return Err(Error::Limit("null planning allocation"));
        }
        work.charge(total)?;
        let mut references = reserve(total)?;
        for gate in scene.field.pixels.iter().flatten() {
            references.push(gate.reference);
        }
        references.sort_unstable();
        let mut best = references[0];
        let mut best_count = 1usize;
        let mut run = 1usize;
        for window in references.windows(2) {
            if window[0] == window[1] {
                run += 1;
                if run > best_count {
                    best_count = run;
                    best = window[0];
                }
            } else {
                run = 1;
            }
        }
        null = best;
    }
    Ok(ColourPlan {
        space,
        null,
        null_flags,
    })
}

pub(super) fn write_block(output: &mut Vec<u8>, plan: &ColourPlan) {
    let (min, max) = (plan.space.min(), plan.space.max());
    for c in 0..3 {
        output.push(min[c]);
        output.push(max[c]);
    }
    output.extend_from_slice(&plan.null);
}

/// Deserialize the fixed nine-byte property block.
pub(super) fn read_block(reader: &mut Reader<'_>) -> Result<(ColourSpace, Rgb), Error> {
    let bounds = reader.take(6)?;
    let space = ColourSpace::new(
        [bounds[0], bounds[2], bounds[4]],
        [bounds[1], bounds[3], bounds[5]],
    )?;
    let null = reader.rgb()?;
    Ok((space, null))
}

/// Serialize one inline colour: SS-1 scalar, contracted residuals, or RGB3.
pub(super) fn write_colour(
    output: &mut Vec<u8>,
    rgb: Rgb,
    model: Option<ChromaticLine>,
    plan: Option<&ColourPlan>,
) -> Result<(), Error> {
    match (model, plan) {
        (Some(model), _) => output.push(model.scalar(rgb)?),
        (_, Some(plan)) => {
            let residual = plan.space.contract(rgb)?;
            for (c, byte) in residual.iter().enumerate() {
                if !plan.space.constants()[c] {
                    output.push(*byte);
                }
            }
        }
        _ => output.extend_from_slice(&rgb),
    }
    Ok(())
}

/// Inverse of [`write_colour`]; exact by construction.
pub(super) fn read_colour(
    reader: &mut Reader<'_>,
    model: Option<ChromaticLine>,
    space: Option<&ColourSpace>,
) -> Result<Rgb, Error> {
    match (model, space) {
        (Some(model), _) => model.reconstruct(reader.u8()?),
        (_, Some(space)) => {
            let mut residual = [0u8; 3];
            for (c, byte) in residual.iter_mut().enumerate() {
                if !space.constants()[c] {
                    *byte = reader.u8()?;
                }
            }
            space.expand(residual)
        }
        _ => {
            let bytes = reader.take(3)?;
            Ok([bytes[0], bytes[1], bytes[2]])
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn property_block_round_trip() {
        let space = ColourSpace::new([10, 200, 30], [20, 200, 33]).unwrap();
        let plan = ColourPlan {
            space,
            null: [1, 2, 3],
            null_flags: true,
        };
        let mut bytes = Vec::new();
        write_block(&mut bytes, &plan);
        assert_eq!(bytes.len(), 9);
        let (parsed, null) = read_block(&mut Reader {
            bytes: &bytes,
            position: 0,
        })
        .unwrap();
        assert_eq!(parsed, space);
        assert_eq!(null, [1, 2, 3]);
    }

    #[test]
    fn contracted_colour_round_trip_per_channel() {
        let space = ColourSpace::new([10, 0, 30], [20, 0, 233]).unwrap();
        let mut bytes = Vec::new();
        write_colour(&mut bytes, [15, 0, 40], None, Some(&plan_of(space))).unwrap();
        assert_eq!(bytes.len(), 2);
        let rgb = read_colour(
            &mut Reader {
                bytes: &bytes,
                position: 0,
            },
            None,
            Some(&space),
        )
        .unwrap();
        assert_eq!(rgb, [15, 0, 40]);
    }

    #[test]
    fn rejects_inverted_bounds_and_out_of_space_colours() {
        assert!(ColourSpace::new([2, 0, 0], [1, 0, 0]).is_err());
        let space = ColourSpace::new([0, 0, 0], [5, 5, 5]).unwrap();
        let mut bytes = Vec::new();
        assert!(write_colour(&mut bytes, [6, 0, 0], None, Some(&plan_of(space))).is_err());
        assert!(bytes.is_empty());
    }

    fn plan_of(space: ColourSpace) -> ColourPlan {
        ColourPlan {
            space,
            null: [0; 3],
            null_flags: false,
        }
    }
}
