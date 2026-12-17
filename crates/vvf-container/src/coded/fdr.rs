// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! VVF-FDR-001 P0/P1 (feature `fdr-experimental`; research only):
//! high-bit-depth canonical samples and functional luminance prediction.
//!
//! Nothing here is a VVF format. The production codec's canonical sample
//! is `Rgb = [u8; 3]`; this module is a separate, self-contained research
//! stream (`FDR0`, and `FDRL` for precision layers) so FDR's questions can
//! be priced on the same entropy coder the codec uses (the version 13 range
//! coder and adaptive integer model), without changing any existing file.
//!
//! - **Canonical descriptor:** sample depth 8–16, chroma 4:4:4/4:2:2/4:2:0,
//!   H.273 code points for primaries, transfer and matrix, signal range,
//!   ST 2086 mastering display and CTA-861.3 content light levels. Planes
//!   are code values exactly as given: no matrix or range conversion is
//!   applied, so reconstruction is exact by construction (FDR-R01).
//! - **Representations** (FDR-R02, chosen per 16×16 block and plane): each
//!   predicts a sample as `R + med(neighbours' differences from R)`, the
//!   samples-mode rule, against a reference plane `R`:
//!   0 *spatial* (`R = 0`), 1 *temporal* (`R` = previous frame),
//!   2 *global gain* (`R = Q(g·prev + o)`, one `(g, o)` per frame and
//!   plane), 3 *regional gain* (a `(g, o)` per block). `g` is Q16, the
//!   product rounded `floor((g·p + 2^15) / 2^16)`, all integer, so `Q` is
//!   normative and the residual closes the sample exactly (§5.2).
//! - **Options:** the allowed mode set, a per-block all-zero flag (sparse
//!   correction, FDR-E008), per-plane common trailing-zero removal (so an
//!   up-shifted 8-bit source is not priced as high precision), and
//!   inter-plane residual decorrelation for RGB (identity matrix) 4:4:4.
//! - **Precision layers** (FDR-R05, E009): `FDRL` holds a base stream of
//!   `s >> k` (a complete `FDR0`, decodable alone) and an enhancement
//!   stream coding the low `k` bits against the full-precision prediction
//!   clamped into the interval the base allows.
//! - **Fixtures** (§24): the 256×256, 64-frame linear-light sequence and
//!   its stress variants, generated at any depth from one float model.
//!
//! Every encoder here is checked by decoding; the probe
//! (`examples/fdr_probe.rs`) reports bytes, time and exactness.
use super::*;

/// Block side for mode choice and regional parameters.
pub const BLOCK: usize = 16;
/// Representation modes.
pub const SPATIAL: u8 = 1;
pub const TEMPORAL: u8 = 2;
pub const GLOBAL: u8 = 4;
pub const REGIONAL: u8 = 8;
/// Per-pixel inverse-error blend of spatial and temporal sub-predictions.
pub const BLEND: u8 = 16;
const MODES: usize = 5;
/// Sub-predictions of [`BLEND`].
const SUBS: usize = 5;
/// Energy contexts: residual-magnitude levels by coarse spread levels.
const ENERGY_LEVELS: usize = 12;
const SPREAD_LEVELS: usize = 6;
/// Bias statistics halve at this count.
const BIAS_WINDOW: i64 = 64;
/// Activity buckets: the bit length of the neighbour spread (0..=17).
const BUCKETS: usize = 18;
const GAIN_SHIFT: u32 = 16;
const GAIN_ONE: i64 = 1 << GAIN_SHIFT;
/// Gains are bounded to [0, 16): `g·p` then fits easily in `i64`.
const GAIN_MAX: i64 = 16 << GAIN_SHIFT;
/// Estimated side cost of a regional block's parameters, in bits, for
/// mode choice only.
const REGIONAL_OVERHEAD_BITS: u64 = 24;
const MAGIC: &[u8; 4] = b"FDR0";
const LAYERED_MAGIC: &[u8; 4] = b"FDRL";
const STREAM_VERSION: u8 = 2;
const MAX_DIMENSION: u32 = 16_384;

// ---------------------------------------------------------------------------
// Canonical descriptor (FDR-R01)
// ---------------------------------------------------------------------------

/// Chroma sampling of planes 1 and 2.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromaFormat {
    C444,
    C422,
    C420,
}

impl ChromaFormat {
    fn code(self) -> u8 {
        match self {
            Self::C444 => 0,
            Self::C422 => 1,
            Self::C420 => 2,
        }
    }
    fn from_code(code: u8) -> Result<Self, Error> {
        Ok(match code {
            0 => Self::C444,
            1 => Self::C422,
            2 => Self::C420,
            _ => return Err(Error::Invalid("FDR chroma format")),
        })
    }
    /// Dimensions of `plane` for a `width`×`height` picture.
    pub fn plane_dims(self, width: u32, height: u32, plane: usize) -> (usize, usize) {
        let (w, h) = (width as usize, height as usize);
        if plane == 0 {
            return (w, h);
        }
        match self {
            Self::C444 => (w, h),
            Self::C422 => (w.div_ceil(2), h),
            Self::C420 => (w.div_ceil(2), h.div_ceil(2)),
        }
    }
}

/// Colour primaries (ITU-T H.273 `ColourPrimaries`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primaries {
    Bt709,
    Bt2020,
    P3D65,
}

impl Primaries {
    fn code(self) -> u8 {
        match self {
            Self::Bt709 => 1,
            Self::Bt2020 => 9,
            Self::P3D65 => 12,
        }
    }
    fn from_code(code: u8) -> Result<Self, Error> {
        Ok(match code {
            1 => Self::Bt709,
            9 => Self::Bt2020,
            12 => Self::P3D65,
            _ => return Err(Error::Unsupported("FDR colour primaries")),
        })
    }
}

/// Transfer characteristics (H.273 `TransferCharacteristics`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transfer {
    Bt709,
    Linear,
    /// SMPTE ST 2084.
    Pq,
    /// ARIB STD-B67.
    Hlg,
}

impl Transfer {
    fn code(self) -> u8 {
        match self {
            Self::Bt709 => 1,
            Self::Linear => 8,
            Self::Pq => 16,
            Self::Hlg => 18,
        }
    }
    fn from_code(code: u8) -> Result<Self, Error> {
        Ok(match code {
            1 => Self::Bt709,
            8 => Self::Linear,
            16 => Self::Pq,
            18 => Self::Hlg,
            _ => return Err(Error::Unsupported("FDR transfer characteristics")),
        })
    }
}

/// Matrix coefficients (H.273 `MatrixCoefficients`); `Identity` is RGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MatrixCoefficients {
    Identity,
    Bt709,
    Bt2020Ncl,
}

impl MatrixCoefficients {
    fn code(self) -> u8 {
        match self {
            Self::Identity => 0,
            Self::Bt709 => 1,
            Self::Bt2020Ncl => 9,
        }
    }
    fn from_code(code: u8) -> Result<Self, Error> {
        Ok(match code {
            0 => Self::Identity,
            1 => Self::Bt709,
            9 => Self::Bt2020Ncl,
            _ => return Err(Error::Unsupported("FDR matrix coefficients")),
        })
    }
}

/// SMPTE ST 2086 mastering display colour volume, in its own units:
/// chromaticity in 0.00002, luminance in 0.0001 cd/m².
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MasteringDisplay {
    /// Green, blue, red (x, y), the order of the SEI and of CTA-861.3.
    pub primaries: [[u16; 2]; 3],
    pub white_point: [u16; 2],
    pub max_luminance: u32,
    pub min_luminance: u32,
}

/// CTA-861.3 content light levels, cd/m².
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ContentLight {
    pub max_cll: u16,
    pub max_fall: u16,
}

/// Everything needed to interpret the canonical code values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Descriptor {
    pub depth: u8,
    pub chroma: ChromaFormat,
    pub primaries: Primaries,
    pub transfer: Transfer,
    pub matrix: MatrixCoefficients,
    pub full_range: bool,
    pub mastering: Option<MasteringDisplay>,
    pub content_light: Option<ContentLight>,
}

impl Descriptor {
    /// Linear-light BT.2020 RGB at `depth`, full range, as the §24 fixture.
    pub fn linear_rgb(depth: u8) -> Self {
        Self {
            depth,
            chroma: ChromaFormat::C444,
            primaries: Primaries::Bt2020,
            transfer: Transfer::Linear,
            matrix: MatrixCoefficients::Identity,
            full_range: true,
            mastering: Some(MasteringDisplay {
                primaries: [[8500, 39850], [6550, 2300], [35400, 14600]],
                white_point: [15635, 16450],
                max_luminance: 10_000_000,
                min_luminance: 50,
            }),
            content_light: Some(ContentLight {
                max_cll: 1000,
                max_fall: 400,
            }),
        }
    }

    /// The largest code value.
    pub fn max_value(&self) -> u16 {
        ((1u32 << self.depth) - 1) as u16
    }

    pub fn validate(&self) -> Result<(), Error> {
        if !(8..=16).contains(&self.depth) {
            return Err(Error::Unsupported("FDR sample depth (8 to 16 bits)"));
        }
        if self.matrix == MatrixCoefficients::Identity && self.chroma != ChromaFormat::C444 {
            return Err(Error::Invalid("FDR identity matrix needs 4:4:4"));
        }
        if let Some(m) = self.mastering {
            let chromaticity = m.primaries.iter().flatten().chain(m.white_point.iter());
            if chromaticity.into_iter().any(|&v| v > 50_000) {
                return Err(Error::Invalid("FDR mastering chromaticity"));
            }
            if m.max_luminance <= m.min_luminance || m.max_luminance > 100_000_000 {
                return Err(Error::Invalid("FDR mastering luminance"));
            }
        }
        if let Some(c) = self.content_light {
            if c.max_fall > c.max_cll {
                return Err(Error::Invalid("FDR content light levels"));
            }
        }
        Ok(())
    }

    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[
            self.depth,
            self.chroma.code(),
            self.primaries.code(),
            self.transfer.code(),
            self.matrix.code(),
            u8::from(self.full_range),
            u8::from(self.mastering.is_some()) | u8::from(self.content_light.is_some()) << 1,
        ]);
        if let Some(m) = self.mastering {
            for v in m.primaries.iter().flatten().chain(m.white_point.iter()) {
                out.extend_from_slice(&v.to_le_bytes());
            }
            out.extend_from_slice(&m.max_luminance.to_le_bytes());
            out.extend_from_slice(&m.min_luminance.to_le_bytes());
        }
        if let Some(c) = self.content_light {
            out.extend_from_slice(&c.max_cll.to_le_bytes());
            out.extend_from_slice(&c.max_fall.to_le_bytes());
        }
    }

    fn read(input: &mut Reader<'_>) -> Result<Self, Error> {
        let depth = input.u8()?;
        let chroma = ChromaFormat::from_code(input.u8()?)?;
        let primaries = Primaries::from_code(input.u8()?)?;
        let transfer = Transfer::from_code(input.u8()?)?;
        let matrix = MatrixCoefficients::from_code(input.u8()?)?;
        let full_range = match input.u8()? {
            0 => false,
            1 => true,
            _ => return Err(Error::Invalid("FDR signal range")),
        };
        let flags = input.u8()?;
        if flags & !3 != 0 {
            return Err(Error::Unsupported("FDR descriptor flags"));
        }
        let mastering = if flags & 1 != 0 {
            let mut v = [0u16; 8];
            for value in &mut v {
                *value = input.u16()?;
            }
            Some(MasteringDisplay {
                primaries: [[v[0], v[1]], [v[2], v[3]], [v[4], v[5]]],
                white_point: [v[6], v[7]],
                max_luminance: input.u32()?,
                min_luminance: input.u32()?,
            })
        } else {
            None
        };
        let content_light = if flags & 2 != 0 {
            Some(ContentLight {
                max_cll: input.u16()?,
                max_fall: input.u16()?,
            })
        } else {
            None
        };
        let descriptor = Self {
            depth,
            chroma,
            primaries,
            transfer,
            matrix,
            full_range,
            mastering,
            content_light,
        };
        descriptor.validate()?;
        Ok(descriptor)
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Error> {
        let end = self.at.checked_add(n).ok_or(Error::Invalid("FDR header"))?;
        let slice = self
            .bytes
            .get(self.at..end)
            .ok_or(Error::Invalid("FDR header truncated"))?;
        self.at = end;
        Ok(slice)
    }
    fn u8(&mut self) -> Result<u8, Error> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Error> {
        let b = self.take(2)?;
        Ok(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Result<u32, Error> {
        let b = self.take(4)?;
        Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
}

// ---------------------------------------------------------------------------
// Video
// ---------------------------------------------------------------------------

/// One frame: three planes of code values, row-major.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdrFrame {
    pub planes: [Vec<u16>; 3],
}

/// A canonical high-precision video.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdrVideo {
    pub width: u32,
    pub height: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub descriptor: Descriptor,
    pub frames: Vec<HdrFrame>,
}

fn check_frame(
    descriptor: &Descriptor,
    width: u32,
    height: u32,
    frame: &HdrFrame,
) -> Result<(), Error> {
    let max = descriptor.max_value();
    for (p, plane) in frame.planes.iter().enumerate() {
        let (w, h) = descriptor.chroma.plane_dims(width, height, p);
        if plane.len() != w * h {
            return Err(Error::Invalid("FDR plane size"));
        }
        if plane.iter().any(|&v| v > max) {
            return Err(Error::Invalid("FDR sample exceeds depth"));
        }
    }
    Ok(())
}

fn check_dims(width: u32, height: u32) -> Result<(), Error> {
    if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
        return Err(Error::Limit("FDR dimensions"));
    }
    Ok(())
}

impl HdrVideo {
    pub fn validate(&self) -> Result<(), Error> {
        self.descriptor.validate()?;
        check_dims(self.width, self.height)?;
        for frame in &self.frames {
            check_frame(&self.descriptor, self.width, self.height, frame)?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Options and models
// ---------------------------------------------------------------------------

/// What an encoder may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// Allowed modes, a set of [`SPATIAL`] … [`BLEND`]; spatial is
    /// required.
    pub modes: u8,
    /// Per-block all-zero residual flag.
    pub sparse: bool,
    /// Per-plane common trailing-zero removal.
    pub shift: bool,
    /// Planes 1 and 2 code their residual less plane 0's (RGB 4:4:4 only,
    /// unless `adaptive_decorrelate`).
    pub decorrelate: bool,
    /// The encoder chooses decorrelation per plane and frame and signals
    /// it (any 4:4:4 source).
    pub adaptive_decorrelate: bool,
    /// Residual contexts from the neighbours' coded residual magnitudes
    /// (and plane 0's, for planes 1 and 2) with a coarse spread, instead
    /// of the spread alone.
    pub energy_contexts: bool,
    /// LOCO-I style per-context bias correction of every prediction.
    pub bias: bool,
    /// One residual context set per plane for every mode, instead of one
    /// per mode (with `energy_contexts`, the local statistics already say
    /// how well the prediction is doing).
    pub shared_contexts: bool,
    /// Encoder only: price a few mode sets over the whole frame with the
    /// real adaptive models and plan with the cheapest, instead of trusting
    /// the per-block residual estimate alone.
    pub trial_plans: bool,
}

impl Options {
    /// The P0/P1 coder: none of the noisy-content refinements.
    pub const fn with_modes(modes: u8) -> Self {
        Self {
            modes,
            sparse: false,
            shift: true,
            decorrelate: true,
            adaptive_decorrelate: false,
            energy_contexts: false,
            bias: false,
            shared_contexts: false,
            trial_plans: false,
        }
    }
    /// `modes` with the admitted refinements on (adaptive decorrelation,
    /// energy and shared contexts, trial plans; bias correction measured
    /// worse).
    pub const fn refined(modes: u8) -> Self {
        Self {
            modes,
            sparse: false,
            shift: true,
            decorrelate: true,
            adaptive_decorrelate: true,
            energy_contexts: true,
            bias: false,
            shared_contexts: true,
            trial_plans: true,
        }
    }
    fn bytes(self) -> [u8; 2] {
        [
            self.modes,
            u8::from(self.sparse)
                | u8::from(self.shift) << 1
                | u8::from(self.decorrelate) << 2
                | u8::from(self.adaptive_decorrelate) << 3
                | u8::from(self.energy_contexts) << 4
                | u8::from(self.bias) << 5
                | u8::from(self.shared_contexts) << 6
                | u8::from(self.trial_plans) << 7,
        ]
    }
    fn from_bytes(bytes: [u8; 2]) -> Result<Self, Error> {
        let [modes, flags] = bytes;
        if modes & !31 != 0 || modes & SPATIAL == 0 {
            return Err(Error::Invalid("FDR options"));
        }
        Ok(Self {
            modes,
            sparse: flags & 1 != 0,
            shift: flags & 2 != 0,
            decorrelate: flags & 4 != 0,
            adaptive_decorrelate: flags & 8 != 0,
            energy_contexts: flags & 16 != 0,
            bias: flags & 32 != 0,
            shared_contexts: flags & 64 != 0,
            trial_plans: flags & 128 != 0,
        })
    }
    /// Residual contexts per plane and mode.
    fn local_contexts(self) -> usize {
        if self.energy_contexts {
            ENERGY_LEVELS * SPREAD_LEVELS
        } else {
            BUCKETS
        }
    }
}

/// Per frame and plane: what the encoder chose (and the decoder read).
#[derive(Clone, Debug, Default)]
pub struct PlanePlan {
    pub shift: u32,
    pub global: (i64, i64),
    /// Mode index 0–4 per block.
    pub modes: Vec<u8>,
    pub regional: Vec<(i64, i64)>,
    pub zero: Vec<bool>,
    /// Whether this plane's residual is coded less plane 0's.
    pub decorrelate: bool,
}

/// Counts for reporting.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stats {
    pub mode_blocks: [u64; MODES],
    pub zero_blocks: u64,
    pub shifted_planes: u64,
    pub decorrelated_planes: u64,
}

#[derive(Clone)]
struct Models {
    modes: BitTree,
    zero: Vec<u16>,
    residual: Unsigned,
    /// Per residual context: sum and count of prediction errors.
    bias: Vec<(i64, i64)>,
    decorrelate: [u16; 2],
    params: Unsigned,
    shift: BitTree,
    last_global: [(i64, i64); 3],
    local: usize,
}

impl Models {
    fn new(opts: Options) -> Self {
        let contexts = 3 * MODES * opts.local_contexts();
        Self {
            modes: BitTree::new(3, 3 * (MODES + 1)),
            zero: vec![PROBABILITY_ONE / 2; 3 * MODES],
            residual: Unsigned::new(contexts),
            bias: if opts.bias {
                vec![(0, 0); contexts]
            } else {
                Vec::new()
            },
            decorrelate: [PROBABILITY_ONE / 2; 2],
            params: Unsigned::new(3 * 4),
            shift: BitTree::new(4, 3),
            last_global: [(GAIN_ONE, 0); 3],
            local: opts.local_contexts(),
        }
    }
}

#[inline(always)]
fn fold(r: i64) -> u32 {
    if r >= 0 {
        (r as u32) << 1
    } else {
        ((-r as u32) << 1) - 1
    }
}

#[inline(always)]
fn unfold(z: u32) -> i64 {
    if z & 1 == 0 {
        i64::from(z >> 1)
    } else {
        -i64::from(z >> 1) - 1
    }
}

#[inline(always)]
fn bucket(spread: i64) -> usize {
    (64 - (spread as u64).leading_zeros() as usize).min(BUCKETS - 1)
}

#[inline(always)]
fn apply_gain(gain: (i64, i64), p: u16, max: i64) -> i64 {
    (((gain.0 * i64::from(p) + (1 << (GAIN_SHIFT - 1))) >> GAIN_SHIFT) + gain.1).clamp(0, max)
}

/// The reference value of `mode` at index `i`.
#[inline(always)]
fn reference(mode: u8, prev: &[u16], i: usize, gain: (i64, i64), max: i64) -> i64 {
    match mode {
        0 => 0,
        1 => i64::from(prev[i]),
        _ => apply_gain(gain, prev[i], max),
    }
}

/// The samples-mode prediction at (x, y): reference plus the median of the
/// neighbours' differences from their references, clamped; and the spread
/// of those differences.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn predict(
    cur: &[u16],
    prev: &[u16],
    mode: u8,
    gain: (i64, i64),
    max: i64,
    width: usize,
    x: usize,
    y: usize,
) -> (i64, i64) {
    let i = y * width + x;
    let d = |j: usize| i64::from(cur[j]) - reference(mode, prev, j, gain, max);
    let (a, b, c) = match (x, y) {
        (0, 0) => (0, 0, 0),
        (_, 0) => {
            let a = d(i - 1);
            (a, a, a)
        }
        (0, _) => {
            let b = d(i - width);
            (b, b, b)
        }
        _ => (d(i - 1), d(i - width), d(i - width - 1)),
    };
    let m = i64::from(med(a as i32, b as i32, c as i32));
    let spread = a.max(b).max(c) - a.min(b).min(c);
    let reference = reference(mode, prev, i, gain, max);
    ((reference + m).clamp(0, max), spread)
}

/// Least-squares `cur ≈ g·prev + o` over `indices`, quantised.
fn fit_gain(
    cur: &[u16],
    prev: &[u16],
    indices: impl Iterator<Item = usize>,
    max: i64,
) -> (i64, i64) {
    let (mut n, mut sx, mut sy, mut sxx, mut sxy) = (0f64, 0f64, 0f64, 0f64, 0f64);
    for i in indices {
        let (x, y) = (f64::from(prev[i]), f64::from(cur[i]));
        n += 1.0;
        sx += x;
        sy += y;
        sxx += x * x;
        sxy += x * y;
    }
    if n == 0.0 {
        return (GAIN_ONE, 0);
    }
    let var = sxx - sx * sx / n;
    let g = if var > 1e-9 {
        ((sxy - sx * sy / n) / var).clamp(0.0, 15.99)
    } else {
        1.0
    };
    let gq = (g * GAIN_ONE as f64).round() as i64;
    let o = ((sy - gq as f64 / GAIN_ONE as f64 * sx) / n).round() as i64;
    (gq.clamp(0, GAIN_MAX - 1), o.clamp(-max, max))
}

fn check_gain(gain: (i64, i64), max: i64) -> Result<(), Error> {
    if !(0..GAIN_MAX).contains(&gain.0) || gain.1.abs() > max {
        return Err(Error::Invalid("FDR gain parameters"));
    }
    Ok(())
}

fn code_signed(
    coder: &mut impl Coder,
    model: &mut Unsigned,
    context: usize,
    value: i64,
) -> Result<i64, Error> {
    let z = if value.unsigned_abs() > u64::from(u32::MAX >> 2) {
        return Err(Error::Invalid("FDR parameter range"));
    } else {
        fold(value)
    };
    Ok(unfold(model.code(coder, context, z)?))
}

// ---------------------------------------------------------------------------
// Blended prediction (noisy content)
// ---------------------------------------------------------------------------

/// The causal neighbours left, up, up-left and up-right, with the edge
/// rules of [`predict`] (up-right falls back to up where it is not yet
/// decoded), and their indices.
#[inline(always)]
fn neighbours(cur: &[u16], width: usize, x: usize, y: usize) -> ([i64; 4], [Option<usize>; 4]) {
    let i = y * width + x;
    let at = |j: usize| i64::from(cur[j]);
    let left = (x > 0).then(|| i - 1);
    let up = (y > 0).then(|| i - width);
    let up_left = (x > 0 && y > 0).then(|| i - width - 1);
    // Blocks are coded in raster order, so up-right is decoded only inside
    // the block or from the row above the block.
    let up_right =
        (y > 0 && x + 1 < width && ((x + 1) % BLOCK != 0 || y % BLOCK == 0)).then(|| i - width + 1);
    let a = left.map(at).or(up.map(at)).unwrap_or(0);
    let b = up.map(at).unwrap_or(a);
    let c = up_left.map(at).unwrap_or(b);
    let d = up_right.map(at).unwrap_or(b);
    ([a, b, c, d], [left, up, up_left, up_right])
}

/// Sub-predictions in eighths: the spatial median; `a + (d − c)/2`, the
/// lowest-variance predictor exact on planes; `(a + b)/2`; and, with a
/// previous frame, the (gain-compensated) reference itself and the
/// temporal mode's prediction. Returns how many are valid.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn sub_predictions(
    cur: &[u16],
    prev: Option<&[u16]>,
    gain: (i64, i64),
    max: i64,
    width: usize,
    x: usize,
    y: usize,
    n: &[i64; 4],
) -> ([i64; SUBS], usize) {
    let [a, b, c, d] = *n;
    let mut s = [0i64; SUBS];
    s[0] = 8 * i64::from(med(a as i32, b as i32, c as i32));
    s[1] = 8 * a + 4 * (d - c);
    s[2] = 4 * (a + b);
    let Some(prev) = prev else {
        return (s, 3);
    };
    let i = y * width + x;
    s[3] = 8 * apply_gain(gain, prev[i], max);
    s[4] = 8 * predict(cur, prev, 2, gain, max, width, x, y).0;
    (s, SUBS)
}

/// The inverse-squared-error blend of the sub-predictions, weighted by
/// each one's absolute errors at the causal neighbours (integer, exact).
#[inline(always)]
fn blend(
    s: &[i64; SUBS],
    count: usize,
    errors: &[[u16; SUBS]],
    at: &[Option<usize>; 4],
    max: i64,
) -> i64 {
    let (mut num, mut den) = (0i128, 0i128);
    for k in 0..count {
        let e: u64 = at.iter().flatten().map(|&j| u64::from(errors[j][k])).sum();
        let w = i128::from((1u64 << 40) / (e * e + 64));
        num += w * i128::from(s[k]);
        den += w;
    }
    let eighths = (2 * num + den).div_euclid(2 * den) as i64;
    ((eighths + 4) >> 3).clamp(0, max)
}

/// Records each sub-prediction's absolute error at `i`.
#[inline(always)]
fn record_errors(errors: &mut [[u16; SUBS]], i: usize, value: i64, s: &[i64; SUBS], count: usize) {
    let mut e = [0u16; SUBS];
    for k in 0..count {
        e[k] = (8 * value - s[k]).unsigned_abs().min(u64::from(u16::MAX)) as u16;
    }
    errors[i] = e;
}

/// The residual context within a plane and mode: the bit length of the
/// neighbours' coded residual magnitudes (plane 0's counted twice) by a
/// coarse spread, or the spread alone.
#[inline(always)]
fn local_context(
    opts: Options,
    spread: i64,
    residuals: &[i32],
    at: &[Option<usize>; 4],
    cross: Option<i32>,
) -> usize {
    if !opts.energy_contexts {
        return bucket(spread);
    }
    let energy: u64 = at
        .iter()
        .flatten()
        .map(|&j| u64::from(residuals[j].unsigned_abs()))
        .sum::<u64>()
        + 2 * u64::from(cross.map_or(0, i32::unsigned_abs));
    let e = (64 - energy.leading_zeros() as usize).min(ENERGY_LEVELS - 1);
    e * SPREAD_LEVELS + (bucket(spread) / 3).min(SPREAD_LEVELS - 1)
}

/// The mode a frame may use: blend and spatial alone without a previous
/// frame.
fn usable_modes(opts: Options, has_prev: bool) -> u8 {
    if has_prev {
        opts.modes
    } else {
        opts.modes & (SPATIAL | BLEND)
    }
}

/// The uncorrected prediction of `mode` at (x, y), and the spread of its
/// neighbourhood.
#[inline(always)]
#[allow(clippy::too_many_arguments)]
fn mode_prediction(
    cur: &[u16],
    prev: &[u16],
    mode: u8,
    gain: (i64, i64),
    max: i64,
    width: usize,
    x: usize,
    y: usize,
    blended: Option<i64>,
) -> (i64, i64) {
    match (mode, blended) {
        (4, Some(p)) => {
            let ([a, b, c, _], _) = neighbours(cur, width, x, y);
            (p, a.max(b).max(c) - a.min(b).min(c))
        }
        _ => predict(cur, prev, mode, gain, max, width, x, y),
    }
}

// ---------------------------------------------------------------------------
// Plane coding (one implementation for both directions)
// ---------------------------------------------------------------------------

/// Encoder-side choice of modes and parameters for one plane; returns the
/// estimated residuals of the choice (uncorrected predictions).
fn choose(
    cur: &[u16],
    prev: Option<&[u16]>,
    width: usize,
    height: usize,
    max: i64,
    opts: Options,
    plan: &mut PlanePlan,
) -> Vec<i32> {
    let (bw, bh) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    let usable = usable_modes(opts, prev.is_some());
    plan.modes = vec![0; bw * bh];
    plan.regional = vec![(GAIN_ONE, 0); bw * bh];
    plan.zero = vec![false; bw * bh];
    plan.global = match prev {
        Some(prev) if opts.modes & GLOBAL != 0 => fit_gain(cur, prev, 0..cur.len(), max),
        _ => (GAIN_ONE, 0),
    };
    let empty: &[u16] = &[];
    let prev_plane = prev.unwrap_or(empty);
    // Sub-prediction errors depend only on the samples, so the encoder can
    // compute them for the whole plane first.
    let mut errors = Vec::new();
    if usable & BLEND != 0 {
        errors = vec![[0u16; SUBS]; width * height];
        for y in 0..height {
            for x in 0..width {
                let (n, _) = neighbours(cur, width, x, y);
                let (s, count) = sub_predictions(cur, prev, plan.global, max, width, x, y, &n);
                record_errors(
                    &mut errors,
                    y * width + x,
                    i64::from(cur[y * width + x]),
                    &s,
                    count,
                );
            }
        }
    }
    let mut estimate = vec![0i32; width * height];
    let mut block_residuals = Vec::with_capacity(BLOCK * BLOCK);
    let mut best_residuals = Vec::with_capacity(BLOCK * BLOCK);
    for by in 0..bh {
        for bx in 0..bw {
            let b = by * bw + bx;
            let (x0, y0) = (bx * BLOCK, by * BLOCK);
            let (x1, y1) = ((x0 + BLOCK).min(width), (y0 + BLOCK).min(height));
            let block = || (y0..y1).flat_map(move |y| (x0..x1).map(move |x| y * width + x));
            if usable & REGIONAL != 0 {
                plan.regional[b] = fit_gain(cur, prev_plane, block(), max);
            }
            let mut best = (u64::MAX, 0u8, false);
            for mode in 0..MODES as u8 {
                if usable & (1 << mode) == 0 {
                    continue;
                }
                let gain = if mode == 3 {
                    plan.regional[b]
                } else {
                    plan.global
                };
                let mut cost = if mode == 3 { REGIONAL_OVERHEAD_BITS } else { 0 };
                let mut zero = true;
                block_residuals.clear();
                for y in y0..y1 {
                    for x in x0..x1 {
                        let blended = (mode == 4).then(|| {
                            let (n, at) = neighbours(cur, width, x, y);
                            let (s, count) =
                                sub_predictions(cur, prev, plan.global, max, width, x, y, &n);
                            blend(&s, count, &errors, &at, max)
                        });
                        let (pred, _) =
                            mode_prediction(cur, prev_plane, mode, gain, max, width, x, y, blended);
                        let r = i64::from(cur[y * width + x]) - pred;
                        zero &= r == 0;
                        cost += 2 * u64::from(32 - fold(r).leading_zeros()) + 1;
                        block_residuals.push(r);
                    }
                }
                if zero {
                    cost = 1;
                }
                if cost < best.0 {
                    best = (cost, mode, zero);
                    std::mem::swap(&mut best_residuals, &mut block_residuals);
                }
            }
            plan.modes[b] = best.1;
            plan.zero[b] = best.2 && opts.sparse;
            for (i, r) in block().zip(&best_residuals) {
                estimate[i] = *r as i32;
            }
        }
    }
    estimate
}

/// Codes one plane, already in the working (shifted) domain. `cur` holds
/// the samples when encoding and receives them when decoding; `plan` is
/// read when encoding and filled when decoding. `cross` is plane 0's coded
/// residual (4:4:4 planes 1 and 2), subtracted when `plan.decorrelate`.
#[allow(clippy::too_many_arguments)]
fn code_plane<C: Coder>(
    coder: &mut C,
    models: &mut Models,
    plane: usize,
    width: usize,
    height: usize,
    max: i64,
    prev: Option<&[u16]>,
    cur: &mut [u16],
    plan: &mut PlanePlan,
    opts: Options,
    cross: Option<&[i32]>,
    residuals: &mut Vec<i32>,
    stats: &mut Stats,
) -> Result<(), Error> {
    let (bw, bh) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    if !C::ENCODER {
        plan.modes = vec![0; bw * bh];
        plan.regional = vec![(GAIN_ONE, 0); bw * bh];
        plan.zero = vec![false; bw * bh];
        plan.global = (GAIN_ONE, 0);
    }
    residuals.clear();
    residuals.resize(width * height, 0);
    let empty: &[u16] = &[];
    let prev_plane = prev.unwrap_or(empty);
    let usable = usable_modes(opts, prev.is_some());
    if prev.is_some() && opts.modes & GLOBAL != 0 {
        let last = models.last_global[plane];
        let g = last.0 + code_signed(coder, &mut models.params, plane * 4, plan.global.0 - last.0)?;
        let o = last.1
            + code_signed(
                coder,
                &mut models.params,
                plane * 4 + 1,
                plan.global.1 - last.1,
            )?;
        plan.global = (g, o);
        check_gain(plan.global, max)?;
        models.last_global[plane] = plan.global;
    }
    let mut errors = if usable & BLEND != 0 {
        vec![[0u16; SUBS]; width * height]
    } else {
        Vec::new()
    };
    let mut last_regional = plan.global;
    for by in 0..bh {
        for bx in 0..bw {
            let b = by * bw + bx;
            let mode = if usable.count_ones() > 1 {
                let left = if bx > 0 {
                    usize::from(plan.modes[b - 1])
                } else {
                    MODES
                };
                let mode = models.modes.code(
                    coder,
                    plane * (MODES + 1) + left,
                    u32::from(plan.modes[b]),
                )? as u8;
                if mode as usize >= MODES || usable & (1 << mode) == 0 {
                    return Err(Error::Invalid("FDR block mode not allowed"));
                }
                mode
            } else {
                0
            };
            plan.modes[b] = mode;
            stats.mode_blocks[usize::from(mode)] += 1;
            if mode == 3 {
                let r = plan.regional[b];
                let g = last_regional.0
                    + code_signed(
                        coder,
                        &mut models.params,
                        plane * 4 + 2,
                        r.0 - last_regional.0,
                    )?;
                let o = last_regional.1
                    + code_signed(
                        coder,
                        &mut models.params,
                        plane * 4 + 3,
                        r.1 - last_regional.1,
                    )?;
                plan.regional[b] = (g, o);
                check_gain(plan.regional[b], max)?;
                last_regional = plan.regional[b];
            }
            let zero = if opts.sparse {
                let p = &mut models.zero[plane * MODES + usize::from(mode)];
                coder.bit(p, plan.zero[b])?
            } else {
                false
            };
            plan.zero[b] = zero;
            if zero {
                stats.zero_blocks += 1;
            }
            let gain = if mode == 3 {
                plan.regional[b]
            } else {
                plan.global
            };
            let (x0, y0) = (bx * BLOCK, by * BLOCK);
            for y in y0..(y0 + BLOCK).min(height) {
                for x in x0..(x0 + BLOCK).min(width) {
                    let i = y * width + x;
                    let (n, at) = neighbours(cur, width, x, y);
                    let subs = (!errors.is_empty())
                        .then(|| sub_predictions(cur, prev, plan.global, max, width, x, y, &n));
                    let blended = match subs {
                        Some((s, count)) if mode == 4 => Some(blend(&s, count, &errors, &at, max)),
                        _ => None,
                    };
                    let (base_pred, spread) =
                        mode_prediction(cur, prev_plane, mode, gain, max, width, x, y, blended);
                    let value = if zero {
                        residuals[i] = 0;
                        base_pred
                    } else {
                        let cross_r = cross.map(|c| c[i]);
                        let local = local_context(opts, spread, residuals, &at, cross_r);
                        let set = if opts.shared_contexts {
                            plane * MODES
                        } else {
                            plane * MODES + usize::from(mode)
                        };
                        let context = set * models.local + local;
                        let correction = match models.bias.get(context) {
                            Some(&(sum, count)) if count > 0 => {
                                (2 * sum + count).div_euclid(2 * count)
                            }
                            _ => 0,
                        };
                        let pred = (base_pred + correction).clamp(0, max);
                        let subtract = if plan.decorrelate {
                            i64::from(cross_r.unwrap_or(0))
                        } else {
                            0
                        };
                        let actual = if C::ENCODER {
                            i64::from(cur[i]) - pred - subtract
                        } else {
                            0
                        };
                        let z = models.residual.code(coder, context, fold(actual))?;
                        let r = unfold(z) + subtract;
                        let value = pred + r;
                        if let Some(entry) = models.bias.get_mut(context) {
                            entry.0 += value - base_pred;
                            entry.1 += 1;
                            if entry.1 >= BIAS_WINDOW {
                                entry.0 = entry.0.div_euclid(2);
                                entry.1 /= 2;
                            }
                        }
                        residuals[i] =
                            i32::try_from(r).map_err(|_| Error::Invalid("FDR residual range"))?;
                        value
                    };
                    if !(0..=max).contains(&value) {
                        return Err(Error::Invalid("FDR sample out of range"));
                    }
                    cur[i] = value as u16;
                    if let Some((s, count)) = subs {
                        record_errors(&mut errors, i, value, &s, count);
                    }
                }
            }
        }
    }
    Ok(())
}

fn trailing_shift(plane: &[u16]) -> u32 {
    let all = plane.iter().fold(0u16, |acc, &v| acc | v);
    if all == 0 {
        0
    } else {
        all.trailing_zeros().min(15)
    }
}

/// An encoder that only prices: each bit costs `-log2 p` (1/256 bit) and
/// adapts exactly as the range coder does.
#[derive(Default)]
struct PlanCost {
    cost: u64,
}

impl Coder for PlanCost {
    fn bit(&mut self, probability: &mut u16, bit: bool) -> Result<bool, Error> {
        let p = if bit {
            PROBABILITY_ONE - *probability
        } else {
            *probability
        };
        self.cost += u64::from(BIT_COST[usize::from(p >> 3)]);
        if bit {
            *probability -= *probability >> ADAPT_SHIFT;
        } else {
            *probability += (PROBABILITY_ONE - *probability) >> ADAPT_SHIFT;
        }
        Ok(bit)
    }

    const ENCODER: bool = true;
}

/// The mode sets a trial prices: everything usable, then without blend,
/// spatial with blend, and spatial alone.
fn trial_sets(usable: u8) -> Vec<u8> {
    let mut sets = vec![usable];
    for set in [usable & !BLEND, usable & (SPATIAL | BLEND), SPATIAL] {
        if !sets.contains(&set) {
            sets.push(set);
        }
    }
    sets
}

/// Estimated bits of a residual plane, for the decorrelation choice.
fn estimated_bits(residuals: impl Iterator<Item = i32>) -> u64 {
    residuals
        .map(|r| 2 * u64::from(32 - fold(i64::from(r)).leading_zeros()) + 1)
        .sum()
}

/// Codes one whole frame. When encoding, `frame` holds it; when decoding,
/// it is overwritten.
#[allow(clippy::too_many_arguments)]
fn code_frame<C: Coder>(
    coder: &mut C,
    models: &mut Models,
    descriptor: &Descriptor,
    width: u32,
    height: u32,
    opts: Options,
    prev: Option<&HdrFrame>,
    frame: &mut HdrFrame,
    plans: &mut [PlanePlan; 3],
    stats: &mut Stats,
    plan_modes: Option<u8>,
) -> Result<(), Error> {
    let same_size = descriptor.chroma == ChromaFormat::C444;
    let fixed_cross = opts.decorrelate
        && !opts.adaptive_decorrelate
        && same_size
        && descriptor.matrix == MatrixCoefficients::Identity;
    let adaptive_cross = opts.decorrelate && opts.adaptive_decorrelate && same_size;
    // Plane 0's coded residual, and the encoder's estimate of it.
    let mut plane0 = Vec::new();
    let mut estimate0 = Vec::new();
    let mut scratch = Vec::new();
    #[allow(clippy::needless_range_loop)] // `p` also selects plane dimensions and contexts
    for p in 0..3 {
        let (w, h) = descriptor.chroma.plane_dims(width, height, p);
        let full_max = i64::from(descriptor.max_value());
        let shift = if opts.shift {
            let s = if C::ENCODER {
                trailing_shift(&frame.planes[p])
            } else {
                0
            };
            let s = models.shift.code(coder, p, s)?;
            if s > 15 {
                return Err(Error::Invalid("FDR plane shift"));
            }
            s
        } else {
            0
        };
        if shift > 0 {
            stats.shifted_planes += 1;
        }
        let max = full_max >> shift;
        let prev_w: Option<Vec<u16>> =
            prev.map(|f| f.planes[p].iter().map(|&v| v >> shift).collect());
        let mut cur_w: Vec<u16> = if C::ENCODER {
            frame.planes[p].iter().map(|&v| v >> shift).collect()
        } else {
            vec![0; w * h]
        };
        let plan = &mut plans[p];
        plan.shift = shift;
        let mut estimate = Vec::new();
        if C::ENCODER {
            let decide = |estimate: &[i32]| {
                p > 0
                    && if adaptive_cross {
                        estimated_bits(estimate.iter().zip(&estimate0).map(|(r, r0)| r - r0))
                            < estimated_bits(estimate.iter().copied())
                    } else {
                        fixed_cross
                    }
            };
            let modes = plan_modes.unwrap_or(opts.modes);
            estimate = choose(
                &cur_w,
                prev_w.as_deref(),
                w,
                h,
                max,
                Options { modes, ..opts },
                plan,
            );
            plan.decorrelate = decide(&estimate);
        }
        plan.decorrelate = if p == 0 {
            false
        } else if adaptive_cross {
            coder.bit(
                &mut models.decorrelate[p - 1],
                C::ENCODER && plan.decorrelate,
            )?
        } else {
            fixed_cross
        };
        if plan.decorrelate {
            stats.decorrelated_planes += 1;
        }
        if p == 0 {
            std::mem::swap(&mut plane0, &mut scratch);
            estimate0 = estimate;
        }
        let cross = (same_size && p > 0 && (opts.energy_contexts || plan.decorrelate))
            .then_some(plane0.as_slice());
        code_plane(
            coder,
            models,
            p,
            w,
            h,
            max,
            prev_w.as_deref(),
            &mut cur_w,
            plan,
            opts,
            cross,
            &mut scratch,
            stats,
        )?;
        if p == 0 {
            std::mem::swap(&mut plane0, &mut scratch);
        }
        if !C::ENCODER {
            frame.planes[p] = cur_w.into_iter().map(|v| v << shift).collect();
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Streams
// ---------------------------------------------------------------------------

/// A streaming `FDR0` encoder: holds one previous frame.
pub struct FdrEncoder {
    descriptor: Descriptor,
    width: u32,
    height: u32,
    timebase: (u32, u32),
    opts: Options,
    coder: RangeEncoder,
    models: Models,
    prev: Option<HdrFrame>,
    frames: u32,
    /// The latest frame's plans.
    pub plans: [PlanePlan; 3],
    pub stats: Stats,
}

impl FdrEncoder {
    pub fn new(
        descriptor: Descriptor,
        width: u32,
        height: u32,
        timebase: (u32, u32),
        opts: Options,
    ) -> Result<Self, Error> {
        descriptor.validate()?;
        check_dims(width, height)?;
        Options::from_bytes(opts.bytes())?;
        Ok(Self {
            descriptor,
            width,
            height,
            timebase,
            opts,
            coder: RangeEncoder::new(),
            models: Models::new(opts),
            prev: None,
            frames: 0,
            plans: Default::default(),
            stats: Stats::default(),
        })
    }

    pub fn push(&mut self, frame: &HdrFrame) -> Result<(), Error> {
        check_frame(&self.descriptor, self.width, self.height, frame)?;
        // Trial plans: price each mode set over the whole frame (planes are
        // coupled through decorrelation) and plan with the cheapest.
        let plan_modes = if self.opts.trial_plans {
            let mut best = (u64::MAX, self.opts.modes);
            for set in trial_sets(usable_modes(self.opts, self.prev.is_some())) {
                let mut pricer = PlanCost::default();
                code_frame(
                    &mut pricer,
                    &mut self.models.clone(),
                    &self.descriptor,
                    self.width,
                    self.height,
                    self.opts,
                    self.prev.as_ref(),
                    &mut frame.clone(),
                    &mut self.plans.clone(),
                    &mut Stats::default(),
                    Some(set),
                )?;
                if pricer.cost < best.0 {
                    best = (pricer.cost, set);
                }
            }
            Some(best.1)
        } else {
            None
        };
        let mut working = frame.clone();
        code_frame(
            &mut self.coder,
            &mut self.models,
            &self.descriptor,
            self.width,
            self.height,
            self.opts,
            self.prev.as_ref(),
            &mut working,
            &mut self.plans,
            &mut self.stats,
            plan_modes,
        )?;
        self.prev = Some(working);
        self.frames += 1;
        Ok(())
    }

    pub fn finish(self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(MAGIC);
        out.push(STREAM_VERSION);
        out.extend_from_slice(&self.opts.bytes());
        for v in [
            self.width,
            self.height,
            self.timebase.0,
            self.timebase.1,
            self.frames,
        ] {
            out.extend_from_slice(&v.to_le_bytes());
        }
        self.descriptor.write(&mut out);
        out.extend_from_slice(&self.coder.finish());
        out
    }
}

/// A streaming `FDR0` decoder: holds one frame.
pub struct FdrDecoder<'a> {
    pub descriptor: Descriptor,
    pub width: u32,
    pub height: u32,
    pub timebase: (u32, u32),
    pub frames: u32,
    opts: Options,
    coder: RangeDecoder<'a>,
    models: Models,
    frame: Option<HdrFrame>,
    done: u32,
    pub plans: [PlanePlan; 3],
    stats: Stats,
}

impl<'a> FdrDecoder<'a> {
    pub fn new(bytes: &'a [u8], limits: &Limits) -> Result<Self, Error> {
        let mut input = Reader { bytes, at: 0 };
        if input.take(4)? != MAGIC {
            return Err(Error::Invalid("FDR magic"));
        }
        if input.u8()? != STREAM_VERSION {
            return Err(Error::Unsupported("FDR stream version"));
        }
        let opts = Options::from_bytes([input.u8()?, input.u8()?])?;
        let (width, height) = (input.u32()?, input.u32()?);
        let timebase = (input.u32()?, input.u32()?);
        let frames = input.u32()?;
        check_dims(width, height)?;
        if width as usize > limits.max_width
            || height as usize > limits.max_height
            || frames as usize > limits.max_frames
        {
            return Err(Error::Limit("FDR stream exceeds limits"));
        }
        let descriptor = Descriptor::read(&mut input)?;
        let coder = RangeDecoder::new(&bytes[input.at..])?;
        Ok(Self {
            descriptor,
            width,
            height,
            timebase,
            frames,
            opts,
            coder,
            models: Models::new(opts),
            frame: None,
            done: 0,
            plans: Default::default(),
            stats: Stats::default(),
        })
    }

    /// Decodes the next frame; `None` after the last.
    pub fn next_frame(&mut self) -> Result<Option<&HdrFrame>, Error> {
        if self.done == self.frames {
            return Ok(None);
        }
        let blank = || {
            let planes = std::array::from_fn(|p| {
                let (w, h) = self
                    .descriptor
                    .chroma
                    .plane_dims(self.width, self.height, p);
                vec![0u16; w * h]
            });
            HdrFrame { planes }
        };
        let mut next = blank();
        code_frame(
            &mut self.coder,
            &mut self.models,
            &self.descriptor,
            self.width,
            self.height,
            self.opts,
            self.frame.as_ref(),
            &mut next,
            &mut self.plans,
            &mut self.stats,
            None,
        )?;
        self.frame = Some(next);
        self.done += 1;
        Ok(self.frame.as_ref())
    }

    /// Checks every payload byte was consumed.
    pub fn finish(self) -> Result<(), Error> {
        if self.done != self.frames {
            return Err(Error::Invalid("FDR stream not fully decoded"));
        }
        self.coder.finish()
    }
}

/// Encodes a whole video; returns the stream and the encoder's counts.
pub fn encode(video: &HdrVideo, opts: Options) -> Result<(Vec<u8>, Stats), Error> {
    video.validate()?;
    let mut encoder = FdrEncoder::new(
        video.descriptor,
        video.width,
        video.height,
        (video.timebase_num, video.timebase_den),
        opts,
    )?;
    for frame in &video.frames {
        encoder.push(frame)?;
    }
    let stats = encoder.stats;
    Ok((encoder.finish(), stats))
}

/// Decodes a whole `FDR0` stream.
pub fn decode(bytes: &[u8], limits: &Limits) -> Result<HdrVideo, Error> {
    let mut decoder = FdrDecoder::new(bytes, limits)?;
    let pixels = decoder.width as usize * decoder.height as usize;
    if pixels.saturating_mul(decoder.frames as usize) > limits.max_output_bytes {
        return Err(Error::Limit("FDR decoded size"));
    }
    let mut frames = Vec::new();
    while let Some(frame) = decoder.next_frame()? {
        frames.push(frame.clone());
    }
    let video = HdrVideo {
        width: decoder.width,
        height: decoder.height,
        timebase_num: decoder.timebase.0,
        timebase_den: decoder.timebase.1,
        descriptor: decoder.descriptor,
        frames,
    };
    decoder.finish()?;
    Ok(video)
}

// ---------------------------------------------------------------------------
// Precision layers (FDR-R05)
// ---------------------------------------------------------------------------

/// Enhancement contexts per plane and activity bucket: the prediction
/// below, above, or in a quarter of the base interval.
const ENHANCEMENT_CLASSES: usize = 6;

/// The enhancement layer's gain for a base mode: the gain is scale-free,
/// the offset scales by 2^k.
fn enhancement_gain(plan: &PlanePlan, mode: u8, block: usize, k: u32) -> (i64, i64) {
    let g = if mode == 3 {
        plan.regional[block]
    } else {
        plan.global
    };
    (g.0, g.1 << k)
}

/// Codes the low `k` bits of one plane given the base plane and the base
/// layer's plan.
#[allow(clippy::too_many_arguments)]
fn code_enhancement<C: Coder>(
    coder: &mut C,
    model: &mut Unsigned,
    plane: usize,
    width: usize,
    height: usize,
    k: u32,
    max: i64,
    base: &[u16],
    prev: Option<&[u16]>,
    cur: &mut [u16],
    plan: &PlanePlan,
) -> Result<(), Error> {
    let bw = width.div_ceil(BLOCK);
    let empty: &[u16] = &[];
    let prev_plane = prev.unwrap_or(empty);
    let low_max = (1i64 << k) - 1;
    for y in 0..height {
        for x in 0..width {
            let i = y * width + x;
            let b = (y / BLOCK) * bw + x / BLOCK;
            // Blend blocks refine with the spatial median.
            let mode = match plan.modes[b] {
                4 => 0,
                m if prev.is_some() => m,
                _ => 0,
            };
            let gain = enhancement_gain(plan, mode, b, k);
            let (pred, spread) = predict(cur, prev_plane, mode, gain, max, width, x, y);
            let high = i64::from(base[i]) << k;
            let relative = pred - high;
            let low_pred = relative.clamp(0, low_max);
            // Where the prediction falls against the interval the base
            // allows: below, above, or in one of four quarters.
            let class = if relative < 0 {
                0
            } else if relative > low_max {
                1
            } else {
                2 + ((relative << 2) >> k) as usize
            };
            let actual = if C::ENCODER {
                i64::from(cur[i]) - high - low_pred
            } else {
                0
            };
            let context = (plane * ENHANCEMENT_CLASSES + class) * BUCKETS + bucket(spread);
            let z = model.code(coder, context, fold(actual))?;
            let low = low_pred + unfold(z);
            if !(0..=low_max).contains(&low) {
                return Err(Error::Invalid("FDR enhancement out of range"));
            }
            cur[i] = (high + low) as u16;
        }
    }
    Ok(())
}

fn base_frame(frame: &HdrFrame, k: u32) -> HdrFrame {
    HdrFrame {
        planes: std::array::from_fn(|p| frame.planes[p].iter().map(|&v| v >> k).collect()),
    }
}

/// Sizes of a layered stream.
#[derive(Clone, Copy, Debug, Default)]
pub struct LayeredBytes {
    pub base: usize,
    pub enhancement: usize,
    pub total: usize,
}

/// Encodes `k` low bits as an enhancement over a base of `depth − k` bits.
/// Plane shifting is off in the base (its plans must describe the samples
/// the enhancement refines).
pub fn encode_layered(
    video: &HdrVideo,
    k: u32,
    opts: Options,
) -> Result<(Vec<u8>, LayeredBytes), Error> {
    video.validate()?;
    let depth = u32::from(video.descriptor.depth);
    if k == 0 || depth - k < 8 {
        return Err(Error::Unsupported(
            "FDR layering needs a base of at least 8 bits",
        ));
    }
    let mut base_descriptor = video.descriptor;
    base_descriptor.depth = (depth - k) as u8;
    let base_opts = Options {
        shift: false,
        ..opts
    };
    let mut base = FdrEncoder::new(
        base_descriptor,
        video.width,
        video.height,
        (video.timebase_num, video.timebase_den),
        base_opts,
    )?;
    let mut coder = RangeEncoder::new();
    let mut model = Unsigned::new(3 * ENHANCEMENT_CLASSES * BUCKETS);
    let max = i64::from(video.descriptor.max_value());
    let mut prev: Option<&HdrFrame> = None;
    for frame in &video.frames {
        let low = base_frame(frame, k);
        base.push(&low)?;
        let mut cur = frame.clone();
        for p in 0..3 {
            let (w, h) = video
                .descriptor
                .chroma
                .plane_dims(video.width, video.height, p);
            code_enhancement(
                &mut coder,
                &mut model,
                p,
                w,
                h,
                k,
                max,
                &low.planes[p],
                prev.map(|f| f.planes[p].as_slice()),
                &mut cur.planes[p],
                &base.plans[p],
            )?;
        }
        prev = Some(frame);
    }
    let base_bytes = base.finish();
    let enhancement = coder.finish();
    let mut out = Vec::new();
    out.extend_from_slice(LAYERED_MAGIC);
    out.push(STREAM_VERSION);
    out.push(k as u8);
    out.push(video.descriptor.depth);
    out.extend_from_slice(&(base_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(&base_bytes);
    out.extend_from_slice(&enhancement);
    let sizes = LayeredBytes {
        base: base_bytes.len(),
        enhancement: enhancement.len(),
        total: out.len(),
    };
    Ok((out, sizes))
}

/// Decodes a layered stream: the base alone (its own depth) when
/// `base_only`, else the full-precision video. A base-only decode never
/// reads the enhancement bytes.
pub fn decode_layered(bytes: &[u8], base_only: bool, limits: &Limits) -> Result<HdrVideo, Error> {
    let mut input = Reader { bytes, at: 0 };
    if input.take(4)? != LAYERED_MAGIC {
        return Err(Error::Invalid("FDR layered magic"));
    }
    if input.u8()? != STREAM_VERSION {
        return Err(Error::Unsupported("FDR stream version"));
    }
    let k = u32::from(input.u8()?);
    let depth = input.u8()?;
    let base_len = input.u32()? as usize;
    let base_bytes = input.take(base_len)?;
    let mut base = FdrDecoder::new(base_bytes, limits)?;
    if base.opts.shift || u32::from(base.descriptor.depth) + k != u32::from(depth) || k == 0 {
        return Err(Error::Invalid("FDR layered header"));
    }
    let mut descriptor = base.descriptor;
    descriptor.depth = depth;
    descriptor.validate()?;
    let (width, height) = (base.width, base.height);
    let mut frames = Vec::new();
    let enhancement = &bytes[input.at..];
    let mut coder = if base_only {
        None
    } else {
        Some(RangeDecoder::new(enhancement)?)
    };
    let mut model = Unsigned::new(3 * ENHANCEMENT_CLASSES * BUCKETS);
    let max = i64::from(descriptor.max_value());
    while let Some(low) = base.next_frame()? {
        let Some(coder) = coder.as_mut() else {
            frames.push(low.clone());
            continue;
        };
        let low = low.clone();
        let mut cur = HdrFrame {
            planes: std::array::from_fn(|p| vec![0u16; low.planes[p].len()]),
        };
        let prev: Option<&HdrFrame> = frames.last();
        for p in 0..3 {
            let (w, h) = descriptor.chroma.plane_dims(width, height, p);
            code_enhancement(
                coder,
                &mut model,
                p,
                w,
                h,
                k,
                max,
                &low.planes[p],
                prev.map(|f| f.planes[p].as_slice()),
                &mut cur.planes[p],
                &base.plans[p],
            )?;
        }
        frames.push(cur);
    }
    let timebase = base.timebase;
    base.finish()?;
    if let Some(coder) = coder {
        coder.finish()?;
    }
    Ok(HdrVideo {
        width,
        height,
        timebase_num: timebase.0,
        timebase_den: timebase.1,
        descriptor: if base_only {
            HdrVideo::base_descriptor(descriptor, k)
        } else {
            descriptor
        },
        frames,
    })
}

impl HdrVideo {
    fn base_descriptor(mut descriptor: Descriptor, k: u32) -> Descriptor {
        descriptor.depth -= k as u8;
        descriptor
    }
}

// ---------------------------------------------------------------------------
// Fixtures (§24)
// ---------------------------------------------------------------------------

/// The §24 fixture and its stress variants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixture {
    /// Stable structure, a two-stop global exposure ramp, a pulsing
    /// regional highlight, independent shadow detail, sparse perturbations.
    Base,
    /// Base plus shot and read noise.
    Noise,
    /// A one-stop exposure step at the midpoint and left-half flicker.
    Discontinuous,
    /// A highlight that clips at the peak code value.
    Saturated,
    /// The highlight moves 2 px a frame.
    MovingHighlight,
    /// Every 32×32 block has its own random gain each frame.
    Incoherent,
}

impl Fixture {
    pub const ALL: [Fixture; 6] = [
        Fixture::Base,
        Fixture::Noise,
        Fixture::Discontinuous,
        Fixture::Saturated,
        Fixture::MovingHighlight,
        Fixture::Incoherent,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Fixture::Base => "base",
            Fixture::Noise => "noise",
            Fixture::Discontinuous => "discontinuous",
            Fixture::Saturated => "saturated",
            Fixture::MovingHighlight => "moving-highlight",
            Fixture::Incoherent => "incoherent",
        }
    }
    pub fn parse(name: &str) -> Option<Fixture> {
        Fixture::ALL.into_iter().find(|f| f.name() == name)
    }
}

fn splitmix(mut z: u64) -> u64 {
    z = z.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

fn hash(x: usize, y: usize, t: usize, salt: u64) -> u64 {
    splitmix((x as u64) | (y as u64) << 16 | (t as u64) << 32 | salt << 56)
}

fn unit(h: u64) -> f64 {
    (h >> 11) as f64 / (1u64 << 53) as f64
}

/// Linear light (1.0 = peak code value) of channel `c` at (x, y, t).
#[allow(clippy::too_many_arguments)]
pub fn fixture_light(
    kind: Fixture,
    w: usize,
    h: usize,
    frames: usize,
    x: usize,
    y: usize,
    t: usize,
    c: usize,
) -> f64 {
    let (fx, fy, ft, fc) = (x as f64, y as f64, t as f64, c as f64);
    let (fw, fh) = (w as f64, h as f64);
    // Shadow region: independent dark detail, not exposure-ramped.
    if x < w / 3 && y > 2 * h / 3 {
        let v = 0.004
            + 0.012 * (0.5 + 0.5 * (fx / 5.0 + ft / 3.0 + fc).sin() * (fy / 7.0 - ft / 5.0).cos());
        return noisy(kind, v, x, y, t, c);
    }
    let refl = 0.12
        + 0.22
            * (0.5 + 0.5 * (fx / 9.0 + fc * 1.3).sin())
            * (0.5 + 0.5 * (fy / 13.0 - fc * 0.7).cos())
        + 0.10 * f64::from((((x / 32) + (y / 32)) & 1) as u8);
    let illum = 0.55 + 0.45 * fx / fw;
    let span = (frames.max(2) - 1) as f64;
    let exposure = match kind {
        Fixture::Discontinuous => {
            let step = if t >= frames / 2 { 2.0 } else { 1.0 };
            let flicker = if x < w / 2 && t % 2 == 1 { 1.1 } else { 1.0 };
            0.5 * step * flicker
        }
        Fixture::Incoherent => 0.7 * (0.7 + 0.6 * unit(hash(x / 32, y / 32, t, 7))),
        _ => 0.35 * 4f64.powf(ft / span),
    };
    let (cx, cy) = match kind {
        Fixture::MovingHighlight => ((0.2 * fw + 2.0 * ft) % fw, 0.3 * fh + 0.5 * ft),
        _ => (0.7 * fw, 0.3 * fh),
    };
    let radius = fw / 12.0;
    let amplitude = match kind {
        Fixture::Saturated => 1.2,
        _ => 0.35,
    } * (0.5 + 0.5 * (std::f64::consts::TAU * ft / 32.0).sin());
    let tint = [1.0, 0.95, 0.85][c % 3];
    let d2 = (fx - cx).powi(2) + (fy - cy).powi(2);
    let highlight = amplitude * tint * (-d2 / (2.0 * radius * radius)).exp();
    noisy(kind, refl * illum * exposure + highlight, x, y, t, c)
}

fn noisy(kind: Fixture, v: f64, x: usize, y: usize, t: usize, c: usize) -> f64 {
    if kind != Fixture::Noise {
        return v;
    }
    let u1 = unit(hash(x, y, t, 11 + c as u64)).max(1e-12);
    let u2 = unit(hash(x, y, t, 23 + c as u64));
    let gauss = (-2.0 * u1.ln()).sqrt() * (std::f64::consts::TAU * u2).cos();
    v + gauss * (v / 20_000.0 + 1e-8).sqrt()
}

/// Frame `t` of a fixture at `depth`, quantised, with sparse perturbations.
pub fn fixture_frame(
    kind: Fixture,
    w: usize,
    h: usize,
    frames: usize,
    depth: u8,
    t: usize,
) -> HdrFrame {
    let max = (1i64 << depth) - 1;
    let planes = std::array::from_fn(|c| {
        let mut plane = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let light = fixture_light(kind, w, h, frames, x, y, t, c);
                let mut q = (light * max as f64).round() as i64;
                let hv = hash(x, y, t, 3 + c as u64);
                if hv % 509 == 0 {
                    q += ((hv >> 16) % 17) as i64 - 8;
                }
                plane.push(q.clamp(0, max) as u16);
            }
        }
        plane
    });
    HdrFrame { planes }
}

/// A whole fixture video.
pub fn fixture(kind: Fixture, w: usize, h: usize, frames: usize, depth: u8) -> HdrVideo {
    HdrVideo {
        width: w as u32,
        height: h as u32,
        timebase_num: 1,
        timebase_den: 24,
        descriptor: Descriptor::linear_rgb(depth),
        frames: (0..frames)
            .map(|t| fixture_frame(kind, w, h, frames, depth, t))
            .collect(),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn presets() -> Vec<Options> {
        let mut out = vec![
            Options::with_modes(SPATIAL),
            Options::with_modes(SPATIAL | TEMPORAL),
            Options::with_modes(SPATIAL | TEMPORAL | GLOBAL),
            Options::with_modes(SPATIAL | TEMPORAL | REGIONAL),
            Options::with_modes(SPATIAL | TEMPORAL | GLOBAL | REGIONAL),
        ];
        let mut sparse = Options::with_modes(15);
        sparse.sparse = true;
        out.push(sparse);
        let mut plain = Options::with_modes(15);
        plain.shift = false;
        plain.decorrelate = false;
        out.push(plain);
        out.push(Options::refined(SPATIAL));
        out.push(Options::refined(SPATIAL | BLEND));
        out.push(Options::refined(31));
        let mut refined_sparse = Options::refined(31);
        refined_sparse.sparse = true;
        out.push(refined_sparse);
        for flag in 0..3 {
            let mut one = Options::with_modes(SPATIAL | TEMPORAL | BLEND);
            match flag {
                0 => one.adaptive_decorrelate = true,
                1 => one.energy_contexts = true,
                _ => one.bias = true,
            }
            out.push(one);
        }
        out
    }

    fn small(kind: Fixture, depth: u8, chroma: ChromaFormat) -> HdrVideo {
        let (w, h, n) = (37, 29, 5);
        let mut video = fixture(kind, w, h, n, depth);
        video.descriptor.chroma = chroma;
        if chroma != ChromaFormat::C444 {
            video.descriptor.matrix = MatrixCoefficients::Bt2020Ncl;
            video.descriptor.transfer = Transfer::Pq;
            for frame in &mut video.frames {
                for p in 1..3 {
                    let (pw, ph) = chroma.plane_dims(w as u32, h as u32, p);
                    let full = &frame.planes[p];
                    frame.planes[p] = (0..ph)
                        .flat_map(|y| (0..pw).map(move |x| (y, x)))
                        .map(|(y, x)| full[(y * h / ph).min(h - 1) * w + (x * w / pw).min(w - 1)])
                        .collect();
                }
            }
        }
        video
    }

    /// FDR-E001–E003: exact round trips of every depth, chroma format and
    /// option preset, descriptor included.
    #[test]
    fn exact_round_trips() {
        let limits = Limits::default();
        for depth in [8u8, 10, 12, 16] {
            for chroma in [ChromaFormat::C444, ChromaFormat::C422, ChromaFormat::C420] {
                for kind in [Fixture::Base, Fixture::Noise, Fixture::Incoherent] {
                    let video = small(kind, depth, chroma);
                    for opts in presets() {
                        let (bytes, _) = encode(&video, opts).unwrap();
                        let back = decode(&bytes, &limits).unwrap();
                        assert_eq!(back, video, "depth {depth} {chroma:?} {kind:?} {opts:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn upshifted_source_is_priced_at_its_real_precision() {
        let eight = fixture(Fixture::Base, 32, 32, 4, 8);
        let mut sixteen = eight.clone();
        sixteen.descriptor.depth = 16;
        for frame in &mut sixteen.frames {
            for plane in &mut frame.planes {
                for v in plane.iter_mut() {
                    *v <<= 8;
                }
            }
        }
        let opts = Options::with_modes(15);
        let (a, _) = encode(&eight, opts).unwrap();
        let (b, stats) = encode(&sixteen, opts).unwrap();
        assert_eq!(stats.shifted_planes, 12);
        assert!(b.len() <= a.len() + 16, "{} vs {}", b.len(), a.len());
        assert_eq!(decode(&b, &Limits::default()).unwrap(), sixteen);
    }

    #[test]
    fn layered_round_trip_and_base_only() {
        let limits = Limits::default();
        for (depth, k) in [(10u8, 2u32), (12, 4), (16, 8), (16, 4)] {
            let video = fixture(Fixture::Base, 33, 21, 4, depth);
            for opts in presets() {
                let (bytes, sizes) = encode_layered(&video, k, opts).unwrap();
                assert_eq!(sizes.total, bytes.len());
                assert_eq!(decode_layered(&bytes, false, &limits).unwrap(), video);
                let base = decode_layered(&bytes, true, &limits).unwrap();
                assert_eq!(base.descriptor.depth, depth - k as u8);
                for (b, f) in base.frames.iter().zip(&video.frames) {
                    assert_eq!(*b, base_frame(f, k));
                }
            }
        }
    }

    #[test]
    fn descriptor_rejections() {
        let mut d = Descriptor::linear_rgb(10);
        d.write(&mut Vec::new());
        for depth in [7u8, 17] {
            d.depth = depth;
            assert!(d.validate().is_err());
        }
        d.depth = 10;
        d.chroma = ChromaFormat::C420;
        assert!(d.validate().is_err(), "identity matrix needs 4:4:4");
        let mut bytes = Vec::new();
        let good = Descriptor::linear_rgb(12);
        good.write(&mut bytes);
        assert_eq!(
            Descriptor::read(&mut Reader {
                bytes: &bytes,
                at: 0
            })
            .unwrap(),
            good
        );
        for (at, value) in [(2usize, 3u8), (3, 99), (4, 5), (5, 2), (6, 4)] {
            let mut bad = bytes.clone();
            bad[at] = value;
            assert!(
                Descriptor::read(&mut Reader { bytes: &bad, at: 0 }).is_err(),
                "byte {at}"
            );
        }
    }

    /// Malformed streams fail with errors, never panics.
    #[test]
    fn malformed_streams() {
        let limits = Limits::default();
        let video = fixture(Fixture::Base, 24, 18, 3, 10);
        let (bytes, _) = encode(&video, Options::with_modes(15)).unwrap();
        for cut in [0, 3, 10, 30, bytes.len() / 2, bytes.len() - 1] {
            assert!(decode(&bytes[..cut], &limits).is_err(), "cut {cut}");
        }
        let mut state = 1u64;
        for _ in 0..300 {
            state = splitmix(state);
            let mut bad = bytes.clone();
            let at = (state as usize) % bad.len();
            bad[at] ^= 1 << (state >> 60) as u8 % 8;
            let _ = decode(&bad, &limits);
        }
        let (layered, _) = encode_layered(&video, 2, Options::with_modes(15)).unwrap();
        for cut in [5, 12, layered.len() - 1] {
            assert!(decode_layered(&layered[..cut], false, &limits).is_err());
        }
    }

    #[test]
    fn gain_reference_is_integer_exact() {
        assert_eq!(apply_gain((GAIN_ONE, 0), 1023, 1023), 1023);
        assert_eq!(apply_gain((GAIN_ONE * 2, -5), 100, 1023), 195);
        assert_eq!(apply_gain((GAIN_ONE / 2, 0), 3, 1023), 2);
        assert_eq!(apply_gain((GAIN_MAX - 1, 0), 65535, 65535), 65535);
        assert!(check_gain((GAIN_MAX, 0), 1023).is_err());
        assert!(check_gain((GAIN_ONE, 1024), 1023).is_err());
    }
}
