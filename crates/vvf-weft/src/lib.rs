//! WEFT — Windowed Execution and Frame Transformations (VVF-WEFT-001).
//!
//! The reconstruction IR and executors for VVF field programmes:
//!
//! - [`ir`]: WEFT-I, typed reconstruction work units over regions and spans;
//! - [`validate`]: untrusted-input validation, exclusive coverage, limits;
//! - [`lift`]: VVF field programme → WEFT-I (semantic lifting);
//! - [`reference`]: WEFT-REF, the authoritative scalar executor (path B);
//! - [`passes`]: ablatable WEFT-I optimisation passes;
//! - [`cpu`]: WEFT-E lowering and the CPU executor (path C);
//! - [`direct`]: the fused one-scan compile route to WEFT-E (path C's fast route);
//! - [`text`]: WEFT-S, the human-readable form.
//!
//! Path A is VVF's per-pixel decoder (carry off). Path D is VVF's default
//! decoder: WEFT frame carry written directly against the field programme
//! (`vvf_decoder::Decoder::stream_sequence`), which the tiled decoder runs
//! for every programme brick. Gate G14 found D faster than C by 1.19–1.80×,
//! so this crate is the specification, reference oracle and research
//! executor, and D is the production path (VVF-WEFT-001 §7–§8). The `weft`
//! tool (`apps/weft`) compares all four paths.
#![forbid(unsafe_code)]

pub mod cpu;
pub mod direct;
pub mod ir;
pub mod lift;
pub mod passes;
pub mod reference;
pub mod text;
pub mod validate;

pub use validate::{Error, Limits, Valid};

use std::time::{Duration, Instant};

/// Compile-stage timings and sizes for path C (all part of decode cost).
#[derive(Clone, Debug, Default)]
pub struct CompileReport {
    pub lifted_rwus: usize,
    pub lift_time: Duration,
    pub passes: passes::PassReport,
    pub optimised_rwus: usize,
    pub lower_time: Duration,
    pub actions: usize,
    pub action_kinds: [usize; 4],
    pub plan_bytes: usize,
}

impl CompileReport {
    pub fn total(&self) -> Duration {
        self.lift_time
            + self.passes.steps.iter().map(|s| s.2).sum::<Duration>()
            + self.passes.validate_time
            + self.lower_time
    }
}

/// Lift, optimise and lower a field-only VVF scene into a WEFT-E plan.
pub fn compile_scene(
    scene: &vvf_core::Scene,
    vvf_limits: &vvf_core::Limits,
    limits: &Limits,
    set: passes::PassSet,
) -> Result<(cpu::Plan, CompileReport), Error> {
    let mut report = CompileReport::default();
    let t = Instant::now();
    let lifted = lift::lift_scene(scene, vvf_limits, limits)?;
    report.lift_time = t.elapsed();
    report.lifted_rwus = lifted.shape().rwus;
    let (optimised, pass_report) = passes::run(lifted, set, limits)?;
    report.passes = pass_report;
    report.optimised_rwus = optimised.shape().rwus;
    let t = Instant::now();
    let plan = cpu::lower(optimised);
    report.lower_time = t.elapsed();
    report.actions = plan.actions();
    report.action_kinds = plan.kinds();
    report.plan_bytes = plan.bytes();
    Ok((plan, report))
}

/// Fused route: compile an owned field-only scene straight to WEFT-E.
pub fn compile_scene_direct(
    scene: vvf_core::Scene,
    vvf_limits: &vvf_core::Limits,
) -> Result<cpu::Plan, Error> {
    if !scene.is_field_only() {
        return Err(Error::NotLiftable(
            "scene transforms (gain, modulation or motion)",
        ));
    }
    direct::compile(scene.field, vvf_limits)
}
