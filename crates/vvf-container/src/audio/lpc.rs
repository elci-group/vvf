// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! TRP-4 quantised linear prediction. Reconstruction is integer-only. Encoder
//! analysis uses IEEE binary64 add/sub/mul/div/round only (no transcendental
//! functions, no fused operations), so it is deterministic on IEEE platforms;
//! its output is in any case stored explicitly and never re-derived by decoders.
pub const MAX_ORDER: usize = 32;
pub const MAX_SHIFT: u8 = 15;
pub const MAX_PRECISION: u8 = 16;
/// Candidate orders evaluated by the encoder (bounded search cost).
const ORDERS: [usize; 11] = [1, 2, 3, 4, 6, 8, 12, 16, 20, 24, 32];
pub(super) struct Model {
    pub coefs: Vec<i64>,
    pub shift: u8,
    pub precision: u8,
}
/// Common trailing zero bits of every value (0 for an all-zero plane).
pub(super) fn wasted_bits(values: &[i64]) -> u32 {
    let all = values.iter().fold(0u64, |a, &v| a | v as u64);
    if all == 0 {
        0
    } else {
        all.trailing_zeros().min(32)
    }
}
/// Normative prediction. Frame 0 predicts `base`; frames before `order`
/// predict the previous value; later frames use floor(sum(c_i*h[n-1-i]) / 2^shift).
pub(super) fn predict(n: usize, history: &[i64], base: i64, coefs: &[i64], shift: u8) -> i64 {
    if n == 0 {
        base
    } else if n < coefs.len() {
        history[n - 1]
    } else {
        let mut acc = 0i64;
        for (i, &c) in coefs.iter().enumerate() {
            acc += c * history[n - 1 - i];
        }
        acc >> shift
    }
}
/// Welch-windowed autocorrelation and Levinson-Durbin recursion, quantised at
/// two coefficient precisions for each candidate order.
pub(super) fn models(y: &[i64]) -> Vec<Model> {
    let n = y.len();
    let max_order = MAX_ORDER.min(n / 8);
    if max_order == 0 {
        return Vec::new();
    }
    let mid = (n as f64 - 1.0) / 2.0;
    let half = (n as f64 + 1.0) / 2.0;
    let w: Vec<f64> = y
        .iter()
        .enumerate()
        .map(|(i, &v)| {
            let t = (i as f64 - mid) / half;
            v as f64 * (1.0 - t * t)
        })
        .collect();
    let mut r = vec![0.0f64; max_order + 1];
    for (lag, slot) in r.iter_mut().enumerate() {
        let mut s = 0.0;
        for i in lag..n {
            s += w[i] * w[i - lag];
        }
        *slot = s;
    }
    let mut out = Vec::new();
    if !(r[0] > 0.0 && r[0].is_finite()) {
        return out;
    }
    let mut a = vec![0.0f64; max_order + 1];
    let mut err = r[0];
    for m in 1..=max_order {
        let mut acc = r[m];
        for j in 1..m {
            acc -= a[j] * r[m - j];
        }
        let k = acc / err;
        let prev = a.clone();
        a[m] = k;
        for j in 1..m {
            a[j] = prev[j] - k * prev[m - j];
        }
        err *= 1.0 - k * k;
        if ORDERS.contains(&m) {
            for precision in [12, 15] {
                if let Some(model) = quantize(&a[1..=m], precision) {
                    out.push(model);
                }
            }
        }
        if !(err > 0.0 && err.is_finite()) {
            break;
        }
    }
    out
}
fn quantize(a: &[f64], precision: u8) -> Option<Model> {
    let cmax = a.iter().fold(0.0f64, |m, &c| m.max(c.abs()));
    if !(cmax > 0.0 && cmax.is_finite()) {
        return None;
    }
    let limit = ((1i64 << (precision - 1)) - 1) as f64;
    let mut shift = 0u8;
    while shift < MAX_SHIFT && cmax * f64::from(1u32 << (shift + 1)) <= limit {
        shift += 1;
    }
    let scale = f64::from(1u32 << shift);
    let mut carried = 0.0;
    let mut coefs = Vec::with_capacity(a.len());
    for &c in a {
        let v = c * scale + carried;
        let q = v.round().clamp(-limit - 1.0, limit);
        carried = v - q;
        coefs.push(q as i64);
    }
    let widest = coefs
        .iter()
        .map(|&c| ((c << 1) ^ (c >> 63)) as u64)
        .max()
        .unwrap_or(0);
    let precision = (64 - widest.leading_zeros()).max(1) as u8;
    Some(Model {
        coefs,
        shift,
        precision,
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn models_are_bounded_and_predict_a_sinusoid() {
        // Integer-only synthetic sinusoid via a fixed recurrence (no libm).
        let (mut s, mut c) = (0i64, 20000i64);
        let y: Vec<i64> = (0..1024)
            .map(|_| {
                s += c / 16;
                c -= s / 16;
                s
            })
            .collect();
        let models = models(&y);
        assert!(!models.is_empty());
        let mut best = u64::MAX;
        for m in &models {
            assert!(m.coefs.len() <= MAX_ORDER && m.shift <= MAX_SHIFT);
            assert!(m.precision >= 1 && m.precision <= MAX_PRECISION);
            let err: u64 = (0..y.len())
                .map(|n| (y[n] - predict(n, &y, y[0], &m.coefs, m.shift)).unsigned_abs())
                .sum();
            best = best.min(err);
        }
        // Previous-sample prediction costs far more than the best model.
        let naive: u64 = (1..y.len()).map(|n| (y[n] - y[n - 1]).unsigned_abs()).sum();
        assert!(best * 10 < naive, "{best} vs {naive}");
        assert!(super::models(&[0; 512]).is_empty());
        assert!(super::models(&[5; 4]).is_empty());
        assert_eq!(wasted_bits(&[4, -8, 12]), 2);
        assert_eq!(wasted_bits(&[0, 0]), 0);
    }
}
