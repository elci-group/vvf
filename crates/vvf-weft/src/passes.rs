//! Semantics-preserving WEFT-I → WEFT-I passes (directive §11).
//!
//! Each pass assumes a valid input and must produce a programme that
//! reconstructs the same samples; [`run`] re-validates the result, and the
//! test suite checks every pass against WEFT-REF. Each pass can be ablated.

use crate::ir::{Op, Payload, Programme, Rect, Rwu, Span};
use crate::validate::{validate, Error, Limits, Valid};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PassSet {
    pub canonicalise: bool,
    pub split_piecewise: bool,
    pub merge_spans: bool,
    pub merge_rows: bool,
    pub merge_rects: bool,
}

impl PassSet {
    pub const ALL: Self = Self {
        canonicalise: true,
        split_piecewise: true,
        merge_spans: true,
        merge_rows: true,
        merge_rects: true,
    };
    /// Reference mode: no optional pass runs.
    pub const NONE: Self = Self {
        canonicalise: false,
        split_piecewise: false,
        merge_spans: false,
        merge_rows: false,
        merge_rects: false,
    };
    pub const NAMES: [&'static str; 5] = [
        "canonicalise",
        "split-piecewise",
        "merge-spans",
        "merge-rows",
        "merge-rects",
    ];

    /// All passes except the named ones (comma-separated).
    pub fn without(names: &str) -> Result<Self, String> {
        let mut set = Self::ALL;
        for name in names.split(',').map(str::trim).filter(|n| !n.is_empty()) {
            match name {
                "canonicalise" => set.canonicalise = false,
                "split-piecewise" => set.split_piecewise = false,
                "merge-spans" => set.merge_spans = false,
                "merge-rows" => set.merge_rows = false,
                "merge-rects" => set.merge_rects = false,
                "all" => set = Self::NONE,
                other => return Err(format!("unknown pass {other}")),
            }
        }
        Ok(set)
    }
}

/// RWU count after each pass that ran, and time spent.
#[derive(Clone, Debug, Default)]
pub struct PassReport {
    pub steps: Vec<(&'static str, usize, Duration)>,
    pub validate_time: Duration,
}

pub fn run(valid: Valid, set: PassSet, limits: &Limits) -> Result<(Valid, PassReport), Error> {
    let mut report = PassReport::default();
    let mut programme = valid.into_programme();
    let mut step =
        |name: &'static str, enabled: bool, pass: fn(Programme) -> Programme, p: Programme| {
            if !enabled {
                return p;
            }
            let t = Instant::now();
            let out = pass(p);
            report.steps.push((name, out.rwus.len(), t.elapsed()));
            out
        };
    programme = step("canonicalise", set.canonicalise, canonicalise, programme);
    programme = step(
        "split-piecewise",
        set.split_piecewise,
        split_piecewise,
        programme,
    );
    programme = step("merge-spans", set.merge_spans, merge_spans, programme);
    programme = step("merge-rows", set.merge_rows, merge_rows, programme);
    programme = step("merge-rects", set.merge_rects, merge_rects, programme);
    let t = Instant::now();
    let valid = validate(programme, limits)?;
    report.validate_time = t.elapsed();
    Ok((valid, report))
}

/// `ramp` with equal endpoints and `piecewise` with equal knots become `fill`;
/// a two-knot `piecewise` becomes a `ramp`.
pub fn canonicalise(mut programme: Programme) -> Programme {
    for rwu in &mut programme.rwus {
        let replacement = match &rwu.op {
            Op::Ramp { from, to, .. } if from == to => Some(Op::Fill {
                value: from.clone(),
            }),
            Op::Piecewise { knots, .. } if knots.windows(2).all(|w| w[0] == w[1]) => {
                Some(Op::Fill {
                    value: knots[0].clone(),
                })
            }
            Op::Piecewise { ticks, knots } if ticks.len() == 2 => Some(Op::Ramp {
                from: knots[0].clone(),
                to: knots[1].clone(),
                den: ticks[1],
            }),
            _ => None,
        };
        if let Some(op) = replacement {
            rwu.op = op;
        }
    }
    programme
}

/// `piecewise` becomes one `ramp` (or `fill`) per knot interval. Interval `i`
/// covers offsets `[tᵢ, tᵢ₊₁)` with denominator `tᵢ₊₁ − tᵢ`; the last also
/// covers the final knot. At `o = tᵢ` the ramp yields knot `i` exactly, and at
/// the final knot `interpolate(.., den, den)` yields the knot exactly.
pub fn split_piecewise(programme: Programme) -> Programme {
    let mut rwus = Vec::with_capacity(programme.rwus.len());
    for rwu in programme.rwus {
        match rwu.op {
            Op::Piecewise { ticks, knots } => {
                let last = ticks.len() - 2;
                for i in 0..=last {
                    let den = ticks[i + 1] - ticks[i];
                    let start = rwu.span.start + ticks[i];
                    let end = if i == last {
                        rwu.span.end
                    } else {
                        rwu.span.start + ticks[i + 1]
                    };
                    let op = if knots[i] == knots[i + 1] || end - start == 1 {
                        Op::Fill {
                            value: knots[i].clone(),
                        }
                    } else {
                        Op::Ramp {
                            from: knots[i].clone(),
                            to: knots[i + 1].clone(),
                            den,
                        }
                    };
                    rwus.push(Rwu {
                        region: rwu.region,
                        span: Span::new(start, end),
                        op,
                    });
                }
            }
            op => rwus.push(Rwu { op, ..rwu }),
        }
    }
    Programme {
        domain: programme.domain,
        rwus,
    }
}

/// Temporal consolidation: consecutive `fill`s of one region with the same
/// payload become one `fill` over the joined span.
pub fn merge_spans(mut programme: Programme) -> Programme {
    programme.rwus.sort_by_key(|a| (a.region, a.span));
    let mut out: Vec<Rwu> = Vec::with_capacity(programme.rwus.len());
    for rwu in programme.rwus {
        if let Some(last) = out.last_mut() {
            if last.region == rwu.region && last.span.end == rwu.span.start {
                if let (Op::Fill { value: a }, Op::Fill { value: b }) = (&last.op, &rwu.op) {
                    if a == b {
                        last.span.end = rwu.span.end;
                        continue;
                    }
                }
            }
        }
        out.push(rwu);
    }
    programme.rwus = out;
    programme
}

/// Whether two RWUs of equal span can be one RWU over the union of their
/// regions, with payloads concatenated in region order.
fn compatible(a: &Op, b: &Op) -> bool {
    match (a, b) {
        (Op::Fill { .. }, Op::Fill { .. }) | (Op::Sample { .. }, Op::Sample { .. }) => true,
        (Op::Ramp { den: x, .. }, Op::Ramp { den: y, .. }) => x == y,
        (Op::Piecewise { ticks: x, .. }, Op::Piecewise { ticks: y, .. }) => x == y,
        _ => false,
    }
}

fn absorb_payload(into: &mut Payload, into_area: usize, from: Payload, from_area: usize) {
    if let (Payload::Uniform(a), Payload::Uniform(b)) = (&*into, &from) {
        if a == b {
            return;
        }
    }
    if let Payload::Uniform(a) = *into {
        *into = Payload::PerPixel(vec![a; into_area]);
    }
    if let Payload::PerPixel(values) = into {
        match from {
            Payload::Uniform(b) => values.extend(std::iter::repeat_n(b, from_area)),
            Payload::PerPixel(more) => values.extend(more),
        }
    }
}

/// Append `from`'s per-pixel data after `into`'s (row-major concatenation).
fn absorb(into: &mut Op, into_area: usize, from: Op, from_area: usize) {
    match (into, from) {
        (Op::Fill { value }, Op::Fill { value: v }) => {
            absorb_payload(value, into_area, v, from_area)
        }
        (
            Op::Ramp { from: f, to: t, .. },
            Op::Ramp {
                from: f2, to: t2, ..
            },
        ) => {
            absorb_payload(f, into_area, f2, from_area);
            absorb_payload(t, into_area, t2, from_area);
        }
        (Op::Piecewise { knots, .. }, Op::Piecewise { knots: k2, .. }) => {
            for (k, k2) in knots.iter_mut().zip(k2) {
                absorb_payload(k, into_area, k2, from_area);
            }
        }
        (Op::Sample { samples }, Op::Sample { samples: s2 }) => samples.extend(s2),
        _ => unreachable!("absorb called on incompatible ops"),
    }
}

/// Spatial consolidation along rows: horizontally adjacent one-row RWUs
/// with equal spans and compatible operations become one row run.
pub fn merge_rows(mut programme: Programme) -> Programme {
    programme
        .rwus
        .sort_by_key(|a| (a.region.y, a.region.height, a.span, a.region.x));
    let mut out: Vec<Rwu> = Vec::with_capacity(programme.rwus.len());
    for rwu in programme.rwus {
        if let Some(last) = out.last_mut() {
            let (a, b) = (last.region, rwu.region);
            if a.height == 1
                && b.height == 1
                && a.y == b.y
                && last.span == rwu.span
                && a.x + a.width == b.x
                && compatible(&last.op, &rwu.op)
            {
                absorb(&mut last.op, a.area(), rwu.op, b.area());
                last.region.width += b.width;
                continue;
            }
        }
        out.push(rwu);
    }
    programme.rwus = out;
    programme
}

/// Spatial consolidation across rows: vertically adjacent RWUs with equal
/// columns and spans and compatible operations become one rectangle.
pub fn merge_rects(mut programme: Programme) -> Programme {
    programme
        .rwus
        .sort_by_key(|a| (a.region.x, a.region.width, a.span, a.region.y));
    let mut out: Vec<Rwu> = Vec::with_capacity(programme.rwus.len());
    for rwu in programme.rwus {
        if let Some(last) = out.last_mut() {
            let (a, b): (Rect, Rect) = (last.region, rwu.region);
            if a.x == b.x
                && a.width == b.width
                && a.y + a.height == b.y
                && last.span == rwu.span
                && compatible(&last.op, &rwu.op)
            {
                absorb(&mut last.op, a.area(), rwu.op, b.area());
                last.region.height += b.height;
                continue;
            }
        }
        out.push(rwu);
    }
    programme.rwus = out;
    programme
}
