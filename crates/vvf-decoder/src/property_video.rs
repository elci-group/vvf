// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded random access decoding for property-backed RGB8 video.

use std::mem::size_of;

use vvf_core::properties::{PropertyLimits, PropertyState};
use vvf_core::property_video::PropertyVideo;
use vvf_core::{Error, Limits, Rgb, Video};

use crate::Rect;

const MAX_SCOPE_DEPTH: usize = 64;

/// An immutable, validated property video and its separately owned runtime.
pub struct PropertyDecoder {
    video: PropertyVideo,
    runtime: vvf_core::properties::PropertyRuntime,
    limits: Limits,
    decode_work: usize,
    runtime_bytes: usize,
    resident_bytes: usize,
}

fn add(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit("property decode size"))
}

fn mul(a: usize, b: usize) -> Result<usize, Error> {
    a.checked_mul(b).ok_or(Error::Limit("property decode size"))
}

fn reserve<T>(count: usize) -> Result<Vec<T>, Error> {
    let mut result = Vec::new();
    result
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("property decode allocation"))?;
    Ok(result)
}

fn charge(work: &mut usize, amount: usize, limit: usize) -> Result<(), Error> {
    *work = add(*work, amount)?;
    if *work > limit {
        return Err(Error::Limit("property decode work"));
    }
    Ok(())
}

impl PropertyDecoder {
    /// Validate and prepare a property video. Half the work budget is reserved
    /// for preparation; the remaining half bounds each reconstruction request.
    pub fn new(video: PropertyVideo, limits: Limits) -> Result<Self, Error> {
        let decode_work = limits.max_work.saturating_sub(limits.max_work / 2);
        let prepare_limits = Limits {
            max_work: limits.max_work / 2,
            ..limits
        };
        let runtime = video.runtime(&prepare_limits)?;
        let runtime_bytes = runtime.allocation_bytes();
        let source_bytes = video.allocation_bytes()?;
        let resident_bytes = add(source_bytes, runtime_bytes)?;
        if resident_bytes > limits.max_output_bytes {
            return Err(Error::Limit("property decoder resident bytes"));
        }
        Ok(Self {
            video,
            runtime,
            limits,
            decode_work,
            runtime_bytes,
            resident_bytes,
        })
    }

    pub fn video(&self) -> &PropertyVideo {
        &self.video
    }

    pub fn decode_frame(&self, timestamp: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            timestamp,
            Rect {
                x: 0,
                y: 0,
                width: self.video.width,
                height: self.video.height,
            },
        )
    }

    pub fn decode_region(&self, timestamp: u32, rectangle: Rect) -> Result<Vec<Rgb>, Error> {
        let mut work = 0;
        self.region(timestamp, rectangle, &mut work)
    }

    /// Decode the half-open tick range [start, end), sharing memory and work
    /// limits across the complete returned sequence.
    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start >= end || end > self.video.frame_count {
            return Err(Error::Invalid("sequence interval"));
        }
        let pixels = mul(self.video.width as usize, self.video.height as usize)?;
        let frame_count = (end - start) as usize;
        let samples = mul(pixels, frame_count)?;
        let output_bytes = mul(samples, size_of::<Rgb>())?;
        let headers = mul(frame_count, size_of::<Vec<Rgb>>())?;
        let scratch = self.scratch_bytes()?;
        self.check_envelope(output_bytes, headers, scratch)?;

        let mut work = 0;
        let mut frames = reserve(frame_count)?;
        let rectangle = Rect {
            x: 0,
            y: 0,
            width: self.video.width,
            height: self.video.height,
        };
        for timestamp in start..end {
            frames.push(self.region(timestamp, rectangle, &mut work)?);
        }
        Ok(Video {
            width: self.video.width,
            height: self.video.height,
            timebase_num: self.video.timebase_num,
            timebase_den: self.video.timebase_den,
            frames,
        })
    }

    fn scratch_bytes(&self) -> Result<usize, Error> {
        mul(MAX_SCOPE_DEPTH, size_of::<i64>())
    }

    fn check_envelope(
        &self,
        output_bytes: usize,
        headers: usize,
        scratch: usize,
    ) -> Result<(), Error> {
        if add(
            add(add(self.resident_bytes, output_bytes)?, headers)?,
            scratch,
        )? > self.limits.max_output_bytes
        {
            return Err(Error::Limit("property decode peak bytes"));
        }
        Ok(())
    }

    fn region(&self, timestamp: u32, rectangle: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        if timestamp >= self.video.frame_count {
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
        if right > self.video.width || bottom > self.video.height {
            return Err(Error::Invalid("rectangle outside image"));
        }
        let count = mul(rectangle.width as usize, rectangle.height as usize)?;
        let output_bytes = mul(count, size_of::<Rgb>())?;
        let scratch_bytes = self.scratch_bytes()?;
        self.check_envelope(output_bytes, 0, scratch_bytes)?;
        charge(work, count, self.decode_work)?;

        // Placeholder initialization is only storage initialization. Every
        // requested pixel is overwritten from the validated exact partition.
        let mut output = reserve(count)?;
        output.resize(count, [0; 3]);
        let resolve_limits = PropertyLimits {
            max_scopes: self.limits.max_dictionary_entries.min(65_536),
            max_definitions: self.limits.max_gates.min(1_000_000),
            max_breaks: self.limits.max_gates.min(1_000_000),
            max_knots: self.limits.max_knots.min(1_000_000),
            max_scope_depth: MAX_SCOPE_DEPTH,
            max_work: self.decode_work.saturating_sub(*work),
            max_bytes: add(self.runtime_bytes, scratch_bytes)?,
        };

        for patch in &self.video.patches {
            // Charge every partition entry, including entries outside the ROI.
            charge(work, 1, self.decode_work)?;
            let patch_right = patch.x + patch.width;
            let patch_bottom = patch.y + patch.height;
            let x0 = rectangle.x.max(patch.x);
            let y0 = rectangle.y.max(patch.y);
            let x1 = right.min(patch_right);
            let y1 = bottom.min(patch_bottom);
            if x0 >= x1 || y0 >= y1 {
                continue;
            }
            let mut rgb = [0; 3];
            for (channel, key) in patch.keys.iter().enumerate() {
                let remaining = self.decode_work.saturating_sub(*work);
                let channel_limits = PropertyLimits {
                    max_work: remaining,
                    ..resolve_limits
                };
                let (state, used) = self.runtime.resolve_counted(
                    patch.scope,
                    *key,
                    u64::from(timestamp),
                    &channel_limits,
                )?;
                charge(work, used, self.decode_work)?;
                let value = match state {
                    PropertyState::Value(value) => {
                        u8::try_from(value).map_err(|_| Error::Invalid("RGB property value"))?
                    }
                    PropertyState::Missing | PropertyState::Invalidated => {
                        return Err(Error::Invalid("missing RGB property"));
                    }
                };
                rgb[channel] = value;
            }
            for y in y0..y1 {
                for x in x0..x1 {
                    let output_index = (y - rectangle.y) as usize * rectangle.width as usize
                        + (x - rectangle.x) as usize;
                    output[output_index] = rgb;
                }
            }
        }
        Ok(output)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::properties::{
        BreakOperation, BreakRule, DefinitionValue, Interval, PropertyDefinition, Scope,
    };
    use vvf_core::property_video::PropertyPatch;

    fn interval(start: u64, end: u64) -> Interval {
        Interval { start, end }
    }

    fn fixture() -> PropertyVideo {
        let scopes = vec![Scope {
            id: 1,
            parent: None,
            lifetime: interval(0, 4),
        }];
        let definitions = vec![
            PropertyDefinition {
                id: 1,
                scope: 1,
                key: 10,
                validity: interval(0, 4),
                precedence: 0,
                value: DefinitionValue::Curve(vec![(0, 10), (3, 40)]),
            },
            PropertyDefinition {
                id: 2,
                scope: 1,
                key: 11,
                validity: interval(0, 4),
                precedence: 0,
                value: DefinitionValue::Constant(20),
            },
            PropertyDefinition {
                id: 3,
                scope: 1,
                key: 12,
                validity: interval(0, 4),
                precedence: 0,
                value: DefinitionValue::Constant(30),
            },
        ];
        let patches = vec![
            PropertyPatch {
                x: 0,
                y: 0,
                width: 1,
                height: 2,
                scope: 1,
                keys: [10, 11, 12],
            },
            PropertyPatch {
                x: 1,
                y: 0,
                width: 1,
                height: 2,
                scope: 1,
                keys: [10, 11, 12],
            },
        ];
        PropertyVideo {
            width: 2,
            height: 2,
            timebase_num: 1,
            timebase_den: 24,
            frame_count: 4,
            scopes,
            definitions,
            breaks: Vec::new(),
            patches,
        }
    }

    #[test]
    fn random_access_curve_sampling_and_rectangular_region() {
        let decoder = PropertyDecoder::new(fixture(), Limits::default()).unwrap();
        assert_eq!(decoder.decode_frame(3).unwrap(), vec![[40, 20, 30]; 4]);
        assert_eq!(decoder.decode_frame(0).unwrap(), vec![[10, 20, 30]; 4]);
        assert_eq!(
            decoder
                .decode_region(
                    1,
                    Rect {
                        x: 0,
                        y: 0,
                        width: 2,
                        height: 2,
                    },
                )
                .unwrap(),
            vec![[20, 20, 30]; 4]
        );
        assert_eq!(
            decoder.decode_sequence(2, 4).unwrap().frames,
            vec![vec![[30, 20, 30]; 4], vec![[40, 20, 30]; 4]]
        );
    }

    #[test]
    fn break_addition_expires_and_invalid_state_is_distinct_from_zero() {
        let mut video = fixture();
        video.breaks.push(BreakRule {
            id: 1,
            scope: 1,
            key: 11,
            validity: interval(1, 2),
            precedence: 0,
            operation: BreakOperation::Add(7),
        });
        let decoder = PropertyDecoder::new(video.clone(), Limits::default()).unwrap();
        assert_eq!(decoder.decode_frame(1).unwrap(), vec![[20, 27, 30]; 4]);
        assert_eq!(decoder.decode_frame(2).unwrap(), vec![[30, 20, 30]; 4]);

        video.definitions[1].value = DefinitionValue::Invalidate;
        let decoder = PropertyDecoder::new(video, Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(0),
            Err(Error::Invalid("missing RGB property"))
        );
    }

    #[test]
    fn child_differential_and_replacement_break_resume_on_expiry() {
        let mut video = fixture();
        video.scopes.push(Scope {
            id: 2,
            parent: Some(1),
            lifetime: interval(0, 4),
        });
        video.definitions.push(PropertyDefinition {
            id: 4,
            scope: 2,
            key: 10,
            validity: interval(0, 4),
            precedence: 0,
            value: DefinitionValue::Differential(5),
        });
        for patch in &mut video.patches {
            patch.scope = 2;
        }
        video.breaks.push(BreakRule {
            id: 1,
            scope: 2,
            key: 12,
            validity: interval(2, 3),
            precedence: 0,
            operation: BreakOperation::Replace(99),
        });
        let decoder = PropertyDecoder::new(video, Limits::default()).unwrap();
        assert_eq!(decoder.decode_frame(2).unwrap(), vec![[35, 20, 99]; 4]);
        assert_eq!(decoder.decode_frame(3).unwrap(), vec![[45, 20, 30]; 4]);
    }

    #[test]
    fn partial_region_crossing_patch_boundaries_is_row_major() {
        let decoder = PropertyDecoder::new(fixture(), Limits::default()).unwrap();
        assert_eq!(
            decoder
                .decode_region(
                    2,
                    Rect {
                        x: 0,
                        y: 1,
                        width: 2,
                        height: 1,
                    },
                )
                .unwrap(),
            vec![[30, 20, 30]; 2]
        );
        assert_eq!(
            decoder
                .decode_region(
                    2,
                    Rect {
                        x: 1,
                        y: 0,
                        width: 1,
                        height: 2,
                    },
                )
                .unwrap(),
            vec![[30, 20, 30]; 2]
        );
    }

    #[test]
    fn rejects_out_of_range_values_timestamps_regions_and_tight_budgets() {
        let mut video = fixture();
        video.definitions[0].value = DefinitionValue::Constant(256);
        let decoder = PropertyDecoder::new(video, Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(0),
            Err(Error::Invalid("RGB property value"))
        );
        assert_eq!(
            decoder.decode_frame(4),
            Err(Error::Invalid("decode timestamp"))
        );
        assert!(decoder
            .decode_region(
                0,
                Rect {
                    x: 1,
                    y: 1,
                    width: 2,
                    height: 1,
                },
            )
            .is_err());
        assert!(PropertyDecoder::new(
            fixture(),
            Limits {
                max_output_bytes: 64,
                ..Limits::default()
            }
        )
        .is_err());
        assert!(PropertyDecoder::new(
            fixture(),
            Limits {
                max_work: 1,
                ..Limits::default()
            }
        )
        .is_err());
    }

    #[test]
    fn static_zero_is_a_valid_rgb_channel_value() {
        let mut video = fixture();
        video.definitions[0].value = DefinitionValue::Constant(0);
        let decoder = PropertyDecoder::new(video, Limits::default()).unwrap();
        assert_eq!(decoder.decode_frame(0).unwrap(), vec![[0, 20, 30]; 4]);
    }
}
