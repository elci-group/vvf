// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Integer quantisers for delivery corrections.
//!
//! The bitstream stores the code. Both endpoints expand that code with the
//! same function, so the reconstruction does not depend on who computed it.

use super::{QuantMode, CODE_LIMIT};

#[derive(Clone, Copy, Debug)]
pub struct QuantSpec {
    pub mode: QuantMode,
    pub shift: u8,
    pub high_shift: u8,
    pub zone_bits: u8,
    pub group: usize,
    pub noise_feedback: bool,
}

impl QuantSpec {
    pub fn group(&self) -> usize {
        self.group.max(1)
    }
}

pub fn code_of(residual: i64, spec: QuantSpec, high: bool) -> i64 {
    let shift = if high { spec.high_shift } else { spec.shift };
    let code = match spec.mode {
        QuantMode::Uniform => residual >> shift.min(62),
        QuantMode::NonUniform => nonuniform_code(residual, shift),
        QuantMode::Deadzone => {
            let zone = zone(spec.zone_bits);
            if residual.abs() <= zone {
                0
            } else {
                residual >> shift.min(62)
            }
        }
    };
    code.clamp(-CODE_LIMIT, CODE_LIMIT)
}

pub fn expand(code: i64, spec: QuantSpec, high: bool) -> Result<i64, ()> {
    let shift = if high {
        spec.high_shift
    } else {
        spec.shift.min(30)
    };
    let code = code.clamp(-CODE_LIMIT, CODE_LIMIT);
    let value = match spec.mode {
        QuantMode::Uniform | QuantMode::Deadzone => code.checked_shl(u32::from(shift)).ok_or(())?,
        QuantMode::NonUniform => nonuniform_expand(code, shift)?,
    };
    Ok(value)
}

fn zone(bits: u8) -> i64 {
    if bits == 0 {
        0
    } else {
        (1i64 << bits.min(30)) - 1
    }
}

fn nonuniform_code(residual: i64, shift: u8) -> i64 {
    let sign = if residual < 0 { -1i64 } else { 1 };
    let mag = residual.unsigned_abs();
    let unit = 1u64 << shift.min(30);
    if mag < unit {
        return 0;
    }
    let steps = mag >> shift.min(30);
    let code = if steps <= 48 {
        steps
    } else {
        48 + (steps - 48) / 4
    };
    sign * i64::try_from(code).unwrap_or(CODE_LIMIT)
}

fn nonuniform_expand(code: i64, shift: u8) -> Result<i64, ()> {
    let sign = if code < 0 { -1i64 } else { 1 };
    let c = code.unsigned_abs();
    let steps = if c <= 48 { c } else { 48 + (c - 48) * 4 };
    let mag = steps.checked_shl(u32::from(shift.min(30))).ok_or(())?;
    i64::try_from(mag).map(|v| sign * v).map_err(|_| ())
}

pub fn anchor_sample(sample: i32, raw: bool, shift: u8) -> i64 {
    let value = i64::from(sample);
    if raw || shift == 0 {
        value
    } else {
        (value >> shift.min(62)) << shift.min(30)
    }
}

pub fn lerp(start: i64, end: i64, index: usize, len: usize) -> i64 {
    if len <= 1 {
        start
    } else {
        start
            + (end - start) * i64::try_from(index).unwrap_or(0)
                / i64::try_from(len - 1).unwrap_or(1)
    }
}
