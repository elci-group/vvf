//! WEFT-I: the typed, hardware-independent reconstruction representation.
//!
//! A programme is a finite list of Reconstruction Work Units (RWUs). Each
//! RWU writes every (pixel, tick) cell of `region × span` exactly once, and a
//! valid programme covers every cell of its domain exactly once (see
//! [`crate::validate`]). In the W1 subset, writes are therefore disjoint:
//! the only dependencies are publication dependencies (tick `t` may be
//! emitted once every RWU whose span contains `t` has written it), and they
//! follow from the spans themselves. No `barrier`, `compose` or `select` is
//! admitted yet, because no lifted VVF construct needs one.

pub type Rgb = [u8; 3];

/// The reconstruction domain: a `width × height` picture over `frames` ticks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Domain {
    pub width: u32,
    pub height: u32,
    pub frames: u32,
}

impl Domain {
    pub fn pixels(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Half-open tick interval `[start, end)`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Span {
    pub start: u32,
    pub end: u32,
}

impl Span {
    pub fn new(start: u32, end: u32) -> Self {
        Self { start, end }
    }
    pub fn len(&self) -> u32 {
        self.end.saturating_sub(self.start)
    }
    pub fn is_empty(&self) -> bool {
        self.end <= self.start
    }
    pub fn contains(&self, tick: u32) -> bool {
        self.start <= tick && tick < self.end
    }
}

/// Axis-aligned spatial region in domain pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Rect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl Rect {
    pub fn pixel(x: u32, y: u32) -> Self {
        Self {
            x,
            y,
            width: 1,
            height: 1,
        }
    }
    pub fn area(&self) -> usize {
        self.width as usize * self.height as usize
    }
}

/// Per-pixel parameters of an RWU: one value broadcast over the region, or
/// one value per pixel in row-major order within the region.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Payload {
    Uniform(Rgb),
    PerPixel(Vec<Rgb>),
}

impl Payload {
    /// Value for the region's `index`-th pixel. Callers must have validated
    /// the payload length against the region ([`crate::validate`]).
    #[inline]
    pub fn get(&self, index: usize) -> Rgb {
        match self {
            Self::Uniform(value) => *value,
            Self::PerPixel(values) => values[index],
        }
    }

    pub fn bytes(&self) -> usize {
        match self {
            Self::Uniform(_) => 3,
            Self::PerPixel(values) => values.len() * 3,
        }
    }

    /// The single value every pixel takes, if there is one.
    pub fn uniform(&self) -> Option<Rgb> {
        match self {
            Self::Uniform(value) => Some(*value),
            Self::PerPixel(values) => {
                let first = *values.first()?;
                values.iter().all(|v| *v == first).then_some(first)
            }
        }
    }

    /// Expand to one value per pixel.
    pub fn expand(&self, area: usize) -> Vec<Rgb> {
        match self {
            Self::Uniform(value) => vec![*value; area],
            Self::PerPixel(values) => values.clone(),
        }
    }
}

/// Reconstruction operations admitted for W1 (see `docs/weft/instruction-set.md`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// `fill` (a span of one tick) and `hold` (longer spans): every pixel
    /// keeps its value over the whole span.
    Fill { value: Payload },
    /// `ramp`: exact linear progression. At offset `o` (ticks after the
    /// span's start) a channel is `from + round((to − from)·o / den)`,
    /// rounding half away from zero, clamped to 0..=255. Requires
    /// `den ≥ 1` and `span.len() − 1 ≤ den` (no extrapolation).
    Ramp {
        from: Payload,
        to: Payload,
        den: u32,
    },
    /// `piecewise`: knots at offsets `ticks` shared by the region. A tick on
    /// a knot takes the knot's value; between knots, the `ramp` rule over the
    /// knot interval. `ticks[0] = 0`, last `= span.len() − 1`, strictly
    /// increasing, one payload per knot.
    Piecewise {
        ticks: Vec<u32>,
        knots: Vec<Payload>,
    },
    /// `sample`: explicitly coded samples, pixel-major: pixel `i`'s samples
    /// occupy `[i·len, (i+1)·len)` where `len = span.len()`.
    Sample { samples: Vec<Rgb> },
}

impl Op {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Fill { .. } => "fill",
            Self::Ramp { .. } => "ramp",
            Self::Piecewise { .. } => "piecewise",
            Self::Sample { .. } => "sample",
        }
    }

    pub fn payload_bytes(&self) -> usize {
        match self {
            Self::Fill { value } => value.bytes(),
            Self::Ramp { from, to, .. } => from.bytes() + to.bytes() + 4,
            Self::Piecewise { ticks, knots } => {
                ticks.len() * 4 + knots.iter().map(Payload::bytes).sum::<usize>()
            }
            Self::Sample { samples } => samples.len() * 3,
        }
    }
}

/// Reconstruction Work Unit.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Rwu {
    pub region: Rect,
    pub span: Span,
    pub op: Op,
}

/// A WEFT-I programme. Not trusted until [`crate::validate::validate`] accepts it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Programme {
    pub domain: Domain,
    pub rwus: Vec<Rwu>,
}

/// The exact interpolation rule shared by `ramp` and `piecewise`, identical
/// to VVF's gate interpolation (`vvf_core::interpolate_rgb`): per channel,
/// `start + round(offset × (end − start) / span)`, ties away from zero,
/// clamped to 0..=255. No floating point.
#[inline]
pub fn interpolate(start: Rgb, end: Rgb, offset: u32, span: u32) -> Rgb {
    let mut output = [0; 3];
    let denominator = i64::from(span);
    for channel in 0..3 {
        let numerator = (i64::from(end[channel]) - i64::from(start[channel])) * i64::from(offset);
        let delta = if numerator >= 0 {
            (numerator + denominator / 2) / denominator
        } else {
            -((-numerator + denominator / 2) / denominator)
        };
        output[channel] = (i64::from(start[channel]) + delta).clamp(0, 255) as u8;
    }
    output
}
