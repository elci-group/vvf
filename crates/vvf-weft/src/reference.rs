//! WEFT-REF: the authoritative scalar executor.
//!
//! It evaluates every RWU at every tick of its span, pixel by pixel, straight
//! from the instruction semantics in `ir.rs`. It is written for auditability,
//! not speed; every optimised path is tested against it.

use crate::ir::{interpolate, Op, Rgb, Rwu};
use crate::validate::{Error, Valid};

/// Counters for one reference execution.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RefStats {
    /// Σ over ticks of RWUs active at that tick.
    pub dispatches: u64,
    /// Pixel evaluations (equals pixels × ticks for a valid programme).
    pub evaluations: u64,
}

/// Value of `rwu`'s `index`-th pixel at `offset` ticks after its span start.
pub fn evaluate(rwu: &Rwu, index: usize, offset: u32) -> Rgb {
    match &rwu.op {
        Op::Fill { value } => value.get(index),
        Op::Ramp { from, to, den } => interpolate(from.get(index), to.get(index), offset, *den),
        Op::Piecewise { ticks, knots } => match ticks.binary_search(&offset) {
            Ok(k) => knots[k].get(index),
            Err(k) => interpolate(
                knots[k - 1].get(index),
                knots[k].get(index),
                offset - ticks[k - 1],
                ticks[k] - ticks[k - 1],
            ),
        },
        Op::Sample { samples } => samples[index * rwu.span.len() as usize + offset as usize],
    }
}

/// Reconstruct ticks `[start, end)`.
pub fn execute(
    valid: &Valid,
    start: u32,
    end: u32,
    max_output_bytes: usize,
) -> Result<(Vec<Vec<Rgb>>, RefStats), Error> {
    let domain = valid.domain();
    if start >= end || end > domain.frames {
        return Err(Error::Invalid("tick interval"));
    }
    let pixels = domain.pixels();
    let frames = (end - start) as usize;
    let bytes = pixels.checked_mul(frames).and_then(|n| n.checked_mul(3));
    if bytes.is_none_or(|b| b > max_output_bytes) {
        return Err(Error::Limit("output bytes"));
    }
    let rwus = &valid.programme().rwus;
    let mut order: Vec<usize> = (0..rwus.len()).collect();
    order.sort_by_key(|&i| rwus[i].span.start);
    let mut next = 0;
    let mut active: Vec<usize> = Vec::new();
    let mut stats = RefStats::default();
    let mut output = Vec::with_capacity(frames);
    let width = domain.width as usize;
    for tick in 0..end {
        active.retain(|&i| rwus[i].span.end > tick);
        while next < order.len() && rwus[order[next]].span.start == tick {
            active.push(order[next]);
            next += 1;
        }
        if tick < start {
            continue;
        }
        let mut frame = vec![[0u8; 3]; pixels];
        for &i in &active {
            let rwu = &rwus[i];
            let offset = tick - rwu.span.start;
            let r = rwu.region;
            let mut index = 0;
            for y in r.y..r.y + r.height {
                for x in r.x..r.x + r.width {
                    frame[y as usize * width + x as usize] = evaluate(rwu, index, offset);
                    index += 1;
                }
            }
            stats.evaluations += index as u64;
        }
        stats.dispatches += active.len() as u64;
        output.push(frame);
    }
    Ok((output, stats))
}
