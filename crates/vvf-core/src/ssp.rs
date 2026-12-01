// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! SSP long-term-reference plan types (version 15, VVF-SSP-001 Phase B1).
//!
//! Boundaries of this increment:
//! - **B1 layout**: presentation order equals structural order — shot *k*
//!   presents the ticks that follow shot *k − 1*'s — so a plan carries no
//!   explicit tick table; a shot's first tick is the cumulative frame count
//!   of its predecessors, and the first shot starts at tick 0.
//! - **Flat references only**: a shot may declare a foundation only in an
//!   earlier shot that itself has none, so reference depth is at most one.
//! - **Lossless reuse only**: plans are admission-shaped, never lossy; there
//!   is no error budget anywhere in the version 15 path.
//! - **Synthetic-corpus evidence**: the economics behind this format were
//!   measured on corpora whose recurrence is exact by construction
//!   (`vvf_verify::ssp_corpus`); nothing here claims real-footage savings.
//! - **CLI integration is deferred**: everything is a library surface.
//!
//! The wire form lives in `vvf_container::ssp` (`specs/reference-v15.md`);
//! this module holds only the validated plan the container, compiler and
//! decoder share.
use crate::{Error, Limits};

/// A foundation frame: shot `shot`'s presentation frame `frame`, held as
/// the temporal reference a later shot's primed child predicts from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Foundation {
    pub shot: u32,
    pub frame: u32,
}

/// One shot of a plan: its frame count and, when admitted, the foundation
/// its primed child predicts from. A shot with no foundation stores a
/// complete, independently parseable version 13 child.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShotPlan {
    pub frames: u32,
    pub foundation: Option<Foundation>,
}

/// A whole-file plan: the geometry every child shares, the total frame
/// count, and the shots in structural (equal to presentation) order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SspPlan {
    pub width: u32,
    pub height: u32,
    pub frame_count: u32,
    pub shots: Vec<ShotPlan>,
}

impl SspPlan {
    /// Validates and completes a plan. The frame count is the sum of the
    /// shots' frame counts, so ticks are cumulative by construction.
    /// Refused: zero or oversized geometry, no shots, an empty shot, a
    /// foundation that is not in a strictly earlier shot, a foundation in a
    /// shot that itself has one (depth would exceed one), a foundation
    /// frame outside its shot, and any count past the limits.
    pub fn new(
        width: u32,
        height: u32,
        shots: Vec<ShotPlan>,
        limits: &Limits,
    ) -> Result<Self, Error> {
        let (width, height) = (
            usize::try_from(width).map_err(|_| Error::Limit("width"))?,
            usize::try_from(height).map_err(|_| Error::Limit("height"))?,
        );
        if width == 0 || height == 0 {
            return Err(Error::Invalid("zero dimension"));
        }
        if width > limits.max_width || height > limits.max_height {
            return Err(Error::Limit("dimensions"));
        }
        let pixels = width
            .checked_mul(height)
            .ok_or(Error::Limit("size overflow"))?;
        if pixels > limits.max_pixels {
            return Err(Error::Limit("pixels"));
        }
        if shots.is_empty() {
            return Err(Error::Invalid("no shots"));
        }
        let mut frame_count = 0u64;
        for (index, shot) in shots.iter().enumerate() {
            if shot.frames == 0 {
                return Err(Error::Invalid("empty shot"));
            }
            frame_count = frame_count
                .checked_add(u64::from(shot.frames))
                .ok_or(Error::Limit("size overflow"))?;
            if frame_count > limits.max_frames as u64 || frame_count > u32::MAX as u64 {
                return Err(Error::Limit("frames"));
            }
            // A plan needs at least one shot per frame.
            if shots.len() > frame_count as usize {
                return Err(Error::Invalid("more shots than frames"));
            }
            if let Some(foundation) = shot.foundation {
                if foundation.shot as usize >= index {
                    return Err(Error::Invalid("foundation is not an earlier shot"));
                }
                let donor = &shots[foundation.shot as usize];
                if donor.foundation.is_some() {
                    return Err(Error::Invalid("foundation shot is not foundation-free"));
                }
                if foundation.frame >= donor.frames {
                    return Err(Error::Invalid("foundation frame out of range"));
                }
            }
        }
        Ok(Self {
            width: width as u32,
            height: height as u32,
            frame_count: frame_count as u32,
            shots,
        })
    }

    /// The number of shots.
    pub fn shot_count(&self) -> usize {
        self.shots.len()
    }

    /// Shot `index`'s half-open presentation frame range
    /// `(start frame, end frame)`, from the cumulative frame counts.
    /// Panics when `index` is out of range, as slice indexing does.
    /// Validated plans never saturate; hand-edited ones saturate instead of
    /// wrapping.
    pub fn shot(&self, index: usize) -> (u32, u32) {
        let start = self
            .shots
            .iter()
            .take(index)
            .fold(0u32, |sum, shot| sum.saturating_add(shot.frames));
        (start, start.saturating_add(self.shots[index].frames))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn limits() -> Limits {
        Limits {
            max_frames: 16,
            ..Limits::default()
        }
    }

    fn shot(frames: u32, foundation: Option<Foundation>) -> ShotPlan {
        ShotPlan { frames, foundation }
    }

    #[test]
    fn plans_accept_flat_causal_references_and_sum_the_frames() {
        let plan = SspPlan::new(
            4,
            2,
            vec![
                shot(3, None),
                shot(2, None),
                shot(1, Some(Foundation { shot: 0, frame: 2 })),
            ],
            &limits(),
        )
        .unwrap();
        assert_eq!(plan.frame_count, 6);
        assert_eq!(plan.shot_count(), 3);
        assert_eq!(plan.shot(0), (0, 3));
        assert_eq!(plan.shot(1), (3, 5));
        assert_eq!(plan.shot(2), (5, 6));
    }

    #[test]
    fn plans_refuse_bad_geometry_and_counts() {
        let limits = limits();
        assert!(SspPlan::new(0, 2, vec![shot(1, None)], &limits).is_err());
        assert!(SspPlan::new(4, 0, vec![shot(1, None)], &limits).is_err());
        assert!(
            SspPlan::new(limits.max_width as u32 + 1, 1, vec![shot(1, None)], &limits).is_err()
        );
        assert!(SspPlan::new(1, 1, Vec::new(), &limits).is_err());
        assert!(SspPlan::new(1, 1, vec![shot(0, None)], &limits).is_err());
        // Frame total and shot count against the limits.
        assert!(
            SspPlan::new(1, 1, vec![shot(8, None), shot(9, None)], &limits).is_err(),
            "frame total over max_frames"
        );
        assert!(
            SspPlan::new(1, 1, vec![shot(1, None); 17], &limits).is_err(),
            "more shots than frames"
        );
    }

    #[test]
    fn plans_refuse_bad_references() {
        let limits = limits();
        // Self reference.
        assert!(SspPlan::new(
            1,
            1,
            vec![
                shot(2, None),
                shot(1, Some(Foundation { shot: 1, frame: 0 }))
            ],
            &limits
        )
        .is_err());
        // Later reference.
        assert!(SspPlan::new(
            1,
            1,
            vec![
                shot(1, Some(Foundation { shot: 1, frame: 0 })),
                shot(1, None)
            ],
            &limits
        )
        .is_err());
        // Out-of-range foundation frame.
        assert!(SspPlan::new(
            1,
            1,
            vec![
                shot(2, None),
                shot(1, Some(Foundation { shot: 0, frame: 2 }))
            ],
            &limits
        )
        .is_err());
        // Depth two: the donor itself has a foundation.
        assert!(SspPlan::new(
            1,
            1,
            vec![
                shot(1, None),
                shot(1, Some(Foundation { shot: 0, frame: 0 })),
                shot(1, Some(Foundation { shot: 1, frame: 0 })),
            ],
            &limits
        )
        .is_err());
    }
}
