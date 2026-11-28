// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Validated strictly monotonic value trajectories (VVF-TD-002 §9.4-§9.5;
//! `specs/reference-v8.md`, "Monotonic vectors"): compact knot lists,
//! integer piecewise-linear sampling with the house signed rounding (nearest,
//! ties away from zero), and direction changes encoded by splitting into
//! single-direction vectors that share the turning knot.
use crate::{bounded, mul, Error};

/// Upper bound on knots accepted in one [`MonotonicVector`]; enforced before
/// any allocation or value scan.
pub const MAX_MONOTONIC_KNOTS: usize = 65_536;

/// Direction a strictly monotonic trajectory follows; equal neighbouring
/// values are invalid in both directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonotonicDirection {
    Increasing,
    Decreasing,
}

/// A compact, validated, strictly monotonic value trajectory over integer
/// ticks (§9.4). Knot offsets start at zero and strictly increase; values
/// strictly follow [`MonotonicDirection`]. The type is duration-agnostic: it
/// stores no enclosing duration, so sampling takes the caller's gate or
/// segment duration. A direction change is never held inside one vector; it
/// is encoded by starting a new vector at the shared knot (§9.4).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MonotonicVector {
    direction: MonotonicDirection,
    knots: Vec<(u32, i32)>,
}

impl MonotonicVector {
    /// Validate and take ownership of `knots`. Resource bounds precede shape
    /// scans, mirroring scene validation: the knot count is bounded by
    /// [`MAX_MONOTONIC_KNOTS`] and backed by a checked allocation reserve
    /// before any offset or value is inspected.
    pub fn new(direction: MonotonicDirection, knots: Vec<(u32, i32)>) -> Result<Self, Error> {
        bounded(knots.len(), MAX_MONOTONIC_KNOTS, "monotonic knots")?;
        let mut knots = knots;
        knots
            .try_reserve_exact(knots.len())
            .map_err(|_| Error::Limit("monotonic knot allocation"))?;
        if knots.len() < 2 || knots[0].0 != 0 {
            return Err(Error::Invalid("monotonic knot topology"));
        }
        if knots.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
            return Err(Error::Invalid("monotonic knot offsets"));
        }
        let violates_direction = match direction {
            MonotonicDirection::Increasing => knots.windows(2).any(|pair| pair[0].1 >= pair[1].1),
            MonotonicDirection::Decreasing => knots.windows(2).any(|pair| pair[0].1 <= pair[1].1),
        };
        if violates_direction {
            return Err(Error::Invalid("monotonic knot values"));
        }
        Ok(Self { direction, knots })
    }

    pub fn knots(&self) -> &[(u32, i32)] {
        &self.knots
    }

    pub fn direction(&self) -> MonotonicDirection {
        self.direction
    }

    /// Sample the trajectory at `tick` within the caller-supplied enclosing
    /// duration `span` (reference-v8 "Monotonic vectors").
    ///
    /// The vector domain is the closed knot range `[0, last]`: knot ticks,
    /// including the final one, return the exact knot value. Between knots
    /// the value is `v0 + round(dv * (tick - t0) / (t1 - t0))` over checked
    /// i64 intermediates, where the signed delta is rounded to nearest with
    /// ties away from zero, identical to `GainCurve::sample` and gate
    /// interpolation. Ticks outside the domain are errors; nothing is
    /// extrapolated. An intermediate that does not fit i64, or a result that
    /// does not fit i32, is an error; nothing is wrapped or clamped.
    ///
    /// The vector stores no duration of its own, so `span` is the enclosing
    /// gate or segment length, whose ticks are `[0, span)`: `span == 0` is
    /// invalid and `tick >= span` is outside. Expanding into a
    /// `GateKind::PiecewiseLinear` gate of length `last + 1` therefore makes
    /// every knot, including the final one, sampleable.
    pub fn sample(&self, tick: u32, span: u32) -> Result<i32, Error> {
        if span == 0 {
            return Err(Error::Invalid("zero monotonic span"));
        }
        let knots = &self.knots;
        let last = knots
            .last()
            .ok_or(Error::Invalid("monotonic knot topology"))?
            .0;
        if tick > last || tick >= span {
            return Err(Error::Invalid("tick outside monotonic vector"));
        }
        let right = match knots.binary_search_by_key(&tick, |knot| knot.0) {
            Ok(index) => return Ok(knots[index].1),
            Err(right) => right,
        };
        let (t0, v0) = *knots
            .get(right.wrapping_sub(1))
            .ok_or(Error::Invalid("monotonic left knot"))?;
        let (t1, v1) = *knots
            .get(right)
            .ok_or(Error::Invalid("monotonic right knot"))?;
        let overflow = Error::Invalid("monotonic interpolation overflow");
        let numerator = (i64::from(v1) - i64::from(v0))
            .checked_mul(i64::from(tick - t0))
            .ok_or(overflow.clone())?;
        let delta = round_away(numerator, i64::from(t1 - t0))?;
        let value = i64::from(v0).checked_add(delta).ok_or(overflow.clone())?;
        i32::try_from(value).map_err(|_| overflow)
    }

    /// A strictly monotonic vector never changes direction, so it contains no
    /// interior turning points: per §9.4 a direction change establishes a new
    /// segment, encoded by starting a new [`MonotonicVector`], typically via
    /// [`Self::split_at`]. This iterator is therefore always empty and exists
    /// to make that invariant explicit at the type level.
    pub fn turning_points(&self) -> impl Iterator<Item = (u32, i32)> {
        std::iter::empty()
    }

    /// Split into two same-direction vectors at an interior knot offset; this
    /// is the documented way to encode a turning point (§9.4). The offset
    /// must identify a knot other than the first or last; any other offset is
    /// invalid. The right half is rebased so its first knot sits at offset
    /// zero, matching the constructor invariant.
    pub fn split_at(&self, offset: u32) -> Result<(MonotonicVector, MonotonicVector), Error> {
        let index = self
            .knots
            .binary_search_by_key(&offset, |knot| knot.0)
            .map_err(|_| Error::Invalid("monotonic split offset"))?;
        if index == 0 || index == self.knots.len() - 1 {
            return Err(Error::Invalid("monotonic split offset"));
        }
        let left = Self::new(self.direction, self.knots[..=index].to_vec())?;
        let right = Self::new(
            self.direction,
            self.knots[index..]
                .iter()
                .map(|(tick, value)| (tick - offset, *value))
                .collect(),
        )?;
        Ok((left, right))
    }

    /// Deterministic compact-cost estimate for the §9.4 endpoint and
    /// differential encoding hints: the first knot costs 6 bytes (4-byte
    /// absolute offset plus 2-byte value) and every knot after it costs 10
    /// bytes (4-byte delta offset, 4-byte value, 2-byte reserved width).
    /// The formula is `6 + 10 * (knots - 1)` and depends only on the count.
    pub fn byte_cost(&self) -> usize {
        6 + 10 * (self.knots.len() - 1)
    }

    /// Encoded length for a caller-chosen fixed value width: every knot
    /// contributes a 4-byte offset plus one value of `value_bytes` bytes, so
    /// the length is `knots * (4 + value_bytes)`. Only widths 1, 2 and 4 are
    /// supported; other widths are invalid and size overflow is a limit error.
    pub fn encoded_len(&self, value_bytes: u32) -> Result<usize, Error> {
        if !matches!(value_bytes, 1 | 2 | 4) {
            return Err(Error::Invalid("monotonic value width"));
        }
        mul(self.knots.len(), 4 + value_bytes as usize)
    }
}

/// Signed `numerator / denominator` rounded to nearest, ties away from zero,
/// with checked intermediates; `denominator` must be positive. This is the
/// house rounding shared with `GainCurve::sample`, gate interpolation and
/// `temporal::round_away`.
fn round_away(numerator: i64, denominator: i64) -> Result<i64, Error> {
    if denominator <= 0 {
        return Err(Error::Invalid("monotonic rounding denominator"));
    }
    let overflow = Error::Invalid("monotonic interpolation overflow");
    let half = denominator / 2;
    if numerator >= 0 {
        Ok(numerator.checked_add(half).ok_or(overflow)? / denominator)
    } else {
        let magnitude = numerator.checked_neg().ok_or(overflow.clone())?;
        Ok(-(magnitude.checked_add(half).ok_or(overflow)? / denominator))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rising(knots: &[(u32, i32)]) -> MonotonicVector {
        MonotonicVector::new(MonotonicDirection::Increasing, knots.to_vec()).unwrap()
    }

    #[test]
    fn valid_vectors_round_trip_accessors_costs_and_splitting() {
        let vector = rising(&[(0, -3), (2, 0), (5, 9)]);
        assert_eq!(vector.direction(), MonotonicDirection::Increasing);
        assert_eq!(vector.knots(), &[(0, -3), (2, 0), (5, 9)]);
        assert_eq!(vector.byte_cost(), 26);
        assert_eq!(vector.encoded_len(1).unwrap(), 15);
        assert_eq!(vector.encoded_len(2).unwrap(), 18);
        assert_eq!(vector.encoded_len(4).unwrap(), 24);
        assert_eq!(
            vector.encoded_len(3),
            Err(Error::Invalid("monotonic value width"))
        );
        assert_eq!(
            vector.encoded_len(0),
            Err(Error::Invalid("monotonic value width"))
        );
        assert!(vector.turning_points().next().is_none());
        let (left, right) = vector.split_at(2).unwrap();
        assert_eq!(left.knots(), &[(0, -3), (2, 0)]);
        assert_eq!(right.knots(), &[(0, 0), (3, 9)]);
        assert_eq!(right.direction(), MonotonicDirection::Increasing);
    }

    #[test]
    fn construction_rejects_degenerate_topologies_and_directions() {
        let rejects = |direction: MonotonicDirection, knots: &[(u32, i32)]| {
            assert!(MonotonicVector::new(direction, knots.to_vec()).is_err());
        };
        rejects(MonotonicDirection::Increasing, &[]);
        rejects(MonotonicDirection::Increasing, &[(0, 0)]);
        rejects(MonotonicDirection::Increasing, &[(1, 0), (2, 1)]);
        rejects(MonotonicDirection::Increasing, &[(0, 0), (0, 1)]);
        rejects(MonotonicDirection::Increasing, &[(2, 0), (1, 1)]);
        rejects(MonotonicDirection::Increasing, &[(0, 0), (1, 0)]);
        rejects(MonotonicDirection::Increasing, &[(0, 5), (1, 4)]);
        rejects(MonotonicDirection::Decreasing, &[(0, 5), (1, 5)]);
        rejects(MonotonicDirection::Decreasing, &[(0, 5), (1, 6)]);
        let values = Err(Error::Invalid("monotonic knot values"));
        for direction in [
            MonotonicDirection::Increasing,
            MonotonicDirection::Decreasing,
        ] {
            let flat = MonotonicVector::new(direction, vec![(0, 3), (2, 3)]);
            assert_eq!(flat, values, "equal consecutive values are invalid");
            let mid_flat = MonotonicVector::new(direction, vec![(0, 0), (1, 4), (2, 4), (3, 9)]);
            assert_eq!(mid_flat, values);
        }
        let wrong_way = MonotonicVector::new(MonotonicDirection::Decreasing, vec![(0, 0), (3, 9)]);
        assert_eq!(
            wrong_way, values,
            "first pair must match the declared direction"
        );
        let late_turn =
            MonotonicVector::new(MonotonicDirection::Decreasing, vec![(0, 9), (1, 4), (2, 6)]);
        assert_eq!(
            late_turn, values,
            "a direction change cannot live in one vector"
        );
    }

    #[test]
    fn knot_limit_precedes_value_scans_and_admits_the_boundary() {
        let over: Vec<(u32, i32)> = (0..=MAX_MONOTONIC_KNOTS)
            .map(|index| (index as u32, (index % 7) as i32))
            .collect();
        assert_eq!(
            MonotonicVector::new(MonotonicDirection::Increasing, over),
            Err(Error::Limit("monotonic knots"))
        );
        let at_limit: Vec<(u32, i32)> = (0..MAX_MONOTONIC_KNOTS)
            .map(|index| (index as u32 * 2, index as i32))
            .collect();
        let accepted = MonotonicVector::new(MonotonicDirection::Increasing, at_limit);
        assert!(accepted.is_ok(), "exactly MAX_MONOTONIC_KNOTS knots pass");
    }

    fn falling(knots: &[(u32, i32)]) -> MonotonicVector {
        MonotonicVector::new(MonotonicDirection::Decreasing, knots.to_vec()).unwrap()
    }

    const OUTSIDE: Error = Error::Invalid("tick outside monotonic vector");
    const OVERFLOW: Error = Error::Invalid("monotonic interpolation overflow");

    #[test]
    fn sampling_rounds_signed_deltas_to_nearest_ties_away_from_zero() {
        // Positive ties round up; floor would give 0 and 8.
        assert_eq!(rising(&[(0, 0), (2, 1)]).sample(1, 3), Ok(1));
        assert_eq!(rising(&[(0, 7), (2, 10)]).sample(1, 3), Ok(9));
        // Negative ties round away from zero.
        assert_eq!(falling(&[(0, 0), (2, -1)]).sample(1, 3), Ok(-1));
        assert_eq!(falling(&[(0, 10), (2, 7)]).sample(1, 3), Ok(8));
        // Non-ties round to nearest in both signs.
        let up = rising(&[(0, 0), (3, 2)]);
        assert_eq!(up.sample(1, 4), Ok(1));
        assert_eq!(up.sample(2, 4), Ok(1));
        let down = falling(&[(0, 0), (3, -2)]);
        assert_eq!(down.sample(1, 4), Ok(-1));
        assert_eq!(down.sample(2, 4), Ok(-1));
        // Rounding applies to the delta, so it is symmetric about the base.
        let negative_rising = rising(&[(0, -7), (3, 0)]);
        assert_eq!(negative_rising.sample(1, 4), Ok(-5));
        assert_eq!(negative_rising.sample(2, 4), Ok(-2));
        let negative_falling = falling(&[(0, 0), (3, -7)]);
        assert_eq!(negative_falling.sample(1, 4), Ok(-2));
        assert_eq!(negative_falling.sample(2, 4), Ok(-5));
    }

    #[test]
    fn rounding_matches_the_house_temporal_rounding() {
        for denominator in 1..=7 {
            for numerator in -40..=40 {
                assert_eq!(
                    round_away(numerator, denominator).ok(),
                    crate::temporal::round_away(numerator, denominator).ok(),
                    "{numerator}/{denominator}"
                );
            }
        }
        assert!(round_away(1, 0).is_err());
        assert_eq!(round_away(i64::MIN, 3), Err(OVERFLOW));
        assert_eq!(round_away(i64::MAX, 3), Err(OVERFLOW));
    }

    #[test]
    fn knot_ticks_return_exact_values_including_the_final_knot() {
        let multi = rising(&[(0, 0), (2, 10), (6, 14)]);
        for (tick, value) in multi.knots().to_vec() {
            assert_eq!(multi.sample(tick, 7), Ok(value), "knot {tick}");
        }
        assert_eq!(multi.sample(1, 7), Ok(5));
        assert_eq!(multi.sample(3, 7), Ok(11));
        assert_eq!(multi.sample(5, 7), Ok(13));
        let down = falling(&[(0, 9), (3, 4), (8, -1)]);
        assert_eq!(down.sample(8, 9), Ok(-1));
        assert_eq!(down.sample(3, 9), Ok(4));
        assert_eq!(down.sample(0, 9), Ok(9));
    }

    #[test]
    fn ticks_outside_the_domain_or_span_are_errors() {
        let simple = rising(&[(0, 0), (4, 8)]);
        assert_eq!(simple.sample(4, 5), Ok(8));
        assert_eq!(simple.sample(5, 8), Err(OUTSIDE), "no extrapolation");
        assert_eq!(simple.sample(u32::MAX, u32::MAX), Err(OUTSIDE));
        assert_eq!(simple.sample(4, 4), Err(OUTSIDE), "tick must be < span");
        assert_eq!(simple.sample(3, 2), Err(OUTSIDE));
        assert_eq!(simple.sample(0, 1), Ok(0));
        assert_eq!(
            simple.sample(0, 0),
            Err(Error::Invalid("zero monotonic span"))
        );
    }

    #[test]
    fn turning_knot_is_evaluated_identically_by_both_segments() {
        // A rise to 10 then a fall: the turning knot (4, 10) closes the
        // increasing segment and opens the decreasing one.
        let rise = rising(&[(0, 0), (4, 10)]);
        let fall = falling(&[(0, 10), (3, 1)]);
        assert_eq!(rise.sample(4, 5), Ok(10));
        assert_eq!(fall.sample(0, 4), Ok(10));
        assert!(MonotonicVector::new(
            MonotonicDirection::Increasing,
            vec![(0, 0), (4, 10), (7, 1)]
        )
        .is_err());
        // Splitting a single-direction vector shares the knot the same way.
        let whole = rising(&[(0, -5), (3, 2), (9, 20)]);
        let (left, right) = whole.split_at(3).unwrap();
        assert_eq!(left.sample(3, 4), Ok(2));
        assert_eq!(right.sample(0, 7), Ok(2));
        for tick in 3..=9 {
            assert_eq!(right.sample(tick - 3, 7), whole.sample(tick, 10));
        }
        for tick in 0..=3 {
            assert_eq!(left.sample(tick, 4), whole.sample(tick, 10));
        }
    }

    #[test]
    fn unrepresentable_intermediates_are_errors_not_wrapped() {
        let extreme = rising(&[(0, i32::MIN), (u32::MAX, i32::MAX)]);
        assert_eq!(extreme.sample(u32::MAX - 1, u32::MAX), Err(OVERFLOW));
        assert_eq!(extreme.sample(1, u32::MAX), Ok(i32::MIN + 1));
        assert_eq!(extreme.sample(0, u32::MAX), Ok(i32::MIN));
        let extreme_down = falling(&[(0, i32::MAX), (u32::MAX, i32::MIN)]);
        assert_eq!(extreme_down.sample(u32::MAX - 1, u32::MAX), Err(OVERFLOW));
        assert_eq!(extreme_down.sample(1, u32::MAX), Ok(i32::MAX - 1));
        let wide = rising(&[(0, i32::MIN), (2, i32::MAX)]);
        assert_eq!(wide.sample(1, 3), Ok(0));
        assert_eq!(wide.sample(2, 3), Ok(i32::MAX));
    }

    #[test]
    fn split_at_requires_interior_knots_and_preserves_direction() {
        let segmented = rising(&[(0, 0), (2, 10), (6, 14)]);
        for offset in [0, 1, 6, 7] {
            assert_eq!(
                segmented.split_at(offset),
                Err(Error::Invalid("monotonic split offset")),
                "offset {offset} is not an interior knot"
            );
        }
        let decreasing =
            MonotonicVector::new(MonotonicDirection::Decreasing, vec![(0, 9), (3, 4), (8, 1)])
                .unwrap();
        let (left, right) = decreasing.split_at(3).unwrap();
        assert_eq!(left.knots(), &[(0, 9), (3, 4)]);
        assert_eq!(right.knots(), &[(0, 4), (5, 1)]);
        assert_eq!(left.direction(), MonotonicDirection::Decreasing);
        assert_eq!(right.direction(), MonotonicDirection::Decreasing);
    }

    #[test]
    fn cost_and_encoded_len_are_deterministic_in_knot_count() {
        let two = rising(&[(0, 0), (1, 1)]);
        let three = rising(&[(0, 0), (1, 1), (2, 2)]);
        assert_eq!(two.byte_cost(), 16);
        assert_eq!(two.byte_cost() + 10, three.byte_cost());
        assert_eq!(
            two.encoded_len(2).unwrap() + 6,
            three.encoded_len(2).unwrap()
        );
    }
}
