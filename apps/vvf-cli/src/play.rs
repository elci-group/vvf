// Copyright (c) 2026 VVF contributors
// SPDX-License-Identifier: MIT
//! `vvf play`: decodes a file with `vvf decode` and shows the frames in
//! ffplay, streaming through `vvf decode -o -`: a tiled file through the
//! progressive decoder (each frame as soon as every tile has it, windows
//! overlapping), a version 13 samples file frame by frame, and other files
//! once their whole sequence is decoded.
//!
//! Between the decoder and the player sits a buffer in memory. One thread
//! drains the decoder's pipe and another shrinks the frames into the buffer,
//! so neither the player's pacing nor the downscale ever stalls the decoder. Playback starts, or restarts after the buffer runs dry,
//! only when the measured decode rate says the rest of the clip will arrive
//! before it is due. A decoder faster than the frame rate starts almost at
//! once, and a slower one first builds the lead it needs. A picture larger
//! than the player's window is buffered at window size.
//!
//! `--overlay` draws the resources of playback over the picture: position,
//! decode rate, buffer, each process's CPU and memory, and the CPU package
//! temperature, sampled twice a second into a text file that ffplay's
//! `drawtext` re-reads on every frame.
use super::{available_system_memory, io_error, option, positive_limit, tiled, validate_options};
use std::collections::VecDeque;
use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};
use vvf_core::{Error, Limits};

/// `RGBV`, then width, height, timebase numerator and denominator, and frame
/// count as little-endian `u32`.
const RGBV_HEADER: usize = 24;
/// Larger pictures open in a window scaled down to fit this box.
const WINDOW_FIT: (u32, u32) = (1280, 720);
/// The default `--max-output-bytes` of a tiled playback: the default memory
/// budget. The general 256 MiB default would cut a 4K file's 64-frame
/// windows into 5-frame ones, and each decode window re-parses every brick
/// it overlaps: 5 frames decoded a 4K file 3x slower than 16.
const PLAY_OUTPUT_BYTES: usize = 1 << 30;
/// The default `--max-output-bytes` of a progressive playback. The
/// progressive decoder splits it between every tile's next brick, so it is a
/// ceiling, not a footprint: a 4K file of 135 tiles needs about 4 GiB for a
/// 256x256x64 programme brick to expand (12.6 MB each) and then peaked at
/// 451 MB; 1 GiB refused that file.
const PROGRESSIVE_OUTPUT_BYTES: usize = 4 << 30;
/// The buffer's share of the memory available when playback starts. The
/// rest is left for the decoder, the player and the system.
const BUFFER_SHARE: usize = 2;
/// The buffer when available memory cannot be read.
const FALLBACK_BUFFER_BYTES: usize = 1 << 30;
/// Decode-time estimates are stretched by this much before playback relies
/// on them: decoding slows as the machine warms or other work starts.
const MARGIN: f64 = 1.25;
/// The span of the recent decode rate. The estimate is the lower of the
/// recent rate and the rate since decoding started.
const RECENT: Duration = Duration::from_secs(10);
/// The shortest span a decode rate is measured over.
const RATE_FLOOR: Duration = Duration::from_secs(1);
/// Raw frames queued between the pipe and the downscale (4K: 25 MB each).
const RAW_FRAMES_IN_FLIGHT: usize = 2;
/// How often the overlay is sampled and rewritten.
const OVERLAY_PERIOD: Duration = Duration::from_millis(500);
/// Kernel clock ticks per second in `/proc/*/stat` (`USER_HZ`, 100 on every
/// mainstream Linux architecture).
const USER_HZ: f64 = 100.0;

/// `--start`/`--end` TIME: seconds (`12.5`), `MM:SS(.frac)`,
/// `HH:MM:SS(.frac)`, or a frame index (`300f`).
pub(crate) const USAGE: &str = "vvf play input.vvf [--workers 1..64 (tiled)] [--window-frames N (tiled)] [--max-output-bytes N] [--start TIME] [--end TIME] [--no-progressive (tiled)] [--no-afro] [--buffer-bytes N | --no-buffer] [--memory-envelope 64MiB..64GiB|dynamic [--host-reserve SIZE]] [--decode-n 0..64] [--full-resolution] [--fullscreen] [--overlay] [--player PATH (default ffplay)]";

pub(crate) fn run(path: &str, args: &[String], limits: &Limits) -> Result<(), Error> {
    validate_options(
        args,
        &[
            ("--workers", true),
            ("--decode-n", true),
            ("--window-frames", true),
            ("--max-output-bytes", true),
            ("--no-progressive", false),
            ("--no-afro", false),
            ("--start", true),
            ("--end", true),
            ("--buffer-bytes", true),
            ("--no-buffer", false),
            ("--full-resolution", false),
            ("--fullscreen", false),
            ("--overlay", false),
            ("--player", true),
            ("--memory-envelope", true),
            ("--host-reserve", true),
        ],
    )?;
    let control = super::decode_n_option(args)?;
    let no_buffer = args.iter().any(|a| a == "--no-buffer");
    // VVF-DME-001: one envelope policy for the decoder (forwarded) and the
    // buffer (its frames lease from an envelope in this process).
    let envelope = tiled::envelope_settings(args)?.map(|settings| settings.policy);
    if envelope.is_some() && no_buffer {
        return Err(Error::Invalid(
            "--memory-envelope sizes the buffer; it excludes --no-buffer",
        ));
    }
    let buffer_bytes = positive_limit(args, "--buffer-bytes", "--buffer-bytes must be positive")?;
    if no_buffer && buffer_bytes.is_some() {
        return Err(Error::Invalid(
            "--buffer-bytes and --no-buffer exclude each other",
        ));
    }
    let overlay = args.iter().any(|a| a == "--overlay");
    if no_buffer && overlay {
        return Err(Error::Invalid(
            "--overlay reads the buffer; it excludes --no-buffer",
        ));
    }
    let fullscreen = args.iter().any(|a| a == "--fullscreen");
    let mut view = View {
        player: option(args, "--player").unwrap_or("ffplay").to_owned(),
        title: Path::new(path).file_name().map_or_else(
            || path.to_owned(),
            |name| name.to_string_lossy().into_owned(),
        ),
        fullscreen,
        // Full screen may be larger than the window box: keep every pixel.
        full_resolution: fullscreen || args.iter().any(|a| a == "--full-resolution"),
        buffer: (!no_buffer).then(|| {
            buffer_bytes.unwrap_or_else(|| match envelope {
                // The envelope bounds the buffer below its ceiling.
                Some(policy) => usize::try_from(policy.ceiling).unwrap_or(usize::MAX),
                None => available_system_memory()
                    .map_or(FALLBACK_BUFFER_BYTES, |free| free / BUFFER_SHARE),
            })
        }),
        envelope,
        decode_window: 1,
        overlay,
        decoder: None,
    };
    let max_output = positive_limit(
        args,
        "--max-output-bytes",
        "--max-output-bytes must be positive",
    )?;
    let exe = std::env::current_exe().map_err(io_error)?;
    let moments = (
        option(args, "--start").map(parse_moment).transpose()?,
        option(args, "--end").map(parse_moment).transpose()?,
    );
    let tiled = tiled::is_tiled_file(path)?;
    let shape = tiled
        .then(|| tiled::frame_shape(path, limits))
        .transpose()?;
    let mut decode = Command::new(&exe);
    decode.arg("decode").arg(path).arg("-o").arg("-");
    if args
        .iter()
        .any(|a| a == "--no-afro" || a == "--no-progressive")
    {
        decode.arg("--no-afro");
    }
    if let Some(control) = control {
        decode.arg("--decode-n").arg(control.get().to_string());
    }
    if moments != (None, None) {
        // A tiled file's index holds its timebase; another file is asked
        // for one frame, whose RGBV header carries it.
        let timebase = match (&shape, moments) {
            (Some(shape), _) => shape.timebase,
            (None, (None | Some(Moment::Frame(_)), None | Some(Moment::Frame(_)))) => (1, 1),
            (None, _) => probe_timebase(&exe, path)?,
        };
        let (start, end) = (
            moments.0.map(|m| frame_at(m, timebase)),
            moments.1.map(|m| frame_at(m, timebase)),
        );
        if let (Some(start), Some(end)) = (start, end) {
            if end <= start {
                return Err(Error::Invalid("--end must come after --start"));
            }
        }
        if let Some(shape) = &shape {
            if start.is_some_and(|s| s >= shape.frames) || end.is_some_and(|e| e > shape.frames) {
                eprintln!("the clip has {} frames", shape.frames);
                return Err(Error::Invalid(
                    "--start or --end is past the end of the clip",
                ));
            }
        }
        if let Some(start) = start {
            eprintln!("starting at frame {start}");
            decode.arg("--start").arg(start.to_string());
        }
        if let Some(end) = end {
            decode.arg("--end").arg(end.to_string());
        }
    }
    let Some(shape) = shape else {
        if args
            .iter()
            .any(|a| a == "--workers" || a == "--window-frames" || a == "--no-progressive")
        {
            return Err(Error::Invalid(
                "--workers, --window-frames and --no-progressive apply to tiled files",
            ));
        }
        if let Some(bytes) = max_output {
            decode.arg("--max-output-bytes").arg(bytes.to_string());
        }
        return stream(decode, view);
    };
    let (frame, file_window) = (shape.frame_bytes, shape.window);
    let requested_window =
        positive_limit(args, "--window-frames", "--window-frames must be positive")?;
    if args.iter().any(|a| a == "--no-progressive") {
        let max_output = max_output.unwrap_or(PLAY_OUTPUT_BYTES.max(limits.max_output_bytes));
        let window = match requested_window {
            Some(frames) => frames,
            None => window_frames(frame, file_window, max_output).ok_or(Error::Limit(
                "frame exceeds half of --max-output-bytes; raise it to play this file",
            ))?,
        };
        view.decode_window = window;
        decode
            .env_remove("VVF_PROGRESSIVE")
            .arg("--max-output-bytes")
            .arg(max_output.to_string())
            .arg("--window-frames")
            .arg(window.to_string());
    } else {
        // VVF-RT30: the progressive decoder publishes each frame once every
        // tile has it and overlaps the file's windows, which `--window-frames`
        // would cut apart, so it is passed only when asked for. 4K: 3.8 s for
        // 128 frames against 9.0 s windowed (golomb file), 5.6 against 11.3
        // (copy-8 file), and less memory.
        decode
            .env("VVF_PROGRESSIVE", "1")
            .arg("--max-output-bytes")
            .arg(
                max_output
                    .unwrap_or(PROGRESSIVE_OUTPUT_BYTES.max(limits.max_output_bytes))
                    .to_string(),
            );
        if let Some(frames) = requested_window {
            decode.arg("--window-frames").arg(frames.to_string());
        }
        // Content-heavy windows decode at half the mean rate (RT30 §4a), so
        // playback keeps a whole file window of decode time in hand.
        view.decode_window = requested_window.unwrap_or(file_window as usize);
    }
    if let Some(workers) = option(args, "--workers") {
        decode.arg("--workers").arg(workers);
    }
    if envelope.is_some() {
        if args.iter().any(|a| a == "--no-progressive") {
            return Err(Error::Invalid(
                "--memory-envelope decodes progressively; it excludes --no-progressive",
            ));
        }
        for name in ["--memory-envelope", "--host-reserve"] {
            if let Some(value) = option(args, name) {
                decode.arg(name).arg(value);
            }
        }
    }
    stream(decode, view)
}

/// Runs the decoder and shows what it writes; stops it if the player closes
/// first.
fn stream(mut decode: Command, mut view: View) -> Result<(), Error> {
    let mut decoder = decode.stdout(Stdio::piped()).spawn().map_err(io_error)?;
    view.decoder = Some(decoder.id());
    let frames = decoder
        .stdout
        .take()
        .ok_or(Error::Io("decoder stdout".into()))?;
    let shown = show(frames, &view);
    if !matches!(shown, Ok(Shown::All)) {
        // The player closed early or never started: stop decoding.
        let _ = decoder.kill();
        let _ = decoder.wait();
        return shown.map(|_| ());
    }
    let status = decoder.wait().map_err(io_error)?;
    if !status.success() {
        return Err(Error::Io(format!("decode failed ({status})")));
    }
    Ok(())
}

/// How to show the frames.
struct View {
    player: String,
    title: String,
    fullscreen: bool,
    /// Buffer and show every decoded pixel, not the window-sized picture.
    full_resolution: bool,
    /// The buffer's capacity in bytes; `None` streams straight to the player.
    buffer: Option<usize>,
    /// Frames the decoder delivers at once.
    decode_window: usize,
    /// Draw the resource overlay.
    overlay: bool,
    /// The decoder's process, while it streams.
    decoder: Option<u32>,
    /// `--memory-envelope`: the buffer's frames lease from an envelope under
    /// this policy, instead of filling a fixed capacity.
    envelope: Option<vvf_execution::dme::Policy>,
}

/// Whether the player took every frame, or was closed first.
#[derive(Debug, PartialEq)]
enum Shown {
    All,
    Closed,
}

/// The picture an RGBV header describes.
#[derive(Clone, Copy)]
struct Geometry {
    width: usize,
    height: usize,
    fps: f64,
    rate: (u32, u32),
    frames: u32,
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
    // A timebase of num/den seconds per frame is den/num frames per second.
    Ok(Geometry {
        width: width as usize,
        height: height as usize,
        fps: den as f64 / num as f64,
        rate: (den, num),
        frames,
    })
}

/// Reads the RGBV header from `source`, starts the player for that picture
/// size and rate, and hands it the frames: through the buffer, or straight.
fn show(mut source: impl Read + Send + 'static, view: &View) -> Result<Shown, Error> {
    let geometry = read_header(&mut source)?;
    let factor = if view.full_resolution || view.buffer.is_none() {
        1
    } else {
        scale_factor(geometry.width, geometry.height)
    };
    let (width, height) = (geometry.width / factor, geometry.height / factor);
    eprintln!(
        "playing {}: {}x{}, {} frames at {:.3} fps{}",
        view.title,
        geometry.width,
        geometry.height,
        geometry.frames,
        geometry.fps,
        if factor > 1 {
            format!(", buffered at {width}x{height}")
        } else {
            String::new()
        }
    );
    let mut command = Command::new(&view.player);
    command.args([
        "-hide_banner",
        "-loglevel",
        "warning",
        "-autoexit",
        // With no audio, ffplay's master clock is external and it drops
        // every frame that arrives late: a decode slower than the frame rate
        // would skip. Video as master shows each frame, late or not.
        "-sync",
        "video",
        "-window_title",
        &view.title,
        "-f",
        "rawvideo",
        "-pixel_format",
        "rgb24",
        "-video_size",
        &format!("{width}x{height}"),
        "-framerate",
        &format!("{}/{}", geometry.rate.0, geometry.rate.1),
    ]);
    let overlay = view.overlay.then(|| {
        TempOutput(
            std::env::temp_dir().join(format!("vvf-play-{}.overlay.txt", std::process::id())),
        )
    });
    if let Some(file) = &overlay {
        write_overlay(&file.0, "buffering")?;
        command.args([
            "-vf",
            &format!(
                "drawtext=font=monospace:textfile='{}':reload=1:expansion=none:fontsize={}:\
                 fontcolor=white:box=1:boxcolor=black@0.55:boxborderw=8:line_spacing=4:x=12:y=12",
                filter_escape(&file.0.to_string_lossy()),
                (height / 36).max(12)
            ),
        ]);
    }
    if view.fullscreen {
        command.arg("-fs");
    } else if width > WINDOW_FIT.0 as usize || height > WINDOW_FIT.1 as usize {
        let (w, h) = fit(width as u32, height as u32);
        command.args(["-x", &w.to_string(), "-y", &h.to_string()]);
    }
    let mut child = command
        .args(["-i", "-"])
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Io(format!("{}: {e}", view.player)))?;
    let mut sink = child.stdin.take().ok_or(Error::Io("player stdin".into()))?;
    let fed = match view.buffer {
        None => std::io::copy(&mut source, &mut sink)
            .map(|_| ())
            .map_err(Fed::Io),
        Some(capacity) => {
            let overlay = overlay.as_ref().map(|file| Overlay {
                path: file.0.clone(),
                processes: [
                    ("decoder", view.decoder),
                    ("play", Some(std::process::id())),
                    ("ffplay", Some(child.id())),
                ]
                .into_iter()
                .filter_map(|(name, pid)| pid.map(|pid| (name, pid)))
                .collect(),
            });
            let envelope = view.envelope.map(|policy| {
                use vvf_execution::dme::{Class, Envelope, Governor};
                let envelope = Envelope::new(0);
                // Frames are exact allocations: no calibration before the
                // resident set is read.
                envelope.set_prior_calibration(1.0);
                // The decoder (its own process and envelope) starts at what
                // the host can give; the buffer starts at the policy's start
                // and grows only in steps after green intervals, so the two
                // never claim the same free memory at once. They see each
                // other only through the host's available memory.
                let policy = vvf_execution::dme::Policy {
                    start_from_host: false,
                    ..policy
                };
                let governor = Governor::start(envelope.clone(), policy, None);
                // The raw frames between the pipe and the downscaler.
                let raw =
                    (geometry.width * geometry.height * 3 * (RAW_FRAMES_IN_FLIGHT + 2)) as u64;
                let lease = envelope.lease(Class::Frames, raw);
                (envelope, governor, lease)
            });
            let played = buffered(
                source,
                &mut sink,
                geometry,
                factor,
                capacity,
                view.decode_window,
                overlay,
                envelope.as_ref().map(|(envelope, _, _)| envelope.clone()),
            );
            if let Some((envelope, governor, lease)) = envelope {
                drop((governor, lease));
                eprintln!("play buffer {}", envelope.report());
            }
            played.map(|played| {
                eprintln!(
                    "played {} frames: waited {:.1} s before starting, rebuffered {} times",
                    played.frames,
                    played.lead.as_secs_f64(),
                    played.rebuffers
                );
            })
        }
    };
    drop(sink);
    let status = child.wait().map_err(io_error)?;
    match fed {
        Err(Fed::Io(e)) if e.kind() == ErrorKind::BrokenPipe => Ok(Shown::Closed),
        Err(Fed::Io(e)) => Err(io_error(e)),
        Ok(()) if status.success() => Ok(Shown::All),
        Ok(()) => Err(Error::Io(format!("{} exited with {status}", view.player))),
    }
}

enum Fed {
    Io(std::io::Error),
}

/// How a buffered playback went.
#[derive(Debug, Default)]
struct Played {
    frames: u32,
    /// From the first decoded byte to the first frame handed to the player.
    lead: Duration,
    /// Times the buffer ran dry and playback paused to rebuild its lead.
    rebuffers: u32,
}

/// What the reader thread and the feeder share.
#[derive(Default)]
struct Buffer {
    frames: VecDeque<Vec<u8>>,
    /// Each buffered frame's lease under `--memory-envelope`, in step with
    /// `frames`.
    leases: VecDeque<Option<vvf_execution::dme::Lease>>,
    bytes: usize,
    /// Frames read from the decoder so far, and when each arrived.
    decoded: u32,
    arrivals: Vec<(Instant, u32)>,
    /// The decoder's output has ended (complete or not).
    ended: bool,
    failed: Option<std::io::Error>,
    /// The feeder has stopped; the reader drops what it reads.
    closed: bool,
    /// Frames handed to the player, whether it is playing, and how often it
    /// paused to rebuffer (for the overlay).
    shown: u32,
    playing: bool,
    rebuffers: u32,
}

/// Feeds the player from a buffer that a reader thread fills from `source`.
/// Under an `envelope`, each frame beyond the first also needs a lease
/// (`try_lease`): the buffer holds while the envelope has no room.
#[allow(clippy::too_many_arguments)]
fn buffered(
    mut source: impl Read + Send + 'static,
    sink: &mut impl Write,
    geometry: Geometry,
    factor: usize,
    capacity: usize,
    window: usize,
    overlay: Option<Overlay>,
    envelope: Option<vvf_execution::dme::Envelope>,
) -> Result<Played, Fed> {
    let started = Instant::now();
    let shared = Arc::new((Mutex::new(Buffer::default()), Condvar::new()));
    let frame_bytes = (geometry.width / factor) * (geometry.height / factor) * 3;
    // Two stages, so the decoder never waits on a downscale: `drain` only
    // copies whole frames out of the pipe into a few recycled buffers, and
    // `reader` shrinks them into the buffer. One thread doing both held a
    // 4K decoder that runs at 51 fps alone to 23 fps: the decoder slows by
    // as long as its consumer holds each frame.
    let raw_bytes = geometry.width * geometry.height * 3;
    let (to_reader, raw_frames) = std::sync::mpsc::sync_channel::<Vec<u8>>(RAW_FRAMES_IN_FLIGHT);
    let (recycle, spares) = std::sync::mpsc::channel::<Vec<u8>>();
    {
        let shared = Arc::clone(&shared);
        std::thread::spawn(move || {
            for _ in 0..geometry.frames {
                let mut frame = spares.try_recv().unwrap_or_else(|_| vec![0u8; raw_bytes]);
                if let Err(e) = source.read_exact(&mut frame) {
                    if e.kind() != ErrorKind::UnexpectedEof {
                        shared.0.lock().unwrap().failed = Some(e);
                        shared.1.notify_all();
                    }
                    return;
                }
                if to_reader.send(frame).is_err() {
                    // The reader has stopped: playback ended.
                    return;
                }
            }
        });
    }
    let reader = {
        let shared = Arc::clone(&shared);
        let envelope = envelope.clone();
        std::thread::spawn(move || {
            use vvf_execution::dme::Class;
            let (lock, ready) = &*shared;
            for frame in raw_frames {
                let picture = if factor == 1 {
                    frame
                } else {
                    let picture = downscale(&frame, geometry.width, geometry.height, factor);
                    let _ = recycle.send(frame);
                    picture
                };
                let mut buffer = lock.lock().unwrap();
                // Hold at capacity, or while the envelope has no room (the
                // decoder waits on its pipe), but always take a frame into
                // an empty buffer.
                let bytes = picture.len() as u64;
                let lease = loop {
                    if buffer.closed {
                        return;
                    }
                    if buffer.frames.is_empty() {
                        break envelope.as_ref().map(|e| e.lease(Class::Output, bytes));
                    }
                    if buffer.bytes + picture.len() <= capacity {
                        match envelope.as_ref().map(|e| e.try_lease(Class::Output, bytes)) {
                            None => break None,
                            Some(Some(lease)) => break Some(lease),
                            // The target can move without a frame leaving:
                            // look again shortly.
                            Some(None) => {
                                buffer = ready
                                    .wait_timeout(buffer, Duration::from_millis(100))
                                    .unwrap()
                                    .0;
                                continue;
                            }
                        }
                    }
                    buffer = ready.wait(buffer).unwrap();
                };
                buffer.bytes += picture.len();
                buffer.frames.push_back(picture);
                buffer.leases.push_back(lease);
                buffer.decoded += 1;
                let decoded = buffer.decoded;
                buffer.arrivals.push((Instant::now(), decoded));
                ready.notify_all();
            }
            // Every frame, or the decoder's output ended early.
            lock.lock().unwrap().ended = true;
            ready.notify_all();
        })
    };
    let stop = Arc::new(AtomicBool::new(false));
    let monitor = overlay.map(|overlay| {
        let shared = Arc::clone(&shared);
        let stop = Arc::clone(&stop);
        std::thread::spawn(move || monitor(&shared, &overlay, geometry, capacity, started, &stop))
    });
    let fed = feed(
        &shared,
        sink,
        geometry,
        frame_bytes,
        capacity,
        window,
        started,
        envelope.as_ref(),
    );
    let (lock, ready) = &*shared;
    lock.lock().unwrap().closed = true;
    ready.notify_all();
    stop.store(true, Ordering::Relaxed);
    if let Some(monitor) = monitor {
        let _ = monitor.join();
    }
    if fed.is_ok() {
        // Every frame was read or the decoder's output ended: the reader
        // has finished.
        let _ = reader.join();
    }
    fed
}

/// Hands frames to the player in order, pausing whenever the buffer cannot
/// yet carry playback to the end.
#[allow(clippy::too_many_arguments)]
fn feed(
    shared: &(Mutex<Buffer>, Condvar),
    sink: &mut impl Write,
    geometry: Geometry,
    frame_bytes: usize,
    capacity: usize,
    window: usize,
    started: Instant,
    envelope: Option<&vvf_execution::dme::Envelope>,
) -> Result<Played, Fed> {
    let (lock, ready) = shared;
    let mut played = Played::default();
    let mut status = Status::default();
    let mut playing = false;
    let mut fed = 0u32;
    while fed < geometry.frames {
        let picture = {
            let mut buffer = lock.lock().unwrap();
            loop {
                if let Some(e) = buffer.failed.take() {
                    status.finish();
                    return Err(Fed::Io(e));
                }
                if playing && buffer.frames.is_empty() && !buffer.ended {
                    playing = false;
                    played.rebuffers += 1;
                    buffer.playing = false;
                    buffer.rebuffers = played.rebuffers;
                    status.note(&format!("buffer ran dry at frame {fed}; rebuffering"));
                }
                if !playing {
                    let now = Instant::now();
                    let rate = decode_rate(&buffer.arrivals, buffer.decoded, started, now);
                    let full = buffer.bytes + frame_bytes > capacity
                        || envelope.is_some_and(|e| e.room() < frame_bytes as u64);
                    if buffer.ended
                        || full
                        || can_play(
                            geometry.frames,
                            buffer.decoded,
                            fed,
                            geometry.fps,
                            window,
                            rate,
                        )
                    {
                        playing = true;
                        buffer.playing = true;
                        if fed == 0 {
                            played.lead = started.elapsed();
                        }
                        status.note(&format!(
                            "playing from frame {fed}: {} buffered, decoding at {rate:.1} fps{}",
                            buffer.frames.len(),
                            if full && !buffer.ended {
                                " (buffer full)"
                            } else {
                                ""
                            }
                        ));
                    } else {
                        status.progress(&format!(
                            "buffering: {}/{} frames decoded, {} buffered, decoding at {rate:.1} fps",
                            buffer.decoded,
                            geometry.frames,
                            buffer.frames.len(),
                        ));
                    }
                }
                if playing {
                    if let Some(picture) = buffer.frames.pop_front() {
                        buffer.bytes -= picture.len();
                        // Its lease ends when the frame goes to the player.
                        drop(buffer.leases.pop_front());
                        buffer.shown = fed + 1;
                        ready.notify_all();
                        break picture;
                    }
                    if buffer.ended {
                        // The decoder stopped short; its exit status says why.
                        status.finish();
                        played.frames = fed;
                        return Ok(played);
                    }
                }
                buffer = ready
                    .wait_timeout(buffer, Duration::from_millis(250))
                    .unwrap()
                    .0;
            }
        };
        sink.write_all(&picture).map_err(Fed::Io)?;
        fed += 1;
    }
    status.finish();
    played.frames = fed;
    Ok(played)
}

/// A position in the clip: a time in microseconds, or a frame index.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Moment {
    Micros(u128),
    Frame(u32),
}

/// Parses `--start`/`--end`: `Nf` is a frame index; otherwise seconds,
/// `MM:SS` or `HH:MM:SS`, each with an optional fraction.
fn parse_moment(text: &str) -> Result<Moment, Error> {
    const BAD: Error =
        Error::Invalid("--start/--end: seconds, MM:SS, HH:MM:SS (each with .fraction) or Nf");
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
    if let Some(frame) = text.strip_suffix('f') {
        return if digits(frame) {
            frame.parse().map(Moment::Frame).map_err(|_| BAD)
        } else {
            Err(BAD)
        };
    }
    let (whole, fraction) = text.split_once('.').unwrap_or((text, ""));
    let parts: Vec<&str> = whole.split(':').collect();
    if parts.len() > 3
        || !parts.iter().all(|p| digits(p))
        || !fraction.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(BAD);
    }
    let mut seconds: u128 = 0;
    for (i, part) in parts.iter().enumerate() {
        let value: u128 = part.parse().map_err(|_| BAD)?;
        // Minutes and seconds after the first field stay below 60.
        if i > 0 && value >= 60 {
            return Err(BAD);
        }
        seconds = seconds
            .checked_mul(60)
            .and_then(|s| s.checked_add(value))
            .ok_or(BAD)?;
    }
    // Microseconds: the first six digits of the fraction.
    let micros: u128 = format!("{:0<6}", &fraction[..fraction.len().min(6)])
        .parse()
        .map_err(|_| BAD)?;
    seconds
        .checked_mul(1_000_000)
        .and_then(|s| s.checked_add(micros))
        .map(Moment::Micros)
        .ok_or(BAD)
}

/// The frame shown at `moment` for a timebase of `num/den` seconds per
/// frame: the last frame starting at or before it, in integer arithmetic.
fn frame_at(moment: Moment, (num, den): (u32, u32)) -> u32 {
    match moment {
        Moment::Frame(frame) => frame,
        Moment::Micros(micros) => {
            let frame = micros * u128::from(den) / (u128::from(num.max(1)) * 1_000_000);
            u32::try_from(frame).unwrap_or(u32::MAX)
        }
    }
}

/// The timebase of an untiled file, from the RGBV header of its first frame.
fn probe_timebase(exe: &Path, path: &str) -> Result<(u32, u32), Error> {
    let mut child = Command::new(exe)
        .args(["decode", path, "-o", "-", "--start", "0", "--end", "1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(io_error)?;
    let header = child
        .stdout
        .take()
        .ok_or(Error::Io("decoder stdout".into()))
        .and_then(|mut out| read_header(&mut out));
    let _ = child.kill();
    let _ = child.wait();
    let geometry = header?;
    Ok((geometry.rate.1, geometry.rate.0))
}

/// Where the overlay is written and the processes it reports.
struct Overlay {
    path: PathBuf,
    processes: Vec<(&'static str, u32)>,
}

/// Samples playback and its processes every [`OVERLAY_PERIOD`] and rewrites
/// the overlay, until `stop`.
fn monitor(
    shared: &(Mutex<Buffer>, Condvar),
    overlay: &Overlay,
    geometry: Geometry,
    capacity: usize,
    started: Instant,
    stop: &AtomicBool,
) {
    let mut probe = Probe::new(&overlay.processes);
    let mut last_shown = (Instant::now(), 0u32);
    while !stop.load(Ordering::Relaxed) {
        std::thread::sleep(OVERLAY_PERIOD);
        let now = Instant::now();
        let (shown, decoded, buffered, bytes, playing, rebuffers, rate) = {
            let buffer = shared.0.lock().unwrap();
            (
                buffer.shown,
                buffer.decoded,
                buffer.frames.len(),
                buffer.bytes,
                buffer.playing,
                buffer.rebuffers,
                decode_rate(&buffer.arrivals, buffer.decoded, started, now),
            )
        };
        let interval = now.duration_since(last_shown.0).as_secs_f64();
        let shown_fps = (shown - last_shown.1) as f64 / interval.max(1e-3);
        last_shown = (now, shown);
        let resources = probe.sample();
        let mb = |bytes: u64| bytes as f64 / (1 << 20) as f64;
        let mut text = format!(
            "frame   {shown}/{total}  {state}  {shown_fps:.1} fps shown\n\
             decode  {decoded}/{total}  {rate:.1} fps\n\
             buffer  {buffered} frames  {lead:.1} s  {used:.0} of {capacity:.0} MB  rebuffers {rebuffers}\n",
            total = geometry.frames,
            state = if playing { "playing" } else { "buffering" },
            lead = buffered as f64 / geometry.fps,
            used = mb(bytes as u64),
            capacity = mb(capacity as u64),
        );
        let cell = |name: &str, value: Option<String>| {
            format!("{name} {}", value.unwrap_or_else(|| "done".into()))
        };
        text += &format!(
            "cpu     {}  system {:.1} of {} cores\n",
            resources
                .processes
                .iter()
                .map(|p| cell(p.name, p.cores.map(|c| format!("{c:.1}"))))
                .collect::<Vec<_>>()
                .join("  "),
            resources.system_cores.unwrap_or(0.0),
            probe.cores,
        );
        text += &format!(
            "memory  {}  available {:.1} GB\n",
            resources
                .processes
                .iter()
                .map(|p| cell(p.name, p.rss.map(|r| format!("{:.0} MB", mb(r)))))
                .collect::<Vec<_>>()
                .join("  "),
            available_system_memory().map_or(0.0, |b| b as f64 / (1u64 << 30) as f64),
        );
        if let Some(temperature) = resources.package_celsius {
            text += &format!("package {temperature:.0} °C\n");
        }
        let _ = write_overlay(&overlay.path, text.trim_end());
    }
}

/// Replaces the overlay text in one rename, so the player never reads it
/// half written.
fn write_overlay(path: &Path, text: &str) -> Result<(), Error> {
    let mut partial = path.as_os_str().to_owned();
    partial.push(".partial");
    fs::write(&partial, text).map_err(io_error)?;
    fs::rename(&partial, path).map_err(io_error)
}

/// A path inside a quoted filtergraph option.
fn filter_escape(path: &str) -> String {
    path.replace('\\', "\\\\")
        .replace('\'', "'\\''")
        .replace(':', "\\:")
}

/// One sample of the processes' and system's resources.
struct Resources {
    processes: Vec<ProcessSample>,
    system_cores: Option<f64>,
    package_celsius: Option<f64>,
}

struct ProcessSample {
    name: &'static str,
    /// Cores busy since the last sample; `None` once the process has gone.
    cores: Option<f64>,
    rss: Option<u64>,
}

/// Reads CPU time, memory and temperature from `/proc` and `/sys`.
struct Probe {
    processes: Vec<(&'static str, u32, Option<u64>)>,
    system: Option<(u64, u64)>,
    at: Instant,
    cores: usize,
    package: Option<PathBuf>,
}

impl Probe {
    fn new(processes: &[(&'static str, u32)]) -> Self {
        let mut probe = Probe {
            processes: processes
                .iter()
                .map(|&(name, pid)| (name, pid, None))
                .collect(),
            system: None,
            at: Instant::now(),
            cores: std::thread::available_parallelism().map_or(1, |n| n.get()),
            package: package_sensor(),
        };
        probe.sample();
        probe
    }

    fn sample(&mut self) -> Resources {
        let now = Instant::now();
        let seconds = now.duration_since(self.at).as_secs_f64().max(1e-3);
        self.at = now;
        let processes = self
            .processes
            .iter_mut()
            .map(|(name, pid, last)| {
                let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok();
                let ticks = stat.as_deref().and_then(process_ticks);
                let cores = ticks
                    .zip(*last)
                    .map(|(now, before)| now.saturating_sub(before) as f64 / USER_HZ / seconds);
                *last = ticks;
                let rss = fs::read_to_string(format!("/proc/{pid}/status"))
                    .ok()
                    .as_deref()
                    .and_then(resident_bytes);
                ProcessSample { name, cores, rss }
            })
            .collect();
        let system = fs::read_to_string("/proc/stat")
            .ok()
            .as_deref()
            .and_then(system_ticks);
        let system_cores = system
            .zip(self.system)
            .and_then(|((busy, total), (busy0, total0))| {
                let elapsed = total.checked_sub(total0).filter(|t| *t > 0)?;
                Some(busy.saturating_sub(busy0) as f64 / elapsed as f64 * self.cores as f64)
            });
        self.system = system;
        let package_celsius = self
            .package
            .as_ref()
            .and_then(|path| fs::read_to_string(path).ok())
            .and_then(|text| text.trim().parse::<f64>().ok())
            .map(|millidegrees| millidegrees / 1000.0);
        Resources {
            processes,
            system_cores,
            package_celsius,
        }
    }
}

/// A process's user plus system CPU ticks from its `/proc/PID/stat` (fields
/// 14 and 15, counted after the parenthesised command name).
fn process_ticks(stat: &str) -> Option<u64> {
    let fields: Vec<&str> = stat
        .get(stat.rfind(')')? + 1..)?
        .split_whitespace()
        .collect();
    // Field 3 (state) is the first after the name.
    Some(fields.get(11)?.parse::<u64>().ok()? + fields.get(12)?.parse::<u64>().ok()?)
}

/// `VmRSS` of a `/proc/PID/status`, in bytes.
fn resident_bytes(status: &str) -> Option<u64> {
    let kib = status
        .lines()
        .find_map(|line| line.strip_prefix("VmRSS:"))?
        .trim()
        .strip_suffix("kB")?
        .trim()
        .parse::<u64>()
        .ok()?;
    Some(kib * 1024)
}

/// Busy and total ticks of all CPUs from `/proc/stat`; idle and iowait are
/// not busy.
fn system_ticks(stat: &str) -> Option<(u64, u64)> {
    let line = stat.lines().next()?.strip_prefix("cpu ")?;
    let ticks: Vec<u64> = line
        .split_whitespace()
        .take(8)
        .map(|n| n.parse().ok())
        .collect::<Option<_>>()?;
    let total: u64 = ticks.iter().sum();
    let idle = ticks.get(3)? + ticks.get(4)?;
    Some((total - idle, total))
}

/// The thermal zone of the CPU package, when the kernel exposes one.
fn package_sensor() -> Option<PathBuf> {
    fs::read_dir("/sys/class/thermal")
        .ok()?
        .flatten()
        .find_map(|zone| {
            let kind = fs::read_to_string(zone.path().join("type")).ok()?;
            (kind.trim() == "x86_pkg_temp").then(|| zone.path().join("temp"))
        })
}

/// Frames per second the decoder delivers: the lower of the rate since
/// decoding started and the rate over the last [`RECENT`], so that a decoder
/// slowing down is believed at once. Zero before the first frame. Within
/// the first [`RATE_FLOOR`] the frames count as decoded over all of it: a
/// first batch that arrives at once says nothing about the rate after it.
fn decode_rate(arrivals: &[(Instant, u32)], decoded: u32, started: Instant, now: Instant) -> f64 {
    let elapsed = now.duration_since(started).as_secs_f64();
    if decoded == 0 || elapsed <= 0.0 {
        return 0.0;
    }
    let overall = decoded as f64 / elapsed.max(RATE_FLOOR.as_secs_f64());
    let Some(since) = now
        .checked_sub(RECENT)
        .filter(|since| *since > started + RECENT)
    else {
        return overall;
    };
    // Frames decoded by the start of the recent span.
    let before = arrivals
        .iter()
        .take_while(|(at, _)| *at <= since)
        .last()
        .map_or(0, |(_, count)| *count);
    let recent = (decoded - before) as f64 / RECENT.as_secs_f64();
    overall.min(recent)
}

/// Whether playback can (re)start at frame `fed` and stay ahead of the
/// decoder: `decoded` of `total` frames are ready, more arrive `window` at a
/// time at `rate` per second, and the player shows `fps` per second. The next
/// window must arrive before the buffered frames run out, and the last frame
/// before it is due, with [`MARGIN`] on each decode time.
fn can_play(total: u32, decoded: u32, fed: u32, fps: f64, window: usize, rate: f64) -> bool {
    if decoded >= total {
        return true;
    }
    if rate <= 0.0 || decoded <= fed {
        return false;
    }
    let left = (total - decoded) as f64;
    let next = (window as f64).min(left);
    let buffered_for = (decoded - fed) as f64 / fps;
    let last_due = (total - 1 - fed) as f64 / fps;
    buffered_for >= next / rate * MARGIN && last_due >= left / rate * MARGIN
}

/// The whole-pixel factor that shrinks a picture to no smaller than the
/// window box: the buffered picture is the one the window shows.
fn scale_factor(width: usize, height: usize) -> usize {
    (width / WINDOW_FIT.0 as usize)
        .min(height / WINDOW_FIT.1 as usize)
        .max(1)
}

/// Averages each `factor`×`factor` block of an RGB24 frame into one pixel;
/// a remainder narrower than a block at the right or bottom is dropped.
/// Two passes: a block's rows are summed into a row of `u16` (a plain loop
/// the compiler vectorises), then each block's columns. A single pass over
/// blocks cost 80 ms a 4K frame and held playback to 18 fps.
fn downscale(frame: &[u8], width: usize, height: usize, factor: usize) -> Vec<u8> {
    let (out_width, out_height) = (width / factor, height / factor);
    let used = out_width * factor * 3;
    let count = (factor * factor) as u32;
    let mut out = vec![0u8; out_width * out_height * 3];
    // u16 holds a column of up to 257 rows of 255.
    debug_assert!(factor <= 257);
    let mut columns = vec![0u16; used];
    for (out_y, out_row) in out.chunks_exact_mut(out_width * 3).enumerate() {
        columns.fill(0);
        for y in out_y * factor..(out_y + 1) * factor {
            let row = &frame[y * width * 3..][..used];
            for (sum, &value) in columns.iter_mut().zip(row) {
                *sum += u16::from(value);
            }
        }
        for (pixel, block) in out_row
            .chunks_exact_mut(3)
            .zip(columns.chunks_exact(factor * 3))
        {
            let mut sums = [0u32; 3];
            for column in block.chunks_exact(3) {
                sums[0] += u32::from(column[0]);
                sums[1] += u32::from(column[1]);
                sums[2] += u32::from(column[2]);
            }
            for (value, sum) in pixel.iter_mut().zip(sums) {
                *value = ((sum + count / 2) / count) as u8;
            }
        }
    }
    out
}

/// One status line on stderr, rewritten in place while buffering.
#[derive(Default)]
struct Status {
    shown: Option<Instant>,
    open: bool,
}

impl Status {
    fn progress(&mut self, line: &str) {
        if self
            .shown
            .is_some_and(|at| at.elapsed() < Duration::from_millis(500))
        {
            return;
        }
        self.shown = Some(Instant::now());
        self.open = true;
        eprint!("\r\x1b[K{line}");
    }

    fn note(&mut self, line: &str) {
        self.finish();
        eprintln!("{line}");
        self.shown = None;
    }

    fn finish(&mut self) {
        if std::mem::take(&mut self.open) {
            eprintln!();
        }
    }
}

/// Decode window frames for playback: each decode window must fit in half of
/// `max_output` (the rest is room for the bricks it loads), and the file's
/// windows are cut into equal pieces, since a short leftover piece costs a
/// full parse of its bricks. `None` when one frame does not fit.
fn window_frames(frame_bytes: usize, file_window: u32, max_output: usize) -> Option<usize> {
    let fits = (max_output / 2) / frame_bytes.max(1);
    if fits == 0 {
        return None;
    }
    let file_window = file_window.max(1) as usize;
    let pieces = file_window.div_ceil(fits);
    Some(file_window.div_ceil(pieces))
}

/// The largest size with the picture's aspect inside [`WINDOW_FIT`].
fn fit(width: u32, height: u32) -> (u32, u32) {
    let scale = f64::min(
        WINDOW_FIT.0 as f64 / width as f64,
        WINDOW_FIT.1 as f64 / height as f64,
    );
    (
        ((width as f64 * scale).round() as u32).max(1),
        ((height as f64 * scale).round() as u32).max(1),
    )
}

/// The decoded RGBV of an untiled file, removed when playback ends.
struct TempOutput(PathBuf);

impl Drop for TempOutput {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_pictures_fit_the_window_box_keeping_their_aspect() {
        assert_eq!(fit(3840, 2160), (1280, 720));
        assert_eq!(fit(1080, 1920), (405, 720));
        assert_eq!(fit(2560, 1080), (1280, 540));
    }

    #[test]
    fn decode_windows_split_the_file_window_evenly_within_half_the_limit() {
        let k4 = 3840 * 2160 * 3;
        // 21 frames fit in 512 MiB: 64 splits into four windows of 16.
        assert_eq!(window_frames(k4, 64, 1 << 30), Some(16));
        // The 256 MiB general default: 5 fit, so 64 splits into 13 of 5.
        assert_eq!(window_frames(k4, 64, 256 << 20), Some(5));
        assert_eq!(window_frames(48, 7, 1 << 30), Some(7));
        assert_eq!(window_frames(k4, 64, k4), None);
    }

    #[test]
    fn pictures_are_buffered_no_smaller_than_the_window_box() {
        assert_eq!(scale_factor(3840, 2160), 3);
        assert_eq!(scale_factor(2560, 1440), 2);
        assert_eq!(scale_factor(1920, 1080), 1);
        assert_eq!(scale_factor(16, 12), 1);
        // A portrait phone picture is bounded by its width.
        assert_eq!(scale_factor(2160, 3840), 1);
    }

    #[test]
    fn downscaling_averages_each_block_and_rounds() {
        // 4x2 RGB, factor 2: two output pixels.
        let frame: Vec<u8> = [
            [0, 10, 255],
            [2, 10, 255],
            [100, 0, 0],
            [101, 0, 0],
            [0, 10, 255],
            [3, 11, 254],
            [100, 0, 1],
            [100, 1, 1],
        ]
        .concat();
        assert_eq!(downscale(&frame, 4, 2, 2), vec![1, 10, 255, 100, 0, 1]);
        // Equal to the block-by-block definition on an irregular frame.
        let (w, h, f) = (11usize, 7usize, 3usize);
        let odd_frame: Vec<u8> = (0..w * h * 3).map(|i| (i * 37 % 256) as u8).collect();
        let mut reference = Vec::new();
        for oy in 0..h / f {
            for ox in 0..w / f {
                for c in 0..3 {
                    let mut sum = 0u32;
                    for y in oy * f..oy * f + f {
                        for x in ox * f..ox * f + f {
                            sum += odd_frame[(y * w + x) * 3 + c] as u32;
                        }
                    }
                    reference.push(((sum + 4) / 9) as u8);
                }
            }
        }
        assert_eq!(downscale(&odd_frame, w, h, f), reference);
        // The column past the last whole block is dropped.
        let odd = vec![7u8; 5 * 2 * 3];
        assert_eq!(downscale(&odd, 5, 2, 2), vec![7u8; 2 * 3]);
    }

    /// `cargo test --release -p vvf-cli --bin vvf -- --ignored --nocapture downscale_speed`
    #[test]
    #[ignore]
    fn downscale_speed() {
        let (w, h) = (3840, 2160);
        let frame: Vec<u8> = (0..w * h * 3).map(|i| (i * 31 % 251) as u8).collect();
        let started = Instant::now();
        for _ in 0..20 {
            std::hint::black_box(downscale(std::hint::black_box(&frame), w, h, 3));
        }
        let per = started.elapsed() / 20;
        let mut copy = vec![0u8; frame.len()];
        let started = Instant::now();
        for _ in 0..20 {
            copy.copy_from_slice(std::hint::black_box(&frame));
            std::hint::black_box(&copy);
        }
        eprintln!(
            "downscale {per:?} a 4K frame; memcpy {:?}",
            started.elapsed() / 20
        );
    }

    #[test]
    fn a_fast_decoder_plays_once_the_next_window_is_covered() {
        // 100 fps against 24: one 16-frame window takes 0.16 s, 0.2 s with
        // the margin, so five frames (0.21 s) are enough.
        assert!(!can_play(128, 4, 0, 24.0, 16, 100.0));
        assert!(can_play(128, 5, 0, 24.0, 16, 100.0));
    }

    #[test]
    fn a_slow_decoder_waits_until_the_rest_arrives_before_it_is_due() {
        // 6 fps against 24 over 128 frames: the rest must take no longer
        // than playing from here, so most of the clip is buffered first.
        // With d decoded, (128-d)/6*1.25 <= 127/24 at d >= 102.6.
        assert!(!can_play(128, 102, 0, 24.0, 16, 6.0));
        assert!(can_play(128, 103, 0, 24.0, 16, 6.0));
        // A restart part-way needs a lead from where it stands.
        assert!(!can_play(128, 110, 100, 24.0, 16, 6.0));
        assert!(can_play(128, 128, 127, 24.0, 16, 0.0));
        assert!(!can_play(128, 0, 0, 24.0, 16, 0.0));
    }

    /// A decoder delivering 4-frame windows at 25 fps feeding a player that
    /// takes 50 fps: playback waits for its lead once, then never runs dry,
    /// and every frame reaches the player in order.
    #[test]
    fn a_slow_decoder_plays_through_without_running_dry() {
        struct Decoder {
            bytes: Vec<u8>,
            at: usize,
            frame: usize,
            started: Option<Instant>,
        }
        impl Read for Decoder {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                let started = *self.started.get_or_insert_with(Instant::now);
                let body = self.at.saturating_sub(RGBV_HEADER);
                // Window w (4 frames) is out 160 ms * (w + 1) after the start.
                let window = body / (4 * self.frame);
                let due = started + Duration::from_millis(160 * (window as u64 + 1));
                if self.at >= RGBV_HEADER {
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                }
                let end = if self.at < RGBV_HEADER {
                    RGBV_HEADER
                } else {
                    (RGBV_HEADER + (window + 1) * 4 * self.frame).min(self.bytes.len())
                };
                let n = out.len().min(end - self.at);
                out[..n].copy_from_slice(&self.bytes[self.at..self.at + n]);
                self.at += n;
                Ok(n)
            }
        }
        struct Player(Vec<u8>, usize);
        impl Write for Player {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                // One frame per 20 ms, as a 50 fps player takes them.
                self.0.extend_from_slice(bytes);
                self.1 += bytes.len();
                std::thread::sleep(Duration::from_millis(20));
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let (width, height, frames) = (4usize, 2usize, 40u32);
        let frame = width * height * 3;
        let mut bytes = b"RGBV".to_vec();
        for n in [width as u32, height as u32, 1, 50, frames] {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        let pixels: Vec<u8> = (0..frame * frames as usize)
            .map(|i| (i % 251) as u8)
            .collect();
        bytes.extend_from_slice(&pixels);
        let mut source = Decoder {
            bytes,
            at: 0,
            frame,
            started: None,
        };
        let geometry = read_header(&mut source).unwrap();
        let mut player = Player(Vec::new(), 0);
        let played = match buffered(source, &mut player, geometry, 1, 1 << 20, 4, None, None) {
            Ok(played) => played,
            Err(Fed::Io(e)) => panic!("{e}"),
        };
        assert_eq!(player.0, pixels);
        assert_eq!(played.frames, frames);
        assert_eq!(played.rebuffers, 0, "{played:?}");
        // 40 frames decode in 1.6 s and play in 0.8 s: the lead is most of
        // the difference, never the whole decode.
        assert!(played.lead > Duration::from_millis(600), "{played:?}");
        assert!(played.lead < Duration::from_millis(1500), "{played:?}");
    }

    /// VVF-DME-001: under a memory envelope with room for a few frames, the
    /// buffer holds at the envelope instead of its capacity, every frame
    /// still reaches the player in order, and every lease is released.
    #[test]
    fn an_envelope_bounds_the_buffer_and_releases_every_frame() {
        use vvf_execution::dme::{Class, Envelope};
        let (width, height, frames) = (4usize, 2usize, 40u32);
        let frame = width * height * 3;
        let mut bytes = b"RGBV".to_vec();
        for n in [width as u32, height as u32, 1, 50, frames] {
            bytes.extend_from_slice(&n.to_le_bytes());
        }
        let pixels: Vec<u8> = (0..frame * frames as usize)
            .map(|i| (i % 253) as u8)
            .collect();
        bytes.extend_from_slice(&pixels);
        let mut source = std::io::Cursor::new(bytes);
        let geometry = read_header(&mut source).unwrap();
        // Room for 3 frames; the player is slow, so the buffer would fill.
        let envelope = Envelope::new(3 * frame as u64);
        envelope.set_prior_calibration(1.0);
        struct Player(Vec<u8>);
        impl Write for Player {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.extend_from_slice(bytes);
                std::thread::sleep(Duration::from_millis(2));
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        let mut player = Player(Vec::new());
        let played = match buffered(
            source,
            &mut player,
            geometry,
            1,
            1 << 20,
            4,
            None,
            Some(envelope.clone()),
        ) {
            Ok(played) => played,
            Err(Fed::Io(e)) => panic!("{e}"),
        };
        assert_eq!(player.0, pixels);
        assert_eq!(played.frames, frames);
        let report = envelope.report();
        assert_eq!(report.outstanding, 0, "{report}");
        // At most the 3 frames the envelope admits, plus one taken into an
        // empty buffer.
        assert!(
            report.peak_of(Class::Output) <= 4 * frame as u64,
            "{report}"
        );
        assert!(
            report.optional_denied > 0,
            "the envelope held the buffer: {report}"
        );
    }

    #[test]
    fn start_and_end_times_parse_to_exact_frames() {
        assert_eq!(parse_moment("300f").unwrap(), Moment::Frame(300));
        assert_eq!(parse_moment("12.5").unwrap(), Moment::Micros(12_500_000));
        assert_eq!(parse_moment("1:02.25").unwrap(), Moment::Micros(62_250_000));
        assert_eq!(
            parse_moment("1:00:00").unwrap(),
            Moment::Micros(3_600_000_000)
        );
        assert_eq!(parse_moment("0.1234567").unwrap(), Moment::Micros(123_456));
        for bad in ["", "f", "1:60", "1:2:3:4", "-1", "1.2.3", "a", "12s", ":5"] {
            assert!(parse_moment(bad).is_err(), "{bad}");
        }
        // 24 fps: 12.5 s is frame 300 exactly, not 299 by rounding.
        assert_eq!(frame_at(Moment::Micros(12_500_000), (1, 24)), 300);
        assert_eq!(frame_at(Moment::Micros(12_499_999), (1, 24)), 299);
        // The phone clip's 7487/224400 s per frame (29.97 fps): 10 s.
        assert_eq!(frame_at(Moment::Micros(10_000_000), (7487, 224_400)), 299);
        assert_eq!(frame_at(Moment::Frame(7), (1, 24)), 7);
    }

    #[test]
    fn proc_files_parse_into_ticks_memory_and_busy_time() {
        // A command name may hold spaces and parentheses.
        let stat = "4242 (vvf (play) x) S 1 4242 4242 0 -1 4194560 2016 0 0 0 731 120 0 0 20 0 9 0";
        assert_eq!(process_ticks(stat), Some(851));
        assert_eq!(process_ticks("garbage"), None);
        let status = "Name:\tvvf\nVmPeak:\t  900 kB\nVmRSS:\t  628472 kB\nThreads:\t9\n";
        assert_eq!(resident_bytes(status), Some(628472 * 1024));
        let proc_stat = "cpu  100 5 50 800 20 3 2 0 0 0\ncpu0 1 2 3 4 5 6 7 8 0 0\n";
        // Idle 800 + iowait 20 of 980.
        assert_eq!(system_ticks(proc_stat), Some((160, 980)));
    }

    #[test]
    fn overlay_paths_are_escaped_for_the_filtergraph() {
        assert_eq!(filter_escape("/tmp/a.txt"), "/tmp/a.txt");
        assert_eq!(filter_escape("C:\\x"), "C\\:\\\\x");
        assert_eq!(filter_escape("it's"), "it'\\''s");
    }

    #[test]
    fn the_decode_rate_believes_a_slowdown_at_once() {
        let start = Instant::now();
        let at = |s: u64| start + Duration::from_secs(s);
        // 10 fps for 20 s, then 2 fps for 10 s.
        let mut arrivals: Vec<(Instant, u32)> = (1..=20).map(|s| (at(s), s as u32 * 10)).collect();
        arrivals.extend((21..=30).map(|s| (at(s), 200 + (s as u32 - 20) * 2)));
        let rate = decode_rate(&arrivals, 220, start, at(30));
        assert!((rate - 2.0).abs() < 1e-9, "{rate}");
        // Early on, only the overall rate is known.
        assert!((decode_rate(&arrivals[..5], 50, start, at(5)) - 10.0).abs() < 1e-9);
        assert_eq!(decode_rate(&[], 0, start, at(5)), 0.0);
        // Three frames 1 ms in are three frames per second, not 3000.
        let early = [(start + Duration::from_millis(1), 3)];
        let rate = decode_rate(&early, 3, start, start + Duration::from_millis(1));
        assert!((rate - 3.0).abs() < 1e-9, "{rate}");
    }
}
