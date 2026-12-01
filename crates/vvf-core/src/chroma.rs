// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Exact chromatic primitives over RGB8 code values; no implicit colour conversion.
use crate::{Error, Rgb};

/// Axis-aligned bounded colour space: per-channel inclusive observed ranges
/// (DCSS contraction). Channels whose range is a single value transmit zero
/// bits; every other channel transmits a one-byte residual.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourSpace {
    min: Rgb,
    max: Rgb,
}

impl ColourSpace {
    pub fn new(min: Rgb, max: Rgb) -> Result<Self, Error> {
        if (0..3).any(|c| min[c] > max[c]) {
            return Err(Error::Invalid("colour space bounds"));
        }
        Ok(Self { min, max })
    }

    pub fn min(&self) -> Rgb {
        self.min
    }

    pub fn max(&self) -> Rgb {
        self.max
    }

    /// Channels with a single persistent value contract to zero bits.
    pub fn constants(&self) -> [bool; 3] {
        std::array::from_fn(|c| self.min[c] == self.max[c])
    }

    /// Transmitted bytes per colour triple in this space.
    pub fn residual_bytes(&self) -> usize {
        self.constants().iter().filter(|&&c| !c).count()
    }

    /// Per-channel residuals for non-constant channels; constant channels are
    /// omitted on the wire. Out-of-space colours are errors, never clamped.
    pub fn contract(&self, rgb: Rgb) -> Result<Rgb, Error> {
        let mut residual = [0; 3];
        for c in 0..3 {
            if rgb[c] < self.min[c] || rgb[c] > self.max[c] {
                return Err(Error::Invalid("colour outside scene colour space"));
            }
            residual[c] = rgb[c] - self.min[c];
        }
        Ok(residual)
    }

    /// Inverse of [`Self::contract`]: exact reconstruction by construction.
    pub fn expand(&self, residual: Rgb) -> Result<Rgb, Error> {
        let mut rgb = [0; 3];
        for c in 0..3 {
            let span = u16::from(self.max[c]) - u16::from(self.min[c]);
            if u16::from(residual[c]) > span && !self.constants()[c] {
                return Err(Error::Invalid("colour residual outside space"));
            }
            rgb[c] = self.min[c].saturating_add(if self.constants()[c] { 0 } else { residual[c] });
        }
        Ok(rgb)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromaticLine {
    baseline: Rgb,
    direction: [i16; 3],
}

fn gcd(mut a: i16, mut b: i16) -> i16 {
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a.abs()
}

impl ChromaticLine {
    /// Directions are primitive integer vectors with a positive first nonzero
    /// component. Scalars are unsigned bytes; out-of-gamut values are errors.
    pub fn new(baseline: Rgb, direction: [i16; 3]) -> Result<Self, Error> {
        if direction.iter().any(|d| !(-255..=255).contains(d))
            || direction.iter().copied().fold(0, gcd) != 1
            || !direction.iter().find(|&&d| d != 0).is_some_and(|&d| d > 0)
        {
            return Err(Error::Invalid("chromatic direction"));
        }
        Ok(Self {
            baseline,
            direction,
        })
    }

    pub fn baseline(self) -> Rgb {
        self.baseline
    }

    pub fn direction(self) -> [i16; 3] {
        self.direction
    }

    pub fn reconstruct(self, scalar: u8) -> Result<Rgb, Error> {
        let mut rgb = [0; 3];
        for (c, value) in rgb.iter_mut().enumerate() {
            *value = u8::try_from(
                i32::from(self.baseline[c]) + i32::from(scalar) * i32::from(self.direction[c]),
            )
            .map_err(|_| Error::Invalid("chromatic reconstruction range"))?;
        }
        Ok(rgb)
    }

    fn signed_scalar(self, rgb: Rgb) -> Option<i16> {
        let axis = self.direction.iter().position(|&d| d != 0)?;
        let delta = i16::from(rgb[axis]) - i16::from(self.baseline[axis]);
        if delta % self.direction[axis] != 0 {
            return None;
        }
        let scalar = delta / self.direction[axis];
        (0..3)
            .all(|c| {
                i32::from(rgb[c])
                    == i32::from(self.baseline[c])
                        + i32::from(scalar) * i32::from(self.direction[c])
            })
            .then_some(scalar)
    }

    pub fn scalar(self, rgb: Rgb) -> Result<u8, Error> {
        self.signed_scalar(rgb)
            .and_then(|s| u8::try_from(s).ok())
            .ok_or(Error::Invalid("colour outside chromatic line"))
    }

    /// Fit an exact integer line in at most three passes, without allocation.
    /// Constant sets return None: SS-0 is outside this restricted experiment.
    pub fn fit<I>(points: I) -> Option<Self>
    where
        I: Iterator<Item = Rgb> + Clone,
    {
        let baseline = points.clone().next()?;
        let other = points.clone().find(|&rgb| rgb != baseline)?;
        let mut direction = std::array::from_fn(|c| i16::from(other[c]) - i16::from(baseline[c]));
        let divisor = direction.iter().copied().fold(0, gcd);
        for d in &mut direction {
            *d /= divisor;
        }
        if direction.iter().find(|&&d| d != 0)? < &0 {
            for d in &mut direction {
                *d = -*d;
            }
        }
        let mut line = Self::new(baseline, direction).ok()?;
        let mut minimum = 0;
        let mut maximum = 0;
        for rgb in points {
            let scalar = line.signed_scalar(rgb)?;
            minimum = minimum.min(scalar);
            maximum = maximum.max(scalar);
        }
        if maximum - minimum > 255 {
            return None;
        }
        for (c, value) in line.baseline.iter_mut().enumerate() {
            *value = u8::try_from(i32::from(*value) + i32::from(minimum) * i32::from(direction[c]))
                .ok()?;
        }
        Some(line)
    }
}

/// Upper bound on the regions a version-14 file may carry; the wire count is
/// a u32 but the profile reserves only one byte of region identifiers.
pub const MAX_REGIONS: usize = 255;

/// SS-R rectangular storage region: a half-open axis-aligned rectangle whose
/// stored colours share one clip-persistent chromatic line.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChromaticRegion {
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    line: ChromaticLine,
}

impl ChromaticRegion {
    /// Build a region from its origin, extent and line basis. The extent must
    /// be positive and must not overflow; the line is validated as usual.
    pub fn new(
        x: u32,
        y: u32,
        width: u32,
        height: u32,
        baseline: Rgb,
        direction: [i16; 3],
    ) -> Result<Self, Error> {
        if width == 0 || height == 0 || x.checked_add(width).is_none() {
            return Err(Error::Invalid("chromatic region extent"));
        }
        if y.checked_add(height).is_none() {
            return Err(Error::Invalid("chromatic region extent"));
        }
        Ok(Self {
            x,
            y,
            width,
            height,
            line: ChromaticLine::new(baseline, direction)?,
        })
    }

    /// Half-open origin `(x, y)`: the region covers `[x, x + width) × [y, y + height)`.
    pub fn origin(&self) -> (u32, u32) {
        (self.x, self.y)
    }

    /// Positive extent `(width, height)`.
    pub fn extent(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The region's clip-persistent line basis.
    pub fn line(&self) -> ChromaticLine {
        self.line
    }

    /// Whether the half-open region owns the pixel at `(x, y)`.
    pub fn contains(&self, x: u32, y: u32) -> bool {
        let Some(x_end) = self.x.checked_add(self.width) else {
            return false;
        };
        let Some(y_end) = self.y.checked_add(self.height) else {
            return false;
        };
        x >= self.x && x < x_end && y >= self.y && y < y_end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contraction_is_exact_and_rejects_out_of_space() {
        let space = ColourSpace::new([120, 200, 7], [140, 200, 9]).unwrap();
        assert_eq!(space.constants(), [false, true, false]);
        assert_eq!(space.residual_bytes(), 2);
        let residual = space.contract([128, 200, 9]).unwrap();
        assert_eq!(residual, [8, 0, 2]);
        assert_eq!(space.expand(residual).unwrap(), [128, 200, 9]);
        assert_eq!(space.expand([0, 200, 0]).unwrap(), [120, 200, 7]);
        assert!(space.contract([119, 200, 7]).is_err());
        assert!(space.expand([21, 200, 3]).is_err());
        assert!(ColourSpace::new([5, 0, 0], [4, 0, 0]).is_err());
        let degenerate = ColourSpace::new([9; 3], [9; 3]).unwrap();
        assert_eq!(degenerate.residual_bytes(), 0);
        assert_eq!(
            degenerate
                .expand(degenerate.contract([9; 3]).unwrap())
                .unwrap(),
            [9; 3]
        );
    }

    #[test]
    fn five_pixels_and_signed_deviations_are_exact() {
        let points = [
            [20, 100, 240],
            [24, 110, 240],
            [28, 120, 240],
            [32, 130, 240],
            [36, 140, 240],
        ];
        let line = ChromaticLine::fit(points.into_iter()).unwrap();
        assert_eq!(line.baseline(), points[0]);
        assert_eq!(line.direction(), [2, 5, 0]);
        for (rgb, s) in points.into_iter().zip([0, 2, 4, 6, 8]) {
            assert_eq!(line.scalar(rgb).unwrap(), s);
            assert_eq!(line.reconstruct(s).unwrap(), rgb);
        }
        let centred = ChromaticLine::fit([points[2], points[4], points[0]].into_iter()).unwrap();
        assert_eq!(centred, line);
        assert!(line.scalar([28, 120, 241]).is_err());
    }

    #[test]
    fn rejects_non_lines_constants_and_out_of_gamut() {
        assert!(ChromaticLine::fit([[0; 3], [1, 2, 0], [2, 3, 0]].into_iter()).is_none());
        assert!(ChromaticLine::fit([[1; 3]; 3].into_iter()).is_none());
        assert!(ChromaticLine::new([0; 3], [0; 3]).is_err());
        assert!(ChromaticLine::new([0; 3], [2, 4, 0]).is_err());
        assert!(ChromaticLine::new([0; 3], [i16::MIN, 1, 0]).is_err());
        let line = ChromaticLine::fit([[255, 0, 10], [0, 255, 10]].into_iter()).unwrap();
        assert_eq!(line.direction(), [1, -1, 0]);
        assert_eq!(line.reconstruct(255).unwrap(), [255, 0, 10]);
        assert!(ChromaticLine::new([255; 3], [1, 0, 0])
            .unwrap()
            .reconstruct(1)
            .is_err());
    }

    #[test]
    fn regions_own_half_open_rectangles_and_validate_bases() {
        let region = ChromaticRegion::new(2, 3, 4, 5, [10, 40, 60], [1, 2, 0]).unwrap();
        assert_eq!(region.origin(), (2, 3));
        assert_eq!(region.extent(), (4, 5));
        assert_eq!(region.line().direction(), [1, 2, 0]);
        assert!(region.contains(2, 3));
        assert!(region.contains(5, 7));
        assert!(!region.contains(6, 3));
        assert!(!region.contains(5, 8));
        assert!(!region.contains(1, 3));
        assert!(!region.contains(2, 2));
        assert_eq!(
            ChromaticRegion::new(0, 0, 0, 5, [0; 3], [1, 0, 0]),
            Err(Error::Invalid("chromatic region extent"))
        );
        assert_eq!(
            ChromaticRegion::new(0, 0, 5, 0, [0; 3], [1, 0, 0]),
            Err(Error::Invalid("chromatic region extent"))
        );
        assert_eq!(
            ChromaticRegion::new(u32::MAX, 0, 2, 5, [0; 3], [1, 0, 0]),
            Err(Error::Invalid("chromatic region extent"))
        );
        assert_eq!(
            ChromaticRegion::new(0, u32::MAX, 2, 5, [0; 3], [1, 0, 0]),
            Err(Error::Invalid("chromatic region extent"))
        );
        assert_eq!(
            ChromaticRegion::new(0, 0, 2, 5, [0; 3], [0; 3]),
            Err(Error::Invalid("chromatic direction"))
        );
        assert_eq!(
            ChromaticRegion::new(0, 0, 2, 5, [0; 3], [i16::MIN, 1, 0]),
            Err(Error::Invalid("chromatic direction"))
        );
    }
}
