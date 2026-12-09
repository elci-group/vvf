// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded Rice with a 31-zero escape. Never emits a stream larger than packing.
use super::{Result, MAX_FRAMES};
const ESCAPE: u64 = 31;
/// LSB-first bit writer with a word accumulator.
struct Bits {
    data: Vec<u8>,
    acc: u64,
    bits: u8,
}
impl Bits {
    fn new(capacity: usize) -> Self {
        Self {
            data: Vec::with_capacity(capacity),
            acc: 0,
            bits: 0,
        }
    }
    /// Writes the low `width` (<= 35) bits of `value`.
    fn put(&mut self, value: u64, width: u8) {
        if width == 0 {
            return;
        }
        self.acc |= (value & ((1u64 << width) - 1)) << self.bits;
        self.bits += width;
        while self.bits >= 8 {
            self.data.push(self.acc as u8);
            self.acc >>= 8;
            self.bits -= 8;
        }
    }
    fn finish(mut self) -> Vec<u8> {
        if self.bits > 0 {
            self.data.push(self.acc as u8);
        }
        self.data
    }
}
pub const MAX_PARTITION_ORDER: u8 = 6;
const MIN_PARTITION: usize = 16;
fn value_bits(v: u64, k: u8, width: u8) -> usize {
    let q = v >> k;
    if q < ESCAPE {
        q as usize + 1 + usize::from(k)
    } else {
        32 + usize::from(width)
    }
}
// Mean-guided parameters near the estimate, plus zero; bounded by width-1.
fn parameters(values: &[u64], width: u8) -> Vec<u8> {
    let mean = values.iter().sum::<u64>() / values.len().max(1) as u64;
    let estimate = (63 - mean.max(1).leading_zeros()) as u8;
    let mut parameters = vec![0];
    for k in estimate.saturating_sub(2)..=estimate.saturating_add(2).min(width - 1) {
        parameters.push(k);
    }
    parameters.sort_unstable();
    parameters.dedup();
    parameters
}
fn write_values(bits: &mut Bits, values: &[u64], k: u8, width: u8) {
    for &v in values {
        let q = v >> k;
        bits.put(0, q.min(ESCAPE) as u8);
        bits.put(1, 1);
        if q < ESCAPE {
            bits.put(v, k);
        } else {
            bits.put(v, width);
        }
    }
}
/// Best single parameter and its byte length, only when strictly below `packed_bytes`.
pub(super) fn cost(values: &[u64], width: u8, packed_bytes: usize) -> Option<(u8, usize)> {
    if width == 0 || width > 35 || values.is_empty() {
        return None;
    }
    let mut best_bytes = packed_bytes;
    let mut best = None;
    for k in parameters(values, width) {
        let mut bits = 0usize;
        for &v in values {
            bits += value_bits(v, k, width);
            if bits.div_ceil(8) >= best_bytes {
                break;
            }
        }
        if bits.div_ceil(8) < best_bytes {
            best_bytes = bits.div_ceil(8);
            best = Some(k);
        }
    }
    best.map(|k| (k, best_bytes))
}
pub(super) fn write(values: &[u64], width: u8, k: u8) -> Vec<u8> {
    let mut bits = Bits::new(values.len());
    write_values(&mut bits, values, k, width);
    bits.finish()
}
#[cfg(test)]
fn encode(values: &[u64], width: u8, packed_bytes: usize) -> Option<(u8, Vec<u8>)> {
    let (k, _) = cost(values, width, packed_bytes)?;
    Some((k, write(values, width, k)))
}
/// Partitioned Rice, only when strictly smaller than `limit` bytes.
pub(super) fn encode_partitioned(values: &[u64], width: u8, limit: usize) -> Option<Vec<u8>> {
    if width == 0 || width > 35 || values.len() < 2 * MIN_PARTITION {
        return None;
    }
    let mut best_bytes = limit;
    let mut best: Option<(u8, Vec<u8>)> = None;
    for order in 1..=MAX_PARTITION_ORDER {
        let parts = 1usize << order;
        if values.len() / parts < MIN_PARTITION {
            break;
        }
        let mut bits = 8 * (1 + parts);
        let mut chosen = Vec::with_capacity(parts);
        for i in 0..parts {
            let part = &values[i * values.len() / parts..(i + 1) * values.len() / parts];
            let (k, b) = parameters(part, width)
                .into_iter()
                .map(|k| {
                    (
                        k,
                        part.iter().map(|&v| value_bits(v, k, width)).sum::<usize>(),
                    )
                })
                .min_by_key(|&(_, b)| b)?;
            chosen.push(k);
            bits += b;
        }
        if bits.div_ceil(8) < best_bytes {
            best_bytes = bits.div_ceil(8);
            best = Some((order, chosen));
        }
    }
    let (order, chosen) = best?;
    let parts = chosen.len();
    let mut bits = Bits::new(best_bytes);
    bits.put(u64::from(order), 8);
    for &k in &chosen {
        bits.put(u64::from(k), 8);
    }
    for (i, &k) in chosen.iter().enumerate() {
        let part = &values[i * values.len() / parts..(i + 1) * values.len() / parts];
        write_values(&mut bits, part, k, width);
    }
    Some(bits.finish())
}
/// Smallest single-parameter Rice length in bytes, including when it does not beat packing.
pub(super) fn measured_bytes(values: &[u64], width: u8) -> Option<usize> {
    cost(values, width, usize::MAX).map(|(_, bytes)| bytes)
}
/// Best partitioned-Rice length in bytes, including when it does not beat packing.
/// `None` when `width` is outside 1..=35 or a partition would be shorter than 16 samples.
pub(super) fn partitioned_len(values: &[u64], width: u8) -> Option<usize> {
    if width == 0 || width > 35 || values.len() < 2 * MIN_PARTITION {
        return None;
    }
    let mut best: Option<usize> = None;
    for order in 1..=MAX_PARTITION_ORDER {
        let parts = 1usize << order;
        if values.len() / parts < MIN_PARTITION {
            break;
        }
        let mut bits = 8 * (1 + parts);
        let mut valid = true;
        for i in 0..parts {
            let part = &values[i * values.len() / parts..(i + 1) * values.len() / parts];
            let Some(part_bits) = parameters(part, width)
                .into_iter()
                .map(|k| part.iter().map(|&v| value_bits(v, k, width)).sum::<usize>())
                .min()
            else {
                valid = false;
                break;
            };
            bits += part_bits;
        }
        if !valid {
            continue;
        }
        let bytes = bits.div_ceil(8);
        if best.map_or(true, |held| bytes < held) {
            best = Some(bytes);
        }
    }
    best
}
struct Input<'a> {
    data: &'a [u8],
    at: usize,
}
impl Input<'_> {
    /// Reads `width` (<= 35) bits; the spanned bytes fit one u64.
    fn get(&mut self, width: u8) -> Result<u64> {
        if width == 0 {
            return Ok(0);
        }
        let end = self.at + usize::from(width);
        let bytes = self
            .data
            .get(self.at / 8..end.div_ceil(8))
            .ok_or("truncated Rice residual")?;
        let acc = bytes
            .iter()
            .enumerate()
            .fold(0u64, |acc, (i, &b)| acc | u64::from(b) << (8 * i));
        let value = (acc >> (self.at % 8)) & ((1u64 << width) - 1);
        self.at = end;
        Ok(value)
    }
    /// Counts zero bits up to and consuming the terminating one bit.
    fn unary(&mut self) -> Result<u64> {
        let mut q = 0u64;
        loop {
            let byte = *self
                .data
                .get(self.at / 8)
                .ok_or("truncated Rice residual")?;
            let offset = self.at % 8;
            let rest = byte >> offset;
            if rest != 0 {
                let zeros = u64::from(rest.trailing_zeros());
                q += zeros;
                if q > ESCAPE {
                    return Err("Rice unary bound");
                }
                self.at += zeros as usize + 1;
                return Ok(q);
            }
            q += 8 - offset as u64;
            self.at += 8 - offset;
            if q > ESCAPE {
                return Err("Rice unary bound");
            }
        }
    }
}
fn read_values(bits: &mut Input, count: usize, width: u8, k: u8, out: &mut Vec<u64>) -> Result<()> {
    for _ in 0..count {
        let q = bits.unary()?;
        let v = if q == ESCAPE {
            let v = bits.get(width)?;
            if v >> k < ESCAPE {
                return Err("noncanonical Rice escape");
            }
            v
        } else {
            (q << k) | bits.get(k)?
        };
        if v >> width != 0 {
            return Err("Rice residual overflow");
        }
        out.push(v);
    }
    Ok(())
}
fn check_padding(bits: &Input) -> Result<()> {
    if bits.at.div_ceil(8) != bits.data.len()
        || (bits.at % 8 != 0
            && bits
                .data
                .last()
                .is_some_and(|byte| byte >> (bits.at % 8) != 0))
    {
        return Err("noncanonical Rice padding");
    }
    Ok(())
}
pub(super) fn decode(data: &[u8], count: usize, width: u8, k: u8) -> Result<Vec<u64>> {
    if count > MAX_FRAMES
        || width == 0
        || width > 35
        || k >= width
        || data.len() > (count * usize::from(width)).div_ceil(8)
    {
        return Err("invalid Rice residual geometry");
    }
    let mut bits = Input { data, at: 0 };
    let mut values = Vec::with_capacity(count);
    read_values(&mut bits, count, width, k, &mut values)?;
    check_padding(&bits)?;
    Ok(values)
}
/// Partitioned Rice: order byte p (1..=6), 2^p parameter bytes, then each
/// partition [i*count/2^p, (i+1)*count/2^p) coded with its own parameter.
pub(super) fn decode_partitioned(data: &[u8], count: usize, width: u8) -> Result<Vec<u64>> {
    if count > MAX_FRAMES
        || width == 0
        || width > 35
        || data.len() > (count * usize::from(width)).div_ceil(8)
    {
        return Err("invalid Rice residual geometry");
    }
    let order = *data.first().ok_or("truncated Rice residual")?;
    if order == 0 || order > MAX_PARTITION_ORDER || count < (1 << order) {
        return Err("invalid Rice partition order");
    }
    let parts = 1usize << order;
    let parameters = data.get(1..1 + parts).ok_or("truncated Rice residual")?;
    if parameters.iter().any(|&k| k >= width) {
        return Err("invalid Rice residual geometry");
    }
    let mut bits = Input {
        data,
        at: (1 + parts) * 8,
    };
    let mut values = Vec::with_capacity(count);
    for (i, &k) in parameters.iter().enumerate() {
        let n = (i + 1) * count / parts - i * count / parts;
        read_values(&mut bits, n, width, k, &mut values)?;
    }
    check_padding(&bits)?;
    Ok(values)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sparse_and_escaped_values_roundtrip_and_bound_unary() {
        for width in [2, 8, 32, 35] {
            let mut values = vec![0; 1024];
            values[7] = (1u64 << width) - 1;
            let (k, b) = encode(
                &values,
                width,
                (values.len() * usize::from(width)).div_ceil(8),
            )
            .unwrap();
            assert_eq!(decode(&b, values.len(), width, k).unwrap(), values);
            for end in 0..b.len() {
                assert!(decode(&b[..end], values.len(), width, k).is_err());
            }
            let mut extra = b.clone();
            extra.push(0);
            assert!(decode(&extra, values.len(), width, k).is_err());
        }
        assert_eq!(decode(&[0; 4], 32, 1, 0).unwrap_err(), "Rice unary bound");
        assert!(decode(&[], 1, 0, 0).is_err());
        assert!(decode(&[0], 1, 1, 1).is_err());
        assert!(decode(&[255], 1, 1, 0).is_err());
        // Escape marker followed by a value that required no escape.
        assert_eq!(
            decode(&[0, 0, 0, 128, 0], 64, 8, 0).unwrap_err(),
            "noncanonical Rice escape"
        );
    }
    #[test]
    fn partitioned_rice_roundtrips_and_rejects_bad_framing() {
        // Quiet first half, loud second half: one parameter fits neither.
        let mut values: Vec<u64> = (0..1024u64).map(|i| (i * 7919) % 5).collect();
        for (i, v) in values.iter_mut().enumerate().skip(512) {
            *v = (i as u64 * 104729) % 40000;
        }
        let width = 16;
        let packed = (values.len() * usize::from(width)).div_ceil(8);
        let (_, single) = encode(&values, width, packed).unwrap();
        let data = encode_partitioned(&values, width, packed).unwrap();
        assert!(data.len() < single.len());
        assert_eq!(
            decode_partitioned(&data, values.len(), width).unwrap(),
            values
        );
        for end in 0..data.len() {
            assert!(decode_partitioned(&data[..end], values.len(), width).is_err());
        }
        let mut bad = data.clone();
        bad[0] = 0;
        assert!(decode_partitioned(&bad, values.len(), width).is_err());
        bad[0] = MAX_PARTITION_ORDER + 1;
        assert!(decode_partitioned(&bad, values.len(), width).is_err());
        let mut bad = data.clone();
        bad[1] = width;
        assert!(decode_partitioned(&bad, values.len(), width).is_err());
        let mut extra = data.clone();
        extra.push(0);
        assert!(decode_partitioned(&extra, values.len(), width).is_err());
        assert!(decode_partitioned(&[1, 0, 0], 1, 4).is_err());
        assert!(encode_partitioned(&values[..16], width, packed).is_none());
    }
}
