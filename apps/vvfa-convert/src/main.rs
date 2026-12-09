// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! `vvfa-convertd`: a hosted converter from lossless audio to verified `.vvfa`.
//!
//! Serves a drop-a-file page at `/`, converts `POST /convert` bodies, and can
//! publish a Brave Creators verification file so visitors using Brave Rewards
//! can tip the site in BAT. Standard library only; run it behind a TLS proxy.
mod convert;
mod http;

use convert::{Converted, Profile, Tools};
use http::{HeadError, Request, Response};
use std::fs::File;
use std::io::{BufReader, BufWriter, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const PAGE: &str = include_str!("page.html");
const SCRIPT: &str = include_str!("app.js");
const BRAVE_PATH: &str = "/.well-known/brave-rewards-verification.txt";
const PAGE_CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; connect-src 'self'; form-action 'none'; frame-ancestors 'none'; base-uri 'none'";
const USAGE: &str = "vvfa-convertd [--listen 127.0.0.1:8080] [--max-upload-mib 512] [--max-minutes 180] [--jobs 2] [--workers-per-job 2] [--max-connections 16] [--queue-seconds 60] [--tool-timeout-seconds 600] [--ffmpeg PATH] [--ffprobe PATH] [--temp-dir DIR] [--brave-verification FILE] [--default-profile default|balanced|archival]";

struct Config {
    listen: String,
    max_upload: u64,
    max_minutes: u64,
    jobs: usize,
    workers: usize,
    max_connections: usize,
    queue_wait: Duration,
    tool_timeout: Duration,
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
    temp: PathBuf,
    brave: Option<String>,
    profile: Profile,
}

fn parse_args(args: &[String]) -> Result<Config, String> {
    let mut c = Config {
        listen: "127.0.0.1:8080".into(),
        max_upload: 512 << 20,
        max_minutes: 180,
        jobs: 2,
        workers: 2,
        max_connections: 16,
        queue_wait: Duration::from_secs(60),
        tool_timeout: Duration::from_secs(600),
        ffmpeg: "ffmpeg".into(),
        ffprobe: "ffprobe".into(),
        temp: std::env::temp_dir(),
        brave: None,
        profile: Profile::Balanced,
    };
    let mut i = 0;
    while i < args.len() {
        let name = args[i].as_str();
        if name == "--help" || name == "-h" {
            return Err(USAGE.into());
        }
        let value = args
            .get(i + 1)
            .ok_or_else(|| format!("{name} needs a value\n{USAGE}"))?;
        let number = |lo: u64, hi: u64| -> Result<u64, String> {
            value
                .parse::<u64>()
                .ok()
                .filter(|v| (lo..=hi).contains(v))
                .ok_or_else(|| format!("{name} must be {lo}..={hi}"))
        };
        match name {
            "--listen" => c.listen = value.clone(),
            "--max-upload-mib" => c.max_upload = number(1, 1 << 20)? << 20,
            "--max-minutes" => c.max_minutes = number(1, 24 * 60)?,
            "--jobs" => c.jobs = number(1, 64)? as usize,
            "--workers-per-job" => c.workers = number(1, 32)? as usize,
            "--max-connections" => c.max_connections = number(1, 4096)? as usize,
            "--queue-seconds" => c.queue_wait = Duration::from_secs(number(1, 3600)?),
            "--tool-timeout-seconds" => c.tool_timeout = Duration::from_secs(number(1, 86_400)?),
            "--ffmpeg" => c.ffmpeg = value.into(),
            "--ffprobe" => c.ffprobe = value.into(),
            "--temp-dir" => c.temp = value.into(),
            "--brave-verification" => {
                let text = std::fs::read_to_string(value)
                    .map_err(|e| format!("--brave-verification {value}: {e}"))?;
                if text.len() > 8192 {
                    return Err("--brave-verification file is larger than 8 KiB".into());
                }
                c.brave = Some(text);
            }
            "--default-profile" => {
                c.profile = Profile::parse(value)
                    .ok_or("--default-profile must be default, balanced or archival")?
            }
            _ => return Err(format!("unknown option {name}\n{USAGE}")),
        }
        i += 2;
    }
    Ok(c)
}

/// Counting semaphore with a bounded wait.
struct Slots {
    free: Mutex<usize>,
    ready: Condvar,
}

struct Permit<'a>(&'a Slots);

impl Slots {
    fn acquire(&self, wait: Duration) -> Option<Permit<'_>> {
        let deadline = Instant::now() + wait;
        let mut free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        while *free == 0 {
            let left = deadline.checked_duration_since(Instant::now())?;
            free = self
                .ready
                .wait_timeout(free, left)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        *free -= 1;
        Some(Permit(self))
    }
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.ready.notify_one();
    }
}

/// A private per-request directory, removed with everything in it.
struct JobDir(PathBuf);

impl JobDir {
    fn create(root: &Path) -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.subsec_nanos())
            .unwrap_or(0);
        let path = root.join(format!(
            "vvfa-convert-{}-{}-{nanos}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir(&path)?;
        Ok(Self(path))
    }
}

impl Drop for JobDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Service {
    config: Config,
    tools: Tools,
    page: String,
    slots: Slots,
    connections: AtomicUsize,
}

fn render_page(c: &Config) -> String {
    let brave = if c.brave.is_some() {
        "<section class=\"bat\"><h2>Support VVF with BAT</h2><p>Using Brave with Rewards turned on? Open the Rewards panel in the address bar to tip this site in Basic Attention Token. Tips go to the project through Brave Creators; the converter stays free either way.</p></section>"
    } else {
        ""
    };
    PAGE.replace("{{MAX_UPLOAD}}", &c.max_upload.to_string())
        .replace("{{MAX_UPLOAD_MIB}}", &(c.max_upload >> 20).to_string())
        .replace("{{MAX_MINUTES}}", &c.max_minutes.to_string())
        .replace("{{PROFILE}}", c.profile.name())
        .replace("{{BRAVE}}", brave)
}

fn text(out: &mut TcpStream, status: u16, reason: &str, message: &str) -> u16 {
    let _ = Response::new(status, reason, "text/plain; charset=utf-8")
        .send(out, format!("{message}\n").as_bytes());
    status
}

impl Service {
    fn handle(&self, stream: TcpStream) -> u16 {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(60)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(120)));
        let mut out = match stream.try_clone() {
            Ok(s) => s,
            Err(_) => return 0,
        };
        let mut reader = BufReader::new(stream);
        let request = match http::read_head(&mut reader) {
            Ok(r) => r,
            Err(HeadError::Closed) => return 0,
            Err(HeadError::TooLarge) => {
                return text(
                    &mut out,
                    431,
                    "Request Header Fields Too Large",
                    "request head too large",
                )
            }
            Err(HeadError::Malformed) => {
                return text(&mut out, 400, "Bad Request", "malformed request")
            }
        };
        match (request.method.as_str(), request.path.as_str()) {
            ("GET" | "HEAD", "/") => self.asset(
                &mut out,
                &request,
                "text/html; charset=utf-8",
                self.page.as_bytes(),
            ),
            ("GET" | "HEAD", "/app.js") => self.asset(
                &mut out,
                &request,
                "text/javascript; charset=utf-8",
                SCRIPT.as_bytes(),
            ),
            ("GET" | "HEAD", "/healthz") => {
                self.asset(&mut out, &request, "text/plain; charset=utf-8", b"ok\n")
            }
            ("GET" | "HEAD", BRAVE_PATH) => match &self.config.brave {
                Some(t) => self.asset(
                    &mut out,
                    &request,
                    "text/plain; charset=utf-8",
                    t.as_bytes(),
                ),
                None => text(&mut out, 404, "Not Found", "not found"),
            },
            ("POST", "/convert") => self.convert(&mut reader, &mut out, &request),
            (_, "/" | "/app.js" | "/healthz" | "/convert" | BRAVE_PATH) => {
                text(&mut out, 405, "Method Not Allowed", "method not allowed")
            }
            _ => text(&mut out, 404, "Not Found", "not found"),
        }
    }

    fn asset(
        &self,
        out: &mut TcpStream,
        request: &Request,
        content_type: &str,
        body: &[u8],
    ) -> u16 {
        let response = Response::new(200, "OK", content_type)
            .header("Content-Security-Policy", PAGE_CSP)
            .header("Cache-Control", "no-cache");
        let _ = if request.method == "HEAD" {
            response.write_head(out, body.len() as u64)
        } else {
            response.send(out, body)
        };
        200
    }

    fn convert(
        &self,
        reader: &mut BufReader<TcpStream>,
        out: &mut TcpStream,
        request: &Request,
    ) -> u16 {
        if request.chunked {
            return text(
                out,
                411,
                "Length Required",
                "send the file with a Content-Length",
            );
        }
        let Some(length) = request.content_length else {
            return text(
                out,
                411,
                "Length Required",
                "send the file with a Content-Length",
            );
        };
        if length == 0 {
            return text(out, 400, "Bad Request", "empty upload");
        }
        if length > self.config.max_upload {
            return text(
                out,
                413,
                "Content Too Large",
                &format!(
                    "uploads are limited to {} MiB",
                    self.config.max_upload >> 20
                ),
            );
        }
        let profile = match request.param("profile").map(Profile::parse) {
            None => self.config.profile,
            Some(Some(p)) => p,
            Some(None) => {
                return text(
                    out,
                    400,
                    "Bad Request",
                    "profile must be default, balanced or archival",
                )
            }
        };
        let job = match JobDir::create(&self.config.temp) {
            Ok(j) => j,
            Err(e) => {
                return text(
                    out,
                    500,
                    "Internal Server Error",
                    &format!("cannot create work directory: {e}"),
                )
            }
        };
        let input = job.0.join("input");
        let stored = File::create(&input).and_then(|f| {
            let mut sink = BufWriter::new(f);
            let copied = std::io::copy(&mut reader.by_ref().take(length), &mut sink)?;
            sink.flush()?;
            Ok(copied)
        });
        match stored {
            Ok(n) if n == length => {}
            Ok(_) => return text(out, 400, "Bad Request", "upload ended early"),
            Err(e) => return text(out, 400, "Bad Request", &format!("upload failed: {e}")),
        }
        let Some(_permit) = self.slots.acquire(self.config.queue_wait) else {
            return text(
                out,
                503,
                "Service Unavailable",
                "the converter is busy; try again shortly",
            );
        };
        match convert::convert(&self.tools, &job.0, &input, profile) {
            Ok(done) => self.deliver(out, request, profile, &done),
            Err(failure) => {
                let (status, reason) = failure.status();
                text(out, status, reason, failure.message())
            }
        }
    }

    fn deliver(
        &self,
        out: &mut TcpStream,
        request: &Request,
        profile: Profile,
        done: &Converted,
    ) -> u16 {
        let name = http::output_name(request.param("name"));
        let response = Response::new(200, "OK", "application/octet-stream")
            .header(
                "Content-Disposition",
                format!("attachment; filename=\"{name}\""),
            )
            .header("X-VVFA-Verified", "exact")
            .header("X-VVFA-Profile", profile.name())
            .header("X-VVFA-Frames", done.frames.to_string())
            .header("X-VVFA-Channels", done.channels.to_string())
            .header("X-VVFA-Rate", done.rate.to_string())
            .header("X-VVFA-Format", format!("{:?}", done.format))
            .header("X-VVFA-Source-Codec", done.source_codec.clone())
            .header("X-VVFA-Source-Bits", done.source_bits.to_string())
            .header("X-VVFA-PCM-Bytes", done.pcm_bytes.to_string())
            .header("X-VVFA-Encode-Ms", done.encode_ms.to_string())
            .header("X-VVFA-Verify-Ms", done.verify_ms.to_string());
        let sent = File::open(&done.path).and_then(|mut f| {
            response.write_head(out, done.bytes)?;
            std::io::copy(&mut f, out)?;
            out.flush()
        });
        match sent {
            Ok(()) => 200,
            Err(_) => 0,
        }
    }
}

fn check_tool(path: &Path, flag: &str) -> Result<(), String> {
    std::process::Command::new(path)
        .arg(flag)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .map_err(|e| format!("{}: {e}", path.display()))?
        .success()
        .then_some(())
        .ok_or_else(|| format!("{} {flag} failed", path.display()))
}

fn main() -> std::process::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let config = match parse_args(&args) {
        Ok(c) => c,
        Err(message) => {
            eprintln!("{message}");
            return std::process::ExitCode::from(2);
        }
    };
    for (tool, flag) in [(&config.ffmpeg, "-version"), (&config.ffprobe, "-version")] {
        if let Err(e) = check_tool(tool, flag) {
            eprintln!("vvfa-convertd: {e}");
            return std::process::ExitCode::from(2);
        }
    }
    let listener = match TcpListener::bind(&config.listen) {
        Ok(l) => l,
        Err(e) => {
            eprintln!("vvfa-convertd: cannot listen on {}: {e}", config.listen);
            return std::process::ExitCode::from(2);
        }
    };
    // Up to max_minutes of 8-channel 192 kHz audio; larger uploads are refused before encoding.
    let max_samples = config.max_minutes * 60 * 192_000 * 8;
    let service = Arc::new(Service {
        tools: Tools {
            ffmpeg: config.ffmpeg.clone(),
            ffprobe: config.ffprobe.clone(),
            timeout: config.tool_timeout,
            workers: config.workers,
            max_samples,
        },
        page: render_page(&config),
        slots: Slots {
            free: Mutex::new(config.jobs),
            ready: Condvar::new(),
        },
        connections: AtomicUsize::new(0),
        config,
    });
    let address = listener
        .local_addr()
        .map(|a| a.to_string())
        .unwrap_or_default();
    let _ = writeln!(
        std::io::stdout(),
        "vvfa-convertd listening={address} jobs={} max_upload_mib={}",
        service.config.jobs,
        service.config.max_upload >> 20
    );
    let _ = std::io::stdout().flush();
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { continue };
        if service.connections.fetch_add(1, Ordering::AcqRel) >= service.config.max_connections {
            service.connections.fetch_sub(1, Ordering::AcqRel);
            let _ = text(
                &mut stream,
                503,
                "Service Unavailable",
                "too many connections",
            );
            continue;
        }
        let service = Arc::clone(&service);
        std::thread::spawn(move || {
            let started = Instant::now();
            let status = service.handle(stream);
            service.connections.fetch_sub(1, Ordering::AcqRel);
            if status != 0 {
                // A closed stdout must not take a request thread down with it.
                let _ = writeln!(
                    std::io::stdout(),
                    "status={status} ms={}",
                    started.elapsed().as_millis()
                );
            }
        });
    }
    std::process::ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_parse_and_validate() {
        let args = |s: &str| s.split_whitespace().map(String::from).collect::<Vec<_>>();
        let c = parse_args(&args(
            "--listen 0.0.0.0:9000 --jobs 4 --max-upload-mib 64 --default-profile archival",
        ))
        .unwrap();
        assert_eq!(
            (c.listen.as_str(), c.jobs, c.max_upload, c.profile),
            ("0.0.0.0:9000", 4, 64 << 20, Profile::Archival)
        );
        assert!(parse_args(&args("--jobs 0")).is_err());
        assert!(parse_args(&args("--jobs")).is_err());
        assert!(parse_args(&args("--bogus 1")).is_err());
        assert!(parse_args(&args("--default-profile fast")).is_err());
    }

    #[test]
    fn slots_bound_concurrency() {
        let slots = Slots {
            free: Mutex::new(1),
            ready: Condvar::new(),
        };
        let first = slots.acquire(Duration::from_millis(10)).unwrap();
        assert!(slots.acquire(Duration::from_millis(10)).is_none());
        drop(first);
        assert!(slots.acquire(Duration::from_millis(10)).is_some());
    }

    #[test]
    fn page_shows_tips_only_when_verified() {
        let mut c = parse_args(&[]).unwrap();
        assert!(!render_page(&c).contains("Support VVF with BAT"));
        c.brave = Some("token".into());
        let page = render_page(&c);
        assert!(page.contains("Support VVF with BAT"));
        assert!(!page.contains("{{"));
    }
}
