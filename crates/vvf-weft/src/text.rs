//! WEFT-S: the human-readable form of WEFT-I, for diagnostics, fixtures and
//! bug reports. Never parsed during playback. Grammar: `docs/weft/language-specification.md`.
//!
//! ```text
//! weft 0.1
//! domain <width> <height> <frames>
//! fill      <x> <y> <w> <h> <start> <end> <values>
//! ramp      <x> <y> <w> <h> <start> <end> <den> <values> <values>
//! piecewise <x> <y> <w> <h> <start> <end> <k> <tick>×k <values>×k
//! sample    <x> <y> <w> <h> <start> <end> <r g b>×(w·h·(end−start))
//! values := "u" <r> <g> <b> | "p" <r g b>×(w·h)
//! ```
//! `#` starts a comment. Spans are half-open.

use crate::ir::{Domain, Op, Payload, Programme, Rect, Rgb, Rwu, Span};
use crate::validate::{validate, Error, Limits, Valid};
use std::fmt::Write as _;

pub const VERSION: &str = "0.1";

fn values(out: &mut String, p: &Payload) {
    match p {
        Payload::Uniform([r, g, b]) => {
            let _ = write!(out, " u {r} {g} {b}");
        }
        Payload::PerPixel(v) => {
            out.push_str(" p");
            for [r, g, b] in v {
                let _ = write!(out, " {r} {g} {b}");
            }
        }
    }
}

pub fn print(programme: &Programme) -> String {
    let d = programme.domain;
    let mut out = format!(
        "weft {VERSION}\ndomain {} {} {}\n",
        d.width, d.height, d.frames
    );
    for rwu in &programme.rwus {
        let (r, s) = (rwu.region, rwu.span);
        let _ = write!(
            out,
            "{} {} {} {} {} {} {}",
            rwu.op.name(),
            r.x,
            r.y,
            r.width,
            r.height,
            s.start,
            s.end
        );
        match &rwu.op {
            Op::Fill { value } => values(&mut out, value),
            Op::Ramp { from, to, den } => {
                let _ = write!(out, " {den}");
                values(&mut out, from);
                values(&mut out, to);
            }
            Op::Piecewise { ticks, knots } => {
                let _ = write!(out, " {}", ticks.len());
                for t in ticks {
                    let _ = write!(out, " {t}");
                }
                for k in knots {
                    values(&mut out, k);
                }
            }
            Op::Sample { samples } => {
                for [r, g, b] in samples {
                    let _ = write!(out, " {r} {g} {b}");
                }
            }
        }
        out.push('\n');
    }
    out
}

struct Tokens<'a> {
    it: std::str::SplitWhitespace<'a>,
}

impl<'a> Tokens<'a> {
    fn word(&mut self) -> Result<&'a str, Error> {
        self.it
            .next()
            .ok_or(Error::Invalid("unexpected end of line"))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        self.word()?
            .parse()
            .map_err(|_| Error::Invalid("expected an unsigned integer"))
    }
    fn rgb(&mut self) -> Result<Rgb, Error> {
        let mut c = [0u8; 3];
        for v in &mut c {
            *v = self
                .word()?
                .parse()
                .map_err(|_| Error::Invalid("expected a channel value 0..=255"))?;
        }
        Ok(c)
    }
    fn rgbs(&mut self, n: usize, budget: &mut usize) -> Result<Vec<Rgb>, Error> {
        let bytes = n.checked_mul(3).ok_or(Error::Limit("payload"))?;
        if bytes > *budget {
            return Err(Error::Limit("payload bytes"));
        }
        *budget -= bytes;
        let mut v = Vec::with_capacity(n.min(1 << 16));
        for _ in 0..n {
            v.push(self.rgb()?);
        }
        Ok(v)
    }
    fn values(&mut self, area: usize, budget: &mut usize) -> Result<Payload, Error> {
        match self.word()? {
            "u" => Ok(Payload::Uniform(self.rgb()?)),
            "p" => Ok(Payload::PerPixel(self.rgbs(area, budget)?)),
            _ => Err(Error::Invalid("expected values: u or p")),
        }
    }
    fn end(&mut self) -> Result<(), Error> {
        match self.it.next() {
            None => Ok(()),
            Some(_) => Err(Error::Invalid("trailing tokens")),
        }
    }
}

/// Parse and validate WEFT-S.
pub fn parse(source: &str, limits: &Limits) -> Result<Valid, Error> {
    let mut lines = source
        .lines()
        .map(|l| l.split('#').next().unwrap_or("").trim())
        .filter(|l| !l.is_empty());
    match lines.next() {
        Some(l) if l == format!("weft {VERSION}") => {}
        Some(l) if l.starts_with("weft ") => {
            return Err(Error::Invalid("unsupported WEFT-S version"))
        }
        _ => return Err(Error::Invalid("missing weft header")),
    }
    let mut t = Tokens {
        it: lines
            .next()
            .ok_or(Error::Invalid("missing domain"))?
            .split_whitespace(),
    };
    if t.word()? != "domain" {
        return Err(Error::Invalid("missing domain"));
    }
    let domain = Domain {
        width: t.u32()?,
        height: t.u32()?,
        frames: t.u32()?,
    };
    t.end()?;
    let mut budget = limits.max_payload_bytes;
    let mut rwus = Vec::new();
    for line in lines {
        if rwus.len() >= limits.max_rwus {
            return Err(Error::Limit("rwu count"));
        }
        let mut t = Tokens {
            it: line.split_whitespace(),
        };
        let name = t.word()?;
        let region = Rect {
            x: t.u32()?,
            y: t.u32()?,
            width: t.u32()?,
            height: t.u32()?,
        };
        let span = Span::new(t.u32()?, t.u32()?);
        let area = region.area();
        let op = match name {
            "fill" => Op::Fill {
                value: t.values(area, &mut budget)?,
            },
            "ramp" => {
                let den = t.u32()?;
                Op::Ramp {
                    from: t.values(area, &mut budget)?,
                    to: t.values(area, &mut budget)?,
                    den,
                }
            }
            "piecewise" => {
                let k = t.u32()? as usize;
                if k > limits.max_knots || k > line.len() {
                    return Err(Error::Limit("knots"));
                }
                let ticks = (0..k).map(|_| t.u32()).collect::<Result<Vec<_>, _>>()?;
                let knots = (0..k)
                    .map(|_| t.values(area, &mut budget))
                    .collect::<Result<Vec<_>, _>>()?;
                Op::Piecewise { ticks, knots }
            }
            "sample" => {
                let n = area
                    .checked_mul(span.len() as usize)
                    .ok_or(Error::Limit("samples"))?;
                Op::Sample {
                    samples: t.rgbs(n, &mut budget)?,
                }
            }
            _ => return Err(Error::Invalid("unknown instruction")),
        };
        t.end()?;
        rwus.push(Rwu { region, span, op });
    }
    validate(Programme { domain, rwus }, limits)
}
