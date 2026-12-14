use serde::{Deserialize, Serialize};
use vvf_core::{Error, Gate, GateKind, Limits, Programme, Rgb};
use vvf_decoder::Decoder;

pub const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
pub const MAX_PIXELS: usize = 256 * 256 * 16;
pub const MAX_INSTRUCTIONS: usize = 65_536;

/// P0 field-only synthetic task, never a native samples brick or private media.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Task {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    /// One canonical temporal gate per spatial pixel, row-major.
    pub gates: Vec<GateSpec>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum GateSpec {
    Constant { rgb: Rgb },
    Linear { first: Rgb, last: Rgb },
    Raw { samples: Vec<Rgb> },
}

impl Task {
    pub fn pixels(&self) -> Result<usize, Error> {
        let n = (self.width as usize)
            .checked_mul(self.height as usize)
            .and_then(|v| v.checked_mul(self.frames as usize))
            .ok_or(Error::Limit("GBR dimensions overflow"))?;
        if self.id.is_empty()
            || self.id.len() > 128
            || self.width == 0
            || self.height == 0
            || self.width > 1024
            || self.height > 1024
            || self.frames == 0
            || self.frames > 16
            || n > MAX_PIXELS
            || self.gates.len() != n / self.frames as usize
        {
            return Err(Error::Invalid("GBR task shape or identity"));
        }
        Ok(n)
    }

    pub fn oracle(&self) -> Result<Vec<Rgb>, Error> {
        self.pixels()?;
        let pixels = self
            .gates
            .iter()
            .map(|spec| {
                let (reference, kind) = match spec {
                    GateSpec::Constant { rgb } => (*rgb, GateKind::Constant),
                    GateSpec::Linear { first, last } => (*first, GateKind::Linear { end: *last }),
                    GateSpec::Raw { samples } => (
                        *samples.first().unwrap_or(&[0; 3]),
                        GateKind::Raw {
                            samples: samples.clone(),
                        },
                    ),
                };
                vec![Gate {
                    start: 0,
                    end: self.frames,
                    reference,
                    kind,
                }]
            })
            .collect();
        let decoder = Decoder::new(
            Programme {
                width: self.width,
                height: self.height,
                frame_count: self.frames,
                timebase_num: 1,
                timebase_den: 24,
                pixels,
            },
            Limits::default(),
        )?;
        let mut result = Vec::with_capacity(self.pixels()?);
        for t in 0..self.frames {
            result.extend(decoder.decode_frame(t)?);
        }
        Ok(result)
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Candidate {
    pub task_id: String,
    pub width: u32,
    pub height: u32,
    pub frames: u32,
    pub result: Representation,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Representation {
    R0 {
        pixels: Vec<Rgb>,
    },
    R1 {
        instructions: Vec<Instruction>,
    },
    /// Base is supplied independently by the caller, never by the model.
    R3 {
        corrections: Vec<Correction>,
    },
}

/// GBR-P0-IR1: a bounded straight-line research IR. WEFT compatibility unqualified.
#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Instruction {
    Span {
        count: usize,
        rgb: Rgb,
    },
    /// rgb[i] = first + i * step, checked i64 arithmetic, no clipping/wrapping.
    Ramp {
        count: usize,
        first: Rgb,
        step: [i16; 3],
    },
    /// Copies an already produced, non-overlapping range in flattened output.
    Copy {
        start: usize,
        count: usize,
    },
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Correction {
    pub index: usize,
    pub delta: [i16; 3],
}

pub fn parse_candidate(bytes: &[u8]) -> Result<Candidate, Error> {
    if bytes.len() > MAX_RESPONSE_BYTES {
        return Err(Error::Limit("GBR response bytes"));
    }
    serde_json::from_slice(bytes).map_err(|_| Error::Invalid("GBR candidate JSON"))
}
