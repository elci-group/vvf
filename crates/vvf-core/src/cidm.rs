// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Restricted scene-space prediction: opaque frontoparallel texture planes.
//!
//! Camera translation and depth share an arbitrary scale. This profile makes
//! no claim of metric depth, shading inference or arbitrary 3D reconstruction.
use super::{add, bounded, dimensions, mul, Error, Limits, Rgb};
use std::mem::size_of;

/// Finite coefficient envelope; positive depth and zoom are also nonzero.
pub const PARAMETER_LIMIT: u32 = 1 << 20;

/// Shared camera state for one integer tick. Q8 unity is 256.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Camera {
    pub x_q8: i32,
    pub y_q8: i32,
    /// Uniform scale about the output's top-left origin.
    pub zoom_q8: u32,
}

/// Persistent RGB texture in reference-view pixel coordinates.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Plane {
    pub origin_x: i32,
    pub origin_y: i32,
    /// Larger values are further from the observer.
    pub depth_q8: u32,
    pub width: u32,
    pub height: u32,
    pub texture: Vec<Rgb>,
}

/// Absolute replacement after compositing, including newly exposed content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Residual {
    pub tick: u32,
    pub pixel: u32,
    pub value: Rgb,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CidmScene {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub background: Rgb,
    /// One state per frame; its length is the frame count.
    pub cameras: Vec<Camera>,
    /// Strictly descending depth, so the last plane is nearest.
    pub planes: Vec<Plane>,
    /// Strictly increasing `(tick, pixel)` addresses.
    pub residuals: Vec<Residual>,
}

fn signed_parameter(value: i32) -> bool {
    value.unsigned_abs() <= PARAMETER_LIMIT
}

fn positive_parameter(value: u32) -> bool {
    value != 0 && value <= PARAMETER_LIMIT
}

impl CidmScene {
    /// Retained heap capacities, excluding the caller-owned scene struct.
    pub fn allocation_bytes(&self) -> Result<usize, Error> {
        let mut bytes = add(
            mul(self.cameras.capacity(), size_of::<Camera>())?,
            mul(self.planes.capacity(), size_of::<Plane>())?,
        )?;
        bytes = add(
            bytes,
            mul(self.residuals.capacity(), size_of::<Residual>())?,
        )?;
        for plane in &self.planes {
            bytes = add(bytes, mul(plane.texture.capacity(), size_of::<Rgb>())?)?;
        }
        Ok(bytes)
    }

    pub fn validate(&self, limits: &Limits) -> Result<(), Error> {
        let pixels = dimensions(
            self.width,
            self.height,
            self.timebase_num,
            self.timebase_den,
            limits,
        )?;
        if self.cameras.is_empty() || self.cameras.len() > u32::MAX as usize {
            return Err(Error::Invalid("CIDM frame count"));
        }
        bounded(self.cameras.len(), limits.max_frames, "CIDM frames")?;
        bounded(self.planes.len(), limits.max_motion_caches, "CIDM planes")?;
        bounded(self.residuals.len(), limits.max_gates, "CIDM residuals")?;
        let mut work = add(
            add(self.cameras.len(), self.planes.len())?,
            self.residuals.len(),
        )?;
        bounded(work, limits.max_work, "CIDM validation work")?;
        bounded(
            self.allocation_bytes()?,
            limits.max_output_bytes,
            "CIDM residency",
        )?;
        for camera in &self.cameras {
            if !signed_parameter(camera.x_q8)
                || !signed_parameter(camera.y_q8)
                || !positive_parameter(camera.zoom_q8)
            {
                return Err(Error::Invalid("CIDM camera coefficient"));
            }
        }
        let mut previous_depth = None;
        let mut texture_pixels = 0;
        for plane in &self.planes {
            if !signed_parameter(plane.origin_x)
                || !signed_parameter(plane.origin_y)
                || !positive_parameter(plane.depth_q8)
            {
                return Err(Error::Invalid("CIDM plane coefficient"));
            }
            if previous_depth.is_some_and(|depth| depth <= plane.depth_q8) {
                return Err(Error::Invalid("CIDM depth order"));
            }
            previous_depth = Some(plane.depth_q8);
            let count = dimensions(plane.width, plane.height, 1, 1, limits)?;
            if plane.texture.len() != count {
                return Err(Error::Invalid("CIDM texture length"));
            }
            texture_pixels = add(texture_pixels, count)?;
            bounded(texture_pixels, limits.max_pixels, "CIDM texture pixels")?;
            work = add(work, count)?;
            bounded(work, limits.max_work, "CIDM validation work")?;
        }
        let mut previous = None;
        for residual in &self.residuals {
            let address = (residual.tick, residual.pixel);
            if residual.tick as usize >= self.cameras.len()
                || residual.pixel as usize >= pixels
                || previous.is_some_and(|before| before >= address)
            {
                return Err(Error::Invalid("CIDM residual address order"));
            }
            previous = Some(address);
        }
        Ok(())
    }

    /// Predict a visible pixel before residuals. Call `validate` once before a
    /// bounded sampling operation; this method does not traverse scene metadata.
    /// It remains fallible on malformed coefficients, textures or coordinates.
    ///
    /// For each axis:
    /// `world_q8 = floor(screen * 65536 / zoom_q8) + floor(camera_q8 * 256 / depth_q8)`.
    /// The sampled texture coordinate is
    /// `floor(world_q8 / 256) - origin`. Every signed division floors towards
    /// negative infinity. Far surfaces therefore move less under translation.
    pub fn sample_prediction(
        &self,
        tick: u32,
        x: u32,
        y: u32,
    ) -> Result<(Rgb, Option<usize>), Error> {
        if x >= self.width || y >= self.height {
            return Err(Error::Invalid("CIDM sample coordinate"));
        }
        let camera = self
            .cameras
            .get(tick as usize)
            .ok_or(Error::Invalid("CIDM sample timestamp"))?;
        if !positive_parameter(camera.zoom_q8)
            || !signed_parameter(camera.x_q8)
            || !signed_parameter(camera.y_q8)
        {
            return Err(Error::Invalid("CIDM camera coefficient"));
        }
        for (index, plane) in self.planes.iter().enumerate().rev() {
            if !positive_parameter(plane.depth_q8)
                || !signed_parameter(plane.origin_x)
                || !signed_parameter(plane.origin_y)
            {
                return Err(Error::Invalid("CIDM plane coefficient"));
            }
            let local_x = coordinate(x, camera.x_q8, camera.zoom_q8, plane.depth_q8)?
                - i64::from(plane.origin_x);
            let local_y = coordinate(y, camera.y_q8, camera.zoom_q8, plane.depth_q8)?
                - i64::from(plane.origin_y);
            if local_x < 0
                || local_y < 0
                || local_x >= i64::from(plane.width)
                || local_y >= i64::from(plane.height)
            {
                continue;
            }
            let texture_index = add(
                mul(local_y as usize, plane.width as usize)?,
                local_x as usize,
            )?;
            let colour = plane
                .texture
                .get(texture_index)
                .copied()
                .ok_or(Error::Invalid("CIDM texture length"))?;
            return Ok((colour, Some(index)));
        }
        Ok((self.background, None))
    }
}

fn coordinate(screen: u32, camera: i32, zoom: u32, depth: u32) -> Result<i64, Error> {
    let projected = i64::from(screen)
        .checked_mul(65_536)
        .ok_or(Error::Limit("CIDM projection overflow"))?
        .div_euclid(i64::from(zoom));
    let translated = i64::from(camera)
        .checked_mul(256)
        .ok_or(Error::Limit("CIDM projection overflow"))?
        .div_euclid(i64::from(depth));
    Ok(projected
        .checked_add(translated)
        .ok_or(Error::Limit("CIDM projection overflow"))?
        .div_euclid(256))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scene() -> CidmScene {
        CidmScene {
            width: 8,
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
                    x_q8: 512,
                    y_q8: 0,
                    zoom_q8: 256,
                },
            ],
            planes: vec![
                Plane {
                    origin_x: 0,
                    origin_y: 0,
                    depth_q8: 512,
                    width: 8,
                    height: 1,
                    texture: (1..=8).map(|n| [n; 3]).collect(),
                },
                Plane {
                    origin_x: 3,
                    origin_y: 0,
                    depth_q8: 256,
                    width: 2,
                    height: 1,
                    texture: vec![[90; 3], [91; 3]],
                },
            ],
            residuals: Vec::new(),
        }
    }

    #[test]
    fn depth_controls_parallax_and_near_plane_occludes() {
        let scene = scene();
        scene.validate(&Limits::default()).unwrap();
        assert_eq!(
            scene.sample_prediction(0, 3, 0).unwrap(),
            ([90; 3], Some(1))
        );
        assert_eq!(
            scene.sample_prediction(1, 1, 0).unwrap(),
            ([90; 3], Some(1))
        );
        assert_eq!(scene.sample_prediction(1, 3, 0).unwrap(), ([5; 3], Some(0)));
        assert_eq!(scene.sample_prediction(1, 7, 0).unwrap(), ([0; 3], None));
    }

    #[test]
    fn negative_subpixel_camera_uses_floor_and_zoom_is_shared() {
        let mut scene = scene();
        scene.planes.truncate(1);
        scene.cameras[0].x_q8 = -1;
        assert_eq!(scene.sample_prediction(0, 0, 0).unwrap(), ([0; 3], None));
        assert_eq!(scene.sample_prediction(0, 1, 0).unwrap(), ([1; 3], Some(0)));
        scene.cameras[0].x_q8 = 0;
        scene.cameras[0].zoom_q8 = 512;
        assert_eq!(scene.sample_prediction(0, 3, 0).unwrap(), ([2; 3], Some(0)));
    }

    #[test]
    fn residual_addresses_must_be_unique_ordered_and_in_bounds() {
        let mut scene = scene();
        scene.residuals = vec![Residual {
            tick: 1,
            pixel: 2,
            value: [1; 3],
        }];
        scene.validate(&Limits::default()).unwrap();
        scene.residuals.push(scene.residuals[0].clone());
        assert!(scene.validate(&Limits::default()).is_err());
        scene.residuals.truncate(1);
        scene.residuals[0].tick = 2;
        assert!(scene.validate(&Limits::default()).is_err());
        scene.residuals[0].tick = 0;
        scene.residuals[0].pixel = 8;
        assert!(scene.validate(&Limits::default()).is_err());
    }

    #[test]
    fn rejects_invalid_geometry_without_panicking() {
        let limits = Limits::default();
        let mut bad = scene();
        bad.planes[1].depth_q8 = 512;
        assert!(bad.validate(&limits).is_err());
        bad = scene();
        bad.cameras[0].zoom_q8 = 0;
        assert!(bad.validate(&limits).is_err());
        assert!(bad.sample_prediction(0, 0, 0).is_err());
        bad = scene();
        bad.planes[1].depth_q8 = 0;
        assert!(bad.sample_prediction(0, 0, 0).is_err());
        bad = scene();
        bad.planes[1].texture.clear();
        assert!(bad.validate(&limits).is_err());
        assert!(bad.sample_prediction(0, 3, 0).is_err());
        assert!(scene().sample_prediction(2, 0, 0).is_err());
        assert!(scene().sample_prediction(0, 8, 0).is_err());
    }

    #[test]
    fn enforces_cumulative_texture_work_and_resident_capacity_limits() {
        let mut scene = scene();
        let limits = Limits {
            max_pixels: 9,
            ..Limits::default()
        };
        assert!(matches!(
            scene.validate(&limits),
            Err(Error::Limit("CIDM texture pixels"))
        ));
        let limits = Limits {
            max_work: 3,
            ..Limits::default()
        };
        assert!(matches!(
            scene.validate(&limits),
            Err(Error::Limit("CIDM validation work"))
        ));
        let exact = scene.allocation_bytes().unwrap();
        let limits = Limits {
            max_output_bytes: exact,
            ..Limits::default()
        };
        scene.validate(&limits).unwrap();
        scene.residuals.reserve_exact(8);
        assert!(matches!(
            scene.validate(&limits),
            Err(Error::Limit("CIDM residency"))
        ));
        scene.cameras[0].x_q8 = i32::MIN;
        assert!(scene.validate(&Limits::default()).is_err());
    }
}
