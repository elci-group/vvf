// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-eight decoding. Order: file bytes and work, CRC, header,
//! embedded-base version and metadata, section framing, bounded temporal
//! records, the embedded base under the remaining budgets, then complete
//! [`TemporalScene::validate`] before publication.
use super::{
    component, field, flag, TemporalStats, BRKS, CURV, FRAMING_BYTES, MIN_KNOT_BYTES,
    MIN_POPULATION_BYTES, MIN_RULE_BYTES, MIN_ZONE_BYTES, MODE_DELTA, MODE_TRAJECTORY, MONO,
    OP_DELTA, OP_MEMBER, OP_REPLACE, OP_TRAJECTORY, VERSION,
};
use crate::scene::{parse_with_stats, ContainerStats};
use crate::{add, crc32, mul, reserve, Reader, HEADER_BYTES, MAGIC};
use std::mem::size_of;
use vvf_core::temporal::{
    BreakOperation, BreakPopulation, BreakRule, OffsetCurve, PopulationMode, Region, TemporalLayer,
    TemporalScene, ZonalCurve, MAX_BREAK_POPULATIONS, MAX_BREAK_RULES, MAX_ZONAL_CURVES,
};
use vvf_core::{Error, Limits};

/// Parse untrusted version-eight bytes into a fully validated temporal scene.
pub fn parse_temporal_scene(bytes: &[u8], limits: &Limits) -> Result<TemporalScene, Error> {
    parse(bytes, limits, false).map(|(scene, _)| scene)
}

/// Parse and validate untrusted version-eight bytes, returning a summary.
///
/// Acceptance matches [`parse_temporal_scene`] except near `max_work`: the
/// embedded base is parsed and inspected separately, each within half of
/// the base work envelope.
pub fn inspect_temporal_scene(bytes: &[u8], limits: &Limits) -> Result<TemporalStats, Error> {
    parse(bytes, limits, true).map(|(_, stats)| stats)
}

fn parse(
    bytes: &[u8],
    limits: &Limits,
    inspect: bool,
) -> Result<(TemporalScene, TemporalStats), Error> {
    if bytes.len() > limits.max_file_bytes || bytes.len() > limits.max_work {
        return Err(Error::Limit("temporal input bytes/work"));
    }
    // Wrapper framing, two minimal payloads and a minimal embedded base.
    if bytes.len() < FRAMING_BYTES + 4 + HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated temporal scene"));
    }
    let payload_end = bytes.len() - 4;
    let mut trailer = Reader {
        bytes: &bytes[payload_end..],
        position: 0,
    };
    if crc32(&bytes[..payload_end]) != trailer.u32()? {
        return Err(Error::Invalid("checksum"));
    }
    let mut outer = Reader {
        bytes: &bytes[..payload_end],
        position: 0,
    };
    if outer.take(4)? != MAGIC {
        return Err(Error::Invalid("magic"));
    }
    if outer.u16()? != VERSION {
        return Err(Error::Unsupported("container version"));
    }
    if outer.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let metadata = read_metadata(&mut outer, limits)?;
    let base_len = outer.u32()? as usize;
    let base_bytes = outer.take(base_len)?;
    check_base(base_bytes, &metadata)?;
    let curv = section(&mut outer, CURV)?;
    let brks = section(&mut outer, BRKS)?;
    if outer.remaining() != 0 {
        return Err(Error::Invalid("trailing temporal bytes"));
    }

    let mut decoder = Decoder {
        limits,
        knots: 0,
        bytes: 0,
    };
    let (root, zones) = decoder.curv(curv)?;
    let (populations, rules) = decoder.brks(brks)?;
    let temporal = TemporalLayer {
        root,
        zones,
        populations,
        rules,
    };
    // Split the budgets exactly as `TemporalScene::validate` does: the
    // temporal layer is charged first and the base receives the remainder.
    temporal.check_counts(limits)?;
    let resources = temporal.resources()?;
    if resources.knots > limits.max_knots {
        return Err(Error::Limit("temporal knots"));
    }
    if resources.allocation_bytes > limits.max_output_bytes {
        return Err(Error::Limit("temporal allocation"));
    }
    let scan_work = add(bytes.len(), resources.validation_work)?;
    if scan_work >= limits.max_work {
        return Err(Error::Limit("temporal work"));
    }
    let remaining_work = limits.max_work - scan_work;
    let base_work = remaining_work / 2;
    let base_limits = Limits {
        max_knots: limits.max_knots - resources.knots,
        max_output_bytes: limits.max_output_bytes - resources.allocation_bytes,
        max_work: base_work,
        ..*limits
    };
    let (base, base_stats) = parse_with_stats(base_bytes, &base_limits)?;
    let base_stats = if inspect {
        base_stats
    } else {
        ContainerStats::default()
    };
    let field = &base.field;
    if [
        field.width,
        field.height,
        field.timebase_num,
        field.timebase_den,
        field.frame_count,
        u32::try_from(field.pixels.len()).map_err(|_| Error::Limit("pixel count"))?,
    ] != metadata
    {
        return Err(Error::Invalid("embedded base metadata mismatch"));
    }
    let scene = TemporalScene { base, temporal };
    scene.validate(&Limits {
        max_work: remaining_work - base_work,
        ..*limits
    })?;
    let layer = &scene.temporal;
    let stats = TemporalStats {
        base: base_stats,
        curv_bytes: curv.len(),
        brks_bytes: brks.len(),
        root_knots: layer.root.as_ref().map_or(0, |root| root.knots.len()),
        zones: layer.zones.len(),
        populations: layer.populations.len(),
        rules: layer.rules.len(),
    };
    Ok((scene, stats))
}

/// Read and bound the six field metadata words of the outer header.
fn read_metadata(reader: &mut Reader<'_>, limits: &Limits) -> Result<[u32; 6], Error> {
    let metadata = [
        reader.u32()?,
        reader.u32()?,
        reader.u32()?,
        reader.u32()?,
        reader.u32()?,
        reader.u32()?,
    ];
    let [width, height, timebase_num, timebase_den, frame_count, pixel_count] = metadata;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
        return Err(Error::Invalid("scene dimensions/timebase"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count as usize > limits.max_pixels
    {
        return Err(Error::Limit("scene dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count as usize {
        return Err(Error::Invalid("pixel count"));
    }
    Ok(metadata)
}

/// Dispatch check of the embedded base: versions 1–7 are accepted, an
/// embedded version 8 is recursive and invalid, anything else unsupported.
/// The metadata words must equal the outer header exactly.
fn check_base(base: &[u8], metadata: &[u32; 6]) -> Result<(), Error> {
    let version = base
        .get(4..6)
        .map(|bytes| u16::from_le_bytes([bytes[0], bytes[1]]))
        .ok_or(Error::Invalid("truncated embedded base"))?;
    match version {
        1..=7 => (),
        VERSION => return Err(Error::Invalid("recursive temporal base")),
        _ => return Err(Error::Unsupported("embedded base version")),
    }
    if base.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated embedded base"));
    }
    let mut reader = Reader {
        bytes: &base[8..HEADER_BYTES],
        position: 0,
    };
    for expected in metadata {
        if reader.u32()? != *expected {
            return Err(Error::Invalid("embedded base metadata mismatch"));
        }
    }
    Ok(())
}

/// One mandatory section: the expected tag, a payload length that fits the
/// bytes before the CRC trailer, then the payload itself.
fn section<'a>(reader: &mut Reader<'a>, expected: &[u8; 4]) -> Result<&'a [u8], Error> {
    let tag = reader.take(4)?;
    if tag != expected {
        return Err(if tag == MONO {
            Error::Unsupported("reserved MONO section")
        } else {
            Error::Invalid("temporal section tag")
        });
    }
    let length = reader.u32()? as usize;
    if length > reader.remaining() {
        return Err(Error::Invalid("temporal section length"));
    }
    reader.take(length)
}

/// Running knot and allocation charge across both sections, so every
/// reservation is bounded before it is made.
struct Decoder<'l> {
    limits: &'l Limits,
    knots: usize,
    bytes: usize,
}

impl Decoder<'_> {
    fn charge<T>(&mut self, items: usize) -> Result<(), Error> {
        self.bytes = add(self.bytes, mul(items, size_of::<T>())?)?;
        if self.bytes > self.limits.max_output_bytes {
            return Err(Error::Limit("temporal allocation"));
        }
        Ok(())
    }

    /// Read a record count, bound it by the fixed cap, the dictionary limit
    /// and the remaining bytes over the minimum record size, then reserve.
    fn records<T>(
        &mut self,
        reader: &mut Reader<'_>,
        cap: usize,
        minimum: usize,
        name: &'static str,
    ) -> Result<(usize, Vec<T>), Error> {
        let count = field(reader)? as usize;
        if count > cap.min(self.limits.max_dictionary_entries) {
            return Err(Error::Limit(name));
        }
        if count > reader.remaining() / minimum {
            return Err(Error::Invalid(name));
        }
        self.charge::<T>(count)?;
        Ok((count, reserve(count)?))
    }

    fn curve(&mut self, reader: &mut Reader<'_>) -> Result<OffsetCurve, Error> {
        let count = field(reader)? as usize;
        if count == 0 {
            return Err(Error::Invalid("temporal curve knot count"));
        }
        if count > self.limits.max_knots.saturating_sub(self.knots) {
            return Err(Error::Limit("temporal knots"));
        }
        if count > reader.remaining() / MIN_KNOT_BYTES {
            return Err(Error::Invalid("temporal knot table exceeds section"));
        }
        self.knots += count;
        self.charge::<(u32, [i16; 3])>(count)?;
        let mut knots = reserve(count)?;
        for _ in 0..count {
            let tick = field(reader)?;
            let value = [component(reader)?, component(reader)?, component(reader)?];
            knots.push((tick, value));
        }
        Ok(OffsetCurve { knots })
    }

    fn curv(&mut self, payload: &[u8]) -> Result<(Option<OffsetCurve>, Vec<ZonalCurve>), Error> {
        let mut reader = Reader {
            bytes: payload,
            position: 0,
        };
        let root = if flag(&mut reader)? {
            Some(self.curve(&mut reader)?)
        } else {
            None
        };
        let (zone_count, mut zones) = self.records::<ZonalCurve>(
            &mut reader,
            MAX_ZONAL_CURVES,
            MIN_ZONE_BYTES,
            "zonal curve count",
        )?;
        for _ in 0..zone_count {
            let region = read_region(&mut reader)?;
            let parent = if flag(&mut reader)? {
                Some(
                    u16::try_from(field(&mut reader)?)
                        .map_err(|_| Error::Invalid("zonal parent topology"))?,
                )
            } else {
                None
            };
            let curve = self.curve(&mut reader)?;
            zones.push(ZonalCurve {
                region,
                parent,
                curve,
            });
        }
        if reader.remaining() != 0 {
            return Err(Error::Invalid("CURV payload length"));
        }
        Ok((root, zones))
    }

    fn brks(&mut self, payload: &[u8]) -> Result<(Vec<BreakPopulation>, Vec<BreakRule>), Error> {
        let mut reader = Reader {
            bytes: payload,
            position: 0,
        };
        let (population_count, mut populations) = self.records::<BreakPopulation>(
            &mut reader,
            MAX_BREAK_POPULATIONS,
            MIN_POPULATION_BYTES,
            "break population count",
        )?;
        for _ in 0..population_count {
            let mode = match reader.u8()? {
                MODE_TRAJECTORY => PopulationMode::Trajectory,
                MODE_DELTA => PopulationMode::Delta,
                _ => return Err(Error::Unsupported("break population mode")),
            };
            let curve = self.curve(&mut reader)?;
            populations.push(BreakPopulation { mode, curve });
        }
        let (rule_count, mut rules) = self.records::<BreakRule>(
            &mut reader,
            MAX_BREAK_RULES,
            MIN_RULE_BYTES,
            "break rule count",
        )?;
        for _ in 0..rule_count {
            rules.push(self.rule(&mut reader)?);
        }
        if reader.remaining() != 0 {
            return Err(Error::Invalid("BRKS payload length"));
        }
        Ok((populations, rules))
    }

    fn rule(&mut self, reader: &mut Reader<'_>) -> Result<BreakRule, Error> {
        let id = field(reader)?;
        let region = read_region(reader)?;
        let start = field(reader)?;
        let end = field(reader)?;
        let priority =
            u16::try_from(field(reader)?).map_err(|_| Error::Invalid("break rule priority"))?;
        let operation = match reader.u8()? {
            OP_REPLACE => BreakOperation::Replace(reader.rgb()?),
            OP_TRAJECTORY => BreakOperation::Trajectory(self.curve(reader)?),
            OP_DELTA => BreakOperation::Delta(self.curve(reader)?),
            OP_MEMBER => {
                let population = u16::try_from(field(reader)?)
                    .map_err(|_| Error::Invalid("break population reference"))?;
                let deviation = if flag(reader)? {
                    Some(self.curve(reader)?)
                } else {
                    None
                };
                BreakOperation::Member {
                    population,
                    deviation,
                }
            }
            _ => return Err(Error::Unsupported("break rule operation")),
        };
        Ok(BreakRule {
            id,
            region,
            start,
            end,
            priority,
            operation,
        })
    }
}

fn read_region(reader: &mut Reader<'_>) -> Result<Region, Error> {
    Ok(Region {
        x: field(reader)?,
        y: field(reader)?,
        width: field(reader)?,
        height: field(reader)?,
    })
}
