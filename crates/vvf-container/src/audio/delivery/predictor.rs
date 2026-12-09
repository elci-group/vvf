// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Delivery-only predictor adaptation.
//!
//! Integer coefficients that reach the packet are the ones both endpoints use.
//! Archival coefficients are never written back.

use super::super::projection::LpcSpan;
use super::PredictorMode;

pub const RHO: f64 = 0.96;
pub const MAX_REFLECTION: f64 = 0.98;

#[derive(Clone, Debug)]
pub struct Prepared {
    pub coefs: Vec<i64>,
    pub shift: u8,
    pub source: &'static str,
    pub max_reflection: f64,
    pub order: usize,
}

pub fn prepare(
    mode: PredictorMode,
    span: Option<&LpcSpan>,
    packet: &[i32],
    order_cap: usize,
    analysis: &mut u64,
) -> Prepared {
    let cap = order_cap.clamp(1, 32);
    match mode {
        PredictorMode::None => Prepared {
            coefs: Vec::new(),
            shift: 0,
            source: "none",
            max_reflection: 0.0,
            order: 0,
        },
        PredictorMode::Leaky => leaky(cap),
        PredictorMode::FullAnalysis => analyse(packet, cap, analysis),
        PredictorMode::Stored => from_span(span, cap, false, false, false, "stored"),
        PredictorMode::Damped => from_span(span, cap, true, false, false, "damped"),
        PredictorMode::OrderReduced => {
            from_span(span, cap.min(4), false, false, true, "order_reduced")
        }
        PredictorMode::PoleStabilised => {
            from_span(span, cap, false, true, false, "pole_stabilised")
        }
        PredictorMode::Retargeted => from_span(span, cap, false, true, false, "retargeted"),
        PredictorMode::Combined => from_span(span, cap.min(8), true, true, true, "combined"),
    }
}

fn from_span(
    span: Option<&LpcSpan>,
    cap: usize,
    damp: bool,
    stabilise: bool,
    reduce: bool,
    label: &'static str,
) -> Prepared {
    let Some(span) = span else {
        return leaky(cap.max(1));
    };
    if span.wasted != 0 || span.coefs.is_empty() {
        let mut prepared = leaky(cap.max(1));
        prepared.source = "substituted";
        return prepared;
    }
    let mut poly = to_float(&span.coefs, span.shift);
    if reduce {
        poly = reduce_order(&poly, cap.min(poly.len()).max(1));
    }
    if damp {
        poly = damp_poly(&poly, RHO);
    }
    if stabilise {
        poly = stabilise_poly(&poly, MAX_REFLECTION);
    }
    if poly.len() > cap {
        poly = reduce_order(&poly, cap);
    }
    let max_reflection = max_k(&poly);
    let (coefs, shift) = quantise_polynomial(&poly);
    let source = if label == "stored" && (damp || stabilise || reduce) {
        "adapted"
    } else {
        label
    };
    Prepared {
        order: coefs.len(),
        coefs,
        shift,
        source,
        max_reflection,
    }
}

fn leaky(_cap: usize) -> Prepared {
    let (coefs, shift) = quantise_polynomial(&[0.90]);
    Prepared {
        order: coefs.len(),
        coefs,
        shift,
        source: "leaky",
        max_reflection: 0.90,
    }
}

fn analyse(packet: &[i32], cap: usize, analysis: &mut u64) -> Prepared {
    let started = std::time::Instant::now();
    let values: Vec<i64> = packet.iter().map(|sample| i64::from(*sample)).collect();
    let models = super::super::lpc::models(&values);
    *analysis =
        analysis.saturating_add(u64::try_from(started.elapsed().as_micros()).unwrap_or(u64::MAX));
    let chosen = models
        .iter()
        .rev()
        .find(|model| model.precision == 15)
        .or_else(|| models.last());
    match chosen {
        Some(model) => {
            let mut coefs = model.coefs.clone();
            if coefs.len() > cap {
                let poly = reduce_order(&to_float(&coefs, model.shift), cap);
                let (quantised, shift) = quantise_polynomial(&poly);
                return Prepared {
                    order: quantised.len(),
                    max_reflection: max_k(&poly),
                    coefs: quantised,
                    shift,
                    source: "analysed",
                };
            }
            let poly = to_float(&coefs, model.shift);
            coefs.truncate(cap);
            Prepared {
                order: coefs.len(),
                shift: model.shift,
                max_reflection: max_k(&poly),
                coefs,
                source: "analysed",
            }
        }
        None => {
            let mut prepared = leaky(cap);
            prepared.source = "substituted";
            prepared
        }
    }
}

pub fn to_float(coefs: &[i64], shift: u8) -> Vec<f64> {
    let scale = f64::from(1u32 << shift.min(15));
    coefs.iter().map(|&coef| coef as f64 / scale).collect()
}

pub fn quantise_polynomial(poly: &[f64]) -> (Vec<i64>, u8) {
    if poly.is_empty() {
        return (Vec::new(), 0);
    }
    let limit = 32767.0f64;
    let peak = poly.iter().fold(0.0f64, |max, coef| max.max(coef.abs()));
    if !(peak > 0.0 && peak.is_finite()) {
        return (vec![0; poly.len()], 0);
    }
    let mut shift = 0u8;
    while shift < 15 && peak * f64::from(1u32 << (shift + 1)) <= limit {
        shift += 1;
    }
    let scale = f64::from(1u32 << shift);
    let coefs = poly
        .iter()
        .map(|coef| {
            let quantised = (coef * scale).round().clamp(-limit, limit);
            quantised as i64
        })
        .collect();
    (coefs, shift)
}

fn damp_poly(poly: &[f64], rho: f64) -> Vec<f64> {
    poly.iter()
        .enumerate()
        .map(|(index, coef)| coef * rho.powi(index as i32 + 1))
        .collect()
}

pub fn stabilise_poly(poly: &[f64], max_k: f64) -> Vec<f64> {
    let mut reflection = reflections(poly);
    let mut changed = false;
    for value in &mut reflection {
        if !value.is_finite() || value.abs() > max_k {
            *value = value.clamp(-max_k, max_k);
            changed = true;
        }
    }
    if changed {
        from_reflections(&reflection)
    } else {
        poly.to_vec()
    }
}

fn reduce_order(poly: &[f64], order: usize) -> Vec<f64> {
    let order = order.max(1).min(poly.len());
    let mut reflection = reflections(poly);
    reflection.truncate(order);
    from_reflections(&reflection)
}

pub fn reflections(poly: &[f64]) -> Vec<f64> {
    let mut coefs = poly.to_vec();
    let mut out = vec![0.0; coefs.len()];
    for order in (1..=coefs.len()).rev() {
        let k = coefs[order - 1].clamp(-0.999_999, 0.999_999);
        out[order - 1] = k;
        if order == 1 {
            break;
        }
        let denom = (1.0 - k * k).max(1.0e-8);
        let mut next = vec![0.0; order - 1];
        for index in 0..order - 1 {
            next[index] = (coefs[index] - k * coefs[order - 2 - index]) / denom;
        }
        coefs = next;
    }
    out
}

pub fn from_reflections(reflection: &[f64]) -> Vec<f64> {
    let mut coefs = Vec::new();
    for (order, &k) in reflection.iter().enumerate() {
        let k = k.clamp(-0.999_999, 0.999_999);
        let mut next = vec![0.0; order + 1];
        for index in 0..order {
            next[index] = coefs[index] - k * coefs[order - 1 - index];
        }
        next[order] = k;
        coefs = next;
    }
    coefs
}

pub fn max_k(poly: &[f64]) -> f64 {
    reflections(poly)
        .into_iter()
        .map(f64::abs)
        .fold(0.0, f64::max)
}

pub struct SpanIndex {
    channels: Vec<Vec<LpcSpan>>,
}

impl SpanIndex {
    pub fn build(spans: &[LpcSpan], channels: usize) -> Self {
        let mut grouped = vec![Vec::new(); channels.max(1)];
        for span in spans {
            let channel = usize::from(span.channel);
            if channel < grouped.len() {
                grouped[channel].push(span.clone());
            }
        }
        for channel in &mut grouped {
            channel.sort_by_key(|span| span.frame);
        }
        Self { channels: grouped }
    }

    pub fn at(&self, channel: usize, frame: u64) -> Option<&LpcSpan> {
        let spans = self.channels.get(channel)?;
        let index = spans.partition_point(|span| span.frame + u64::from(span.frames) <= frame);
        spans.get(index).filter(|span| span.frame <= frame)
    }
}

#[cfg(test)]
mod tests {
    use super::{max_k, stabilise_poly, MAX_REFLECTION};

    #[test]
    fn pole_stabilisation_caps_reflection() {
        let unstable = vec![2.0];
        assert!(max_k(&unstable) > MAX_REFLECTION);
        let stable = stabilise_poly(&unstable, MAX_REFLECTION);
        assert!(max_k(&stable) <= MAX_REFLECTION + 1.0e-9);
    }
}
