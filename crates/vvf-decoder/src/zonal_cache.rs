// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Persistent field-only decoder that groups identical horizontal schedules.
//!
//! Zoning is bounded by `Limits::max_work`; the original programme remains
//! immutable. Constant gate samples persist across timestamps, while all other
//! gate kinds are sampled for each requested timestamp.
//!
//! Schedule grouping buckets candidate schedules by a hash before any pairwise
//! comparison. The bucket hash is a `DefaultHasher`, whose cross-toolchain
//! values are unspecified; that is safe because equality, never the hash,
//! decides zone identity, and buckets live only for this construction.
use std::{
    collections::HashMap,
    hash::{Hash, Hasher},
    mem::size_of,
};

use crate::Rect;
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb, Video};

/// Work counters for the most recent frame/region call or whole sequence call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ZonalStats {
    /// Gate sample evaluations (constant-cache hits are excluded).
    pub gate_evaluations: usize,
    /// Reuses of a previously sampled constant gate. The per-call schedule
    /// memo that suppresses repeated evaluation of any gate kind within one
    /// request is not counted here.
    pub cache_hits: usize,
    /// Number of destination RGB pixels written.
    pub pixel_writes: usize,
}

#[derive(Clone, Copy, Debug)]
struct Zone {
    y: u32,
    x_start: u32,
    x_end: u32,
    schedule: usize,
}

/// Stateful decoder for immutable field programmes. Each distinct schedule is
/// sampled at most once per call even if it owns many zones.
pub struct ZonalDecoder {
    programme: Programme,
    limits: Limits,
    representatives: Vec<usize>,
    zones: Vec<Zone>,
    /// Per-representative memo of constant gate samples. Entries persist only
    /// because `Programme` is immutable and only tick-invariant `Constant`
    /// samples are stored; the debug assertion in the decode path enforces the
    /// kind half of that directive §15.2 invalidation contract.
    constant_samples: Vec<Vec<Option<Rgb>>>,
    stats: ZonalStats,
    resident_bytes: usize,
    last_work: usize,
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b)
        .ok_or(Error::Limit("zonal cache size overflow"))
}
fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b)
        .ok_or(Error::Limit("zonal cache size overflow"))
}
fn reserve<T>(count: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(count)
        .map_err(|_| Error::Limit("zonal cache allocation"))?;
    Ok(v)
}
fn charge(work: &mut usize, amount: usize, limit: usize) -> Result<(), Error> {
    *work = add(*work, amount)?;
    if *work > limit {
        return Err(Error::Limit("zonal cache work"));
    }
    Ok(())
}

// Include all variable gate payload so collisions are checked by full equality.
fn schedule_hash(schedule: &[Gate], work: &mut usize, limit: usize) -> Result<u64, Error> {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    schedule.len().hash(&mut h);
    for gate in schedule {
        charge(work, 1, limit)?;
        gate.start.hash(&mut h);
        gate.end.hash(&mut h);
        gate.reference.hash(&mut h);
        match &gate.kind {
            GateKind::Constant => 0u8.hash(&mut h),
            GateKind::Linear { end } => {
                1u8.hash(&mut h);
                end.hash(&mut h);
            }
            GateKind::PiecewiseLinear { knots } => {
                2u8.hash(&mut h);
                knots.len().hash(&mut h);
                for knot in knots {
                    charge(work, 1, limit)?;
                    knot.hash(&mut h);
                }
            }
            GateKind::Raw { samples } => {
                3u8.hash(&mut h);
                samples.len().hash(&mut h);
                for sample in samples {
                    charge(work, 1, limit)?;
                    sample.hash(&mut h);
                }
            }
        }
    }
    Ok(h.finish())
}

fn same_schedule(a: &[Gate], b: &[Gate], work: &mut usize, limit: usize) -> Result<bool, Error> {
    if a.len() != b.len() {
        charge(work, 1, limit)?;
        return Ok(false);
    }
    for (left, right) in a.iter().zip(b) {
        charge(work, 1, limit)?;
        if left.start != right.start || left.end != right.end || left.reference != right.reference {
            return Ok(false);
        }
        match (&left.kind, &right.kind) {
            (GateKind::Constant, GateKind::Constant) => (),
            (GateKind::Linear { end: x }, GateKind::Linear { end: y }) => {
                if x != y {
                    return Ok(false);
                }
            }
            (GateKind::PiecewiseLinear { knots: x }, GateKind::PiecewiseLinear { knots: y }) => {
                charge(work, x.len().max(y.len()), limit)?;
                if x != y {
                    return Ok(false);
                }
            }
            (GateKind::Raw { samples: x }, GateKind::Raw { samples: y }) => {
                charge(work, x.len().max(y.len()), limit)?;
                if x != y {
                    return Ok(false);
                }
            }
            _ => return Ok(false),
        }
    }
    Ok(true)
}

impl ZonalDecoder {
    /// Construct a persistent decoder for a pure field programme.
    ///
    /// Validation and grouping are separate phases, each bounded by the full
    /// `max_work`. The caller-owned programme bytes are retained identically
    /// by the reference decoder and are therefore not charged here; the check
    /// covers the cache's own retained structures and the temporary grouping
    /// indices at their worst case before any reservation.
    pub fn new(programme: Programme, limits: Limits) -> Result<Self, Error> {
        programme.validate(&limits)?;
        let pixels = mul(programme.width as usize, programme.height as usize)?;
        let grouping_limit = limits.max_work;
        let mut work = 0usize;
        let total_gates = programme_gate_count(&programme)?;
        // Preflight peak logical allocation before any reserve: worst-case
        // retained zones/cache and the temporary grouping indices.
        let retained_upper = add(
            mul(
                pixels,
                size_of::<usize>() + size_of::<Zone>() + size_of::<Vec<Option<Rgb>>>(),
            )?,
            mul(total_gates, size_of::<Option<Rgb>>())?,
        )?;
        // Bucket key, schedule id, bucket header and hashbrown entry slack.
        let temporary_upper = mul(
            pixels,
            add(
                size_of::<u64>() + size_of::<usize>() + size_of::<Vec<usize>>(),
                16,
            )?,
        )?;
        if add(retained_upper, temporary_upper)? > limits.max_output_bytes {
            return Err(Error::Limit("zonal construction peak bytes"));
        }
        let mut representatives: Vec<usize> = reserve(pixels)?;
        let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut zones = reserve(pixels)?;
        let mut schedule_ids = reserve(pixels)?;
        for schedule in &programme.pixels {
            charge(&mut work, 1, grouping_limit)?;
            let hash = schedule_hash(schedule, &mut work, grouping_limit)?;
            let mut found = None;
            if let Some(bucket) = buckets.get(&hash) {
                for &candidate_id in bucket {
                    charge(&mut work, 1, grouping_limit)?;
                    let candidate_pixel = *representatives
                        .get(candidate_id)
                        .ok_or(Error::Invalid("zonal schedule index"))?;
                    let candidate: &[Gate] = programme
                        .pixels
                        .get(candidate_pixel)
                        .map(Vec::as_slice)
                        .ok_or(Error::Invalid("zonal representative"))?;
                    if same_schedule(schedule, candidate, &mut work, grouping_limit)? {
                        found = Some(candidate_id);
                        break;
                    }
                }
            }
            let schedule_id = if let Some(id) = found {
                id
            } else {
                let id = representatives.len();
                representatives.push(schedule_ids.len());
                buckets.entry(hash).or_default().push(id);
                id
            };
            schedule_ids.push(schedule_id);
        }
        // Horizontal equal-schedule runs are the cache zones. Keeping rows
        // separate makes region clipping and destination writes straightforward.
        for y in 0..programme.height {
            let row_start = mul(y as usize, programme.width as usize)?;
            let mut x = 0u32;
            while x < programme.width {
                charge(&mut work, 1, grouping_limit)?;
                let index = add(row_start, x as usize)?;
                let schedule = *schedule_ids
                    .get(index)
                    .ok_or(Error::Invalid("zonal pixel index"))?;
                let mut end_x = x + 1;
                while end_x < programme.width {
                    charge(&mut work, 1, grouping_limit)?;
                    let next = add(row_start, end_x as usize)?;
                    if schedule_ids.get(next) != Some(&schedule) {
                        break;
                    }
                    end_x += 1;
                }
                zones.push(Zone {
                    y,
                    x_start: x,
                    x_end: end_x,
                    schedule,
                });
                x = end_x;
            }
        }
        let mut constant_samples = reserve(representatives.len())?;
        for &pixel_index in &representatives {
            let schedule = programme
                .pixels
                .get(pixel_index)
                .ok_or(Error::Invalid("zonal representative"))?;
            charge(&mut work, schedule.len(), grouping_limit)?;
            let mut slots = reserve(schedule.len())?;
            slots.resize(schedule.len(), None);
            constant_samples.push(slots);
        }
        let cache_headers = mul(constant_samples.capacity(), size_of::<Vec<Option<Rgb>>>())?;
        let cache_slots = constant_samples.iter().try_fold(0usize, |sum, slots| {
            add(sum, mul(slots.capacity(), size_of::<Option<Rgb>>())?)
        })?;
        let schedule_bytes = mul(representatives.capacity(), size_of::<usize>())?;
        let zone_bytes = mul(zones.capacity(), size_of::<Zone>())?;
        let resident_bytes = add(
            schedule_bytes,
            add(zone_bytes, add(cache_headers, cache_slots)?)?,
        )?;
        if resident_bytes > limits.max_output_bytes {
            return Err(Error::Limit("zonal cache resident bytes"));
        }
        Ok(Self {
            programme,
            limits,
            representatives,
            zones,
            constant_samples,
            stats: ZonalStats::default(),
            resident_bytes,
            last_work: 0,
        })
    }

    pub fn programme(&self) -> &Programme {
        &self.programme
    }
    pub fn stats(&self) -> ZonalStats {
        self.stats
    }

    /// Decode the complete field at an arbitrary integer timestamp.
    pub fn decode_frame(&mut self, timestamp: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            timestamp,
            Rect {
                x: 0,
                y: 0,
                width: self.programme.width,
                height: self.programme.height,
            },
        )
    }

    /// Decode a validated half-open region at an arbitrary integer timestamp.
    pub fn decode_region(&mut self, timestamp: u32, rectangle: Rect) -> Result<Vec<Rgb>, Error> {
        self.stats = ZonalStats::default();
        let budget = self.limits.max_work;
        let (output, stats) = self.sample_region(timestamp, rectangle, budget)?;
        self.stats = stats;
        Ok(output)
    }

    /// Region core with an explicit work budget, so sequence calls share one
    /// allowance without rewriting `self.limits` mid-decode.
    fn sample_region(
        &mut self,
        timestamp: u32,
        rectangle: Rect,
        budget: usize,
    ) -> Result<(Vec<Rgb>, ZonalStats), Error> {
        if timestamp >= self.programme.frame_count {
            return Err(Error::Invalid("decode timestamp"));
        }
        if rectangle.width == 0 || rectangle.height == 0 {
            return Err(Error::Invalid("empty rectangle"));
        }
        let right = rectangle
            .x
            .checked_add(rectangle.width)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        let bottom = rectangle
            .y
            .checked_add(rectangle.height)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        if right > self.programme.width || bottom > self.programme.height {
            return Err(Error::Invalid("rectangle outside image"));
        }
        let count = mul(rectangle.width as usize, rectangle.height as usize)?;
        let output_bytes = mul(count, size_of::<Rgb>())?;
        let scratch_bytes = mul(self.representatives.len(), size_of::<Option<Rgb>>())?;
        if add(self.resident_bytes, add(output_bytes, scratch_bytes)?)?
            > self.limits.max_output_bytes
        {
            return Err(Error::Limit("zonal output and resident bytes"));
        }
        if count > budget {
            return Err(Error::Limit("zonal decode work"));
        }
        let mut output = reserve(count)?;
        let mut sample_by_schedule = reserve(self.representatives.len())?;
        sample_by_schedule.resize(self.representatives.len(), None);
        let mut stats = ZonalStats::default();
        let mut work = self.representatives.len();
        if work > budget {
            return Err(Error::Limit("zonal decode work"));
        }
        // Zones are emitted row-major, so a crop only visits the rows it
        // covers; zones outside those rows are neither evaluated nor charged.
        let first = self.zones.partition_point(|zone| zone.y < rectangle.y);
        for zone in &self.zones[first..] {
            charge(&mut work, 1, budget)?;
            if zone.y >= bottom {
                break;
            }
            let sample = if let Some(rgb) = sample_by_schedule.get(zone.schedule).copied().flatten()
            {
                rgb
            } else {
                let pixel_index = *self
                    .representatives
                    .get(zone.schedule)
                    .ok_or(Error::Invalid("zonal schedule index"))?;
                let schedule = self
                    .programme
                    .pixels
                    .get(pixel_index)
                    .ok_or(Error::Invalid("zonal representative"))?;
                let lookup_cost =
                    usize::BITS as usize - schedule.len().leading_zeros() as usize + 1;
                charge(&mut work, lookup_cost, budget)?;
                let insertion = schedule.partition_point(|gate| gate.start <= timestamp);
                let gate_index = insertion
                    .checked_sub(1)
                    .ok_or(Error::Invalid("missing active gate"))?;
                let gate = schedule
                    .get(gate_index)
                    .ok_or(Error::Invalid("active gate index"))?;
                let rgb = if matches!(gate.kind, GateKind::Constant) {
                    let cache = self
                        .constant_samples
                        .get_mut(zone.schedule)
                        .and_then(|v| v.get_mut(gate_index))
                        .ok_or(Error::Invalid("constant cache index"))?;
                    if let Some(rgb) = *cache {
                        stats.cache_hits = add(stats.cache_hits, 1)?;
                        rgb
                    } else {
                        charge(&mut work, 1, budget)?;
                        stats.gate_evaluations = add(stats.gate_evaluations, 1)?;
                        let rgb = gate.sample(timestamp)?;
                        debug_assert!(matches!(gate.kind, GateKind::Constant));
                        *cache = Some(rgb);
                        rgb
                    }
                } else {
                    let eval_cost = match &gate.kind {
                        GateKind::PiecewiseLinear { knots } => {
                            add(knots.len().saturating_mul(2), 1)?
                        }
                        _ => 1,
                    };
                    charge(&mut work, eval_cost, budget)?;
                    stats.gate_evaluations = add(stats.gate_evaluations, 1)?;
                    gate.sample(timestamp)?
                };
                *sample_by_schedule
                    .get_mut(zone.schedule)
                    .ok_or(Error::Invalid("zonal schedule index"))? = Some(rgb);
                rgb
            };
            let x0 = zone.x_start.max(rectangle.x);
            let x1 = zone.x_end.min(right);
            let row_offset = mul((zone.y - rectangle.y) as usize, rectangle.width as usize)?;
            for x in x0..x1 {
                charge(&mut work, 1, budget)?;
                let col = (x - rectangle.x) as usize;
                if add(row_offset, col)? != output.len() {
                    return Err(Error::Invalid("zonal output order"));
                }
                output.push(sample);
                stats.pixel_writes = add(stats.pixel_writes, 1)?;
            }
        }
        if stats.pixel_writes != count {
            return Err(Error::Invalid("incomplete zonal fill"));
        }
        self.last_work = work;
        Ok((output, stats))
    }

    /// Reconstruct the half-open tick interval `[start, end)`.
    pub fn decode_sequence(&mut self, start: u32, end: u32) -> Result<Video, Error> {
        self.stats = ZonalStats::default();
        if start >= end || end > self.programme.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let frames_count = (end - start) as usize;
        let pixels = mul(
            self.programme.width as usize,
            self.programme.height as usize,
        )?;
        let sample_count = mul(pixels, frames_count)?;
        let bytes = add(
            mul(sample_count, size_of::<Rgb>())?,
            mul(frames_count, size_of::<Vec<Rgb>>())?,
        )?;
        if add(self.resident_bytes, bytes)? > self.limits.max_output_bytes {
            return Err(Error::Limit("zonal sequence and resident bytes"));
        }
        if sample_count > self.limits.max_work {
            return Err(Error::Limit("zonal sequence work"));
        }
        let scratch_bytes = mul(self.representatives.len(), size_of::<Option<Rgb>>())?;
        if add(self.resident_bytes, add(bytes, scratch_bytes)?)? > self.limits.max_output_bytes {
            return Err(Error::Limit("zonal sequence and scratch bytes"));
        }
        let mut frames = reserve(frames_count)?;
        let max_work = self.limits.max_work;
        let rectangle = Rect {
            x: 0,
            y: 0,
            width: self.programme.width,
            height: self.programme.height,
        };
        let mut work_used = 0usize;
        let mut sequence_stats = ZonalStats::default();
        for timestamp in start..end {
            let budget = max_work
                .checked_sub(work_used)
                .ok_or(Error::Limit("zonal sequence work"))?;
            let (frame, stats) = self.sample_region(timestamp, rectangle, budget)?;
            work_used = add(work_used, self.last_work)?;
            sequence_stats.gate_evaluations =
                add(sequence_stats.gate_evaluations, stats.gate_evaluations)?;
            sequence_stats.cache_hits = add(sequence_stats.cache_hits, stats.cache_hits)?;
            sequence_stats.pixel_writes = add(sequence_stats.pixel_writes, stats.pixel_writes)?;
            frames.push(frame);
        }
        self.stats = sequence_stats;
        Ok(Video {
            width: self.programme.width,
            height: self.programme.height,
            timebase_num: self.programme.timebase_num,
            timebase_den: self.programme.timebase_den,
            frames,
        })
    }
}

fn programme_gate_count(programme: &Programme) -> Result<usize, Error> {
    programme.pixels.iter().try_fold(0usize, |sum, schedule| {
        sum.checked_add(schedule.len())
            .ok_or(Error::Limit("zonal cache size overflow"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Decoder;

    fn constant(start: u32, end: u32, rgb: Rgb) -> Gate {
        Gate {
            start,
            end,
            reference: rgb,
            kind: GateKind::Constant,
        }
    }

    fn varied_programme() -> Programme {
        let shared = vec![
            Gate {
                start: 0,
                end: 4,
                reference: [3, 7, 11],
                kind: GateKind::Linear { end: [19, 5, 2] },
            },
            Gate {
                start: 4,
                end: 8,
                reference: [19, 5, 2],
                kind: GateKind::PiecewiseLinear {
                    knots: vec![(0, [19, 5, 2]), (2, [80, 9, 4]), (3, [1, 2, 3])],
                },
            },
        ];
        Programme {
            width: 4,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 8,
            pixels: vec![
                shared.clone(),
                shared.clone(),
                vec![Gate {
                    start: 0,
                    end: 8,
                    reference: [8, 8, 8],
                    kind: GateKind::Raw {
                        samples: vec![
                            [8, 8, 8],
                            [1, 2, 3],
                            [4, 5, 6],
                            [7, 8, 9],
                            [9, 8, 7],
                            [6, 5, 4],
                            [3, 2, 1],
                            [0, 0, 0],
                        ],
                    },
                }],
                vec![constant(0, 2, [1, 0, 0]), constant(2, 8, [0, 1, 0])],
                shared.clone(),
                shared.clone(),
                shared.clone(),
                shared,
            ],
        }
    }

    #[test]
    fn random_access_full_and_region_match_reference_decoder() {
        let programme = varied_programme();
        let limits = Limits::default();
        let reference = Decoder::new(programme.clone(), limits).unwrap();
        let mut zonal = ZonalDecoder::new(programme, limits).unwrap();
        for tick in [7, 0, 4, 2, 6, 1, 5, 3, 0, 7] {
            assert_eq!(
                zonal.decode_frame(tick).unwrap(),
                reference.decode_frame(tick).unwrap()
            );
            let rect = Rect {
                x: 1,
                y: 0,
                width: 3,
                height: 2,
            };
            assert_eq!(
                zonal.decode_region(tick, rect).unwrap(),
                reference.decode_region(tick, rect).unwrap()
            );
            assert_eq!(zonal.stats().pixel_writes, 6);
        }
    }

    #[test]
    fn constant_gate_cache_survives_neighbor_gate_changes() {
        let programme = Programme {
            width: 3,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            frame_count: 4,
            pixels: vec![
                vec![constant(0, 4, [1, 2, 3])],
                vec![constant(0, 2, [1, 2, 3]), constant(2, 4, [8, 7, 6])],
                vec![constant(0, 4, [1, 2, 3])],
            ],
        };
        let mut decoder = ZonalDecoder::new(programme, Limits::default()).unwrap();
        decoder.decode_frame(0).unwrap();
        assert_eq!(decoder.stats().gate_evaluations, 2);
        decoder.decode_frame(2).unwrap();
        assert_eq!(decoder.stats().gate_evaluations, 1);
        assert_eq!(decoder.stats().cache_hits, 1);
        decoder.decode_frame(1).unwrap();
        assert_eq!(decoder.stats().gate_evaluations, 0);
        assert_eq!(decoder.stats().cache_hits, 2);
    }

    #[test]
    fn sequence_and_invalid_region_or_resource_budget() {
        let programme = varied_programme();
        let limits = Limits::default();
        let expected = Decoder::new(programme.clone(), limits)
            .unwrap()
            .decode_sequence(2, 5)
            .unwrap();
        let mut decoder = ZonalDecoder::new(programme.clone(), limits).unwrap();
        assert_eq!(decoder.decode_sequence(2, 5).unwrap(), expected);
        assert!(decoder
            .decode_region(
                0,
                Rect {
                    x: 3,
                    y: 1,
                    width: 2,
                    height: 1
                }
            )
            .is_err());
        assert!(decoder.decode_frame(8).is_err());
        let tiny = Limits {
            max_output_bytes: 128,
            ..limits
        };
        assert!(matches!(
            ZonalDecoder::new(programme, tiny),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn cropped_region_visits_only_its_rows_within_a_tight_budget() {
        let programme = Programme {
            width: 1,
            height: 128,
            frame_count: 1,
            timebase_num: 1,
            timebase_den: 24,
            pixels: (0..128).map(|_| vec![constant(0, 1, [2, 3, 4])]).collect(),
        };
        let limits = Limits::default();
        let reference = Decoder::new(programme.clone(), limits).unwrap();
        let mut decoder = ZonalDecoder::new(programme, limits).unwrap();
        let region = Rect {
            x: 0,
            y: 127,
            width: 1,
            height: 1,
        };
        // The crop charges only the zones in its covered rows, matching the
        // reference decoder's acceptance, instead of the whole image.
        decoder.limits.max_work = 10;
        assert_eq!(
            decoder.decode_region(0, region).unwrap(),
            reference.decode_region(0, region).unwrap()
        );
        // Even the visited row cannot complete below its minimal work.
        decoder.limits.max_work = 3;
        assert!(matches!(
            decoder.decode_region(0, region),
            Err(Error::Limit(_))
        ));
        // A failed call leaves no stale counters behind.
        assert_eq!(decoder.stats(), ZonalStats::default());
        let full = Rect {
            x: 0,
            y: 0,
            width: 1,
            height: 128,
        };
        decoder.limits.max_work = 10;
        assert!(decoder.decode_region(0, full).is_err());
    }

    #[test]
    fn distinct_schedules_group_within_a_linear_work_envelope() {
        // Regression for the review finding: 256x128 distinct-schedule pixels
        // must group without Theta(pixels*representatives) charged comparisons
        // that failed the plain decoder's budget.
        let frames = 2;
        let programme = Programme {
            width: 256,
            height: 128,
            frame_count: frames,
            timebase_num: 1,
            timebase_den: 24,
            pixels: (0..256 * 128)
                .map(|i| {
                    vec![Gate {
                        start: 0,
                        end: frames,
                        reference: [(i % 251) as u8, (i % 253) as u8, (i % 255) as u8],
                        kind: GateKind::Constant,
                    }]
                })
                .collect(),
        };
        let limits = Limits::default();
        let reference = Decoder::new(programme.clone(), limits).unwrap();
        let mut zonal = ZonalDecoder::new(programme, limits).unwrap();
        assert_eq!(zonal.representatives.len(), 256 * 128);
        assert_eq!(
            zonal.decode_frame(1).unwrap(),
            reference.decode_frame(1).unwrap()
        );
    }

    #[test]
    fn tight_output_budget_and_sequence_work_are_bounded() {
        let mut spare = Vec::with_capacity(4096);
        spare.push(constant(0, 8, [4, 5, 6]));
        let programme = Programme {
            width: 1,
            height: 1,
            frame_count: 8,
            timebase_num: 1,
            timebase_den: 24,
            pixels: vec![spare],
        };
        let tight = Limits {
            max_output_bytes: 4096,
            ..Limits::default()
        };
        // Owned source capacity is retained by every decoder and is charged by
        // none; only the cache's own structures count against the envelope.
        let mut decoder = ZonalDecoder::new(programme, tight).unwrap();
        assert_eq!(decoder.decode_frame(3).unwrap(), vec![[4, 5, 6]]);
        assert!(matches!(
            ZonalDecoder::new(
                varied_programme(),
                Limits {
                    max_output_bytes: 128,
                    ..Limits::default()
                }
            ),
            Err(Error::Limit(_))
        ));
        let mut decoder = ZonalDecoder::new(varied_programme(), Limits::default()).unwrap();
        // Each frame fits on its own; the full sequence shares one work cap.
        decoder.limits.max_work = 50;
        decoder.decode_frame(0).unwrap();
        assert!(matches!(
            decoder.decode_sequence(0, 8),
            Err(Error::Limit(_))
        ));
    }
}
