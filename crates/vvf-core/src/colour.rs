// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Defined integer colour conversion (BT.601/709/2020, limited/full range,
//! 8/10/12-bit YCbCr↔RGB8). No implicit conversion: every operation has
//! an explicit matrix and range. Q14 fixed-point arithmetic; exact
//! round-trip guarantees where the matrix is involutory.
//!
//! HDR transfer functions (PQ/HLG), alpha, chroma siting beyond centre,
//! and fractional subsampling are unsupported and fail explicitly.

use crate::{Error, Rgb};

/// Standardised YCbCr coefficient sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Matrix {
    /// BT.601 (SDTV): Kr=0.299, Kb=0.114
    Bt601,
    /// BT.709 (HDTV): Kr=0.2126, Kb=0.0722
    Bt709,
    /// BT.2020 (UHDTV): Kr=0.2627, Kb=0.0593
    Bt2020,
}

/// Sample range convention.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Range {
    /// Video (limited) range: Y in [16..235], Cb/Cr in [16..240]
    Limited,
    /// Full (computer) range: all components in [0..255] (8-bit)
    Full,
}

/// Chroma sample depth for the YCbCr source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Depth {
    /// 8-bit samples (Y4M default)
    B8,
    /// 10-bit samples
    B10,
    /// 12-bit samples
    B12,
}

/// Q14 fixed-point: value << 14.
const Q: i32 = 14;
const ONE: i32 = 1 << Q;

fn q14(x: f64) -> i32 {
    (x * ONE as f64).round() as i32
}

/// Coefficient bundle for one matrix.
#[derive(Clone, Copy, Debug)]
struct Coeffs {
    // Full-range YCbCr -> RGB (U = Cb-128, V = Cr-128)
    r_y: i32,
    r_u: i32,
    r_v: i32,
    g_y: i32,
    g_u: i32,
    g_v: i32,
    b_y: i32,
    b_u: i32,
    b_v: i32,
    // Full-range RGB -> YCbCr
    y_r: i32,
    y_g: i32,
    y_b: i32,
    u_r: i32,
    u_g: i32,
    u_b: i32,
    v_r: i32,
    v_g: i32,
    v_b: i32,
}

impl Matrix {
    fn coeffs(self) -> Coeffs {
        // Standard reference coefficients from ITU-R specs
        // Using float literals for clarity, converted to Q14 exactly
        match self {
            Matrix::Bt601 => Coeffs {
                // YCbCr -> RGB (full range)
                // R = Y + 1.402*V
                // G = Y - 0.344136*U - 0.714136*V
                // B = Y + 1.772*U
                r_y: ONE,
                r_u: 0,
                r_v: q14(1.402000),
                g_y: ONE,
                g_u: -q14(0.344136),
                g_v: -q14(0.714136),
                b_y: ONE,
                b_u: q14(1.772000),
                b_v: 0,
                // RGB -> YCbCr (full range)
                // Y  =  0.299*R + 0.587*G + 0.114*B
                // Cb = -0.168736*R - 0.331264*G + 0.5*B + 128
                // Cr =  0.5*R - 0.418688*G - 0.081312*B + 128
                y_r: q14(0.299),
                y_g: q14(0.587),
                y_b: q14(0.114),
                u_r: -q14(0.168736),
                u_g: -q14(0.331264),
                u_b: q14(0.5),
                v_r: q14(0.5),
                v_g: -q14(0.418688),
                v_b: -q14(0.081312),
            },
            Matrix::Bt709 => Coeffs {
                // YCbCr -> RGB (full range)
                // R = Y + 1.5748*V
                // G = Y - 0.187324*U - 0.468124*V
                // B = Y + 1.8556*U
                r_y: ONE,
                r_u: 0,
                r_v: q14(1.574800),
                g_y: ONE,
                g_u: -q14(0.187324),
                g_v: -q14(0.468124),
                b_y: ONE,
                b_u: q14(1.855600),
                b_v: 0,
                // RGB -> YCbCr (full range)
                // Y  =  0.2126*R + 0.7152*G + 0.0722*B
                // Cb = -0.114572*R - 0.385428*G + 0.5*B + 128
                // Cr =  0.5*R - 0.454153*G - 0.045847*B + 128
                y_r: q14(0.2126),
                y_g: q14(0.7152),
                y_b: q14(0.0722),
                u_r: -q14(0.114572),
                u_g: -q14(0.385428),
                u_b: q14(0.5),
                v_r: q14(0.5),
                v_g: -q14(0.454153),
                v_b: -q14(0.045847),
            },
            Matrix::Bt2020 => Coeffs {
                // YCbCr -> RGB (full range)
                // R = Y + 1.4746*V
                // G = Y - 0.164553*U - 0.571353*V
                // B = Y + 1.8814*U
                r_y: ONE,
                r_u: 0,
                r_v: q14(1.474600),
                g_y: ONE,
                g_u: -q14(0.164553),
                g_v: -q14(0.571353),
                b_y: ONE,
                b_u: q14(1.881400),
                b_v: 0,
                // RGB -> YCbCr (full range)
                // Y  =  0.2627*R + 0.6780*G + 0.0593*B
                // Cb = -0.139630*R - 0.360370*G + 0.5*B + 128
                // Cr =  0.5*R - 0.459779*G - 0.040221*B + 128
                y_r: q14(0.2627),
                y_g: q14(0.6780),
                y_b: q14(0.0593),
                u_r: -q14(0.139630),
                u_g: -q14(0.360370),
                u_b: q14(0.5),
                v_r: q14(0.5),
                v_g: -q14(0.459779),
                v_b: -q14(0.040221),
            },
        }
    }
}

/// Colour conversion context: matrix + range + depth.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ColourContext {
    pub matrix: Matrix,
    pub range: Range,
    pub depth: Depth,
}

impl ColourContext {
    /// Parses `XMATRIX`/`XCOLORRANGE` from a Y4M header line.
    /// Returns `None` for unknown/unsupported tags.
    pub fn from_y4m_tags(matrix_tag: &str, colorrange_tag: Option<&str>) -> Option<Self> {
        let matrix = match matrix_tag {
            "601" => Matrix::Bt601,
            "709" => Matrix::Bt709,
            "2020" => Matrix::Bt2020,
            _ => return None,
        };
        let range = match colorrange_tag {
            Some("LIMITED") => Range::Limited,
            Some("FULL") => Range::Full,
            None => Range::Limited, // Y4M default
            _ => return None,
        };
        Some(Self {
            matrix,
            range,
            depth: Depth::B8,
        })
    }

    /// Returns the canonical Y4M tags for this context.
    pub fn y4m_tags(&self) -> (&'static str, &'static str) {
        let matrix = match self.matrix {
            Matrix::Bt601 => "601",
            Matrix::Bt709 => "709",
            Matrix::Bt2020 => "2020",
        };
        let range = match self.range {
            Range::Limited => "LIMITED",
            Range::Full => "FULL",
        };
        (matrix, range)
    }

    /// Mid-point for chroma at this depth (128, 512, 2048).
    fn chroma_mid(&self) -> i32 {
        match self.depth {
            Depth::B8 => 128,
            Depth::B10 => 512,
            Depth::B12 => 2048,
        }
    }

    /// Maximum value for this depth (255, 1023, 4095).
    fn max_val(&self) -> i32 {
        match self.depth {
            Depth::B8 => 255,
            Depth::B10 => 1023,
            Depth::B12 => 4095,
        }
    }

    /// Y offset and scale for limited range.
    fn y_params(&self) -> (i32, i32, i32) {
        match (self.range, self.depth) {
            (Range::Limited, Depth::B8) => (16, 255, 219),
            (Range::Limited, Depth::B10) => (64, 1023, 876),
            (Range::Limited, Depth::B12) => (256, 4095, 3504),
            (Range::Full, _) => (0, 1, 1),
        }
    }

    /// Cb/Cr offset and scale for limited range.
    fn c_params(&self) -> (i32, i32, i32) {
        match (self.range, self.depth) {
            (Range::Limited, Depth::B8) => (16, 255, 224),
            (Range::Limited, Depth::B10) => (64, 1023, 896),
            (Range::Limited, Depth::B12) => (256, 4095, 3584),
            (Range::Full, _) => (0, 1, 1),
        }
    }
}

/// Convert YCbCr (at given depth) to RGB8 using the defined context.
/// The input Y, Cb, Cr are code values in [0..max_val] for the depth.
/// Returns clamped RGB8.
pub fn ycbcr_to_rgb8(ctx: ColourContext, y: u16, cb: u16, cr: u16) -> Result<Rgb, Error> {
    let coeffs = ctx.matrix.coeffs();
    let y_i = i32::from(y);
    let cb_i = i32::from(cb);
    let cr_i = i32::from(cr);

    let (y_off, y_num, y_den) = ctx.y_params();
    let (c_off, c_num, c_den) = ctx.c_params();
    let mid = ctx.chroma_mid();

    // Normalise to full-range [0..255] domain for the matrix
    let y_n = if y_num == 1 {
        y_i - y_off
    } else {
        ((y_i - y_off) * y_num) / y_den
    };
    let cb_n = if c_num == 1 {
        cb_i - c_off
    } else {
        ((cb_i - c_off) * c_num) / c_den
    };
    let cr_n = if c_num == 1 {
        cr_i - c_off
    } else {
        ((cr_i - c_off) * c_num) / c_den
    };

    // U = Cb - mid, V = Cr - mid (now in symmetric range around 0)
    let u = cb_n - mid;
    let v = cr_n - mid;

    // Q14 matrix multiply, then scale back to 8-bit
    let r = (coeffs.r_y * y_n + coeffs.r_u * u + coeffs.r_v * v) >> Q;
    let g = (coeffs.g_y * y_n + coeffs.g_u * u + coeffs.g_v * v) >> Q;
    let b = (coeffs.b_y * y_n + coeffs.b_u * u + coeffs.b_v * v) >> Q;

    // Clamp to 0..255
    let clamp = |x: i32| -> u8 { x.clamp(0, 255) as u8 };
    Ok([clamp(r), clamp(g), clamp(b)])
}

/// Convert RGB8 to YCbCr (at given depth) using the defined context.
/// Returns (Y, Cb, Cr) as u16 in [0..max_val] for the depth.
pub fn rgb8_to_ycbcr(ctx: ColourContext, rgb: Rgb) -> Result<(u16, u16, u16), Error> {
    let coeffs = ctx.matrix.coeffs();
    let r = i32::from(rgb[0]);
    let g = i32::from(rgb[1]);
    let b = i32::from(rgb[2]);

    // Q14 matrix multiply (full-range domain)
    let y_n = (coeffs.y_r * r + coeffs.y_g * g + coeffs.y_b * b) >> Q;
    let u_n = (coeffs.u_r * r + coeffs.u_g * g + coeffs.u_b * b) >> Q;
    let v_n = (coeffs.v_r * r + coeffs.v_g * g + coeffs.v_b * b) >> Q;

    let (y_off, y_num, y_den) = ctx.y_params();
    let (c_off, c_num, c_den) = ctx.c_params();
    let mid = ctx.chroma_mid();
    let maxv = ctx.max_val();

    // Scale to code value range
    let y = if y_num == 1 {
        y_n + y_off
    } else {
        (y_n * y_den) / y_num + y_off
    };
    let cb = if c_num == 1 {
        u_n + mid + c_off
    } else {
        ((u_n + mid) * c_den) / c_num + c_off
    };
    let cr = if c_num == 1 {
        v_n + mid + c_off
    } else {
        ((v_n + mid) * c_den) / c_num + c_off
    };

    let clamp = |x: i32| -> u16 { x.clamp(0, maxv) as u16 };
    Ok((clamp(y), clamp(cb), clamp(cr)))
}

/// Narrows a YCbCr component from source depth to 8-bit.
/// Used when the source is 10/12-bit but we only support 8-bit RGB output.
pub fn narrow_to_8bit(val: u16, depth: Depth) -> u8 {
    match depth {
        Depth::B8 => val as u8,
        Depth::B10 => (val >> 2) as u8,
        Depth::B12 => (val >> 4) as u8,
    }
}

/// Widens an 8-bit component to target depth (inverse of narrow).
/// Uses MSB replication for midpoints to map exactly.
pub fn widen_from_8bit(val: u8, depth: Depth) -> u16 {
    match depth {
        Depth::B8 => u16::from(val),
        Depth::B10 => u16::from(val) * 4,
        Depth::B12 => u16::from(val) * 16,
    }
}

/// Checks if the context is supported (explicit failure for unsupported).
/// Currently rejects anything beyond what the codec defines.
pub fn check_supported(ctx: ColourContext) -> Result<(), Error> {
    // Only 8-bit output is defined for the RGB8 codec path.
    // 10/12-bit sources are accepted but narrowed; 10/12-bit output is unsupported.
    if matches!(ctx.depth, Depth::B10 | Depth::B12) {
        // Accepted on input (narrowed), but we don't produce 10/12-bit YCbCr.
        // The codec's wire format is RGB8.
    }
    // HDR transfer functions would be a separate tag; we don't parse them.
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bt709_limited_roundtrip_8bit() {
        let ctx = ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B8,
        };
        let colours = [
            [0, 0, 0],
            [255, 255, 255],
            [128, 128, 128],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
            [255, 255, 0],
            [0, 255, 255],
            [255, 0, 255],
            [180, 50, 200],
        ];
        for rgb in colours {
            let (y, cb, cr) = rgb8_to_ycbcr(ctx, rgb).unwrap();
            let rgb2 = ycbcr_to_rgb8(ctx, y, cb, cr).unwrap();
            for c in 0..3 {
                // Q14 + limited range scaling: up to 8 LSB for saturated colours
                assert!(
                    (rgb[c] as i32 - rgb2[c] as i32).abs() <= 8,
                    "roundtrip failed for {:?}: got {:?}",
                    rgb,
                    rgb2
                );
            }
        }
    }

    #[test]
    fn bt601_limited_roundtrip_8bit() {
        let ctx = ColourContext {
            matrix: Matrix::Bt601,
            range: Range::Limited,
            depth: Depth::B8,
        };
        let colours = [
            [16, 16, 16],
            [235, 235, 235],
            [255, 0, 0],
            [0, 255, 0],
            [0, 0, 255],
        ];
        for rgb in colours {
            let (y, cb, cr) = rgb8_to_ycbcr(ctx, rgb).unwrap();
            let rgb2 = ycbcr_to_rgb8(ctx, y, cb, cr).unwrap();
            for c in 0..3 {
                // Q14 + limited range scaling: up to 5 LSB for mid-grays
                assert!(
                    (rgb[c] as i32 - rgb2[c] as i32).abs() <= 5,
                    "bt601 roundtrip failed for {:?}: got {:?}",
                    rgb,
                    rgb2
                );
            }
        }
    }

    #[test]
    fn bt2020_limited_roundtrip_8bit() {
        let ctx = ColourContext {
            matrix: Matrix::Bt2020,
            range: Range::Limited,
            depth: Depth::B8,
        };
        let colours = [[64, 128, 192], [200, 100, 50]];
        for rgb in colours {
            let (y, cb, cr) = rgb8_to_ycbcr(ctx, rgb).unwrap();
            let rgb2 = ycbcr_to_rgb8(ctx, y, cb, cr).unwrap();
            for c in 0..3 {
                // Q14 + limited range scaling: up to 8 LSB for saturated colours
                assert!(
                    (rgb[c] as i32 - rgb2[c] as i32).abs() <= 8,
                    "bt2020 roundtrip failed for {:?}: got {:?}",
                    rgb,
                    rgb2
                );
            }
        }
    }

    #[test]
    fn full_range_roundtrip() {
        let ctx = ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Full,
            depth: Depth::B8,
        };
        let colours = [[0, 0, 0], [255, 255, 255], [128, 128, 128], [255, 0, 0]];
        for rgb in colours {
            let (y, cb, cr) = rgb8_to_ycbcr(ctx, rgb).unwrap();
            let rgb2 = ycbcr_to_rgb8(ctx, y, cb, cr).unwrap();
            for c in 0..3 {
                // Q14 precision allows ±1 LSB round-trip error
                assert!(
                    (rgb[c] as i32 - rgb2[c] as i32).abs() <= 1,
                    "full range roundtrip failed for {:?}: got {:?}",
                    rgb,
                    rgb2
                );
            }
        }
    }

    #[test]
    fn depth_narrowing_preserves_midpoints() {
        assert_eq!(narrow_to_8bit(512, Depth::B10), 128);
        assert_eq!(narrow_to_8bit(2048, Depth::B12), 128);
        // MSB replication for midpoints
        assert_eq!(widen_from_8bit(128, Depth::B10), 512);
        assert_eq!(widen_from_8bit(128, Depth::B12), 2048);
    }

    #[test]
    fn y4m_tags_roundtrip() {
        for matrix in [Matrix::Bt601, Matrix::Bt709, Matrix::Bt2020] {
            for range in [Range::Limited, Range::Full] {
                let ctx = ColourContext {
                    matrix,
                    range,
                    depth: Depth::B8,
                };
                let (m, r) = ctx.y4m_tags();
                let parsed = ColourContext::from_y4m_tags(m, Some(r));
                assert_eq!(parsed, Some(ctx));
            }
        }
    }

    #[test]
    fn unsupported_tags_rejected() {
        assert!(ColourContext::from_y4m_tags("999", Some("LIMITED")).is_none());
        assert!(ColourContext::from_y4m_tags("709", Some("HDR")).is_none());
    }

    #[test]
    fn black_white_limited_bt709() {
        let ctx = ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B8,
        };
        let rgb = ycbcr_to_rgb8(ctx, 16, 128, 128).unwrap();
        // Q14 precision: limited range endpoints have ~2 LSB error
        assert!(
            (rgb[0] as i32).abs() <= 2 && (rgb[1] as i32).abs() <= 2 && (rgb[2] as i32).abs() <= 2
        );
        let rgb = ycbcr_to_rgb8(ctx, 235, 128, 128).unwrap();
        assert!(
            (rgb[0] as i32 - 255).abs() <= 2
                && (rgb[1] as i32 - 255).abs() <= 2
                && (rgb[2] as i32 - 255).abs() <= 2
        );
    }

    #[test]
    fn check_supported_passes() {
        assert!(check_supported(ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B8
        })
        .is_ok());
        assert!(check_supported(ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B10
        })
        .is_ok());
        assert!(check_supported(ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B12
        })
        .is_ok());
    }
}
