// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Test-only reference: modulation grouping as it was before VVF-TD-003
//! Phase 5, which rescanned every pixel for each trajectory signature.
//! `modulation_candidate` must return exactly the same modulation.
//! The function body is kept verbatim.
#![allow(clippy::all)]

use super::*;

pub(crate) fn reference_modulation_candidate(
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
        .checked_mul(std::mem::size_of::<[i16; SAMPLE_COUNT * 3]>() + 128)
        .ok_or(Error::Limit("modulation candidate allocation"))?;
    let pixel_scratch = pixel_count
        .checked_mul(
            2 * std::mem::size_of::<usize>()
                + std::mem::size_of::<bool>()
                + std::mem::size_of::<u16>(),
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
    for signature in signatures {
        if grouped.len() >= MAX_CURVES {
            break;
        }
        loop {
            let mut representative = None;
            for (pixel, &is_assigned) in assigned.iter().enumerate() {
                work.charge(sample_ticks.len() * 4)?;
                if !is_assigned && trajectory_signature(video, pixel, &sample_ticks) == signature {
                    representative = Some(pixel);
                    break;
                }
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
            for (pixel, &is_assigned) in assigned.iter().enumerate() {
                work.charge(frame_count + sample_ticks.len() * 4)?;
                if !is_assigned
                    && trajectory_signature(video, pixel, &sample_ticks) == signature
                    && trajectory_matches(video, pixel, &trajectory)
                {
                    member_count = member_count
                        .checked_add(1)
                        .ok_or(Error::Limit("modulation group size"))?;
                }
            }
            if member_count > 1 {
                let mut members = Vec::new();
                members
                    .try_reserve_exact(member_count)
                    .map_err(|_| Error::Limit("modulation candidate allocation"))?;
                for (pixel, is_assigned) in assigned.iter_mut().enumerate() {
                    work.charge(frame_count + sample_ticks.len() * 4)?;
                    if !*is_assigned
                        && trajectory_signature(video, pixel, &sample_ticks) == signature
                        && trajectory_matches(video, pixel, &trajectory)
                    {
                        *is_assigned = true;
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

#[cfg(test)]
mod tests {
    use super::*;

    struct Lcg(u64);

    impl Lcg {
        fn next(&mut self, bound: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (self.0 >> 33) % bound
        }
    }

    /// Pixels drawn from a few shared trajectories, some flat, some sharing
    /// a signature at the sampled ticks but differing elsewhere, plus noise.
    fn video(rng: &mut Lcg) -> Video {
        let width = 1 + rng.next(12) as u32;
        let height = 1 + rng.next(9) as u32;
        let frames = 2 + rng.next(30) as usize;
        let shapes = 1 + rng.next(6) as usize;
        let trajectories: Vec<Vec<[i16; 3]>> = (0..shapes)
            .map(|_| {
                let flat = rng.next(4) == 0;
                (0..frames)
                    .map(|t| {
                        if flat || t == 0 {
                            [0; 3]
                        } else {
                            [
                                rng.next(9) as i16 - 4,
                                rng.next(5) as i16 - 2,
                                rng.next(3) as i16 - 1,
                            ]
                        }
                    })
                    .collect()
            })
            .collect();
        let pixels = (width * height) as usize;
        let mut kind = Vec::new();
        let mut base = Vec::new();
        for _ in 0..pixels {
            kind.push(rng.next(shapes as u64 + 2) as usize);
            base.push([
                20 + rng.next(200) as i16,
                20 + rng.next(200) as i16,
                20 + rng.next(200) as i16,
            ]);
        }
        // One tick that the eight samples skip, perturbed for some pixels:
        // equal signatures with different exact trajectories.
        let sampled: Vec<usize> = (0..8).map(|i| i * (frames - 1) / 7).collect();
        let hidden = (0..frames).find(|t| !sampled.contains(t));
        let frames = (0..frames)
            .map(|t| {
                (0..pixels)
                    .map(|p| {
                        let delta = match trajectories.get(kind[p]) {
                            Some(trajectory) => {
                                let mut delta = trajectory[t];
                                if Some(t) == hidden && p % 3 == 0 {
                                    delta[0] += 1;
                                }
                                delta
                            }
                            None if kind[p] == shapes => [0; 3],
                            None => [
                                rng.next(7) as i16 - 3,
                                rng.next(7) as i16 - 3,
                                rng.next(7) as i16 - 3,
                            ],
                        };
                        std::array::from_fn(|c| (base[p][c] + delta[c]) as u8)
                    })
                    .collect()
            })
            .collect();
        Video {
            width,
            height,
            timebase_num: 1,
            timebase_den: 24,
            frames,
        }
    }

    #[test]
    fn bucketed_grouping_matches_the_per_signature_rescan() {
        let limits = Limits::default();
        let mut rng = Lcg(0x5eed_0005);
        let mut groups = 0;
        for case in 0..3000 {
            let video = video(&mut rng);
            let expected =
                reference_modulation_candidate(&video, &limits, &mut Work::new(usize::MAX));
            let actual = modulation_candidate(&video, &limits, &mut Work::new(usize::MAX));
            assert_eq!(actual, expected, "case {case}");
            if let Ok(Some(modulation)) = actual {
                groups += modulation.curves.len();
            }
        }
        assert!(groups > 2000, "only {groups} groups exercised");
    }

    #[test]
    fn bucketed_grouping_charges_less_work_on_distinct_signatures() {
        // Every pixel its own signature: the rescan is quadratic in pixels.
        let video = Video {
            width: 64,
            height: 64,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0..16u32)
                .map(|t| {
                    (0..4096u32)
                        .map(|p| {
                            let z = (p * 16 + t).wrapping_mul(2_654_435_761);
                            [(z >> 8) as u8, (z >> 16) as u8, (z >> 24) as u8]
                        })
                        .collect()
                })
                .collect(),
        };
        let limits = Limits::default();
        let mut reference = Work::new(usize::MAX);
        let mut bucketed = Work::new(usize::MAX);
        assert_eq!(
            reference_modulation_candidate(&video, &limits, &mut reference),
            modulation_candidate(&video, &limits, &mut bucketed)
        );
        let spent = |work: &Work| usize::MAX - work.remaining;
        assert!(
            spent(&bucketed) * 20 < spent(&reference),
            "{} vs {}",
            spent(&bucketed),
            spent(&reference)
        );
    }
}

#[cfg(test)]
mod static_tests {
    use super::*;

    #[test]
    fn bucketed_grouping_is_linear_on_a_static_region() {
        // Two frames, almost every pixel unchanged: one signature bucket of
        // zero trajectories, which a restarting search marks quadratically.
        let video = Video {
            width: 64,
            height: 64,
            timebase_num: 1,
            timebase_den: 24,
            frames: (0..2u32)
                .map(|t| {
                    (0..4096u32)
                        .map(|p| {
                            let moved = t == 1 && p % 97 == 0;
                            [(p % 200) as u8 + u8::from(moved), (p / 64) as u8, 7]
                        })
                        .collect()
                })
                .collect(),
        };
        let limits = Limits::default();
        let mut reference = Work::new(usize::MAX);
        let mut bucketed = Work::new(usize::MAX);
        assert_eq!(
            reference_modulation_candidate(&video, &limits, &mut reference),
            modulation_candidate(&video, &limits, &mut bucketed)
        );
        let spent = |work: &Work| usize::MAX - work.remaining;
        // Two signature passes of 320 units per pixel, then linear scans.
        assert!(spent(&bucketed) < 4096 * 700, "{}", spent(&bucketed));
        assert!(spent(&bucketed) * 50 < spent(&reference));
    }
}
