// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded random-access decoding of version-eight temporal scenes
//! ([reference-v8](../../../specs/reference-v8.md)).
//!
//! [`TemporalDecoder`] owns a validated [`TemporalScene`] and exposes the
//! same query surface as [`crate::Decoder`]: direct frame and region seeks
//! and half-open sequences. Pixel semantics live entirely in
//! [`TemporalScene::evaluate_region`]; this type only checks queries, maps
//! rectangles, bounds output bytes and shares one work counter across the
//! frames of a sequence. Every tick is evaluated directly from the scene, so
//! decoding never depends on previously decoded frames.

use std::mem::size_of;

use vvf_core::temporal::{Region, TemporalScene};
use vvf_core::{Error, Limits, Rgb, Video};

use crate::Rect;

/// A version-eight scene validated once and immutable throughout decoding.
pub struct TemporalDecoder {
    scene: TemporalScene,
    limits: Limits,
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("decode size overflow"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("decode size overflow"))
}

fn reserve<T>(items: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(items)
        .map_err(|_| Error::Limit("decode allocation"))?;
    Ok(result)
}

fn dimension(value: u32) -> Result<usize, Error> {
    usize::try_from(value).map_err(|_| Error::Limit("decode size overflow"))
}

impl TemporalDecoder {
    /// Validate the complete scene (temporal layer, then base) under
    /// `limits`. Base scenes with motion caches fail as
    /// [`Error::Unsupported`].
    pub fn new(scene: TemporalScene, limits: Limits) -> Result<Self, Error> {
        scene.validate(&limits)?;
        Ok(Self { scene, limits })
    }

    pub fn scene(&self) -> &TemporalScene {
        &self.scene
    }

    fn full_frame(&self) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width: self.scene.base.field.width,
            height: self.scene.base.field.height,
        }
    }

    /// Reconstruct one integer tick directly, without evaluating prior ticks.
    pub fn decode_frame(&self, timestamp: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(timestamp, self.full_frame())
    }

    /// Reconstruct a row-major rectangle of one tick.
    pub fn decode_region(&self, timestamp: u32, rectangle: Rect) -> Result<Vec<Rgb>, Error> {
        let mut work = 0;
        self.region(timestamp, rectangle, &mut work)
    }

    /// Reconstruct the half-open tick interval `[start, end)`. Output bytes
    /// for the whole sequence are bounded up front and one work counter is
    /// shared by every frame.
    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        let field = &self.scene.base.field;
        if start >= end || end > field.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let frames_count = dimension(end - start)?;
        let pixel_count = mul(dimension(field.width)?, dimension(field.height)?)?;
        let samples = mul(pixel_count, frames_count)?;
        let frame_bytes = mul(samples, size_of::<Rgb>())?;
        let outer_bytes = mul(frames_count, size_of::<Vec<Rgb>>())?;
        let scratch_bytes = self.scene.scratch_bytes()?;
        if add(add(frame_bytes, outer_bytes)?, scratch_bytes)? > self.limits.max_output_bytes {
            return Err(Error::Limit("sequence output bytes"));
        }
        if samples > self.limits.max_work {
            return Err(Error::Limit("sequence work"));
        }
        let mut frames = reserve(frames_count)?;
        let mut work = 0;
        let rectangle = self.full_frame();
        for timestamp in start..end {
            frames.push(self.region(timestamp, rectangle, &mut work)?);
        }
        Ok(Video {
            width: field.width,
            height: field.height,
            timebase_num: field.timebase_num,
            timebase_den: field.timebase_den,
            frames,
        })
    }

    fn region(&self, timestamp: u32, rectangle: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        let field = &self.scene.base.field;
        if timestamp >= field.frame_count {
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
        if right > field.width || bottom > field.height {
            return Err(Error::Invalid("rectangle outside image"));
        }
        let count = mul(dimension(rectangle.width)?, dimension(rectangle.height)?)?;
        let output_bytes = mul(count, size_of::<Rgb>())?;
        if add(output_bytes, self.scene.scratch_bytes()?)? > self.limits.max_output_bytes {
            return Err(Error::Limit("frame output and scratch bytes"));
        }
        // Every output pixel costs at least one unit; reject hopeless
        // requests before sampling any curve.
        if add(*work, count)? > self.limits.max_work {
            return Err(Error::Limit("decode work"));
        }
        let region = Region {
            x: rectangle.x,
            y: rectangle.y,
            width: rectangle.width,
            height: rectangle.height,
        };
        self.scene
            .evaluate_region(timestamp, region, work, &self.limits)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Decoder;
    use vvf_core::temporal::{BreakOperation, BreakRule, OffsetCurve, TemporalLayer};
    use vvf_core::{Gate, GateKind, MotionCache, Programme, Scene};

    fn base() -> Scene {
        Scene {
            field: Programme {
                width: 3,
                height: 2,
                timebase_num: 1,
                timebase_den: 25,
                frame_count: 4,
                pixels: (0..6u8)
                    .map(|i| {
                        vec![Gate {
                            start: 0,
                            end: 4,
                            reference: [10 * i, 50, 100],
                            kind: GateKind::Linear {
                                end: [10 * i + 3, 53, 97],
                            },
                        }]
                    })
                    .collect(),
            },
            modulation: None,
            gain: None,
            regional_gain: None,
            motion: Vec::new(),
        }
    }

    fn rect(x: u32, y: u32, width: u32, height: u32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn replace_scene() -> TemporalScene {
        TemporalScene {
            base: base(),
            temporal: TemporalLayer {
                rules: vec![BreakRule {
                    id: 1,
                    region: Region {
                        x: 1,
                        y: 0,
                        width: 2,
                        height: 1,
                    },
                    start: 1,
                    end: 3,
                    priority: 0,
                    operation: BreakOperation::Replace([1, 2, 3]),
                }],
                ..TemporalLayer::default()
            },
        }
    }

    #[test]
    fn empty_layer_matches_base_decoder() {
        let reference = Decoder::new_scene(base(), Limits::default()).unwrap();
        let decoder = TemporalDecoder::new(
            TemporalScene {
                base: base(),
                temporal: TemporalLayer::default(),
            },
            Limits::default(),
        )
        .unwrap();
        for tick in 0..4 {
            assert_eq!(
                decoder.decode_frame(tick).unwrap(),
                reference.decode_frame(tick).unwrap()
            );
            let crop = rect(1, 1, 2, 1);
            assert_eq!(
                decoder.decode_region(tick, crop).unwrap(),
                reference.decode_region(tick, crop).unwrap()
            );
        }
        assert_eq!(
            decoder.decode_sequence(0, 4).unwrap(),
            reference.decode_sequence(0, 4).unwrap()
        );
    }

    #[test]
    fn region_maps_rect_and_matches_full_frame_crop() {
        let decoder = TemporalDecoder::new(replace_scene(), Limits::default()).unwrap();
        assert_eq!(decoder.scene(), &replace_scene());
        for tick in 0..4 {
            let frame = decoder.decode_frame(tick).unwrap();
            let crop = decoder.decode_region(tick, rect(1, 0, 2, 2)).unwrap();
            assert_eq!(crop, vec![frame[1], frame[2], frame[4], frame[5]]);
            let replaced = (1..3).contains(&tick);
            assert_eq!(frame[1] == [1, 2, 3], replaced);
            assert_eq!(frame[2] == [1, 2, 3], replaced);
            assert_ne!(frame[0], [1, 2, 3]);
        }
        let sequence = decoder.decode_sequence(1, 4).unwrap();
        assert_eq!(sequence.frames.len(), 3);
        assert_eq!(sequence.width, 3);
        assert_eq!(sequence.timebase_den, 25);
        for (offset, frame) in sequence.frames.iter().enumerate() {
            assert_eq!(frame, &decoder.decode_frame(offset as u32 + 1).unwrap());
        }
    }

    #[test]
    fn rejects_bad_queries_and_invalid_scenes() {
        let decoder = TemporalDecoder::new(replace_scene(), Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(4),
            Err(Error::Invalid("decode timestamp"))
        );
        for rectangle in [
            rect(0, 0, 0, 1),
            rect(0, 0, 1, 0),
            rect(3, 0, 1, 1),
            rect(0, 1, 1, 2),
            rect(u32::MAX, 0, 2, 1),
            rect(0, u32::MAX, 1, 2),
        ] {
            assert!(matches!(
                decoder.decode_region(0, rectangle),
                Err(Error::Invalid(_))
            ));
        }
        for (start, end) in [(2, 2), (3, 2), (0, 5), (4, 5)] {
            assert_eq!(
                decoder.decode_sequence(start, end).map(|_| ()),
                Err(Error::Invalid("sequence interval"))
            );
        }
        let mut scene = replace_scene();
        scene.temporal.rules[0].end = 5;
        assert!(matches!(
            TemporalDecoder::new(scene, Limits::default()),
            Err(Error::Invalid(_))
        ));
        let mut scene = replace_scene();
        scene.temporal.root = Some(OffsetCurve {
            knots: vec![(0, [0; 3]), (2, [0; 3])],
        });
        assert!(matches!(
            TemporalDecoder::new(scene, Limits::default()),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn motion_bases_are_unsupported() {
        let mut scene = replace_scene();
        scene.base.motion.push(MotionCache {
            cache_id: 0,
            width: 1,
            height: 1,
            pixels: vec![[9, 9, 9]],
            mask: vec![true],
            start_tick: 0,
            end_tick: 4,
            positions: vec![(0, 0); 4],
            priority: 0,
        });
        assert!(Decoder::new_scene(scene.base.clone(), Limits::default()).is_ok());
        assert!(matches!(
            TemporalDecoder::new(scene, Limits::default()),
            Err(Error::Unsupported(_))
        ));
    }

    #[test]
    fn tight_limits_fail_with_limit_errors() {
        let mut limited = 0;
        let mut decoded = 0;
        for max_work in (0..400).step_by(7) {
            let limits = Limits {
                max_work,
                ..Limits::default()
            };
            let decoder = match TemporalDecoder::new(replace_scene(), limits) {
                Ok(decoder) => decoder,
                Err(error) => {
                    assert!(matches!(error, Error::Limit(_)), "{error:?}");
                    limited += 1;
                    continue;
                }
            };
            for result in [
                decoder.decode_frame(1).map(|_| ()),
                decoder.decode_region(2, rect(1, 0, 1, 2)).map(|_| ()),
                decoder.decode_sequence(0, 4).map(|_| ()),
            ] {
                match result {
                    Ok(()) => decoded += 1,
                    Err(error) => {
                        assert!(matches!(error, Error::Limit(_)), "{error:?}");
                        limited += 1;
                    }
                }
            }
        }
        assert!(limited > 0 && decoded > 0);
    }
}
