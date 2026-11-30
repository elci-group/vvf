// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Experimental v11 opaque, frontoparallel CIDM planes with exact RGB repairs.
use crate::{add, count, crc32, mul, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::{
    cidm::{Camera, CidmScene, Plane, Residual, PARAMETER_LIMIT},
    Error, Limits, Rgb,
};

pub const VERSION: u16 = 11;
const FIXED_BYTES: usize = HEADER_BYTES + 40;

fn section<'a>(reader: &mut Reader<'a>, tag: &[u8; 4]) -> Result<&'a [u8], Error> {
    if reader.take(4)? != tag {
        return Err(Error::Invalid("CIDM section tag"));
    }
    let length = reader.u32()? as usize;
    reader.take(length)
}

fn wire_size(scene: &CidmScene) -> Result<(usize, usize), Error> {
    let mut planes = 0;
    for plane in &scene.planes {
        planes = add(planes, add(24, mul(plane.texture.len(), 3)?)?)?;
    }
    Ok((
        add(
            FIXED_BYTES,
            add(
                mul(scene.cameras.len(), 12)?,
                add(planes, mul(scene.residuals.len(), 11)?)?,
            )?,
        )?,
        planes,
    ))
}

/// Encode the entire validated candidate, including all texture and repair costs.
pub fn encode_cidm(scene: &CidmScene, limits: &Limits) -> Result<Vec<u8>, Error> {
    scene.validate(limits)?;
    let (length, plane_bytes) = wire_size(scene)?;
    if length > limits.max_file_bytes
        || add(scene.allocation_bytes()?, length)? > limits.max_output_bytes
    {
        return Err(Error::Limit("CIDM encode residency"));
    }
    // Covers validation, metadata/texture copies and the eight CRC bit steps.
    if add(mul(length, 32)?, 64)? > limits.max_work {
        return Err(Error::Limit("CIDM encode work"));
    }
    let mut out = reserve(length)?;
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for value in [
        scene.width,
        scene.height,
        scene.timebase_num,
        scene.timebase_den,
        count(scene.cameras.len())?,
        count(mul(scene.width as usize, scene.height as usize)?)?,
    ] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&scene.background);
    out.push(0);
    out.extend_from_slice(&count(scene.planes.len())?.to_le_bytes());
    out.extend_from_slice(&count(scene.residuals.len())?.to_le_bytes());
    out.extend_from_slice(b"CAMR");
    out.extend_from_slice(&count(mul(scene.cameras.len(), 12)?)?.to_le_bytes());
    for camera in &scene.cameras {
        out.extend_from_slice(&camera.x_q8.to_le_bytes());
        out.extend_from_slice(&camera.y_q8.to_le_bytes());
        out.extend_from_slice(&camera.zoom_q8.to_le_bytes());
    }
    out.extend_from_slice(b"PLAN");
    out.extend_from_slice(&count(plane_bytes)?.to_le_bytes());
    for plane in &scene.planes {
        out.extend_from_slice(&plane.origin_x.to_le_bytes());
        out.extend_from_slice(&plane.origin_y.to_le_bytes());
        for value in [
            plane.depth_q8,
            plane.width,
            plane.height,
            count(plane.texture.len())?,
        ] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        for colour in &plane.texture {
            out.extend_from_slice(colour);
        }
    }
    out.extend_from_slice(b"RSDL");
    out.extend_from_slice(&count(mul(scene.residuals.len(), 11)?)?.to_le_bytes());
    for residual in &scene.residuals {
        out.extend_from_slice(&residual.tick.to_le_bytes());
        out.extend_from_slice(&residual.pixel.to_le_bytes());
        out.extend_from_slice(&residual.value);
    }
    out.extend_from_slice(&crc32(&out).to_le_bytes());
    debug_assert_eq!(out.len(), length);
    Ok(out)
}

/// Parse strict section framing, checking every count before allocating vectors.
pub fn parse_cidm(bytes: &[u8], limits: &Limits) -> Result<CidmScene, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("input bytes"));
    }
    if bytes.len() < FIXED_BYTES {
        return Err(Error::Invalid("CIDM header"));
    }
    let parse_work = add(mul(bytes.len(), 32)?, 64)?;
    if parse_work > limits.max_work {
        return Err(Error::Limit("CIDM parse work"));
    }
    let (body, checksum) = bytes.split_at(bytes.len() - 4);
    if crc32(body).to_le_bytes() != checksum {
        return Err(Error::Invalid("checksum"));
    }
    let mut reader = Reader {
        bytes: body,
        position: 0,
    };
    if reader.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if reader.u16()? != VERSION {
        return Err(Error::Unsupported("container version"));
    }
    if reader.u16()? != 0 {
        return Err(Error::Unsupported("CIDM flags"));
    }
    let width = reader.u32()?;
    let height = reader.u32()?;
    let timebase_num = reader.u32()?;
    let timebase_den = reader.u32()?;
    let frames = reader.u32()? as usize;
    let pixels = reader.u32()? as usize;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frames == 0 {
        return Err(Error::Invalid("CIDM dimensions"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frames > limits.max_frames
        || pixels > limits.max_pixels
    {
        return Err(Error::Limit("CIDM dimensions"));
    }
    if mul(width as usize, height as usize)? != pixels {
        return Err(Error::Invalid("CIDM pixel count"));
    }
    let background = reader.rgb()?;
    if reader.u8()? != 0 {
        return Err(Error::Unsupported("CIDM reserved byte"));
    }
    let plane_count = reader.u32()? as usize;
    let residual_count = reader.u32()? as usize;
    if plane_count > limits.max_motion_caches || residual_count > limits.max_gates {
        return Err(Error::Limit("CIDM record count"));
    }
    let cameras_bytes = section(&mut reader, b"CAMR")?;
    let planes_bytes = section(&mut reader, b"PLAN")?;
    let residual_bytes = section(&mut reader, b"RSDL")?;
    if reader.remaining() != 0
        || cameras_bytes.len() != mul(frames, 12)?
        || residual_bytes.len() != mul(residual_count, 11)?
    {
        return Err(Error::Invalid("CIDM section length"));
    }
    // Borrowed preflight means a forged count cannot allocate an oversized table.
    let mut camera_reader = Reader {
        bytes: cameras_bytes,
        position: 0,
    };
    for _ in 0..frames {
        let x = camera_reader.u32()? as i32;
        let y = camera_reader.u32()? as i32;
        let zoom = camera_reader.u32()?;
        if x.unsigned_abs() > PARAMETER_LIMIT
            || y.unsigned_abs() > PARAMETER_LIMIT
            || zoom == 0
            || zoom > PARAMETER_LIMIT
        {
            return Err(Error::Invalid("CIDM camera coefficient"));
        }
    }
    let mut plane_reader = Reader {
        bytes: planes_bytes,
        position: 0,
    };
    let mut texture_count = 0;
    let mut previous_depth = None;
    for _ in 0..plane_count {
        let x = plane_reader.u32()? as i32;
        let y = plane_reader.u32()? as i32;
        let depth = plane_reader.u32()?;
        if x.unsigned_abs() > PARAMETER_LIMIT
            || y.unsigned_abs() > PARAMETER_LIMIT
            || depth == 0
            || depth > PARAMETER_LIMIT
        {
            return Err(Error::Invalid("CIDM plane coefficient"));
        }
        if previous_depth.is_some_and(|previous| previous <= depth) {
            return Err(Error::Invalid("CIDM depth order"));
        }
        previous_depth = Some(depth);
        let plane_width = plane_reader.u32()? as usize;
        let plane_height = plane_reader.u32()? as usize;
        let texels = plane_reader.u32()? as usize;
        if plane_width == 0 || plane_height == 0 || mul(plane_width, plane_height)? != texels {
            return Err(Error::Invalid("CIDM texture dimensions"));
        }
        if plane_width > limits.max_width || plane_height > limits.max_height {
            return Err(Error::Limit("CIDM texture dimensions"));
        }
        texture_count = add(texture_count, texels)?;
        if texture_count > limits.max_pixels {
            return Err(Error::Limit("CIDM texture pixels"));
        }
        plane_reader.take(mul(texels, 3)?)?;
    }
    if plane_reader.remaining() != 0 {
        return Err(Error::Invalid("CIDM plane framing"));
    }
    let mut residual_reader = Reader {
        bytes: residual_bytes,
        position: 0,
    };
    let mut previous_address = None;
    for _ in 0..residual_count {
        let tick = residual_reader.u32()?;
        let pixel = residual_reader.u32()?;
        residual_reader.take(3)?;
        let address = (tick, pixel);
        if tick as usize >= frames
            || pixel as usize >= pixels
            || previous_address.is_some_and(|previous| previous >= address)
        {
            return Err(Error::Invalid("CIDM residual address order"));
        }
        previous_address = Some(address);
    }
    let allocation = add(
        mul(frames, size_of::<Camera>())?,
        add(
            mul(plane_count, size_of::<Plane>())?,
            add(
                mul(texture_count, size_of::<Rgb>())?,
                mul(residual_count, size_of::<Residual>())?,
            )?,
        )?,
    )?;
    if allocation > limits.max_output_bytes {
        return Err(Error::Limit("CIDM parse residency"));
    }
    let mut cameras = reserve(frames)?;
    let mut camera_reader = Reader {
        bytes: cameras_bytes,
        position: 0,
    };
    for _ in 0..frames {
        cameras.push(Camera {
            x_q8: camera_reader.u32()? as i32,
            y_q8: camera_reader.u32()? as i32,
            zoom_q8: camera_reader.u32()?,
        });
    }
    let mut planes = reserve(plane_count)?;
    let mut plane_reader = Reader {
        bytes: planes_bytes,
        position: 0,
    };
    for _ in 0..plane_count {
        let origin_x = plane_reader.u32()? as i32;
        let origin_y = plane_reader.u32()? as i32;
        let depth_q8 = plane_reader.u32()?;
        let width = plane_reader.u32()?;
        let height = plane_reader.u32()?;
        let texels = plane_reader.u32()? as usize;
        let mut texture = reserve(texels)?;
        for colour in plane_reader.take(mul(texels, 3)?)?.chunks(3) {
            texture.push([colour[0], colour[1], colour[2]]);
        }
        planes.push(Plane {
            origin_x,
            origin_y,
            depth_q8,
            width,
            height,
            texture,
        });
    }
    let mut residuals = reserve(residual_count)?;
    let mut residual_reader = Reader {
        bytes: residual_bytes,
        position: 0,
    };
    for _ in 0..residual_count {
        residuals.push(Residual {
            tick: residual_reader.u32()?,
            pixel: residual_reader.u32()?,
            value: residual_reader.rgb()?,
        });
    }
    let scene = CidmScene {
        width,
        height,
        timebase_num,
        timebase_den,
        background,
        cameras,
        planes,
        residuals,
    };
    let mut validation_limits = *limits;
    validation_limits.max_work -= parse_work;
    scene.validate(&validation_limits)?;
    Ok(scene)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> CidmScene {
        CidmScene {
            width: 2,
            height: 1,
            timebase_num: 1,
            timebase_den: 24,
            background: [0; 3],
            cameras: vec![Camera {
                x_q8: -256,
                y_q8: 0,
                zoom_q8: 256,
            }],
            planes: vec![Plane {
                origin_x: 0,
                origin_y: 0,
                depth_q8: 256,
                width: 2,
                height: 1,
                texture: vec![[1, 2, 3], [4, 5, 6]],
            }],
            residuals: vec![Residual {
                tick: 0,
                pixel: 0,
                value: [8; 3],
            }],
        }
    }
    fn repair_crc(bytes: &mut [u8]) {
        let n = bytes.len() - 4;
        let crc = crc32(&bytes[..n]);
        bytes[n..].copy_from_slice(&crc.to_le_bytes());
    }
    #[test]
    fn roundtrip_deterministic_and_all_truncations_rejected() {
        let scene = fixture();
        let limits = Limits::default();
        let bytes = encode_cidm(&scene, &limits).unwrap();
        assert_eq!(parse_cidm(&bytes, &limits).unwrap(), scene);
        assert_eq!(encode_cidm(&scene, &limits).unwrap(), bytes);
        for end in 0..bytes.len() {
            assert!(parse_cidm(&bytes[..end], &limits).is_err());
        }
        let mut bad = bytes.clone();
        bad[32] ^= 1;
        assert!(parse_cidm(&bad, &limits).is_err());
        let mut bad = bytes.clone();
        bad[36..40].copy_from_slice(&u32::MAX.to_le_bytes());
        repair_crc(&mut bad);
        assert!(parse_cidm(&bad, &limits).is_err());
        let mut bad = bytes.clone();
        bad[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
        repair_crc(&mut bad);
        assert!(parse_cidm(&bad, &limits).is_err());
        let mut bad = bytes[..bytes.len() - 4].to_vec();
        bad.push(0);
        bad.extend_from_slice(&[0; 4]);
        repair_crc(&mut bad);
        assert!(parse_cidm(&bad, &limits).is_err());
    }
    #[test]
    fn parser_and_encoder_enforce_budgets() {
        let scene = fixture();
        let bytes = encode_cidm(&scene, &Limits::default()).unwrap();
        for limits in [
            Limits {
                max_output_bytes: 1,
                ..Limits::default()
            },
            Limits {
                max_work: 1,
                ..Limits::default()
            },
            Limits {
                max_file_bytes: bytes.len() - 1,
                ..Limits::default()
            },
            Limits {
                max_motion_caches: 0,
                ..Limits::default()
            },
        ] {
            assert!(parse_cidm(&bytes, &limits).is_err());
            assert!(encode_cidm(&scene, &limits).is_err());
        }
    }

    #[test]
    fn valid_crc_semantic_mutations_are_rejected() {
        let limits = Limits::default();
        let bytes = encode_cidm(&fixture(), &limits).unwrap();
        let camera = bytes.windows(4).position(|b| b == b"CAMR").unwrap() + 8;
        let plane = bytes.windows(4).position(|b| b == b"PLAN").unwrap() + 8;
        let residual = bytes.windows(4).position(|b| b == b"RSDL").unwrap() + 8;
        for (offset, value) in [
            (camera, i32::MIN as u32),
            (camera + 8, 0),
            (camera + 8, PARAMETER_LIMIT + 1),
            (plane, i32::MIN as u32),
            (plane + 8, 0),
            (plane + 12, u32::MAX),
            (plane + 20, 0),
            (residual, 1),
            (residual + 4, 2),
            (48, 0),
            (36, 0),
        ] {
            let mut bad = bytes.clone();
            bad[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
            repair_crc(&mut bad);
            assert!(
                parse_cidm(&bad, &limits).is_err(),
                "accepted mutation at {offset}"
            );
        }
        for offset in [6, 35] {
            let mut bad = bytes.clone();
            bad[offset] = 1;
            repair_crc(&mut bad);
            assert!(parse_cidm(&bad, &limits).is_err());
        }
        let mut scene = fixture();
        scene.residuals.push(Residual {
            tick: 0,
            pixel: 1,
            value: [9; 3],
        });
        let mut bad = encode_cidm(&scene, &limits).unwrap();
        bad[residual + 15..residual + 19].copy_from_slice(&0u32.to_le_bytes());
        repair_crc(&mut bad);
        assert!(parse_cidm(&bad, &limits).is_err());
        scene.planes.insert(
            0,
            Plane {
                depth_q8: 512,
                ..scene.planes[0].clone()
            },
        );
        let mut bad = encode_cidm(&scene, &limits).unwrap();
        // The first plane has two texels, making its record 30 bytes.
        bad[plane + 38..plane + 42].copy_from_slice(&512u32.to_le_bytes());
        repair_crc(&mut bad);
        assert!(parse_cidm(&bad, &limits).is_err());
    }
}
