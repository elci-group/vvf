// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! `vvf transcode`: reads a VVF file and writes standards-compliant AV1.
//!
//! The child is this binary as `vvf decode INPUT -o -`. Each RGB frame is
//! written to ffmpeg's stdin and flushed, so a full encoder pipe stops the
//! decoder. No raw video file is written. A player that opens the AV1 file
//! does not decode VVF.
//!
//! The default encoder is the T0 delivery setting: libsvtav1, preset 8,
//! crf 35, yuv420p. `--lossless` is libaom-av1 with `lossless=1` and gbrp.
//! Hints are not passed. This crate does not link SVT-AV1 or libaom.

use super::{io_error, option, validate_options};
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::process::{Child, Command, Stdio};
use vvf_core::Error;

/// `RGBV`, then width, height, timebase numerator and denominator, and frame
/// count as little-endian `u32`.
const RGBV_HEADER: usize = 24;
const DEFAULT_PRESET: i32 = 8;
const DEFAULT_CRF: i32 = 35;

/// `(name, takes a value, forward to vvf decode)`.
const OPTIONS: &[(&str, bool, bool)] = &[
    ("-o", true, false),
    ("--preset", true, false),
    ("--crf", true, false),
    ("--lossless", false, false),
    ("--ffmpeg", true, false),
    ("--cache-zones", false, true),
    ("--decode-n", true, true),
    ("--hdls-cache-bytes", true, true),
    ("--max-work", true, true),
    ("--max-output-bytes", true, true),
    ("--window-frames", true, true),
    ("--start", true, true),
    ("--end", true, true),
    ("--backend", true, true),
    ("--workers", true, true),
    ("--afro-device-fps", true, true),
    ("--afro-prepared", false, true),
    ("--no-afro", false, true),
    ("--memory-envelope", true, true),
    ("--host-reserve", true, true),
    ("--dme-log", true, true),
];

pub(crate) const USAGE: &str = "vvf transcode input.vvf -o output.mkv [--preset N (default 8, -2..13)] [--crf N (default 35, 0..63)] [--lossless] [--ffmpeg PATH] [--start N] [--end N] [--max-work N] [--max-output-bytes N] [--window-frames N (tiled)] [--workers N (tiled)] [--cache-zones] [--decode-n 0..64] [--backend scalar|packed|gpu|auto] [--hdls-cache-bytes N] [--afro-device-fps N] [--afro-prepared] [--no-afro] [--memory-envelope SIZE] [--host-reserve SIZE] [--dme-log PATH]";

pub(crate) fn run(path: &str, args: &[String]) -> Result<(), Error> {
    let allowed: Vec<(&str, bool)> = OPTIONS
        .iter()
        .map(|&(name, value, _)| (name, value))
        .collect();
    validate_options(args, &allowed)?;
    let destination = option(args, "-o").ok_or(Error::Invalid("missing -o output"))?;
    if destination == "-" {
        return Err(Error::Invalid("transcode writes a file"));
    }
    let settings = Settings::parse(args)?;
    let ffmpeg = option(args, "--ffmpeg").unwrap_or("ffmpeg");
    // Exclusive create, before decode starts. ffmpeg is then allowed to
    // replace this empty file. An existing path is left untouched.
    fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(destination)
        .map_err(|error| {
            if error.kind() == ErrorKind::AlreadyExists {
                Error::Io(format!("refusing to overwrite {destination}"))
            } else {
                io_error(error)
            }
        })?;
    let mut output = OutputGuard {
        path: destination,
        keep: false,
    };

    let exe = std::env::current_exe().map_err(io_error)?;
    let mut decode = Command::new(exe);
    decode.arg("decode").arg(path).args(["-o", "-"]);
    forward_decode(&mut decode, args);
    decode.stdout(Stdio::piped()).stderr(Stdio::inherit());
    let mut decoder = decode.spawn().map_err(io_error)?;
    let geometry = {
        let stdout = decoder
            .stdout
            .as_mut()
            .ok_or(Error::Io("decoder stdout".into()))?;
        match read_header(stdout) {
            Ok(geometry) => geometry,
            Err(error) => return Err(stop_decoder(&mut decoder, error)),
        }
    };

    let mut encode = Command::new(ffmpeg);
    encode.args([
        "-y", "-v", "error", "-nostdin", "-f", "rawvideo", "-pix_fmt", "rgb24",
    ]);
    encode
        .arg("-s")
        .arg(format!("{}x{}", geometry.width, geometry.height));
    // A timebase of num/den seconds per frame is den/num frames per second.
    encode
        .arg("-r")
        .arg(format!("{}/{}", geometry.den, geometry.num));
    encode.args(["-i", "pipe:0"]);
    settings.apply(&mut encode);
    encode.arg(destination);
    encode
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    let mut encoder = match encode.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = decoder.kill();
            let _ = decoder.wait();
            if error.kind() == ErrorKind::NotFound {
                return Err(Error::Io(format!("ffmpeg not found: {ffmpeg}")));
            }
            return Err(io_error(error));
        }
    };

    if let Err(error) = copy_frames(&mut decoder, &mut encoder, &geometry) {
        let _ = encoder.kill();
        let _ = encoder.wait();
        let _ = decoder.kill();
        let _ = decoder.wait();
        return Err(error);
    }
    let encode_status = encoder.wait().map_err(io_error)?;
    let decode_status = decoder.wait().map_err(io_error)?;
    if !encode_status.success() {
        return Err(Error::Io(format!("ffmpeg failed ({encode_status})")));
    }
    if !decode_status.success() {
        return Err(Error::Io(format!("decode failed ({decode_status})")));
    }
    let bytes = fs::metadata(destination).map_err(io_error)?.len();
    println!("{}", settings.report(bytes, &geometry));
    output.keep = true;
    Ok(())
}

/// Removes a transcode output unless the encode finished.
struct OutputGuard<'a> {
    path: &'a str,
    keep: bool,
}

impl Drop for OutputGuard<'_> {
    fn drop(&mut self) {
        if !self.keep {
            let _ = fs::remove_file(self.path);
        }
    }
}

struct Geometry {
    width: u32,
    height: u32,
    num: u32,
    den: u32,
    frames: u32,
}

enum Settings {
    Svt { preset: i32, crf: i32 },
    Lossless,
}

impl Settings {
    fn parse(args: &[String]) -> Result<Self, Error> {
        let lossless = args.iter().any(|arg| arg == "--lossless");
        let preset = ranged(
            args,
            "--preset",
            -2,
            13,
            "--preset must be an integer from -2 to 13",
        )?;
        let crf = ranged(
            args,
            "--crf",
            0,
            63,
            "--crf must be an integer from 0 to 63",
        )?;
        if lossless && (preset.is_some() || crf.is_some()) {
            return Err(Error::Invalid("--lossless excludes --preset and --crf"));
        }
        if lossless {
            Ok(Self::Lossless)
        } else {
            Ok(Self::Svt {
                preset: preset.unwrap_or(DEFAULT_PRESET),
                crf: crf.unwrap_or(DEFAULT_CRF),
            })
        }
    }

    fn apply(&self, command: &mut Command) {
        match self {
            Self::Svt { preset, crf } => {
                command.args(["-vf", "format=yuv420p", "-c:v", "libsvtav1"]);
                command.arg("-preset").arg(preset.to_string());
                command.arg("-crf").arg(crf.to_string());
            }
            Self::Lossless => {
                command.args([
                    "-vf",
                    "format=gbrp",
                    "-c:v",
                    "libaom-av1",
                    "-cpu-used",
                    "6",
                    "-colorspace",
                    "rgb",
                    "-aom-params",
                    "lossless=1",
                ]);
            }
        }
    }

    fn report(&self, bytes: u64, geometry: &Geometry) -> String {
        let picture = format!(
            "bytes={bytes} frames={} width={} height={}",
            geometry.frames, geometry.width, geometry.height
        );
        match self {
            Self::Svt { preset, crf } => format!(
                "transcode encoder=libsvtav1 preset={preset} crf={crf} pix_fmt=yuv420p {picture}"
            ),
            Self::Lossless => {
                format!("transcode encoder=libaom-av1 lossless=1 cpu-used=6 pix_fmt=gbrp {picture}")
            }
        }
    }
}

fn ranged(
    args: &[String],
    flag: &str,
    min: i32,
    max: i32,
    message: &'static str,
) -> Result<Option<i32>, Error> {
    let Some(text) = option(args, flag) else {
        return Ok(None);
    };
    let value = text.parse::<i32>().map_err(|_| Error::Invalid(message))?;
    if (min..=max).contains(&value) {
        Ok(Some(value))
    } else {
        Err(Error::Invalid(message))
    }
}

fn forward_decode(command: &mut Command, args: &[String]) {
    let mut index = 0;
    while index < args.len() {
        let name = args[index].as_str();
        if let Some((_, takes_value, _)) = OPTIONS
            .iter()
            .copied()
            .find(|(flag, _, decode)| *decode && *flag == name)
        {
            command.arg(name);
            if takes_value {
                index += 1;
                command.arg(&args[index]);
            }
        }
        index += 1;
    }
}

fn read_header(source: &mut impl Read) -> Result<Geometry, Error> {
    let mut header = [0u8; RGBV_HEADER];
    source
        .read_exact(&mut header)
        .map_err(|_| Error::Invalid("decoder produced no RGBV header"))?;
    if &header[..4] != b"RGBV" {
        return Err(Error::Invalid("decoder output is not RGBV"));
    }
    let field = |i: usize| {
        u32::from_le_bytes([
            header[4 + 4 * i],
            header[5 + 4 * i],
            header[6 + 4 * i],
            header[7 + 4 * i],
        ])
    };
    let (width, height, num, den, frames) = (field(0), field(1), field(2), field(3), field(4));
    if width == 0 || height == 0 || num == 0 || den == 0 {
        return Err(Error::Invalid("RGBV header"));
    }
    Ok(Geometry {
        width,
        height,
        num,
        den,
        frames,
    })
}

fn copy_frames(decoder: &mut Child, encoder: &mut Child, geometry: &Geometry) -> Result<(), Error> {
    let mut source = decoder
        .stdout
        .take()
        .ok_or(Error::Io("decoder stdout".into()))?;
    let mut sink = encoder
        .stdin
        .take()
        .ok_or(Error::Io("encoder stdin".into()))?;
    let frame_bytes = (geometry.width as usize)
        .checked_mul(geometry.height as usize)
        .and_then(|pixels| pixels.checked_mul(3))
        .ok_or(Error::Limit("decode output size"))?;
    let mut frame = Vec::new();
    frame
        .try_reserve_exact(frame_bytes)
        .map_err(|_| Error::Limit("decode output size"))?;
    frame.resize(frame_bytes, 0);
    for _ in 0..geometry.frames {
        source.read_exact(&mut frame).map_err(|error| {
            if error.kind() == ErrorKind::UnexpectedEof {
                Error::Io("decoder ended before the RGBV frame count".into())
            } else {
                io_error(error)
            }
        })?;
        sink.write_all(&frame)
            .and_then(|()| sink.flush())
            .map_err(|error| Error::Io(format!("encoder stopped reading: {error}")))?;
    }
    let mut extra = [0u8; 1];
    match source.read(&mut extra) {
        Ok(0) => Ok(()),
        Ok(_) => Err(Error::Io("decoder wrote past the RGBV frame count".into())),
        Err(error) => Err(io_error(error)),
    }
}

fn stop_decoder(decoder: &mut Child, fallback: Error) -> Error {
    let _ = decoder.kill();
    match decoder.wait() {
        Ok(status) if !status.success() => Error::Io(format!("decode failed ({status})")),
        _ => fallback,
    }
}
