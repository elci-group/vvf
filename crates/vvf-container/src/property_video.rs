// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-nine scalar properties mapped to an opaque RGB8 frame partition.
use crate::{add, crc32, mul, Error, Limits};
use std::mem::size_of;
use vvf_core::properties::{
    BreakOperation, BreakRule, DefinitionValue, Interval, PropertyDefinition, Scope,
};
use vvf_core::property_video::{PropertyPatch, PropertyVideo};

const HEADER_BYTES: usize = 32;
const PROP: &[u8; 4] = b"PROP";
const PMAP: &[u8; 4] = b"PMAP";

fn reserve<T>(n: usize) -> Result<Vec<T>, Error> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|_| Error::Limit("property video allocation"))?;
    Ok(v)
}

fn put_uvar(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push((n as u8) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn uvar_len(mut n: u64) -> usize {
    let mut len = 1;
    while n >= 0x80 {
        len += 1;
        n >>= 7;
    }
    len
}

fn svar_len(n: i64) -> usize {
    uvar_len(zigzag(n))
}

fn record_len(
    id: u64,
    scope: u64,
    key: u64,
    interval: Interval,
    precedence: i32,
) -> Result<usize, Error> {
    let mut n = uvar_len(id);
    n = add(n, uvar_len(scope))?;
    n = add(n, uvar_len(key))?;
    n = add(n, uvar_len(interval.start))?;
    n = add(n, uvar_len(interval.end))?;
    add(n, svar_len(i64::from(precedence)))
}

fn zigzag(n: i64) -> u64 {
    ((n as u64) << 1) ^ ((n >> 63) as u64)
}
fn put_svar(out: &mut Vec<u8>, n: i64) {
    put_uvar(out, zigzag(n));
}
fn put_record(
    out: &mut Vec<u8>,
    id: u64,
    scope: u64,
    key: u64,
    interval: Interval,
    precedence: i32,
) {
    put_uvar(out, id);
    put_uvar(out, scope);
    put_uvar(out, key);
    put_uvar(out, interval.start);
    put_uvar(out, interval.end);
    put_svar(out, i64::from(precedence));
}

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}
impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = add(self.pos, n)?;
        let b = self
            .bytes
            .get(self.pos..end)
            .ok_or(Error::Invalid("truncated property video"))?;
        self.pos = end;
        Ok(b)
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
    fn uvar(&mut self) -> Result<u64, Error> {
        let mut value = 0u64;
        for i in 0..10 {
            let b = self.u8()?;
            if i == 9 && b > 1 {
                return Err(Error::Invalid("unsigned varint overflow"));
            }
            value |= u64::from(b & 0x7f) << (i * 7);
            if b & 0x80 == 0 {
                if i > 0 && b == 0 {
                    return Err(Error::Invalid("noncanonical unsigned varint"));
                }
                return Ok(value);
            }
        }
        Err(Error::Invalid("unsigned varint overflow"))
    }
    fn svar(&mut self) -> Result<i64, Error> {
        let n = self.uvar()?;
        Ok(((n >> 1) as i64) ^ (-((n & 1) as i64)))
    }
    fn count(&mut self, max: usize, label: &'static str) -> Result<usize, Error> {
        let n = usize::try_from(self.uvar()?).map_err(|_| Error::Limit(label))?;
        if n > max {
            return Err(Error::Limit(label));
        }
        Ok(n)
    }
    fn interval(&mut self) -> Result<Interval, Error> {
        Ok(Interval {
            start: self.uvar()?,
            end: self.uvar()?,
        })
    }
    fn record(&mut self) -> Result<(u64, u64, u64, Interval, i32), Error> {
        let id = self.uvar()?;
        let scope = self.uvar()?;
        let key = self.uvar()?;
        let interval = self.interval()?;
        let p = self.svar()?;
        let precedence = i32::try_from(p).map_err(|_| Error::Invalid("property precedence"))?;
        Ok((id, scope, key, interval, precedence))
    }
    fn done(&self) -> bool {
        self.pos == self.bytes.len()
    }
}

fn push_section(out: &mut Vec<u8>, tag: &[u8; 4], data: &[u8]) -> Result<(), Error> {
    let len = u32::try_from(data.len()).map_err(|_| Error::Limit("property section length"))?;
    out.extend_from_slice(tag);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(data);
    Ok(())
}

/// Encode a bounded v9 property video, including the IEEE CRC32 trailer.
pub fn encode_property_video(video: &PropertyVideo, limits: &Limits) -> Result<Vec<u8>, Error> {
    video.pixel_count(limits)?;
    if video.scopes.len() > limits.max_dictionary_entries.min(65_536)
        || video.patches.len() > limits.max_dictionary_entries.min(65_536)
        || video.definitions.len() > limits.max_gates.min(1_000_000)
        || video.breaks.len() > limits.max_gates.min(1_000_000)
    {
        return Err(Error::Limit("property video records"));
    }
    let serialization_budget = limits.max_work - limits.max_work / 2;
    let mut work = add(
        video.scopes.len(),
        add(
            video.definitions.len(),
            add(video.breaks.len(), video.patches.len())?,
        )?,
    )?;
    if work > serialization_budget {
        return Err(Error::Limit("property video work"));
    }
    let mut knot_count = 0;
    for d in &video.definitions {
        if let DefinitionValue::Curve(k) = &d.value {
            knot_count = add(knot_count, k.len())?;
            work = add(work, k.len())?;
            if knot_count > limits.max_knots.min(1_000_000) || work > serialization_budget {
                return Err(Error::Limit("property video work/knots"));
            }
        }
    }
    let alloc = video.allocation_bytes()?;
    if alloc > limits.max_output_bytes {
        return Err(Error::Limit("property video allocation"));
    }
    // Count exact wire lengths before reserving any serialization buffer.
    let mut prop_cap = uvar_len(video.scopes.len() as u64);
    for s in &video.scopes {
        prop_cap = add(prop_cap, uvar_len(s.id) + 1)?;
        if let Some(parent) = s.parent {
            prop_cap = add(prop_cap, uvar_len(parent))?;
        }
        prop_cap = add(
            prop_cap,
            add(uvar_len(s.lifetime.start), uvar_len(s.lifetime.end))?,
        )?;
    }
    prop_cap = add(prop_cap, uvar_len(video.definitions.len() as u64))?;
    for d in &video.definitions {
        prop_cap = add(
            prop_cap,
            add(
                record_len(d.id, d.scope, d.key, d.validity, d.precedence)?,
                1,
            )?,
        )?;
        match &d.value {
            DefinitionValue::Constant(v) | DefinitionValue::Differential(v) => {
                prop_cap = add(prop_cap, svar_len(*v))?
            }
            DefinitionValue::Curve(k) => {
                prop_cap = add(prop_cap, uvar_len(k.len() as u64))?;
                for (t, v) in k {
                    prop_cap = add(prop_cap, add(uvar_len(*t), svar_len(*v))?)?;
                }
            }
            DefinitionValue::Inherit | DefinitionValue::Invalidate => {}
        }
    }
    prop_cap = add(prop_cap, uvar_len(video.breaks.len() as u64))?;
    for b in &video.breaks {
        prop_cap = add(
            prop_cap,
            add(
                record_len(b.id, b.scope, b.key, b.validity, b.precedence)?,
                1,
            )?,
        )?;
        let value = match b.operation {
            BreakOperation::Replace(v) | BreakOperation::Add(v) => v,
        };
        prop_cap = add(prop_cap, svar_len(value))?;
    }
    let mut pmap_cap = uvar_len(video.patches.len() as u64);
    for p in &video.patches {
        for n in [p.x, p.y, p.width, p.height] {
            pmap_cap = add(pmap_cap, uvar_len(u64::from(n)))?;
        }
        pmap_cap = add(pmap_cap, uvar_len(p.scope))?;
        for k in p.keys {
            pmap_cap = add(pmap_cap, uvar_len(k))?;
        }
    }
    let upper_size = add(
        HEADER_BYTES,
        add(8, add(prop_cap, add(8, add(pmap_cap, 4)?)?)?)?,
    )?;
    if prop_cap > u32::MAX as usize
        || pmap_cap > u32::MAX as usize
        || upper_size > limits.max_file_bytes
        || upper_size > limits.max_output_bytes
        || add(alloc, add(prop_cap, add(pmap_cap, upper_size)?)?)? > limits.max_output_bytes
    {
        return Err(Error::Limit("encoded property video bytes"));
    }
    let runtime_work = limits.max_work / 2;
    let serialization_work = add(mul(work, 2)?, mul(upper_size, 4)?)?;
    if serialization_work > limits.max_work.saturating_sub(runtime_work) {
        return Err(Error::Limit("property video work"));
    }
    video.runtime(&Limits {
        max_work: runtime_work,
        ..*limits
    })?;
    let mut prop = reserve::<u8>(prop_cap)?;
    put_uvar(&mut prop, video.scopes.len() as u64);
    for s in &video.scopes {
        put_uvar(&mut prop, s.id);
        match s.parent {
            Some(id) => {
                prop.push(1);
                put_uvar(&mut prop, id)
            }
            None => prop.push(0),
        }
        put_uvar(&mut prop, s.lifetime.start);
        put_uvar(&mut prop, s.lifetime.end);
    }
    put_uvar(&mut prop, video.definitions.len() as u64);
    for d in &video.definitions {
        put_record(&mut prop, d.id, d.scope, d.key, d.validity, d.precedence);
        match &d.value {
            DefinitionValue::Constant(v) => {
                prop.push(0);
                put_svar(&mut prop, *v)
            }
            DefinitionValue::Curve(knots) => {
                prop.push(1);
                put_uvar(&mut prop, knots.len() as u64);
                for (t, v) in knots {
                    put_uvar(&mut prop, *t);
                    put_svar(&mut prop, *v)
                }
            }
            DefinitionValue::Inherit => prop.push(2),
            DefinitionValue::Differential(v) => {
                prop.push(3);
                put_svar(&mut prop, *v)
            }
            DefinitionValue::Invalidate => prop.push(4),
        }
    }
    put_uvar(&mut prop, video.breaks.len() as u64);
    for b in &video.breaks {
        put_record(&mut prop, b.id, b.scope, b.key, b.validity, b.precedence);
        match b.operation {
            BreakOperation::Replace(v) => {
                prop.push(0);
                put_svar(&mut prop, v)
            }
            BreakOperation::Add(v) => {
                prop.push(1);
                put_svar(&mut prop, v)
            }
        }
    }
    let mut pmap = reserve::<u8>(pmap_cap)?;
    put_uvar(&mut pmap, video.patches.len() as u64);
    for p in &video.patches {
        for n in [p.x, p.y, p.width, p.height] {
            put_uvar(&mut pmap, u64::from(n));
        }
        put_uvar(&mut pmap, p.scope);
        for k in p.keys {
            put_uvar(&mut pmap, k);
        }
    }
    let size = add(HEADER_BYTES, add(8, prop.len())?)?;
    let size = add(size, add(8, pmap.len())?)?;
    let size = add(size, 4)?;
    if size > upper_size {
        return Err(Error::Limit("property video size accounting"));
    }
    let mut out = reserve::<u8>(size)?;
    out.extend_from_slice(b"VVF0");
    out.extend_from_slice(&9u16.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    for n in [
        video.width,
        video.height,
        video.timebase_num,
        video.timebase_den,
        video.frame_count,
        u32::try_from(video.pixel_count(limits)?).map_err(|_| Error::Limit("pixel count"))?,
    ] {
        out.extend_from_slice(&n.to_le_bytes());
    }
    push_section(&mut out, PROP, &prop)?;
    push_section(&mut out, PMAP, &pmap)?;
    let checksum = crc32(&out);
    out.extend_from_slice(&checksum.to_le_bytes());
    Ok(out)
}

/// Parse and validate a v9 property video. CRC is checked before section data.
pub fn parse_property_video(bytes: &[u8], limits: &Limits) -> Result<PropertyVideo, Error> {
    if bytes.len() > limits.max_file_bytes {
        return Err(Error::Limit("file bytes"));
    }
    let input_work = mul(bytes.len(), 2)?;
    if input_work > limits.max_work {
        return Err(Error::Limit("property video work"));
    }
    if bytes.len() < HEADER_BYTES + 4 {
        return Err(Error::Invalid("truncated property video header"));
    }
    let payload_len = bytes.len() - 4;
    let trailer = &bytes[payload_len..];
    let expected = u32::from_le_bytes([trailer[0], trailer[1], trailer[2], trailer[3]]);
    if crc32(&bytes[..payload_len]) != expected {
        return Err(Error::Invalid("checksum"));
    }
    let mut r = Reader {
        bytes: &bytes[..payload_len],
        pos: 0,
    };
    if r.take(4)? != b"VVF0" {
        return Err(Error::Invalid("magic"));
    }
    if r.u16()? != 9 {
        return Err(Error::Unsupported("container version"));
    }
    if r.u16()? != 0 {
        return Err(Error::Unsupported("mandatory feature flags"));
    }
    let width = r.u32()?;
    let height = r.u32()?;
    let timebase_num = r.u32()?;
    let timebase_den = r.u32()?;
    let frame_count = r.u32()?;
    let pixel_count = r.u32()? as usize;
    if width == 0 || height == 0 || timebase_num == 0 || timebase_den == 0 || frame_count == 0 {
        return Err(Error::Invalid("property video header"));
    }
    if width as usize > limits.max_width
        || height as usize > limits.max_height
        || frame_count as usize > limits.max_frames
        || pixel_count > limits.max_pixels
    {
        return Err(Error::Limit("stream dimensions"));
    }
    if mul(width as usize, height as usize)? != pixel_count {
        return Err(Error::Invalid("pixel count"));
    }
    if r.take(4)? != PROP {
        return Err(Error::Invalid("property section tag"));
    }
    let prop_len = r.u32()? as usize;
    if prop_len > r.bytes.len() - r.pos {
        return Err(Error::Invalid("property section length"));
    }
    let prop_bytes = r.take(prop_len)?;
    if r.take(4)? != PMAP {
        return Err(Error::Invalid("patch section tag"));
    }
    let pmap_len = r.u32()? as usize;
    if pmap_len > r.bytes.len() - r.pos {
        return Err(Error::Invalid("patch section length"));
    }
    let pmap_bytes = r.take(pmap_len)?;
    if !r.done() {
        return Err(Error::Invalid("trailing property video bytes"));
    }
    let mut budget = limits.max_output_bytes.saturating_sub(bytes.len());
    let mut parse_work = input_work;
    let mut pr = Reader {
        bytes: prop_bytes,
        pos: 0,
    };
    let scopes_n = pr.count(limits.max_dictionary_entries.min(65_536), "property scopes")?;
    parse_work = add(parse_work, mul(scopes_n, 4)?)?;
    if parse_work > limits.max_work {
        return Err(Error::Limit("property video work"));
    }
    if scopes_n > pr.bytes.len().saturating_sub(pr.pos) / 4 {
        return Err(Error::Invalid("scope table exceeds PROP"));
    }
    budget = charge_vec::<Scope>(budget, scopes_n)?;
    let mut scopes = reserve(scopes_n)?;
    for _ in 0..scopes_n {
        let id = pr.uvar()?;
        let parent = match pr.u8()? {
            0 => None,
            1 => Some(pr.uvar()?),
            _ => return Err(Error::Invalid("scope parent flag")),
        };
        let lifetime = pr.interval()?;
        scopes.push(Scope {
            id,
            parent,
            lifetime,
        });
    }
    let definitions_n = pr.count(limits.max_gates.min(1_000_000), "property definitions")?;
    parse_work = add(parse_work, mul(definitions_n, 7)?)?;
    if parse_work > limits.max_work {
        return Err(Error::Limit("property video work"));
    }
    if definitions_n > pr.bytes.len().saturating_sub(pr.pos) / 7 {
        return Err(Error::Invalid("definition table exceeds PROP"));
    }
    budget = charge_vec::<PropertyDefinition>(budget, definitions_n)?;
    let mut definitions = reserve(definitions_n)?;
    let mut knots_total = 0usize;
    for _ in 0..definitions_n {
        let (id, scope, key, validity, precedence) = pr.record()?;
        let value = match pr.u8()? {
            0 => DefinitionValue::Constant(pr.svar()?),
            1 => {
                let n = pr.count(limits.max_knots.min(1_000_000), "property knots")?;
                knots_total = add(knots_total, n)?;
                parse_work = add(parse_work, mul(n, 2)?)?;
                if parse_work > limits.max_work {
                    return Err(Error::Limit("property video work"));
                }
                if knots_total > limits.max_knots.min(1_000_000) {
                    return Err(Error::Limit("property knots"));
                }
                if n > pr.bytes.len().saturating_sub(pr.pos) / 2 {
                    return Err(Error::Invalid("curve table exceeds PROP"));
                }
                budget = charge_vec::<(u64, i64)>(budget, n)?;
                let mut k = reserve(n)?;
                for _ in 0..n {
                    k.push((pr.uvar()?, pr.svar()?));
                }
                DefinitionValue::Curve(k)
            }
            2 => DefinitionValue::Inherit,
            3 => DefinitionValue::Differential(pr.svar()?),
            4 => DefinitionValue::Invalidate,
            _ => return Err(Error::Unsupported("property definition kind")),
        };
        definitions.push(PropertyDefinition {
            id,
            scope,
            key,
            validity,
            precedence,
            value,
        });
    }
    let breaks_n = pr.count(limits.max_gates.min(1_000_000), "property breaks")?;
    parse_work = add(parse_work, mul(breaks_n, 8)?)?;
    if parse_work > limits.max_work {
        return Err(Error::Limit("property video work"));
    }
    if breaks_n > pr.bytes.len().saturating_sub(pr.pos) / 8 {
        return Err(Error::Invalid("break table exceeds PROP"));
    }
    budget = charge_vec::<BreakRule>(budget, breaks_n)?;
    let mut breaks = reserve(breaks_n)?;
    for _ in 0..breaks_n {
        let (id, scope, key, validity, precedence) = pr.record()?;
        let operation = match pr.u8()? {
            0 => BreakOperation::Replace(pr.svar()?),
            1 => BreakOperation::Add(pr.svar()?),
            _ => return Err(Error::Unsupported("property break operation")),
        };
        breaks.push(BreakRule {
            id,
            scope,
            key,
            validity,
            precedence,
            operation,
        });
    }
    if !pr.done() {
        return Err(Error::Invalid("trailing PROP bytes"));
    }
    let mut mr = Reader {
        bytes: pmap_bytes,
        pos: 0,
    };
    let patches_n = mr.count(
        limits.max_dictionary_entries.min(65_536),
        "property patches",
    )?;
    parse_work = add(parse_work, mul(patches_n, 8)?)?;
    if parse_work > limits.max_work {
        return Err(Error::Limit("property video work"));
    }
    if patches_n > mr.bytes.len().saturating_sub(mr.pos) / 8 {
        return Err(Error::Invalid("patch table exceeds PMAP"));
    }
    let _remaining_after_patches = charge_vec::<PropertyPatch>(budget, patches_n)?;
    let mut patches = reserve(patches_n)?;
    for _ in 0..patches_n {
        let x = u32::try_from(mr.uvar()?).map_err(|_| Error::Invalid("patch coordinate"))?;
        let y = u32::try_from(mr.uvar()?).map_err(|_| Error::Invalid("patch coordinate"))?;
        let width = u32::try_from(mr.uvar()?).map_err(|_| Error::Invalid("patch coordinate"))?;
        let height = u32::try_from(mr.uvar()?).map_err(|_| Error::Invalid("patch coordinate"))?;
        let scope = mr.uvar()?;
        let keys = [mr.uvar()?, mr.uvar()?, mr.uvar()?];
        patches.push(PropertyPatch {
            x,
            y,
            width,
            height,
            scope,
            keys,
        });
    }
    if !mr.done() {
        return Err(Error::Invalid("trailing PMAP bytes"));
    }
    let video = PropertyVideo {
        width,
        height,
        timebase_num,
        timebase_den,
        frame_count,
        scopes,
        definitions,
        breaks,
        patches,
    };
    // runtime accounts for its own bounded copy, coverage scratch and validation work.
    let remaining_work = limits.max_work.saturating_sub(parse_work);
    video.runtime(&Limits {
        max_output_bytes: limits.max_output_bytes.saturating_sub(bytes.len()),
        max_work: remaining_work,
        ..*limits
    })?;
    Ok(video)
}

fn charge_vec<T>(remaining: usize, n: usize) -> Result<usize, Error> {
    let bytes = mul(n, size_of::<T>())?;
    remaining
        .checked_sub(bytes)
        .ok_or(Error::Limit("parsed property allocation bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> PropertyVideo {
        PropertyVideo {
            width: 2,
            height: 1,
            timebase_num: 24,
            timebase_den: 1,
            frame_count: 4,
            scopes: vec![
                Scope {
                    id: 1,
                    parent: None,
                    lifetime: Interval { start: 0, end: 4 },
                },
                Scope {
                    id: 2,
                    parent: Some(1),
                    lifetime: Interval { start: 0, end: 4 },
                },
            ],
            definitions: vec![
                PropertyDefinition {
                    id: 1,
                    scope: 1,
                    key: 10,
                    validity: Interval { start: 0, end: 4 },
                    precedence: -2,
                    value: DefinitionValue::Constant(i64::MIN),
                },
                PropertyDefinition {
                    id: 2,
                    scope: 1,
                    key: 11,
                    validity: Interval { start: 0, end: 4 },
                    precedence: 0,
                    value: DefinitionValue::Curve(vec![(0, -8), (3, 9)]),
                },
                PropertyDefinition {
                    id: 3,
                    scope: 2,
                    key: 12,
                    validity: Interval { start: 1, end: 3 },
                    precedence: i32::MAX,
                    value: DefinitionValue::Inherit,
                },
                PropertyDefinition {
                    id: 4,
                    scope: 2,
                    key: 13,
                    validity: Interval { start: 1, end: 3 },
                    precedence: 1,
                    value: DefinitionValue::Differential(-7),
                },
                PropertyDefinition {
                    id: 5,
                    scope: 2,
                    key: 14,
                    validity: Interval { start: 1, end: 3 },
                    precedence: 0,
                    value: DefinitionValue::Invalidate,
                },
            ],
            breaks: vec![
                BreakRule {
                    id: 7,
                    scope: 2,
                    key: 10,
                    validity: Interval { start: 1, end: 2 },
                    precedence: -1,
                    operation: BreakOperation::Replace(i64::MAX),
                },
                BreakRule {
                    id: 8,
                    scope: 2,
                    key: 11,
                    validity: Interval { start: 2, end: 3 },
                    precedence: 2,
                    operation: BreakOperation::Add(-1),
                },
            ],
            patches: vec![
                PropertyPatch {
                    x: 0,
                    y: 0,
                    width: 1,
                    height: 1,
                    scope: 1,
                    keys: [10, 11, 12],
                },
                PropertyPatch {
                    x: 1,
                    y: 0,
                    width: 1,
                    height: 1,
                    scope: 2,
                    keys: [12, 13, 14],
                },
            ],
        }
    }

    #[test]
    fn roundtrip_every_value_kind_and_break_operation() {
        let limits = Limits::default();
        let encoded = encode_property_video(&fixture(), &limits).unwrap();
        assert_eq!(parse_property_video(&encoded, &limits).unwrap(), fixture());
    }

    #[test]
    fn rejects_corruption_truncation_bad_tags_and_budgets() {
        let limits = Limits::default();
        let encoded = encode_property_video(&fixture(), &limits).unwrap();
        assert!(parse_property_video(&encoded[..encoded.len() - 1], &limits).is_err());
        let mut old_version = encoded.clone();
        old_version[4..6].copy_from_slice(&8u16.to_le_bytes());
        let sum = crc32(&old_version[..old_version.len() - 4]);
        let n = old_version.len();
        old_version[n - 4..].copy_from_slice(&sum.to_le_bytes());
        assert!(matches!(
            parse_property_video(&old_version, &limits),
            Err(Error::Unsupported("container version"))
        ));
        let mut corrupt = encoded.clone();
        corrupt[40] ^= 1;
        assert!(matches!(
            parse_property_video(&corrupt, &limits),
            Err(Error::Invalid("checksum"))
        ));
        let mut bad_tag = encoded.clone();
        bad_tag[32] = b'X';
        let checksum = crc32(&bad_tag[..bad_tag.len() - 4]);
        let n = bad_tag.len();
        bad_tag[n - 4..].copy_from_slice(&checksum.to_le_bytes());
        assert!(parse_property_video(&bad_tag, &limits).is_err());
        let tiny = Limits {
            max_output_bytes: 64,
            ..limits
        };
        assert!(encode_property_video(&fixture(), &tiny).is_err());
        assert!(parse_property_video(&encoded, &tiny).is_err());
    }

    #[test]
    fn rejects_overlong_varint_and_partition_overlap() {
        let mut r = Reader {
            bytes: &[0x80, 0],
            pos: 0,
        };
        assert!(matches!(
            r.uvar(),
            Err(Error::Invalid("noncanonical unsigned varint"))
        ));
        let mut overflow = Reader {
            bytes: &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 2],
            pos: 0,
        };
        assert!(matches!(
            overflow.uvar(),
            Err(Error::Invalid("unsigned varint overflow"))
        ));
        let mut bad = fixture();
        bad.patches[1].x = 0;
        assert!(encode_property_video(&bad, &Limits::default()).is_err());
    }

    #[test]
    fn rejects_large_counts_before_reserving_and_charges_spare_capacity() {
        let mut malicious = Vec::new();
        malicious.extend_from_slice(b"VVF0");
        malicious.extend_from_slice(&9u16.to_le_bytes());
        malicious.extend_from_slice(&0u16.to_le_bytes());
        for n in [1u32, 1, 1, 1, 1, 1] {
            malicious.extend_from_slice(&n.to_le_bytes());
        }
        malicious.extend_from_slice(PROP);
        malicious.extend_from_slice(&3u32.to_le_bytes());
        malicious.extend_from_slice(&[0x80, 0x80, 0x04]); // 65,536 scopes, no records
        malicious.extend_from_slice(PMAP);
        malicious.extend_from_slice(&1u32.to_le_bytes());
        malicious.push(0); // empty patch list
        let sum = crc32(&malicious);
        malicious.extend_from_slice(&sum.to_le_bytes());
        assert!(matches!(
            parse_property_video(&malicious, &Limits::default()),
            Err(Error::Invalid("scope table exceeds PROP"))
        ));

        let mut spare = fixture();
        spare.scopes.reserve(2048);
        let compact = fixture();
        let resident = compact.allocation_bytes().unwrap();
        let tight = Limits {
            max_output_bytes: resident * 2 + 4096,
            ..Limits::default()
        };
        assert!(encode_property_video(&compact, &tight).is_ok());
        assert!(matches!(
            encode_property_video(&spare, &tight),
            Err(Error::Limit(_))
        ));
    }
}
