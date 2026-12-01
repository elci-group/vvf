// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! Bounded progressive 4:4:4 YUV4MPEG2 interchange, with 8/10/12-bit samples.
//! Y4M has no declared frame count. Colour conversion is explicit and the
//! stream timebase is the reciprocal of the header's frame rate.
use crate::{ColourContext, Depth, Error, Limits, Rgb};
use std::io::{Read, Write};

pub(crate) const MAX_HEADER_BYTES: usize = 4096;
const MAX_FRAME_HEADER_BYTES: usize = 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Y4mHeader {
    pub width: u32,
    pub height: u32,
    /// Zero means unknown: Y4M carries no frame-count declaration.
    pub frame_count: u32,
    pub timebase_num: u32,
    pub timebase_den: u32,
    pub matrix: ColourContext,
    pub depth: Depth,
    pub interlaced: bool,
}

#[derive(Clone, Debug)]
pub struct Y4mFrame {
    pub y: Vec<u16>,
    pub cb: Vec<u16>,
    pub cr: Vec<u16>,
    pub depth: Depth,
}

fn line<const N: usize>(
    reader: &mut impl Read,
    eof: bool,
) -> Result<Option<([u8; N], usize)>, Error> {
    let mut bytes = [0; N];
    let mut len = 0;
    loop {
        let mut byte = [0];
        match reader.read_exact(&mut byte) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                if eof && len == 0 {
                    return Ok(None);
                }
                return Err(Error::Invalid("truncated Y4M header"));
            }
            Err(error) => return Err(io(error)),
        }
        if len == N {
            return Err(Error::Limit("Y4M header bytes"));
        }
        bytes[len] = byte[0];
        len += 1;
        if byte[0] == b'\n' {
            return Ok(Some((bytes, len)));
        }
    }
}

pub fn parse_header(mut reader: impl Read, limits: &Limits) -> Result<(Y4mHeader, usize), Error> {
    let (bytes, len) = line::<MAX_HEADER_BYTES>(&mut reader, false)?
        .ok_or(Error::Invalid("missing Y4M header"))?;
    let text =
        std::str::from_utf8(&bytes[..len]).map_err(|_| Error::Invalid("Y4M header not UTF-8"))?;
    let mut tokens = text.split_ascii_whitespace();
    if tokens.next() != Some("YUV4MPEG2") {
        return Err(Error::Invalid("not a Y4M file"));
    }
    let (mut width, mut height, mut rate_num, mut rate_den) = (0, 0, 0, 0);
    let mut chroma_depth = None;
    let mut explicit_depth = None;
    let mut matrix_tag = "709";
    let mut range_tag = None;
    let mut interlaced = false;
    for token in tokens {
        let tag = token.as_bytes()[0];
        let value = token.get(1..).ok_or(Error::Invalid("Y4M tag"))?;
        match tag {
            b'W' => width = value.parse().map_err(|_| Error::Invalid("Y4M width"))?,
            b'H' => height = value.parse().map_err(|_| Error::Invalid("Y4M height"))?,
            b'F' => {
                let (n, d) = value
                    .split_once(':')
                    .ok_or(Error::Invalid("Y4M frame rate"))?;
                rate_num = n
                    .parse::<u32>()
                    .map_err(|_| Error::Invalid("Y4M fps num"))?;
                rate_den = d
                    .parse::<u32>()
                    .map_err(|_| Error::Invalid("Y4M fps den"))?;
            }
            b'I' => interlaced = value != "p",
            b'C' => {
                chroma_depth = Some(match value {
                    "444" => 8,
                    "444p10" => 10,
                    "444p12" => 12,
                    _ => {
                        return Err(Error::Unsupported(
                            "Y4M chroma/depth (only 444 8/10/12-bit)",
                        ))
                    }
                })
            }
            b'X' => {
                if let Some((name, value)) = value.split_once('=') {
                    match name {
                        "MATRIX" => matrix_tag = value,
                        "COLORRANGE" => range_tag = Some(value),
                        "BITDEPTH" => {
                            explicit_depth = Some(
                                value
                                    .parse::<u32>()
                                    .map_err(|_| Error::Invalid("Y4M bit depth"))?,
                            )
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    // Omitted C means 4:2:0 in Y4M, which this RGB8 adapter does not support.
    let chroma = chroma_depth.ok_or(Error::Unsupported("Y4M requires explicit C444"))?;
    if chroma != 8 && explicit_depth.is_some_and(|depth| depth != chroma) {
        return Err(Error::Invalid("conflicting Y4M bit depths"));
    }
    let depth = match explicit_depth.unwrap_or(chroma) {
        8 => Depth::B8,
        10 => Depth::B10,
        12 => Depth::B12,
        _ => return Err(Error::Unsupported("Y4M bit depth")),
    };
    let mut context = ColourContext::from_y4m_tags(matrix_tag, range_tag)
        .ok_or(Error::Unsupported("Y4M matrix/range"))?;
    context.depth = depth;
    crate::check_supported(context)?;
    let header = Y4mHeader {
        width,
        height,
        frame_count: 0,
        timebase_num: rate_den,
        timebase_den: rate_num,
        matrix: context,
        depth,
        interlaced,
    };
    header.validate(limits)?;
    Ok((header, len))
}

impl Y4mHeader {
    pub(crate) fn validate(&self, limits: &Limits) -> Result<(), Error> {
        if self.interlaced {
            return Err(Error::Unsupported("interlaced Y4M"));
        }
        if self.width == 0 || self.height == 0 || self.timebase_num == 0 || self.timebase_den == 0 {
            return Err(Error::Invalid("Y4M dimensions/timebase"));
        }
        let pixels = (self.width as usize)
            .checked_mul(self.height as usize)
            .ok_or(Error::Limit("Y4M pixels"))?;
        if self.width as usize > limits.max_width
            || self.height as usize > limits.max_height
            || pixels > limits.max_pixels
        {
            return Err(Error::Limit("Y4M dimensions"));
        }
        // Three u16 planes plus one RGB8 output frame; raw IO uses stack chunks.
        if pixels
            .checked_mul(9)
            .filter(|bytes| *bytes <= limits.max_output_bytes)
            .is_none()
        {
            return Err(Error::Limit("Y4M frame allocation"));
        }
        if self.depth != self.matrix.depth {
            return Err(Error::Invalid("Y4M depth/context mismatch"));
        }
        crate::check_supported(self.matrix)
    }
}

pub fn read_frame(
    mut reader: impl Read,
    header: &Y4mHeader,
    y: &mut Vec<u16>,
    cb: &mut Vec<u16>,
    cr: &mut Vec<u16>,
) -> Result<bool, Error> {
    read_frame_limited(&mut reader, header, y, cb, cr, true)
}

pub(crate) fn read_frame_limited(
    mut reader: impl Read,
    header: &Y4mHeader,
    y: &mut Vec<u16>,
    cb: &mut Vec<u16>,
    cr: &mut Vec<u16>,
    allowed: bool,
) -> Result<bool, Error> {
    let Some((bytes, len)) = line::<MAX_FRAME_HEADER_BYTES>(&mut reader, true)? else {
        return Ok(false);
    };
    let text =
        std::str::from_utf8(&bytes[..len]).map_err(|_| Error::Invalid("Y4M frame marker"))?;
    if text.split_ascii_whitespace().next() != Some("FRAME") {
        return Err(Error::Invalid("Y4M frame marker"));
    }
    if !allowed {
        return Err(Error::Limit("media frame/sample work"));
    }
    let pixels = (header.width as usize)
        .checked_mul(header.height as usize)
        .ok_or(Error::Limit("Y4M pixels"))?;
    for plane in [y, cb, cr] {
        read_plane(&mut reader, plane, pixels, header.depth)?;
    }
    Ok(true)
}

fn read_plane(
    reader: &mut impl Read,
    out: &mut Vec<u16>,
    pixels: usize,
    depth: Depth,
) -> Result<(), Error> {
    out.clear();
    out.try_reserve_exact(pixels)
        .map_err(|_| Error::Limit("Y4M plane allocation"))?;
    let sample_bytes = if depth == Depth::B8 { 1 } else { 2 };
    let max = match depth {
        Depth::B8 => 255,
        Depth::B10 => 1023,
        Depth::B12 => 4095,
    };
    let mut scratch = [0u8; 4096];
    while out.len() < pixels {
        let count = (pixels - out.len()).min(scratch.len() / sample_bytes);
        let raw = &mut scratch[..count * sample_bytes];
        reader.read_exact(raw).map_err(|error| {
            if error.kind() == std::io::ErrorKind::UnexpectedEof {
                Error::Invalid("truncated Y4M plane")
            } else {
                io(error)
            }
        })?;
        for bytes in raw.chunks_exact(sample_bytes) {
            let value = if sample_bytes == 1 {
                u16::from(bytes[0])
            } else {
                u16::from_le_bytes([bytes[0], bytes[1]])
            };
            if value > max {
                return Err(Error::Invalid("Y4M sample exceeds depth"));
            }
            out.push(value);
        }
    }
    Ok(())
}

/// The frame-count argument is retained for API compatibility; Y4M does not
/// serialize it. Timebase is tick duration, so F is denominator:numerator.
#[allow(clippy::too_many_arguments)]
pub fn write_header<W: Write>(
    writer: &mut W,
    width: u32,
    height: u32,
    timebase_num: u32,
    timebase_den: u32,
    _frame_count: u32,
    ctx: ColourContext,
    interlaced: bool,
) -> Result<(), Error> {
    Y4mHeader {
        width,
        height,
        frame_count: 0,
        timebase_num,
        timebase_den,
        matrix: ctx,
        depth: ctx.depth,
        interlaced,
    }
    .validate(&Limits::default())?;
    let (matrix, range) = ctx.y4m_tags();
    let chroma = match ctx.depth {
        Depth::B8 => "444",
        Depth::B10 => "444p10",
        Depth::B12 => "444p12",
    };
    writeln!(writer,"YUV4MPEG2 W{width} H{height} F{timebase_den}:{timebase_num} Ip C{chroma} XMATRIX={matrix} XCOLORRANGE={range}")
        .map_err(io)
}

pub fn write_frame<W: Write>(
    writer: &mut W,
    frame: &[Rgb],
    width: u32,
    height: u32,
    ctx: ColourContext,
) -> Result<(), Error> {
    let pixels = (width as usize)
        .checked_mul(height as usize)
        .ok_or(Error::Limit("Y4M pixels"))?;
    if frame.len() != pixels || pixels == 0 {
        return Err(Error::Invalid("Y4M frame dimensions"));
    }
    Y4mHeader {
        width,
        height,
        frame_count: 0,
        timebase_num: 1,
        timebase_den: 1,
        matrix: ctx,
        depth: ctx.depth,
        interlaced: false,
    }
    .validate(&Limits::default())?;
    let mut planes = [Vec::new(), Vec::new(), Vec::new()];
    for plane in &mut planes {
        plane
            .try_reserve_exact(pixels)
            .map_err(|_| Error::Limit("Y4M plane allocation"))?;
    }
    for rgb in frame {
        let (y, cb, cr) = crate::rgb8_to_ycbcr(ctx, *rgb)?;
        for (plane, value) in planes.iter_mut().zip([y, cb, cr]) {
            plane.push(value);
        }
    }
    writer.write_all(b"FRAME\n").map_err(io)?;
    let sample_bytes = if ctx.depth == Depth::B8 { 1 } else { 2 };
    let mut raw = [0; 4096];
    for plane in &planes {
        for chunk in plane.chunks(raw.len() / sample_bytes) {
            for (value, bytes) in chunk.iter().zip(raw.chunks_exact_mut(sample_bytes)) {
                bytes[0] = *value as u8;
                if sample_bytes == 2 {
                    bytes[1] = (value >> 8) as u8;
                }
            }
            writer
                .write_all(&raw[..chunk.len() * sample_bytes])
                .map_err(io)?;
        }
    }
    Ok(())
}
fn io(error: std::io::Error) -> Error {
    Error::Io(error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ColourContext, Depth, Limits as VLimits, Matrix, Range};

    #[test]
    fn parse_basic_header() {
        let data = b"YUV4MPEG2 W320 H240 F24:1 Ip C444\n";
        let limits = VLimits::default();
        let (header, consumed) = parse_header(&data[..], &limits).unwrap();
        assert_eq!(consumed, data.len());
        assert_eq!(header.width, 320);
        assert_eq!(header.height, 240);
        assert_eq!(header.timebase_num, 1);
        assert_eq!(header.timebase_den, 24);
        assert!(!header.interlaced);
        assert_eq!(header.matrix.matrix, Matrix::Bt709);
        assert_eq!(header.matrix.range, Range::Limited);
        assert_eq!(header.matrix.depth, Depth::B8);
    }

    #[test]
    fn parse_header_with_matrix_and_range() {
        let data = b"YUV4MPEG2 W1920 H1080 F30000:1001 Ip C444 XMATRIX=2020 XCOLORRANGE=FULL XBITDEPTH=10\n";
        let limits = VLimits::default();
        let (header, _) = parse_header(&data[..], &limits).unwrap();
        assert_eq!(header.matrix.matrix, Matrix::Bt2020);
        assert_eq!(header.matrix.range, Range::Full);
        assert_eq!(header.matrix.depth, Depth::B10);
    }

    #[test]
    fn rejects_unknown_matrix() {
        let data = b"YUV4MPEG2 W640 H480 F25:1 Ip C444 XMATRIX=999\n";
        let limits = VLimits::default();
        assert!(parse_header(&data[..], &limits).is_err());
    }

    #[test]
    fn rejects_interlaced() {
        let data = b"YUV4MPEG2 W640 H480 F25:1 It C444\n";
        let limits = VLimits::default();
        assert!(parse_header(&data[..], &limits).is_err());
    }

    #[test]
    fn rejects_non_444() {
        let data = b"YUV4MPEG2 W640 H480 F25:1 Ip C420\n";
        let limits = VLimits::default();
        assert!(parse_header(&data[..], &limits).is_err());
    }

    #[test]
    fn roundtrip_write_read_header() {
        let ctx = ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Limited,
            depth: Depth::B8,
        };
        let mut buf = Vec::new();
        write_header(&mut buf, 320, 240, 1, 24, 100, ctx, false).unwrap();
        let limits = VLimits::default();
        let (header, _) = parse_header(&buf[..], &limits).unwrap();
        assert_eq!(header.width, 320);
        assert_eq!(header.height, 240);
        assert_eq!(header.timebase_num, 1);
        assert_eq!(header.timebase_den, 24);
        assert_eq!(header.matrix.matrix, Matrix::Bt709);
        assert_eq!(header.matrix.range, Range::Limited);
    }

    #[test]
    fn read_write_frame() {
        let ctx = ColourContext {
            matrix: Matrix::Bt709,
            range: Range::Full,
            depth: Depth::B8,
        };
        let width = 4;
        let height = 2;
        let frame: Vec<[u8; 3]> = (0..8).map(|i| [(i * 32) as u8, 128, 64]).collect();

        let mut buf = Vec::new();
        write_header(&mut buf, width, height, 1, 30, 1, ctx, false).unwrap();
        write_frame(&mut buf, &frame, width, height, ctx).unwrap();

        let limits = VLimits::default();
        let (header, _) = parse_header(&buf[..], &limits).unwrap();
        let mut y = Vec::new();
        let mut cb = Vec::new();
        let mut cr = Vec::new();
        let mut cursor = std::io::Cursor::new(&buf);
        // Seek past header
        let header_end = buf.iter().position(|&b| b == b'\n').unwrap() + 1;
        cursor.set_position(header_end as u64);
        let has_frame = read_frame(&mut cursor, &header, &mut y, &mut cb, &mut cr).unwrap();
        assert!(has_frame);
        assert_eq!(y.len(), 8);
        assert_eq!(cb.len(), 8);
        assert_eq!(cr.len(), 8);
    }
}
