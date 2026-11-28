// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact signed modulation curve fitting with a bounded 64-tick path search.

use std::mem::size_of;

use vvf_core::{Error, Limits};

type Knot = (u32, [i16; 3]);

/// Fit a dense signed RGB timeline to the fewest knots under the span bound.
pub(super) fn fit(
    samples: &[[i16; 3]],
    limits: &Limits,
    work: &mut super::Work,
) -> Result<Vec<Knot>, Error> {
    let n = samples.len();
    if n == 0 {
        return Err(Error::Invalid("empty modulation timeline"));
    }
    if n > limits.max_frames || n > u32::MAX as usize {
        return Err(Error::Limit("modulation frame count"));
    }
    work.charge(
        n.checked_mul(3)
            .ok_or(Error::Limit("modulation fitter work"))?,
    )?;
    if samples
        .iter()
        .flatten()
        .any(|value| !(-510..=510).contains(value))
    {
        return Err(Error::Invalid("modulation sample range"));
    }

    // Account for sample validation, DP initialization and worst-case output
    // traversal before touching those buffers.
    work.charge(
        n.checked_mul(3)
            .ok_or(Error::Limit("modulation fitter work"))?,
    )?;

    if n == 1 {
        if limits.max_knots < 1 {
            return Err(Error::Limit("modulation knot count"));
        }
        check_output_bytes(1, limits)?;
        let mut result = Vec::new();
        reserve(&mut result, 1)?;
        result.push((0, samples[0]));
        return Ok(result);
    }

    // The unrestricted full-span edge is a valuable exact fast path, including
    // timelines much longer than the bounded DP edge length.
    work.charge(
        n.checked_mul(3)
            .ok_or(Error::Limit("modulation fitter work"))?,
    )?;
    if fits(samples, 0, n - 1) {
        if limits.max_knots < 2 {
            return Err(Error::Limit("modulation knot count"));
        }
        check_output_bytes(2, limits)?;
        let mut result = Vec::new();
        reserve(&mut result, 2)?;
        result.push((0, samples[0]));
        result.push(((n - 1) as u32, samples[n - 1]));
        return Ok(result);
    }

    let dp_bytes = n
        .checked_mul(2)
        .and_then(|v| v.checked_mul(size_of::<usize>()))
        .ok_or(Error::Limit("modulation fitter allocation"))?;
    let output_bytes = n
        .checked_mul(size_of::<Knot>())
        .ok_or(Error::Limit("modulation fitter allocation"))?;
    let peak_bytes = dp_bytes
        .checked_add(output_bytes)
        .ok_or(Error::Limit("modulation fitter allocation"))?;
    if peak_bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation fitter allocation"));
    }

    // Sum the cost of all bounded edges in closed form per start point. Each
    // edge incurs two DP checks and up to three channel comparisons per
    // interior sample. The preflight itself costs O(n), already covered by
    // the per-frame charge above.
    let mut edge_work = 0usize;
    for start in 0..n - 1 {
        let h = (n - 1 - start).min(64);
        let interior_comparisons = h
            .checked_mul(h - 1)
            .and_then(|v| v.checked_div(2))
            .and_then(|v| v.checked_mul(3))
            .ok_or(Error::Limit("modulation fitter work"))?;
        let edge_checks = h
            .checked_mul(2)
            .ok_or(Error::Limit("modulation fitter work"))?;
        edge_work = edge_work
            .checked_add(interior_comparisons)
            .and_then(|v| v.checked_add(edge_checks))
            .ok_or(Error::Limit("modulation fitter work"))?;
    }
    work.charge(edge_work)?;

    let mut knot_counts = Vec::new();
    reserve(&mut knot_counts, n)?;
    knot_counts.resize(n, usize::MAX);
    let mut next = Vec::new();
    reserve(&mut next, n)?;
    next.resize(n, usize::MAX);
    knot_counts[n - 1] = 1;

    for start in (0..n - 1).rev() {
        let end_limit = start.saturating_add(64).min(n - 1);
        for end in start + 1..=end_limit {
            if knot_counts[end] == usize::MAX || !fits(samples, start, end) {
                continue;
            }
            let candidate = knot_counts[end]
                .checked_add(1)
                .ok_or(Error::Limit("modulation knot count"))?;
            // Iterating end in ascending order and replacing only on strict
            // improvement makes equal-cost paths choose the nearer next knot.
            if candidate < knot_counts[start] {
                knot_counts[start] = candidate;
                next[start] = end;
            }
        }
    }

    let count = knot_counts[0];
    if count == usize::MAX || count > limits.max_knots {
        return Err(Error::Limit("modulation knot count"));
    }
    let mut result = Vec::new();
    reserve(&mut result, count)?;
    let mut index = 0;
    loop {
        result.push((index as u32, samples[index]));
        if index == n - 1 {
            break;
        }
        index = next[index];
        if index == usize::MAX {
            return Err(Error::Limit("modulation knot path"));
        }
    }
    Ok(result)
}

fn check_output_bytes(knot_count: usize, limits: &Limits) -> Result<(), Error> {
    let bytes = knot_count
        .checked_mul(size_of::<Knot>())
        .ok_or(Error::Limit("modulation fitter allocation"))?;
    if bytes > limits.max_output_bytes {
        return Err(Error::Limit("modulation fitter allocation"));
    }
    Ok(())
}

fn reserve<T>(values: &mut Vec<T>, count: usize) -> Result<(), Error> {
    values
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("modulation fitter allocation"))
}

fn fits(samples: &[[i16; 3]], start: usize, end: usize) -> bool {
    let span = end - start;
    for (offset, sample) in samples[start + 1..end].iter().enumerate() {
        let tick_offset = offset + 1;
        for ((&left, &right), &actual) in samples[start]
            .iter()
            .zip(samples[end].iter())
            .zip(sample.iter())
        {
            if interpolate(left, right, tick_offset, span) != actual {
                return false;
            }
        }
    }
    true
}

fn interpolate(left: i16, right: i16, offset: usize, span: usize) -> i16 {
    let delta = i64::from(right - left) * offset as i64;
    let span = span as i64;
    let rounded = if delta >= 0 {
        (delta + span / 2) / span
    } else {
        -((-delta + span / 2) / span)
    };
    (i64::from(left) + rounded) as i16
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::ModulationCurve;

    fn limits() -> Limits {
        Limits::default()
    }

    fn run(samples: &[[i16; 3]]) -> Vec<Knot> {
        let mut work = super::super::Work {
            remaining: usize::MAX,
        };
        fit(samples, &limits(), &mut work).expect("fit")
    }

    fn compare_dense(samples: &[[i16; 3]], knots: &[Knot]) {
        let curve = ModulationCurve {
            parent: None,
            knots: knots.to_vec(),
        };
        for (tick, expected) in samples.iter().enumerate() {
            assert_eq!(curve.sample(tick as u32).expect("sample"), *expected);
        }
    }

    #[test]
    fn signed_ties_round_away_from_zero() {
        assert_eq!(interpolate(0, 1, 1, 2), 1);
        assert_eq!(interpolate(0, -1, 1, 2), -1);
        assert_eq!(interpolate(1, 0, 1, 2), 0);
        assert_eq!(interpolate(-1, 0, 1, 2), 0);
    }

    #[test]
    fn constant_one_frame_is_one_knot() {
        let samples = [[-510, 0, 510]];
        let knots = run(&samples);
        assert_eq!(knots, vec![(0, samples[0])]);
        compare_dense(&samples, &knots);
    }

    #[test]
    fn long_exact_linear_curve_uses_two_knots() {
        let samples: Vec<_> = (0..150)
            .map(|i| [i as i16 - 75, 75 - i as i16, 0])
            .collect();
        let knots = run(&samples);
        assert_eq!(knots.len(), 2);
        compare_dense(&samples, &knots);
    }

    #[test]
    fn preserves_piecewise_cut_and_flash() {
        let samples = [
            [0, 0, 0],
            [10, -10, 5],
            [20, -20, 10],
            [10, -10, 5],
            [0, 0, 0],
            [300, -300, 200],
            [0, 0, 0],
        ];
        let knots = run(&samples);
        compare_dense(&samples, &knots);
        assert!(knots.iter().any(|knot| knot.1 == samples[5]));
    }

    #[test]
    fn deterministic_random_corpus_matches_decoder_at_every_tick() {
        let mut seed = 0x6d2b_79f5u32;
        for length in 1..90 {
            let samples: Vec<_> = (0..length)
                .map(|_| {
                    std::array::from_fn(|_| {
                        seed ^= seed << 13;
                        seed ^= seed >> 17;
                        seed ^= seed << 5;
                        ((seed % 1021) as i16) - 510
                    })
                })
                .collect();
            let first = run(&samples);
            assert_eq!(first, run(&samples));
            compare_dense(&samples, &first);
        }
    }

    #[test]
    fn resource_limits_are_checked() {
        let samples = [[0, 0, 0], [10, 0, 0]];
        let mut work = super::super::Work { remaining: 0 };
        assert_eq!(
            fit(&samples, &limits(), &mut work),
            Err(Error::Limit("compiler work"))
        );

        let mut constrained = limits();
        constrained.max_frames = 1;
        let mut work = super::super::Work {
            remaining: usize::MAX,
        };
        assert_eq!(
            fit(&samples, &constrained, &mut work),
            Err(Error::Limit("modulation frame count"))
        );

        constrained = limits();
        constrained.max_knots = 1;
        let mut work = super::super::Work {
            remaining: usize::MAX,
        };
        assert_eq!(
            fit(&samples, &constrained, &mut work),
            Err(Error::Limit("modulation knot count"))
        );
    }

    #[test]
    fn exact_full_span_fast_path_needs_only_its_output_bytes() {
        let samples = [[-2, 4, 8], [3, -1, 0]];
        let mut constrained = limits();
        constrained.max_output_bytes = 2 * size_of::<Knot>();
        let mut work = super::super::Work {
            remaining: usize::MAX,
        };
        let knots = fit(&samples, &constrained, &mut work).expect("two-knot output fits");
        assert_eq!(knots.len(), 2);
        compare_dense(&samples, &knots);
    }
}
