// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! One conversion: untrusted lossless audio in, verified `.vvfa` out.
//!
//! 1. The container is identified by its magic bytes and ffmpeg is forced to
//!    that demuxer with only the `file` protocol, so playlists, concat lists
//!    and network references in an upload are never followed.
//! 2. ffprobe must report a lossless codec; its first audio stream is decoded
//!    to raw PCM in the narrowest container that holds every bit.
//! 3. Samples are widened exactly as `vvf-audio encode input.wav` widens WAV
//!    samples (sign-extended integers, re-centred 8-bit, float bit patterns),
//!    so the output equals what the CLI writes for the same PCM.
//! 4. The `.vvfa` is decoded again and compared sample by sample with the PCM
//!    before it is returned. Nothing unverified leaves the service.
use std::fs::File;
use std::io::{BufReader, BufWriter, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};
use vvf_container::audio::{
    parallel::{encode_pcm, ParallelOptions},
    stream::{Decoder, Header},
    Format, Limits, Options, MAX_CHANNELS,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Profile {
    Default,
    Balanced,
    Archival,
}

impl Profile {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "default" => Some(Self::Default),
            "balanced" => Some(Self::Balanced),
            "archival" => Some(Self::Archival),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Balanced => "balanced",
            Self::Archival => "archival",
        }
    }
    fn options(self) -> Options {
        match self {
            Self::Default => Options::default(),
            Self::Balanced => Options::balanced(),
            Self::Archival => Options::archival(),
        }
    }
}

/// Why a conversion did not produce a file; each maps to an HTTP status.
#[derive(Debug)]
pub enum Failure {
    /// The upload is not a lossless audio file this service accepts (415).
    Unsupported(String),
    /// The upload is malformed (400).
    Invalid(String),
    /// The decoded audio exceeds the service's limits (413).
    TooLarge(String),
    /// A tool or the codec failed, or verification did not match (500).
    Internal(String),
}

impl Failure {
    pub fn status(&self) -> (u16, &'static str) {
        match self {
            Self::Unsupported(_) => (415, "Unsupported Media Type"),
            Self::Invalid(_) => (400, "Bad Request"),
            Self::TooLarge(_) => (413, "Content Too Large"),
            Self::Internal(_) => (500, "Internal Server Error"),
        }
    }
    pub fn message(&self) -> &str {
        match self {
            Self::Unsupported(m) | Self::Invalid(m) | Self::TooLarge(m) | Self::Internal(m) => m,
        }
    }
}

pub struct Tools {
    pub ffmpeg: PathBuf,
    pub ffprobe: PathBuf,
    pub timeout: Duration,
    pub workers: usize,
    /// Upper bound on interleaved samples (frames × channels) per conversion.
    pub max_samples: u64,
}

#[derive(Debug)]
pub struct Converted {
    pub path: PathBuf,
    pub bytes: u64,
    pub pcm_bytes: u64,
    pub frames: u64,
    pub channels: u16,
    pub rate: u32,
    pub format: Format,
    pub source_codec: String,
    pub source_bits: u32,
    pub encode_ms: u128,
    pub verify_ms: u128,
}

/// The ffmpeg demuxer for a recognised lossless container, from its first bytes.
pub fn sniff(head: &[u8]) -> Option<&'static str> {
    let at = |range: std::ops::Range<usize>| head.get(range);
    match at(0..4)? {
        b"RIFF" | b"RF64" | b"BW64" if at(8..12) == Some(b"WAVE") => Some("wav"),
        b"fLaC" => Some("flac"),
        b"FORM" if matches!(at(8..12), Some(b"AIFF") | Some(b"AIFC")) => Some("aiff"),
        b"wvpk" => Some("wv"),
        b"TTA1" => Some("tta"),
        b"MAC " => Some("ape"),
        b"tBaK" => Some("tak"),
        _ if at(4..8) == Some(b"ftyp") => Some("mov"),
        _ => None,
    }
}

/// Codecs whose decoded PCM is the stored signal, bit for bit.
pub fn lossless_codec(codec: &str) -> bool {
    match codec {
        "flac" | "alac" | "wavpack" | "tta" | "ape" | "tak" | "mlp" | "truehd" | "mp4als" => true,
        // A-law and mu-law are companded (lossy); 64-bit words do not fit VVFA's 32-bit samples.
        "pcm_alaw" | "pcm_mulaw" | "pcm_vidc" => false,
        c => c.starts_with("pcm_") && !c.contains("64"),
    }
}

#[derive(Debug, Default)]
struct Probe {
    codec: String,
    sample_fmt: String,
    rate: u32,
    channels: u16,
    bits_per_sample: u32,
    bits_per_raw_sample: u32,
}

fn parse_probe(text: &str) -> Probe {
    let mut p = Probe::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let number = || value.trim().parse().unwrap_or(0);
        match key.trim() {
            "codec_name" => p.codec = value.trim().to_owned(),
            "sample_fmt" => p.sample_fmt = value.trim().to_owned(),
            "sample_rate" => p.rate = number(),
            "channels" => p.channels = number() as u16,
            "bits_per_sample" => p.bits_per_sample = number(),
            "bits_per_raw_sample" => p.bits_per_raw_sample = number(),
            _ => {}
        }
    }
    p
}

/// Raw PCM layout chosen for a probed stream: (ffmpeg codec/format, bytes per sample, VVFA format).
fn layout(p: &Probe) -> Result<(&'static str, usize, Format, u32), Failure> {
    let declared = if p.bits_per_raw_sample > 0 {
        p.bits_per_raw_sample
    } else {
        p.bits_per_sample
    };
    Ok(match p.sample_fmt.trim_end_matches('p') {
        "u8" => ("u8", 1, Format::I32, 8),
        "s16" => ("s16le", 2, Format::I32, 16),
        // ffmpeg left-aligns narrower samples in s32; s24 keeps every bit only when the
        // stream declares at most 24 significant bits. A second hash check confirms it.
        "s32" if (1..=24).contains(&declared) => ("s24le", 3, Format::I32, declared),
        "s32" => ("s32le", 4, Format::I32, 32),
        "flt" => ("f32le", 4, Format::F32Bits, 32),
        "dbl" => {
            return Err(Failure::Unsupported(
                "64-bit float audio does not fit VVFA's 32-bit samples".into(),
            ))
        }
        "s64" => {
            return Err(Failure::Unsupported(
                "64-bit integer audio does not fit VVFA's 32-bit samples".into(),
            ))
        }
        other => {
            return Err(Failure::Unsupported(format!(
                "unsupported sample format {other:?}"
            )))
        }
    })
}

/// Run a tool with a wall-clock limit; returns stdout, or the tail of stderr on failure.
fn run(mut command: Command, timeout: Duration) -> Result<String, String> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot start {:?}: {e}", command.get_program()))?;
    let mut out = child.stdout.take().expect("piped stdout");
    let mut err = child.stderr.take().expect("piped stderr");
    let out_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = out.by_ref().take(1 << 20).read_to_string(&mut s);
        s
    });
    let err_reader = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = err.by_ref().take(64 << 10).read_to_string(&mut s);
        s
    });
    let start = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() > timeout => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{:?} timed out after {} s",
                    command.get_program(),
                    timeout.as_secs()
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(20)),
            Err(e) => return Err(e.to_string()),
        }
    };
    let stdout = out_reader.join().unwrap_or_default();
    let stderr = err_reader.join().unwrap_or_default();
    if status.success() {
        Ok(stdout)
    } else {
        let tail: String = stderr
            .lines()
            .rev()
            .take(3)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        Err(if tail.is_empty() {
            format!("exited with {status}")
        } else {
            tail
        })
    }
}

fn file_url(path: &Path) -> String {
    format!("file:{}", path.display())
}

fn ffmpeg_input(tools: &Tools, demuxer: &str, input: &Path) -> Command {
    let mut c = Command::new(&tools.ffmpeg);
    c.args([
        "-nostdin",
        "-hide_banner",
        "-v",
        "error",
        "-threads",
        "1",
        "-protocol_whitelist",
        "file",
        "-f",
        demuxer,
        "-i",
    ])
    .arg(file_url(input))
    .args(["-map", "0:a:0", "-vn", "-sn", "-dn"]);
    c
}

/// SHA-256 of a stream's samples as left-aligned s32, computed by ffmpeg.
fn s32_hash(tools: &Tools, mut command: Command) -> Result<String, Failure> {
    command.args(["-c:a", "pcm_s32le", "-f", "hash", "-hash", "sha256", "-"]);
    let out = run(command, tools.timeout).map_err(Failure::Internal)?;
    out.lines()
        .find_map(|l| l.strip_prefix("SHA256="))
        .map(str::to_owned)
        .ok_or_else(|| Failure::Internal("ffmpeg printed no hash".into()))
}

/// Interleaved PCM of `bytes` per sample, widened to little-endian 32-bit words.
pub struct Widen<R> {
    input: R,
    bytes: usize,
    raw: Vec<u8>,
    out: Vec<u8>,
    at: usize,
}

impl<R: Read> Widen<R> {
    pub fn new(input: R, bytes: usize) -> Self {
        Self {
            input,
            bytes,
            raw: Vec::new(),
            out: Vec::new(),
            at: 0,
        }
    }
}

impl<R: Read> Read for Widen<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.at == self.out.len() {
            self.raw.resize(4096 * self.bytes, 0);
            let mut filled = 0;
            while filled < self.raw.len() {
                match self.input.read(&mut self.raw[filled..])? {
                    0 => break,
                    n => filled += n,
                }
            }
            if filled % self.bytes != 0 {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "partial PCM sample",
                ));
            }
            self.out.clear();
            self.at = 0;
            for s in self.raw[..filled].chunks_exact(self.bytes) {
                let v = match self.bytes {
                    1 => i32::from(s[0]) - 128,
                    2 => i32::from(i16::from_le_bytes([s[0], s[1]])),
                    3 => i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8,
                    _ => i32::from_le_bytes([s[0], s[1], s[2], s[3]]),
                };
                self.out.extend_from_slice(&v.to_le_bytes());
            }
            if self.out.is_empty() {
                return Ok(0);
            }
        }
        let n = buf.len().min(self.out.len() - self.at);
        buf[..n].copy_from_slice(&self.out[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// Convert `input` (inside the job directory `dir`) to `dir/output.vvfa`.
pub fn convert(
    tools: &Tools,
    dir: &Path,
    input: &Path,
    profile: Profile,
) -> Result<Converted, Failure> {
    let mut head = [0u8; 12];
    let got = File::open(input)
        .and_then(|mut f| f.read(&mut head))
        .map_err(|e| Failure::Internal(e.to_string()))?;
    let demuxer = sniff(&head[..got]).ok_or_else(|| {
        Failure::Unsupported("not a recognised lossless container (WAV, FLAC, AIFF, ALAC/M4A, WavPack, TTA, APE or TAK)".into())
    })?;

    let mut probe = Command::new(&tools.ffprobe);
    probe
        .args([
            "-v",
            "error",
            "-protocol_whitelist",
            "file",
            "-f",
            demuxer,
            "-select_streams",
            "a:0",
        ])
        .args([
            "-show_entries",
            "stream=codec_name,sample_fmt,sample_rate,channels,bits_per_sample,bits_per_raw_sample",
        ])
        .args(["-of", "default=nw=1"])
        .arg(file_url(input));
    let p = parse_probe(
        &run(probe, tools.timeout)
            .map_err(|e| Failure::Invalid(format!("unreadable audio: {e}")))?,
    );
    if p.codec.is_empty() {
        return Err(Failure::Invalid("no audio stream".into()));
    }
    if !lossless_codec(&p.codec) {
        return Err(Failure::Unsupported(format!(
            "{} is not a lossless codec; converting it would only preserve its decoded output",
            p.codec
        )));
    }
    if p.rate == 0 || p.channels == 0 || usize::from(p.channels) > MAX_CHANNELS {
        return Err(Failure::Unsupported(format!(
            "unsupported rate {} or channel count {}",
            p.rate, p.channels
        )));
    }
    let (raw_format, bytes, format, bits) = layout(&p)?;

    let pcm = dir.join("pcm.raw");
    let mut decode = ffmpeg_input(tools, demuxer, input);
    decode
        .args(["-c:a", &format!("pcm_{raw_format}"), "-f", raw_format, "-y"])
        .arg(file_url(&pcm));
    run(decode, tools.timeout).map_err(|e| Failure::Invalid(format!("decode failed: {e}")))?;

    if raw_format == "s24le" {
        // Prove no bit was dropped narrowing s32 to s24: both sides re-widened by ffmpeg must hash equal.
        let source = s32_hash(tools, ffmpeg_input(tools, demuxer, input))?;
        let mut narrowed = Command::new(&tools.ffmpeg);
        narrowed
            .args([
                "-nostdin",
                "-hide_banner",
                "-v",
                "error",
                "-protocol_whitelist",
                "file",
                "-f",
                "s24le",
            ])
            .args([
                "-ar",
                &p.rate.to_string(),
                "-ac",
                &p.channels.to_string(),
                "-i",
            ])
            .arg(file_url(&pcm));
        if s32_hash(tools, narrowed)? != source {
            return Err(Failure::Internal("24-bit narrowing would lose bits".into()));
        }
    }

    let pcm_bytes = std::fs::metadata(&pcm)
        .map_err(|e| Failure::Internal(e.to_string()))?
        .len();
    let stride = bytes as u64 * u64::from(p.channels);
    if pcm_bytes == 0 || pcm_bytes % stride != 0 {
        return Err(Failure::Invalid(
            "decoded audio is empty or ends in a partial frame".into(),
        ));
    }
    let frames = pcm_bytes / stride;
    let samples = frames * u64::from(p.channels);
    if samples > tools.max_samples {
        return Err(Failure::TooLarge(format!(
            "{samples} samples exceed this service's limit of {}",
            tools.max_samples
        )));
    }
    let header = Header {
        rate: p.rate,
        channels: p.channels,
        format,
        frames,
    };
    let limits = Limits {
        max_samples: usize::try_from(samples)
            .map_err(|_| Failure::TooLarge("too many samples".into()))?,
        max_bytes: usize::try_from(samples.saturating_mul(8).saturating_add(1 << 20))
            .unwrap_or(usize::MAX),
    };

    let output = dir.join("output.vvfa");
    let open_pcm = || {
        File::open(&pcm)
            .map(|f| Widen::new(BufReader::new(f), bytes))
            .map_err(|e| Failure::Internal(e.to_string()))
    };
    let started = Instant::now();
    let sink = BufWriter::new(File::create(&output).map_err(|e| Failure::Internal(e.to_string()))?);
    let workers = ParallelOptions {
        workers: tools.workers.max(1),
        ..ParallelOptions::default()
    };
    let (mut sink, _) = encode_pcm(
        open_pcm()?,
        sink,
        header,
        profile.options(),
        limits,
        workers,
    )
    .map_err(|e| Failure::Internal(format!("encode failed: {e}")))?;
    std::io::Write::flush(&mut sink).map_err(|e| Failure::Internal(e.to_string()))?;
    sink.get_ref()
        .sync_all()
        .map_err(|e| Failure::Internal(e.to_string()))?;
    drop(sink);
    let encode_ms = started.elapsed().as_millis();

    let started = Instant::now();
    verify(&output, open_pcm()?, header, limits)?;
    let verify_ms = started.elapsed().as_millis();
    let out_bytes = std::fs::metadata(&output)
        .map_err(|e| Failure::Internal(e.to_string()))?
        .len();
    Ok(Converted {
        path: output,
        bytes: out_bytes,
        pcm_bytes,
        frames,
        channels: p.channels,
        rate: p.rate,
        format,
        source_codec: p.codec,
        source_bits: bits,
        encode_ms,
        verify_ms,
    })
}

/// Decode `vvfa` and require every sample to equal the widened source.
fn verify(
    vvfa: &Path,
    mut source: impl Read,
    expected: Header,
    limits: Limits,
) -> Result<(), Failure> {
    let bad = |m: &str| Failure::Internal(format!("verification failed: {m}"));
    let file = File::open(vvfa).map_err(|e| Failure::Internal(e.to_string()))?;
    let mut decoder = Decoder::new(BufReader::new(file), limits).map_err(bad)?;
    let h = decoder.header();
    if (h.rate, h.channels, h.format, h.frames)
        != (
            expected.rate,
            expected.channels,
            expected.format,
            expected.frames,
        )
    {
        return Err(bad("header differs from the source"));
    }
    let mut word = [0u8; 4];
    let mut decoded = 0u64;
    while let Some(block) = decoder.next_block().map_err(bad)? {
        for sample in block.samples {
            source
                .read_exact(&mut word)
                .map_err(|_| bad("decoded more samples than the source has"))?;
            if i32::from_le_bytes(word) != sample {
                return Err(bad("a decoded sample differs from the source"));
            }
            decoded += 1;
        }
    }
    if decoded != expected.frames * u64::from(expected.channels)
        || source
            .read(&mut word)
            .map_err(|e| Failure::Internal(e.to_string()))?
            != 0
    {
        return Err(bad("decoded fewer samples than the source has"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sniffs_lossless_containers_and_nothing_else() {
        assert_eq!(sniff(b"RIFF\0\0\0\0WAVEfmt "), Some("wav"));
        assert_eq!(sniff(b"RF64\xff\xff\xff\xffWAVEds64"), Some("wav"));
        assert_eq!(sniff(b"fLaC\0\0\0\x22"), Some("flac"));
        assert_eq!(sniff(b"FORM\0\0\0\0AIFC"), Some("aiff"));
        assert_eq!(sniff(b"\0\0\0\x20ftypM4A "), Some("mov"));
        assert_eq!(sniff(b"wvpk"), Some("wv"));
        assert_eq!(sniff(b"RIFF\0\0\0\0AVI "), None);
        assert_eq!(sniff(b"#EXTM3U\n"), None);
        assert_eq!(sniff(b"ffconcat"), None);
        assert_eq!(sniff(b"ID3\x04"), None);
        assert_eq!(sniff(b""), None);
    }

    #[test]
    fn only_lossless_codecs_pass() {
        for c in [
            "flac",
            "alac",
            "wavpack",
            "pcm_s16le",
            "pcm_s24be",
            "pcm_f32le",
            "pcm_u8",
        ] {
            assert!(lossless_codec(c), "{c}");
        }
        for c in [
            "mp3",
            "aac",
            "opus",
            "vorbis",
            "pcm_alaw",
            "pcm_mulaw",
            "pcm_f64le",
            "pcm_s64le",
            "",
        ] {
            assert!(!lossless_codec(c), "{c}");
        }
    }

    #[test]
    fn layout_keeps_every_bit() {
        let p = |fmt: &str, raw: u32, bits: u32| Probe {
            sample_fmt: fmt.into(),
            bits_per_raw_sample: raw,
            bits_per_sample: bits,
            ..Probe::default()
        };
        assert_eq!(layout(&p("s16p", 16, 0)).unwrap().0, "s16le");
        assert_eq!(layout(&p("s32", 24, 0)).unwrap().0, "s24le");
        assert_eq!(layout(&p("s32p", 0, 24)).unwrap().0, "s24le");
        assert_eq!(layout(&p("s32", 0, 0)).unwrap().0, "s32le");
        assert_eq!(layout(&p("s32", 32, 32)).unwrap().0, "s32le");
        assert_eq!(layout(&p("u8", 0, 8)).unwrap().0, "u8");
        assert_eq!(layout(&p("fltp", 0, 0)).unwrap().2, Format::F32Bits);
        assert!(matches!(
            layout(&p("dbl", 0, 64)),
            Err(Failure::Unsupported(_))
        ));
    }

    #[test]
    fn widening_matches_the_cli() {
        let mut out = Vec::new();
        Widen::new(&[0u8, 128, 255][..], 1)
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(
            out,
            [-128i32, 0, 127]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let mut out = Vec::new();
        Widen::new(&[0xff, 0xff, 0x7f, 0, 0, 0x80][..], 3)
            .read_to_end(&mut out)
            .unwrap();
        assert_eq!(
            out,
            [0x7f_ffffi32, -0x80_0000]
                .iter()
                .flat_map(|v| v.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let mut out = Vec::new();
        assert!(Widen::new(&[1u8, 2, 3][..], 2)
            .read_to_end(&mut out)
            .is_err());
    }

    #[test]
    fn probe_output_parses() {
        let p = parse_probe("codec_name=flac\nsample_fmt=s32\nsample_rate=96000\nchannels=2\nbits_per_sample=0\nbits_per_raw_sample=24\n");
        assert_eq!(
            (p.codec.as_str(), p.rate, p.channels, p.bits_per_raw_sample),
            ("flac", 96000, 2, 24)
        );
    }
}
