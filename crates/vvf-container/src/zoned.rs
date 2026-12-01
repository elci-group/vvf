// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version 15: zone trees (VVF-TD-002 Phase 03, Dynamic Zonalism).
//!
//! A zone tree is a background colour plus validated
//! [`ZoneDescriptor`]s (rectangle, lifetime, complexity class, priority,
//! parent, dependencies and composition rule). Each zone carries its own
//! representation: a solid fill, or a nested complete VVF file of version
//! 1–7 or 13 covering exactly the zone's rectangle and lifetime. Zones are
//! composited in a deterministic dependency order. See
//! `specs/reference-v15.md`.
use crate::crc32;
pub use vvf_core::zone_tree::{composite, composition_order, Zone, ZonePayload, ZoneTree};
use vvf_core::{
    CompositionRule, Error, Limits, Rect, Rgb, TemporalRange, ZoneClass, ZoneDescriptor, ZoneId,
    ZoneLimits, NO_ZONE,
};

/// The version 15 wire number (14 is SS-R rectangular regions).
pub const ZONED_VERSION: u16 = 15;
const HEADER_BYTES: usize = 32;
/// Bytes of one descriptor before its dependencies and payload.
const DESCRIPTOR_FIXED: usize = 2 + 2 + 16 + 8 + 1 + 1 + 4 + 1;

/// Nested payload versions a zone may carry: the scene versions
/// `parse_scene` reads (1–7) and the entropy-coded version 13. Wrapping
/// versions (8–12) and zone trees (15) are refused, so a zone tree never recurses.
pub fn nestable_version(bytes: &[u8]) -> bool {
    match bytes.get(4..6) {
        Some(version) => {
            let version = u16::from_le_bytes([version[0], version[1]]);
            (1..=7).contains(&version) || version == crate::coded::CODED_VERSION
        }
        None => false,
    }
}

fn class_code(class: ZoneClass) -> u8 {
    class.rank()
}

fn class_from(code: u8) -> Result<ZoneClass, Error> {
    Ok(match code {
        0 => ZoneClass::Z0,
        1 => ZoneClass::Z1,
        2 => ZoneClass::Z2,
        3 => ZoneClass::Z3,
        4 => ZoneClass::Z4,
        5 => ZoneClass::Z5,
        _ => return Err(Error::Invalid("zone class")),
    })
}

fn composition_code(rule: CompositionRule) -> u8 {
    match rule {
        CompositionRule::Overwrite => 0,
        CompositionRule::Additive => 1,
        CompositionRule::Max => 2,
    }
}

fn composition_from(code: u8) -> Result<CompositionRule, Error> {
    Ok(match code {
        0 => CompositionRule::Overwrite,
        1 => CompositionRule::Additive,
        2 => CompositionRule::Max,
        _ => return Err(Error::Invalid("zone composition")),
    })
}

/// Encoded size of one zone, for planners comparing candidates exactly.
pub fn zone_bytes(dependencies: usize, payload: &ZonePayload) -> usize {
    DESCRIPTOR_FIXED
        + 2 * dependencies
        + 1
        + match payload {
            ZonePayload::Fill(_) => 3,
            ZonePayload::Nested { bytes, .. } => 4 + bytes.len(),
        }
}

/// Fixed bytes of a version 15 file: header, background and checksum.
pub const TREE_FIXED_BYTES: usize = HEADER_BYTES + 4 + 4;

/// Validates a tree: the structural rules of
/// [`vvf_core::zone_tree::validate_tree`], and every nested payload's
/// version is one a zone may carry.
pub fn validate_tree(tree: &ZoneTree, limits: &Limits) -> Result<(), Error> {
    for zone in &tree.zones {
        if let ZonePayload::Nested { bytes, .. } = &zone.payload {
            if !nestable_version(bytes) {
                return Err(Error::Unsupported("zone payload version"));
            }
        }
    }
    vvf_core::zone_tree::validate_tree(tree, limits)
}

/// Writes a version 15 file. The tree must validate.
pub fn encode_zone_tree(tree: &ZoneTree, limits: &Limits) -> Result<Vec<u8>, Error> {
    validate_tree(tree, limits)?;
    let count = u32::try_from(tree.zones.len()).map_err(|_| Error::Limit("zones"))?;
    let mut out = Vec::new();
    out.extend_from_slice(b"VVF0");
    out.extend_from_slice(&ZONED_VERSION.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for value in [
        tree.width,
        tree.height,
        tree.timebase_num,
        tree.timebase_den,
        tree.frame_count,
        count,
    ] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&tree.background);
    out.push(0);
    for zone in &tree.zones {
        let d = &zone.descriptor;
        out.extend_from_slice(&d.id().0.to_le_bytes());
        out.extend_from_slice(&d.parent().map_or(NO_ZONE, |p| p.0).to_le_bytes());
        let rect = d.rect();
        for value in [rect.x(), rect.y(), rect.width(), rect.height()] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&d.lifetime().start().to_le_bytes());
        out.extend_from_slice(&d.lifetime().end().to_le_bytes());
        out.push(class_code(d.class()));
        out.push(composition_code(d.composition()));
        out.extend_from_slice(&d.priority().to_le_bytes());
        let deps =
            u8::try_from(d.dependencies().len()).map_err(|_| Error::Limit("zone dependencies"))?;
        out.push(deps);
        for dep in d.dependencies() {
            out.extend_from_slice(&dep.0.to_le_bytes());
        }
        match &zone.payload {
            ZonePayload::Fill(colour) => {
                out.push(0);
                out.extend_from_slice(colour);
            }
            ZonePayload::Nested { bytes, .. } => {
                out.push(1);
                let length =
                    u32::try_from(bytes.len()).map_err(|_| Error::Limit("zone payload"))?;
                out.extend_from_slice(&length.to_le_bytes());
                out.extend_from_slice(bytes);
            }
        }
    }
    let crc = crc32(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    if out.len() > limits.max_file_bytes {
        return Err(Error::Limit("zone tree file"));
    }
    Ok(out)
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self
            .at
            .checked_add(n)
            .ok_or(Error::Invalid("zone tree truncated"))?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(Error::Invalid("zone tree truncated"))?;
        self.at = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn rgb(&mut self) -> Result<Rgb, Error> {
        let b = self.take(3)?;
        Ok([b[0], b[1], b[2]])
    }
}

/// Parses and validates a version 15 file. Nested payloads are parsed
/// under what the earlier zones leave of `limits.max_output_bytes`.
pub fn parse_zone_tree(bytes: &[u8], limits: &Limits) -> Result<ZoneTree, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("zone tree file"));
    }
    if bytes.len() < TREE_FIXED_BYTES {
        return Err(Error::Invalid("zone tree truncated"));
    }
    if &bytes[..4] != b"VVF0" || bytes[4..6] != ZONED_VERSION.to_le_bytes() {
        return Err(Error::Invalid("zone tree magic or version"));
    }
    let body = bytes.len() - 4;
    let stored = u32::from_le_bytes([
        bytes[body],
        bytes[body + 1],
        bytes[body + 2],
        bytes[body + 3],
    ]);
    if crc32(&bytes[..body]) != stored {
        return Err(Error::Invalid("zone tree checksum"));
    }
    let mut r = Reader {
        bytes: &bytes[..body],
        at: 6,
    };
    if r.u16()? != 0 {
        return Err(Error::Invalid("zone tree flags"));
    }
    let (width, height, timebase_num, timebase_den, frame_count, count) = (
        r.u32()?,
        r.u32()?,
        r.u32()?,
        r.u32()?,
        r.u32()?,
        r.u32()? as usize,
    );
    if count > ZoneLimits::default().max_zones {
        return Err(Error::Limit("zones"));
    }
    let background = r.rgb()?;
    if r.u8()? != 0 {
        return Err(Error::Invalid("zone tree reserved byte"));
    }
    // Header limits are checked before any payload is parsed.
    let header = ZoneTree {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        background,
        zones: Vec::new(),
    };
    validate_tree(&header, limits)?;
    let mut zones = Vec::new();
    zones
        .try_reserve_exact(count)
        .map_err(|_| Error::Limit("zone tree allocation"))?;
    let mut used = 0usize;
    for _ in 0..count {
        let id = ZoneId(r.u16()?);
        let parent = match r.u16()? {
            NO_ZONE => None,
            other => Some(ZoneId(other)),
        };
        let rect = Rect::new(r.u32()?, r.u32()?, r.u32()?, r.u32()?)?;
        let lifetime = TemporalRange::new(r.u32()?, r.u32()?)?;
        let class = class_from(r.u8()?)?;
        let composition = composition_from(r.u8()?)?;
        let priority = r.u32()? as i32;
        let deps = r.u8()? as usize;
        if deps > ZoneLimits::default().max_dependencies {
            return Err(Error::Limit("zone dependencies"));
        }
        let mut dependencies = Vec::with_capacity(deps);
        for _ in 0..deps {
            dependencies.push(ZoneId(r.u16()?));
        }
        let descriptor = ZoneDescriptor::new(
            id,
            rect,
            lifetime,
            class,
            priority,
            parent,
            dependencies,
            composition,
        )?;
        let payload = match r.u8()? {
            0 => ZonePayload::Fill(r.rgb()?),
            1 => {
                let length = r.u32()? as usize;
                let nested = r.take(length)?;
                if !nestable_version(nested) {
                    return Err(Error::Unsupported("zone payload version"));
                }
                let remaining = Limits {
                    max_output_bytes: limits.max_output_bytes.saturating_sub(used),
                    ..*limits
                };
                let scene = crate::parse_scene(nested, &remaining)?;
                used = used
                    .checked_add(vvf_core::hdls::programme_bytes(&scene.field)?)
                    .ok_or(Error::Limit("zone tree allocation"))?;
                if used > limits.max_output_bytes {
                    return Err(Error::Limit("zone tree allocation"));
                }
                ZonePayload::Nested {
                    bytes: nested.to_vec(),
                    scene: Box::new(scene),
                }
            }
            _ => return Err(Error::Invalid("zone payload kind")),
        };
        zones.push(Zone {
            descriptor,
            payload,
        });
    }
    if r.at != body {
        return Err(Error::Invalid("zone tree trailing bytes"));
    }
    let tree = ZoneTree { zones, ..header };
    validate_tree(&tree, limits)?;
    Ok(tree)
}
