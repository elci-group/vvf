// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded direct-seek reconstruction of persistent CIDM texture planes.
use crate::{checked_add as add, checked_mul as mul, reserve, Rect};
use std::mem::size_of;
use vvf_core::{cidm::CidmScene, Error, Limits, Rgb, Video};

pub struct CidmDecoder {
    scene: CidmScene,
    limits: Limits,
    resident_bytes: usize,
}

impl CidmDecoder {
    pub fn new(scene: CidmScene, limits: Limits) -> Result<Self, Error> {
        scene.validate(&limits)?;
        let resident_bytes = scene.allocation_bytes()?;
        Ok(Self {
            scene,
            limits,
            resident_bytes,
        })
    }

    pub fn scene(&self) -> &CidmScene {
        &self.scene
    }

    pub fn resident_bytes(&self) -> usize {
        self.resident_bytes
    }

    pub fn decode_frame(&self, tick: u32) -> Result<Vec<Rgb>, Error> {
        self.decode_region(
            tick,
            Rect {
                x: 0,
                y: 0,
                width: self.scene.width,
                height: self.scene.height,
            },
        )
    }

    pub fn decode_region(&self, tick: u32, rect: Rect) -> Result<Vec<Rgb>, Error> {
        self.region(tick, rect, &mut 0)
    }

    fn region_work(&self, rect: Rect) -> Result<usize, Error> {
        let samples = mul(rect.width as usize, rect.height as usize)?;
        let search = usize::BITS as usize - self.scene.residuals.len().leading_zeros() as usize + 1;
        add(
            mul(samples, add(4, mul(self.scene.planes.len(), 24)?)?)?,
            mul(rect.height as usize, search)?,
        )
    }

    fn region(&self, tick: u32, rect: Rect, work: &mut usize) -> Result<Vec<Rgb>, Error> {
        if tick as usize >= self.scene.cameras.len() {
            return Err(Error::Invalid("decode timestamp"));
        }
        let right = rect
            .x
            .checked_add(rect.width)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        let bottom = rect
            .y
            .checked_add(rect.height)
            .ok_or(Error::Invalid("rectangle overflow"))?;
        if rect.width == 0
            || rect.height == 0
            || right > self.scene.width
            || bottom > self.scene.height
        {
            return Err(Error::Invalid("CIDM rectangle"));
        }
        let pixels = mul(rect.width as usize, rect.height as usize)?;
        if add(self.resident_bytes, mul(pixels, size_of::<Rgb>())?)? > self.limits.max_output_bytes
        {
            return Err(Error::Limit("CIDM decode residency"));
        }
        *work = add(*work, self.region_work(rect)?)?;
        if *work > self.limits.max_work {
            return Err(Error::Limit("CIDM decode work"));
        }
        let mut output = reserve(pixels)?;
        for y in rect.y..bottom {
            let output_start = output.len();
            for x in rect.x..right {
                output.push(self.scene.sample_prediction(tick, x, y)?.0);
            }
            let first_pixel = add(mul(y as usize, self.scene.width as usize)?, rect.x as usize)?;
            let last_pixel = add(first_pixel, rect.width as usize)?;
            let first = self
                .scene
                .residuals
                .partition_point(|r| (r.tick, r.pixel as usize) < (tick, first_pixel));
            for residual in &self.scene.residuals[first..] {
                if residual.tick != tick || residual.pixel as usize >= last_pixel {
                    break;
                }
                output[output_start + residual.pixel as usize - first_pixel] = residual.value;
            }
        }
        Ok(output)
    }

    pub fn decode_sequence(&self, start: u32, end: u32) -> Result<Video, Error> {
        if start >= end || end as usize > self.scene.cameras.len() {
            return Err(Error::Invalid("sequence interval"));
        }
        let count = (end - start) as usize;
        let pixels = mul(self.scene.width as usize, self.scene.height as usize)?;
        let output_bytes = add(
            mul(mul(count, pixels)?, size_of::<Rgb>())?,
            mul(count, size_of::<Vec<Rgb>>())?,
        )?;
        if add(self.resident_bytes, output_bytes)? > self.limits.max_output_bytes {
            return Err(Error::Limit("CIDM sequence residency"));
        }
        let rect = Rect {
            x: 0,
            y: 0,
            width: self.scene.width,
            height: self.scene.height,
        };
        if mul(count, self.region_work(rect)?)? > self.limits.max_work {
            return Err(Error::Limit("CIDM sequence work"));
        }
        let mut frames = reserve(count)?;
        let mut work = 0;
        for tick in start..end {
            frames.push(self.region(tick, rect, &mut work)?);
        }
        Ok(Video {
            width: self.scene.width,
            height: self.scene.height,
            timebase_num: self.scene.timebase_num,
            timebase_den: self.scene.timebase_den,
            frames,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vvf_core::cidm::{Camera, Plane, Residual};
    fn scene() -> CidmScene {
        CidmScene {
            width: 3,
            height: 1,
            timebase_num: 1,
            timebase_den: 30,
            background: [0; 3],
            cameras: vec![
                Camera {
                    x_q8: 0,
                    y_q8: 0,
                    zoom_q8: 256,
                },
                Camera {
                    x_q8: 256,
                    y_q8: 0,
                    zoom_q8: 256,
                },
            ],
            planes: vec![Plane {
                origin_x: 0,
                origin_y: 0,
                depth_q8: 256,
                width: 3,
                height: 1,
                texture: vec![[1; 3], [2; 3], [3; 3]],
            }],
            residuals: vec![Residual {
                tick: 1,
                pixel: 1,
                value: [9; 3],
            }],
        }
    }
    #[test]
    fn direct_seek_region_occlusion_and_residual() {
        let decoder = CidmDecoder::new(scene(), Limits::default()).unwrap();
        assert_eq!(
            decoder.decode_frame(1).unwrap(),
            vec![[2; 3], [9; 3], [0; 3]]
        );
        assert_eq!(
            decoder.decode_frame(0).unwrap(),
            vec![[1; 3], [2; 3], [3; 3]]
        );
        assert_eq!(
            decoder
                .decode_region(
                    1,
                    Rect {
                        x: 1,
                        y: 0,
                        width: 2,
                        height: 1
                    }
                )
                .unwrap(),
            vec![[9; 3], [0; 3]]
        );
        assert_eq!(
            decoder.decode_sequence(0, 2).unwrap().frames[1],
            decoder.decode_frame(1).unwrap()
        );
        assert!(decoder.decode_frame(2).is_err());
        assert!(decoder
            .decode_region(
                0,
                Rect {
                    x: u32::MAX,
                    y: 0,
                    width: 2,
                    height: 1
                }
            )
            .is_err());
    }
    #[test]
    fn cumulative_work_and_resident_plus_output_are_bounded() {
        let mut decoder = CidmDecoder::new(scene(), Limits::default()).unwrap();
        let rect = Rect {
            x: 0,
            y: 0,
            width: 3,
            height: 1,
        };
        decoder.limits.max_work = decoder.region_work(rect).unwrap();
        assert!(decoder.decode_frame(0).is_ok());
        assert!(decoder.decode_sequence(0, 2).is_err());
        decoder.limits.max_output_bytes = decoder.resident_bytes + 8;
        assert!(decoder.decode_frame(0).is_err());
    }
}
