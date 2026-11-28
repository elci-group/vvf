// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Shared-function template decoding: bound the template table against the
//! input, then expand references against each gate's reference colour.
use crate::{add, mul, Budget, Reader};
use vvf_core::{Error, GateKind, Limits, Rgb};

/// A parsed template. Piecewise knot bytes stay borrowed until expansion.
pub(super) enum Dictionary<'a> {
    Linear([i16; 3]),
    Piecewise { knots: usize, bytes: &'a [u8] },
}

fn endpoint(reference: Rgb, delta: [i16; 3]) -> Result<Rgb, Error> {
    let mut rgb = [0; 3];
    for c in 0..3 {
        rgb[c] = u8::try_from(i32::from(reference[c]) + i32::from(delta[c]))
            .map_err(|_| Error::Invalid("dictionary coefficient range"))?;
    }
    Ok(rgb)
}
fn read_delta(reader: &mut Reader<'_>) -> Result<[i16; 3], Error> {
    let mut delta = [0; 3];
    for value in &mut delta {
        let b = reader.take(2)?;
        *value = i16::from_le_bytes([b[0], b[1]]);
        if !(-255..=255).contains(value) {
            return Err(Error::Invalid("dictionary delta"));
        }
    }
    Ok(delta)
}

/// Read and bound the template table. Returns the templates and the knot
/// total they contribute towards `max_knots`.
pub(super) fn read_dictionary<'a>(
    reader: &mut Reader<'a>,
    budget: &mut Budget<'_>,
    limits: &Limits,
    frame_count: u32,
) -> Result<(Vec<Dictionary<'a>>, usize), Error> {
    let dict_count = reader.u32()? as usize;
    if dict_count > limits.max_dictionary_entries || dict_count > 65536 {
        return Err(Error::Limit("dictionary entries"));
    }
    if mul(dict_count, 7)? > reader.remaining() {
        return Err(Error::Invalid("dictionary exceeds input"));
    }
    budget.work(dict_count)?;
    let mut dictionary = budget.allocate(dict_count)?;
    let mut knots_total = 0;
    for _ in 0..dict_count {
        dictionary.push(match reader.u8()? {
            1 => Dictionary::Linear(read_delta(reader)?),
            2 => read_piecewise(reader, budget, limits, frame_count, &mut knots_total)?,
            _ => return Err(Error::Unsupported("dictionary function")),
        });
    }
    Ok((dictionary, knots_total))
}

fn read_piecewise<'a>(
    reader: &mut Reader<'a>,
    budget: &mut Budget<'_>,
    limits: &Limits,
    frame_count: u32,
    knots_total: &mut usize,
) -> Result<Dictionary<'a>, Error> {
    let knots = reader.u32()? as usize;
    *knots_total = add(*knots_total, knots)?;
    if *knots_total > limits.max_knots {
        return Err(Error::Limit("dictionary knots"));
    }
    if knots < 2 || knots > frame_count as usize {
        return Err(Error::Invalid("dictionary knot count"));
    }
    budget.work(knots)?;
    let data = reader.take(mul(knots, 10)?)?;
    let mut check = Reader {
        bytes: data,
        position: 0,
    };
    let mut previous = 0;
    for k in 0..knots {
        let offset = check.u32()?;
        let delta = read_delta(&mut check)?;
        if (k == 0 && (offset != 0 || delta != [0; 3]))
            || (k > 0 && offset <= previous)
            || offset >= frame_count
        {
            return Err(Error::Invalid("dictionary knot topology"));
        }
        previous = offset;
    }
    Ok(Dictionary::Piecewise { knots, bytes: data })
}

/// Expand a referenced template against a gate's own reference colour.
pub(super) fn expand(
    entry: &Dictionary<'_>,
    reference: Rgb,
    len: usize,
    budget: &mut Budget<'_>,
    limits: &Limits,
    knots_total: &mut usize,
) -> Result<GateKind, Error> {
    Ok(match entry {
        Dictionary::Linear(delta) => GateKind::Linear {
            end: endpoint(reference, *delta)?,
        },
        Dictionary::Piecewise {
            knots: count,
            bytes,
        } => {
            *knots_total = add(*knots_total, *count)?;
            if *knots_total > limits.max_knots {
                return Err(Error::Limit("expanded dictionary knots"));
            }
            if *count > len {
                return Err(Error::Invalid("dictionary duration"));
            }
            budget.work(*count)?;
            let mut knots = budget.allocate(*count)?;
            let mut source = Reader { bytes, position: 0 };
            for _ in 0..*count {
                knots.push((
                    source.u32()?,
                    endpoint(reference, read_delta(&mut source)?)?,
                ));
            }
            GateKind::PiecewiseLinear { knots }
        }
    })
}
