//! Fused compile route: VVF field programme → WEFT-E in one scan.
//!
//! This is lift + split-piecewise + merge-rows + merge-rects + lower done in
//! a single row-major pass with hash lookups instead of whole-programme
//! sorts. Its output reconstructs the same samples as the pass pipeline, and
//! the differential tests check it against VVF and WEFT-REF like every other
//! route. It exists because the generic pipeline cost more than it saved on
//! real bricks (see `docs/weft/evidence/w1.md`).
//!
//! Trust: the VVF programme is validated by VVF's own rules. The result is
//! not re-validated by WEFT's coverage check: lifting a VVF-valid programme
//! gives exclusive coverage by construction (each pixel's gates tile
//! `[0, frames)`), and merging keeps it. Untrusted WEFT-I (WEFT-S, a future
//! WEFT-B) always goes through [`crate::validate`].

use crate::cpu::{action_bytes, lanes, Action, Plan};
use crate::ir::{Domain, Payload, Rect, Rgb, Span};
use crate::validate::Error;
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};
use vvf_core::GateKind;

/// Multiply-rotate hasher for small integer keys (not DoS-resistant; keys
/// come from a validated programme and collisions only cost time).
#[derive(Default)]
struct Fx(u64);
impl Hasher for Fx {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.write_u64(u64::from(*b));
        }
    }
    fn write_u32(&mut self, i: u32) {
        self.write_u64(u64::from(i));
    }
    fn write_u8(&mut self, i: u8) {
        self.write_u64(u64::from(i));
    }
    fn write_u64(&mut self, i: u64) {
        self.0 = (self.0.rotate_left(5) ^ i).wrapping_mul(0x51_7c_c1_b7_27_22_0a_95);
    }
}
type FxMap<K, V> = HashMap<K, V, BuildHasherDefault<Fx>>;

enum Body {
    Fill(Payload),
    Ramp {
        from: Payload,
        to: Payload,
        den: u32,
    },
    Sample(Vec<Vec<Rgb>>),
}

struct Run {
    x0: u32,
    x1: u32,
    span: Span,
    body: Body,
}

fn push_value(p: &mut Payload, count: usize, v: Rgb) {
    match p {
        Payload::Uniform(u) if *u == v => {}
        Payload::Uniform(u) => {
            let mut values = vec![*u; count];
            values.push(v);
            *p = Payload::PerPixel(values);
        }
        Payload::PerPixel(values) => values.push(v),
    }
}

/// A one-pixel piece of a gate: (span, tag, den, body seed).
enum Piece {
    Fill(Rgb),
    Ramp(Rgb, Rgb, u32),
    Sample(Vec<Rgb>),
}

fn pieces(gate: vvf_core::Gate, out: &mut Vec<(Span, Piece)>) {
    let span = Span::new(gate.start, gate.end);
    match gate.kind {
        GateKind::Constant => out.push((span, Piece::Fill(gate.reference))),
        GateKind::Linear { end } if end == gate.reference => out.push((span, Piece::Fill(end))),
        GateKind::Linear { end } => {
            out.push((span, Piece::Ramp(gate.reference, end, span.len() - 1)))
        }
        GateKind::Raw { samples } => out.push((span, Piece::Sample(samples))),
        GateKind::PiecewiseLinear { knots } => {
            let last = knots.len() - 2;
            for i in 0..=last {
                let (t0, v0) = knots[i];
                let (t1, v1) = knots[i + 1];
                let start = gate.start + t0;
                let end = if i == last { gate.end } else { gate.start + t1 };
                let piece = if v0 == v1 || end - start == 1 {
                    Piece::Fill(v0)
                } else {
                    Piece::Ramp(v0, v1, t1 - t0)
                };
                out.push((Span::new(start, end), piece));
            }
        }
    }
}

/// Compile a VVF field programme (consumed: raw samples move, not copy).
pub fn compile(field: vvf_core::Programme, vvf_limits: &vvf_core::Limits) -> Result<Plan, Error> {
    field
        .validate(vvf_limits)
        .map_err(|e| Error::Vvf(e.to_string()))?;
    let domain = Domain {
        width: field.width,
        height: field.height,
        frames: field.frame_count,
    };
    let mut actions: Vec<(Span, Action)> = Vec::new();
    let mut bytes = 0usize;
    let mut emit = |span: Span, action: Action, actions: &mut Vec<(Span, Action)>| {
        bytes += action_bytes(&action);
        actions.push((span, action));
    };
    // Uniform fills grow downwards: key (x0, x1, span, value) → (y0, height).
    let mut rects: FxMap<(u32, u32, Span, Rgb), (u32, u32)> = FxMap::default();
    let mut next_rects: FxMap<(u32, u32, Span, Rgb), (u32, u32)> = FxMap::default();
    let mut open: FxMap<(Span, u8, u32), usize> = FxMap::default();
    let mut runs: Vec<Run> = Vec::new();
    let mut scratch = Vec::new();
    let mut pixels = field.pixels.into_iter();
    for y in 0..field.height {
        open.clear();
        runs.clear();
        for x in 0..field.width {
            let schedule = pixels.next().ok_or(Error::Invalid("pixel count"))?;
            for gate in schedule {
                pieces(gate, &mut scratch);
            }
            for (span, piece) in scratch.drain(..) {
                let key = match &piece {
                    Piece::Fill(_) => (span, 0, 0),
                    Piece::Ramp(_, _, den) => (span, 1, *den),
                    Piece::Sample(_) => (span, 2, 0),
                };
                if let Some(&i) = open.get(&key) {
                    let run = &mut runs[i];
                    if run.x1 == x {
                        let count = (run.x1 - run.x0) as usize;
                        match (&mut run.body, piece) {
                            (Body::Fill(p), Piece::Fill(v)) => push_value(p, count, v),
                            (Body::Ramp { from, to, .. }, Piece::Ramp(f, t, _)) => {
                                push_value(from, count, f);
                                push_value(to, count, t);
                            }
                            (Body::Sample(cols), Piece::Sample(s)) => cols.push(s),
                            _ => unreachable!("key determines the body kind"),
                        }
                        run.x1 += 1;
                        continue;
                    }
                }
                let body = match piece {
                    Piece::Fill(v) => Body::Fill(Payload::Uniform(v)),
                    Piece::Ramp(f, t, den) => Body::Ramp {
                        from: Payload::Uniform(f),
                        to: Payload::Uniform(t),
                        den,
                    },
                    Piece::Sample(s) => Body::Sample(vec![s]),
                };
                open.insert(key, runs.len());
                runs.push(Run {
                    x0: x,
                    x1: x + 1,
                    span,
                    body,
                });
            }
        }
        next_rects.clear();
        for run in runs.drain(..) {
            let region = Rect {
                x: run.x0,
                y,
                width: run.x1 - run.x0,
                height: 1,
            };
            match run.body {
                Body::Fill(Payload::Uniform(v)) => {
                    let key = (run.x0, run.x1, run.span, v);
                    let rect = match rects.remove(&key) {
                        Some((y0, h)) => (y0, h + 1),
                        None => (y, 1),
                    };
                    next_rects.insert(key, rect);
                }
                Body::Fill(value) => emit(run.span, Action::Write { region, value }, &mut actions),
                Body::Ramp {
                    from: Payload::Uniform(from),
                    to: Payload::Uniform(to),
                    den,
                } => emit(
                    run.span,
                    Action::UniformRamp {
                        region,
                        from,
                        to,
                        den,
                    },
                    &mut actions,
                ),
                Body::Ramp { from, to, den } => {
                    let area = region.area();
                    let lanes = (0..area)
                        .map(|i| lanes(from.get(i), to.get(i), den))
                        .collect();
                    emit(run.span, Action::Ramp { region, den, lanes }, &mut actions)
                }
                Body::Sample(cols) => {
                    let w = cols.len();
                    let len = run.span.len() as usize;
                    let mut frame_major = vec![[0u8; 3]; w * len];
                    for (i, col) in cols.iter().enumerate() {
                        for (o, s) in col.iter().enumerate() {
                            frame_major[o * w + i] = *s;
                        }
                    }
                    emit(
                        run.span,
                        Action::Stream {
                            region,
                            samples: frame_major,
                        },
                        &mut actions,
                    )
                }
            }
        }
        // Rectangles not continued on this row are complete.
        for ((x0, x1, span, v), (y0, h)) in rects.drain() {
            let region = Rect {
                x: x0,
                y: y0,
                width: x1 - x0,
                height: h,
            };
            emit(
                span,
                Action::Write {
                    region,
                    value: Payload::Uniform(v),
                },
                &mut actions,
            );
        }
        std::mem::swap(&mut rects, &mut next_rects);
    }
    for ((x0, x1, span, v), (y0, h)) in rects.drain() {
        let region = Rect {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: h,
        };
        emit(
            span,
            Action::Write {
                region,
                value: Payload::Uniform(v),
            },
            &mut actions,
        );
    }
    Ok(Plan::assemble(domain, actions, bytes))
}
