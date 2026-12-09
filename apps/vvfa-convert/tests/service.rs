// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! End-to-end: start `vvfa-convertd`, upload fixtures, decode the returned `.vvfa`
//! and require every sample to equal the source. Skips when ffmpeg is absent.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use vvf_container::audio::{stream::Decoder, Limits};

/// (label, upload, expected widened samples, rate, channels, ffprobe codec)
type Case<'a> = (&'a str, Vec<u8>, &'a [i32], u32, u16, &'a str);

fn have_ffmpeg() -> bool {
    ["ffmpeg", "ffprobe"].iter().all(|t| {
        Command::new(t)
            .arg("-version")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    })
}

struct Server {
    child: Child,
    address: String,
}

impl Server {
    fn start(extra: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_vvfa-convertd"))
            .args(["--listen", "127.0.0.1:0", "--jobs", "2"])
            .args(extra)
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("start server");
        let mut line = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let address = line
            .split_whitespace()
            .find_map(|w| w.strip_prefix("listening="))
            .expect("listening line")
            .to_owned();
        Self { child, address }
    }

    fn request(&self, head: &str, body: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
        let mut s = TcpStream::connect(&self.address).unwrap();
        s.write_all(head.as_bytes()).unwrap();
        let _ = s.write_all(body);
        let mut raw = Vec::new();
        s.read_to_end(&mut raw).unwrap();
        let split = raw
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .expect("response head");
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut lines = head.lines();
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .filter_map(|l| l.split_once(':'))
            .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
            .collect();
        (status, headers, raw[split + 4..].to_vec())
    }

    fn convert(&self, query: &str, body: &[u8]) -> (u16, Vec<(String, String)>, Vec<u8>) {
        self.request(
            &format!(
                "POST /convert?{query} HTTP/1.1\r\nHost: test\r\nContent-Length: {}\r\n\r\n",
                body.len()
            ),
            body,
        )
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> &'a str {
    headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

/// A WAV file of interleaved samples; `float` selects IEEE format 3.
fn wav(rate: u32, channels: u16, bits: u16, float: bool, data: &[u8]) -> Vec<u8> {
    let mut w = Vec::new();
    let align = channels * bits / 8;
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&(if float { 3u16 } else { 1 }).to_le_bytes());
    w.extend_from_slice(&channels.to_le_bytes());
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
    w.extend_from_slice(&align.to_le_bytes());
    w.extend_from_slice(&bits.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&(data.len() as u32).to_le_bytes());
    w.extend_from_slice(data);
    w
}

/// Deterministic signal: a chirp plus noise, full-scale peaks included.
fn signal(n: usize, peak: i64) -> Vec<i64> {
    let mut seed = 12345u64;
    (0..n)
        .map(|i| {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            let noise = ((seed >> 40) as i64 % 64) - 32;
            let t = i as f64 / 48_000.0;
            let v = (0.6 * (t * 2000.0 * (1.0 + t)).sin() * peak as f64) as i64 + noise;
            if i % 997 == 0 {
                if i % 2 == 0 {
                    peak
                } else {
                    -peak - 1
                }
            } else {
                v.clamp(-peak - 1, peak)
            }
        })
        .collect()
}

fn decode(vvfa: &[u8]) -> (u32, u16, u64, Vec<i32>) {
    let mut d = Decoder::new(
        vvfa,
        Limits {
            max_bytes: 1 << 30,
            max_samples: 1 << 28,
        },
    )
    .expect("valid vvfa");
    let h = d.header();
    let mut samples = Vec::new();
    while let Some(block) = d.next_block().unwrap() {
        samples.extend(block.samples);
    }
    (h.rate, h.channels, h.frames, samples)
}

fn ffmpeg(dir: &Path, input: &[u8], args: &[&str], out: &str) -> Vec<u8> {
    let src = dir.join("src.wav");
    std::fs::write(&src, input).unwrap();
    let dst = dir.join(out);
    let _ = std::fs::remove_file(&dst);
    let ok = Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-i"])
        .arg(&src)
        .args(args)
        .arg(&dst)
        .status()
        .unwrap()
        .success();
    assert!(ok, "ffmpeg {args:?}");
    std::fs::read(dst).unwrap()
}

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("vvfa-convert-test-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn lossless_inputs_round_trip_exactly() {
    if !have_ffmpeg() {
        eprintln!("skipping: ffmpeg/ffprobe not found");
        return;
    }
    let dir = scratch("roundtrip");
    let server = Server::start(&[]);
    let frames = 30_000;

    let s16: Vec<i32> = signal(frames * 2, i16::MAX as i64)
        .iter()
        .map(|&v| v as i32)
        .collect();
    let s16_wav = wav(
        48_000,
        2,
        16,
        false,
        &s16.iter()
            .flat_map(|&v| (v as i16).to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let s24: Vec<i32> = signal(frames * 3, (1 << 23) - 1)
        .iter()
        .map(|&v| v as i32)
        .collect();
    let s24_wav = wav(
        96_000,
        3,
        24,
        false,
        &s24.iter()
            .flat_map(|&v| v.to_le_bytes()[..3].to_vec())
            .collect::<Vec<_>>(),
    );
    let u8s: Vec<i32> = signal(frames, 127).iter().map(|&v| v as i32).collect();
    let u8_wav = wav(
        22_050,
        1,
        8,
        false,
        &u8s.iter().map(|&v| (v + 128) as u8).collect::<Vec<_>>(),
    );
    let floats: Vec<f32> = (0..frames * 2)
        .map(|i| {
            if i == 7 {
                -0.0
            } else {
                ((i as f32) * 0.013).sin() * 0.9
            }
        })
        .collect();
    let f32_wav = wav(
        44_100,
        2,
        32,
        true,
        &floats
            .iter()
            .flat_map(|v| v.to_le_bytes())
            .collect::<Vec<_>>(),
    );
    let f32_bits: Vec<i32> = floats.iter().map(|v| v.to_bits() as i32).collect();

    let cases: Vec<Case> = vec![
        ("s16 wav", s16_wav.clone(), &s16, 48_000, 2, "pcm_s16le"),
        (
            "s16 flac",
            ffmpeg(&dir, &s16_wav, &["-c:a", "flac"], "a.flac"),
            &s16,
            48_000,
            2,
            "flac",
        ),
        ("s24 wav", s24_wav.clone(), &s24, 96_000, 3, "pcm_s24le"),
        (
            "s24 flac",
            ffmpeg(&dir, &s24_wav, &["-c:a", "flac"], "b.flac"),
            &s24,
            96_000,
            3,
            "flac",
        ),
        (
            "s24 aiff",
            ffmpeg(&dir, &s24_wav, &["-c:a", "pcm_s24be"], "c.aiff"),
            &s24,
            96_000,
            3,
            "pcm_s24be",
        ),
        (
            "s16 alac",
            ffmpeg(&dir, &s16_wav, &["-c:a", "alac"], "d.m4a"),
            &s16,
            48_000,
            2,
            "alac",
        ),
        ("u8 wav", u8_wav, &u8s, 22_050, 1, "pcm_u8"),
        ("f32 wav", f32_wav, &f32_bits, 44_100, 2, "pcm_f32le"),
    ];
    for (label, body, expected, rate, channels, codec) in cases {
        let (status, headers, vvfa) =
            server.convert("profile=balanced&name=Track%2001.flac", &body);
        assert_eq!(status, 200, "{label}: {}", String::from_utf8_lossy(&vvfa));
        assert_eq!(header(&headers, "x-vvfa-verified"), "exact", "{label}");
        assert_eq!(header(&headers, "x-vvfa-source-codec"), codec, "{label}");
        assert_eq!(
            header(&headers, "content-disposition"),
            "attachment; filename=\"Track 01.vvfa\""
        );
        let (r, c, f, samples) = decode(&vvfa);
        assert_eq!(
            (r, c, f),
            (
                rate,
                channels,
                (expected.len() / usize::from(channels)) as u64
            ),
            "{label}"
        );
        assert!(samples == expected, "{label}: decoded samples differ");
    }
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn refuses_what_it_cannot_keep_exactly() {
    if !have_ffmpeg() {
        eprintln!("skipping: ffmpeg/ffprobe not found");
        return;
    }
    let server = Server::start(&["--max-upload-mib", "1"]);
    let (status, _, body) = server.convert("", b"#EXTM3U\n#EXTINF:1,\nfile:///etc/passwd\n");
    assert_eq!(status, 415, "{}", String::from_utf8_lossy(&body));
    let (status, _, _) = server.convert("", b"ffconcat version 1.0\nfile '/etc/passwd'\n");
    assert_eq!(status, 415);
    let (status, _, _) = server.convert("", b"RIFF\x10\0\0\0WAVEgarbage!");
    assert_eq!(status, 400);
    let alaw = {
        let dir = scratch("alaw");
        let pcm = wav(
            8000,
            1,
            16,
            false,
            &signal(8000, 20_000)
                .iter()
                .flat_map(|&v| (v as i16).to_le_bytes())
                .collect::<Vec<_>>(),
        );
        let out = ffmpeg(&dir, &pcm, &["-c:a", "pcm_alaw"], "a.wav");
        let _ = std::fs::remove_dir_all(dir);
        out
    };
    let (status, _, body) = server.convert("", &alaw);
    assert_eq!(status, 415, "{}", String::from_utf8_lossy(&body));
    let (status, _, _) = server.convert("profile=fast", b"RIFF");
    assert_eq!(status, 400);
    let (status, _, _) = server.request(
        "POST /convert HTTP/1.1\r\nContent-Length: 2000000\r\n\r\n",
        b"",
    );
    assert_eq!(status, 413);
    let (status, _, _) = server.request(
        "POST /convert HTTP/1.1\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"0\r\n\r\n",
    );
    assert_eq!(status, 411);
    let (status, _, _) = server.request("GET /../../etc/passwd HTTP/1.1\r\n\r\n", b"");
    assert_eq!(status, 404);
    let (status, _, _) = server.request(
        "GET /.well-known/brave-rewards-verification.txt HTTP/1.1\r\n\r\n",
        b"",
    );
    assert_eq!(status, 404);
}

#[test]
fn serves_the_page_and_the_brave_verification_file() {
    if !have_ffmpeg() {
        eprintln!("skipping: ffmpeg/ffprobe not found");
        return;
    }
    let dir = scratch("brave");
    let token = dir.join("brave-rewards-verification.txt");
    std::fs::write(
        &token,
        "This is a Brave Creators publisher verification file.\n",
    )
    .unwrap();
    let server = Server::start(&["--brave-verification", token.to_str().unwrap()]);
    let (status, headers, page) = server.request("GET / HTTP/1.1\r\n\r\n", b"");
    assert_eq!(status, 200);
    assert!(header(&headers, "content-security-policy").contains("script-src 'self'"));
    let page = String::from_utf8(page).unwrap();
    assert!(page.contains("Support VVF with BAT") && !page.contains("{{"));
    let (status, _, js) = server.request("GET /app.js HTTP/1.1\r\n\r\n", b"");
    assert_eq!((status, js.is_empty()), (200, false));
    let (status, _, body) = server.request(
        "GET /.well-known/brave-rewards-verification.txt HTTP/1.1\r\n\r\n",
        b"",
    );
    assert_eq!(status, 200);
    assert_eq!(body, std::fs::read(&token).unwrap());
    let (status, _, _) = server.request("DELETE / HTTP/1.1\r\n\r\n", b"");
    assert_eq!(status, 405);
    let _ = std::fs::remove_dir_all(dir);
}
