use std::io::{self, Read};
use vvf_core::{ColourContext, Depth, Error, Limits, Matrix, Range, Video};
use vvf_verify::{sha256::Sha256, MediaStream};

fn digest(bytes: &[u8]) -> [u8; 32] {
    let mut h = Sha256::default();
    h.update(bytes);
    h.finish()
}
fn y4m(depth: Depth, count: usize) -> (Vec<u8>, Vec<Vec<[u8; 3]>>) {
    let ctx = ColourContext {
        matrix: Matrix::Bt709,
        range: Range::Full,
        depth,
    };
    let mut bytes = Vec::new();
    vvf_verify::write_header(&mut bytes, 2, 2, 1001, 30000, count as u32, ctx, false).unwrap();
    assert!(std::str::from_utf8(&bytes).unwrap().contains("F30000:1001"));
    let mut expected = Vec::new();
    for tick in 0..count {
        let rgb: Vec<_> = (0..4)
            .map(|p| [40 + p * 12 + tick as u8, 90, 130])
            .collect();
        let mut frame = Vec::new();
        vvf_verify::write_frame(&mut frame, &rgb, 2, 2, ctx).unwrap();
        // Raw source headers are included in the digest, without normalization.
        bytes.extend_from_slice(b"FRAME Xcomment=kept\r\n");
        bytes.extend_from_slice(&frame[6..]);
        expected.push(
            rgb.iter()
                .map(|p| {
                    let (y, cb, cr) = vvf_core::rgb8_to_ycbcr(ctx, *p).unwrap();
                    vvf_core::ycbcr_to_rgb8(ctx, y, cb, cr).unwrap()
                })
                .collect(),
        );
    }
    (bytes, expected)
}
struct ShortRead<'a> {
    bytes: &'a [u8],
    interrupts: usize,
}
impl Read for ShortRead<'_> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.interrupts > 0 {
            self.interrupts -= 1;
            return Err(io::ErrorKind::Interrupted.into());
        }
        let n = out.len().min(self.bytes.len()).min(1);
        out[..n].copy_from_slice(&self.bytes[..n]);
        self.bytes = &self.bytes[n..];
        Ok(n)
    }
}

#[test]
fn all_depths_stream_to_clean_eof_and_hash_original_bytes() {
    for depth in [Depth::B8, Depth::B10, Depth::B12] {
        let (bytes, expected) = y4m(depth, 2);
        let mut stream = MediaStream::open(
            ShortRead {
                bytes: &bytes,
                interrupts: 3,
            },
            &Limits::default(),
        )
        .unwrap();
        assert_eq!(stream.info().frame_count, None);
        assert_eq!(
            (stream.info().timebase_num, stream.info().timebase_den),
            (1001, 30000)
        );
        let mut frame = Vec::new();
        for samples in expected {
            assert!(stream.read_frame(&mut frame).unwrap());
            assert_eq!(frame, samples)
        }
        assert!(!stream.read_frame(&mut frame).unwrap());
        assert_eq!(stream.info().frame_count, Some(2));
        assert_eq!(stream.finish().unwrap(), digest(&bytes));
    }
}
#[test]
fn rgbv_short_reads_preserve_frames_count_and_digest() {
    let video = vvf_verify::synthetic("moving").unwrap();
    let bytes = vvf_verify::source_encode(&video, &Limits::default()).unwrap();
    let mut stream = MediaStream::open(
        ShortRead {
            bytes: &bytes,
            interrupts: 2,
        },
        &Limits::default(),
    )
    .unwrap();
    let mut frame = Vec::new();
    for expected in video.frames {
        assert!(stream.read_frame(&mut frame).unwrap());
        assert_eq!(frame, expected)
    }
    assert!(!stream.read_frame(&mut frame).unwrap());
    assert_eq!(stream.finish().unwrap(), digest(&bytes));
}
#[test]
fn truncated_planes_are_rejected_and_cannot_produce_a_digest() {
    for depth in [Depth::B8, Depth::B10, Depth::B12] {
        let (mut bytes, _) = y4m(depth, 1);
        bytes.pop();
        let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
        assert!(stream.read_frame(&mut Vec::new()).is_err());
        assert!(stream.finish().is_err());
    }
    let video = vvf_verify::synthetic("static").unwrap();
    let mut bytes = vvf_verify::source_encode(&video, &Limits::default()).unwrap();
    bytes.truncate(25);
    let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
    assert!(stream.read_frame(&mut Vec::new()).is_err());
    assert!(stream.finish().is_err());
}
#[test]
fn exact_frame_and_work_limits_allow_eof_but_reject_a_further_frame() {
    for (bytes, limit) in [(y4m(Depth::B8, 1).0, 1), (y4m(Depth::B8, 2).0, 1)] {
        let limits = Limits {
            max_frames: limit,
            max_work: 4,
            ..Limits::default()
        };
        let mut stream = MediaStream::open(&bytes[..], &limits).unwrap();
        let mut frame = Vec::new();
        assert!(stream.read_frame(&mut frame).unwrap());
        if bytes == y4m(Depth::B8, 1).0 {
            assert!(!stream.read_frame(&mut frame).unwrap());
            assert!(stream.finish().is_ok())
        } else {
            assert!(matches!(
                stream.read_frame(&mut frame),
                Err(Error::Limit(_))
            ))
        }
    }
}
#[test]
fn unknown_length_materialization_is_bounded_and_keeps_timing() {
    let (bytes, expected) = y4m(Depth::B10, 2);
    let (video, hash) = MediaStream::open(&bytes[..], &Limits::default())
        .unwrap()
        .into_video(&Limits::default())
        .unwrap();
    assert_eq!(video.frames, expected);
    assert_eq!(hash, digest(&bytes));
    assert_eq!((video.timebase_num, video.timebase_den), (1001, 30000));
    for cap in [32, 90] {
        let limits = Limits {
            max_output_bytes: cap,
            ..Limits::default()
        };
        assert!(matches!(
            MediaStream::open(&bytes[..], &Limits::default())
                .unwrap()
                .into_video(&limits),
            Err(Error::Limit(_))
        ));
    }
}
#[test]
fn partial_or_oversized_headers_and_invalid_samples_fail_without_panics() {
    for tail in [b"FRAM".to_vec(), b"FRAMEbad\n".to_vec(), vec![b'x'; 1100]] {
        let mut bytes = b"YUV4MPEG2 W1 H1 F24:1 Ip C444\n".to_vec();
        bytes.extend(tail);
        let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
        assert!(stream.read_frame(&mut Vec::new()).is_err());
    }
    let mut long = b"YUV4MPEG2 ".to_vec();
    long.extend(vec![b'X'; 5000]);
    assert!(matches!(
        MediaStream::open(&long[..], &Limits::default()),
        Err(Error::Limit(_))
    ));
    for header in [
        "YUV4MPEG2 W1 H1 F24:1 Ip C444p10 XBITDEPTH=12\n",
        "YUV4MPEG2 W1 H1 F24:1 Ip C444alpha\n",
        "YUV4MPEG2 W1 H1 F24:1 Ip\n",
        "YUV4MPEG2 W1 H1 F24:1 Ip C444 ФOO=1\n",
    ] {
        assert!(MediaStream::open(header.as_bytes(), &Limits::default()).is_err());
    }
    let mut bytes = b"YUV4MPEG2 W1 H1 F24:1 Ip C444p10\nFRAME\n".to_vec();
    bytes.extend_from_slice(&[0xff, 0xff, 0, 0, 0, 0]);
    let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
    assert!(stream.read_frame(&mut Vec::new()).is_err());
}
#[test]
fn finish_rejects_unconsumed_frames_and_extra_rgbv_payload() {
    let (bytes, _) = y4m(Depth::B8, 2);
    let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
    stream.read_frame(&mut Vec::new()).unwrap();
    assert!(stream.finish().is_err());
    let video = Video {
        width: 1,
        height: 1,
        timebase_num: 1,
        timebase_den: 24,
        frames: vec![vec![[1, 2, 3]]],
    };
    let mut bytes = vvf_verify::source_encode(&video, &Limits::default()).unwrap();
    bytes.push(0);
    let mut stream = MediaStream::open(&bytes[..], &Limits::default()).unwrap();
    stream.read_frame(&mut Vec::new()).unwrap();
    assert!(stream.finish().is_err());
}

#[test]
fn unknown_count_growth_respects_an_exact_materialization_budget() {
    let (one, _) = y4m(Depth::B8, 1);
    let header_end = one.iter().position(|&b| b == b'\n').unwrap() + 1;
    let mut bytes = one[..header_end].to_vec();
    for _ in 0..400 {
        bytes.extend_from_slice(&one[header_end..]);
    }
    // Four pixels: three u16 planes plus RGB8 scratch = 36 bytes.
    // Each retained frame: 12 sample bytes plus one Vec header.
    let limits = Limits {
        max_output_bytes: 36 + 400 * (12 + std::mem::size_of::<Vec<[u8; 3]>>()),
        ..Limits::default()
    };
    let (video, _) = MediaStream::open(&bytes[..], &Limits::default())
        .unwrap()
        .into_video(&limits)
        .unwrap();
    assert_eq!(video.frames.len(), 400);
    bytes.extend_from_slice(&one[header_end..]);
    assert!(matches!(
        MediaStream::open(&bytes[..], &Limits::default())
            .unwrap()
            .into_video(&limits),
        Err(Error::Limit(_))
    ));
}
