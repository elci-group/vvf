// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Lower an immutable full-duration constant field to one frame's row fills.
//! Every pixel is covered exactly once, at its exact constant RGB value.
//! Neither the wire format nor any native predictor is reinterpreted.

use std::{collections::HashMap, mem::size_of};

use vvf_core::{GateKind, Programme, Rgb};

use super::{
    builder::PlanBuilder,
    plan::{Instr, Limits as PlanLimits, Region, ValidatedPlan},
    ReconstructionMode,
};

#[derive(Clone, Copy)]
pub(crate) struct Fill {
    region: Region,
    rgb: Rgb,
}

pub(crate) enum Kernel {
    Direct { stride: usize, fills: Vec<Fill> },
    Plan(ValidatedPlan),
}

pub(crate) struct Lowered {
    pub(crate) kernel: Kernel,
    /// Conservative retained budget shared by the plan and its direct control.
    pub(crate) bytes: usize,
}

impl Kernel {
    pub(crate) fn mode(&self) -> ReconstructionMode {
        match self {
            Self::Direct { .. } => ReconstructionMode::Direct,
            Self::Plan(_) => ReconstructionMode::Plan,
        }
    }

    pub(crate) fn execute(&self, output: &mut [Rgb]) -> Result<(), super::plan::PlanError> {
        match self {
            Self::Direct { stride, fills } => {
                for Fill { region, rgb } in fills {
                    let start = region.y as usize * stride + region.x as usize;
                    output[start..start + region.width as usize].fill(*rgb);
                }
                Ok(())
            }
            Self::Plan(plan) => plan.execute_frame_into(output, None, &HashMap::new()),
        }
    }
}

fn visit_fills(programme: &Programme, mut emit: impl FnMut(Fill) -> Option<()>) -> Option<()> {
    let constant = |pixel: usize| match programme.pixels[pixel].as_slice() {
        [gate]
            if gate.start == 0
                && gate.end == programme.frame_count
                && matches!(gate.kind, GateKind::Constant) =>
        {
            Some(gate.reference)
        }
        _ => None,
    };
    let width = programme.width as usize;
    for y in 0..programme.height as usize {
        let base = y * width;
        let mut start = 0;
        let mut rgb = constant(base)?;
        for x in 1..=width {
            let next = if x < width {
                Some(constant(base + x)?)
            } else {
                None
            };
            if next != Some(rgb) {
                emit(Fill {
                    region: Region {
                        x: start as u32,
                        y: y as u32,
                        width: (x - start) as u32,
                        height: 1,
                    },
                    rgb,
                })?;
                if let Some(next) = next {
                    start = x;
                    rgb = next;
                }
            }
        }
    }
    Some(())
}

/// Count and prove coverage first. No command buffer grows until the fixed
/// plan limits and the decoder's byte budget have admitted it. Planning
/// failure declines the experiment without changing reference acceptance.
pub(crate) fn lower_constant_field(
    programme: &Programme,
    mode: ReconstructionMode,
    byte_budget: usize,
) -> Option<Lowered> {
    if mode == ReconstructionMode::Off {
        return None;
    }
    let plan_limits = PlanLimits::default();
    let width = programme.width as usize;
    let height = programme.height as usize;
    let pixels = width.checked_mul(height)?;
    if pixels == 0
        || programme.frame_count == 0
        || programme.pixels.len() != pixels
        || programme.width > plan_limits.max_width
        || programme.height > plan_limits.max_height
        || pixels as u64 > plan_limits.max_pixels.min(plan_limits.max_work_pixels)
    {
        return None;
    }
    // The validator briefly holds both the builder input and its immutable
    // output. Admit that peak (and the Arc allocation) for either variant.
    let per_command = size_of::<Instr>().max(size_of::<Fill>());
    let fixed_bytes = size_of::<Lowered>() + 2 * size_of::<usize>();
    let max_commands = plan_limits
        .max_commands
        .min(byte_budget.checked_sub(fixed_bytes)? / 2 / per_command);
    if max_commands < 2 {
        return None;
    }
    let mut commands = 1usize; // Emit
    visit_fills(programme, |_| {
        if commands == max_commands {
            return None;
        }
        commands += 1;
        Some(())
    })?;

    let kernel = match mode {
        ReconstructionMode::Off => return None,
        ReconstructionMode::Direct => {
            let mut fills = Vec::new();
            fills.try_reserve_exact(commands - 1).ok()?;
            visit_fills(programme, |fill| {
                fills.push(fill);
                Some(())
            })?;
            Kernel::Direct {
                stride: width,
                fills,
            }
        }
        ReconstructionMode::Plan => {
            let mut builder = Some(PlanBuilder::new(programme.width, programme.height));
            builder.as_mut()?.try_reserve_exact(commands).ok()?;
            visit_fills(programme, |Fill { region, rgb }| {
                builder = Some(builder.take()?.fill(region, rgb));
                Some(())
            })?;
            let plan = builder?.emit(0).finish(&plan_limits).ok()?;
            Kernel::Plan(plan)
        }
    };
    let bytes = fixed_bytes + commands * per_command;
    Some(Lowered { kernel, bytes })
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::Gate;

    #[test]
    fn declines_unaffordable_and_over_cap_commands_before_building() {
        let width = 501;
        let height = 200;
        let programme = Programme {
            width,
            height,
            frame_count: 1,
            timebase_num: 1,
            timebase_den: 25,
            pixels: (0..width * height)
                .map(|i| {
                    vec![Gate {
                        start: 0,
                        end: 1,
                        reference: [(i % 2) as u8, 0, 0],
                        kind: GateKind::Constant,
                    }]
                })
                .collect(),
        };
        for mode in [ReconstructionMode::Direct, ReconstructionMode::Plan] {
            assert!(lower_constant_field(&programme, mode, usize::MAX).is_none());
            assert!(lower_constant_field(&programme, mode, 0).is_none());
        }
    }
}
