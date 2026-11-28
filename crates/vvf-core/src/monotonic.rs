// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Validated strictly monotonic value trajectories (VVF-TD-002 §9.4-§9.5):
//! compact knot lists, deterministic floor interpolation, and direction
//! changes encoded by splitting into single-direction vectors.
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
    /// duration `span`. Exact at every knot offset; between knots the value is
    /// `v0 + (v1 - v0) * (tick - t0) / (t1 - t0)` with i64 intermediates,
    /// where the divisor is the bracketing knot distance. The division floors
    /// toward negative infinity for BOTH directions (`div_euclid` with a
    /// positive divisor), so the interpolation is deterministic and
    /// direction-symmetric (§9.5): Increasing segments stop one step short of
    /// the next knot and Decreasing segments reach one step past it. The
    /// vector stores no duration of its own, so `span` arrives per call and
    /// bounds the sample: `span == 0` is invalid, and ticks before the first
    /// knot, at/after the last knot, or at/after `span` are invalid. By
    /// construction the result always lies within the bracketing knot values.
    pub fn sample(&self, tick: u32, span: u32) -> Result<i32, Error> {
        if span == 0 {
            return Err(Error::Invalid("zero monotonic span"));
        }
        let knots = &self.knots;
        let first = knots[0].0;
        let last = knots[knots.len() - 1].0;
        if tick < first || tick >= last || tick >= span {
            return Err(Error::Invalid("tick outside monotonic vector"));
        }
        if let Ok(index) = knots.binary_search_by_key(&tick, |knot| knot.0) {
            return Ok(knots[index].1);
        }
        let right = knots.partition_point(|knot| knot.0 <= tick);
        let (t0, v0) = knots[right - 1];
        let (t1, v1) = knots[right];
        let numerator = (i64::from(v1) - i64::from(v0)) * i64::from(tick - t0);
        let step = numerator.div_euclid(i64::from(t1 - t0));
        Ok((i64::from(v0) + step) as i32)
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

    #[test]
    fn sampling_is_exact_at_knots_and_floors_between_them() {
        let simple = rising(&[(0, 0), (4, 8)]);
        assert_eq!(simple.sample(0, 8), Ok(0));
        assert_eq!(
            simple.sample(4, 8),
            Err(Error::Invalid("tick outside monotonic vector"))
        );
        assert_eq!(simple.sample(1, 8), Ok(2));
        assert_eq!(simple.sample(3, 8), Ok(6));
        assert!(simple.sample(5, 8).is_err());
        let multi = rising(&[(0, 0), (2, 10), (6, 14)]);
        assert_eq!(multi.sample(1, 8), Ok(5));
        assert_eq!(multi.sample(2, 8), Ok(10));
        assert_eq!(multi.sample(3, 8), Ok(11));
        assert_eq!(multi.sample(5, 8), Ok(13));
        let falling =
            MonotonicVector::new(MonotonicDirection::Decreasing, vec![(0, 10), (4, 2)]).unwrap();
        assert_eq!(falling.sample(1, 8), Ok(8));
        assert_eq!(falling.sample(3, 8), Ok(4));
        let negative =
            MonotonicVector::new(MonotonicDirection::Decreasing, vec![(0, 0), (3, -7)]).unwrap();
        assert_eq!(negative.sample(1, 8), Ok(-3));
        assert_eq!(negative.sample(2, 8), Ok(-5));
        let negative_rising =
            MonotonicVector::new(MonotonicDirection::Increasing, vec![(0, -7), (3, 0)]).unwrap();
        assert_eq!(negative_rising.sample(1, 8), Ok(-5));
        assert_eq!(negative_rising.sample(2, 8), Ok(-3));
        assert_eq!(
            simple.sample(2, 0),
            Err(Error::Invalid("zero monotonic span"))
        );
        assert_eq!(
            simple.sample(3, 2),
            Err(Error::Invalid("tick outside monotonic vector"))
        );
        assert_eq!(simple.sample(0, 4), Ok(0));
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
