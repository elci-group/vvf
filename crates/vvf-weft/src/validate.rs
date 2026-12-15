//! Validation of untrusted WEFT-I and its resource contract.
//!
//! A programme is accepted only if every RWU is well formed, lies inside the
//! domain, and the RWUs together cover every (pixel, tick) cell exactly once.
//! Exclusive coverage is what lets RWUs run in any order or concurrently,
//! and it rules out uninitialised reads and ambiguous overlapping writes.

use crate::ir::{Domain, Op, Payload, Programme};
use std::fmt;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// Malformed programme: rejected, never routed to another executor.
    Invalid(&'static str),
    /// A resource bound was exceeded: may be retried with a lower-memory
    /// executor or larger limits.
    Limit(&'static str),
    /// The source construct is outside the admitted subset: fall back.
    NotLiftable(&'static str),
    /// Error from the VVF baseline.
    Vvf(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(s) => write!(f, "invalid WEFT programme: {s}"),
            Self::Limit(s) => write!(f, "WEFT resource limit: {s}"),
            Self::NotLiftable(s) => write!(f, "not liftable to WEFT: {s}"),
            Self::Vvf(s) => write!(f, "VVF: {s}"),
        }
    }
}
impl std::error::Error for Error {}

/// Hard bounds. Untrusted programmes cannot raise them.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub max_width: u32,
    pub max_height: u32,
    pub max_frames: u32,
    pub max_rwus: usize,
    /// Σ over RWUs of region area: the (pixel, RWU) incidences validation sorts.
    pub max_incidences: usize,
    pub max_payload_bytes: usize,
    pub max_knots: usize,
    /// Output plus executor scratch, in bytes.
    pub max_output_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_width: 8192,
            max_height: 8192,
            max_frames: 65_536,
            max_rwus: 64 << 20,
            max_incidences: 64 << 20,
            max_payload_bytes: 1 << 30,
            max_knots: 64 << 20,
            max_output_bytes: 2 << 30,
        }
    }
}

/// Totals derived by validation; the hard part of the resource contract.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Shape {
    pub rwus: usize,
    pub incidences: usize,
    pub payload_bytes: usize,
    pub knots: usize,
}

/// A programme validation has accepted. Executors take only this.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Valid {
    programme: Programme,
    shape: Shape,
}

impl Valid {
    pub fn programme(&self) -> &Programme {
        &self.programme
    }
    pub fn domain(&self) -> Domain {
        self.programme.domain
    }
    pub fn shape(&self) -> Shape {
        self.shape
    }
    pub fn into_programme(self) -> Programme {
        self.programme
    }
    /// For compiler-internal fragments of an already validated programme.
    pub(crate) fn trusted(programme: Programme) -> Self {
        Self {
            programme,
            shape: Shape::default(),
        }
    }
}

fn add(a: usize, b: usize, what: &'static str) -> Result<usize, Error> {
    a.checked_add(b).ok_or(Error::Limit(what))
}

fn bound(value: usize, limit: usize, what: &'static str) -> Result<(), Error> {
    if value > limit {
        Err(Error::Limit(what))
    } else {
        Ok(())
    }
}

fn payload(p: &Payload, area: usize) -> Result<(), Error> {
    match p {
        Payload::Uniform(_) => Ok(()),
        Payload::PerPixel(values) if values.len() == area => Ok(()),
        Payload::PerPixel(_) => Err(Error::Invalid("payload length differs from region area")),
    }
}

pub fn validate(programme: Programme, limits: &Limits) -> Result<Valid, Error> {
    let domain = programme.domain;
    if domain.width == 0 || domain.height == 0 || domain.frames == 0 {
        return Err(Error::Invalid("empty domain"));
    }
    if domain.width > limits.max_width || domain.height > limits.max_height {
        return Err(Error::Limit("domain dimensions"));
    }
    if domain.frames > limits.max_frames {
        return Err(Error::Limit("domain frames"));
    }
    bound(programme.rwus.len(), limits.max_rwus, "rwu count")?;

    let mut shape = Shape {
        rwus: programme.rwus.len(),
        ..Shape::default()
    };
    for rwu in &programme.rwus {
        let r = rwu.region;
        if r.width == 0 || r.height == 0 {
            return Err(Error::Invalid("empty region"));
        }
        let right =
            r.x.checked_add(r.width)
                .ok_or(Error::Invalid("region overflow"))?;
        let bottom =
            r.y.checked_add(r.height)
                .ok_or(Error::Invalid("region overflow"))?;
        if right > domain.width || bottom > domain.height {
            return Err(Error::Invalid("region outside domain"));
        }
        if rwu.span.is_empty() || rwu.span.end > domain.frames {
            return Err(Error::Invalid("span empty or outside domain"));
        }
        let area = r.area();
        let len = rwu.span.len();
        shape.incidences = add(shape.incidences, area, "incidences")?;
        bound(shape.incidences, limits.max_incidences, "incidences")?;
        match &rwu.op {
            Op::Fill { value } => payload(value, area)?,
            Op::Ramp { from, to, den } => {
                payload(from, area)?;
                payload(to, area)?;
                if *den == 0 || len - 1 > *den {
                    return Err(Error::Invalid("ramp denominator"));
                }
            }
            Op::Piecewise { ticks, knots } => {
                shape.knots = add(shape.knots, ticks.len(), "knots")?;
                bound(shape.knots, limits.max_knots, "knots")?;
                if ticks.len() < 2
                    || ticks.len() != knots.len()
                    || ticks[0] != 0
                    || ticks[ticks.len() - 1] != len - 1
                    || ticks.windows(2).any(|w| w[0] >= w[1])
                {
                    return Err(Error::Invalid("piecewise knot topology"));
                }
                for knot in knots {
                    payload(knot, area)?;
                }
            }
            Op::Sample { samples } => {
                let expected = area
                    .checked_mul(len as usize)
                    .ok_or(Error::Limit("samples"))?;
                if samples.len() != expected {
                    return Err(Error::Invalid("sample count differs from region × span"));
                }
            }
        }
        shape.payload_bytes = add(shape.payload_bytes, rwu.op.payload_bytes(), "payload")?;
        bound(
            shape.payload_bytes,
            limits.max_payload_bytes,
            "payload bytes",
        )?;
    }

    // Exclusive coverage: every pixel's spans must tile [0, frames).
    let pixels = domain.pixels();
    let mut cells: Vec<(u32, u32, u32)> = Vec::new();
    cells
        .try_reserve_exact(shape.incidences)
        .map_err(|_| Error::Limit("coverage allocation"))?;
    for rwu in &programme.rwus {
        let r = rwu.region;
        for y in r.y..r.y + r.height {
            let row = y as usize * domain.width as usize;
            for x in r.x..r.x + r.width {
                cells.push(((row + x as usize) as u32, rwu.span.start, rwu.span.end));
            }
        }
    }
    cells.sort_unstable();
    let mut next_pixel = 0usize;
    let mut cursor = 0u32;
    for (pixel, start, end) in cells {
        let pixel = pixel as usize;
        if pixel != next_pixel {
            if pixel != next_pixel + 1 || cursor != domain.frames {
                return Err(Error::Invalid("coverage gap or overlap"));
            }
            next_pixel = pixel;
            cursor = 0;
        }
        if start != cursor {
            return Err(Error::Invalid("coverage gap or overlap"));
        }
        cursor = end;
    }
    if next_pixel + 1 != pixels || cursor != domain.frames {
        return Err(Error::Invalid("coverage gap or overlap"));
    }
    Ok(Valid { programme, shape })
}
