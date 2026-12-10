// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Typed Rust authoring surface for source-independent WEFT reconstruction plans.
//!
//! The builder produces the same canonical [`Plan`] used by the textual
//! frontend, with no separate execution model.

use vvf_core::Rgb;

use super::plan::{FrameRef, Instr, Limits, Plan, PlanError, Region, ValidatedPlan};

/// Typed, source-independent WEFT plan builder.
#[derive(Clone, Debug)]
pub struct PlanBuilder {
    plan: Plan,
}

impl PlanBuilder {
    /// Start a version-1 plan over a fixed canvas.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            plan: Plan {
                version: 1,
                width,
                height,
                commands: Vec::new(),
            },
        }
    }

    /// Reserve command storage without panicking on allocation failure.
    pub(crate) fn try_reserve_exact(&mut self, additional: usize) -> Result<(), PlanError> {
        self.plan
            .commands
            .try_reserve_exact(additional)
            .map_err(|_| PlanError::Allocation)
    }

    /// Fill a region with one exact RGB value.
    pub fn fill(mut self, region: Region, rgb: Rgb) -> Self {
        self.plan.commands.push(Instr::Fill { region, rgb });
        self
    }

    /// Copy a region from the previously reconstructed frame.
    pub fn copy_previous(mut self, src: Region, dst_x: u32, dst_y: u32) -> Self {
        self.plan.commands.push(Instr::CopyRect {
            source: FrameRef::Previous,
            src,
            dst_x,
            dst_y,
        });
        self
    }

    /// Add a named residual to every pixel in a region.
    pub fn apply_residual(mut self, region: Region, residual_id: u32) -> Self {
        self.plan.commands.push(Instr::AddResidual {
            region,
            residual_id,
        });
        self
    }

    /// Mark the reconstructed frame as complete. Version 1 accepts frame 0.
    pub fn emit(mut self, frame: u32) -> Self {
        self.plan.commands.push(Instr::Emit { frame });
        self
    }

    /// Release a named resource after its last use.
    pub fn release(mut self, resource: u32) -> Self {
        self.plan.commands.push(Instr::Release { resource });
        self
    }

    /// Return the canonical plan for inspection. It must be validated before execution.
    pub fn into_plan(self) -> Plan {
        self.plan
    }

    /// Validate the completed plan against the caller's explicit resource limits.
    pub fn finish(self, limits: &Limits) -> Result<ValidatedPlan, PlanError> {
        self.plan.validate(limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::weft::source::parse_source;

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Region {
        Region {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn typed_builder_has_exact_canonical_parity_with_source_frontend() {
        let typed = PlanBuilder::new(16, 9)
            .fill(rect(0, 0, 16, 9), [26, 43, 255])
            .copy_previous(rect(0, 0, 2, 3), 4, 5)
            .apply_residual(rect(1, 2, 3, 4), 7)
            .emit(0)
            .release(7);
        let source = parse_source(concat!(
            "weft 1\ncanvas 16 9\n",
            "fill 0 0 16 9 #1a2Bff\n",
            "copy_rect prev 0 0 2 3 4 5\n",
            "apply_residual 1 2 3 4 7\nemit 0\nrelease 7\n",
        ))
        .unwrap();
        let limits = Limits::default();
        assert_eq!(typed.clone().into_plan(), source);
        assert_eq!(
            typed.finish(&limits).unwrap().dump(),
            source.validate(&limits).unwrap().dump(),
        );
    }

    #[test]
    fn builder_preserves_invalid_program_for_shared_validator() {
        let typed = PlanBuilder::new(4, 4)
            .fill(rect(3, 0, 2, 1), [0, 0, 0])
            .emit(0);
        let source = parse_source("weft 1\ncanvas 4 4\nfill 3 0 2 1 #000000\nemit 0\n").unwrap();
        let limits = Limits::default();
        assert_eq!(typed.clone().into_plan(), source);
        assert!(matches!(typed.finish(&limits), Err(PlanError::OutOfBounds)));
        assert!(matches!(
            source.validate(&limits),
            Err(PlanError::OutOfBounds)
        ));
    }

    #[test]
    fn reserve_rejects_capacity_overflow() {
        let mut typed = PlanBuilder::new(1, 1);
        assert_eq!(
            typed.try_reserve_exact(usize::MAX),
            Err(PlanError::Allocation)
        );
    }
}
