// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Reset placement. A reset replaces receiver history with transmitted samples.

pub const ADAPTIVE_THRESHOLD: u64 = 4_096;

pub fn periodic(frames: usize, period: usize) -> Vec<usize> {
    if frames == 0 {
        return Vec::new();
    }
    let mut anchors = vec![0usize];
    if period <= 1 {
        return anchors;
    }
    let mut at = period;
    while at < frames {
        anchors.push(at);
        at += period;
        if anchors.len() >= 128 {
            break;
        }
    }
    anchors
}

pub fn with_adaptive(periodic_anchors: &[usize], peak_error: &[u64], period: usize) -> Vec<usize> {
    let mut anchors = periodic_anchors.to_vec();
    if peak_error.is_empty() {
        return anchors;
    }
    let min_gap = (period / 4).max(1);
    let mut last = 0usize;
    let mut peak = 0u64;
    for (index, &error) in peak_error.iter().enumerate() {
        if anchors.binary_search(&index).is_ok() {
            last = index;
            peak = 0;
            continue;
        }
        peak = peak.max(error);
        if peak > ADAPTIVE_THRESHOLD && index.saturating_sub(last) >= min_gap && anchors.len() < 128
        {
            anchors.push(index);
            last = index;
            peak = 0;
        }
    }
    anchors.sort_unstable();
    anchors.dedup();
    anchors
}

pub fn samples_for_ms(rate: u32, ms: f64) -> usize {
    let samples = (f64::from(rate) * ms / 1000.0).round();
    if samples.is_finite() {
        (samples as usize).clamp(1, 65_535)
    } else {
        1
    }
}
