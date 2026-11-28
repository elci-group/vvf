// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Version-eight temporal curve and break-rule container
//! ([reference-v8](../../../specs/reference-v8.md), "Version 8 wire layout").
//!
//! A version-eight file wraps one complete, unchanged version 1–7 base file
//! and adds two mandatory length-bounded sections, `CURV` (root and zonal
//! curves) then `BRKS` (populations and break rules), under one outer CRC-32:
//!
//! ```text
//! VVF0 header (version 8) | u32 base_length | base | "CURV" | u32 | payload
//! | "BRKS" | u32 | payload | u32 CRC-32
//! ```
//!
//! Section payloads use canonical unsigned LEB128 (`u`) and zigzag (`s`)
//! varints, so every valid layer has exactly one encoding and re-encoding a
//! parsed layer reproduces both payloads byte for byte. Parsing is total and
//! fail-closed: framing, the embedded-base version and metadata are checked
//! before any temporal record is reserved, record counts are bounded by the
//! fixed caps, `max_dictionary_entries` and the remaining section bytes over
//! minimum record sizes, and the scene is published only after
//! [`TemporalScene::validate`] succeeds.
use crate::scene::ContainerStats;
use crate::{add, Reader};
use vvf_core::Error;

mod read;
#[cfg(test)]
mod tests;
mod write;

pub use read::{inspect_temporal_scene, parse_temporal_scene};
pub use write::encode_temporal_scene;

#[cfg(doc)]
use vvf_core::temporal::TemporalScene;

/// Outer wire version.
const VERSION: u16 = 8;
const CURV: &[u8; 4] = b"CURV";
const BRKS: &[u8; 4] = b"BRKS";
/// Reserved and untransmitted in version 8.
const MONO: &[u8; 4] = b"MONO";
/// Fixed wrapper bytes: header, base length, two section headers, CRC.
const FRAMING_BYTES: usize = crate::HEADER_BYTES + 4 + 8 + 8 + 4;

/// Minimum encoded sizes used to bound counts before any reservation.
const MIN_KNOT_BYTES: usize = 4;
const MIN_POPULATION_BYTES: usize = 6;
const MIN_ZONE_BYTES: usize = 10;
const MIN_RULE_BYTES: usize = 11;

/// Operation bytes of a break rule.
const OP_REPLACE: u8 = 0;
const OP_TRAJECTORY: u8 = 1;
const OP_DELTA: u8 = 2;
const OP_MEMBER: u8 = 3;
/// Population mode bytes.
const MODE_TRAJECTORY: u8 = 0;
const MODE_DELTA: u8 = 1;

/// Inspection summary of a validated version-eight file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TemporalStats {
    /// Statistics of the embedded base; `base.wire_version` is the embedded
    /// base's own version (1–7).
    pub base: ContainerStats,
    /// `CURV` payload bytes (excluding its tag and length word).
    pub curv_bytes: usize,
    /// `BRKS` payload bytes (excluding its tag and length word).
    pub brks_bytes: usize,
    /// Knots in the root additive curve; zero when the root is absent.
    pub root_knots: usize,
    pub zones: usize,
    pub populations: usize,
    pub rules: usize,
}

/// Byte destination shared by the exact-size measuring pass and the writer.
trait Sink {
    fn put(&mut self, bytes: &[u8]);
}

impl Sink for Vec<u8> {
    fn put(&mut self, bytes: &[u8]) {
        self.extend_from_slice(bytes);
    }
}

/// Counts bytes without storing them. Saturates; callers bound the result
/// against the file and output limits, so saturation fails closed.
#[derive(Default)]
struct Measure(usize);

impl Sink for Measure {
    fn put(&mut self, bytes: &[u8]) {
        self.0 = self.0.saturating_add(bytes.len());
    }
}

/// Canonical unsigned LEB128 (the version-nine rule).
fn put_uvar(out: &mut impl Sink, mut value: u64) {
    let mut buffer = [0u8; 10];
    let mut length = 0;
    while value >= 0x80 {
        buffer[length] = (value as u8) | 0x80;
        value >>= 7;
        length += 1;
    }
    buffer[length] = value as u8;
    out.put(&buffer[..=length]);
}

fn zigzag(value: i64) -> u64 {
    ((value as u64) << 1) ^ ((value >> 63) as u64)
}

fn put_svar(out: &mut impl Sink, value: i64) {
    put_uvar(out, zigzag(value));
}

/// Read one canonical unsigned LEB128 value: at most ten bytes, no bits
/// beyond u64, and no final zero group after a continuation.
fn uvar(reader: &mut Reader<'_>) -> Result<u64, Error> {
    let mut value = 0u64;
    for index in 0..10 {
        let byte = reader.u8()?;
        if index == 9 && byte > 1 {
            return Err(Error::Invalid("temporal varint overflow"));
        }
        value |= u64::from(byte & 0x7f) << (index * 7);
        if byte & 0x80 == 0 {
            if index > 0 && byte == 0 {
                return Err(Error::Invalid("noncanonical temporal varint"));
            }
            return Ok(value);
        }
    }
    Err(Error::Invalid("temporal varint overflow"))
}

/// A `u` field, which must fit u32.
fn field(reader: &mut Reader<'_>) -> Result<u32, Error> {
    u32::try_from(uvar(reader)?).map_err(|_| Error::Invalid("temporal field exceeds u32"))
}

/// An `s` component, which must fit the i16 curve storage. Role ranges are
/// checked by validation.
fn component(reader: &mut Reader<'_>) -> Result<i16, Error> {
    let raw = uvar(reader)?;
    let value = ((raw >> 1) as i64) ^ (-((raw & 1) as i64));
    i16::try_from(value).map_err(|_| Error::Invalid("temporal curve component"))
}

/// A flag byte, which must be 0 or 1.
fn flag(reader: &mut Reader<'_>) -> Result<bool, Error> {
    match reader.u8()? {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(Error::Invalid("temporal flag")),
    }
}

/// Total wrapper bytes beyond the embedded base for the given payloads.
fn wrapper_bytes(curv: usize, brks: usize) -> Result<usize, Error> {
    add(FRAMING_BYTES, add(curv, brks)?)
}
