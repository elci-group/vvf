// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Deterministic, bounded candidate fitting and byte-cost gate planning.
#![forbid(unsafe_code)]
//!
//! The dynamic programme finds the cheapest partition among generated constant,
//! endpoint-linear, greedy piecewise-linear and raw candidates. Piecewise
//! fitting is opt-in (`CompileOptions::piecewise`, CLI `--piecewise`): on
//! camera footage it was most of the planner's time and covered about none
//! of the samples. Before that search, a timeline that one constant or one
//! linear gate represents exactly, and whose cost no other partition can
//! beat, is emitted directly. It does not claim a global optimum over all
//! possible quantised coefficients. Each fitted candidate is checked using
//! the decoder's integer arithmetic before selection.

use vvf_core::{
    interpolate_rgb, Error, Gate, GateKind, Limits, Modulation, ModulationCurve, Programme, Rgb,
    Scene, Video, NO_MODULATION,
};

mod curve_fit;
mod curve_opt;
mod gain_opt;
#[cfg(feature = "mesut")]
mod mesut_backend;
mod motion;

pub mod cidm;
pub mod coded;
pub mod contest;
pub mod advisor;
pub mod experts;
pub mod hdls;
pub mod hdls_scoped;
pub mod hdls_source;
pub mod property_video;
pub mod regional_gain_opt;
pub mod ssp;
pub mod temporal;
pub mod tiled;
pub mod zoned;

#[cfg(test)]
mod modulation_reference;
#[cfg(test)]
mod planner_reference;

/// Compiler controls. `max_error` bounds the absolute error of every channel.
#[derive(Clone, Debug)]
pub struct CompileOptions {
    pub max_error: u8,
    pub max_segment_frames: usize,
    /// Cumulative fitting work units across the entire compilation.
    pub max_work: usize,
    /// What the planner minimises per pixel (VVF-TD-004 Phase 2).
    pub gate_costs: GateCosts,
    /// Search for greedy piecewise-linear gates. Off by default: the search
    /// dominated planner time and, under version 13 prices, the gates it
    /// found covered about none of the samples. The wire format still
    /// decodes piecewise gates; this only decides whether the planner tries
    /// to emit them.
    pub piecewise: bool,
}

impl Default for CompileOptions {
    fn default() -> Self {
        Self {
            max_error: 0,
            max_segment_frames: 64,
            max_work: 100_000_000,
            gate_costs: GateCosts::FIXED_WIDTH,
            piecewise: false,
        }
    }
}

/// The per-pixel planner's cost of each gate, in any integer unit: a
/// constant, a linear gate, a raw gate of `len` samples
/// (`raw_base + raw_per_sample · len`) and a piecewise gate of `k` knots
/// (`piecewise_base + piecewise_per_knot · k`). The planner chooses the
/// partition of least total cost, so only the ratios matter.
///
/// The planner's pruning is exact for every model that `validate` accepts:
/// a constant costs no more than a linear gate or a one-sample raw gate, and
/// a linear gate no more than any piecewise gate (three knots or more).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateCosts {
    pub constant: usize,
    pub linear: usize,
    pub raw_base: usize,
    pub raw_per_sample: usize,
    pub piecewise_base: usize,
    pub piecewise_per_knot: usize,
}

impl GateCosts {
    /// Bytes in the fixed-width layouts of versions 1–12 (the default).
    pub const FIXED_WIDTH: Self = Self {
        constant: 12,
        linear: 15,
        raw_base: 16,
        raw_per_sample: 3,
        piecewise_base: 16,
        piecewise_per_knot: 7,
    };

    /// Gates priced high against samples, in 1/256 bit: a constant costs
    /// 16 bits, a raw sample 1 bit. Under version 13 programme coding, where
    /// the gate structure is coded without neighbour context but samples
    /// are spatially predicted, this regime suits near-static content: a
    /// pixel becomes one constant or one raw gate instead of several
    /// constants split at noise. Measured, not derived (VVF-TD-004 Phase 2).
    pub const GATE_SPARSE: Self = Self {
        constant: 4096,
        linear: 6144,
        raw_base: 3840,
        raw_per_sample: 256,
        piecewise_base: 6144,
        piecewise_per_knot: 512,
    };

    /// Largest accepted value of any field, so sums over a timeline cannot
    /// overflow.
    pub const MAX_COST: usize = 1 << 32;

    pub fn validate(&self) -> Result<(), Error> {
        let fields = [
            self.constant,
            self.linear,
            self.raw_base,
            self.raw_per_sample,
            self.piecewise_base,
            self.piecewise_per_knot,
        ];
        if fields.iter().any(|&value| value > Self::MAX_COST)
            || self.constant == 0
            || self.raw_per_sample == 0
            || self.piecewise_per_knot == 0
            || self.constant > self.linear
            || self.constant > self.raw_base + self.raw_per_sample
            || self.linear > self.piecewise_min()
        {
            return Err(Error::Invalid("gate costs"));
        }
        Ok(())
    }

    fn raw(&self, len: usize) -> Result<usize, Error> {
        len.checked_mul(self.raw_per_sample)
            .and_then(|cost| cost.checked_add(self.raw_base))
            .ok_or(Error::Limit("gate cost"))
    }

    fn piecewise(&self, knots: usize) -> Result<usize, Error> {
        knots
            .checked_mul(self.piecewise_per_knot)
            .and_then(|cost| cost.checked_add(self.piecewise_base))
            .ok_or(Error::Limit("piecewise cost"))
    }

    /// The cheapest piecewise gate: three knots.
    fn piecewise_min(&self) -> usize {
        self.piecewise_base
            .saturating_add(self.piecewise_per_knot.saturating_mul(3))
    }

    /// The most knots whose piecewise gate still costs at most
    /// `maximum_cost`, within the knot limit.
    fn knot_cap(&self, maximum_cost: usize, limits: &Limits) -> usize {
        limits
            .max_knots
            .min(maximum_cost.saturating_sub(self.piecewise_base) / self.piecewise_per_knot)
    }
}

/// Independently disable optional storage and motion experiments.
#[derive(Clone, Debug)]
pub struct SceneCompileOptions {
    pub pixels: CompileOptions,
    pub motion_cache: bool,
    pub shared_functions: bool,
    pub subspacing: bool,
    /// Attempt exact rectangular SS-R region candidates (version 14);
    /// ignored whenever `subspacing` is off.
    pub regions: bool,
    /// Attempt exact regional gain groups and joint gain-plus-offset fits
    /// (version 16); ignored whenever `gain_curves` is off.
    pub regional_gain: bool,
    /// Maximum differential modulation depth: 0 disables modulation, 1
    /// permits flat shared curves, and 2 permits one differential parent.
    pub max_break_diff_depth: u8,
    /// Attempt an exact, full-file-smaller modulation-curve representation.
    pub curve_fitting: bool,
    /// Attempt an exact, global per-channel RGB gain representation.
    pub gain_curves: bool,
    /// Attempt exact scene colour-space contraction (DCSS, version 6).
    pub dcss: bool,
    /// Attempt exact scene-scope null reference omission (version 6).
    pub null_classing: bool,
}

impl Default for SceneCompileOptions {
    fn default() -> Self {
        Self {
            pixels: CompileOptions::default(),
            motion_cache: true,
            shared_functions: true,
            subspacing: true,
            regions: true,
            regional_gain: true,
            max_break_diff_depth: 2,
            curve_fitting: true,
            gain_curves: true,
            dcss: true,
            null_classing: true,
        }
    }
}

/// Work units a planner thread charges locally before publishing them to the
/// shared counter, and between cancellation checks (VVF-DTS-001 P1). The
/// planner charges about 60,000 times per pixel; synchronising on every
/// charge made Mesut planning slower with every worker added.
const WORK_PUBLISH: usize = 1 << 16;

struct Work {
    remaining: usize,
    /// The budget shared by the threads planning one programme. Threads
    /// publish `pending` into it in batches: the total published can only
    /// exceed the budget when the total charged does, which is exactly when
    /// a serial plan exhausts it, so success never depends on the threads.
    shared: Option<std::sync::Arc<std::sync::atomic::AtomicUsize>>,
    pending: usize,
    /// Everything this account has charged: a pixel's work is the
    /// difference across its plan (VVF-BB P1 replays it for twins).
    charged: usize,
    #[cfg(feature = "mesut")]
    cancellation: Option<vvf_execution::CancellationToken>,
}

impl Work {
    fn new(remaining: usize) -> Self {
        Self {
            remaining,
            shared: None,
            pending: 0,
            charged: 0,
            #[cfg(feature = "mesut")]
            cancellation: None,
        }
    }

    /// A planner thread's account against `shared`. Call [`Work::publish`]
    /// when the thread is done.
    fn sharing(shared: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
        Self {
            remaining: 0,
            shared: Some(shared),
            pending: 0,
            charged: 0,
            #[cfg(feature = "mesut")]
            cancellation: None,
        }
    }

    fn charge(&mut self, amount: usize) -> Result<(), Error> {
        self.charged = self.charged.saturating_add(amount);
        if self.shared.is_some() {
            self.pending = self
                .pending
                .checked_add(amount)
                .ok_or(Error::Limit("compiler work"))?;
            if self.pending >= WORK_PUBLISH {
                self.publish()?;
            }
            return Ok(());
        }
        #[cfg(feature = "mesut")]
        self.check_cancelled()?;
        self.remaining = self
            .remaining
            .checked_sub(amount)
            .ok_or(Error::Limit("compiler work"))?;
        Ok(())
    }

    /// Moves what this thread charged into the shared budget.
    fn publish(&mut self) -> Result<(), Error> {
        #[cfg(feature = "mesut")]
        self.check_cancelled()?;
        if let Some(shared) = &self.shared {
            use std::sync::atomic::Ordering;
            let amount = std::mem::take(&mut self.pending);
            let mut left = shared.load(Ordering::Relaxed);
            loop {
                let next = left
                    .checked_sub(amount)
                    .ok_or(Error::Limit("compiler work"))?;
                match shared.compare_exchange_weak(left, next, Ordering::Relaxed, Ordering::Relaxed)
                {
                    Ok(_) => break,
                    Err(current) => left = current,
                }
            }
        }
        Ok(())
    }

    #[cfg(feature = "mesut")]
    fn check_cancelled(&self) -> Result<(), Error> {
        if self
            .cancellation
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
        {
            return Err(Error::Limit("Mesut compute task cancelled or failed"));
        }
        Ok(())
    }
}

/// Spare tiled-brick workers that a large per-pixel plan may borrow
/// (VVF-DTS-001 P2).
///
/// When a tiled pass has fewer bricks left than workers, or memory admits
/// fewer bricks than workers, the idle workers are offered here. A plan
/// that is large enough splits its pixels into chunks that the borrowed
/// threads claim. Pixels are planned independently, and each pixel's
/// result is checked in pixel order against what the serial planner would
/// have had left, so the programme, and every success or `Limit` failure,
/// is the serial planner's whatever the number of helpers.
pub mod helpers {
    use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
    use std::sync::OnceLock;

    static OFFERED: AtomicUsize = AtomicUsize::new(0);
    static TAKEN: AtomicUsize = AtomicUsize::new(0);
    static CALLS: AtomicU64 = AtomicU64::new(0);
    static THREADS: AtomicU64 = AtomicU64::new(0);
    static LATE: AtomicBool = AtomicBool::new(true);
    static LATE_THREADS: AtomicU64 = AtomicU64::new(0);
    static RESERVED: AtomicUsize = AtomicUsize::new(0);

    /// Pixels per claimed chunk.
    pub(crate) const CHUNK: usize = 64;
    /// Plans with fewer samples than this stay on one thread.
    pub(crate) const MIN_SAMPLES: usize = 1 << 20;

    /// `VVF_NO_BRICK_HELP` disables helping, for ablation.
    fn disabled() -> bool {
        static DISABLED: OnceLock<bool> = OnceLock::new();
        *DISABLED.get_or_init(|| std::env::var_os("VVF_NO_BRICK_HELP").is_some())
    }

    /// Offers `threads` idle workers to planners from now on, replacing the
    /// previous offer. Threads already borrowed finish their plan.
    pub fn offer(threads: usize) {
        OFFERED.store(if disabled() { 0 } else { threads }, Ordering::Relaxed);
    }

    /// Planner calls that borrowed helpers, and helper threads they ran,
    /// since the last call.
    pub fn take_stats() -> (u64, u64) {
        (
            CALLS.swap(0, Ordering::Relaxed),
            THREADS.swap(0, Ordering::Relaxed),
        )
    }

    /// VVF-TAIL-001 T2: whether a plan already running recruits workers
    /// offered after it started (on by default). Off, helpers join a plan
    /// only when it starts, as in VVF-DTS-001 P2. Joining never changes the
    /// programme: chunks are claimed and admitted in pixel order either way.
    pub fn set_late_join(on: bool) {
        LATE.store(on, Ordering::Relaxed);
    }

    pub(crate) fn late_join() -> bool {
        LATE.load(Ordering::Relaxed) && !disabled()
    }

    /// Helper threads that joined plans already running, since the last call.
    pub fn take_late_stats() -> u64 {
        LATE_THREADS.swap(0, Ordering::Relaxed)
    }

    pub(crate) fn count_late(threads: usize) {
        LATE_THREADS.fetch_add(threads as u64, Ordering::Relaxed);
    }

    /// Workers offered and neither borrowed nor reserved.
    pub fn free() -> usize {
        OFFERED
            .load(Ordering::Relaxed)
            .saturating_sub(TAKEN.load(Ordering::Relaxed))
            .saturating_sub(RESERVED.load(Ordering::Relaxed))
    }

    /// Sets aside `threads` of the offered workers for other work, such as
    /// the next span's first pass running in this pass's tail
    /// (VVF-TAIL-001 T3); planners cannot borrow them until it is reset.
    pub fn reserve_threads(threads: usize) {
        RESERVED.store(threads, Ordering::Relaxed);
    }

    /// Whether the plan is large enough to borrow useful helper threads.
    pub fn eligible(pixels: usize, frames: usize) -> bool {
        wanted(pixels, frames) > 0
    }

    /// How many helpers a plan of `pixels` × `frames` samples can use.
    pub(crate) fn wanted(pixels: usize, frames: usize) -> usize {
        if pixels.saturating_mul(frames) < MIN_SAMPLES {
            0
        } else {
            pixels.div_ceil(CHUNK).saturating_sub(1)
        }
    }

    /// Borrowed helpers, returned on drop. Besides planners, the tiled
    /// encoder borrows them for work that fills a pass's tail.
    pub struct Permit(usize);

    impl Permit {
        /// Borrows up to `want` offered workers (possibly none).
        pub fn take(want: usize) -> Self {
            if want == 0 {
                return Self(0);
            }
            let mut taken = TAKEN.load(Ordering::Relaxed);
            loop {
                let free = OFFERED
                    .load(Ordering::Relaxed)
                    .saturating_sub(taken)
                    .saturating_sub(RESERVED.load(Ordering::Relaxed));
                let count = free.min(want);
                if count == 0 {
                    return Self(0);
                }
                match TAKEN.compare_exchange_weak(
                    taken,
                    taken + count,
                    Ordering::Relaxed,
                    Ordering::Relaxed,
                ) {
                    Ok(_) => {
                        CALLS.fetch_add(1, Ordering::Relaxed);
                        THREADS.fetch_add(count as u64, Ordering::Relaxed);
                        return Self(count);
                    }
                    Err(current) => taken = current,
                }
            }
        }

        pub fn count(&self) -> usize {
            self.0
        }

        /// A permit for exactly `threads` helpers, whatever is offered.
        #[cfg(test)]
        pub(crate) fn forced(threads: usize) -> Self {
            TAKEN.fetch_add(threads, Ordering::Relaxed);
            Self(threads)
        }
    }

    impl Drop for Permit {
        fn drop(&mut self) {
            if self.0 > 0 {
                TAKEN.fetch_sub(self.0, Ordering::Relaxed);
            }
        }
    }
}

/// Planner profile (`--features planner-profile`): what one pixel's plan
/// spends its time and work on. Compiled out otherwise. Each plan counts
/// locally and adds its totals once, so the counting barely perturbs the
/// planner it measures.
#[cfg(feature = "planner-profile")]
pub mod planner_profile {
    use std::sync::atomic::{AtomicU64, Ordering};
    macro_rules! counters {
        ($($name:ident),* $(,)?) => {
            /// One plan's counts.
            #[derive(Default)]
            #[allow(non_snake_case)]
            pub(crate) struct Local { $(pub(crate) $name: u64,)* }
            pub(crate) mod totals { use std::sync::atomic::AtomicU64; $(pub static $name: AtomicU64 = AtomicU64::new(0);)* }
            impl Local {
                pub(crate) fn flush(&self) {
                    $(totals::$name.fetch_add(self.$name, Ordering::Relaxed);)*
                }
            }
            /// Every counter since the last call, by name.
            pub fn take() -> Vec<(&'static str, u64)> {
                vec![$((stringify!($name), totals::$name.swap(0, Ordering::Relaxed)),)*]
            }
        };
    }
    counters!(
        plans,
        samples,
        work,
        ns_prep,
        ns_search,
        ns_rebuild,
        starts,
        starts_static_fast,
        end_iters,
        break_knot_bound,
        constant_run,
        constant_tests,
        constant_fits,
        linear_skip_cost,
        linear_skip_knots,
        linear_tests,
        linear_samples,
        linear_fits,
        piecewise_tries,
        piecewise_fits,
        piecewise_ns,
        piecewise_work,
        short_skip,
        win_constant,
        win_linear,
        win_piecewise,
        win_raw,
        len_constant,
        len_linear,
        len_piecewise,
        len_raw,
        pw_iters,
        pw_fail_cost,
        pw_fail_cap,
        pw_fail_first,
        pw_needed_at_start,
    );
    /// Adds to a counter outside a plan's local counts (the fitter).
    pub(crate) fn bump(counter: &AtomicU64, by: u64) {
        counter.fetch_add(by, Ordering::Relaxed);
    }
    #[allow(dead_code)]
    fn _unused(_: &AtomicU64) {}
}

/// Runs its statements only in a planner-profile build.
macro_rules! profile {
    ($($t:tt)*) => {
        #[cfg(feature = "planner-profile")]
        {
            $($t)*
        }
    };
}

/// VVF-BB P1: exact plan reuse for timeline twins. Two pixels whose
/// timelines differ by a constant colour offset (`S(q, t) = S(p, t) + D`)
/// get the same lossless plan shifted by `D`: the planner sees samples only
/// through equality, differences and tolerance tests. A plan large enough
/// for the chunked planner groups its non-static pixels by timeline shape
/// (`S(t) − S(0)`, hashed and then compared in full), plans one pixel per
/// group, and gives the others its gates shifted. Each reused pixel is
/// charged the work its group's head was charged, and admitted in pixel
/// order against the serial budgets, so the programme, the work left and
/// every `Limit` failure are the serial ones.
pub mod plan_reuse {
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

    static ENABLED: AtomicBool = AtomicBool::new(true);
    static PLANNED: AtomicU64 = AtomicU64::new(0);
    static REUSED: AtomicU64 = AtomicU64::new(0);

    /// Turns reuse on or off for the process (`--no-plan-reuse`).
    pub fn set_enabled(on: bool) {
        ENABLED.store(on, Ordering::Relaxed);
    }

    /// Whether a plan under `options` reuses twins: lossless only, where
    /// the offset invariance was measured.
    pub(crate) fn applies(options: &super::CompileOptions) -> bool {
        ENABLED.load(Ordering::Relaxed) && options.max_error == 0
    }

    pub(crate) fn count(planned: usize, reused: usize) {
        PLANNED.fetch_add(planned as u64, Ordering::Relaxed);
        REUSED.fetch_add(reused as u64, Ordering::Relaxed);
    }

    /// Pixels planned and pixels given a twin's plan, since the last call.
    pub fn take_stats() -> (u64, u64) {
        (
            PLANNED.swap(0, Ordering::Relaxed),
            REUSED.swap(0, Ordering::Relaxed),
        )
    }
}

/// `gates` with every colour shifted by `by`, or `None` if a value would
/// leave 0–255.
fn shift_gates(gates: &[Gate], by: [i16; 3]) -> Option<Vec<Gate>> {
    let shift = |v: Rgb| -> Option<Rgb> {
        Some([
            u8::try_from(i16::from(v[0]) + by[0]).ok()?,
            u8::try_from(i16::from(v[1]) + by[1]).ok()?,
            u8::try_from(i16::from(v[2]) + by[2]).ok()?,
        ])
    };
    gates
        .iter()
        .map(|gate| {
            Some(Gate {
                start: gate.start,
                end: gate.end,
                reference: shift(gate.reference)?,
                kind: match &gate.kind {
                    GateKind::Constant => GateKind::Constant,
                    GateKind::Linear { end } => GateKind::Linear { end: shift(*end)? },
                    GateKind::PiecewiseLinear { knots } => GateKind::PiecewiseLinear {
                        knots: knots
                            .iter()
                            .map(|(t, v)| Some((*t, shift(*v)?)))
                            .collect::<Option<_>>()?,
                    },
                    GateKind::Raw { samples } => GateKind::Raw {
                        samples: samples.iter().map(|v| shift(*v)).collect::<Option<_>>()?,
                    },
                },
            })
        })
        .collect()
}

#[derive(Clone)]
enum Model {
    Constant,
    Linear(Rgb),
    Piecewise(Vec<(u32, Rgb)>),
    Raw,
}

struct Choice {
    end: usize,
    reference: Rgb,
    model: Model,
}

/// A whole timeline that one gate represents exactly, when that gate is a
/// cheapest partition. Returns `None` when the search still has to run.
///
/// A constant is the cheapest single gate (`GateCosts::validate`), and every
/// gate costs at least that much, so one constant over the whole timeline is
/// strictly cheaper than two or more gates. A linear gate is cheapest when a
/// constant does not fit, the timeline fits in one segment, its cost is
/// strictly below two gates, and it does not cost more than storing the
/// samples raw. An equal cost with two constants stays in the search: on
/// that tie the search keeps the constant partition. Piecewise cannot beat
/// the linear gate, because a linear gate costs no more than the cheapest
/// piecewise gate.
///
/// A prefix, a constant run, or the farthest exact line is not committed.
/// Extending a line can split a cheaper suffix, and a cut inside a constant
/// run can beat a cut only on the run's boundary. Those timelines stay in
/// the search (`farthest_exact_line_loses_to_a_shorter_cut`).
fn distill_timeline(
    samples: &[Rgb],
    options: &CompileOptions,
    work: &mut Work,
) -> Result<Option<Choice>, Error> {
    let n = samples.len();
    if n == 0 || n > options.max_segment_frames {
        return Ok(None);
    }
    let mut stats = SectionStats::default();
    for &sample in samples {
        stats.push(sample);
    }
    work.charge(n)?;
    let reference = stats.mean();
    if stats.constant_fits(reference, options.max_error) {
        return Ok(Some(Choice {
            end: n,
            reference,
            model: Model::Constant,
        }));
    }
    if n < 2 {
        return Ok(None);
    }
    let linear = options.gate_costs.linear;
    let two_gates = options
        .gate_costs
        .constant
        .checked_mul(2)
        .ok_or(Error::Limit("compiler total cost"))?;
    let raw = options.gate_costs.raw(n)?;
    if linear >= two_gates || linear > raw {
        return Ok(None);
    }
    if !linear_fits(samples, options.max_error, work)? {
        return Ok(None);
    }
    Ok(Some(Choice {
        end: n,
        reference: samples[0],
        model: Model::Linear(samples[n - 1]),
    }))
}

/// Compile each pixel independently. Segment boundaries are integer ticks and
/// are never forced to match neighbouring pixel schedules.
pub fn compile(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
) -> Result<Programme, Error> {
    let mut work = Work::new(options.max_work.min(limits.max_work));
    compile_pixels(video, options, limits, &mut work)
}

/// Compile with cooperative cancellation checked throughout candidate fitting.
#[cfg(feature = "mesut")]
pub fn compile_cancellable(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    cancellation: vvf_execution::CancellationToken,
) -> Result<Programme, Error> {
    let mut work = Work::new(options.max_work.min(limits.max_work));
    work.cancellation = Some(cancellation);
    compile_pixels(video, options, limits, &mut work)
}

fn compile_pixels(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Programme, Error> {
    #[cfg(feature = "mesut")]
    {
        video.validate(limits)?;
        if options.max_segment_frames == 0 {
            return Err(Error::Invalid("zero maximum segment length"));
        }
        return mesut_backend::compile(video, options, limits, work);
    }
    #[cfg(not(feature = "mesut"))]
    compile_pixels_serial(video, options, limits, work)
}

#[cfg_attr(feature = "mesut", allow(dead_code))]
fn compile_pixels_serial(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Programme, Error> {
    video.validate(limits)?;
    if options.max_segment_frames == 0 {
        return Err(Error::Invalid("zero maximum segment length"));
    }
    let frame_count =
        u32::try_from(video.frames.len()).map_err(|_| Error::Limit("compiler frame count"))?;
    let pixel_count = video.frames[0].len();
    work.charge(
        pixel_count
            .checked_mul(video.frames.len())
            .ok_or(Error::Limit("compiler source work"))?,
    )?;
    let wanted = helpers::wanted(pixel_count, video.frames.len());
    let permit = helpers::Permit::take(wanted);
    // A plan large enough for helpers takes the chunked path even with none
    // yet, so that workers freed while it runs can join (VVF-TAIL-001 T2).
    // Lossless plans of any size take it to reuse twins' plans (VVF-BB P1).
    if permit.count() > 0 || (wanted > 0 && helpers::late_join()) || plan_reuse::applies(options) {
        let pixels = plan_pixels_helped(video, options, limits, work, permit)?;
        let programme = Programme {
            width: video.width,
            height: video.height,
            timebase_num: video.timebase_num,
            timebase_den: video.timebase_den,
            frame_count,
            pixels,
        };
        programme.validate(limits)?;
        return Ok(programme);
    }
    drop(permit);
    let mut pixels = Vec::new();
    reserve(&mut pixels, pixel_count, limits)?;
    let mut timeline = Vec::new();
    reserve(&mut timeline, video.frames.len(), limits)?;
    let mut scratch = PlanScratch::default();
    let mut total_gates = 0usize;
    let mut total_knots = 0usize;
    let mut programme_bytes = pixel_count
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .ok_or(Error::Limit("compiler allocation"))?;
    for pixel in 0..pixel_count {
        timeline.clear();
        timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
        let output_budget = limits
            .max_output_bytes
            .checked_sub(programme_bytes)
            .ok_or(Error::Limit("compiler programme allocation"))?;
        let (gates, gate_bytes) = plan_pixel_reusing(
            &mut scratch,
            &timeline,
            options,
            limits,
            work,
            output_budget,
            limits.max_gates - total_gates,
            limits.max_knots - total_knots,
        )?;
        programme_bytes = programme_bytes
            .checked_add(gate_bytes)
            .ok_or(Error::Limit("compiler programme allocation"))?;
        total_gates = total_gates
            .checked_add(gates.len())
            .ok_or(Error::Limit("compiler gate count"))?;
        if total_gates > limits.max_gates {
            return Err(Error::Limit("compiler gate count"));
        }
        for gate in &gates {
            if let GateKind::PiecewiseLinear { knots } = &gate.kind {
                total_knots = total_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("compiler knot count"))?;
                if total_knots > limits.max_knots {
                    return Err(Error::Limit("compiler knot count"));
                }
            }
        }
        pixels.push(gates);
    }
    let programme = Programme {
        width: video.width,
        height: video.height,
        timebase_num: video.timebase_num,
        timebase_den: video.timebase_den,
        frame_count,
        pixels,
    };
    programme.validate(limits)?;
    Ok(programme)
}

/// Plans `video`'s pixels on the calling thread and `helpers` borrowed ones
/// (VVF-DTS-001 P2). Threads claim chunks of [`helpers::CHUNK`] pixels in
/// order. Every pixel is planned against the budgets left before any pixel
/// is admitted, then admitted in pixel order against what the serial planner
/// would have had left. A pixel's plan fails exactly when its final gate,
/// knot or byte count exceeds its budget, and work fails exactly when the
/// total charged exceeds it, so the result is the serial result and a
/// `Limit` failure is a serial `Limit` failure.
///
/// With [`plan_reuse`], only the first pixel of each timeline shape is
/// planned; its twins are admitted with its gates shifted and its work
/// charged again, which keeps every one of those properties.
#[cfg_attr(feature = "mesut", allow(dead_code))]
fn plan_pixels_helped(
    video: &Video,
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
    permit: helpers::Permit,
) -> Result<Vec<Vec<Gate>>, Error> {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    /// A planned pixel: its gates, their bytes and the work its plan took.
    type Planned = Result<Vec<(Vec<Gate>, usize, usize)>, Error>;
    const PLANNED: u32 = u32::MAX;
    let frames = video.frames.len();
    let pixel_count = video.frames[0].len();
    let base = pixel_count
        .checked_mul(std::mem::size_of::<Vec<Gate>>())
        .ok_or(Error::Limit("compiler allocation"))?;
    let output_budget = limits
        .max_output_bytes
        .checked_sub(base)
        .ok_or(Error::Limit("compiler programme allocation"))?;

    // Twins (VVF-BB P1): each non-static pixel whose timeline shape an
    // earlier pixel has is given that pixel's index; the rest are planned.
    let reuse = plan_reuse::applies(options) && u32::try_from(pixel_count).is_ok();
    let mut twin: Vec<u32> = Vec::new();
    let mut order: Vec<usize> = Vec::new();
    if reuse {
        use std::hash::{Hash, Hasher};
        reserve(&mut twin, pixel_count, limits)?;
        reserve(&mut order, pixel_count, limits)?;
        let shape = |p: usize, t: usize| -> [i16; 3] {
            let (v, first) = (video.frames[t][p], video.frames[0][p]);
            [
                i16::from(v[0]) - i16::from(first[0]),
                i16::from(v[1]) - i16::from(first[1]),
                i16::from(v[2]) - i16::from(first[2]),
            ]
        };
        let mut heads: std::collections::HashMap<u64, Vec<u32>> = std::collections::HashMap::new();
        heads
            .try_reserve(pixel_count / 4)
            .map_err(|_| Error::Limit("compiler allocation"))?;
        for p in 0..pixel_count {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            let mut moving = false;
            for t in 1..frames {
                let d = shape(p, t);
                moving |= d != [0, 0, 0];
                d.hash(&mut hasher);
            }
            // Static timelines take the planner's one-gate fast path.
            if !moving {
                twin.push(PLANNED);
                order.push(p);
                continue;
            }
            let candidates = heads.entry(hasher.finish()).or_default();
            match candidates
                .iter()
                .copied()
                .find(|&h| (1..frames).all(|t| shape(h as usize, t) == shape(p, t)))
            {
                Some(head) => twin.push(head),
                None => {
                    candidates.push(p as u32);
                    twin.push(PLANNED);
                    order.push(p);
                }
            }
        }
    }
    let planned_count = if reuse { order.len() } else { pixel_count };
    let at = |i: usize| if reuse { order[i] } else { i };

    let chunks = planned_count.div_ceil(helpers::CHUNK);
    let mut slots: Vec<Mutex<Option<Planned>>> = Vec::new();
    reserve(&mut slots, chunks, limits)?;
    slots.resize_with(chunks, || Mutex::new(None));
    let next = AtomicUsize::new(0);
    let stop = AtomicBool::new(false);
    let shared = Arc::new(AtomicUsize::new(work.remaining));
    // Chunks are claimed in order, so every chunk before a failed one is
    // still planned in full.
    let claim = || {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let chunk = next.fetch_add(1, Ordering::Relaxed);
        (chunk < chunks).then_some(chunk)
    };
    let plan_chunk =
        |chunk: usize, local: &mut Work, scratch: &mut PlanScratch, timeline: &mut Vec<Rgb>| {
            let start = chunk * helpers::CHUNK;
            let end = (start + helpers::CHUNK).min(planned_count);
            let mut planned = Vec::new();
            let result: Planned = reserve(&mut planned, end - start, limits).and_then(|()| {
                for index in start..end {
                    let pixel = at(index);
                    timeline.clear();
                    timeline.extend(video.frames.iter().map(|frame| frame[pixel]));
                    let before = local.charged;
                    let (gates, bytes) = plan_pixel_reusing(
                        scratch,
                        timeline,
                        options,
                        limits,
                        local,
                        output_budget,
                        limits.max_gates,
                        limits.max_knots,
                    )?;
                    planned.push((gates, bytes, local.charged - before));
                }
                Ok(planned)
            });
            if result.is_err() {
                stop.store(true, Ordering::Relaxed);
            }
            *slots[chunk].lock().unwrap_or_else(|e| e.into_inner()) = Some(result);
        };
    let helper = || -> Result<(), Error> {
        let mut local = Work::sharing(shared.clone());
        let mut scratch = PlanScratch::default();
        let mut timeline = Vec::new();
        reserve(&mut timeline, frames, limits)?;
        while let Some(chunk) = claim() {
            plan_chunk(chunk, &mut local, &mut scratch, &mut timeline);
        }
        local.publish()
    };
    let late = helpers::late_join();
    let flushed: Vec<Result<(), Error>> = std::thread::scope(|scope| {
        let mut handles: Vec<_> = (0..permit.count()).map(|_| scope.spawn(&helper)).collect();
        let mut permits = vec![permit];
        // The calling thread plans too. Between its chunks it recruits
        // workers offered since the plan started, while enough chunks
        // remain unclaimed to give each new thread one.
        let own = (|| -> Result<(), Error> {
            let mut local = Work::sharing(shared.clone());
            let mut scratch = PlanScratch::default();
            let mut timeline = Vec::new();
            reserve(&mut timeline, frames, limits)?;
            while let Some(chunk) = claim() {
                plan_chunk(chunk, &mut local, &mut scratch, &mut timeline);
                if late {
                    let unclaimed = chunks.saturating_sub(next.load(Ordering::Relaxed));
                    let want = unclaimed.saturating_sub(handles.len() + 1);
                    if want > 0 && helpers::free() > 0 {
                        let joined = helpers::Permit::take(want);
                        if joined.count() > 0 {
                            helpers::count_late(joined.count());
                            for _ in 0..joined.count() {
                                handles.push(scope.spawn(&helper));
                            }
                            permits.push(joined);
                        }
                    }
                }
            }
            local.publish()
        })();
        let mut flushed = vec![own];
        for handle in handles {
            flushed.push(
                handle
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic)),
            );
        }
        drop(permits);
        flushed
    });

    // Admission, in pixel order. A twin takes its head's gates shifted, and
    // its work, bytes and counts as if it had been planned.
    let mut pixels: Vec<Vec<Gate>> = Vec::new();
    reserve(&mut pixels, pixel_count, limits)?;
    let mut head_cost: Vec<(usize, usize)> = Vec::new();
    if reuse {
        reserve(&mut head_cost, pixel_count, limits)?;
    }
    let (mut programme_bytes, mut total_gates, mut total_knots) = (base, 0usize, 0usize);
    let mut twin_work = 0usize;
    let mut reused = 0usize;
    let mut slots = slots.into_iter();
    let mut current: std::vec::IntoIter<(Vec<Gate>, usize, usize)> = Vec::new().into_iter();
    for p in 0..pixel_count {
        let head = if reuse { twin[p] } else { PLANNED };
        let (gates, gate_bytes, units) = if head == PLANNED {
            loop {
                if let Some(entry) = current.next() {
                    break entry;
                }
                let Some(slot) = slots.next() else {
                    return Err(Error::Invalid("unplanned pixel chunk"));
                };
                let Some(planned) = slot.into_inner().unwrap_or_else(|e| e.into_inner()) else {
                    // Only a thread that failed before claiming leaves a chunk.
                    flushed
                        .iter()
                        .find(|r| r.is_err())
                        .cloned()
                        .unwrap_or(Ok(()))?;
                    return Err(Error::Invalid("unplanned pixel chunk"));
                };
                current = planned?.into_iter();
            }
        } else {
            let head = head as usize;
            let (first, from) = (video.frames[0][p], video.frames[0][head]);
            let by = [
                i16::from(first[0]) - i16::from(from[0]),
                i16::from(first[1]) - i16::from(from[1]),
                i16::from(first[2]) - i16::from(from[2]),
            ];
            let (bytes, units) = head_cost[head];
            match shift_gates(&pixels[head], by) {
                Some(gates) => {
                    twin_work = twin_work.saturating_add(units);
                    reused += 1;
                    (gates, bytes, units)
                }
                // Not expected for lossless plans; plan the pixel instead.
                None => {
                    let mut local = Work::sharing(shared.clone());
                    let timeline: Vec<Rgb> = video.frames.iter().map(|frame| frame[p]).collect();
                    let (gates, bytes) = plan_pixel_reusing(
                        &mut PlanScratch::default(),
                        &timeline,
                        options,
                        limits,
                        &mut local,
                        output_budget,
                        limits.max_gates,
                        limits.max_knots,
                    )?;
                    let units = local.charged;
                    local.publish()?;
                    (gates, bytes, units)
                }
            }
        };
        if reuse {
            head_cost.push((gate_bytes, units));
        }
        let knots: usize = gates
            .iter()
            .map(|gate| match &gate.kind {
                GateKind::PiecewiseLinear { knots } => knots.len(),
                _ => 0,
            })
            .sum();
        if gates.len() > limits.max_gates - total_gates {
            return Err(Error::Limit("compiler gate count"));
        }
        if knots > limits.max_knots - total_knots {
            return Err(Error::Limit("compiler knot count"));
        }
        if gate_bytes > limits.max_output_bytes - programme_bytes {
            return Err(Error::Limit("compiler programme allocation"));
        }
        programme_bytes += gate_bytes;
        total_gates += gates.len();
        total_knots += knots;
        pixels.push(gates);
    }
    for result in flushed {
        result?;
    }
    work.remaining = shared.load(Ordering::Relaxed);
    // Twins are charged what their heads were, as if they had been planned.
    work.charge(twin_work)?;
    if reuse {
        plan_reuse::count(pixel_count - reused, reused);
    }
    Ok(pixels)
}

/// Compile an independent field, then consider one exact reusable translated
/// appearance over an observed strict-majority background. Candidate search
/// has the same cumulative fitting budget as pixel compilation. An exhausted
/// optional search retains the already valid independent programme.
///
/// The motion experiment extracts at most one sprite and rejects changing
/// appearances or masks and interior disappearance; other changing pixels
/// stay in per-pixel schedules. Cache selection requires fewer complete
/// container bytes with the same dictionary setting; the emitted candidate is
/// independently parsed and decoded before selection.
pub fn compile_scene(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<Scene, Error> {
    Ok(compile_scene_stages(video, options, limits, false)?.primary)
}

/// The scene `compile_scene` selects plus, when that scene uses motion caches,
/// modulation or gain curves, the exact motion-free independent field scene
/// it was derived from. Field-only experts (zonal, temporal, property-video
/// containers) cannot represent the primary's resources, so a complete-file
/// selector needs this alternative to compare against them.
#[derive(Clone, Debug)]
pub struct SceneAlternatives {
    pub primary: Scene,
    /// `None` when `primary` is already field-only, or when retaining a second
    /// scene would exceed `limits.max_output_bytes` together with the primary.
    pub field_only: Option<Scene>,
}

/// Like `compile_scene`, but also returns the field-only baseline it already
/// computed (no second compile). Retained bytes are charged against
/// `limits.max_output_bytes`: later optional stages (curve fitting, gain
/// curves) run with that allowance reduced by the retained scene's allocation
/// bound, so under a tight allocation limit they may fall back earlier than in
/// `compile_scene`. With motion admitted those stages never run, and `primary`
/// equals `compile_scene`'s result.
pub fn compile_scene_alternatives(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
) -> Result<SceneAlternatives, Error> {
    compile_scene_stages(video, options, limits, true)
}

fn compile_scene_stages(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    retain: bool,
) -> Result<SceneAlternatives, Error> {
    let mut work = Work::new(options.pixels.max_work.min(limits.max_work));
    let (dense, field_only) = compile_scene_dense(video, options, limits, &mut work)?;
    let mut field_only = if retain { field_only } else { None };
    let mut stage_limits = *limits;
    if let Some(scene) = &field_only {
        match retained_bytes(scene, limits) {
            Some(bytes) => stage_limits.max_output_bytes -= bytes,
            None => field_only = None,
        }
    }
    let baseline = if options.curve_fitting {
        curve_fit_or_dense(video, dense, options, &stage_limits, &mut work)?
    } else {
        dense
    };
    let mut primary = if options.gain_curves {
        match gain_opt::optimise(video, &baseline, options, &stage_limits, &mut work) {
            Ok(Some(scene)) => {
                if retain && is_field_only(&baseline) {
                    field_only = Some(baseline);
                }
                scene
            }
            Ok(None) | Err(Error::Limit(_)) => baseline,
            Err(error) => return Err(error),
        }
    } else {
        baseline
    };
    if options.gain_curves && options.regional_gain {
        // The regional stage competes against the global-gain result and is
        // admitted only on a strict complete-file reduction; exhaustion
        // keeps whatever the earlier stages selected.
        let regional_baseline = primary;
        match regional_gain_opt::optimise(
            video,
            &regional_baseline,
            options,
            &stage_limits,
            &mut work,
        ) {
            Ok(Some(scene)) => {
                if retain && is_field_only(&regional_baseline) {
                    field_only = Some(regional_baseline);
                }
                primary = scene;
            }
            Ok(None) | Err(Error::Limit(_)) => primary = regional_baseline,
            Err(error) => return Err(error),
        }
    }
    if is_field_only(&primary) {
        field_only = None;
    }
    // Both scenes coexist in the result; the pair must fit the allocation cap.
    if let Some(scene) = &field_only {
        let total = scene_allocation_bound(&primary)
            .ok()
            .zip(retained_bytes(scene, limits))
            .and_then(|(primary, retained)| primary.checked_add(retained));
        if !matches!(total, Some(bytes) if bytes <= limits.max_output_bytes) {
            field_only = None;
        }
    }
    Ok(SceneAlternatives {
        primary,
        field_only,
    })
}

fn is_field_only(scene: &Scene) -> bool {
    scene.is_field_only()
}

/// Allocation bound of a retained alternative, if it fits under the cap.
fn retained_bytes(scene: &Scene, limits: &Limits) -> Option<usize> {
    scene_allocation_bound(scene)
        .ok()
        .filter(|&bytes| bytes <= limits.max_output_bytes)
}

fn curve_fit_or_dense(
    video: &Video,
    dense: Scene,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    match curve_opt::optimise(video, &dense, options, limits, work) {
        Ok(Some(scene)) => Ok(scene),
        Ok(None) | Err(Error::Limit(_)) => Ok(dense),
        Err(error) => Err(error),
    }
}

fn compile_scene_dense(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<(Scene, Option<Scene>), Error> {
    if options.max_break_diff_depth > 2 {
        return Err(Error::Invalid("maximum modulation depth exceeds two"));
    }
    let (baseline, field_only) = compile_scene_baseline(video, options, limits, work)?;
    if options.max_break_diff_depth == 0 || !baseline.motion.is_empty() {
        return Ok((baseline, field_only));
    }
    if baseline.field.pixels.iter().all(|schedule| {
        schedule.iter().all(|gate| {
            matches!(gate.kind, GateKind::Constant) && gate.reference == schedule[0].reference
        })
    }) {
        return Ok((baseline, None));
    }
    let baseline_allocation = match scene_allocation_bound(&baseline) {
        Ok(bytes) => bytes,
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    let mut optional_limits = *limits;
    let Some(optional_headroom) = limits.max_output_bytes.checked_sub(baseline_allocation) else {
        return Ok((baseline, None));
    };
    // Each optional step is individually capped at a quarter of the headroom;
    // the stage ledger additionally bounds what those steps retain together.
    let mut ledger = StageLedger::new(optional_headroom);
    optional_limits.max_output_bytes = optional_headroom / 4;
    if optional_limits.max_output_bytes == 0 {
        return Ok((baseline, None));
    }
    let modulation = match modulation_candidate(video, &optional_limits, work) {
        Ok(Some(modulation)) => modulation,
        Ok(None) | Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    let mut candidate = match modulation_scene(&baseline, modulation, video, &optional_limits, work)
    {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    if ledger.charge_scene(&candidate).is_err() {
        return Ok((baseline, None));
    }
    // The hierarchical candidate differs from the flat one only in its
    // modulation, so it is held as a modulation and swapped into `candidate`
    // when needed instead of cloning the whole per-pixel field.
    let mut hierarchical = if options.max_break_diff_depth == 2 {
        match hierarchical_modulation(&mut candidate, &optional_limits, work) {
            Ok(modulation) => modulation,
            Err(Error::Limit(_)) => return Ok((baseline, None)),
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    if let Some(modulation) = &hierarchical {
        if modulation_allocation(modulation)
            .and_then(|bytes| ledger.charge(bytes))
            .is_err()
        {
            return Ok((baseline, None));
        }
    }
    let encode_options = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    let verification_cost = match modulation_verification_work(
        &baseline,
        &mut candidate,
        hierarchical.as_mut(),
        video,
        &optional_limits,
        work,
    ) {
        Ok(cost) => cost,
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    if work.charge(verification_cost).is_err() {
        return Ok((baseline, None));
    }
    let original_size = match vvf_container::encode_scene(&baseline, &encode_options, limits) {
        // Transient: it must fit beside the retained candidates, then is freed.
        Ok(bytes) => match ledger.charge(bytes.capacity()) {
            Ok(()) => {
                ledger.release(bytes.capacity());
                bytes.len()
            }
            Err(_) => return Ok((baseline, None)),
        },
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    let candidate_bytes =
        match vvf_container::encode_scene(&candidate, &encode_options, &optional_limits) {
            Ok(bytes) => bytes,
            Err(Error::Limit(_)) => return Ok((baseline, None)),
            Err(error) => return Err(error),
        };
    if ledger.charge(candidate_bytes.capacity()).is_err() {
        return Ok((baseline, None));
    }
    let hierarchical_bytes = if let Some(modulation) = hierarchical.as_mut() {
        match with_modulation(&mut candidate, modulation, |scene| {
            vvf_container::encode_scene(scene, &encode_options, &optional_limits)
        }) {
            Ok(bytes) => {
                if ledger.charge(bytes.capacity()).is_err() {
                    return Ok((baseline, None));
                }
                Some(bytes)
            }
            Err(Error::Limit(_)) => return Ok((baseline, None)),
            Err(error) => return Err(error),
        }
    } else {
        None
    };
    // A strict full-file win is required. Equal flat/hierarchical sizes retain
    // flat curves for deterministic output and simpler decoding.
    // The losing representation is released before verification.
    let selected_bytes = match (hierarchical, hierarchical_bytes) {
        (Some(modulation), Some(bytes)) if bytes.len() < candidate_bytes.len() => {
            ledger.release(candidate_bytes.capacity());
            drop(candidate_bytes);
            candidate.modulation = Some(modulation);
            bytes
        }
        (_, unused) => {
            if let Some(bytes) = unused {
                ledger.release(bytes.capacity());
            }
            candidate_bytes
        }
    };
    let selected_scene = candidate;
    if selected_bytes.len() >= original_size {
        return Ok((baseline, None));
    }
    let decoded = match vvf_container::parse_scene(&selected_bytes, &optional_limits) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    ledger.release(selected_bytes.capacity());
    drop(selected_bytes);
    if ledger.charge_scene(&decoded).is_err() {
        return Ok((baseline, None));
    }
    let decoder = match vvf_decoder::Decoder::new_scene(decoded, optional_limits) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok((baseline, None)),
        Err(error) => return Err(error),
    };
    for (tick, expected) in video.frames.iter().enumerate() {
        let actual = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok((baseline, None)),
            Err(error) => return Err(error),
        };
        if actual != *expected {
            return Ok((baseline, None));
        }
    }
    Ok((selected_scene, Some(baseline)))
}

fn compile_scene_baseline(
    video: &Video,
    options: &SceneCompileOptions,
    limits: &Limits,
    work: &mut Work,
) -> Result<(Scene, Option<Scene>), Error> {
    let field = compile_pixels(video, &options.pixels, limits, work)?;
    let independent = Scene {
        field,
        motion: Vec::new(),
        modulation: None,
        gain: None,
        regional_gain: None,
    };

    if !options.motion_cache || limits.max_motion_caches == 0 {
        return Ok((independent, None));
    }
    // A temporally static independent field cannot benefit from adding motion
    // resources. Avoid spending the search budget on this common case.
    if independent.field.pixels.iter().all(|schedule| {
        schedule.iter().all(|gate| {
            matches!(gate.kind, GateKind::Constant) && gate.reference == schedule[0].reference
        })
    }) {
        return Ok((independent, None));
    }
    // Everything the motion stage builds (its search, the candidate, both
    // encodings, the parsed check copy and a decoded frame) coexists with the
    // independent field, so together they must fit the allocation cap. Each
    // step runs with only what the stage has left, so its own working set is
    // bounded by the remaining headroom rather than by the whole cap.
    let Some(headroom) = scene_allocation_bound(&independent)
        .ok()
        .and_then(|bytes| limits.max_output_bytes.checked_sub(bytes))
    else {
        return Ok((independent, None));
    };
    let mut ledger = StageLedger::new(headroom);
    let candidate = match motion::candidate(
        video,
        &independent.field,
        &options.pixels,
        &ledger.limits(limits),
        work,
    ) {
        Ok(Some(scene)) => scene,
        Ok(None) | Err(Error::Limit(_)) => return Ok((independent, None)),
        Err(error) => return Err(error),
    };
    if ledger.charge_scene(&candidate).is_err() {
        return Ok((independent, None));
    }
    let encoding = vvf_container::EncodeOptions {
        shared_functions: options.shared_functions,
        subspacing: options.subspacing,
        regions: options.regions,
        dcss: options.dcss,
        null_classing: options.null_classing,
    };
    // Subordinate container/decoder APIs also enforce their own limits. This
    // envelope charges all optional invocations against the shared compiler
    // budget before any encoding, parsing or decoding starts.
    let optional_work =
        match motion::verification_work(&independent, &candidate, video, limits, work) {
            Ok(amount) => amount,
            Err(Error::Limit(_)) => return Ok((independent, None)),
            Err(error) => return Err(error),
        };
    if work.charge(optional_work).is_err() {
        return Ok((independent, None));
    }
    let original_size =
        match vvf_container::encode_scene(&independent, &encoding, &ledger.limits(limits)) {
            Ok(bytes) => match ledger.charge(bytes.capacity()) {
                Ok(()) => {
                    ledger.release(bytes.capacity());
                    bytes.len()
                }
                Err(_) => return Ok((independent, None)),
            },
            Err(Error::Limit(_)) => return Ok((independent, None)),
            Err(error) => return Err(error),
        };
    let candidate_bytes =
        match vvf_container::encode_scene(&candidate, &encoding, &ledger.limits(limits)) {
            Ok(bytes) => bytes,
            Err(Error::Limit(_)) => return Ok((independent, None)),
            Err(error) => return Err(error),
        };
    if candidate_bytes.len() >= original_size {
        return Ok((independent, None));
    }
    if ledger.charge(candidate_bytes.capacity()).is_err() {
        return Ok((independent, None));
    }
    let decoded = match vvf_container::parse_scene(&candidate_bytes, &ledger.limits(limits)) {
        Ok(scene) => scene,
        Err(Error::Limit(_)) => return Ok((independent, None)),
        Err(error) => return Err(error),
    };
    ledger.release(candidate_bytes.capacity());
    drop(candidate_bytes);
    // The decoder validates the parsed scene against its limits, so it is
    // created before that scene is charged; then one decoded frame is.
    let decoded_bytes = match scene_allocation_bound(&decoded) {
        Ok(bytes) => bytes,
        Err(_) => return Ok((independent, None)),
    };
    let decoder = match vvf_decoder::Decoder::new_scene(decoded, ledger.limits(limits)) {
        Ok(decoder) => decoder,
        Err(Error::Limit(_)) => return Ok((independent, None)),
        Err(error) => return Err(error),
    };
    let frame_bytes = video.frames.first().map_or(0, |frame| frame.len() * 3);
    if ledger.charge(decoded_bytes).is_err() || ledger.charge(frame_bytes).is_err() {
        return Ok((independent, None));
    }
    for (tick, source) in video.frames.iter().enumerate() {
        // Motion candidates are exact even when the independent profile permits
        // loss. No candidate is allowed to spend an unaccounted error budget.
        let frame = match decoder.decode_frame(tick as u32) {
            Ok(frame) => frame,
            Err(Error::Limit(_)) => return Ok((independent, None)),
            Err(error) => return Err(error),
        };
        if frame != *source {
            return Ok((independent, None));
        }
    }
    Ok((candidate, Some(independent)))
}

/// Find repeated exact additive RGB trajectories using bounded sampled
/// signatures, then verify every proposed group against all source ticks.
/// Only the small signature set and winning trajectories are retained; the
/// algorithm never builds an all-pixels-by-all-frames scratch tensor.
///
/// Depth two is compared as a complete hierarchical scene against the flat
/// scene. The serialized file size decides, with flat winning ties.
fn modulation_candidate(
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Modulation>, Error> {
    let frame_count = video.frames.len();
    let pixel_count = video.frames.first().map_or(0, Vec::len);
    if frame_count < 2 || pixel_count < 2 {
        return Ok(None);
    }
    const SAMPLE_COUNT: usize = 8;
    const MAX_SIGNATURES: usize = 4096;
    const MAX_CURVES: usize = 16;
    // Reserve the worst retained scratch before creating signatures, group
    // membership lists, or trajectories. The estimate includes B-tree node
    // overhead with ample room for allocator metadata.
    let signature_scratch = (MAX_SIGNATURES + 1)
        .checked_mul(2 * std::mem::size_of::<[i16; SAMPLE_COUNT * 3]>() + 128 + 8)
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    let pixel_scratch = pixel_count
        .checked_mul(
            2 * std::mem::size_of::<usize>()
                + std::mem::size_of::<bool>()
                + 2 * std::mem::size_of::<u16>()
                + std::mem::size_of::<u32>(),
        )
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    let trajectory_scratch = MAX_CURVES
        .checked_mul(frame_count)
        .and_then(|n| {
            n.checked_mul(
                std::mem::size_of::<[i16; 3]>()
                    + std::mem::size_of::<usize>()
                    + std::mem::size_of::<(u32, [i16; 3])>(),
            )
        })
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    if signature_scratch
        .checked_add(pixel_scratch)
        .and_then(|n| n.checked_add(trajectory_scratch))
        .ok_or(Error::Limit("modulation candidate allocation"))?
        > limits.max_output_bytes
    {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let sample_ticks: Vec<usize> = (0..SAMPLE_COUNT)
        .map(|i| i * (frame_count - 1) / (SAMPLE_COUNT - 1))
        .collect();
    let mut signatures = std::collections::BTreeSet::<[i16; SAMPLE_COUNT * 3]>::new();
    let tree_levels = usize::BITS as usize - MAX_SIGNATURES.leading_zeros() as usize;
    for pixel in 0..pixel_count {
        work.charge(sample_ticks.len() + tree_levels * SAMPLE_COUNT * 3)?;
        signatures.insert(trajectory_signature(video, pixel, &sample_ticks));
        if signatures.len() > MAX_SIGNATURES {
            return Err(Error::Limit("modulation signature count"));
        }
    }
    // Bucket pixels by signature once (VVF-TD-003 Phase 5): a pixel can only
    // join a group of its own signature, so each signature's search visits
    // its own pixels, in ascending order, instead of rescanning the frame.
    // Groups, members and their order are those of a per-signature rescan.
    let ranked: Vec<[i16; SAMPLE_COUNT * 3]> = signatures.into_iter().collect();
    let pixel_index = |pixel: usize| u32::try_from(pixel).map_err(|_| Error::Limit("pixels"));
    pixel_index(pixel_count)?;
    let mut starts = vec![0u32; ranked.len() + 1];
    let mut ranks: Vec<u16> = Vec::new();
    ranks
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    for pixel in 0..pixel_count {
        work.charge(sample_ticks.len() + tree_levels * SAMPLE_COUNT * 3)?;
        let signature = trajectory_signature(video, pixel, &sample_ticks);
        let rank = ranked
            .binary_search(&signature)
            .map_err(|_| Error::Invalid("modulation signature"))?;
        starts[rank + 1] += 1;
        // At most MAX_SIGNATURES (4096) ranks, so every rank fits a u16.
        ranks.push(rank as u16);
    }
    for rank in 0..ranked.len() {
        starts[rank + 1] += starts[rank];
    }
    let mut order = vec![0u32; 0];
    order
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    order.resize(pixel_count, 0);
    {
        let mut next = starts.clone();
        for (pixel, &rank) in ranks.iter().enumerate() {
            order[next[rank as usize] as usize] = pixel_index(pixel)?;
            next[rank as usize] += 1;
        }
    }
    drop(ranks);
    let mut grouped: Vec<(Vec<[i16; 3]>, Vec<usize>)> = Vec::new();
    grouped
        .try_reserve_exact(MAX_CURVES)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    let mut assigned = Vec::new();
    assigned
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    assigned.resize(pixel_count, false);
    // Enumerating signatures in lexicographic order keeps output reproducible.
    for rank in 0..ranked.len() {
        if grouped.len() >= MAX_CURVES {
            break;
        }
        let mut bucket = &order[starts[rank] as usize..starts[rank + 1] as usize];
        loop {
            // Pixels of this signature are assigned only here, and every
            // pixel before the first unassigned one stays assigned, so the
            // search resumes where it stopped instead of rescanning.
            let mut representative = None;
            while let Some((&pixel, rest)) = bucket.split_first() {
                work.charge(1)?;
                if !assigned[pixel as usize] {
                    representative = Some(pixel as usize);
                    break;
                }
                bucket = rest;
            }
            let Some(representative) = representative else {
                break;
            };
            work.charge(frame_count)?;
            let trajectory = exact_trajectory(video, representative)?;
            if trajectory.iter().all(|delta| *delta == [0; 3]) {
                assigned[representative] = true;
                continue;
            }
            let mut member_count = 0usize;
            for &pixel in bucket {
                work.charge(frame_count)?;
                if !assigned[pixel as usize]
                    && trajectory_matches(video, pixel as usize, &trajectory)
                {
                    member_count += 1;
                }
            }
            if member_count > 1 {
                let mut members = Vec::new();
                members
                    .try_reserve_exact(member_count)
                    .map_err(|_| Error::Limit("modulation candidate allocation"))?;
                for &pixel in bucket {
                    work.charge(frame_count)?;
                    let pixel = pixel as usize;
                    if !assigned[pixel] && trajectory_matches(video, pixel, &trajectory) {
                        assigned[pixel] = true;
                        members.push(pixel);
                    }
                }
                grouped.push((trajectory, members));
            } else {
                assigned[representative] = true;
            }
        }
    }
    if grouped.is_empty() {
        return Ok(None);
    }
    grouped.sort_by(
        |(left_trajectory, left_pixels), (right_trajectory, right_pixels)| {
            right_pixels
                .len()
                .cmp(&left_pixels.len())
                .then_with(|| left_trajectory.cmp(right_trajectory))
        },
    );
    let knot_total = grouped
        .len()
        .checked_mul(frame_count)
        .ok_or(Error::Limit("modulation candidate knots"))?;
    if knot_total > limits.max_knots {
        return Err(Error::Limit("modulation candidate knots"));
    }
    let estimated_bytes = pixel_count
        .checked_mul(std::mem::size_of::<u16>() + std::mem::size_of::<bool>())
        .and_then(|n| {
            knot_total
                .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                .and_then(|k| n.checked_add(k))
        })
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    if estimated_bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let mut curves = Vec::new();
    curves
        .try_reserve_exact(grouped.len())
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    let mut assignments = Vec::new();
    assignments
        .try_reserve_exact(pixel_count)
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    assignments.resize(pixel_count, NO_MODULATION);
    for (index, (trajectory, members)) in grouped.into_iter().enumerate() {
        let mut knots = Vec::new();
        knots
            .try_reserve_exact(frame_count)
            .map_err(|_| Error::Limit("modulation candidate allocation"))?;
        knots.extend(
            trajectory
                .into_iter()
                .enumerate()
                .map(|(tick, delta)| (tick as u32, delta)),
        );
        curves.push(ModulationCurve {
            parent: None,
            knots,
        });
        for pixel in members {
            assignments[pixel] = index as u16;
        }
    }
    let modulation = Modulation {
        curves,
        assignments,
    };
    modulation.validate(frame_count as u32, pixel_count, limits)?;
    Ok(Some(modulation))
}

fn trajectory_signature(video: &Video, pixel: usize, sample_ticks: &[usize]) -> [i16; 24] {
    let base = video.frames[0][pixel];
    let mut signature = [0i16; 24];
    for (i, &tick) in sample_ticks.iter().enumerate() {
        let rgb = video.frames[tick][pixel];
        for channel in 0..3 {
            signature[i * 3 + channel] = i16::from(rgb[channel]) - i16::from(base[channel]);
        }
    }
    signature
}

fn exact_trajectory(video: &Video, pixel: usize) -> Result<Vec<[i16; 3]>, Error> {
    let base = video.frames[0][pixel];
    let mut trajectory = Vec::new();
    trajectory
        .try_reserve_exact(video.frames.len())
        .map_err(|_| Error::Limit("modulation candidate allocation"))?;
    trajectory.extend(video.frames.iter().map(|frame| {
        [
            i16::from(frame[pixel][0]) - i16::from(base[0]),
            i16::from(frame[pixel][1]) - i16::from(base[1]),
            i16::from(frame[pixel][2]) - i16::from(base[2]),
        ]
    }));
    Ok(trajectory)
}

fn trajectory_matches(video: &Video, pixel: usize, trajectory: &[[i16; 3]]) -> bool {
    let base = video.frames[0][pixel];
    video.frames.iter().zip(trajectory).all(|(frame, delta)| {
        (0..3).all(|channel| {
            i16::from(frame[pixel][channel]) - i16::from(base[channel]) == delta[channel]
        })
    })
}

fn modulation_scene(
    baseline: &Scene,
    modulation: Modulation,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<Scene, Error> {
    let clone_work = scene_clone_work_bound(baseline)?;
    work.charge(clone_work)?;
    let modulation_bytes = modulation.curves.iter().try_fold(
        modulation
            .assignments
            .len()
            .checked_mul(std::mem::size_of::<u16>())
            .ok_or(Error::Limit("modulation candidate allocation"))?,
        |sum, curve| {
            sum.checked_add(std::mem::size_of::<ModulationCurve>())
                .and_then(|n| {
                    n.checked_add(
                        curve
                            .knots
                            .len()
                            .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())?,
                    )
                })
                .ok_or(Error::Limit("modulation candidate allocation"))
        },
    )?;
    if scene_allocation_bound(baseline)?
        .checked_add(modulation_bytes)
        .ok_or(Error::Limit("modulation candidate allocation"))?
        > limits.max_output_bytes
    {
        return Err(Error::Limit("modulation candidate allocation"));
    }
    let mut candidate = baseline.clone();
    for (pixel, &curve_id) in modulation.assignments.iter().enumerate() {
        if curve_id == NO_MODULATION {
            continue;
        }
        let reference = video.frames[0][pixel];
        candidate.field.pixels[pixel].clear();
        candidate.field.pixels[pixel].push(Gate {
            start: 0,
            end: candidate.field.frame_count,
            reference,
            kind: GateKind::Constant,
        });
    }
    candidate.modulation = Some(modulation);
    candidate.validate(limits)?;
    Ok(candidate)
}

/// The depth-two (differential) modulation for `flat`, validated as the scene
/// it would form with `flat`'s field. The scene itself is never cloned; the
/// former clone's work is still charged so budget outcomes are unchanged.
fn hierarchical_modulation(
    flat: &mut Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<Option<Modulation>, Error> {
    let Some(flat_modulation) = &flat.modulation else {
        return Ok(None);
    };
    if flat_modulation.curves.len() < 2 {
        return Ok(None);
    }
    let clone_bytes = scene_allocation_bound(flat)?;
    if clone_bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation hierarchy allocation"));
    }
    let curve_work = flat_modulation.curves.iter().try_fold(
        flat_modulation.assignments.len(),
        |sum, curve| {
            sum.checked_add(curve.knots.len())
                .ok_or(Error::Limit("modulation hierarchy work"))
        },
    )?;
    work.charge(curve_work)?;
    let root_knots = &flat_modulation.curves[0].knots;
    let mut modulation = flat_modulation.clone();
    for curve_index in 1..modulation.curves.len() {
        let curve = &mut modulation.curves[curve_index];
        if curve.knots.len() != root_knots.len() {
            return Err(Error::Invalid("incompatible modulation knot grids"));
        }
        for (knot, root) in curve.knots.iter_mut().zip(root_knots) {
            for channel in 0..3 {
                knot.1[channel] -= root.1[channel];
            }
        }
        curve.parent = Some(0);
    }
    let clone_cost = scene_clone_work_bound(flat)?;
    work.charge(clone_cost)?;
    with_modulation(flat, &mut modulation, |scene| scene.validate(limits))?;
    Ok(Some(modulation))
}

/// Run `f` on `scene` with `modulation` installed in place of its own, then
/// restore both. Lets one field serve several modulation candidates.
fn with_modulation<T>(
    scene: &mut Scene,
    modulation: &mut Modulation,
    f: impl FnOnce(&Scene) -> T,
) -> T {
    let mut slot = Some(std::mem::replace(
        modulation,
        Modulation {
            curves: Vec::new(),
            assignments: Vec::new(),
        },
    ));
    std::mem::swap(&mut scene.modulation, &mut slot);
    let result = f(scene);
    std::mem::swap(&mut scene.modulation, &mut slot);
    *modulation = slot.expect("swapped modulation is restored");
    result
}

/// Heap bytes a modulation retains (assignments, curve table and knots).
fn modulation_allocation(modulation: &Modulation) -> Result<usize, Error> {
    modulation.curves.iter().try_fold(
        modulation
            .assignments
            .len()
            .checked_mul(std::mem::size_of::<u16>())
            .ok_or(Error::Limit("modulation candidate allocation"))?,
        |sum, curve| {
            sum.checked_add(std::mem::size_of::<ModulationCurve>())
                .and_then(|n| {
                    n.checked_add(
                        curve
                            .knots
                            .len()
                            .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())?,
                    )
                })
                .ok_or(Error::Limit("modulation candidate allocation"))
        },
    )
}

/// Cumulative bytes retained across the steps of one optional compiler stage.
/// Each step's own cap does not bound what several steps hold together; this
/// does, so a stage that would exceed its headroom falls back to its baseline.
struct StageLedger {
    remaining: usize,
}

impl StageLedger {
    fn new(headroom: usize) -> Self {
        Self {
            remaining: headroom,
        }
    }
    fn charge(&mut self, bytes: usize) -> Result<(), Error> {
        self.remaining = self
            .remaining
            .checked_sub(bytes)
            .ok_or(Error::Limit("compiler stage residency"))?;
        Ok(())
    }
    fn charge_scene(&mut self, scene: &Scene) -> Result<(), Error> {
        let bytes = scene_allocation_bound(scene)?;
        self.charge(bytes)
    }
    fn release(&mut self, bytes: usize) {
        self.remaining = self.remaining.saturating_add(bytes);
    }
    /// `limits` with the allocation cap lowered to what the stage has left.
    fn limits(&self, limits: &Limits) -> Limits {
        Limits {
            max_output_bytes: self.remaining.min(limits.max_output_bytes),
            ..*limits
        }
    }
}

fn scene_clone_work_bound(scene: &Scene) -> Result<usize, Error> {
    let mut work = scene.field.pixels.len();
    for schedule in &scene.field.pixels {
        work = work
            .checked_add(schedule.len())
            .ok_or(Error::Limit("modulation clone work"))?;
        for gate in schedule {
            let cost = match &gate.kind {
                GateKind::Constant | GateKind::Linear { .. } => 0,
                GateKind::PiecewiseLinear { knots } => knots.len(),
                GateKind::Raw { samples } => samples.len(),
            };
            work = work
                .checked_add(cost)
                .ok_or(Error::Limit("modulation clone work"))?;
        }
    }
    Ok(work)
}

fn scene_allocation_bound(scene: &Scene) -> Result<usize, Error> {
    let mut bytes = std::mem::size_of::<Scene>()
        .checked_add(std::mem::size_of::<Programme>())
        .ok_or(Error::Limit("modulation allocation"))?;
    bytes = bytes
        .checked_add(
            scene
                .field
                .pixels
                .len()
                .checked_mul(std::mem::size_of::<Vec<Gate>>())
                .ok_or(Error::Limit("modulation allocation"))?,
        )
        .ok_or(Error::Limit("modulation allocation"))?;
    for schedule in &scene.field.pixels {
        bytes = bytes
            .checked_add(
                schedule
                    .len()
                    .checked_mul(std::mem::size_of::<Gate>())
                    .ok_or(Error::Limit("modulation allocation"))?,
            )
            .ok_or(Error::Limit("modulation allocation"))?;
        for gate in schedule {
            let extra = match &gate.kind {
                GateKind::PiecewiseLinear { knots } => knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, Rgb)>())
                    .ok_or(Error::Limit("modulation allocation"))?,
                GateKind::Raw { samples } => samples
                    .len()
                    .checked_mul(std::mem::size_of::<Rgb>())
                    .ok_or(Error::Limit("modulation allocation"))?,
                GateKind::Constant | GateKind::Linear { .. } => 0,
            };
            bytes = bytes
                .checked_add(extra)
                .ok_or(Error::Limit("modulation allocation"))?;
        }
    }
    if let Some(modulation) = &scene.modulation {
        bytes = bytes
            .checked_add(
                modulation
                    .assignments
                    .len()
                    .checked_mul(std::mem::size_of::<u16>())
                    .ok_or(Error::Limit("modulation allocation"))?,
            )
            .and_then(|n| {
                n.checked_add(
                    modulation
                        .curves
                        .len()
                        .checked_mul(std::mem::size_of::<ModulationCurve>())?,
                )
            })
            .ok_or(Error::Limit("modulation allocation"))?;
        for curve in &modulation.curves {
            bytes = bytes
                .checked_add(
                    curve
                        .knots
                        .len()
                        .checked_mul(std::mem::size_of::<(u32, [i16; 3])>())
                        .ok_or(Error::Limit("modulation allocation"))?,
                )
                .ok_or(Error::Limit("modulation allocation"))?;
        }
    }
    if let Some(gain) = &scene.gain {
        bytes = bytes
            .checked_add(
                gain.knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, [u16; 3])>())
                    .ok_or(Error::Limit("gain allocation"))?,
            )
            .ok_or(Error::Limit("gain allocation"))?;
    }
    if let Some(regional) = &scene.regional_gain {
        let mut knots = regional.default.gain.knots.len();
        knots += regional
            .default
            .offset
            .as_ref()
            .map_or(0, |curve| curve.knots.len());
        for entry in &regional.regions {
            knots += entry.group.gain.knots.len();
            knots += entry
                .group
                .offset
                .as_ref()
                .map_or(0, |curve| curve.knots.len());
        }
        bytes = bytes
            .checked_add(knots)
            .and_then(|n| {
                n.checked_add(std::mem::size_of::<vvf_core::RegionalGain>())
                    .and_then(|n| {
                        n.checked_add(
                            std::mem::size_of::<vvf_core::GainGroup>()
                                * (regional.regions.len() + 1),
                        )
                    })
            })
            .ok_or(Error::Limit("regional gain allocation"))?;
    }
    for cache in &scene.motion {
        let per_pixel = std::mem::size_of::<Rgb>() + std::mem::size_of::<bool>();
        bytes = cache
            .pixels
            .len()
            .checked_mul(per_pixel)
            .and_then(|n| {
                n.checked_add(
                    cache
                        .positions
                        .len()
                        .checked_mul(std::mem::size_of::<(i32, i32)>())?,
                )
            })
            .and_then(|n| n.checked_add(std::mem::size_of::<vvf_core::MotionCache>()))
            .and_then(|n| bytes.checked_add(n))
            .ok_or(Error::Limit("motion allocation"))?;
    }
    Ok(bytes)
}

fn modulation_verification_work(
    baseline: &Scene,
    candidate: &mut Scene,
    mut hierarchical: Option<&mut Modulation>,
    video: &Video,
    limits: &Limits,
    work: &mut Work,
) -> Result<usize, Error> {
    for scene in [baseline, &*candidate] {
        if scene_allocation_bound(scene)? > limits.max_output_bytes {
            return Err(Error::Limit("modulation verification allocation"));
        }
    }
    if let Some(modulation) = hierarchical.as_deref_mut() {
        if with_modulation(candidate, modulation, scene_allocation_bound)? > limits.max_output_bytes
        {
            return Err(Error::Limit("modulation verification allocation"));
        }
    }
    let baseline_cost = container_work_bound(baseline, limits, work)?;
    let candidate_cost = container_work_bound(candidate, limits, work)?;
    let hierarchical_cost = match hierarchical {
        Some(modulation) => with_modulation(candidate, modulation, |scene| {
            container_work_bound(scene, limits, work)
        })?,
        None => 0,
    };
    let interpolation = candidate.modulation.as_ref().map_or(0, |modulation| {
        modulation
            .curves
            .iter()
            .map(|curve| usize::BITS as usize - curve.knots.len().max(1).leading_zeros() as usize)
            .sum::<usize>()
    });
    let per_frame = video.frames[0]
        .len()
        .checked_mul(24 + interpolation)
        .and_then(|n| n.checked_add(128))
        .ok_or(Error::Limit("modulation verification work"))?;
    baseline_cost
        .checked_add(
            candidate_cost
                .checked_mul(4)
                .ok_or(Error::Limit("modulation verification work"))?,
        )
        .and_then(|n| n.checked_add(hierarchical_cost.checked_mul(3)?))
        .and_then(|n| {
            per_frame
                .checked_mul(video.frames.len())
                .and_then(|f| n.checked_add(f))
        })
        .ok_or(Error::Limit("modulation verification work"))
}

/// Container dictionary capacity (v2 16-bit dictionary indices).
const DICTIONARY_CAPACITY: usize = 65_536;
/// Dictionary lookups per function gate in one complete `encode_scene` call:
/// gather, settle, SS-1 accounting, contraction accounting and pixel writing,
/// in each of the baseline and up to three optional SS-1/DCSS layouts.
const DICTIONARY_LOOKUPS: usize = 5 * 4;

/// Count function gates and their distinct normalised (reference-relative)
/// functions, the equivalence the container dictionary planner uses. Sorting
/// is charged at one comparison per element per level, each comparison
/// touching at most every knot.
fn distinct_functions(
    scene: &Scene,
    limits: &Limits,
    work: &mut Work,
) -> Result<(usize, usize), Error> {
    fn delta(rgb: Rgb, reference: Rgb) -> [i16; 3] {
        std::array::from_fn(|c| i16::from(rgb[c]) - i16::from(reference[c]))
    }
    fn order(a: &Gate, b: &Gate) -> std::cmp::Ordering {
        use std::cmp::Ordering;
        match (&a.kind, &b.kind) {
            (GateKind::Linear { end: a_end }, GateKind::Linear { end: b_end }) => {
                delta(*a_end, a.reference).cmp(&delta(*b_end, b.reference))
            }
            (GateKind::Linear { .. }, _) => Ordering::Less,
            (_, GateKind::Linear { .. }) => Ordering::Greater,
            (
                GateKind::PiecewiseLinear { knots: a_knots },
                GateKind::PiecewiseLinear { knots: b_knots },
            ) => a_knots.len().cmp(&b_knots.len()).then_with(|| {
                a_knots
                    .iter()
                    .zip(b_knots)
                    .map(|((at, ac), (bt, bc))| {
                        at.cmp(bt)
                            .then_with(|| delta(*ac, a.reference).cmp(&delta(*bc, b.reference)))
                    })
                    .find(|ordering| ordering.is_ne())
                    .unwrap_or(Ordering::Equal)
            }),
            _ => Ordering::Equal,
        }
    }
    let is_function = |gate: &&Gate| {
        matches!(
            gate.kind,
            GateKind::Linear { .. } | GateKind::PiecewiseLinear { .. }
        )
    };
    let mut maximum_knots = 0usize;
    let mut function_gates = 0usize;
    for gate in scene.field.pixels.iter().flatten().filter(is_function) {
        function_gates += 1;
        if let GateKind::PiecewiseLinear { knots } = &gate.kind {
            maximum_knots = maximum_knots.max(knots.len());
        }
    }
    if function_gates == 0 {
        return Ok((0, 0));
    }
    let levels = usize::BITS as usize - function_gates.leading_zeros() as usize;
    work.charge(
        function_gates
            .checked_mul(levels + 1)
            .and_then(|cost| cost.checked_mul(maximum_knots + 1))
            .ok_or(Error::Limit("motion dictionary work"))?,
    )?;
    let mut functions: Vec<&Gate> = Vec::new();
    reserve(&mut functions, function_gates, limits)?;
    functions.extend(scene.field.pixels.iter().flatten().filter(is_function));
    functions.sort_unstable_by(|a, b| order(a, b));
    let distinct = 1 + functions
        .windows(2)
        .filter(|pair| order(pair[0], pair[1]).is_ne())
        .count();
    Ok((function_gates, distinct))
}

fn container_work_bound(scene: &Scene, limits: &Limits, work: &mut Work) -> Result<usize, Error> {
    work.charge(scene.field.pixels.len())?;
    let mut records = scene.field.pixels.len();
    let mut maximum_knots = 0usize;
    let mut wire = 44usize
        .checked_add(
            records
                .checked_mul(4)
                .ok_or(Error::Limit("motion wire work"))?,
        )
        .ok_or(Error::Limit("motion wire work"))?;
    for schedule in &scene.field.pixels {
        work.charge(schedule.len())?;
        records = records
            .checked_add(schedule.len())
            .ok_or(Error::Limit("motion wire work"))?;
        for gate in schedule {
            let (extra_bytes, extra_records) = match &gate.kind {
                GateKind::Constant => (0, 0),
                // Includes an uneconomic dictionary definition plus the
                // original coefficient payload, so it bounds either layout.
                GateKind::Linear { .. } => (10, 1),
                GateKind::PiecewiseLinear { knots } => {
                    maximum_knots = maximum_knots.max(knots.len());
                    (
                        knots
                            .len()
                            .checked_mul(7)
                            .and_then(|n| n.checked_add(4))
                            .ok_or(Error::Limit("motion wire work"))?,
                        knots.len(),
                    )
                }
                GateKind::Raw { samples } => (
                    samples
                        .len()
                        .checked_mul(3)
                        .and_then(|n| n.checked_add(4))
                        .ok_or(Error::Limit("motion wire work"))?,
                    samples.len(),
                ),
            };
            wire = wire
                .checked_add(12)
                .and_then(|n| n.checked_add(extra_bytes))
                .ok_or(Error::Limit("motion wire work"))?;
            records = records
                .checked_add(extra_records)
                .ok_or(Error::Limit("motion wire work"))?;
        }
    }
    if let Some(gain) = &scene.gain {
        work.charge(gain.knots.len())?;
        wire = wire
            .checked_add(
                gain.knots
                    .len()
                    .checked_mul(7)
                    .ok_or(Error::Limit("gain wire work"))?,
            )
            .ok_or(Error::Limit("gain wire work"))?;
    }
    if let Some(regional) = &scene.regional_gain {
        // Gain knots cost ten bytes; offset knots the same; each region adds
        // its rectangle plus the offset-present flag and counts.
        let mut knots = regional.default.gain.knots.len();
        let mut wire_extra = knots
            .checked_mul(10)
            .ok_or(Error::Limit("regional wire work"))?;
        if let Some(offset) = &regional.default.offset {
            knots += offset.knots.len();
            wire_extra += offset.knots.len() * 10 + 5;
        }
        for entry in &regional.regions {
            knots += entry.group.gain.knots.len();
            wire_extra += entry.group.gain.knots.len() * 10 + 20;
            if let Some(offset) = &entry.group.offset {
                knots += offset.knots.len();
                wire_extra += offset.knots.len() * 10 + 5;
            }
        }
        work.charge(knots)?;
        wire += wire_extra;
    }
    work.charge(scene.motion.len())?;
    for cache in &scene.motion {
        let payload = cache
            .pixels
            .len()
            .checked_mul(4)
            .and_then(|n| {
                cache
                    .positions
                    .len()
                    .checked_mul(8)
                    .and_then(|p| n.checked_add(p))
            })
            .and_then(|n| n.checked_add(64))
            .ok_or(Error::Limit("motion wire work"))?;
        wire = wire
            .checked_add(payload)
            .ok_or(Error::Limit("motion wire work"))?;
        records = records
            .checked_add(cache.pixels.len())
            .and_then(|n| n.checked_add(cache.positions.len()))
            .ok_or(Error::Limit("motion wire work"))?;
    }
    if let Some(modulation) = &scene.modulation {
        work.charge(modulation.assignments.len())?;
        wire = wire
            .checked_add(
                modulation
                    .assignments
                    .len()
                    .checked_mul(2)
                    .ok_or(Error::Limit("modulation wire work"))?,
            )
            .ok_or(Error::Limit("modulation wire work"))?;
        records = records
            .checked_add(modulation.curves.len())
            .ok_or(Error::Limit("modulation wire work"))?;
        for curve in &modulation.curves {
            work.charge(curve.knots.len())?;
            wire = wire
                .checked_add(4)
                .and_then(|n| n.checked_add(curve.knots.len().checked_mul(10)?))
                .ok_or(Error::Limit("modulation wire work"))?;
            records = records
                .checked_add(curve.knots.len())
                .ok_or(Error::Limit("modulation wire work"))?;
        }
    }
    let levels = usize::BITS as usize - records.max(1).leading_zeros() as usize;
    // The reference dictionary planner linearly scans its entry list for each
    // function gate, comparing every knot. Entries are distinct normalised
    // functions capped at the planner capacity, so one lookup compares at
    // most min(distinct, capacity) entries. Each layout attempt performs at
    // most DICTIONARY_LOOKUPS lookups per function gate. The former
    // gate_count^2 envelope ignored the distinct-entry and capacity caps (and
    // counted constant/raw gates, which never enter a comparison), so it grew
    // quadratically with frame area although the planner is linear in the
    // gate count for a bounded dictionary.
    let (function_gates, distinct) = distinct_functions(scene, limits, work)?;
    let capacity = distinct
        .min(limits.max_dictionary_entries)
        .min(DICTIONARY_CAPACITY);
    let dictionary_work = function_gates
        .checked_mul(capacity)
        .and_then(|cost| cost.checked_mul(maximum_knots + 1))
        .and_then(|cost| cost.checked_mul(DICTIONARY_LOOKUPS))
        .ok_or(Error::Limit("motion dictionary work"))?;
    // Covers validation traversals and serialization/CRC, with a byte margin
    // for parsing/checksum verification and the dictionary comparison bound.
    records
        .checked_mul(levels + 16)
        .and_then(|cost| {
            wire.checked_mul(4)
                .and_then(|bytes| cost.checked_add(bytes))
        })
        .and_then(|cost| cost.checked_add(dictionary_work))
        .and_then(|cost| cost.checked_mul(3))
        .ok_or(Error::Limit("motion wire work"))
}

fn reserve<T>(buffer: &mut Vec<T>, count: usize, limits: &Limits) -> Result<(), Error> {
    let bytes = count
        .checked_mul(std::mem::size_of::<T>())
        .ok_or(Error::Limit("compiler allocation"))?;
    if bytes > limits.max_output_bytes {
        return Err(Error::Limit("compiler allocation"));
    }
    buffer
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("compiler allocation"))
}

fn plan_pixel(
    samples: &[Rgb],
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
    output_budget: usize,
    gate_budget: usize,
    knot_budget: usize,
) -> Result<(Vec<Gate>, usize), Error> {
    plan_pixel_reusing(
        &mut PlanScratch::default(),
        samples,
        options,
        limits,
        work,
        output_budget,
        gate_budget,
        knot_budget,
    )
}

/// Working buffers of `plan_pixel`, kept across the pixels of a compilation
/// so that each pixel reuses their capacity instead of allocating afresh.
/// Every buffer is cleared and re-reserved (with the same allocation limit
/// checks) before use, so results never depend on what a previous pixel left.
#[derive(Default)]
struct PlanScratch {
    costs: Vec<usize>,
    choices: Vec<Option<Choice>>,
    forced: ForcedKnots,
    run_stops: Vec<u32>,
    sums: Vec<[u64; 3]>,
    raw_ends: EndMinimum,
    constant_ends: EndMinimum,
    piecewise_ends: EndMinimum,
    piecewise: PiecewiseScratch,
}

#[allow(clippy::too_many_arguments)]
fn plan_pixel_reusing(
    scratch: &mut PlanScratch,
    samples: &[Rgb],
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
    output_budget: usize,
    gate_budget: usize,
    knot_budget: usize,
) -> Result<(Vec<Gate>, usize), Error> {
    let PlanScratch {
        costs,
        choices,
        forced,
        run_stops: stops,
        sums,
        raw_ends,
        constant_ends,
        piecewise_ends,
        piecewise,
    } = scratch;
    let gate_costs = &options.gate_costs;
    gate_costs.validate()?;
    let n = samples.len();
    #[cfg(feature = "planner-profile")]
    let (mut prof, prof_started, prof_charged) = (
        planner_profile::Local::default(),
        std::time::Instant::now(),
        work.charged,
    );
    profile! { prof.plans = 1; prof.samples = n as u64; }
    // One unit per sample also covers the linear preparation scans below
    // (forced knots, identical runs or prefix sums), which keeps every
    // pixel's charge at or below the direct interval evaluation's.
    work.charge(n)?;
    let count = n.checked_add(1).ok_or(Error::Limit("compiler DP"))?;
    costs.clear();
    reserve(costs, count, limits)?;
    costs.resize(count, usize::MAX);
    costs[n] = 0;
    choices.clear();
    reserve(choices, n, limits)?;
    choices.resize_with(n, || None);
    forced.fill(samples, options.max_error, gate_costs, limits)?;
    // Raw gates cost `raw_base + raw_per_sample · len`, so
    // `costs[end] + raw_per_sample · end` orders the raw candidates from any
    // one start; constant gates cost the same whatever their end.
    raw_ends.reset(n, limits)?;
    constant_ends.reset(n, limits)?;
    piecewise_ends.reset(n, limits)?;
    // Lossless constant gates cover exactly the runs of identical samples.
    let lossless_runs = if options.max_error == 0 {
        fill_run_stops(stops, samples, limits)?;
        Some(&*stops)
    } else {
        fill_prefix_sums(sums, samples, limits)?;
        None
    };
    // Extrapolation before search. A timeline one gate represents exactly,
    // and whose cost no other partition can beat, never enters the interval
    // search. The lossless identical-sample case is that rule for a constant.
    let mut starts = 0..n;
    if let Some(choice) = distill_timeline(samples, options, work)? {
        profile! { prof.starts_static_fast = u64::from(matches!(choice.model, Model::Constant)); }
        choices[0] = Some(choice);
        starts = 0..0;
    }
    #[cfg(feature = "planner-profile")]
    let prof_search = std::time::Instant::now();
    profile! { prof.ns_prep = prof_search.duration_since(prof_started).as_nanos() as u64; }
    let piecewise_on = options.piecewise && limits.max_knots >= 3;
    for start in starts.rev() {
        profile! { prof.starts += 1; }
        let last = n.min(start.saturating_add(options.max_segment_frames));
        // Raw is always valid. Choosing it first permits cheaper modes to
        // replace it, including the one-sample constant candidate. The final
        // choice is the cheapest candidate, then the lowest rank, then the
        // first considered; only raw gates share a rank with each other, so
        // considering the cheapest, shortest raw gate once, ahead of the other
        // models, selects exactly what considering every raw end in turn does.
        work.charge(1)?;
        let new_end = start + 1;
        let raw_key = new_end
            .checked_mul(gate_costs.raw_per_sample)
            .and_then(|offset| costs[new_end].checked_add(offset))
            .ok_or(Error::Limit("compiler total cost"))?;
        raw_ends.push(new_end, raw_key);
        constant_ends.push(new_end, costs[new_end]);
        let (raw_end, _) = raw_ends.cheapest(last)?;
        // A piecewise gate from `start` to `end` needs `f + 2` knots for the
        // `f` forced samples inside, and must not cost more than the raw
        // gate: P0 + P1 · (f + 2) <= R0 + R1 · (end - start). That is a
        // condition on the cheapest `piecewise_key` (`ForcedKnots`) among the
        // ends; when even that end fails it, no piecewise gate from `start`
        // exists. The one-sample end, where the identity does not hold,
        // never meets it.
        let piecewise_possible = if piecewise_on {
            piecewise_ends.push(new_end, forced.piecewise_key(new_end)?);
            let (_, best_piecewise_key) = piecewise_ends.cheapest(last)?;
            forced.piecewise_possible(start, best_piecewise_key)?
        } else {
            false
        };
        consider(
            costs,
            choices,
            start,
            Choice {
                end: raw_end,
                reference: samples[start],
                model: Model::Raw,
            },
            gate_costs.raw(raw_end - start)?,
        )?;
        // Running per-channel sums and bounds of samples[start..end]: the
        // constant candidate's mean and fit test become O(1) per interval.
        let mut section_stats = SectionStats::default();
        let mut constant_possible = true;
        let first_end;
        if let Some(stops) = lossless_runs {
            // Every end up to the run's stop has a constant (the shared
            // sample) and no other model can replace it there, and no later
            // end has one. One constant, the cheapest, stands for them all.
            let run_last = last.min(stops[start] as usize);
            work.charge(1)?;
            profile! { prof.constant_run += 1; }
            consider(
                costs,
                choices,
                start,
                Choice {
                    end: constant_ends.cheapest(run_last)?.0,
                    reference: samples[start],
                    model: Model::Constant,
                },
                gate_costs.constant,
            )?;
            constant_possible = false;
            first_end = run_last + 1;
        } else {
            // Lossy: a rounded mean lies within the samples' bounds, so while
            // their spread is at most `max_error` every constant fits, and
            // again one constant, the cheapest, stands for those ends.
            let mut sure_last = start;
            while sure_last < last {
                section_stats.push(samples[sure_last]);
                if !section_stats.spread_at_most(u16::from(options.max_error)) {
                    break;
                }
                sure_last += 1;
            }
            work.charge(sure_last - start)?;
            if sure_last > start {
                let (end, _) = constant_ends.cheapest(sure_last)?;
                consider(
                    costs,
                    choices,
                    start,
                    Choice {
                        end,
                        reference: mean_of(sums, start, end),
                        model: Model::Constant,
                    },
                    gate_costs.constant,
                )?;
            }
            first_end = sure_last + 1;
        }
        let mut blocks = KnotBound::new(samples, start, options.max_error);
        if lossless_runs.is_some() {
            // The differences inside the run of identical samples are zero.
            blocks.skip_identical(first_end - 1 - start);
        }
        for end in first_end..=last {
            work.charge(1)?;
            profile! { prof.end_iters += 1; }
            let section = &samples[start..end];
            let len = section.len();
            let raw_cost = gate_costs.raw(len)?;
            if constant_possible {
                while (section_stats.len as usize) < len {
                    section_stats.push(samples[start + section_stats.len as usize]);
                }
                // The spread only grows with `end`, and a constant within
                // `max_error` of every sample needs a spread of at most twice it.
                constant_possible = section_stats.spread_within(options.max_error);
            }
            if !constant_possible {
                // The knot bound only grows with `end`, so once it exceeds two
                // linear is excluded from here on, and a piecewise gate would
                // need more knots than any longer interval allows: its raw
                // cost and the current best partition only bound the
                // allowance further.
                let allowance = gate_costs.raw(last - start)?.min(costs[start]);
                let cap = if piecewise_possible {
                    gate_costs.knot_cap(allowance, limits)
                } else {
                    2
                };
                if blocks.exceeds(len, forced.window(start, end), cap.max(2)) {
                    profile! { prof.break_knot_bound += 1; }
                    break;
                }
            }
            if constant_possible {
                let reference = section_stats.mean();
                profile! { prof.constant_tests += 1; }
                if section_stats.constant_fits(reference, options.max_error) {
                    profile! { prof.constant_fits += 1; }
                    consider(
                        costs,
                        choices,
                        start,
                        Choice {
                            end,
                            reference,
                            model: Model::Constant,
                        },
                        gate_costs.constant,
                    )?;
                    // Linear/piecewise cannot be cheaper than a constant for
                    // the same interval, so fitting them would provide no benefit.
                    continue;
                }
            }
            if len < 2 {
                profile! { prof.short_skip += 1; }
                continue;
            }
            // Linear is the cheapest remaining model: piecewise costs at
            // least as much. If linear cannot replace the current choice (by
            // cost, or by rank on a tie), no remaining model can.
            let linear_total = costs[end]
                .checked_add(gate_costs.linear)
                .ok_or(Error::Limit("compiler total cost"))?;
            if linear_total > costs[start]
                || (linear_total == costs[start]
                    && !matches!(&choices[start], Some(old) if rank(&old.model) > 1))
            {
                profile! { prof.linear_skip_cost += 1; }
                continue;
            }
            let linear = Gate {
                start: start as u32,
                end: end as u32,
                reference: section[0],
                kind: GateKind::Linear {
                    end: section[len - 1],
                },
            };
            // A piecewise candidate that already costs more than both the
            // raw interval and the current complete partition cannot win.
            // (Linear is only considered when it fits, and then the loop
            // continues, so this equals the allowance after a failed linear.)
            let maximum_cost = raw_cost.min(costs[start].saturating_sub(costs[end]));
            let attempt_piecewise = piecewise_on && maximum_cost >= gate_costs.piecewise_min();
            linear.validate()?;
            // More than two needed knots rule out the linear gate, and a
            // piecewise gate may not have more knots than its allowance pays
            // for. The outcome is exactly that of running both fits and
            // failing them.
            let cap = if attempt_piecewise {
                gate_costs.knot_cap(maximum_cost, limits)
            } else {
                2
            };
            if blocks.exceeds(len, forced.window(start, end), cap.max(2)) {
                profile! { prof.linear_skip_knots += 1; }
                continue;
            }
            profile! { prof.linear_tests += 1; prof.linear_samples += len as u64; }
            // The two-knot piecewise reconstruction is the linear gate, so when
            // piecewise will be attempted the linear test records every
            // sample's error and the fitter starts from them.
            let linear_fits = if attempt_piecewise {
                linear_errors(section, options.max_error, work, &mut piecewise.errors)?
            } else {
                linear_fits(section, options.max_error, work)?
            };
            if linear_fits {
                profile! { prof.linear_fits += 1; }
                consider(
                    costs,
                    choices,
                    start,
                    Choice {
                        end,
                        reference: section[0],
                        model: Model::Linear(section[len - 1]),
                    },
                    gate_costs.linear,
                )?;
                continue;
            }
            if !attempt_piecewise {
                continue;
            }
            #[cfg(feature = "planner-profile")]
            let (prof_pw, prof_pw_work) = (std::time::Instant::now(), work.charged);
            let fitted = fit_piecewise(
                section,
                options.max_error,
                maximum_cost,
                gate_costs,
                limits,
                work,
                piecewise,
            )?;
            profile! {
                prof.piecewise_tries += 1;
                prof.piecewise_ns += prof_pw.elapsed().as_nanos() as u64;
                prof.piecewise_work += (work.charged - prof_pw_work) as u64;
                prof.piecewise_fits += u64::from(fitted.is_some());
            }
            if let Some(knots) = fitted {
                let cost = gate_costs.piecewise(knots.len())?;
                consider(
                    costs,
                    choices,
                    start,
                    Choice {
                        end,
                        reference: section[0],
                        model: Model::Piecewise(knots),
                    },
                    cost,
                )?;
            }
        }
    }
    #[cfg(feature = "planner-profile")]
    let prof_rebuild = std::time::Instant::now();
    profile! { prof.ns_search = prof_rebuild.duration_since(prof_search).as_nanos() as u64; }
    let mut gates = Vec::new();
    let mut cursor = 0usize;
    let mut output_bytes = 0usize;
    let mut output_knots = 0usize;
    while cursor < n {
        work.charge(1)?;
        let choice = choices[cursor]
            .take()
            .ok_or(Error::Invalid("missing compiler partition"))?;
        if gates.len() >= gate_budget {
            return Err(Error::Limit("compiler gate count"));
        }
        let extra_bytes = match &choice.model {
            Model::Raw => (choice.end - cursor)
                .checked_mul(std::mem::size_of::<Rgb>())
                .ok_or(Error::Limit("compiler programme allocation"))?,
            Model::Piecewise(knots) => {
                output_knots = output_knots
                    .checked_add(knots.len())
                    .ok_or(Error::Limit("compiler knot count"))?;
                if output_knots > knot_budget {
                    return Err(Error::Limit("compiler knot count"));
                }
                knots
                    .len()
                    .checked_mul(std::mem::size_of::<(u32, Rgb)>())
                    .ok_or(Error::Limit("compiler programme allocation"))?
            }
            _ => 0,
        };
        output_bytes = output_bytes
            .checked_add(std::mem::size_of::<Gate>())
            .and_then(|bytes| bytes.checked_add(extra_bytes))
            .ok_or(Error::Limit("compiler programme allocation"))?;
        if output_bytes > output_budget {
            return Err(Error::Limit("compiler programme allocation"));
        }
        gates
            .try_reserve_exact(1)
            .map_err(|_| Error::Limit("compiler gate allocation"))?;
        profile! {
            let len = (choice.end - cursor) as u64;
            match &choice.model {
                Model::Constant => { prof.win_constant += 1; prof.len_constant += len; }
                Model::Linear(_) => { prof.win_linear += 1; prof.len_linear += len; }
                Model::Piecewise(_) => { prof.win_piecewise += 1; prof.len_piecewise += len; }
                Model::Raw => { prof.win_raw += 1; prof.len_raw += len; }
            }
        }
        let kind = match choice.model {
            Model::Constant => GateKind::Constant,
            Model::Linear(end) => GateKind::Linear { end },
            Model::Piecewise(mut knots) => {
                // Fitting grows the knot vector amortised; the retained gate
                // keeps exactly what the allocation accounting charged.
                knots.shrink_to_fit();
                GateKind::PiecewiseLinear { knots }
            }
            Model::Raw => {
                let mut raw = Vec::new();
                reserve(&mut raw, choice.end - cursor, limits)?;
                work.charge(choice.end - cursor)?;
                raw.extend_from_slice(&samples[cursor..choice.end]);
                GateKind::Raw { samples: raw }
            }
        };
        gates.push(Gate {
            start: cursor as u32,
            end: choice.end as u32,
            reference: choice.reference,
            kind,
        });
        cursor = choice.end;
    }
    profile! {
        prof.ns_rebuild = prof_rebuild.elapsed().as_nanos() as u64;
        prof.work = (work.charged - prof_charged) as u64;
        prof.flush();
    }
    Ok((gates, output_bytes))
}

/// Cheapest candidate end among `start + 1..=bound`, for one model whose gate
/// cost from a fixed start does not depend on which end is chosen, apart from
/// a term absorbed into `key(end)`. Starts are visited in decreasing order and
/// each adds its one new end, `start + 1`, once `costs[start + 1]` is final.
///
/// Every query range begins at the newest end, so an end is never chosen once
/// a shorter end has a key no greater: that end is also in any range holding
/// it, costs no more, and is considered first (the DP keeps the first of equal
/// cost and rank). The stack therefore keeps ends in decreasing order from
/// bottom to top with strictly increasing keys, and the cheapest end within a
/// bound is the deepest entry not beyond it.
#[derive(Default)]
struct EndMinimum {
    /// `(end, key)` pairs; the top is the newest, shortest end.
    entries: Vec<(usize, usize)>,
}

impl EndMinimum {
    /// Empties the stack and reserves one entry per possible end.
    fn reset(&mut self, n: usize, limits: &Limits) -> Result<(), Error> {
        self.entries.clear();
        reserve(&mut self.entries, n, limits)
    }

    fn push(&mut self, end: usize, key: usize) {
        while self.entries.last().is_some_and(|&(_, old)| old >= key) {
            self.entries.pop();
        }
        // Within the reserved capacity: at most one entry per end.
        self.entries.push((end, key));
    }

    /// The end of the minimum key among pushed ends not beyond `bound`, and
    /// the first such end on ties. `bound` must be at least the newest end.
    fn cheapest(&self, bound: usize) -> Result<(usize, usize), Error> {
        let deepest = self.entries.partition_point(|&(end, _)| end > bound);
        self.entries
            .get(deepest)
            .copied()
            .ok_or(Error::Invalid("missing compiler candidate"))
    }
}

fn consider(
    costs: &mut [usize],
    choices: &mut [Option<Choice>],
    start: usize,
    choice: Choice,
    gate_cost: usize,
) -> Result<(), Error> {
    let cost = gate_cost
        .checked_add(costs[choice.end])
        .ok_or(Error::Limit("compiler total cost"))?;
    if cost < costs[start]
        || (cost == costs[start]
            && choices[start]
                .as_ref()
                .is_some_and(|old| rank(&choice.model) < rank(&old.model)))
    {
        costs[start] = cost;
        choices[start] = Some(choice);
    }
    Ok(())
}

fn rank(model: &Model) -> u8 {
    match model {
        Model::Constant => 0,
        Model::Linear(_) => 1,
        Model::Piecewise(_) => 2,
        Model::Raw => 3,
    }
}

/// Incremental statistics of a growing interval of samples.
#[derive(Default)]
struct SectionStats {
    len: u64,
    sums: [u64; 3],
    min: [u8; 3],
    max: [u8; 3],
}

impl SectionStats {
    fn push(&mut self, sample: Rgb) {
        for (channel, &value) in sample.iter().enumerate() {
            self.sums[channel] += u64::from(value);
            if self.len == 0 || value < self.min[channel] {
                self.min[channel] = value;
            }
            if self.len == 0 || value > self.max[channel] {
                self.max[channel] = value;
            }
        }
        self.len += 1;
    }
    /// Whether the per-channel spread is at most `2 · max_error`, which every
    /// interval a constant gate can reconstruct satisfies.
    fn spread_within(&self, max_error: u8) -> bool {
        self.spread_at_most(2 * u16::from(max_error))
    }
    /// Whether the per-channel spread is at most `limit`.
    fn spread_at_most(&self, limit: u16) -> bool {
        (0..3).all(|channel| u16::from(self.max[channel] - self.min[channel]) <= limit)
    }
    /// Per-channel mean rounded half up: the constant gate's reference.
    fn mean(&self) -> Rgb {
        let len = self.len;
        self.sums.map(|sum| ((sum + len / 2) / len) as u8)
    }
    /// Whether every sample is within `max_error` of `reference` on every
    /// channel. A rounded mean lies within [min, max], so the extremes decide.
    fn constant_fits(&self, reference: Rgb, max_error: u8) -> bool {
        (0..3).all(|channel| {
            self.max[channel] - reference[channel] <= max_error
                && reference[channel] - self.min[channel] <= max_error
        })
    }
}

fn sample_error(expected: Rgb, actual: Rgb) -> u8 {
    expected
        .iter()
        .zip(actual)
        .map(|(&a, b)| a.abs_diff(b))
        .max()
        .unwrap_or(0)
}

/// Evaluates `interpolate_rgb(start, end, offset, span)` for one segment.
/// For `span <= 256` every rounded numerator is below 2^16, so division by
/// `span` equals multiplication by ceil(2^32 / span) and a 32-bit shift
/// (exact because numerator × span < 2^32); larger spans use the original.
struct Segment {
    start: Rgb,
    end: Rgb,
    span: u32,
    delta: [i32; 3],
    half: u32,
    reciprocal: u64,
}

impl Segment {
    const FAST_SPAN: u32 = 256;

    fn new(start: Rgb, end: Rgb, span: u32) -> Self {
        debug_assert!(span > 0);
        Self {
            start,
            end,
            span,
            delta: [0, 1, 2].map(|c| i32::from(end[c]) - i32::from(start[c])),
            half: span / 2,
            reciprocal: (1u64 << 32).div_ceil(u64::from(span)),
        }
    }

    fn at(&self, offset: u32) -> Rgb {
        if self.span > Self::FAST_SPAN || offset > self.span {
            return interpolate_rgb(self.start, self.end, offset, self.span);
        }
        let mut output = self.start;
        for (value, &difference) in output.iter_mut().zip(&self.delta) {
            let numerator = difference * offset as i32;
            let magnitude = u64::from(numerator.unsigned_abs() + self.half);
            let quotient = ((magnitude * self.reciprocal) >> 32) as i32;
            let delta = if numerator >= 0 { quotient } else { -quotient };
            // |delta| <= |end - start| because offset <= span: no clamping.
            *value = (i32::from(*value) + delta) as u8;
        }
        output
    }
}

/// `fits` for the linear gate from the first to the last sample of `samples`
/// (at least two), evaluated with the gate interpolation directly.
fn linear_fits(samples: &[Rgb], max_error: u8, work: &mut Work) -> Result<bool, Error> {
    work.charge(samples.len())?;
    let line = Segment::new(
        samples[0],
        samples[samples.len() - 1],
        samples.len() as u32 - 1,
    );
    Ok(samples
        .iter()
        .enumerate()
        .all(|(offset, &sample)| sample_error(sample, line.at(offset as u32)) <= max_error))
}

/// `linear_fits`, but always evaluating every sample and recording its error.
fn linear_errors(
    samples: &[Rgb],
    max_error: u8,
    work: &mut Work,
    errors: &mut Vec<u8>,
) -> Result<bool, Error> {
    work.charge(samples.len())?;
    let line = Segment::new(
        samples[0],
        samples[samples.len() - 1],
        samples.len() as u32 - 1,
    );
    errors.clear();
    let mut fit = true;
    for (offset, &sample) in samples.iter().enumerate() {
        let error = sample_error(sample, line.at(offset as u32));
        fit &= error <= max_error;
        errors.push(error);
    }
    Ok(fit)
}

/// `stops[i]` is the first position after `i` whose sample differs from
/// `samples[i]`, or the timeline length.
fn fill_run_stops(stops: &mut Vec<u32>, samples: &[Rgb], limits: &Limits) -> Result<(), Error> {
    let n = samples.len();
    let length = u32::try_from(n).map_err(|_| Error::Limit("compiler frame count"))?;
    stops.clear();
    reserve(stops, n, limits)?;
    stops.resize(n, length);
    for position in (0..n.saturating_sub(1)).rev() {
        stops[position] = if samples[position + 1] == samples[position] {
            stops[position + 1]
        } else {
            position as u32 + 1
        };
    }
    Ok(())
}

fn difference(before: Rgb, after: Rgb) -> [i16; 3] {
    [0, 1, 2].map(|channel| i16::from(after[channel]) - i16::from(before[channel]))
}

/// `sums[i]` is the per-channel sum of the first `i` samples.
fn fill_prefix_sums(
    sums: &mut Vec<[u64; 3]>,
    samples: &[Rgb],
    limits: &Limits,
) -> Result<(), Error> {
    sums.clear();
    reserve(sums, samples.len() + 1, limits)?;
    let mut total = [0u64; 3];
    sums.push(total);
    for sample in samples {
        for (sum, &value) in total.iter_mut().zip(sample) {
            *sum += u64::from(value);
        }
        sums.push(total);
    }
    Ok(())
}

/// `SectionStats::mean` of `samples[start..end]` from prefix sums.
fn mean_of(sums: &[[u64; 3]], start: usize, end: usize) -> Rgb {
    let len = (end - start) as u64;
    [0, 1, 2].map(|channel| ((sums[end][channel] - sums[start][channel] + len / 2) / len) as u8)
}

/// `DifferenceBlocks` over the samples of intervals from one start, filled
/// only when a decision needs more than the cheaper forced-knot bound.
struct KnotBound<'a> {
    /// The timeline from the interval start.
    samples: &'a [Rgb],
    /// Leading samples whose differences `blocks` holds.
    covered: usize,
    blocks: DifferenceBlocks,
}

impl<'a> KnotBound<'a> {
    fn new(samples: &'a [Rgb], start: usize, max_error: u8) -> Self {
        Self {
            samples: &samples[start..],
            covered: 0,
            blocks: DifferenceBlocks::new(max_error),
        }
    }

    /// Records that the first `count` samples are identical.
    fn skip_identical(&mut self, count: usize) {
        debug_assert_eq!(self.covered, 0);
        if count >= 2 {
            self.blocks.push([0; 3]);
        }
        self.covered = count;
    }

    /// Whether every linear or piecewise gate over the first `len` samples
    /// (`forced` being the same interval) needs more than `knots` knots.
    /// Blocks count at least one more than the forced samples, so the
    /// forced bound decides alone whenever it already exceeds `knots`.
    fn exceeds(&mut self, len: usize, forced: ForcedWindow<'_>, knots: usize) -> bool {
        if forced.interior_count() + 2 > knots {
            return true;
        }
        while self.covered < len {
            if self.covered > 0 {
                self.blocks.push(difference(
                    self.samples[self.covered - 1],
                    self.samples[self.covered],
                ));
            }
            self.covered += 1;
        }
        len >= 2 && self.blocks.knots() > knots
    }
}

/// Fewest knots of any linear or piecewise gate over a growing interval.
///
/// Between two knots the reconstruction's successive differences take at
/// most two adjacent values per channel (see `ForcedKnots`), and each sample
/// lies within `max_error` of it, knots exactly, so the samples' differences
/// there span at most `1 + 4 · max_error` per channel. The knots of a valid
/// gate therefore cut the interval's differences into contiguous blocks of
/// that spread. Because any part of such a block is one too, closing a block
/// only when the next difference does not fit yields the fewest blocks, and
/// a gate needs one knot more than that. Pushing differences in tick order
/// maintains the count as the interval's end grows.
struct DifferenceBlocks {
    spread: i16,
    blocks: usize,
    min: [i16; 3],
    max: [i16; 3],
}

impl DifferenceBlocks {
    fn new(max_error: u8) -> Self {
        Self {
            spread: 1 + 4 * i16::from(max_error),
            blocks: 0,
            min: [0; 3],
            max: [0; 3],
        }
    }

    fn push(&mut self, difference: [i16; 3]) {
        let min = [0, 1, 2].map(|channel| self.min[channel].min(difference[channel]));
        let max = [0, 1, 2].map(|channel| self.max[channel].max(difference[channel]));
        if self.blocks > 0 && (0..3).all(|channel| max[channel] - min[channel] <= self.spread) {
            self.min = min;
            self.max = max;
        } else {
            self.blocks += 1;
            self.min = difference;
            self.max = difference;
        }
    }

    /// The bound for an interval of at least two samples: a gate's two
    /// endpoint knots bracket one block, and each further block adds one.
    fn knots(&self) -> usize {
        self.blocks + 1
    }
}

/// Timeline samples that no gate interpolation can reconstruct within
/// `max_error` unless they are knots, as a prefix count.
///
/// Between two knots the decoder evaluates `start + round(d · t / span)` per
/// channel, which is `floor((a·t + b) / span)` up to sign. Successive values of
/// such a sequence differ by ⌊d/span⌋ or ⌈d/span⌉, so its second difference is
/// in {−1, 0, 1}. A sample reproduced within `max_error`, whose neighbours are
/// also within `max_error` (knots are exact), therefore has a second
/// difference of at most 1 + 4 · `max_error` on every channel. A sample that
/// exceeds this on some channel must be a knot of every valid linear or
/// piecewise gate covering it with both neighbours.
#[derive(Default)]
struct ForcedKnots {
    /// `prefix[i]` counts forced samples at positions below `i`.
    prefix: Vec<u32>,
    /// From the cost model: `P1` (per knot), `R1` (per raw sample),
    /// `P0 + 2 · P1` and `R0`.
    knot: usize,
    sample: usize,
    piecewise_fixed: usize,
    raw_fixed: usize,
}

impl ForcedKnots {
    /// `P1 · prefix[end - 1] + R1 · (len - end)` for an interval end `>= 1`.
    /// With `piecewise_possible` it restates, in unsigned arithmetic,
    /// `P0 + P1 · (count(start, end) + 2) <= R0 + R1 · (end - start)` for
    /// `end >= start + 2`.
    fn piecewise_key(&self, end: usize) -> Result<usize, Error> {
        self.weighted(self.prefix[end - 1], end)
    }

    /// Whether the end with the least `piecewise_key`, `key`, admits a
    /// piecewise gate from `start` no dearer than its raw gate:
    /// `key + P0 + 2 · P1 <= weighted(prefix[start + 1], start) + R0`.
    fn piecewise_possible(&self, start: usize, key: usize) -> Result<bool, Error> {
        let bound = self.weighted(self.prefix[start + 1], start)?;
        let add = |a: usize, b: usize| a.checked_add(b).ok_or(Error::Limit("compiler total cost"));
        Ok(add(key, self.piecewise_fixed)? <= add(bound, self.raw_fixed)?)
    }

    fn weighted(&self, forced: u32, position: usize) -> Result<usize, Error> {
        let len = self.prefix.len() - 1;
        (forced as usize)
            .checked_mul(self.knot)
            .and_then(|knots| {
                (len - position)
                    .checked_mul(self.sample)
                    .and_then(|samples| knots.checked_add(samples))
            })
            .ok_or(Error::Limit("compiler total cost"))
    }

    fn window(&self, start: usize, end: usize) -> ForcedWindow<'_> {
        ForcedWindow {
            prefix: &self.prefix[start..=end],
        }
    }
}

/// `ForcedKnots` restricted to one interval, indexed by offset within it.
#[derive(Clone, Copy)]
struct ForcedWindow<'a> {
    prefix: &'a [u32],
}

impl ForcedWindow<'_> {
    fn len(&self) -> usize {
        self.prefix.len() - 1
    }

    /// Forced offsets in `1..len - 1`. For an interval, the samples on either
    /// side of an interior offset are inside it, so every one is a real bound.
    fn interior_count(&self) -> usize {
        let len = self.len();
        if len < 3 {
            return 0;
        }
        (self.prefix[len - 1] - self.prefix[1]) as usize
    }
}

impl ForcedKnots {
    /// Recomputes the prefix counts for `samples`.
    fn fill(
        &mut self,
        samples: &[Rgb],
        max_error: u8,
        gate_costs: &GateCosts,
        limits: &Limits,
    ) -> Result<(), Error> {
        self.knot = gate_costs.piecewise_per_knot;
        self.sample = gate_costs.raw_per_sample;
        self.piecewise_fixed = gate_costs.piecewise(2)?;
        self.raw_fixed = gate_costs.raw_base;
        let n = samples.len();
        let prefix = &mut self.prefix;
        prefix.clear();
        reserve(prefix, n + 1, limits)?;
        let bound = 1 + 4 * i32::from(max_error);
        let mut count = 0u32;
        prefix.push(0);
        for position in 0..n {
            if position > 0 && position + 1 < n {
                let [before, here, after] =
                    [position - 1, position, position + 1].map(|index| samples[index]);
                let forced = (0..3).any(|channel| {
                    let second = i32::from(before[channel]) - 2 * i32::from(here[channel])
                        + i32::from(after[channel]);
                    second.abs() > bound
                });
                count += u32::from(forced);
            }
            prefix.push(count);
        }
        Ok(())
    }
}

/// Reusable buffers for `fit_piecewise`, kept across the intervals of one
/// pixel so that failed fits allocate nothing.
#[derive(Default)]
struct PiecewiseScratch {
    knots: Vec<(u32, Rgb)>,
    errors: Vec<u8>,
    intervals: Vec<KnotInterval>,
}

/// Greedy worst-sample knot insertion. Each insertion changes the
/// reconstruction only between the new knot's neighbours, so only those
/// intervals are re-evaluated; each interval keeps its first worst sample, so
/// the worst sample is the first maximum in tick order, as in a full rescan.
/// The fit stops as soon as the knots it already has, plus those its
/// intervals' difference blocks still require, exceed what the allowance
/// pays for. Work is charged as for a full rescan per iteration.
/// `scratch.errors` must hold the two-knot (linear) errors of `samples`.
#[allow(clippy::too_many_arguments)]
fn fit_piecewise(
    samples: &[Rgb],
    max_error: u8,
    maximum_cost: usize,
    gate_costs: &GateCosts,
    limits: &Limits,
    work: &mut Work,
    scratch: &mut PiecewiseScratch,
) -> Result<Option<Vec<(u32, Rgb)>>, Error> {
    // At least three knots are needed because the linear fit already failed.
    if maximum_cost < gate_costs.piecewise_min() || limits.max_knots < 3 {
        return Ok(None);
    }
    let last = samples.len() - 1;
    if scratch.errors.len() != samples.len() {
        return Err(Error::Invalid("piecewise initial errors"));
    }
    let cap = gate_costs.knot_cap(maximum_cost, limits);
    let mut knots = std::mem::take(&mut scratch.knots);
    knots.clear();
    reserve(&mut knots, 2, limits)?;
    knots.push((0, samples[0]));
    knots.push((last as u32, samples[last]));
    // Per knot interval, in tick order: its first worst sample and its
    // fewest difference blocks (`DifferenceBlocks`).
    let mut intervals = std::mem::take(&mut scratch.intervals);
    intervals.clear();
    reserve(&mut intervals, 1, limits)?;
    let (worst, worst_offset) = first_maximum(&scratch.errors, 0);
    intervals.push(KnotInterval {
        worst,
        worst_offset,
        blocks: difference_block_count(samples, 0, last, max_error),
    });
    // Knots that every later gate still needs inside the current intervals.
    let mut extra_knots = intervals[0].blocks - 1;
    profile! { planner_profile::bump(&planner_profile::totals::pw_needed_at_start, extra_knots as u64); }
    #[cfg(feature = "planner-profile")]
    let mut prof_iters = 0u64;
    let mut gate = Gate {
        start: 0,
        end: samples.len() as u32,
        reference: samples[0],
        kind: GateKind::PiecewiseLinear { knots },
    };
    let result = loop {
        profile! { prof_iters += 1; planner_profile::bump(&planner_profile::totals::pw_iters, 1); }
        work.charge(
            samples
                .len()
                .checked_mul(piecewise_knots(&gate)?.len() + 1)
                .ok_or(Error::Limit("piecewise fitting work"))?,
        )?;
        // The first maximum over all samples is the first maximum among the
        // intervals' first maxima (knot samples reproduce exactly).
        let mut worst_error = 0;
        let mut worst_offset = 0;
        let mut worst_interval = 0;
        for (index, interval) in intervals.iter().enumerate() {
            if interval.worst > worst_error {
                worst_error = interval.worst;
                worst_offset = interval.worst_offset;
                worst_interval = index;
            }
        }
        if worst_error <= max_error {
            break Some(piecewise_knots(&gate)?.clone());
        }
        let knots = piecewise_knots_mut(&mut gate)?;
        let new_len = knots.len() + 1;
        let new_cost = gate_costs.piecewise(new_len)?;
        if new_len > limits.max_knots || new_cost > maximum_cost {
            profile! {
                planner_profile::bump(&planner_profile::totals::pw_fail_cost, 1);
                planner_profile::bump(&planner_profile::totals::pw_fail_first, u64::from(prof_iters == 1));
            }
            break None;
        }
        if new_len
            .checked_mul(std::mem::size_of::<(u32, Rgb)>())
            .ok_or(Error::Limit("compiler knot allocation"))?
            > limits.max_output_bytes
        {
            return Err(Error::Limit("compiler knot allocation"));
        }
        // Knots are only ever added, and each interval's blocks need one
        // knot between every two of them: success within the cap is then
        // impossible.
        if knots.len() + extra_knots > cap {
            profile! {
                planner_profile::bump(&planner_profile::totals::pw_fail_cap, 1);
                planner_profile::bump(&planner_profile::totals::pw_fail_first, u64::from(prof_iters == 1));
            }
            break None;
        }
        knots
            .try_reserve(1)
            .map_err(|_| Error::Limit("compiler knot allocation"))?;
        intervals
            .try_reserve(1)
            .map_err(|_| Error::Limit("compiler knot allocation"))?;
        let insertion = worst_interval + 1;
        debug_assert_eq!(
            insertion,
            knots.partition_point(|&(offset, _)| offset < worst_offset)
        );
        knots.insert(insertion, (worst_offset, samples[worst_offset as usize]));
        // Only the two knot intervals adjacent to the new knot change.
        extra_knots -= intervals[worst_interval].blocks - 1;
        let split = [insertion - 1, insertion].map(|left| {
            let (start, end) = (knots[left], knots[left + 1]);
            let segment = Segment::new(start.1, end.1, end.0 - start.0);
            let (first, last) = (start.0 as usize, end.0 as usize);
            let mut interval = KnotInterval {
                worst: 0,
                worst_offset: start.0,
                blocks: difference_block_count(samples, first, last, max_error),
            };
            for offset in start.0 + 1..end.0 {
                let error = sample_error(samples[offset as usize], segment.at(offset - start.0));
                if error > interval.worst {
                    interval.worst = error;
                    interval.worst_offset = offset;
                }
            }
            interval
        });
        for interval in &split {
            extra_knots += interval.blocks - 1;
        }
        intervals[worst_interval] = split[0];
        intervals.insert(insertion, split[1]);
        debug_assert!(gate_topology_ok(&gate));
    };
    if let GateKind::PiecewiseLinear { knots } = gate.kind {
        scratch.knots = knots;
    }
    scratch.intervals = intervals;
    Ok(result)
}

/// One interval between adjacent knots of a piecewise candidate.
#[derive(Clone, Copy)]
struct KnotInterval {
    /// The largest sample error inside, and its first offset.
    worst: u8,
    worst_offset: u32,
    blocks: usize,
}

/// The largest error and its first offset at or after `from`.
fn first_maximum(errors: &[u8], from: usize) -> (u8, u32) {
    let mut worst = (0, from as u32);
    for (offset, &error) in errors.iter().enumerate().skip(from) {
        if error > worst.0 {
            worst = (error, offset as u32);
        }
    }
    worst
}

/// Fewest difference blocks of `samples[start..=end]`, at least one.
fn difference_block_count(samples: &[Rgb], start: usize, end: usize, max_error: u8) -> usize {
    let mut blocks = DifferenceBlocks::new(max_error);
    for position in start..end {
        blocks.push(difference(samples[position], samples[position + 1]));
    }
    blocks.blocks.max(1)
}

fn gate_topology_ok(gate: &Gate) -> bool {
    gate.validate().is_ok()
}

fn piecewise_knots(gate: &Gate) -> Result<&Vec<(u32, Rgb)>, Error> {
    match &gate.kind {
        GateKind::PiecewiseLinear { knots } => Ok(knots),
        _ => Err(Error::Invalid("piecewise candidate")),
    }
}

fn piecewise_knots_mut(gate: &mut Gate) -> Result<&mut Vec<(u32, Rgb)>, Error> {
    match &mut gate.kind {
        GateKind::PiecewiseLinear { knots } => Ok(knots),
        _ => Err(Error::Invalid("piecewise candidate")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fast_segment_interpolation_is_exact() {
        // The per-channel delta depends only on (end - start, offset, span);
        // start 0/255 cover both signs. Every fast-path case is checked.
        for span in 1..=Segment::FAST_SPAN {
            for difference in 0..=255u8 {
                for (start, end) in [(0, difference), (255, 255 - difference)] {
                    let segment = Segment::new([start; 3], [end; 3], span);
                    for offset in 0..=span {
                        assert_eq!(
                            segment.at(offset),
                            interpolate_rgb([start; 3], [end; 3], offset, span),
                            "start {start} end {end} offset {offset} span {span}"
                        );
                    }
                }
            }
        }
        // Mixed channels, mid-range starts and the large-span fallback.
        let mut state = 0x2545_f491_u32;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            state
        };
        for _ in 0..200_000 {
            let start = [next() as u8, next() as u8, next() as u8];
            let end = [next() as u8, next() as u8, next() as u8];
            let span = 1 + next() % 600;
            let offset = next() % (span + 1);
            assert_eq!(
                Segment::new(start, end, span).at(offset),
                interpolate_rgb(start, end, offset, span)
            );
        }
    }

    #[test]
    fn optional_curve_work_exhaustion_returns_the_dense_scene() {
        let video = Video {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frames: vec![vec![[10, 10, 10]], vec![[20, 20, 20]]],
        };
        let dense = Scene {
            field: Programme {
                width: 1,
                height: 1,
                timebase_num: 1,
                timebase_den: 1,
                frame_count: 2,
                pixels: vec![vec![Gate {
                    start: 0,
                    end: 2,
                    reference: [10, 10, 10],
                    kind: GateKind::Constant,
                }]],
            },
            modulation: Some(Modulation {
                curves: vec![ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0, 0, 0]), (1, [10, 10, 10])],
                }],
                assignments: vec![0],
            }),
            motion: Vec::new(),
            gain: None,
            regional_gain: None,
        };
        let mut work = Work::new(1);
        let selected = curve_fit_or_dense(
            &video,
            dense.clone(),
            &SceneCompileOptions::default(),
            &Limits::default(),
            &mut work,
        )
        .unwrap();
        assert_eq!(selected, dense);
    }

    fn video(timelines: &[Vec<u8>]) -> Video {
        Video {
            width: timelines.len() as u32,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames: (0..timelines[0].len())
                .map(|tick| timelines.iter().map(|p| [p[tick]; 3]).collect())
                .collect(),
        }
    }

    fn assert_error(video: &Video, programme: &Programme, threshold: u8) {
        for (tick, frame) in video.frames.iter().enumerate() {
            for (pixel, &expected) in frame.iter().enumerate() {
                let gate = programme.pixels[pixel]
                    .iter()
                    .find(|gate| gate.start <= tick as u32 && (tick as u32) < gate.end)
                    .expect("gate coverage");
                let actual = gate.sample(tick as u32).expect("valid gate");
                assert!(sample_error(expected, actual) <= threshold);
            }
        }
    }

    #[test]
    fn independently_timed_constant_linear_and_cut() {
        let source = video(&[
            vec![17; 32],
            (0..32).map(|t| t * 3).collect(),
            (0..32).map(|t| if t < 11 { 0 } else { 255 }).collect(),
        ]);
        let result = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(matches!(result.pixels[0][0].kind, GateKind::Constant));
        assert!(matches!(result.pixels[1][0].kind, GateKind::Linear { .. }));
        assert_eq!(result.pixels[0].len(), 1);
        assert_eq!(result.pixels[2].len(), 2);
        assert_eq!(result.pixels[2][0].end, 11);
        assert_error(&source, &result, 0);
    }

    #[test]
    fn piecewise_is_opt_in_and_a_pure_ramp_skips_the_search() {
        let source = video(&[(0..49)
            .map(|tick| {
                let phase = tick % 16;
                if phase <= 8 {
                    phase * 10
                } else {
                    (16 - phase) * 10
                }
            })
            .collect()]);
        let plain = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(plain.pixels[0]
            .iter()
            .all(|gate| !matches!(gate.kind, GateKind::PiecewiseLinear { .. })));
        assert_error(&source, &plain, 0);
        let opted = CompileOptions {
            piecewise: true,
            ..CompileOptions::default()
        };
        let result = compile(&source, &opted, &Limits::default()).unwrap();
        assert!(result.pixels[0]
            .iter()
            .any(|gate| matches!(gate.kind, GateKind::PiecewiseLinear { .. })));
        assert_error(&source, &result, 0);

        let ramp = video(&[(0..16).map(|tick| tick * 3).collect()]);
        let planned = compile(&ramp, &CompileOptions::default(), &Limits::default()).unwrap();
        assert_eq!(planned.pixels[0].len(), 1);
        assert!(matches!(
            planned.pixels[0][0].kind,
            GateKind::Linear { end } if end == [45, 45, 45]
        ));
        assert_error(&ramp, &planned, 0);

        // A one-level break in an otherwise constant step is not one linear
        // gate. The search still plans it, and the samples come back exactly.
        let broken = video(&[vec![100, 102, 104, 106, 108, 111, 112, 114]]);
        let repaired = compile(&broken, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(
            repaired.pixels[0].len() > 1
                || !matches!(repaired.pixels[0][0].kind, GateKind::Linear { .. })
        );
        assert_error(&broken, &repaired, 0);
    }

    /// The farthest exact line is a legal gate and still the wrong cut.
    /// `[5, 5, 6, 6, 6]` interpolates exactly, but taking it leaves
    /// `[6, 6, 5, 5, 5]`, which is no longer one line. Stopping one sample
    /// earlier leaves `[6, 6, 6, 5, 5, 5]`, which is one line, and that
    /// partition is cheaper. A flat tail has the same cost either way; the
    /// search keeps the shorter line.
    #[test]
    fn farthest_exact_line_loses_to_a_shorter_cut() {
        let split = video(&[vec![5, 5, 6, 6, 6, 6, 5, 5, 5]]);
        let planned = compile(&split, &CompileOptions::default(), &Limits::default()).unwrap();
        assert_eq!(planned.pixels[0].len(), 2);
        assert!(matches!(
            planned.pixels[0][0].kind,
            GateKind::Linear { end } if end == [6, 6, 6]
        ));
        assert_eq!(planned.pixels[0][0].end, 4);
        assert!(matches!(
            planned.pixels[0][1].kind,
            GateKind::Linear { end } if end == [5, 5, 5]
        ));
        assert_error(&split, &planned, 0);

        let plateau = video(&[vec![5, 7, 8, 10, 10]]);
        let tied = compile(&plateau, &CompileOptions::default(), &Limits::default()).unwrap();
        assert_eq!(tied.pixels[0].len(), 2);
        assert_eq!(tied.pixels[0][0].end, 3);
        assert!(matches!(tied.pixels[0][0].kind, GateKind::Linear { .. }));
        assert!(matches!(tied.pixels[0][1].kind, GateKind::Constant));
        assert_error(&plateau, &tied, 0);
    }

    #[test]
    fn noisy_timeline_uses_exact_raw_fallback() {
        let source = video(&[vec![0, 255, 31, 201, 7, 159, 42, 222, 19, 143, 88, 251]]);
        let result = compile(&source, &CompileOptions::default(), &Limits::default()).unwrap();
        assert!(result.pixels[0]
            .iter()
            .any(|gate| matches!(gate.kind, GateKind::Raw { .. })));
        assert_error(&source, &result, 0);
    }

    #[test]
    fn lossy_threshold_is_per_channel_and_fitting_is_repeatable() {
        let source = video(&[vec![100, 102, 101, 99, 100, 98, 101, 102]]);
        let options = CompileOptions {
            max_error: 2,
            ..CompileOptions::default()
        };
        let a = compile(&source, &options, &Limits::default()).unwrap();
        let b = compile(&source, &options, &Limits::default()).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.pixels[0].len(), 1);
        assert!(matches!(a.pixels[0][0].kind, GateKind::Constant));
        assert_error(&source, &a, 2);
    }

    #[test]
    fn rejects_invalid_options_and_exhausted_budget() {
        let source = video(&[vec![7; 4]]);
        let invalid = CompileOptions {
            max_segment_frames: 0,
            ..CompileOptions::default()
        };
        assert!(matches!(
            compile(&source, &invalid, &Limits::default()),
            Err(Error::Invalid(_))
        ));
        let bounded = CompileOptions {
            max_work: 1,
            ..CompileOptions::default()
        };
        assert!(matches!(
            compile(&source, &bounded, &Limits::default()),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn finite_generated_corpus_obeys_error_thresholds() {
        let mut seed = 1234567u32;
        for length in 1..25 {
            let timeline = (0..length)
                .map(|_| {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    (seed >> 24) as u8
                })
                .collect();
            let source = video(&[timeline]);
            for threshold in [0, 1, 7, 32] {
                let options = CompileOptions {
                    max_error: threshold,
                    ..CompileOptions::default()
                };
                let result = compile(&source, &options, &Limits::default()).unwrap();
                assert_error(&source, &result, threshold);
            }
        }
    }

    fn translating_source() -> Video {
        let width = 16u32;
        let height = 8u32;
        let frames = (0..40)
            .map(|tick| {
                let mut frame: Vec<Rgb> = (0..height)
                    .flat_map(|y| (0..width).map(move |x| [(x * 3) as u8, (y * 5) as u8, 40]))
                    .collect();
                let left = tick % 14;
                for y in 0..3 {
                    for x in 0..3 {
                        frame[((2 + y) * width + left + x) as usize] =
                            [(220 + x) as u8, (y * 20) as u8, 60];
                    }
                }
                frame
            })
            .collect();
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 30,
            frames,
        }
    }

    #[test]
    fn motion_extracts_exact_reused_appearance_and_reveals_background() {
        let source = translating_source();
        let limits = Limits::default();
        let options = SceneCompileOptions::default();
        let scene = compile_scene(&source, &options, &limits).unwrap();
        assert_eq!(scene.motion.len(), 1);
        assert_eq!(scene.motion[0].width, 3);
        assert_eq!(scene.motion[0].height, 3);
        assert!(scene.field.pixels.iter().all(|gates| gates.len() == 1));
        let independent = Scene {
            field: compile(&source, &options.pixels, &limits).unwrap(),
            modulation: None,
            motion: Vec::new(),
            gain: None,
            regional_gain: None,
        };
        let encoding = vvf_container::EncodeOptions {
            shared_functions: options.shared_functions,
            subspacing: options.subspacing,
            regions: options.regions,
            dcss: options.dcss,
            null_classing: options.null_classing,
        };
        let original_bytes = vvf_container::encode_scene(&independent, &encoding, &limits).unwrap();
        let cached_bytes = vvf_container::encode_scene(&scene, &encoding, &limits).unwrap();
        assert!(cached_bytes.len() < original_bytes.len());
        let decoded = vvf_container::parse_scene(&cached_bytes, &limits).unwrap();
        let decoder = vvf_decoder::Decoder::new_scene(decoded, limits).unwrap();
        for (tick, expected) in source.frames.iter().enumerate() {
            assert_eq!(decoder.decode_frame(tick as u32).unwrap(), *expected);
        }
        // At tick zero this address contains the object. Later it exposes the
        // observed stationary background, which the persistent gate retains.
        assert_eq!(scene.field.pixels[2 * 16][0].reference, [0, 10, 40]);
    }

    #[test]
    fn disabled_motion_preserves_independent_pixel_programme() {
        let source = translating_source();
        let options = SceneCompileOptions {
            motion_cache: false,
            shared_functions: false,
            ..SceneCompileOptions::default()
        };
        let scene = compile_scene(&source, &options, &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
        assert_eq!(
            scene.field,
            compile(&source, &options.pixels, &Limits::default()).unwrap()
        );
    }

    #[test]
    fn repeated_exact_delta_trajectories_use_shared_modulation() {
        let width = 24u32;
        let deltas: Vec<i16> = (0..24)
            .map(|tick| (((tick * 37 + tick * tick * 11) % 41) as i16) - 20)
            .collect();
        let frames = (0..deltas.len())
            .map(|tick| {
                (0..width as usize)
                    .map(|pixel| {
                        let base = [100 + (pixel % 20) as u8, 130, 160];
                        [
                            (i16::from(base[0]) + deltas[tick]) as u8,
                            (i16::from(base[1]) + deltas[tick]) as u8,
                            (i16::from(base[2]) + deltas[tick]) as u8,
                        ]
                    })
                    .collect()
            })
            .collect();
        let source = Video {
            width,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frames,
        };
        let limits = Limits::default();
        let options = SceneCompileOptions {
            motion_cache: false,
            ..SceneCompileOptions::default()
        };
        let scene = compile_scene(&source, &options, &limits).unwrap();
        let modulation = scene.modulation.as_ref().expect("shared curve selected");
        assert_eq!(modulation.curves.len(), 1);
        assert!(modulation.assignments.iter().all(|&id| id == 0));
        let bytes =
            vvf_container::encode_scene(&scene, &vvf_container::EncodeOptions::default(), &limits)
                .unwrap();
        let decoded = vvf_container::parse_scene(&bytes, &limits).unwrap();
        let decoder = vvf_decoder::Decoder::new_scene(decoded, limits).unwrap();
        for (tick, expected) in source.frames.iter().enumerate() {
            assert_eq!(decoder.decode_frame(tick as u32).unwrap(), *expected);
        }

        let disabled = SceneCompileOptions {
            max_break_diff_depth: 0,
            ..options
        };
        let no_modulation = compile_scene(&source, &disabled, &limits).unwrap();
        assert!(no_modulation.modulation.is_none());
    }

    #[test]
    fn tiny_motion_is_rejected_when_container_overhead_exceeds_savings() {
        let source = video(&[vec![0, 255, 0]]);
        let scene =
            compile_scene(&source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
    }

    #[test]
    fn changing_appearance_or_interior_absence_retains_pixel_fallback() {
        let mut changing = translating_source();
        changing.frames[10][2 * 16 + 10] = [7, 8, 9];
        let mut absent = translating_source();
        for y in 0..3 {
            for x in 0..3 {
                let source_x = 10 + x;
                absent.frames[10][(2 + y) * 16 + source_x] =
                    [(source_x * 3) as u8, ((2 + y) * 5) as u8, 40];
            }
        }
        for source in [&changing, &absent] {
            let scene =
                compile_scene(source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
            assert!(scene.motion.is_empty());
            assert_error(source, &scene.field, 0);
        }
    }

    #[test]
    fn no_majority_background_retains_exact_independent_fallback() {
        let source = video(&[vec![0, 255, 0, 255, 0, 255]]);
        let scene =
            compile_scene(&source, &SceneCompileOptions::default(), &Limits::default()).unwrap();
        assert!(scene.motion.is_empty());
        assert_error(&source, &scene.field, 0);
    }

    /// VVF-DTS-001 P2: planning with borrowed helpers gives the serial
    /// programme and work, and fails with `Limit` exactly when the serial
    /// planner does, under every budget that binds.
    #[test]
    fn helped_planning_is_the_serial_plan_under_every_budget() {
        let width = 40usize;
        let height = 9usize;
        let video = Video {
            width: width as u32,
            height: height as u32,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0usize..14)
                .map(|tick| {
                    (0..width * height)
                        .map(|pixel| {
                            let value = match pixel % 5 {
                                0 => 40,
                                1 => 20 + tick * 7,
                                2 => {
                                    if tick < 6 {
                                        10
                                    } else {
                                        90
                                    }
                                }
                                3 => (pixel * 31 + tick * 73) % 251,
                                _ => (tick * tick + pixel) % 60,
                            };
                            [value as u8, (value / 2) as u8, 255 - value as u8]
                        })
                        .collect()
                })
                .collect(),
        };
        let serial_of = |options: &CompileOptions, limits: &Limits, budget: usize| {
            let mut work = Work::new(budget);
            let result = compile_pixels_serial(&video, options, limits, &mut work);
            (result, work.remaining)
        };
        let full = serial_of(
            &CompileOptions::default(),
            &Limits::default(),
            usize::MAX / 2,
        )
        .0
        .unwrap();
        let gates: usize = full.pixels.iter().map(Vec::len).sum();
        let mut cases = Vec::new();
        for max_error in [0, 4] {
            let options = CompileOptions {
                max_error,
                ..CompileOptions::default()
            };
            cases.push((options.clone(), Limits::default(), usize::MAX / 2));
            for g in [gates / 2, gates - 1, gates, gates + 1] {
                cases.push((
                    options.clone(),
                    Limits {
                        max_gates: g,
                        ..Limits::default()
                    },
                    usize::MAX / 2,
                ));
            }
            for k in [0, 1, 5] {
                cases.push((
                    options.clone(),
                    Limits {
                        max_knots: k,
                        ..Limits::default()
                    },
                    usize::MAX / 2,
                ));
            }
            for bytes in [40_000, 90_000, 200_000] {
                cases.push((
                    options.clone(),
                    Limits {
                        max_output_bytes: bytes,
                        ..Limits::default()
                    },
                    usize::MAX / 2,
                ));
            }
            for budget in [5_000, 200_000, 2_000_000] {
                cases.push((options.clone(), Limits::default(), budget));
            }
        }
        let (mut succeeded, mut limited) = (0, 0);
        for (options, limits, budget) in cases {
            let (serial, serial_left) = serial_of(&options, &limits, budget);
            match &serial {
                Ok(_) => succeeded += 1,
                Err(_) => limited += 1,
            }
            // 0 helpers: the chunked path a late-joining plan takes before
            // any worker is offered (VVF-TAIL-001 T2).
            for helpers in [0, 1, 2, 7] {
                let mut work = Work::new(budget);
                let pixels = (|| {
                    work.charge(video.frames[0].len() * video.frames.len())?;
                    plan_pixels_helped(
                        &video,
                        &options,
                        &limits,
                        &mut work,
                        helpers::Permit::forced(helpers),
                    )
                })();
                match &serial {
                    Ok(programme) => {
                        assert_eq!(pixels.as_ref().ok(), Some(&programme.pixels));
                        assert_eq!(work.remaining, serial_left);
                    }
                    Err(Error::Limit(_)) => {
                        assert!(matches!(pixels, Err(Error::Limit(_))), "{pixels:?}");
                    }
                    Err(error) => panic!("unexpected serial error {error:?}"),
                }
            }
        }
        // Every kind of budget both binds and doesn't somewhere above.
        assert!(
            succeeded >= 8 && limited >= 8,
            "{succeeded} ok, {limited} limited"
        );
        // The lossless cases above reused twins' plans (VVF-BB P1).
        assert!(plan_reuse::take_stats().1 > 0, "no twin plan was reused");
        // Workers offered while a plan runs join it (T2), and the
        // programme is still the serial one.
        let (serial, serial_left) = serial_of(
            &CompileOptions::default(),
            &Limits::default(),
            usize::MAX / 2,
        );
        // Reuse would leave this small fixture too few chunks to join.
        plan_reuse::set_enabled(false);
        helpers::set_late_join(true);
        helpers::take_late_stats();
        helpers::offer(3);
        let mut work = Work::new(usize::MAX / 2);
        let pixels = (|| {
            work.charge(video.frames[0].len() * video.frames.len())?;
            plan_pixels_helped(
                &video,
                &CompileOptions::default(),
                &Limits::default(),
                &mut work,
                helpers::Permit::forced(0),
            )
        })();
        helpers::offer(0);
        plan_reuse::set_enabled(true);
        assert_eq!(pixels.ok(), Some(serial.unwrap().pixels));
        assert_eq!(work.remaining, serial_left);
        assert!(
            helpers::take_late_stats() > 0,
            "no worker joined the running plan"
        );
    }

    /// VVF-BB P1: a timeline shifted by a constant colour offset gets the
    /// shifted plan and is charged exactly the same work, under both gate
    /// cost tables, so reusing a twin's plan replays a serial plan.
    #[test]
    fn twin_timelines_get_the_shifted_plan_and_the_same_work() {
        let shapes: Vec<Vec<[i16; 3]>> = vec![
            (0..40)
                .map(|t| [t * 3 % 50, (t * t) % 37, -(t % 9)])
                .collect(),
            (0..40)
                .map(|t| if t < 17 { [0, 0, 0] } else { [30, -12, 5] })
                .collect(),
            (0..40)
                .map(|t| [(t * 37 % 61) - 30, (t * 23 % 41) - 20, t % 3])
                .collect(),
            (0..40).map(|t| [t, t, t]).collect(),
        ];
        let limits = Limits::default();
        for gate_costs in [GateCosts::FIXED_WIDTH, GateCosts::GATE_SPARSE] {
            let options = CompileOptions {
                gate_costs,
                ..CompileOptions::default()
            };
            for shape in &shapes {
                let timeline = |base: [i16; 3]| -> Vec<Rgb> {
                    shape
                        .iter()
                        .map(|d| {
                            [
                                (base[0] + d[0]) as u8,
                                (base[1] + d[1]) as u8,
                                (base[2] + d[2]) as u8,
                            ]
                        })
                        .collect()
                };
                let plan = |samples: &[Rgb]| {
                    let mut work = Work::new(usize::MAX / 2);
                    let (gates, bytes) = plan_pixel(
                        samples,
                        &options,
                        &limits,
                        &mut work,
                        usize::MAX / 2,
                        limits.max_gates,
                        limits.max_knots,
                    )
                    .unwrap();
                    (gates, bytes, work.charged)
                };
                let (head, head_bytes, head_work) = plan(&timeline([60, 70, 80]));
                for by in [[1i16, 0, 0], [-25, 40, 7], [100, -30, 120], [0, 0, 0]] {
                    let base = [60 + by[0], 70 + by[1], 80 + by[2]];
                    let (gates, bytes, work) = plan(&timeline(base));
                    assert_eq!(shift_gates(&head, by), Some(gates), "{shape:?} {by:?}");
                    assert_eq!((bytes, work), (head_bytes, head_work), "{shape:?} {by:?}");
                }
            }
        }
    }
}
