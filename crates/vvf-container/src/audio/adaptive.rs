// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Opt-in cost-checked segmentation, without cross-block state or decoder search.
use super::{
    stream::{encode_payload, Header},
    *,
};
pub const MIN_FRAMES: usize = 128;
pub const MAX_DEPTH: usize = 3;
pub(super) struct Segment {
    pub frames: usize,
    pub payload: Vec<u8>,
}
fn range_bits(samples: &[i32], channels: usize, channel: usize) -> u64 {
    let mut low = i32::MAX;
    let mut high = i32::MIN;
    for &v in samples.iter().skip(channel).step_by(channels) {
        low = low.min(v);
        high = high.max(v);
    }
    let range = (i64::from(high) - i64::from(low)) as u64;
    u64::from(64 - range.leading_zeros())
}
fn evidence(samples: &[i32], channels: usize, half: usize) -> bool {
    let frames = samples.len() / channels;
    let (left, right) = samples.split_at(half * channels);
    let saving_bits: u64 = (0..channels)
        .map(|c| {
            let root = range_bits(samples, channels, c) * frames as u64;
            let divided = range_bits(left, channels, c) * half as u64
                + range_bits(right, channels, c) * (frames - half) as u64;
            root.saturating_sub(divided)
        })
        .sum();
    saving_bits / 8 > (20 + 16 * channels) as u64
}
pub(super) fn select(samples: &[i32], header: Header, o: Options) -> Vec<Segment> {
    select_at(samples, header, o, 0)
}
fn select_at(samples: &[i32], header: Header, o: Options, depth: usize) -> Vec<Segment> {
    let channels = usize::from(header.channels);
    let frames = samples.len() / channels;
    let payload = encode_payload(samples, header, o);
    if o.adaptive
        && o.operation_penalty == 0
        && header.format == Format::I32
        && depth < MAX_DEPTH
        && frames >= 2 * MIN_FRAMES
    {
        let half = frames / 2;
        if evidence(samples, channels, half) {
            let (left, right) = samples.split_at(half * channels);
            let mut children = select_at(left, header, o, depth + 1);
            children.extend(select_at(right, header, o, depth + 1));
            let cost: usize = children.iter().map(|s| 20 + s.payload.len()).sum();
            if cost < 20 + payload.len() {
                return children;
            }
        }
    }
    vec![Segment { frames, payload }]
}
