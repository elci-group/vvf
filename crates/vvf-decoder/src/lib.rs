// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Portable deterministic random-access reconstruction without compiler machinery.
#![forbid(unsafe_code)]

pub mod cidm;
pub mod hdls;
pub mod hdls_paged;
pub mod property_video;
pub mod temporal;
pub mod tiled;
pub mod zonal_cache;
#[cfg(feature = "mesut")]
mod mesut_backend;

use std::mem::size_of;
use vvf_core::{
    Error, GateKind, Limits, Modulation, Programme, Rgb, Scene, Video, GAIN_DENOMINATOR,
    NO_MODULATION,
};

/// Row-major output rectangle in source pixel coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// A programme is validated once and remains immutable throughout decoding.
#[derive(Clone)]
pub struct Decoder {
    scene: std::sync::Arc<Scene>,
    limits: Limits,
    #[cfg(feature = "mesut")]
    cancellation: Option<vvf_execution::CancellationToken>,
}

fn checked_add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("decode size overflow"))
}

fn checked_mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("decode size overflow"))
}

fn reserve<T>(items: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(items)
        .map_err(|_| Error::Limit("decode allocation"))?;
    Ok(result)
}

impl Decoder {
    pub fn new(programme: Programme, limits: Limits) -> Result<Self, Error> {
        programme.validate(&limits)?;
        Ok(Self {
            scene: std::sync::Arc::new(Scene {
                field: programme,
                modulation: None,
                gain: None,
                motion: Vec::new(),
            }),
            limits,
            #[cfg(feature = "mesut")]
            cancellation: None,
        })
    }

    pub fn new_scene(scene: Scene, limits: Limits) -> Result<Self, Error> {
        scene.validate(&limits)?;
        Ok(Self { scene: std::sync::Arc::new(scene), limits,
            #[cfg(feature = "mesut")]
            cancellation: None,
        })
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    pub fn programme(&self) -> &Programme {
        &self.scene.field
    }

    #[cfg(feature = "mesut")]
    pub fn with_cancellation(mut self, token: vvf_execution::CancellationToken) -> Self {
        self.cancellation = Some(token);
        self
    }

    /// Reconstruct one integer tick directly, without evaluating prior frames.
    pub fn decode_frame(&self, timestamp: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            timestamp,
            Rect {
                x: 0,
                y: 0,
                width: self.programme().width,
                height: self.programme().height,
            },
        )
    }

    pub fn decode_region(&self, timestamp: u32, rectangle: Rect) -> Result<Vec<Rgb>, Error> {
        let mut work = 0;
        self.region(timestamp, rectangle, &mut work)
    }

    /// Reconstruct the half-open tick interval [start, end).
    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        #[cfg(feature = "mesut")]
        return mesut_backend::sequence(self, start, end);
        #[cfg(not(feature = "mesut"))]
        self.decode_sequence_serial(start, end)
    }

    #[cfg_attr(feature = "mesut", allow(dead_code))]
    fn decode_sequence_serial(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start >= end || end > self.programme().frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let frames_count = (end - start) as usize;
        let pixel_count = checked_mul(
            self.programme().width as usize,
            self.programme().height as usize,
        )?;
        let samples = checked_mul(pixel_count, frames_count)?;
        let frame_bytes = checked_mul(samples, size_of::<Rgb>())?;
        let outer_bytes = checked_mul(frames_count, size_of::<Vec<Rgb>>())?;
        let scratch_bytes = self.scratch_bytes()?;
        if checked_add(checked_add(frame_bytes, outer_bytes)?, scratch_bytes)?
            > self.limits.max_output_bytes
        {
            return Err(Error::Limit("sequence output bytes"));
        }
        if samples > self.limits.max_work {
            return Err(Error::Limit("sequence work"));
        }
        let mut frames = reserve(frames_count)?;
        let mut work = 0;
        let rectangle = Rect {
            x: 0,
            y: 0,
            width: self.programme().width,
            height: self.programme().height,
        };
        for timestamp in start..end {
            frames.push(self.region(timestamp, rectangle, &mut work)?);
        }
        Ok(Video {
            width: self.programme().width,
            height: self.programme().height,
            timebase_num: self.programme().timebase_num,
            timebase_den: self.programme().timebase_den,
            frames,
        })
    }

    /// Bounded ordered reconstruction. Each frame is released when the sink
    /// returns; a slow sink prevents admission of the next wave. The scene's
    /// curves, references and resources are validated before any work is ready.
    #[cfg(feature = "mesut")]
    pub fn decode_sequence_to_sink(
        &self, start: u32, end: u32,
        mut sink: impl FnMut(u32, &[Rgb]) -> Result<(), Error>,
    ) -> Result<(), Error> {
        mesut_backend::stream(self, start, end, 0, |tick, frame| sink(tick, &frame))
    }

    /// Store frames using Mesut's blocking executor, without retaining the
    /// sequence or copying a full frame into a serialization buffer.
    #[cfg(feature = "mesut")]
    pub fn decode_sequence_to_writer<W: std::io::Write + Send + 'static>(
        &self, start: u32, end: u32, writer: W,
    ) -> Result<W, Error> {
        mesut_backend::write(self, start, end, writer)
    }

    fn region(&self, timestamp: u32, rectangle: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        if timestamp >= self.programme().frame_count {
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
        if right > self.programme().width || bottom > self.programme().height {
            return Err(Error::Invalid("rectangle outside image"));
        }
        let count = checked_mul(rectangle.width as usize, rectangle.height as usize)?;
        if checked_mul(count, size_of::<Rgb>())? > self.limits.max_output_bytes {
            return Err(Error::Limit("frame output bytes"));
        }
        if checked_add(*work, count)? > self.limits.max_work {
            return Err(Error::Limit("decode work"));
        }
        let output_bytes = checked_mul(count, size_of::<Rgb>())?;
        if checked_add(output_bytes, self.scratch_bytes()?)? > self.limits.max_output_bytes {
            return Err(Error::Limit("frame output and scratch bytes"));
        }
        let gain = if let Some(curve) = &self.scene.gain {
            // The curve sampler scans its bounded payload to uphold its public
            // validation contract. Reserve that cost and one multiplication
            // per channel per output pixel before sampling or decoding pixels.
            let sample_work = checked_add(checked_mul(curve.knots.len(), 3)?, 1)?;
            let gain_work = checked_add(sample_work, checked_mul(count, 3)?)?;
            if checked_add(*work, gain_work)? > self.limits.max_work {
                return Err(Error::Limit("decode gain work"));
            }
            *work = checked_add(*work, gain_work)?;
            Some(curve.sample(timestamp)?)
        } else {
            None
        };
        let curve_count = self
            .scene
            .modulation
            .as_ref()
            .map_or(0, |modulation| modulation.curves.len());
        let mut modulation_offsets = reserve(curve_count)?;
        modulation_offsets.resize(curve_count, [0i32; 3]);
        if let Some(modulation) = &self.scene.modulation {
            sample_modulation(
                modulation,
                timestamp,
                &mut modulation_offsets,
                work,
                &self.limits,
            )?;
        }
        let mut output = reserve(count)?;
        for y in rectangle.y..bottom {
            #[cfg(feature = "mesut")]
            if self.cancellation.as_ref().is_some_and(|token| token.is_cancelled()) {
                return Err(Error::Limit("Mesut compute task cancelled or failed"));
            }
            for x in rectangle.x..right {
                let index = checked_add(
                    checked_mul(y as usize, self.programme().width as usize)?,
                    x as usize,
                )?;
                let gates = self
                    .programme()
                    .pixels
                    .get(index)
                    .ok_or(Error::Invalid("pixel index"))?;
                let lookup_cost = usize::BITS as usize - gates.len().leading_zeros() as usize + 1;
                *work = checked_add(*work, lookup_cost)?;
                if *work > self.limits.max_work {
                    return Err(Error::Limit("decode work"));
                }
                // Validation guarantees nonempty, contiguous schedules. Binary
                // search still uses checked access to keep the error contract.
                let insertion = gates.partition_point(|gate| gate.start <= timestamp);
                let gate_index = insertion
                    .checked_sub(1)
                    .ok_or(Error::Invalid("missing active gate"))?;
                let gate = gates.get(gate_index).ok_or(Error::Invalid("gate index"))?;
                let evaluation_cost = match &gate.kind {
                    GateKind::PiecewiseLinear { knots } => checked_add(knots.len(), 1)?,
                    _ => 1,
                };
                *work = checked_add(*work, evaluation_cost)?;
                if *work > self.limits.max_work {
                    return Err(Error::Limit("decode work"));
                }
                let source = gate.sample(timestamp)?;
                let mut composed = [0i32; 3];
                for channel in 0..3 {
                    composed[channel] = if let Some(coefficients) = gain {
                        let product = i32::from(source[channel]) * i32::from(coefficients[channel]);
                        (product + i32::from(GAIN_DENOMINATOR) / 2) / i32::from(GAIN_DENOMINATOR)
                    } else {
                        i32::from(source[channel])
                    };
                }
                if let Some(modulation) = &self.scene.modulation {
                    let assignment = *modulation
                        .assignments
                        .get(index)
                        .ok_or(Error::Invalid("modulation assignment index"))?;
                    *work = checked_add(*work, 1)?;
                    if *work > self.limits.max_work {
                        return Err(Error::Limit("decode work"));
                    }
                    if assignment != NO_MODULATION {
                        let offset = modulation_offsets
                            .get(usize::from(assignment))
                            .ok_or(Error::Invalid("modulation assignment index"))?;
                        for channel in 0..3 {
                            composed[channel] += offset[channel];
                        }
                    }
                }
                if composed.iter().any(|value| !(0..=255).contains(value)) {
                    return Err(Error::Invalid("modulated RGB out of range"));
                }
                let pixel = [composed[0] as u8, composed[1] as u8, composed[2] as u8];
                output.push(pixel);
            }
        }
        // Overlay caches in normative order: lower priority and then lower
        // cache ID are drawn first; later opaque samples replace them.
        let cache_count = self.scene.motion.len();
        let sort_levels = usize::BITS as usize - cache_count.max(1).leading_zeros() as usize;
        let cache_order_work = checked_mul(cache_count, sort_levels + 1)?;
        *work = checked_add(*work, cache_order_work)?;
        if *work > self.limits.max_work {
            return Err(Error::Limit("motion cache ordering work"));
        }
        let mut order: Vec<usize> = reserve(cache_count)?;
        order.extend(0..self.scene.motion.len());
        order.sort_unstable_by_key(|&i| {
            let c = &self.scene.motion[i];
            (c.priority, c.cache_id)
        });
        for cache_index in order {
            let cache = &self.scene.motion[cache_index];
            if timestamp < cache.start_tick || timestamp >= cache.end_tick {
                continue;
            }
            let (origin_x, origin_y) = cache.positions[(timestamp - cache.start_tick) as usize];
            let ox = i64::from(origin_x);
            let oy = i64::from(origin_y);
            let left = ox.max(i64::from(rectangle.x));
            let top = oy.max(i64::from(rectangle.y));
            let right_cache = ox + i64::from(cache.width);
            let bottom_cache = oy + i64::from(cache.height);
            let right = right_cache.min(i64::from(right));
            let bottom = bottom_cache.min(i64::from(bottom));
            if left >= right || top >= bottom {
                continue;
            }
            let overlay_work = usize::try_from((right - left) * (bottom - top))
                .map_err(|_| Error::Limit("motion work"))?;
            *work = checked_add(*work, overlay_work)?;
            if *work > self.limits.max_work {
                return Err(Error::Limit("motion work"));
            }
            for y in top..bottom {
                for x in left..right {
                    let sx =
                        usize::try_from(x - ox).map_err(|_| Error::Invalid("motion coordinate"))?;
                    let sy =
                        usize::try_from(y - oy).map_err(|_| Error::Invalid("motion coordinate"))?;
                    let si = checked_add(checked_mul(sy, cache.width as usize)?, sx)?;
                    if cache.mask[si] {
                        let oi = checked_add(
                            checked_mul(
                                (y - i64::from(rectangle.y)) as usize,
                                rectangle.width as usize,
                            )?,
                            (x - i64::from(rectangle.x)) as usize,
                        )?;
                        output[oi] = cache.pixels[si];
                    }
                }
            }
        }
        Ok(output)
    }

    fn scratch_bytes(&self) -> Result<usize, Error> {
        let cache_order = checked_mul(self.scene.motion.len(), size_of::<usize>())?;
        let curve_offsets = checked_mul(
            self.scene
                .modulation
                .as_ref()
                .map_or(0, |modulation| modulation.curves.len()),
            size_of::<[i32; 3]>(),
        )?;
        checked_add(cache_order, curve_offsets)
    }
}

fn sample_modulation(
    modulation: &Modulation,
    timestamp: u32,
    offsets: &mut [[i32; 3]],
    work: &mut usize,
    limits: &Limits,
) -> Result<(), Error> {
    for (index, curve) in modulation.curves.iter().enumerate() {
        // sample() validates knot topology before its binary search; charge
        // enough for both validation scans and the search walk.
        let evaluation_cost = checked_add(checked_mul(curve.knots.len(), 3)?, 1)?;
        *work = checked_add(*work, evaluation_cost)?;
        if *work > limits.max_work {
            return Err(Error::Limit("decode modulation work"));
        }
        let local = curve.sample(timestamp)?;
        let parent = curve
            .parent
            .map(|parent| offsets[usize::from(parent)])
            .unwrap_or([0; 3]);
        for channel in 0..3 {
            offsets[index][channel] = parent[channel] + i32::from(local[channel]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::{GainCurve, Gate, ModulationCurve};

    fn fixture() -> Programme {
        Programme {
            width: 2,
            height: 2,
            timebase_num: 1,
            timebase_den: 25,
            frame_count: 4,
            pixels: vec![
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [1, 2, 3],
                    kind: GateKind::Constant,
                }],
                vec![
                    Gate {
                        start: 0,
                        end: 1,
                        reference: [0, 0, 0],
                        kind: GateKind::Constant,
                    },
                    Gate {
                        start: 1,
                        end: 4,
                        reference: [10, 0, 0],
                        kind: GateKind::Linear { end: [20, 0, 0] },
                    },
                ],
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [3, 2, 1],
                    kind: GateKind::Raw {
                        samples: vec![[3, 2, 1], [1, 2, 3], [7, 8, 9], [5, 4, 3]],
                    },
                }],
                vec![Gate {
                    start: 0,
                    end: 4,
                    reference: [0, 0, 0],
                    kind: GateKind::PiecewiseLinear {
                        knots: vec![(0, [0, 0, 0]), (1, [9, 0, 0]), (3, [3, 0, 0])],
                    },
                }],
            ],
        }
    }

    #[test]
    fn direct_seek_boundary_order_and_cropped_region() {
        let decoder = Decoder::new(fixture(), Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(3).unwrap(),
            vec![[1, 2, 3], [20, 0, 0], [5, 4, 3], [3, 0, 0]]
        );
        assert_eq!(
            decoder.decode_frame(1).unwrap(),
            vec![[1, 2, 3], [10, 0, 0], [1, 2, 3], [9, 0, 0]]
        );
        let crop = Rect {
            x: 1,
            y: 0,
            width: 1,
            height: 2,
        };
        assert_eq!(
            decoder.decode_region(2, crop).unwrap(),
            vec![[15, 0, 0], [6, 0, 0]]
        );
        let sequence = decoder.decode_sequence(1, 4).unwrap();
        assert_eq!(sequence.frames.len(), 3);
        for (offset, frame) in sequence.frames.iter().enumerate() {
            assert_eq!(frame, &decoder.decode_frame(offset as u32 + 1).unwrap());
        }
        assert_eq!(decoder.decode_frame(3).unwrap(), sequence.frames[2]);
    }

    #[test]
    fn rejects_invalid_queries_and_invalid_programmes() {
        let decoder = Decoder::new(fixture(), Limits::default()).unwrap();
        assert!(decoder.decode_frame(4).is_err());
        assert!(decoder.decode_sequence(3, 2).is_err());
        assert!(decoder.decode_sequence(0, 5).is_err());
        assert!(decoder.decode_sequence(2, 2).is_err());
        for rectangle in [
            Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 1,
            },
            Rect {
                x: 2,
                y: 0,
                width: 1,
                height: 1,
            },
            Rect {
                x: u32::MAX,
                y: 0,
                width: 2,
                height: 1,
            },
        ] {
            assert!(decoder.decode_region(0, rectangle).is_err());
        }
        let mut programme = fixture();
        programme.pixels[1][1].start = 2;
        assert!(Decoder::new(programme, Limits::default()).is_err());
    }

    #[test]
    fn sequence_allocation_and_aggregate_work_are_bounded() {
        // A programme can be retained within this limit, while one hundred
        // frames of output exceed it. Direct frame access still succeeds.
        let mut programme = fixture();
        programme.frame_count = 100;
        programme.pixels = vec![
            vec![Gate {
                start: 0,
                end: 100,
                reference: [1, 2, 3],
                kind: GateKind::Constant
            }];
            4
        ];
        let decoder = Decoder::new(
            programme,
            Limits {
                max_output_bytes: 1024,
                ..Limits::default()
            },
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(99).unwrap().len(), 4);
        assert!(matches!(
            decoder.decode_sequence(0, 100),
            Err(Error::Limit(_))
        ));
        let decoder = Decoder::new(
            fixture(),
            Limits {
                max_work: 20,
                ..Limits::default()
            },
        )
        .unwrap();
        assert!(matches!(
            decoder.decode_sequence(0, 4),
            Err(Error::Limit(_))
        ));
    }

    #[test]
    fn modulation_composes_once_and_applies_before_motion_in_regions_and_seeks() {
        let modulation = Modulation {
            curves: vec![
                ModulationCurve {
                    parent: None,
                    knots: vec![(0, [0, 0, 0]), (3, [2, -2, 0])],
                },
                ModulationCurve {
                    parent: Some(0),
                    knots: vec![(0, [1, 0, 0]), (3, [1, 0, 0])],
                },
            ],
            assignments: vec![1, NO_MODULATION, NO_MODULATION, NO_MODULATION],
        };
        let decoder = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: Some(modulation),
                gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(1).unwrap()[0], [3, 1, 3]);
        assert_eq!(decoder.decode_frame(3).unwrap()[0], [4, 0, 3]);
        assert_eq!(
            decoder
                .decode_region(
                    1,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 1,
                        height: 1,
                    },
                )
                .unwrap(),
            vec![[3, 1, 3]]
        );
        assert_eq!(
            decoder.decode_sequence(1, 4).unwrap().frames[0][0],
            decoder.decode_frame(1).unwrap()[0]
        );
    }

    #[test]
    fn modulation_rejects_out_of_gamut_instead_of_clamping() {
        let decoder = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: Some(Modulation {
                    curves: vec![ModulationCurve {
                        parent: None,
                        knots: vec![(0, [-2, 0, 0]), (3, [-2, 0, 0])],
                    }],
                    assignments: vec![0, NO_MODULATION, NO_MODULATION, NO_MODULATION],
                }),
                gain: None,
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert!(matches!(
            decoder.decode_frame(0),
            Err(Error::Invalid("modulated RGB out of range"))
        ));
    }

    #[test]
    fn gain_rounds_per_channel_supports_full_range_and_direct_seeks() {
        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [1, 255, 64],
            kind: GateKind::Constant,
        }];
        let decoder = Decoder::new_scene(
            Scene {
                field,
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [128, 128, 256]), (3, [128, 128, 256])],
                }),
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [1, 128, 64]);
        assert_eq!(decoder.decode_frame(0).unwrap()[0], [1, 128, 64]);
        assert_eq!(
            decoder.decode_sequence(1, 4).unwrap().frames[0][0],
            [1, 128, 64]
        );

        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [255, 0, 0],
            kind: GateKind::Constant,
        }];
        let max_gain = Decoder::new_scene(
            Scene {
                field,
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [1024, 0, 0]), (3, [1024, 0, 0])],
                }),
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert!(matches!(max_gain.decode_frame(0), Err(Error::Invalid(_))));

        let unity = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [256; 3]), (3, [256; 3])],
                }),
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(
            unity.decode_frame(3).unwrap(),
            Decoder::new(fixture(), Limits::default())
                .unwrap()
                .decode_frame(3)
                .unwrap()
        );

        let zero = Decoder::new_scene(
            Scene {
                field: fixture(),
                modulation: None,
                gain: Some(GainCurve {
                    knots: vec![(0, [0; 3]), (3, [0; 3])],
                }),
                motion: Vec::new(),
            },
            Limits::default(),
        )
        .unwrap();
        assert_eq!(zero.decode_frame(2).unwrap(), vec![[0; 3]; 4]);
    }

    #[test]
    fn gain_then_additive_composition_precedes_gamut_check_and_motion() {
        let mut field = fixture();
        field.pixels[0] = vec![Gate {
            start: 0,
            end: 4,
            reference: [255, 10, 20],
            kind: GateKind::Constant,
        }];
        let decoder = Decoder::new_scene(
            Scene {
                field,
                gain: Some(GainCurve {
                    knots: vec![(0, [1024, 256, 256]), (3, [1024, 256, 256])],
                }),
                modulation: Some(Modulation {
                    curves: vec![
                        ModulationCurve {
                            parent: None,
                            knots: vec![(0, [-510, 0, 0]), (3, [-510, 0, 0])],
                        },
                        ModulationCurve {
                            parent: Some(0),
                            knots: vec![(0, [-255, 0, 0]), (3, [-255, 0, 0])],
                        },
                    ],
                    assignments: vec![1, NO_MODULATION, NO_MODULATION, NO_MODULATION],
                }),
                motion: vec![vvf_core::MotionCache {
                    cache_id: 7,
                    width: 1,
                    height: 1,
                    pixels: vec![[9, 8, 7]],
                    mask: vec![true],
                    start_tick: 0,
                    end_tick: 4,
                    positions: vec![(0, 0); 4],
                    priority: 0,
                }],
            },
            Limits::default(),
        )
        .unwrap();
        // 255 * 4 is temporarily 1020; the assigned additive offset brings it
        // back into gamut. The motion overlay is applied after that composition.
        assert_eq!(decoder.decode_frame(2).unwrap()[0], [9, 8, 7]);
        let mut no_motion = decoder.scene().clone();
        no_motion.motion.clear();
        let no_motion = Decoder::new_scene(no_motion, Limits::default()).unwrap();
        assert_eq!(no_motion.decode_frame(2).unwrap()[0], [255, 10, 20]);
    }
}
