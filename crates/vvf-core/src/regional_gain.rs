// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Regional gain groups and joint gain-plus-offset groups
//! ([reference-v16](../../../specs/reference-v16.md)).
//!
//! A [`RegionalGain`] partitions the frame into disjoint sibling rectangles
//! over one default group. Every group carries an exact global-style gain
//! curve and an optional additive offset curve. Per pixel and tick the
//! decoder selects the first region containing the pixel, else the default
//! group, and composes gate sample, group gain, group offset, existing
//! additive modulation, one final RGB8 range check and motion overlays.
//! Rectangles are validated disjoint, so selection is unambiguous.
//!
//! Arithmetic mirrors the global gain exactly: coefficients are unsigned Q8
//! values in 0..1024 sampled with the house signed rounding, the
//! multiplication is `floor((D * g + 128) / 256)` in `i32` without
//! intermediate clamping, and offset components share the temporal
//! `[-510, 510]` bound with their own house-rounded interpolation. A group
//! offset may rescue an intermediate product above 255; a final value out of
//! range is rejected, never wrapped or saturated.

use std::mem::size_of;

use crate::temporal::{OffsetCurve, Region, OFFSET_BOUND};
use crate::{add, bounded, mul, Error, GainCurve, Limits};

/// Maximum number of region overrides in one [`RegionalGain`].
pub const MAX_GAIN_REGIONS: usize = 64;

/// A gain curve plus an optional additive offset curve, applied to every
/// pixel that selects this group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GainGroup {
    pub gain: GainCurve,
    pub offset: Option<OffsetCurve>,
}

/// A rectangle override; pixels inside `region` use `group` when it is the
/// first containing region in table order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GainRegion {
    pub region: Region,
    pub group: GainGroup,
}

/// The version-sixteen additions over an embedded base scene.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegionalGain {
    pub default: GainGroup,
    pub regions: Vec<GainRegion>,
}

impl RegionalGain {
    /// Validate group topology, rectangle geometry and bounded resources.
    /// Curves span the absolute scene tick domain `[0, frame_count)`; the
    /// frame count must be positive before this call.
    pub fn validate(
        &self,
        width: u32,
        height: u32,
        frame_count: u32,
        limits: &Limits,
    ) -> Result<(), Error> {
        if frame_count == 0 {
            return Err(Error::Invalid("zero regional gain frame count"));
        }
        let (knots, bytes, work) = self.resources(limits)?;
        bounded(bytes, limits.max_output_bytes, "regional gain allocation")?;
        bounded(knots, limits.max_knots, "regional gain knots")?;
        bounded(work, limits.max_work, "regional gain work")?;
        if self.regions.len() > MAX_GAIN_REGIONS {
            return Err(Error::Limit("regional gain region count"));
        }
        self.default.validate(frame_count, limits)?;
        for (index, entry) in self.regions.iter().enumerate() {
            entry
                .region
                .check_within(width, height, "regional gain region")?;
            entry.group.validate(frame_count, limits)?;
            // Disjoint sibling rectangles keep first-match selection equal to
            // a unique partition; overlap rejects instead of reordering.
            if self.regions[..index]
                .iter()
                .any(|other| entry.region.intersects(&other.region))
            {
                return Err(Error::Invalid("overlapping regional gain regions"));
            }
        }
        Ok(())
    }

    /// Aggregate `(knots, bytes, work)` over both curves of every region and
    /// the default. Counts are bounded before the caller allocates anything.
    pub fn resources(&self, limits: &Limits) -> Result<(usize, usize, usize), Error> {
        let mut knots = add(self.default.gain.knots.len(), offset_knots(&self.default)?)?;
        let mut bytes = mul(self.default.gain.knots.len(), size_of::<(u32, [u16; 3])>())?;
        bytes = add(
            bytes,
            mul(offset_knots(&self.default)?, size_of::<(u32, [i16; 3])>())?,
        )?;
        for entry in &self.regions {
            knots = add(knots, entry.group.gain.knots.len())?;
            knots = add(knots, offset_knots(&entry.group)?)?;
            bytes = add(
                bytes,
                mul(entry.group.gain.knots.len(), size_of::<(u32, [u16; 3])>())?,
            )?;
            bytes = add(
                bytes,
                mul(offset_knots(&entry.group)?, size_of::<(u32, [i16; 3])>())?,
            )?;
            bytes = add(bytes, size_of::<GainRegion>())?;
        }
        bytes = add(bytes, size_of::<RegionalGain>())?;
        let work = knots;
        let _ = limits;
        Ok((knots, bytes, work))
    }

    /// The group that governs pixel `(x, y)`: the first region containing it,
    /// else the default group. Validation guarantees disjoint regions.
    pub fn group_at(&self, x: u32, y: u32) -> &GainGroup {
        self.regions
            .iter()
            .find(|entry| entry.region.contains(x, y))
            .map_or(&self.default, |entry| &entry.group)
    }
}

/// The signed offset payload of one group, if it carries one.
fn offset_knots(group: &GainGroup) -> Result<usize, Error> {
    Ok(group.offset.as_ref().map_or(0, |curve| curve.knots.len()))
}

impl GainGroup {
    /// Validate the gain curve and optional offset curve over one group.
    fn validate(&self, frame_count: u32, limits: &Limits) -> Result<(), Error> {
        self.gain.validate(frame_count, limits)?;
        if let Some(offset) = &self.offset {
            let frame_count_usize =
                usize::try_from(frame_count).map_err(|_| Error::Limit("frames"))?;
            bounded(frame_count_usize, limits.max_frames, "frames")?;
            let knots = &offset.knots;
            let expected_last = frame_count - 1;
            if knots.is_empty()
                || (frame_count == 1 && knots.len() != 1)
                || (frame_count > 1 && knots.len() < 2)
                || knots.len() > frame_count_usize
                || knots.first().map(|knot| knot.0) != Some(0)
                || knots.last().map(|knot| knot.0) != Some(expected_last)
                || knots.windows(2).any(|pair| pair[0].0 >= pair[1].0)
            {
                return Err(Error::Invalid("regional offset knot topology"));
            }
            if knots
                .iter()
                .flat_map(|knot| knot.1)
                .any(|component| !(-OFFSET_BOUND..=OFFSET_BOUND).contains(&component))
            {
                return Err(Error::Invalid("regional offset component range"));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GateKind;

    fn group(gain: Vec<(u32, [u16; 3])>) -> GainGroup {
        GainGroup {
            gain: GainCurve { knots: gain },
            offset: None,
        }
    }

    fn region(x: u32, y: u32, width: u32, height: u32, group: GainGroup) -> GainRegion {
        GainRegion {
            region: Region {
                x,
                y,
                width,
                height,
            },
            group,
        }
    }

    fn two_frame(gain: u16) -> RegionalGain {
        RegionalGain {
            default: group(vec![(0, [gain; 3]), (1, [gain; 3])]),
            regions: Vec::new(),
        }
    }

    #[test]
    fn rejects_overlapping_out_of_frame_and_empty_regions() {
        let gain = vec![(0, [256; 3]), (1, [256; 3])];
        let regional = RegionalGain {
            default: group(gain.clone()),
            regions: vec![
                region(0, 0, 8, 12, group(gain.clone())),
                region(4, 0, 8, 12, group(gain.clone())),
            ],
        };
        assert_eq!(
            regional.validate(16, 12, 2, &Limits::default()),
            Err(Error::Invalid("overlapping regional gain regions"))
        );
        let outside = RegionalGain {
            default: group(gain.clone()),
            regions: vec![region(0, 0, 17, 12, group(gain.clone()))],
        };
        assert_eq!(
            outside.validate(16, 12, 2, &Limits::default()),
            Err(Error::Invalid("regional gain region"))
        );
        let empty = RegionalGain {
            default: group(gain),
            regions: vec![region(
                0,
                0,
                0,
                12,
                group(vec![(0, [256; 3]), (1, [256; 3])]),
            )],
        };
        assert_eq!(
            empty.validate(16, 12, 2, &Limits::default()),
            Err(Error::Invalid("regional gain region"))
        );
    }

    #[test]
    fn one_frame_domain_needs_one_knot_per_curve_and_bounds_offsets() {
        let one = RegionalGain {
            default: GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [256; 3])],
                },
                offset: Some(OffsetCurve {
                    knots: vec![(0, [-510, 0, 510])],
                }),
            },
            regions: Vec::new(),
        };
        assert_eq!(one.validate(4, 4, 1, &Limits::default()), Ok(()));
        let two_knots = RegionalGain {
            default: GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [256; 3]), (1, [256; 3])],
                },
                offset: None,
            },
            regions: Vec::new(),
        };
        assert!(two_knots.validate(4, 4, 1, &Limits::default()).is_err());
        let wide = RegionalGain {
            default: GainGroup {
                gain: GainCurve {
                    knots: vec![(0, [256; 3]), (1, [256; 3])],
                },
                offset: Some(OffsetCurve {
                    knots: vec![(0, [511, 0, 0]), (1, [0; 3])],
                }),
            },
            regions: Vec::new(),
        };
        assert_eq!(
            wide.validate(4, 4, 2, &Limits::default()),
            Err(Error::Invalid("regional offset component range"))
        );
    }

    #[test]
    fn resources_aggregate_groups_and_honour_limits() {
        let gain = vec![(0, [256; 3]), (1, [256; 3])];
        let regional = RegionalGain {
            default: group(gain.clone()),
            regions: vec![
                region(0, 0, 8, 12, group(gain.clone())),
                region(8, 0, 8, 12, group(gain.clone())),
            ],
        };
        let (knots, _bytes, work) = regional.resources(&Limits::default()).unwrap();
        assert_eq!(knots, 6);
        assert_eq!(work, 6);
        let limits = Limits {
            max_knots: 5,
            ..Limits::default()
        };
        assert!(matches!(
            regional.validate(16, 12, 2, &limits),
            Err(Error::Limit("regional gain knots"))
        ));
        assert!(matches!(
            regional.validate(
                16,
                12,
                2,
                &Limits {
                    max_work: 5,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit("regional gain work"))
        ));
    }

    #[test]
    fn region_cap_and_first_match_selection() {
        let gain = vec![(0, [256; 3]), (1, [256; 3])];
        let mut regions = Vec::new();
        for column in 0..MAX_GAIN_REGIONS as u32 {
            regions.push(region(column, 0, 1, 1, group(gain.clone())));
        }
        let full = RegionalGain {
            default: group(gain.clone()),
            regions,
        };
        assert_eq!(
            full.validate(MAX_GAIN_REGIONS as u32, 1, 2, &Limits::default()),
            Ok(())
        );
        assert_eq!(
            full.group_at(3, 0).gain.knots,
            full.regions[3].group.gain.knots
        );
        assert_eq!(
            full.group_at(MAX_GAIN_REGIONS as u32 - 1, 0)
                .gain
                .knots
                .len(),
            2
        );
        assert_eq!(full.group_at(0, 1).gain.knots.len(), 2);
        let mut over = full.clone();
        over.regions.push(region(0, 0, 1, 1, group(gain)));
        assert!(matches!(
            over.validate(MAX_GAIN_REGIONS as u32, 1, 2, &Limits::default()),
            Err(Error::Limit("regional gain region count"))
        ));
    }

    #[test]
    fn zero_base_group_rule_is_encoder_side_and_gain_range_shared() {
        // The zero-base rule mirrors the global model structurally: gain 0
        // coefficients stay legal wire values; representability is decided at
        // inference. Out-of-range coefficients are rejected by GainCurve.
        let zero = two_frame(0);
        assert_eq!(zero.validate(4, 4, 2, &Limits::default()), Ok(()));
        let wide = two_frame(1025);
        assert!(wide.validate(4, 4, 2, &Limits::default()).is_err());
        assert_eq!(
            two_frame(1024).validate(4, 4, 2, &Limits::default()),
            Ok(())
        );
    }

    #[test]
    fn scene_rejects_competing_gain_models() {
        let field = crate::Programme {
            width: 1,
            height: 1,
            timebase_num: 1,
            timebase_den: 1,
            frame_count: 2,
            pixels: vec![vec![crate::Gate {
                start: 0,
                end: 2,
                reference: [7; 3],
                kind: GateKind::Constant,
            }]],
        };
        let scene = crate::Scene {
            field,
            modulation: None,
            gain: Some(GainCurve {
                knots: vec![(0, [256; 3]), (1, [256; 3])],
            }),
            regional_gain: Some(two_frame(256)),
            motion: Vec::new(),
        };
        assert_eq!(
            scene.validate(&Limits::default()),
            Err(Error::Invalid("competing gain models"))
        );
    }
}
