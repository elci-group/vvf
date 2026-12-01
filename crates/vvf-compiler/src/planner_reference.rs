// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Test-only reference: the per-pixel planner as it was before the
//! VVF-TD-003 Phase 0c throughput work, which evaluated every candidate
//! interval directly. `plan_pixel` must select exactly the same gates.
//! The planner loop and the greedy piecewise fitter are kept verbatim; the
//! constant statistics and linear tests they call are unchanged by 0c.
#![allow(clippy::all)]

use super::*;

pub(crate) fn reference_plan_pixel(
    samples: &[Rgb],
    options: &CompileOptions,
    limits: &Limits,
    work: &mut Work,
    output_budget: usize,
    gate_budget: usize,
    knot_budget: usize,
) -> Result<(Vec<Gate>, usize), Error> {
    let gate_costs = &options.gate_costs;
    gate_costs.validate()?;
    let n = samples.len();
    work.charge(n)?;
    let count = n.checked_add(1).ok_or(Error::Limit("compiler DP"))?;
    let mut costs = Vec::new();
    reserve(&mut costs, count, limits)?;
    costs.resize(count, usize::MAX);
    costs[n] = 0;
    let mut choices = Vec::new();
    reserve(&mut choices, n, limits)?;
    choices.resize_with(n, || None);
    let mut piecewise = PiecewiseScratch::default();
    for start in (0..n).rev() {
        let last = n.min(start.saturating_add(options.max_segment_frames));
        // Running per-channel sums and bounds of samples[start..end]: the
        // constant candidate's mean and fit test become O(1) per interval.
        let mut section_stats = SectionStats::default();
        for end in start + 1..=last {
            work.charge(1)?;
            let section = &samples[start..end];
            let len = section.len();
            section_stats.push(section[len - 1]);
            let raw_cost = gate_costs.raw(len)?;
            // Raw is always valid. Choosing it first permits cheaper modes to
            // replace it, including the one-sample constant candidate.
            consider(
                &mut costs,
                &mut choices,
                start,
                Choice {
                    end,
                    reference: section[0],
                    model: Model::Raw,
                },
                raw_cost,
            )?;
            // Work is charged as the direct mean and fit scan would charge it,
            // so budget outcomes are independent of this optimisation.
            work.charge(len)?;
            let reference = section_stats.mean();
            work.charge(len)?;
            if section_stats.constant_fits(reference, options.max_error) {
                consider(
                    &mut costs,
                    &mut choices,
                    start,
                    Choice {
                        end,
                        reference,
                        model: Model::Constant,
                    },
                    gate_costs.constant,
                )?;
                // Linear/piecewise cannot be cheaper than a constant for the
                // same interval, so fitting them would provide no benefit.
                continue;
            }
            if len < 2 {
                continue;
            }
            // Linear (15 B) is the cheapest remaining model and piecewise costs
            // at least 37 B. If linear cannot replace the current choice (by
            // cost, or by rank on a tie), no remaining model can. The skipped
            // linear test's work is charged; piecewise would have returned
            // before charging, since its allowance is then below 37 B.
            let linear_total = costs[end]
                .checked_add(gate_costs.linear)
                .ok_or(Error::Limit("compiler total cost"))?;
            if linear_total > costs[start]
                || (linear_total == costs[start]
                    && !matches!(&choices[start], Some(old) if rank(&old.model) > 1))
            {
                work.charge(len)?;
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
            let attempt_piecewise = options.piecewise
                && maximum_cost >= gate_costs.piecewise_min()
                && limits.max_knots >= 3;
            // The two-knot piecewise reconstruction is the linear gate, so when
            // piecewise will be attempted the linear test records every
            // sample's error and the fitter starts from them.
            linear.validate()?;
            let linear_fits = if attempt_piecewise {
                linear_errors(section, options.max_error, work, &mut piecewise.errors)?
            } else {
                linear_fits(section, options.max_error, work)?
            };
            if linear_fits {
                consider(
                    &mut costs,
                    &mut choices,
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
            if let Some(knots) = reference_fit_piecewise(
                section,
                options.max_error,
                maximum_cost,
                gate_costs,
                limits,
                work,
                &mut piecewise,
            )? {
                let cost = gate_costs.piecewise(knots.len())?;
                consider(
                    &mut costs,
                    &mut choices,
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
    Ok((gates, output_bytes))
}

/// Greedy worst-sample knot insertion. Each insertion changes the
/// reconstruction only between the new knot's neighbours, so only those
/// errors are recomputed; the worst sample is the first maximum in tick order,
/// as in a full rescan. Work is charged as for a full rescan per iteration.
/// `scratch.errors` must hold the two-knot (linear) errors of `samples`.
fn reference_fit_piecewise(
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
    if scratch.errors.len() != samples.len() {
        return Err(Error::Invalid("piecewise initial errors"));
    }
    let mut knots = std::mem::take(&mut scratch.knots);
    knots.clear();
    reserve(&mut knots, 2, limits)?;
    knots.push((0, samples[0]));
    knots.push(((samples.len() - 1) as u32, samples[samples.len() - 1]));
    let mut errors = std::mem::take(&mut scratch.errors);
    let mut gate = Gate {
        start: 0,
        end: samples.len() as u32,
        reference: samples[0],
        kind: GateKind::PiecewiseLinear { knots },
    };
    // Offsets whose reconstruction changed since `errors` was last updated.
    let mut dirty = 0..0;
    let result = loop {
        work.charge(
            samples
                .len()
                .checked_mul(piecewise_knots(&gate)?.len() + 1)
                .ok_or(Error::Limit("piecewise fitting work"))?,
        )?;
        // Samples between two adjacent knots are reconstructed by the gate
        // interpolation between them (knot samples reproduce exactly).
        for pair in dirty.clone().map(|i| [i, i + 1]) {
            let knots = piecewise_knots(&gate)?;
            let (left, right) = (knots[pair[0]], knots[pair[1]]);
            let segment = Segment::new(left.1, right.1, right.0 - left.0);
            for offset in left.0 + 1..right.0 {
                errors[offset as usize] =
                    sample_error(samples[offset as usize], segment.at(offset - left.0));
            }
            errors[right.0 as usize] = 0;
        }
        let mut worst_error = 0;
        let mut worst_offset = 0;
        for (offset, &error) in errors.iter().enumerate() {
            if error > worst_error {
                worst_error = error;
                worst_offset = offset;
            }
        }
        if worst_error <= max_error {
            break Some(piecewise_knots(&gate)?.clone());
        }
        let knots = piecewise_knots_mut(&mut gate)?;
        let new_len = knots.len() + 1;
        let new_cost = gate_costs.piecewise(new_len)?;
        if new_len > limits.max_knots || new_cost > maximum_cost {
            break None;
        }
        if new_len
            .checked_mul(std::mem::size_of::<(u32, Rgb)>())
            .ok_or(Error::Limit("compiler knot allocation"))?
            > limits.max_output_bytes
        {
            return Err(Error::Limit("compiler knot allocation"));
        }
        knots
            .try_reserve(1)
            .map_err(|_| Error::Limit("compiler knot allocation"))?;
        let insertion = knots.partition_point(|&(offset, _)| offset < worst_offset as u32);
        knots.insert(insertion, (worst_offset as u32, samples[worst_offset]));
        // Only the two knot intervals adjacent to the new knot change.
        dirty = insertion - 1..insertion + 1;
        debug_assert!(gate_topology_ok(&gate));
    };
    if let GateKind::PiecewiseLinear { knots } = gate.kind {
        scratch.knots = knots;
    }
    scratch.errors = errors;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic generator (64-bit LCG, high bits).
    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self) -> u32 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) as u32
        }

        fn below(&mut self, bound: u32) -> u32 {
            self.next() % bound
        }

        fn sample(&mut self, level: Rgb, spread: u8) -> Rgb {
            level.map(|value| {
                let offset = self.below(u32::from(spread) * 2 + 1) as i32 - i32::from(spread);
                (i32::from(value) + offset).clamp(0, 255) as u8
            })
        }

        fn colour(&mut self, grey: bool) -> Rgb {
            let first = self.below(256) as u8;
            if grey {
                [first; 3]
            } else {
                [first, self.below(256) as u8, self.below(256) as u8]
            }
        }
    }

    /// Timelines built from pieces that exercise every gate model and the
    /// pruning bounds: identical runs, single steps, exact ramps (which the
    /// decoder interpolation reproduces), small noise, and arbitrary values.
    fn timeline(rng: &mut Lcg, len: usize) -> Vec<Rgb> {
        let grey = rng.below(2) == 0;
        let mut samples = Vec::with_capacity(len);
        let mut level = rng.colour(grey);
        while samples.len() < len {
            let piece = (1 + rng.below(24) as usize).min(len - samples.len());
            match rng.below(8) {
                0 => samples.extend(std::iter::repeat(level).take(piece)),
                1 => {
                    level = rng.sample(level, 2);
                    samples.extend(std::iter::repeat(level).take(piece));
                }
                2 | 3 => {
                    let target = if rng.below(2) == 0 {
                        rng.sample(level, 12)
                    } else {
                        rng.colour(grey)
                    };
                    let span = piece.max(2) as u32 - 1;
                    for offset in 0..piece as u32 {
                        samples.push(interpolate_rgb(level, target, offset, span));
                    }
                    level = target;
                }
                6 | 7 => {
                    // Chained exact ramps that turn: piecewise gates with
                    // several knots undercut a chain of linear gates here.
                    let mut left = piece.max(6);
                    while left > 0 && samples.len() < len {
                        let span = (2 + rng.below(6)).min(left as u32);
                        let target = rng.sample(level, 20);
                        for offset in 0..span {
                            if samples.len() < len {
                                samples.push(interpolate_rgb(level, target, offset, span));
                            }
                        }
                        level = target;
                        left -= span as usize;
                    }
                }
                4 => {
                    let spread = 1 + rng.below(3) as u8;
                    for _ in 0..piece {
                        samples.push(rng.sample(level, spread));
                    }
                }
                _ => {
                    for _ in 0..piece {
                        samples.push(rng.colour(grey));
                    }
                }
            }
        }
        samples
    }

    /// A random cost model that `GateCosts::validate` accepts, at unit
    /// scales from bytes to 1/256 bit, including the boundary cases where
    /// the validated inequalities hold with equality.
    fn random_costs(rng: &mut Lcg) -> GateCosts {
        let scale = [1usize, 8, 256][rng.below(3) as usize];
        // Each draw is 1 + scale · [0, limit); `extra` is 0 or a draw.
        let mut pick = |limit: u32, optional: bool| {
            if optional && rng.below(2) == 0 {
                0
            } else {
                1 + rng.below(limit) as usize * scale
            }
        };
        let constant = pick(40, false);
        let raw_per_sample = pick(30, false);
        let piecewise_per_knot = pick(40, false);
        let linear = constant + pick(20, true);
        let raw_base = constant.saturating_sub(raw_per_sample) + pick(40, true);
        let piecewise_base = linear.saturating_sub(3 * piecewise_per_knot) + pick(40, true);
        let costs = GateCosts {
            constant,
            linear,
            raw_base,
            raw_per_sample,
            piecewise_base,
            piecewise_per_knot,
        };
        costs.validate().unwrap();
        costs
    }

    #[test]
    fn invalid_cost_models_are_refused() {
        let valid = GateCosts::FIXED_WIDTH;
        valid.validate().unwrap();
        for invalid in [
            GateCosts {
                constant: 0,
                ..valid
            },
            GateCosts {
                raw_per_sample: 0,
                ..valid
            },
            GateCosts {
                piecewise_per_knot: 0,
                ..valid
            },
            GateCosts {
                constant: 16,
                ..valid
            },
            GateCosts {
                raw_base: 8,
                ..valid
            },
            GateCosts {
                piecewise_base: 0,
                piecewise_per_knot: 4,
                ..valid
            },
            GateCosts {
                linear: GateCosts::MAX_COST + 1,
                ..valid
            },
        ] {
            assert!(invalid.validate().is_err(), "{invalid:?}");
            let options = CompileOptions {
                gate_costs: invalid,
                ..CompileOptions::default()
            };
            assert!(plan_pixel(
                &[[1, 2, 3]],
                &options,
                &Limits::default(),
                &mut Work::new(usize::MAX),
                usize::MAX,
                usize::MAX,
                usize::MAX,
            )
            .is_err());
        }
    }

    #[test]
    fn planner_selects_exactly_the_reference_gates() {
        let mut rng = Lcg(0x5644_4633_5f30_63);
        let mut scratch = PlanScratch::default();
        // Gates selected per model (constant, linear, piecewise, raw).
        let mut models = [0usize; 4];
        for case in 0..6000 {
            let len = 1 + rng.below(if case % 10 == 0 { 140 } else { 70 }) as usize;
            let samples = timeline(&mut rng, len);
            // Half the cases plan with fixed-width costs, half with a random
            // cost model that `GateCosts::validate` accepts (VVF-TD-004
            // Phase 2): the pruning must stay exact for every such model.
            let gate_costs = if case % 2 == 0 {
                GateCosts::FIXED_WIDTH
            } else {
                random_costs(&mut rng)
            };
            let options = CompileOptions {
                max_error: [0, 0, 0, 1, 2, 3, 7][rng.below(7) as usize],
                max_segment_frames: [1, 2, 3, 5, 9, 16, 33, 64][rng.below(8) as usize],
                max_work: usize::MAX,
                gate_costs,
                piecewise: true,
            };
            let limits = Limits {
                max_knots: [2, 3, 4, 6, 16_777_216][rng.below(5) as usize],
                ..Limits::default()
            };
            let budgets = (limits.max_output_bytes, limits.max_gates, limits.max_knots);
            let reference = reference_plan_pixel(
                &samples,
                &options,
                &limits,
                &mut Work::new(usize::MAX),
                budgets.0,
                budgets.1,
                budgets.2,
            );
            let fresh = plan_pixel(
                &samples,
                &options,
                &limits,
                &mut Work::new(usize::MAX),
                budgets.0,
                budgets.1,
                budgets.2,
            );
            let reused = plan_pixel_reusing(
                &mut scratch,
                &samples,
                &options,
                &limits,
                &mut Work::new(usize::MAX),
                budgets.0,
                budgets.1,
                budgets.2,
            );
            assert_eq!(fresh, reference, "case {case}: {options:?} {samples:?}");
            assert_eq!(reused, reference, "case {case} with reused buffers");
            for gate in reference.map(|(gates, _)| gates).unwrap_or_default() {
                models[match gate.kind {
                    GateKind::Constant => 0,
                    GateKind::Linear { .. } => 1,
                    GateKind::PiecewiseLinear { .. } => 2,
                    GateKind::Raw { .. } => 3,
                }] += 1;
            }
        }
        // The corpus must exercise every model, piecewise included.
        assert!(models.iter().all(|&count| count >= 100), "{models:?}");
    }

    /// The faster planner never charges more work than the reference did, so
    /// every compilation the reference completed within a budget still does.
    #[test]
    fn planner_work_never_exceeds_the_reference() {
        let mut rng = Lcg(0x7764_6f72_6b);
        for _ in 0..3000 {
            let len = 1 + rng.below(90) as usize;
            let samples = timeline(&mut rng, len);
            let options = CompileOptions {
                max_error: [0, 1, 2, 7][rng.below(4) as usize],
                max_segment_frames: [1, 2, 3, 16, 64][rng.below(5) as usize],
                max_work: usize::MAX,
                gate_costs: GateCosts::FIXED_WIDTH,
                piecewise: false,
            };
            let limits = Limits::default();
            let charged = |plan: &dyn Fn(&mut Work)| {
                let mut work = Work::new(usize::MAX);
                plan(&mut work);
                usize::MAX - work.remaining
            };
            let reference = charged(&|work| {
                reference_plan_pixel(
                    &samples,
                    &options,
                    &limits,
                    work,
                    usize::MAX,
                    usize::MAX,
                    usize::MAX,
                )
                .unwrap();
            });
            let current = charged(&|work| {
                plan_pixel(
                    &samples,
                    &options,
                    &limits,
                    work,
                    usize::MAX,
                    usize::MAX,
                    usize::MAX,
                )
                .unwrap();
            });
            assert!(
                current <= reference,
                "{current} > {reference} for {samples:?}"
            );
        }
    }
}
